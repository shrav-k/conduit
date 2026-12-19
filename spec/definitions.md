# Definitions

Draft. These are the terms the promises rely on, each with one meaning. The promises govern:
where a row names a promise, that promise states the rule and the row only says what the word
means. The first table gives the core terms in one line each; the section it links holds the
full row of each. The decision records and their reasons are listed in
[Where the reasons are](README.md#where-the-reasons-are).

`serving` and `unreconciled` are working names.

## Core terms

| Term | In one line | Full row |
| --- | --- | --- |
| controller | The controller decides changes to system objects and keeps global limits and records (ACC-002). | [Resolving and registration](#resolving-and-registration) |
| document | One framed template, object or contract, or a sectioned document expanded into frames (OBJ-012, SCT-001). | [Objects and documents](#objects-and-documents) |
| project | The documents and manifest submitted together (MAN-001, SUB-010). | [Objects and documents](#objects-and-documents) |
| Fleet | Owner of Agents and Hooks for one body of work (FLEET-001). | [Objects and documents](#objects-and-documents) |
| family | The kind of a template or object. Only a Hook has no template (OBJ-020, HOOK-001). | [Objects and documents](#objects-and-documents) |
| Interface, Agent | Actors making requests on external decisions and model decisions respectively (CLT-006, FLEET-002). | [Objects and documents](#objects-and-documents) |
| Resource | A shared object owned by one Pool (OBJ-013, POOL-001). | [Objects and documents](#objects-and-documents) |
| Pool | Owner of Resources (POOL-001). | [Objects and documents](#objects-and-documents) |
| Conduit | A grant from one consumer to one target while open. A secret read uses no protocol (CON-001, SEC-009). | [Relationships](#relationships) |
| template, object | A template defines how to make an object. Both have stable IDs and revisions (OBJ-009, REV-001). | [Objects and documents](#objects-and-documents) |
| type | The contract a template selects for its objects (CTR-004). | [Objects and documents](#objects-and-documents) |
| contract | A versioned Type, Capability, Operation, Requirement or Schema document (CTR-001). | [Packages](#packages) |
| capability | A contract listing operations that a Type offers. Access requires a grant (CTR-003, ACC-001). | [Relationships](#relationships) |
| operation | A callable action with inputs and outputs (CTR-002). | [Requests and operations](#requests-and-operations) |
| control | An operation changing configuration against the current revision (CTR-006, REV-003). | [Configuration and change](#configuration-and-change) |
| requirement | A bound the controller applies or a filter the implementation applies (ACC-029, IFC-019). | [Access](#access) |
| filter | A requirement applied by the target implementation (IFC-019). | [Access](#access) |
| bound | A limit on grants through `access` by Pool, target and operation (ACC-029). | [Access](#access) |
| broker | A Resource that narrows access to management operations (ACC-030). | [Access](#access) |
| `management`, `access` | Resources for administration and for controlling grants (ACC-033, ACC-012). | [First start](#first-start) |
| root Interface | The founding Interface, with protected first-start grants and default grants to Pools, Fleets and Machines (FST-002, FLEET-005, CON-036). | [First start](#first-start) |
| register | Store the templates and objects created by a submission (SUB-001). | [Resolving and registration](#resolving-and-registration) |
| set up, retire | For an ordinary object begin or end service by an invocation. For a Conduit use open or close. Admission makes a Machine ready (LIF-003, LIF-032). | [Lifecycle](#lifecycle) |
| request | A call for an operation on one target (ACC-001, OPS-023). | [Requests and operations](#requests-and-operations) |
| invocation | An operation in progress or ended, identified across attempts (OPS-008). | [Requests and operations](#requests-and-operations) |
| outcome, reason | How a request ends. An outcome can be succeeded, failed or unknown. A reason can be refused, invalid, conflict or unavailable (OPS-001, OPS-005, IFC-026). | [How a request ends](#how-a-request-ends) |
| idempotency key, repeat | The key lets a caller repeat a request for the same invocation (OPS-008, OPS-009). | [Requests and operations](#requests-and-operations) |
| reconcile | Record, with what was checked, that the effect of an invocation of unknown outcome occurred (OPS-014). | [Requests and operations](#requests-and-operations) |
| implementation | A program or the controller serving an operation (MAN-012). | [Implementation protocol](#implementation-protocol) |
| plain, `keyed` | A plain server uses the extension only for its listed keyed hooks. Attributed operations receive limited metadata (PKG-020, IFC-007). | [Implementation protocol](#implementation-protocol) |
| tool | An operation presented to a consumer through an open Conduit (IFC-012). | [Implementation protocol](#implementation-protocol) |
| gate | The program beside a non-native Instance that verifies the enforcement point and proves the Instance's identity (IFC-059). | [Implementation protocol](#implementation-protocol) |
| provider | A Resource offering a provider capability, including a secret store (CTR-016, SEC-005). | [Providers](#providers) |
| Machine | An object made at registration and made ready by admission. Its Type determines what it can run (MCH-023, CTR-019). | [Placement](#placement) |
| secret Resource | A placed Resource locating one secret in a store (SEC-005, SEC-006). | [Secrets](#secrets) |
| package | A published manifest and its exports at an address and version (PKG-017, PKG-022). | [Packages](#packages) |
| manifest | The project file giving package pins, exports and implementations (MAN-001, MAN-009). | [Packages](#packages) |
| core package | The built-in contracts and templates, with the controller as their implementation (MAN-012). | [Packages](#packages) |
| record | A description of a request, provider call or other occurrence (REC-001, REC-002). | [Inspection, observation and records](#inspection-observation-and-records) |

## Objects and documents

| Term | Meaning |
| --- | --- |
| family | Interface, Agent, Resource, Pool, Fleet, Conduit, Machine or Hook (OBJ-020). |
| Interface | An actor for outside decisions. Its clients use its Conduits. Its enrolled keys can confirm acts (CLT-006). It has no placement (MCH-003) and cannot be a Conduit target (OBJ-013). |
| steward | The Interface recorded for oversight of another Interface via `management` (CLT-007). |
| Agent | A Fleet member whose model decides its own actions (FLEET-002, MCH-001). |
| Resource | A shared thing owned by one Pool (POOL-001), including a provider (CTR-016). |
| Pool | Owns Resources. It can receive requests but never calls (ACC-028). |
| Fleet | Owns Agents and Hooks for one body of work (FLEET-001). |
| coordinator Agent | Member designated by ID and role to manage the Fleet (FLEET-009). |
| mandate | Duties the coordinator’s role and current grants allow together (FLEET-009). |
| create | Use `create-agent.v1` only for the coordinator’s role path (FLEET-012). |
| Fleet role | Signed terms for Agents made from a pinned template (FLEET-010). |
| worker | An Agent with duty `worker`. Every model start requires CON-039. |
| handler | An Agent with duty `handler`. A Hook may start its turns (HOOK-003). |
| Hook | A Fleet object that calls through its sole Conduit on a recorded event (HOOK-005). |
| declaration | For a Fleet, the checked act that defines a Hook (HOOK-003). |
| allowance | Signed rules and a shared firing budget for a Fleet’s Hooks (HOOK-002). |
| assignment | A named turn Conduit with a count and a last-start deadline (CON-038). |
| project question | An Agent’s elicitation to its Fleet under PND-021 and PND-023. |
| session | An Agent conversation between resets, to which questions and answers belong (PND-021, PND-025). |
| frame, framed document | The explicit document form with `apiVersion` and `kind`. Object documents can omit metadata (OBJ-012, OBJ-013, CTR-001). |
| sectioned document | A map without `kind` that translates to framed documents under SCT-001 to SCT-003. |
| section | A family map in a sectioned document, or `templates` with maps by family (SCT-005, SCT-006, SCT-016, SCT-018). |
| sectioned definition | A named member of an object section. An inline definition makes a template and its object together. It states `type` or, for a Conduit, the protocol and its operations (CON-016, CON-017). A referenced definition states `from` and makes only the object (SCT-006, SCT-016). |
| translation | Expansion of authored sections into framed documents without consulting external state. Diagnostics point back to the authored text (SCT-003, SCT-004, SCT-014). |
| generated name | A name computed rather than written. The short form joins authored keys by the fixed SCT-013 rules, for example `worker--files--t`, and rejects one longer than 63 characters. An unnamed canonical object instead receives a name under OBJ-003 and DL15. |
| `consumes` | An Interface, Agent or Resource definition's map of local names to standalone Conduits it consumes (SCT-007, SCT-008, SEC-009). |
| `operator` | Short form for root's Conduit to an eligible target with that definition's name as local name (SCT-009). |
| `fleet` | A per-file short-form key making the named Fleet and supplying its owner to every Agent object defined in that file (SCT-011). An Agent in another file states its own owner unless that file supplies one. |
| `pool` | A per-file short-form key making the named Pool from the core template `pool` and supplying it as the owner of every Resource object defined in that file that states none (SCT-017). A Resource that states an owner keeps it. |
| `machines` | A sectioned document's section of Machines. Each member N makes Machine N and its template `N--t`; a member holds `type` and may hold `config`, the framed Machine document's standard arguments, `description` and `annotations`, and never `from` (SCT-018, OBJ-029). |
| kind | A framed document’s family or contract kind (OBJ-020). Manifests omit it (MAN-003). |
| object | An identified member of a family, made from a template or a checked Hook declaration (TPL-101, HOOK-004). |
| document | A framed template, object or contract, or a sectioned map translated into frames. YAML and equivalent JSON have the same meaning (SCT-003, SCH-013). |
| project | Documents and their manifest presented together, for example in a directory (MAN-001, SUB-010). |
| published | Distributed as a package archive at an address and version (PKG-017, PKG-022). |
| submission | The documents and manifest considered together for registration (SUB-001, SUB-005, SUB-006). |
| name | A readable lookup for a template or object, fixed once assigned. Reusing a name cannot redirect a resolved reference (OBJ-002, OBJ-010, OBJ-011). |
| type | The Type contract selected by a template. Conduits and Hooks have none (CTR-004). Fleet has only `fleet.v1` (FLEET-001). |
| `protocols` | A Resource Type's map of offered protocols. The Resource holds their facts (CTR-018). |
| offers | A Type lists the capabilities it provides. A caller still needs a grant (CTR-004, ACC-001). |
| casing | How the words this specification defines are written: a key in camelCase, a kind in PascalCase, also where it is written as a value, and a value from a closed list in lowercase words joined by hyphens. A value that an outside standard defines keeps that standard's form (OBJ-019). |
| schema | The shape of valid data, written in JSON Schema 2020-12 as [schema-profile.md](schema-profile.md) narrows it: its applicator vocabulary and its validation vocabulary less `multipleOf`, with the keywords and formats the profile lists (SCH-001, SCH-002). |
| template | A family document without `from` that defines objects (TPL-101, TPL-114). |
| instantiate | Make the object, its declared Conduits and applicable defaults from the template and supplied inputs (TPL-116). |
| nested instantiation | A declared Conduit written inside its consumer's template, without `kind`, `metadata` or `spec` (OBJ-014). |
| nested object | A Conduit made with its consumer. Setup cannot recreate it after closure (CON-002, LIF-008). |
| input | A named parameter declared by a template, an Operation or a Requirement (TPL-121, CTR-002, CTR-005). |
| argument | A supplied input value. A template input can instead take its value from a value Resource (TPL-103, TPL-106). |
| value Resource, `values`, source map | A `value.v1` Resource owned by `core` supplies a value through `values`. The source map identifies its use (ACC-057, OBJ-009). |
| standard argument | A family field on the object document, such as `owner`, `consumer`, `machine` or `host` (OBJ-013, OBJ-029). |
| destination | A place within the template's `spec` that an input fills, named by JSON Pointer (OBJ-016, TPL-112). |
| optional | A template or Requirement input or declared Conduit marked `optional: true`. Defaults, operation schemas and controls have their own omission rules (OBJ-015, REV-006). |
| item | A member of a map or list, such as a named implementation in the manifest (MAN-009). |

Except for a Machine provider's Resource, an Agent or Resource names one Machine for a
Machine map and none for `machine: none` (MCH-001). A Resource can
call only to serve a live invocation (IFC-021). MCP resources, links and templates
belong to the protocol and are distinct from this family.

A Type defines capabilities, controls and any configuration schema (CTR-004). Without
a schema it puts no constraint on configuration. Its record settings default to keeping
neither inputs nor outputs. Agent and Resource Types state placement (CTR-017). Each
Pool offers `pool-management.v1`. Only the core package supplies the Fleet Type.

OBJ-013 gives standard arguments and TPL-125 the template reference. A template has
no lifecycle state (LIF-012). An object has one (LIF-001). A Hook alone comes from a
declaration without a document, template or Type. For the sectioned forms see SCT-005
and SCT-006. For template configuration defaults see TPL-124.

## Resolving and registration

| Term | Meaning |
| --- | --- |
| controller | The part that decides changes to system objects, holds central records and grants leases to machine roles (ACC-002, MCH-031). |
| resolving | Checking documents together against existing state to determine the templates or objects they would make, without running them (SUB-001, SUB-002, OBJ-009). |
| resolve (a reference) | Identify the template, object, contract or implementation a reference denotes in its scope (NAM-002, NAM-003, NAM-022). |
| resolved form (of a reference) | The stored `{kind, id}` of the template or object a reference selected. An onward request may carry it (OBJ-009, LIF-031). |
| diagnostic | An explanation identifying the deciding `ruleId` and the affected location where applicable (IFC-025, SCT-014). |
| rejected | A document that cannot be accepted. One rejection prevents registration of the submission (SUB-003, OBJ-023, OBJ-025). |
| proposal | An immutable request for approval with a revision and deadline (PRP-002, PRP-008). |
| proposed act | The exact `operation`, `targetId` and `arguments` a question may attach (PND-024), distinct from a creation proposal (PRP-001). |
| bundle | The documents and effects covered by one creation decision (PRP-003). |
| sponsor | The Fleet, Pool or root management route for a proposal (ACC-033). |
| register, registration | Publish an accepted submission (SUB-006, PRP-001). |
| replace, replacement | Update one template at its current revision with `replace.v1`. Existing objects keep their resolved definitions (SUB-009, TPL-120). |
| install | Make a pinned package available by qualified reference without registering its exports (NAM-013, PKG-006). |
| exists | An object exists from creation until removal, through retirement and any period of retention. Admission changes an existing Machine's state (MCH-018). A template exists until unregistered (LIF-007, LIF-012, LIF-035). |
| ID | Stable identity assigned to a template or object, Instance or invocation. A provider's `providerId` is separate (OBJ-009, INST-008, INST-017, OPS-008). |
| the controller's credential ID | The identity the credential mechanism assigns to the controller. An Instance receives it in `controller-id` (DL13, IFC-057). |
| reference | A name or `{kind: <Kind>, name: <name>}` under OBJ-006. |
| local reference | A reference that contains neither `#` nor `/`. It resolves only among the templates or objects that exist, and is never looked up in a package (NAM-003). |
| qualified reference | A package or project address followed by `#` and an export name, without a version (NAM-002, NAM-005, SUB-008). |
| `#name` | A document or implementation in the same project or package (NAM-022, NAM-027). |
| reference schema | A core [reference contract](core/references.yaml) marking a place where a reference can resolve. Secret references have narrower rules (OBJ-021, SEC-001). |
| `expectedId` | A precondition on the ID selected by the authorized reference. It grants nothing and selects nothing (LIF-048). |

A reference gives a name alone only where the schema fixes its kind. Write both kind
and name for `consumer`, `target` and short-form `to`. The keys `fleet` and `pool` fix the
kind (OBJ-013, SCT-007, SCT-011, SCT-017). Template references follow TPL-125.
An object stores the resolved form (OBJ-009). Its reference never follows a reused
name (OBJ-010, OBJ-011). Actors acting for themselves use references except for the
scalar IDs listed in LIF-031, including `resourceId` on `purge.v1`. Each selects a subject under
ACC-033. An actor acting for itself cannot supply a resolved map in either form.
An onward request may pass on a resolved reference supplied to it (LIF-031).

For `set-up.v1`, `retire.v1`, `inspect.v1`, `unregister.v1`, `open.v1`, `close.v1` and
`sign-in.v1`, a mismatch after access and validity checks reports conflict without dispatch
(LIF-048, OPS-023). In `lift.v1` the ID addresses a tombstone (ACC-053).

## Placement

| Term | Meaning |
| --- | --- |
| Machine | A registered object with no Pool or Fleet owner and no Instance of its own. First start admits the controller’s Machine. Admission makes a Machine ready (MCH-023, CTR-019). |
| Machine report | A provider reports facts about a Machine. Neither a provider ID nor a report makes or replaces the Machine (MCH-021, INST-017). |
| placement | The object's fixed Machine reference. Both registration and a later start require placement authority (MCH-001, MCH-005, CON-036). |
| unreachable, gone | Availability reports about a Machine. Silence and provider reports alone cannot declare loss or retire an object (MCH-011, LIF-023). |
| same Machine | For a filesystem Conduit both ends must be on the same Machine (PROTO-003). Compare placement, never hostnames. |
| value tied to a Machine | A value such as an absolute path, meaningful only to the object's program or its Machine's provider on that Machine. The controller passes it unchanged (MCH-010). |
| `machine` (on a Type) | An Agent or Resource Type's placement declaration, `none` or a map of supported Machine kinds and applicable platforms (CTR-017). |
| `machine` (on an object) | The standard argument naming the selected Machine where the Type requires one. A Machine provider's Resource names none (MCH-001). |
| `kinds`, `platforms` | Allowed Machine kinds and `os/arch` pairs, matched exactly for placement (CTR-017, MCH-004). |
| Machine kind | What a Machine is, which its Type states under `kind`: `computer`, `container-host`, `vm`, `sandbox`, `printer` or `cloud`. The first four run Instances (CTR-019). It is always written Machine kind, to keep it apart from a document's kind. |
| `isolation` | A fact of a Machine Type whose kind runs Instances: `none`, `container` or `vm` (CTR-019). |
| native | Said of a computer Machine whose Type states `isolation: none` and of each Instance on it (MCH-020). The value stays `none` (CTR-019). |
| placed | Assigned to a Machine, or for a guest to its host. A placed Resource can have no program to run (MCH-001, MCH-024, SEC-005). |
| runs | Executes a selected program in an Instance on the object's Machine (TPL-019, INST-001, INST-013). |
| guest | A Machine with a fixed host, subject to that host's availability (MCH-024, MCH-025). |
| host | The Machine named by a guest's `host` at registration (OBJ-029, MCH-024). |
| isolated | An Instance with container or VM isolation and no reported sharing or outside mounts under INST-011. |
| shared | An Instance with container or VM isolation and a listed neighbor, socket holder or qualifying mount from another Machine (INST-011). |
| neighbor | A workload on the Machine that Conduit did not start (MCH-027). |
| socket holder | A program or class of programs that can reach the Machine's runtime (MCH-027). |

## Ownership

| Term | Meaning |
| --- | --- |
| owner | The fixed Pool of a Resource or Fleet of an Agent or Hook (POOL-001, FLEET-001). |

## First start

| Term | Meaning |
| --- | --- |
| trust domain | The SPIFFE namespace generated at controller initialization and fixed for the store's life. It appears as `core`'s `trustDomain` (FST-007, DL13). |
| epoch | The store generation, initially one. It advances on first start after import from another Machine (FST-007, MCH-029, MCH-036). |
| first start | Explicit initialization of a new store, including protected objects, initial grants, the founding client and root key (CNF-002, FST-001, FST-002). |
| first-start object | A protected object of FST-001, distinct from the Conduits of FST-002 and from root's first admission and enrollment (CNF-002, LIF-034). |
| `core` | The founding Pool that owns `management`, `access` and `store` (FST-001). |
| `management` | The Resource for system administration and registration (ACC-033, ACC-057). |
| `access` | The Resource whose operations open and close Conduits, lift tombstones, and take an Agent's asks (ACC-006, ACC-012, ACC-053, ACC-058). Its capability is `access-control.v1`. |
| root Interface | The Interface `root` with protected first-start grants (FST-002), defaults to Pools, Fleets and Machines (FLEET-005, CON-036), and the reserved operations of ACC-032. Only root can register or open its grants (ACC-054). ACC-024 governs closing them. |
| reserved to the root Interface | Marked `reservedToRoot: true`. Only root's Conduits can list the operation and only root can request it on its own behalf (ACC-032, CTR-009). |

Registering into an existing Pool or Fleet requires that owner as well as `management`.
Only the signed role path qualifies the rule reserving Agent registration to root
(FLEET-012). ACC-033 gives the owner routes and retired-owner fallbacks for inspection
and reconciliation. A grant to `management` carries neither a bound nor a filter
(CON-028, CON-022). A broker can supply narrower access (ACC-030).

## Relationships

| Term | Meaning |
| --- | --- |
| Conduit | One consumer’s route to one target (CON-001, ACC-003, ACC-039). |
| standard Conduit template | A package-exported Conduit template for a common use of a capability, such as `read`, `read-write` or `turn`. Authors refer to it with `from`; PKG-031 recommends keeping its operation list across releases and using a new template for wider access. |
| default Conduit | A Conduit the controller creates and opens for root at registration of a Pool, Fleet or Machine (FLEET-005, CON-036). |
| provenance | The immutable facts of the first opening, retained in a closing tombstone where applicable (ACC-044, LIF-040). |
| tombstone | A retained marker of retirement or erasure. A matching retirement tombstone can prevent recreation or opening (LIF-040, LIF-041, REC-004). |
| lift | Remove a named tombstone, by `lift.v1` of `access`, within the caller's bound. A caused tombstone is removed only where that same authority covers lifting it independently (ACC-053). A lift registers nothing and opens nothing. |
| inventory | The consumed and targeting Conduits and applicable tombstones shown on inspection of an object other than a Conduit (LIF-013). |
| scope | The holder's inspection grants to Pools and Fleets other than `core`, used to determine visibility (ACC-033, LIF-013). |
| consumer | The sending end of a Conduit (OBJ-013, CON-035, HOOK-004). |
| target | The receiving end of a Conduit. Interfaces send only (CLT-009). |
| capability | A contract listing operations that a Type can offer. Access requires a grant (CTR-003, CTR-016, CON-034, ACC-001). |
| declared Conduit | A named Conduit nested in an Interface, Agent or Resource template. Its consumer is the new object (OBJ-014, CON-002). |
| open | Make a Conduit ready through `open.v1`. Access lasts only within the term and while open (ACC-006, ACC-060). |
| close | Retire a Conduit and end its grant. CON-008 gives the timing on request, retirement and declared loss (ACC-011). |

## Access

| Term | Meaning |
| --- | --- |
| actor | An Interface or Agent. A Hook can call only under HOOK-005 (IFC-021). |
| caller | The actor served by the request or the Hook that fires (IFC-020, IFC-021). |
| onward request | A serving object's request using its own grant on behalf of the original caller (ACC-016, ACC-017). |
| chain | An invocation and the earlier invocations it serves through successive onward calls (ACC-017, ACC-034). |
| the object that sent a request | The sender, including a firing Hook (OPS-008, HOOK-005). |
| serve | Do the work of. An object serves an invocation that was dispatched to it and is in progress (IFC-028). An implementation serves each object for which it is the selected implementation. |
| permitted | Authorized by the applicable current grant and restrictions (ACC-001, ACC-008). |
| grant | Permission carried by an open Conduit, subject to closure and expiry (ACC-003, ACC-011, ACC-060). |
| access decision | Whether a request is permitted, determined before invocation (ACC-002). |
| decision point | The controller for changes to system objects, otherwise the consumer's enforcer under its lease (ACC-002). |
| enforcement point | The machine role that checks a consumer's access and passes permitted calls with its own proof (PROTO-001, IFC-059). |
| enforcer | The consumer's enforcement point (PROTO-001). |
| mediated | Passing through the consumer's enforcer under an open grant. Each restriction has its own enforcement classification (PROTO-001, ACC-038). |
| egress proxy | The machine role's enforcer on an Instance's way out (INST-019, PROTO-001). |
| lease | A time-limited delegation to the machine role covering the open Conduits it carries. Either deadline ends it (MCH-031, MCH-033). |
| right to open | Permission to grant within a bound and term (ACC-006, ACC-061). |
| asking Conduit | An Agent’s grant to `access` for access asks (ACC-058, ACC-062). |
| question Conduit | The Agent’s Fleet grant for asking and reading (PND-023, PND-025). |
| bound | A restriction on grants, closing, lifting and reconciliation through `access`. On an asking Conduit it limits asks (ACC-029, ACC-012, ACC-053, ACC-055, ACC-058). |
| broker | A Resource that narrows management requests by implementation (ACC-030). |
| requirement | A contract defining a restriction applied by a Conduit template (CTR-005, CON-018). |
| applied requirement | A requirement as it is written where it is applied: `requirement`, the selection of the contract, and `arguments`, which may be left out, are the values themselves and are checked against the inputs the contract declares (CON-033). |
| filter | A requirement the selected implementation applies to both work and return (CON-022, IFC-019). |
| restriction | A limit on what an open Conduit permits (ACC-008, CON-040). |
| narrow | Reduce what a template accepts or a grant permits (TPL-010, ACC-008). |
| enforced | A restriction that Conduit enforces with no outside bypass (ACC-038). |
| conditional | A restriction enforced by a container or VM with every possible outside bypass party and relevant mount listed (ACC-038). |
| advisory | A restriction that native or shared isolation prevents Conduit from enforcing. Compliance relies on cooperation and goes unobserved. Enforcement failure is an error (ACC-038). |
| own tools | Tools the Agent's client supplies directly, subject to confinement by the Machine and its provider (INST-011). Conduit tool grants govern calls through Conduits (IFC-012). |
| `supports` | Requirements a manifest implementation can apply as filters. Plain items declare none, even for keyed hooks (MAN-010, PKG-020, ACC-015). |
| whole-host `http` | A Conduit over `http` that lists no operations and reaches the hosts its target Resource names in `hostnames`, as the core `web-service.v1` names them, matched by the TLS server name with TLS passed through unread (PROTO-004). |
| ref update | One update that a git push carries: a ref's `name`, its `old` object ID and its `new` one (PROTO-005, PROTO-013). A delete is an update whose new ID is all zeros. |
| the placer's Conduit | A grant to the chosen Machine covering registration or the applicable start check (CON-036). |
| a Machine's Conduit | A Conduit whose consumer is a Machine. It is enforced for each Instance on that Machine beside the Instance's own, and its target is never that Machine, a guest of it or an object placed on either (CON-035). |
| trifecta; `private`, `untrusted`, `external` | The combination of private, untrusted and external reach that inspection reports across an Agent's grants, including its Machine's (CON-037). |
| field like a secret | A field of a form-mode elicitation that is named or formatted as a password, key, token or card number (PROTO-008). |

Restrictions include filters, access bounds, `when:`, `rate:` and each applicable start
count and deadline. Inspect count and deadline separately under ACC-038, including
conditional bypass parties. Only filters reach implementations (IFC-018). They can
follow onward requests and package hooks (ACC-009, ACC-017, ACC-018). No restriction
widens access.

The coordinator names the dispatch Interface as the assignment’s consumer. Only its
admitted client may start the worker through that grant (CON-039). A question Conduit
is independent of both the assignment and the Hook that resumes a session (PND-025).

An actor asking for itself is sender and caller. An onward request keeps the caller
of the invocation served but uses the sender’s grant. A firing Hook is both sender
and caller. A package hook runs for its enclosing request’s caller, including a guard
check for the waiting caller (LGN-006). A setup or retire hook has separate retry
rules (OPS-028). A setup’s openings use the setup sender (ACC-005). ACC-055 limits
reconciliation by sender. A request without an established object has no caller and
cannot dispatch (IFC-032, REC-002).

## Requests and operations

| Term | Meaning |
| --- | --- |
| operation | An action with inputs and outputs described by an Operation contract (CTR-002). |
| output | A named property of the operation's output schema (CTR-002, IFC-025). |
| management verb | A controller operation for managing the system, authorized on the target ACC-033 specifies. |
| controller operation | An operation served by the controller itself (MAN-012, ACC-002). |
| setup hook, retire hook, sign-in hooks, hook | A core-defined callback served by a package for setup, retirement, sign-in or the usage guard. Distinct from a Fleet's Hook (LIF-045, LIF-046, LGN-004, LGN-010, HOOK-001). |
| effect | What an operation's contract says, under `effect`, that it changes outside itself. An operation whose contract states none changes nothing outside itself (CTR-002). |
| call | One `tools/call` request of the Model Context Protocol: what a consumer sends the controller, and what the controller sends an implementation for a request, a hook or a provider call (IFC-001, IFC-006, IFC-055). |
| request | Asking one target for one operation. A Hook firing is a request (HOOK-005). |
| dispatch | Passing work to the implementation that serves it, after the applicable checks (ACC-002, OPS-005, IFC-055). |
| invocation | An operation identified across attempts. On ending it has one outcome unless a filter gives a reason under IFC-026 (OPS-001, OPS-008). |
| the controller's ID for an invocation | The identifier shared by all attempts of one invocation, independent of the caller's idempotency key (OPS-008, IFC-006). |
| `serving` | Request metadata identifying the live invocation on whose behalf the sender acts (IFC-020, IFC-028). |
| idempotency key | A caller-supplied key scoped to caller, sender and target to recognize repeated work (OPS-008, IFC-023). |
| repeat | Another request matching an invocation's scope, key, operation and arguments after defaults (OPS-009, OPS-010). |
| attempt, new attempt | One dispatch of an invocation. A later attempt keeps its ID and key (OPS-012, OPS-024). |
| `deduplicates` | An operation contract's promise to recognize a previously received invocation ID (CTR-002, OPS-012). |
| in progress | Said of an invocation that has been dispatched and has not ended (IFC-028). A repeat of its request reports conflict, with the controller's ID for it (OPS-032). |
| grace period | The time that a stopping controller gives the invocations in progress to end; at its end it cuts those still in progress, as OPS-037 has them end, and stops. Each controller states it under DL20 (OPS-037). |
| the invocation's state | In progress until the invocation ends (OPS-001, OPS-032, IFC-026). |
| outcome | How an invocation ended: succeeded, failed or unknown (OPS-001). A pending action has an answer instead (PND-003). |
| reason | Why a request ended with no outcome: refused, invalid, conflict or unavailable (OPS-005). Every reason carries its deciding diagnostic (IFC-050). |
| result | The operation's reply with applicable outputs, outcome or reason and diagnostics (IFC-025). |
| reconcile | Record evidence that an unknown effect occurred and mark the invocation succeeded (OPS-014, REV-010). |
| cancel | Ask to end an invocation in progress. Disconnecting an HTTP client only detaches it (OPS-027, IFC-073). |
| model work | Starting or continuing an Agent turn (IMP-001, IMP-002, IMP-003, IMP-008). A steer supplies text within an already dispatched turn. It cannot independently start or resume model work (OPS-038). |
| later work | A new request, never service of an ended invocation (ACC-019). |
| task | A handle for following an invocation. Its ID conveys no access (IFC-016). |
| turn | An invocation of an Agent operation marked `startsModelWork: true` (IMP-001, PND-018). |
| intervention | Steering or interrupting one live turn identified by invocation and attempt (OPS-038, OPS-039). |
| works on | Said of an Agent and an object: the object is the Agent itself, the Agent is the consumer of an open Conduit whose target is the object, or the Agent's configuration holds a reference to it (PND-018, OBJ-021). |

A package hook and a provider call are separate from requests (ACC-018, IFC-055).
Placement checks for restart and the controller’s reads for a run use the callers
specified by CON-036, SEC-011 and INST-007. Only those restart exceptions can act for
an ended invocation (ACC-019). A recorded cause conveys no authority. An invocation
that outlasts its call is still one invocation (IFC-016).

### How a request ends

Each Conduit request ends in one of seven ways (OPS-005). Under IFC-036 an unsupported
MCP version triggers negotiation without ending the request. Other protocol rejections
under IFC-036 report and record invalid only with an established sender. Without one they
give no Conduit reason or record (REC-001). IFC-032 governs readable requests.

| It has | Word | Meaning |
| --- | --- | --- |
| An outcome | succeeded | The effect the operation's contract describes has occurred (OPS-002). |
| | failed | The effect has not occurred, in whole or in part (OPS-003). |
| | unknown | It cannot be confirmed that the effect occurred or that it did not, or it occurred only in part (OPS-004, OPS-007). |
| A reason, and no outcome | refused | Permission is lacking. ACC-056 determines what the explanation may disclose. |
| | invalid | An unreadable request or a defect such as an inapplicable kind, missing subject or schema violation (OPS-023, LIF-032, OPS-029, OPS-033). |
| | conflict | A clash with current state, such as a stale revision or an expected ID mismatch (REV-002, LIF-048). |
| | unavailable | A check or requested service is unavailable, for example while the controller is stopping (OPS-023, OPS-037). |

A request that has an outcome was dispatched, or is a repeat that OPS-009 or OPS-012 answers
with the outcome of the invocation it repeats (OPS-005). An already open Conduit satisfies
its setup part without dispatch (CON-004). A starting or running Instance satisfies its part
without a new start only if eligible under INST-001. While a stop can still take effect,
that part reports unavailable under INST-001 even on a running report. Neither reuse nor a
new start is permitted until settlement (INST-005).

A request that has a reason was not dispatched, with one exception. An implementation that
carries Conduit's keys answers refused or unavailable in place of an outcome where a
restriction it was sent forbids the request or cannot be applied,
and it has then performed nothing (IFC-026, IFC-027). Where more than one reason applies to a
request that is not dispatched, OPS-023 chooses one. An unreadable request reports invalid.
Otherwise report unavailable first if the controller is stopping and declines it (OPS-037),
the access decision cannot be made (ACC-037) or the decision cannot be recorded (REC-007),
in that order. Report nothing else in those cases. Then apply refused, invalid, conflict
and finally unavailable for any other cause, in order. A result with both an outcome and a
reason has the outcome unknown, as does an implementation's result whose `isError` disagrees with
the outcome it states (IFC-009, OPS-007). A request that matches an earlier one that ended
with a reason, and that began no invocation and repeated none, is a new request and is decided
afresh (OPS-025). A repeat of an invocation that has not ended, or of one that succeeded, of
an operation that declares outputs or is plain, where the controller no longer keeps them or where
a filter applies to the repeat and OPS-024 does not dispatch it again, is not dispatched and
reports conflict, and its result holds the controller's ID for the invocation (OPS-032, OPS-034).
A hook, and every part of a setup or a retirement, ends in one of the same seven ways
(OPS-022, ACC-015, MCH-011).

## Pending actions and sign-in

| Term | Meaning |
| --- | --- |
| pending action | A decision or input awaiting an answer before expiry, with an ID, subjects and evidence (PND-001). |
| control panel | A client's display of pending actions (PND-002). |
| raised at | Listed in an Interface's inbox and counted under its current answering rights (PND-002, PRP-009). |
| delay status | The limited view of an action affecting a visible subject (PND-019). |
| answer | A pending action's value with actor, invocation and time where applicable, determined by an operation the actor may perform (PND-003). It is distinct from a request's outcome. Expiry has no actor and dispatches nothing. |
| evidence | An observed or reported item supporting a decision (PND-004). |
| evidence read | Private, recorded client access to protected items (PND-017, CLT-012, DL22). |
| prompt | Tool URLs use PROTO-008 and PND-002. Sign-in and secret-free join URLs use IFC-049. |
| login | A literal sign-in method on a Resource Type. The Agent Type's `login` separately names a local Conduit (LGN-001, LGN-013). |
| login Resource | A Resource with the model account login on one Machine. Agents reach its volume through their login Conduits (LGN-001, LGN-013). |
| login Conduit | The Agent's local filesystem grant for reading and writing the login Resource's volume (LGN-013). |
| return | A redirect or page value delivered for one login under PND-013 and PND-014. |
| sign-in | A login checked against the expected model account (LGN-004). Also the pending kind for a missing or lapsed login (LGN-003). |
| setup action | The computed pending kind for the latest failed or unknown setup of a live object, including one whose outcome a reconciliation has since set, identified by that invocation, with expiry (PND-006). |
| notice | A pending action about lost access or a login collision (PND-007, LGN-003). |
| expected model account | A required login identity, null to disable sign-in (LGN-001). |
| model account check | A service report compared to the expected model account (LGN-005). |
| state directory | A private home shared by successive Instances of one object. An Agent's temporary home is distinct from its login volume (INST-009, LGN-013). |
| refusal | The reason `refused`, with the disclosure allowed by ACC-056. |

## Implementation protocol

| Term | Meaning |
| --- | --- |
| implementation | A program or the controller serving an operation selected by a Type or template (TPL-003, MAN-012). |
| implementation item | A named manifest member selecting `command` or `package` for a program. Core uses the controller (MAN-009, MAN-012). |
| program, item that is run | A command or pinned Package selected for the object's operations and hooks (MAN-010, TPL-019). |
| attach stream | The stream held to an Instance's program, over standard input and output or a provider-held connection (IFC-017). |
| channel | A protected connection to an Instance's gate, separate from the program's attach stream (IFC-017, IFC-059, IFC-060). |
| plain | An existing MCP server with mapped tools. Its ordinary calls omit the extension, with limited attribution where declared (PKG-020, IFC-007, IFC-010). |
| `keyed` | Hooks on a plain implementation that use the Conduit extension for calls and results (PKG-020, IFC-006, IFC-009). |
| `attributed` | Operations on a plain server that receive invocation and caller metadata without the extension (PKG-020, IFC-007). |
| gate | The program beside a non-native Instance that verifies enforcement point proof and proves the Instance's identity (PROTO-011, IFC-059, IFC-060). |
| implementation protocol | The Model Context Protocol (MCP) between the controller and package implementations (IFC-001). Agents, and Resources making onward requests, also use MCP to call the controller (IFC-012, IFC-015). A package callback serves the controller. A declared Hook is a separate object. |
| client API | The HTTP binding for Interface clients, including private routes (IFC-064, IFC-068). |
| the controller's address | The consumer server URL the Machine provider preserves in full for eligible native Instances. It is their token audience. Other Instances reach their machine role (IFC-057, IFC-059). |
| baseline revision | The revision of the Model Context Protocol that every controller, and every implementation that carries Conduit's keys, supports. For this version it is 2026-07-28 (IFC-002). Either side may support others, and only a new version of this specification changes it (IFC-005). |
| Conduit's extension | `io.github.shrav-k.conduit/implementation-interface` with `revision` set to `v0`. MCP peers advertise and declare it under IFC-036, IFC-037 and IFC-038. |
| Conduit's keys | The assigned `_meta` keys carrying call, result and identity information under the extension (IFC-006, IFC-009, IFC-025). |
| tool | An MCP tool: one per operation an implementation serves (IFC-001), and one per listed operation of an open Conduit presented to a consumer (IFC-012, IFC-033). |
| tool description | The `description` that IFC-033 gives a tool. |
| bundle (of a tool's schema) | The self-contained form of a tool's `inputSchema` or `outputSchema` that IFC-033 defines. |
| tool name | A presented name combining the local Conduit name with the operation's export name (IFC-012, IFC-014). |
| local name | The key of a declared Conduit in its consumer's template, or a standalone Conduit's `as` or, by default, its own name (OBJ-022, IFC-012, IFC-014). |
| hold | Keep a value, such as a package pin or an object's resolved placement reference, with a template or object (NAM-009, OBJ-009, MCH-001). |

## Providers

| Term | Meaning |
| --- | --- |
| provider | A Resource offering a provider capability. A Machine provider's Resource names no Machine. A secret store is placed without running an Instance (CTR-016, MCH-001, SEC-005). |
| provider capability | One of `machine-provider.v1`, `package-source.v1` or `secret.v1` (CTR-016). Only secret reads can be granted through a Conduit, and only root opens that grant (CON-034, SEC-008, SEC-026). |
| machine role | The role on a computer that supervises providers and native Instances and enforces access under a lease (MCH-019, MCH-020, PROTO-001). |
| launch message | Private delivery of identity and applicable secret values to an Instance at start (IFC-057, SEC-010, SEC-025). |
| `start-instance.v1`, `stop-instance.v1`, `inspect-instance.v1` | Machine provider operations identifying the Machine, object and Instance by ID (INST-008). |
| the controller's own runner, machine provider and fetching | Built-in services for native starts on computer Machines and for fetching packages over unclaimed `https` and `file` schemes (MCH-020, PRV-017). |
| the list set on the controller's own runner | Additional variable names the built-in runner passes to processes it starts. Other Machine providers determine their own additions (INST-006, DL16, SEC-020). |
| Instance | One execution of an Agent or Resource program on its Machine, with a distinct ID. The label `<object>@<Machine>` identifies the current one (INST-008, INST-013). |
| home | The object's private directory or volume supplied across successive Instances (INST-009). |
| end cause | The single `endCause` recorded when an Instance ends. Loss has separate evidence (INST-014, INST-015). |
| `identity` | Launch input supplying the Instance's trust bundle, controller identity and applicable proof material (IFC-057). |
| trust bundle | The X.509 and JWT authorities supplied for verifying identities (DL13, IFC-057). |
| credential | Material used to prove identity. Request identity and authority to confirm are separate (IFC-022, IFC-062, CNF-001). |
| admitted client | A named admission under one Interface with a fresh ID and its own possession key (CLT-001, IFC-062). |
| confirmer key | A signing key enrolled for one Interface. Its holder confirms an exact act (CNF-001, CNF-003). |
| challenge | The controller's request for a decision on resolved terms before a stated expiry (CNF-013). |
| recovery code | Single-use proof for restricted console recovery (CNF-008). |
| enrollment | A provider's time-limited joining procedure for a managed machine. Keep its actions separate from admission of a registered Machine (ENR-009, MCH-013, MCH-018, PND-004). |
| join line | The protected instructions for joining one registered Machine, including a single-use token (MCH-013, MCH-014). |
| attested | Supported by a cloud's statement about a guest it made (MCH-016, MCH-018). |
| admit | Make a registered Machine ready, or authorize a client to speak for its Interface (MCH-018, MCH-023, CLT-001). |
| refuse (a machine) | Decline admission. A provider removal question after declared loss is separate from admission and from unregistration. Loss itself requests no provider removal or erasure (ENR-012, MCH-007, LIF-035). |
| pending (a machine) | Awaiting an admission decision for an existing Machine. Show eligible evidence and inspection-only delays separately (MCH-022, PND-002, PND-019). Placement can precede admission, setup cannot (MCH-008, MCH-009). |
| evidence, evidence item | A reported or observed item stating its kind, value, source and what it proves (PND-004, MCH-016). |
| machine ID | Conduit's stable ID for a Machine. A provider's own ID is an observed `providerId` and never takes its place (INST-008, INST-017). |
| machine | A computer or guest. Its Machine object has a lifecycle distinct from availability. A guest inherits host unavailability (MCH-023 through MCH-025). |
| machine provider | The provider reporting Machine facts and serving Instance calls by ID. Its program runs under the supervising machine role. Only the object chooses placement (MCH-001, MCH-019 through MCH-021, INST-008). |
| label | A provider label is descriptive. It cannot select placement or identify an Instance. An Instance label names the current Instance of an object on a Machine (MCH-001, INST-012). |
| label selector | A former placement mechanism. The object now names its Machine. Machine facts are observations (MCH-001, MCH-021). |
| package-source provider | A Resource that fetches package archives for declared URI schemes (PRV-016, PRV-017). |
| provider call | A controller call to a Machine or package-source provider, distinct from a consumer request (IFC-055). |
| user | The person who runs a controller and picks its providers, by registering Resources of their types (CTR-016), and who may name a mirror for packages (NAM-012). The word names no object and no actor: what the user registers is decided through Conduits, as any registration is. |

## Secrets

The limit of what the promises on secrets guarantee is stated in
[spec/README.md](README.md#what-the-guarantee-for-secrets-covers), as a statement and not a
promise.

| Term | Meaning |
| --- | --- |
| secret Resource, secret store | A placed Resource locating one secret and offering the secret store capability. Its program serves on its Machine without an Instance (SEC-005, SEC-006). |
| store | The service that keeps a secret and serves authorized reads and writes through its own program (SEC-005, SEC-006). |
| locator | The configuration of a secret Resource, which names where its store holds the value, in the form that the `schema` of its type states (SEC-005, SEC-006). Its type lists no control, so it is fixed once the Resource is made (SEC-005). |
| secret reference | A reference to a secret Resource in a position governed by `secret-reference.v1`. The document supplies no literal secret there (SEC-001, SEC-002). |
| the controller's read of a secret | A launch read through the object's own grant with a private receiver, including the eligible restart case. Private delivery to a confirmed root client follows SEC-007 (SEC-010, SEC-011). |
| domain of trust (of a secret) | The systems and people trusted with a delivered value, including the controller, the Machine provider's storage, the receiving Machine and its gate (SEC-025, DL13). |

## Lifecycle

| Term | Meaning |
| --- | --- |
| lifecycle state | One of registered, ready and retired. Every object of every family has exactly one, and it only moves forward (LIF-001, LIF-006). A template has none (LIF-012). |
| registered | Initial lifecycle state. Creation can also commit a further transition, as for a declared Hook or an opened default (LIF-002, LIF-003). |
| ready | Lifecycle state after setup, opening, Machine admission or Hook declaration. Health and reachability are separate (LIF-003, HOOK-006, OBS-003, LIF-047). |
| retired | Irreversible lifecycle state on retirement, closure or signed loss (LIF-005, LIF-006, LIF-023). The object exists until removal (LIF-007, LIF-017). A retained Resource remains retired and inspectable after confirmed shutdown (LIF-035). |
| set up | Perform setup for the named object through the target in ACC-033. Open a Conduit separately (LIF-032, LIF-044). |
| part | A unit of setup, retirement or sign-in, such as opening a declared Conduit or calling a hook (OPS-022, LIF-044, LGN-004). |
| retire | End an object's service permanently. Dispatch makes it retired regardless of eventual outcome (LIF-005, LIF-043). |
| shutdown | Release of what a retired object holds, including stopping its Instance. The verdict is `confirmed`, `pending` or `unknown` (LIF-016, LIF-024, INST-002). |
| remove | End an object's existence while preserving history and backing data. Retained Resource data prevents removal (LIF-019, LIF-035). |
| declare lost | Root's signed declaration retires the Machine, its guests recursively and their placed objects. Affected nonterminal Instances become lost without a stop request (MCH-007). |
| unregister | Remove a template or retired object at its current revision, subject to protection and retention rules (LIF-012, LIF-017, LIF-034, LIF-035). |

## Inspection, observation and records

| Term | Meaning |
| --- | --- |
| inspect | Read declarations, status, applicable inventory and visible records (LIF-013). |
| declared | Said of the part of an inspection result that is the object's resolved definition and configuration. It changes only by an operation that an actor requested, never because of an observation (OBS-001). |
| status | Lifecycle, conditions, visible delays, placement and current or last Instance where applicable. Distinguish availability from lifecycle and report loss separately from shutdown and retained data (LIF-013, LIF-024, LIF-035, INST-016, PND-019). |
| `unreconciled` | Invocation IDs still awaiting reconciliation in the inspected object's status (LIF-013, OPS-014). |
| condition | A status entry describing a condition, its reason, observation time and source (LIF-011, OBS-002). |
| observation | A reported fact with its time and source (OBS-002). Where observation fails, report unknown and retain the last successful time if any, preserving terminal facts. Conditions use `lastHeartbeatTime`. Limits follow LGN-009. Drift triggers no repair (OBS-003, OBS-004). |
| source | The context of a record or observation, identified by a URI-reference. Records are ordered within one source (REC-005, OBS-002). |
| record | An immutable description of an occurrence in `record.v1`. The end of a call starting model work identifies the Agent's Fleet and applicable `loginResource` (REC-001, REC-002, REC-003, REC-004). |
| `loginResource` | The login Resource's ID at dispatch in applicable `record.v1` data (REC-002). The Agent Type names its Conduit with `login` (LGN-013). |
| journal | One Fleet’s durable sequence of changes in commit order (REC-009). |
| cursor | An opaque position for an authorized journal view (IFC-076). |
| gap | Where a read cannot return records that should exist, because they cannot be read or the controller can tell that they were lost (REC-006), including records lost by a fault outside the controller (REC-003). |
| purge | Erase earlier records or retained Resource data by root's hardware-confirmed request (CNF-010, REC-004, LIF-035). |
| unknown | Cannot tell. An outcome, observation, Instance state, shutdown or setting can be unknown. Lifecycle cannot (LIF-001, INST-013, LIF-024). |

## Configuration and change

| Term | Meaning |
| --- | --- |
| definition | The stored terms of a template or object apart from configuration (TPL-113, REV-003). |
| configuration | An object's resolved settings, subject to its Type's schema and applicable controls (TPL-114, REV-007). |
| control | An operation mapping supplied inputs to configuration settings through `changes` (CTR-006, REV-007). |
| revision | An opaque value identifying one stored version (REV-001). |

A definition includes Type, implementations, controls and nested instantiations where
applicable. A Conduit’s definition includes protocol, operations and requirements.
The controller resolves template-based definitions at creation (TPL-113). Controls
change configuration. A Fleet stores its display name, optional purpose and coordinator
designation in its definition (FLEET-008, FLEET-009). Tool definitions follow IFC-033.

Compare revisions only for equality. A change requires the current `revision`. Advance
it only for a change to stored definition or configuration and never reuse it
(REV-001 through REV-005, REV-011). Serialize setup, retirement and changes. Overlap
reports conflict except for the immediate effects under MCH-007 and CON-008
(REV-012, REV-014). Setup and retirement name and advance no revision. Single Hook
pause requires its revision. Hook retirement takes only `hookId` (HOOK-006). IFC-006 uses
the object revision. IFC-037 identifies the protocol extension version separately.

## Packages

| Term | Meaning |
| --- | --- |
| package | A published project distributed as an archive, with a manifest and named exports (PKG-017, PKG-018, PKG-022). |
| address | A package or submitted project's qualified name with a lowercase DNS host and path (NAM-001, MAN-015). |
| version | A package's Semantic Versioning 2.0.0 release identifier (PKG-001). |
| only adds optional things | The compatible extensions a later release can make under the same exported name (NAM-024). |
| manifest | The project file declaring package pins and applicable exports and implementations (MAN-001, MAN-004). |
| `fetch` | The URI reference identifying where to fetch an archive (MAN-006, NAM-012). |
| user information | The part of a URI where RFC 3986 places a credential. A `fetch` holds none: a credential comes from the scheme's own mechanism (MAN-006, NAM-012, PKG-023). |
| export | A named document or implementation another project may select (PKG-018, PKG-019). |
| core package | Built-in contracts and templates available without a package pin (NAM-020, NAM-021). |
| the contracts of a submitted project | The contract documents held under the project's address and digest (SUB-008). |
| selection | A contract or implementation reference qualified by address or local to its project (NAM-018, NAM-022). |
| digest | The SHA-256 of the distributed package archive, distinct from a submitted project's digest (PKG-004, SUB-008). |
| contract | A versioned Type, Capability, Operation, Requirement or Schema document. Its name is its export name. Compatibility governs additions under that name (CTR-001, NAM-015, NAM-024). |
| a type's contract, type contract, a provider's contract, a package's contract | The applicable contracts and accompanying prose, including a Machine provider's duties for gates, secret delivery and owed stops (CTR-001, CTR-016, IFC-059, SEC-025, INST-005). |
| Schema contract | A contract whose `spec` is a schema under the schema profile. A `$ref` can name it (CTR-008, SCH-015). |
| names a version assigns | The wire names and identity names defined in [names.yaml](names.yaml) (OBJ-024). |

## What is left to each controller

| Term | Meaning |
| --- | --- |
| implementation-defined | Left to each controller by this specification. [implementation-defined.yaml](implementation-defined.yaml) lists every such point, and a controller's choice for each must keep every promise. |
| conformance document | A controller's published choices for the [implementation-defined list](implementation-defined.yaml). Providers describe their own choices in their contracts. |

## Words the promises do not use

The `_meta` key rows use the prefix defined in [names.yaml](names.yaml).

| Term | Meaning |
| --- | --- |
| graph, setup graph, retire graph | Use the object's setup and retire hooks or an implementation making onward requests (LIF-045, LIF-046, ACC-016, MAN-009). |
| step | Not used. What a setup or a retirement does is its parts (LIF-044, OPS-022). |
| value binding, value reference, `source` of a value reference, output of a graph | No graph bindings remain. An implementation reads configuration under IFC-006 or PKG-020. Operation outputs remain (CTR-002). |
| runtime (declared by a template or a type), `runtimes`, `restoresRuntimes`, restore | A provider never restarts an ended Instance (PRV-010). Only INST-007 permits an unrequested new Resource attempt. Reject `runtimes` on a template (TPL-001, OBJ-019). |
| the request for no actor | Every request that the controller sends has a caller (IFC-006). |
| policy, `apply-policy.v1`, `remove-policy.v1` | Narrow access by closing a Conduit and opening a narrower one (ACC-011). A network policy names a Machine (IFC-056, IFC-059). |
| composite, component, component Conduit | Not used. One MCP Conduit may list operations from several Capabilities offered by its target (CON-016). |
| constituent, composition, composed requirement | Not used. Several requirements are applied side by side (CTR-005). |
| `obliges`, `narrows`, `appliesTo` | Rejected keys of a Requirement contract (CTR-005). A filter binds the target's implementations alone (CON-022), a requirement of the core package is applied by the controller and any other is a filter (CTR-005), and a requirement is applied only to a Conduit. |
| re-export | Not used. `exports` lists only the package's own documents (MAN-007). |
| rename, `rename.v1` | Not used. A template or object keeps its name (OBJ-011): another name means another object. |
| location fact, `set-facts.v1`, `location-settings.v1` | Machine facts are observations with time and source (MCH-021, OBS-002). A host is another Machine named by a guest (MCH-024). |
| default location, `set-default-location.v1`, `system-settings.v1`, `system-pool.v1` | No default placement. Name the Machine on the object where required (MCH-001). |
| requirement on placement | Use Machine kinds and platforms on the Type (MCH-004). |
| retained result, retrieval tool, `retrieve-result.v1` | Not used. A caller that lost a result repeats its request (OPS-009, OPS-032). |
| withheld, `inProgress`, `interfaceVersion` | Results follow ACC-034, unfinished repeats follow OPS-032 and Conduit's extension follows IFC-037. |
| isolation plugin | Use Machine isolation and the Instance's actual sharing facts (INST-011, MCH-027). Classify each restriction under ACC-038. |
| location, `location.v1`, location type, stand for | Use Machine. `declare-lost.v1` takes a Machine reference in `machine` (MCH-007). A value can be tied to a Machine (MCH-010). The standards retain JSON Schema's instance location and SARIF's `locations` in a diagnostic. |
| machines provider, the controller's own machine | Use Machine provider (MCH-019) and the controller's Machine (MCH-023). |
| `label-selector.v1`, `placement` of a Type or an implementation item, `selector` of `place.v1` | Use `machine` on the object and the Type's Machine constraints (MCH-001, MCH-004). |
| `location` of an Instance | An Instance call identifies the Machine, object and Instance by ID (INST-008). |
| counts as declared lost | Not used. Only root's signed declaration establishes Machine loss (LIF-023, MCH-007). |
| `secret-reveal.v1`, `reveal-secret.v1` | Use the capability `secret.v1`, which the type of a secret Resource offers (SEC-002), and its read operation `get-secret.v1` (SEC-005). The controller's request for that operation is still the controller's read of a secret (SEC-010). |
| `arguments` of an implementation item and of `start-instance.v1` | Use `packageArguments` keyed by `name` or `valueHint` (MAN-010, INST-001). `arguments` remains for instantiation, applied requirements and MCP calls (OBJ-013, CON-033, IFC-001). |
| `digest` of a `package` item | Not used: the Package states the hash of its file in its own `fileSha256`, and an `oci` image is pinned by a digest in its `identifier` (MAN-010). A digest is a package's or a submission's (PKG-004, SUB-008). |
| the object that acted for the caller, the reading object, `object` of a record | Not used: a record names the consumer of the Conduit used, in `consumer` (REC-002), and the controller reads a secret for an object through that object's own Conduit (SEC-010). |
| `observedGeneration` | Not used: no object has a generation, and a revision is not one (REV-001). |
| origin | Use source, the CloudEvent's `source` of a record and the `source` of a condition (REC-005, OBS-002). The word keeps only the sense of a web origin, as RFC 6454 defines one, which a request on HTTP names in its `Origin` header, and which the controller's server accepts or rejects (IFC-036, DL12). |
| operation identity, `operationIdentity` | Use idempotency key, sent in `io.github.shrav-k.conduit/idempotencyKey` (OPS-008, IFC-023). The convention is that of idempotency keys and outcomes. |
| `restrictions` (`_meta` key) | Use `io.github.shrav-k.conduit/filters`, the filters that apply to a request (IFC-018). A bound is applied by the controller and never sent (CON-018), and the key `io.github.shrav-k.conduit/restriction` of a result stays, since it can name a bound (IFC-025). |
| `interface` (`_meta` key) | Conduit's extension is `io.github.shrav-k.conduit/implementation-interface` (IFC-029, IFC-037). |
| runtime profile | Use the conformance document for implementation choices (DL16). |
| trust domain (of a secret) | Use domain of trust for the parties trusted with a secret value (SEC-025). |
| its own setting for restarts | A provider never restarts an ended Instance (PRV-010). Only INST-007 permits an unrequested new Resource attempt. |
| setup operation, retire operation | Not used: `set-up.v1` and `retire.v1` are themselves the operations, and the setup and the retirement of an object are each one invocation of one of them (LIF-042). |
| fail over, failover | Use restart. DL17 describes how the controller runs. For a restart with the machine role built in, INST-007 and IMP-007 govern the one fresh attempt for each affected non-retired Resource. Agents wait. SEC-011 governs fresh reads. |
| unpublished package, `<digest>#<name>` | Use the contracts of a submitted project, named `address#name` (SUB-008). |
| fleet operator | Name the acting Agent or Interface (ACC-033, FLEET-007). |
| the fleet, meaning all Agents | Name a particular Fleet and its members (FLEET-001, FLEET-002). |
| dispatch applied to a Fleet | A request or invocation is dispatched. A Fleet runs nothing (FLEET-001, OPS-005). |
