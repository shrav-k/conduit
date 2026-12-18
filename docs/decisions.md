# Decisions in force

`PLAN.md` holds the work. Open questions stay private.

**Owner** gives dated quotes and options. **Rule** follows D-14, D-15 and D-67. **From** cites private items, `docs/proposals/` at `077fa47` and, at `pre-v0-reset`, `docs/decisions/log.md` (DEC), `docs/archive/IN_FORCE.md` and `spec/promises/enrollment.yaml` (ENR). Appendices cover other DECs through 226. **Tag** covers the entry. [default] and [reading] cover one sentence or parenthesis. Amendments are readings unless the owner's question named the entry.

## 1. This log and who decides

### D-01. Decisions in force
- **Owner:** "In-force log, D- series (Recommended)" (owner, 2026-12-11); "By date (Recommended)" (owner, 2026-12-12)
- **Rule:** Only `spec/` binds. Require spec text and a case that can fail. End DEC-001's append-only rule. Cite old numbers and date owner quotes. This log and `HOW-WE-WORK.md` govern all official repositories until review after v0. Leave superseded entries to git [reading]. The full review's open items lapse [reading].
- **From:** DEC-001, 187, 195; items 47, 80 · **Tag:** owner

### D-02. The owner decides
- **Owner:** "Yes, until you confirm or strike (Rec.)" (owner, 2026-11-20); "No freeze; each deferral logged (Recommended)" (owner, 2026-11-24); "Take clear defaults, hold direction (Recommended)" (owner, 2026-12-13)
- **Rule:** Tag coordinator proposals `[default]` and interpretations `[reading]`, open to strike until confirmed. Take recommended implementation defaults. Pause the track for the owner on direction, scope, money, accounts or publication. No freeze. Log each drop or deferral separately. List overdue work for the owner to keep or defer.
- **From:** DEC-004, 029, 188; items 88, 739 · **Tag:** owner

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
- **Rule:** Tell callers, especially Agents, what happened and why. Refusals name the deciding rule (even lease lapse [reading]). **Invariant B″** gathers all applicable rules across grants, routes and subjects [reading]. Only the OPS-023 chooser ranks the full set [reading]. **B‴** checks return only candidates, including missing leases or grants and unknown roles [reading]. Only the chooser's private constructor builds denials from the full set [reading]. Inconsistent package-source claims are never embedding errors [reading]. Rank them as ordinary unavailability candidates [reading]. A distinct PKG code names the inconsistency [reading].
- **From:** DEC-010; items 59, 670, 718, 753 · **Tag:** owner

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

### D-10. Stop and phase 0
- **Owner:** "3 Rust + text freely" (owner, 2026-12-11). "Yes, all four (Recommended)" (owner, 2026-12-13). "isolated as Claude 2" (owner, 2026-12-16). "minimize Claude work and maximize codex work" (owner, 2026-12-17)
- **Rule:** Only the owner lifts the stop. Phase 0 lasts through the first dogfood order (D-62 exception [reading]). Codex first everywhere. Limit Claude workflows to content-filtered Codex steps [reading]. Use medium effort on fallback [default]. A Codex runner takes broad checks unless also filtered [default]. All Claude tests run on the Mac [default]. Reserve the PC for capped Codex sessions [default]. Pin the everyday Codex login (D-13 on AWS). Isolate Claude 2 Team seats in containers. No extra Claude spend. Flag low usage for owner resets or added seats. No date floors. Allow three Mac Rust orders plus text as load permits. Add a fourth once a measured day shows room. Merge by hand after blind reads, no blockers and a manual gate pass. Log hand steps and retiring orders. External Workflow scripts may run them until the switch. At limits pause that builder alone and alert the owner (overnight, next morning [reading]). No API fallback. Use `caffeinate` only during work.
- **From:** DEC-027, 132; items 3, 45, 53, 57, 71, 83, 88, 98, 108, 111, 489, 505, 522, 702, 710, 743, 766 · **Tag:** owner

