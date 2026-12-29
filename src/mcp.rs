//! The MCP server at `/mcp`: the tools an agent calls.
//!
//! To add a tool: a parameters type, an entry in [`NAMES`] and in
//! [`all`], and an arm in [`call`].

use std::sync::Arc;
use std::time::Duration;

use diverge_sdk::civilization::reference;
use diverge_sdk::shared::relay::Relay;
use rmcp::model::{CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation, JsonObject, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler};
use schemars::JsonSchema;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::NAME;
use crate::page::Asked;
use crate::state::Shared;
use crate::{exchange, notes};

/// Every tool's name, in the order they are listed.
pub const NAMES: [&str; 9] = ["set_note", "get_note", "list_notes", "remove_note", "send_note", "request_note", "list_transfers", "accept_transfer", "reject_transfer"];

/// How long a call waits for another agent at most, in seconds.
pub const LONGEST: u64 = 3600;

/// How long a call waits for another agent where it does not say, in
/// seconds.
pub const USUAL: u64 = 300;

/// What `set_note` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetNote {
    /// The note's key: 1 to 200 characters.
    #[schemars(length(min = 1, max = 200))]
    pub key: String,
    /// The note's value: text, of 262144 bytes at most.
    pub value: String,
}

/// What `get_note` and `remove_note` take.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Key {
    /// The note's key.
    #[schemars(length(min = 1, max = 200))]
    pub key: String,
}

/// What `list_notes` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListNotes {
    /// List only the notes after this one, by its key. The last `key`
    /// of one answer, to have the next page.
    #[serde(default)]
    pub after: Option<String>,
    /// List only the notes before this one, by its key. Alone, it asks
    /// for the page that ends just before it.
    #[serde(default)]
    pub before: Option<String>,
    /// How many to answer at most. Absent, 50.
    #[serde(default)]
    pub count: Option<u64>,
}

/// What `send_note` and `request_note` take.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Transfer {
    /// The other agent: `{"name": …}`, or `{"template": …, "index": …}`.
    pub agent: reference::Agent,
    /// The civilizations to go through, where the other agent is on another
    /// civilization: the ids of this civilization's record of the first, of that
    /// one's record of the next, and so on. Absent, the other agent is
    /// on this civilization.
    #[serde(default)]
    pub relay: Option<Relay>,
    /// Which of the other agent's Notes, by its tool template's id: only
    /// needed where that agent has several, which the error then lists.
    #[serde(default)]
    pub notes_template: Option<String>,
    /// The note's key: the same for both agents.
    #[schemars(length(min = 1, max = 200))]
    pub key: String,
    /// How many seconds the call waits for the other agent to accept:
    /// 300 where absent, 3600 at most.
    #[serde(default)]
    #[schemars(range(max = 3600))]
    pub wait_seconds: Option<u64>,
}

/// What `list_transfers` takes: nothing.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Nothing {}

/// What `accept_transfer` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Accept {
    /// The transfer's `id`, as `list_transfers` states it.
    pub id: u64,
}

/// What `reject_transfer` takes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Reject {
    /// The transfer's `id`, as `list_transfers` states it.
    pub id: u64,
    /// Why, for the agent that asked to read: 500 characters at most.
    /// Absent, it is told only that the transfer was rejected.
    #[serde(default)]
    #[schemars(length(max = 500))]
    pub reason: Option<String>,
}

