//! Notes that go from one agent to another: a note sent, and a note
//! asked for.
//!
//! An agent **sends** a note of its own to another agent, or
//! **requests** one of the other agent's. Either is a *transfer*, asked
//! by one agent's Notes of the other's, and it stands until the other
//! agent accepts it or rejects it, or the time it was given runs out.
//!
//! The rules:
//!
//! 1. **A note keeps its key.** A note that is sent is kept by the
//!    agent that receives it under the key it had, and a note that is
//!    requested is kept by the agent that asked under the key it has.
//! 2. **A note from another agent never replaces one.** A delivery of
//!    a key the receiving agent has a note under is rejected at once,
//!    and a request for a key the asking agent has a note under is
//!    never made.
//! 3. **A request is for a note that is there.** One for a key the
//!    other agent has no note under is rejected at once.
//! 4. **A key a note is on its way to is reserved.** While a request
//!    is outgoing, the asking agent may not set a note under its key,
//!    make another request for it, or take a delivery of it: the note
//!    that comes would have nowhere to go.
//! 5. **The other agent is told, and decides.** Its own Notes sends it
//!    a message, [`notice`], which says only how many transfers wait
//!    on it: what they are, and who asks, it reads by listing them.
//!    Nothing is kept or handed over until it accepts, with a tool;
//!    and it may reject, with another.
//! 6. **A transfer that is not decided in its time is gone.** Nothing
//!    was kept, and nothing was handed over. So is one whose asker
//!    stopped waiting.
//! 7. **A delivery is checked again as it is accepted**, and so is a
//!    request: a key that got a note meanwhile rejects the delivery,
//!    and a note that was removed meanwhile rejects the request.
//! 8. **A transfer is in memory, and nowhere else.** Each is known by
//!    an id, which counts up from 0 for as long as the container
//!    lives.
//! 9. **At most [`MOST`] wait on one agent at once.** One more is
//!    rejected at once.
//! 10. **A transfer may be asked of an agent on another civilization**, by a
//!     route of civilizations, a `relay`. It is the same transfer. What
//!     differs is how far each side knows the other: the agent it is
//!     asked of is shown the account it came as, which its civilization
//!     attests, and the agent that asks only as the request says. See
//!     [`Party`].

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Weak};
use std::time::Duration;

use diverge_sdk::civilization::{key, reference};
use diverge_sdk::shared::relay::Relay;
use serde_json::{Value, json};
use tokio::sync::{Mutex, oneshot};
use tokio::time::Instant;

use crate::notes;
use crate::peers::{Outcome, Party, Transfer};
use crate::state::Shared;
use crate::store;

/// How many transfers wait on one agent at most: rule 9.
pub const MOST: usize = 64;

/// How many characters the reason of a rejection is at most.
pub const REASON: usize = 500;

/// A transfer another agent asked for, which this tool's agent has yet
/// to decide: rule 5.
struct Pending {
    /// Who asked for it.
    from: Party,
    /// What it is.
    transfer: Transfer,
    /// When its time runs out.
    until: Instant,
    /// Where what becomes of it is said. Closed, its asker waits no
    /// longer.
    decide: oneshot::Sender<Outcome>,
}

#[derive(Default)]
struct Inner {
    /// The transfers asked of this agent: rule 8. One whose asker waits
    /// no longer is closed, and stands no longer: rule 6.
    pending: BTreeMap<u64, Pending>,
    /// The id the next transfer is known by.
    next: u64,
    /// The keys a note is on its way to, each for as long as its
    /// [`Reserved`] is held: rule 4.
    reserved: HashMap<String, Weak<()>>,
}

/// The transfers asked of this tool's agent, and the keys reserved.
#[derive(Default)]
pub struct Exchange {
    inner: Mutex<Inner>,
}

impl Exchange {
    /// Whether a note is on its way to `key`: rule 4.
    pub async fn reserved(&self, key: &str) -> bool {
        self.inner.lock().await.reserved.get(key).is_some_and(|held| held.strong_count() > 0)
    }
}

/// A key, reserved: rule 4. Let go, it is reserved no longer.
struct Reserved {
    _held: Arc<()>,
}

/// Reserve `key`, where it is not reserved already.
async fn reserve(state: &Shared, key: &str) -> Option<Reserved> {
    let mut inner = state.exchange.inner.lock().await;
    inner.reserved.retain(|_, held| held.strong_count() > 0);
    if inner.reserved.contains_key(key) {
        return None;
    }
    let held = Arc::new(());
    inner.reserved.insert(key.to_string(), Arc::downgrade(&held));
    Some(Reserved { _held: held })
}

