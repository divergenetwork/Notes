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

The tool takes no arguments. Make its template, and give it to every
agent that should keep or exchange notes:

```bash
diverge run tools templates create '{
  "image": {"digest": "sha256:<this image's digest>",
            "references": [{"registry": "registry.diverge.network", "name": "diverge/notes"}]},
  "extra_memory": 0,
  "extra_disk": 0,
  "arguments": {}
}'
# {"created":"<tool template id>"}
diverge run agents edit '{"agent":{"name":"<agent>"},"patch":[{"op":"add","path":"/tools/<tool template id>","value":{}}]}'
```

- **Each agent has a Notes of its own**, with its own notes.
- **Agents given the same template can exchange notes.** An agent
  given another template, of another digest or with extra memory or
  disk, has a Notes the others do not reach.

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
- **A note says who it came from**, as the daemon states the sender,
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

## Agents on another daemon

An agent names the other agent's daemon with `relay`, the route to it,
written as in any request. For that to work:

- **The other agent is given Notes there**, from the same template:
  the same digest, with nothing added.
- **The account this daemon connects as there needs a grant**, to use
  the API of the other agent's Notes:

  ```json
  {"tools": {"actions": ["api"], "within": {"tools": [{"template": "<tool template id>", "owner": {"agent": {"template": "<agent template id>", "index": 0}}}]}}}
  ```

- **The other agent is told less of who asks.** Its daemon vouches for
  the account that came in, and for whom it asked where the request
  was relayed through more daemons, and not for which agent's Notes
  sent the request: the agent's name is then only what the sender
  says, and the note says so.

## What to know

- **A transfer lives only while both tools are running**, and both
  are kept running while one stands. A tool that stops ends every
  transfer asked of it and by it.
- **It has not been run against a live daemon yet.** Its tests play
  the daemon's part.

## What it is allowed to do

- **Message the agent that has it**: the message above.
- **Use the API of any tool on the daemon.** Diverge has no narrower
  grant to give a tool. Notes uses it for one thing: reaching the
  Notes of the agent its own agent names.
- **Relay a request to any daemon this one has a record of.** It
  relays that one request only, by the route its agent gives.

It has an API of its own, which other agents' Notes use to send and
ask. There is nothing in it for you to call.

## What it keeps

The agent's notes, each with when it was set and who it came from, for
as long as the agent has the tool. Take the tool from the agent, or
delete the agent, and they are gone.

## If an exchange fails

| what the agent is told | why | what to do |
|---|---|---|
| "that agent has no Notes this one can reach" | The other agent does not exist, or has no Notes of the same template | Give it Notes from the same template |
| "the daemon does not let this Notes reach that agent's" | On another daemon, the account lacks the grant above | Give the account that grant there |
| The other agent already has a note under the key | A note from another agent never replaces one | The other agent removes its note, or another key is used |
| The other agent did not accept in the time | It was busy, or left the transfer alone | Send again, with a longer wait |

Source: [github.com/divergenetwork/Notes](https://github.com/divergenetwork/Notes).
