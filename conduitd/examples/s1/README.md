# Live S1 project

This is S1's fixture project with the Claude Code and Codex packages at 0.2.0. It uses their
`.v1` Types with both reach inputs false on each Agent template. `turn-a` and `turn-b` authorize the root
Interface to request explicit model turns; setup itself starts none.

The `s1` Fleet owns both Agents (FLEET-002). Submission sets up the Fleet before its
Agents, and Agent setup uses root’s `s1` default Conduit (ACC-033, FLEET-005).
`root-workspace` remains the explicit route to the Resource-owning Pool.

The checked-in Agent digests pin the metadata-only archives in
[the contract fixtures](../../../conformance/fixtures/agents/agent-claude-code/README.md), so
[the registration vector](../../../conformance/language/registration/live-agents/case.yaml)
can run on any host. Those archives contain no executable. The retained filesystem fixture
uses a registry package item, which the current runner refuses under D-51. This walkthrough
does not run in this build with that fixture unchanged: replace the implementation's `package:`
item with a `command:` item naming a local executable before preparing a live run.
Before a live run:

1. In each package directory, run `cargo run --release --bin package`.
2. Copy this project to a fresh local directory. In its `conduit.yaml`, replace each Agent
   digest with `sha256:` followed by its host archive's printed hash. Keep the address and
   version unchanged. The controller never silently replaces a submitted digest.
3. In `objects.yaml`, set the shared/history roots to two existing directories, separate
   from the controller store and every Agent working directory.
4. Initialize a fresh store and start serving. In another terminal, install the filesystem and
   history fixture archives, then both host Agent archives, and submit the copy:

   In the repository root, write `conduitd.yaml` with the startup configuration:

   ```yaml
   role: controller
   store: file
   storeDirectory: /tmp/conduit-live-store
   secretsDirectory: /tmp/conduit-live-secrets
   ```

   ```sh
   conduitd/target/release/conduitd controller init --config conduitd.yaml
   conduitd/target/release/conduitd run --config conduitd.yaml
   # In another terminal; use the SHA-256 pins of the matching archives:
   conduitd/target/release/conduit install --store /tmp/conduit-live-store conformance/fixtures/s1/archives/filesystem.tar.gz#SHA256
   conduitd/target/release/conduit install --store /tmp/conduit-live-store conformance/fixtures/s1/archives/history.tar.gz#SHA256
   conduitd/target/release/conduit install --store /tmp/conduit-live-store /absolute/agent-claude-code.tar.gz#HOST_SHA256
   conduitd/target/release/conduit install --store /tmp/conduit-live-store /absolute/agent-codex.tar.gz#HOST_SHA256
   conduitd/target/release/conduit submit --store /tmp/conduit-live-store /absolute/live-project
   ```

In another terminal, request turns explicitly:

```sh
conduitd/target/release/conduit tools --store /tmp/conduit-live-store --as agent-a
conduitd/target/release/conduit call --store /tmp/conduit-live-store \
  turn-a.turn.v1 '{"message":"List the project directory using its controller tool and report the result."}'
conduitd/target/release/conduit call --store /tmp/conduit-live-store \
  turn-b.turn.v1 '{"message":"List the project directory using its controller tool and report the result."}'
```

The executable `claude` or `codex` must be on the runner's permitted PATH. Both clients use
the owner's shared subscription login. These commands start real model work only at call;
work order 023 did not run them. The admin's
[closeout plan](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/first-build/increment-3/closeout-results-2026-11-10.md#how-to-run-the-open-checks) supplies the
sentinels, evidence and further checks needed before claiming increment 3 complete.
