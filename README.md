# Notes

Notes for [Diverge](https://github.com/divergenetwork/Diverge): the
tool an agent keeps notes with, and sends them to other agents with.

| | |
|---|---|
| **Image** | [`registry.diverge.network/diverge/notes`](https://diverge.network/registry/diverge/notes) |
| **Folder** | [`Notes`](Notes) |
| **Document** | [`Notes/.diverge/DIVERGE.md`](Notes/.diverge/DIVERGE.md) |

A note is a value, text, under a key, and each agent has notes of its
own.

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

An agent that is sent a note, or asked for one, is told so by a
message, lists what waits on it, and accepts or rejects: nothing
changes hands until it accepts. The other agent may be on another
civilization. The [document](Notes/.diverge/DIVERGE.md) says how to give
agents the tool, and the rest.

What follows is for building and releasing the image.

## Building and testing

```sh
cargo test --locked
podman build -f Notes/Containerfile .
```

The tests play the civilization's part with a fake. Those that keep
anything run only with `NOTES_TEST_POSTGRES`, the URL of a Postgres
server whose `postgres` database may be used to make others, as
`postgres://user@127.0.0.1:5432`.

Nothing here has been run against a civilization.

## Releasing

By hand: Actions, `release notes`, Run workflow. The image's version
is the `version` of `Notes/Cargo.toml`.

## License

[MIT](LICENSE), © Objective Artificial Intelligence, Inc.
