# Work order 439: a probe of whether root, on a store started before order 435, can gain `admit-client.v1` and `remove-client.v1` through a Conduit of its own (A91, experiment 034)

You are a Codex worker carrying out one work order in this repository. Read
[AGENTS.md](../../AGENTS.md), its section "If you were given a work order" above all, then this
order. Report in the shared schema, `004-i2-01-vectors-and-first-start.schema.json`; leave
`vectors` empty, since no case changes. This order needs no network, and every crate it builds is
cached: run cargo offline, give every cargo command `CARGO_NET_OFFLINE=true` in its environment,
and if a crate is missing, stop and report, and fetch nothing. Run one cargo command at a time, and
not `tools/gate.py` or the engine suite. Never print a whole large file, diff or log: use `head`,
`tail`, `grep`, `sed -n` or a count. Never run `env`, `printenv`, `set` or `export -p`, never print
an environment variable's value, and never read or print a key, a token or any credential, even one
the probe made. Run no `conduit` binary, no `codex` or `claude`, start no `serve`, signal no
process, and sign in nowhere. Open no store but one the probe or a test makes in a temporary
directory: never the dogfood's, never a store under the default configuration directory. Prefix
each `python3` with `PYTHONDONTWRITEBYTECODE=1`. Every file you write is public: no absolute local
path, user, machine or account name, or private repository name.

## What and why