/// What kind a transfer is, as it is stated.
fn kind(transfer: &Transfer) -> &'static str {
    match transfer {
        Transfer::Delivery { .. } => "delivery",
        Transfer::Request { .. } => "request",
    }
}

/// What this tool's agent is sent, as a message, where another agent
/// asks a transfer of it: rule 5. It says how many wait on it,
/// `waiting`, and nothing of any of them.
pub fn notice(waiting: usize) -> String {
    match waiting {
        1 => "<Notes>\nYou have 1 transfer waiting\n</Notes>".to_string(),
        waiting => format!("<Notes>\nYou have {waiting} transfers waiting\n</Notes>"),
    }
}

/// A transfer `from` another agent, asked of this tool's: what becomes
/// of it, within `limit`. Rules 2, 3, 5, 6 and 9.
pub async fn asked(state: &Shared, from: Party, transfer: Transfer, limit: Duration) -> Outcome {
    let rejected = |why: String| Outcome::Rejected { why };
    let own = match state.own() {
        Ok(own) => own,
        Err(why) => return rejected(why),
    };
    if let Err(why) = notes::key(transfer.key()) {
        return rejected(why);
    }
    let instance = match state.store.instance(&state.client).await {
        Ok(instance) => instance,
        Err(why) => return rejected(format!("that agent's notes could not be read: {why}")),
    };
    let has = match store::has(instance, transfer.key()).await {
        Ok(has) => has,
        Err(why) => return rejected(format!("that agent's notes could not be read: {why}")),
    };
    match &transfer {
        Transfer::Delivery { key, value } => {
            if let Err(why) = notes::value(value) {
                return rejected(why);
            }
            // Rule 2.
            if has {
                return rejected(format!("that agent already has a note under `{key}`, and a note from another agent replaces none"));
            }
            // Rule 4.
            if state.exchange.reserved(key).await {
                return rejected(format!("that agent is waiting for a note under `{key}` already: it asked for one"));
            }
        }
        // Rule 3.
        Transfer::Request { key } if !has => return rejected(format!("that agent has no note under `{key}`")),
        Transfer::Request { .. } => {}
    }
    // Rule 5.
    let (decide, decided) = oneshot::channel();
    let told = {
        let mut inner = state.exchange.inner.lock().await;
        inner.pending.retain(|_, pending| !pending.decide.is_closed());
        // Rule 9.
        if inner.pending.len() >= MOST {
            return rejected(format!("{MOST} transfers wait on that agent, and no more do at once"));
        }
        let id = inner.next;
        inner.next += 1;
        inner.pending.insert(id, Pending { from, transfer, until: Instant::now() + limit, decide });
        notice(inner.pending.len())
    };
    if let Err(why) = state.peers.tell(&state.client, &own.agent, told).await {
        return rejected(format!("that agent could not be told of it: {why}"));
    }
    // Rule 6.
    match tokio::time::timeout(limit, decided).await {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(_)) | Err(_) => Outcome::Expired,
    }
}

/// The transfers that wait on this tool's agent, by id: each with what
/// it is, who asked for it, and how long is left of its time.
pub async fn list(state: &Shared) -> Value {
    let mut inner = state.exchange.inner.lock().await;
    inner.pending.retain(|_, pending| !pending.decide.is_closed());
    let now = Instant::now();
    let waiting = inner.pending.iter().map(|(id, pending)| {
        let mut stated = json!({ "id": id, "type": kind(&pending.transfer), "from": pending.from, "key": pending.transfer.key() });
        if let Transfer::Delivery { value, .. } = &pending.transfer {
            stated["bytes"] = json!(value.len());
        }
        stated["seconds_left"] = json!(pending.until.saturating_duration_since(now).as_secs());
        stated
    });
    json!({ "transfers": waiting.collect::<Vec<_>>() })
}

/// The transfer `id`, taken to be decided.
async fn take(state: &Shared, id: u64) -> Result<Pending, String> {
    let gone = || format!("no transfer has id {id}: none was asked with it, it was accepted or rejected already, or the agent that asked for it stopped waiting");
    match state.exchange.inner.lock().await.pending.remove(&id) {
        Some(pending) if !pending.decide.is_closed() => Ok(pending),
        _ => Err(gone()),
    }
}

