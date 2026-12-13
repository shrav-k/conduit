# Decisions in force

The owner's decisions in force, grouped by subject under stable numbers. `spec/` alone binds; `PLAN.md` holds the plan; open questions stay with the coordinator until answered.

Each entry gives **Owner**, the owner's words quoted exactly, cited by date as (owner, 2026-12-11), (Recommended) or (Rec.) being part of the chosen option's label; **Rule**, in the words of D-14, D-15 and D-67; **From**, the old entries it carries (DEC-NNN of `docs/decisions/log.md`, lines of `docs/archive/IN_FORCE.md` and the enrollment promises ENR-NNN of `spec/promises/enrollment.yaml`, all at the tag `pre-v0-reset`), archived rulings (`docs/proposals/` at commit `077fa47`), and items of the owner's direction of 2026-12-11 to 13 (item N, kept in the coordinator's private notes); and **Tag**, owner, or reading where the whole entry is the coordinator's. A sentence is the owner's unless tagged [default] (the coordinator's proposal, unopposed and open to the owner's strike) or [reading] (the coordinator's reading of the owner's words); a tag covers the sentence it ends or, inside parentheses, only them. Replacing or amending an old entry is the coordinator's reading unless the owner's question named it. The appendices place the rest of DEC-001 to DEC-226.

## 1. This log and who decides

### D-01. This log holds the decisions in force
- **Owner:** "In-force log, D- series (Recommended)" (owner, 2026-12-11); "By date (Recommended)" (owner, 2026-12-12)
- **Rule:** `spec/` alone binds: a change is done when spec text and a case that can fail exist. This log keeps only decisions in force, each naming its old numbers and citing the owner by date, so DEC-001's append-only rule ends; it and `HOW-WE-WORK.md` serve every official repository until revisited after v0. A superseded entry is deleted (git keeps it), open points stay out of this log until answered, and the full review's open items lapse [reading].
- **From:** DEC-001, 187, 195; items 47, 80 · **Tag:** owner

### D-02. The owner decides; deferrals are logged
- **Owner:** "Yes, until you confirm or strike (Rec.)" (owner, 2026-11-20); "No freeze; each deferral logged (Recommended)" (owner, 2026-11-24); "Take clear defaults, hold direction (Recommended)" (owner, 2026-12-13)
- **Rule:** The owner decides; a coordinator's decision (an implementation choice taking the recommended default) or reading is labeled so, open to the owner's strike until confirmed, never logged as the owner's, while direction, scope, money, accounts and publication wait for the owner, their track pausing. Deferring or dropping an accepted capability takes one entry each. There is no freeze: what is accepted and unbuilt by its date is listed for the owner to defer or keep.
- **From:** DEC-004, 029, 188; item 88 · **Tag:** owner

### D-03. Git is the archive; a durable record
- **Owner:** "Git is the archive (Rec.)" (owner, 2026-11-20); "Yes, that format (Recommended)" (owner, 2026-12-12)
- **Rule:** A retired file leaves the tree and git keeps it; a study this log cites is published under `docs/research/`, redacted, each redaction named. A durable record kept current gives any new agent or coordinator full context in place of handoffs, and a Fable study plans the long-term work. That record is `PLAN.md` (plan and roadmap, no revision layers) and this log, the coordinator's state and the owner's verbatim words staying private [reading].
- **From:** DEC-031, 181, 183, 184 · **Tag:** owner

## 2. What Conduit is

### D-04. What Conduit is for: five things and nine tests
- **Owner:** "Confirm all (Rec.)" (owner, 2026-11-20); "Enforced or only recorded (Recommended)" (owner, 2026-12-11)
- **Rule:** `spec/README.md` states what Conduit is for; every change keeps five things and passes nine tests (the login volume, D-39, is the one accepted exception to the first thing [reading]).
  - Five things: (1) establish once, share under restriction: a Pool owns a login or a memory that Agents of any vendor use under their own limits, never handed the credential; (2) the Conduit is an object, inspected and revoked apart from both ends, narrowed by closing it and opening a narrower one; (3) Agents operate the system through the contract a person uses; (4) nothing implicit spends tokens or repeats an effect: an unknown outcome stays unknown, and nothing reconciles or wakes on its own; (5) private and shared stay separate: an Agent's context is its own, and anything shared, its login included, goes through a Resource.
  - Nine tests: (1) an Agent is a participant, never a workload whose reasoning the language specifies; (2) every access is a grant that can be inspected and revoked; (3) a shared thing is owned once, never copied to an Agent; (4) nothing assumes one vendor's agent; (5) every management action is open to an Agent under a grant, delegation only narrowing; (6) nothing starts model work or repeats an effect implicitly; (7) everything an Agent does through Conduit is attributable; (8) no rule assumes exactly one owner: a human's access is an Interface holding grants; (9) each restriction reports whether it is enforced or only recorded, each Instance shows isolated, shared (naming who can reach its runtime) or native, and enforcement is opted into by placing work on an isolated Machine.
- **From:** DEC-002; rulings 15 (checkout no longer shared), 17; item 65 · **Tag:** owner

### D-05. Existing standards first
- **Owner:** "Neutral in spec, real in guides (Recommended)" (owner, 2026-12-12)
- **Rule:** Conduit innovates only on connection and access; everything else is an existing standard or a provider behind a contract the user picks. The spec names no vendor and no one tool's flags, its examples vendor-neutral (`worker-7@lab-containers`); guides, the dogfood and the app use real names (packages too [reading]).
- **From:** DEC-003, 105; ruling 40; item 74 · **Tag:** owner

