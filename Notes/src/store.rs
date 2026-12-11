//! What is kept, in the tool's database: the agent's notes.
//!
//! The proxy beside the program serves it Postgres on the loopback, in
//! three scopes. One is used here: **`Instance`**, this Notes' alone,
//! which goes with the agent it is of.
//!
//! The rules:
//!
//! 1. **A note is a value under a key**, and a key has one note.
//! 2. **A note the agent sets replaces the one under its key.**
//! 3. **A note that comes from another agent never replaces one.** It
//!    is kept only where the key has none, in the one statement that
//!    looks: of two that arrive at once for one key, one is kept.
//! 4. **A note says where it came from**: the agent it was received
//!    from, or nothing, where its own agent set it.

use chrono::{DateTime, Utc};
use diverge_sdk::container_proxy::inside::{Client, Scope};
use diverge_sdk::daemon::key;
use sqlx::postgres::{PgPoolOptions, PgRow};
use sqlx::types::Json;
use sqlx::{PgPool, Row as _};
use tokio::sync::OnceCell;

/// How many times making the table is tried.
const ENSURED: u32 = 3;

/// The notes: rules 1 and 4.
pub const NOTES: &str = "create table if not exists notes (key text primary key, value text not null, set_at timestamptz not null default now(), received_from jsonb)";

/// A note, without its value.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    /// Its key.
    pub key: String,
    /// How many bytes its value is.
    pub bytes: u64,
    /// When it was set, or received.
    pub set_at: DateTime<Utc>,
    /// The agent it was received from, where it was: rule 4.
    pub from: Option<key::Agent>,
}

/// A note.
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    /// What is said of it without its value.
    pub listed: Listed,
    /// Its value.
    pub value: String,
}

/// What a database's failure says.
pub fn failed(error: sqlx::Error) -> String {
    format!("the database could not be used: {error}")
}

/// The pool, made and its table ensured on first use. A failure leaves
/// nothing behind, so the next use tries again.
#[derive(Default)]
pub struct Store {
    /// Where the database is, where it is not the proxy's.
    at: Option<String>,
    instance: OnceCell<PgPool>,
}

impl Store {
    /// A store on the database at `url`, and not on the proxy's.
    #[cfg(test)]
    pub fn at(url: String) -> Store {
        Store { at: Some(url), instance: OnceCell::new() }
    }

    /// This instance's database.
    pub async fn instance(&self, client: &Client) -> Result<&PgPool, String> {
        self.instance
            .get_or_try_init(|| async {
                let url = self.at.clone().unwrap_or_else(|| client.postgres_url(Scope::Instance));
                let pool = PgPoolOptions::new().max_connections(4).connect(&url).await?;
                let mut attempt = 1;
                loop {
                    match sqlx::query(NOTES).execute(&pool).await {
                        Ok(_) => break,
                        Err(error) if attempt == ENSURED => return Err(error),
                        Err(_) => attempt += 1,
                    }
                }
                Ok(pool)
            })
            .await
            .map_err(failed)
    }
}

/// A row, read as what is said of a note without its value.
fn listed(row: &PgRow) -> Result<Listed, String> {
    let bytes: i32 = row.try_get("bytes").map_err(failed)?;
    let from: Option<Json<key::Agent>> = row.try_get("received_from").map_err(failed)?;
    Ok(Listed { key: row.try_get("key").map_err(failed)?, bytes: u64::try_from(bytes).unwrap_or_default(), set_at: row.try_get("set_at").map_err(failed)?, from: from.map(|Json(from)| from) })
}

/// Set the note under `key`, in place of any there: rule 2. Answers
/// whether one was there.
pub async fn set(instance: &PgPool, key: &str, value: &str) -> Result<bool, String> {
    let row = sqlx::query("insert into notes (key, value) values ($1, $2) on conflict (key) do update set value = excluded.value, set_at = now(), received_from = null returning (xmax <> 0) as replaced")
        .bind(key)
        .bind(value)
        .fetch_one(instance)
        .await
        .map_err(failed)?;
    row.try_get("replaced").map_err(failed)
}

/// Keep the note `from` sent under `key`, where the key has none:
/// rule 3. Answers whether it was kept.
pub async fn receive(instance: &PgPool, key: &str, value: &str, from: &key::Agent) -> Result<bool, String> {
    let done = sqlx::query("insert into notes (key, value, received_from) values ($1, $2, $3) on conflict (key) do nothing").bind(key).bind(value).bind(Json(from)).execute(instance).await.map_err(failed)?;
    Ok(done.rows_affected() == 1)
}

/// The note under `key`, where there is one.
pub async fn get(instance: &PgPool, key: &str) -> Result<Option<Note>, String> {
    let row = sqlx::query("select key, value, octet_length(value) as bytes, set_at, received_from from notes where key = $1").bind(key).fetch_optional(instance).await.map_err(failed)?;
    row.as_ref().map(|row| Ok(Note { listed: listed(row)?, value: row.try_get("value").map_err(failed)? })).transpose()
}

