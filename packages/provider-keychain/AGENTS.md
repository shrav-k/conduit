# Instructions for agents working in `packages/provider-keychain`

This directory is Conduit's part `provider-keychain`. Its catalog entry,
[.part.yaml](.part.yaml), gives its kind, owner, status and interfaces, and
[README.md](README.md) says what it is. [The root AGENTS.md](../../AGENTS.md) holds here
too, and [the parts map](../../docs/PARTS.md) lists every part. An order that changes what
the entry says changes the entry, and runs `python3 tools/check_parts.py --write` from the
root (DEC-197).

Still to build: the `stdio-json` implementation over the keychain store's existing pipe
([DEC-153](https://github.com/shrav-k/conduit/blob/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/docs/decisions/log.md#dec-153-2026-11-23-the-keychain-secret-store-speaks-json-over-its-pipe)).
