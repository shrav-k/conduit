# Work order 431b: a worker and a coordinator reach one tracker through the engine, each in its role (DEC-215, DEC-216)

You are a Codex worker carrying out one work order in this repository. Read
[AGENTS.md](../../AGENTS.md), its section "If you were given a work order" above all, then this
order. Report in the shared schema, `004-i2-01-vectors-and-first-start.schema.json`; leave
`vectors` empty, since no case changes. This order needs no network, and every crate it builds is
cached: run cargo offline, give every cargo command `CARGO_NET_OFFLINE=true` in its environment so
that a cargo a test starts inherits it, and if a crate is missing, stop and report, and fetch
nothing. Run one cargo command at a time, and not `tools/gate.py` or the whole engine suite. Never
print a whole large file, diff or log: use `head`, `tail`, `grep`, `sed -n` or a count. Never run
`env`, `printenv`, `set` or `export -p`, never print an environment variable's value, and never
read or print a key, a token or any credential, even one a test made. Run no `conduit` outside a
test, no `codex` or `claude`, and sign in nowhere. Open no store but one a test makes in a
temporary directory: never the dogfood's. Prefix each `python3` with `PYTHONDONTWRITEBYTECODE=1`.
Every file you write is public: no absolute local path, user, machine or account name, or private
repository name.

This order reaches no Linear host: the only service is the stand-in order 431 built, and its key
is synthetic.

## What and why

