//! The civilization, as this tool asks of it: another agent's Notes, reached
//! at its API, and this tool's own agent, sent a message.
//!
//! The rules:
//!
//! 1. **Another agent's Notes is a tool that agent has, of this image**,
//!    by digest, whatever its template: the agent's tools are listed to
//!    find it. An agent may have several, each with notes of its own: the
//!    transfer then says which, by its template's id, and one that does
//!    not is refused with the ids there are. No other tool is ever
//!    reached. See [`chosen`].
//! 2. **A transfer is one HTTP request to that tool's API**, made
//!    through the civilization, which starts the other Notes where it is not
//!    running and tells it who is calling. The answer is what became
//!    of the transfer: an [`Outcome`].
//! 3. **A transfer waits for as long as it says, and no longer.** The
//!    other Notes ends it then. This end waits a little longer, for an
//!    answer that is on its way, and then lets go of the request,
//!    which ends it there too.
//! 4. **An agent is told something by a message**, as a chat message
//!    from anyone is: one that is not running is started by it.
//! 5. **A transfer may go through other civilizations.** With a `relay`, the
//!    request is the same, and the civilization passes it on: the other
//!    agent's Notes is then looked for, and reached,
//!    on the civilization at the end of the route. That civilization serves the
//!    request as the account its neighbour's record names, so the
//!    other Notes is told an account calls, and not which agent's
//!    Notes: who asks is then only what the request says. See
//!    [`Party`].
//! 6. **Each request says why it is made**, and one that is refused is
//!    not made again.

use std::time::Duration;

use diverge_sdk::container_proxy::inside::Client;
use diverge_sdk::civilization::endpoints::agents::message;
use diverge_sdk::civilization::endpoints::tools::{api, list};
use diverge_sdk::civilization::{key, reference};
use diverge_sdk::shared::Identity;
use diverge_sdk::shared::containers::api::request::Head;
use diverge_sdk::shared::relay::Relay;
use futures_util::StreamExt as _;
use rmcp::model::ContentBlock;
use serde::{Deserialize, Serialize};

use crate::civilization::Civilization;
use crate::state::Own;

/// Where a delivery is asked, in a Notes' API.
pub const DELIVERIES: &str = "/api/deliveries";

/// Where a request is made, in a Notes' API.
pub const REQUESTS: &str = "/api/requests";

/// How much longer than a transfer says this end waits for its answer:
/// rule 3.
const GRACE: Duration = Duration::from_secs(15);

/// How many bytes of an answer are read at most.
const ANSWER: usize = 1024 * 1024;

/// Who a transfer or a note came from, or went to: an agent, and how
/// far that is known.
///
/// - **`agent` alone**: an agent of this civilization's. Of a transfer that
///   came, it is who the civilization attests.
/// - **With `account`**: a transfer that came through another civilization,
///   as that account, which this civilization attests. The `agent` is then
///   only what the request says, and is absent where it says none.
/// - **With `relay`**: an agent on another civilization, which this agent
///   reached by that route. The `agent` is then what its Notes
///   answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Party {
    /// The agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<key::Agent>,
    /// The account a transfer came as, from another civilization.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<Identity>,
    /// The civilizations the agent was reached through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<Relay>,
}

impl Party {
    /// An agent of this civilization's.
    pub fn agent(agent: key::Agent) -> Party {
        Party { agent: Some(agent), account: None, relay: None }
    }

    /// An agent reached through `relay`, where there is one.
    pub fn reached(agent: key::Agent, relay: Option<Relay>) -> Party {
        Party { agent: Some(agent), account: None, relay }
    }
}

/// What one agent's Notes asks of another's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Transfer {
    /// A note of its agent's, to be kept under the same key.
    Delivery {
        /// The note's key.
        key: String,
        /// The note's value.
        value: String,
    },
    /// A request for a note of the other agent's.
    Request {
        /// The note's key.
        key: String,
    },
}

impl Transfer {
    /// The key the transfer is about.
    pub fn key(&self) -> &str {
        match self {
            Transfer::Delivery { key, .. } | Transfer::Request { key } => key,
        }
    }
}

/// The body of a delivery, as it is posted to [`DELIVERIES`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delivery {
    /// The note's key.
    pub key: String,
    /// The note's value.
    pub value: String,
    /// How many seconds the sender waits for it to be accepted.
    pub seconds: u64,
    /// The agent that sends, as its Notes says. It is read only where
    /// the civilization does not attest that Notes: rule 5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<key::Agent>,
}