/// Every tool, as `tools/list` states them.
///
/// A description is what an agent reads to decide whether to call the
/// tool and how: say what it does, what it answers and what it keeps.
pub fn all() -> Vec<Tool> {
    vec![
        tool::<SetNote>(
            "set_note",
            "Keep a note: `value`, text of 262144 bytes at most, under `key`, 1 to 200 characters. The notes are this agent's alone, and are kept from one run to the next. A note already under the key is replaced. \
             Answers the `key`, the value's `bytes`, and `replaced`, whether a note was there. A key that a note is on its way to, because `request_note` asked another agent for it, is refused until that ends.",
        ),
        tool::<Key>("get_note", "Read the note under `key`. Answers its `key`, its `value`, its `bytes`, when it was `set_at`, and `from`, who it came from, where another agent sent or handed it over: its `agent`, with `account` or `relay` where it came from another civilization. A key with no note is an error."),
        tool::<ListNotes>(
            "list_notes",
            "This agent's notes, as `notes`, by key, without their values: each with its `key`, its `bytes`, when it was `set_at`, and `from` where it came from another agent. \
             `count` is how many to answer at most, 50 where absent. `more_after` says there are more: ask again with `after` the last `key` answered. `before` asks for the page that ends just before a key, and `more_before` says there are notes before the page.",
        ),
        tool::<Key>("remove_note", "Remove the note under `key`. Answers the `key` and `removed`. A key with no note is an error."),
        tool::<Transfer>(
            "send_note",
            "Send a copy of this agent's note under `key` to another agent, `agent`, named as `{\"name\": …}` or `{\"template\": …, \"index\": …}`, which must have Notes too. The call waits for that agent to decide, for `wait_seconds`, from 0 to 3600, and 300 where absent. \
             The other agent is told a transfer waits on it, and accepts or rejects. Where it accepts in that time, the note is kept there under the same key, and the call answers the `key`, `to`, and `state` `delivered`. \
             Otherwise nothing is delivered, and the call is an error that says why: that agent already has a note under the key, which is rejected at once, since a note from another agent replaces none; it rejected the note; it did not accept in time; or it has no Notes. This agent's note stays as it is either way. \
             `relay` reaches an agent on another civilization: the ids of the civilizations to go through, in order. That agent is then shown the account the transfer came as, and this agent only as this tool says.",
        ),
        tool::<Transfer>(
            "request_note",
            "Ask another agent, `agent`, named as `{\"name\": …}` or `{\"template\": …, \"index\": …}`, for its note under `key`, and keep it under the same key here. The call waits for that agent to decide, for `wait_seconds`, from 0 to 3600, and 300 where absent. \
             The other agent is told a transfer waits on it, and accepts or rejects. Where it accepts in that time, the call answers the `key`, `from`, the note's `value`, and `state` `received`, and the note is kept. \
             Otherwise nothing is kept, and the call is an error that says why: this agent already has a note under the key, so nothing is asked; that agent has no note under it, which is rejected at once; it rejected the request; it did not accept in time; or it has no Notes. \
             While the call waits, the key is reserved: `set_note` under it, another request for it and a delivery of it are refused. `relay` reaches an agent on another civilization: the ids of the civilizations to go through, in order.",
        ),
        tool::<Nothing>(
            "list_transfers",
            "The transfers that wait on this agent to be accepted or rejected, as `transfers`, by id: each a note another agent is sending, `type` `delivery`, or a note of this agent's another agent asks for, `type` `request`. It takes nothing. \
             Each has its `id`, the `key`, `from`, and `seconds_left` of its time; a delivery has the value's `bytes` too, and never the value. `from` has `agent`, the agent that asks. Where `from` has `account` too, the transfer came through another civilization as that account, which is attested, and `agent` is only what the sender says. \
             A message, `You have N transfers waiting` between `<Notes>` and `</Notes>`, tells this agent when one comes, and says nothing of it: this tool does. One that was accepted, rejected or ran out of time is listed no longer.",
        ),
        tool::<Accept>(
            "accept_transfer",
            "Accept a transfer that waits on this agent, by its `id`, as `list_transfers` states it. A delivery's note is kept under its key, where `get_note` reads it, and the call answers the `id`, `type` `delivery`, the `key`, `from`, its `bytes`, and `state` `received`. \
             A request's note, as it is now, is handed to the agent that asked, which keeps a copy while this agent's stays, and the call answers the `id`, `type` `request`, the `key`, `to`, its `bytes`, and `state` `sent`. \
             It is checked again as it is accepted: a delivery of a key this agent has a note under by now, and a request for a note this agent has removed, are rejected, and the call is an error that says so. A transfer whose time ran out is gone, and is an error.",
        ),
        tool::<Reject>(
            "reject_transfer",
            "Reject a transfer that waits on this agent, by its `id`, as `list_transfers` states it: nothing is kept, and nothing is handed over. The agent that asked is told at once, in place of waiting out its time, with `reason` where one is given, of 500 characters at most. \
             Answers the `id`, the `type`, the `key`, `from`, and `state` `rejected`. A transfer that is left alone is gone when its time runs out, and the agent that asked is told only that it was not accepted.",
        ),
    ]
}

/// How long a call waits: what it asks for, or [`USUAL`], and no more
/// than [`LONGEST`].
fn limit(wait_seconds: Option<u64>) -> Result<Duration, String> {
    match wait_seconds.unwrap_or(USUAL) {
        seconds if seconds > LONGEST => Err(format!("`wait_seconds` is {LONGEST} at most, and {seconds} was asked for")),
        seconds => Ok(Duration::from_secs(seconds)),
    }
}

