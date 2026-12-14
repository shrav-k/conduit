# Agent contracts

`example.org/conduit/agent` 0.1.0 defines the operations a client can ask an Agent
to perform. The [Codex package](../agent-codex/README.md) implements them. Install
this package first and pin both packages in projects that use these templates.

| Conduit template | Capability | Operations |
| --- | --- | --- |
| `turn` | `conversation.v1` | `turn.v1` sends one message and starts model work |
| `conversation` | `conversation.v1` | `turn.v1` and `new-conversation.v1` |
| `history` | `history-reading.v1` | `history.v1` reads recorded turns without starting a client |

A new conversation leaves files and history in place. A history page gives the
oldest matching turns first. Pass `since` to skip through an index and `count` to
limit the page. The default page has up to 20 entries and the largest has 50.
See [contracts.yaml](contracts.yaml) for the request and response schemas.

## Pack

Run `cargo run --release --locked --bin package` here. It packs the manifest,
contracts and this README into `dist/agent.tar.gz`, writes `dist/agent.tar.gz.sha256`
and prints the archive path and SHA-256 digest joined by `#`. The package has no
runtime program. Changing any of those three files changes the pin its callers need.
