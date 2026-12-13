# Instructions for agents working in `conduitd/crates/conformance`

This directory is Conduit's part `conduit-conformance`. Its catalog entry,
[.part.yaml](.part.yaml), gives its kind, owner, status and interfaces, and
[conduitd/README.md](../../README.md) says what the controller's crates are. [The root
AGENTS.md](../../../AGENTS.md) holds here too, and [the parts map](../../../docs/PARTS.md)
lists every part. An order that changes what the entry says changes the entry, and runs
`python3 tools/check_parts.py --write` from the root (DEC-197).