/// The body of a request, as it is posted to [`REQUESTS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The note's key.
    pub key: String,
    /// How many seconds the requester waits for it to be accepted.
    pub seconds: u64,
    /// The agent that asks, as its Notes says. It is read only where
    /// the civilization does not attest that Notes: rule 5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<key::Agent>,
}

/// What became of a transfer: the answer to it, as JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Outcome {
    /// The other agent accepted it.
    Accepted {
        /// The agent that accepted.
        agent: key::Agent,
        /// The note's value, where the transfer was a request for it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<String>,
    },
    /// It was refused, and why: by the other Notes, at once, or when
    /// its agent came to accept it.
    Rejected {
        /// Why.
        why: String,
    },
    /// The other agent did not accept it in the time it had.
    Expired,
}

/// What reaches other agents' Notes and this tool's own agent: the
/// civilization, or in a test, a fake.
#[derive(Default)]
pub struct Peers {
    /// The civilization, over the connection kept.
    civilization: Civilization,
    /// A fake, which a test plays the civilization's part through: asked in
    /// the civilization's place, where there is one.
    #[cfg(test)]
    fake: Option<std::sync::Arc<fake::Fake>>,
}

/// Why Notes messages its agent: rule 6.
const TELLING: &str = "Telling the agent that other agents are sending it notes, or asking it for some, in Notes";

/// Why Notes lists an agent's tools: rule 6.
const FINDING: &str = "Finding the Notes of an agent that this Notes' agent sends a note to, or asks for one";

/// The ids `found`, as an agent is told them.
fn stated(found: &[String]) -> String {
    found.iter().map(|id| format!("`{id}`")).collect::<Vec<_>>().join(", ")
}

/// Which of the Notes `found` a transfer reaches, each by its template's
/// id: the one `asked` for, or the only one. Rule 1.
fn chosen(found: &[String], asked: Option<&str>) -> Result<String, String> {
    match (found, asked) {
        ([], _) => Err("that agent has no Notes this one can reach: there is no such agent, or it has no Notes of the same image as this agent's".to_string()),
        (_, Some(asked)) if found.iter().any(|id| id == asked) => Ok(asked.to_string()),
        (_, Some(asked)) => Err(format!("that agent has no Notes of the template `{asked}` this one can reach. `notes_template` is one of: {}", stated(found))),
        ([only], None) => Ok(only.clone()),
        (_, None) => Err(format!("that agent has {} Notes, each with notes of its own: choose one with `notes_template`. Oldest first, they are: {}", found.len(), stated(found))),
    }
}

/// Why Notes reaches another agent's: rule 6.
fn asking(transfer: &Transfer) -> &'static str {
    match transfer {
        Transfer::Delivery { .. } => "Sending another agent a note, as this Notes' agent asked",
        Transfer::Request { .. } => "Asking another agent for a note, as this Notes' agent asked",
    }
}

