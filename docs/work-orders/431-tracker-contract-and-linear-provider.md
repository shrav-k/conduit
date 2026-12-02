# Work order 431: a vendor-neutral `tracker` contract package and a Linear provider behind it, tested against a stand-in (DEC-215, DEC-216)

You are a Codex worker carrying out one work order in this repository. Read
[AGENTS.md](../../AGENTS.md), its section "If you were given a work order" above all, then this
order. Report in the shared schema, `004-i2-01-vectors-and-first-start.schema.json`; leave
`vectors` empty, since no case changes. This order needs no network, and every crate it builds is
cached: run cargo offline, and if a crate is missing, stop and report, and fetch nothing. Run one
cargo command at a time, and not `tools/gate.py` or the whole engine suite. Never print a whole
large file, case, diff or log: use `head`, `tail`, `grep`, `sed -n` or a count. Never run `env`,
`printenv`, `set` or `export -p`, never print an environment variable's value, and never read or
print a key, a token or any credential, even one a test made. Run no `conduit`, no `codex` or
`claude`, and sign in nowhere. Prefix each `python3` with `PYTHONDONTWRITEBYTECODE=1`. Every file
you write is public: no absolute local path, user, machine or account name, or private repository
name.

This order reaches no Linear host. Every key is a synthetic token a test makes and never prints,
and every service a test meets is the stand-in of decision 5. Use no real workspace, team, user or
issue name: identifiers are `SYN-…`, as the S2 stub's are.

## What and why

