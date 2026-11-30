# Instructions for agents working in `packages`

This directory is Conduit's part `packages`. Its catalog entry, [.part.yaml](.part.yaml),
gives its kind, owner, status and interfaces, and each package's README says what it is.
[The root AGENTS.md](../AGENTS.md) holds here too, and [the parts map](../docs/PARTS.md)
lists every part. An order that changes what the entry says changes the entry, and runs
`python3 tools/check_parts.py --write` from the root (DEC-197).