impl Peers {
    /// The Notes of the agent `to`, through `relay` where there is one,
    /// that a transfer reaches: rules 1 and 5.
    async fn find(&self, client: &Client, own: &Own, to: &reference::Agent, relay: Option<&Relay>, notes: Option<&str>) -> Result<reference::Tool, String> {
        use list::server::response::Frame;
        let request = list::client::request::Frame {
            justification: Some(FINDING.to_string()),
            relay: relay.cloned(),
            // One it has, by its template or attached: a detached tool is had by nobody.
            filter: list::client::request::Filter { owners: vec![reference::Owner::Agent(to.clone())], attached: Some(true), ..Default::default() },
            arguments: false,
            count: None,
        };
        let (mut tools, cancel) = self
            .civilization
            .open(client, "which Notes the other agent has", |handle| {
                let request = request.clone();
                async move { list::client::execute::execute(&handle, &request).await }
            })
            .await?;
        let mut found = Vec::new();
        let listed = loop {
            match tools.next().await {
                Some(Ok(Frame::Added(tool))) => {
                    if let (true, key::Owner::Agent(agent)) = (tool.template.image.digest == own.image, tool.owner) {
                        found.push((tool.id, agent));
                    }
                }
                Some(Ok(Frame::Listed)) => break Ok(()),
                Some(Ok(Frame::Changed(_) | Frame::Removed(_))) => {}
                Some(Ok(Frame::Unauthorized)) => break Err("this Notes is not authorized to list that agent's tools, to find its Notes".to_string()),
                Some(Ok(Frame::UnauthorizedWithMessage(why))) => break Err(format!("this Notes is not authorized to list that agent's tools, to find its Notes: {why}")),
                Some(Ok(Frame::UnauthorizedWithError(error))) => break Err(format!("whether this Notes may list that agent's tools could not be asked of the authorizer: {}", error.0)),
                Some(Ok(Frame::Error(error))) => break Err(format!("that agent's Notes could not be found: {}", error.0)),
                Some(Err(error)) => break Err(format!("the list of that agent's tools was cut short: {error}")),
                None => break Err("the list of that agent's tools ended before it was whole".to_string()),
            }
        };
        let _ = cancel.cancel().await;
        listed?;
        let ids: Vec<String> = found.iter().map(|(id, _)| id.clone()).collect();
        let template = chosen(&ids, notes)?;
        // Its agent, once and for all: a name may be another agent's by the next request.
        let agent = found.into_iter().find_map(|(id, agent)| (id == template).then_some(agent)).ok_or("that agent has no Notes this one can reach")?;
        Ok(reference::Tool { template, owner: reference::Owner::Agent(reference::Agent::TemplateIndex { template: agent.template, index: agent.index }) })
    }

    /// Ask `transfer` of the Notes of the agent `to`, through `relay`
    /// where there is one, and wait `limit` for what becomes of it:
    /// rules 1 to 3 and 5. `notes` says which, by its template's id,
    /// where that agent has several.
    pub async fn transfer(&self, client: &Client, own: &Own, to: &reference::Agent, relay: Option<&Relay>, notes: Option<&str>, transfer: &Transfer, limit: Duration) -> Result<Outcome, String> {
        #[cfg(test)]
        if let Some(fake) = &self.fake {
            return fake.transfer(own, to, relay, notes, transfer, limit).await;
        }
        let (seconds, from) = (limit.as_secs(), Some(own.agent.clone()));
        let (path, body) = match transfer {
            Transfer::Delivery { key, value } => (DELIVERIES, serde_json::to_vec(&Delivery { key: key.clone(), value: value.clone(), seconds, from })),
            Transfer::Request { key } => (REQUESTS, serde_json::to_vec(&Request { key: key.clone(), seconds, from })),
        };
        let body = body.map_err(|error| format!("the transfer is not JSON: {error}"))?;
        // A body is passed on only where its length is stated.
        let head = Head { method: "POST".to_string(), path: path.to_string(), headers: vec![("content-type".to_string(), "application/json".to_string()), ("content-length".to_string(), body.len().to_string())] };
        let asked = async {
            let frame = api::client::request::Frame {
                // Rule 1.
                tool: self.find(client, own, to, relay, notes).await?,
                head,
                // Rule 6.
                justification: Some(asking(transfer).to_string()),
                // Rule 5.
                relay: relay.cloned(),
            };
            let (mut answers, way) = self
                .civilization
                .open(client, "the other agent's Notes", |handle| {
                    let frame = frame.clone();
                    async move { api::client::execute::execute(&handle, &frame).await }
                })
                .await?;
            way.body(&body).await.map_err(|error| format!("the transfer could not be sent: {error}"))?;
            way.end().await.map_err(|error| format!("the transfer could not be sent: {error}"))?;
            let (mut status, mut answer) = (None, Vec::new());
            loop {
                match answers.next().await {
                    Some(Ok(api::server::response::Frame::Head(head))) => status = Some(head.status),
                    Some(Ok(api::server::response::Frame::Body(bytes))) => {
                        if answer.len() + bytes.len() > ANSWER {
                            return Err("the other agent's Notes answered more than an answer is".to_string());
                        }
                        answer.extend_from_slice(&bytes);
                    }
                    Some(Ok(api::server::response::Frame::NotFound)) => return Err("that agent has the Notes chosen no longer".to_string()),
                    Some(Ok(api::server::response::Frame::Unauthorized)) => return Err("this Notes is not authorized to reach that agent's".to_string()),
                    Some(Ok(api::server::response::Frame::UnauthorizedWithMessage(why))) => return Err(format!("this Notes is not authorized to reach that agent's: {why}")),
                    Some(Ok(api::server::response::Frame::UnauthorizedWithError(error))) => return Err(format!("whether this Notes may reach that agent's could not be asked of the authorizer: {}", error.0)),
                    Some(Ok(api::server::response::Frame::NoApi)) => return Err("that agent's tool has no API, and so is no Notes".to_string()),
                    Some(Ok(api::server::response::Frame::Error(error))) => return Err(format!("the civilization could not reach that agent's Notes: {}", error.0)),
                    Some(Err(error)) => return Err(format!("the answer of that agent's Notes was cut short: {error}")),
                    None => break,
                }
            }
            match status {
                Some(200) => serde_json::from_slice::<Outcome>(&answer).map_err(|error| format!("that agent's Notes answered what is no outcome: {error}")),
                Some(status) => Err(format!("that agent's Notes answered {status}: {}", String::from_utf8_lossy(&answer))),
                None => Err("that agent's Notes ended its answer before it began".to_string()),
            }
        };
        // Rule 3. Let go, the request is: the civilization ends it there too.
        match tokio::time::timeout(limit + GRACE, asked).await {
            Ok(outcome) => outcome,
            Err(_) => Ok(Outcome::Expired),
        }
    }

