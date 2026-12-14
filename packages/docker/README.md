# Docker runtime provider

Package `example.org/conduit/docker`, version 0.1.0. Its Resource Type `docker.v1` offers the
core `runtime-provider.v1`, implements `run.v1`, `stop.v1` and `inspect-run.v1` with the
implementation `provider`, and records neither inputs nor outputs. The controller's own runner
starts `bin/docker-provider` and speaks MCP with it over stdio. The program is built on the
[provider kit](../runtime-provider-kit/README.md) and runs each run in one Docker container.
The Type declares one Machine kind, `computer`, and one platform, `darwin/arm64`, the pair
the packer builds for (CTR-017, MAN-013). As a provider it has no `protocols` (CTR-016).
This file is the package's contract. Never use this package for the trial (V-29).

## Settings

| Setting | Where it is read | What it is |
| --- | --- | --- |
| `socket` | `DOCKER_PROVIDER_SOCKET`, at the provider's start | The absolute path of Docker's Unix socket, such as Docker Desktop's `~/.docker/run/docker.sock` written out in full |
| `image` | each call's configuration | The image every run starts from, by digest: `NAME@sha256:` and 64 lowercase hex digits, where NAME may carry a tag |
| `maxLifetime` | `DOCKER_PROVIDER_MAX_LIFETIME`, at the provider's start | Whole seconds a run may last, 1 to 2147483647; 3600 by default |

The provider keeps its ledger in its state directory, `CONDUIT_HOME` (INST-009). A change to
`socket` or `maxLifetime` takes effect at the provider's next start.

## One run, one container

Each run is one container and one volume, made when the run starts and removed when it stops.
Both carry two labels: `conduit.provider`, the lowercase hex SHA-256 of the provider's
`CONDUIT_HOME` path, so no path enters Docker and the value holds across restarts; and
`conduit.object`, the object's ID from `run.v1`'s `object`.

The container is always built the same way:

- the image `image` names, with no entrypoint, the item's `command` as its command, user
  `10001:10001` and working directory `/tmp`;
- the item's ordinary environment, `CONDUIT_URL` as given, and `CONDUIT_IDENTITY_DIR` set to
  `/conduit/identity`, where the identity files are inside the container;
- a read-only root, `/tmp` a 16 MiB tmpfs mounted `noexec,nosuid,nodev`, every capability
  dropped, `no-new-privileges`, network `none`, at most 64 processes, 256 MiB of memory and one
  CPU, restart policy `no`, no automatic removal and log driver `none`;
- exactly one mount, the run's own volume at `/conduit`; no bind mount, so no host path, no
  device, no privilege, no extra host and no published port;
- stdin open and closed once the attach ends, no terminal, and stdin, stdout and stderr attached.

With network `none` the container reaches nothing: not the host's loopback, not Docker's socket,
not the internet. Its one way in and out is its attach stream, which the gate fronts.

A start creates the volume, then the container; writes the identity folder into the volume
through Docker's archive call; attaches to the container and waits until the attach is
established; then starts it, as `docker run` does. The run's stdout is the channel the gate
reads, and the gate writes its stdin; stderr is dropped. A start that fails or is cancelled
removes what it made. A stop sends SIGTERM, gives the container 10 seconds before Docker's
SIGKILL, waits for its exit, removes the container and then the volume, and succeeds only when a
list by both labels finds neither. Until V-22's tini, a program that neither ends at the end
of its input nor handles SIGTERM ends only by SIGKILL, 10 seconds after the stop begins.
A Docker error is unavailable, never a stop. A run's state is
read from Docker by both labels: none, `exited` or `dead` is stopped; `created`, `running`,
`paused`, `restarting`, `removing` or `stopping` is running; anything else, or an error, is
unknown.

## The gate and the provider's own user (IFC-059)

Each run is fronted by the kit's TLS gate, bound and advertised on `127.0.0.1`. Containers on an
ordinary Docker network can reach that address, so the gate takes every request only with the
controller's token; this provider's containers have no network at all. The provider runs as the
controller's own OS user, which holds Docker's socket and so can reach every run's stdio through
Docker. No run runs as that user: each runs as user 10001 in its container. The gate closes a
server's stream 45 seconds after its connection goes silent (the kit's `silent_cut_bound`: 30
seconds idle, then 3 probes 5 seconds apart). macOS lacks `TCP_USER_TIMEOUT`, so on macOS
unacknowledged data can hold a connection longer.

## Identity under `run.v1`