### D-11. The switch, the dates and the order of work
- **Owner:** "The switch, aimed 12-31 (Recommended)" (owner, 2026-12-11)
- **Rule:** Switch at the smallest seed that can carry an order. The sitting is booked for 12-31 (fallback 01-02). Log each unbuilt commitment on 12-31 (D-02). Aim for full v0 (D-12) in late January or early February. Reuse code, prioritize a fast gate and add build and coordinator capacity. Phase 0 uses the Mac and PC with an AWS build box approved (D-13). The Pi may join early.
- **From:** items 4, 50, 51, 56, 505 · **Tag:** owner

### D-12. What v0 holds
- **Owner:** "Everything in v0" (owner, 2026-11-24)
- **Rule:** v0 is reached on ruling 47's seven gate items, publication after it; everything ruled stays in v0, machines, accounts and usage added where measurement shows they help, and metrics stay outside the gate. v0 ends with the controller on the Pi (D-35) and holds `when:` conditions and rate limits (D-29), the cloud's language (D-22), the peer language (D-24) and the 1Password store (D-54); four deferrals have entries (D-64 to D-66, D-75).
- **From:** DEC-005, 016, 073, 182; items 62, 68, 72 · **Tag:** owner

### D-13. The build box on AWS
- **Owner:** "Decide at stage B" (owner, 2026-12-12). "Codex device sign in is fine" (owner, 2026-12-16). "We will use team seats only on this box." (owner, 2026-12-16)
- **Rule:** After 15 private read-only admin checks (PLAN §2), the owner may launch one arm64 `c8g.12xlarge` in the shared AWS sandbox. Change nothing else. Require the tailnet rule before join, our disk key, GRUB password and serial login off. No personal logins or API keys. The owner signs in by device code on an isolated Codex workspace seat first. Move Codex builds and tests there on a pass (owner, 2026-12-17). Claude Team may follow as Claude 2. Profile the region. Track usage and cost to release, date open. Skip a failed box for the switch. On failure or delay past about 12-19 keep live grants and accept 01-02. Study early Machine use. Borrow deployment patterns only. D-64 stands. Decide other parties' cloud accounts at stage B. Linux is advisory with one recorded fix turn per failure. The Mac decides even during outages.
- **From:** items 57, 63, 68, 87, 505, 515, 522 to 524, 702, 710 · **Tag:** owner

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
- **Rule:** An Instance is an Agent or Resource running on a Machine under its own ID. Otherwise it is only placed. Providers report Machine status. The owner declares Resources and accepts discoveries. Use `conduit instance start` or `stop`. Applying never starts one. Allow one live Instance per object in v0 [default]. Pause, drain or reclaim ends it alone [default]. Machine inspection lists Instances and Resources [default]. Agents wait at boot. Under **Invariant K** one function derives state from durable per-ID history, supervision, host and Machine, decides dispatch at claim, ends live controller-supervised Instances at boot and preserves one restart per affected nonretired Resource across boots until consumed, retired or reserved anew [reading].
- **From:** DEC-115; items 6, 9, 10, 58, 66, 661, 690 · **Tag:** owner

### D-68. How an Instance ends
- **Owner:** "I prefer the simpler words with codes and reasons, let’s discuss"; "Drained, Paused, Reclaimed" (owner, 2026-12-12)
- **Rule:** Keep `endCause`, one sentence in `endMessage` and reported `exitCode` and `signal` [reading]. Causes are `stopped` (record who), `exited`, `out-of-memory`, `conduit-closed` (including folder grant expiry), `retired`, `machine-stopped`, `controller-restarted`, `lease-ended`, `start-failed`, `expired` and `proxy-exited`, later `drained`, `paused` and `reclaimed`. Under **Invariant J** the first end stands, retirement of an ended subject succeeds and exit leaves provider debt and its start block until confirmed whole-unit absence [reading].
- **From:** items 55, 74, 79, 647, 685 · **Tag:** owner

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
- **Owner:** "one consistent conduit object with protocols for all grant access" (owner, 2026-12-11). "Live now". "Add `tls` (Recommended)" (owner, 2026-12-16)
- **Rule:** Resource Types serve all their `protocols:`. Open a Conduit naming one `protocol:` where applicable (reopens DEC-151). v0 has mcp, filesystem, git, whole-host http (declared hosts in full, TLS unread) and `tls` (enforcer opens mutual TLS to a declared Resource port, records it and cuts it on close or lapse). A running server Resource may keep or reopen its declared database connection between invocations under its own lease-scoped grant (owner, 2026-12-17). Mid-run http and git grants work immediately except credentialed git at next start. Bounded http and ssh follow v0. Bound connections without tracking data across Conduits. Warn on private data, untrusted input and outward access combined for one Agent.
- **From:** DEC-012, 151; items 15, 23, 26, 56, 499, 500, 697, 702 · **Tag:** owner

