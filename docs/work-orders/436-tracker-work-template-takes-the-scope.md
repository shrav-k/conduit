# Work order 436: the tracker's `work` template takes the issue scope as its inputs (DEC-222)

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

This order reaches no Linear host: the only service is the stand-in, and its key is synthetic.

## What and why

**The owner's words.** [DEC-222](../decisions/log.md#dec-222-2026-12-02-the-trackers-templates-gain-scope-inputs):
order 431b's first finding, that the tracker's templates declare no inputs, so a Conduit made from
`#work` cannot carry the issue scope, with the options a later order gives the templates scope
inputs (Recommended) or local templates become the documented pattern -> "1. Let's try your
recommendation".

**Today**, on `main` once order 431b has merged. `packages/tracker` 0.1.0 (order 431) exports
the templates `read`, `work`, `coordinate` and `answer`, each a capability and its operations,
none with `inputs` or `requirements`. Its filter `issue-scope.v1` has two inputs, `issues` (a
nonempty list of unique identifiers) and `deadline` (a date-time); under its F2 every operation
taking `issue` is confined to `issues`, `list-issues.v1` returns only those, and
`create-issue.v1` is forbidden under any scope. An instance may carry no `spec` (INS-001) and no
argument its template does not declare (INS-003), so order 431b's test
(`engine/crates/shell/tests/tracker.rs`) declares a local template `scoped-work`, a copy of
`#work` with the filter under `requirements`, and the worker's Conduit comes from that.
`packages/linear` 0.1.0 pins the tracker at 0.1.0 by digest in `conduit.yaml`, and its
`tests/schema_drift.rs` asserts that version and digest.

**What the language allows.** An input may fill the `arguments` of an applied requirement, or a
place inside them (INS-012); it can neither remove the requirement nor reach its `requirement`.
An optional input left unsupplied leaves its destination as the template gives it (INS-008), so
a template that applies `issue-scope.v1` always applies it: an unscoped Conduit cannot be the
default of a scoped template. Width is therefore never silent here: `work` is scoped, its two
inputs required (INS-004), and a holder who means a wider worker writes its own template, as
order 431b's test did, where its reader sees the width.

**The templates.**
- `work` takes the scope. It is the worker's grant, the one the scope was made for.
- `read` and `answer` stay as they are, subject to the owner's answer to the question below.
  `read` is the observer's grant: a client tracking all the work (DEC-219) or a status view
  reads every issue, and a scope would confine its list to named issues; a scoped worker
  already reads and lists through `work`. `answer` is the owner's, through an Interface, for
  whatever issue a question is raised on, which no scope can name ahead.
- `coordinate` stays as it is: `create-issue.v1` is forbidden under any `issue-scope.v1`, so a
  scoped coordinator could never create, and the coordinator's role is to create and close.

**The owner's question**, asked before dispatch; this text is written for option A, and the
coordinator amends decision 1 before dispatch if another is chosen. Which templates take the
scope? A, `work` alone, `read` and `answer` unchanged (Recommended); B, `work`, `read` and
`answer`, each scope required, so an unscoped reader or answerer needs a template of its own;
C, as B, and the package adds unscoped `read-all` and `answer-any` beside them.