/// Accept the transfer `id`. A delivery's note is kept under its key,
/// and a request's is handed to the agent that asked: rules 1, 2, 4
/// and 7.
pub async fn accept(state: &Shared, id: u64) -> Result<Value, String> {
    let own = state.own()?;
    let Pending { from, transfer, decide, .. } = take(state, id).await?;
    match transfer {
        Transfer::Delivery { key, value } => {
            let reject = |decide: oneshot::Sender<Outcome>, why: String| {
                let _ = decide.send(Outcome::Rejected { why });
            };
            // Rules 4 and 7: nothing else may come to the key while this does.
            let taken = format!("that agent has a note under `{key}` now, and a note from another agent replaces none");
            let Some(_reserved) = reserve(state, &key).await else {
                reject(decide, taken);
                return Err(format!("a note is on its way to `{key}` already, so the delivery was rejected and nothing was kept"));
            };
            let kept = async {
                let instance = state.store.instance(&state.client).await?;
                Ok::<_, String>((store::receive(instance, &key, &value, &from).await?, instance))
            };
            let instance = match kept.await {
                Ok((true, instance)) => instance,
                Ok((false, _)) => {
                    reject(decide, taken);
                    return Err(format!("you have a note under `{key}` now, so the delivery was rejected and nothing was kept: a note from another agent replaces none"));
                }
                Err(why) => {
                    reject(decide, format!("that agent's notes could not be written: {why}"));
                    return Err(format!("the note could not be kept, and the delivery was rejected: {why}"));
                }
            };
            // Rule 6: the sender stopped waiting as it was kept, so it is not.
            if decide.send(Outcome::Accepted { agent: own.agent.clone(), value: None }).is_err() {
                let _ = store::remove(instance, &key).await;
                return Err(format!("the agent that sent `{key}` stopped waiting, so nothing was kept"));
            }
            Ok(json!({ "id": id, "type": "delivery", "key": key, "from": from, "bytes": value.len(), "state": "received" }))
        }
        Transfer::Request { key } => {
            let read = async {
                let instance = state.store.instance(&state.client).await?;
                store::get(instance, &key).await
            };
            let note = match read.await {
                Ok(Some(note)) => note,
                // Rule 7.
                Ok(None) => {
                    let _ = decide.send(Outcome::Rejected { why: format!("that agent has no note under `{key}` any more") });
                    return Err(format!("you have no note under `{key}` any more, so the request was rejected and nothing was handed over"));
                }
                Err(why) => {
                    let _ = decide.send(Outcome::Rejected { why: format!("that agent's notes could not be read: {why}") });
                    return Err(format!("the note could not be read, and the request was rejected: {why}"));
                }
            };
            let bytes = note.value.len();
            if decide.send(Outcome::Accepted { agent: own.agent.clone(), value: Some(note.value) }).is_err() {
                return Err(format!("the agent that asked for `{key}` stopped waiting, so nothing was handed over"));
            }
            Ok(json!({ "id": id, "type": "request", "key": key, "to": from, "bytes": bytes, "state": "sent" }))
        }
    }
}

/// Reject the transfer `id`, with `reason` where one is given: nothing
/// is kept and nothing is handed over, and the agent that asked is
/// told so at once. Rule 5.
pub async fn reject(state: &Shared, id: u64, reason: Option<String>) -> Result<Value, String> {
    let reason = reason.map(|reason| reason.trim().to_string()).filter(|reason| !reason.is_empty());
    if let Some(reason) = &reason
        && reason.chars().count() > REASON
    {
        return Err(format!("a reason is at most {REASON} characters, and this one is {}", reason.chars().count()));
    }
    let Pending { from, transfer, decide, .. } = take(state, id).await?;
    let why = match &reason {
        Some(reason) => format!("that agent rejected it: {reason}"),
        None => "that agent rejected it".to_string(),
    };
    if decide.send(Outcome::Rejected { why }).is_err() {
        return Err(format!("the agent that asked for transfer {id} stopped waiting, so there was nothing to reject"));
    }
    Ok(json!({ "id": id, "type": kind(&transfer), "key": transfer.key(), "from": from, "state": "rejected" }))
}

/// Whether `to` names this tool's own agent.
fn myself(own: &key::Agent, to: &reference::Agent) -> bool {
    match to {
        reference::Agent::Name { name } => own.name.as_ref() == Some(name),
        reference::Agent::TemplateIndex { template, index } => (&own.template, own.index) == (template, *index),
    }
}

/// How a transfer that was not decided in its time is said.
fn expired(limit: Duration) -> String {
    format!("the other agent did not accept in {} seconds, and the transfer is withdrawn", limit.as_secs())
}

/// A route, where it names a civilization: one that names none is no route.
fn route(relay: Option<Relay>) -> Option<Relay> {
    relay.filter(|relay| !relay.0.is_empty())
}

