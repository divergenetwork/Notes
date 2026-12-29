//! `POST /register`: the registration, once.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use diverge_sdk::container_proxy::inside::register::request::Request;
use diverge_sdk::civilization::key;
use diverge_sdk::shared::containers::request::Which;
use serde_json::{Value, json};

use crate::arguments::Arguments;
use crate::state::{Own, Shared};

/// What a registration says this Notes is: its image, and the
/// one agent it is of. A Notes is one agent's own, and nothing else,
/// which is what its image's scope, `instance`, makes every tool of
/// it: a registration that names no agent as its owner is not one the
/// civilization makes of this image.
fn own(request: &Request) -> Result<Own, String> {
    match &request.which {
        Which::Owner(key::Owner::Agent(agent)) => Ok(Own { image: request.image.digest.clone(), agent: agent.clone() }),
        _ => Err("Notes is one agent's own, and this registration names no agent as its owner".to_string()),
    }
}

/// `POST /register`. The rules:
///
/// 1. Arguments that are not [`Arguments`] are `400`, with why: this
///    is the only check of them there is, and what it says is what a
///    person reads as the tool's start error.
/// 2. A tool that is not one agent's own is `400`: see [`own`].
/// 3. A second registration is `409`, whatever it carries.
/// 4. Otherwise `204`.
pub async fn register(State(state): State<Shared>, Json(request): Json<Request>) -> Result<StatusCode, (StatusCode, Json<Value>)> {
    // Rule 1.
    serde_json::from_value::<Arguments>(request.arguments.clone()).map_err(|error| (StatusCode::BAD_REQUEST, Json(json!({ "kind": "arguments", "error": error.to_string() }))))?;
    // Rule 2.
    let own = own(&request).map_err(|why| (StatusCode::BAD_REQUEST, Json(json!({ "kind": "owner", "error": why }))))?;
    // Rule 3.
    if state.own.set(own).is_err() {
        return Err((StatusCode::CONFLICT, Json(json!({ "kind": "registered", "error": "already registered, and it never changes" }))));
    }
    // Rule 4.
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registration(which: Value) -> Request {
        let mut request = json!({ "arguments": {}, "template": "77aa", "image": { "digest": "sha256:0000000000000000000000000000000000000000000000000000000000000000", "references": [] }, "kind": "tool" });
        request.as_object_mut().expect("an object").extend(which.as_object().expect("an object").clone());
        serde_json::from_value(request).expect("a registration")
    }

    #[test]
    fn a_notes_is_one_agents_own() {
        let helper = json!({ "template": "9f2c", "index": 2, "name": "helper" });
        let own = own(&registration(json!({ "owner": { "agent": helper } }))).expect("an agent's");
        assert_eq!((own.image.as_str(), own.agent.template.as_str(), own.agent.index, own.agent.name.as_deref()), ("sha256:0000000000000000000000000000000000000000000000000000000000000000", "9f2c", 2, Some("helper")));
        for other in [json!({ "owner": "template" }), json!({ "index": 0 })] {
            assert!(super::own(&registration(other.clone())).expect_err("no agent's").contains("names no agent as its owner"), "{other}");
        }
    }
}
