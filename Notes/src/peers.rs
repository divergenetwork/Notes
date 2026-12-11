//! The daemon, as this tool asks of it: another agent's Notes, reached
//! at its API, and this tool's own agent, sent a message.
//!
//! The rules:
//!
//! 1. **Another agent's Notes is the same dependency template's tool,
//!    of that agent's.** This image takes no arguments, so every agent
//!    that declares it the same way declares one dependency template,
//!    whose id a Notes is told at its registration. The tool of that
//!    template that the other agent owns is its Notes, and no other
//!    tool is ever reached.
//! 2. **A transfer is one HTTP request to that tool's API**, made
//!    through the daemon, which starts the other Notes where it is not
//!    running and tells it who is calling. The answer is what became
//!    of the transfer: an [`Outcome`].
//! 3. **A transfer waits for as long as it says, and no longer.** The
//!    other Notes ends it then. This end waits a little longer, for an
//!    answer that is on its way, and then lets go of the request,
//!    which ends it there too.
//! 4. **An agent is told something by a message**, as a chat message
//!    from anyone is: one that is not running is started by it.

use std::time::Duration;

use diverge_sdk::container_proxy::inside::Client;
use diverge_sdk::daemon::endpoints::agents::message;
use diverge_sdk::daemon::endpoints::dependency_tools::api;
use diverge_sdk::daemon::{key, reference};
use diverge_sdk::shared::containers::api::request::Head;
use futures_util::StreamExt as _;
use rmcp::model::ContentBlock;
use serde::{Deserialize, Serialize};

use crate::daemon::Daemon;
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
}

/// The body of a request, as it is posted to [`REQUESTS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The note's key.
    pub key: String,
    /// How many seconds the requester waits for it to be accepted.
    pub seconds: u64,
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
/// daemon, or in a test, a fake.
#[derive(Default)]
pub struct Peers {
    /// The daemon, over the connection kept.
    daemon: Daemon,
    /// A fake, which a test plays the daemon's part through: asked in
    /// the daemon's place, where there is one.
    #[cfg(test)]
    fake: Option<std::sync::Arc<fake::Fake>>,
}

impl Peers {
    /// Make `transfer` to the Notes of the agent `to`, and wait `limit` for
    /// what becomes of it: rules 1 to 3.
    pub async fn transfer(&self, client: &Client, own: &Own, to: &reference::Agent, transfer: &Transfer, limit: Duration) -> Result<Outcome, String> {
        #[cfg(test)]
        if let Some(fake) = &self.fake {
            return fake.transfer(own, to, transfer, limit).await;
        }
        let seconds = limit.as_secs();
        let (path, body) = match transfer {
            Transfer::Delivery { key, value } => (DELIVERIES, serde_json::to_vec(&Delivery { key: key.clone(), value: value.clone(), seconds })),
            Transfer::Request { key } => (REQUESTS, serde_json::to_vec(&Request { key: key.clone(), seconds })),
        };
        let body = body.map_err(|error| format!("the transfer is not JSON: {error}"))?;
        // Rule 1. A body is passed on only where its length is stated.
        let frame = api::client::request::Frame {
            dependency: reference::Dependency { template: own.template.clone(), owner: reference::Owner::Agent(to.clone()) },
            head: Head { method: "POST".to_string(), path: path.to_string(), headers: vec![("content-type".to_string(), "application/json".to_string()), ("content-length".to_string(), body.len().to_string())] },
            relay: None,
        };
        let asked = async {
            let (mut answers, way) = self
                .daemon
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
                    Some(Ok(api::server::response::Frame::NotFound)) => return Err("that agent has no Notes this one can reach: there is no such agent, or it does not declare Notes as this agent does".to_string()),
                    Some(Ok(api::server::response::Frame::Forbidden)) => return Err("the daemon does not let this Notes reach that agent's".to_string()),
                    Some(Ok(api::server::response::Frame::NoApi)) => return Err("that agent's tool has no API, and so is no Notes".to_string()),
                    Some(Ok(api::server::response::Frame::Error(error))) => return Err(format!("the daemon could not reach that agent's Notes: {}", error.0)),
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
        // Rule 3. Let go, the request is: the daemon ends it there too.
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
            relay: None,
        };
        let answered = self
            .daemon
            .open(client, "the message", |handle| {
                let request = request.clone();
                async move { message::client::execute::execute(&handle, &request).await }
            })
            .await?;
        match answered {
            message::server::response::Frame::Delivered => Ok(()),
            other => Err(format!("the daemon did not deliver the message: {}", serde_json::to_string(&other).unwrap_or_default())),
        }
    }
}

/// The daemon's part, played by a test: every Notes it is told of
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
        /// Every Notes, by its agent.
        pub notes: Mutex<Vec<Weak<State>>>,
        /// Every agent told something, and what, in order.
        pub told: Mutex<Vec<(key::Agent, String)>>,
        /// Whether an agent cannot be told anything.
        pub deaf: Mutex<bool>,
    }

    impl Peers {
        /// What asks `fake`, and no daemon.
        pub fn of(fake: Arc<Fake>) -> Peers {
            Peers { fake: Some(fake), ..Peers::default() }
        }
    }

    impl Fake {
        /// Hand `transfer` to the Notes of `to`, as its API is.
        pub async fn transfer(&self, own: &Own, to: &reference::Agent, transfer: &Transfer, limit: Duration) -> Result<Outcome, String> {
            let notes: Vec<Arc<State>> = self.notes.lock().unwrap_or_else(PoisonError::into_inner).iter().filter_map(Weak::upgrade).collect();
            let named = |state: &&Arc<State>| {
                state.own().is_ok_and(|theirs| match to {
                    reference::Agent::Name { name } => theirs.agent.name.as_ref() == Some(name),
                    reference::Agent::TemplateIndex { template, index } => (&theirs.agent.template, theirs.agent.index) == (template, *index),
                })
            };
            let Some(theirs) = notes.iter().find(named) else { return Err("that agent has no Notes this one can reach".to_string()) };
            Ok(crate::exchange::asked(theirs, own.agent.clone(), transfer.clone(), limit).await)
        }

        /// Keep what `agent` is told.
        pub fn tell(&self, agent: &key::Agent, text: String) -> Result<(), String> {
            if *self.deaf.lock().unwrap_or_else(PoisonError::into_inner) {
                return Err("the daemon did not deliver the message".to_string());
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
    fn a_transfer_and_its_outcome_are_stated_as_json() {
        assert_eq!(serde_json::to_value(Delivery { key: "plan".to_string(), value: "ship it".to_string(), seconds: 300 }).expect("JSON"), json!({ "key": "plan", "value": "ship it", "seconds": 300 }));
        assert_eq!(serde_json::to_value(Request { key: "plan".to_string(), seconds: 60 }).expect("JSON"), json!({ "key": "plan", "seconds": 60 }));
        assert!(serde_json::from_value::<Request>(json!({ "key": "plan", "seconds": 60, "value": "x" })).is_err());
        let helper: key::Agent = serde_json::from_value(json!({ "template": "9f2c", "index": 2, "name": "helper" })).expect("an agent");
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