/// Whether there is a note under `key`.
pub async fn has(instance: &PgPool, key: &str) -> Result<bool, String> {
    Ok(sqlx::query("select 1 from notes where key = $1").bind(key).fetch_optional(instance).await.map_err(failed)?.is_some())
}

/// Up to `count` notes, by key: those whose key begins with `prefix`,
/// where one is given, and comes after `after`, where one is.
pub async fn list(instance: &PgPool, prefix: Option<&str>, after: Option<&str>, count: u64) -> Result<Vec<Listed>, String> {
    let rows = sqlx::query("select key, octet_length(value) as bytes, set_at, received_from from notes where ($1::text is null or starts_with(key, $1)) and ($2::text is null or key > $2) order by key limit $3")
        .bind(prefix)
        .bind(after)
        .bind(i64::try_from(count).unwrap_or(i64::MAX))
        .fetch_all(instance)
        .await
        .map_err(failed)?;
    rows.iter().map(listed).collect()
}

/// Remove the note under `key`. Answers whether one was there.
pub async fn remove(instance: &PgPool, key: &str) -> Result<bool, String> {
    Ok(sqlx::query("delete from notes where key = $1").bind(key).execute(instance).await.map_err(failed)?.rows_affected() == 1)
}

/// A database of its own for a test, on the server
/// `NOTES_TEST_POSTGRES` names: the URL of one whose `postgres`
/// database may be used to make others, as
/// `postgres://user@127.0.0.1:5432`. Without it, nothing: the test
/// that asks tests nothing.
#[cfg(test)]
pub async fn fresh(what: &str) -> Option<String> {
    let url = std::env::var("NOTES_TEST_POSTGRES").ok()?;
    let admin = PgPool::connect(&format!("{url}/postgres")).await.expect("the server");
    let name = format!("notes_{what}_{}", std::process::id());
    sqlx::query(sqlx::AssertSqlSafe(format!("create database {name}"))).execute(&admin).await.expect("a database");
    Some(format!("{url}/{name}"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Everything this asks of the database, against a real one: run
    /// with `NOTES_TEST_POSTGRES` set. Without it, nothing is tested
    /// here.
    #[test]
    fn a_note_is_set_received_listed_and_removed() {
        tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("a runtime").block_on(async {
            let Some(url) = fresh("store").await else { return };
            let client = Client::default();
            let store = Store::at(url.clone());
            let instance = store.instance(&client).await.expect("the database");
            let helper: key::Agent = serde_json::from_value(json!({ "template": "9f2c", "index": 2, "name": "helper" })).expect("an agent");
            // Rule 2.
            assert_eq!((set(instance, "plan", "first").await, set(instance, "plan", "second, longer").await), (Ok(false), Ok(true)));
            let note = get(instance, "plan").await.expect("read").expect("there");
            assert_eq!((note.value.as_str(), note.listed.bytes, &note.listed.from), ("second, longer", 14, &None));
            // Rule 3.
            assert_eq!(receive(instance, "plan", "another's", &helper).await, Ok(false));
            assert_eq!(receive(instance, "findings/one", "héllo", &helper).await, Ok(true));
            let note = get(instance, "findings/one").await.expect("read").expect("there");
            assert_eq!((note.value.as_str(), note.listed.bytes, note.listed.from), ("héllo", 6, Some(helper)));
            assert_eq!((has(instance, "plan").await, has(instance, "none").await, get(instance, "none").await), (Ok(true), Ok(false), Ok(None)));
            // Setting what was received makes it the agent's own.
            assert_eq!(set(instance, "findings/one", "mine now").await, Ok(true));
            assert_eq!(get(instance, "findings/one").await.expect("read").expect("there").listed.from, None);
            // By key, by prefix, a page at a time; and kept from one start to the next.
            set(instance, "findings/two", "2").await.expect("set");
            let again = Store::at(url);
            let instance = again.instance(&client).await.expect("the database");
            let keys = |listed: Result<Vec<Listed>, String>| listed.expect("listed").into_iter().map(|listed| listed.key).collect::<Vec<_>>();
            assert_eq!(keys(list(instance, None, None, 50).await), ["findings/one", "findings/two", "plan"]);
            assert_eq!(keys(list(instance, Some("findings/"), None, 50).await), ["findings/one", "findings/two"]);
            assert_eq!(keys(list(instance, None, Some("findings/one"), 1).await), ["findings/two"]);
            assert_eq!(keys(list(instance, Some("100%_"), None, 50).await), Vec::<String>::new());
            assert_eq!((remove(instance, "plan").await, remove(instance, "plan").await), (Ok(true), Ok(false)));
        });
    }
}