### D-26. Never coarse; Resources as managed connections
- **Owner:** "Agents should never be given coarse access to anything." (owner, 2026-12-11)
- **Rule:** Agents get access to Resources, never coarse access (always to one bounded Resource [reading], modeled narrower where a protocol is coarse [default]). Resources can be managed connections (holding an address, protocols and a credential [default]), and Agents never hold credentials, except the model login (D-39).
- **From:** DEC-019; items 16, 17 · **Tag:** owner

### D-27. Enforcement
- **Owner:** "2. B sounds correct" (owner, 2026-12-11)
- **Rule:** Enforce every protocol including MCP at the consumer's Machine. The controller decides access and keeps its objects, asks and records central [default]. Machine roles enforce reach, credentials, operations, arguments, and limits, asks and records. Each protocol defines operations and arguments. The owner chooses trust by placement. Isolated Machines enforce through the container for non-MCP, with an egress proxy [default]. Native Machines only declare and record non-MCP grants [reading]. MCP works within the lease even without the controller (D-35). D-04 test 9 replaces universal mediation in v0.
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
- **Rule:** Pin agentgateway on each Machine for MCP tokens, tool lists, CEL, rates and blocking answers to stripped requests. Add asks and app elicitations via `ExtMcp` and the gateway's guard at the server gate (D-71). Learn from it and replace it after v0 [default]. Hide unlisted tools and refuse calls naming Conduit, operation and rule. Post nothing upstream. Measure pinned clients in containers before building. Under **Invariant L** one MCP reader checks the full result shape before decoding, settles malformed results as unknown without retry and moves and wipes private outputs [reading].
- **From:** items 60, 70, 76, 82, 661 · **Tag:** owner

### D-71. The gate in front of a server
- **Owner:** "Combination, program by default (Recommended)"; "Gate should not be irrevocably tied to only docker" (owner, 2026-12-12)
- **Rule:** The machine role reaches each MCP server Instance through a server gate. One spec contract, crate and suite cover the default program and a library Rust providers can embed. The gateway package ships the program for any Machine provider to run beside the Instance (Docker now, VM or native later, D-54). Calls share one session. Support MCP 2026-07-28.
- **From:** item 82 · **Tag:** owner

### D-31. Asks, health and history
- **Owner:** "Allow both (Recommended)" (owner, 2026-12-11)
- **Rule:** An Agent may ask for access it lacks: a pending action that permits nothing, which root declines or answers by opening exactly that access (`conduit answer ACTION open` or `conduit open --ask ACTION`, one code and one record); only an ask's answer opens a Conduit, the grant ending at the shorter of the ask and 24 hours (root choosing 10 minutes to 14 days), a folder grant's Instance ending after its current invocation, records and the Conduit's `answers` naming the ask, and the ask carrying no reason, the Agent giving it in its reply. A Resource's implementation reports health as conditions its Type names; the controller shows them and acts on none. An Agent speaks to the owner only in replies, readable through `history.v1` without tool calls, file contents or usage; asks, health and history are in v0.
- **From:** DEC-064, 066, 067, 079, 082 to 084; items 59, 65 · **Tag:** owner

## 8. `conduitd`, the network and durability

