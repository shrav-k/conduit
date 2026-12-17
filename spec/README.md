# Conduit specification

## What this is

Conduit is a configuration language for the relationships between independent agents and the
things they share. This directory is its specification: the documents that bind every build.

Documents declare Interfaces, Agents, Resources, Pools, Fleets, Conduits and Machines.
Hooks, the eighth family, come only from checked declarations.
An Interface acts on decisions made outside Conduit. An Agent decides its own actions.
A Resource is a shared thing that objects use, owned by exactly one
Pool. A Fleet owns the Agents and Hooks for one body of work.
A Conduit relates one consumer to one target over one protocol, except for a Conduit
listing `get-secret.v1`, which names none. Every permission is an open Conduit.
Only a Hook has no template
([definitions.md](definitions.md#objects-and-documents)).

Conduit innovates only on connection and access
([ruling 40](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-40/README.md)). What is its own is its documents;
connection, which is the Conduits; access, which is who may reach what, under which limits,
and how access is delegated; accountability, which is what must be recorded of who did what;
and the shape of its contracts. Everything else is a provider behind a contract that any
existing tool can implement and that the user picks, by registering a Resource of the
provider's type: the runtime that runs an object's implementation, the machines and where an
object is placed on them, the fetching of packages, and the stores of secrets
([promises/providers.yaml](promises/providers.yaml),
[promises/secrets.yaml](promises/secrets.yaml)). The controller's own runner, its own machine
provider and its own fetching of `https:` and `file:` URLs serve where the user picks none
(MCH-020), and no store of secrets is built into the controller (SEC-020).

The specification has three layers, and every promise says in its `layer` field which one it
belongs to.

| Layer | What it determines |
| --- | --- |
| `language` | What a set of documents means: which objects they make, how those relate, and what is valid. Everything here is answered by resolving, which reads the documents against what already exists, the lifecycle state and the status of the objects that exist among it, such as the labels fixed for a node under ENR-010, and runs nothing. |
| `convention` | The few behaviors every part must agree on, stated as invariants. There are seven shared conventions: idempotency keys and outcomes; revision-checked change; access; declared against observed state; ownership and lifecycle; records; and that nothing starts model work or repeats an effect implicitly. |
| `interface` | The implementation protocol over MCP, the separate HTTP client API for Interface clients and how each party proves who it is. The controller calls package implementations over MCP. Agents, and Resources making onward requests, call the controller over MCP. Conduit's keys form an MCP extension. |

The provider contracts are not a fourth layer. Each is a capability of the core package whose
operations are written as any operation is, and its promises fall in the three layers: what a
provider's type must state, how an object names its runtime provider and which Conduits may
reach a provider are `language`, as in CTR-016, CON-034, PRV-006 and SEC-005; what
the controller asks of a provider, by a provider call or by a read of a secret, and what a provider
must do are `convention`, as in IFC-055, INST-001, SEC-025, IFC-057 and SEC-010; and what an
implementation of `get-secret.v1` must do with a secret, and what any implementation that is
given one must not do with it, are `interface`, as in SEC-006 and SEC-019.

Records and controller state use implementation-defined storage (DL2, DL8).
Admitted clients use the [client API](interface/client-api.yaml). Agents and implementations
use the [implementation protocol](interface/implementation.yaml). DL13 fixes the forms of
Instance proof. Only an eligible native Instance gets a controller URL (IFC-057).
Other Instances use their machine role, with a gate proving each start and admitting only
the enforcement point's proof (IFC-059, IFC-060, IFC-017).
Whether a restriction can be enforced depends on the
isolation of the consumer's Instance (INST-011, ACC-038).

The following are deliberately outside it. How one type behaves, such as the conditions it defines
(running or paused, for example) or a directory's edge cases, belongs to that type's contract;
the one lifecycle that every object has is not among them, and is a shared convention. How a
system gets from documents to running work, beyond what the promises fix, belongs to the
provider that does it, such as how a runtime provider starts a process or where a machine
provider places an object, which that provider's contract states; and what stays the controller's
own, such as retries and the storage of its records, belongs to that controller's conformance
document, which is its documented choice for every item of the [implementation-defined
list](implementation-defined.yaml). Neither binds other controllers. The services of an Agent's
model account stay outside the documents.
Confining an Agent, its client's own tools included, belongs to its runtime provider, under PRV-006.
Inspection classifies each restriction separately as `enforced`, `conditional` or `advisory`
and lists who or what could bypass each `conditional` restriction (ACC-038).

Once an invocation ends, no request may serve it. Restart placement and secret reads
have narrow exceptions (ACC-019). A declared Hook asks for a new invocation under its
own grant and budget. A package hook is a callback and cannot start model work
(HOOK-005, IMP-008).

## Status

Status: a draft, incomplete, and not a release. Every area has been written as promises, and
the core package, the JSON Schemas of documents and the manifest's format have been written
as documents. The first build has a strict loader, a pure core on S1 and a runnable controller
shell in [conduitd/](../conduitd/README.md).
Portable vectors under [conformance/](../conformance/README.md) test slices of promises, and
the [manifest](../conformance/manifest.yaml) records the coverage and its gaps; the runner reports
how many there are.
This remains a draft: the model and vectors do not yet cover the whole specification, and the
next cold read follows the first build. Ruling 38, point 4, asks for agreement between the
core, vectors and promises, and no unsafe finding in the latest round of readers.

This page describes the specification as it stands now. The decision records are listed under
[Where the reasons are](#where-the-reasons-are).

Accepted decisions still waiting to be written are the [decision log](https://github.com/shrav-k/conduit/blob/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/docs/decisions/log.md)'s
entries not done, and the spec-pending lines of the
[archived IN_FORCE.md](https://github.com/shrav-k/conduit/blob/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/docs/archive/IN_FORCE.md) until a later order places them.
The promises here determine the language; those decisions supply no missing promise.

The specification alone binds. Nothing under [docs/protocol](https://github.com/shrav-k/conduit/blob/e271d1c711c9baa799c8d3e55708aedbd9be7fd1/docs/protocol/README.md) binds:
it is the design as it stood before the specification, superseded, and kept as source material
for the type contracts that are still to be written. A behavior that is missing from `spec/` is
a gap in `spec/`, and no older document supplies it.

## Reading paths

Begin with [definitions.md](definitions.md): its first table gives the core terms in one line
each and links the section that holds each one's full row. [names.yaml](names.yaml) holds the
names this version assigns. Then follow the path for what you do. Each path reads the rules as
they stand, and none needs the records under `docs/proposals/`. Every promise is in the
[Contents](#contents) table's files; a path only orders them.

### An author of documents

Someone who writes templates, objects and a project's manifest, registers them and acts
through Conduits. Begin with the short form in [promises/sections.yaml](promises/sections.yaml)
and the flow-style [sectioned project](schemas/examples/valid/sectioned-project). Its named
sections translate into canonical framed documents, whose format remains legal beside it.
The sectioned [package](schemas/examples/valid/sectioned-package) shows reusable Conduit
templates. This specification is the format reference; the guide to a tool's commands belongs
to that tool. The [limits of the short form](#what-the-short-forms-meaning-covers) distinguish
registration meaning from changing a running project.

Definitions and Conduits in examples and guides use YAML flow style (`{...}` and `[...]`);
block style remains equally legal under SCH-013. Package pins belong to the manifest.

1. The shape of a document, its names and references, and schemas:
   `promises/objects.yaml`, `promises/schemas.yaml` and [schema-profile.md](schema-profile.md).
   The JSON Schema of each document is in [schemas/](schemas/README.md), and the
   [example project](schemas/examples/valid/project/) shows each shape.
2. Templates and objects: `promises/instantiation.yaml` and `promises/templates.yaml`.
   `promises/conduits.yaml`.
4. Who may reach what: `conventions/access.yaml`, whose ACC-033 lists the target that
   authorizes each management request; then
   [what access does not narrow](#what-access-does-not-narrow).
5. Handing over a project: `promises/submissions.yaml`, `promises/manifest.yaml` and
   `promises/naming.yaml`, and `promises/packages.yaml` for installing a package.
6. What a request does and how it ends: `conventions/lifecycle.yaml` for setup, retirement and
   removal; `conventions/operations.yaml` for outcomes, idempotency keys, repeats and
   reconciling an unknown outcome; and `conventions/revisions.yaml` for controls.
7. Secrets: `promises/secrets.yaml`, then
   [what the guarantee for secrets covers](#what-the-guarantee-for-secrets-covers).

What an Agent sees of its access is its tools, IFC-012 and IFC-033; the rest of `interface/`
is for the other two paths.

### A writer of contracts and providers

Someone who writes Type, Capability, Operation, Requirement or Schema contracts, an
implementation of them, or a provider's package.

1. The author's path to its step 2.
2. The contracts: `promises/contracts.yaml`, controls among them (CTR-006), then
   `promises/naming.yaml` for names and what a later release may add, `promises/packages.yaml`
   and `promises/manifest.yaml` for a package, its implementation items, `plain` and
   `supports`.
3. The wire: `interface/implementation.yaml`, for what a call carries (IFC-006), how a filter is
   applied (IFC-019), what a result states (IFC-009, IFC-025, IFC-026), what the answers of a
   plain server mean (IFC-010), what a tool's definition holds (IFC-033), and the gate and the
   proof of who is who (IFC-017).
4. For a provider: `promises/providers.yaml`, and `promises/secrets.yaml` for a store's package.
   The provider capabilities and their operations are in
   [core/capabilities.yaml](core/capabilities.yaml) and
   [core/operations.yaml](core/operations.yaml).
5. [Conformance](#conformance) says, at the Implementation level, which promises bind what you
   write.

### A build's author

Someone who makes a build and claims a level of [conformance](#conformance). Read the files
in the order of the Contents table, which is an order a reader of the Language level can follow:

1. The short form and its translation: `promises/sections.yaml`; then the shape of a framed document and of a schema: `promises/objects.yaml`, `promises/schemas.yaml`
   and [schema-profile.md](schema-profile.md). The JSON Schema of each shape is in
   [schemas/](schemas/README.md), and can be read beside the promises it encodes.
2. Templates and what they are made of: `promises/instantiation.yaml`,
   `promises/templates.yaml` and `promises/contracts.yaml`.
3. Packages and submissions: `promises/naming.yaml`, `promises/packages.yaml`,
   `promises/manifest.yaml` and `promises/submissions.yaml`.
   `promises/conduits.yaml` and `promises/first-start.yaml`.
5. What the controller reaches behind contracts: `promises/providers.yaml`, then
   `promises/secrets.yaml`.
6. The core package: [core/README.md](core/README.md), which lists every export with the
   promise that needs it, and then the files of `core/`. The first-start objects are made
   from its templates, and the management verbs of the conventions are its operations.

A reader of the Controller level goes on to the conventions, beginning with
`conventions/lifecycle.yaml` and `conventions/access.yaml`, then to
`interface/implementation.yaml`, and last to
[implementation-defined.yaml](implementation-defined.yaml), each of whose items its
conformance document states a choice for. [Limits of this version](#limits-of-this-version)
says what the promises leave open.

## Contents

The table states no count: `tools/check_schemas.py` counts what it checks, and
[STANDING.md](https://github.com/shrav-k/conduit/blob/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/engine/STANDING.md) gives each promise's cases. A vector tag tests a slice
of a promise, not necessarily its whole obligation; the [coverage
manifest](../conformance/manifest.yaml) lists each S1 promise's vectors, or the reason it has
none.

| Path | Part | State |
| --- | --- | --- |
| [names.yaml](names.yaml) | The names this version assigns: the core package's address, `apiVersion`, the prefix of its `_meta` keys, and the names of what `identity` carries. The one place they are defined | Current |
| [definitions.md](definitions.md) | The terms the promises use | Draft; follows the promises as they stand |
| [promises/objects.yaml](promises/objects.yaml) | Names, IDs, references, kinds and the shape of a document | Draft |
| [promises/schemas.yaml](promises/schemas.yaml) | Schemas, document syntax and numbers | Draft |
| [schema-profile.md](schema-profile.md) | The standards relied on, the YAML features not accepted, the schema keywords in the profile and the formats that are checked | Draft |
| [promises/instantiation.yaml](promises/instantiation.yaml) | How a template and its arguments become an object, and what `from` may be | Draft |
| [promises/templates.yaml](promises/templates.yaml) | What the `spec` of a template holds: the type, implementations, hooks, retirement and controls | Draft |
| [promises/contracts.yaml](promises/contracts.yaml) | The five kinds of contract and what each holds | Draft |
| [promises/naming.yaml](promises/naming.yaml) | How packages, their exports and contracts are named, where versions live, and which version of a contract governs | Draft |
| [promises/sections.yaml](promises/sections.yaml) | Sectioned documents, their translation into canonical documents, per-file Fleet and Pool ownership, consumes, operator and authored diagnostics | Draft |
| [promises/packages.yaml](promises/packages.yaml) | Versions, digests, the archive, what a package's manifest states, and what a request to install reports | Draft |
| [promises/manifest.yaml](promises/manifest.yaml) | The manifest's format: the file `conduit.yaml`, `conduit.yml` or `conduit.json`, its keys, implementation items, which variables of a run they may not bind, which files of a project are its documents, and the layout of a package's archive | Draft |
| [promises/proposals.yaml](promises/proposals.yaml) | Signed proposals and grants | Draft |
| [promises/submissions.yaml](promises/submissions.yaml) | Handing over several documents at once, the contracts of a submitted project and the address that names them, how a template is replaced, that every controller takes a directory, and documents, files, submissions or archives beyond a limit that the controller states | Draft |
| [promises/pools.yaml](promises/pools.yaml) | Ownership and entries | Draft |
| [promises/fleets.yaml](promises/fleets.yaml) | Ownership, roles and authority | Draft |
| [promises/hooks.yaml](promises/hooks.yaml) | Declarations and firing budgets | Draft |
| [promises/machines.yaml](promises/machines.yaml) | Machines: what a Machine is, how one is declared and admitted, the tree of hosts and guests, what a Machine's provider reports, what is placed on a Machine, what happens when a Machine cannot be reached or is declared lost, the lease and the epoch | Draft |
| [promises/conduits.yaml](promises/conduits.yaml) | What a Conduit is, what its template holds, when it exists and when it is open | Draft |
| [promises/protocols.yaml](promises/protocols.yaml) | Protocols: how each is enforced and what its operations permit; `when:` conditions and `rate:` limits; a folder's place and the end of a folder grant; whole-host `http`; a push's ref updates; what a server may ask of a person and what it may not ask at all; and the gate in front of each non-native `mcp` server Instance | Draft |
| [promises/first-start.yaml](promises/first-start.yaml) | The objects that exist before anything is submitted | Draft |
| [promises/providers.yaml](promises/providers.yaml) | Providers: naming a runtime provider, inspecting its run and a run that stops unasked; the machine provider Resource and how it chooses placement; package-source providers and fetching packages | Draft |
| [promises/instances.yaml](promises/instances.yaml) | Instances: the running copy of an Agent or Resource on its Machine; how one is started and stopped through its Machine's provider, its ID and label, its states and end causes, its home, what follows a controller restart, and what each Instance shows of its isolation | Draft |
| [promises/enrollment.yaml](promises/enrollment.yaml) | Managed machine enrollment: join actions, refusal, expiry, fixed labels and removal questions; joining a provider network does not establish request identity or permission | Draft |
| [promises/pending.yaml](promises/pending.yaml) | Inbox, delays and evidence | Draft |
| [promises/logins.yaml](promises/logins.yaml) | Logins: login Resources, one model account's subscription login each, kept in a login volume on one Machine; how a login is signed in through the controller; how an Agent reaches its login; the guard that decides each turn on the login's report; the usage and limits a call reports | Draft |
| [promises/secrets.yaml](promises/secrets.yaml) | Secrets: how a document marks one, which Resources hold one and what else their Type may offer, who may have one read, how the controller reads one before an Instance starts, how a person sets one, and where the value may and may not go | Draft |
| [promises/interfaces.yaml](promises/interfaces.yaml) | Interfaces, stewards and first contact | Draft |
| [promises/clients.yaml](promises/clients.yaml) | Client admission, inspection, freeze and removal | Draft |
| [promises/confirmers.yaml](promises/confirmers.yaml) | Signing, recovery and the acts requiring confirmation | Draft |
| [core/](core/README.md) | The core package, written out as documents: what it exports, and the promise that needs each export | Draft; its one implementation is also an export |
| [core/conduit.yaml](core/conduit.yaml) | The core package's manifest: its address, its version, its exports and its one implementation, the controller itself | Draft |
| [core/operations.yaml](core/operations.yaml) | The Operation contracts: every management verb, the setup, retire and sign-in hooks and the guard hook, the operations of the three provider capabilities that the controller invokes by provider calls, and both secret operations | Draft |
| [core/capabilities.yaml](core/capabilities.yaml) | The Capability contracts: what `management`, `access`, Pools and Fleets offer, and the four provider capabilities | Draft |
| [core/types.yaml](core/types.yaml) | The Type contracts: the basic Interface, Pool and Fleet types, and the types of a node, of a value Resource, of `management` and of `access` | Draft |
| [core/requirements.yaml](core/requirements.yaml) | The Requirement contracts `bound.v1` and `shared-host.v1`, which the controller applies itself | Draft |
| [core/references.yaml](core/references.yaml) | The reference schemas: the Schema contracts that make a value a reference, `secret-reference.v1` among them | Draft |
| [core/results.yaml](core/results.yaml) | Also pending-action.v1, evidence-item.v1 and refusal.v1; the Schema contracts `object.v1`, `diagnostic.v1`, `condition.v1`, `record.v1`, `usage.v1`, `limit-report.v1`, `limit-status.v1`, `guard-report.v1`, `guard-hold.v1`, `guard-status.v1`, `inventory.v1`, `tombstone.v1`, `provenance.v1` and `trust-domain.v1`: an object as a result names it, a diagnostic, a condition, a record, a call's usage, a call's limits, an object's limits, a login's guard report, why a call on a login was held, a login's guard state, an inventory, a tombstone, opening provenance and a trust domain | Draft |
| [core/templates.yaml](core/templates.yaml) | The core templates, including the first-start templates, root's declared Conduits and a value Resource | Draft |
| [schemas/](schemas/README.md) | The JSON Schemas of every document and of the manifest, each a Schema contract of the core package; which schema to use; and what a schema cannot express | Draft |
| [schemas/document.yaml](schemas/document.yaml) | `document.v1`: any template, object or contract document | Draft |
| [schemas/sectioned.yaml](schemas/sectioned.yaml) | `sectioned.v1` and the parts of the short form | Draft |
| [schemas/envelope.yaml](schemas/envelope.yaml) | `apiVersion`, what every document carries, and `metadata` | Draft |
| [schemas/templates.yaml](schemas/templates.yaml) | A template document and the parts of its `spec` | Draft |
| [schemas/objects.yaml](schemas/objects.yaml) | An object document of each family, the value of `from`, the two nested instantiations, and `value-entries.v1` for their `values` entries | Draft |
| [schemas/contracts.yaml](schemas/contracts.yaml) | A contract document of each of the five kinds, an applied requirement and one literal login | Draft |
| [schemas/schema.yaml](schemas/schema.yaml) | `schema.v1`: the schema profile written as a schema | Draft |
| [schemas/manifest.yaml](schemas/manifest.yaml) | `manifest.v1` and `implementation-item.v1`: the manifest and one implementation item; and `server-package.v1`: a Package of server.json | Draft |
| [schemas/values.yaml](schemas/values.yaml) | The small values the others share: names, addresses, the forms of a reference to an export, pointers, versions, digests, IDs, revisions and label selectors | Draft |
| [schemas/examples/valid](schemas/examples/valid) | Documents that the schemas accept: submitted projects, a package, and the object documents of the first-start objects | Draft; a file whose name begins with a dot is not read |
| [schemas/examples/invalid](schemas/examples/invalid) | Documents that a schema rejects, or that are rejected when the file is read, one to a file, each file named for the promise it breaks | Draft |
| [schemas/examples/invalid-by-rule](schemas/examples/invalid-by-rule) | Sets of documents that are valid against the schemas and are rejected by a rule no schema can express, each file named for the promise the set breaks | Draft |
| [conventions/lifecycle.yaml](conventions/lifecycle.yaml) | The convention on ownership and lifecycle: the one lifecycle every object has, what inspecting returns, retirement, removal and unregistration, and what reconciling a setup or a retirement changes, and the expected ID that a lifecycle action may carry | Draft |
| [conventions/access.yaml](conventions/access.yaml) | The access convention: every permission is an open Conduit, decided anew for each request | Draft |
| [conventions/operations.yaml](conventions/operations.yaml) | The convention on idempotency keys and outcomes | Draft |
| [conventions/revisions.yaml](conventions/revisions.yaml) | The convention on revision-checked change | Draft |
| [conventions/observation.yaml](conventions/observation.yaml) | The convention on declared against observed state | Draft |
| [conventions/records.yaml](conventions/records.yaml) | The convention on records | Draft |
| [conventions/implicit.yaml](conventions/implicit.yaml) | The convention that nothing starts model work or repeats an effect implicitly | Draft |
| [interface/implementation.yaml](interface/implementation.yaml) | The implementation protocol, Conduit's MCP extension and the tools presented to consumers | Draft |
| [interface/client-api.yaml](interface/client-api.yaml) | HTTP operations and private exchanges | Draft |
| [interface/tasks.yaml](interface/tasks.yaml) | Task handoff and journal reads | Draft |
| [interface/identity.yaml](interface/identity.yaml) | Identity: authenticating requests, carrying run credentials and proving who answers | Draft |
| [implementation-defined.yaml](implementation-defined.yaml) | What is left to each controller, which it documents as its conformance document | Draft |

Every area has been written as promises; step 8 of `python3 tools/check_schemas.py` gives
how many, in all and by layer. The JSON Schemas of documents, contracts and manifests, the
core package as documents and the manifest's file format exist: they are `schemas/`,
`core/` and `promises/manifest.yaml`. The vectors and the core exist on S1, with the scope
and remaining work stated above and in the [conformance
document](https://github.com/shrav-k/conduit/blob/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/engine/CONFORMANCE.md). [Where the reasons are](#where-the-reasons-are) lists
the decision records.

The core package is one package kept in two directories. `core/` holds its manifest and
everything a promise says it exports. `schemas/` holds the schemas of documents, which are
Schema contracts of the same package, because one schema can use another only as a Schema
contract (SCH-015).

Files under `promises/` are organized by topic, files under `conventions/` by convention, and
`interface/` holds the implementation protocol, identity and client API. A file's place
does not fix the layer of what it holds. Topic files can include `convention` and
`interface` promises. The other two directories include `language` rules on documents
and `convention` rules on controller behavior. A promise's own `layer` field decides.

### Promise files that rulings removed

A promise file whose every promise a ruling removed is taken out of the tree and listed here,
with the IDs it held, so that none of them is ever reused.

| File | IDs it held | Removed by |
| --- | --- | --- |
| `promises/graphs.yaml`, the static meaning of a graph and what held when a step was dispatched; its [last version](https://github.com/shrav-k/conduit/blob/0a9a32326830452d9761f4963077db4fb618918a/spec/promises/graphs.yaml) | GRA-001 to GRA-028. Consolidation pass 1 folded GRA-013 into GRA-019 and GRA-016 into GRA-020. Ruling 41 removed the rest by decision 1 of the principles review (ruling 40, point 3c): an object's own setup and retirement work is a setup hook and a retire hook, and an operation built from others is an ordinary implementation. GRA-002's rule went to LIF-044; GRA-003's to OPS-022, CON-004 and POOL-013; GRA-022's to CON-004 and POOL-013; nothing replaces the others. | [Ruling 41](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-41/README.md) |

### Other IDs removed by rulings

IFC-011, SCT-012, OPS-031 and REV-013 are retired identifiers. Nothing replaces them
([ruling 78](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-78/README.md)).

## The form of a promise

A promise is a data record with these fields:

| Field | Meaning |
| --- | --- |
| `id` | A stable identifier. It is never reused, and a changed promise keeps it. A removed promise is named, with where it went, in the comment at the head of its file, or, where its whole file was removed, [above](#promise-files-that-rulings-removed). |
| `layer` | `language`, `convention` or `interface`. |
| `level` | `must`, `must not`, `should` or `may`. |
| `when` | The situation. |
| `then` | The single obligation. For `must not`, the thing that must not happen. |
| `observable` | What can be checked to tell whether the promise was kept. What it says is made, returned, rejected or never done binds as `then` does. A comparison with another system, or a reason given, explains and binds nothing. Where `observable` and `then` differ, `then` governs. |

Rules for writing one:

1. One obligation per promise.
2. Stated as something that can be checked. If nothing could tell, it is not a promise.
3. No sentence of the form "this does not imply". State the correct behavior as its own promise.
4. Every term is defined in [definitions.md](definitions.md).
5. A promise that no case's `promises` tag names, in the coverage index under `conformance/`,
   is not yet testable and does not count as covered. Those tags are the one record of which
   cases test a promise.

The `layer` field lets coverage be counted by layer.

A YAML head comment holds what its file contains, its standing, reading notes, standards,
open issues and a register of removed IDs, including where each went and that IDs are not
reused. Specification files carry no change narrative; the reasons are in the records listed
under [Where the reasons are](#where-the-reasons-are).

## Conformance

A claim of conformance names a version of this specification and one of three levels. A
version is named by the `apiVersion` that [names.yaml](names.yaml) states for it. A controller
claims the Language level or the Controller level. Something that is not a controller, which is an
implementation, a provider's or a store's among them, claims the Implementation level, whatever
the layer of the promises that bind it.

| Level | Who claims it | What it covers |
| --- | --- | --- |
| Language | A controller | Every promise whose layer is `language`: documents in, resolved objects or diagnostics out. |
| Controller | A controller | The Language level, plus every promise whose layer is `convention` or `interface` and whose obligation falls on the controller, plus a conformance document that documents a choice for every item of the implementation-defined list. The promises on providers count among these where the controller's own runner, machine provider and fetching keep them because no provider serves (MCH-020). |
| Implementation | An implementation, a provider's among them | Every promise, whatever its layer, whose obligation falls on the implementation and not on the controller. Examples are IFC-008, IFC-009, IFC-019, IFC-026, IFC-031, IFC-047, SEC-006 and SEC-019. For a provider's implementation this includes the promises that bind the provider, which have the layer `convention`, such as PRV-010 to INST-003, MCH-021, INST-004, INST-005, IFC-057, IFC-059 and IFC-060. |

A controller that is given a document it cannot honor rejects the document and says why in a
diagnostic. It never accepts a document and ignores part of it unsaid: where a promise leaves
a part of an accepted document unused, the promise says so, as SCH-009 does a `default` reached
only through a conditional keyword, or through a `$ref` at the root of an operation's schema.
A type's default for a hook that the type does not require is also named, when the type is
read, in a diagnostic that does not reject (CTR-004, TPL-004).

## Limits of this version

The sections below state what the promises leave open. They are statements, not promises,
and nothing tests them; each point cites the promises that state its parts. The first is what
[ruling 44](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-44/README.md) accepted on delegation and on access to
`management` (D03 and D04 of round 6). The second is section 4 of the principles review.
See [What this is](#what-this-is) for later work.

### What the short form's meaning covers

The short form defines registration by translation, not a sequence of changes to a running
project (SCT-003, SCT-015). No short form sets up an object, opens or reopens an authored
Conduit, prunes an object or lifts a tombstone. Registering a Pool or Fleet does make and open
root's controller-made default Conduit within that registration (FLEET-005). The wire, stored
definitions, inspection and records remain canonical; the translation itself has no stored
provenance. After apply has completed its explicit requests, the stored definitions correspond
to the translation apart from IDs, held package pins and configuration values changed by
controls (TPL-113, NAM-010, REV-007).
A closed Conduit stays closed. A replacement needs its own authorized opening (ACC-011).

Plan and apply, the reference CLI's commands that bring a running project to its
documents, are tooling composed of existing requests and no controller operation; [the CLI's
guide](https://github.com/shrav-k/conduit/blob/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/engine/CLI.md#duties-under-the-short-form) holds their duties and flags.

### Approving a creation bundle

The coordinator proposes a Pool, a Resource in it and a shared Interface for its Fleet.
The controller shows the three documents, the Pool default for root, the invitation
reference and a read grant from that Interface to the Resource ending at
`2027-01-10T18:00:00Z` (PRP-002 to PRP-004). The controller supplies the indefinite
Pool default. The signature covers it, but it cannot authorize the read. The signer's
ceiling applies to the requested read (FLEET-005, ACC-061).

An Interface authorized to approve only Pools and Resources cannot publish even the Pool.
Another with all three kinds but granting rights ending a second earlier cannot grant the
read (ACC-061). An otherwise qualified Interface with a ceiling exactly at that instant
can sign the whole bundle. Changing the template revision, end, invitation or operation
list needs a new proposal and signature. The original approval publishes the unchanged
bundle once. The new Interface can act only after separate client admission (PRP-005 to
PRP-007). Creation alone starts no work.

The document schemas and controller still lack parts of these rules. In particular, a
successful translation does not prove target eligibility, authority to publish or a valid
signature. See the [coverage register](../conformance/owed/README.md) and
[expected failures](../conformance/expected-failures/README.md).

### Fleets, discovery and tombstones

A Fleet grants no confinement or access through membership (FLEET-004, IFC-022).
Its coordinator can register an Agent from a signed role within mandate and cap.
Other Agent registration stays with root. Both paths check management, Fleet, login
Pool and placement authority (ACC-033, ACC-057, CON-036). Each turn needs its own
route to the Agent. Every worker start requires the dispatch Interface’s exact
assignment (CON-039). A Fleet never calls, receives credentials or has a presented server.

The current core contracts cover a subset of Fleet operations and question replies.
They do not yet implement roles, declared Hooks or project questions. Their rules
for references apply to reference inputs. Only the scalar fields listed in LIF-031
address existing Fleet subjects by ID. They accept no resolved map.
Both document schemas accept `assignment` on a standalone turn Conduit. Its count and
deadline are enforced at dispatch and available for inspection (CON-038 to CON-041).
The filtered Fleet roster read remains to be specified (FLEET-017).

Two named exceptions to the [preservation tests](../HOW-WE-WORK.md#preservation-tests) apply.
For test 2, retiring a Pool or Fleet closes root’s fixed default to it. Compromise can close
a nonfounding default too (FLEET-005, ACC-024, CNF-006).
Root may close its default Conduit to a Machine (CON-036). For test 5, Agents cannot
sign, answer pending actions or sign in. The applicable confirmation still holds
(CNF-001, CNF-011, CNF-012, PND-009, LGN-004).

Discovery lists only what the holder may inspect and gives no hidden counts (OPS-036).
An object's inventory shows its Conduits in full to whoever may inspect the object, including
their provenance (LIF-013, ACC-044). A scope is computed from open inspection Conduits; no
separate set is stored. A Pool's inspection shows its administrators (LIF-013).

Tombstones accumulate until an actor lifts them through `access` (LIF-040, ACC-053).
Recreating an object under a stable name needs a lift wherever a tombstone matches; replacing
a declared Conduit also needs one when its local name or target and protocol match
(LIF-041). A bound on an individual target keeps that target's ID and covers no replacement;
a bound that names its Pool in `pools` covers a replacement owned by that same Pool (ACC-029).
Reconciliation through bounded `access`, a Pool or a Fleet has the additional limits of
ACC-055. Reconciliation through `management` has no sender limit under that promise.

### Steering and interrupting a turn

An Agent may offer supplemental text or an interrupt request for one live attempt.
The harness supplies the effect. The controller checks each separate grant and binds
each request to the original dispatch (ACC-064, OPS-038, IFC-081). Steering takes one
deliberate submit. Every interrupt needs a signature (CNF-012). Neither answers a prompt
nor releases exclusion (PND-028, PND-018). A receipt proves acceptance or a request.
Check the original turn and any tools separately for effects (OPS-039, REC-010).
The current Agent packages offer neither operation.

### Pending actions, sign-in and the network

A client displays pending actions. A misleading client can misrepresent evidence or consent.
Compare Machine evidence through the protected read against the independent source
(MCH-017, PND-017). URL elicitation relies on client consent and on keeping
the page out of model context. Model annotations provide no secrecy. A secret-free join URL may
also travel outside tool content (IFC-049, MCH-014).
Visibility of an action supplies no authority to answer it (PND-002, PND-009, LGN-004).

The inbox follows answering rights. Inspectors and the coordinator Agent can see
delays without reading questions or answers (PND-002, PND-019). Losing a client ends
the wait. The task stays with its initiating Interface (OPS-027, IFC-072).

Root or an authorized Interface signs in through the login Resource’s Pool (LGN-004).
Acknowledging a possible refresh collision leaves sign-in holds and spending checks
intact. Retry a held request after sign-in. A wrong model account requires undo.
A failed undo or late mismatch can keep the login unavailable (LGN-003, LGN-005).

Only active clients of root or the initiating Interface can read current and past
device codes privately (PND-017). A typed code is never available for reading (PND-014).

An installed package holds the credential of every login it runs and could take it without
any return through Conduit. The defense is choosing packages, pinned by digest (LGN-001).
A model-driven console could fill signInReturn; the controller cannot tell its source (PND-013).
A device URL names no client, so only its stated page is checked. A service return reaches
its program without Conduit's part, so only its URL is checked (IFC-049).

Without program-specific access control, a process under the same OS user could use
a non-exportable key even though it cannot copy it. Local access therefore requires both
the OS user and the admitted program's identity, including its code-signing identity
where available. The platform restricts key use to that program (IFC-061, IFC-062).
This does not protect files readable by another process under that user, including a
native Agent. Keep a Resource's login away from
unconfined Agents. A login Resource deliberately shares its Machine with its Agents.
Unconfined Agents there can read its login volume and shared client files (LGN-001,
LGN-013, INST-009). The controller does not enforce that separation in v0.

An Agent’s home holds temporary working files. Keep persistent data in Resources.
Deleting the home alone needs no destructive-act approval. Erasing Resource data does
(owner, 2026-12-14).

Remote and isolated logins use device or typed codes in that volume (LGN-014).
For typed codes the owner enters the browser-issued code privately on the waiting
task. Only its login CLI receives it, once, on an allowed route (LGN-015, LGN-016).
For `carried: false`, only the external client and the login Machine handle a pasted or
forwarded return (PND-013). The channel identifies no model account. Only the service’s
report can establish that the expected model account signed in (LGN-005).

Network membership grants nothing. Identity is per object, and the target's owner authorizes
every request (IFC-056, IFC-022, ACC-001). A relationship across parties has two halves, each
opened and closed by its own controller. There are no capability tokens in v0; across parties in
v1, OAuth tokens are bound to the receiving controller. Between parties the transport is HTTPS or
an outbound connector behind a provider, never a shared overlay. A2A, ANP and NANDA are watched,
with none adopted in v0. A partner's caller chain is recorded and is not used in access decisions
(ruling 51, decisions 1, 4, 6, 7, 9 and 10).

A managed Machine joins under MCH-013 to MCH-018. Another party retains its own
controller, records and trust domain. A peer has a dedicated local Interface.
Its grants cover routed callers together.
Peer trust does not authorize administrative forwarding (CLT-008).

### An Interface's clients

Each request needs active client proof. The Interface’s Conduits decide access.
Only active root clients may request full exports and confirmed private secret reads
(REC-008, SEC-007). Processes under the same OS user may interfere. An independent
integration uses its own Interface outside Conduit (SEC-010).

Choose a separate Interface for narrower access. Clients can share current access
without sharing their admission keys (CLT-006). The local socket and peer check establish
neither human presence nor isolation of native work. A program under the same OS user
can still read available Instance credentials or controller files (DL16, IFC-022).
Use an isolated Machine for work outside that trust boundary (INST-011).

The controller checks an act signature separately. Hardware custody alone cannot attest
which program supplied the prompt. A software key can be copied.
A hardware claim without attestation relies on the enrollment check (CNF-004).
The [client contracts](core/README.md#clients-and-confirmation) describe admission and
confirmation and identify the old build's temporary subset with file-based credentials.
A recovery code cannot restore a store or replace its separately held signing material.

### What access does not narrow

- A bound limits a right to open by Pools, targets and operations, and never by filters
  (ACC-029, ACC-030). Subject to the opening and expiry checks (ACC-006, ACC-061),
  its consumer may open, for any eligible consumer, a Conduit that lists any
  operation that the bound names, to any target that the bound covers, with no filter but those
  that the Conduit's own template applies. A filter limits only the requests through its own
  Conduit, and the onward requests and hooks that carry it (ACC-009, ACC-017, ACC-018). So an
  actor that reads a directory through a Conduit that applies a filter, and that is also the
  consumer of a Conduit to `access` whose bound covers the directory and names its read
  operation, can open for itself a Conduit that reads the directory with no filter.
- A bound that names a Pool in `pools` covers every Resource that the Pool owns, those
  instantiated after the Conduit that carries the bound was opened among them, and a Pool named
  in `targets` covers that Pool alone (ACC-029). Closing an actor's own Conduit to `access`
  closes none of the Conduits that the actor opened (ACC-030): each is closed by its own
  request, or as its ends are retired (CON-008). Expiry ends access independently (ACC-060).
- A bound cannot narrow `management` to one template.
  A Conduit to `management` carries no bound (CON-028), and the controller, which implements the
  operations of `management`, supports no filter, so no Conduit that lists one of them and
  applies a filter is instantiated (CON-022, MAN-012). A Conduit to `management` that lists
  `register.v1` or `replace.v1` can let its consumer choose the contracts, programs and
  packages used by later objects through their templates (SUB-009, ACC-030). Creation
  still requires approval (PRP-001).
  Registering a Resource into a Pool that exists and is not retired also needs a Conduit to that
  Pool (ACC-033), which narrows by owner and never by template.
- A broker can narrow template registration through its own trusted operation. As a Resource
  it cannot sign an approval (PRP-004). The actor consumes a Conduit to the broker that
  lists that operation, and of none to `management`; the broker's implementation makes the
  onward request through the broker's own Conduit to `management`, which authorizes it (ACC-016,
  ACC-033). The narrowing is then the broker's, kept by its implementation and not by the
  controller, and the broker's own Conduit to `management` is as wide as any. The actor's Conduit to
  the broker applies no filter: the onward request would carry it, `management` cannot apply it,
  and the request would report unavailable (ACC-017, ACC-015). The scenarios S1 and S2 measure
  whether this is good enough; where it is clumsy, a focused constraint, such as a list of the
  templates that a Conduit to `management` allows, comes back to the owner.

### What a Conduit bounds

This is a statement of the limits of the promises on Conduits and protocols, not a promise, and
nothing tests it. Each point cites the promises that state its parts.

- A Conduit bounds what may cross each connection, call by call, not where data goes next. An
  Agent whose open Conduits reach private data, input that outsiders write and an outward
  connection can carry the one to the other, every step through an open Conduit. The trifecta
  report on the Agent is the warning, and nothing is refused for it (CON-037).
- A `filesystem` Conduit cannot refuse one file of its folder, and records no read: it gives the
  folder, read-only or writable (PROTO-002).
- Whole-host `http` sees only the host, never a method, path or body, so no `when:` applies to
  it (PROTO-004, PROTO-005).
- No Conduit grants sampling or roots. The gate, or the native stream holder, answers a
  server's request for either with a protocol error naming PROTO-009. On a session older than
  revision 2026-07-28, the same responder declines a server's elicitation without bringing it
  to any recipient (PROTO-009).
- Assignments and Hook firings also limit starts by count and deadline (CON-038 to
  CON-041). Holds spend nothing. A dispatched failure still spends a start.
  IMP-013 can hold a start even when the login report allows it. That independent
  hold reports its own cause and leaves the report unchanged.
- A `rate:` is counted in the memory of the machine role. For a limit across Machines the
  controller gives each role its share with its lease. The role asks for more when its
  share runs out (ACC-002, PROTO-007). In this version every machine role runs inside the
  controller's process (IFC-059). A restart of the controller clears the counts and ends
  the role's Instances (PROTO-007, INST-007).
- No tool definition is pinned: a server may change a tool's definition between calls, and no
  promise refuses it.

### What the guarantee for secrets covers

This is a statement of the limit of the promises on secrets, not a promise, and nothing tests
it. Each point cites the promises that state its parts; the reasons are in the
[decision records](#where-the-reasons-are).

- The machine that the controller runs on and its operating-system user, and the place where the
  chosen runtime provider keeps a run's values (SEC-025), are inside the domain of trust of
  every secret the controller reads. So are the run's machine and its gate, for what that run
  serves (SEC-025, IFC-059), and the place where the signing keys of DL13 are held, with its
  backups and operators (DL13).
- Programs that run as the controller's operating-system user are inside the controller's domain of
  trust, and can get past every gate: they can read the controller's keys and make its proof
  (IFC-022, IFC-059). The processes of the controller's own runner are such programs wherever it
  runs them as that user, which DL16 states and which is usual (MCH-020, DL16), and a user who
  names no runtime gets that runner. An Agent that is not to be trusted that far is given a
  runtime provider that runs it apart, such as a container provider on `local` (PRV-006).
- No consumer can present as another, except a program that can read the credential of
  another object's run: root, and every program of the operating-system user that the run
  runs as (IFC-022). Runs that share one operating-system user, as those of the controller's own
  runner usually do, can so present as one another.
- A value in a process's environment is readable by that process, by what it starts, by root,
  and by the user's other processes that the kernel admits, and it serves every caller of that
  process alike.
- An Agent's model that can run commands can read its own credential, its model login
  (LGN-013). No secret reaches an Agent's process through the controller: a Conduit that
  lists `get-secret.v1` has a Resource as its consumer (SEC-009), and only that consumer's
  enforcer holds and adds credentials for its target (SEC-010).
- A secret Resource's placement selects the Machine on which the store program serves
  both operations. The machine role receives the request from the controller and
  returns its result privately. The Resource has no running Instance (SEC-005, SEC-006).
- A copy that a store's package keeps is outside the controller (SEC-006, SEC-017).
- A value that an implementation returns or sends is data from then on (SEC-019).
- Opening a Conduit that lists `get-secret.v1` also trusts the secret Resource's locator,
  which any actor that may register that Resource writes (SEC-005).
- An Instance's own secrets require private delivery at launch. Argument and variable
  names can identify bindings. They never carry the values (SEC-010, SEC-025).
- A value rotated in its store reaches an object's implementation only in a later run, one
  that a further setup, or a retirement that is to send the retire hook, asks for once the run
  has ended, or one that INST-007 makes again for a Resource on the controller's own runner after the
  controller restarts, or the part of it that held the run stops (SEC-014, INST-007, LIF-046).
  No operation ends the run of an object that is ready, so through Conduit
  alone a running object gets the new value only in another object made in its place once it
  is retired (LIF-009), and retiring it closes the Conduits of which it is an end (CON-008).
- The controller's own runner passes a process it starts, of the controller's environment, only `HOME`,
  `LOGNAME`, `PATH`, `SHELL`, `TERM` and `USER`, or on an operating system such as Windows the
  variables that DL16 names in their place, each only where its value does not begin with `()`,
  and the variables that a list set on the runner names (INST-006, DL16). A variable that the
  list names reaches every process that the runner starts, outside every Conduit; one that it
  does not name, such as a proxy setting or `KUBECONFIG`, is passed to none unless the item
  binds it, the servers of the providers that the runner runs among them (MCH-019). A process
  that runs as the controller's operating-system user may still read the controller's own environment,
  as the point on a process's environment says, so a token belongs in a store and not in the
  controller's environment.
  Under any other runtime provider, what else a run's process receives from where it runs is
  that provider's (SEC-020).
- A run is given, in `identity`, a credential that presents as its object and lasts as long
  as the object, and the place where its runtime provider keeps it, and the run's machine,
  hold that credential while the object exists (IFC-057, DL13). The time at which it lapses
  is beyond the object's life. Its audience still limits where it works (IFC-042).
  Once the object is removed it
  establishes no object, since the controller checks on every request that the object it names
  still exists, which is the only revocation (IFC-022, IFC-032, DL13).
- Once the controller has restarted, or the part that held a run of its own runner has
  stopped, it reads the secrets of each Resource whose run there ended with it before running
  that Resource again, without waiting for a request (INST-007).
- A gate keeps out everything on a run's machine but root and the operating-system user or
  group that the runtime provider uses there for its own means, which its contract names and
  as which, or in which, no run runs (IFC-059).
- A run left on a machine whose node was declared lost, or that was reported gone, or whose
  object was unregistered while the machine was cut off, keeps the values it was given,
  secrets included, until something stops it, and can act outside Conduit with them. The
  declaration of loss asks for no stop (MCH-007). The controller asks its runtime provider for
  the stop in each later retirement of the object and once more when the object is
  unregistered (INST-002, LIF-036), and what the
  provider does with a stop that it cannot carry out then, such as carry it out once the
  machine comes back, is what its contract states, with where it keeps that stop, in a place
  that neither a restart of the controller nor the provider's own retirement loses (INST-005,
  LGN-011): once the object is removed, the controller asks for nothing more. So a stop that the
  provider never received, as where its server was not running, is lost. A stop that only the
  provider's own server carries out waits while that server does not run, as after the controller
  restarts until INST-007 runs that server again, and is never carried out once the provider is
  retired; a contract that keeps its stops through both has something that runs without that
  server carry them out, such as the provider's own part on the run's machine (INST-005).
  Any later object may be set up and run beside the earlier run, a replacement under
  LIF-009 included, both before removal while the earlier object is retired with shutdown
  pending or unknown, and after an unregister whose stop ended unknown, failed or was not
  dispatched (LIF-036). Nothing ties the two runs together. While the earlier object exists,
  requests it makes through its Conduits other than its retire hook's are refused (ACC-039);
  after removal its credential reaches nothing, since every request checks that its object
  still exists (IFC-022, IFC-057). Unregistering asserts that shutdown is settled in another way
  (LIF-017), as force deletion of a Kubernetes StatefulSet Pod does, with the same risk to
  at-most-one semantics.
- A process that a run started and that left the unit by which its provider stops the run, as a
  process that starts a session of its own leaves a process group, goes on after a stop that
  succeeded, with the values the run was given, secrets included, and can act outside Conduit
  with them. The provider's contract, and DL16 for the controller's own runner, say what can leave
  that unit (INST-010, LIF-024). Once the object is removed, its credential reaches nothing
  (IFC-022, IFC-057).

### What the promises on records cover

This is a statement of the limit of the promises on records, not a promise, and nothing tests
it.

- A Fleet journal orders commits in that Fleet. A cursor cannot recover expired history
  or extend access. The feed carries references to retained turn outputs. Opening a
  reference requires a separate authorized read (REC-008, REC-009, IFC-076).
- A loss of records outside the controller that the controller cannot tell is not reported, and a
  record altered outside the controller where the controller does not find the change is read as it
  now holds. Which outside losses a controller can tell is its choice, which its conformance
  document states (REC-003, REC-006, DL8). A program that runs as the controller's operating-system
  user is such an outside cause (REC-003). Making such a loss or alteration evident,
  as a signed or chained log would, is not promised in this version.

## Checking

Run these from the root of the repository:

```sh
python3 tools/set_names.py --check   # the names under spec/ agree with names.yaml
python3 tools/check_schemas.py       # schemas, core package and examples
git diff --check                     # whitespace errors
python3 tools/check_docs.py          # links, in every Markdown file of the repository
```

The first three read `spec/`. The first checks that every file under `spec/` writes the names
of [names.yaml](names.yaml) as that file states them. The second reads every file of
documents under `core/` and `schemas/` as UTF-8 and as strict YAML or JSON, checks every schema
against [schema-profile.md](schema-profile.md), validates every document of the core package and
every valid example against the schemas, checks that every invalid example is rejected, checks
the references among those files, and applies a few of the rules that no schema can express,
among them that a `default` satisfies its schema (SCH-019). It needs PyYAML and jsonschema,
and runs itself again under `/usr/bin/python3` where the first interpreter lacks them. The
third finds whitespace errors in what was changed, and needs a Git working tree.

The fourth, `check_docs.py`, covers the whole repository: it checks the links between all its
Markdown files, those under `spec/` among them. It is not for a copy that holds `spec/` alone,
because files under `spec/` link to records under `docs/`. These are the four checks that
[CONTRIBUTING.md](../CONTRIBUTING.md#checks) lists, and that page says what each needs. None of them is a
conformance vector: no promise is tested yet.

## Existing standards first

Where an existing standard or widely used practice covers a need, the specification adopts it
rather than defining its own. This holds for everything that is not connection and access: the
schemas, the packages and the wire, and the infrastructure that the provider contracts reach,
whose shapes follow the Container Runtime Interface and the node lifecycle and well-known
labels of Kubernetes, Git's remote helpers, and the typed stores of External Secrets Operator
and Dapr. The proof of who is who takes the forms of SPIFFE's X509-SVID and JWT-SVID, and the
protocol's own authorization, and a gate is made of existing tools, such as a mutual TLS proxy,
a service mesh or the protocol's authorization, as each provider's contract states (DL13,
IFC-059). [schema-profile.md](schema-profile.md) lists what is relied on for documents, and the
comment at the head of each promise file names the standards that its promises follow.

## Where the reasons are

These records hold the decisions and their reasons. The specification governs where they differ.

- [The core package and schemas](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/core-and-schemas/README.md): the batch's decisions and alternatives.
- [Round 5 decisions](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/reaudit/round-5/DECISIONS.md): the fifth re-audit's settlements.
- [Round 6 decisions](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/reaudit/round-6/DECISIONS.md): the sixth re-audit's settlements.
- [Open decisions after the rewrite](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-41/open-decisions.md): the coordinator's decisions and questions for the owner.
- [The planner's choices](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-41/README.md#planners-choices) and [the owner's changes](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-41/README.md#after-the-ruling): applying ruling 41.
- [The principles review](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/principles-review/README.md): connection and access, with providers behind contracts.
- [The secrets proposal](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/secrets/README.md): the secret type's reasoning and options.
- [The vocabulary audit](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/vocabulary-audit/README.md): the terms and names in force.
- [Work across machines](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/multi-machine/README.md): identity, proof and enforcement.
- [The first build's register](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/first-build/README.md): the increments and their findings and settlements.
- [The ruling log](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-log.md): the owner's rulings and their records.
- [The Fleet structure](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-59/README.md) and [its name](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-60/README.md): ownership, defaults and discovery.
- [The core additions](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-53/README.md) and [lifting](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-55/README.md): local names, preconditions, inventory and tombstones.
- [Provenance](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-54/README.md), [access limits](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-62/README.md) and [scoped Interfaces](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-66/README.md): the authority behind an opening and the limits of reconciliation.
- [The trust domain](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-51/README.md): the controller's SPIFFE namespace.