### D-06. Every result says what happened and why
- **Owner:** "Confirm all five (Rec.)" (owner, 2026-11-20)
- **Rule:** Every result, refusal and diagnostic says what happened and why, as explicitly as possible for agent callers, and every refusal names its deciding rule (a lapsed lease's too [reading]).
- **From:** DEC-010; item 59 · **Tag:** owner

## 3. The v0 refactor and the order of work

### D-07. One breaking refactor, in place
- **Owner:** "purge literally everything that isn't currently necessary"; "Yes, refactor in place (Recommended)" (owner, 2026-12-11)
- **Rule:** One breaking refactor of language, controller, packages and documents purges what is not currently needed, past versions included, keeps the current design and this log, carries no compatibility or migration code, drops the 12-04 store replacement, and replaces the old dogfood and store with new ones. It is in place: the purge keeps the controller, the loader and the kept packages, renames `engine/` to `conduitd/`, and keeps the old conformance cases one week, renamed by the same map, to show the rename changed no behavior. This is the owner's one entry under D-02 for what it drops (DEC-204's carried return, the SSH providers of ruling 77 and DEC-014, DEC-080's per-node chain, DEC-138's store upgrade path, the compatibility Types of DEC-078 and 124, DEC-107's pinned runner), and the rule never to mass-rename is waived [reading].
- **From:** items 1, 2, 56 · **Tag:** owner

### D-08. What the purge deletes; its approval
- **Owner:** "Delete both (Recommended)"; "5. Approved" (owner, 2026-12-11); "Merge after gate + review (Recommended)" (owner, 2026-12-13)
- **Rule:** The `git` package, `wo` and `docs/clients.md` are deleted, kept in the tag `pre-v0-reset`; order texts live in `PLAN.md` and squash messages, never as files. The first purge pull request is approved and merges once the gate passes and an independent review finds no blocking issue; the owner reads this log afterward, and anything wrong is fixed in a follow-up order.
- **From:** DEC-021, 092; items 46, 52, 88 · **Tag:** owner

### D-09. Versions reset
- **Owner:** "Per-package semver, reset" (owner, 2026-12-11)
- **Rule:** Every first-party package, core included, resets to 0.1.0 and versions on its own; contract versions (`.v1`) stay on Types and operations. Each contract restarts at `.v1` [reading]. The new store refuses any other [default].
- **From:** items 48, 56 · **Tag:** owner

### D-10. The stop, and phase 0
- **Owner:** "Lift stop; Codex builds (Recommended)"; "both all the time, maximize speed" (owner, 2026-12-11); "Build, gate, review, merge (Recommended)"; "Yes, while work runs (Recommended)" (owner, 2026-12-13)
- **Rule:** Work stays stopped except where the owner lifts it. In phase 0, until the first order runs through the new dogfood, the coordinator works as Claude Code normally does, with no lane machinery; Codex on the owner's everyday login (CLI pinned), Claude and a second Claude account (signing in by its container route; Codex or a Claude subagent stands in until then) build in parallel, Rust orders as the Mac supports them (three, a fourth once a measured day shows room [reading]), text orders beside them, no date floors; a second Codex session reads each order blind, Claude reading text-facing ones; gate and merge are by hand, each hand step a ledger row naming the order that retires it (Workflow scripts may run them until the switch, outside the repository); and at a login's limit that builder pauses, the others going on, and the owner is told (overnight, in the morning's report [reading]), never falling back to an API key. Each order merges only when the gate passes and an independent review finds no blocking issue. While work runs the Mac is kept awake with `caffeinate`, stopped when the work stops. Phase 0 is a dated exception to D-62 [reading].
- **From:** DEC-027, 132; items 3, 45, 53, 57, 71, 83, 88, 98, 111 · **Tag:** owner

### D-11. The switch, the dates and the order of work
- **Owner:** "The switch, aimed 12-31 (Recommended)" (owner, 2026-12-11)
- **Rule:** The new dogfood starts at the smallest seed that can carry an order, the switch, aimed at 12-31 with its sitting booked then (fallback 01-02); full v0 (D-12) follows in late January or early February, each accepted item unbuilt by 12-31 getting its own entry (D-02). The levers are a big Linux build machine, more coordinator lanes and a fast gate first, and the plan salvages existing code; with no other machine yet, phase 0 builds on the Mac, Windows waits until after the language (the Machine language [reading]), and the Pi may join earlier if needed.
- **From:** items 4, 50, 51, 56 · **Tag:** owner

### D-12. What v0 holds
- **Owner:** "Everything in v0" (owner, 2026-11-24)
- **Rule:** v0 is reached on ruling 47's seven gate items, publication after it; everything ruled stays in v0, machines, accounts and usage added where measurement shows they help, and metrics stay outside the gate. v0 ends with the controller on the Pi (D-35) and holds `when:` conditions and rate limits (D-29), the cloud's language (D-22), the peer language (D-24) and the 1Password store (D-54); four deferrals have entries (D-64 to D-66, D-75).
- **From:** DEC-005, 016, 073, 182; items 62, 68, 72 · **Tag:** owner

### D-13. The build box on AWS
- **Owner:** "1, but when conduit is functional should be able to deploy agents there too" (owner, 2026-12-11); "Decide at stage B" (owner, 2026-12-12)
- **Rule:** The build box would be an AWS account, building and testing only, with no login, becoming a `cloud` Machine whose guests host Instances once Conduit works; nothing is rented until measured merges per day fall below orders built (D-60), and the region is profiled once access is granted. Its Linux leg is advisory: a failure is a finding with one recorded fix turn, the Mac's gate decides, and merges go ahead while the box is down. Whether Agents run on a cloud account the owner does not control is decided at stage B.
- **From:** items 57, 63, 68, 87 · **Tag:** owner

## 4. Words

### D-14. The glossary
- **Owner:** "Retire; folder conduitd/ (Recommended)" (owner, 2026-12-11); "'controller operation' and 'hook' (Recommended)" (owner, 2026-12-12)
- **Rule:** The spec's *run* becomes Instance, its *instance* object (made from a template; a rule covering both says template or object), *node* Machine, and the controller's *connection* to a server channel; *engine* is retired (the folder is `conduitd/`, the deciding role `controller`), and the Pool `system` becomes `core`. A controller operation is one the controller serves; a hook is defined by the core package, served by a package and called by the controller (the sign-in, model-account, sign-out and guard hooks); *core operation* disappears. A system is the whole: one root, controller, store and identity, containing what it controls and reaching outside only through its Resources; the Machine kinds are `computer`, `container-host`, `vm`, `printer`, `sandbox` and `cloud`, and runs-on, resides-on, enforcing, trusting and speaks are not used.
- **From:** items 7, 14, 36, 55, 56, 80 · **Tag:** owner

### D-15. The naming round's names
- **Owner:** "Yes, Fleet stays for Agents" (owner, 2026-12-11)
- **Rule:** `conduitd`'s roles are `controller` and `machine` (the machine role, never the Machine service), named in each computer's one file, `conduitd.yaml`; *placed* covers everything with a Machine, *runs* only what has an Instance; the cloud account's kind is `cloud`; `isolation: none` is native; and `providerId`, on Machines and Instances, holds the provider's ID. Instance IDs are opaque and time-sorted, labeled like `worker-7@mac-docker`, in the states `starting`, `running`, `stopping`, `ended`, `unknown` and `lost`; a Type offers protocols and capabilities; a standalone Conduit's ends are `consumer:` and `target:` (`to:` only inside `consumes`); the core Type is `web-service.v1`, field `hostnames`; the usage check before each turn is the guard (`guard`, `guard-hook.v1`, `guard-report.v1`), and admit means only letting a Machine or client in. Fleet stays the group of Agents (one each for now, its authority later), the network route is a link, the 300-second rule is `lease: 5m` (state `disconnected`, end cause `lease-ended`), and the home folder's variable is `CONDUIT_HOME`.
- **From:** DEC-017; items 55, 74 · **Tag:** owner

### D-67. Casing
- **Owner:** "Keep: MCP/JSON Schema style (Recommended)" (owner, 2026-12-12)
- **Rule:** Conduit's casing follows MCP's and JSON Schema's: kinds are PascalCase (`Agent`, `Resource`), keys camelCase (`providerId`, `identity`, `endCause`), and every value lowercase with hyphens. Kubernetes' PascalCase values are not used.
- **From:** item 79 · **Tag:** owner

## 5. Machines and Instances

### D-16. Machines, declared and admitted; devices
- **Owner:** "1. A kind of its own definitely / 2. Declared by user" (owner, 2026-12-11)
- **Rule:** Machine is the seventh family, replacing the node: the owner declares each (a computer, a VM, a printer, a TV, a cloud), its provider gives its facts, tooling may propose one, the owner admits each, and the controller never launches or ends one; a computer joins by `conduit machine token M`, `conduitd machine join LINE` and `conduit machine admit M`; a device is a Machine that runs nothing, a keyless one confirmed by the owner after an admitted computer discovers it. Admission keeps the fingerprint read on the machine and a unique hostname, another party's machine is never a Machine (D-24), a keyless device is a recorded weaker check, and cloud guests are admitted by their account's provider (D-22) [reading]. Resources on a device reach its own API or run on its host [default].
- **From:** DEC-199 (its hostname rule), 200; ENR-005 to 007; `IN_FORCE.md` line 269; items 5, 27, 55 · **Tag:** owner

### D-17. Instances, and what is placed on a Machine
- **Owner:** "Resources once; Agents wait (Recommended)" (owner, 2026-12-11)
- **Rule:** An Instance is the running copy of an Agent or Resource on a Machine, with its own ID; a thing runs on a Machine when it has an Instance and is otherwise only placed there (a folder, data, a device); a Machine's provider reports its status, the owner declares the Resources placed on it, and discoveries are suggestions the owner adds. `conduit instance start` and `stop` start and stop one, applying a document never starts one, and after a controller restart Resources get a new Instance once, by themselves, while Agents wait for `instance start`. An object has at most one Instance in v0, ending on a pause, drain or cloud reclaim without ending the Agent, and inspecting a Machine lists its Instances and Resources [default].
- **From:** DEC-115; items 6, 9, 10, 58, 66 · **Tag:** owner

### D-68. How an Instance ends
- **Owner:** "I prefer the simpler words with codes and reasons, let’s discuss"; "Drained, Paused, Reclaimed" (owner, 2026-12-12)
- **Rule:** An ended Instance carries, as in Kubernetes, `endCause` (a code), `endMessage` (one human sentence) and, where they apply, `exitCode` and `signal` (the owner's codes and reasons [reading]). Its causes are `stopped` (by root's `conduit instance stop`, the record naming who), `exited` (its program ended by itself), `out-of-memory`, `conduit-closed` (a Conduit it needed closed, a folder grant's expiry included), `retired` (its object was), `machine-stopped`, `controller-restarted`, `lease-ended`, `start-failed` (it never reached running), `expired` (its maximum lifetime) and `proxy-exited` (its egress proxy died, so it was stopped), with `drained`, `paused` and `reclaimed` later.
- **From:** items 55, 74, 79 · **Tag:** owner

### D-18. Every Type states `machine:`
- **Owner:** "many resources and agents may not need a machine to run" (owner, 2026-12-11)
- **Rule:** Every Agent and Resource Type states `machine: none` or `machine: {kinds, platforms}`; silence is rejected, and every package Type is restated. A package may ship per-platform programs in one archive, each run only on a matching Machine after its digest is checked there.
- **From:** DEC-049; item 8 · **Tag:** owner

### D-19. Hosts, guests and placement
- **Owner:** "The placer's Conduit (Recommended)" (owner, 2026-12-11)
- **Rule:** A guest Machine names its `host:`, placement forms a tree rooted at the controller's Machine, and in v0 placement names the Machine, the controller never choosing. Placing work needs the placer's Conduit to the Machine: root holds a default Conduit to each, checked at registration and at each Instance start, closing it stopping new placements there; Machine-level Conduits, shared by its Instances, are allowed beside each Agent's own, largely for Resources outside the Machine's control, and a Machine holds no Conduit to what it hosts. Placement never names a cordoned Machine: new model work there reports unavailable, naming the cordon, and turns in progress finish.
- **From:** DEC-201; items 11, 13, 18, 19, 56 · **Tag:** owner

### D-20. Isolation, trust and neighbors
- **Owner:** "You mark it; alert only (Recommended)" (owner, 2026-12-11)
- **Rule:** Isolation is a fact of the Machine's Type (`isolation: none`, `container` or `vm`), placement is the owner's trust control, and each Instance shows isolated, shared or native (D-04). An isolated Machine uses a runtime only Conduit uses where possible; otherwise the machine role lists every neighbor and socket holder, and the app shows the isolation as shared with that many neighbors. The owner marks a Machine meant to be Conduit's alone, by a field confirmed at admission; a neighbor there puts a card before the owner and shows the isolation as shared, refusing nothing.
- **From:** ruling 84; items 12, 44, 65, 66 · **Tag:** owner

### D-21. Docker on the Mac, the first isolated Machine
- **Owner:** "Container is the boundary (Recommended)" (owner, 2026-12-11); "Codex worker and verifier (Recommended)" (owner, 2026-12-12)
- **Rule:** The Mac runs Docker Desktop, Rosetta and its Kubernetes off, file sharing narrowed to the minimum; its VM is the Mac's first isolated Machine, a guest with `isolation: container`, Conduit's alone for now (named `mac-docker` [default]). Working folders are Docker volumes, never shared Mac folders, and inside a container Codex runs with its own sandbox off. The first container Agents at the switch are the Codex worker and verifier, signed in by device code into a login volume (D-39); the Claude Code reader follows once its container login route is researched.
- **From:** items 6, 37, 38, 39, 81 · **Tag:** owner

### D-22. The cloud
- **Owner:** "One by one now, templates later (Recommended)" (owner, 2026-12-11)
- **Rule:** A cloud account is a Machine of kind `cloud` (Type such as `aws`), admitted once with a `quota`; its `vm` guests are declared one by one (templates later), per-task services are kind `sandbox`, its provider admits each guest within the quota, and the language is in v0, Agents right after (D-64). No cloud work runs while an Agent runs uncontained on the controller's Machine; a cloud credential is temporary, a secret Resource scoped to one launch template and tag, one per account, never a fallback; guests have no instance profile and use IMDSv2 with hop limit 1; EC2 guests are reached through AWS Session Manager; spot comes only after the cordon, for short turns. The region, the `credential` Resource carrying DEC-209's rules, the quota's fields, the guests' life and a guest's evidence are [default].
- **From:** DEC-159, 200, 209 (amended for cloud guests only); DEC-208, 210; ENR-005 to 007; items 28, 55, 66, 68 · **Tag:** owner

### D-23. Remote machines: the claim rule, Windows, the Pi
- **Owner:** "Plain arm64 node, no login (Recommended)" (owner, 2026-11-24); "Does not count" (owner, 2026-12-11)
- **Rule:** No remote machine support is claimed before a test across two machines; the Windows computer is Conduit's whenever it is on and not paused, the owner saying pause and resume, and a rented machine may stand in. The Pi joins as a plain linux/arm64 Machine with no model login, test builds allowed. A root Interface elsewhere waits until Agents are confined, which binds the move to the Pi, but the coordinator does not count and keeps its direct route on the Mac until the move (then a client over the network [reading]).
- **From:** DEC-205, 206; rulings 72 point 3, 75 C4; `IN_FORCE.md` lines 258, 274; item 66 · **Tag:** owner

## 6. Peers

### D-24. Peers
- **Owner:** "No: Resource + Interface (Recommended)"; "An imported Resource (Recommended)" (owner, 2026-12-12)
- **Rule:** A machine is the owner's because the owner controls it, and another party's machine is only ever a peer; across parties a relationship is two halves, each opened and closed by its own controller, over https or an outbound connector, never a shared overlay, with no capability tokens in v0; the peer language and spec are written in v0, the protocol built after (D-65). A peer is no eighth family: a core `peer.v1` Resource holds the relationship (the peer's address and trust), an Interface represents the peer acting here, and a Conduit names an object in the peer through an imported Resource, made from that object's Type at the same pin, with `import:` in place of `machine:`. Where both systems are the owner's, the peer's root template names the owner's root Interface (D-69).
- **From:** `IN_FORCE.md` lines 262, 263; items 68, 86 · **Tag:** owner

### D-69. The owner's Interface in the owner's other system; the carried peer rulings
- **Owner:** "Operate + confirmed person-only (Recommended)"; "Let’s carry them" (owner, 2026-12-12)
- **Rule:** In the owner's other system the owner's root Interface may declare Machines, register Agents, start and stop Instances, install only releases whose exact digest the owner approved there, and make person-only acts, each confirmed with the owner's confirmer key enrolled there (D-72); trust-changing acts (admitting Machines or clients, join tokens, declaring a Machine lost) happen only at that system itself. The archived peer rulings carry in the new words: in v1, tokens are OAuth tokens bound to the receiving controller, and receiving-side consent comes; A2A, ANP and NANDA are watched, none adopted in v0; a partner's caller chain is recorded, never used for access; and the peer's root template names the owner's Interface.
- **From:** DEC-162; ruling 51 decisions 6, 9, 10; ruling 62 C3, C4; ruling 68 point 3 (narrowed); item 86 · **Tag:** owner

### D-70. Pairing
- **Owner:** "Typed fingerprint, then refresh (Recommended)"; "pair (Recommended)" (owner, 2026-12-12)
- **Rule:** First trust is a fingerprint of at least 100 bits (20 characters) of the peer's trust bundle, typed by the person after reading it over a route an attacker does not control; then the bundle refreshes itself (SPIFFE federation). The noun is `peer` and the verb `pair`, each side pairing its own half through `conduit peer line`, `pair`, `list` and `remove`; pairing is a person-only act (D-41), admit staying for Machines and clients (D-15). Calls between systems pass one peer egress and one ingress per system, on the controller's Machine: one place to record and to cut.
- **From:** item 87 · **Tag:** owner

## 7. Conduits and enforcement

### D-25. One Conduit object gives all access
- **Owner:** "one consistent conduit object with protocols for all grant access" (owner, 2026-12-11)
- **Rule:** One Conduit object gives all access: a Resource's Type offers protocols under `protocols:`, a Conduit names one with `protocol:`, and opening a Conduit is the grant, which reopens DEC-151. v0's protocols are mcp, filesystem, git and whole-host http (only for a Resource that names its hosts, shown as whole hosts with TLS unread); bounded http and ssh come later, and an implementation serves every protocol its Type offers. The spec says plainly that a Conduit bounds what may cross each connection and does not follow data between Conduits, and the app warns when one Agent's Conduits combine private data, untrusted input and an outward connection.
- **From:** DEC-012, 151; items 15, 23, 26, 56 · **Tag:** owner

### D-26. Never coarse; Resources as managed connections
- **Owner:** "Agents should never be given coarse access to anything." (owner, 2026-12-11)
- **Rule:** Agents get access to Resources, never coarse access (always to one bounded Resource [reading], modeled narrower where a protocol is coarse [default]). Resources can be managed connections (holding an address, protocols and a credential [default]), and Agents never hold credentials, except the model login (D-39).
- **From:** DEC-019; items 16, 17 · **Tag:** owner

### D-27. Enforcement
- **Owner:** "2. B sounds correct" (owner, 2026-12-11)
- **Rule:** Every protocol, MCP included, is enforced at the consumer's Machine, the controller being the control plane and machine roles the data plane (its own objects, the owner's asks and the records' home staying central [default]); enforced means five layers for every protocol (reach, credential, operations, arguments, and limits, asks and records), each protocol defining its operations and arguments. Placing work is the owner's trust control: on an isolated Machine work is enforced, non-MCP Conduits through the container (and an egress proxy [default]), on a native one only recorded; the owner rejected MCP failing closed when the controller is unreachable. MCP Conduits keep working within the lease (D-35), test 9 (D-04) replaces the rule that in v0 every restriction is mediated, and on native Machines non-MCP Conduits are declared and recorded [reading].
- **From:** ruling 40 point 3f; `IN_FORCE.md` line 28; items 20, 21, 25, 65 · **Tag:** owner

### D-28. MCP requests from server to client
- **Owner:** "Drop both from v0" (owner, 2026-12-11); "Hold, then hand back (Recommended)" (owner, 2026-12-12)
- **Rule:** Sampling and roots are dropped from v0, with no sampling grant or roots in the language until a server needs them; the gateway's guard (D-30) refuses a server's sampling and roots requests, explicitly and recorded. Elicitation goes to the owner's app wherever the server speaks MCP 2026-07-28, except routine ones a Conduit lets its Agent answer (`elicitation: agent`, built in v0 with a safety rule: sign-in, sensitive and URL-mode questions, forms asking for secrets and forms with no fields always go to the owner). A waiting elicitation holds the call up to a bound below the client's time limit, then on a 2026-07-28 session returns `input_required` with a held state, the retry getting the answer by exact match; on an older session it is refused explicitly and the question withdrawn, a later call asking again.
- **From:** items 22, 60, 70, 82 · **Tag:** owner

### D-29. Conditions and limits
- **Owner:** "when: and rates in v0 (Recommended)" (owner, 2026-12-12)
- **Rule:** Conditions are CEL `when:` expressions on each allowed operation, with rate counters at the gateway and server filters for data-dependent rules, both in v0 as agentgateway's CEL rules and rate limit; tool-definition pinning waits (D-75). CEL is the `cel` crate, each `when:` checked at registration, an evaluation error a refusal, and a budget capping each check [default].
- **From:** items 24, 60, 68 · **Tag:** owner

### D-30. The MCP gateway
- **Owner:** "Agentgateway plus small guard but we should eventually build our own, this is a stopgap" (owner, 2026-12-12)
- **Rule:** agentgateway, pinned, enforces MCP Conduits on each Machine (tokens, tool lists, CEL conditions, rates, and its rule stopping a client's answer to a stripped request); Conduit adds asks and elicitations to the app through its hook (`ExtMcp`), and the gateway's guard where the server gate meets the server (D-71), a stopgap until we build our own gateway, learning from agentgateway (both after v0 [default]). A tool the Conduit does not list is hidden, and a call to it is refused, naming the Conduit, the operation and the rule. The pinned clients are measured in containers before the gateway order; nothing is posted to agentgateway's project.
- **From:** items 60, 70, 76, 82 · **Tag:** owner

### D-71. The gate in front of a server
- **Owner:** "Combination, program by default (Recommended)"; "Gate should not be irrevocably tied to only docker" (owner, 2026-12-12)
- **Rule:** The server gate, through which the machine role reaches an MCP server's Instance, is a program by default and a library too: its contract is in the spec, one crate builds both, the gateway package ships the program for any Machine provider to start next to a server Instance (Docker now, a VM or native provider later), a Rust provider may embed the library, and one test suite covers both. Calls through the gate share one session, and MCP 2026-07-28 passes it. It is never tied to Docker alone, though the docker package is bundled for now (D-54).
- **From:** item 82 · **Tag:** owner

### D-31. Asks, health and history
- **Owner:** "Allow both (Recommended)" (owner, 2026-12-11)
- **Rule:** An Agent may ask for access it lacks: a pending action that permits nothing, which root declines or answers by opening exactly that access (`conduit answer ACTION open` or `conduit open --ask ACTION`, one code and one record); only an ask's answer opens a Conduit, the grant ending at the shorter of the ask and 24 hours (root choosing 10 minutes to 14 days), a folder grant's Instance ending after its current invocation, records and the Conduit's `answers` naming the ask, and the ask carrying no reason, the Agent giving it in its reply. A Resource's implementation reports health as conditions its Type names; the controller shows them and acts on none. An Agent speaks to the owner only in replies, readable through `history.v1` without tool calls, file contents or usage; asks, health and history are in v0.
- **From:** DEC-064, 066, 067, 079, 082 to 084; items 59, 65 · **Tag:** owner

## 8. `conduitd`, the network and durability

### D-32. `conduitd` and the machine role
- **Owner:** "Built in for v0 (Recommended)" (owner, 2026-12-11)
- **Rule:** `conduitd` is one program with the roles `controller` and `machine`: one Machine is the controller, each other computer runs the machine role, which connects out, enforces locally and never decides access, built into the controller in v0 and a separate service from the network stage, before the Pi move; it ships per OS as packages, the owner runs the join, and standbys hold a store copy. `conduitd run` runs the role its file names, `start`, `stop` and `status` wrap launchd and systemd, `restore` (later `export`, `import`, `promote`) acts on a stopped store, a launchd job runs the controller on the Mac, plan, apply and author later become an Interface package, and the agent kit is part of the controller and runtime. The controller decides access, keeps the store and records, signs identities and leases out Conduits; the machine role (the computer Machine's provider [reading]) starts Instances, runs a per-Instance egress proxy and MCP gateway and injects credentials; the launchd job keeps the Mac awake during a turn [default].
- **From:** DEC-106, 146, 178, 193; items 29, 30, 39, 49, 59 · **Tag:** owner

### D-33. The network: endpoints, identity, links
- **Owner:** "Generated at first start (Recommended)" (owner, 2026-12-12)
- **Rule:** The controller declares its Machine and endpoints under its identity, the `conduitd.yaml` key `identity`: `spiffe://TRUST-DOMAIN/conduit/controller`, the trust domain generated at first start from at least 128 random bits, written into its certificate and every token's audience, and fixed for the store's life, the Pi move included, the system's name (such as `home`) a separate label. It runs its own TLS and certificate authority with Conduit identity on every channel; links are pluggable (direct built in, Tailscale one address) toward connecting from anywhere; v0 offers LAN and Tailscale addresses, nothing public, the Pi later getting a port forward and a DNS name on a domain the owner would buy (identity never judged by address [reading]). Mutual TLS, a Machine's admitted key as its lasting identity with short certificates, a machine role's reach stated openly, credentials minted per use where possible, Instances reaching the controller only through their machine role, nothing decrypting on the way, and SSH as a candidate link are [default].
- **From:** ruling 77 points 1, 3; items 31, 35, 55, 74, 80 · **Tag:** owner

### D-34. The local route
- **Owner:** "Owner-only Unix socket (Recommended)" (owner, 2026-12-12)
- **Rule:** On the controller's computer the CLI, root's helper and later the owner's app reach the controller through a socket file only the owner's user can open, which containers cannot reach; the loopback http listener goes, and so does root's helper token that never expires. A connection with no client key is root's helper, and the CLI presents the owner's client key for person-only acts (D-41); mutual TLS for remote clients comes with the network stage.
- **From:** DEC-129, 131; item 67 · **Tag:** owner

### D-35. Durability, leases and epochs
- **Owner:** "3. yes, extending this will be  a large focus of v1" (owner, 2026-12-11)
- **Rule:** The controller runs on the Mac, then moves to the Pi inside v0 as the durability test, its store following under the controller's identity (D-33) by `conduitd export` and `import`, which is not migration code; a standby comes next, and replication needs a majority of always-on voters, which a small witness can supply. Leases bound how late a revocation lands: a `disconnected` Machine stops what it enforces when its `lease` ends (5 minutes by default, set per Machine); epoch fencing is in v0, each failover raising the epoch and machine roles obeying only the highest seen, the owner setting how much history a failover may lose and how long the system may be down; self-fencing and signed promotions come later (automatic failover being a v1 focus [reading]). The owner promotes the standby, a lease is an absolute end time on a clock that counts sleep, and the epoch rises on a planned move or an owner-confirmed failover and travels on every instruction, lease and record [default].
- **From:** items 32, 33, 34, 43, 55, 62 · **Tag:** owner

## 9. The store

### D-36. The store
- **Owner:** "Yes, but SQLite default at the switch" (owner, 2026-12-11)
- **Rule:** The controller's state is the Resource `store` of the Pool `core`, behind one small interface; a startup file read before any state (`conduitd.yaml` [reading]) says where it lives, picks `store: file` or `store: sqlite` and names the secret store holding the signing key (`secrets-file`, D-54); moving, unlocking and restoring act on a stopped store. SQLite, its own crate with one test suite for both, is built alongside in a free Rust slot without moving 12-31, and is the default at the switch if merged in time, else the file store is; until the switch a new State field enters with a default and the file store's marker moves only on a declared break; the store reports its size and warns, refusing nothing; finished requests are kept for now, with a study before v1; archives are kept once by digest; an Instance's leftovers go when it ends. The folder key is `storeDirectory` [default].
- **From:** DEC-138 to 142, 144, 145, 148; items 62, 72, 75, 81 · **Tag:** owner

## 10. Secrets, values, logins, confirmation and model access

### D-37. Secrets
- **Owner:** "Clients and helper, but helper should be deprecated later and only used for testing" (owner, 2026-12-12)
- **Rule:** A secret is never shown (in inspect, records, logs or anything an Agent sees) and never stored by Conduit: a document names a secret Resource, which names an outside store; every secret store reads one secret at the moment of use and, through its own program on its Machine, writes one for `conduit secret set NAME` (typed, never echoed), the clear value passing only in memory and the act recorded without it. A Resource reads a secret only through a Conduit to the secret Resource (`get-secret.v1`, no protocol, opened only by root; the write is `set-secret.v1` [default]); a person reads one through an admitted client of the owner's, each read confirmed (D-72) and recorded without the value; root's helper reads only for testing, to be deprecated; never over MCP or to an Agent. The file store works only in one secrets folder per Machine (`secretsDirectory` in `conduitd.yaml`), naming secrets by entry, not path; the keychain store reads a dedicated keychain only, never on a network port.
- **From:** DEC-014, 036, 153, 155; items 58, 61, 65, 72, 81 · **Tag:** owner

### D-38. Private values
- **Owner:** "conduit value set/list/unset" (owner, 2026-12-11)
- **Rule:** A value is private but shown, kept in Conduit's store and written into objects: a system's values are `value.v1` Resources, the one object made outside documents, registered only by root by the owner's hand (D-41), named by documents under `values:` and managed by `conduit value set`, `list` and `unset`. `set` shows the value typed and saves it only on y, and a value Resource states `machine: none` [reading].
- **From:** DEC-076, 160; item 58 · **Tag:** owner

### D-39. Shared logins
- **Owner:** "The whole point of conduit was to streamline logins and have shared authentication flows." (owner, 2026-11-19); "Device code via Conduit" (owner, 2026-12-12)
- **Rule:** Shared, streamlined sign-in is the point of Conduit: a model account is its login Resources, Pool-owned, one per account per Machine, holding its levers and limits; a Fleet owns only Agents, and only login Resources sign in; a subscription login lives in one login volume per account, mounted into that account's Instances, shown as sharing a login; an Agent names the Conduit to its login Resource with the key `login`. Containers sign in by device code through Conduit's own sign-in route, built before the switch, into each login volume; a contributor's Agents use only the contributor's accounts.
- **From:** DEC-015, 042, 078, 116, 121, 122; items 17, 71, 74 · **Tag:** owner

### D-40. Logins for tests, and added logins
- **Owner:** "for now claude is the operator." (owner, 2026-12-11)
- **Rule:** Tests of isolated Docker packages or pieces of Conduit use the Codex account (the everyday Codex login [reading]), Claude operating; new accounts join after the escape test as usage runs out; no login is ever mounted in a Docker window (owner, 2026-12-13). Tests use the container's own login volume [reading]. An added login signs in fresh into its own volume, never onto the Mac; what a Codex probe in Docker proves becomes an order, never a script; and no test run reaches the owner's real credentials, the macOS Keychain included [reading].
- **From:** items 54, 57, 70, 71, 78, 101 · **Tag:** owner

### D-41. Sign-in, admission and person-only acts
- **Owner:** "admitted clients also should allow for these commands, that's main utility of an interface/client" (owner, 2026-12-11)
- **Rule:** Sign-in is a pending action for the owner alone, and no model runs a sign-in or admission; person-only acts (`machine admit`, `lost` and `token`, `sign-in`, `value set`, `secret set`, reading a secret (D-37), `client admit`, `peer pair`, answering admissions and sign-ins) are open to every admitted client of the owner's with a person confirming by a confirmer key (D-72), never to root's helper; the coordinator applies Machine documents through root's helper, admission staying the owner's; a program a model drives gets its own Interface, until then acting as root through the CLI. Enrolling or revoking a confirmer is person-only too [default]. While dogfooding and testing the coordinator has that access, its `secret set` and a typed y serving only test values. An Agent calls only through its own Conduits, and until the owner withdraws the exception the coordinator's person-only acts are recorded as its own, never touching the owner's sign-in, codes or credentials [reading].
- **From:** DEC-022, 128, 133; items 59, 72, 85, 87 · **Tag:** owner

### D-72. Confirmation from any device
- **Owner:** "Or can run the client for it."; "The controller, via confirmer keys (Recommended)" (owner, 2026-12-12)
- **Rule:** A person confirms a person-only act from any device running a Conduit client, whatever the arrangement (the controller on the Pi, the client on a phone), and the controller verifies presence itself through confirmer keys: each confirming device enrolls a hardware-held key that signs only after biometrics or a PIN; the act creates at the controller a challenge bound to it (its hash, the requester, an expiry, a nonce); the controller writes the prompt; any enrolled device may approve; and the controller checks the signature, so one act's signature never authorizes another. In a cross-device approval the approving device shows the controller's text of the act, and the owner picks the number the requesting device shows. The client contract gains controller operations to enroll, list and revoke confirmers, and a confirmation challenge and answer, which every person-only operation takes instead of a claim that a person is present.
- **From:** items 83, 84, 85 · **Tag:** owner

### D-73. Confirmers: kinds, enrollment and recovery
- **Owner:** "Device keys + security keys (Recommended)"; "Init + approve-from-device + codes (Recommended)" (owner, 2026-12-12)
- **Rule:** v0's confirmers are device keys (the Mac's Secure Enclave, through a CLI helper and the app) and security keys over CTAP2, phones joining once the mobile client exists and passkeys once the owner's domain does; the contract takes every kind from the start, and nothing in v0 needs a domain or a developer account (subject to quick platform checks [default]). The first confirmer is enrolled at `conduitd controller init` by the person at that machine, later devices are approved from an enrolled one, recovery codes are printed once at init and kept offline, and the controller's console is the last resort. Confirmer changes take effect at once, with notices, and only at the system itself (`localOnly`, like D-69's trust-changing acts); the match number goes only to the process that asked, with a token the final act must carry, signatures checked before the pick or a security key's counter; the Mac's key handle is a 0600 file, wrapped in a keychain item once the CLI and the app are development-signed; a lock stays until cleared, only on the device that asks; the console may admit one client for recovery; prompts show the exact expiry; Android Protected Confirmation counts as unavailable; test systems may share the Mac's Docker Desktop, kept apart by trust-domain labels; and the promise prefix is CNF [default]. Later research fills in details only [default].
- **From:** items 85, 89 · **Tag:** owner

### D-42. Model access
- **Owner:** "we should support every subscription type" (owner, 2026-11-21)
- **Rule:** Model access is by subscription, every type supported, and no Agent holds a model service's API key. API access comes later, only through a declared gateway route, and an API key is never a fallback: when an allowance runs out, workers pause and the owner is told.
- **From:** DEC-019, 042; ruling 83; item 42 · **Tag:** owner

### D-43. Usage and the guard
- **Owner:** "changing the settings manually is against the whole principle!!" (owner, 2026-11-24); "allow / hold (Recommended)" (owner, 2026-12-12)
- **Rule:** In v0 every turn reports the usage limits its client saw; the controller keeps the newest per window on the Agent and its login, adding nothing up and relaying nothing to the model; each turn's record carries its tokens, model and client version and names its Fleet and login; totals are a UI's; the report's shape stays in core. The guard is declared on the login Resource and tuned by explicit flags, usage credits among them, each login's package defining its levers and measures and the controller trusting its report, and no Agent tunes a login's levers; it checks before each call that starts model work, a started turn running to its end, and its verdicts are `allow` and `hold` (as in `paidUsage: allow` and `whenUnknown: allow | hold`). The spec's third `whenUnknown` value, `one-trial`, stays, as built [default]. Conduit tracks usage itself; no admin-console change serves as a guard (which bounds every first sign-in, D-39 [reading]).
- **From:** DEC-047 (part), 077, 093, 094, 104, 117, 119, 120; items 80, 90 · **Tag:** owner

## 11. Interfaces, clients and apps

### D-44. The command line
- **Owner:** "Conduits as default noun (Recommended)" (owner, 2026-12-11)
- **Rule:** The CLI, `conduit`, is one client of root's client interface: noun first, Conduits the default noun (`list`, `inspect`, `open`, `close`, `call`), a closed list of system verbs (`apply`, `plan`, `remove`, `records`, `pending`, `answer`, `sign-in`), every other family under its noun (`machine`, `instance`, `package`, `client`, `value`, `secret`, `peer`), no bare verb guessing another family, any new top-level word going to the owner, and output always JSON lines. Confirmers have the top-level noun `confirmer` (owner, 2026-12-13). `apply` exists from the first build and starts nothing; until the plan returns after the switch it refuses a changed template; `submit` and `register` go, and `replace` merges into `apply` after the switch. The controller owns a long turn: `call --detach` prints an ID, `call --wait ID` rejoins, `call --cancel ID` cancels, on MCP tasks if they fit.
- **From:** items 55, 56, 58, 59, 87, 100 · **Tag:** owner

### D-45. A UI is a package; Conduit's app; the second contributor
- **Owner:** "Built here" (owner, 2026-12-12)
- **Rule:** A UI is an Interface package held to the promises of any client. Conduit's app is built here, a first-party package after the switch that the second contributor may join; it reuses the contributor's app's ideas, not its code, holds its own key (D-47), makes person-only acts with a person confirming (D-72), and tracks the dogfood's work once its first screens exist; the CLI, not a web proof, proves the client contract. A contributor's trial on the owner's controller comes after the network stage, remote over mutual TLS with their own key and read-only, with no early local route; a contributor may run their own controller and accounts, working together across systems being the peer route after v0 (D-65), and their Agents run only on their own machines; a contributor's proposed change to the spec, the controller, the client contract, this log or the way of work goes to the owner; and outside clients are not bound by the Rust rule.
- **From:** DEC-086, 087, 092, 101, 109, 110, 217, 218, 219; items 41, 51, 69, 77, 83 · **Tag:** owner

### D-74. The app's stack
- **Owner:** "Rust core, then hardened Tauri 2 (Recommended)"; "A second Claude account" (owner, 2026-12-12)
- **Rule:** The app is a Rust core first, `conduit-client` (the client crate the CLI also uses) plus the app's logic, which shows each confirmation's prompt as the controller wrote it and takes an act's details from the controller's pending action, never from the page, then a hardened Tauri 2 shell; if the second contributor leads the screens in another toolkit, the shell may switch before the app order, the core staying the same. Each window may call only its own commands, and an ask grant takes a one-click native dialog whose text Rust builds. The change feed is built before the switch, by Codex until the second Claude account signs in (D-10); that account takes the client and UI orders (`conduit-client`, the feed, later the app [reading]).
- **From:** items 73, 83 · **Tag:** owner

### D-46. Client endpoints, and what only a person may see
- **Owner:** "Special, admitted clients only (Recommended)" (owner, 2026-11-23)
- **Rule:** The controller renders nothing and exposes endpoints: every controller operation is also served over HTTP with MCP's checks, decisions and records (MCP staying for Agents), each Conduit key as one `Conduit-` header and the outcome as one header beside an honest status and an RFC 9457 body. Sign-in codes, a joining Machine's fingerprint and approvals go only to an Interface's client, never to an Agent, root's helper or, in v0, another Interface's client; the records export and the codes read serve root's admitted clients only, the secret read is as D-37 says, each use recorded; the coordinator also reads records through root's helper until the models' Interface can read what it may inspect. The CLI takes a client credential only by flag, and an Interface client adds no rule of its own.
- **From:** DEC-075, 103, 136 (R1, R2, R5, R6), 154, 156, 158; items 59, 72 · **Tag:** owner

### D-47. The owner's app and client credentials
- **Owner:** "Own key, admitted like a Machine (Recommended)" (owner, 2026-12-11)
- **Rule:** The owner's app is a client of root, becoming an Interface of its own one opened act at a time; outside home it holds its own key, admitted once by fingerprint, with no long-lived token (the same key serving it at home [reading]). Other local clients, until the network stage, get one token each, handed over as a file, expiry a documented gap with a fixed and an idle end once it comes.
- **From:** DEC-074, 125, 126, 127; item 31 · **Tag:** owner

### D-48. The models' own Interface
- **Owner:** "By Fleet, no self-sign-in Types (Recommended)" (owner, 2026-11-23)
- **Rule:** An Interface other than root registers Agents only into a Fleet it holds, on a login root opened to it, never one that signs itself in, and sign-in, admission, admitting clients, purging records and declaring a Machine lost stay the owner's. It gives only secrets root names to Resources root registered, installs only digests the owner approved, acknowledges lapsed-login notices for its Pools, reads only records it may inspect, and replaces only its own templates.
- **From:** DEC-159, 161 to 165 · **Tag:** owner

## 12. The language and packages

### D-49. The spec's form, and what the purge takes from it
- **Owner:** "Always qualified (Recommended)" (owner, 2026-12-12)
- **Rule:** The spec keeps layered promises, each with a case that can fail, and its names in `spec/names.yaml`, edited in place; its confirmed parts stay, in the new words [reading]. There is no grouping shorthand; a request whose record cannot be kept reports unavailable, naming the promise (unknown if already dispatched); Pool entries are deleted (a package restores them from the tag); `remote` implementation items wait for the first hosted MCP server; plan and apply's own rules are deleted until the plan returns after the switch, CON-008's close cascade staying; and NAM-024 stays with NAM-025 merged in, binding from the switch, after which a breaking change takes a new `.vN` name. Spec text uses US spelling (quotes keep theirs) and never a bare account (model, cloud or service account), wire names included: `signIn.modelAccount`, `model-account-hook.v1`, the output `modelAccount`.
- **From:** DEC-006, 007, 009, 012, 013, 020, 044; items 65, 74, 81 · **Tag:** owner

### D-50. Promise IDs
- **Owner:** "Renumber only movers (Recommended)" (owner, 2026-12-11)
- **Rule:** The spec is not rewritten, and placement, enrollment and providers become the `machines`, `instances` and `logins` files; a promise keeps its ID while it stays in its family, even reworded, one moving to another family or reading as Instance (INS) takes that family's prefix, and new families take MCH, INST, PROTO and LGN. One invertible map runs with the glossary map over `spec/`, `conduitd/`, `conformance/` and `packages/`; no number is reused, a check refuses an ID that existed at `pre-v0-reset`, and a generated index maps IDs to files. The map goes in the rename's squash message and the reset's D- entry (this one, by reference [reading]).
- **From:** item 64 · **Tag:** owner

### D-51. Pins, init and role templates
- **Owner:** "Exact digests + closure walk (Recommended)" (owner, 2026-11-21)
- **Rule:** Bare `conduit init` is dropped, `conduit package install` writing `conduit.yaml` when there is none and saying so; resolvers are researched, with no hacks; exact pins are the lock, install pins exactly and installs the missing closure, and nothing is remote in v0. Agent packages take `instructions` and `outputSchema` inputs, pinned role templates fix each role's text, schema, model and effort, and client memory, hooks, plugins, subagents and repository discovery stay off (a worker's telemetry too [default]).
- **From:** DEC-040, 047 (part), 048; items 59, 78 · **Tag:** owner

### D-52. Rust where it must be
- **Owner:** "only the runtime engine must be" (owner, 2026-11-23)
- **Rule:** `conduitd` is Rust, with no private code, and a package may be in any language. Experiments and tooling stay Rust, and orchestration around the controller is a gap written as an order, never a script, the Workflow tool's JavaScript and the Python checkers being named exceptions.
- **From:** DEC-025, 111, 132 · **Tag:** owner

### D-53. Core and the packages
- **Owner:** "Core is one package (Recommended)" (owner, 2026-12-11)
- **Rule:** Core is one package, built into `conduitd`, holding `computer.v1`, `folder.v1`, `web-service.v1`, `value.v1`, `secret.v1`, `peer.v1` and the Pool `core` with `management`, `access` and `store`, and exporting only what the controller needs; every other package is first-party, not core, in the per-package split without `git`, a contracts-only `agent` package holding the shared Agent contracts and the others under `example.org` until first publish. The crates are `conduit-controller`, `conduitd`, `conduit-loader` and `conduit-conformance`. Each package is authoritative here, published read-only to its own repository, each Rust package builds alone, and Linux programs are built in a Linux container pinned by digest, with nothing new on the host.
- **From:** DEC-021, 035, 045 (part), 051, 191, 192; items 56, 72, 86 · **Tag:** owner

### D-54. Packages bundled with `conduitd`; the secret stores
- **Owner:** "secrets-file now, Keychain later (Recommended)"; "Not yet (Recommended)" (owner, 2026-12-12)
- **Rule:** The gateway, egress and docker packages are first-party, versioned on their own, bundled with `conduitd` by default and replaceable; egress is Envoy for v0, and agentgateway may take it over once proven. The secret stores are `secrets-file`, `secrets-keychain` and `secrets-1password` (Types `file-secret.v1`, `keychain-secret.v1`, `onepassword-secret.v1`): `secrets-file` ships beside every Unix `conduitd` and holds the signing key; `secrets-keychain` joins on macOS once its program has a stable code signature, the Apple Developer Program waiting until it or the app must run on a second Mac. 1Password, inside full v0 as the third store proving stores swap (D-05), is Rust running `op` with only a service account token in a cleared environment, cache and desktop integration off, located by one `op://` reference (built after the switch [default]).
- **From:** items 60, 61, 72, 82, 86 · **Tag:** owner

### D-55. GitHub credentials
- **Owner:** "Contents + PR write, this repo (Recommended)" (owner, 2026-11-24)
- **Rule:** The `github` package wraps GitHub's own MCP server with a fine-grained token held as a secret Resource, and merging through Conduit uses a second fine-grained token with Contents and Pull requests write on this repository only, reached only by root's write Conduit. The git gateway's repository token waits until more pressing.
- **From:** DEC-034, 173, 212; item 52 · **Tag:** owner

### D-56. Releases, conformance and queues
- **Owner:** "Tagged spec, result records (Recommended)" (owner, 2026-11-24)
- **Rule:** Spec releases are tags, a package proves itself by a conformance result record, and the first tag comes at v0's gate. Each repository has its own merge queue, and the main one keeps the local gate until its CI matches it.
- **From:** DEC-185, 186 · **Tag:** owner

### D-57. Publication, license, the repository and records
- **Owner:** "Drop the removed-files index (Recommended)" (owner, 2026-12-12)
- **Rule:** The archived rulings no other entry places stand, reviewed by the owner: publication only after v0, on the owner's judgment, under Apache-2.0, the owner designating official packages and their maintainers; `main` protected, changed only through pull requests, administrators included, with no force-push or deletion; CI only on free runners; and the gate deriving private names each run, storing none. Records are judged by relevance, not kept as a perfect record: anything not currently needed is deleted, git history alone records what was removed, and no index of removed files is kept. Each piece of work has one branch and one pull request, dependent orders stacking and merging in order, and small orders on different files may share one pull request and gate run, with one record per order inside it.
- **From:** rulings 36, 46, 47, 48, 57, 58, 64 point 3, 74 point 1, 80 point 10; `IN_FORCE.md` topics 14, 15; item 73 · **Tag:** owner

## 13. How the work is done

### D-58. Ruling 92's rules, proof and testing
- **Owner:** "Adopt all eight (Recommended)" (owner, 2026-11-20)
- **Rule:** Every order names the preservation tests (D-04) it serves and, before dispatch, the existing tool that does the work or the promise that makes it Conduit's; one copying a shared thing to an Agent is refused, one over 20 KB signals that the controller should do the work, code is tested against the real binary, private values stay outside the tree, and a gap is an order, never a script. There are no read rounds on order texts; a must is a failing case or test; every turn records its tokens; each fact has one place; a scenario passes only when its access was exercised; a second implementation comes later; and until v0 the whole suite runs at most once per order and readers run only what settles a doubt. Until the switch a promise may land without a case if the register lists the order owing it one; from the switch a new promise needs a case; the gate chooses tests by what a change reaches (owner, 2026-12-13). The one read yields to D-59.
- **From:** DEC-026, 028, 033; items 96, 104 · **Tag:** owner

### D-59. Every order is read before it merges
- **Owner:** "Both, every order (Recommended)" (owner, 2026-11-22)
- **Rule:** A Codex verifier reads every order blind, and a Claude reader also reads, blind and at the same time, an order that changes `spec/`, a diagnostic, agent- or owner-facing text, or a README; one fix turn covers both, and nothing merges unread. AGENTS.md is at most 150 lines.
- **From:** DEC-030, 050, 071, 189 · **Tag:** owner

### D-60. The gate and merges
- **Owner:** "Measure first" (owner, 2026-12-11)
- **Rule:** A merge waits for the local gate's pass on the Mac; a second machine's results never decide a merge, the build box's Linux leg being advisory (D-13), and a queue may gate up to three orders as one tree once failures fall. No machine is bought or rented for the gate until measured merges per day fall below orders built per day, each gate run records the load, and the PC's offload drops out while Windows waits.
- **From:** DEC-060, 061, 062; item 63 · **Tag:** owner

### D-61. Commit identity, fragments and the parts catalog
- **Owner:** "agrees (Recommended)" (owner, 2026-11-22)
- **Rule:** Agents and the coordinator commit under the neutral work-order identity, and a human contributor under their own name, if they agree, the gate accepting commits by the contributors a root file lists, which the owner approves. Each order adds its own changelog and expected-failure fragments, counts being computed and never stored, and each part has a checked catalog entry and its own AGENTS.md.
- **From:** DEC-088, 089, 177, 190, 197 · **Tag:** owner

### D-62. The dogfood and tracking
- **Owner:** "Directly through Conduit (Recommended)" (owner, 2026-11-20)
- **Rule:** Conduit builds Conduit, directly through Conduit, in the new dogfood: every account may run Agents, growing by measurement, a usage limit pauses only that account, work never moves between accounts, there is one Fleet per track, and more Codex and Claude accounts are discussed in the dogfood. All tracking moves to a tracker reached through Conduit, in the owner's Linear workspace, `tracker` and `linear` being general packages and Linear testing the UI. Until the tracking moves, `PLAN.md` holds the work [reading].
- **From:** DEC-027, 046, 196, 215, 216, 220 (residual); items 52, 57 · **Tag:** owner

### D-63. The coordinator never ends a running call
- **Owner:** "Yes end the stalled call, Mac is plugged in now" (owner, 2026-12-01)
- **Rule:** The coordinator never ends a running `conduit call`; the owner's quoted word allowed one exception, once; DEC-221 calls the rule standing, the old log naming no first source.
- **From:** DEC-221 · **Tag:** reading

## 14. Deferrals

### D-64. Agents on cloud guests come right after v0
- **Owner:** "Language in v0, Agents after (Recommended)" (owner, 2026-12-12)
- **Rule:** The cloud's language is in v0 (D-22); Agents on cloud guests are deferred to right after v0.
- **From:** DEC-182; item 68 · **Tag:** owner

### D-65. The peer protocol is built after v0
- **Owner:** "Language now, build after (Recommended)" (owner, 2026-12-12)
- **Rule:** The peer language and spec are written in v0 (D-24, D-69, D-70); the protocol between peer systems, and with it working together across two systems (D-45), is built after v0.
- **From:** items 68, 77, 86, 87 · **Tag:** owner

### D-66. A cap on turns per Conduit waits for v1
- **Owner:** "when: and rates in v0 (Recommended)" (owner, 2026-12-12)
- **Rule:** A cap on turns per Conduit is deferred to v1; v0's limits are `when:` conditions and rates (D-29).
- **From:** DEC-118; item 68 · **Tag:** owner

### D-75. Tool-definition pinning waits for the first hosted MCP server
- **Owner:** "Defer (Recommended)" (owner, 2026-12-13)
- **Rule:** Tool-definition pinning (D-29) is deferred from v0 to the first hosted MCP server.
- **From:** item 96 · **Tag:** owner

---

## Appendix A. Carried as spec or package text, with no entry

DEC-008, 043, 052, 065, 081, 085, 095 to 100, 112, 114, 123, 134, 149 (residual), 167 to 170, 176, 214, 222, 223.

## Appendix B. Superseded, moot and private

**Superseded** (by the entry in parentheses): DEC-011, 198 (D-16); 018, 157 (D-27); 080 (D-07, D-35); 107 (D-32); 109, 110, 130 (D-45); 124, 143, 174, 226 (D-07); 129, 131 (D-34); 137, 150, 151, 152, for access (D-25); 147 (D-33); 199 (D-16, D-22; its hostname rule carries); 202 (D-11); 204 (D-07, D-39); rulings 40 point 3f (D-27), 75 C1 (D-39), 77 points 1 to 3 (D-20, D-33), 84 (D-20); `IN_FORCE.md` lines 28 (D-27), 243 (D-20). DEC-109, 110, 129, 131 and 151 fell by the owner's own choice.

**Moot:** DEC-023, 037 to 039, 041, 053 to 059, 063, 068 to 070, 072, 075, 090, 091, 102, 108, 113, 135, 149, 166, 171, 172, 175, 179, 180, 194, 203, 207, 211, 213, 220, 221, 224, 225; residuals carry in D-46 (075), D-62 (203, 220), D-63 (221) and Appendix A (149), and DEC-058's scrubbing of records and DEC-179's billed credits wait for the new dogfood's design (`PLAN.md`, the switch). Ruling 77 point 4 is moot until the Windows Machine joins.

**Private:** DEC-024 and 032, checked in the coordinator's private notes against D-07, D-16, D-21, D-35 and D-39.
