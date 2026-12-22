//! The API at `/api`: what another agent's Notes asks of this one.
//!
//! | path | what it is |
//! |---|---|
//! | `POST /api/deliveries` | a note sent to this agent: a [`Delivery`] |
//! | `POST /api/requests` | a note of this agent's asked for: a [`Request`] |
//!
//! The rules:
//!
//! 1. **Another agent's Notes is answered, and an account.** The
//!    daemon stamps every request with who makes it, in the header
//!    `diverge.network`, in place of anything the caller put there. A
//!    tool of this Notes' own tool template, owned by an agent, is
//!    another agent's Notes on this daemon. An account is
//!    what a request that came through another daemon is made as. Any
//!    other caller is `403`, with why.
//! 2. **Who asks is who the daemon says.** Of another agent's Notes
//!    that is its agent, and what the body says of it is not read. Of
//!    an account it is the account, and the agent is only what the
//!    body says: the [`Party`] says which is which, and this agent is
//!    shown it before it decides.
//! 3. **The answer is `200` and what became of the transfer**, an
//!    [`Outcome`], once the agent accepted it, it was rejected, or its
//!    time ran out. The request is open until then.
//! 4. **A request that is let go withdraws its transfer.**

use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use diverge_sdk::daemon::key;
use diverge_sdk::shared::mcp::attestation::{Caller, Tool};
use serde_json::{Value, json};

use crate::exchange;
use crate::mcp::LONGEST;
use crate::peers::{Delivery, Outcome, Party, Request, Transfer};
use crate::state::{Own, Shared};

/// Who is calling, from the daemon's stamp, with `said`, the agent the
/// body says: rules 1 and 2.
pub fn from(own: &Own, headers: &HeaderMap, said: Option<key::Agent>) -> Result<Party, String> {
    let stamp = headers.get(diverge_sdk::shared::mcp::KEY).ok_or_else(|| "the request carries no stamp of who makes it".to_string())?;
    let text = stamp.to_str().map_err(|error| format!("the stamp of who makes the request is not text: {error}"))?;
    match serde_json::from_str::<Caller>(text) {
        Ok(Caller::Tool { tool: Tool { template, owner: key::Owner::Agent(agent), .. }, .. }) if template == own.template => Ok(Party::agent(agent)),
        Ok(Caller::Client { identity, via, .. }) => Ok(Party { agent: said, account: Some(identity), via, relay: None }),
        Ok(Caller::Tool { .. }) => Err("the caller is a tool that is no agent's Notes of this kind".to_string()),
        Ok(Caller::Agent(_)) => Err("the caller is an agent, not an agent's Notes: an agent sends and requests notes with its own Notes' tools".to_string()),
        Ok(Caller::Public { .. }) => Err("the caller is the public, not an agent's Notes".to_string()),
        Err(error) => Err(format!("the stamp of who makes the request does not read: {error}")),
    }
}

/// A transfer, made by whoever `headers` say, and what becomes of it:
/// rules 1 to 4.
async fn asked(state: &Shared, headers: &HeaderMap, said: Option<key::Agent>, transfer: Transfer, seconds: u64) -> (StatusCode, Json<Value>) {
    let from = match state.own().and_then(|own| from(own, headers, said)) {
        Ok(from) => from,
        Err(why) => return (StatusCode::FORBIDDEN, Json(json!({ "error": why }))),
    };
    let outcome: Outcome = exchange::asked(state, from, transfer, Duration::from_secs(seconds.min(LONGEST))).await;
    (StatusCode::OK, Json(json!(outcome)))
}

/// `POST /api/deliveries`.
pub async fn deliveries(State(state): State<Shared>, headers: HeaderMap, Json(delivery): Json<Delivery>) -> (StatusCode, Json<Value>) {
    asked(&state, &headers, delivery.from, Transfer::Delivery { key: delivery.key, value: delivery.value }, delivery.seconds).await
}