**The owner's words.** On 2026-12-03, asked whether orders 438 and 439 should be dispatched now,
"including adding the probe to the experiment register as experiment 034": "dispatch now". That
word covers this probe and its place in the register, and none of the three options below. On the
question the probe informs, none yet. Order 435 left it open: "The spec has no rule
that adds them to an established store; it waits on the owner (the coordinator's question)"
([order 435](435-root-admits-and-removes-a-client.md), What follows). Its last test,
`a_store_started_before_this_order_answers_by_its_existing_rules`
(`engine/crates/shell/src/client_tests.rs`), records that such a store answers root's
`management.admit-client.v1` refused, ACC-001. The dogfood's store was started before order 435
([DEC-224](../decisions/log.md#dec-224-2026-12-03-the-dogfood-engine-is-re-pinned-to-main-again)).

**The three options** the owner will choose among, none chosen: (1) **adopt**: root registers a
Conduit of its own to `management` that lists the two operations and opens it with
`access.open.v1`, under today's promises; (2) **migrate**: an explicit command on a stopped store
adds them to root's declared Conduit, under a new promise; (3) **add-only at start**: a build adds
to root's declared Conduits, at open, what its templates list and they lack, as Kubernetes adds
missing rules to its default roles at each API server start. Option 1 needs no language change if
it works; nobody has run it. Options 2 and 3 leave the store holding operations an older build
does not know, and what such a build then does is untested.

**The question.** Q1: on a store whose root `management` Conduit lacks the two operations, can root
gain them using only what the language has today, by registering and opening a Conduit of its own
that lists them; and if so, under which tool name, and what do the records show? Q2: what does a
build that does not know the two operations do when it opens a store whose root list holds them,
shown with a test double (this build's code with `spec/` lacking them), not an older binary?

**Preservation tests** ([the tests](../../HOW-WE-WORK.md#preservation-tests); HOW-WE-WORK rule 1):
2, the adopt path is a grant root can inspect and close; 7, whether the widening is attributable
to root is read from the records. The probe changes neither.

**Should this exist** ([HOW-WE-WORK rule 3](../../HOW-WE-WORK.md#1-the-rules-of-the-work)). Yes:
the owner's choice turns on whether option 1 works today, and a scratch store answers it at no risk,
as order 435's test did. Not taken: building the commit before order 435 (the test double answers
Q2 without an old binary, and says less, which the results say); a scratch `serve` (the probe
drives the engine's library in process, as the shell's tests do); any change to the engine.

**Whose order and when it runs.** The question is the owner's, from order 435. The coordinator's,
open to the owner's strike
([DEC-029](../decisions/log.md#dec-029-2026-11-20-who-decides-and-who-does)): A91 and 034, the
steps, the double's form, the reading rule of decision 7, and the test names. On `main`. Through
Conduit: one Codex worker turn, which also runs the probe once; the blind Codex verifier and the
Claude reader at once (a README and a results file,
[DEC-189](../decisions/log.md#dec-189-2026-11-24-the-claude-reader-reads-text-facing-orders-only));
one fix turn; the gate (DEC-030, DEC-033). This order is the pre-registration: written before the
probe exists or runs.

**Stop rule.** Stop, change nothing further, and report only for a contradiction between promises
(give both), a step that needs an engine change (such as making a private item public; give it), a
step that would open a path outside the probe's temporary directories, a file outside Scope that
must change, or a crate missing from cargo's cache. A refusal by the engine at any step is a result,
not a stop: record it and go on with the steps that do not depend on it. Where this order's wording
contradicts a promise it does not change, the promise governs: apply it and list it under
`own_choices`, beside every choice no decision governs.

## The decisions

Read first `engine/crates/shell/src/client_tests.rs` (`established`, `root`, `request`,
`clients`, and the test named above); in `engine/crates/shell/src/`: `lib.rs` (`Shell::open`,
`submit`, `state`, `MissingExecutor`, `Config`), `boundary.rs` (`context`) and `server.rs`
(`preflight`, `unfinished`); `conduit_core::schemas::publish` and `PublicationView`; and the
promises FST-002, SCT-008, ACC-001, ACC-022, ACC-032, ACC-044, OBJ-011 and NAM-023, with
`spec/core/templates.yaml` (`root-management`, `root-access`) and `spec/core/operations.yaml`
(`register.v1`, `open.v1`, `admit-client.v1`, `remove-client.v1`). `experiments/033-usage-guard-probe`
is the form of a probe directory.

1. **The crate.** `experiments/034-root-adopts-operations/probe/`, package `root-adopts-probe`
   0.1.0, edition 2024, unpublished, doctests off, binary `adopt-probe`. Its dependencies are
   `conduit-shell` and `conduit-core` by path, and `serde_json` and `tempfile` at the versions
   `engine/Cargo.lock` holds; no other crate. Its `rust-toolchain.toml` is a copy of the engine's.
   Its `Cargo.lock` starts as a copy of `engine/Cargo.lock`; one `cargo build --offline` adds the
   crate's own entry, and every later command is `--locked`. The repository is the probe's own
   checkout, found from `CARGO_MANIFEST_DIR` (`../../..`).
2. **Where it writes.** `adopt-probe` takes no argument and no path. Every store and the double's
   `spec/` live in directories it makes with `tempfile` and removes before it exits. It builds
   `Config` as `established` does, with an engine URL on a loopback port it binds and releases,
   never the default `127.0.0.1:3000`; it calls nothing in `user_config`, starts no server and no
   process, and dispatches through `MissingExecutor` alone. It never opens a client token file:
   of `clients/` it reports the count of entries only.
3. **What it prints.** One JSON object per line on standard output, each with `arm`, `step`,
   `observed` and nothing else, and no absolute path (a store is `<store>`). `observed` holds, as
   the step gives them: whether a call was submitted, the reply's outcome, its reason, each
   diagnostic's `ruleId` and message (cut to 300 characters), root's open Conduits with their
   names and operations, published tool names, and the records the step added, each by kind, the
   actor's or caller's kind and name, operation, Conduit name and provenance, never inputs. Exit 0
   when every step ran, whatever the engine answered; 1 when the probe itself failed.
4. **Arm A: today's build, a store without the two operations.**
   - A0. First start, as `established` does; drop the shell; remove `admit-client.v1` and
     `remove-client.v1` from root's `management` Conduit in the stopped store's `state.json`,
     the file read and rewritten as JSON with its mode kept, as the test removes them through the
     store's writer; reopen. Observe root's `management` operations and the answer to
     `management.admit-client.v1`. If it is not refused, arm A's store does not model an older
     store: record it and skip A1 to A6.
   - A1. Register: root submits `management.register.v1` with a Conduit, consumer root, target
     `management`, capability `object-management.v1`, operations the two, named `clients`, in the
     form SCT-008 and the loader take. Where the language offers more than one form, each is a
     step of its own.
   - A2. Open: root submits `access.open.v1` for it, with the arguments `open.v1`'s input takes.
   - A3. Tools: the names the engine publishes to root for each of its open Conduits that lists
     either operation, read through `conduit_core::schemas::publish` over a `PublicationView`, as
     `server::unfinished` reads them, never built by the probe; and whether
     `management.admit-client.v1` is among them.
   - A4. Call: root invokes each published name of A3 for `admit-client.v1`, then for
     `remove-client.v1`, with `request`'s arguments; observe each answer, `clients/`'s count and
     root's `status.clients` through `management.inspect.v1`.
   - A5. Restart: drop the shell, reopen, and observe A3 again.
   - A6. Close: root closes the Conduit with `access.close.v1`; observe A3 and the records.
5. **Arm B: a build that does not know the two operations (the double).**
   - B0. The double: a copy of the repository's `spec/` in a temporary directory in which, under
     `spec/core/`, every YAML list item naming either operation and the two `Operation` documents
     are removed, and nothing else; `boundary::context` on it must load. Observe the edits by file
     and count. If it does not load, record the error and mark B1 to B3 not shown.
   - B1. A store first started by today's build (root's list holds the two), opened under the
     double. Observe: whether it opens; `server::preflight`; the tools published to root for
     `management` (an omission under NAM-023, an error, or neither); `management.inspect.v1`'s
     answer; `management.admit-client.v1`'s answer; and whether root's stored list changed.
   - B2. The same store reopened under today's context: root's list and A3's observation.
   - B3. A store first started under the double, reopened under today's context: root's list and
     `management.admit-client.v1`'s answer, beside A0's, to show whether A0's edited store models
     a store started before order 435.
6. **Tests first**, in `probe/tests/probe.rs`, on the harness, never on what the engine answers:
   `probe_writes_only_in_its_temporary_directories` (the binary run with a cleared environment
   whose `HOME` and `TMPDIR` are the test's own empty directories leaves both empty and prints
   neither path); `probe_store_lacks_only_the_two_operations` (A0's store before any step lists
   every other operation of `root-management`); `probe_double_removes_only_the_two_operations`
   (every line removed from the copy names one of them or lies in one of their two documents, and
   no line is added); `probe_prints_one_object_per_step` (each line parses, with the three keys).
   Report each failing line before the code, then its passing line.
7. **The run and its reading.** Build once, then run the binary once with a cleared environment
   (`env -i`, `PATH=/usr/bin:/bin`, and `HOME` and `TMPDIR` set to one empty directory you make
   under the system's temporary directory and remove after), saving its output in the results
   file. Write `results-DATE.md`, DATE the run's UTC date: the commit it ran at, each step's
   observed line quoted, and then, by this rule fixed now, what it means:
   - **Option 1 (adopt)** works today if A1 registers, A2 opens, A3 publishes a name for
     `admit-client.v1` and A4 succeeds, and its cost is the name A3 shows beside
     `management.admit-client.v1`; else it needs a language change, named by the promise of the
     first refusal.
   - **Options 2 and 3** are not built and not tested. Both leave root's declared list holding
     operations a build before them does not know, so B1 says what a rollback to such a build
     meets: if B1 opens and serves the rest, a binary rollback across either stays possible for
     this change; if B1 fails to open, either makes each such update one-way.
   - **What the double does not show**: an older build's code; only its contracts are older.
   No sentence states an outcome the output does not show.
8. **The documents.** `experiments/034-root-adopts-operations/README.md`: the question, the three
   options, the arms and steps, the reading rule of decision 7 copied before the run, how to build
   and run, and the result's link. A row A91 in `ROADMAP.md`'s register, in its columns, State
   `done on DATE` with the results' link; a row 034 in `experiments/README.md`'s index;
   `experiments/.part.yaml` gains `conduit-shell` under `dependsOn`, and `docs/PARTS.md` is
   rewritten by `python3 tools/check_parts.py --write`. In `tools/gate.py`: `RUST_READS` gains
   `('experiments/034-root-adopts-operations/probe', 'spec/', 'src/main.rs', '.join("spec")')`,
   or the file that holds that literal, and `OWN_PATHS_ONLY` gains the directory, with the
   reason that A91 is a dated probe whose result is recorded, so an engine change does not rerun
   it.

## Start check

From the repository root. Any line that prints otherwise means stop, change nothing and report it.

```sh
k() { f=$1; shift; for p in "$@"; do tr -s ' \n' '  ' < "$f" | grep -oF -- "$p" | wc -l | tr -d ' '; done | paste -sd' ' -; }
git status --short | wc -l | tr -d ' '  # 0
k engine/crates/shell/src/client_tests.rs 'fn a_store_started_before_this_order_answers_by_its_existing_rules()' 'fn established(path: &Path) -> Shell {'  # 1 1
k engine/crates/shell/src/lib.rs 'pub fn open(directory: &Path, context: Context, mut config: Config) -> Result<Self> {' 'pub fn submit(&self, input: Value, executor: &dyn Executor) -> Result<Value> {' 'pub struct MissingExecutor;'  # 1 1 1
k engine/crates/shell/src/server.rs 'pub fn preflight(shell: &Shell) -> Result<()> {' 'pub fn unfinished(shell: &Shell, consumer: &str)'  # 1 1
k engine/crates/core/src/schemas.rs 'pub fn publish('  # 1
k spec/core/templates.yaml 'core#admit-client.v1' 'core#remove-client.v1'  # 1 1
ls experiments | grep -c '^034-'  # 0
grep -cE '^\| A91 ' ROADMAP.md  # 0
grep -c "('experiments/011-short-form-spike', 'spec/', 'src/evidence.rs', '.join(\"spec\")')," tools/gate.py  # 1
grep -A8 '^dependsOn:' experiments/.part.yaml | grep -c 'conduit-shell'  # 0
```

Where a line moved, work from where it stands and list it under `own_choices`.

## Scope

Create `experiments/034-root-adopts-operations/` (`README.md`, `results-DATE.md`, and `probe/`:
`Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `src/`, `tests/probe.rs`). Change
`ROADMAP.md` (one register row), `experiments/README.md` (one index row), `experiments/.part.yaml`
(one `dependsOn` item), `docs/PARTS.md` (by the tool alone) and `tools/gate.py` (one
`RUST_READS` row, one `OWN_PATHS_ONLY` entry). Not: `engine/`, `spec/`, `conformance/`,
`packages/`, any other experiment, any other tool, `docs/decisions/`, and no `Cargo.toml` or
`Cargo.lock` under `engine/`. Report anything else that needs changing.

## Done when

The first group fails today and passes after. The second group are guards. Run each command once.

```sh
p=experiments/034-root-adopts-operations/probe
for t in probe_writes_only_in_its_temporary_directories probe_store_lacks_only_the_two_operations probe_double_removes_only_the_two_operations probe_prints_one_object_per_step; do (cd $p && CARGO_NET_OFFLINE=true cargo test --offline --locked --release --test probe "$t" 2>&1 | grep -c '^test result: ok\. 1 passed'); done  # 1 four times; today no crate
ls experiments/034-root-adopts-operations/results-*.md | wc -l | tr -d ' '  # 1
grep -cE '^\| A91 ' ROADMAP.md  # 1
grep -c '034-root-adopts-operations' experiments/README.md tools/gate.py  # at least 1 each
```

```sh
export PYTHONDONTWRITEBYTECODE=1
p=experiments/034-root-adopts-operations/probe
(cd $p && cargo fmt --all -- --check)
(cd $p && CARGO_NET_OFFLINE=true cargo clippy --offline --locked --all-targets -- -D warnings 2>&1 | tail -1)  # Finished
python3 -m unittest discover -s tools/tests -p test_gate.py -k test_reads_table_agrees_with_the_tree 2>&1 | tail -1  # OK
n=$(git ls-files -o --exclude-standard); [ -z "$n" ] || git add -N -- $n
for t in check_docs check_schemas check_private_paths check_roadmap check_model_account check_parts; do python3 tools/$t.py | tail -1; done  # Errors: 0, six times
python3 tools/set_names.py --check | tail -1 | grep -o 'Errors: 0$'  # Errors: 0
python3 tools/promise_standing.py --check | tail -1  # Errors: 0
git diff --check  # prints nothing
git status --short -uall | sed 's/^...//' | grep -vE '^(experiments/034-root-adopts-operations/.+|ROADMAP\.md|experiments/README\.md|experiments/\.part\.yaml|docs/PARTS\.md|tools/gate\.py)$' | wc -l | tr -d ' '  # 0
[ -z "$n" ] || git reset -q -- $n  # stage nothing
```

Your report gives each test's failing line, then its passing line; the double's edits by file and
count; every step's observed line, as the results quote it; the reading of decision 7; your own
choices, the document form of A1 among them; and every check's last line. Stage nothing.

## What follows

- **The owner's choice** among the three options, with this result beside the study's designs.
  If option 1 works, the dogfood's root may adopt the two operations by the same two requests,
  only on the owner's word and through a dated amendment of experiment 028.
- **Not probed here**: FLEET-005's default Conduits from root, which are copies too; an older
  binary itself; and the dogfood's store, whose root list is not read by any order.
- **Engine update:** none.

## Record

Run on 2026-12-03 through Conduit itself, in Pacific time, on `main` at `09b5b78c`. Dispatched on
the owner's word of that day ("dispatch now"), which covers the probe and its row in the register.
Drafted by the coordinator.

**Worker-3's turn**, a Codex worker in a new conversation, 23:14 to 23:29, carried out the whole
order without a stop and ran the probe once, with a cleared environment, at `09b5b78c` with the
order's uncommitted changes; the run's UTC date is 2026-12-04, hence `results-2026-12-04.md`. The
four tests first failed with the crate absent and pass. A1 registers a framed template
`client-operations` with an instance `clients`; the worker cites SCT-001 (framed input only on the
wire) for there being no second form. Arm A: A0's store answers `management.admit-client.v1`
refused, ACC-001; A1 registers, A2 opens, A3 publishes `clients.admit-client.v1` and
`clients.remove-client.v1` and not `management.admit-client.v1`, A4's admission and removal
succeed, A5 publishes the same names after a restart and A6 closes the Conduit and publishes
neither. Arm B: the double, built as B0 says (capabilities 2, conduit 4, results 2, templates 2
and types 2 list items, and the two Operation documents, 63 lines), did not load: `envelope.v1`
cannot compile, null is not an array at `/properties/enum/type` (SCH-001), so B1 to B3 are not
shown. Under decision 7, option 1 works today at the name `clients.admit-client.v1`; options 2 and
3 have no rollback evidence. The worker's formatter read a diagnostic's `message` as a string,
so A0's message printed empty; it corrected `src/main.rs` after the run, did not rerun, and the
results say so.

**Two blind reads**, 23:31, in new conversations. The Codex verifier, `root-verifier-3.turn.v1`
(23:31 to 23:35), found one must: `probe_store_lacks_only_the_two_operations` checked the
in-memory edit, not the reopened store, and would pass with the state-file write removed. It
reran the binary once to compare: B0 to B3 matched, A0 to A6 differed only in generated names
and identifiers and in A0's corrected message. The Claude reader, `root-reader-a.turn.v1` (23:31
to 23:37), found no must, five shoulds and two nits: the attribution sentence mixed the records
with Conduit state the probe read directly; B0's cause was stated as fact though no line shows
it; the README's build-and-run text did not describe the recorded run; both rows read as if
rollback had been probed; and, to the coordinator, Q2 is unanswered and any new double must be
registered before a second run; the reads-table test cannot pass on an uncommitted tree that adds
a crate; A0's list is the list as written, A3 shows it after the reopen.

**The fix turn**, worker-3 in the same conversation, 23:38 to 23:43, changed only
`tests/probe.rs` of the probe: the test reads root's `management` Conduit from the reopened shell
and failed first with the state-file write removed ("left: 15, right: 17"), then passed with it
restored. The results, the README and the two rows took the reader's wording; every quoted
observed line and the README's copy of decision 7's reading rule are unchanged byte for byte, and
the conclusions on options 1, 2 and 3 stand as they were. **The confined re-read**, the Codex
verifier in a fresh conversation, 23:44 to 23:45, passed with no finding.

**The coordinator's rulings and choices**, open to the owner's strike, none an owner ruling: the
order's own (A91 and 034, the steps, the double's form, the reading rule of decision 7, the test
names); every must and should accepted, with the ruling that they correct what the results claim
and change no outcome's meaning, no quoted line and no copy of the rule; the evidence run not
repeated after the formatter correction or the fix; the reader's two points to the coordinator
taken as no change in this order.

**Open to the owner.** Q2 is not answered: decision 5's double cannot load on today's `spec/`,
so neither branch of decision 7's rollback rule has evidence. Whether Q2 is needed for the choice
among options 1 to 3 is the owner's; if it is, a dated amendment registers a double that loads
before a second run.

**Leftover shoulds and nits**: none in the files; the reads-table test's run before `git add -N`
in a work order's Done when, for a later order.

The gate's run on the squash is the coordinator's, at the merge.