**The owner's words.** [DEC-215](../decisions/log.md#dec-215-2026-12-01-all-tracking-moves-to-a-tracker-reached-through-conduit):
"Let's start, I can give you a real linear workspace for this"; how far DEC-194 is reopened ->
"Move all tracking". [DEC-216](../decisions/log.md#dec-216-2026-12-01-the-tracker-and-linear-packages-are-new-general-packages):
how the packages are made -> "New general packages (Recommended)": new packages `tracker` and
`linear` at 0.1.0, for general use, qualified against a stand-in only until the live run, S2
untouched.

**The purpose.** The project's tracking is to be held in a ticket tracker reached through
Conduit, as a real test of the language. Tickets are data in the external service. The Resource
is the tracker: one team behind one login, owned once by a Pool. A Pool of tickets, or a Resource
per ticket, is a misuse and this order builds neither.

**Tracking.** DEC-215 supersedes DEC-194 and DEC-031's answer on tracking: all tracking moves to
the tracker. This order moves none of it. It builds the two packages and tests them against a
stand-in; no ROADMAP row, open item or question leaves the repository, and no service is
contacted. Order 431b adds the engine test; the move itself is a later order.

**Today**, on `main` at `6537a5dd`. Scenario S2 ships `packages/scenario-s2-linear-restrictions`
0.1.0 (contracts only: `read-issue.v1`, `list-issues.v1`, `update-issue.v1` of title and
description; `issue-reading.v1`, `issue-writing.v1`; the filter `issue-scope.v1`, a nonempty list
of issue identifiers and a `deadline`), `packages/scenario-s2-linear` 0.1.0 (Type
`linear-aware.v1`, a Linear GraphQL MCP server that applies `issue-scope.v1` itself, captures the
key at startup, redacts it from every line it writes, and fails closed on a call without
Conduit's metadata, `filters` among it) and the read-only `packages/scenario-s2-linear-adapter`.
Each says "not for general use". Their tests use `experiments/013-s2-shared-login/linear-stub`,
frozen as "S2 Linear stub v1" (a library and a binary), with no create, comment, workflow state
or close. The token follows `packages/github`: the Pool owns a secret
Resource, the provider's Resource has a Conduit to it listing core `get-secret.v1`, and the
engine delivers the value to the provider's process; no Agent holds it.

**Preservation tests** ([the tests](../../HOW-WE-WORK.md#preservation-tests); HOW-WE-WORK rule 1):
2, each role's access is one Conduit from a standard template, inspected and closed as any other;
3, the team and its key are owned once by the Pool and never copied to an Agent: tickets stay in
the service, and no Resource or Pool is made per ticket; 4, the contract names no vendor, and
GitHub Issues can implement each operation (decision 1); 5 and 8, the answer is a capability any
Interface may hold, not a rule that assumes root or one owner, so no operation is
`reservedToRoot` (CTR-009); 6, no operation starts model work, and the provider never retries a
write; a write it cannot confirm is `unknown` (OPS-012); 7, each write is a recorded request
(CTR-004), and an answer counts only when written through the answer operation (decision 2);
9, `issue-scope.v1` is applied by the provider at the call, and an unconfined v0 Agent can still
reach a key store with its own tools (DEC-018): the README says the filter is mediated by the
provider, not enforced outside Conduit.

**Should this exist** ([HOW-WE-WORK rule 3](../../HOW-WE-WORK.md#1-the-rules-of-the-work)).
Linear's own MCP server signs in by OAuth (A82) and applies no Conduit filter, so it cannot
serve a worker scoped to one issue (IFC-019, CON-022). A
Linear API key reaches what its user reaches in the workspace, and a GitHub fine-grained token
narrows to repositories, never to one issue: the per-issue scope, per-role operations and the
key kept from Agents are connection and access, Conduit's own (DEC-003). Not taken: one Resource
per ticket (test 3); a vendor field in the contract; a new filter (the carried `issue-scope.v1`
covers the roles); answers as a label or a custom field (not portable to GitHub Issues as one
write); changing S2's frozen stub (S2's evidence, DEC-216).

**When it runs.** On `main` at `6537a5dd` or later. Through Conduit: one Codex worker turn, the
blind Codex verifier and the Claude reader at once (READMEs and refusals,
[DEC-189](../decisions/log.md#dec-189-2026-11-24-the-claude-reader-reads-text-facing-orders-only)),
one fix turn, the gate (DEC-046, DEC-071, DEC-033). By ruling 89 each decision says what must
hold; how is yours. The coordinator's, open to the owner's strike
([DEC-029](../decisions/log.md#dec-029-2026-11-20-who-decides-and-who-does)): the names, the
identifier pattern, the open/closed model, the answer marker, the stand-in's place, the records
setting and the test names.

**Stop rule.** Stop, change nothing further, and report only for a contradiction between promises
(give both), a step needing a change outside Scope (give its failing line), a file outside Scope
that must change, or a test that would reach the network. Where this order's wording contradicts
a promise it does not change, the promise governs: apply it and list it under `own_choices`, with
every choice no decision governs.

## The decisions

Read first both S2 packages' contracts, sources, tests and READMEs, the stub's README and
`src/`, and `packages/github/contracts.yaml`; then CON-001, CON-022, CTR-002, CTR-004, CTR-009, IFC-006, IFC-018,
IFC-019, IFC-026, MAN-017, OPS-012, PKG-031, SCH-016, SEC-001 and SEC-014. Wrap each insertion at
its file's width.

1. **`packages/tracker`, address `example.org/conduit/tracker`, version 0.1.0**, contracts only,
   as `scenario-s2-linear-restrictions` is (crate `conduit-tracker`, the packaging binary alone).
   No Type and no vendor word. An issue is **open or closed**; its `state` is the service's own
   state name. Identifiers are service-assigned strings matching
   `^[A-Za-z0-9-]{1,64}$` with `not: {pattern: '^-|[^A-Za-z0-9-]'}` (SCH-016), compared
   exactly. An issue in answers has `identifier`, `title`, `description` (text or null), `state`,
   `closed` (boolean) and `updatedAt`; `read-issue.v1` adds `answer` (text or null, decision 2)
   and `comments` (at most the 50 newest, each `{body, createdAt, answer}`, `answer` a boolean).
   No relations, parent or sub-issues. Every operation has `openWorldHint: true`, closed schemas,
   no `reservedToRoot`, and starts no model work.

   | Operation | Input | Effect |
   | --- | --- | --- |
   | `read-issue.v1` | `issue` | none |
   | `list-issues.v1` | `limit` ≥ 1 | none; S2's order, scope before limit |
   | `update-issue.v1` | `issue`, `title` and/or `description` | as S2's |
   | `create-issue.v1` | `title`, optional `description` | a new open issue in the Resource's own tracker; answers it |
   | `comment-issue.v1` | `issue`, `body` (nonempty) | adds one comment |
   | `set-issue-state.v1` | `issue`, `state` | moves an open issue to another open state; a closed state or a closed issue fails, changing nothing |
   | `close-issue.v1` | `issue`, `resolution`: `completed` or `not-planned` | closes it |
   | `answer-issue.v1` | `issue`, `answer` (nonempty) | records the answer (decision 2) |

   Read and list set `idempotentHint: true` and no `effect`; the six writes set it false and
   declare an `effect`. Capabilities (CON-001: a Conduit holds one, and may list fewer of its
   operations):
   - `issue-reading.v1`: read, list (a read-only implementation stays eligible);
   - `issue-working.v1`, the worker's: read, list, comment, set-state;
   - `issue-coordinating.v1`: read, list, update, create, comment, set-state, close;
   - `issue-answering.v1`: read, answer. The coordinator's capability does not hold it.

   Templates (PKG-031): `read`, `work`, `coordinate` and `answer`, each naming its capability
   and listing all its operations. **`issue-scope.v1`** is S2's, carried over with its inputs
   and F1 to F6, extended: F2 covers every operation that takes `issue`; `create-issue.v1` is
   forbidden under any `issue-scope.v1` filter, since no new issue is in its list. GitHub Issues
   maps each: read, list, update, create, comment; close with `state_reason`; `set-issue-state.v1`
   with "open" as its one open state or labels, at its provider's choice; an answer as a comment.
2. **The answer.** `answer-issue.v1` writes one comment whose first line is exactly
   `Answer recorded through Conduit.`, then an empty line, then `answer`. `comment-issue.v1`'s
   `body` schema refuses a body beginning with that line (`not: {pattern: …}`). A comment is an
   answer only when it begins with that line and was written by the Resource's own login; read's
   `answer` is the newest such comment's text after the marker, or null. The contract says so.
3. **`packages/linear`, address `example.org/conduit/linear`, version 0.1.0** (crate
   `conduit-linear`, binary `conduit-linear`), copied from `scenario-s2-linear`. Its manifest
   pins `example.org/conduit/tracker` 0.1.0 by the digest `cargo run --release --bin package`
   prints in `packages/tracker`. Type `team.v1`, family Resource: schema `{baseUrl, team, apiKey}`,
   all required, no other key; `baseUrl` and `apiKey` as `linear-aware.v1`'s (a test clock only
   if the tests need one: then optional, as S2's); `team`, the team's key,
   `^[A-Z0-9]{1,10}$` with `not: {pattern: '^[0-9]|[^A-Z0-9]'}`. It offers the four capabilities, maps all eight operations to item
   `#linear`, requires nothing, and keeps `records: {inputs: true, outputs: false}`. The item:
   `command: [bin/conduit-linear]`, `environment: {LINEAR_BASE_URL: /baseUrl, LINEAR_API_KEY:
   /apiKey}` (MAN-017), `supports: [example.org/conduit/tracker#issue-scope.v1]`, not `plain`.
4. **The provider's behaviour.** Everything S2's README states for its three operations holds,
   with the new names: metadata checks, fail-closed `filters`, scope before lookup, endpoint and
   timeout rules, no retry, output validated before success, the key redacted from every line
   and never in a diagnostic. New: create in the configured team alone; comment by
   `commentCreate`; set-state resolves `state` among the team's workflow states by exact name,
   and fails, changing nothing, for a state of type completed or canceled or for a closed issue;
   close moves to the team's first state by position of type completed (`completed`) or
   canceled (`not-planned`); `closed` is true for those two types. An issue outside the team
   fails as absent. A write that cannot be confirmed answers `unknown`.
5. **The stand-in**, its own crate at `packages/linear/stand-in/` (crate `linear-stand-in`, Rust
   name `linear_stand_in`, with its own `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`,
   `.gitignore`, README and tests), copied from the v1 stub with its library and binary interface
   unchanged in form: `Stub::start` in process, and the binary taking a fixture file and writing
   a connection file of mode 0600. Order 431b starts the binary from the engine's test, as
   `s2.rs` starts the v1 stub, so a test module alone would not serve. Extend it with teams,
   workflow states with types, `issueCreate`, `commentCreate`, `issueUpdate(stateId)`, comments
   with an author on `Issue`, and a `viewer`; its README states the interface as "tracker
   stand-in v1" and its differences from the real API, as the v1 stub's does. Start its
   `Cargo.lock` as a copy of the v1 stub's (`async-graphql` 7.2.1, `axum` 0.8.9, all cached),
   so that it resolves offline. `packages/linear` takes it as a path dev-dependency, as
   `scenario-s2-linear` takes the v1 stub. S2's stub and its frozen interface stay as they are.
6. **Package tests**, in `packages/linear/tests/mcp.rs`, driving the real binary through an rmcp
   client. Copy S2's tests first and run them green on the copied code; write these next, run
   them before decisions 1, 2 and 4's new behaviour, and report each failing line:
   - `each_operation_round_trips_against_the_stand_in`: all eight, unfiltered, each output valid
     against the tracker's schema;
   - `a_worker_scoped_to_one_issue_is_refused_another_issue`: with `issue-scope.v1` of `SYN-1`,
     read, comment and set-state on `SYN-2` answer refused with the received filter, `isError`
     true, no outcome, and the stand-in's request count unchanged;
   - `create_under_any_scope_is_refused_before_service_work`;
   - `a_call_without_filter_metadata_does_no_service_work` (S2's fail-closed rule, all eight);
   - `set_state_never_closes_and_close_maps_each_resolution`;
   - `only_the_answer_operation_writes_an_answer`: a comment with the marker is refused by
     schema; a marker comment by another author is not read as the answer;
   - `the_key_never_reaches_answers_diagnostics_or_stderr`, as S2's marker tests check.
   `packages/tracker/tests/` adapts S2's contract tests.
7. **The documents.** Each package gets a README in S2's form, with the open/closed model, the
   answer rule and how GitHub Issues maps; each README says, in place of "not for general use":
   "Qualified against a stand-in only; not yet run against a real Linear workspace." (DEC-216).
   Each package gets an AGENTS.md and a `.part.yaml` (`kind: package`, `owner: packages`,
   `status: built`). `tracker` provides its address and depends on nothing, as
   `scenario-s2-linear-restrictions` does; `linear` provides its address and `linear-stand-in`
   (its entry claims `stand-in/`, which needs none of its own) and depends on `core-package`
   and `example.org/conduit/tracker`. Then run `python3 tools/check_parts.py --write`. Add `tools/gate.py` `RUST_READS` rows for each new package's read of `spec/`, and for
   `packages/linear`'s read of `packages/tracker/contracts.yaml`, each with its evidence file and
   literal. No fragment under `spec/changes/` and none under `conformance/expected-failures/`:
   no promise or case changes.

## Start check

From the repository root. Any line that prints otherwise means stop, change nothing and report it.

```sh
k() { f=$1; shift; for p in "$@"; do grep -cF -- "$p" "$f"; done | paste -sd' ' -; }
git merge-base --is-ancestor 6537a5dd HEAD; echo "base $?"  # base 0
git status --short | wc -l | tr -d ' '  # 0
ls -d packages/tracker packages/linear 2>/dev/null | wc -l | tr -d ' '  # 0
k packages/scenario-s2-linear-restrictions/conduit.yaml 'version: 0.1.0' '- issue-scope.v1'  # 1 1
k packages/scenario-s2-linear/conduit.yaml 'S2_LINEAR_API_KEY: /apiKey'  # 1
grep -cE '^name = "(async-graphql|axum)"$' experiments/013-s2-shared-login/linear-stub/Cargo.lock  # 2
grep -cE "'packages/(tracker|linear)'" tools/gate.py  # 0
grep -cE '^## DEC-(215|216), ' docs/decisions/log.md  # 2
grep -c 'id: CTR-009' spec/promises/contracts.yaml  # 1
```

Where a line moved, work from where it stands and list it under `own_choices`.

## Scope

Create `packages/tracker/` and `packages/linear/` (each with `.gitignore`, `.part.yaml`,
`AGENTS.md`, `Cargo.toml`, `Cargo.lock`, `README.md`, `conduit.yaml`, `contracts.yaml`,
`rust-toolchain.toml`, `src/` and `tests/`; `packages/linear/stand-in/` as decision 5 says).
Change `tools/gate.py` (`RUST_READS` rows alone) and `docs/PARTS.md` by the tool. Not: the three
`scenario-s2-*` packages, `experiments/`, `engine/`, `spec/`, `conformance/`, `ROADMAP.md`, the
decision log, any other package, and any declaration of the dogfood. Report anything else that
needs changing.

## Done when

The first group fails today and passes after; the second, guards, passes today and after.

```sh
export PYTHONDONTWRITEBYTECODE=1
for p in tracker linear linear/stand-in; do (cd packages/$p && cargo test --offline --release 2>&1 | grep -E '^test result:|FAILED|panicked'); done  # only "test result: ok." lines
for t in each_operation_round_trips_against_the_stand_in a_worker_scoped_to_one_issue_is_refused_another_issue create_under_any_scope_is_refused_before_service_work a_call_without_filter_metadata_does_no_service_work set_state_never_closes_and_close_maps_each_resolution only_the_answer_operation_writes_an_answer the_key_never_reaches_answers_diagnostics_or_stderr; do (cd packages/linear && cargo test --offline --release --test mcp "$t" 2>&1 | grep -c '^test result: ok\. 1 passed'); done  # 1, seven times
```

```sh
export PYTHONDONTWRITEBYTECODE=1
for p in tracker linear linear/stand-in; do (cd packages/$p && cargo fmt -- --check && cargo clippy --offline --all-targets -- -D warnings 2>&1 | tail -1); done  # Finished, three times
for p in tracker linear; do (cd packages/$p && cargo build --offline --locked --release --bins 2>&1 | tail -1 && cargo run --offline --locked --release --bin package 2>&1 | tail -1); done  # a sha256: digest each
(cd packages/linear/stand-in && cargo build --offline --locked --release --bins 2>&1 | tail -1)  # Finished
python3 -m unittest discover -s tools/tests -p test_gate.py 2>&1 | tail -1  # OK
python3 tools/check_parts.py | tail -1  # Errors: 0
for t in check_docs check_schemas check_private_paths check_roadmap; do python3 tools/$t.py | tail -1; done  # Errors: 0, four times
python3 tools/promise_standing.py --check | tail -1  # Errors: 0
git diff --check  # prints nothing
git status --short -uall | sed 's/^...//' | grep -vE '^(packages/(tracker|linear)/|tools/gate\.py$|docs/PARTS\.md$)' | wc -l | tr -d ' '  # 0
```

Your report gives, per decision, what changed and where; each new test's failing line before
its behaviour, then its passing line; both digests; your own choices; and every check's last
line. Stage nothing.

## What follows

- **Order 431b**: the engine test, two Agents in their roles on one login, once this merges.
- **IFC-018 and IFC-019 in STANDING.** Both show "no case, no reason" in `engine/STANDING.md`,
  which `tools/promise_standing.py` computes from the coverage index under `conformance/`, the
  S1 rows and the engine's sources: package tests do not count. IFC-018 can be tagged on the
  request cases that already assert `io.github.shrav-k.conduit/filters`; IFC-019 binds the
  implementation, so its evidence is a case with a scripted filter-applying implementation or an
  S1 reason citing package tests. A separate conformance order.
- **A real workspace.** The owner makes a team and an explicit API key and places it in a secret
  Resource (`provider-file` or `provider-keychain`); no model signs in. A live run checks the
  stand-in's fidelity, and only then does the README's stand-in sentence go.
- **Moving the tracking** (DEC-215), a later order: what moves first, which team, and what
  becomes of ROADMAP rows and the open index are not ruled yet.
- **Later**: the dogfood's declarations (`work`, `coordinate`, `answer`; DEC-143's gate); the
  coordinator as a non-root Interface (DEC-133); owner questions as a pending action (`spec/`,
  the owner's); OAuth for Linear (A82, frozen under DEC-023).

## Record

Run on 2026-12-01 through Conduit itself, in Pacific time, on `main` at `dab847f5`, which holds
DEC-215 and DEC-216.

**Worker-4's turn**, a Codex worker in a new conversation, 21:11 to 21:30, built
`packages/tracker` (contracts only: the eight operations, four capabilities, four templates and
`issue-scope.v1` carried from S2), `packages/linear` (Type `team.v1`, the provider, its tests) and
the stand-in crate `packages/linear/stand-in`, with their `.part.yaml` entries, `docs/PARTS.md` by
the tool, and three `RUST_READS` rows in `tools/gate.py`. The Start check printed as expected, but
for the status count (1, the order's own file). S2's copied tests passed on the copied code (18);
the seven named tests failed before the new behaviour and passed after. It stopped short of the
last checks: `test_gate.py`'s reads-table test inventories tracked files only, so it failed on the
untracked packages, and the worker took this for a step outside Scope. In the trusted worktree,
with the build committed, the test passes, and the coordinator ran every Done-when line there:
all passed (tracker 7 tests, linear 28 plus one and three, the stand-in 15 plus one), digests
printed, builds, `fmt` and `clippy` clean. Its own choices: IFC-026 over the order's wording, so
a marker comment refused by schema answers failed, not refused; the optional `testClock` kept
for the copied deadline tests; every write answers the issue after the change, comment and answer
included; read pages through every comment to find an answer older than the 50 returned; create
puts the issue in the lowest-position backlog, unstarted or started state, failing before any
write if none; the comment schema refuses every body that begins with the marker's line; the
stand-in's teams `SYN` and `SYN2`, its login `SYN-login`, configurable fixture authors and
numeric cursors, disclosed in its README; S2's three-operation loops kept beside new
eight-operation, team-isolation, paging and write-timeout tests; the stand-in's files claimed
by `linear`'s part entry as descendants; the archive names `tracker.tar.gz` and
`conduit-linear.tar.gz`.

**Two blind reads**, both at 21:33. The Codex verifier, `root-verifier-4.turn.v1`, found no
implementation defect and one must, `test_gate.py`'s three failures on the untracked packages;
the coordinator withdrew it, as the state of the slot, not of the build. The Claude reader,
`root-reader-a.turn.v1`, named by the order (DEC-189), found no must, eight shoulds and two nits:
the contract did not say what closed means or which states set-state may target; set-state gave
one message for two causes; a create refused under a scope said "issue is outside issue-scope";
a lookup failing before any write answered `unknown`; the contract did not tell a second
implementer the no-retry and `unknown` rule; whether a list holds closed issues was unstated;
closing a closed issue was undefined; a comment without an author failed the whole read; the
contract used "team", "workflow state" and "through this provider"; and a marker comment without
the empty line was undefined.

**The fix turn**, worker-4, 21:41 to 21:49, took all ten in 11 files under the two packages, each
behaviour change with a test that failed first
(`lookup_timeouts_before_writes_fail_without_mutation`,
`closing_a_closed_issue_fails_without_mutation`,
`authorless_comments_are_returned_and_never_answers`, `answer_marker_requires_the_empty_line`,
`lists_include_open_and_both_closed_resolutions`,
`unreachable_service_outcomes_preserve_effect_uncertainty`). One earlier assertion changed with
ruling (d) below: with the service unreachable, update's lookup before its mutation now answers
failed, not `unknown`. The tracker's digest changed and `linear`'s pin with it: tracker
`sha256:8a50205adedd9580762189879f73e9ed46426af13ea85dae1b398639e34f2528`, conduit-linear
`sha256:cd86c605294a0f797673813dd09fff41b762a63891677da530f7ca56e9e5b34c`. Tracker 7 tests,
linear 37, the stand-in 15. It extended the stand-in with a team-lookup barrier and optional
fixture authors (a missing or null author is a null GraphQL user), both disclosed in its README.

**The coordinator's rulings** on the findings: (a) closed means a state the service counts as
resolved, done or not planned, the states close moves to; every other state is open, and only
open states are valid for set-state; (b) set-state's two failures get two fixed diagnostics and
list no state names; (c) create under any `issue-scope.v1` filter has its own diagnostic; (d) a
lookup failing before a write's mutation answers failed, only the mutation and later reads
`unknown`; (e) the contract states no retry, no deduplication, `unknown` for an unconfirmed write,
and a read before writing again; (f) a list holds open and closed issues alike, with no new input;
(g) closing a closed issue fails and changes nothing; (h) a comment without an author is never an
answer and is returned with `answer: false`; (i) neutral words in the contract; (j) a marker
comment not followed by an empty line is not an answer.

**The confined re-read**, the Codex verifier in a fresh conversation, 21:51 to 21:54, passed with
no finding: (a) to (j) carried out with tests, the marker, operations, capabilities, templates
and records setting unchanged, S2 untouched, the pin matching the tracker's digest, the stand-in's
extensions disclosed. It could not compare against the build without a snapshot; the coordinator
compared the two wip commits: the one assertion removed is the one ruling (d) changes.

**Open to the owner's strike**: the order's choices, the coordinator's (the names, the identifier
pattern, the open/closed model, the answer marker, the stand-in's place, the records setting and
the test names); the coordinator's rulings above, (g) and (j) above all, and the withdrawal of
the verifier's must; the Claude reader's eight shoulds taken as accepted; and each own choice of
the worker's named above, create's choice of state among them.

**Leftover shoulds and nits**: none; every finding was taken. The reader's suggestion to list a
team's open state names in set-state's failure was not ruled and not done.

**The gate's secrets row**, at the first merge attempt (batch-106, rebased on `52798898`),
2026-12-01: gitleaks found one `generic-api-key` hit, in `packages/linear/tests/mcp.rs`,
`early_end_of_input_loses_no_answer`, the `LINEAR_API_KEY` passed to the binary. The value is
made up: the worker copied the test from `packages/scenario-s2-linear/tests/mcp.rs`, whose
identical line `.gitleaks.toml` allowlists by path and line as a synthetic probe, and the
allowlist does not follow a copy to a new path. The coordinator's fix, no allowlist added: the test
generates its key with `SyntheticToken::generate()`, as the file's other tests do; the test,
`cargo fmt` and `cargo clippy` pass. The tracker's digest is unchanged, so `linear`'s pin
stands; conduit-linear's archive, a compiled binary that nothing pins, now prints
`sha256:15e9bb8229a3e8b1e54076da174239e5776c058ec793d099db8f18b9c9f72492`.
The branch was rebuilt as one commit on `52798898`, so no
commit holds the old line. Neither the worker, the verifier nor the reader runs the secrets row:
the order bars `tools/gate.py` and lists `check_private_paths.py` but not gitleaks, which the
order's checks should have named, since decision 6 copies S2's tests and with them a fixture
allowlisted by path.

The gate's run on the squash is the coordinator's, at the merge.
