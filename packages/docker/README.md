# Docker Machine provider

Package `example.org/conduit/docker` at 0.1.0 supplies the Resource Type `docker.v1`.
Its implementation `bin/docker-provider` serves `machine-provider.v1` through the
[provider kit](../runtime-provider-kit/README.md). The host role runs the private
child on a `darwin/arm64` computer. Do not give it a document placement or `runtime`.
Its four operations declare no data destruction and record neither inputs nor outputs.
Do not use this partial implementation for the trial.

## Settings

| Setting | Where it is read | What it is |
| --- | --- | --- |
| `socket` | `DOCKER_PROVIDER_SOCKET`, at the provider's start | The absolute path of Docker's Unix socket, such as Docker Desktop's `~/.docker/run/docker.sock` written out in full |
| `image` | each call's configuration | The image every run starts from, by digest: `NAME@sha256:` and 64 lowercase hex digits, where NAME may carry a tag |
| `maxLifetime` | `DOCKER_PROVIDER_MAX_LIFETIME`, at the provider's start | Whole seconds a run may last, 1 to 2147483647; 3600 by default |

The provider keeps its ledger in its state directory, `CONDUIT_HOME` (INST-009). A change to
`socket` or `maxLifetime` takes effect at the provider's next start. Any change to the
provider object, `image` included, gives it a new revision: the machine role refuses its
Instance calls until the role restarts and supervises that revision (MCH-019).

## A ledger without runtime identities

The provider refuses a `docker-ledger.json` whose rows lack `context.runtime_identity`
(MCH-026), and nothing converts it. Never fill in an identity or discard a row to get the
provider to start. Reconcile every Instance with the provider that wrote the ledger, until
every row is stopped, no stop is owed and a complete listing on the original runtime shows
no labeled unit. Then start from a fresh home. The role derives `CONDUIT_HOME` from the
provider object's ID, so either register a new provider object, or back up the reconciled
ledger and move it out of the home.

## One Instance per container

`start-instance.v1` accepts a command already in the pinned image. The image must have
`/usr/bin/python3`. The provider pulls nothing and rejects packaged commands, registry
packages and private secret bindings. A container runs as 10001 with a read-only root,
a 16 MiB tmpfs at `/tmp`, no network, no host bind, no volume, no privilege, no capabilities,
no restart and no log driver output. It has one CPU, 256 MiB of memory and at most 64
processes. Its only communication channel is attached stdio. Stderr is discarded.

The provider attaches before starting the isolated Python bootstrap. A four-byte big-endian
length precedes a UTF-8 JSON object of at most 262144 bytes. The bootstrap requires exactly
one of each workload file, creates a private directory on tmpfs, writes the files, acknowledges
with `OK` and replaces itself with the command. It consumes no bytes belonging to the command.
It sets a restrictive umask. The workload receives `CONDUIT_HOME`, `CONDUIT_IDENTITY_DIR`
and `CONDUIT_ISOLATION`. The controller address and the gate's private key stay out of the
container. Failure to complete the frame prevents execution. On a failed start, the
adapter attempts removal and tells the kit whether it proved the container absent.
The kit records that proof without repeating the removal.

`inspect-instance.v1` and `stop-instance.v1` match all five container labels. These hold
the provider home hash, provider object ID, Machine ID, workload object ID and Instance ID.
A complete empty list proves absence immediately. An exited container is still present.
After a nonempty list, a stop waits for exit, removes the container and lists again to
confirm removal. A failed list leaves cleanup uncertain. A lookup made before creation
cannot prove that a failed create left nothing behind.
A delayed stop for an earlier ID leaves its successor alone.

## The gate and the provider's own user (IFC-059)

Each run is fronted by the kit's TLS gate, bound and advertised on `127.0.0.1`. Containers on an
ordinary Docker network can reach that address, so the gate takes every request only with the
controller's token; this provider's containers have no network at all. The provider runs as the
controller's own OS user, which holds Docker's socket and so can reach every run's stdio through
Docker. No run runs as that user: each runs as user 10001 in its container. The gate closes a
server's stream 45 seconds after its connection goes silent (the kit's `silent_cut_bound`: 30
seconds idle, then 3 probes 5 seconds apart). macOS lacks `TCP_USER_TIMEOUT`, so on macOS
unacknowledged data can hold a connection longer.

## Not yet conforming

The kit passes the admitted `runtimeIdentity` to this backend and saves it in the ledger.
V-22 must compare it with the live runtime on the same connection before acting, including
when stopping a unit during recovery (MCH-026).

The ledger in the provider home is synced and replaced atomically. An owed stop blocks
a fresh start on the same Machine. A missing ledger entry for a labeled container or
an unavailable Docker daemon prevents serving. Restore access and reconcile any orphan
by its exact ID. At startup the provider reports only containers found by the full set of
labels. The kit separately reconciles interrupted attempts and owed stops from the ledger.
An ended row stays final unless a listing by its labels finds that unit. There is no independent ledger
or lifetime enforcement beyond provider death yet. V-22 owns that supervision and the
live proof. At lease end the machine role kills the provider. Until V-16a A allows time
for shutdown, the startup sweep is the backstop for containers that outlive the lease.
V-16a owns the controller's durable scheduler and selection change.
The gate tests install the actual archive and separately exercise an installed synthetic
backend over the real private child protocol. Neither test needs Docker.

## Build and check

Rust is pinned to 1.97.1. Run one Cargo command at a time from this directory:

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --release
cargo run --offline --locked --release --bin package
```

The tests build every create body and private launch frame without Docker, compare the body whole,
check the Type's Machine and provider rules, the labels, the reading of each Docker state,
the declaration, the ledger and the refusals that need no Docker, and run the program by hand
with a variable missing. One test,
`real_docker_runs_stops_and_leaves_nothing`, needs a running Docker and is ignored unless asked
for with `cargo test --locked --release -- --ignored`. The packer writes `dist/docker.tar.gz` and its
`.sha256` digest with fixed metadata; `target/` and `dist/` are ignored.