    /// Tell `agent` the `text`, as a message to it: rule 4.
    pub async fn tell(&self, client: &Client, agent: &key::Agent, text: String) -> Result<(), String> {
        #[cfg(test)]
        if let Some(fake) = &self.fake {
            return fake.tell(agent, text);
        }
        let request = message::client::request::Frame {
            agent: reference::Agent::TemplateIndex { template: agent.template.clone(), index: agent.index },
            message: message::client::request::Message::Chat { content: vec![ContentBlock::text(text)] },
            watch: None,
            justification: Some(TELLING.to_string()),
            relay: None,
        };
        let answered = self
            .civilization
            .open(client, "the message", |handle| {
                let request = request.clone();
                async move { message::client::execute::execute(&handle, &request).await }
            })
            .await?;
        match answered {
            message::server::response::Frame::Delivered => Ok(()),
            other => Err(format!("the civilization did not deliver the message: {}", serde_json::to_string(&other).unwrap_or_default())),
        }
    }
}

/// The civilization's part, played by a test: every Notes it is told of
/// reaches every other, in this process, and what each agent is told
/// is kept.
#[cfg(test)]
pub mod fake {
    use std::sync::{Arc, Mutex, PoisonError, Weak};

    use super::*;
    use crate::state::State;

    /// The Notes there are, and what their agents were told.
    #[derive(Default)]
    pub struct Fake {
        /// Every Notes, with its template's id, oldest first.
        pub notes: Mutex<Vec<(String, Weak<State>)>>,
        /// Every agent told something, and what, in order.
        pub told: Mutex<Vec<(key::Agent, String)>>,
        /// Whether an agent cannot be told anything.
        pub deaf: Mutex<bool>,
    }

    impl Peers {
        /// What asks `fake`, and no civilization.
        pub fn of(fake: Arc<Fake>) -> Peers {
            Peers { fake: Some(fake), ..Peers::default() }
        }
    }

    impl Fake {
        /// The account every transfer that goes through another
        /// civilization comes as.
        pub fn account() -> Identity {
            Identity { issuer: "https://identity.diverge.network".to_string(), subject: "ronald.civilization-a".to_string() }
        }

        /// Hand `transfer` to the Notes of `to`, as its API is: as its
        /// agent's Notes, or through a `relay`, as an account.
        pub async fn transfer(&self, own: &Own, to: &reference::Agent, relay: Option<&Relay>, asked: Option<&str>, transfer: &Transfer, limit: Duration) -> Result<Outcome, String> {
            let notes: Vec<(String, Arc<State>)> = self.notes.lock().unwrap_or_else(PoisonError::into_inner).iter().filter_map(|(template, state)| Some((template.clone(), state.upgrade()?))).collect();
            let named = |(_, state): &&(String, Arc<State>)| {
                state.own().is_ok_and(|theirs| theirs.image == own.image && match to {
                    reference::Agent::Name { name } => theirs.agent.name.as_ref() == Some(name),
                    reference::Agent::TemplateIndex { template, index } => (&theirs.agent.template, theirs.agent.index) == (template, *index),
                })
            };
            let found: Vec<_> = notes.iter().filter(named).collect();
            let template = chosen(&found.iter().map(|(template, _)| template.clone()).collect::<Vec<_>>(), asked)?;
            let (_, theirs) = found.into_iter().find(|(id, _)| *id == template).expect("the chosen");
            let from = match relay {
                Some(_) => Party { agent: Some(own.agent.clone()), account: Some(Fake::account()), relay: None },
                None => Party::agent(own.agent.clone()),
            };
            Ok(crate::exchange::asked(theirs, from, transfer.clone(), limit).await)
        }