### D-32. `conduitd` and the machine role
- **Owner:** "Built in for v0 (Recommended)" (owner, 2026-12-11)
- **Rule:** One `conduitd` ships per OS. One Machine runs the controller. Other computers run the machine role, built in until Network separates it before the Pi move. The owner runs join. Standbys hold a store copy. `conduitd run` takes its role from its file. `start`, `stop` and `status` wrap launchd and systemd. Use `restore` (later `export`, `import`, `promote`) on a stopped store. On Mac launchd runs the controller and keeps the Mac awake during turns [default]. Plan, apply and author later form an Interface package. The agent kit belongs to controller and runtime. The controller decides access, stores state and records, signs identities and leases Conduits. The machine role connects out, enforces locally, starts Instances, runs each Instance's egress proxy and MCP gateway and injects credentials. It provides the computer Machine [reading].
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
- **Rule:** Move the stopped store and controller from Mac to Pi in v0 via `conduitd export` and `import` under one identity (D-33). Docker volumes stay put. After Move keep PostgreSQL and Temporal together initially on the admitted Mac Docker guest, subject to Network's remote-role and availability proofs (owner, 2026-12-17). A standby follows. Replication needs a majority of always-on voters, possibly a small witness. On disconnect each Machine stops enforced work at lease end (five minutes by default, set per Machine). In v0 failover raises the epoch. Roles obey only the highest seen. The owner sets tolerable history loss and downtime. Self-fencing and signed promotions follow, automatic failover a v1 focus [reading]. The owner promotes the standby [default]. Leases end at an absolute time counting sleep [default]. Every instruction, lease and record carries the epoch raised at move or confirmed failover [default].
- **From:** items 32, 33, 34, 43, 55, 62, 697, 702 · **Tag:** owner

## 9. The store

### D-36. The store
- **Owner:** "Yes, but SQLite default at the switch" (owner, 2026-12-11). "Keep until purge, purge only archived (Recommended)" (owner, 2026-12-16)
- **Rule:** Pool `core`'s `store` Resource holds state. Before reading it, `conduitd.yaml` [reading] names its folder (`storeDirectory` [default]), `store: file` or `store: sqlite` and signing key store (D-54). Stop to move, unlock or restore. Both stores share one interface and suite. SQLite is a separate crate and the switch default. Until then default new fields and change file markers only for declared breaks. Warn on size without refusing. Keep one archive per digest and finished requests pending pre-v1 study. Clear ended Instances' leftovers. Keep write-once records and signed Merkle checkpoints until root purges verified off-Pi history. Retain hashes. After Move the Mac root client verifies pulls and cosigns checkpoints alongside daily copies. Under **Invariant N** all writers reserve, discharge, publish and issue permits after a durable write through one locked pipeline that alone constructs intents and settles publication failures [reading].
- **From:** DEC-138 to 142, 144, 145, 148; items 62, 72, 75, 81, 493, 501, 675 · **Tag:** owner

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
- **Owner:** "The whole point of conduit was to streamline logins and have shared authentication flows." (owner, 2026-11-19); "Device code via Conduit" (owner, 2026-12-12). "Allow for this in general" (owner, 2026-12-15)
- **Rule:** Only Pool-owned login Resources sign in, one per model account per Machine with its levers, limits and subscription login volume. Mount it in that model account's Instances and show sharing. Fleets own only Agents, whose `login` names its Conduit. A contributor's Agents use only that contributor's model accounts. Before the switch support container sign-in by device code or a browser code the owner types privately. Validate and relay it once to the waiting CLI on the login's Machine. Never keep it or give it to an Agent. Until Network, typed codes travel only from the Mac client through the local controller to `mac-docker`.
- **From:** DEC-015, 042, 078, 116, 121, 122; items 17, 71, 74, 115, 485, 489 · **Tag:** owner

### D-40. Logins for tests, and added logins
- **Owner:** "for now claude is the operator." (owner, 2026-12-11)
- **Rule:** Use Codex first for isolated Docker tests (D-10). Add logins as usage runs out after the escape test, except D-13's build seat. Sign in fresh to each login volume, never onto the Mac. Never mount a login during a Docker window (owner, 2026-12-13). Use the container's volume [reading]. Turn probe results into orders, never scripts. No test reaches real owner credentials or the macOS Keychain [reading].
- **From:** items 54, 57, 70, 71, 78, 101, 522, 523, 710 · **Tag:** owner

