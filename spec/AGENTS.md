# Instructions for agents working in `spec`

This directory is Conduit's part `spec`. Its catalog entry, [.part.yaml](.part.yaml), gives
its kind, owner, status and interfaces, and [README.md](README.md) says what it is. [The
root AGENTS.md](../AGENTS.md) holds here too, and [the parts map](../docs/PARTS.md) lists
every part. An order that changes what the entry says changes the entry, and runs `python3
tools/check_parts.py --write` from the root (DEC-197).

Still to build: model and vector coverage of the whole specification, followed by the next
cold read, as [the draft status](README.md#status) records for this `partial` part
([DEC-197](https://github.com/shrav-k/conduit/blob/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/docs/decisions/log.md#dec-197-2026-11-24-a-checked-catalog-entry-for-each-part)).
