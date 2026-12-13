# The core package

Status: draft specification. See [the specification's status](../README.md) for coverage and
pending rulings. The promises are the source of truth: where a document here and a promise differ,
the document is wrong.

The decision records and their reasons are listed in
[Where the reasons are](../README.md#where-the-reasons-are).

## What this is

The core package is the package built into every controller, at the address
`github.com/shrav-k/conduit/core` (NAM-020). A document refers to it without an item of
`packages` in a manifest, and it cannot be installed, listed or replaced (NAM-021). This
directory holds it as documents:
everything the promises say it exports, and everything first start needs.

| File | Holds |
| --- | --- |
| [conduit.yaml](conduit.yaml) | The package's manifest: its address, its version, its exports and its one implementation, the controller itself |
| [operations.yaml](operations.yaml) | The Operation contracts: every management verb, the setup, retire and sign-in hooks and the guard hook, the operations that the controller invokes by provider calls, and the one operation of a secret Resource |
| [capabilities.yaml](capabilities.yaml) | The Capability contracts: what `management`, `access`, Pools and Fleets offer, and the four provider capabilities: a runtime provider, the machine provider, a package-source provider and a secret Resource |
| [types.yaml](types.yaml) | The Type contracts: the basic Interface, Pool and Fleet types, and the types of a node, of a value, of `management` and of `access` |
| [requirements.yaml](requirements.yaml) | The Requirement contracts: the bound of a right to open, and the shared-host requirement |
| [references.yaml](references.yaml) | The reference schemas: the Schema contracts that make a value a reference (OBJ-021), a secret reference among them (SEC-001). Each also accepts the resolved form `{kind, id}`, which only the controller writes |
| [results.yaml](results.yaml) | Schema contracts: an object as a result names it, a diagnostic, a condition, a record, a call's usage, a call's limits, an object's limits, a login's guard report, why a call on a login was held, a login's guard state, an inventory, a tombstone, opening provenance and a trust domain |
| [templates.yaml](templates.yaml) | The templates: first-start objects and Conduits, file Pools, defaults, scoped administration, explicit cascades and a value Resource |

The package also exports the Schema contracts under [spec/schemas](../schemas/README.md),
which are the schemas of documents themselves. They are part of this package because a `$ref`
from one schema to another names a Schema contract (SCH-015), and because `register.v1` states
its inputs with them. The package has one implementation, which is also an export (PKG-019);
step 5 of `python3 tools/check_schemas.py` gives how many documents it exports.

A document of the core package refers to another by its full address, as
`github.com/shrav-k/conduit/core#name`. That is the one exception to the rule that a document
refers to something in its own package as `#name` (NAM-022).

Every document here validates against those schemas, and `python3 tools/check_schemas.py`
checks it.

The unreleased core remains version 0.1.0. Runtime-sensitive contract edits are staged for
build order 048a under [036b-staged](https://github.com/shrav-k/conduit/tree/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/docs/work-orders/036b-staged), and enrollment
bindings for 049a and provider contract edits for 049b under
[038b-staged](https://github.com/shrav-k/conduit/tree/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/docs/work-orders/038b-staged). Those directories contain exact patches.
The six enrollment Operation contracts are live. Both `admit-client.v1` and
`remove-client.v1` are live and bound. The operation tables below distinguish
active capability bindings from the bindings staged for 049a and 049b. Only the contracts
and lists present under spec/ are active.

The sign-in build handoff for 048a is also under
[038c-staged](https://github.com/shrav-k/conduit/tree/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/docs/work-orders/038c-staged); it separates the return built after 048b.

## Names

`serving` and `unreconciled` are working names.

Export names follow NAM-004, and each becomes a tool's name under IFC-012, so they are short.
The convention, which follows the names the promises already use (`local-directory.v1`,
`shared-host.v1`, `node`):

| Kind | Named as | Example |
| --- | --- | --- |
| Operation | The verb, in the imperative, as the commands of `kubectl` and `docker` are named. Words are joined by hyphens | `register.v1`, `set-up.v1` |
| Hook | Named for the invocation it belongs to, then `-hook` | `setup-hook.v1`, `retire-hook.v1` |
| Type, Capability, Requirement, Schema | A noun, with hyphens | `node.v1`, `access-control.v1`, `bound.v1`, `resource-reference.v1` |
| Template | Templates for first-start objects take the object's name, except `node`, which FST-005 names. Other templates, such as `value` and `pool`, take their names from their purpose. Conduit templates name their consumer and target or their use | `core`, `root`, `value`, `pool`, `root-access` |
| Every contract | Ends in its compatibility version, written `v` and a whole number (CTR-001) | `.v1` |

No two exports share a name, whatever their kinds (PKG-012). That is why the Type of the
`management` Resource is `management.v1` and its capability is `object-management.v1`.

## The operations

Every Operation contract is written as the Model Context Protocol writes a tool (CTR-002): the
properties of its `inputSchema` are its inputs and those of its `outputSchema` its outputs, an
input or an output is optional where `required` does not list it (OBJ-015), and the root of each
holds `type: object`. The root of an operation that is not a control may hold any other keyword
of the profile, as the protocol lets a tool's `inputSchema` do, such as a `oneOf` whose branches
say which inputs are present; that of a control may hold beside `type` only `properties`,
`required` and `additionalProperties`, so that every input but `revision` may be left out
(CTR-012, REV-006). Operations of the core package use `type`, `properties` and `required` at their roots;
refuse-machine.v1 also uses `anyOf` to require at least one of enrollment or machine. An operation with no inputs or no outputs states no `inputSchema` or no
`outputSchema`.

The controller derives a tool's definition from the contract as the target holds it (IFC-033). The
definition stands alone: where a schema refers to a Schema contract, the definition holds a copy
of that contract's schema under the `$defs` of its root, keyed by the contract's qualified
reference and, where one is stated, the version of the package or project that holds it, so that
no two packages' contracts collide, with each `$ref` rewritten to point to what it pointed to
where it was written and every keyword beside a `$ref` kept. Each contract is copied once, so
one that refers to itself, directly or through others, needs no more. A contract whose schema
holds no `$ref`, referred to with no keyword beside the `$ref`, may stand in place of the
reference instead. The tools of `register.v1` and `replace.v1`, whose inputs refer to the
schemas of documents, so hold a `$defs` at their roots. For a control, an input that the
target's template narrows is given `allOf` of the contract's schema and the template's, and a
control that the target does not have has no tool (TPL-010, TPL-013, IFC-012).

One contract for one verb. Where a verb applies both to a Resource and to other
objects, the same contract is included in the capability of a Pool and in the capability of
`management`, and ACC-033 says which target authorizes a request from the object it names. A
request through a Conduit to the other target reports refused.

An object is set up by one invocation of `set-up.v1` and retired by one of `retire.v1`,
requested of the target ACC-033 names, with the object as an input. The controller implements
both, and neither is selected in an `implementation` map (LIF-042). What a setup does is
LIF-044: it opens the object's declared Conduits, or for a Pool sets up the Resources of its
entries (CON-004, POOL-013); then it asks for the object's run (INST-001) and connects to
each `remote` item (IFC-041); then it dispatches the setup hook (LIF-045). A setup that succeeds
names in `objects` each nested object of its first part, each entry Resource's declared
Conduits among them, with its lifecycle state and revision. Where the request's target holds
a core release from before this change, its contract declares no outputs and the result gives
no `objects` until that object is replaced onto a release whose contract declares them. What a
retirement does is LIF-043: the retire hook (LIF-046), then the stop of the run (INST-002). A
Conduit is set up by `open.v1` and retired by `close.v1`.

### The management verbs

| Operation | Included in | `revision` input | `deduplicates` | Reserved to `root` | Promise |
| --- | --- | --- | --- | --- | --- |
| `register.v1` | `object-management.v1`, `pool-management.v1`, `fleet-management.v1` | — | yes | — | SUB-006, ACC-033, PKG-006, MAN-015, MAN-018, SEC-024 |
| `replace.v1` | `object-management.v1` | required | yes | — | SUB-009, SUB-008, PKG-006, MAN-015, MAN-016 |
| `unregister.v1` | `object-management.v1` | required | yes | — | LIF-012, LIF-017, LIF-036, LIF-037 |
| `inspect.v1` | `object-management.v1`, `pool-management.v1`, `fleet-management.v1` | — | — | — | LIF-013, LIF-037 |
| `set-up.v1` | `object-management.v1`, `pool-management.v1`, `fleet-management.v1` | — | no | — | LIF-003, LIF-044, LIF-037 |
| `retire.v1` | `object-management.v1`, `pool-management.v1`, `fleet-management.v1` | — | no | — | LIF-005, LIF-043, LIF-037 |
| `reconcile.v1` | `object-management.v1`, `pool-management.v1`, `fleet-management.v1`, `access-control.v1` | — | yes | — | OPS-014, ACC-033, LIF-028, REV-010 |
| `register-replacement.v1` | `object-management.v1`, `pool-management.v1` | — | yes | — | LIF-009, POOL-003 |
| `install.v1` | `object-management.v1` | — | yes | — | ACC-033, OPS-019, PRV-017 |
| `declare-lost.v1` | `object-management.v1` | — | yes | yes | MCH-007, ACC-032 |
| `purge.v1` | `object-management.v1` | — | yes | yes | REC-004 |
| `retire-with-resources.v1` | `pool-management.v1` | — | no | — | LIF-021 |
| `open.v1` | `access-control.v1` | — | yes | — | ACC-006 |
| `close.v1` | `access-control.v1` | — | yes | — | ACC-012 |
| `list.v1` | `object-management.v1`, `pool-management.v1`, `fleet-management.v1` | — | — | — | OPS-036, ACC-033 |
| `retire-with-agents.v1` | `fleet-management.v1` | — | no | — | LIF-021 |
| `lift.v1` | `access-control.v1` | — | yes | — | ACC-053 |
| `request-access.v1` | `access-control.v1` | — | yes | — | ACC-058 |
| `withdraw-access-request.v1` | `access-control.v1` | — | yes | — | ACC-058 |
| `answer.v1` | `object-management.v1`, `pool-management.v1`, `fleet-management.v1` | — | yes | — | PND-009, ACC-033 |
| `sign-in.v1` | `pool-management.v1`, `fleet-management.v1` | — | no | — | LGN-004, LGN-005, IFC-049 |
| `enroll-machine.v1` | No active capability; binding staged for 049a | — | no | yes | MCH-013, ACC-032, IFC-049 |
| `admit-machine.v1` | No active capability; binding staged for 049a | — | no | yes | MCH-017, MCH-018, ACC-032 |
| `refuse-machine.v1` | No active capability; binding staged for 049a | — | no | yes | ENR-008, ENR-012, ACC-032 |
| `admit-client.v1` | `object-management.v1` | — | yes | yes | CLT-001, CLT-002, ACC-032 |
| `remove-client.v1` | `object-management.v1` | — | yes | yes | CLT-003, ACC-032 |

### The hooks, and the operations of providers

| Operation | Included in | Invoked by | Promise |
| --- | --- | --- | --- |
| `setup-hook.v1` | No capability: a template selects it | The controller, as the last part of a setup, through no Conduit | LIF-045, OPS-028 |
| `retire-hook.v1` | No capability: a template selects it | The controller, within a retirement, before the stop | LIF-046, OPS-028 |
| `sign-in-hook.v1` | No capability: required by a signIn Type | The controller, as a part of sign-in or setup | LGN-001, LGN-005 |
| `model-account-hook.v1` | No capability: required by a signIn Type | The controller, as a part of sign-in or setup | LGN-001, LGN-005 |
| `sign-out-hook.v1` | No capability: required by a signIn Type | The controller, as a part of sign-in or setup | LGN-001, LGN-005 |
| `guard-hook.v1` | No capability: required by a Type stating `signIn` and `guard` | The controller alone, as its own invocation of a login Resource, through no Conduit, for a call that waits under LGN-006 | LGN-002, LGN-010, LGN-006 |
| `run.v1` | `runtime-provider.v1` | The controller, by a provider call | INST-001, SEC-025, INST-003, IFC-057, IFC-059, IFC-060 |
| `run.v2` | No capability: required by a runtime provider's type | The controller, by a provider call | CTR-016, INST-001, INST-004 |
| `stop.v1` | `runtime-provider.v1` | The controller, by a provider call | INST-002, INST-005, INST-008, LIF-036 |
| `inspect-run.v1` | `runtime-provider.v1` | The controller, by a provider call | PRV-009, INST-008, IFC-060, IFC-017 |
| `list-machines.v1` | `machine-provider.v1` | The controller, by a provider call | MCH-021 |
| `place.v1` | `machine-provider.v1` | The controller, by a provider call | PRV-015 |
| `enroll.v1` | No active capability; binding staged for 049b | The controller, by provider call within root's enrollment | ENR-002, IFC-055 |
| `accept-machine.v1` | No active capability; binding staged for 049b | The controller, by provider call within root's admission | MCH-018, IFC-055 |
| `remove-machine.v1` | No active capability; binding staged for 049b | The controller, by provider call within root's refusal | ENR-008, ENR-012, IFC-055 |
| `fetch-package.v1` | `package-source.v1` | The controller, by a provider call | PRV-017 |
| `get-secret.v1` | `secret.v1` | The controller's reads alone, which are requests through the object's own Conduit | SEC-005 to SEC-007, SEC-010, SEC-023, INST-007 |

No Operation contract states a default implementation (CTR-002), and `controller` implements none
of these sixteen (MAN-012, SEC-020): a template selects an implementation for each that it needs,
or its type's default does (TPL-004). A provider call is not a request: no Conduit permits it, no access
decision is made for it, and it is recorded (IFC-055). So no Conduit lists an operation of
`runtime-provider.v1`, `machine-provider.v1` or `package-source.v1` (CON-034). A Conduit may
list `get-secret.v1`, and only the root Interface opens one, for a Resource or an Agent
(SEC-008); no actor's request for it is dispatched and no tool is presented for it (SEC-007,
IFC-012). None of the provider operations, nor `get-secret.v1`, states an `effect`, apart
from run.v1, run.v2, stop.v1 and the three enrollment provider operations (ENR-002, MCH-018,
ENR-008).

### How to read the columns

- **`revision` input.** A request's `arguments` are exactly the operation's inputs (IFC-001), so
  an operation that changes a stored object takes the object's current revision as an input.
  One that names a revision that is not current reports conflict (REV-002), and one that names
  none reports invalid (REV-011). A revision is an opaque string, compared only for equality
  (REV-001). Setting up, retiring, retiring a Pool together with its Resources, opening and
  closing name no revision and advance none: they change an object's lifecycle state, not
  its definition or configuration (REV-012). `replace.v1` returns the template's revision
  after the request in the output `revision`, which is the one it had where the request
  changed nothing (SUB-009); `register.v1` and `register-replacement.v1` give each object
  they made its revision beside its ID (REV-001).
- **Controls.** The core package has none. A control of another package states `changes`, a
  map from the name of an input to the JSON Pointer, into the configuration, of the setting
  that input sets, in which no two pointers are equal and none lies inside another, compared
  as reference tokens, the empty pointer lying over every other; its `inputSchema` lists
  `revision` under `required`, beside any other input, which may still be left out (REV-006);
  and it declares no output `settings` (CTR-006). The tool presented for it lists `revision`
  alone as required, and shows each input that the target's template narrows with both
  schemas (IFC-033). It applies exactly the values it is sent or fails, and the controller checks
  them against the type's schema before it dispatches (REV-007, REV-015).
- **Reconciling.** `reconcile.v1` is in the capability of `management`, of a Pool, of a Fleet and of
  `access`, and in no other. A management verb is every operation of the first table
  (CON-024). An invocation of one is reconciled through the target that authorized the request
  being reconciled, by an open Conduit to that target that lists `reconcile.v1`. Any other
  invocation, of a control, of a hook or of any other operation, is reconciled through the
  target that manages the object it was dispatched to: the Pool that owns it where it is a
  Resource, its owning Fleet where it is an Agent, and `management` where it is an Interface, Pool or Fleet (ACC-033, OPS-014).
  Where a Pool is retired, two of the requests that the Pool would have authorized are
  authorized against `management` in its place: inspecting a Resource the Pool owns, and
  reconciling an invocation. Where the object of an invocation no longer exists, the
  invocation is reconciled through `management`, and the reconciliation records the outcome
  and stores nothing (ACC-033). Recording that an unknown setup or open occurred records the
  outcome alone: a further setup makes the object ready, and `open.v1` sent again opens the
  Conduit. Recording that a retirement or a close occurred confirms the shutdown, and the
  object is removed (LIF-028, LIF-035). An actor tells whether a run is running from
  the object's condition `Running` (PRV-009). A control's stored configuration and
  revision are unchanged, and its settings stay reported unknown (REV-009, REV-010).
  A request with `occurred: false` reports invalid (OPS-014). A request with
  `occurred: true` that names an invocation whose outcome is not unknown reports conflict
  (OPS-030). A consumer learns the ID that names the invocation from the
  `io.github.shrav-k.conduit/invocation` of its result, or of a repeat of its request (IFC-025,
  OPS-032, OPS-034), and finds each invocation whose outcome is unknown and that concerns an
  object in `unreconciled` in its status, which no purge shortens (LIF-013).
  A bound limits reconciliation through `access`. Through a Pool, a holder other than root
  reconciles only invocations it sent. Through a Fleet, it reconciles invocations it sent or
  that the Fleet or an Agent the Fleet owns sent; a Fleet is never a sender in this version
  (FLEET-004). Root is exempt only as the consumer of the authorizing Conduit (ACC-055).
- **Defaults.** No input of an operation of the core package states a `default` (CTR-002, OPS-026). An input
  that may be left out is one that `required` does not list. Each input of the requirement
  `bound.v1` states `default: []`, and may be left out for that reason alone (OBJ-015).
- **`deduplicates`.** Declared where the whole effect is a change to what the controller itself
  stores, which the controller recognizes by the idempotency key, so a repeat after an unknown
  outcome can be dispatched as a new attempt (OPS-012). Not declared where the controller dispatches
  other work, as it does for `set-up.v1`, `retire.v1` and `retire-with-resources.v1`.
  `inspect.v1` states no `effect`.
- **Reserved to `root`.** Written `reservedToRoot: true` in the contract (CTR-002). ACC-032
  says what the mark means. An Operation contract of any package or project may carry it
  (CTR-009), and only a capability of its own package or project may list it (CTR-003).
- **How a request names things.** A request that an actor makes on its own behalf names an
  object by a reference and never by an ID, and one that holds the resolved form in its place
  reports invalid (LIF-031). A retired object's name still resolves until the object is
  removed (LIF-007, LIF-035). An invocation is not an object: `reconcile.v1` names it by the ID
  the controller gave it. A request made through a Conduit that lists the operation, and that
  names an object or an invocation that does not exist, reports invalid (OPS-029). So does a
  request for `set-up.v1` or `retire.v1` that names a template or a Conduit (LIF-032).
  `set-up.v1`, `retire.v1`, `inspect.v1`, `unregister.v1`, `open.v1` and `close.v1` take the optional input
  `expectedId`, the ID the actor expects the object it names to have, as Kubernetes's
  `preconditions.uid`: it names nothing and grants nothing, and where the reference resolves to
  an object with another ID, as after a name is given to another object (LIF-035), the request
  reports conflict and changes nothing (LIF-037).
  `register-replacement.v1` names the object that holds a nested instantiation in
  `object`, and the name of the declared Conduit or the entry in `nested` (LIF-009, LIF-033).
- **The resolved form of a reference.** Where a value is a reference, the object stores
  `{kind: <Kind>, id: <ID>}` in its place (OBJ-009, OBJ-021). Every reference schema accepts
  that form, and only the controller writes it. An implementation receives it in its `arguments`,
  in the filters it is sent and in the configuration that every request to it carries
  (IFC-006), and `inspect.v1` shows it under `declared`. An onward request may therefore hold
  it in an input of an operation of the core package, because the controller handed it to the object that sends
  it; a request that an actor makes on its own behalf may not (LIF-031).
- **Diagnostics.** `register.v1`, `replace.v1`, `register-replacement.v1` and `install.v1`
  declare the output `diagnostics`, for the diagnostics that did not prevent the request. What
  a request that is not dispatched says beyond its reason, it says in `diagnostics` in the
  `structuredContent` of its result, whether or not the operation declares an output of that
  name, and every reason carries there an error diagnostic whose
  `ruleId` is the ID of the promise that decided it (IFC-025). A diagnostic is SARIF 2.1.0's
  `result`, reduced (`diagnostic.v1`). A rejected registration carries them so (OBJ-023), and a
  request to retire a Pool whose Resources are in the way names those Resources so (LIF-020),
  though `retire.v1` declares no output. A request that is not permitted carries ACC-056's refusal explanation. If its access decision cannot be made, it carries one ACC-037 diagnostic naming no object (OPS-023, IFC-050). A request to install that installs
  nothing reports invalid, unavailable or conflict as PKG-023 to PKG-025 and PKG-029 state.
- **Retiring and removing.** A request to retire an object whose shutdown is not confirmed
  is a further retirement (LIF-026). Once the shutdown of an object is confirmed it is
  removed, with no request, and its records are kept (LIF-035, LIF-019): a request that names
  it afterwards reports invalid (OPS-029). `unregister.v1` removes a template (LIF-012), or a
  retired object (LIF-017), and for such an object asks once more for the stop of its run
  (LIF-036). The Conduits of which a retired object is the target are closed at once. Those
  of which it is the consumer are closed once its shutdown is confirmed or it is unregistered,
  and until then permit only the requests of its retirement (CON-008, ACC-039).
  `retire-with-resources.v1` retires the Resources in the reverse of the order of setup; where
  one cannot be retired, only those that the order puts after it wait, every other one is
  retired and the Pool is not, so a repeat finishes (LIF-021). It declares no output, because
  a result whose outcome is failed holds none (IFC-025).
- **Installing.** A package is installed only by `install.v1`. A registration installs none
  of the packages its manifest lists, and one whose manifest lists a package that is not
  installed at that version and digest is rejected (PKG-006); so is an installation whose
  manifest does (PKG-028). `fetch` is a URI reference with no user information (MAN-006). The
  controller fetches `https:` and `file:` URLs itself, and a package-source provider that claims
  another scheme fetches it with `fetch-package.v1` (NAM-012, PRV-017). A request for an address
  and version that is already installed is decided from what is installed, and fetches nothing
  (PKG-025, PKG-027); requests to install one address and version are decided one at a time,
  each from what is installed once earlier requests have ended (PKG-032).
  One whose `fetch` is a relative reference reports invalid, because a request has no directory
  (PKG-023).
- **Bounds.** Each item of the argument `operations` of `bound.v1` is a qualified reference,
  which reaches a contract of an installed package or of a submitted project, named
  `address#name` with the address its manifest states (ACC-029, SUB-008, MAN-015). It is
  compared as a name, so it covers the operation of that name in every submission at that
  address, and in a package installed there once no submission at it is held (PKG-029). The
  controller applies a bound itself and never sends it, as it does the shared-host requirement
  (CTR-005, CON-018). A right to open trusts its consumer with every operation the bound names
  on every target it covers (ACC-030).
- No operation of the core package starts model work (IMP-002), so none carries `startsModelWork`. No
  operation arranges, through the controller, work that outlasts its invocation, and no contract
  carries a mark for it (ACC-019, CTR-002).
- Every management verb is implemented by the controller as a rule: `controller` lists it in
  conduit.yaml, no Operation contract states a default implementation (CTR-002), and no
  template or type selects one for it (TPL-003, TPL-004). The controller performs it; no process is
  started and no request crosses the implementation interface.

## Results and Conduit's keys

A result that the controller gives a consumer has `isError` true where the request ended with a reason
or its outcome is failed or unknown, and in no other case. Any other result holds the declared
outputs in `structuredContent`, which conforms to the tool's `outputSchema`. Where the operation
declares no outputs, the tool has no `outputSchema` and a successful result has no
`structuredContent`, preserving plain content (IFC-025, IFC-033). A result whose outcome is
succeeded holds its outputs even where the Conduit through which its invocation was dispatched was
closed before it ended (ACC-034). A repeat of an invocation that has not ended reports conflict, and
its result holds the controller's ID for the invocation (OPS-032); so does a repeat of one that
succeeded, of an operation that declares outputs, where the controller does not keep its outputs, and
the `ruleId` of the error diagnostic tells the two apart (OPS-034). A caller that lost a result
repeats its request with the same idempotency key (OPS-009). Where a filter applies to a repeat of
an invocation that succeeded, the stored outputs are not given: an operation that states no
`effect`, is not a control and starts no model work is dispatched again as a new attempt, so that
its filters decide afresh; any other reports conflict where it declares outputs or is plain
(OPS-034), and is answered from its outcome where it declares none and is not plain (OPS-009).
A repeat that is not dispatched is
judged by no filter. A Conduit applies no filter where the controller implements an operation it lists
(CON-022), and a request for an operation of the core package that carries one reports unavailable
(MAN-012). A request through a Conduit that has been closed reports refused, and one that names the
closed Conduit itself reports invalid (ACC-011, OPS-029). A call that names a tool the controller does
not present is answered as the protocol prescribes for an unknown tool at the revision in use. At
the baseline revision that is no tool result: the controller returns the protocol's error for invalid
parameters, code -32602, whose `data` holds `io.github.shrav-k.conduit/reason` with the value
refused, or invalid where the call names the tool that an open Conduit would give a control that its
target does not have, where the target holds the control's contract (TPL-013). At a revision at
which a tool result answers it, that result carries the reason as any other does (IFC-012, IFC-025).
A request that the protocol has a server reject with an error of its own is answered with that error
and no tool result (IFC-036).

A result's `_meta` holds `io.github.shrav-k.conduit/outcome` where the request has an outcome,
and `io.github.shrav-k.conduit/reason` where it ended with a reason, with
`io.github.shrav-k.conduit/restriction` where a restriction is why; a result that has an
outcome, or that answers a repeat under OPS-032 or OPS-034, holds
`io.github.shrav-k.conduit/invocation`, the ID that `reconcile.v1` takes (IFC-025). No operation
of the core package declares any key of `_meta` as an output, because `_meta` is not part of an
operation's outputs.

Conduit's keys travel as Conduit's extension of the protocol,
`io.github.shrav-k.conduit/implementation-interface`, at its revision `v0`, which the controller
declares on each request to an implementation that carries them and on each provider call to a
provider's implementation item, once the implementation's discovery result lists the extension:
where it does not, the request or the call is not dispatched and reports unavailable (IFC-037).
The controller's own server lists the extension in its discovery result, and a request to the controller
that carries any of Conduit's keys and does not declare it reports invalid (IFC-036). Their
`_meta` keys are those of IFC-006: `object`, `operation`, `invocation`, `caller`,
`filters`, `config`, which is the object's configuration, and `revision`, its revision,
with `idempotencyKey` and `conduit` where they apply, each under the prefix
`io.github.shrav-k.conduit/`. Every request the controller sends has a caller. `serving` is not one
of them: it is a key of an onward request that an object sends to the controller (IFC-020), and
the controller does not send it on. A contract of a package, or of a submitted project, is named on
the wire by its qualified reference, and a submitted project's is `address#name` with the
address its manifest states (SUB-008). A provider call carries the keys that IFC-055 names.

To a run's `url`, and to an item reached by `remote` that is not `plain`, the controller sends
nothing, `server/discover` among it, until the server's side has proved who it is, and it
presents on every HTTP request the proof of an enforcement point: to such a `remote` item, only
at an `https` URL, by mutual TLS or by the protocol's own authorization, which no such item may
also name among its `headers` (IFC-017, IFC-041, IFC-043, IFC-059, IFC-060); such an item
stands at an `https` URL, which `implementation-item.v1` states (IFC-044). The controller's own
address at an `https` URL always accepts a token as the protocol's authorization, whichever
machine the request comes from (IFC-042).

`inspect.v1` returns `id`, `revision`, `packages`, `declared`, `status` and `records`, plus
`inventory` for objects other than Conduits, opening `provenance` for Conduits,
`inventory.scope` for Interfaces and Agents, `inventory.administrators` for Pools (LIF-013,
ACC-044), and `values` for an object that a `values` entry filled and whose source map
still has entries (TPL-113). `inventory.ownTools` is present for every Agent: whether its
Type states `toolsDirectory`, its pointer and whether a directory is named, with the
directory and `enforcement: neither` when it is. The reach is neither enforced nor mediated
in this version, whatever the runtime provider. A `consumes` entry for an open Conduit
targeting an Agent and listing an operation marked `startsModelWork: true` carries the
target's `ownTools` as `targetOwnTools`, for every consumer including root: one hop of own
tools reach, disclosing only that configuration value and pointer (CTR-014, LIF-013). The
`core` status also holds `trustDomain` (FST-007). An Interface's status holds `clients`
(CLT-001). `packages` is a list of each package the object refers to, directly or through a
contract of its submitted project that it reaches (NAM-022). A package's item has `address`,
`version` and `digest`; the core package's item has no `digest`; and the item of a submitted
project has `address`, the digest that identifies the contracts of that submission and
`version` where its manifest states one, and `documents`, the kind, name and digest of each
of that submission's contract documents, taken as SUB-008 takes the submission's (NAM-009,
PKG-005, SUB-008). `implementations`, for a template or an object, other than a Conduit, a
Conduit template or a first-start object, gives for each operation with a selected
implementation its qualified reference as `selection`, the item of `packages` that holds it,
without its `documents`, as `package` and, but for the controller, the item as the object holds
it, a relative program resolved, as `item` (TPL-004, NAM-009). `inspect.v1` withholds the
literals of inputs marked `isSecret: true` and omits `implementations` and `documents` from
shared records (REC-002). `declared` shows each reference in its resolved form, `{kind,
id}`. For an open Conduit it shows, under each requirement the Conduit applies, the
implementation that applies it, named by its qualified reference; for a requirement of the
core package that is `github.com/shrav-k/conduit/core#controller` (ACC-038). The status holds
the lifecycle state, the shutdown of a retired object (LIF-014, LIF-024) and `conditions`,
each in the shape of Kubernetes `metav1.Condition`, `condition.v1` (LIF-011, OBS-002,
OBS-003), among them the condition `Running` of an object whose item is run (PRV-009), and
`unreconciled`, the controller's ID for each invocation whose outcome is unknown and that was
dispatched to the object or names it (LIF-013). `settings` holds each setting a control
left unknown, by its JSON Pointer, with the control and the invocation, until a later
control settles it (REV-009, REV-010). The status of a node holds its fixed labels and, for
an admitted node, the provider/machine/hostname triple and enrollment (PLC-008, PLC-026,
ENR-010). `records` is a list of `record.v1`, each a CloudEvent whose `data` holds the
fields of a record (REC-002).

## Providers

A provider is a Resource whose type offers one of the four provider capabilities, and no other
of them (CTR-016): `runtime-provider.v1` runs an object's implementation item, stops it and
reports its state; `machine-provider.v1` reports the machines, their labels and their states,
and places objects; `package-source.v1` fetches archives for the URL schemes it claims; and
`secret.v1`, which the type of a secret Resource offers, gives the value of the secret
that the Resource's locator names. The user picks one by registering a
Resource of its type. An Agent or a Resource names the runtime provider that runs it in its
standard argument `runtime` (PRV-006); the machine provider and the package-source providers
are owned by `core`, at most one machine provider and one package-source provider for each
scheme (PRV-013). A package-source provider claims the schemes it was made with for its whole
life, because its type lists no control whose `changes` reaches `/schemes` (PRV-016): a
provider that is to claim other schemes is a new object, which PRV-013 admits as it admits
any. The controller's own runner, its own machine provider and its own `https:` and
`file:` fetching serve where no provider of a kind does (MCH-020); they are part of the controller
and are not selected as an implementation, so `controller` states none of them. A runtime provider
runs an item on the machine that `run.v1` gives in `machine`, or ends the run failed, so the
controller's own runner runs only objects placed on `local` (INST-004). A runtime provider asked
for an ID whose run may still be running, including one being started or restarted, starts
none: it succeeds with the running run's current `url`, or ends unknown where it cannot tell
(INST-004). A call that starts no run delivers and keeps none of its `secrets` or `identity`;
the existing run keeps the identity and certificate it received when it started (SEC-025,
IFC-057, IFC-060). A stop succeeds only once no process of a run of the ID still runs in the
unit by which the provider stops it and no run is being started, and prevents any start or
restart until `run.v1` or `run.v2` next asks (INST-010). A provider's contract
may promise to carry out every stop it still owes on a machine before starting any run there:
a start that finds an owed stop fails, naming it, and may be retried once that stop is carried
out (INST-004, INST-005). An object that has
an item that is run and names no `runtime` is placed only on the machine the controller runs on,
whose `kubernetes.io/hostname` its label selector then also holds (MCH-004). A runtime provider, the
machine provider and a package-source provider run on the controller's own runner, on `local`
(MCH-019). The controller asks no runtime provider other than its own runner to run a `command` item
whose program is a relative path, except for a package's item that states `platforms`, which
another runtime provider runs through `run.v2` (INST-001). Its own runner passes a process
the variables `HOME`, `LOGNAME`, `PATH`, `SHELL`, `TERM` and `USER` of the controller's environment
or, on an operating system on which a process needs others in their place, such as Windows,
those that DL16 names, each only where its value does not begin with `()`; the further variables that a
list set on the runner names; and what the item binds or `identity` gives, which wins; and
nothing else of the controller's environment (INST-006). A runtime provider is given, in `run.v1`'s
`identity`, what the run needs to reach the controller and prove which object it is, under names
fixed for every controller: the variables `CONDUIT_URL`, the controller's address, and
`CONDUIT_IDENTITY_DIR`, a directory, and in that directory the files `ca.crt` and `jwks.json`,
the trust bundle, `controller-id`, the controller's credential ID, `token`, a token in the form of a
JWT-SVID, and, where the forms of proof of DL13 need them or a gate stands before the run,
`tls.crt` and `tls.key`, a certificate in the form of an X509-SVID and its private key
(IFC-057).
It carries them, and the run's secrets, to the run's machine only over a connection that
authenticates that machine and keeps them confidential, which its contract names, and keeps
them as it keeps a secret's value (SEC-025, IFC-057); the controller's own runner delivers them in
the same way. A credential lasts as long as its object, and nothing renews it in this version
(DL13). No template selects an item that binds either variable in its `environment` (MAN-018).
The server of every run that a runtime provider makes stands behind its gate, which admits a
request only with the proof of an enforcement point, in this version the controller, and keeps
everything else on the run's machine from the server; the controller sends nothing to the run's
`url`, or to the latest one that `inspect-run.v1` reported, until what answers there has proved
by TLS, with the run's certificate, that it serves the object (IFC-059, IFC-060, IFC-017).
The controller's own runner reaches its process over stdio, and no gate stands before it.
`stop.v1` and `inspect-run.v1` are given the run's machine as `run.v1` is, so that a provider
that keeps no state of its own finds the run (INST-008). What a runtime provider does with a
stop that it cannot carry out now, such as carry it out once it can, its contract states, with
where it keeps that stop meanwhile, which neither a restart of the controller nor the provider's
own retirement loses (INST-005), and the controller asks for the stop once more when an actor
unregisters a retired object (LIF-036). The servers of the runtime, machine and
package-source providers run on the controller's own runner, so they end when the controller does, or
the part of it that holds them; once it has restarted, or that part has stopped, the controller
runs each again without waiting for a call, reading its secrets for the caller of the setup that
last asked for its run, and so it does every other Resource that its own runner ran (INST-007). A
provider call declares Conduit's extension (IFC-055, IFC-037), so no plain implementation
implements an operation of `runtime-provider.v1`, `machine-provider.v1` or `package-source.v1`
(PKG-020).

A secret Resource's type is its store's own Type, whose schema is the form of the locator, which
lists no control (SEC-005) and which offers no other capability (SEC-022). A place that
`secret-reference.v1` governs holds a reference to a secret Resource and never the secret itself
(SEC-001, SEC-002). The controller reads a secret for an object before each run it asks for, and
before each channel to a `remote` item whose headers carry one, through that object's own
open Conduit to the secret Resource, and passes the value in the run's `secrets` or
sends it as the header (SEC-010, SEC-011, SEC-013); it keeps no copy and puts the value nowhere
else (SEC-017, SEC-018). Where the controller has lost a channel's values, as when it restarts,
it reads again each secret Resource that the setup which made the channel read, for that
setup's caller, decided by the object's own Conduit and its filters as they stand then
(SEC-023). Where a header that carries a secret, and the value that an implementation of
`get-secret.v1` reached by `remote` returns, may go is SEC-024, with SEC-013, IFC-041 and DL17.

## Pending actions and account hooks

answer.v1 and sign-in.v1 require an Interface acting on its own behalf (PND-009,
LGN-004). Their capability lists do not add them to an Agent's tools. pool-manage has
answer only; fleet-manage has both; view templates and fleet-manage-own have neither.
Root's defaults have both. object-management has answer for subjects inspected there.
Sign-in hooks are required by a Type stating signIn, implemented by its selected client,
and run only as parts for the initiating Interface's caller and filters (LGN-001).

inspect.v1 adds status.pending and list.v1 adds pending for Interfaces at which an action
is raised (PND-002). Codes and fingerprints are never serialized in these views or any
wire message but the evidence read, which gives them only to an admitted client of root;
the controller records them with the answer (PND-017). The URL exchange is IFC-049:
integrity-protected requestState, retries that poll, and URL capability errors -32021. No
completion notification drives a hook.

A Type states literal logins in signIn.logins under LGN-001, exported as sign-in-login.v1.
Their package or submission digest pins them. Client IDs shared with Types held at another
address require root's confirmation at install; registration and replacement report conflict
without confirmation. Installation shows each Type's logins, and inspection shows its object's
Type's logins. REC-002 records the confirmed client IDs and no other install input.
The person may ask for a login with signInLogin, except where the object's sign-in-hook is
a plain hook, one whose implementation is marked `plain` and whose item does not list it under
`keyed`: it gets no name, and the request reports invalid before any part. Fixed-port logins are
serialized (LGN-004).
The URL matches that stated login, and the controller writes the message (IFC-049). Only the
receiving Interface's bound tools/call retry carries signInReturn to the initiating hook,
under PND-013. The return is checked, passed at most once and never kept; polling and the
account check still decide completion. A plain hook and carried: false accept no return.

## First start

At first start (FST-001, FST-002) the controller instantiates five documents, which are written out
as an example in
[spec/schemas/examples/valid/first-start](../schemas/examples/valid/first-start/first-start.yaml).
The example shows what first start makes. The controller is handed no such documents, and a
submission that held them would be rejected (FST-006, OBJ-002):

| Object | Kind | `from` | Notes |
| --- | --- | --- | --- |
| `core` | Pool | `github.com/shrav-k/conduit/core#core` | Of the basic Pool type; owns the nodes, `management`, `access`, and the machine provider and package-source providers |
| `local` | Resource | `github.com/shrav-k/conduit/core#node` | Owned by `core`; its own placement; the node that represents the machine the controller runs on, with an empty configuration and labels fixed at first start (PLC-008, ENR-010, PLC-026) |
| `management` | Resource | `github.com/shrav-k/conduit/core#management` | Owned by `core`, placed on `local` |
| `access` | Resource | `github.com/shrav-k/conduit/core#access` | Owned by `core`, placed on `local` |
| `root` | Interface | `github.com/shrav-k/conduit/core#root` | Declares three Conduits, which are instantiated with it |

The three Conduits of FST-002 are the declared Conduits of the template `root`. Their local names
are `management`, `access` and `core`, so the root Interface's tools are `management.register.v1`,
`access.open.v1` and so on. `root-access` applies no bound, which is what ACC-022 requires.
`management` and `access` are not entries of the `core` Pool's template: an entry's Resource
gets a generated name (OBJ-003), and FST-001 fixes these two names.

The first-start objects are identified by their IDs, and a name is fixed once its object is
made (OBJ-011). No object document is made from the templates `core`, `node`,
`management`, `access` and `root` (FST-006). The controller alone instantiates `node`: for
local at first start, and every other node only on admission, naming it from the
machine's hostname (MCH-018, PLC-026). A node offers no capability and lists no control;
its binding and labels are fixed when made (PLC-008, ENR-010).

## Every export

"Requires" names the promises that need the export to exist. No row says "none".

| Export | Kind | Requires |
| --- | --- | --- |
| `core` | Pool template | FST-001, FST-005 |
| `node` | Resource template | FST-001, FST-005, PLC-008, PLC-026 |
| `value` | Resource template | OBJ-009, ACC-057 |
| `management` | Resource template | FST-001, FST-005 |
| `access` | Resource template | FST-001, FST-005 |
| `root` | Interface template | FST-001, FST-002, FST-005 |
| `root-management` | Conduit template | FST-002, FST-005, ACC-032 |
| `root-access` | Conduit template | FST-002, FST-005, ACC-022 |
| `interface.v1` | Type | TPL-002: the template `root` needs a type; the basic Interface type |
| `pool.v1` | Type | TPL-002: a Pool template needs a type; the basic Pool type, and the type of `core`; CTR-004 |
| `node.v1` | Type | PLC-008, PLC-026 |
| `value.v1` | Type | OBJ-009, TPL-113, ACC-057 |
| `management.v1` | Type | TPL-002, ACC-033 |
| `access.v1` | Type | TPL-002, ACC-006 |
| `object-management.v1` | Capability | OPS-019, ACC-033 |
| `access-control.v1` | Capability | OPS-019, ACC-006, ACC-012, ACC-033 |
| `pool-management.v1` | Capability | OPS-019, ACC-033, ACC-028, CTR-004 |
| `runtime-provider.v1` | Capability | CTR-016, PRV-006, INST-001 |
| `machine-provider.v1` | Capability | CTR-016, PRV-013, MCH-021, PRV-015 |
| `package-source.v1` | Capability | CTR-016, PRV-016, PRV-017 |
| `secret.v1` | Capability | SEC-002, SEC-005, SEC-022, CTR-016 |
| `register.v1` | Operation | OPS-019, ACC-033, SUB-006 |
| `replace.v1` | Operation | SUB-009, SUB-007 |
| `unregister.v1` | Operation | LIF-012, LIF-017, LIF-036, LIF-037 |
| `inspect.v1` | Operation | LIF-013, ACC-033, LIF-037; Agent own tools and one-hop target reach, CTR-014 |
| `set-up.v1` | Operation | OPS-019, ACC-033, LIF-003, LIF-044, LIF-037 |
| `retire.v1` | Operation | OPS-019, ACC-033, LIF-005, LIF-043, LIF-037 |
| `reconcile.v1` | Operation | OPS-014, REV-010 |
| `register-replacement.v1` | Operation | LIF-009, POOL-003 |
| `install.v1` | Operation | OPS-019, ACC-033 |
| `declare-lost.v1` | Operation | MCH-007, ACC-032 |
| `purge.v1` | Operation | REC-004 |
| `retire-with-resources.v1` | Operation | LIF-021 |
| `open.v1` | Operation | ACC-006 |
| `close.v1` | Operation | ACC-012 |
| `setup-hook.v1` | Operation | LIF-045, TPL-003 |
| `retire-hook.v1` | Operation | LIF-046, TPL-003 |
| `run.v1` | Operation | INST-001, SEC-025, IFC-057, IFC-059, IFC-060 |
| `run.v2` | Operation | CTR-016, INST-001, INST-004 |
| `stop.v1` | Operation | INST-002, INST-005, INST-008, LIF-036 |
| `inspect-run.v1` | Operation | PRV-009, INST-008, IFC-017 |
| `list-machines.v1` | Operation | MCH-021 |
| `place.v1` | Operation | PRV-015 |
| `fetch-package.v1` | Operation | PRV-017 |
| `get-secret.v1` | Operation | SEC-005, SEC-006, SEC-010, SEC-023, INST-007 |
| `bound.v1` | Requirement | ACC-029, ACC-030, CON-028 |
| `shared-host.v1` | Requirement | PLC-013, CON-006 |
| `reference.v1` | Schema, a reference schema | OBJ-021, OBJ-006 |
| `interface-reference.v1` | Schema, a reference schema | OBJ-021, OBJ-006 |
| `agent-reference.v1` | Schema, a reference schema | OBJ-021, OBJ-006 |
| `resource-reference.v1` | Schema, a reference schema | OBJ-021, OBJ-006, POOL-005, POOL-014 |
| `pool-reference.v1` | Schema, a reference schema | OBJ-021, OBJ-006, POOL-001 |
| `conduit-reference.v1` | Schema, a reference schema | OBJ-021, OBJ-006 |
| `actor-reference.v1` | Schema, a reference schema | OBJ-021 |
| `consumer-reference.v1` | Schema, a reference schema | OBJ-021, OBJ-013, CON-027 |
| `target-reference.v1` | Schema, a reference schema | OBJ-021, OBJ-013, CON-027 |
| `entry-reference.v1` | Schema, a reference schema | OBJ-021, POOL-005 |
| `pool-entry-reference.v1` | Schema, a reference schema | OBJ-021, POOL-014 |
| `secret-reference.v1` | Schema, a reference schema | OBJ-021, SEC-001, SEC-002 |
| `object.v1` | Schema | OBJ-003, LIF-009: a result names each object made, and says which nested instantiation made a nested one. Its shape is a choice |
| `answer.v1` | Operation | PND-009, MCH-022, ACC-033: dismiss setup, acknowledge notice or keep a machine, as an Interface |
| `sign-in.v1` | Operation | LGN-004, LGN-005, IFC-049: sign in and check the expected account |
| `sign-in-hook.v1` | Operation | LGN-001: begin login, as a part only |
| `model-account-hook.v1` | Operation | LGN-001, LGN-005: report the client account, as a part only |
| `sign-out-hook.v1` | Operation | LGN-001, LGN-005: undo the client sign-in, as a part only |
| `guard-hook.v1` | Operation | LGN-002, LGN-010, LGN-006: answer whether model work may start on a login |
| `pending-action.v1` | Schema | PND-001 to PND-004: action, evidence, expiry and answer |
| `evidence-item.v1` | Schema | PND-004, MCH-016: kind, value, where and proves; fingerprint has 6 to 8 characters |
| `refusal.v1` | Schema | ACC-056: the two disclosure tiers |
| `diagnostic.v1` | Schema | IFC-025, OBJ-008, PKG-006: SARIF 2.1.0's `result`, reduced |
| `condition.v1` | Schema | LIF-011, OBS-002, PRV-009 |
| `record.v1` | Schema | REC-002, LIF-013 |
| `usage.v1` | Schema | LGN-007: what one call's model work used, by client and model |
| `limit-report.v1` | Schema | LGN-008: the usage limits one call's client reported |
| `limit-status.v1` | Schema | LGN-009: the newest usage limits an Agent or login Resource shows |
| `guard-report.v1` | Schema | LGN-010: a login's answer to whether model work may start on it now |
| `guard-hold.v1` | Schema | LGN-006, LGN-010: why a call that starts model work on a guarded login was held, or what warned it |
| `guard-status.v1` | Schema | LGN-010: a login's guard state in a status, or that its calls are not checked |
| `turn-exclusion.v1` | Schema | PND-018: what held an operation that excludes turns, or a turn |
| `name.v1` | Schema of a document's part | OBJ-001, OBJ-022 |
| `export-name.v1` | Schema of a document's part | NAM-004 |
| `contract-name.v1` | Schema of a document's part | CTR-001 |
| `address.v1` | Schema of a document's part | NAM-001 |
| `qualified-reference.v1` | Schema of a document's part | NAM-002 |
| `selection.v1` | Schema of a document's part | NAM-018, NAM-022 |
| `pointer.v1` | Schema of a document's part | OBJ-016 |
| `destination.v1` | Schema of a document's part | OBJ-016, TPL-121, TPL-112 |
| `version.v1` | Schema of a document's part | PKG-001 |
| `digest.v1` | Schema of a document's part | PKG-004 |
| `id.v1` | Schema of a document's part | OBJ-009, IFC-006: an object and an invocation each have an ID. Its type is a choice |
| `revision.v1` | Schema of a document's part | REV-001, REV-011 |
| `labels.v1` | Schema of a document's part | MCH-004, CTR-004, MAN-010, MCH-021 |
| `schema.v1` | Schema of a document's part | CTR-008, SCH-002, SCH-008, SCH-015 |
| `api-version.v1` | Schema of a document's part | OBJ-017 |
| `envelope.v1` | Schema of a document's part | OBJ-017, OBJ-020 |
| `template-metadata.v1` | Schema of a document's part | OBJ-018 |
| `object-metadata.v1` | Schema of a document's part | OBJ-018, OBJ-003 |
| `contract-metadata.v1` | Schema of a document's part | OBJ-018, CTR-001 |
| `template.v1` | Schema of a document | OBJ-012 |
| `template-spec.v1` | Schema of a document's part | TPL-001, TPL-112 |
| `pool-template-spec.v1` | Schema of a document's part | TPL-001, TPL-112, POOL-009 |
| `conduit-template-spec.v1` | Schema of a document's part | CON-016, TPL-112 |
| `template-input.v1` | Schema of a document's part | TPL-121 |
| `implementation-map.v1` | Schema of a document's part | TPL-003 |
| `template-controls.v1` | Schema of a document's part | TPL-010 |
| `object-document.v1` | Schema of a document | OBJ-013, PRV-006 |
| `template-reference.v1` | Schema of a document's part | TPL-125, TPL-102, FST-005 |
| `declared-conduit.v1` | Schema of a document's part | OBJ-014 |
| `pool-entry.v1` | Schema of a document's part | OBJ-014, POOL-009 |
| `value-entries.v1` | Schema of a document's part | TPL-103, OBJ-009 |
| `contract.v1` | Schema of a document | CTR-001 |
| `type-spec.v1` | Schema of a document's part | CTR-004; `signIn`, its logins and its three hooks, LGN-001; Agent `toolsDirectory`, CTR-014; Agent `loginResource` with exactly one required `place` pointer, never beside `signIn`, LGN-001; `guard`, a login's levers and control or an Agent's login Types, LGN-002 |
| `sign-in-login.v1` | Schema of one literal login a Type states | LGN-001 |
| `capability-spec.v1` | Schema of a document's part | CTR-003 |
| `operation-spec.v1` | Schema of a document's part | CTR-002, CTR-006, CTR-009, CTR-012 |
| `requirement-spec.v1` | Schema of a document's part | CTR-005 |
| `applied-requirement.v1` | Schema of a document's part | CON-033, CON-018 |
| `manifest.v1` | Schema of the manifest | NAM-006, NAM-021, PKG-017 to PKG-020, MAN-003 to MAN-012 |
| `implementation-item.v1` | Schema of the manifest's part | PKG-019, PKG-020, MAN-009, MAN-010, IFC-043, IFC-044 |
| `server-package.v1` | Schema of the manifest's part | MAN-010, PKG-019 |
| `server-remote.v1` | Schema of the manifest's part | MAN-010, IFC-041 |
| `document.v1` | Schema of a document | OBJ-020, SUB-005 |
| `sectioned.v1` | Schema, sectioned documents | SCT-001, SCT-003 |
| `sectioned-templates.v1` | Schema, sectioned documents | SCT-001, SCT-003 |
| `sectioned-interface.v1` | Schema, sectioned documents | SCT-001, SCT-003 |
| `sectioned-agent.v1` | Schema, sectioned documents | SCT-001, SCT-003 |
| `sectioned-resource.v1` | Schema, sectioned documents | SCT-001, SCT-003 |
| `sectioned-pool.v1` | Schema, sectioned documents | SCT-001, SCT-003 |
| `sectioned-conduit.v1` | Schema, sectioned documents | SCT-001, SCT-003 |
| `consumes-item.v1` | Schema, sectioned documents | SCT-001, SCT-003 |
| `sectioned-operator.v1` | Schema, sectioned documents | SCT-001, SCT-003 |
| `fleet-management.v1` | Capability | FLEET-001, FLEET-004, ACC-033, OPS-019 |
| `provenance.v1` | Schema | ACC-044, REC-004 |
| `tombstone.v1` | Schema | LIF-040, LIF-041, ACC-053, PLC-024 |
| `inventory.v1` | Schema | LIF-013, ACC-044, LIF-040; `ownTools` and `targetOwnTools`, CTR-014 |
| `trust-domain.v1` | Schema | FST-007 |
| `list.v1` | Operation | OPS-036, ACC-033, LIF-040 |
| `lift.v1` | Operation | ACC-053, LIF-040 |
| `request-access.v1` | Operation | ACC-058 |
| `withdraw-access-request.v1` | Operation | ACC-058 |
| `access-request` | Conduit template | ACC-058 |
| `retire-with-agents.v1` | Operation | LIF-020, LIF-021, REV-014 |
| `root-pool` | Conduit template | FLEET-005, ACC-024 |
| `pool-manage` | Conduit template | LIF-013, ACC-033, ACC-055 |
| `pool-view` | Conduit template | LIF-013, ACC-033 |
| `fleet-manage` | Conduit template | LIF-013, ACC-033, ACC-055 |
| `fleet-manage-own` | Conduit template | LIF-013, ACC-033, ACC-055 |
| `fleet-view` | Conduit template | LIF-013, ACC-033 |
| `retire-pool` | Conduit template | LIF-021 |
| `fleet.v1` | Type | FLEET-001, FLEET-004 |
| `fleet` | Fleet template | FLEET-001 |
| `pool` | Pool template | SCT-017 |
| `root-fleet` | Conduit template | FLEET-005, ACC-024 |
| `retire-fleet` | Conduit template | LIF-021 |
| `fleet-reference.v1` | Schema, a reference schema | FLEET-002, OBJ-006, OBJ-021 |
| `enroll-machine.v1` | Operation | MCH-013, IFC-049: open enrollment and return its two IDs |
| `admit-machine.v1` | Operation | MCH-017, MCH-018: compare the fingerprint and admit |
| `refuse-machine.v1` | Operation | ENR-008, ENR-012: refuse or remove a machine |
| `enroll.v1` | Operation | ENR-002: provider join action and declared evidence kinds |
| `accept-machine.v1` | Operation | MCH-018: accept the pending machine at its provider |
| `remove-machine.v1` | Operation | ENR-008: remove the machine at its provider |
| `admit-client.v1` | Operation | CLT-001, CLT-002: admit a client and write its token file |
| `remove-client.v1` | Operation | CLT-003: remove a client and delete its token file |
| `controller` | Implementation | TPL-004 (the controller implements every operation it lists, with no selection), TPL-003 (no template or type selects one of them), MAN-012 (it states none of `command`, `package` and `remote` and no `supports`) |

## What this package does not settle

- The full shape of an inspection result. `inspect.v1` fixes the names of its outputs, the
  shape of `packages`, the lifecycle state that every status carries, the shutdown that the
  status of a retired object carries, that its conditions are `condition.v1` and that its
  records are `record.v1`. That `declared` shows each reference as `{kind, id}`, and names under
  each requirement of a Conduit the implementation that applies it, is settled; the keys that
  hold them are not. Not fixed either: where the result of inspecting a Conduit states, for
  each restriction, enforced or mediated (INST-011); the key that holds a node's labels in
  its status (PLC-026); how the
  status names a setup and its outcome, what retired an object and which event closed a
  Conduit (LIF-004, LIF-005, CON-008, CON-011); where an object's `from` is reported
  (FST-005); and how a gap in the records is shown (REC-006). These are settled with the
  conformance vectors: what a vector compares fixes the shape.
- How a diagnostic names a document or an object beyond the JSON Pointer of its logical
  location, and the `source` and `type` of a record's CloudEvent: a controller names them.
- What the controller puts in `run.v1`'s `identity` beyond the names that
  [spec/names.yaml](../names.yaml) fixes: whether it gives `tls.crt` and `tls.key` to a run on
  its own runner, under the forms of proof the controller offers, the ID by which a credential
  names the object, and where the keys that sign it are held. They belong to the controller's
  mechanism of proof, DL13 of the [implementation-defined list](../implementation-defined.yaml).

No contract of the core package states `records`, and no core type offers a provider
capability or declares a run of its own: the controller's own runner, machine provider and fetching
are part of the controller (MCH-020). `bound.v1` and `shared-host.v1` are applied by the controller
itself and never sent, so no implementation states either in `supports` (CTR-005, CON-022).