**Preservation tests** ([the tests](../../HOW-WE-WORK.md#preservation-tests); HOW-WE-WORK rule 1):
2, a worker's access is one Conduit from the package's own standard template, inspected and
closed as any other, and its scope is in the Conduit's own definition; 4, the inputs name no
vendor; 9, the filter is still applied by the provider at the call (IFC-019), as order 431's
README says.

**Should this exist** ([HOW-WE-WORK rule 3](../../HOW-WE-WORK.md#1-the-rules-of-the-work)). Yes:
the narrow grant is the package's default only if its template carries the narrowing, which is
what template inputs are for (INS-012's example applies a filter's argument). Not taken: a new
template beside an unscoped `work` (the ruling gives the templates inputs, and the unscoped one
would stay the default); a second filter or a new requirement version (the carried filter
covers it).

**When it runs.** After order 431b and the decision log's DEC-222 have merged. Through Conduit:
one Codex worker turn, the blind Codex verifier and the Claude reader at once (READMEs,
[DEC-189](../decisions/log.md#dec-189-2026-11-24-the-claude-reader-reads-text-facing-orders-only)),
one fix turn, the gate (DEC-046, DEC-071, DEC-033). The coordinator's, open to the owner's
strike ([DEC-029](../decisions/log.md#dec-029-2026-11-20-who-decides-and-who-does)): the input
names, the requirement's key `scope`, the versions 0.2.0 and 0.1.1, and the test names.

**Stop rule.** Stop, change nothing further, and report only for a contradiction between promises
(give both), a step needing a change outside Scope (give its failing line), a file outside Scope
that must change, a crate missing from cargo's cache, or a test that would reach the network.
Above all, stop if the loader rejects a template whose applied requirement has no `arguments`
of its own for inputs to fill. Where this order's wording contradicts a promise it does not
change, the promise governs: apply it and list it under `own_choices`, with every choice no
decision governs.

## The decisions

Read first `packages/tracker/contracts.yaml` (the templates and `issue-scope.v1`), its README
and `tests/schema_drift.rs`; `packages/linear/conduit.yaml`, its README and
`tests/schema_drift.rs`; `engine/crates/shell/tests/tracker.rs` (`scoped_work`, `register`
and the Agents' registration); and INS-003, INS-004, INS-008, INS-011, INS-012, CON-018 and
PKG-025. `spec/schemas/examples/valid/project/templates.yaml`'s `directory-read` is the form.

1. **`work` takes the scope.** In `packages/tracker/contracts.yaml`, `work` gains
   `inputs`: `issues` and `deadline`, each with the schema of the same input of
   `issue-scope.v1`, copied exactly, no `default` and not `optional`, filling
   `/requirements/scope/arguments/issues` and `/requirements/scope/arguments/deadline`; and
   `requirements: {scope: {requirement: '#issue-scope.v1'}}`. Its capability and four
   operations are unchanged. `read`, `coordinate` and `answer` are unchanged.
2. **Versions** (PKG-025, as orders 420 and 427): `packages/tracker` becomes 0.2.0
   (`conduit.yaml`, `Cargo.toml`, `Cargo.lock`'s own line, the README's version), since what
   `#work` grants changes. Rebuild its archive and take its digest from
   `cargo run --offline --locked --release --bin package`. `packages/linear` pins tracker 0.2.0
   by that digest, in `conduit.yaml` and in `tests/schema_drift.rs`'s two assertions, and
   becomes 0.1.1 (the same files, and its README's version), since its archive's bytes change
   while its behaviour does not. The stand-in does not change.
3. **The READMEs.** `packages/tracker/README.md`: the templates table gains an Inputs column
   (`work`: `issues`, `deadline`; the others none), and its "Provider-mediated scope" section
   says, in the file's own style: that `work` applies `issue-scope.v1` under `scope` from its
   two required inputs, so a Conduit from it is always scoped; that a template cannot drop the
   requirement for an input left out, so a wider worker needs a template of the holder's own,
   whose width its reader sees; and that `coordinate` takes no scope, since create is forbidden
   under any. `packages/linear/README.md`: its version, its pin, and in the paragraph naming
   the standard templates, one clause that `work` carries the scope as inputs.
4. **The tests, failing first.** Write them before decisions 1 and 2, run each once, report its
   failing line; then its passing line.
   - In `packages/tracker/tests/schema_drift.rs`, `work_takes_the_issue_scope_as_required_inputs`:
     `work` has exactly the inputs `issues` and `deadline`, neither with `default` or
     `optional`, their schemas equal to `issue-scope.v1`'s, their `to` as decision 1 says,
     and one requirement, `scope`, of `#issue-scope.v1`; `read`, `coordinate` and `answer`
     have no `inputs` and no `requirements`. `roles_templates_writes_and_marker_are_portable`
     stays as it is.
   - In `engine/crates/shell/tests/tracker.rs`: `scoped_work` goes, and the worker's Conduit
     is from `example.org/conduit/tracker#work`, with `arguments` `issues: [SYN-1]` and the
     deadline it has today, in the nested instantiation where the template is named. Its
     `register` pins each package at its own version (tracker 0.2.0, linear 0.1.1,
     `provider-file` as today), not one version for all. Before the Agents' registration, the
     test submits once an Agent whose Conduit from `#work` gives no arguments, and asserts that
     it is rejected with a diagnostic naming `issues` (INS-004) and that nothing was
     registered. Every other assertion of `tracker_worker_and_coordinator_share_one_login`
     stands unchanged, the refusal of `SYN-2` with the received filter under `restriction`
     among them. Today the test fails at the worker's Conduit (INS-003). Change no other line
     of the file but those these points need.
5. No fragment under `spec/changes/` and none under `conformance/expected-failures/`: no
   promise or case changes. `engine/STANDING.md` does not change; `promise_standing.py
   --check` confirms it. `tools/gate.py`'s `RUST_READS` rows stand, since no read path
   changes.

## Start check

From the repository root. Any line that prints otherwise means stop, change nothing and report it.

```sh
k() { f=$1; shift; for p in "$@"; do grep -cF -- "$p" "$f"; done | paste -sd' ' -; }
git status --short | wc -l | tr -d ' '  # 0
git log --oneline -80 | grep -c 'Work order 431b:'  # 1
grep -cE '^## DEC-222, ' docs/decisions/log.md  # 1
k packages/tracker/conduit.yaml 'version: 0.1.0'  # 1
k packages/tracker/contracts.yaml '  name: work' '  name: issue-scope.v1' '  inputs:'  # 1 1 1: the filter's own inputs alone
k packages/linear/conduit.yaml 'version: 0.1.0' 'digest: sha256:'  # 2 1
k packages/linear/tests/schema_drift.rs '["version"] == "0.1.0"'  # 1
k engine/crates/shell/tests/tracker.rs 'fn scoped_work(' 'json!({"version":"0.1.0","digest":digest})' 'async fn tracker_worker_and_coordinator_share_one_login()'  # 1 1 1
```

Where a line moved, work from where it stands and list it under `own_choices`.

## Scope

Change `packages/tracker/` (`contracts.yaml`, `conduit.yaml`, `Cargo.toml`, `Cargo.lock`,
`README.md`, `tests/schema_drift.rs`), `packages/linear/` (`conduit.yaml`, `Cargo.toml`,
`Cargo.lock`, `README.md`, `tests/schema_drift.rs`) and `engine/crates/shell/tests/tracker.rs`.
Not: `packages/linear/src/`, its stand-in, any other package, any other engine file, a
`Cargo.toml` or `Cargo.lock` under `engine/`, `spec/`, `conformance/`, `docs/`, `tools/` or
`experiments/`. Report anything else that needs changing.

## Done when

The first group fails today and passes after; the second, guards, passes today and after.

```sh
(cd packages/tracker && CARGO_NET_OFFLINE=true cargo test --offline --release --test schema_drift work_takes_the_issue_scope_as_required_inputs 2>&1 | grep -c '^test result: ok\. 1 passed')  # 1
(cd engine && CARGO_NET_OFFLINE=true cargo test --offline --release -p conduit-shell --test tracker 2>&1 | grep -c '^test result: ok\. 1 passed')  # 1
grep -cE 'scoped-work|fn scoped_work' engine/crates/shell/tests/tracker.rs  # 0
grep -c '^version: 0\.2\.0$' packages/tracker/conduit.yaml  # 1
grep -cE '^version: 0\.1\.1$|^    version: 0\.2\.0$' packages/linear/conduit.yaml  # 2
```

```sh
export PYTHONDONTWRITEBYTECODE=1
for p in tracker linear; do (cd packages/$p && CARGO_NET_OFFLINE=true cargo test --offline --release 2>&1 | grep -E '^test result:|FAILED|panicked'); done  # only "test result: ok." lines
for p in tracker linear; do (cd packages/$p && cargo fmt -- --check && CARGO_NET_OFFLINE=true cargo clippy --offline --all-targets -- -D warnings 2>&1 | tail -1); done  # Finished, twice
for p in tracker linear; do (cd packages/$p && cargo build --offline --locked --release --bins 2>&1 | tail -1 && cargo run --offline --locked --release --bin package 2>&1 | tail -1); done  # a sha256: digest each; tracker's is the pin
(cd engine && cargo fmt --all -- --check)
(cd engine && CARGO_NET_OFFLINE=true cargo clippy --offline -p conduit-shell --all-targets -- -D warnings 2>&1 | tail -1)  # Finished
python3 tools/check_parts.py | tail -1  # Errors: 0
for t in check_docs check_schemas check_private_paths check_roadmap; do python3 tools/$t.py | tail -1; done  # Errors: 0, four times
python3 tools/promise_standing.py --check | tail -1  # Errors: 0
git diff --check  # prints nothing
git status --short -uall | sed 's/^...//' | grep -vE '^(packages/(tracker|linear)/(contracts\.yaml|conduit\.yaml|Cargo\.toml|Cargo\.lock|README\.md|tests/schema_drift\.rs)|engine/crates/shell/tests/tracker\.rs)$' | wc -l | tr -d ' '  # 0
```

Your report gives, per decision, what changed and where; each test's failing line before its
behaviour, then its passing line; the engine's diagnostic for the Agent with no arguments;
both new digests; your own choices; and every check's last line. Stage nothing.

## What follows

- **Order 437** changes the same test's two refusal assertions; the later to merge rebases.
- **The dogfood's declarations** (DEC-215, order 433): a worker's Conduit is `#work` with the
  issue and a deadline; the coordinator's `#coordinate`; the owner's `#answer`.
- **If the owner answers B or C**: `read` and `answer` gain the same inputs, and C's unscoped
  templates are added, in this order's decision 1 before dispatch, or in a later order if it
  has already run.

## Record

Run on 2026-12-03 through Conduit itself, in Pacific time, on `main` at `266f3067`, which holds
order 431b and DEC-222. The dogfood engine had been restarted at 00:10 on build `266f3067`, so
every Agent began in a new conversation. The text was dispatched for option A of the owner's
question (`work` alone takes the scope), which the owner chose on 2026-12-02.

**Worker-1's turn**, a Codex worker (`root-worker-1.turn.v1`) in a new conversation, 00:17 to
00:33, carried out decisions 1 to 5 with no stop. Both tests failed first:
`packages/tracker/tests/schema_drift.rs:207:45` ("work declares inputs"), and the engine's tracker
test at the worker's registration under INS-003 ("unnamed: undeclared argument deadline"); both
pass. The Agent whose Conduit from `#work` gives no arguments is rejected under INS-004 with
"unnamed: missing input deadline" at `/objects/missing-scope-template/spec/conduits/tracker`, and
no object is registered. The order expected a diagnostic naming `issues`; the engine stops at the
first missing input in the template's declared order and names `deadline` alone, so the test
accepts a diagnostic naming either required input (the worker's finding 436-F1, the nearest sound
reading of INS-004, which orders no missing inputs). Its own choices: `submit` split out of
`register` so the rejection can be inspected; the either-input assertion above.

**Two blind reads**, 00:34 on 2026-12-03, in new conversations. The Codex verifier
(`root-verifier-1.turn.v1`) passed with no finding: the schemas copied exactly, the destinations
and the one requirement right, the other templates unchanged, and its own rebuild of the tracker
archive matching linear's pin and both assertions. The Claude reader (`root-reader-a.turn.v1`)
found no must, four shoulds and two nits: the tracker README did not say what happens when an
input is left out, what each input confines and what is refused, or that `read`, `coordinate` and
`answer` reach every issue and why; the test accepts `deadline` where the order names `issues`;
(nit) "nothing registered" compares `objects` alone; (nit) the linear README did not name the two
inputs.

**The fix turn**, worker-1 in the same conversation, 00:40 to 00:46, rewrote the tracker README's
"Provider-mediated scope" section and named the inputs in the linear README, removed a diagnostic
print from the test, and, since each archive holds its README, rebuilt the tracker archive and
moved linear's pin to `sha256:ee28630c625f4d1f97d7454ca15c4eef4477358b4436e574d59709b29c68ed7f`
in `conduit.yaml`, its README and `tests/schema_drift.rs`. Both targeted tests and both packages'
tests pass.

**The confined re-read**, the Codex verifier in a fresh conversation, 00:47 to 00:51, found every
README statement supported by the contract and by INS-004, INS-008, INS-012, IFC-019 and IFC-026,
the print's removal the only change to the test, and its own rebuild of the tracker archive equal
to every pin. Its one must, the order's own untracked text in the working directory, came from the
coordinator's brief, which did not say that file is the coordinator's: withdrawn.

**The coordinator's rulings and choices**, open to the owner's strike, none an owner ruling
(option A is the owner's own choice, not among them): the input names `issues` and `deadline`, the requirement's key `scope`, the versions
0.2.0 and 0.1.1 and the test names, as the order names them; the reader's shoulds on the README
and the linear nit accepted, and the fix turn run on shoulds alone; the should on the diagnostic
declined, since requiring `issues` would fail on the engine as it stands, which this order may not
change; the nit on the whole state declined, since the order asks that nothing was registered.

**Open to the owner.** The question this order was written for (A, B or C). The engine's INS-004
diagnostic names a nested Conduit's instance "unnamed" and reports only the first missing input;
whether it should name the Conduit's key and every missing input is for a later order.

**Leftover shoulds and nits**: none.

The gate's run on the squash is the coordinator's, at the merge.
