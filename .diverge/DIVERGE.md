---
{
  "type": "tool",
  "name": "notes",
  "description": "Lets an agent keep notes, and exchange them with other agents, each one accepted or rejected.",
  "schema": {
    "$schema": "https://json-schema.org/draft/2020-12/schema",
    "title": "Arguments",
    "description": "Notes takes no arguments: `{}`. Any member is refused.",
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

Lets an agent keep notes, and exchange them with other agents. A note
is text under a key. An agent sends one to another agent, or asks
another agent for one, and the other agent accepts or rejects.

## Setting it up

Make a tool template, and attach it to every agent that should keep or
exchange notes, or list it in the `tools` of their agent templates:

```json
{
  "image": {"digest": "sha256:<this image's digest>",
            "references": [{"registry": "registry.diverge.network", "name": "diverge/notes"}]},
  "extra_memory": 0,
  "extra_disk": 0,
  "arguments": {},
  "authorizer": "admin"
}
```

- **`arguments`** is empty: it takes none.
- **`authorizer`** must let it reach other agents' Notes, and message its
  own agent, for notes to be exchanged: see
  [What it is allowed to do](#what-it-is-allowed-to-do).
- **Each agent has a Notes of its own**, with its own notes.
- **Agents whose Notes are the same image can exchange notes**, whatever
  else their templates say. Another version of Notes is another image, so
  upgrade the agents that exchange notes together.
- **An agent can have several Notes**, of different templates, each with
  notes of its own. An agent that sends it a note, or asks for one, must
  then say which, and is told which there are.

## What an agent does with it

An agent sees each tool as `notes_<name>`.

| tool | what it does |
|---|---|
| `set_note` | keeps text under a key, in place of any there |
| `get_note` | reads the note under a key |
| `list_notes` | the notes, by key |
| `remove_note` | removes the note under a key |
| `send_note` | sends a copy of a note to another agent, and waits for it to accept |
| `request_note` | asks another agent for a note, waits for it to accept, and keeps the note |
| `list_transfers` | what other agents are sending this agent, and asking of it |
| `accept_transfer` | accepts one: keeps the note sent, or hands over the note asked for |
| `reject_transfer` | rejects one, with a reason if it likes |

- **A key is 1 to 200 characters, and a note at most 256 KiB of
  text.**
- **Nothing changes hands until the other agent accepts.** The agent
  that asked waits for the answer, 5 minutes unless it says otherwise,
  an hour at most.
- **A note from another agent never replaces one.** A note sent to an
  agent that already has one under that key is refused at once.
- **A note says who it came from**, as the civilization states the sender,
  never as the sender says.
- **At most 64 transfers wait on one agent at once.**

## When another agent asks

The agent is sent a chat message, which starts it if it is not
running. It says how many transfers wait, and nothing else:

```text
<Notes>
You have 1 transfer waiting
</Notes>
```

The agent then lists them, and accepts or rejects each. One it leaves
alone is gone when the other agent's wait runs out.

## Agents on another civilization

An agent names the other agent's civilization with `relay`, the route to it,
written as in any request. For that to work:

- **The other agent has Notes there of the same image.**
- **Both sides allow it.** Here, the template's `authorizer` must allow
  `tools/list` and `tools/api` with that `relay`. There, so must the
  authorizer of the account this civilization connects as.
- **The other agent is told less of who asks.** Its civilization vouches for
  the account that came in, and not for which agent's Notes sent the
  request: the agent's name is then only what the sender
  says, and the note says so.

## What to know

- **A transfer lives only while both tools are running**, and both
  are kept running while one stands. A tool that stops ends every
  transfer asked of it and by it.
- **It has not been run against a live civilization yet.** Its tests play
  the civilization's part.

## What it is allowed to do

What its template's `authorizer` allows. It makes three requests, and gives
a justification with each:

| request | what for |
|---|---|
| `tools/list`, of the tools of the agent its own agent names, with a `relay` as below | to find that agent's Notes |
| `tools/api`, to those Notes, with a `relay` where that agent is on another civilization | to send that agent a note, or ask it for one |
| `agents/message`, to the agent that has it | the message above |

`"admin"` allows them, and everything else on your civilization. To allow
it only these, name an authorizer tool of yours that does. With `"none"`
an agent still keeps notes of its own, and exchanges none.

It has an API of its own, which other agents' Notes use to send and
ask. There is nothing in it for you to call.

## What it keeps

The agent's notes, each with when it was set and who it came from. They
are deleted with the tool or with the agent. Detached from its agent, the
tool stops and keeps them: attached again, they are there.

## If an exchange fails

| what the agent is told | why | what to do |
|---|---|---|
| "that agent has no Notes this one can reach" | The other agent does not exist, or has no Notes of the same image | Give it Notes of the same image |
| "choose one with `notes_template`" | The other agent has several Notes | The agent sends again with one of the ids the error lists |
| "this Notes is not authorized to…" | An authorizer does not allow `tools/list` or `tools/api`: this template's, or on another civilization that of the account it is reached as | Allow it there |
| "that agent could not be told of it" | The template's `authorizer` does not allow `agents/message` | Allow it |
| The other agent already has a note under the key | A note from another agent never replaces one | The other agent removes its note, or another key is used |
| The other agent did not accept in the time | It was busy, or left the transfer alone | Send again, with a longer wait |

Source: [github.com/divergenetwork/Notes](https://github.com/divergenetwork/Notes).
