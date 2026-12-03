# Work order 437: the record of a request refused before dispatch names the operation its tool resolves to (DEC-223)

You are a Codex worker carrying out one work order in this repository. Read
[AGENTS.md](../../AGENTS.md), its section "If you were given a work order" above all, then this
order. Report in the shared schema, `004-i2-01-vectors-and-first-start.schema.json`, with the
case this order adds and each case whose expectation it changes under `vectors`. This order needs
no network, and every crate it builds is cached: run cargo offline, give every cargo command
`CARGO_NET_OFFLINE=true` in its environment, and if a crate is missing, stop and report, and
fetch nothing. Run one cargo command at a time, and not `tools/gate.py`; run the whole engine
suite once, last, as Done when says. Never print a whole large file, case, diff or log: use
`head`, `tail`, `grep`, `sed -n` or a count. Never run `env`, `printenv`, `set` or `export -p`,
never print an environment variable's value, and never read or print a key, a token or any
credential, even one a test made. Run no `conduit` outside a test, no `codex` or `claude`, and
sign in nowhere: every implementation a test meets is scripted or the tracker's stand-in. Open no
store but one a test makes in a temporary directory: never the dogfood's. Prefix each `python3`
with `PYTHONDONTWRITEBYTECODE=1`. Every file you write is public: no absolute local path, user,
machine or account name, or private repository name.

## What and why

**The owner's words.** [DEC-223](../decisions/log.md#dec-223-2026-12-02-a-refusal-before-dispatch-records-the-operation-its-tools-name-resolves-to):
order 431b's second finding, that the record of a refusal before dispatch (ACC-001) holds the tool
but no operation, with the options the engine records the operation the tool's name resolves to,
with a vector (Recommended), or the spec says such a refusal records only the tool -> "2. Again
as you recommend".