### D-41. Sign-in, admission and person-only acts
- **Owner:** "admitted clients also should allow for these commands, that's main utility of an interface/client" (owner, 2026-12-11)
- **Rule:** Sign-in is a pending action for the owner alone, and no model runs a sign-in or admission; person-only acts (`machine admit`, `lost` and `token`, `sign-in`, `value set`, `secret set`, reading a secret (D-37), `client admit`, `peer pair`, answering admissions and sign-ins) are open to every admitted client of the owner's with a person confirming by a confirmer key (D-72), never to root's helper; the coordinator applies Machine documents through root's helper, admission staying the owner's; a program a model drives gets its own Interface, until then acting as root through the CLI. Enrolling or revoking a confirmer is person-only too [default]. While dogfooding and testing the coordinator has that access, its `secret set` and a typed y serving only test values. An Agent calls only through its own Conduits, and until the owner withdraws the exception the coordinator's person-only acts are recorded as its own, never touching the owner's sign-in, codes or credentials [reading].
- **From:** DEC-022, 128, 133; items 59, 72, 85, 87 · **Tag:** owner

### D-72. Confirmation from any device
- **Owner:** "Or can run the client for it."; "The controller, via confirmer keys (Recommended)" (owner, 2026-12-12)
- **Rule:** Confirm from any client device. Each confirming device enrolls a hardware-held key that signs only after biometrics or a PIN. The controller writes the prompt and binds its challenge to act hash, requester, expiry and nonce. It verifies the signature to prove presence for that act alone. Any enrolled device can approve. The signer requires a strict whole-frame JSON parse of the exact expected shape, never a suffix match [reading]. Across devices the owner sees the controller's text on the approving device and picks the number the requesting device shows. The client contract exposes controller operations to enroll, list and revoke confirmers. Every person-only operation takes a challenge and answer instead of claimed presence.
- **From:** items 83, 84, 85, 745 · **Tag:** owner

### D-73. Confirmers: kinds, enrollment and recovery
- **Owner:** "Device keys + security keys (Recommended)"; "Init + approve-from-device + codes (Recommended)" (owner, 2026-12-12). "when a client is attached to root it should be able to confirm anything root could" (owner, 2026-12-16)
- **Rule:** Support all contract kinds from the start. v0 has Mac Secure Enclave keys via CLI helper and app, and CTAP2 security keys. Test with software CTAP2 pending real-key evidence. Buy neither keys nor developer membership. Phones await mobile. Passkeys use the owner's namespace domain. At `conduitd controller init` enroll locally and keep once-printed recovery codes offline. An enrolled device approves later ones. Signed root client admission enrolls its distinct hardware key for all root acts without another invitation. Last resort console recovery may admit one client. Changes are immediate, notified and `localOnly` (D-69). Only the asking process gets the match number and final token. Check signatures before the pick or key counter. Keep Mac handles in 0600 files, keychain-wrapped once CLI and app are development-signed. Locks persist on the requester until cleared. Show exact expiry. Android Protected Confirmation is unavailable. Trust-domain labels separate tests sharing Docker Desktop. Use CNF for promises [default]. Research fills details only [default].
- **From:** items 85, 89, 490, 492, 515 · **Tag:** owner

### D-42. Model access
- **Owner:** "we should support every subscription type" (owner, 2026-11-21)
- **Rule:** Model access is by subscription, every type supported, and no Agent holds a model service's API key. API access comes later, only through a declared gateway route, and an API key is never a fallback: when an allowance runs out, workers pause and the owner is told.
- **From:** DEC-019, 042; ruling 83; item 42 · **Tag:** owner

