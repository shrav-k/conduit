# A91: root adopts client operations

Experiment 034, pre-registered by [work order 439](../../docs/work-orders/439-root-adopts-operations-probe.md).
The owner authorized dispatch and the register entry. The coordinator chose A91 and 034, the
steps, the double's form, the reading rule below and the test names, all open to the owner's
strike. No option below has been chosen by the owner.

Q1: can root on an established store whose management Conduit lacks `admit-client.v1` and
`remove-client.v1` gain those operations by registering and opening its own Conduit? Under what
tool names, and with what attribution in the records? Q2: what happens when today's code with
contracts lacking those operations opens a store that already lists them?

The three options are **adopt**, registering and opening a root-consumed Conduit under today's
promises; **migrate**, a new explicit command on a stopped store; and **add-only at start**, a
build adding operations from templates to root's declared Conduits at open. This probe implements
neither migration nor addition at open. It changes no engine or language promise.

## Arms and steps

The binary accepts no arguments. All stores and the copied specification are temporary and
removed at exit. It uses the shell library and `MissingExecutor`, starts no server or external
process, and never reads client token files. It reports only their directory entry count.

- A0 first starts a store, stops it, removes only the two operation references from root's
  management Conduit in `state.json`, preserves its mode and reopens. It calls
  `management.admit-client.v1`; unless refused, A1–A6 are skipped.
- A1 registers a framed Conduit template `client-operations` and its instance `clients`, whose
  consumer is root and whose target is management. SCT-001 accepts framed documents only on the
  wire; sectioned inline and referenced spellings translate to this form before registration.
  SCT-008 requires explicit endpoints, rather than root's `consumes` section. This is the
  worker's document-form choice; it is not an owner ruling.
- A2 opens `clients` with `access.open.v1`.
- A3 asks `schemas::publish` over a `PublicationView` for tool names; it invents no names.
- A4 calls each published admission name, then each removal name, inspecting root's client
  status and counting client-directory entries after each call.
- A5 stops and reopens the store, then repeats the publication observation.
- A6 closes `clients`, then observes publication and the added records.
- B0 copies `spec/` and removes only YAML list items naming the two operations and their two
  Operation documents under `spec/core/`. It reports edits per file and loads the context.
- B1 opens a store made by today's build under the double, observes preflight, management
  publication, inspection, admission and whether the stored operation list changed.
- B2 opens that store under today's context and observes the list and publication again.
- B3 first starts a store under the double, opens it under today's context and compares its
  list and admission answer with A0.

Each stdout line is one JSON object with `arm`, `step` and `observed`. Records are projected to
kind, actor/caller kind and name, operation, Conduit name and opening provenance, without inputs.
Exit 0 means all applicable steps ran, including recorded refusals and dependent skips; exit 1
means the harness failed. The four tests verify isolation, fixture edits and output shape, not
engine outcomes.

## Reading rule, copied before the run

- **Option 1 (adopt)** works today if A1 registers, A2 opens, A3 publishes a name for
  `admit-client.v1` and A4 succeeds, and its cost is the name A3 shows beside
  `management.admit-client.v1`; else it needs a language change, named by the promise of the
  first refusal.
- **Options 2 and 3** are not built and not tested. Both leave root's declared list holding
  operations a build before them does not know, so B1 says what a rollback to such a build
  meets: if B1 opens and serves the rest, a binary rollback across either stays possible for
  this change; if B1 fails to open, either makes each such update one-way.
- **What the double does not show**: an older build's code; only its contracts are older.

## Build and run

The recorded sequence began in `probe/` with `CARGO_NET_OFFLINE=true cargo build --offline`,
which updated the copied engine lockfile. After correcting a compilation error, the build
completed with `CARGO_NET_OFFLINE=true cargo build --offline --locked`. All subsequent cargo
build and test commands were locked. The four harness tests were run individually with
`CARGO_NET_OFFLINE=true cargo test --offline --locked --release --test probe TEST_NAME`, using
these test names:

- `probe_writes_only_in_its_temporary_directories`
- `probe_store_lacks_only_the_two_operations`
- `probe_double_removes_only_the_two_operations`
- `probe_prints_one_object_per_step`

Those release tests built `target/release/adopt-probe`. That binary was run once for the recorded
evidence with an empty environment containing only `PATH=/usr/bin:/bin` and `HOME` and `TMPDIR`
both naming one newly made empty temporary directory. Stdout was captured, the UTC date recorded,
and the directory removed afterward. Python's `subprocess.run` with an explicit environment
provided the cleared environment without invoking the forbidden `env` command. Python commands
were prefixed with `PYTHONDONTWRITEBYTECODE=1`.

The [results on 2026-12-04](results-2026-12-04.md) quote the single evidence run and apply
the reading rule. The diagnostic formatter was corrected afterward, as the results disclose;
the quoted evidence was preserved and the evidence run was not repeated.
