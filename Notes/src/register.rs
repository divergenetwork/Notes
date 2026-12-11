//! `POST /register`: the registration, once, and what the tool asks of
//! the daemon.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use diverge_sdk::container_proxy::inside::register::request::Request;
use diverge_sdk::container_proxy::inside::register::response::Response;
use diverge_sdk::daemon::key;
use diverge_sdk::shared::containers::request::Which;
use diverge_sdk::shared::permission::{Grant, Reach, agents, daemons, dependency_tools};
use serde_json::{Value, json};

use crate::arguments::Arguments;
use crate::state::{Own, Shared};

/// What the tool asks of the daemon:
///
/// - **To send a message to the agent it is attached to**, which is
///   how its agent is told another agent sends it a note or asks it
///   for one. See [`exchange`](crate::exchange).
/// - **To use the API of dependency tools**, which is how it reaches
///   another agent's Notes. The daemon has no narrower reach to give a
///   tool: `attached` and `self` reach no other tool. The program uses
///   it for one thing only, the tool of its own dependency template
///   that another agent owns. See [`peers`](crate::peers).
/// - **To relay a request to any daemon this one has a record of**,
///   which is how it reaches the Notes of an agent on another daemon.
///   The program relays one thing only, that same API request, and
///   only by the route its agent names.
fn permissions() -> Vec<Grant> {
    vec![
        Grant::Agents(agents::Permission::Over { actions: vec![agents::Over::Message], within: agents::Within::Attached }),
        Grant::DependencyTools(dependency_tools::Permission::Over { actions: vec![dependency_tools::Over::Api], within: dependency_tools::Within::Any }),
        Grant::Daemons(daemons::Permission::Over { actions: vec![daemons::Over::Relay], within: Reach::Any }),
    ]
}

/// What a registration says this Notes is: its dependency template,
/// and the one agent it is of. A Notes is an agent's dependency tool of
/// scope `instance`, and nothing else: a standalone tool has no agent
/// of its own, and a dependency tool its template owns is every
/// agent's.
fn own(request: &Request) -> Result<Own, String> {
    match &request.which {
        Which::Owner(key::Owner::Agent(agent)) => Ok(Own { template: request.template.clone(), agent: agent.clone() }),
        Which::Owner(key::Owner::Template) => Err("Notes is one agent's, and this one is its template's: declare it with the scope `instance`".to_string()),
        Which::Index(_) => Err("Notes is one agent's dependency tool, and this one is a standalone tool: an agent declares it, with the scope `instance`".to_string()),
    }
}

/// `POST /register`. The rules:
///
/// 1. Arguments that are not [`Arguments`] are `400`, with why: this
///    is the only check of them there is, and what it says is what a
///    person reads as the tool's start error.
/// 2. A tool that is not one agent's dependency tool is `400`: see
///    [`own`].
/// 3. A second registration is `409`, whatever it carries.
/// 4. Otherwise `200`, with [`permissions`]. A tool declares no
///    dependencies.
pub async fn register(State(state): State<Shared>, Json(request): Json<Request>) -> Result<(StatusCode, Json<Response>), (StatusCode, Json<Value>)> {
    // Rule 1.
    serde_json::from_value::<Arguments>(request.arguments.clone()).map_err(|error| (StatusCode::BAD_REQUEST, Json(json!({ "kind": "arguments", "error": error.to_string() }))))?;
    // Rule 2.
    let own = own(&request).map_err(|why| (StatusCode::BAD_REQUEST, Json(json!({ "kind": "owner", "error": why }))))?;
    // Rule 3.
    if state.own.set(own).is_err() {
        return Err((StatusCode::CONFLICT, Json(json!({ "kind": "registered", "error": "already registered, and it never changes" }))));
    }
    // Rule 4.
    Ok((StatusCode::OK, Json(Response { dependencies: Vec::new(), permissions: permissions() })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tool_asks_to_tell_its_agent_and_to_reach_other_notes_here_and_elsewhere() {
        assert_eq!(serde_json::to_value(permissions()).expect("the grants are JSON"), json!([{ "agents": { "actions": ["message"], "within": "attached" } }, { "dependency_tools": { "actions": ["api"], "within": "any" } }, { "daemons": { "actions": ["relay"], "within": "any" } }]));
    }

    fn registration(which: Value) -> Request {
        let mut request = json!({ "arguments": {}, "template": "77aa", "image": { "digest": "sha256:0000000000000000000000000000000000000000000000000000000000000000", "references": [] }, "kind": "dependency_tool" });
        request.as_object_mut().expect("an object").extend(which.as_object().expect("an object").clone());
        serde_json::from_value(request).expect("a registration")
    }

    #[test]
    fn a_notes_is_one_agents_dependency_tool() {
        let helper = json!({ "template": "9f2c", "index": 2, "name": "helper" });
        let own = own(&registration(json!({ "owner": { "agent": helper } }))).expect("an agent's");
        assert_eq!((own.template.as_str(), own.agent.template.as_str(), own.agent.index, own.agent.name.as_deref()), ("77aa", "9f2c", 2, Some("helper")));
        assert!(super::own(&registration(json!({ "owner": "template" }))).expect_err("its template's").contains("scope `instance`"));
        assert!(super::own(&registration(json!({ "index": 0 }))).expect_err("standalone").contains("standalone tool"));
    }
}