### D-43. Usage, the guard and turns in progress
- **Owner:** "changing the settings manually is against the whole principle!!" (owner, 2026-11-24); "allow / hold (Recommended)" (owner, 2026-12-12). "Included-first with a margin (Recommended)" (owner, 2026-12-16)
- **Rule:** Report client limits per turn. Keep the latest per window on Agent and login. Never sum them or tell the model. Record tokens, model, client version, Fleet and login. Core defines the report. UIs total it. The login Resource declares the guard. Its package defines measures and levers including credits, set by explicit flags only, never Agents. The controller trusts its report before model work. Allow `one-trial` beside `allow` and `hold` for `whenUnknown` [default]. Conduit tracks usage itself. No admin-console change serves as guard. Guard first sign-ins [reading]. Codex requires `ordinaryUsageAllowed` exactly true and measured role margin in every window (initial cutoff 90% used), else `hold` under IMP-013. Missing or null never proves inclusion. No paid signal required. Log paid crossings and hold. Barrier merges are lattice joins that never lose or weaken a crossing in any order [reading]. An unknown epoch holds until a known reset is observed, with no S2 lift [reading]. The guard never stops a turn. Only its initiator or root for a live worker assignment may intervene, each with a separate Agent grant. Root needs Fleet inspection rights on that Agent at decision and dispatch. Submit `steer-turn.v1` deliberately once. Sign every `interrupt-turn.v1`. Neither starts a turn. Require an exact-attempt receipt and label use unverified. Spare slots only, Codex first, Claude Code interrupt only where proved.
- **From:** DEC-047 (part), 077, 093, 094, 104, 117, 119, 120; items 80, 90, 547, 578, 634, 747 · **Tag:** owner

## 11. Interfaces, clients and apps

### D-44. The command line
- **Owner:** "Conduits as default noun (Recommended)" (owner, 2026-12-11)
- **Rule:** `conduit` is a client of root's Interface. Noun first, Conduits by default (`list`, `inspect`, `open`, `close`, `call`). System verbs are limited to `apply`, `plan`, `remove`, `records`, `pending`, `answer` and `sign-in`. Allow `conduit tools` as an exception to that list [default]. Other families require their noun (`machine`, `instance`, `package`, `client`, `value`, `secret`, `peer`). Confirmers use `confirmer` (owner, 2026-12-13). Never infer a family from a bare verb. The owner decides all new top-level words. Output is always JSON lines. Ship `apply` from the first build. It starts nothing. Until `plan` returns after the switch, `apply` refuses a changed template. Drop `submit` and `register`. Fold `replace` into `apply` after the switch. The controller owns long turns. Use MCP tasks if they fit. `call --detach` prints an ID, `call --wait ID` rejoins and `call --cancel ID` cancels.
- **From:** items 55, 56, 58, 59, 87, 100, 715, 720 · **Tag:** owner

### D-45. The app and contributors
- **Owner:** "Built here" (owner, 2026-12-12). "option A, staged, with no hard cutoff" (owner, 2026-12-15). "We should aim for the root app and patch any bugs as we find them." (owner, 2026-12-16)
- **Rule:** UIs are Interface packages. The CLI proves the contract and stays control and fallback. Build the root app here for parity in spare slots without delaying the switch. Port reviewed views, then writes and native approvals. Trial approval needs scratch rehearsal, verification, separate key and attended check (D-47, D-72). Track work from the first reliable view. Dashboard counts waits, running, failed, unresolved and ended work. Fleet, Agent and Records show detail. Decisions replace input with native review. Link out for code review until a granted repository read after v0. After the switch expose standing Agents through Hooks and Temporal without default approval. Disable Hook Submit until the allowance sets fires and a deadline. Incomplete drafts stay local and send nothing (owner, 2026-12-17). The second contributor may join. Reuse only ideas. Trials here require Network, read-only access, mutual TLS and a separate key. Contributors may use their own controllers and model accounts. Their Agents run only on their Machines. Cross-system work needs peers (D-65). The owner rules on spec, controller, client contract, log and work rules. Outside clients needn't use Rust.
- **From:** DEC-086, 087, 092, 101, 109, 110, 217, 218, 219, items 41, 51, 69, 77, 83, 376, 516, 517, 536, 542, 676, 677 · **Tag:** owner

### D-74. The app's stack
- **Owner:** "Rust core, then hardened Tauri 2 (Recommended)"; "A second Claude account" (owner, 2026-12-12)
- **Rule:** Build Rust first (`conduit-client` and app logic). Show the controller's exact pending prompt, never page terms. Use native Rust dialogs for one-click ask grants. Harden Tauri 2 with per-window commands. If the second contributor leads screens elsewhere, the shell may change before build. Keep Rust. Sign for development on this Mac only. Notarize after v0. D-10 covers clients, feed and UI.
- **From:** items 73, 83, 489, 515, 710 · **Tag:** owner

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

