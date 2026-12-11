//! Notes that go from one agent to another: a note sent, and a note
//! asked for.
//!
//! An agent **sends** a note of its own to another agent, or
//! **requests** one of the other agent's. Either is an *offer*, made by
//! one agent's Notes to the other's, and it stands until the other
//! agent accepts it, or the time it was given runs out.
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
//!    a message, [`notice`], which says who offers what and carries no
//!    value. Nothing is kept or handed over until it accepts, with a
//!    tool.
//! 6. **An offer that is not accepted in its time is gone.** Nothing
//!    was kept, and nothing was handed over. So is one whose maker
//!    stopped waiting.
//! 7. **A delivery is checked again as it is accepted**, and so is a
//!    request: a key that got a note meanwhile rejects the delivery,
//!    and a note that was removed meanwhile rejects the request.
//! 8. **An offer is in memory, and nowhere else.** Each is known by an
//!    id, which counts up from 0 for as long as the container lives.

use std::collections::{BTreeMap, HashSet};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use diverge_sdk::daemon::{key, reference};
use serde_json::{Value, json};
use tokio::sync::oneshot;

use crate::notes;
use crate::peers::{Offer, Outcome};
use crate::state::Shared;
use crate::store;

/// An offer another agent made, which this tool's agent has yet to
/// accept: rule 5.
struct Pending {
    /// The agent that made it.
    from: key::Agent,
    /// What it offers.
    offer: Offer,
    /// Where what becomes of it is said. Closed, its maker waits no
    /// longer.
    decide: oneshot::Sender<Outcome>,
}

#[derive(Default)]
struct Inner {
    /// The offers made to this agent: rule 8.
    pending: BTreeMap<u64, Pending>,
    /// The id the next offer is known by.
    next: u64,
    /// The keys a note is on its way to: rule 4.
    reserved: HashSet<String>,
}

/// The offers made to this tool's agent, and the keys reserved.
#[derive(Default)]
pub struct Exchange {
    inner: Mutex<Inner>,
}

impl Exchange {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether a note is on its way to `key`: rule 4.
    pub fn reserved(&self, key: &str) -> bool {
        self.lock().reserved.contains(key)
    }
}

/// A key, reserved: rule 4. Let go, it is reserved no longer.
struct Reserved {
    state: Shared,
    key: String,
}

impl Drop for Reserved {
    fn drop(&mut self) {
        self.state.exchange.lock().reserved.remove(&self.key);
    }
}

/// Reserve `key`, where it is not reserved already.
fn reserve(state: &Shared, key: &str) -> Option<Reserved> {
    state.exchange.lock().reserved.insert(key.to_string()).then(|| Reserved { state: state.clone(), key: key.to_string() })
}

/// An offer made to this agent, standing. Let go, it stands no longer:
/// rule 6.
struct Standing {
    state: Shared,
    id: u64,
}

impl Drop for Standing {
    fn drop(&mut self) {
        self.state.exchange.lock().pending.remove(&self.id);
    }
}

/// What this tool's agent is sent, as a message, where another agent
/// makes it an offer: rule 5. It says the offer and not the value.
pub fn notice(id: u64, from: &key::Agent, offer: &Offer, limit: Duration) -> String {
    let said = match offer {
        Offer::Delivery { key, value } => json!({ "type": "delivery", "id": id, "from": from, "key": key, "bytes": value.len(), "seconds": limit.as_secs(), "accept_with": "accept_delivery" }),
        Offer::Request { key } => json!({ "type": "request", "id": id, "from": from, "key": key, "seconds": limit.as_secs(), "accept_with": "accept_request" }),
    };
    format!("<Notes>\n{said}\n</Notes>")
}