/// Do what the tool `name` does with `arguments`.
async fn answer(state: &Shared, name: &str, arguments: JsonObject) -> Result<Value, String> {
    match name {
        "set_note" => {
            let SetNote { key, value } = parameters(arguments)?;
            notes::set(state, key, value).await
        }
        "get_note" => notes::get(state, parameters::<Key>(arguments)?.key).await,
        "list_notes" => {
            let ListNotes { after, before, count } = parameters(arguments)?;
            notes::list(state, Asked { after: after.as_deref(), before: before.as_deref(), count }).await
        }
        "remove_note" => notes::remove(state, parameters::<Key>(arguments)?.key).await,
        "send_note" => {
            let Transfer { agent, relay, notes_template, key, wait_seconds } = parameters(arguments)?;
            exchange::send(state, agent, relay, notes_template, key, limit(wait_seconds)?).await
        }
        "request_note" => {
            let Transfer { agent, relay, notes_template, key, wait_seconds } = parameters(arguments)?;
            exchange::request(state, agent, relay, notes_template, key, limit(wait_seconds)?).await
        }
        "list_transfers" => {
            let Nothing {} = parameters(arguments)?;
            Ok(exchange::list(state))
        }
        "accept_transfer" => exchange::accept(state, parameters::<Accept>(arguments)?.id).await,
        "reject_transfer" => {
            let Reject { id, reason } = parameters(arguments)?;
            exchange::reject(state, id, reason).await
        }
        _ => Err(format!("there is no tool named {name}")),
    }
}

/// Call the tool `name` with `arguments`. A tool's own failure is its
/// error result, for the agent to read.
async fn call(state: &Shared, name: &str, arguments: JsonObject) -> CallToolResult {
    match answer(state, name, arguments).await {
        Ok(value) => CallToolResult::structured(value),
        Err(why) => CallToolResult::error(vec![ContentBlock::text(why)]),
    }
}

/// A tool, its input schema the JSON Schema of its parameters.
fn tool<P: JsonSchema>(name: &'static str, description: &'static str) -> Tool {
    let schema = serde_json::to_value(schemars::schema_for!(P)).ok().and_then(|value| value.as_object().cloned()).unwrap_or_default();
    Tool::new(name, description, Arc::new(schema))
}

/// The call's arguments, read as the tool's parameters.
fn parameters<P: DeserializeOwned>(arguments: JsonObject) -> Result<P, String> {
    serde_json::from_value(Value::Object(arguments)).map_err(|error| format!("the parameters are not what this tool takes: {error}"))
}

