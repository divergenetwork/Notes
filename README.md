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

One agent's Notes reaches another's at its API, through the daemon.
The other agent is sent a message that says a transfer waits on it,
lists what waits, and accepts or rejects: nothing is kept or handed
over until it accepts. With a `relay`, the other agent may be on
another daemon. A note from another
agent never replaces one, and a key a requested note is on its way to
is reserved. The [document](Notes/.diverge/DIVERGE.md) says the rest.

## Building and testing

```sh
cargo test --locked
podman build -f Notes/Containerfile .
```

The tests play the daemon's part with a fake. Those that keep
anything run only with `NOTES_TEST_POSTGRES`, the URL of a Postgres
server whose `postgres` database may be used to make others, as
`postgres://user@127.0.0.1:5432`.

Nothing here has been run against a daemon.

## Releasing

By hand: Actions, `release notes`, Run workflow. The image's version
is the `version` of `Notes/Cargo.toml`.

## License

[MIT](LICENSE), © Objective Artificial Intelligence, Inc.