/// An offer `from` another agent, made to this tool's: what becomes of
/// it, within `limit`. Rules 2, 3, 5 and 6.
pub async fn offered(state: &Shared, from: key::Agent, offer: Offer, limit: Duration) -> Outcome {
    let rejected = |why: String| Outcome::Rejected { why };
    let own = match state.own() {
        Ok(own) => own,
        Err(why) => return rejected(why),
    };
    if let Err(why) = notes::key(offer.key()) {
        return rejected(why);
    }
    let instance = match state.store.instance(&state.client).await {
        Ok(instance) => instance,
        Err(why) => return rejected(format!("that agent's notes could not be read: {why}")),
    };
    let has = match store::has(instance, offer.key()).await {
        Ok(has) => has,
        Err(why) => return rejected(format!("that agent's notes could not be read: {why}")),
    };
    match &offer {
        Offer::Delivery { key, value } => {
            if let Err(why) = notes::value(value) {
                return rejected(why);
            }
            // Rule 2.
            if has {
                return rejected(format!("that agent already has a note under `{key}`, and a note from another agent replaces none"));
            }
            // Rule 4.
            if state.exchange.reserved(key) {
                return rejected(format!("that agent is waiting for a note under `{key}` already: it asked for one"));
            }
        }
        // Rule 3.
        Offer::Request { key } if !has => return rejected(format!("that agent has no note under `{key}`")),
        Offer::Request { .. } => {}
    }
    // Rule 5.
    let (decide, decided) = oneshot::channel();
    let (id, told) = {
        let mut inner = state.exchange.lock();
        let id = inner.next;
        inner.next += 1;
        let told = notice(id, &from, &offer, limit);
        inner.pending.insert(id, Pending { from, offer, decide });
        (id, told)
    };
    let _standing = Standing { state: state.clone(), id };
    if let Err(why) = state.peers.tell(&state.client, &own.agent, told).await {
        return rejected(format!("that agent could not be told of it: {why}"));
    }
    // Rule 6.
    match tokio::time::timeout(limit, decided).await {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(_)) | Err(_) => Outcome::Expired,
    }
}

/// The offer `id`, taken to be decided, where it is a delivery or is a
/// request as `delivery` says.
fn take(state: &Shared, id: u64, delivery: bool) -> Result<Pending, String> {
    let mut inner = state.exchange.lock();
    let gone = || format!("no offer has id {id}: none was made with it, it was accepted already, or the agent that made it stopped waiting");
    match inner.pending.get(&id) {
        None => Err(gone()),
        Some(pending) if pending.decide.is_closed() => {
            inner.pending.remove(&id);
            Err(gone())
        }
        Some(Pending { offer: Offer::Delivery { .. }, .. }) if !delivery => Err(format!("offer {id} is a delivery, not a request: `accept_delivery` accepts it")),
        Some(Pending { offer: Offer::Request { .. }, .. }) if delivery => Err(format!("offer {id} is a request, not a delivery: `accept_request` accepts it")),
        Some(_) => inner.pending.remove(&id).ok_or_else(gone),
    }
}