/// `POST /api/requests`.
pub async fn requests(State(state): State<Shared>, headers: HeaderMap, Json(request): Json<Request>) -> (StatusCode, Json<Value>) {
    asked(&state, &headers, request.from, Transfer::Request { key: request.key }, request.seconds).await
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    fn stamped(caller: Value) -> HeaderMap {
        let caller: Caller = serde_json::from_value(caller).expect("a caller");
        let mut headers = HeaderMap::new();
        headers.insert(diverge_sdk::shared::mcp::KEY, HeaderValue::from_str(&diverge_sdk::shared::mcp::header(&caller)).expect("a header"));
        headers
    }

    #[test]
    fn only_another_agents_notes_is_answered() {
        let own = Own { template: "77aa".to_string(), agent: serde_json::from_value(json!({ "template": "9f2c", "index": 0, "name": "alice" })).expect("an agent") };
        let image = json!({ "digest": "sha256:0000000000000000000000000000000000000000000000000000000000000000", "references": [] });
        let bob = json!({ "template": "9f2c", "index": 1, "name": "bób" });
        // Rule 1: another agent's Notes, and who asks is its agent, as the daemon says.
        let notes = stamped(json!({ "kind": "tool", "tool": { "kind": "tool", "image": image, "template": "77aa", "owner": { "agent": bob } }, "scope": "s" }));
        // What the body says of the agent is not read where the daemon attests it.
        let carol: key::Agent = serde_json::from_value(json!({ "template": "9f2c", "index": 9, "name": "carol" })).expect("an agent");
        let from = super::from(&own, &notes, Some(carol.clone())).expect("a Notes");
        assert_eq!(serde_json::to_value(&from).expect("JSON"), json!({ "agent": bob }));
        // An account, which a request through another daemon comes as: the account is attested, and the agent is what the body says.
        let account = stamped(json!({ "kind": "client", "identity": { "issuer": "https://identity.diverge.network", "subject": "ronald.daemon-a" }, "scope": "s" }));
        assert_eq!(
            serde_json::to_value(super::from(&own, &account, Some(carol)).expect("an account")).expect("JSON"),
            json!({ "agent": { "template": "9f2c", "index": 9, "name": "carol" }, "account": { "issuer": "https://identity.diverge.network", "subject": "ronald.daemon-a" } })
        );
        assert_eq!(serde_json::to_value(super::from(&own, &account, None).expect("an account")).expect("JSON"), json!({ "account": { "issuer": "https://identity.diverge.network", "subject": "ronald.daemon-a" } }));
        // Relayed for others, the account says for whom, and that is kept.
        let relayed = stamped(json!({ "kind": "client", "identity": { "issuer": "https://identity.diverge.network", "subject": "ronald.daemon-b" }, "via": [{ "issuer": "https://identity.diverge.network", "subject": "ronald.daemon-a" }], "scope": "s" }));
        assert_eq!(
            serde_json::to_value(super::from(&own, &relayed, None).expect("an account")).expect("JSON"),
            json!({ "account": { "issuer": "https://identity.diverge.network", "subject": "ronald.daemon-b" }, "via": [{ "issuer": "https://identity.diverge.network", "subject": "ronald.daemon-a" }] })
        );
        // Anything else is refused.
        for (other, why) in [
            (json!({ "kind": "tool", "tool": { "kind": "tool", "image": image, "template": "other", "owner": { "agent": bob } }, "scope": "s" }), "no agent's Notes of this kind"),
            (json!({ "kind": "tool", "tool": { "kind": "tool", "image": image, "template": "77aa", "owner": "template" }, "scope": "s" }), "no agent's Notes of this kind"),
            (json!({ "kind": "agent", "image": image, "template": "9f2c", "index": 1 }), "an agent, not an agent's Notes"),
            (json!({ "kind": "public", "scope": "s" }), "the public"),
        ] {
            assert!(super::from(&own, &stamped(other.clone()), None).expect_err("refused").contains(why), "{other}");
        }
        assert!(super::from(&own, &HeaderMap::new(), None).expect_err("no stamp").contains("no stamp"));
    }
}
