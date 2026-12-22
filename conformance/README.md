# Conformance cases

The [specification](../spec/README.md) alone binds. This directory contains executable
cases and the [runner's case schema](case.schema.json). The runner accepts YAML and JSON
through Conduit's strict reader. It never fetches a project or executes an external intent.

A case exercises a slice of every promise it cites. Its `layers` describe the material
under test (`language`, `convention`, `interface`). Language, Controller and Implementation
are conformance levels with separate obligations. A claim requires passing the published
black-box suite for that level with declared choices. An internal check or a local
expected failure earns no credit. The [profile](profiles/first-build.yaml) records this
build's choices.

For `machine-observe`, only `purpose: confirmation` asks for guest admission.
An optional `deadline` caps its lifetime. Capture the observation ID and return it
with `machine-report`. A confirmation report gives the single open admission ID
in `pendingAction` when one exists. A verified change from the admitted runtime
requires one `object-change` record for each live Instance on that Machine, in
Instance ID order. Supply fresh IDs for those records after any new sharing
notice. Assert `lost` with `runtime-changed` and no end cause. Other observation
steps have empty records. Neither observation step dispatches work.

## Running

Run these commands from `conduitd/`. They show standing, run a prefix, run the whole
suite and select a single generated test, respectively.

```sh
cargo run --release --locked -p conduit-conformance -- --standing
cargo run --release --locked -p conduit-conformance -- .. machines-
cargo run --release --locked -p conduit-conformance
cargo nextest run --release --locked -p conduit-conformance --test vectors -E 'test(=case_machines_observation_replay)'
```

The CLI accepts `[ROOT [PREFIX]]` or `--standing [ROOT]`. ROOT is the repository root.
Before selecting a prefix it checks all case and scene controls, indexes, definitions,
the [register](owed/README.md) and [expected failures](#expected-failures). Standing
uses the same checks without reading fixture bytes or executing steps. It reports
citations and owing orders per promise, then family, order and kind totals and the
policy in [manifest.yaml](manifest.yaml). An `ahead-of-build` promise counts in both
the cited and owed columns.

Set `CONDUIT_VECTOR_THREADS` to a positive integer to bound CLI workers. The default
uses available parallelism. Reports within each outcome are sorted by case ID.
Each generated test runs exactly one ID on the calling thread. Add `case_` and
replace hyphens with underscores to get its test name. The gate separately runs
`inventory_matches_discovery` to compare generated IDs and paths with independent
discovery and validate the whole tree, including cases that are expected to fail.
Run it after adding, moving or removing a case.

## Portable cases

Put a case in its own directory in a family, in `case.yaml`. Give it a unique
lowercase hyphenated ID, a title, layers, promises, a file map and ordered steps.
Add the matching ID, case path and ordered promise list to the family's
[index](#the-coverage-index-and-the-case-schema-in-pieces). Use an empty map for
`files` when no files are needed. Omit `profile` and `initial`. Every run starts
empty. To share setup, add `from: first-start` or the name of another scene.

### Worked case

[Machine observation replay](conventions/machines/observation-replay/case.yaml)
checks that an observation can be used once and that a successful report does
not by itself authorize setup. Its [first-start scene](scenes/first-start.yaml)
checks the founding records, capturing root, the management route, its target
and the local Machine from their public record fields.

The case registers its project through that route. The placement of `ledger`
on `lab-guest` requires its own access decision (CON-036). The case checks
that decision before registration ends and matches its target to the guest
returned by inspection.
It captures `guest` from `/reply/structuredContent/id`. These consecutive steps
then obtain a ticket, report a fact and try the same ticket again.

```yaml
  - input: {kind: machine-observe, machine: $guest}
    expect:
      reply: {observation: {machine: $guest}, provider: $local}
      records: []
      external_intents: []
    capture: {ticket: /reply/observation/id}
  - input:
      kind: machine-report
      observation: {machine: $guest, id: $ticket}
      provider: $local
      facts:
        - {name: reachable, value: true, observedAt: "2026-12-01T12:00:05Z"}
    expect:
      reply: {accepted: true}
      records: []
      external_intents: []
  - input:
      kind: machine-report
      observation: {machine: $guest, id: $ticket}
      provider: $local
      facts:
        - {name: reachable, value: true, observedAt: "2026-12-01T12:00:05Z"}
    expect:
      reply: {accepted: false, reason: invalid, diagnostics: [{ruleId: MCH-021}]}
      records: []
      external_intents: []
```

The last step of the case asks to set up the Resource. It checks `unavailable`
at the reply's reason path and MCH-009 in its first diagnostic, and expects an
access decision followed by an undispatched request end. The empty intent list
would catch a dispatch. To see a failure, change the replay's deciding rule in a
scratch copy and run the ID. The error identifies the case file, body step and
diagnostic pointer. A failed prerequisite identifies its own scene and step and
stops the body.

### Inputs and files

A scene in `scenes/<name>.yaml` has `files`, `steps` and optionally `from`. It
has no coverage entry. Each case replays its chain in order with fresh state,
symbols and allocations. Missing scenes, cycles, duplicate aliases and repeated
capture names fail. Resolve each alias relative to the file that declares it,
inside the repository. Use original submission names, including `conduit.yaml`
for a YAML manifest. Project recipes map submitted names to aliases. Documents
and archives retain their bytes and digests. Substitution applies only in runner
inputs and assertions.

Each step contains `input`, `expect` and optionally `capture`. Capture a JSON
Pointer under `/reply` or `/records`. Use a whole string such as `$ticket` in a
later input or assertion. Missing pointers and forward references fail.
`@core#register.v1` and `@apiVersion` use [the specification names](../spec/names.yaml).

| Input | What the case supplies |
| --- | --- |
| `read`, `load`, `translate` | One file and syntax for raw reading, or submitted files for loading or translation. |
| `first-start` | Local Machine facts and a trust domain. |
| `machine-observe`, `machine-report` | Machine ID, then observation, provider Machine and ordered facts with observation times. |
| `machine-evidence` | Captured action ID and an optional independent host reading for the local challenge. |
| `resolve-project`, `register-project`, `registration-orders` | A project recipe and, for registration, the established authorizing request. |
| `submit-files`, `install-archive` | Submitted aliases and request, or an archive recipe with completion evidence. |
| `confirmation-plan` | A private exchange, a controller operation with subject facts, or a package declaration and its parts. The controller resolves the effect. Compares the public confirmation requirements without dispatch. |
| `founded-client` | The name of a registered Interface and the name of the joining client. |
| `list-tools`, `invoke` | Identity, and for invocation the tool and arguments, with any explicit key or archive. |
| `complete`, `respond`, `cancel`, `setup-report` | The relevant invocation and actual completion, response, cancellation or provider report. |
| `instance-home` | The machine role reports a native home during start. Supply the Instance, object, Machine, epoch, provider and placement from the starting record. |
| `stop`, `restore-state`, `export-records` | Stop facts, recovery of state reached in the case, or record availability evidence. |

See the [input schemas](case-schema/inputs/) for exact members. Omitted evidence
is filled before dispatch. The default time is `2026-12-01T12:00:05Z`. Each
step, including setup, reserves a separate range for deterministic UUIDs,
revisions and five-character suffixes. Equivalent registrations and order
comparisons share the same evidence. Explicit values, including empty lists,
are preserved. A reused or exhausted allocation fails. Supply authority,
provider facts, signatures, archive bytes and `stateBytes` wherever required.
No clock, hostname or randomness comes from the host.

### Reviewing a guest

A case using `machine-evidence` starts with the same signed first start as
`founded-client`. Use a confirmation observation to raise an action. Supply
`localReading` on `machine-evidence` to answer the host challenge before the
private read. Omit it to read evidence alone. Supply a fresh `localReading`
on the admitting `invoke` for the independent comparison at dispatch. Both
readings name the host, guest, runtime identity and channel. Neither belongs
in the operation arguments. Check the private reply separately from the
public records, as in [confirmed guest](conventions/machines/confirmed-guest/case.yaml).

### Admitting a client

Use `founded-client` after `first-start` and registration. The
[dispatch case](conventions/assignments/dispatch/case.yaml) captures the two IDs
from the admission receipt. For a later `invoke`, give the Interface ID as
`identity.id` and supply the client's ID and name in `identity.client`.

```yaml
- input: {kind: founded-client, interface: dispatch, name: fixture}
  capture: {dispatcher: /reply/client/interface/id, client: /reply/client/id}
  expect:
    reply: {client: {name: fixture, interface: {kind: Interface, name: dispatch}}}
    records:
      - {type: client-join, data: {action: redeemed}}
      - {type: client-join, data: {action: verified}}
      - {type: evidence-read}
      - {type: confirmation, data: {phase: requested}}
      - {type: confirmation, data: {phase: answered}}
      - {type: access-decision}
      - {type: invocation-dispatched}
      - {type: object-change}
      - {type: invocation-ended}
      - {type: request-ended}
    external_intents: []
```

Including this step selects signed first start for the case, including its
scenes. Expect a console record at first start and confirmation records at
Interface creation and signed grant openings. In this runner the accepted
registration and root's approval of its digest, resolved Interfaces and
invitation commitments publish together. This models the creation step of
PRP-005 and PRP-006 while durable proposals remain separate work. Redeem
the invitation within five minutes of case time. For an existing Interface
without that delivery, an active client of that Interface needs an open
management grant for `invite-client.v1`. Root signs issuance separately.

The joining device derives its synthetic key after reservation. Root compares
the private fingerprint and signs the exact admission. The runner keeps the
signers and invitation deliveries in memory for this case alone. Only the
client receipt and public records can supply captures. An invocation by
root with no client named uses the founding client. Each client invocation
uses a fresh request proof. The closed step accepts optional `evidence.time`
and `evidence.ids` in both profiles. The other protocol exchanges draw from
separate per-step ranges so they never shift a case's object IDs.

## Assertions

For controller calls, assert `reply`, `records` and `external_intents` even
when the arrays are empty. Use list, inspect or export to observe state.
Maps require every stated member. An empty map requires an empty result.
Arrays have exact length, multiplicity and order. OPS-036 allows unordered
list results, so their items are matched one to one. Assert caller, target,
invocation and ordered causes where the case depends on them. Record
projections still require each event in order and its type. The runner
validates `record.v1`, gaps and correlations under REC-001 and REC-002.
When counts differ, the runner identifies unexpected items in the result
and missing items in the expectation. Positions start at one. Array indices
in JSON Pointers start at zero. Record diagnostics name the event type and
applicable rule without printing record values.

A refusal must assert the reason at its actual path and the first diagnostic's
`ruleId`. The runner checks diagnostic shape, refusal tiers, the first text
block and decision citations (ACC-056, IFC-025, IFC-050). Loader assertions
can check physical and logical locations. `diagnostic_facts` follows a keyword
location from the pinned root Schema contract to the asserted keyword.

Use [`record_ids`](case-schema/expect/record_ids.json) for IDs that first
appear together in one step. Each group lists literal JSON Pointers to one
nonempty ID in the public reply or records. Different groups require distinct
IDs. For example, [Agent results](conventions/explain/agent-results/case.yaml)
matches each placement to its registered object and each child opening to
its serving invocation. Use a capture for an ID needed in a later step.
Across scenes and case steps, each `object-change` record with action
`registered` must name a fresh target ID. Later lifecycle changes and
other references can use that ID again.

Use `absent` with JSON Pointers for fields that must be missing. For example,
`{text: marker, under: [/reply, /records]}` scans strings and keys in both
scopes. Other scopes include `/external_intents` and relayed `/input_required`.
A missing scan scope fails. Never capture private state.

### Compatibility and private regressions

The remaining first-build cases supply both `profile: first-build` and
`initial: {recipe: empty}`. They cannot use `from`. The runner still reads
DL8.source and DL10.nesting from the profile. No case can provide a controller
state snapshot. Every case passes the same input and capture checks before
prefix selection, including cases listed as expected failures.

[The registered holder](language/archives/registered-project-holder/case.yaml)
starts with the shared scene, registers a project, inspects its template and
object and checks the catalog across a refused installation. Removing the
last holder allows installation. Resolving the original project then fails
under MAN-016. The object-only cases unregister the template before checking
the surviving object's packages and retire the object without dispatched setup.

The crate keeps separate test data indexed by case ID. The
[private projections](../conduitd/crates/conformance/tests/fixtures/retained.json)
use one-based positions including setup. They check stored facts, decision
citations, unchanged state and private absence scans. The
[synthetic holders](../conduitd/crates/conformance/tests/fixtures/holders.json)
cover object shapes that real registration cannot produce. The
[authored fixtures](../conduitd/crates/conformance/tests/fixtures/authored.json)
keep injected environments and their original verdicts for mutation tests.
These tests do not count toward a conformance claim.

## The coverage index and the case schema in pieces

The parent of a case directory holds its `index.yaml`. For example,
[the Machine index](conventions/machines/index.yaml) lists
`conventions/machines/observation-replay/case.yaml`. Use a JSON object
containing only a nonempty `cases` list sorted by `id` in byte order.
Each entry has `id`, `case` relative to `conformance/`, `promises` and
optionally `safety_rows`. Preserve the difference between an omitted list
and an empty list. The manifest keeps `status` and `newPromisesOwed`.

Add an input branch in `case-schema/inputs/<kind>.json` named after its
first kind, a property in `case-schema/expect/<name>.json`, or a rule
in `case-schema/rules/<name>.json`. The runner replaces the input
`oneOf` placeholder and the expectation `$pieces` placeholder and appends
rules to `allOf`, in filename order. Other visible schema files fail
validation. The placeholders keep a split tree distinct from an accidental
removal of all branches.

From `conduitd/`, use the pieces tool to move inline changes into their pieces
or compare them with a saved unsplit tree.

```sh
cargo run --release --locked -p conduit-conformance --example pieces
cargo run --release --locked -p conduit-conformance --example pieces -- --compare ROOT
cargo run --release --locked -p conduit-conformance --example pieces -- --merge ROOT
```

ROOT contains the unsplit `conformance/manifest.yaml` and
`conformance/case.schema.json`. Comparison checks metadata, entries,
tags and the assembled schema without writing. With no flag, the tool drops
identical inline copies and stops on conflicting forms. A clean split needs no
changes. For a three-way merge, save the original unsplit files before rebasing.
Keep incoming inline edits and the existing pieces. Use the saved tree as ROOT.
The tool applies changed inline elements only where the piece still has the
original or the same change. It plans all changes before writing and stops
on conflict. Remove an entry only with its case. Retire a schema branch by
deleting its piece. Run inventory and the affected cases after merging.

## Expected failures

List a known product gap in a regular file under
[expected-failures/](expected-failures/README.md). Use the order name in
lowercase with `.yaml`, or the branch name with slashes replaced by hyphens
when there is no order. Put only `cases` at the root. Use a nonempty array
of objects with exactly `id` and `reason`. Sort by ID in byte order, write
`serde_json` pretty JSON and end with a newline. Give the first failing step,
the product gap and the order responsible for removing the entry. Delete
empty fragments. Unknown or repeated IDs and malformed fragments fail
validation before selection.

| Product result | Unlisted | Listed |
| --- | --- | --- |
| Pass | Report a pass. | Fail the run and remove the stale entry. |
| Failure | Fail the run with the error. | Report the reason and the original error separately. |

A panic, malformed case, missing fixture or failed scene fails the run even
when the ID is listed. A listed failure still cites its promises. A run of
expected failures alone succeeds. An empty selection fails. The CLI prints
`PASS` lines, then `EXPECTED FAILURE` lines and their indented errors, then
`D19` samples for passes. Each sample measures record, gap and invocation
storage and growth. Each invocation has a one-based ordinal within the case.
The byte counts measure the original serialized state. Diagnostics name the
deciding rule, source step and field without printing evidence values.
Success exits 0 and failure exits 1.

## Authored schemas and E05

Use [`schema_samples`](case-schema/expect/schema_samples.json) under `expect`.
Each group selects one source in the current result. The runner checks the
group against the input kind before selection.

| Input | Source and assertions |
| --- | --- |
| `read` | Check each returned document against `format` and compare the ordered `valid` array. |
| `resolve-project` | Select a Schema by `contract` from the returned project scope. |
| `install-archive` | Select a `type` in the installed package and check its configuration schema. |
| `list-tools` | Name the returned `tool`, qualified `operation` and the operation's `scope` in the last successful resolution. Omit the scope for a built-in operation. |

For a Schema or Type, give each sample's `value`, `mode`, `valid` and optional
`filled` result. Modes are `supplied`, `operation-inputs` and `output`. Outputs
are checked as supplied. [Nested defaults](interface/schemas/schema-defaults/case.yaml)
compares the filled value with the resolved schema sample.

Sample checks describe the returned artifact. To check the implementation's
behavior, the [schema probes](scenes/schema-probes.yaml) register a Resource,
open its Conduit and report setup. Cases then submit the values as tool
arguments. A successful call exposes filled arguments in the dispatch intent.
An invalid call must return OPS-033 without dispatch. The nested and
applicator cases also submit incomplete and complete outputs to check that
the implementation leaves outputs unfilled. [Format letter case](language/loader/format-case/case.yaml)
submits each string from the reader fixtures. [Installed Agent defaults](language/packages/agents-v2-defaults/case.yaml)
checks the configuration returned by inspection for both installed Types.

The runner validates literal tool operation selectors against
`qualified-reference.v1` and `contract-name.v1` before selection. It expands
`@core#` and accepts a whole capture from an earlier step.

For a tool, give separate `inputSchema` and `outputSchema` arrays of
`{value, valid}` samples. Always give at least one input sample. Give at least
one output sample when the Operation declares outputs. Otherwise use an empty
output array to assert that the tool omits `outputSchema` (IFC-033).
The runner checks each sample in the authored
operation's original scope with its own pins and independently against the
standalone schema in the tool list. All three verdicts must agree. A
`narrowings` map adds the template's input restrictions in project scope.
An optional `copy_count` checks the exact contract copy count at each published root.
[Control intersection](interface/schemas/e05-control/case.yaml) exercises
resolution, registration, opening and publication. Assert the complete list
of tool names when testing omission or closure.

## Package and project contexts

`resolve-project` names a fixture file. It runs the strict loader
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
asserts no intents and no records. The crate separately checks unchanged state.

The [S1 fixtures](fixtures/s1/README.md) retain the three packages and project. The other
package cases use small ordinary documents and deterministic archive evidence. These cases
also cover implementation bindings (MAN-010, MAN-017), plain tool mappings and type-family
checks.

## Registration vectors

The `translate` step reads named files as one project, like `load`. A successful case
names an independently authored `framed` file for exact document-set comparison under SCH-007
and lists `translations` by kind and name, with the SCT rule for each generated document.
`register-project` can name an `equivalent` framed project fixture. The runner registers both
from the same state with the same request and evidence, comparing replies, state and records.
It compares diagnostic rule IDs and levels under SCT-015.

Use `register-project` with the same ordinary-file fixture as `resolve-project`, plus a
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
stands for the signed founding ceremony. From V-18p, use proposal and approval
for creation outside signed founding and check refusal of direct registration
by root (PRP-001, PRP-005). This also applies to scenes and schema projects.

## Archive installation inputs

`install-archive` names a runner recipe. It supplies the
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
provenance. The private unchanged-state checks include installed entries.

The [S1 archive case](language/archives/s1/case.yaml) first resolves from snapshots, installs
filesystem, history and Agent archives in order, then resolves with no supplied snapshots.
It compares the environment, resolved references, original project digest, expanded manifest
and every context field with the snapshot result, apart from the explicit source marker.
The [generated variations](fixtures/install-archives/README.md) prove rejection and skipping
rules with retained bytes and computed hashes.

## Invocation and recovery

An `invoke` request supplies the current identity, tool and arguments.
A fresh `store-size.v1` or inspection of `Resource/store` needs
`evidence.stateBytes` (FST-008). A retained repeat keeps its original
observation. For `install.v1`, supply an archive with its identity, name,
digest and completed bytes. The evidence must match the request. A pending
invocation can produce a dispatch intent. `complete` supplies its ID,
attempt and completion. `respond` carries the relayed response. A cancel
without valid no-effect confirmation has an unknown outcome.

`setup-report` supplies a report for a setup invocation. `restore-state`
serializes only state reached in the case and runs recovery. An interrupted
attempt needs allocation evidence for records, ends under IMP-007 and must
produce no redispatch. `records_purged` observes a prior purge as a gap.
It does not perform the purge. `export-records` accepts unreadable record
IDs as availability evidence.

## Planned work

The [register](owed/README.md) tracks remaining cases and the orders that
owe them. Keep the profile while the record source and depth limit use it.
When converting a first-build case, compare its public trace and standing
before removing any private assertions.
