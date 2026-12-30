//! What every door of the program shares.

use std::sync::Arc;

use diverge_sdk::container_proxy::inside::Client;
use diverge_sdk::civilization::key;
use tokio::sync::OnceCell;

use crate::exchange::Exchange;
use crate::peers::Peers;
use crate::store::Store;

/// What a Notes is told of itself at its registration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Own {
    /// Its image, by digest: the one every Notes it exchanges with runs.
    pub image: String,
    /// The agent it is of: the one whose notes these are.
    pub agent: key::Agent,
}

/// The container's own: its client of the proxy beside it, the civilization
/// it reaches other agents' Notes and its own agent through, its
/// database, and the transfers asked of its agent.
#[derive(Default)]
pub struct State {
    /// The proxy, as one client: the civilization and Postgres.
    pub client: Client,
    /// Other agents' Notes, and this one's agent.
    pub peers: Peers,
    /// The notes.
    pub store: Store,
    /// What this Notes is, once it is registered.
    pub own: OnceCell<Own>,
    /// The transfers asked of this agent, and the keys reserved.
    pub exchange: Exchange,
}

impl State {
    /// What this Notes is. Before its registration, nothing is.
    pub fn own(&self) -> Result<&Own, String> {
        self.own.get().ok_or_else(|| "this Notes is not registered yet".to_string())
    }
}

/// The state, shared.
pub type Shared = Arc<State>;

/// The Notes of an agent named `name`, for a test: its civilization is
/// `fake`, which is told of it, and its database is a new one. Every
/// agent is of one template, `alice` its first and any other its
/// second. Nothing without `NOTES_TEST_POSTGRES`: see
/// [`fresh`](crate::store::fresh).
#[cfg(test)]
pub async fn faked(fake: &Arc<crate::peers::fake::Fake>, name: &str, what: &str) -> Option<Shared> {
    faked_of(fake, name, what, "77aa").await
}

/// As [`faked`], of the tool template `template`: one agent may have
/// several Notes, each of a template of its own.
#[cfg(test)]
pub async fn faked_of(fake: &Arc<crate::peers::fake::Fake>, name: &str, what: &str, template: &str) -> Option<Shared> {
    let url = crate::store::fresh(&format!("{what}_{name}")).await?;
    let agent: key::Agent = serde_json::from_value(serde_json::json!({ "template": "9f2c", "index": u64::from(name != "alice"), "name": name })).expect("an agent");
    let state = Arc::new(State { peers: Peers::of(fake.clone()), store: Store::at(url), ..State::default() });
    state.own.set(Own { image: "sha256:aa".to_string(), agent }).expect("set once");
    fake.notes.lock().await.push((template.to_string(), Arc::downgrade(&state)));
    Some(state)
}