/// Send the note under `key` to the agent `to`, through `relay` where
/// there is one, and wait `limit` for it to be accepted: rules 1, 2, 6
/// and 10. `notes` says which of its Notes, where it has several. The
/// note stays this agent's too.
pub async fn send(state: &Shared, to: reference::Agent, relay: Option<Relay>, notes: Option<String>, key: String, limit: Duration) -> Result<Value, String> {
    let (own, relay) = (state.own()?, route(relay));
    notes::key(&key)?;
    // On another civilization, an agent of the same name is another agent.
    if relay.is_none() && myself(&own.agent, &to) {
        return Err("a note is sent to another agent, and that is this one".to_string());
    }
    let instance = state.store.instance(&state.client).await?;
    let note = store::get(instance, &key).await?.ok_or_else(|| format!("you have no note under `{key}` to send"))?;
    match state.peers.transfer(&state.client, own, &to, relay.as_ref(), notes.as_deref(), &Transfer::Delivery { key: key.clone(), value: note.value }, limit).await? {
        Outcome::Accepted { agent, .. } => Ok(json!({ "key": key, "to": Party::reached(agent, relay), "state": "delivered" })),
        Outcome::Rejected { why } => Err(format!("the note under `{key}` was not delivered: {why}")),
        Outcome::Expired => Err(format!("the note under `{key}` was not delivered: {}", expired(limit))),
    }
}