**The owner's words.** [DEC-215](../decisions/log.md#dec-215-2026-12-01-all-tracking-moves-to-a-tracker-reached-through-conduit):
"Move all tracking"; [DEC-216](../decisions/log.md#dec-216-2026-12-01-the-tracker-and-linear-packages-are-new-general-packages):
"New general packages (Recommended)". This order moves no tracking: it adds one engine test.

**Today**, on `main` once order 431 has merged. `packages/tracker` holds the contract (eight
operations; capabilities `issue-reading.v1`, `issue-working.v1`, `issue-coordinating.v1`,
`issue-answering.v1`; templates `read`, `work`, `coordinate`, `answer`; filter `issue-scope.v1`).
`packages/linear` implements it with Type `team.v1`, tested against
`packages/linear/stand-in` through MCP alone. No test yet shows the roles through the engine: a
worker's Conduit from `work` refused what `work` does not list, and the key kept from both Agents
and from every record. `engine/crates/shell/tests/s2.rs` shows the pattern for S2: it builds each
package offline, starts the v1 stub's binary, serves the engine, and scans the store and every
reply for the synthetic key (`Audit`, `contains_marker`).

**Dependencies.** The test needs no new dev-dependency: `s2.rs` already uses everything it needs
(`tempfile`, `serde_json`, `axum`, `rmcp`, `tokio`, the `package_target` and `wait_support`
modules), all in `engine/crates/shell/Cargo.toml` today. The archives and the stand-in are built
by cargo in their own directories, offline, as `s2.rs` builds S2's, from crates order 431 left
cached. `Cargo.toml` and `Cargo.lock` stay as they are.

**Preservation tests** ([the tests](../../HOW-WE-WORK.md#preservation-tests); HOW-WE-WORK rule 1):
2, each role's access is one Conduit, and what it does not list is refused (ACC-001); 3, one team
Resource and one key, owned by the Pool, shared by both Agents and copied to neither; 7, each
request is recorded under its Agent. HOW-WE-WORK rule 8: the refusals are the access this test
exists to show, so it asserts them, and the stand-in's request count shows nothing reached it.

**Should this exist** ([HOW-WE-WORK rule 3](../../HOW-WE-WORK.md#1-the-rules-of-the-work)). Yes:
it is S2's existing test pattern applied to the general packages; no tool outside Conduit can
show Conduit's own refusals. Not taken: extending `s2.rs` (S2 stays as its evidence, DEC-216).

**When it runs.** After order 431 merges. Through Conduit: one Codex worker turn, the blind Codex
verifier alone (an engine test, no text a person reads,
[DEC-189](../decisions/log.md#dec-189-2026-11-24-the-claude-reader-reads-text-facing-orders-only)),
one fix turn, the gate (DEC-046, DEC-033). The coordinator's, open to the owner's strike
([DEC-029](../decisions/log.md#dec-029-2026-11-20-who-decides-and-who-does)): the test's name and
its fixture.

**Stop rule.** Stop, change nothing further, and report only for a contradiction between promises
(give both), a step needing a change outside Scope (give its failing line), a file outside Scope
that must change, a crate missing from cargo's cache, or a test that would reach the network.
Where this order's wording contradicts a promise it does not change, the promise governs: apply
it and list it under `own_choices`, with every choice no decision governs.

## The decisions

Read first `engine/crates/shell/tests/s2.rs` (its `artifacts`, `cargo`, `Audit` and
`s2_one_login_two_restrictions`), `packages/linear/README.md`, `packages/linear/stand-in/README.md`
and `packages/tracker/README.md`; then ACC-001, ACC-008, IFC-018, IFC-026, SEC-011 and SEC-014.

1. **The file** `engine/crates/shell/tests/tracker.rs`, with `mod package_target;` and
   `mod wait_support;` as `s2.rs` has. Copy what it needs of `s2.rs`'s helpers into it; change
   nothing in `s2.rs`. It builds `provider-file`, `tracker` and `linear` (the last with
   `--bins` first) and runs each one's `package` binary, offline and `--locked`, then builds the
   stand-in's binary and starts it with a fixture of `SYN-1` and `SYN-2` in one team, reading its
   connection file without printing it.
2. **The test** `tracker_worker_and_coordinator_share_one_login`. A Pool owns a `provider-file`
   secret holding the stand-in's synthetic key and a `team.v1` Resource whose `apiKey` references
   it, with a Conduit from the Resource to the secret listing core `get-secret.v1`. Agent
   `worker` holds a Conduit from `example.org/conduit/tracker#work` with `issue-scope.v1` of
   `SYN-1` and a deadline an hour ahead; Agent `coordinator` one from `#coordinate`, unfiltered.
   - The worker's `comment-issue.v1` on `SYN-1` succeeds, and the comment is on the stand-in.
   - The worker's `comment-issue.v1` on `SYN-2` reports refused with the filter named in
     `io.github.shrav-k.conduit/restriction` (IFC-026); the stand-in's count does not move.
   - The worker's `create-issue.v1` and `close-issue.v1` are not dispatched and report refused
     (ACC-001); the stand-in's count does not move.
   - The coordinator's `create-issue.v1` succeeds and its `close-issue.v1` on the new issue,
     resolution `completed`, answers `closed: true`.
   - Then no byte of the store directory, of any reply, or of the engine's and providers' output
     holds the synthetic key (`Audit::scan` and `Audit::bytes`, as `s2.rs` uses them).
   Bound each wait with `wait_support`, as `s2.rs` does.
3. **Failing first.** Write the test, run it once before any helper it needs is complete, and
   report its failing line; then its passing line. Report the reason the engine gave for the
   worker's create and close.
4. No fragment under `spec/changes/` and none under `conformance/expected-failures/`: no promise
   or case changes. `engine/STANDING.md` does not change, since the engine's `tests/` are not
   read; `promise_standing.py --check` confirms it.

## Start check

From the repository root. Any line that prints otherwise means stop, change nothing and report it.

```sh
git status --short | wc -l | tr -d ' '  # 0
git log --oneline -50 | grep -c 'Work order 431:'  # 1
ls packages/tracker/contracts.yaml packages/linear/conduit.yaml packages/linear/stand-in/Cargo.toml | wc -l | tr -d ' '  # 3
grep -cE '^  name: (work|coordinate)$' packages/tracker/contracts.yaml  # 2
grep -c 'name: team.v1' packages/linear/contracts.yaml  # 1
ls engine/crates/shell/tests/tracker.rs 2>/dev/null | wc -l | tr -d ' '  # 0
grep -cE '^(tempfile|axum|rmcp) = ' engine/crates/shell/Cargo.toml  # 3
grep -c 'async fn s2_one_login_two_restrictions()' engine/crates/shell/tests/s2.rs  # 1
```

Where a line moved, work from where it stands and list it under `own_choices`.

## Scope

Create `engine/crates/shell/tests/tracker.rs`. Not: `s2.rs`, any other engine file, a
`Cargo.toml` or `Cargo.lock`, `packages/`, `experiments/`, `spec/`, `conformance/`, `docs/` or
`tools/`. A package fault the test finds is reported, not fixed here.

## Done when

```sh
(cd engine && CARGO_NET_OFFLINE=true cargo test --offline --release -p conduit-shell --test tracker 2>&1 | grep -c '^test result: ok\. 1 passed')  # 1; today the file is absent
```

```sh
export PYTHONDONTWRITEBYTECODE=1
(cd engine && cargo fmt --all -- --check)
(cd engine && CARGO_NET_OFFLINE=true cargo clippy --offline -p conduit-shell --all-targets -- -D warnings 2>&1 | tail -1)  # Finished
(cd engine && CARGO_NET_OFFLINE=true cargo test --offline --release -p conduit-shell --test s2 2>&1 | grep -E '^test result:|FAILED|panicked')  # only "test result: ok." lines
for t in check_docs check_private_paths; do python3 tools/$t.py | tail -1; done  # Errors: 0, twice
python3 tools/promise_standing.py --check | tail -1  # Errors: 0
git diff --check  # prints nothing
git status --short -uall | sed 's/^...//' | grep -vxE 'engine/crates/shell/tests/tracker\.rs' | wc -l | tr -d ' '  # 0
```

Your report gives what the test does; its failing line, then its passing line; the engine's
reason for the worker's create and close; your own choices; and every check's last line. Stage
nothing.

## What follows

As order 431's What follows: the conformance order for IFC-018 and IFC-019, the owner's real
workspace and key, the order that moves the tracking (DEC-215), and the dogfood's declarations.

## Record

Run on 2026-12-01 and 2026-12-02 through Conduit itself, in Pacific time, on `main` at
`ab0ed463`, the merge of order 431. Before dispatch the coordinator checked the text against
what order 431 merged (the operations, capabilities, templates, `team.v1`, the stand-in's binary
and fixture form, the helpers of `s2.rs`, the shell's dependencies and the promises named); every
name and path matched, and the text was not changed.

**The build took two turns, because the first was cut off.** Worker-4's first turn, a Codex
worker in a new conversation, started at 23:18 on 12-01. The machine slept on battery from about
23:28, and the turn stalled with `tracker.rs` and the package builds written but no report. On
the owner's word ("Yes end the stalled call") the coordinator ended the call at 14:25 on 12-02;
it exited 143. A second turn, in a new conversation and the same working directory, 14:26 to
14:37, was told the files left were unverified, read `tracker.rs` against the order, kept and
completed it, and reported for the whole change. The start check printed as expected but for
the two status-dependent counts (the order's own file and the `tracker.rs` already present). The
first turn's run is not known; the second obtained its failing line by leaving a new helper
(`assert_secret_route`) unfinished ("not yet implemented: shared secret route assertion helper
is not complete"), then its passing line. The engine's answer to the worker's create and close:
error -32602, reason `refused`, "No tool named tracker.create-issue.v1 is presented to this
instance. tracker.create-issue.v1 is refused under ACC-001: No open Conduit from the caller to
the target as named lists the operation." (and the same for close).

**What the test shows.** One Pool owns a `provider-file` secret and a `team.v1` Resource whose
`apiKey` references it, read through one Conduit listing core `get-secret.v1`, once, recorded
with no inputs or outputs. The worker is offered four tools and the coordinator seven. The
worker's comment on `SYN-1` succeeds and the coordinator reads it back from the stand-in; its
comment on `SYN-2` answers refused, `isError: true`, the received `issue-scope.v1` filter under
the restriction key, no outcome and no issue, and the stand-in's request count does not move;
its create and close are refused before dispatch (no `invocation-dispatched` record) and the
count does not move. The coordinator creates `SYN-3` and closes it with `completed`, answering
`closed: true`. Each request, refused or not, has one `request-ended` record under its own
Agent. Neither generated stand-in token appears in the store directory, any reply or Agent
message, the engine's serve and CLI output, or the stand-in's output.

**The worker's own choices.** `#work` declares no inputs, and an instance may neither add a
`spec` nor give an undeclared argument (INS-001, INS-003), so the order's "a Conduit from
`example.org/conduit/tracker#work` with `issue-scope.v1`" cannot be met as written: the test
reads `#work` from the tracker's `contracts.yaml` and declares a local template `scoped-work`
with the same capability and four operations and the filter under `requirements`; the
coordinator's Conduit is from `#coordinate` directly. Also: S2's helper pattern kept (scripted
MCP clients, raw Agent-message audit, temporary stores, cleared child environments, bounded
waits, loopback-only clients); team `SYN`, the new issue expected as `SYN-3`; a nested
target-cache mapping for the stand-in, since `package_target` takes only top-level package
directories; both generated stand-in tokens audited.

**The blind read**, the Codex verifier alone (`root-verifier-4.turn.v1`, new conversation),
as the order names under DEC-189, 14:39 to 14:42. It judged the local template sound (INS-014,
OBJ-012, CON-018) and granting exactly `#work`'s four operations, and found one must: the key
audit did not observe the provider's stderr or its non-JSON stdout. The coordinator's ruling:
the engine's runner gives each provider process a null stderr and drops provider stdout lines
that are not JSON-RPC, so those bytes reach no store, reply, record or log, and the test cannot
observe them without changing the engine or what the provider runs; the test is to claim
exactly what it audits. The coordinator added one should: the record of each refused request is
to name the refused operation.

**The fix turn**, worker-4 in the same conversation, 14:43 to 14:48: a comment at the audit
naming what is scanned and what is not (the provider's discarded output, whose redaction
`packages/linear`'s own tests cover), and `recorded` now checks the full tracker operation of
every request whose record holds one; a deliberately wrong expectation passed the old helper and
failed the new one. Its finding: the records of the two ACC-001 refusals hold no `operation`
(their fields are `caller`, `conduit`, `consumer`, `reason`, `refusalTier`, `ruleId` and
`tool`), so for those the test checks `tool` instead, weakening nothing.

**The confined re-read**, the Codex verifier in a fresh conversation, 14:49 to 14:51, passed
with no finding: the comment true to what the code scans, the operation checked for every
request, the succeeded branch's check kept. It had no snapshot before the fix; the coordinator
compared the two wip commits: one assertion moved into the new branch, none removed.

**Open to the owner's strike**: the order's choices, the coordinator's (the test's name and its
fixture); the reading that the order's "providers' output" is met by what reaches the engine,
with the provider's discarded stderr and non-JSON stdout stated as unobserved; the should added
to the fix turn; and each own choice of the worker's named above, the local `scoped-work`
template above all. Two questions for the owner, not ruled here: whether the tracker's `read`,
`work` and `answer` templates should declare scope inputs so that a scoped Conduit can be made
from them directly (an order on `packages/tracker` and `linear`'s pin), or a local template stays
the way; and whether a refusal made before dispatch should record the operation the tool's name
resolves to (core `record.v1` holds "the operation, by its qualified reference", each field
"where it applies"), which would be an engine order with a vector.

**Leftover shoulds and nits**: none.

The gate's run on the squash is the coordinator's, at the merge.
