# Instructions for agents working in `packages/docker`

This directory is Conduit's part `docker`. Its catalog entry,
[.part.yaml](.part.yaml), gives its kind, owner, status and interfaces, and
[README.md](README.md) says what it is. [The root AGENTS.md](../../AGENTS.md) holds here
too, and [the parts map](../../docs/PARTS.md) lists every part. An order that changes what
the entry says changes the entry, and runs `python3 tools/check_parts.py --write` from the
root (DEC-197).

Still to build are the fixes for the three [non-conformances](README.md#not-yet-conforming).
V-26 and V-16a move to `start-instance.v1`, keeping the TLS key at the gate and the controller
address out of the container. Never use this package for the trial (V-29). V-22 adds a durable
ledger outside `CONDUIT_HOME` with an owner lock and enforces the lifetime on the Docker host.
It also adds a real `maxLifetime` default, home, folder and login volumes, private networks,
worker and proxy containers, the worker image's tini entrypoint and end causes.
