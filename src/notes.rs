//! An agent's notes: each a value under a key.
//!
//! The rules:
//!
//! 1. **A key is 1 to [`KEY`] characters**, with no control character
//!    in it and no space at either end.
//! 2. **A value is text of at most [`VALUE`] bytes.**
//! 3. **Setting a note replaces the one under its key**, and makes it
//!    the agent's own, wherever it came from.
//! 4. **A key a note is on its way to is not set**: see
//!    [`exchange`](crate::exchange).

use serde_json::{Value, json};

use crate::page::{self, Asked};
use crate::state::Shared;
use crate::store;

/// How many characters a key is at most: rule 1.
pub const KEY: usize = 200;

/// How many bytes a value is at most: rule 2.
pub const VALUE: usize = 256 * 1024;

/// Whether `key` is one: rule 1.
pub fn key(key: &str) -> Result<(), String> {
    match key.chars().count() {
        0 => Err("a key is at least 1 character, and this one is empty".to_string()),
        length if length > KEY => Err(format!("a key is at most {KEY} characters, and this one is {length}")),
        _ if key.chars().any(char::is_control) => Err("a key has no control character in it, and this one has".to_string()),
        _ if key.trim() != key => Err("a key has no space at either end, and this one has".to_string()),
        _ => Ok(()),
    }
}

/// Whether `value` is one: rule 2.
pub fn value(value: &str) -> Result<(), String> {
    match value.len() {
        bytes if bytes > VALUE => Err(format!("a note's value is at most {VALUE} bytes, and this one is {bytes}")),
        _ => Ok(()),
    }
}

/// What is said of a note without its value.
fn stated(listed: &store::Listed) -> Value {
    let mut stated = json!({ "key": listed.key, "bytes": listed.bytes, "set_at": listed.set_at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true) });
    if let Some(from) = &listed.from {
        stated["from"] = json!(from);
    }
    stated
}

/// Set the note under `at` to `text`: rules 1 to 4.
pub async fn set(state: &Shared, at: String, text: String) -> Result<Value, String> {
    key(&at)?;
    value(&text)?;
    // Rule 4.
    if state.exchange.reserved(&at).await {
        return Err(format!("a note is on its way to `{at}`: it was asked of another agent, and the key is reserved until it comes or the request ends"));
    }
    let instance = state.store.instance(&state.client).await?;
    let replaced = store::set(instance, &at, &text).await?;
    Ok(json!({ "key": at, "bytes": text.len(), "replaced": replaced }))
}

/// The note under `at`.
pub async fn get(state: &Shared, at: String) -> Result<Value, String> {
    key(&at)?;
    let instance = state.store.instance(&state.client).await?;
    let note = store::get(instance, &at).await?.ok_or_else(|| format!("you have no note under `{at}`"))?;
    let mut stated = stated(&note.listed);
    stated["value"] = json!(note.value);
    Ok(stated)
}

/// A page of the notes, by key, without their values: see
/// [`page`](crate::page).
pub async fn list(state: &Shared, asked: Asked<'_>) -> Result<Value, String> {
    let instance = state.store.instance(&state.client).await?;
    let listed = store::list(instance).await?;
    let (listed, more_before, more_after) = page::cut(listed, asked, |sorted, cursor| page::by_key(sorted, cursor, |listed| listed.key.as_str()))?;
    Ok(page::answered("notes", listed.iter().map(stated).collect(), more_before, more_after))
}

/// Remove the note under `at`.
pub async fn remove(state: &Shared, at: String) -> Result<Value, String> {
    key(&at)?;
    let instance = state.store.instance(&state.client).await?;
    if !store::remove(instance, &at).await? {
        return Err(format!("you have no note under `{at}`"));
    }
    Ok(json!({ "key": at, "removed": true }))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::peers::fake::Fake;
    use crate::state::faked;

    #[test]
    fn a_key_and_a_value_are_what_the_rules_say() {
        for good in ["plan", "findings/2026-12/one", "a b", "é", &"k".repeat(KEY)] {
            assert_eq!(key(good), Ok(()), "{good}");
        }
        for bad in ["", " plan", "plan ", "pl\nan", "pl\u{0}an", &"k".repeat(KEY + 1)] {
            assert!(key(bad).is_err(), "{bad:?}");
        }
        assert_eq!((value(""), value(&"v".repeat(VALUE))), (Ok(()), Ok(())));
        assert!(value(&"v".repeat(VALUE + 1)).is_err());
    }

    #[test]
    fn notes_are_set_read_listed_and_removed() {
        tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("a runtime").block_on(async {
            let fake = Arc::new(Fake::default());
            let Some(alice) = faked(&fake, "alice", "notes").await else { return };
            assert_eq!(set(&alice, "plan".to_string(), "ship on Friday".to_string()).await, Ok(json!({ "key": "plan", "bytes": 14, "replaced": false })));
            assert_eq!(set(&alice, "plan".to_string(), "ship on Monday".to_string()).await, Ok(json!({ "key": "plan", "bytes": 14, "replaced": true })));
            let note = get(&alice, "plan".to_string()).await.expect("there");
            assert_eq!((&note["key"], &note["value"], &note["bytes"], note.get("from")), (&json!("plan"), &json!("ship on Monday"), &json!(14), None));
            assert!(note["set_at"].is_string());
            assert!(get(&alice, "none".to_string()).await.expect_err("nothing").contains("no note under `none`"));
            for at in ["b", "a/2", "a/1"] {
                set(&alice, at.to_string(), at.to_string()).await.expect("set");
            }
            let keys = |listed: Value| listed["notes"].as_array().expect("notes").iter().map(|note| note["key"].as_str().expect("a key").to_string()).collect::<Vec<_>>();
            let all = list(&alice, Asked::default()).await.expect("listed");
            assert_eq!((keys(all.clone()), &all["more_before"], &all["more_after"], all["notes"][0].get("value")), (vec!["a/1".to_string(), "a/2".to_string(), "b".to_string(), "plan".to_string()], &json!(false), &json!(false), None));
            // The page after a key, and the page that ends just before one.
            let next = list(&alice, Asked { after: Some("a/1"), count: Some(2), ..Asked::default() }).await.expect("listed");
            assert_eq!((keys(next.clone()), &next["more_before"], &next["more_after"]), (vec!["a/2".to_string(), "b".to_string()], &json!(true), &json!(true)));
            let last = list(&alice, Asked { before: Some("plan"), count: Some(2), ..Asked::default() }).await.expect("listed");
            assert_eq!((keys(last.clone()), &last["more_before"], &last["more_after"]), (vec!["a/2".to_string(), "b".to_string()], &json!(true), &json!(true)));
            assert!(list(&alice, Asked { count: Some(0), ..Asked::default() }).await.is_err());
            assert_eq!(remove(&alice, "plan".to_string()).await, Ok(json!({ "key": "plan", "removed": true })));
            assert!(remove(&alice, "plan".to_string()).await.expect_err("nothing").contains("no note under `plan`"));
            assert!(set(&alice, " plan".to_string(), "x".to_string()).await.is_err());
        });
    }
}