### D-49. Spec form and purge
- **Owner:** "Always qualified (Recommended)" (owner, 2026-12-12)
- **Rule:** Use current terms in confirmed spec [reading]. Pair promises with failing cases. Edit `spec/names.yaml` in place. Use repository-derived names until the owner's domain replaces them before v0's tag. No grouping shorthand. On recording failure name the promise and report unavailable (unknown after dispatch). Remove Pool entries (restore by package from the tag). Defer `remote` until the first hosted MCP server and full `plan` and `apply` until after the switch. Keep initial `conduit apply` (D-44) and CON-008's close cascade. Merge NAM-025 into NAM-024, binding at switch. Breaks then need a new `.vN`. US spelling except in quotes. Qualify model, cloud or service account even on the wire (`signIn.modelAccount`, `model-account-hook.v1`, `modelAccount`). **Invariant M** limits validation to `Compiled` [reading]. Only the compile module constructs it [reading]. Resolve references once at compile time [reading]. Take one stream's first error [reading]. Work is O(schema positions × value locations) [reading]. Count one compile per schema position per registration [reading]. Prove linear work by count at depths 10, 100 and 1,000 [reading]. Refuse depth over 2,048 before descent under SUB-011 (owner, 2026-12-17). Use one bounded validator for values and defaults [reading]. Test named depth refusals separately at RegisterProject, InstallArchive and Agent registration [reading].
- **From:** DEC-006, 007, 009, 012, 013, 020, 044; items 65, 74, 81, 515, 674, 678, 702, 755 · **Tag:** owner

### D-50. Promise IDs
- **Owner:** "Renumber only movers (Recommended)" (owner, 2026-12-11)
- **Rule:** The spec is not rewritten, and placement, enrollment and providers become the `machines`, `instances` and `logins` files; a promise keeps its ID while it stays in its family, even reworded, one moving to another family or reading as Instance (INS) takes that family's prefix, and new families take MCH, INST, PROTO and LGN. One invertible map runs with the glossary map over `spec/`, `conduitd/`, `conformance/` and `packages/`; no number is reused, a check refuses an ID that existed at `pre-v0-reset`, and a generated index maps IDs to files. The map goes in the rename's squash message and the reset's D- entry (this one, by reference [reading]).
- **From:** item 64 · **Tag:** owner

### D-51. Pins, init and role templates
- **Owner:** "Exact digests + closure walk (Recommended)" (owner, 2026-11-21)
- **Rule:** Drop bare `conduit init`. On missing `conduit.yaml`, `conduit package install` writes it and says so. Research resolvers. Exact pins lock installation including missing dependencies. Nothing remote in v0. Agent packages take `instructions` and `outputSchema`. Role templates pin text, schema, model and effort. No automatic upgrades. The Fleet package defaults to cross-vendor review (Codex builds, Claude Code reviews). Same-vendor review changes only the reviewer to Codex (owner, 2026-12-17). Disable client memory, hooks, plugins, subagents and repository discovery, also worker telemetry [default].
- **From:** DEC-040, 047 (part), 048; items 59, 78, 676, 677 · **Tag:** owner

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
- **Rule:** Bundle replaceable, independently versioned gateway, egress and docker by default. Envoy handles v0 egress. A proven agentgateway may take over. Unix ships `secrets-file` (`file-secret.v1`) for the signing key. Add macOS `secrets-keychain` (`keychain-secret.v1`) once stably signed. Defer the Apple Developer Program until it or the app needs a second Mac. Prove interchangeability in v0 with `secrets-1password` (`onepassword-secret.v1`, D-05) on the existing subscription, one Conduit vault and one service account. Rust runs `op` with one `op://` reference, only its token in a cleared environment, cache and desktop integration off (after the switch [default]). D-55 covers `secrets-github-app`.
- **From:** items 60, 61, 72, 82, 86, 499, 500, 515 · **Tag:** owner