/// Accept the delivery `id`: the note is kept under its key. Rules 1,
/// 2, 4 and 7.
pub async fn accept_delivery(state: &Shared, id: u64) -> Result<Value, String> {
    let own = state.own()?;
    let Pending { from, offer, decide } = take(state, id, true)?;
    let Offer::Delivery { key, value } = offer else { return Err(format!("offer {id} is not a delivery")) };
    let reject = |decide: oneshot::Sender<Outcome>, why: String| {
        let _ = decide.send(Outcome::Rejected { why });
    };
    // Rules 4 and 7: nothing else may come to the key while this does.
    let taken = format!("that agent has a note under `{key}` now, and a note from another agent replaces none");
    let Some(_reserved) = reserve(state, &key) else {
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
    Ok(json!({ "key": key, "from": from, "bytes": value.len(), "state": "received" }))
}

/// Accept the request `id`: the note under its key is handed to the
/// agent that asked. Rules 1 and 7.
pub async fn accept_request(state: &Shared, id: u64) -> Result<Value, String> {
    let own = state.own()?;
    let Pending { from, offer, decide } = take(state, id, false)?;
    let Offer::Request { key } = offer else { return Err(format!("offer {id} is not a request")) };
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
    Ok(json!({ "key": key, "to": from, "bytes": bytes, "state": "sent" }))
}

/// Whether `to` names this tool's own agent.
fn myself(own: &key::Agent, to: &reference::Agent) -> bool {
    match to {
        reference::Agent::Name { name } => own.name.as_ref() == Some(name),
        reference::Agent::TemplateIndex { template, index } => (&own.template, own.index) == (template, *index),
    }
}

/// How an offer that was not accepted in its time is said.
fn expired(limit: Duration) -> String {
    format!("the other agent did not accept in {} seconds, and the offer is withdrawn", limit.as_secs())
}

/// Send the note under `key` to the agent `to`, and wait `limit` for it
/// to be accepted: rules 1, 2 and 6. The note stays this agent's too.
pub async fn send(state: &Shared, to: reference::Agent, key: String, limit: Duration) -> Result<Value, String> {
    let own = state.own()?;
    notes::key(&key)?;
    if myself(&own.agent, &to) {
        return Err("a note is sent to another agent, and that is this one".to_string());
    }
    let instance = state.store.instance(&state.client).await?;
    let note = store::get(instance, &key).await?.ok_or_else(|| format!("you have no note under `{key}` to send"))?;
    match state.peers.offer(&state.client, own, &to, &Offer::Delivery { key: key.clone(), value: note.value }, limit).await? {
        Outcome::Accepted { agent, .. } => Ok(json!({ "key": key, "to": agent, "state": "delivered" })),
        Outcome::Rejected { why } => Err(format!("the note under `{key}` was not delivered: {why}")),
        Outcome::Expired => Err(format!("the note under `{key}` was not delivered: {}", expired(limit))),
    }
}

/// Ask the agent `from` for its note under `key`, wait `limit` for it
/// to accept, and keep the note under that key: rules 1 to 4 and 6.
pub async fn request(state: &Shared, from: reference::Agent, key: String, limit: Duration) -> Result<Value, String> {
    let own = state.own()?;
    notes::key(&key)?;
    if myself(&own.agent, &from) {
        return Err("a note is requested of another agent, and that is this one".to_string());
    }
    // Rule 4, from before the key is looked at until the note is kept.
    let _reserved = reserve(state, &key).ok_or_else(|| format!("a note is on its way to `{key}` already: a request for it is outgoing"))?;
    let instance = state.store.instance(&state.client).await?;
    // Rule 2.
    if store::has(instance, &key).await? {
        return Err(format!("you already have a note under `{key}`, and a requested note is kept under its key: `remove_note` yours first"));
    }
    match state.peers.offer(&state.client, own, &from, &Offer::Request { key: key.clone() }, limit).await? {
        Outcome::Accepted { agent, value: Some(value) } => {
            notes::value(&value).map_err(|why| format!("the note that came for `{key}` was not kept: {why}"))?;
            if !store::receive(instance, &key, &value, &agent).await? {
                return Err(format!("the note came, and you have a note under `{key}` now, so it was not kept"));
            }
            Ok(json!({ "key": key, "from": agent, "value": value, "bytes": value.len(), "state": "received" }))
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
    use crate::state::faked;

    const SHORT: Duration = Duration::from_millis(150);
    const LONG: Duration = Duration::from_secs(30);

    fn run(test: impl Future<Output = ()>) {
        tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("a runtime").block_on(test);
    }

    fn named(name: &str) -> reference::Agent {
        reference::Agent::Name { name: name.to_string() }
    }

    /// The `at`th thing any agent was told, once it was: whom, and the
    /// JSON between the tags.
    async fn told(fake: &Fake, at: usize) -> (key::Agent, Value) {
        for _ in 0..400 {
            if let Some((agent, text)) = fake.told.lock().expect("the fake").get(at).cloned() {
                let said = text.strip_prefix("<Notes>\n").and_then(|text| text.strip_suffix("\n</Notes>")).expect("the tags, each on a line of its own");
                assert!(!said.contains('\n'));
                return (agent, serde_json::from_str(said).expect("JSON"));
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("nobody was told a thing number {at}");
    }

    async fn value(state: &Shared, key: &str) -> Option<String> {
        store::get(state.store.instance(&state.client).await.expect("the database"), key).await.expect("read").map(|note| note.value)
    }

    #[test]
    fn a_note_is_sent_and_kept_once_it_is_accepted() {
        run(async {
            let fake = Arc::new(Fake::default());
            let (Some(alice), Some(bob)) = (faked(&fake, "alice", "sent").await, faked(&fake, "bob", "sent").await) else { return };
            notes::set(&alice, "plan".to_string(), "ship on Friday".to_string()).await.expect("set");
            let sending = tokio::spawn({
                let alice = alice.clone();
                async move { send(&alice, named("bob"), "plan".to_string(), LONG).await }
            });
            // Rule 5: bob is told who offers what, and not the value; and nothing is kept yet.
            let (agent, said) = told(&fake, 0).await;
            assert_eq!(agent.name.as_deref(), Some("bob"));
            assert_eq!(said, json!({ "type": "delivery", "id": 0, "from": { "template": "9f2c", "index": 0, "name": "alice" }, "key": "plan", "bytes": 14, "seconds": 30, "accept_with": "accept_delivery" }));
            assert_eq!(value(&bob, "plan").await, None);
            // A delivery is not accepted as a request is, and stands for that.
            assert!(accept_request(&bob, 0).await.expect_err("a delivery").contains("`accept_delivery` accepts it"));
            // Accepted, it is kept under its key, and the sender is told.
            assert_eq!(accept_delivery(&bob, 0).await, Ok(json!({ "key": "plan", "from": { "template": "9f2c", "index": 0, "name": "alice" }, "bytes": 14, "state": "received" })));
            assert_eq!(sending.await.expect("sent"), Ok(json!({ "key": "plan", "to": { "template": "9f2c", "index": 1, "name": "bob" }, "state": "delivered" })));
            assert_eq!((value(&bob, "plan").await.as_deref(), value(&alice, "plan").await.as_deref()), (Some("ship on Friday"), Some("ship on Friday")));
            // Once.
            assert!(accept_delivery(&bob, 0).await.expect_err("gone").contains("no offer has id 0"));
            // Rule 2: bob has a note under the key now, so a second delivery is rejected at once, and bob is told nothing.
            assert!(send(&alice, named("bob"), "plan".to_string(), LONG).await.expect_err("rejected").contains("already has a note under `plan`"));
            assert_eq!(fake.told.lock().expect("the fake").len(), 1);
            // What is not there is not sent, and nobody sends to itself, or to nobody.
            assert!(send(&alice, named("bob"), "none".to_string(), LONG).await.expect_err("nothing").contains("no note under `none`"));
            assert!(send(&alice, named("alice"), "plan".to_string(), LONG).await.expect_err("itself").contains("this one"));
            assert!(send(&alice, reference::Agent::TemplateIndex { template: "9f2c".to_string(), index: 0 }, "plan".to_string(), LONG).await.is_err());
            assert!(send(&alice, named("carol"), "plan".to_string(), LONG).await.expect_err("nobody").contains("no Notes"));
        });
    }

    #[test]
    fn a_note_is_requested_and_its_key_is_reserved_meanwhile() {
        run(async {
            let fake = Arc::new(Fake::default());
            let (Some(alice), Some(bob)) = (faked(&fake, "alice", "asked").await, faked(&fake, "bob", "asked").await) else { return };
            // Rule 3: a request for what is not there is rejected at once.
            assert!(request(&alice, named("bob"), "findings".to_string(), LONG).await.expect_err("rejected").contains("has no note under `findings`"));
            assert!(fake.told.lock().expect("the fake").is_empty());
            notes::set(&bob, "findings".to_string(), "the cache is cold".to_string()).await.expect("set");
            let asking = tokio::spawn({
                let alice = alice.clone();
                async move { request(&alice, named("bob"), "findings".to_string(), LONG).await }
            });
            let (agent, said) = told(&fake, 0).await;
            assert_eq!(agent.name.as_deref(), Some("bob"));
            assert_eq!(said, json!({ "type": "request", "id": 0, "from": { "template": "9f2c", "index": 0, "name": "alice" }, "key": "findings", "seconds": 30, "accept_with": "accept_request" }));
            // Rule 4: while it is outgoing, nothing else comes to the key.
            assert!(notes::set(&alice, "findings".to_string(), "mine".to_string()).await.expect_err("reserved").contains("on its way"));
            assert!(request(&alice, named("bob"), "findings".to_string(), LONG).await.expect_err("reserved").contains("a request for it is outgoing"));
            assert!(send(&bob, named("alice"), "findings".to_string(), LONG).await.expect_err("reserved").contains("is waiting for a note under `findings` already"));
            assert_eq!(fake.told.lock().expect("the fake").len(), 1);
            // Accepted, the note as it is then is handed over, and kept by the one that asked.
            notes::set(&bob, "findings".to_string(), "the cache is warm".to_string()).await.expect("set");
            assert!(accept_delivery(&bob, 0).await.expect_err("a request").contains("`accept_request` accepts it"));
            assert_eq!(accept_request(&bob, 0).await, Ok(json!({ "key": "findings", "to": { "template": "9f2c", "index": 0, "name": "alice" }, "bytes": 17, "state": "sent" })));
            assert_eq!(asking.await.expect("asked"), Ok(json!({ "key": "findings", "from": { "template": "9f2c", "index": 1, "name": "bob" }, "value": "the cache is warm", "bytes": 17, "state": "received" })));
            assert_eq!(value(&alice, "findings").await.as_deref(), Some("the cache is warm"));
            // The key is reserved no longer; and it has a note, so another request is never made.
            assert!(!alice.exchange.reserved("findings"));
            assert!(request(&alice, named("bob"), "findings".to_string(), LONG).await.expect_err("has one").contains("you already have a note under `findings`"));
            assert_eq!(fake.told.lock().expect("the fake").len(), 1);
            notes::set(&alice, "findings".to_string(), "mine".to_string()).await.expect("set");
        });
    }

    #[test]
    fn an_offer_not_accepted_in_its_time_is_gone() {
        run(async {
            let fake = Arc::new(Fake::default());
            let (Some(alice), Some(bob)) = (faked(&fake, "alice", "late").await, faked(&fake, "bob", "late").await) else { return };
            notes::set(&alice, "plan".to_string(), "ship on Friday".to_string()).await.expect("set");
            notes::set(&bob, "findings".to_string(), "the cache is cold".to_string()).await.expect("set");
            // Rule 6, of a delivery and of a request.
            assert!(send(&alice, named("bob"), "plan".to_string(), SHORT).await.expect_err("late").contains("did not accept"));
            assert!(request(&alice, named("bob"), "findings".to_string(), SHORT).await.expect_err("late").contains("did not accept"));
            assert_eq!(fake.told.lock().expect("the fake").len(), 2);
            for accepted in [accept_delivery(&bob, 0).await, accept_request(&bob, 1).await] {
                assert!(accepted.expect_err("gone").contains("stopped waiting"));
            }
            assert_eq!((value(&bob, "plan").await, value(&alice, "findings").await), (None, None));
            assert!(!alice.exchange.reserved("findings"));
            // An agent that cannot be told is offered nothing.
            *fake.deaf.lock().expect("the fake") = true;
            assert!(send(&alice, named("bob"), "plan".to_string(), LONG).await.expect_err("untold").contains("could not be told"));
            assert!(bob.exchange.lock().pending.is_empty());
        });
    }

    #[test]
    fn an_offer_is_checked_again_as_it_is_accepted() {
        run(async {
            let fake = Arc::new(Fake::default());
            let (Some(alice), Some(bob)) = (faked(&fake, "alice", "again").await, faked(&fake, "bob", "again").await) else { return };
            notes::set(&alice, "plan".to_string(), "ship on Friday".to_string()).await.expect("set");
            notes::set(&bob, "findings".to_string(), "the cache is cold".to_string()).await.expect("set");
            // Rule 7: bob sets a note under the key before accepting the delivery of it.
            let sending = tokio::spawn({
                let alice = alice.clone();
                async move { send(&alice, named("bob"), "plan".to_string(), LONG).await }
            });
            told(&fake, 0).await;
            notes::set(&bob, "plan".to_string(), "ship on Monday".to_string()).await.expect("set");
            assert!(accept_delivery(&bob, 0).await.expect_err("taken").contains("the delivery was rejected and nothing was kept"));
            assert!(sending.await.expect("sent").expect_err("rejected").contains("has a note under `plan` now"));
            assert_eq!(value(&bob, "plan").await.as_deref(), Some("ship on Monday"));
            // And bob removes the note before accepting the request for it.
            let asking = tokio::spawn({
                let alice = alice.clone();
                async move { request(&alice, named("bob"), "findings".to_string(), LONG).await }
            });
            told(&fake, 1).await;
            notes::remove(&bob, "findings".to_string()).await.expect("removed");
            assert!(accept_request(&bob, 1).await.expect_err("removed").contains("the request was rejected and nothing was handed over"));
            assert!(asking.await.expect("asked").expect_err("rejected").contains("has no note under `findings` any more"));
            assert_eq!(value(&alice, "findings").await, None);
        });
    }
}
