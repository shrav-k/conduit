# Instructions for agents working in `tools`

This directory is Conduit's part `tools`. Its catalog entry, [.part.yaml](.part.yaml), gives
its kind, owner, status and interfaces, and [the checks](../CONTRIBUTING.md#checks) say what
each tool does. [The root AGENTS.md](../AGENTS.md) holds here too, and [the parts
map](../docs/PARTS.md) lists every part. An order that changes what the entry says changes
the entry, and runs `python3 tools/check_parts.py --write` from the root (DEC-197).
