# Instructions for agents working in `packages/provider-ssh-runtime`

This directory is Conduit's part `provider-ssh-runtime`. Its catalog entry,
[.part.yaml](.part.yaml), gives its kind, owner, status and interfaces, and
[README.md](README.md) says what it is. [The root AGENTS.md](../../AGENTS.md) holds here
too, and [the parts map](../../docs/PARTS.md) lists every part. An order that changes what
the entry says changes the entry, and runs `python3 tools/check_parts.py --write` from the
root (DEC-197).

Still to build: qualification against sshd, real user systemd, network cuts and Windows
setup beyond [the fake-remote unit evidence](README.md#build-and-unit-checks), the ground
for this part's `partial` status
([DEC-197](../../docs/decisions/log.md#dec-197-2026-11-24-a-checked-catalog-entry-for-each-part)).