/// Ask the agent `from`, through `relay` where there is one, for its
/// note under `key`, wait `limit` for it to accept, and keep the note
/// under that key: rules 1 to 4, 6 and 10.
pub async fn request(state: &Shared, from: reference::Agent, relay: Option<Relay>, notes: Option<String>, key: String, limit: Duration) -> Result<Value, String> {
    let (own, relay) = (state.own()?, route(relay));
    notes::key(&key)?;
    if relay.is_none() && myself(&own.agent, &from) {
        return Err("a note is requested of another agent, and that is this one".to_string());
    }
    // Rule 4, from before the key is looked at until the note is kept.
    let _reserved = reserve(state, &key).await.ok_or_else(|| format!("a note is on its way to `{key}` already: a request for it is outgoing"))?;
    let instance = state.store.instance(&state.client).await?;
    // Rule 2.
    if store::has(instance, &key).await? {
        return Err(format!("you already have a note under `{key}`, and a requested note is kept under its key: `remove_note` yours first"));
    }
    match state.peers.transfer(&state.client, own, &from, relay.as_ref(), notes.as_deref(), &Transfer::Request { key: key.clone() }, limit).await? {
        Outcome::Accepted { agent, value: Some(value) } => {
            notes::value(&value).map_err(|why| format!("the note that came for `{key}` was not kept: {why}"))?;
            let from = Party::reached(agent, relay);
            if !store::receive(instance, &key, &value, &from).await? {
                return Err(format!("the note came, and you have a note under `{key}` now, so it was not kept"));
            }
            Ok(json!({ "key": key, "from": from, "value": value, "bytes": value.len(), "state": "received" }))
        }
        Outcome::Accepted { value: None, .. } => Err(format!("the request for `{key}` was accepted, and no note came with it")),
        Outcome::Rejected { why } => Err(format!("the request for `{key}` was rejected: {why}")),
        Outcome::Expired => Err(format!("no note came for `{key}`: {}", expired(limit))),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::peers::fake::Fake;
    use crate::state::{faked, faked_of};

    const SHORT: Duration = Duration::from_millis(150);
    const LONG: Duration = Duration::from_secs(30);

    fn run(test: impl Future<Output = ()>) {
        tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("a runtime").block_on(test);
    }

    fn named(name: &str) -> reference::Agent {
        reference::Agent::Name { name: name.to_string() }
    }

    /// The `at`th thing any agent was told, once it was: whom, and what.
    async fn told(fake: &Fake, at: usize) -> (Option<String>, String) {
        for _ in 0..400 {
            if let Some((agent, text)) = fake.told.lock().await.get(at).cloned() {
                return (agent.name, text);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("nobody was told a thing number {at}");
    }

    const ONE: &str = "<Notes>\nYou have 1 transfer waiting\n</Notes>";

    async fn value(state: &Shared, key: &str) -> Option<String> {
        store::get(state.store.instance(&state.client).await.expect("the database"), key).await.expect("read").map(|note| note.value)
    }

    /// The transfers that wait on an agent, without how long is left.
    async fn waiting(state: &Shared) -> Value {
        let mut listed = list(state).await["transfers"].clone();
        for transfer in listed.as_array_mut().expect("transfers") {
            let left = transfer.as_object_mut().expect("a transfer").remove("seconds_left").and_then(|left| left.as_u64()).expect("seconds left");
            assert!(left <= LONG.as_secs());
        }
        listed
    }

    #[test]
    fn a_note_is_sent_and_kept_once_it_is_accepted() {
        run(async {
            let fake = Arc::new(Fake::default());
            let (Some(alice), Some(bob)) = (faked(&fake, "alice", "sent").await, faked(&fake, "bob", "sent").await) else { return };
            notes::set(&alice, "plan".to_string(), "ship on Friday".to_string()).await.expect("set");
            assert_eq!(waiting(&bob).await, json!([]));
            let sending = tokio::spawn({
                let alice = alice.clone();
                async move { send(&alice, named("bob"), None, None, "plan".to_string(), LONG).await }
            });
            // Rule 5: bob is told that a transfer waits, and nothing of it; and nothing is kept yet.
            assert_eq!(told(&fake, 0).await, (Some("bob".to_string()), ONE.to_string()));
            assert_eq!(value(&bob, "plan").await, None);
            // What it is, and who asks, bob reads by listing; and it waits on nobody else.
            assert_eq!(waiting(&bob).await, json!([{ "id": 0, "type": "delivery", "from": { "agent": { "template": "9f2c", "index": 0, "name": "alice" } }, "key": "plan", "bytes": 14 }]));
            assert_eq!(waiting(&alice).await, json!([]));
            // Accepted, it is kept under its key, and the sender is told.
            assert_eq!(accept(&bob, 0).await, Ok(json!({ "id": 0, "type": "delivery", "key": "plan", "from": { "agent": { "template": "9f2c", "index": 0, "name": "alice" } }, "bytes": 14, "state": "received" })));
            assert_eq!(sending.await.expect("sent"), Ok(json!({ "key": "plan", "to": { "agent": { "template": "9f2c", "index": 1, "name": "bob" } }, "state": "delivered" })));
            assert_eq!((value(&bob, "plan").await.as_deref(), value(&alice, "plan").await.as_deref()), (Some("ship on Friday"), Some("ship on Friday")));
            // Once: it waits no longer, and is neither accepted nor rejected again.
            assert_eq!(waiting(&bob).await, json!([]));
            assert!(accept(&bob, 0).await.expect_err("gone").contains("no transfer has id 0"));
            assert!(reject(&bob, 0, None).await.expect_err("gone").contains("no transfer has id 0"));
            // Rule 2: bob has a note under the key now, so a second delivery is rejected at once, and bob is told nothing.
            assert!(send(&alice, named("bob"), None, None, "plan".to_string(), LONG).await.expect_err("rejected").contains("already has a note under `plan`"));
            assert_eq!(fake.told.lock().await.len(), 1);
            // What is not there is not sent, and nobody sends to itself, or to nobody.
            assert!(send(&alice, named("bob"), None, None, "none".to_string(), LONG).await.expect_err("nothing").contains("no note under `none`"));
            assert!(send(&alice, named("alice"), None, None, "plan".to_string(), LONG).await.expect_err("itself").contains("this one"));
            assert!(send(&alice, reference::Agent::TemplateIndex { template: "9f2c".to_string(), index: 0 }, None, None, "plan".to_string(), LONG).await.is_err());
            assert!(send(&alice, named("carol"), None, None, "plan".to_string(), LONG).await.expect_err("nobody").contains("no Notes"));
        });
    }

    #[test]
    fn an_agent_with_several_notes_is_reached_at_the_one_chosen() {
        run(async {
            let fake = Arc::new(Fake::default());
            let (Some(alice), Some(first), Some(second)) = (faked_of(&fake, "alice", "several", "99cc").await, faked_of(&fake, "bob", "several", "77aa").await, faked_of(&fake, "bob", "several_too", "88bb").await) else { return };
            notes::set(&alice, "plan".to_string(), "ship on Friday".to_string()).await.expect("set");
            // None chosen, or one bob has not: the ids there are, and bob is told nothing.
            for asked in [None, Some("99cc".to_string())] {
                let why = send(&alice, named("bob"), None, asked, "plan".to_string(), LONG).await.expect_err("a choice");
                assert!(why.contains("`77aa`, `88bb`"), "{why}");
            }
            assert!(fake.told.lock().await.is_empty());
            // Chosen, and of another template than alice's: it waits there and nowhere else.
            let sending = tokio::spawn({
                let alice = alice.clone();
                async move { send(&alice, named("bob"), None, Some("88bb".to_string()), "plan".to_string(), LONG).await }
            });
            told(&fake, 0).await;
            assert_eq!(waiting(&first).await, json!([]));
            accept(&second, 0).await.expect("accepted");
            sending.await.expect("sent").expect("delivered");
            assert_eq!((value(&first, "plan").await, value(&second, "plan").await.as_deref()), (None, Some("ship on Friday")));
        });
    }

    #[test]
    fn a_note_is_requested_and_its_key_is_reserved_meanwhile() {
        run(async {
            let fake = Arc::new(Fake::default());
            let (Some(alice), Some(bob)) = (faked(&fake, "alice", "asked").await, faked(&fake, "bob", "asked").await) else { return };
            // Rule 3: a request for what is not there is rejected at once.
            assert!(request(&alice, named("bob"), None, None, "findings".to_string(), LONG).await.expect_err("rejected").contains("has no note under `findings`"));
            assert!(fake.told.lock().await.is_empty());
            notes::set(&bob, "findings".to_string(), "the cache is cold".to_string()).await.expect("set");
            let asking = tokio::spawn({
                let alice = alice.clone();
                async move { request(&alice, named("bob"), None, None, "findings".to_string(), LONG).await }
            });
            assert_eq!(told(&fake, 0).await, (Some("bob".to_string()), ONE.to_string()));
            assert_eq!(waiting(&bob).await, json!([{ "id": 0, "type": "request", "from": { "agent": { "template": "9f2c", "index": 0, "name": "alice" } }, "key": "findings" }]));
            // Rule 4: while it is outgoing, nothing else comes to the key.
            assert!(notes::set(&alice, "findings".to_string(), "mine".to_string()).await.expect_err("reserved").contains("on its way"));
            assert!(request(&alice, named("bob"), None, None, "findings".to_string(), LONG).await.expect_err("reserved").contains("a request for it is outgoing"));
            assert!(send(&bob, named("alice"), None, None, "findings".to_string(), LONG).await.expect_err("reserved").contains("is waiting for a note under `findings` already"));
            assert_eq!(fake.told.lock().await.len(), 1);
            // Accepted, the note as it is then is handed over, and kept by the one that asked.
            notes::set(&bob, "findings".to_string(), "the cache is warm".to_string()).await.expect("set");
            assert_eq!(accept(&bob, 0).await, Ok(json!({ "id": 0, "type": "request", "key": "findings", "to": { "agent": { "template": "9f2c", "index": 0, "name": "alice" } }, "bytes": 17, "state": "sent" })));
            assert_eq!(asking.await.expect("asked"), Ok(json!({ "key": "findings", "from": { "agent": { "template": "9f2c", "index": 1, "name": "bob" } }, "value": "the cache is warm", "bytes": 17, "state": "received" })));
            assert_eq!(value(&alice, "findings").await.as_deref(), Some("the cache is warm"));
            // The key is reserved no longer; and it has a note, so another request is never made.
            assert!(!alice.exchange.reserved("findings").await);
            assert!(request(&alice, named("bob"), None, None, "findings".to_string(), LONG).await.expect_err("has one").contains("you already have a note under `findings`"));
            assert_eq!(fake.told.lock().await.len(), 1);
            notes::set(&alice, "findings".to_string(), "mine".to_string()).await.expect("set");
        });
    }

    #[test]
    fn a_transfer_is_rejected_and_the_agent_that_asked_is_told_at_once() {
        run(async {
            let fake = Arc::new(Fake::default());
            let (Some(alice), Some(bob)) = (faked(&fake, "alice", "refused").await, faked(&fake, "bob", "refused").await) else { return };
            notes::set(&alice, "plan".to_string(), "ship on Friday".to_string()).await.expect("set");
            notes::set(&bob, "findings".to_string(), "the cache is cold".to_string()).await.expect("set");
            // A delivery, rejected with a reason: nothing is kept, and the sender's call says why.
            let sending = tokio::spawn({
                let alice = alice.clone();
                async move { send(&alice, named("bob"), None, None, "plan".to_string(), LONG).await }
            });
            told(&fake, 0).await;
            assert_eq!(reject(&bob, 0, Some("  I have my own plan  ".to_string())).await, Ok(json!({ "id": 0, "type": "delivery", "key": "plan", "from": { "agent": { "template": "9f2c", "index": 0, "name": "alice" } }, "state": "rejected" })));
            assert_eq!(sending.await.expect("sent"), Err("the note under `plan` was not delivered: that agent rejected it: I have my own plan".to_string()));
            assert_eq!((value(&bob, "plan").await, waiting(&bob).await), (None, json!([])));
            // A request, rejected with none: nothing is handed over, and the key is reserved no longer.
            let asking = tokio::spawn({
                let alice = alice.clone();
                async move { request(&alice, named("bob"), None, None, "findings".to_string(), LONG).await }
            });
            told(&fake, 1).await;
            assert_eq!(reject(&bob, 1, None).await.map(|rejected| rejected["state"].clone()), Ok(json!("rejected")));
            assert_eq!(asking.await.expect("asked"), Err("the request for `findings` was rejected: that agent rejected it".to_string()));
            assert_eq!(value(&alice, "findings").await, None);
            assert!(!alice.exchange.reserved("findings").await);
            // Rejected, it is gone; and a reason is only so long.
            assert!(accept(&bob, 1).await.expect_err("gone").contains("no transfer has id 1"));
            assert!(reject(&bob, 7, Some("r".repeat(REASON + 1))).await.expect_err("too long").contains("at most 500 characters"));
        });
    }

    #[test]
    fn a_transfer_not_decided_in_its_time_is_gone() {
        run(async {
            let fake = Arc::new(Fake::default());
            let (Some(alice), Some(bob)) = (faked(&fake, "alice", "late").await, faked(&fake, "bob", "late").await) else { return };
            notes::set(&alice, "plan".to_string(), "ship on Friday".to_string()).await.expect("set");
            notes::set(&bob, "findings".to_string(), "the cache is cold".to_string()).await.expect("set");
            // Rule 6, of a delivery and of a request.
            assert!(send(&alice, named("bob"), None, None, "plan".to_string(), SHORT).await.expect_err("late").contains("did not accept"));
            assert!(request(&alice, named("bob"), None, None, "findings".to_string(), SHORT).await.expect_err("late").contains("did not accept"));
            assert_eq!(fake.told.lock().await.len(), 2);
            assert_eq!(waiting(&bob).await, json!([]));
            for decided in [accept(&bob, 0).await, accept(&bob, 1).await, reject(&bob, 1, None).await] {
                assert!(decided.expect_err("gone").contains("stopped waiting"));
            }
            assert_eq!((value(&bob, "plan").await, value(&alice, "findings").await), (None, None));
            assert!(!alice.exchange.reserved("findings").await);
            // An agent that cannot be told is asked nothing.
            *fake.deaf.lock().await = true;
            assert!(send(&alice, named("bob"), None, None, "plan".to_string(), LONG).await.expect_err("untold").contains("could not be told"));
            assert!(bob.exchange.inner.lock().await.pending.iter().all(|(_, pending)| pending.decide.is_closed()));
        });
    }

    #[test]
    fn a_transfer_is_checked_again_as_it_is_accepted() {
        run(async {
            let fake = Arc::new(Fake::default());
            let (Some(alice), Some(bob)) = (faked(&fake, "alice", "again").await, faked(&fake, "bob", "again").await) else { return };
            notes::set(&alice, "plan".to_string(), "ship on Friday".to_string()).await.expect("set");
            notes::set(&bob, "findings".to_string(), "the cache is cold".to_string()).await.expect("set");
            // Rule 7: bob sets a note under the key before accepting the delivery of it.
            let sending = tokio::spawn({
                let alice = alice.clone();
                async move { send(&alice, named("bob"), None, None, "plan".to_string(), LONG).await }
            });
            told(&fake, 0).await;
            notes::set(&bob, "plan".to_string(), "ship on Monday".to_string()).await.expect("set");
            assert!(accept(&bob, 0).await.expect_err("taken").contains("the delivery was rejected and nothing was kept"));
            assert!(sending.await.expect("sent").expect_err("rejected").contains("has a note under `plan` now"));
            assert_eq!(value(&bob, "plan").await.as_deref(), Some("ship on Monday"));
            // And bob removes the note before accepting the request for it.
            let asking = tokio::spawn({
                let alice = alice.clone();
                async move { request(&alice, named("bob"), None, None, "findings".to_string(), LONG).await }
            });
            told(&fake, 1).await;
            notes::remove(&bob, "findings".to_string()).await.expect("removed");
            assert!(accept(&bob, 1).await.expect_err("removed").contains("the request was rejected and nothing was handed over"));
            assert!(asking.await.expect("asked").expect_err("rejected").contains("has no note under `findings` any more"));
            assert_eq!(value(&alice, "findings").await, None);
        });
    }

    #[test]
    fn a_transfer_through_another_civilization_says_how_far_each_side_is_known() {
        run(async {
            let fake = Arc::new(Fake::default());
            let (Some(alice), Some(bob)) = (faked(&fake, "alice", "relayed").await, faked(&fake, "bob", "relayed").await) else { return };
            let relay: Relay = serde_json::from_value(json!(["3xK9"])).expect("a route");
            let account = json!({ "issuer": "https://identity.diverge.network", "subject": "ronald.civilization-a" });
            notes::set(&alice, "plan".to_string(), "ship on Friday".to_string()).await.expect("set");
            notes::set(&bob, "findings".to_string(), "the cache is cold".to_string()).await.expect("set");
            // Rule 10: sent through another civilization, bob is shown the account it came as, and the agent as the request says.
            let sending = tokio::spawn({
                let (alice, relay) = (alice.clone(), relay.clone());
                async move { send(&alice, named("bob"), Some(relay), None, "plan".to_string(), LONG).await }
            });
            assert_eq!(told(&fake, 0).await, (Some("bob".to_string()), ONE.to_string()));
            let from = json!({ "agent": { "template": "9f2c", "index": 0, "name": "alice" }, "account": account });
            assert_eq!(waiting(&bob).await, json!([{ "id": 0, "type": "delivery", "from": from, "key": "plan", "bytes": 14 }]));
            assert_eq!(accept(&bob, 0).await.map(|accepted| accepted["from"].clone()), Ok(from.clone()));
            // The sender is told whom it reached, and by which route.
            assert_eq!(sending.await.expect("sent"), Ok(json!({ "key": "plan", "to": { "agent": { "template": "9f2c", "index": 1, "name": "bob" }, "relay": ["3xK9"] }, "state": "delivered" })));
            // And the note says where it came from, as far as that is known.
            let kept = store::get(bob.store.instance(&bob.client).await.expect("the database"), "plan").await.expect("read").expect("there");
            assert_eq!(serde_json::to_value(kept.listed.from).expect("JSON"), from);
            // Requested through another civilization, the note says the agent that answered and the route.
            let asking = tokio::spawn({
                let (alice, relay) = (alice.clone(), relay.clone());
                async move { request(&alice, named("bob"), Some(relay), None, "findings".to_string(), LONG).await }
            });
            told(&fake, 1).await;
            assert_eq!(accept(&bob, 1).await.map(|accepted| accepted["to"].clone()), Ok(from));
            let reached = json!({ "agent": { "template": "9f2c", "index": 1, "name": "bob" }, "relay": ["3xK9"] });
            assert_eq!(asking.await.expect("asked").map(|asked| asked["from"].clone()), Ok(reached.clone()));
            let kept = store::get(alice.store.instance(&alice.client).await.expect("the database"), "findings").await.expect("read").expect("there");
            assert_eq!(serde_json::to_value(kept.listed.from).expect("JSON"), reached);
            // On another civilization an agent of one's own name is another agent, and a route that names no civilization is none.
            assert!(send(&alice, named("alice"), Some(Relay(Vec::new())), None, "plan".to_string(), LONG).await.expect_err("itself").contains("this one"));
            assert!(send(&alice, named("carol"), Some(relay), None, "plan".to_string(), LONG).await.expect_err("nobody").contains("no Notes"));
        });
    }

    #[test]
    fn no_more_than_the_most_wait_on_one_agent() {
        run(async {
            let fake = Arc::new(Fake::default());
            let (Some(alice), Some(bob)) = (faked(&fake, "alice", "most").await, faked(&fake, "bob", "most").await) else { return };
            let instance = alice.store.instance(&alice.client).await.expect("the database");
            let mut sending = Vec::new();
            for at in 0..=MOST {
                store::set(instance, &format!("note/{at}"), "x").await.expect("set");
            }
            for at in 0..MOST {
                let alice = alice.clone();
                sending.push(tokio::spawn(async move { send(&alice, named("bob"), None, None, format!("note/{at}"), LONG).await }));
            }
            // Each is told with how many wait by then.
            assert_eq!(told(&fake, MOST - 1).await.1, "<Notes>\nYou have 64 transfers waiting\n</Notes>");
            assert_eq!(waiting(&bob).await.as_array().map(Vec::len), Some(MOST));
            // Rule 9.
            assert!(send(&alice, named("bob"), None, None, format!("note/{MOST}"), LONG).await.expect_err("too many").contains("64 transfers wait on that agent"));
            // One decided makes room for one.
            let first = waiting(&bob).await[0]["id"].as_u64().expect("an id");
            reject(&bob, first, None).await.expect("rejected");
            let one_more = tokio::spawn({
                let alice = alice.clone();
                async move { send(&alice, named("bob"), None, None, format!("note/{MOST}"), SHORT).await }
            });
            told(&fake, MOST).await;
            assert!(one_more.await.expect("sent").expect_err("late").contains("did not accept"));
            for sent in sending {
                sent.abort();
            }
        });
    }
}