**Today**, on `main` once order 431b has merged. In order 431b's test a worker whose Conduit
`tracker` lists read, list, comment and set-state asks for `tracker.create-issue.v1`; it is
refused under ACC-001, and both records of the request (`access-decision`, `request-ended`) hold
`caller`, `conduit`, `consumer`, `reason`, `refusalTier`, `ruleId` and `tool`, and no
`operation`. The records copy the route the access verdict selected
(`engine/crates/core/src/access.rs`, `decide`; `engine/crates/core/src/requests.rs`, the invoke
path's `access_data` and `end`), and a refused request selects no operation. Only the refusal's
diagnostic resolves one, by `explain::access_route`: where the tool's local name is a Conduit of
the sender's that is not retired, its rest is (1) an operation the Conduit lists, (2) a member of
its Capability, (3) an Operation in its target's own contract scope, or (4) a core Operation;
otherwise the spelling stands in its place. For the worker's create none of the four applies: the
Capability omits it, the target's Type is in `packages/linear`, whose own scope declares no
tracker operation, and the core has none. So even the diagnostic's `refusal.operation` is
the spelling `tracker.create-issue.v1`, not a qualified reference.

**What the spec says.** REC-002 lists "the operation" among a record's fields, each "present in
every record to which it applies"; `record.v1` gives it "by its qualified reference". ACC-056
gives every caller, at tier 1, "the qualified operation", and depends on no fact outside what the
caller may inspect; `refusal.v1` says "An unknown tool need not be decomposable into an
operation; its spelling is preserved in named.tool." Whether the operation "applies" to a request
never dispatched is what the owner's two options read differently, so REC-002 gains a sentence
(decision 1).

**The rule**, the coordinator's reading of DEC-223, on which the owner was asked before dispatch
(the coordinator amends decision 1 if the answer differs). A tool resolves where the caller's own
Conduit determines the operation: the Conduit it names, its Capability, the package that holds
that Capability, and the core. Step 3 is new and stands in place of today's step 3 for this
purpose: the worker's Conduit holds `example.org/conduit/tracker#issue-working.v1`, and the
package holding it declares `create-issue.v1`, so the record names
`example.org/conduit/tracker#create-issue.v1`. It reads nothing the caller may not inspect (its
own Conduit and the contracts that Conduit names), so it records nothing the caller could not
name, and it invents nothing: a tool whose local name is no Conduit the caller holds, or whose
rest those scopes do not declare as an Operation, records the tool alone. Not taken: today's
resolution alone (the finding's own case would stay unrecorded); also searching what the
target's Type offers (it depends on the target, which the caller may not be able to inspect).

**Preservation tests** ([the tests](../../HOW-WE-WORK.md#preservation-tests); HOW-WE-WORK rule 1):
7, every request is recorded with what it asked for, refused or not; 5 and 8, the rule is the
same for root and any other caller, and the record discloses no tier-2 fact (ACC-056).

**Should this exist** ([HOW-WE-WORK rule 3](../../HOW-WE-WORK.md#1-the-rules-of-the-work)). Yes:
Kubernetes audit events and CloudTrail record the verb or event name of a denied request as of an
allowed one; a record of a refusal that names only a spelling cannot be found by its operation.

**When it runs.** After order 431b and DEC-223 have merged. Through Conduit: one Codex worker
turn, the blind Codex verifier and the Claude reader at once (a promise's text, [DEC-189](../decisions/log.md#dec-189-2026-11-24-the-claude-reader-reads-text-facing-orders-only)),
one fix turn, the gate (DEC-046, DEC-071, DEC-033). The coordinator's, open to the owner's strike
([DEC-029](../decisions/log.md#dec-029-2026-11-20-who-decides-and-who-does)): the sentence's
words, the case's ID and fixture, and the test names.

**Shared files.** Order 436 changes the same `tracker.rs`; the later to merge rebases and keeps
both changes.

**Stop rule.** Stop, change nothing further, and report only for a contradiction between promises
(give both), a step needing a change outside Scope (give its failing line), a file outside Scope
that must change, an existing case whose expectation changes otherwise than decision 3 allows, a
crate missing from cargo's cache, or a test that would reach the network. Where this order's
wording contradicts a promise it does not change, the promise governs: apply it and list it under
`own_choices`, with every choice no decision governs.

## The decisions

Read first REC-001, REC-002, ACC-001, ACC-056 and IFC-012; `record.v1` and `refusal.v1` in
`spec/core/results.yaml`; `explain::access_route`, `explain::diagnostic`, `access::decide` and
the invoke path's records in `requests.rs` (`reject_diagnostics`, `rejection_route`, `end`, and
where `access_data` is built); and `conformance/conventions/explain/refusal-tiers/` and
`conformance/conventions/access/capability-skew/`.

1. **REC-002** (`spec/conventions/records.yaml`). In `observable`, after "Each of those is
   present in every record to which it applies.", insert, wrapped at the file's width:
   "The operation applies to each record of a request that was not dispatched wherever the
   request's tool resolves to one: where the tool's local name is that of a Conduit whose
   consumer is the instance that sent the request and which has not closed, and the rest of the
   tool is the name of an Operation that the Conduit lists, that its Capability includes, that
   the package holding its Capability declares, or that the core package declares, taken in
   that order. The record names that Operation by its qualified reference. A record of a
   request whose tool resolves to none holds no operation; an engine may keep the tool as the
   request spelled it." Change no other promise. Add `spec/changes/437-a-refusal-before-dispatch-records-its-operation.md`
   holding one item: "- Changed: REC-002, the record of a request that was not dispatched names
   the operation its tool resolves to, through the sender's own Conduit, and none where it
   resolves to none (DEC-223)." Experiment 012's account models no text of REC-002 (its row is
   `standing: static`), so its row does not change; `check_model_account.py` confirms it.
2. **The engine.** One resolution, in `explain` or `access`, implements decision 1's order
   exactly and returns the qualified Operation or nothing; it reads only the sender's Conduit,
   the scopes its Capability names and the core. `access_route` uses it for the `operation` it
   gives every refusal's diagnostic, keeping the spelling where it returns nothing, as today.
   Every record of a request that was not dispatched, in `access::decide` and in the invoke
   path alike, both `access-decision` and `request-ended`, whatever its reason, holds
   `operation` with that Operation where the route it copies has none and the resolution
   returns one; `tool` stays as the request spelled it. No record of a dispatched request
   changes, and no record holds the spelling under `operation`.
3. **The cases.** Add `conformance/conventions/records/refused-operation/case.yaml`, ID
   `records-refused-operation`, profile `first-build`, promises `REC-002`, `ACC-001` and
   `ACC-056`, its entry in `conventions/records/index.yaml` in byte order. Build its fixture
   from `access/capability-skew`'s, whose held Capability omits an operation its package still
   declares, or `explain/refusal-tiers`'s, by copying, not by editing either. Its steps, each by
   a non-root instance through a Conduit that lists only some operations, assert with
   `record_facts`:
   - a tool naming an operation of the Conduit's Capability's package that the Conduit does not
     list and its Capability omits: refused under ACC-001, `request-ended` with that qualified
     `operation` and the `tool`, and the reply's `refusal.operation` the same reference;
   - a tool naming a core operation the Conduit does not list: as above, with the core's
     reference (today's step 4, kept);
   - a tool whose local name is no Conduit the sender holds, and one whose local name it holds
     but whose rest no scope of step 1 declares: refused, `request-ended` with the `tool`, and
     the reply's `refusal.operation` the spelling.
   For the last two, the record has no `operation`: assert it with the matcher if it can say
   so, and otherwise in a core test that runs the same request, named in your report. Write
   `docs/work-orders/437-declared.yaml` declaring the added case and, for each existing case
   whose `refusal.operation` changes from a spelling to a qualified reference by decision 1's
   new step, that change by its path; any other change to an existing case is a stop.
4. **Order 431b's test.** In `engine/crates/shell/tests/tracker.rs`, `recorded` drops its
   branch for an ACC-001 refusal without `operation` and its comment, so every request's record
   is checked for `example.org/conduit/tracker#<operation>`, and the worker's create and close
   are checked for `tool` too. Change no other line.
5. **Failing first.** Write decision 3's case and decision 4's change, and a core unit test,
   `refused_request_records_the_operation_its_tool_resolves_to`, of decision 2 for the
   finding's case (a Capability's package declares an operation the Capability omits, the
   target's Type in another package) before decision 2's code; run each once and report its
   failing line; then its passing line. Then run `python3 tools/promise_standing.py --write`
   and commit nothing.

## Start check

From the repository root. Any line that prints otherwise means stop, change nothing and report it.

```sh
k() { f=$1; shift; for p in "$@"; do tr -s ' \n' '  ' < "$f" | grep -oF -- "$p" | wc -l | tr -d ' '; done | paste -sd' ' -; }
git status --short | wc -l | tr -d ' '  # 0
git log --oneline -80 | grep -c 'Work order 431b:'  # 1
grep -cE '^## DEC-223, ' docs/decisions/log.md  # 1
k spec/conventions/records.yaml 'Each of those is present in every record to which it applies.' 'resolves to'  # 1 0
k spec/core/results.yaml 'An unknown tool need not be decomposable into an operation'  # 1
k engine/crates/core/src/explain.rs 'pub(crate) fn access_route(' 'Then the target'"'"'s own contract scope, then the core'  # 1 1
k engine/crates/core/src/access.rs 'for key in ["caller", "consumer", "conduit", "target", "operation"]'  # 1
k engine/crates/shell/tests/tracker.rs '&& data.get("operation").is_none()' 'fn recorded('  # 1 1
grep -c 'standing: static' <(grep -A2 '^- id: REC-002$' experiments/012-model-checking/account.yaml)  # 1
ls -d conformance/conventions/records/refused-operation spec/changes/437-* docs/work-orders/437-declared.yaml 2>/dev/null | wc -l | tr -d ' '  # 0
```

Where a line moved, work from where it stands and list it under `own_choices`.

## Scope

Change `spec/conventions/records.yaml` (REC-002 alone), `engine/crates/core/src/` (the
resolution, `explain.rs`, `access.rs`, `requests.rs` and their tests), `engine/crates/shell/tests/tracker.rs`
(decision 4), `engine/STANDING.md` by the tool; create `spec/changes/437-a-refusal-before-dispatch-records-its-operation.md`,
`conformance/conventions/records/refused-operation/` and `docs/work-orders/437-declared.yaml`,
and change `conformance/conventions/records/index.yaml` and any case decision 3 lets change.
Not: any other promise, `spec/core/`, `IN_FORCE.md`, `engine/CONFORMANCE.md`, the shell's
sources, `packages/`, `tools/`, `experiments/`, a `Cargo.toml` or `Cargo.lock`. Report anything
else that needs changing.

## Done when

The first group fails today and passes after; the second, guards, passes today and after.

```sh
ok='^test result: ok\. 1 passed'
(cd engine && CARGO_NET_OFFLINE=true cargo test --offline --release -p conduit-core refused_request_records_the_operation_its_tool_resolves_to 2>&1 | grep -c "$ok")  # 1
(cd engine && CARGO_NET_OFFLINE=true cargo run --offline --release -p conduit-conformance -- .. records-refused-operation 2>&1 | tail -1)  # the case passes
(cd engine && CARGO_NET_OFFLINE=true cargo test --offline --release -p conduit-shell --test tracker 2>&1 | grep -c "$ok")  # 1
k() { f=$1; shift; for p in "$@"; do tr -s ' \n' '  ' < "$f" | grep -oF -- "$p" | wc -l | tr -d ' '; done | paste -sd' ' -; }
k spec/conventions/records.yaml 'The operation applies to each record of a request that was not dispatched'  # 1
k engine/crates/shell/tests/tracker.rs '&& data.get("operation").is_none()'  # 0
```

```sh
export PYTHONDONTWRITEBYTECODE=1
(cd engine && cargo fmt --all -- --check)
(cd engine && CARGO_NET_OFFLINE=true cargo clippy --offline --all-targets -- -D warnings 2>&1 | tail -1)  # Finished
n=$(git ls-files -o --exclude-standard); [ -z "$n" ] || git add -N -- $n
python3 tools/check_decisions.py HEAD WORKTREE | tail -1  # Errors: 0
for t in check_docs check_schemas check_private_paths check_roadmap check_model_account; do python3 tools/$t.py | tail -1; done  # Errors: 0, five times
python3 tools/set_names.py --check | tail -1 | grep -o 'Errors: 0$'  # Errors: 0
python3 tools/promise_standing.py --check | tail -1  # Errors: 0
/usr/bin/python3 tools/vector_delta.py HEAD WORKTREE --declared docs/work-orders/437-declared.yaml; echo "exit $?"  # 0 undeclared; 0 errors. then exit 0
git diff --check  # prints nothing
[ -z "$n" ] || git reset -q -- $n  # stage nothing
(cd engine && CARGO_NET_OFFLINE=true cargo test --offline --release 2>&1 | grep -E '^test result:|FAILED|panicked' | sort | uniq -c)  # the whole engine suite, once, last: only "test result: ok." lines
```

Your report gives, per decision, what changed and where; each new test's and the case's failing
line before decision 2, then its passing line; the operation the tracker test's two refusals now
record; every existing case whose expectation changed, and why; your own choices; and every
check's last line. Stage nothing.

## What follows

- **Unavailable before dispatch.** Decision 2 covers every reason; if a path records a
  not-dispatched request through a route this order did not reach, the report names it.
- **ACC-056's tier 1** now names the qualified operation in more refusals; whether its text
  should say how the operation is resolved is a question for a later order.

## Record

Run on 2026-12-03 through Conduit itself, in Pacific time, on `main` at `266f3067`, the first
order built on the dogfood engine restarted at 00:10 on that build. Drafted by the coordinator.

**Worker-3's turn**, a Codex worker in a new conversation, 00:18 to 01:35, carried out the whole
order without a stop. One resolution, `explain::tool_operation`, follows decision 1's order (the
Conduit's list, its Capability, the package holding the Capability, the core) through the sender's
own Conduit that is neither retired nor closed; `access_route` uses it and keeps the spelling where
it returns nothing, and `requests::record` adds the operation to every `access-decision` and
`request-ended` record of a request not dispatched, so `access::decide` and the invoke path go
through the same code. Failing first: the core test at `explain.rs:1399` gave no operation; the
case missed an `access-decision` record with `example.org/skew#create.v1`; `tracker.rs:971` failed
"request record must name the requested tracker operation". All three pass. The worker's create
and close in the tracker test now record `example.org/conduit/tracker#create-issue.v1` and
`example.org/conduit/tracker#close-issue.v1`, with their tool spellings. Its own choices: it read
ACC-037 ("nothing else about the request is examined or reported") as governing over decision 2's
"whatever its reason", and resolves nothing for a request whose authority cannot be established;
the case is built from portable registration inputs (refusal-tiers' first start and
capability-skew's contracts), because a new snapshot fixture is refused by the portability
controls; two existing core unit fixtures hold contracts on their Conduits, their assertions
unchanged. It met a non-fatal measures-append warning at `engine/crates/shell/src/lib.rs:1176`
("No such file or directory") in the whole suite, which passed; not patched, outside scope.

**The case.** `records-refused-operation` (REC-002, ACC-001, ACC-056), six steps: a package
operation the Capability omits, a core operation, a local name the sender holds no Conduit for and
an unknown rest; the last two assert with `absent` pointers that both records hold no operation.
No existing case changed. `vector_delta.py`: 1 change, 0 flips, 0 undeclared, 0 errors.

**Two blind reads**, 01:36 on 2026-12-03, in new conversations. The Codex verifier,
`root-verifier-3.turn.v1`, passed with no finding (01:36 to 01:40). The Claude reader,
`root-reader-a.turn.v1` (01:36 to 01:45), agreed that ACC-037 governs, and found two musts on how
the code applied it: OPS-023 forbids the same examination for a request the stopping engine does
not take (OPS-037), whose records still got an operation; and the skip keyed on the reported ruleId
missed an unreadable request, reported invalid under OPS-023, whose authority could not be
established. It found two shoulds (REC-002's sentence does not say why such records hold no
operation; no test would fail if the target's own scope were searched again) and one nit (the
paragraph's reflow).

**The fix turn**, worker-3 in the same conversation, 01:46 to 02:03, keys the resolution on the
condition: `access::decide` and the invoke path mark a record for resolution only when the request
was taken and its authority can be established, and `requests::record` consumes the marker before
anything is kept. The core test's stopping and unreadable branches failed first and pass; a new part
gives the target's own scope an Operation no other scope declares and finds it unresolved, the
records without an operation and the diagnostic with the spelling. REC-002's paragraph was
reflowed, no word changed. **The confined re-read**, the Codex verifier in a fresh conversation,
02:04 to 02:06, passed with no finding.

**The coordinator's rulings and choices**, open to the owner's strike, none an owner ruling: the
order's own (decision 1's words and its reading of DEC-223, the case's ID and fixture, the test
names); the reader's two musts accepted as applications of the unchanged ACC-037 and OPS-023; the
reader's first should not given to the worker, since decision 1's words are the coordinator's and
stayed as written.

**Open to the owner.** REC-002's new sentence says a not-dispatched record names its operation
wherever the tool resolves; under ACC-037 and OPS-023 (authority that cannot be established, a
request the stopping engine does not take) the record holds none although the tool may resolve,
and REC-002 does not say so. Whether decision 1's sentence gains that exception is a spec wording
question for a later order.

**Leftover shoulds and nits**: the REC-002 exception above.

The gate's run on the squash is the coordinator's, at the merge.
