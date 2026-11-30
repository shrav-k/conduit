# Work order 422: an operation that no Agent's turn may overlap (PND-018, DEC-120, for order 413's commit and push)

You are a Codex worker carrying out one work order in this repository. Read
[AGENTS.md](../../AGENTS.md), its section "If you were given a work order" above all, then this
order. Report in the shared schema, `004-i2-01-vectors-and-first-start.schema.json`; leave
`vectors` empty, since no case changes. This order needs no network, and every crate it builds is
cached: run cargo offline, and if a crate is missing, stop and report, and fetch nothing. Run one
cargo command at a time, and not `tools/gate.py` or the whole engine suite. Never print a whole
large file, case, diff or log: use `head`, `tail`, `grep`, `sed -n` or a count. Never run `env`,
`printenv`, `set` or `export -p`, never print an environment variable's value, and never read or
print a key, a token or any credential, even one a test made. Run no `conduit` outside a test, no
`codex` or `claude`, and sign in nowhere: every implementation a test meets is scripted. Open,
copy or read no store but one a test makes in a temporary directory: never the dogfood's. Prefix
each `python3` with `PYTHONDONTWRITEBYTECODE=1`. Every file you write is public: no absolute
local path, user, machine or account name, or private repository name.

## What and why

**The owner's words.**
[DEC-120](../decisions/log.md#dec-120-2026-11-23-the-guard-checks-before-each-turn-and-a-started-turn-runs-to-its-end):
"I don't want to modify how the models operate just police their usage", then "Yes, check
before turns only (Recommended)": the engine decides before a call that starts model work and
"never stops a dispatched turn". This order keeps that rule for a second check before turns.
The earlier DEC-212 citation was incorrect: that entry concerns token permissions, not
turn exclusion. This order cites DEC-120 alone for the rule above; it claims no further
owner decision. The coordinator's 422b-1 ruling makes only open Conduits count: closing
one removes it under CON-008 and LIF-035, even while its consumer's turn is in progress.
An Agent's own configuration reference to a copy continues to make it work on that copy.
[DEC-095](../decisions/log.md#dec-095-2026-11-23-a-guarded-hold-reports-unavailable-at-the-login-hold),
"Accept (Recommended)": a call held before a turn reports unavailable "and never queued", the
form this order's hold takes.
[DEC-018](../decisions/log.md#dec-018-2026-11-20-what-an-agent-reaches-enforcement-in-v0-after-s2):
"for now to assess conduit we should allow reads and freedom for agents": an Agent's own tools
work in its directory outside Conduit (CTR-014), so the engine cannot see them write, only
whether it has a turn of that Agent in progress. The working copy is the `git` package's
([DEC-021](../decisions/log.md#dec-021-2026-11-20-how-packages-are-organized)).

**The need.** Order 413 (the `git` package's `commit.v1` and `push.v1`, drafted and held) must
not commit a working copy while an Agent that works in that copy has a turn in progress, paused
or not, and no such turn may start until the commit has ended. Nothing in Conduit can say this
today. A patch from `changes.v1` that matches what was reviewed shows the copy's files at one
moment; it does not show that no turn is writing them, and a turn that writes after the patch
was taken lands in the commit unreviewed or is lost from it.

**Today** (`main` at `a628aa19`). CTR-002 names the marks an Operation contract's `spec` may
hold (`effect`, `startsModelWork`, `deduplicates`, `reservedToRoot`, `changes` and three hints),
and `operation-spec.v1` rejects any other key under SUB-005. PND-005's one-at-a-time hold is the
only rule that reads other invocations in progress before a dispatch, and only for a login's
Agents after a lapse notice; PND-016 decides a turn on its login's admission report and is spec
alone (four expected failures, `"reason": "PND-016, order 316`). In the core,
`requests::invoke_inner` decides OPS-023's reasons, answers a repeat (`answer-repeat`), then
holds a turn under `login_resource::hold_work` (PND-005's one-at-a-time hold) and the sign-in
holds (PND-005, PND-011), and then dispatches, adding to `State::invocations` an entry with
`state` `in-progress`, its `contract` and its `held_target`. `registration::instance_references`
collects an instance's references through its Type's schema (OBJ-021), and `access::may_inspect`
says what a caller may see. No source names a turn's exclusion.

**Preservation tests** ([the tests](../../HOW-WE-WORK.md#preservation-tests); HOW-WE-WORK rule 1): 1, the
engine decides on which invocations are in progress, never on an Agent's reasoning, and nothing
of this reaches a turn; 6, nothing is queued or resumed, a held turn is never dispatched later,
and no turn is started, stopped or cancelled by it; 7, each held request names what held it, by
inspection, and its record names PND-018 (REC-001); 2, it grants nothing: it only holds a request
that access permitted, whose access record stands. None at risk: a request is held that is
dispatched today only where a contract states `excludesTurns`, which no package does.

**Should this exist** ([HOW-WE-WORK rule 3](../../HOW-WE-WORK.md#1-the-rules-of-the-work)). Yes,
by existing practice, as a readers-writer lock taken without waiting. `flock(2)` gives any number
of holders `LOCK_SH` or one `LOCK_EX`, and with `LOCK_NB` a request that conflicts fails at once
with `EWOULDBLOCK` instead of waiting; PostgreSQL's `LOCK ... NOWAIT` errors rather than waits.
Git itself refuses a second writer: "Unable to create '.git/index.lock': File exists. Another git
process seems to be running in this repository", and says to try again when it ends. Kubernetes
decides "in use" from references: a PersistentVolumeClaim is "in active use by a Pod when a Pod
object exists that is using the PVC" (storage object in use protection), and the
`ReadWriteOncePod` access mode lets one Pod alone use a volume. Here a turn holds the shared side
on every instance its Agent works on, an operation marked `excludesTurns` the exclusive side on
its target, and neither waits. Not taken: queueing either side (DEC-095), or deferring as
Kubernetes defers a protected deletion; stopping, cancelling or delaying a dispatched turn
(DEC-120); a lease's duration and renewal, which a holder that may die needs, as the engine knows
what is in progress and a restart ends it (IMP-007); exclusion between two marked invocations
(writer and writer), which the package keeps; a per-operation choice of which Agents count;
watching an Agent's own tools.

**When it runs.** On `main`, now, before order 413 (DEC-180: pairs 3 and 4 take engine work).
Through Conduit, in two halves from the start, each with its own Codex worker turn, the blind
Codex verifier and the Claude reader at once (spec and diagnostic text,
[DEC-189](../decisions/log.md#dec-189-2026-11-24-the-claude-reader-reads-text-facing-orders-only)),
one fix turn and the gate
([DEC-050](../decisions/log.md#dec-050-2026-11-22-both-reads-on-every-order),
[DEC-033](../decisions/log.md#dec-033-2026-11-20-the-testing-audit)): 422a, the spec (decisions 1
to 8), then 422b, the engine, on 422a's build (decisions 9 to 15). *In two halves*, after the
Done when, gives each half's Start check and Done when. 422a adds three cases: its report's
`vectors` lists them, all expected failures, in place of the opening's "leave `vectors` empty";
422b's stays empty, as it changes no case. By ruling 89, each decision says what must hold; how
is yours. The coordinator's choices, open to the owner's strike
([DEC-029](../decisions/log.md#dec-029-2026-11-20-who-decides-and-who-does)): the name
`excludesTurns` (decision 1); the set of Agents fixed by the spec as those that work on the
target, the Agent itself, an open Conduit's consumer, or an Agent whose configuration
refers to it, rather than chosen per operation; "unavailable", not "refused", which OPS-023 keeps
for access; one promise for both sides, PND-018, after PND-016 in `pending.yaml`, where PND-005's
and PND-016's holds stand; PND-018 decided after PND-005's and PND-011's holds and before
PND-016's; no exclusion between two marked invocations; no exemption for the turn an onward
request serves; an end of any outcome, unknown included, lifting the exclusion;
`turn-exclusion.v1` with its `running` list, rather than text alone as PND-005's holds give; the
cases' project, names and titles; the test names.

**Shared files.** Order 413 marks `commit.v1` and `push.v1` `excludesTurns: true` in
`packages/git` once 422b has merged. The engine orders for PND-016's ask and hold change
`invoke_inner` at the same place: whichever merges later rebases, and PND-016's decision stands
after PND-018's. Orders 299 and 309 took PND-015 and PND-017 (order 316's Shared files); this
order takes PND-018. Orders 404 and 405 change `packages/git` and its setup. Whichever of two
orders merges later rebases, keeps both and reruns `promise_standing.py --write`.

**Stop rule.** Stop, change nothing further, and report only for a contradiction between promises
(give both), a step needing a change outside Scope (give its failing line), or a file outside Scope
that must change. Where this order's wording contradicts a promise it does not change, the promise
governs: apply it and list it under `own_choices`, with every choice no decision governs.

## The decisions

Read first CTR-002, CTR-014, IMP-001, IMP-003, IMP-007, OBJ-021, OPS-005, OPS-007, OPS-012,
OPS-023, OPS-024, OPS-032, IFC-025, IFC-028, LIF-011, REC-001, PND-005, PND-011 and PND-016;
the schemas `operation-spec.v1` (`spec/schemas/contracts.yaml`) and `diagnostic.v1` and
`admission-hold.v1` (`spec/core/results.yaml`); orders 316 and 317 and their Records. For 422b,
in the core, `invoke_inner`, `reject_diagnostics` and the dispatch that builds an invocation entry
in `requests.rs`; `hold_work` in `login_resource.rs`; `instance_references` in `registration.rs`;
`open`, `may_inspect` and `routing` in `access.rs`; `State` in `lib.rs`; the helpers of
`login_resource_tests.rs`. Wrap each insertion at its file's width. In the YAML, indentation and
flow style are the file's, and a `#` line stands for what it names. No text under `spec/` names a
vendor or client product. "A" → "B" replaces A wherever it wraps; "A" +"B" adds B after A.

### 422a: the spec

1. **The mark** (CTR-002, `operation-spec.v1`). Its name is `excludesTurns`: it says what it
   excludes, in the form of `startsModelWork`, a boolean that is false where absent. Not
   `exclusive`, the word `flock(2)` and PostgreSQL use for the writer's side, which would promise
   exclusion of other exclusive holders and of every other call, which this mark does not give;
   not `excludesConsumerTurns`, as a consumer in Conduit is a Conduit's (`spec/definitions.md`),
   while the Agents it excludes include ones that only refer to the target.
   - CTR-002's `then`: "`startsModelWork`;" +" `excludesTurns`, the mark of an operation that no
     turn of an Agent working on its target may overlap (PND-018);".
   - CTR-002's `observable`: "`startsModelWork`, `deduplicates` and `reservedToRoot` are
     booleans" → "`startsModelWork`, `excludesTurns`, `deduplicates` and `reservedToRoot` are
     booleans"; "IMP-003 and ACC-032 state what the first and the last of them mean," +" PND-018
     what `excludesTurns` means,"; and, after that sentence, "A contract marked both
     `excludesTurns: true` and `startsModelWork: true` is rejected by `operation-spec.v1`, under
     SUB-005: a turn cannot exclude turns."
   - `operation-spec.v1`: after `startsModelWork`, the property `excludesTurns`, `type: boolean`,
     with the description "The mark of an operation that no turn of an Agent working on its
     target may overlap: it is not dispatched while such a turn is in progress, and no such turn
     is dispatched while it is (PND-018). Absent means false. Never beside `startsModelWork:
     true`."; and a rule that rejects the two marks true together (`not` of both `const: true`
     and both required, beside the existing `if` and `then`). Its description: "which only an
     Operation contract of the core package may be." +" An operation that no turn of an Agent
     working on its target may overlap is marked `excludesTurns: true` (PND-018)."
   - `spec/schemas/examples/invalid/CTR-002-excludes-turns-starts-model-work.yaml`, written as
     its `CTR-002-*` neighbours are, an Operation marked both, and its line in
     `engine/crates/loader/tests/expected/invalid-verdicts.txt` (`... schema`), in that file's
     order.
2. **PND-018** (`spec/promises/pending.yaml`, after PND-016; convention, must). When: "An
   operation whose contract is marked `excludesTurns: true` (CTR-002) would be dispatched to its
   target, or the engine would dispatch a request for an operation whose contract is marked
   `startsModelWork: true` to an Agent, either as a request or a new attempt of one (OPS-012,
   OPS-024): OPS-023's reasons and the holds of PND-005 and PND-011 have been decided, and none
   applies." Then: "An Agent works on an instance where the instance is that Agent, where the
   Agent is the consumer of an open Conduit whose target is the instance, or where
   the Agent's configuration holds a reference to the instance (OBJ-021). A turn is an
   invocation in progress (IFC-028) of an operation marked `startsModelWork: true` whose target
   is an Agent, whatever that Agent's conditions report (LIF-011). A request for an operation
   marked `excludesTurns: true` is not dispatched while a turn is in progress on an Agent that
   works on its target, and a request that would start a turn is not dispatched while an
   invocation of an operation so marked is in progress whose target that Agent works on. Either
   reports unavailable, with an error diagnostic whose `ruleId` is PND-018 and whose
   `properties.exclusion` has the form of the core schema `turn-exclusion.v1`. Every such request
   ends finally: nothing of it is queued, resumed or dispatched after it ends." Observable, in
   your words and citing no decision:
   - which Agents work on an instance, and which invocations are in progress, are read when the
     request is decided, from the Conduits, the configurations and the invocations as they then
     stand; an invocation that has ended, whatever its outcome, excludes nothing more, one that
     ended unknown among them (OPS-007, DL10, or a restart under IMP-007); the engine excludes the
     turns it dispatched and reads nothing of an Agent's own tools (CTR-014);
   - a dispatched turn runs to its end: the engine never stops, cancels or delays a turn, or an
     invocation of a marked operation, under this promise, and sends each exactly as without it;
     nothing of this promise reaches an Agent's implementation;
   - only these requests are held: two invocations of marked operations do not exclude each
     other; a request for an operation not so marked, on the target or elsewhere, is decided as
     without this promise, and so is an onward request a turn sends, except that a turn's onward
     request for a marked operation whose target its own Agent works on is held by that turn;
   - a request that PND-016 made wait is decided under this promise when its wait ends: an
     invocation of a marked operation that began meanwhile holds it under PND-018;
   - a repeat of a marked request in progress reports conflict under OPS-032, as OPS-023 puts
     conflict first; a held request's record names PND-018, as REC-001 has a request that ends
     without being dispatched;
   - for a marked operation held, the text names its operation and its target and each turn in
     progress that holds it, by the turn's operation, its Agent's kind, name and ID and the
     turn's invocation, all three only where the caller may inspect that Agent, otherwise as a
     turn of an Agent that works on the target, and how many there are; it says that the
     operation was not dispatched and nothing of it is queued, that the engine stops no turn for
     it, and that the caller waits for those turns to end and sends the request again, which is
     decided afresh;
   - for a turn held, the text names the Agent and the turn's operation and each invocation of a
     marked operation in progress that holds it, by its operation, its target's kind, name and ID
     and its invocation, all three only where the caller may inspect that target, otherwise as an
     operation that excludes turns on an instance this Agent works on; it says that the turn was
     not dispatched, started no model work and is not queued, and that it may be sent again once
     that invocation ends;
   - `turn-exclusion.v1` gives the same in its fields, named by the same inspection rule.
3. **`turn-exclusion.v1`** (`spec/core/results.yaml`, after `admission-status.v1`; in the header,
   `turn-exclusion.v1 PND-018 (what held an operation that excludes turns, or a turn)`):

   ```yaml
   spec:
     type: object
     properties:
       held: {enum: [operation, turn]}
       running:
         type: array
         minItems: 1
         items:
           type: object
           properties:
             invocation:  # id.v1 or null, by anyOf
             operation:   # qualified-reference.v1 or null, by anyOf
             target:      # object.v1 or null, by anyOf
           required: [invocation, operation, target]
           additionalProperties: false
     required: [held, running]
     additionalProperties: false
   ```

   Its description: "What held a request under PND-018. `held` is `operation` where the request
   was for an operation marked `excludesTurns: true`, and `turn` where it would have started a
   turn. `running` lists each invocation in progress that held it, in the order they were
   dispatched: for an operation, each turn on an Agent that works on its target; for a turn,
   each invocation of a marked operation whose target the Agent works on. Each item gives the
   invocation, its operation and its target: for a turn its Agent, for a marked operation the
   instance it excludes turns on. `invocation`, `operation` and `target` are all null where the
   caller may not inspect that target, and all three are given where it may." Export it in
   `spec/core/conduit.yaml` after `admission-status.v1`, and add its row to
   `spec/core/README.md` after `admission-status.v1`'s: "| `turn-exclusion.v1` | Schema |
   PND-018: what held an operation that excludes turns, or a turn |".
   `diagnostic.v1`'s description: "under PND-016 carries no `properties.admission`." +" A
   request held under PND-018 carries `properties.exclusion` in the form `turn-exclusion.v1`.";
   in the header, under `diagnostic.v1`'s entry, a line "PND-018 (a request held by a turn's
   exclusion carries `properties.exclusion`)".
4. **PND-016's and PND-005's sentences** (`spec/promises/pending.yaml`).
   - PND-005's `observable`: "Otherwise calls on one login run in parallel, subject to PND-016."
     → "Otherwise calls on one login run in parallel, subject to PND-016 and PND-018.", as
     PND-018 holds a turn on an Agent of any login, guarded or not.
   - PND-016's `when`: "OPS-023's reasons and the holds of PND-005 and PND-011 have been decided,
     and none applies." → "OPS-023's reasons and the holds of PND-005, PND-011 and PND-018 have
     been decided, and none applies."
   - PND-016's `then`: "the holds of PND-005 and PND-011 apply to each request still waiting;
     where neither applies, a report" → "the holds of PND-005, PND-011 and PND-018 apply to each
     request still waiting; where none applies, a report".
   - PND-016's `observable`: "A hold of PND-005 or PND-011 that began meanwhile holds the request
     under that promise." → "A hold of PND-005, PND-011 or PND-018 that began meanwhile holds the
     request under that promise."
5. **The definitions** (`spec/definitions.md`), two rows after `model work`:
   - "| turn | An invocation in progress of an operation marked `startsModelWork: true` whose
     target is an Agent: the model work it started, running or paused. PND-018 holds an
     operation marked `excludesTurns: true` while a turn is in progress on an Agent that works
     on its target, and a new turn while such an operation is in progress. |"
   - "| works on | Said of an Agent and an instance: the instance is the Agent itself, the Agent
     is the consumer of an open Conduit whose target is the instance, or the Agent's
     configuration holds a reference to it (PND-018, OBJ-021). |"
6. **The records, the account and the fragment.** No record promise or schema changes: REC-001
   already records a request that ends without being dispatched, with its deciding promise.
   PND-018's row in `experiments/012-model-checking/account.yaml` after PND-016's, `class:
   uncatalogued` and nothing else. `spec/changes/422-operations-that-exclude-turns.md`, in the
   form `spec/changes/README.md` gives:

   ```text
   - Added: PND-018 and the operation mark `excludesTurns`: an operation so marked is not dispatched while a turn is in progress on an Agent that works on its target, and no such turn is dispatched while it is; each held request reports unavailable, never queued, and a dispatched turn is never stopped (DEC-120).
   - Added: `turn-exclusion.v1`, what held a request under PND-018, and the definitions `turn` and `works on`.
   - Changed: CTR-002, `operation-spec.v1`, `diagnostic.v1`, PND-005 and PND-016, for PND-018.
   ```

7. **Three cases,** in `conformance/conventions/requests/`, each in that family's `index.yaml` in
   `id` order, profile `first-build`, from `{"recipe":"empty"}`, layers `convention` and
   `interface`, promises `PND-018`, with the titles given. Times are 2026-11-25 UTC; T is
   10:00:00. *The exclusion project*, in `turn-exclusion-refused/` and shared by the other two by
   relative path, as `requests-limits-signals` shares its files: Operations `turn.v1`
   (`startsModelWork: true`), `seal.v1` (`effect` "Seals the copy: what it holds now is kept as
   one change.", `excludesTurns: true`) and `peek.v1` (no effect); Capabilities `turns.v1`
   (`turn.v1`) and `copy-ops.v1` (`seal.v1`, `peek.v1`); Type `shared-copy.v1`, a Resource
   offering `copy-ops.v1`; Type `copy-agent.v1`, an Agent offering `turns.v1`, whose schema
   requires `copy`, a `resource-reference.v1` or null; Resources `copy` and `other`; Agents `a`
   (`copy: copy`), `b` (`copy: other`) and `c` (`copy: null`); root's Conduits `call-a`,
   `call-b` and `call-c` listing `turn.v1`, and `seal-copy`, to `copy`, listing `seal.v1` and
   `peek.v1`; and `c-peeks`, from `c` to `copy`, listing `peek.v1`. Its manifest and fixture are
   written as `requests-login-resource-one-at-a-time`'s are. *The setup* is first start,
   registration, every setup and every Conduit opened. A held request's reply is `isError` true,
   `_meta` with `reason` unavailable and no `pendingAction`, and a first diagnostic with
   `ruleId` PND-018 and `properties.exclusion` as given; *no intent* means no external intent at
   all, so no call reaches the target and no cancellation reaches a running turn.
   - `requests-turn-exclusion-refused` (`turn-exclusion-refused/`; title "An operation that
     excludes turns is not dispatched while a turn runs on an Agent that refers to its target,
     and the turn runs on"): the setup; (i) at T a `turn.v1` on `a`: dispatched to `a`; (ii) at
     T+10s a `seal.v1` on `copy`: no intent, held with `held` `operation` and `running` `[{a's
     invocation, <turn.v1>, a}]`; (iii) a `peek.v1` on `copy`: dispatched, and it succeeds; (iv)
     a `turn.v1` on `b`: dispatched; (v) `a`'s turn succeeds; (vi) a `seal.v1` on `copy`:
     dispatched, though `b`'s turn is in progress.
   - `requests-turn-exclusion-held` (`turn-exclusion-held/`; title "A turn on an Agent that
     refers to or consumes an instance is held while an operation that excludes turns runs on
     it, and is dispatched after"): the setup; (i) at T a `seal.v1` on `copy`: dispatched; (ii) a
     `turn.v1` on `a`: no intent, held with `held` `turn` and `running` `[{the seal's
     invocation, <seal.v1>, copy}]`; (iii) a `turn.v1` on `c`, which consumes `c-peeks`: no
     intent, held with the same `running`; (iv) a `turn.v1` on `b`: dispatched; (v) a second
     `seal.v1` on `copy`, under another key: dispatched; (vi) both seals succeed; (vii) a
     `turn.v1` on `a`: dispatched.
   - `requests-turn-exclusion-ends` (`turn-exclusion-ends/`; title "Closing a Conduit ends
     its consumer's works-on relationship, while configuration references hold until a turn
     ends failed or at a restart"): the setup; (i) at T a `turn.v1` on `c`: dispatched;
     (ii) a `seal.v1` on `copy`: no intent, held by `c`'s turn; (iii) root closes `c-peeks`;
     (iv) a seal on `copy` is dispatched and succeeds while `c`'s turn is still running;
     (v) `c`'s turn ends failed; (vi) a turn on `a` is dispatched and holds a seal on `copy`
     through its configuration reference; (vii) `a`'s turn ends failed, then a seal is
     dispatched and succeeds; (viii) another turn on `a` is dispatched; (ix) `restore-state`
     ends that turn unknown under IMP-007; (x) a seal on `copy` is dispatched.

   Each `<…>` is the qualified reference of the project's contract in the form the runner gives
   one. Derive the steps with one script of your own, run once and committed nowhere, and report
   what it did; commit only case files. List the three alone in
   `conformance/expected-failures.yaml`, in `id` order, each with the reason "PND-018, order 422:
   the first build dispatches an operation marked excludesTurns while a turn runs, and a turn
   while such an operation runs; order 422b makes it pass". Each must first fail at its first
   PND-018 step, which the unchanged engine dispatches: (ii) of each case. A case that first fails at any other step is wrong: fix the case.
8. **The declaration and the standing.** Declare the three cases in
   `docs/work-orders/422-declared.yaml`, in 316's form (`kind: added`); then run
   `python3 tools/promise_standing.py --write`. No other case changes.

### 422b: the engine

9. **Works on** (PND-018, OBJ-021). In a new `engine/crates/core/src/exclusion.rs`, an Agent works
   on an instance where: it is that instance; it is the consumer of a Conduit the engine holds,
   not retired and open, whose target is the instance, read as `access::routing` reads a
   Conduit's consumer and target; or the Agent's `config` holds a reference to the instance,
   found by walking `config` through its Type's `schema` alone, as the first `inspect` of
   `registration::instance_references` walks it, so that an author's map of `kind` and `id`
   under a place no reference schema governs is no reference. Not the whole of
   `instance_references`: it also collects instance inputs' destinations, requirement arguments,
   `placement`, `runtime` and nested Conduits' targets, none of which is configuration under
   PND-018. Extract that `config` walk into a helper both call, or write one that walks the
   same way; either way `instance_references` returns what it returns today. Only Agents work on
   anything: an Interface or a Resource that consumes a Conduit to the target holds nothing.
   Read it when each request is decided, never cached.
10. **An excluding operation held** (PND-018, OPS-023, IFC-025). In `invoke_inner`, after the
    sign-in holds and before the dispatch builds the invocation entry, a request whose contract
    is marked `excludesTurns: true` is not dispatched where `State::invocations` holds an entry
    in progress whose contract is marked `startsModelWork: true` and whose held target is an
    Agent that works on the request's target. Reject it through `reject_diagnostics`, reason
    unavailable, rule PND-018, with decision 12's diagnostic, and push a decision
    `hold-for-turn-exclusion` naming PND-018, OPS-023 and IFC-025 and the invocations that held
    it. No intent is made, no entry is added, and every entry in progress stays as it was.
11. **A turn held** (PND-018, PND-005, PND-011). At the same place, a request whose contract is
    marked `startsModelWork: true` and whose target is an Agent is not dispatched where an entry
    in progress has a contract marked `excludesTurns: true` and a held target the Agent works on;
    rejected and recorded as in decision 10, with `held` `turn`. PND-005's and PND-011's holds
    are decided first, as they are now, so a request both would hold carries theirs. A new
    attempt (OPS-012, OPS-024) is decided as a request is. PND-016's decision, when its order
    builds it, stands after this one.
12. **The diagnostic** (PND-018, IFC-025). One error diagnostic, `ruleId` PND-018, with
    decision 2's text and `properties.exclusion` in `turn-exclusion.v1` form, `running` in
    dispatch order; each item's `invocation`, `operation` and `target` all null where
    `access::may_inspect` says the request's caller may not inspect that target, and the text
    then naming none of them. For a seal held by `a`'s turn, as root sees it:

    ```text
    seal.v1 on Resource copy (<id>) reports unavailable under PND-018: 1 turn is in progress on
    an Agent that works on this instance: Agent a (<id>), invocation <id>. The request was not
    dispatched and nothing of it is queued; the engine stops no turn for it. Wait for that turn
    to end, then send the request again: it is decided afresh.
    ```

    The words are yours within decision 2; the facts are these.
13. **State and ends** (PND-018, IMP-007, DL2). Nothing is stored: the exclusion is read from
    `invocations` and the objects, so `State` gains no member, the store's format is unchanged
    and memory equals disk. An entry ends excluding when it leaves `in-progress`, whatever its
    outcome; a restart already ends entries in progress unknown (IMP-007), which ends the
    exclusion with them.
14. **The cases and the rows.** Remove 422a's three entries from
    `conformance/expected-failures.yaml`. At the end of `engine/CONFORMANCE.md`, a section
    `## Operations that exclude turns (order 422)` whose one paragraph reads: "From order 422, a
    request for an operation whose contract is marked `excludesTurns: true` is not dispatched
    while a turn, an invocation in progress of an operation marked `startsModelWork: true`, is in
    progress on an Agent that works on its target: the target itself, an open Conduit's consumer, or an Agent whose configuration refers to it; and a turn on such an Agent is not
    dispatched while such an operation is in progress on it. Each reports unavailable under
    PND-018, after PND-005's and PND-011's holds, naming what holds it as the caller may inspect
    it, and nothing is queued; no turn is stopped, and an end of any outcome, a restart's
    included, releases it. Nothing is stored for it (PND-018, `requests-turn-exclusion-refused`,
    `requests-turn-exclusion-held`, `requests-turn-exclusion-ends`)." Then run
    `python3 tools/promise_standing.py --check`, and `--write` where it fails.
15. **Tests.** Write them first, run them on the otherwise unchanged code and report each line.
    They go in a new `engine/crates/core/src/exclusion_tests.rs`, declared in `lib.rs` as
    `admission_tests` is, with the helpers of `login_resource_tests.rs` (`context`, `project`,
    `run_case`, `invoke`, `complete`). *The exclusion state* is
    `requests-turn-exclusion-refused`'s through its setup (`run_case` with the exclusion project
    and the setup's step count). Check each `properties.exclusion` against `turn-exclusion.v1`
    with `first_core_failure`.
    - `works_on_reads_the_agent_its_conduits_and_its_references` (decision 9): in the exclusion
      state, `a` works on `copy` and on `a`, not on `other`; `b` on `other` and on `b`, not on
      `copy`; `c` on `copy` and on `c`, but not on `copy` once `c-peeks` is closed; root on
      nothing. In a project of yours from the exclusion project whose `copy-agent.v1` adds
      `note`, an object no reference schema governs, an Agent whose `note` is `{kind: Resource,
      id: <copy's ID>}` and whose `copy` is null does not work on `copy`. Calling
      `exclusion`'s check directly, `a` works neither on its `placement`'s node nor on its
      `runtime`'s Resource where it states one, though `instance_references` collects both, and
      `instance_references` still returns, for `a`, the set it returns today. A requirement
      argument is no case: a requirement is applied only to a Conduit (CTR-005, CON-018), so no
      Agent holds one. Today it does not compile; report that line.
    - `excluding_operation_held_while_a_turn_runs` (decisions 10 and 12): the first case's steps
      (i) and (ii): the seal reports unavailable with one PND-018 diagnostic, decision 12's
      facts and a valid `properties.exclusion`; `state.invocations` is as before it, `a`'s entry
      still in progress; no intent; the request's end record names PND-018. Then (iii) to (vi)
      as the case gives them. Today the seal is dispatched.
    - `turn_held_while_an_excluding_operation_runs` (decisions 11 and 12): the second case's
      steps, with the same checks for `a`'s and `c`'s turns; `a`'s held turn sent again while
      the seal runs is held again, as a new request, since a held request has no invocation and
      no outcome (OPS-005). Then the new-attempt path: once the seals end, a `turn.v1` on `a`
      under key K is dispatched and ends failed; a `seal.v1` on `copy` is dispatched; the failed
      turn's request repeated with K and the same contents, which OPS-024 would dispatch as a
      new attempt, is held under PND-018 with no new attempt dispatched and the failed
      invocation unchanged; once the seal ends, the same repeat is dispatched as a new attempt.
      Today both turns and the new attempt are dispatched.
    - `exclusion_names_only_what_the_caller_may_inspect` (decision 12): in a project of yours
      from the exclusion project with an Interface `observer` holding a Conduit to `copy` listing
      `seal.v1` and a Conduit to `b` listing `turn.v1`, and none that lets it inspect `a` or
      `copy`: (i) while root's turn on `a` runs, `observer`'s seal is held with `running`
      `[{null, null, null}]` and text naming no Agent, operation or invocation and saying that 1
      turn of an Agent that works on the target is in progress; (ii) with `b`'s `copy` set to
      `copy` in that project, while root's seal on `copy` runs, `observer`'s turn on `b` is held
      with `running` `[{null, null, null}]` and text naming no operation, target or invocation
      and saying that an operation that excludes turns on an instance this Agent works on is in
      progress; (iii) root, which may inspect all, gets every field. Today each is dispatched.
    - `exclusion_ends_with_the_invocation` (decision 13): a turn that ends failed, one that ends
      unknown and one in progress at `restore-state` each release the seal, and a seal that ends
      failed releases a turn; a serde round trip of the state while a seal runs leaves the
      turn held. Today no request is held.
    - An existing test changes only where it dispatches a request PND-018 now holds; none is
      expected to. Report each.

## Start check

From the repository root. Each line's value is the one it prints at `a628aa19`, where this order
was written, but for the last, which was not run while drafting:

```sh
j() { tr -s ' \n' '  ' < "$1" | grep -oF -- "$2" | wc -l | tr -d ' '; }
k() { f=$1; shift; for s; do j "$f" "$s"; done | paste -sd' ' -; }
git status --short | wc -l | tr -d ' '  # 0
for d in 120; do sed -n "/^## DEC-$d, /,/^## /p" docs/decisions/log.md | grep -c '^Status: accepted'; done | paste -sd' ' -  # 1: DEC-120 is accepted
grep -rhoE 'excludesTurns|PND-018|turn-exclusion' spec conformance engine/crates packages | wc -l | tr -d ' '  # 0
grep -cE '^- id: PND-01[5-8]$' spec/promises/pending.yaml  # 1: PND-016 alone
k spec/promises/pending.yaml "OPS-023's reasons and the holds of PND-005 and PND-011 have been decided, and none applies." 'the holds of PND-005 and PND-011 apply to each request still waiting; where neither applies, a report' 'A hold of PND-005 or PND-011 that began meanwhile holds the request under that promise.' 'Otherwise calls on one login run in parallel, subject to PND-016.'  # 1 1 1 1
k spec/promises/contracts.yaml 'itself; `startsModelWork`; `deduplicates`, the mark' '`startsModelWork`, `deduplicates` and `reservedToRoot` are booleans, and one that is absent is false; IMP-003 and ACC-032 state what the first and the last of them mean, OPS-012'  # 1 1
grep -c '^    startsModelWork: {type: boolean}$' spec/schemas/contracts.yaml  # 1
k spec/core/results.yaml 'every reason names its deciding rule (IFC-050). A hold under PND-016 on a report'  # 1
grep -cE '^  - admission-status\.v1$' spec/core/conduit.yaml  # 1
grep -c '^| model work |' spec/definitions.md  # 1
grep -c '^- id: PND-016$' experiments/012-model-checking/account.yaml  # 1
grep -c '"reason": "PND-016, order 316' conformance/expected-failures.yaml  # 4
grep -cE '^\| PND-016 \| convention \| must \| 6 \| 5 \|' engine/STANDING.md  # 1
k engine/crates/core/src/requests.rs 'fn invoke_inner(' 'if contract["spec"]["startsModelWork"] == true' 'crate::login_resource::hold_work(t, a, c, &target, &route, &access_record_id)?' 'let held_for_sign_in = sign_in::request_is_held(&t.state, &target, &contract);' 'let mut invocation = json!({"id":id,"key":key,"sender":route["consumer"],'  # 1 2 1 1 1
k engine/crates/core/src/registration.rs 'pub(crate) fn instance_references('  # 1
k engine/crates/core/src/access.rs 'pub(crate) fn may_inspect(' 'pub(crate) fn open(path: &Value) -> bool {'  # 1 1
k engine/crates/core/src/lib.rs 'mod admission_tests;' 'pub invocations: Vec<Value>,'  # 1 1
for f in engine/crates/core/src/exclusion.rs engine/crates/core/src/exclusion_tests.rs spec/changes/422-operations-that-exclude-turns.md docs/work-orders/422-declared.yaml conformance/conventions/requests/turn-exclusion-refused; do test -e "$f"; echo $?; done | paste -sd' ' -  # 1 1 1 1 1
h=$(cd engine && rustc -vV | sed -n 's/^host: //p')
(cd engine && cargo metadata --offline --locked --format-version 1 --filter-platform "$h" >/dev/null 2>&1); echo "engine $?"  # engine 0
```

Where a line prints otherwise, stop, change nothing and report it. A second line other than
`1` means DEC-120 is not logged and accepted: this order cites it, so it waits. A third other than `0` means
the mark or the promise is already in the tree; a fourth other than `1`, that order 299 or 309
merged or PND-018 is taken; the fifth to eleventh, that the spec moved since this order was
written; a twelfth or thirteenth, that PND-016's engine orders merged, so read Shared files and
report; the fourteenth to seventeenth, that the code moved. Where it is dispatched in two halves,
422b's worker runs this check on 422a's build as *In two halves* says.

## Scope

422a changes, as decisions 1 to 8 say: CTR-002 in `spec/promises/contracts.yaml`; PND-005's
sentence, PND-016 and PND-018 in `spec/promises/pending.yaml`; `operation-spec.v1` in
`spec/schemas/contracts.yaml`, and its header only where it lists CTR-002's marks; one file in
`spec/schemas/examples/invalid/` and its line in
`engine/crates/loader/tests/expected/invalid-verdicts.txt`; in `spec/core/`, `results.yaml`,
`conduit.yaml` and `README.md`; `spec/definitions.md`'s two rows;
`spec/changes/422-operations-that-exclude-turns.md` (new); PND-018's row of
`experiments/012-model-checking/account.yaml`; the three case directories, their index entries and
their expected-failures entries; `docs/work-orders/422-declared.yaml` (new); and
`engine/STANDING.md` by the tool alone. No engine source, `spec/CHANGES.md`, any README's count, any
other promise or case, `packages/` or `tools/`.

422b changes, for decisions 9 to 15, in `engine/crates/core/src/`: `exclusion.rs` (new),
`exclusion_tests.rs` (new), `lib.rs` (the two `mod` lines), `requests.rs`, `registration.rs` only to
extract decision 9's `config` walk from `instance_references` without changing what that returns,
`access.rs` only where a helper of Conduits by consumer and target belongs there, and `explain.rs`
only where PND-018's text needs it; the three entries of `conformance/expected-failures.yaml`;
`engine/CONFORMANCE.md`'s new section; and `engine/STANDING.md` by the tool alone. Change an
existing test only under decision 15. Not `spec/`, a case, `docs/` (DEC-120 stays not
done), the loader, the shell, the conformance crate, `packages/` (order 413 marks the `git`
package's operations), `tools/`, a `Cargo.toml` or `Cargo.lock`. Report anything else that needs
changing.

## Done when

**422a.** Each line prints otherwise before 422a and passes after, with `j` and `k` as above:

```sh
grep -cE '^- id: PND-018$' spec/promises/pending.yaml  # 1; 0 before
k spec/promises/pending.yaml 'An Agent works on an instance where the instance is that Agent,' 'has the form of the core schema `turn-exclusion.v1`.' 'the holds of PND-005, PND-011 and PND-018 have been decided, and none applies.' 'the holds of PND-005, PND-011 and PND-018 apply to each request still waiting; where none applies,' 'A hold of PND-005, PND-011 or PND-018 that began meanwhile' 'Otherwise calls on one login run in parallel, subject to PND-016 and PND-018.'  # 1 1 1 1 1 1; 0 0 0 0 0 0 before
k spec/promises/contracts.yaml '`startsModelWork`; `excludesTurns`, the mark of an operation' '`startsModelWork`, `excludesTurns`, `deduplicates` and `reservedToRoot` are booleans' 'PND-018 what `excludesTurns` means,' 'is rejected by `operation-spec.v1`, under SUB-005: a turn cannot exclude turns.'  # 1 1 1 1; 0 0 0 0 before
sed -n '/^  name: operation-spec.v1$/,/^---$/p' spec/schemas/contracts.yaml | grep -c '^    excludesTurns:'  # 1; 0 before
grep -c '^  name: turn-exclusion\.v1$' spec/core/results.yaml; grep -c '^  - turn-exclusion\.v1$' spec/core/conduit.yaml; grep -c '^| `turn-exclusion\.v1` | Schema |' spec/core/README.md  # 1, three times; 0 before
k spec/core/results.yaml 'A request held under PND-018 carries `properties.exclusion` in the form `turn-exclusion.v1`.'  # 1; 0 before
grep -cE '^\| (turn|works on) \|' spec/definitions.md  # 2; 0 before
grep -c '^- id: PND-018$' experiments/012-model-checking/account.yaml  # 1; 0 before
grep -c '^- ' spec/changes/422-operations-that-exclude-turns.md  # 3; no file before
cat conformance/expected-failures.yaml conformance/conventions/requests/index.yaml | grep -cE '"id": "requests-turn-exclusion-(refused|held|ends)"'  # 6; 0 before
grep -cE '^\| PND-018 \| convention \| must \| 3 \| 3 \| outside \| none \| expected failure \|$' engine/STANDING.md  # 1; 0 before
for c in refused held ends; do (cd engine && cargo run --offline --release -q -p conduit-conformance -- .. requests-turn-exclusion-$c 2>&1 | grep -A1 "^EXPECTED FAILURE requests-turn-exclusion-$c " | cut -c1-200); done  # per case its EXPECTED FAILURE line, then "  step N: ..." at its first PND-018 step (decision 7); report each N; nothing before
```

Guards. Before 422a, its declaration and new files do not exist, so `vector_delta.py` runs
without `--declared` and nothing is added with `git add -N`: run this first, on the unchanged
tree, with the second block's lines from `check_decisions.py` to the conformance loop:

```sh
export PYTHONDONTWRITEBYTECODE=1
/usr/bin/python3 tools/vector_delta.py HEAD WORKTREE; echo "exit $?"  # Vector delta: 0 changes; 0 flips; 0 undeclared; 0 errors. then exit 0
```

After 422a, run the whole second block, the vectors test once, last:

```sh
export PYTHONDONTWRITEBYTECODE=1
n="conformance/conventions/requests/turn-exclusion-refused conformance/conventions/requests/turn-exclusion-held conformance/conventions/requests/turn-exclusion-ends docs/work-orders/422-declared.yaml spec/changes/422-operations-that-exclude-turns.md spec/schemas/examples/invalid/CTR-002-excludes-turns-starts-model-work.yaml"
git add -N $n
python3 tools/check_decisions.py HEAD WORKTREE | grep -E '^(No-case ratchet|Errors)'  # base and head equal; Errors: 0
for t in check_docs check_schemas check_model_account check_private_paths; do python3 tools/$t.py | tail -1; done  # Errors: 0, four times
python3 tools/promise_standing.py --check | tail -1  # Errors: 0
/usr/bin/python3 tools/vector_delta.py HEAD WORKTREE --declared docs/work-orders/422-declared.yaml; echo "exit $?"  # after 422a only: 0 undeclared; 0 errors; then exit 0
v='claude|codex|anthropic|openai|chatgpt'; a=$(git grep -ohiE "$v" HEAD -- spec | wc -l); b=$(grep -rohiE "$v" spec | wc -l); [ $a -eq $b ] && echo same  # same
git diff --check  # prints nothing
(cd engine && cargo test --offline --release -p conduit-loader --test examples 2>&1 | grep -c '^test result: ok\.')  # 1: the new invalid example is rejected by its schema
(cd engine && cargo test --offline --release -p conduit-conformance --test core_boundary 2>&1 | grep -c '^test result: ok\.')  # 1
(cd engine && cargo test --offline --release -p conduit-conformance --test expected_failures 2>&1 | grep -c '^test result: ok\.')  # 1
for p in requests-login-resource- requests-admission- requests-cancel requests-defaults; do (cd engine && cargo run --offline --release -q -p conduit-conformance -- .. "$p" 2>&1 | tail -1); done  # each as before 422a
git reset -q -- $n  # stage nothing, after 422a only
(cd engine && RUST_TEST_THREADS=4 CONDUIT_VECTOR_THREADS=4 cargo test --offline --release -p conduit-conformance --test vectors)  # the whole vectors test, once, last
```

**422b.** The first group prints otherwise on 422a's build and passes after; the second, guards,
passes before and after. Run each existing test you changed by name, once, too. Run the core's
tests and then the whole vectors test, once each, last; never the whole engine suite.

```sh
ok='^test result: ok\. 1 passed'
for t in works_on_reads_the_agent_its_conduits_and_its_references excluding_operation_held_while_a_turn_runs turn_held_while_an_excluding_operation_runs exclusion_names_only_what_the_caller_may_inspect exclusion_ends_with_the_invocation; do (cd engine && cargo test --offline --release -p conduit-core --lib "$t" 2>&1 | grep -c "$ok"); done  # 1 five times; 0 before
for c in refused held ends; do (cd engine && cargo run --offline --release -q -p conduit-conformance -- .. requests-turn-exclusion-$c 2>&1 | grep -c "^PASS requests-turn-exclusion-$c "); done | paste -sd' ' -  # 1 1 1; 0 0 0 before
grep -c '"id": "requests-turn-exclusion-' conformance/expected-failures.yaml  # 0; 3 before
k engine/CONFORMANCE.md '## Operations that exclude turns (order 422)' 'From order 422, a request for an operation whose contract is marked `excludesTurns: true`'  # 1 1; 0 0 before
grep -cE '^\| PND-018 \| convention \| must \| 3 \| 0 \| outside \| core \| case passes \|$' engine/STANDING.md  # 1; 0 before
grep -rl 'PND-018' engine/crates/core/src | wc -l | tr -d ' '  # 2 or more; 0 before
```

```sh
export PYTHONDONTWRITEBYTECODE=1
s() { (cd engine && cargo test --offline --release -p "$1" --lib "$2" 2>&1 | grep -c "^test result: ok\. $3 passed"); }
s conduit-core login_resource_tests:: 10  # 1
s conduit-core admission_tests:: 9  # 1
s conduit-shell memory_equals_disk_after 5  # 1
for p in requests-login-resource- requests-admission- requests-cancel requests-defaults requests-limits- requests-usage-kept; do (cd engine && cargo run --offline --release -q -p conduit-conformance -- .. "$p" 2>&1 | tail -1); done  # each as on 422a's build
(cd engine && cargo test --offline --release -p conduit-conformance --test expected_failures 2>&1 | grep -c '^test result: ok\.')  # 1
(cd engine && cargo fmt --all -- --check)
(cd engine && cargo clippy --offline -p conduit-core -p conduit-shell --all-targets -- -D warnings)
n="engine/crates/core/src/exclusion.rs engine/crates/core/src/exclusion_tests.rs"; git add -N -- $n
python3 tools/check_decisions.py HEAD WORKTREE | tail -1  # Errors: 0
for t in check_docs check_private_paths; do python3 tools/$t.py | tail -1; done  # Errors: 0, twice
python3 tools/promise_standing.py --check | tail -1  # Errors: 0
/usr/bin/python3 tools/vector_delta.py HEAD WORKTREE; echo "exit $?"  # Vector delta: 0 changes; 0 flips; 0 undeclared; 0 errors. then exit 0
git diff --check  # prints nothing
git status --short -uall | sed 's/^...//' | grep -vE '^(engine/crates/core/src/(exclusion|exclusion_tests|lib|requests|registration|access|explain)\.rs|engine/(CONFORMANCE|STANDING)\.md|conformance/expected-failures\.yaml)$' | wc -l | tr -d ' '  # 0
git reset -q -- $n  # stage nothing
(cd engine && RUST_TEST_THREADS=4 cargo test --offline --release -p conduit-core)  # the core's tests
(cd engine && RUST_TEST_THREADS=4 CONDUIT_VECTOR_THREADS=4 cargo test --offline --release -p conduit-conformance --test vectors)  # the whole vectors test, once, last
```

The `s` counts are the tests each filter names at `a628aa19`, counted in the source, not run;
the conformance guards were not run while drafting. Where one prints otherwise before your
change, report it as it prints and hold it there after.

Your report gives, per decision, what changed and where; for 422a, each changed sentence, each
case's first failing step as the runner prints it and the script that derived the cases; for
422b, each new test's failing line on the unchanged code, then its passing line, and each case's
line before and after; each existing test you changed, and why; your own choices; and every
check's last line. Stage nothing.

**In two halves.** Each half changes only the files of its own decisions within Scope.

- 422a: decisions 1 to 8, with the Start check as written and the 422a Done when.
- 422b, on 422a's build: decisions 9 to 15. Its Start check's third, fourth, fifth, sixth and
  eighteenth lines print what 422a left (about: more than `0`; `2`; `1 0 0 0`, the first count
  being PND-018's own `when`; `0 0`; `1 1 0 0 0`): report them as they print and go on; every
  other line holds as stated.

## What follows

- **Order 413** marks `commit.v1` and `push.v1` `excludesTurns: true` in `packages/git`, once
  422b has merged; its decisions and Done when then cite PND-018.
- **Found: an Agent's working copy is no reference.** An Agent's own tools work in the string at
  its `toolsDirectory` place, which the engine reads only to report it (CTR-014), so an Agent
  whose own tools work in a copy works on it, under PND-018, only where its configuration also
  refers to the copy or it consumes a Conduit to it. The dogfood's Agent Types hold no such
  reference. Before 413 is used on the dogfood, either the Agent packages' next Types gain a
  place of `resource-reference.v1` for the copy their tools work in (as order 405 makes the
  slots copies), or the dogfood registers a Conduit from each Agent to its copy: the coordinator
  orders one or asks the owner.
- **Found: an unknown end.** A turn that ended unknown, at DL10's time for a call or at a
  restart, excludes nothing more, though its client may still run. Order 413's package checks
  the copy itself before it commits (its index and files against the reviewed patch).
- **PND-016's engine orders**, the ask and the hold, check PND-018 at a waiting request's
  dispatch, after PND-005 and PND-011 and before the report, as decision 4 says; their tests add
  a seal that begins while a turn waits for its login's ask.
- **Not taken now:** exempting the turn an onward request serves, so that an Agent may commit its
  own copy from inside its turn; exclusion between two marked invocations; a status that shows
  what an instance's marked invocation holds. Each would come with its own order.
- DEC-120 stays not done until the guard's orders and order 413 merge.

## Record

Run on 2026-11-24 and 11-25 through Conduit itself, in Pacific time, on `main` with the decision
log's DEC-212 on top. Drafted by the drafter, `root-drafter.turn.v1`, on the Team seat, checked
adversarially by verifier-2 (three musts, two shoulds) and revised; built and read through
Conduit. Order 413 (commit and push) needs it.

**Worker-2's turns**, on the primary ChatGPT account. Its first attempt at 422a stood on a base
that predated orders 317 and 400, by the coordinator's mistake, and stopped; it began again on the
right base. Then 422a (the spec: `excludesTurns`, PND-018, the cases) and 422b (the engine). 422b
stopped on a contradiction: PND-018 counted an Agent as working on an instance through a Conduit
open or closed, but a closed Conduit is removed at once (CON-008, LIF-035). The coordinator ruled
open Conduits only, and the closed-Conduit case was turned to match.

**Two blind reads.** The Codex verifier, `root-verifier-2.turn.v1`, asked for one must: blockers
were listed in the invocations' original order, not their dispatch order after retries. The Claude
reader, `root-reader-a.turn.v1`, on the Team seat, asked for one must (the changelog items cited
DEC-212, a different decision), five shoulds and three nits. One fix turn by worker-2 answered all
of them. The gate's run on the squash is the coordinator's, at the merge.
