# Instructions for agents working in `engine/crates/loader`

This directory is Conduit's part `engine-loader`. Its catalog entry,
[.part.yaml](.part.yaml), gives its kind, owner, status and interfaces, and
[engine/README.md](../../README.md) says what the engine's crates are. [The root
AGENTS.md](../../../AGENTS.md) holds here too, and [the parts map](../../../docs/PARTS.md)
lists every part. An order that changes what the entry says changes the entry, and runs
`python3 tools/check_parts.py --write` from the root (DEC-197).
