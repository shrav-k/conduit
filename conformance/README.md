# Conformance cases

Not binding. The [specification](../spec/README.md) alone binds. This is a portable convention
of the first build's runner, adopted by the admin's [decisions 3, 4 and 7](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/first-build/increment-2/decisions.md).
The [case schema](case.schema.json), with its pieces under `case-schema/`, describes the
current executable subset. Later orders extend it alongside their cases as described in
[the pieces section](#the-coverage-index-and-the-case-schema-in-pieces); an unknown input or
assertion fails rather than being skipped.

Each `case.yaml` has a stable `id`, `layers` (`language`, `convention`, `interface`), promise
IDs, a title, the `first-build` profile, an `initial` recipe, named files and ordered `steps`.
An initial recipe is `empty` or `snapshot`, whose `file` names an alias holding an explicitly
supplied established core state. A snapshot is runner metadata, not submitted Conduit
documents, and makes no transition. Cases may use JSON syntax in their YAML files;
Conduit's strict reader reads the cases and fixtures. The `index.yaml`
pieces form the coverage index; [manifest.yaml](manifest.yaml) keeps the status and policy.
The [register of promises owed a case](owed/README.md) records every uncited promise.
The four original loader settlements are named in their case titles;
the review's BOM, pattern-token and artifact-pin amendments have cases too. The artifact-pin
case checks a document and claims no execution or dependency-graph verification.

The [profile](profiles/first-build.yaml) states the admin's implementation choices. It also
lists which choices this order implements and which belong to later orders. The suite distinguishes preinstalled snapshots from
archive-install inputs with real bytes, expected hashes and fetching completions. Archive
installation implements DL7 in the profile.

## Inputs and files

`files` maps aliases to paths relative to the case directory; shared fixtures may use relative
paths into the repository. Paths are never fetched. A submitted alias is the original file
name, including `conduit.yaml` when it is a manifest. Documents are ordinary Conduit files:
runner symbols never appear in them. Bytes that intentionally fail reading live in `bytes/`.
No size or count cap is imposed on files, submissions or archives by these cases; the nesting
limit is 128 and the portable floor is 64.

Each step has one `input` and an `expect`. Supported input kinds are:

- `first-start`: supplied `evidence` (time, UUID allocations, revisions and generated suffixes)
  and a local `machine` report with optional `conduitdVersion`. The first eight object IDs
  precede their sixteen record IDs. The Machine default takes the next ID and its records
  take the next two. The Resource `store` and its two records take the last three IDs.
  `trustDomain` supplies the FST-007 namespace. A repeat consumes no allocations.
  No ambient time, hostname, version or entropy enters the core.
- `machine-observe` takes `evidence` and the `machine` ID. Its reply gives `provider` and
  `observation` with `id` and `machine`. Capture the observation ID for the next input.
- `machine-report` takes `evidence`, that `observation`, the provider Machine ID in
  `provider` and an ordered `facts` array. Each fact gives `name`, `value` and `observedAt`.
  The controller returns `accepted`. A rejection gives `reason` and a diagnostic with the
  deciding rule. Neither input emits records or external intents. The adapter supplies
  the provider identity only at the typed controller boundary (DL5).
- `submit-files`: loader-checked files and a supplied established management request. This
  increment supports only submissions instantiating protected core templates. It tests their
  rejection, including absence of atomic publication, and resolves core selections without a
  manifest package entry. General registration comes in a later order.
- `request`: supplied evidence, an established root request and a separate `object` ID naming
  the already-resolved object the lifecycle operation acts on. The request's `target` must
  match its Conduit's actual target. This increment supports only LIF-034's refusals; general
  access and lifecycle processing come later. These are semantic inputs, not wire schemas.
- `load`: files checked together by the strict loader, without core registration.
- `read`: raw bytes, with explicit `yaml` or `json` syntax, checked by the strict reader only.
- `validate-values`: a JSON file's values checked against the actual supplied schema using the
  loader's asserted formats. This is schema validation, not a claim of core configuration
  resolution or operation-input processing.

`evidence.ids` are unique UUIDs supplied in consumption order. The core retains every consumed
ID, including record IDs; allocation exhaustion or reuse is an embedding error. Revisions and
five-character suffixes are supplied by the boundary too. For this initial transition the
suffixes need no collision retry because the object store is empty. The transition is atomic:
a caller persists its state and records together before carrying out any external intent.

A step's optional `capture` maps symbol names to JSON Pointers into the result. Subsequent
inputs and expectations may use an entire string `$symbol`; unresolved or rebound symbols
fail. `@core#export` expands the address read from [names.yaml](../spec/names.yaml), in runner
inputs and assertions only. Neither is a Conduit reference syntax. Requests carry established
sender/caller UUIDs and their authorizing Conduit's UUID; no credential bytes enter the model.

The [root-system snapshot](fixtures/root-system-state.json) is supplied fixture state.
Its extra root-to-core Conduit is independent of first start; its final management and
access operation lists follow FST-002.

## Assertions

Maps are required-field projections: every specified member must exist and match. An empty
map asserts an empty map. Arrays have exact cardinality and order, except the arrays of a
`list.v1` result, which are compared without regard to order, since OPS-036 states none;
in particular an expected object array lists every object, including both declared
Conduits and their complete operation lists. Object order in this runner follows the
supplied first-start allocations; it is not an inspection ordering promise. Records follow
the one source's order. Projection never permits an omitted required field or an extra
array member. `records`, `reply`, `external_intents` and `required_promises`, plus `state`
or `stateUnchanged`, are mandatory for a core step. Every emitted decision must cite known
promise IDs; implementation choices are in a separate field. An empty intent list rejects
every dispatch. Every emitted record is validated against `record.v1`; the fixtures
additionally assert IDs, supplied times, causes and applicable causal fields.
`stateUnchanged` compares object definitions and lifecycle, allowing required records and
allocation bookkeeping to grow. `absent` asserts that JSON Pointers do not exist, for
example `/reply/outcome` on an undispatched request. An `absent` item can also use `{text,
under}` to assert that no string or key contains `text` under any listed scope. The scopes
are `/reply`, `/records`, `/external_intents`, `/state` and `/input_required`, the step's
relayed input requests. A missing scope fails the step. `input_required` projects the
step's input requests, each `{invocation, attempt, request, meta, expires}`, which the
shell relays to the Interface that asked (IFC-049); a step that gives none has no such
member. Every request step is checked for an error diagnostic naming its deciding promise
whenever it reports a reason (IFC-050), and exactly one refusal diagnostic in the form
`refusal.v1` when refused (ACC-056). An error tool result's first text block states its
reason or outcome and its final error diagnostic messages (IFC-025); the runner checks
that block before projections.

Loader diagnostics compare exact arrays of required-field projections. `diagnostic_facts`
checks message facts and schema keyword attribution by following the evaluation pointer from a pinned root Schema contract
to the named contract's failing keyword, without pinning the bundler's traversal path. The SARIF adapter preserves logical and physical locations and a known absolute
keyword location. Library prose is not a portable expectation. Raw-reader diagnostic locations
are absent where no document was established. Schema-invalid documents and manifests check
SUB-005, identified file/document, object pointer, named contract and keyword location.

The first-build record vocabulary is `access-decision`, `request-ended`, `invocation-dispatched`,
`invocation-ended`, `provider-call`, `object-change` and `pending-action-answered` (order 047c, an
answer to a pending action, apart from the request's records under PND-004). First start emits two `object-change`
records per object, for registration and the transition to ready. The Machine's second
record has `data.check` set to `first-start`. The Machine default's two records have cause `default`.
All the other pairs, including the last pair for `store`, have cause `first-start`. None invents
a caller or invocation. LIF-034 and protected-template requests emit an access decision
and an undispatched request end. This vocabulary and the additional event data are runner
conventions, as decision 7 allows; the required fields remain REC-001 and REC-002's.
A reason's records hold `ruleId`, and a refusal's `refusalTier`, without tier-2 details.
Lifecycle records retain the named object in `data.object` separately from `data.target`,
which is the actual Conduit target REC-002 requires.

## Running

From `conduitd/`:

```sh
cargo run --release -p conduit-conformance
cargo test --release
```

The executable accepts an optional repository-root path. It reports each case's pass and promise
IDs, and fails with the case, step and mismatched expectation. A case listed in
[the expected failures](#expected-failures) is reported apart, with its reason and error, and
never as a pass. Every discovered case runs; there is no layer filter that could silently skip
conventions. The workspace test runs the same suite. Broken fixtures and unsupported inputs fail
as harness errors, never invented Conduit reasons. An undecidable language case is stopped and
logged for the admin in
[the open increment's log](https://github.com/shrav-k/conduit/blob/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/docs/implementation/first-build/log-increment-4.md).

The runner uses `std::thread::available_parallelism()` workers unless
`CONDUIT_VECTOR_THREADS` supplies a positive integer. `1` runs cases one after another.
Reports and failures retain sorted case-path order at every worker count. Register and
schema checks cover the whole tree before any matching case runs.

The `differential` feature adds to the core an independent computation of each consumer's tool
list and of the notifications its changes send, which
[order 070](https://github.com/shrav-k/conduit/blob/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/docs/work-orders/070-build-state-copies.md) kept from before it made publication
lazy. Every transition is then checked against that computation, and a difference fails the case
with an error that names the consumer. From `conduitd/`, the vectors run on that build with:

```sh
CONDUIT_VECTOR_THREADS=4 cargo run --release -p conduit-conformance --features differential
```

That run is far slower than the normal build's, so the checks on a pull request leave it out:
[nightly.yml](../.github/workflows/nightly.yml) runs it once a day and on request.

From `conduitd/`, the pieces tool moves inline entries and schema elements left by new work:

```sh
cargo run --release -p conduit-conformance --example pieces
cargo run --release -p conduit-conformance --example pieces -- --merge ROOT
cargo run --release -p conduit-conformance --example pieces -- --compare ROOT
```

Without a flag, identical elements already held in pieces are dropped from the inline
lists; conflicting forms fail with a suggestion to use `--merge`. With nothing inline,
the tool changes nothing. `--merge ROOT` compares inline elements with a tree saved before
the split and plans every change before writing. `--compare ROOT` changes nothing, but
fails until V-03 adapts its comparison of the retired S1 coverage metadata. `--merge`
does not read that metadata.

## The coverage index and the case schema in pieces

A case's entry belongs in the `index.yaml` of the directory holding its own directory.
For example, `language/loader/bom/case.yaml` belongs in
`language/loader/index.yaml`, and `language/archives/registered-project-holder/case.yaml`
belongs in `language/archives/index.yaml`. Entries are sorted by `id` in byte order.
A new directory gets a new piece. Each piece contains only a nonempty `cases` list.
Keep each entry's `id`, `case` (relative to this directory), `promises` and optional
`safety_rows`; an absent tag list differs from an empty one. `index.yaml` is reserved
for coverage-index pieces under this directory. The manifest retains `status`,
`newPromisesOwed`, without `cases`.

An input kind adds a file `case-schema/inputs/<kind>.json`, named for its kind; a branch
listing several kinds is named for the first. An expectation adds its property schema as
`case-schema/expect/<name>.json`, named for the property. A new kind's rule is a new file
`case-schema/rules/<name>.json`, holding one rule. Every other file under `case-schema/`
is an error, never skipped; nothing whose name begins with a dot is read, nor anything
inside a folder so named. Do not extend an inline rule's list.
The one exception is the last inline rule's list of kinds exempt from `data.target`.
A kind's runner code belongs in a new module under `src/steps/` in the conformance crate,
with one line in its dispatch; expectation code belongs in that crate's `src/expect.rs`.

The runner replaces the input `oneOf` placeholder (`false`) with input pieces, and the
expectation `properties` placeholder (`"$pieces": false`) with expectation pieces, in
filename order. This reserved property distinguishes a split region from removal of every
inline expectation, and may remain beside new inline properties during a merge. It appends
rule files to the existing `allOf`, also in filename order. The remaining schema retains
`capture`, `initial`, required members and existing rules, and is valid JSON Schema
by itself. The ordered pieces tool writes JSON with the same pretty printer and key
order as the former inline files, plus a final newline.

For this split branch rebased over an order which merged first and changed the inline
files, the admin takes the new base's manifest and case schema whole. Keep the old
BASE copy until the first command below completes. From `conduitd/`:

```sh
cargo run --release -p conduit-conformance --example pieces -- --merge target/s0a/base
```

Then replace that saved tree with an archive of the new BASE, redo the baseline
measurements, and rerun every work-order check.

For a branch made before the split and rebased after it:

1. Before rebasing, find the commit the branch started from with `git merge-base HEAD main`.
   Copy that commit's `conformance/manifest.yaml` and `conformance/case.schema.json` into
   ignored build output under one directory, retaining those two relative paths.
2. At a conflict in either file, keep the branch's side of each conflicting hunk (stage 3
   in a rebase), and Git's merge elsewhere. Save the file's three index stages with
   `git show :1:FILE`, `git show :2:FILE` and `git show :3:FILE`, then run
   `git merge-file --theirs STAGE2 STAGE1 STAGE3` and copy the resulting STAGE2 file over
   FILE.
3. From `conduitd/`, run the pieces tool with `-- --merge ROOT`, where ROOT is the saved
   directory, then run the runner.

The three-way merge drops unchanged inline elements, adds new ones, and applies a
changed element only if its piece still holds the saved form or already holds the new
form. Changes on both sides fail. An entry removed inline is removed from its piece
only if its case is gone and the piece still holds the saved form; an empty piece is
deleted. Removing an input branch or expectation property inline fails: an order that
retires one deletes its piece. Never merge an entry, a piece or a schema branch by hand.

## Expected failures

The expected failures, the fragments under
[expected-failures/](expected-failures/README.md), let a new promise enter the
specification with a case that can fail before the first build passes it, as [Writing
promises, rule 8](../CONTRIBUTING.md#writing-promises) requires. A changed case that the
build does not pass yet is listed the same way. The change that makes the build pass a
listed case removes its entry from the fragment that holds it, and deletes the fragment if
that empties it.

Each order that lists a case writes the entry in a fragment of its own, named as its file
under `docs/work-orders/` with `.yaml` for `.md`; a change with no order names it for its
branch, with `-` for `/` (DEC-190). A name is a lowercase letter or digit, then lowercase
letters, digits, `.` and `-`, then `.yaml`, and is neither `index.yaml` nor `case.yaml`.
An order edits another order's fragment only to change or remove an entry whose case it
changes or makes pass, and it deletes a fragment it empties. The directory always exists
and holds [README.md](expected-failures/README.md), which is no fragment; nothing whose
name begins with a dot is read. Any other path in it fails the run, and so does the
retired `expected-failures.yaml`.

A fragment is JSON written with `serde_json`'s pretty printer and a final newline, as the
coverage-index pieces are written. Its root object has only `cases`, a list of at least
one entry. Each entry has exactly two members, in this order: `id`, the ID of a case in
the tree, and `reason`, what the build lacks and which order is to make the case pass.
Both are nonempty strings. A fragment's entries are sorted by `id` in byte order. The
runner reads the fragments in byte order of their names as one list, in which no ID is
listed twice.

Before any case runs, even with a requested ID prefix, the runner reads and checks every
fragment against every case ID. A missing directory, a path in it that is no fragment, the
retired file, an unreadable or empty fragment, the wrong root or list form, a malformed
entry, an ID listed twice, IDs out of byte order in a fragment or an ID naming no case
fails the run. Each diagnostic begins with the path it concerns,
`conformance/expected-failures/<name>: ` for a fragment, names the entry by its ID, or by
its position in its fragment (`entry 2`) where it has no ID, says what is wrong, and then
says what would fix it. An ID listed again names the fragment and entry that listed it
first. For an ID naming no case, remove the entry or restore the case.

The runner distinguishes four outcomes:

| Case result | Unlisted | Listed |
| --- | --- | --- |
| Pass | Reported as a pass. | Fails the run; remove its entry. |
| Failure | Fails the run with the case's error. | Reported as an expected failure, with its reason and unchanged error, never as a pass. |

A panic still fails the run, whether or not the case is listed. The list excuses only a
failure of the case's run: every listed case is still validated against the case schema and
checked against its coverage-index entry and the known promises before any case runs. A
fault in those checks still fails the run. A run containing only expected failures succeeds;
the runner reports no matching cases only when there is neither a pass nor an expected failure.

The executable prints its `PASS` lines first. Each expected failure then prints
`EXPECTED FAILURE <id> (<promises joined by ", ">): <reason>`, followed by the case's error
with every line indented by two spaces. `D19` lines follow, for passes only. The final line
is `<n> cases passed` when there are no expected failures, and
`<n> cases passed; <m> expected failures` otherwise. These successful runs exit 0; a failed
run exits 1. A failed run's summary is `<n> cases passed; <k> failed`, or
`<n> cases passed; <m> expected failures; <k> failed` when expected failures also occurred,
followed by the failure lines. A listed case that passes gives this failure line:

```text
<id> [<promises>]: passes, but conformance/expected-failures/<name> lists it as an expected failure (<reason>); remove its entry
```

A listed case keeps its coverage-index entry. Its tags say what the case tests, not that the
build passes it.

## Portable cases

[internal-cases.yaml](internal-cases.yaml) lists the kept internal case IDs from order 046a.
Those cases stay as they are (D36); no later order adds an ID to its `cases` list. Every
other case is portable: it starts with `{"recipe":"empty"}`, sends client or provider inputs
and asserts only what a client can observe. The runner validates the control file before
running any case and enforces these rules before running portable steps.

Allowed inputs are `first-start`, `machine-observe`, `machine-report`, `install-archive`,
`resolve-project`, `register-project`,
`registration-orders`, `submit-files`, `invoke`, `complete`, `setup-report`, `cancel`,
`restore-state`, `stop`, `list-tools`, `export-records`, `load` and `read`. Excluded inputs are
`access-fixture`, `request-fixture`, `lifecycle-fixture`, `request`, `expire-outputs`,
`schema-case`, `schema-admission`, `schema-evaluation` and `validate-values`. A future input
kind stays excluded until an order adds it to the allowed list.

A portable expectation holds no `object_facts`, `invocation_facts`, `object_count`,
`absent_objects`, `tombstone_count`, `tombstone_facts`, `tombstones`, `absent_tombstones`,
`objectIds`, `inventory_facts` or `stored_record_facts`. `state`, `stateUnchanged` and
`required_promises` are allowed only on the steps for which the schema requires them:
`first-start`, `submit-files`, `register-project`, `registration-orders`,
`install-archive` and `resolve-project`. These steps build the case's state and keep only
what the schema asks. An `absent` pointer begins `/reply`, `/records` or
`/external_intents`. The portable checker skips `{text, under}` items in its pointer
check. The runner evaluates those items and allows `/state` and `/input_required` as
scopes so a case can check that a value is absent from state or from what a step relays. A
`capture` pointer begins `/reply` or `/records`. Whenever an actual reply ends with a
reason, the expected reply states that reason at the same place and its diagnostic array's
first item states `ruleId`.

D36 permits exceptions for recovery, crash and restore states that requests cannot reach.
An item in `exceptions`, sorted by `case` in byte order without duplicates, has this form:

```json
{"case":"a-case-id","initial":true,"steps":[2],"state":"recovery","why":"Requests cannot reach this recovery state."}
```

`case` names an existing portable case, `initial` permits a nonempty initial recipe when
true, `steps` lists ascending unique step numbers from 1 that may use `lifecycle-fixture`
or `request-fixture`, `state` is `recovery`, `crash` or `restore`, and `why` is a nonempty
sentence explaining why requests cannot reach it. An exception lifts only those initial
and fixture rules; every other portable rule still holds. Order 046a adds no exception.

## Reviewing vector changes

From the repository root, `python3 tools/vector_delta.py [BEFORE [AFTER]]` compares
`origin/main` with `WORKTREE` by default; either side may be a Git revision or `WORKTREE`.
It reads authored cases and fixture bytes, without running a controller or generating expectations.
JSON is read first; YAML cases and declarations require an interpreter with PyYAML.
Cases (`case.yaml`, `case.yml`, `case.json`) are paired by stable `id`, so moves are reported
as renames; changed IDs are removals and additions. Steps are paired by array index.
Each change is a JSON output line, followed by one line per flip, declaration file lines in read
order, then a count summary. Case paths are JSON Pointers with zero-based step indices; the
displayed `step` starts at 1. Fixture paths are relative to the repository, including fixtures
outside this directory. All declared file aliases are checked as bytes, with hashes and byte counts
for changed contents. Formatting-only case changes are ignored; metadata, initial state, inputs and
captures are included. Unreadable files, duplicate IDs and unsupported case/fixture symlinks are
reported as errors.

Flips show before and after for `expect.accepted`, `expect.stateUnchanged` and
`expect.reply`'s `reason`, `outcome`, `accepted` and whole `tool` value, including additions or
removals of these assertions in existing cases. An absent `before` or `after` means a missing
value, distinct from JSON `null`. Added and removed cases get one case-level entry each.
Other expectation changes are reported by JSON path.

An order may supply `--declared FILE` more than once, each a YAML or JSON list of intended shapes:

```yaml
- name: intended refusal change
  kind: flip
  cases: ['s1-*']
  paths: ['/steps/*/expect/reply/reason']
  before: refused
  after: conflict
- name: registration gains owner
  kind: expectation
  cases: ['s1-register-*']
  paths: ['/steps/*/expect/reply/objects/*/owner']
  operation: add
  after: example-fleet
```

`name`, `kind` and `cases` are required. Kinds are `added`, `removed`, `renamed`, `flip`,
`expectation`, `input`, `fixture` and `metadata`. Case globs match IDs; optional `paths` globs
match report paths and default to `['*']`. Both use case-sensitive `fnmatch` syntax, where `*`
also matches `/`. Optional `before`/`after` constrain exact JSON values; `operation` constrains
`add`, `remove` or `replace`. Omitted constraints match any value; unknown keys are errors.
The first matching shape names the declaration on the change. Errors cannot be declared.
Exit status is 0 with no undeclared changes or errors, including declared flips; 1 with any
undeclared change or error. Invalid arguments, revisions or declarations exit 2.
`python3 tools/vector_delta.py --help` includes the declaration format.

`--declared-changed` reads each `docs/work-orders/*-declared.yaml` that AFTER adds or changes from
BEFORE, after any `--declared` file. On every pull request, CI's `docs` job runs
`python3 tools/vector_delta.py HEAD^1 HEAD --declared-changed`, since fixtures may lie outside this
directory. An order that changes a case or a case's fixture writes
`docs/work-orders/NNN-declared.yaml`, and its pull request commits it. A declaration already on
`main` is not read again, so a later change declares itself in a file that its own pull request
adds or changes.

## Authored schemas and E05

I2-02 adds `schema-case`, `schema-admission` and `schema-evaluation` runner inputs. Each names
one declared fixture file; unsupported metadata fields at the case/step/input level fail the
case schema. A schema fixture holds an `environment` of exact supplied scopes (`address`,
optional `version`, `manifest` address-to-scope pins, and ordinary `contracts` documents).
These are preinstalled snapshots, never successful installations. The runner adds the actual
core contracts read from `spec/`, and checks every document with the strict loader. The string
`@apiVersion` expands from the names file, as `@core#name` does for qualified references.

A publication fixture additionally supplies an established `state`, consumer, Conduit, target,
operation and authored scope. The runner injects the supplied schema environment into the
target and calls the core's `tool-definition` input. `samples.inputSchema` and
`samples.outputSchema` each list `{value, valid}` samples. Every sample is checked independently
in its original resource context and against the standalone publication. Unequal verdicts or
one that differs from `valid` fail immediately. Every published reference must resolve locally;
no package resolver is available on that path. Optional `copy_count` asserts the exact number
of contract copies at each root, without counting preserved local definitions. Control
fixtures give separate `narrowings` and `template_scope` for the authored-side intersection;
the core reads narrowing from the target's stored controls. Omitted controls report invalid
for the would-be tool through that open Conduit, and closed Conduits report refused.

Admission fixtures hold `scope` and `documents`; they run strict document validation then the
core's schema admission checks, including IFC-033's reserved root key. Evaluation fixtures
hold `scope`, `schema` and samples with `value` and `mode`: `supplied`, `operation-inputs` or
`output`. Their filled values and validation verdicts are asserted explicitly. Neither input
registers an object or installs an archive. The conformance suite claims these schema checks,
not the later transitions that call them.

For schema inputs, `stateUnchanged` is checked at every core call against that call's actual
snapshot (including publication's injected schema environment), before replies are combined.
The regression tests inject a returned object mutation into each schema input kind and require
failure. Conflicting unconditional defaults are rejected at admission under SCH-009; equal
defaults are accepted. The added vectors cover original control-reference targets, references
to explicit properties also matched by patterns, and defaults in existing map members reached
through patterns or additional properties.

## Package and project contexts

I2-03's first part adds `resolve-project`, naming a fixture file. It runs the strict loader
then the core's context resolution, without registration, instantiation, installation, setup
or execution. Each fixture has `snapshots` and `project`; a project recipe maps original file
names to aliases in the case's `files`, and can supply an absolute `file:` directory URL.
Each snapshot states `source: preinstalled-snapshot`, address, version, digest and a project
recipe. An optional `archive` alias supplies retained digest evidence: the runner hashes those
bytes but neither unpacks nor installs them. This is not evidence for PKG-022 or PKG-026.
Optional `artifacts` entries name a recorded `sha256`, snapshot address and implementation
item; the runner compares that recorded value with the item's Package `fileSha256`. No
third-party artifact bytes are retained or fetched.

The core owns its catalog's snapshots and exposes no mutation interface. It checks the pins
of every manifest, preserving each package's own dependency context, export visibility,
local selections, qualified template selections and Schema references. Duplicate names,
missing exports, mismatched releases and digests, and attempts to claim or list the core
address are rejected. Satisfied unused pins produce NAM-008 notes. The built-in documents and
manifest come separately from `spec/`, including its Schema contracts. Snapshot validation
checks the supplied installed facts; it does not represent an installation transition.

A successful reply contains the derived schema `environment`, resolved `references`, and
`contexts` retaining package identities and implementation items. The core context has no
digest. Relative programs are expanded in those items and listed under `relative_programs`,
retaining INST-001's provenance. The project `digest` hashes only contract documents and the
original manifest under SUB-008, before expansion. Reordered contracts, added templates and
changed source directories leave that digest unchanged; changed contracts or manifest values
do change it. A rejection exposes no partial environment, contexts or digest. Every case
asserts no intents, no records and unchanged objects.

The [S1 fixtures](fixtures/s1/README.md) retain the three packages and project. The other
package cases use small ordinary documents and deterministic archive evidence. These cases
also cover implementation bindings (MAN-010, MAN-017), plain tool mappings and type-family
checks. They do not claim full registration or object argument/configuration validation;
local submitted `from` and object references remain the later registration order's work.

## Registration vectors

The `translate` step reads named files as one project, like `load`. A successful case
names an independently authored `framed` file for exact document-set comparison under SCH-007
and lists `translations` by kind and name, with the SCT rule for each generated document.
`register-project` can name an `equivalent` framed project fixture. The runner registers both
from the same state with the same request and evidence, comparing replies, state and records.
It compares diagnostic rule IDs and levels under SCT-015.

I2-04 adds `register-project`: the same ordinary-file fixture as `resolve-project`, plus a
request and allocation evidence. It runs the loader, then atomically registers and resolves
on the core. Evidence lists object IDs followed by record IDs, one revision per object and
five-character suffix candidates. `reverse: true` reverses the loaded document sequence.
`registration-orders` runs the same input from the same state three times: ordinary order,
reversed documents, and reversed files with rotated documents. It requires exact equality of
the complete transitions, including decisions, allocations, diagnostics and records, then
reports `orders_compared: 3`. It commits one resulting transition to the case's state.

Some cases use `register-project`, `registration-orders` or `submit-files` to create
Interfaces, Pools or Resources as root for later steps. Until V-18p, these state-building
registration steps stand for root's approved creation commit (PRP-005), as `first-start`
stands for the signed founding ceremony.

## Archive installation inputs

I2-03's second part adds `install-archive`, naming an ordinary runner recipe. It supplies the
archive's `name`, requested `address`, `version`, expected `digest`, optional absolute directory
URL, and `completion`. A complete fetching result is `{status: complete, file: <archive alias>}`;
the runner reads that alias and supplies the exact compressed bytes to the core. An unavailable
result is `{status: unavailable}`. The boundary supplies the built-in schemas; the core
constructs the strict loader in memory. No package source or provider is invoked.

The core verifies PKG-004/026 before decompressing. It unpacks the profile's USTAR dialect
in memory, checks all member paths and link targets, selects root documents under MAN-011,
and uses the loader's pure project reader. Root manifest placement, requested address/version,
object prohibition, exports, dependencies and all existing package-resolution checks must
pass before the package is published. Failures report PKG-023's invalid reason and preserve
the installed catalog. An unavailable completion reports PKG-024; an existing address/version
is decided without inspecting archive bytes under PKG-025/027.

An installed entry has `source: installed-archive`, its exact identity, loaded documents and a
virtual directory retaining every file's bytes and mode. It survives state serialization and
is included in later resolution and registration. Snapshot recipes accept only
`preinstalled-snapshot`; they cannot claim installation. The legacy `snapshot-N` scope names
remain catalog positions for compatibility, while each context's `source` distinguishes its
provenance. `stateUnchanged` checks installed entries as well as objects.

The [S1 archive case](language/archives/s1/case.yaml) first resolves from snapshots, installs
filesystem, history and Agent archives in order, then resolves with no supplied snapshots.
It compares the environment, resolved references, original project digest, expanded manifest
and every context field with the snapshot result, apart from the explicit source marker.
The [generated variations](fixtures/install-archives/README.md) prove rejection and skipping
rules with retained bytes and computed hashes. The installation input exercises archive
admission and catalog publication; the general `install.v1` access/dispatch/record workflow
remains a later convention input, as does the shell's persistence of the virtual directory.

## Fixture and invocation inputs

`access-fixture` names a document with an `observations` array and selects its zero-based
`index`: `patches` supply
already established lifecycle facts on that registered state, `invocations` optionally supply
trusted in-progress serving state, and `call` is the core's `access` or `list-tools` input.
These observations do not claim setup, opening, closing, an invocation or dispatch. A patch
identifies an object by `id` or `name` and sets supplied members with `set`, or appends a
supplied object with `append`. An optional `after` supplies a second observation; `changes`
then compares the two private tool lists and names the consumers whose subscribed streams the
shell must notify. The runner checks that each call preserves its actual supplied objects,
invocations, installed packages and start state, produces no intent or invocation record, and
that refused/unavailable replies contain only a reason and an optional restriction and the deciding diagnostic. Only its
records and consumed record IDs continue into the outer sequence.

`request-fixture` names a control document holding a `requests` array and selects its
zero-based `index`. Each observation holds a `call` (`invoke`) and supplied ready/open
`patches`. Optional `contract_updates` select a target, contract `kind` (Operation by default) and name and replace spec
members in its held schema environment; `aware` and `target` select the corresponding
nonplain implementation variation. They describe independent established contexts, not
language operations. The runner checks that the core transition changes no objects or
packages after those observations.

`invoke` takes current access inputs, an optional idempotency `key`, and optional `archive`
evidence for `install.v1`. Supply `evidence.stateBytes` on a fresh `store-size.v1` call or
inspection of `Resource/store`. It counts the last committed document and compact output
retention times immediately before the deciding transition (FST-008). A permitted repeat
with a retained result keeps its original observation. An archive requires `address`, `version`,
`digest`, `name` and `completion`. The `name` labels the archive in diagnostics. The `completion` requires
`status: "complete"` and `bytes`, an array of integers from 0 to 255. The evidence must match
the request's address, version and digest. A mismatch is an embedding error with no reply.
It returns a pending invocation and dispatch intent, or an IFC-025 result (a baseline protocol error for an
unpresented tool). `complete` supplies an invocation ID, attempt number and `result`,
`protocol-error` (including optional `data`) or `missing` completion. A safe -32020 repair yields a
`refresh-tools-and-call` intent within the same attempt, at most once. `cancel` is a trusted
boundary notification and can carry an implementation result as `confirmation`; without
valid no-effect confirmation its outcome is unknown. No intent executes a call.

`restore-state` serializes and restores all state, then calls the core’s `recover` transition.
Interrupted attempts end unknown under IMP-007, with no dispatch intent. Recovery of an
interrupted attempt requires supplied `evidence` for its records; settled state needs none. Its optional `records_purged`
observes an empty record store left by an
external purge; it is not a `purge.v1` implementation. `expire-outputs` explicitly exercises
DL10, removing retained outputs and plain content, while preserving the invocation.
`setup-report` carries the setup invocation ID and a report: `inspect-run` with `state`,
`run` with `outcome` and an optional provider `url`, or `connected` with the selected `part`
and its `outcome`. It supplies evidence rather than performing a runner or network action.
A `lifecycle-fixture` selects an indexed request from a declared file, just as a
`request-fixture` does, while allowing lifecycle changes to persist. Its optional patches,
implementation updates and supplied serving invocations describe small explicit variants.
An observation may remove an object to represent an unregistered template. `@core#` also
expands in fixture map keys.

Assertions `object_count` and `absent_objects` check exact cardinality and removal;
`object_facts` and `invocation_facts` select objects by ID (or object name) and compare
required fields. `record_facts` requires matching records in the stated causal order.
`stored_record_facts` applies that assertion to all records in the resulting state, including
earlier transitions, so a removal case can prove that earlier records remain.
A lifecycle fixture may name `archive_file`, an alias in its case's `files`; the runner supplies
those compressed bytes as the call's archive completion, so public-install cases share the retained
archive instead of embedding a second copy.
`export-records` takes optional `unreadable` record IDs as read-availability evidence. The
profile defines its gap fields and event actions. Every transition validates all retained and
new records, checks applicable correlation and provider fields, and compares inspection's
records and unknown invocation IDs as exact ordered lists. `D19` output measures record,
record-gap and invocation-index bytes separately and reports the growth per step and each
invocation's key status and outcome. Projection of other implementation-defined fields never
makes a required portable field optional.

For a development subset, `cargo run --release -p conduit-conformance -- .. archives-`
runs IDs with that prefix. The schema, index and register checks read every indexed case in either mode.

## Planned work

These are coverage and representation proposals under A39, not new language promises.

### Lean vectors

The runner format can share prerequisites and keep assertions explicit. A later order can:

1. Add versioned runner-only shared scenario fixtures for common first start, registration,
   setup traces and allocation evidence. Make prerequisites explicit, acyclic and immutable;
   include no fixture syntax in Conduit documents. Avoid bootstrapping a test of setup from
   a silently ready snapshot.
2. Reuse ordinary package/project files and small declared variants, and deduplicate repeated
   fixture documents by content. Preserve original manifest bytes/values and package digests;
   never hide a changed submission behind a fixture merge.
3. Replace large repeated expected states with exact identity/cardinality sets plus required
   field projections and explicit absences. For records, keep exact event counts/order and
   correlation, optional data only where its rule is under test (decision 7, REC-001/002).
   Extend the existing record_facts matcher with exact cardinality/set checks before dropping
   legacy exact record arrays; a subsequence alone must not permit extra effects.
4. Offer named deterministic allocation blocks/captures at the runner boundary, expanded to
   explicit Evidence before step. Keep uniqueness/exhaustion checks and report expanded input
   on failure. Never let shorter fixtures supply time or entropy from ambient sources.
5. Migrate by family, run both representations and compare transitions/verdicts, and retain
   omission/extra-object, missing-record and wrong-correlation regression checks. Measure
   bytes before/after and preserve case IDs, coverage-index attributions and readable failure paths.
   Invocation-context compaction is a separate DL2 storage task, not a fixture rewrite.
