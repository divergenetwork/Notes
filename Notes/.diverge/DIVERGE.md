---
{
  "type": "tool",
  "name": "notes",
  "description": "A tool an agent keeps notes with, each a value under a key, and sends them to other agents or asks other agents for theirs with.",
  "schema": {
    "$schema": "https://json-schema.org/draft/2020-12/schema",
    "title": "Arguments",
    "description": "The arguments a tool of this image is made with: none.\n\nThat there are none is what lets one agent's Notes reach another's:\nevery agent that declares this image the same way declares one\ndependency template, and each agent's Notes is that template's tool\nof that agent's. See [`peers`](crate::peers).",
    "type": "object",
    "additionalProperties": false
  },
  "memory": 134217728,
  "disk": 1073741824,
  "mode": "lazy",
  "scope": "instance",
  "api": true
}
---

# Notes

The tool an agent keeps notes with, and sends them to other agents
with. Source:
[github.com/divergenetwork/Notes](https://github.com/divergenetwork/Notes).

A note is a value, text, under a key. An agent sets, reads, lists and
removes its own. It **sends** one to another agent, or **requests**
one of another agent's. Either is a **transfer**, and the other agent
accepts it or rejects it.

Each agent has a Notes of its own. The image's `scope` is `instance`:
declared by an agent's image, it is that agent's alone, and so are its
notes.

## Adding it to your agents

Notes is a dependency tool. Declare the same entry in every agent
that should exchange notes:

```json
{
  "image": { "digest": "sha256:…", "references": [{ "registry": "registry.diverge.network", "name": "diverge/notes" }] },
  "extra_memory": 0,
  "extra_disk": 0,
  "arguments": {}
}
```

- **Arguments:** none, `{}`.
- **Who can exchange notes:** agents that declare the same entry.
  Each has its own Notes, and one agent's reaches another's because
  both are tools of one dependency template. An agent that declares
  it another way, with another digest, more memory or more disk, has a
  Notes the first does not reach.
- **It is an agent's, and nothing else.** A standalone tool of this
  image does not start, and neither does one declared with the scope
  `template`.
- **Permissions:** Notes asks for what it needs itself. An agent
  declares none for it.

## Tools

| tool | what it does |
|---|---|
| `set_note` | keeps a value under a key, in place of any there |
| `get_note` | reads the note under a key |
| `list_notes` | the notes, by key, without their values |
| `remove_note` | removes the note under a key |
| `send_note` | sends a copy of a note to another agent, and waits for it to accept |
| `request_note` | asks another agent for a note, waits for it to accept, and keeps the note |
| `list_transfers` | the deliveries and requests that wait on this agent |
| `accept_transfer` | accepts one: keeps the note sent, or hands over the note asked for |
| `reject_transfer` | rejects one, and tells the other agent at once |

### `set_note`, `get_note`, `list_notes`, `remove_note`

```json
{ "key": "plan", "value": "Ship on Friday." }
```

- **A key** is 1 to 200 characters, with no control character in it
  and no space at either end.
- **A value** is text, of 262144 bytes at most.
- **`set_note` replaces** the note under its key, and answers
  `replaced`, whether one was there.
- **`get_note`** answers the `key`, the `value`, its `bytes`, when it
  was `set_at`, and `from`, who it came from, where another agent sent
  it or handed it over: `{"agent": …}`.
- **`list_notes`** takes `after`, `before` and `count`, each optional,
  and answers `notes`, by key, with `more_before` and `more_after`. It
  answers 50 where `count` is absent. `after` the last key answered
  asks for the next page, and `before` alone asks for the page that
  ends just before a key.
- **`remove_note`** of a key with no note is an error, and so is
  `get_note` of one.

### `send_note`

```json
{ "agent": { "name": "reviewer" }, "key": "plan", "wait_seconds": 600 }
```

- **`agent`** is the other agent, as `{"name": …}` or as
  `{"template": …, "index": …}`.
- **The note is this agent's, under `key`**, and the other agent keeps
  its copy under the same key. This agent's note stays.
- **`wait_seconds`** is how long the call waits for the other agent to
  decide: 300 where absent, from 0 to 3600.
- **`relay`** reaches an agent on [another daemon](#another-daemon).
- **Accepted in that time**, the call answers:

  ```json
  { "key": "plan", "to": { "agent": { "template": "9f2c", "index": 1, "name": "reviewer" } }, "state": "delivered" }
  ```

- **Otherwise nothing is delivered**, and the call is an error that
  says why:
  - the other agent already has a note under the key. This is rejected
    at once, and the other agent is told nothing;
  - the other agent is itself waiting for a note under the key;
  - the other agent rejected it, with its reason where it gave one;
  - the other agent did not accept in the time;
  - the other agent has no Notes this one reaches.

### `request_note`

```json
{ "agent": { "template": "9f2c", "index": 1 }, "key": "findings" }
```

- **The note is the other agent's, under `key`**, and this agent keeps
  its copy under the same key.
- **Accepted in `wait_seconds`**, the call answers the note, which is
  kept:

  ```json
  { "key": "findings", "from": { "agent": { "template": "9f2c", "index": 1, "name": "reviewer" } }, "value": "The cache is cold.", "bytes": 18, "state": "received" }
  ```

- **Otherwise nothing is kept**, and the call is an error that says
  why:
  - this agent already has a note under the key. Nothing is asked;
  - the other agent has no note under the key. This is rejected at
    once, and the other agent is told nothing;
  - the other agent rejected it, with its reason where it gave one;
  - the other agent did not accept in the time;
  - the other agent has no Notes this one reaches.
- **While the call waits, the key is reserved.** `set_note` under it,
  another `request_note` for it and a delivery of it are refused, since
  the note that comes is to be kept there.
- **`relay`** reaches an agent on [another daemon](#another-daemon).

### `list_transfers`

It takes nothing, and answers the transfers that wait on this agent,
by id:

```json
{ "transfers": [
  { "id": 3, "type": "delivery", "from": { "agent": { "template": "9f2c", "index": 0, "name": "planner" } }, "key": "plan", "bytes": 15, "seconds_left": 212 },
  { "id": 4, "type": "request", "from": { "agent": { "template": "9f2c", "index": 0, "name": "planner" } }, "key": "findings", "seconds_left": 280 }
] }
```

- **`delivery`**: a note another agent is sending. `bytes` is the size
  of its value, which is not listed.
- **`request`**: a note of this agent's that another agent asks for.
- **`from`** is who asks. Its `agent` is the other agent, as the
  daemon attests the Notes that called, and never as that Notes says.
  One that came from [another daemon](#another-daemon) is stated
  otherwise.
- **`seconds_left`** is what is left of the time the other agent
  waits.
- **This is where a transfer is read.** [The message](#the-message)
  says only that one waits.
- **Only what waits on this agent is listed.** A transfer this agent
  asked of another is the call that waits for it, and is not listed.
  One that was accepted, rejected or ran out of time is listed no
  longer.

### `accept_transfer`

```json
{ "id": 3 }
```

- **`id`** is the transfer's, as `list_transfers` states it.
- **A delivery's note is kept** under its key, and the call answers:

  ```json
  { "id": 3, "type": "delivery", "key": "plan", "from": { "agent": { "template": "9f2c", "index": 0, "name": "planner" } }, "bytes": 15, "state": "received" }
  ```

- **A request's note is handed over**, as it is at that moment, to the
  agent that asked. This agent's note stays. The call answers the
  same, with `type` `request`, `to` in place of `from`, and `state`
  `sent`.
- **A transfer is checked again as it is accepted.** A delivery of a
  key this agent has a note under by then is rejected, and nothing is
  kept. A request for a note this agent removed by then is rejected.
  The call is an error that says so, and the other agent's call is one
  too.

### `reject_transfer`

```json
{ "id": 4, "reason": "Those findings are not checked yet." }
```

- **Nothing is kept, and nothing is handed over.**
- **The other agent is told at once**: its call ends as an error that
  says the transfer was rejected, with `reason` where one is given.
  `reason` is optional, and 500 characters at most.
- **It answers** the `id`, the `type`, the `key`, `from`, and `state`
  `rejected`.
- **A transfer that is left alone** is gone when its time runs out,
  and the other agent's call says only that it was not accepted.

## The message

When another agent sends this agent a note, or asks it for one, this
agent's own Notes sends it a chat message, which says how many
transfers wait on it and nothing else:

```text
<Notes>
You have 1 transfer waiting
</Notes>
```

```text
<Notes>
You have 3 transfers waiting
</Notes>
```

- **It names no transfer.** Which they are, who asks, and the id each
  is accepted or rejected by, are what `list_transfers` answers.
- **One is sent for each transfer that comes**, with the number that
  wait by then.
- **An agent that is not running is started by it**, as by any
  message.
- **An agent that cannot be sent the message is asked nothing**: the
  transfer is rejected.

## Another daemon

`send_note` and `request_note` take `relay`, the daemons to go through
to the other agent, each by its id: this daemon's record of the first,
that daemon's record of the next, and so on.

```json
{ "agent": { "name": "reviewer" }, "relay": ["3xK9"], "key": "plan" }
```

- **It is the same transfer.** The other agent is told, lists,
  accepts or rejects, and a note keeps its key.
- **The other agent's Notes must be the same**: declared there as it
  is here, with the same image digest and no other extras, so that it
  is a tool of the same dependency template.
- **The daemon at the end serves the request as an account**, the one
  its neighbour's record names. That account must be let use the API
  of the other agent's Notes there, by a role on that daemon. Without
  it the call is an error that says the daemon does not let it.
- **Each side knows the other less far.** The other agent's daemon
  attests the account, and not which agent's Notes calls. So `from`
  then has `account`, which is attested, and `agent`, which is only
  what the sending Notes says:

  ```json
  { "id": 5, "type": "delivery", "from": { "agent": { "template": "9f2c", "index": 0, "name": "planner" }, "account": { "issuer": "https://identity.diverge.network", "subject": "ronald.daemon-a" } }, "key": "plan", "bytes": 15, "seconds_left": 290 }
  ```

- **The agent that asked is answered with the route**: `to`, or
  `from`, has `agent`, as the other Notes answered, and `relay`.
- **A note says where it came from in the same way**: `get_note` and
  `list_notes` answer `from` with `account`, or with `relay`, where it
  came from another daemon.
- **An account may call this API itself**, where a daemon lets it: a
  transfer it asks is listed with its `account`, and with no `agent`
  where it names none.

## What a transfer is

- **It is in memory, and nowhere else.** The other agent's call is an
  open request to this agent's Notes for as long as the transfer
  stands, which holds both containers up. A container that stops ends
  every transfer asked of it and by it.
- **Its id counts up from 0** for as long as the container lives, and
  names nothing once the transfer is accepted, rejected or gone.
- **Nothing is kept or handed over before it is accepted.** A
  delivery's value waits in the receiving Notes' memory, and is
  written when the agent accepts.
- **A note from another agent never replaces one.**
- **At most 64 wait on one agent at once.** One more is rejected at
  once.

## What it keeps

The agent's notes, in the instance's database, each with its key, its
value, when it was set, and the agent it came from. They go with the
agent.

## What it needs

128 MiB of memory and 1 GiB of disk, and no network.

Of the daemon, three grants:

```json
{ "agents": { "actions": ["message"], "within": "attached" } }
{ "dependency_tools": { "actions": ["api"], "within": "any" } }
{ "daemons": { "actions": ["relay"], "within": "any" } }
```

The second reaches every dependency tool's API, because the daemon has
no narrower reach to give a tool: `attached` and `self`, held by a
tool, reach no other tool. The program uses it for one thing, the tool
of its own dependency template that the named agent owns. The third
relays to any daemon this one has a record of, and the program relays
that one request only, by the route its agent names.

## Not verified

The tool's tests play the daemon's part with a fake, which hands one
Notes' transfer to another's in one process. Nothing here has been run
against a daemon: that one Notes reaches another's API through it,
that the daemon's stamp names the calling Notes as read here, that a
relayed request arrives as an account, and that the message reaches
the agent, are read from the SDK and not observed.