The [`run.v1` operation](../../spec/core/operations.yaml) gives the run `CONDUIT_URL` and
`CONDUIT_IDENTITY_DIR` as the run sees them. For a gated run it delivers six files to that
directory. The container can read `ca.crt`, `controller-id`, `jwks.json`, `token`, `tls.crt`
and `tls.key`. The gate also keeps the certificate and key in memory.

The files reach Docker Desktop's virtual machine only over Docker's Unix socket. User 10001
owns the volume's `identity` folder at mode 0700 and each file at 0600. A confirmed stop
removes the volume and its files. If the provider is retired while it owes a stop, the run's
volume keeps its identity files, `tls.key` and `token` among them, on the Docker host until
someone removes it by hand. This provider takes no secrets.

## Owed stops

The kit's rules hold for this provider's one Machine, the computer whose hostname it serves:

- an owed stop blocks every new run there, and the start's answer names the object that owes it;
- a run is admitted only if no other object owes a stop there at the moment its start begins;
- a stop waits only on starts already in progress there, never on staging.

## Not yet conforming

The package stays `partial` until these three non-conformances end.

- **Key placement.** Under `run.v1` the container gets `CONDUIT_URL` and all six identity
  files, `tls.key` among them, on a disk volume. `start-instance.v1` does not allow this.
  For an Instance that is not native, IFC-057 and SEC-025 keep the TLS certificate and key
  at its gate and the controller's address out of it, and deliver private values only by its
  launch message onto a tmpfs. V-26 and V-16a move this package to `start-instance.v1`.
  Until then it is never used for the trial (V-29).
- **The ledger.** The kit's `StateStore` must stay reachable after the provider is retired, and
  INST-005 keeps an owed stop where that retirement does not lose it. This ledger is one file in
  the provider's `CONDUIT_HOME`, which the controller removes with the provider: its owed stops
  go too, and any object labeled for the provider is then left for removal by hand. V-22
  moves the ledger outside the provider's home.
- **The lifetime.** The kit asks the runtime to enforce `maxLifetime` remotely, so that it holds
  when the provider is gone. Here the kit enforces it only while the provider runs. If the
  provider dies, its attach ends and Docker closes the container's stdin: a server that exits at
  the end of its input ends, and one that does not runs until the next start's sweep stops it.
  V-22 enforces the bound on the Docker host.

## Failures and refusals

The provider does not serve while Docker does not answer, or while Docker holds a container or
volume labeled for it that its ledger does not name. Such a refusal at startup is one line on
the program's standard error, naming the variable, file or Docker object and never a value. The
controller closes a package program's standard error, so the owner sees only the provider's
set-up failing at initialize in the runner's diagnostics; run the program by hand with the same
variables to read the line.

A refusal names its setting or step, never a value. The kit puts `staging failed: ` or
`start did not complete: ` before it, and after a start's reason `; tree stopped` or `; stop
could not be confirmed and persisted`:

| When | Reason |
| --- | --- |
| a run is given secrets, at staging | the docker provider takes no secrets in this version; a secret given as a variable would be readable in the container's configuration |
| a run is given package arguments, at staging | the docker provider takes no package arguments in this version |
| `image` is not by digest, at staging | the setting `image` must name an image by its digest, as NAME@sha256: and 64 lowercase hex digits |
| the image is absent, at start | the image that `image` names is not on this Docker host, and the docker provider pulls nothing |
| Docker does not answer | the Docker host at `socket` did not answer |
| Docker refuses a step of a start | Docker refused the STEP, STEP one of `volume`, `container`, `identity files`, `attach`, `start` |

Another Machine, `run.v2` and a registry item get the kit's own refusals.

## Limits

- Standard error is dropped, and Docker keeps no log of a run.
- One docker provider per Docker host. A second one is not detected. The owed-stop rules
  hold within one provider, so a second provider on the same computer would not wait for
  the first one's owed stops.
- No restart, ever: a run that ends stays ended until a new `run.v1`.
- Nothing is pulled; the image must already be on the Docker host.
- The image must declare no `VOLUME` because Docker would give each one an anonymous,
  unlabeled volume that no stop removes.

## Build and check

Rust is pinned to 1.97.1. Run one Cargo command at a time from this directory:

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --release
cargo run --offline --locked --release --bin package
```

The tests build every create body and identity archive without Docker, compare the body whole,
check the Type's Machine and provider rules, the labels, the reading of each Docker state,
the declaration, the ledger and the refusals that need no Docker, and run the program by hand
with a variable missing. One test,
`real_docker_runs_stops_and_leaves_nothing`, needs a running Docker and is ignored unless asked
for with `cargo test --locked --release -- --ignored`. The packer writes `dist/docker.tar.gz` and its
`.sha256` digest with fixed metadata; `target/` and `dist/` are ignored.
