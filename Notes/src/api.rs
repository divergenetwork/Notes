//! The API at `/api`: what another agent's Notes asks of this one.
//!
//! | path | what it is |
//! |---|---|
//! | `POST /api/deliveries` | a note sent to this agent: a [`Delivery`] |
//! | `POST /api/requests` | a note of this agent's asked for: a [`Request`] |
//!
//! The rules:
//!
//! 1. **Only another agent's Notes is answered.** The daemon stamps
//!    every request with who makes it, in the header `diverge.network`,
//!    in place of anything the caller put there. The caller is to be a
//!    dependency tool of this Notes' own dependency template, owned by
//!    an agent: that is another agent's Notes, and that agent is who
//!    asks. Anything else is `403`, with why.
//! 2. **Who asks is who the daemon says**, and never what the body
//!    says: a body names no agent.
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
use crate::peers::{Delivery, Transfer, Outcome, Request};
use crate::state::{Own, Shared};

/// The agent whose Notes is calling, from the daemon's stamp: rules 1
/// and 2.
pub fn from(own: &Own, headers: &HeaderMap) -> Result<key::Agent, String> {
    let stamp = headers.get(diverge_sdk::shared::mcp::KEY).ok_or_else(|| "the request carries no stamp of who makes it".to_string())?;
    let text = stamp.to_str().map_err(|error| format!("the stamp of who makes the request is not text: {error}"))?;
    match serde_json::from_str::<Caller>(text) {
        Ok(Caller::Tool { tool: Tool::Dependency { template, owner: key::Owner::Agent(agent), .. }, .. }) if template == own.template => Ok(agent),
        Ok(Caller::Tool { .. }) => Err("the caller is a tool that is no agent's Notes of this kind".to_string()),
        Ok(Caller::Agent(_)) => Err("the caller is an agent, not an agent's Notes: an agent sends and requests notes with its own Notes' tools".to_string()),
        Ok(Caller::Client { .. }) => Err("the caller is an account, not an agent's Notes".to_string()),
        Ok(Caller::Public { .. }) => Err("the caller is the public, not an agent's Notes".to_string()),
        Err(error) => Err(format!("the stamp of who makes the request does not read: {error}")),
    }
}

/// A transfer, made by whoever `headers` say, and what becomes of it:
/// rules 1 to 4.
async fn asked(state: &Shared, headers: &HeaderMap, transfer: Transfer, seconds: u64) -> (StatusCode, Json<Value>) {
    let from = match state.own().and_then(|own| from(own, headers)) {
        Ok(from) => from,
        Err(why) => return (StatusCode::FORBIDDEN, Json(json!({ "error": why }))),
    };
    let outcome: Outcome = exchange::asked(state, from, transfer, Duration::from_secs(seconds.min(LONGEST))).await;
    (StatusCode::OK, Json(json!(outcome)))
}

/// `POST /api/deliveries`.
pub async fn deliveries(State(state): State<Shared>, headers: HeaderMap, Json(delivery): Json<Delivery>) -> (StatusCode, Json<Value>) {
    asked(&state, &headers, Transfer::Delivery { key: delivery.key, value: delivery.value }, delivery.seconds).await
}

/// `POST /api/requests`.
pub async fn requests(State(state): State<Shared>, headers: HeaderMap, Json(request): Json<Request>) -> (StatusCode, Json<Value>) {
    asked(&state, &headers, Transfer::Request { key: request.key }, request.seconds).await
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
        let notes = stamped(json!({ "kind": "tool", "tool": { "kind": "dependency", "image": image, "template": "77aa", "owner": { "agent": bob } }, "scope": "s" }));
        let from = super::from(&own, &notes).expect("a Notes");
        assert_eq!((from.template.as_str(), from.index, from.name.as_deref()), ("9f2c", 1, Some("bób")));
        // Anything else is refused.
        for (other, why) in [
            (json!({ "kind": "tool", "tool": { "kind": "dependency", "image": image, "template": "other", "owner": { "agent": bob } }, "scope": "s" }), "no agent's Notes of this kind"),
            (json!({ "kind": "tool", "tool": { "kind": "dependency", "image": image, "template": "77aa", "owner": "template" }, "scope": "s" }), "no agent's Notes of this kind"),
            (json!({ "kind": "tool", "tool": { "kind": "created", "image": image, "template": "77aa", "index": 0 }, "scope": "s" }), "no agent's Notes of this kind"),
            (json!({ "kind": "client", "identity": { "issuer": "https://identity.diverge.network", "subject": "ronald.alice" }, "scope": "s" }), "an account"),
            (json!({ "kind": "public", "scope": "s" }), "the public"),
        ] {
            assert!(super::from(&own, &stamped(other.clone())).expect_err("refused").contains(why), "{other}");
        }
        assert!(super::from(&own, &HeaderMap::new()).expect_err("no stamp").contains("no stamp"));
    }
}
