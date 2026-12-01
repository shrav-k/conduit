# Instructions for agents working in `packages/git`

This directory is Conduit's part `git`. Its catalog entry, [.part.yaml](.part.yaml), gives
its kind, owner, status and interfaces, and [README.md](README.md) says what it is. [The
root AGENTS.md](../../AGENTS.md) holds here too, and [the parts map](../../docs/PARTS.md)
lists every part. An order that changes what the entry says changes the entry, and runs
`python3 tools/check_parts.py --write` from the root (DEC-197).

Still to build: push through the working copy's referenced secret
([DEC-034](../../docs/decisions/log.md#dec-034-2026-11-20-the-github-packages-server-and-its-credentials)).