### D-55. GitHub credentials
- **Owner:** "Contents + PR write, this repo (Recommended)" (owner, 2026-11-24). "All repository access (Recommended)". "One App per authority level (Recommended)" (owner, 2026-12-16)
- **Rule:** Keep the roughly 01-07 expiry and rotate the read token through `conduit secret set` around 01-04. After the switch move all repository access to separate read-only and write GitHub Apps. `secrets-github-app` mints one-hour tokens for one repository and permission. The clerk pushes until V-23b scans pushes at the gateway before forwarding here. `github` wraps GitHub's MCP server. Only root's write Conduit merges here with Contents and Pull requests write.
- **From:** DEC-034, 173, 212; items 52, 493, 499, 500, 523 · **Tag:** owner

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
- **Rule:** Orders name D-04 tests and, before dispatch, the existing tool or promise requiring Conduit. Refuse copies of shared things to Agents. Over 20 KB suggests controller work. Test the real binary. Keep private values outside the tree. A gap is an order, never a script. No read rounds on order texts. Musts require failing cases or tests. Log tokens each turn. State facts once. Exercise scenario access. A second implementation follows. Until v0 run the suite at most once per order. Readers test only to settle doubts. Write every property test's reference model from the spec without importing, calling or copying production helpers [reading]. Show it catches a mutation of each helper [reading]. Register the order owing each missing case until the switch, then require cases for new promises (owner, 2026-12-13). Select gate tests by impact. D-59 governs reads.
- **From:** DEC-026, 028, 033; items 96, 104, 685, 747 · **Tag:** owner

### D-59. Every order is read before it merges
- **Owner:** "Both, every order (Recommended)" (owner, 2026-11-22)
- **Rule:** Codex first (D-10) for blind verification, re-checks and parallel blind reads of spec, diagnostics, refusals, Agent or owner text and READMEs. Prefer another Machine and log exceptions. Display-only app changes need just verifier and clerk. Give actions and actor, target or effect selection a short expert pass. Keep full native signing review. Fix findings together. The coordinator sets rounds. No automatic pause. Cap AGENTS.md at 150 lines.
- **From:** DEC-030, 050, 071, 189; items 538, 710, 766 · **Tag:** owner

### D-60. The gate and merges
- **Owner:** "Measure first" (owner, 2026-12-11)
- **Rule:** The Mac gate must pass. Record load. No gate purchase or rental until builds outpace merges. Other computers are advisory. PC offload ends while Windows waits. Measure ten orders. In spare slots trial-merge the next candidate in scratch onto main plus the gating order. One gate. No grouped merges. Later a queue may gate up to three together once failures fall.
- **From:** DEC-060, 061, 062; items 63, 538 · **Tag:** owner

### D-61. Commit identity, fragments and the parts catalog
- **Owner:** "agrees (Recommended)" (owner, 2026-11-22)
- **Rule:** Agents and the coordinator commit under the neutral work-order identity, and a human contributor under their own name, if they agree, the gate accepting commits by the contributors a root file lists, which the owner approves. Each order adds its own changelog and expected-failure fragments, counts being computed and never stored, and each part has a checked catalog entry and its own AGENTS.md.
- **From:** DEC-088, 089, 177, 190, 197 · **Tag:** owner

### D-62. The dogfood and tracking
- **Owner:** "Directly through Conduit (Recommended)" (owner, 2026-11-20)
- **Rule:** Conduit builds itself directly, one Fleet per track. Any model account may run Agents. Discuss additions in dogfood and measure growth. At a limit pause only that model account. Never transfer work. After the switch allow direct PC Codex builds only as recorded exceptions until Network admits the PC as its first step. Move tracking through Conduit to the owner's Linear workspace. Keep `tracker` and `linear` general. Linear tests the UI. Until then use `PLAN.md` [reading].
- **From:** DEC-027, 046, 196, 215, 216, 220 (residual); items 52, 57, 515 · **Tag:** owner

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
- **Rule:** Defer a general cap on turns per Conduit to v1. Alongside `when:` and rates (D-29), v0 bounds assignment turns and Hook firings by count and last-start deadline.
- **From:** DEC-118; items 68, 174, 181 to 186, 677 · **Tag:** owner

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
