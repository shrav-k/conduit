# Linux images

The `base` target supplies Rust 1.97.1 on Debian Bookworm and tini v0.19.0.
The `codex-worker` target adds the standalone Linux Codex CLI 0.177.3 and
two system files. The proxy runs separately from the published Envoy
distroless v1.40.2 image (D-54). [Release pins](src/lib.rs) identify the
upstream Rust and Envoy indexes and both architectures' downloads. Keep
Envoy unchanged and select it by digest.

## Running a program

Supply a command. Both targets run as UID and GID 10001. PID 1 is
`/opt/conduit/bin/tini -g --`. It forwards signals to the process group,
reaps orphans, preserves standard streams and returns the child's exit
status or 128 plus its terminating signal. An explicit exit can have the
same number. The host supervisor needs separate evidence of a signal (D-68).

Use a read-only root, drop all capabilities and prevent privilege gains.
The Rust image retains setuid and setgid programs such as `su`, `mount`
and `ssh-keysign`. Dropped capabilities and `no-new-privileges` prevent
these programs from granting extra privileges.
Keep the toolchain read-only even where upstream permissions allow writes.
Give the worker executable temporary space at `/tmp` and a fresh state
volume at `/conduit/state`. Docker's initial copy into an empty volume
preserves the private `home` and `codex` directories. A reused volume or
disabled copy can hide them. The bare CLI requires its configured home to
exist. Cargo uses the state volume and the Rust proxies stay on PATH.

The image leaves `/conduit/login` empty. Never seed a login or an Agent
home from an image. The provider starts with an empty object home
(INST-009). The [wrapper](../agent-codex/README.md) selects its own private
client home and links the login file from the login Resource (LGN-013).
The image supplies neither a login nor an isolation decision.

## Worker settings

[Requirements](codex/requirements.toml) constrain the installed client.
[System configuration](codex/config.toml) supplies the analytics default.
Codex 0.177.3 has no analytics requirement. A project or runtime setting
can override the default even if the user layer is ignored.

| Restriction | Status in the worker | Who can bypass it |
| --- | --- | --- |
| Plugins off | conditional on the unchanged, read-only image | A Docker socket holder or anyone replacing the image |
| Feedback off | conditional on the unchanged, read-only image | A Docker socket holder or anyone replacing the image |
| Metrics export off | conditional on the unchanged, read-only image | A Docker socket holder or anyone replacing the image |
| ChatGPT subscription login only | conditional on the unchanged, read-only image | A Docker socket holder or anyone replacing the image |
| Analytics off for managed turns and resumes | conditional on the wrapper supplying `-c analytics.enabled=false` | Anyone who can replace or bypass the wrapper or change the launch arguments |
| Analytics off for a bare CLI | advisory | A caller or project author with a higher-priority setting |

These terms describe each restriction (ACC-038). An enforcement failure is
an error. Instance labels such as `native`, `shared` and `isolated` describe
the Instance separately. Vendor update checks stay enabled. Conduit's
attribution, usage reports and failure reasons remain available.

## Build and verify

Run these steps only in a scheduled Docker window under the **Docker windows**
row of the hand-step ledger in [PLAN.md](../../PLAN.md). Limit each Cargo
invocation to two jobs.

Check for tag collisions. From this directory, with the pinned Rust image
available locally, build in order.

```sh
docker build --platform linux/arm64 --target base -t example.org/conduit/base:0.1.0 .
docker build --platform linux/arm64 --target codex-worker -t example.org/conduit/codex-worker:0.1.0 .
```

The build checks each download before use. The root-owned `/etc/codex`
directory is 0755 so the worker can reach its two 0644 files. The build
checks access as UID 10001 before probing the version. It also
checks the SHA-256 and ELF layout of `/opt/codex/bin/codex` against the
selected architecture. No npm launcher runs.
The wrapper accepts stable 0.177.x and checks the file that runs. Native
Linux provenance remains `unverified`. A writer of the installation can
substitute a program. Neither a version nor a download checksum establishes
the final image identity.

Retain a local OCI export. Verify the platform manifest, its configuration
and every ordered layer against the loaded image, then compare the installed
executable with the verified release. Record the reviewed manifest digest
independently of the tag and local ID. Verify that binding again at use
and reject mounts that hide the installation or system files. A rebuild or
a derived image needs a new proof. To update, review both architectures'
inputs, rebuild and repeat the checks. Never update a running image in place.

`cargo test --release --locked` checks pins, build order, system files,
build context and cleanup selection without Docker. For the separate
window, pull the pinned Envoy reference and record the two local IDs
in `IMAGES_TEST_BASE_ID` and `IMAGES_TEST_WORKER_ID`. Supply the
independently checked worker platform digest in
`IMAGES_TEST_WORKER_MANIFEST`. The operator verifies the OCI chain.
Tests check the local IDs and run by ID without pulling.

```sh
RUST_TEST_NOCAPTURE=1 cargo test --release --locked --test window -- --ignored --test-threads=1
```

Record the tool versions, writable directories and proxy counts displayed
on success. Cleanup checks both labels, the planned name and the recorded
ID. After an interrupted create it requires a unique match to the planned
name and both labels. Leave ambiguous objects for operator review.

The window targets Linux arm64. No window result or amd64 run is claimed
here. The checks cover the following.

- Base ownership, tool versions, PID 1, binary streams and exit status.
- Stop latency, process-group delivery and orphan reaping.
- Fresh volume permissions, native payload hash and ELF layout, direct
  and held-file versions, and offline refusal of a dummy API key.
- Bare `login status` and a prompted `exec` must both report no login.
  Two `control.invalid` requests bracket the proxy log. Each must add
  exactly one entry within 20 seconds. The test allows 12 seconds for
  buffered records before the second request and again before checking
  that the log is stable. Missing or duplicate controls fail. Only
  `chatgpt.com` may pass. Attempts at `ab.chatgpt.com` or `github.com`
  fail the check even when refused. Refused `api.github.com` update and
  `auth.openai.com` requests are counted separately. Only these six
  `ExtraHosts` names are observed over TCP with a TLS server name. The
  probe misses UDP traffic and unmapped names. Regional `oaiusercontent.com`
  hosts, for example, can fail DNS before the proxy sees them.
- Envoy repository digest, platform and release version.

This probe cannot establish universal silence or attribute a missing request
to one setting. It exercises no interactive feedback, real subscription
flow or signed-in turn. The Linux wrapper, provider deployment and
integrated login and work checks remain separate work.
