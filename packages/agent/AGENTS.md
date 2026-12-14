# Instructions for agents working in `packages/agent`

This directory is Conduit's part `agent`. Its catalog entry,
[.part.yaml](.part.yaml), gives its kind, owner, status and interfaces, and
[README.md](README.md) describes the package. [The root AGENTS.md](../../AGENTS.md)
holds here too. Update the entry when its facts change and run
`PYTHONDONTWRITEBYTECODE=1 python3 tools/check_parts.py --write` from the root.