/// The MCP server: one for each session the proxy opens, all sharing
/// the container's state.
#[derive(Clone)]
pub struct Server(pub Shared);

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_server_info(Implementation::new(NAME, env!("CARGO_PKG_VERSION")))
    }

    async fn list_tools(&self, _request: Option<PaginatedRequestParams>, _context: RequestContext<RoleServer>) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(all()))
    }

    async fn call_tool(&self, request: CallToolRequestParams, _context: RequestContext<RoleServer>) -> Result<CallToolResponse, ErrorData> {
        if !NAMES.contains(&request.name.as_ref()) {
            return Err(ErrorData::invalid_params(format!("there is no tool named {}", request.name), None));
        }
        Ok(CallToolResponse::from(call(&self.0, &request.name, request.arguments.clone().unwrap_or_default()).await))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::peers::fake::Fake;
    use crate::state::faked;

    #[test]
    fn every_name_is_a_tool_and_no_description_breaks_a_line() {
        let all = all();
        assert_eq!(all.iter().map(|tool| tool.name.as_ref()).collect::<Vec<_>>(), NAMES);
        for tool in &all {
            let description = tool.description.as_deref().unwrap_or_default();
            assert!(!description.is_empty() && !description.contains('\n') && !description.contains("  "), "{}", tool.name);
        }
    }

    #[test]
    fn a_wait_is_an_hour_at_most_and_five_minutes_where_it_does_not_say() {
        assert_eq!(limit(None), Ok(Duration::from_secs(300)));
        assert_eq!((limit(Some(0)), limit(Some(3600))), (Ok(Duration::ZERO), Ok(Duration::from_secs(3600))));
        assert!(limit(Some(3601)).expect_err("too long").contains("3600 at most"));
    }

    fn arguments(value: Value) -> JsonObject {
        value.as_object().cloned().expect("an object")
    }

    #[test]
    fn the_tools_keep_send_and_accept() {
        tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("a runtime").block_on(async {
            let fake = Arc::new(Fake::default());
            let (Some(alice), Some(bob)) = (faked(&fake, "alice", "tools").await, faked(&fake, "bob", "tools").await) else { return };
            let said = |result: CallToolResult| serde_json::to_value(result).expect("JSON");
            // What a tool does not take is refused.
            for (name, wrong) in [
                ("set_note", json!({ "key": "plan" })),
                ("set_note", json!({ "key": "", "value": "x" })),
                ("get_note", json!({})),
                ("list_notes", json!({ "count": 0 })),
                ("list_notes", json!({ "prefix": "a/" })),
                ("send_note", json!({ "agent": "bob", "key": "plan" })),
                ("send_note", json!({ "agent": { "name": "bob" }, "key": "plan", "wait_seconds": 3601 })),
                ("send_note", json!({ "agent": { "name": "bob" }, "key": "plan", "relay": "3xK9" })),
                ("send_note", json!({ "agent": { "name": "bob" }, "key": "plan", "relay": ["not an id!"] })),
                ("request_note", json!({ "agent": { "name": "bob", "index": 1 }, "key": "plan" })),
                ("accept_transfer", json!({ "id": "0" })),
                ("accept_transfer", json!({})),
                ("reject_transfer", json!({ "id": 0, "why": "no" })),
                ("list_transfers", json!({ "all": true })),
            ] {
                assert_eq!(call(&alice, name, arguments(wrong.clone())).await.is_error, Some(true), "{name} {wrong}");
            }
            assert!(fake.told.lock().expect("the fake").is_empty());
            // Kept, read, listed.
            assert_eq!(said(call(&alice, "set_note", arguments(json!({ "key": "plan", "value": "ship on Friday" }))).await)["structuredContent"], json!({ "key": "plan", "bytes": 14, "replaced": false }));
            assert_eq!(said(call(&alice, "get_note", arguments(json!({ "key": "plan" }))).await)["structuredContent"]["value"], "ship on Friday");
            assert_eq!(said(call(&alice, "list_notes", JsonObject::new()).await)["structuredContent"]["notes"][0]["key"], "plan");
            // Sent, and accepted by the other agent with the id its message gave.
            let sending = tokio::spawn({
                let alice = alice.clone();
                async move { call(&alice, "send_note", arguments(json!({ "agent": { "name": "bob" }, "key": "plan" }))).await }
            });
            for _ in 0..400 {
                if !fake.told.lock().expect("the fake").is_empty() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert_eq!(
                fake.told.lock().expect("the fake")[0].1,
                "<Notes>\nYou have 1 transfer waiting\n</Notes>"
            );
            let listed = said(call(&bob, "list_transfers", JsonObject::new()).await)["structuredContent"]["transfers"][0].clone();
            assert_eq!((&listed["id"], &listed["type"], &listed["key"], &listed["from"], &listed["bytes"]), (&json!(0), &json!("delivery"), &json!("plan"), &json!({ "agent": { "template": "9f2c", "index": 0, "name": "alice" } }), &json!(14)));
            assert!(listed["seconds_left"].as_u64().is_some_and(|left| left <= 300));
            assert_eq!(said(call(&bob, "accept_transfer", arguments(json!({ "id": 0 }))).await)["structuredContent"]["state"], "received");
            assert_eq!(said(call(&bob, "list_transfers", JsonObject::new()).await)["structuredContent"], json!({ "transfers": [] }));
            assert_eq!(said(sending.await.expect("sent"))["structuredContent"], json!({ "key": "plan", "to": { "agent": { "template": "9f2c", "index": 1, "name": "bob" } }, "state": "delivered" }));
            let received = said(call(&bob, "get_note", arguments(json!({ "key": "plan" }))).await)["structuredContent"].clone();
            assert_eq!((&received["value"], &received["from"]["agent"]["name"]), (&json!("ship on Friday"), &json!("alice")));
            // Asked for, and handed over.
            call(&bob, "set_note", arguments(json!({ "key": "findings", "value": "the cache is cold" }))).await;
            let asking = tokio::spawn({
                let alice = alice.clone();
                async move { call(&alice, "request_note", arguments(json!({ "agent": { "template": "9f2c", "index": 1 }, "key": "findings", "wait_seconds": 60 }))).await }
            });
            for _ in 0..400 {
                if fake.told.lock().expect("the fake").len() == 2 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert_eq!(
                fake.told.lock().expect("the fake")[1].1,
                "<Notes>\nYou have 1 transfer waiting\n</Notes>"
            );
            assert_eq!(said(call(&bob, "accept_transfer", arguments(json!({ "id": 1 }))).await)["structuredContent"]["state"], "sent");
            assert_eq!(said(asking.await.expect("asked"))["structuredContent"], json!({ "key": "findings", "from": { "agent": { "template": "9f2c", "index": 1, "name": "bob" } }, "value": "the cache is cold", "bytes": 17, "state": "received" }));
            // A rejection is the call's error, and says why.
            let rejected = said(call(&alice, "send_note", arguments(json!({ "agent": { "name": "bob" }, "key": "plan" }))).await);
            assert_eq!(rejected["isError"], true);
            assert!(rejected["content"][0]["text"].as_str().expect("why").contains("already has a note under `plan`"));
            assert_eq!(said(call(&alice, "remove_note", arguments(json!({ "key": "plan" }))).await)["structuredContent"], json!({ "key": "plan", "removed": true }));
        });
    }
}
