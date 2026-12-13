# Instructions for agents working in `conduitd/crates/conduitd`

This directory is Conduit's part `conduitd`. Its catalog entry,
[.part.yaml](.part.yaml), gives its kind, owner, status and interfaces, and
[conduitd/README.md](../../README.md) says what the controller's crates are. [The root
AGENTS.md](../../../AGENTS.md) holds here too, and [the parts map](../../../docs/PARTS.md)
lists every part. An order that changes what the entry says changes the entry, and runs
`python3 tools/check_parts.py --write` from the root (DEC-197).

Still to build: access requests
([DEC-064](https://github.com/shrav-k/conduit/blob/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/docs/decisions/log.md#dec-064-2026-11-22-an-agent-may-ask-for-access))
and graceful stop
([DEC-176](https://github.com/shrav-k/conduit/blob/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/docs/decisions/log.md#dec-176-2026-11-24-serve-stops-gracefully)).