        /// Keep what `agent` is told.
        pub fn tell(&self, agent: &key::Agent, text: String) -> Result<(), String> {
            if *self.deaf.lock().unwrap_or_else(PoisonError::into_inner) {
                return Err("the civilization did not deliver the message".to_string());
            }
            self.told.lock().unwrap_or_else(PoisonError::into_inner).push((agent.clone(), text));
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_notes_is_the_only_one_or_the_one_chosen() {
        let (one, two) = (["77aa".to_string()], ["77aa".to_string(), "88bb".to_string()]);
        assert_eq!((chosen(&one, None), chosen(&one, Some("77aa"))), (Ok("77aa".to_string()), Ok("77aa".to_string())));
        assert_eq!(chosen(&two, Some("88bb")), Ok("88bb".to_string()));
        // Several, and none chosen, or one that is not there: the error lists them.
        for asked in [None, Some("99cc")] {
            let why = chosen(&two, asked).expect_err("a choice");
            assert!(why.contains("`notes_template`") && why.contains("`77aa`, `88bb`"), "{why}");
        }
        assert!(chosen(&[], None).expect_err("none").contains("no Notes") && chosen(&[], Some("77aa")).is_err());
    }

    #[test]
    fn a_transfer_and_its_outcome_are_stated_as_json() {
        let helper: key::Agent = serde_json::from_value(json!({ "template": "9f2c", "index": 2, "name": "helper" })).expect("an agent");
        assert_eq!(serde_json::to_value(Delivery { key: "plan".to_string(), value: "ship it".to_string(), seconds: 300, from: None }).expect("JSON"), json!({ "key": "plan", "value": "ship it", "seconds": 300 }));
        assert_eq!(serde_json::to_value(Request { key: "plan".to_string(), seconds: 60, from: Some(helper.clone()) }).expect("JSON"), json!({ "key": "plan", "seconds": 60, "from": { "template": "9f2c", "index": 2, "name": "helper" } }));
        assert!(serde_json::from_value::<Request>(json!({ "key": "plan", "seconds": 60, "value": "x" })).is_err());
        // Who a note came from, in each of the three ways it is known.
        let relay: Relay = serde_json::from_value(json!(["3xK9"])).expect("a route");
        assert_eq!(serde_json::to_value(Party::agent(helper.clone())).expect("JSON"), json!({ "agent": { "template": "9f2c", "index": 2, "name": "helper" } }));
        assert_eq!(serde_json::to_value(Party::reached(helper.clone(), Some(relay))).expect("JSON"), json!({ "agent": { "template": "9f2c", "index": 2, "name": "helper" }, "relay": ["3xK9"] }));
        assert_eq!(
            serde_json::to_value(Party { agent: None, account: Some(fake::Fake::account()), relay: None }).expect("JSON"),
            json!({ "account": { "issuer": "https://identity.diverge.network", "subject": "ronald.civilization-a" } })
        );
        for (outcome, stated) in [
            (Outcome::Accepted { agent: helper.clone(), value: None }, json!({ "outcome": "accepted", "agent": { "template": "9f2c", "index": 2, "name": "helper" } })),
            (Outcome::Accepted { agent: helper, value: Some("ship it".to_string()) }, json!({ "outcome": "accepted", "agent": { "template": "9f2c", "index": 2, "name": "helper" }, "value": "ship it" })),
            (Outcome::Rejected { why: "no".to_string() }, json!({ "outcome": "rejected", "why": "no" })),
            (Outcome::Expired, json!({ "outcome": "expired" })),
        ] {
            assert_eq!(serde_json::to_value(&outcome).expect("JSON"), stated);
            assert_eq!(serde_json::from_value::<Outcome>(stated).expect("an outcome"), outcome);
        }
    }
}
