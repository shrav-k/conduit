# Conduit v0: the plan

Draft as of Thu 2026-12-17, 20:36 PST (item 782). This file holds v0's plan and the roadmap
after it. The decisions in force are in `docs/decisions.md` (cited here as D-NN). The spec
alone binds behavior. Cite the owner by date, as "(owner, 2026-12-12)". [default] marks a
coordinator proposal the owner may strike. [reading] marks the coordinator's interpretation.
[estimate] marks a size or date from this plan's model.

Sizes: S, M, L and XL are about 200 to 350, 300 to 600, 550 to 900 and over 900 new or changed
lines, tests included. They count as 0.5, 1, 1.5 and 2.5 **order-days**. An order-day is one
working day of one order's progress through build, reads, fix, gate and merge. Where a row
gives order-days, that estimate takes precedence over the line band.

Three things are called a gate here:
- **the merge gate** (`tools/gate.py`) is the check every merge passes on the Mac;
- **the server gate** is the piece in front of each MCP server's Instance, through which the
  machine role reaches it (D-71);
- **v0's gate** is the list of items v0 must pass (section 1).

Two things are called a guard: **the usage guard** checks a login's usage before each call that
starts model work (D-43), and **the gateway's guard** is Conduit's small piece where the server
gate meets an MCP server (D-28, D-30).

## 1. What v0 is, and what the switch is

### v0

Conduit is a configuration language, with a Rust controller (`conduitd`), for the access around AI
agents. v0 is its first version after one breaking refactor of the language, the controller, the
packages and the docs (owner, 2026-12-11). The refactor is done in place. Everything not needed now
is purged, and git keeps the history; the tag `pre-v0-reset` marks the old tree. Every first-party
package resets to 0.1.0 and then versions on its own. Contract versions (`.v1`) stay on Types and
operations.

Full v0 holds:

- **The language.**
  - Machine is the seventh family. An Instance is the running copy of an Agent or Resource on a
    Machine.
  - The keys `machine:`, `isolation:` (`none`, shown as native; `container`; `vm`), `protocols:`
    and `protocol:`, and `host:`.
  - One Conduit kind gives all access. Protocols are mcp, filesystem, git, whole-host http
    and `tls` to a declared Resource port (D-25). A secret-only grant has no protocol (V-14).
  - "Enforced" means five layers: reach, credential, operations, arguments, and limits, asks and
    records.
  - CEL `when:` conditions and rate limits.
  - The casing rule: kinds are PascalCase, keys camelCase, and every value lowercase with hyphens
    (owner, 2026-12-12).
  - The cloud's language: the `cloud` kind, `quota`, and `vm` guests declared one by one.
  - The peer language, as words only.
- **The controller.**
  - `conduitd`, with the roles `controller` and `machine`. The machine role is built in, then
    becomes a separate service with the network stage.
  - The store behind one interface, with a file store and a SQLite store.
  - Epoch fencing, and each Machine's `lease: 5m`.
  - The owner-only Unix socket.
  - The client API over HTTP. Each admitted client carries one whole Interface. Its Conduits
    determine what it may do. A signed act also needs an enrolled key for that Interface
    (items 217, 218, 232 and 245, owner, 2026-12-14). v0 supports device, security and software signing keys
    under V-08b's signing rules (item 257, owner, 2026-12-14).
  - Asks and expiry.
  - Plan and apply, restored as an Interface package.
  - Write-once records with signed Merkle checkpoints and a verified copy off the Pi
    (V-18r). Each Fleet has a record level (V-18r-l). An alerting package reads the
    record feed (V-43).
- **The first isolated Machine.** Docker Desktop's VM is `mac-docker`, a guest of the Mac with
  `isolation: container`.
  - Each Instance has its own egress proxy (Envoy).
  - Each model account has one login volume per Machine, signed in through Conduit by device
    code or by a typed code that the provider's browser issues and the owner types privately
    back to the waiting CLI. The code never reaches an Agent ("Allow for this in general",
    owner, 2026-12-15). Before the network stage a typed code travels only from the Mac
    client through the local controller to `mac-docker` ("Mac only, to mac-docker", owner,
    2026-12-16).
  - Each Instance shows isolated, shared or native.
- **MCP.** agentgateway, with the gateway's guard (Conduit's own small piece at the server gate),
  as a stopgap: "we should eventually build our own, this is a stopgap" (owner, 2026-12-12).
  Elicitations go to the owner's app.
- **Secrets.** `secrets-file` (bundled with conduitd), `secrets-keychain` (on macOS, once its
  program has a stable code signature), `secrets-1password` and `secrets-github-app` (D-54).
  Values and secrets stay two kinds.
- **Dispatch.** The switch uses V-18w-w's Activity layer on its own. After V-30 the
  Temporal worker wraps it, with Temporal and PostgreSQL running as Resources (item 499,
  owner, 2026-12-16).
- **Clients.**
  - The CLI.
  - The client crate `conduit-client`.
  - The change feed.
  - Conduit's first-party app aims for CLI parity. Its Rust core uses V-18e's typed
    calls and generates forms from the resolved schemas of generic operation descriptors.
    A hardened Tauri 2 shell uses the reviewed layouts (D-45, D-74). Sign for
    development on this Mac only (B8). Notarized distribution follows v0 (item 515,
    owner, 2026-12-16).
  - A separate read-only Interface for a contributor's remote trial after Network,
    over mutual TLS with an independent key (V-18d).
- **The network and the move.**
  - The controller's own TLS and certificate authority.
  - Device-bound remote client credentials and a pinned controller (item 245, owner, 2026-12-14).
  - Join and admit.
  - v0 ends with the controller moved to the Pi with its store ("Inside v0", owner, 2026-12-11).

Assignments and Hook firings carry a start count and last-start deadline per Conduit
(CON-038 to CON-041, owner, 2026-12-13). V-18w enforces assignment bounds before the switch.
D-66 records this exception. A general cap on turns per
Conduit waits for v1. The other v0 limits are `when:` conditions and rates (D-29).
The owner deferred three other things past v0 (D-64, D-65, D-75).

- Agents on cloud guests.
- The peer protocol.
- Tool-definition pinning, to the first hosted MCP server ("Defer", owner, 2026-12-13).

Section 5 lists the rest of the work after v0.

**v0's gate** [default: the old gate's seven items, restated in the new words with their substance
unchanged, for the owner to check]:
1. The scenarios run end to end and their cases pass. Their texts are rewritten for Machines and
   Instances.
2. Each provider contract has a second implementation, built on a different existing tool, that
   passes the same cases.
3. The first two scenarios run with real Claude Code and Codex Agents:
   - two Agents sharing a project folder and a history;
   - one login shared by two Agents with different restrictions.
4. Every safety case passes.
5. The authoring measurements are taken against their baseline.
6. The safety promises are model-checked on the real controller.
7. The subscription terms: Agents run on subscription logins only, never on an API key.

V-38a to V-38c build what items 1, 2, 3 and 5 need. Metrics stay outside the gate. Mutation testing
runs once, as information. Publication comes after v0, on the owner's judgment.

### The switch

The switch is the owner's sitting at which the new dogfood starts carrying orders (V-29). It shows
the smallest seed that can carry an order:
- one trial order;
- run by a Codex worker and a Codex verifier, as Instances on `mac-docker` (owner, 2026-12-12);
- each in its own container behind its own egress proxy;
- each reaching exactly its folder volume, its login, the model service, the crate registry and one
  repository;
- refusals recorded at each wall;
- the escape test.

**The trial** (items 260 and 263 to 266, owner, 2026-12-14). V-24 rehearses on scratch
state with test keys. At V-29 the owner enrolls the first hardware-held root key at
`conduitd controller init`, signs the founding set (V-18a), keeps the once-printed recovery
codes offline, admits the real Docker guest and signs the live creation bundle. Delegated
approval is proved only on scratch state. Follow [experiment 035](docs/research/experiment-035.md).
Before dispatch the owner approves the pinned failing test and sees the private list of
parties able to bypass each restriction. Record that list and score extra isolation
checks separately (owner, 2026-12-14).

**Optional app use** (D-45, owner, 2026-12-15). The CLI proves the contract and stays
the control and fallback. All switch inputs and V-29 can run with zero app work.
Before live setup pin the [dated option](docs/research/experiment-035.md#2026-12-15--app-option-v1)
and V-36q's qualified selection for even an observing app. The owner may use native
approval for the exact creation bundle only after separate scratch rehearsal, a
verification pass and the owner's attended check on that candidate. Qualification
can finish up to the sitting. There is no hard cutoff and the sitting never waits.

After notice and a check that device-code login is enabled, the owner signs in through Conduit
with the existing everyday Codex subscription. Sign in afresh into a new container login volume.
Copy no login and change no plan. Verify the expected model account before worker use. Keep the
volume signed in through active use until explicit sign-out, revocation or retirement.

The worker fetches through the gateway and makes a bounded local change that fixes a failing
test. The verifier independently reproduces the failure and the pass. At the checkpoint
for V-23g, V-23 cut P, V-24 and V-29, the owner confirms a read-only token scoped to that one
repository. Protect `main` by today's practice of reviewed pull requests, a merge gate PASS on
the exact revision and one coordinator landing each change (items 114 and 264). No hard ruleset
is required. The clerk pushes until V-23b enforces the one-branch limit and scans each
push to the main repository at the gateway (item 493, owner, 2026-12-16).

Ordinary project turns hold when included usage is spent or uncertain. Only the owner's approval
for a specific subscription, amount and period permits spending within a cap Conduit can verify.
Hold on an unreliable, exhausted or expired cap. Hooks hold before included usage runs out.
Project participants see only permitted outcomes, rule IDs, timing and test results in order
reports (items 265 and 266). The trial grants no spending approval.

**Codex at the switch** (D-43, item 578, owner, 2026-12-16). V-35g allows a start
only if `ordinaryUsageAllowed` is exactly true and every window has room for the
role's measured per-turn margin. Start with a cutoff of 90% used. Otherwise hold
under IMP-013. Missing or null evidence never proves inclusion. No separate paid
signal is required. Record any observed crossing into paid use and hold. Codex
0.177.3 has no explicit paid signal. Leave that mapping for a later pin (R11),
without inferring it from credits or labels. V-24 must show both `allow` and
`hold` for the worker and verifier before V-29. Always holding fails the trial.

The Claude Code reader follows after the switch (V-34b). Its container sign-in route was
researched before the switch (V-34r) and is built beside the switch inputs (V-34a) ("Split it",
owner, 2026-12-13). V-34a uses the typed-code sign-in, pins the newest Claude Code release and
reports the personal-account result separately ("Yes, report separately", owner, 2026-12-15).
Claude 2 is isolated Team-account seats ("I was thinking of using Team accounts that could be
isolated as Claude 2", owner, 2026-12-16). Each seat signs in only by V-34a's route ("Wait for
its container route", owner, 2026-12-13). Team accounts, managed seats included, come after the
escape test for dogfood Agents, with V-30, V-32 and V-35 merged and the push route settled ("After the escape
test", owner, 2026-12-13). D-13 separately covers the AWS build seat.

The change feed is a switch input: "We should build it before the switch" (owner, 2026-12-12).

The store at the switch is SQLite: its wiring merged and passed the merge gate before its
cut-off (V-11s-b, section 2), as asked ("Yes, but SQLite default at the switch", owner,
2026-12-11).

The owner chose **full scope before the switch** (item 248, owner, 2026-12-14). The sitting stays
booked for **Thu 12-31, with Sat 01-02 as the fallback** (item 56, owner, 2026-12-11). If neither
date works, take the next ready sitting. If the inputs land early, tell the owner as soon as the
last one merges and take the owner's next free slot (item 101, owner, 2026-12-13).

On **12-31**, give each accepted item still unbuilt its own D- entry in the decision log,
regardless of the sitting date (D-11, item 56, owner, 2026-12-11).

At the switch, every accepted item not yet built is listed for the owner to defer or keep, and each
deferral gets its own entry in the decision log (D-02). The register of promises with no case
holds no row owed by a switch input, and the owner keeps or defers its other rows one owing order
at a time ("Owed by later orders only", owner, 2026-12-13). V-27 applies the trial's reporting
and spending rules above.

The switch cannot show:
- an order merged through the dogfood (V-30 is the first);
- MCP calls out of an Instance;
- general rate limits (V-31b). The trial still enforces assignment bounds (V-18w).
- the merge gate and the merge through Conduit;
- the Claude reader or the full usage guard reset (V-35 and V-35s);
- asks, plan and apply, or discoveries;
- the network stage or the Pi.

### The dates

**Switch forecast** [estimate]. Keep the **Thu 12-31** booking and **Sat 01-02**
fallback. **The 12-20 booking review is open.** K landed on 12-16. With extra
capacity the working range for V-24's start remains 12-26 18:00 to 12-27 18:00
PST (section 3). Without the box expect about zero margin against 12-28 08:00.
If the sandbox checks fail, skip the box for the switch. In that case or if the
box runs late past about 12-19, keep live grants, take the free speedups and
accept 01-02 (items 515 and 522, owner, 2026-12-16). Check daily.
No date sets a floor on starting switch work (item 98, owner, 2026-12-13).

- **Measured pace.** On 12-14, #691 through #701 landed from 01:19:06 to 14:50:00 PST.
  Ten gaps in 13 h 30 min 54 s average 81 minutes. Excluding the two plan syncs leaves
  eight gaps averaging 101 minutes. Use that pace to check the single landing queue.
  It includes earlier builds and cannot shorten a serial dependency.
- **Time left** [estimate]. Builds and tests take 38%, waits 15%, model time 15%,
  Claude reads 12%, pauses 8%, Docker windows 7% and the gate 5% (item 504).
  The Codex usage window has caused no delay so far.
- **Clock.** Step 0 is 16:00 PST on 12-14. Count two hours per step continuously.
  Chain builds, reads and gates continue on 12-24 and 12-25. Tell the owner of issues
  ("Yes, work continues, and you can inform me of issues", owner, 2026-12-16).
  Those days supply up to 24 steps on the chain. Count only the slots actually used.
- **Capacity.** From step 8 (08:00 on 12-15), budget six Mac and PC slots on ordinary
  days. Subtract five Mac Docker reservations (V-20b, V-21b, V-22, V-23 and V-24)
  and about 41 slot steps for the pause (items 484 and 486). Before crediting
  12-24 and 12-25, that gives 6 × (184 − 8 − 24) − 5 − 41 = **866 slot steps**
  through 12-29 and 6 × (196 − 8 − 24) − 5 − 41 = **938** through 12-30.
  Count only measured extra capacity. The six slots include both computers.
  Heavy reads, checks and the Mac gate share them. Section 2 covers light sessions.
- **Switch work at #730.** At 12 steps per order-day, round up each release and
  charge unmerged work in full. The 29 priced builds take 689 to 692 steps,
  including six for V-18a-r (item 726), V-16a's reserve, 60 for V-14v, 30 for
  V-20b, 33 for V-23, 12 to 15 for V-23L and the original six for V-35g.
  Reprice that guard at review given the added proof and fixes. V-07b (18)
  and V-15 (12) must land before V-16t, bringing priced open work to
  **719 to 722**. V-26kt is built, still unpriced and first to land.
  Count 168 completed build steps since step 8
  (V-14m 18, V-18e 36, V-18kc 6, V-21's last 6, V-23g 36, V-26 cut K 30,
  V-26s 18 and V-18w cut T 18). Add six for the merged V-07t, 14 for seven
  text landings (V-02b, V-08f and five for log, audit and compression), two
  for feed text, one plan gate and two register checks. The **912 to 915 steps**
  exceed the six-slot budget by **46 to 49** through 12-29 and leave **23 to 26**
  through 12-30, before V-26kt and further rework.
- **Spare slots.** The first eight app cuts through qualification cost 158 steps
  including work already delivered. The ten together cost 221 provisionally.
  Steering adds 66 through V-36s or 84 in all, including six merged in #729.
  Budget each cut once (section 2). V-44 has no step estimate yet.
  A spare slot may still be on the wrong computer. Yield to switch work at every
  build, read and gate.

**Full v0** [estimate]. Section 2's second table has 56 rows. Before Network,
allow 53 to 56 order-days plus ten steps for Fleet role sets (2), V-36b (6)
and the extra work in V-36t (2). The base includes eight days for `tls`, server support,
PostgreSQL, Temporal and its worker, 1 to 1.5 for V-33m, 1.5 for V-23b's scan,
1 to 1.5 for V-18r, 0.5 for V-18r-l and one for V-43. Count V-18r's build
under Codex. Price the remaining V-36 integration separately. Add 15 order-days
for Network and Move, one for V-18d after mutual TLS and 5.5 for v0's gate.
V-39 takes another 16 to 30 by family. The gate waits for an empty register.
The totals below exclude full app integration and any unfinished beside work.

| First-table orders that slip | Steps without V-39 | Steps with V-39 |
| --- | --- | --- |
| None | 904 to 940 | 1,096 to 1,300 |
| All three | 940 to 976 | 1,132 to 1,336 |

Only V-03b, V-06p and V-19 **may slip**. Together they add three order-days
(36 steps) after the switch if all three slip.
At the sitting count unfinished **beside** work once, then estimate elapsed
days by builder and serial dependency.
V-36's remaining base excludes delivered cuts and V-36b. Add ten integration
steps for repository links, Fleet roles and settings (item 544).

## 2. The orders

**How orders are built until the switch** (phase 0):
- **Codex first** (items 710 and 766, owner, 2026-12-17). Start every build,
  fix, rebase, verification, re-check, blind read, brief and study on Codex in
  every area. Light Codex sessions refresh state and draft plan syncs. The
  coordinator keeps updates short and reads reports by their must headings.
  Waiters use `grep -a` on Codex stderr so binary output cannot hide a filter
  flag. Report `CODEX FILTERED` immediately (item 746).
- **Filter fallback** (items 766 and 767). Start a Claude workflow only when a
  Codex content filter blocks that step (owner, 2026-12-17) [reading]. Keep the
  filtered text unchanged [default]. State the step's scope (item 680) [default].
  Continue from the Codex edits, draft report and log at medium effort [default].
  Claude runs only focused tests its findings need [default]. Give a Codex
  runner the commands for full selections, stress, timing and coverage [default].
  Claude takes those broader checks only if the runner is also filtered [default].
  Run all Claude tests on the Mac (item 743) [default]. Ask the runner for
  each command's last line [default]. The coordinator combines the results [default].
  Finish the Claude work already underway on V-35g and V-23 P.
- **Build computers.** The Mac handles coordination, Claude reads, the switch's
  Docker proofs, the one deciding gate and all landings (D-60). It has three Rust
  slots. A gate shares the Mac with at most two other Cargo sessions. Count builds,
  reads and final checks that use Cargo, and the gate (items 248, 274 and 275).
  On the PC keep WSL at 24 GB (item 702, owner, 2026-12-17). Run **at most
  four heavy sessions** with **combined `MemoryMax` at most 22 GB** [default].
  Before each heavy launch add the proposed cap to the running heavy caps. Lower a cap
  first if needed. Check each scope for memory kills as well as the system.
  Use three Cargo jobs per session, no swap, 5 GB soft and 5,500 MB hard
  by default. Keep WSL within 90 GB of disk (items 559, 668 and 673).
- **Light sessions** (items 701 and 709). A Codex session that never runs
  Cargo, such as a brief writer, reader, researcher or text order, gets a
  1.5 GB cap. On the PC exclude it from both heavy limits while at least
  8 GB stays free. On the Mac exclude it from the heavy count. Give ready
  builds first claim on heavy slots.
- **Test placement.** Reserve the PC for Codex under the caps above (item 743)
  [default]. Prefer the Mac for heavy Codex re-checks while its five-minute
  load average is below 24 (item 731) [default].
- **AWS build box** (D-13, items 515 and 521 to 525). The owner plans the
  shared sandbox checks for the evening of 12-17. Preparation is complete.
  The owner handles steps 1 to 3, reporting only yes or no, then the coordinator
  follows the private checklist (item 706). Allow 60 to 90 minutes for the
  15 read-only checks with admin visibility. Keep identifiers, names and policies
  private. Stop unless sandbox rules allow the work and spending permission
  is clear. Also stop if automatic cleanup or a budget
  action can intervene, service control policies block the EC2 dry run, or the
  quota has fewer than 48 free vCPUs.
  Section 1 gives the fallback. No deployment is assumed.
  - On a pass the owner launches the arm64 `c8g.12xlarge` for the build period
    only. Change nothing else in the sandbox. Use a dedicated disk key, a GRUB
    password and no serial login. Apply the `autogroup:member` tailnet rule
    before joining (owner, 2026-12-16). Give the box no AWS authority [default].
  - Use only isolated Team seats. Start with a dedicated Codex Business Member
    identity separate from the personal workspace. Never use personal logins
    or API keys. Claude Team may follow as Claude 2 (owner, 2026-12-16).
    Check Codex Local and device-code eligibility,
    set a per-user extra-credit cap, pin ChatGPT and the private workspace,
    and have the owner complete one device-code sign-in and verify the workspace.
    Keep this allowance separate. No admin-console change serves as the usage
    guard (D-43). Pilot only owner orders, outside CI and untrusted pull
    requests [default]. Watch usage and cost. Sign out at release.
    Remove the member to revoke access.
  - Move Codex builds and tests there as soon as the box passes its checks
    (item 702, owner, 2026-12-17). Linux results are advisory.
    Study safe placement on the box separately from cloud provisioning
    (section 5). The Mac and PC share the everyday
    subscription. The PC eligibility check on 12-14 does not clear V-29.
- **Measurement.** The Mac has no fourth Rust slot at measured load. Re-estimate
  daily from throughput, work left, slot and gate waits and the longest chain.
- **Pauses.** Checkpoint work before a pause. Only the owner pauses or resumes WSL,
  including a full shutdown. Check connectivity and interrupted work after resume
  before placing work (items 275 and 276, owner, 2026-12-14). After a shutdown
  check storage and memory, then resume saved sessions one by one within the cap
  (items 582 and 591).
- **App capacity** [default]. Take the next free slot without preemption (item 516). Use the PC
  for portable work and the Mac for native checks, reviews and landing. Pause on
  contention, low disk, rising swap, a usage warning or slowdown. Leave interrupted
  PC work there. Yield every slot needed by switch inputs, reads and gates. No Mac
  app build during a Docker window. Resume when capacity returns, even during V-24.
  Check for 50 GB free before heavy work and share one offline registry per computer.
- **Docker windows** ("Yes, as needed", owner, 2026-12-13): Docker runs while a containerization
  order needs it and is quit when the window ends. Its settings never change, no login is ever
  mounted, every container, network and volume an order creates is removed, and at most two Cargo
  sessions run on the Mac during its windows. A third waits at its next Cargo call
  [default]. The merge gate runs outside Mac windows [default].
- **PC Docker** (items 281 and 282, owner, 2026-12-14). The owner handles the
  privileged setup steps. The coordinator sets up and tests rootless Docker inside WSL
  and records the result. No one joins the `docker` group. Provider and proxy window
  tests that do not depend on Arm (V-22, V-23 cut P and V-26) may run there in parallel.
  The switch's proofs stay on the Mac's `linux/arm64` guest. Nothing on the critical
  path waits for PC setup. Network still makes the PC a declared container Machine.
- **One deciding gate** (item 538, owner, 2026-12-16). Measure trial merges for
  ten orders. When capacity is free, try the next candidate in scratch on main
  plus the gating order. Check its pins and inventory there. Keep merges separate.
  Text orders may use idle gate windows without interrupting a code gate.
- **Priority.** Give section 3's chain orders first claim on build and verifier
  slots, reads, Docker windows and the gate. Rebase chain branches daily
  (item 504). Keep containerization first among the other inputs
  ("Prioritize containerization", owner, 2026-12-13), then rank by longest path.
- **The Mac's load** [default] (items 654, 660 and 693). Before each heavy
  start require a five-minute load average below 48 and at most seven heavy
  sessions including the new one. Count heavy Codex sessions, Claude workflows
  and the gate together. Queue excess work. A ready gate takes the next free slot. Limit
  the total to five during V-07b's next gate. Keep the Cargo limits above.
- **Promises without a case:** until the switch, a promise may land without a case if a row in the
  register (`conformance/owed/`) names the order that will give it one; from the switch, a new
  promise needs a case ("Tracked growth", owner, 2026-12-13).
- **Each order** is built, gated, reviewed and merged ("Build, gate, review, merge", owner,
  2026-12-13):
  - a fresh clone on the builder's computer. Check that the worktree exists and
    the process ID is present and positive. Re-arm the completion waiter after
    each result. Stop waiters by process ID (items 545, 603 and 679) [default].
  - a blind verifier in a separate session on the builder's last commit.
    Prefer a different Machine for the first read and record
    exceptions, including drains and platform-only checks. Never block on
    placement. Keep native proofs on the Mac.
  - a parallel blind Codex read for text-facing work. For plan-only syncs the
    coordinator reads the verifier's summary (item 154, owner, 2026-12-13).
    Display-only app changes take a blind verifier and the clerk. Add a short
    expert final pass under the same routing rule where code selects the
    acting client, target or effect, including admission, handles and writes.
    V-36a keeps full review (item 538, owner, 2026-12-16).
  - the coordinator decides each fix and re-check round from the first fix.
    No automatic stop after a set number (item 538, owner, 2026-12-16).
  - the Mac gate and one merge at a time after a pass and no blocking findings.
- **Proof and landing** [default] (items 518, 535, 560, 565, 571, 574 and 606).
  Revert each new code guard in turn, record the failing test and drive the real client.
  For dispatch and timing changes, stress **every new await or deadline path
  50 times in parallel under nextest**. Verifiers check that regressions fail on
  the parent and classify each must as new or repeated. At the first repeat
  state the invariant and test its full range. A further repeat calls for design
  review. In the final pass run `git merge-tree --write-tree origin/main HEAD`.
  - For every property test write the reference model from the spec. Never
    import, call or copy production helpers. Show that the model catches
    a mutation of each helper (D-58, items 685 and 747).
  - Bind test sockets under a short root independent of the temporary directory.
    In production refuse an overlong path under its rule without truncation (item 651).
  - The order changing a contract fixes affected fixtures and consumers. The
    app inventory checks current operations, authority, route, root reservation
    and effect, with a reviewed reason to expose or withhold each. File digests
    cannot establish that. Run tools tests in the same turn as a test design change.
  - Use one clerk template for bundle import, the existing Git credential helper
    and landing. Rebase before a turn if more than three merges behind. Recheck
    pins and inventories after each rebase and preserve both sides' owed rows.
    Install UI dependencies offline from the lockfile for the current platform.
    Run tools tests for tools changes. Leave the full suite to the gate without
    a duplicate pre-gate run. Stage a resolution only after the same command
    chain checks the whole tree for conflict markers. Check again before
    continuing (item 679). In the merge log list tests taking over half the
    gate's per-test limit. Fix those even on a passing gate (item 696).
- **Refusals across orders** [default] (items 570, 622 and 718). Until V-14l lands,
  order every new refusal pair explicitly against [OPS-023](spec/conventions/operations.yaml)
  and list the pairs in the order's Record. From that landing **every new refusal
  uses V-14l's denial type** (B‴ below). Return the OPS-023 chooser's winning
  rule and fact intact. V-44's lint checks text patterns as a backstop.
- **Choices:** an implementation-level choice takes the recommended default, tagged [default] for
  the owner to strike. Anything about direction, scope, money, accounts or publication waits for
  the owner, and its track pauses ("Take clear defaults, hold direction", owner, 2026-12-13).
- **A login at its limit:** that builder pauses and the others go on; the owner is told, overnight
  in the morning's report [reading]. An API key is never the fallback.
- **Usage** (items 702 and 710, owner, 2026-12-17). Mac and PC Codex sessions
  share one ChatGPT usage window. When it runs low, pause brief writers first and
  tell the owner. Flag low Claude usage too. No added Claude spending.
  The owner adds Team seats or resets usage as needed (item 505, owner,
  2026-12-16). Section 1 still governs Claude 2's start.
- **Mac-only measurement.** For one day after V-28, compare builds with merges on
  the Mac alone. Report load, minimum available memory and swap at each gate. Count
  only waits for a slot or the gate. The rental threshold in HOW-WE-WORK rule 35
  applies to machines for the gate. The approved AWS box is for builds and tests.
- **CI** is a second opinion that never blocks.
- **Pins** (item 485). An order that touches a pinned tool or client upgrades it to the
  current release and repeats that pin's acceptance checks ("Let's just upgrade everything",
  owner, 2026-12-15). No separate review order [reading].
- **After the switch:** orders run through the dogfood. The first is V-30, and with it phase 0
  ends. The PC's direct Codex builds after the switch are recorded exceptions
  only until Network admits it first (B10, item 515, owner, 2026-12-16).
- **Dogfood Fleet** (items 533, 537 and 538). Carry the audit and research into
  V-29 and V-30f. Put role selection in dispatch and review policy in the
  package. Use the same first-read preference and coordinator control of rounds.
  Check what reviewers can reach throughout. Recompute ready work at completion
  or interruption, reserving slots for verification, chain work and the gate.
  Track duplicate and late completions. Under CON-041 debit each bounded start
  once at durable dispatch. A repeated completion spends nothing. No new
  `blind` keyword. Only connection and access rules belong in core [default].

**Builders**
- **Codex** uses the everyday subscription on the Mac and PC, D-13's separate
  seat on AWS and the dogfood worker from V-30. Use Codex first for native
  steps too, including software CTAP2 tests, development signing and the bundle.
  The owner attends the actual key check.
- **Claude 2** may take filtered client and UI steps after sign-in under section 1.
  A separate coordinator seat may serve as Claude 2 (owner, 2026-12-16).
- **Mechanical gaps:** a builder fixes, without stopping, a gap that the order's own maps or rules
  already cover, a sort order, a tool's normalization or the interpreter. Each fix is listed in the
  order's pull request and checked at the reads. A real behavior difference, scope outside the
  order, or direction still stops the builder ("Builders fix mechanical gaps", owner, 2026-12-13).

**State (12-23, through #761).** V-01 merged (#670, `a6bd8f79`); V-28 merged (#672,
`76de9ef7`); V-02 merged (#673, `1de6b9ba`); V-11s-a merged (#671, `42f4c371`); V-11 merged
(#676, `fdfa9bb4`); V-03a merged (#677, `844714f7`); V-04 merged (#675, `ec4ce76f`);
V-03t merged (#678, `26ac7344`); V-05 merged (#679, `4a18131c`); V-12 merged (#680, `1696f1b6`);
V-04b merged (#682); V-07 merged (#683). V-08a merged (#685). V-11s-b merged (#686).
V-12r merged (#687). V-28c merged (#689). V-06 merged (#690).
V-20a merged (#691) with support for the tested stable Codex 0.177.x range.
V-13 merged (#692). V-25 merged (#693). Plan sync 4 (item 209) merged (#694).
V-16b (item 212) merged (#695). V-13r Part 1 (item 230) merged (#696).
Plan sync 5 (items 252 and 258) merged (#697). V-13b Part A merged (#698).
V-13rc merged (#699). V-08i merged (#700). V-22a merged (#701).
V-27 merged (#702).
V-08b cut A merged (#703).
Plan sync 6 (items 253 to 282) merged (#704).
V-08p cut C merged (#705).
V-16g merged (#707).
V-08t (V-08b cut B) merged (#706).
V-18s merged (#708).
V-13s merged (#709).
V-18k merged (#710). The owner's attended Mac check is still pending.
It holds V-18b B1 and switch readiness. Item 333 permits this merge before the check.
V-14 cut A merged (#711).
V-08c merged (#712).
V-08r merged (#713).
V-18a Part 1 merged (#714).
V-18kc merged (#715).
V-08n merged (#716).
V-36x merged (#717).
V-08f (V-08b cut D) merged (#718).
V-14m merged (#719).
V-21 merged (#720) after S7 passed in Docker window 7.
V-18e merged (#721).

**12-16 landings in order** (items 510, 545, 549, 558, 565 and 575)

- V-23g merged (#722, `85a39ee9`), the git fetch gateway.
- V-26 cut K merged (#724, `8e219293`), the Docker provider kit.
- Plan sync 7 (items 489 to 512) merged (#725, `151f6329`).
- V-03 merged (#726, `881fed5b`), the indexed conformance runner.
- V-26s merged (#723, `6d2d1380`), the secret stores.
- V-36c and V-36u merged (#727, `51d05912`), the app core and shell.

**12-17 landings in order** (items 629, 640, 656 and 678)

- V-18w cut T merged (#728, `c68c134c`), including deadline settlement and acquired calls.
- V-08s merged (#729, `98bf4156`), steering and signed interrupt. V-18t and V-20s owe runtime proof.
- V-07t merged (#730, `67932c7a`), typed-code sign-in beside device code.
- V-26kt merged (#732).
- V-07b merged (#731).
- Plan syncs 8 and 9 merged (#733, `62a9eecf`).

**12-18 landings in order**

- V-18a merged (#734). The controller serves admitted clients and binds approval to dispatch.
  V-18a-r owns the temporary expected failure for `assignments-dispatch`.
- V-18sc merged (#735). The Mac signer accepts `console-v1`. The independent SwiftPM rebuild
  matched the pinned signer-mac 0.2.0 archive byte for byte. The owner's attended check follows.
- V-14v merged (#736). Only the compiler can construct a `Compiled` schema. Registration and
  installation check nesting before descent and report SUB-011 at the value or default.
- V-36r merged (#738). The installed reader refreshes scoped snapshots and filtered Records
  for an admitted root client. First use still needs V-18b invitations, combined enrollment
  and a scratch join. V-16v owns the missing List revisions and owners. Installed-window
  and VoiceOver checks remain pending.
- V-35g merged (#739). The Codex usage guard requires confirmed included usage and room
  for the role in every window. A crossing holds until a known reset passes and fresh
  evidence confirms a later epoch.
- V-03b merged (#740). All 242 retained cases use V-03's format. V-03b Mac parity
  steps 1 and 2 still own the CLI diagnostic location for `sections-located-existing` (item 803).
- V-18a-r merged (#742). The portable `founded-client` recipe restores `assignments-dispatch`
  and retires its temporary expected failure. V-31g owns the remaining IFC-006 checks.
- V-ccr merged (#745). The Claude Code usage guard bounds every wait by one deadline.
  A worker reaps the reader even after the guard returns.
- V-15 merged (#743). The controller no longer offers replacement registration or joint
  retirement. Retirement and reconciliation preserve Resource data. Unregistration refuses
  while data remains. V-16t owns Resource erasure.
- V-ttf merged (#746). The merge-queue test waits for both children to install their
  SIGTERM handlers and measures cancellation on a shared clock. The redaction test
  uses a prerelease label that cannot match a load average.
- V-mem merged (#747). Usage guard fixtures keep only the values they check from each
  transition. The S1 test drains its trace after each input.
- V-26kt-f merged (#748). Provider inspection tests wait for the reader to observe EOF.
  A delayed reply test checks that Silent and Lost use the same Instance.
- V-16a cut A merged (#744). The controller assigns an Instance ID before launch and
  keeps the first end cause while outstanding stops settle. Cuts B onward remain open.

**12-20 landings in order**

- V-egt and V-lt merged (#749). Git egress tests check request progress in order.
  Socket assignment tests give each wait its own deadline.
- V-cdt merged (#750). Each test process creates a private socket root and checks
  ownership before cleanup, even when processes share a PID.
- V-18f merged (#741). Fleet history, long polling and HTTP/2 streams share one cursor.
  Each read records the result it returns, including gaps found while waiting. MCP still
  needs the core grant from V-08g. The controller publishes Instance state
  changes through the committing transition.

**12-21 landings in order**

- V-17b merged (#751). Each Agent holds its declared read-write filesystem Conduit
  to a login Resource on the same Machine. Closing one Agent's grant leaves the
  other Agent's grant intact. Both stores require a fresh version 8 document.
- V-insp merged (#752). Object and template inspections report record gaps and
  completeness. The shared client reads resolved turn assignments and basic
  Interfaces, including the consumer's history after closure.
- V-26p merged (#753). The controller fetches packages through the provider
  claiming the URI scheme and checks the compressed archive against the pin.
  It reads file and HTTPS URLs directly only when no provider claims the scheme.
- V-16t merged (#754). Retirement and cleanup follow the original IDs across
  restarts and name reuse. A Resource with data stays registered after confirmed
  shutdown. Inspection reports what blocks removal. Resource purge remains unavailable.
- V-18k-f merged (#755). After verifying possession, the attended Mac client
  verifies one founding signature and rejects it for a changed grant before
  binding the disposable root key. The owner's attended check remains separate.
- V-17a merged (#756). The controller checks the repository's own grant to
  read a credential and binds the result to one start. Until V-17e supplies
  the enforcer, production reports SEC-010 before any such read or start.
- V-p3k merged (#757). Concurrent context tests take turns using port 3000.
  If the server exits before reporting readiness, the test shows its stderr.

**12-22 landings in order**

- V-13d merged (#759). Root can review a guest's evidence and sign admission or
  refusal. A runtime change permanently blocks the Machine and marks its
  nonterminal Instances lost in the same commit.

- V-02b merged (#758). The v0 spec keeps one YAML file per area and gives each promise a
  title. The generated index links the Markdown reading view to the binding sources.
  LIF-048 restores the `expectedId` precondition under a fresh ID.

- V-sgid merged (#760). On Linux, a setgid parent no longer prevents controller
  initialization or startup. conduitd sets the exact mode on directories it
  creates and keeps the existing checks for directories it finds.

**12-23 landings in order**

- V-16t-p merged (#761). Root can erase one retired Resource's data with
  hardware confirmation. A matching receipt clears the removal blocker.
  The purge record and retirement tombstone survive.

**Current work as of item 782.** Plan sync 9 covers items 731 to 782.
Plan sync 8 (`37291f76`, through item 730) is gate-ready and unmerged.
Rebase plan sync 9 when plan sync 8 lands. Review the booking separately on 12-20.

**Gate order** (item 782). V-26kt → V-07b → plan sync 8 → V-18a → V-18sc →
V-17b → V-26p → V-14v → V-15 → V-20b.

- V-26kt fixed the fixture race and is first for the clerk. Rebase
  V-07b on it and re-gate #731. V-18a is gate-ready. Its clerk rebases after
  plan sync 8 supplies the V-18a-r row (items 740, 752, 763 and 771).
- **Stack on unmerged V-18a.** V-18sc and V-36r were built on `b2b9a142`.
  V-18a-r and V-18f were built on `e82d9c20`. Rebase all four once V-18a lands.
  V-18sc cleared its re-check and needs the clerk's independent SwiftPM
  rebuild before the gate. Verify V-36r, V-18a-r and V-18f once each on
  that final base, Codex first with a split fallback only if filtered
  (items 769, 776, 778 and 780).
- V-17b, V-26p, V-14v and V-15 are ready for their clerks. V-20b still
  needs the V-17b rebase and S8 (items 712, 736, 738, 753 and 782).
- V-16a A has rebased on #730. V-35g is in fix 4. V-23 P is in verification
  on V-23L. Both egress cuts need V-14l's B‴ rebase (items 748, 754 and 757).
- **PC paused** (item 765, owner, 2026-12-17). V-16a A's re-check, V-14l fix 6 and V-03b are frozen. V-23L's re-check and the PC waiter stopped. No new PC work until the owner resumes it.

**Brief tracker** (items 709 to 735). The 48 adopted, reader-checked briefs
cover 36 orders in the seven groups below and 12 more outside those groups.
The other 12 are V-18t, V-20s, V-30f, V-14t, V-22s, V-41, V-42, V-08g,
V-18r, V-18r-l, V-43 and V-18a-r. Item 766 governs routing even where a brief
still cites item 710. The owner may strike the defaults in items 713 to 715
and 720. Adoption starts no build and changes no dependency.

| Group | Orders | Reader result and state |
| --- | --- | --- |
| G1 · gateway | V-31a, V-31b, V-31g, V-31h, V-31s | Adopted. All 6 musts fixed, including refusal priority during prompts. Verified 33 owed rows (items 713, 719 and 724) |
| G2 · guard, secrets and gate | V-35, V-35s, V-33m, V-26b, V-32 | Adopted. All 10 musts fixed, including the writable Claude login volume limit (items 722 and 730) |
| G3 · CLI and Interfaces | V-18c, V-18h, V-18d, V-18w-t, V-16n | Adopted. All 14 musts fixed (item 734) |
| G4 · app and release | V-36m, V-36, V-36t, V-40, V-09 | Adopted. All 18 musts fixed, including signing checks and the amended app requirements (items 720 and 728) |
| G5 · asks and authoring | V-37a, V-37b, V-37c, V-37d, V-37e, V-37f | Adopted. All 42 findings fixed. The reader reported 17 musts, including the atomic stale-plan check (items 722 and 730) |
| G6 · v0's gate and cloud language | V-38, V-38a, V-38b, V-38c, V-10, V-13c, V-19p | Adopted. All 19 musts fixed (item 735) |
| G7 · cases, peers and names | V-03b, V-06p, V-02n | Adopted. All 18 findings fixed. V-02n still waits for the owner (items 713 and 730) |

Work paused from 18:54 PST on 12-15 to 08:35 PST on 12-16 (items 484 and 486).

### Before the switch

"V-01" means V-01a and V-01b, merged as one change. **May slip** orders can finish after
the switch. **Beside** orders run alongside the inputs and never count as inputs.
V-26kt → V-07b → V-15 → V-16t is a required landing sequence for V-29.

V-14l owns lease identity, decisions and diagnostics (items 598 and 600).
Issue unique IDs from grant ID and a durable issue sequence, never the clock.
Its OPS-023 chooser distinguishes an uncovered consumer from an absent lease,
expiry with its ID, a live role, stale epoch and runtime mismatch. Route secret
refusals through it for any grant count. Inspection and egress use the same
winning fact. Test pairs and triples of reasons on leased and missing-lease
routes on both stores, respecting terminal checks (item 570). Under **B″**
gather every applicable rule for every grant, route and subject. Only the
chooser orders them. Cross each pair with zero through three grants on both
routes and stores (item 670).

**B‴** makes B″ a type constraint (D-06, items 717 and 718) [reading].
V-14l fix 6 converts every check to return candidates containing rule, tier
and cause. Missing lease, missing grant and unknown role are candidates too.
Only the chooser can construct a denial from the complete candidate set.
Its private constructor makes an early denial fail to compile. Keep a
regression table for every role with a live, expired or absent lease and
vary the grant count. For root's onward request for a reserved operation
without a role lease, ACC-032 must beat ACC-014. V-26p lands first.
On rebase V-14l migrates V-26p to B‴. An inconsistent package-source claim
set is a candidate with its own PKG code naming the inconsistency. Rank it as
ordinary unavailability, never an embedding error. Test that authorization
stays separate from the deciding reason and carry the minor findings into
that migration (item 753). V-23L adopts the denial type on its own rebase.

**Instance and dispatch decisions** [reading]. V-16a cut A owns **K**.
Derive phase, end and exit facts, retirement, debt, teardown and restart
eligibility from each ID's ordered durable history, current supervision,
host and Machine state. Check reachability and currency at claim. Keep a
lost Machine's stop tied to the original ID, provider and runtime (item 661).
At boot end all live Instances this controller supervises, including hostless
guests. Only nonretired Resources whose live ID a boot ended qualify for one
automatic restart. Keep that obligation across boots until consumption,
retirement or a new reservation (item 690).

Under **J** the first end stands and retirement of an ended subject succeeds.
Keep later replies as records. A program exit leaves provider debt and its
start block intact until the provider or role confirms whole-unit absence.
Only newer conclusive absence for the same key lifts the teardown barrier.
Test exit before and after debt against an independent model (items 647, 685
and 687). An unresolved stop blocks reuse and a second start while it can
still take effect (item 658).

V-16a also owns **L**. The runner, store calls and requests use one MCP
reader for the complete result shape and decoding. Malformed results settle
as unknown without retry. Move and wipe private outputs (item 661).
V-18a owns **N**. After a durable write every writer uses the same function
under the writer lock to reserve, discharge, publish and issue permits.
Only that function can construct an intent. Settle failed publication there.
Test client dispatch through the socket on both stores (item 675).

V-14l, V-23 cut P and V-24 agree the per-grant view, lease-file format, generation
and acknowledgment before P's proxy work [default]. V-14l now feeds V-24
through V-23L even if an existing trusted reader can supply the direct view.
V-14v and V-07t are switch inputs off the critical chain (items 334 and 485).

Each cut has its own release and State. A dependency on its ID waits for that cut alone.
All five V-08b cuts, three V-16a cuts, both V-17a cuts and three V-17b cuts land before V-29
(full scope, item 248, owner, 2026-12-14). The separate releases and handoffs follow items
252 and 267 [default]. The first cut keeps the original ID. For egress, the earlier git
gateway gets V-23g. V-23L stacks on V-14l and V-23 cut P stacks on V-23L.
P keeps the proxy and passthrough cases and integrates live grants (items 556 and 598).

The 12-14 scope reviews (item 267) allow 4.5 order-days for the CLI (B1, then B2 and B3
in parallel), 2.5 for dispatch (T then W), 4 for the provider kit and file secrets (K and S
in parallel). Allow 6.7 to 6.9 for egress, three for G, 1 to 1.2 for V-23L and 2.7 for P
including 0.2 for integration (items 404, 496, 504 and 505) [estimate].
K transferred PRV-017 to V-26p and SEC-005 and SEC-022 to V-26s.
Launch work proceeds independently of the archive fetch.
Until V-17c, V-16a A refuses an own-secret launch under SEC-025 before any read.
V-17a keeps SEC-009 and the git enforcer branch of SEC-010. V-17e takes SEC-014,
SEC-017 and SEC-018. V-17c takes SEC-019 and SEC-025 with SEC-010's own-launch
clause. Keep that clause separate so enforcer coverage cannot clear it. V-39
takes SEC-006, SEC-015 and SEC-016 (items 326, 654 and 667).

At S7, V-14 transferred its remaining obligations to V-14m for placement, V-14l for leased
decisions and V-14c for Machine consumers (item 216). ACC-038 went first to V-14l for
inspection per restriction. Only the remaining multi-sender proof goes on to V-14c.

| ID | What it does | Builder | Size | Depends on | State |
| --- | --- | --- | --- | --- | --- |
| V-01a | The purge, in place: the tag; 777 files deleted; `engine/` renamed `conduitd/`; tools and the merge gate re-pointed; gitleaks required; CI trimmed | Codex | L | — | merged (#670) |
| V-01b | `docs/decisions.md` (decisions in force), this plan and the root documents; stacked on V-01a, one merge once the merge gate passes and an independent review finds no blocking issue ("Merge after gate + review", owner, 2026-12-13); the owner reads the log afterward, and anything wrong is fixed in a follow-up order | coordinator | M | V-01a | merged (#670) |
| V-28 | The fast merge gate: nextest with a checked-in configuration; tests chosen by reverse dependencies over one build; a cheaper freshness rebuild; JUnit times per gate record; `plan/` and its six slow test programs dropped | Codex | L | V-01 | merged (#672) |
| V-ttf | Hotfix for the merge gate tests. Synchronize the two running rows before one fails and use a private name that cannot match the host load (item 984). | Codex | S | V-28 | merged (#746) |
| V-28c | CI portability: the gate tool test's host-target cache case on Linux runners; conduitd tests that build fixture packages offline without a warm cache (for example no_agent_run_is_given_a_client_token) | Codex | S | — | merged (#689) |
| V-02 | The glossary pass and the promise-ID map, one scripted, invertible change over spec, controller, cases and packages: object, controller, channel, system, `core`, the usage guard; "controller operation" and "hook"; the usage guard's `allow` and `hold`; the `modelAccount` wire names; the crate names (`conduit-controller`, `conduitd`); `secret.v1`; `secrets-file` and `secrets-keychain`; `CONDUIT_HOME`; the 81 movers renumbered; whole promises deleted; a check refusing any ID used at the tag; the renamed old suite must pass | Codex | L (2.0) | V-01; merges after V-28 | merged (#673) |
| V-p3k | Hotfix for the context test's fixed default port: serialize the port across processes and report serve's stderr (item 1314). | Codex | S | V-02 | merged (#757) |
| V-sgid | Linux robustness hotfix. Give directories conduitd creates exactly the requested mode, clearing inherited set-ID and sticky bits. Keep existing checks for directories it finds (item 1505). | Claude | S | V-02 | merged (#760) |
| V-02b | The spec in its v0 format, a switch input ("YAML, reading view at switch", owner, 2026-12-13): the spec README, the ID rule, the reworded preservation test 9, `definitions.md`; a `title` on every promise; one area per file; the generated index and the Markdown reading view; the cross-reader test. Restore LIF-037's promise text, under a fresh ID if D-50's check refuses it (item 313). It lands at the switch on today's names ("V-02b at switch, V-02c after V-29", owner, 2026-12-16). Its scope, and whether it stays one order, are set at the promise audit with the owner, held by 12-22 (item 489) | Codex | L (1.5) [estimate] | V-08b, V-08t, V-08p, V-08f, V-08i, V-08a, V-07, V-06, V-04b, V-03t and the owner audit (items 118, 119, 252 and 489) | merged (#758) |
| V-03a | The 450 core-tier cases retired after their harvest list; files that unit tests read, moved into crate fixtures; the register of promises with no case (`conformance/owed/`), its runner check on every merge, and its seeded rows ("Amend V-03a now", owner, 2026-12-13) | Codex | M (about 1.5 with the register) [estimate] | V-02; merges right after it | merged (#677) |
| V-03 | Run indexed conformance cases from checked scenes. Preserve cited verdicts and name unexpected or missing records in projection errors (items 514, 553 and 558) | Codex | L | V-03a | merged (#726) |
| V-03b | The 242 language-tier cases on the new format. **May slip** | Codex | M | V-03, V-04 | merged (#740) |
| V-03t | The register's names checks in `tools/set_names.py --check`: retired IDs since the tag, undefined citations in added lines, order names, the ratchet, rewrites under a kept ID; the rules that describe them | Codex | M (1.0) [estimate] | V-03a | merged (#678) |
| V-04 | Spec, the language base: `machine:`, `protocols:`, `isolation`, "placed" and "runs", a Type "offers"; the casing rule (kinds PascalCase, keys camelCase, values lowercase with hyphens); the breaking-change rule binding from the switch | Claude | L (1.5) | V-02 | merged (#675) |
| V-04b | Spec: what the purge's deletions of Pool entries, `remote` items and plan and apply's own rules leave behind, and the retired words V-04 does not reach (V-04's brief, Appendix C) | Claude | M | V-04 | merged (#682) |
| V-05 | Spec, Machines and Instances: the neighbors mark; isolated, shared or native; the restart rule; Instance IDs and states; the lease; the epoch, raised at the first start on a moved (imported) store; end causes (`endCause`, `endMessage`, `exitCode`, `signal`; `stopped` to `proxy-exited`); the trust domain generated at first start | Claude | L | V-02; merges after V-03a | merged (#679) |
| V-06 | Spec, Conduits and protocols: CEL `when:` and `rate:`; sampling and roots out of v0; reach, not flow, and the trifecta warning; the placer's Conduit to a Machine; a folder grant's end | Claude | L | V-04, V-05 | merged (#690) |
| V-06p | Spec, peer systems, words only: core's `peer.v1` Resource; an Interface for the peer acting here; imported Resources (`import:` in place of `machine:`); what the owner's root Interface may do in the owner's other system; `pair` and the `peer` commands; first trust by a typed fingerprint. **May slip** past the switch, not past v0 | Codex | M | V-05, V-06, V-02b | brief adopted (item 730) |
| V-07 | Spec: lifecycle, operations, records, pending actions, secrets; logins (one login volume per model account per Machine, signed in by device code); who may read a secret; the write behind `conduit secret set`; `condition.v1`'s values lowercase with hyphens (`sign-in-undone`; statuses `true`, `false`, `unknown` [default]); the request files' design rewrites go to V-07b | Claude | L (1.5) | V-04, V-05 | merged (#683) |
| V-07b | Align request contracts so only `purge.v1` erases data and unregister refuses under LIF-035. An unresolved stop blocks reuse. V-16a compares a failed setup hook with and without that stop and checks a ready Agent separately (items 658 and 665). | Codex | L | V-07. Rebase onto V-26kt before re-gating. Land before V-15 | merged (#731) |
| V-07t | Spec, typed-code sign-in in general beside device code ("Allow for this in general", owner, 2026-12-15). Amend LGN-014 under D-39 and align LGN-004, IFC-049, IFC-073, PND-013, PND-014 and the sign-in hook's declared return where they assume device code only. The owner types a browser-issued code privately once into the waiting sign-in task. It is relayed, validated, to the one waiting CLI on the login's own Machine, never reaches an Agent and is never kept. Before Network only the Mac client to `mac-docker` pair is open (owner, 2026-12-16). Owed rows name V-17d, V-34a and Network. Keep `docs/decisions.md` within its size limit (items 314 and 485) | Codex; Claude if filtered | S [estimate] | V-07, V-08t, V-34r. Before V-17d's build and V-20b's merge [default] | merged (#730) |
| V-08a | Spec, interface I: `start-instance.v1`, the attach stream, conduitd's two roles | Claude | M | V-05 | merged (#685) |
| V-08b | Spec, Interface cut A. Each admitted client carries one whole Interface. Cover stewardship, the owner-only socket, D-46's plain HTTP binding of every controller operation, enrollment, listing and revocation of confirmer keys, freeze, recovery codes and console recovery. Bind a signature to the exact act (items 217, 218, 228, 229, 232, 242 and 245, owner, 2026-12-14) | Codex | L (1.5) | V-06, V-07. First of A to D | merged (#703) |
| V-08t | Spec, V-08b cut B. On task handoff accept new input, void the old challenge and bind a fresh one to the continuing client. Cover the authorized inbox, secrets, filtered status, records and exports, and V-18f's journal and stream for coordinator and Agent turns. Keep past sign-in codes protected and recheck the same readers on every read. Filter participant reports as in section 1 (items 231, 232, 241, 250, 260 and 266, owner, 2026-12-14) | Codex | L (1.5) | V-06, V-07. Draft alongside A, merge after V-08b | merged (#706) |
| V-08c | Align client, steward and confirmer operations with V-08b and V-08t. Specify inbox detail, limited delay status, declared destruction and lookup after a lost reply (items 292, 310 and 312) | Codex | M (1) [estimate] | V-08b, V-08t. Before V-18a | merged (#712) |
| V-08r | Specify `console-v1` signatures for founding, recovery and optional client admission during recovery. Reserve the client ID at invitation redemption, before the device creates its request key (item 356, coordinator reading) | Codex | S [estimate] | V-08c. Before V-18a's S2 and V-18e's client join | merged (#713) |
| V-08n | Specify `invite-client.v1` for an existing Interface. Root signs issuance, the requesting client hands the code to the owner once and root signs admission separately after comparison (item 382, coordinator reading). Allow five minutes by default and at most ten [default] | Codex | S [estimate] | V-08c, V-08r. V-18a builds issuance and V-18b adds `conduit client invite` | merged (#716) |
| V-08p | Spec, V-08b cut C. Proposals, signed approval of a whole bundle, invitations, grants and expiry, eligible targets and the peer boundary. Only V-18a's fixed founding set is exempt. Only root can resume a paused approval after compromise by signing the same terms afresh. Closed grants stay closed (items 227, 235 to 237, 239, 243, 260 and 261, owner, 2026-12-14) | Codex | L (1.5) | V-06, V-07. Draft alongside A, merge after V-08b | merged (#705) |
| V-08f | Spec, V-08b cut D. Fleet rights, signed roles, Hook as the eighth family with one checked declaration and no reusable document, assignment bounds, budgets, causes, project questions and resumption (items 227, 231, 234, 239, 240, 260 and 265, owner, 2026-12-14). Retirement stops the Agent, prevents scheduling and removes its temporary home without a hardware-held key. Idle retirement stays unsigned. Track anything that must persist in a Resource (items 242 and 280, owner, 2026-12-14). V-18w enforces assignment bounds before the switch. Assign later cases to V-30f for Fleet and Hook behavior and project questions | Codex | M (1) | V-08t, V-08p | merged (#718) |
| V-08s | **Beside**. Specify steering and signed interruption of one live Agent turn. Share contracts, wire examples and cases with V-18t and V-20s (items 542, 546 and 547, owner, 2026-12-16). Amend PND-018 for `steer-turn.v1` and `interrupt-turn.v1` and cover eleven vectors (items 611, 634 and 646). | Codex | 4 text, 2 Mac | V-08f, V-08t, V-18a Part 1 and V-18e. Agree attempt identity with V-18w | merged (#729) |
| V-08i | Spec, V-08b cut E. Compress the remaining implementation protocol, preserving negotiation and failure rules (items 118, 231 and 252) | Codex | L (1.5) | V-08a, V-06. Independent of A to D | merged (#700) |
| V-11 | The workspace trimmed: `conduitd.yaml` (`role`, `identity`, `storeDirectory`, `secretsDirectory`); `conduitd controller init` on a new store, generating the trust domain (at least 128 random bits, kept in the store; `--trust-domain` dropped); the store behind a small interface; the new store marker and epoch; `conduitd run` | Codex | XL (2.5) | V-02 | merged (#676) |
| V-11s-a | The SQLite crate, on its own. **Beside** | Codex | L (2.0) | —; merges after V-02 | merged (#671) |
| V-11s-b | SQLite wired in; one suite on both stores; the default at the switch only if merged by its cut-off (section 1). **Beside** | Claude | M | V-11, V-11s-a | merged (#686) |
| V-12 | Types and packages: `machine:` required; `protocols:`. The `login` key and the `remote` grammar's removal are V-12r's | Codex | L (2.0 with V-12p) | V-02, V-03a, V-04 | merged (#680) |
| V-12p | The kept packages' Types restated; merged with V-12 | Codex | M | V-04 | merged (#680) |
| V-12r | V-12's Part B: the executed `remote` grammar removed; `toolsDirectory` removed; the Agent's `login` key (`loginResource` becomes `login`) | Codex | M | V-12 | merged (#687) |
| V-13 | Machines I, Part A: registration, `host:`, placement naming a Machine, root's default Conduit to each Machine, first start from `conduitd.yaml` | Codex | XL (about 2.6) | V-12, V-05, V-11 | merged (#692) |
| V-13b | Machines II, Part A only. Machine reports, readiness, the "Conduit's alone" mark and Machines in `list` and `inspect` (items 207 and 238). Admission belongs to V-13d | Codex | L to XL (about 1.9 with a rebase) [estimate] | V-13, V-16b | merged (#698) |
| V-13d | Machines II, Part B. Pending guest admission, restricted evidence, signed admit or refuse and changed reports invalidating approval. For a keyless guest, the admitted host's role reads the runtime identity locally against a one-use challenge bound to host, guest and runtime. Record the channel. Root signs those facts (items 207, 222, 223, 243, 260 and 263). Show only a mismatch flag before admission outside root evidence, ask afresh after refusal or expiry and notify on new sharing episodes [default] | Codex | XL [estimate] | V-13b, V-08b, V-08t, V-18a | merged (#759) |
| V-13r | Machines I, Part B. Part 1 deletes the Pool-entry code and schemas, PLC-013 with `shared-host.v1`, PLC-024, ENR-010 and PRV-015 with `place.v1` (items 207 and 230) | Codex | L | V-13, after V-25 | merged (#696) |
| V-13rc | Machines I, Part B. Part 2 moves the commit that creates the store into first start (items 207, 238 and 273) | Codex | M to L [estimate] | V-13r, V-16b | merged (#699) |
| V-13s | The Resource `store` of the Pool `core`, made at first start. Show its size and let Conduits reach it like any Resource. At first start also refuse a nonempty orphan SQLite rollback journal when the database is absent (item 273) | Codex | XL (about 3.0 with a rebase, item 207) [estimate] | V-13, V-16b | merged (#709) |
| V-14 | Cut A. Conduit grammar by `protocol:`, held offers and operation identity, the secret-only form and CEL checks on `when:` at registration. Refuse restricted use without its enforcer (item 216, owner, 2026-12-14) | Codex | XL (about 2.8) [estimate] | V-13, V-06, V-16b, V-13r. Start independently of V-13b Part A. Prefer to merge after it so cut A can rebase over its reports and projections | merged (#711) |
| V-14m | V-14 cut C. Check the placer's own Conduit to the Machine at registration and at every start, including restart and retirement. Keep the original sender even after setup ends. Root may close its default, blocking new placements until it opens another (items 148 and 216) | Codex | XL (about 1.5) [estimate] | V-14 | merged (#719) |
| V-14l | V-14 cut B. The machine role decides locally on per-grant lease state, records before invocation, checks again at send and acts on a pushed close. Cover lapse, renewal and inspection per restriction (items 164 and 216). Supply the per-grant view and final-send fence for V-24's egress files under the lease-file publisher contract agreed with V-23 cut P and V-24 [default]. Show a new folder grant to a running container Agent as unreachable until its next start (item 263, owner, 2026-12-14). Own lease IDs, decisions and diagnostics through the OPS-023 chooser above. Track one provider ownership record until confirmed end and fence pending calls before stop (items 554 and 598) | Codex | XL (about 1.6) [estimate] | V-14, V-13b and V-14m. Rebase on V-26p. Land before V-23L | Codex fix 6 for B‴ and the lease table is frozen until the owner resumes the PC (see **PC paused** above). ACC-014 wrongly beat ACC-032. Rebase on landed V-26p and migrate it to B‴, then Codex re-check and clerk (items 718, 753 and 765) |
| V-14v | Bound schema validation. Use linear-time patterns without backtracking. Refuse a compiled program over 10 MiB under SUB-011 at admission or PKG-023 at install (owner, 2026-12-16). Memoize admission walks, bound shared `allOf` expansion, prove 10,000 links on a 2 MiB stack and cap SCH-009 at 64 paths. Preserve other verdicts and diagnostics, check partial paths and count work in tests. Align loader, controller, conformance, client and app on jsonschema 0.66.1 (items 506, 551 and 620). Under invariant M only the compile module constructs `Compiled`, the sole schema input to validation. Resolve references once at compile time. Select the first error from one stream. Bound work by schema positions × value locations. Count one compile per schema position per registration and linear work at depths 10, 100 and 1,000 (item 755). The owner kept the 2,048 nesting limit (item 702, owner, 2026-12-17). Test RegisterProject, InstallArchive and Agent registration separately. Send values and defaults through one bounded validator that refuses greater depth under SUB-011 before descent, without an internal error. Document in DL10 that this rejects some formerly accepted inputs to prevent stack exhaustion (items 674 and 678). | Codex and Claude on the Mac | XL (about 5, item 493) [estimate] | V-14 cut A. Off the critical chain. Sequence shared edits with V-14l, V-16a, V-18a and V-26s | merged (#736) |
| V-15 | Remove `register-replacement.v1`, `retire-with-resources.v1` and `retire-with-agents.v1` and their cascades. Only `purge.v1` erases data (owner, 2026-12-15). Until V-18a verifies signatures, refuse records purge as unavailable under CNF-010 without erasure or a gap (items 649 and 678). | Codex | M | V-02. Rebase after V-07b, land before V-16t | merged (#743) |
| V-16a | Controller Instances, cut A. One live Instance per object, a durable ID and end cause, `start-instance.v1` with V-14m's placement check, stop and end evidence in place of `Running`. Retiring an Agent stops it, makes it unschedulable and deletes its home. The home holds only temporary working files, so its deletion is non-destructive and needs no hardware-held key. Keep persistent data in Resources (LIF-035, item 280, owner, 2026-12-14). On recovery restart Resources once and leave Agents waiting (items 66, 216 and 252). At integration take both SHOULDs from V-26s (item 509). Check the secret-read and REV-014 restart reasons. Only persisted waiters or a test hook reach them since SEC-005 removed the restart from `decide`. Give an epoch-refused read MCH-036's remedy in place of the lease-expired remedy. That error predates the rebase. Own K and L above. Compare at least 10,000 generated histories per run to an independent model and keep counterexamples as regressions (item 661). | Codex | XL (about 3.5 plus 0.5 in reserve for the launch contract) [estimate] | V-14m, V-08a. Merge after V-16b, V-26 cut K and V-16g's certificate check | cut A merged (#744). Cuts B onward remain open |
| V-16v | V-16a cut V. Authorized Instance inventory and evidence for actual isolation and restrictions, including mounts, socket holders, hidden members and unknowns. V-24 supplies real Docker evidence (items 151, 248 and 252). Intersect expected records with current inspection rights (REC-008 and ACC-033). Check withheld records against root's view, report gaps and show the host cause as MCH-025 permits (item 672). | Codex | XL (about 1.5) [estimate] | V-16a, V-13b. Can run alongside V-17a | Claude fix 1 complete. The runner checks records per reader and reports `recordsComplete` under REC-006. All 19 guard reversals caught. REC-008 and LIF-013 tags on V-18a rows and defaulted State fields remain open. A has rebased on #730. Rebase on its final head, then Codex re-check and clerk after A lands (items 721 and 754) |
| V-16t | V-16a cut T. Broader retirement, cleanup and reconciliation, including name reuse and races between removal and a successor starting. Extend `purge.v1` to one retired Resource by ID and revision, with a hardware-held key, provider cleanup and a tombstone (items 257, 409 and 490, owner, 2026-12-16). Required before the switch (item 248, owner, 2026-12-14). Keep ownership or uncertainty from guest delivery through restart. Replay exact repeats under current disclosure and grants before resolving the subject. V-22 proves physical cleanup (items 647 and 655). | Codex | XL (about 1.5) [estimate] | V-16a A and V-15. Reconcile V-07b and drop the duplicate CNF-010 records refusal after V-15 (item 736). V-18a for signed purge | merged (#754) |
| V-16b | The machine role, built in: the runner keyed by Instance; lease and epoch fields, an Instance ending as `lease-ended` when its lease lapses; the server gate as the kit has it | Codex | XL (about 3.0, items 198 and 207) [estimate] | V-02, V-11, V-08a | merged (#695) |
| V-16g | The server gate over TLS. Pin the bridge to each Instance's certificate and reject reuse. Under Q26 [default], V-26 and V-16a remove the controller address from provider launches (items 198 and 212) | Codex | M to L (about 1) [estimate] | V-02, V-11, V-08a | merged (#707) |
| V-17a | Secrets, cut A. Check the repository Resource's own secret-read grant, authorize and record the read from `secrets-file` before start and keep the result private. Fail closed on incomplete delivery (items 72, 245 and 252) | Claude after a filtered build step, Codex for fix 1 | L to XL (about 2) [estimate] | V-14m, V-16a, V-16b, V-26 and V-26s (file secrets) | merged (#756) |
| V-17e | V-17a cut E. The trusted git gateway applies the credential only at the final send for that Instance, destination and operation. Prove revocation of the git grant, lapse, rotation, erasure and proxy death (items 216, 245 and 252). If the second rotation write is refused, keep the first and record both results without disclosing either value (item 528) | Codex | L to XL (about 1.5) [estimate] | V-17a and the agreed V-23g receiver contract. Merge after V-23 cut P | not started |
| V-17b | Logins, cut G. One real `login` link through a same-Machine filesystem Conduit. Share one login Resource and volume per model account and Machine. Prove that closing one Agent's grant leaves the other working (items 17, 216 and 252) | Codex | XL (about 3 with a rebase) [estimate] | V-14, V-07, V-12r. Land before V-20b | merged (#751) |
| V-17k | V-17b cut K. Keyed discovery and one selected sign-in callback through the dispatcher. Refuse the wrong revision and keep evidence private (items 231 and 252) | Codex | M (about 1) [estimate] | V-20b and the agreed V-17b interface | brief ready (item 487). Holds for V-20b's merge (item 662) |
| V-17d | V-17b cut D. Signed, scoped device-code sign-in through the real login Instance. Select the method under V-07t and hold the typed relay until a Type declares it eligible (item 485). Check the model account, undo a mismatch and cover handoff, expiry, retry and lapse acknowledgment. Only clients of the initiating Interface and root may read the code (items 218, 231, 232 and 241, owner, 2026-12-14). Test an omitted method and explicit device choice separately before native dispatch. Refuse unsupported typed entry before prompting, including at handoff (item 659). | Codex | XL (about 2.5) [estimate] | V-17b, V-17k, V-16a, V-08b, V-08t, V-18a, V-07t | not started; brief ready (item 487) |
| V-18a | The controller's client API. Require an admitted client on the owner-only socket, retiring root's helper. Until then the helper may read secrets only for testing (D-37, HOW-WE-WORK rule 48). Verify the per-request proof and local peer under V-08b. Serve every controller operation over plain HTTP per D-46. Test parity with MCP's checks, decisions and records, and RFC 9457 errors. Bind remote credentials to the device, with the remote route in Network (items 232 and 245, owner, 2026-12-14). Enforce freeze and protect code reads. Let clients of the same Interface hand off long tasks, supply input, detach, wait and cancel. Enroll, list and revoke confirmers, renew recovery codes and protect the last root key. The controller writes the prompt and checks a signed challenge bound to the act's hash, requester, expiry and nonce. At `conduitd controller init` the first hardware-held root key signs one fixed set covering root, the controller Machine, the core Pool with management, access and store, the four initial grants and the first root client. Root's management grant includes guest admission and refusal. Issue codes once. `conduitd confirmer recover` binds a new root key. Client admission requires its own signature (items 228, 242, 253, 254, 257 and 260). Align V-08n's CLT-013 route with CLT-001, CNF-003 and IFC-064 for root. The signed admission enrolls the client's distinct hardware confirmer key without a separate confirmer invitation (item 490). Document DL8 retention with V-18f [default]. Use N above. Report unsent private delivery under its own rule, with no effect (item 675). V-18a gates before V-15. V-18a owns the later integration check of CNF-010's operation set once V-15 lands (items 665 and 782). | Codex | XL (about 3.5 including 1 for HTTP and tests) [estimate] | V-08b, V-08t, V-02, V-11. V-26s for secret writes. V-08n for invitations | merged (#734) |
| V-lt | Hotfix for the socket assignment tests. Detect a stalled handoff without charging fixture setup and completed requests against the same deadline (item 1096). | Codex | S | V-18a | merged (#749) |
| V-cdt | Hotfix. Give each test process a private socket root so processes with the same PID cannot delete each other's stores. Use `TMPDIR` when the socket path fits (item 910). | Codex | S | V-18a | merged (#750) |
| V-18a-r | Restore V-18w's `assignments-dispatch` in the conformance runner. Give later cases a portable founded-client recipe using a synthetic device key. Supply `deviceKind`, `publicKey` and the `join` reference. Have the controller verify the signed join under CLT-001, CLT-010 and IFC-071. Keep admission checks intact. Remove V-18a's temporary expected failure when the case passes (item 726) [default]. | Codex | S (0.5) [estimate] | V-18a, V-18w and V-03. Required before V-29 | merged (#742) |
| V-18p | Durable proposals for new Pools, Resources and Interfaces, from the first project Pool onward, including the trial's Resources and dispatch Interface. Validate documents, grants, lifetimes and any single-use invitation. Proposing changes nothing. Recheck approval rights for every kind and apply the exact signed bundle once as the approver, all or nothing. Test races, replay, expiry and denials with reasons (items 236, 237, 239 and 260, owner, 2026-12-14) | Codex | XL (about 2.5) [estimate] | V-08b, V-08t, V-08p, V-18a, V-13s, V-14m | first hold reached (item 407); signed approval waits for V-18a |
| V-18i | Interface lifecycle beyond the trial. Prove recorded root transfer, replacement of a delegated steward, key rotation and compromise, client exit and retirement across Interfaces. Require root to sign for a suspect steward. If compromise of the first root key dates back to first start, preserve and list founding grants for root review while replacing the key. Keep each path closed until proved. Finish before V-29 (items 217, 228 to 235, 242, 248, 256 and 261, owner, 2026-12-14) | Codex | XL (about 2.5) [estimate] | V-18p | not started |
| V-18e | `conduit-client`, the crate shared by the CLI and app. Bind a proof to each socket request using V-18k's separate client key provider. Handle typed HTTP calls, challenges, handoff, tasks and errors (items 232, 245, 254 and 260, owner, 2026-12-14) | Codex until Claude 2 signs in | XL (3) [estimate] | V-02, V-08b, V-08t | merged (#721) |
| V-insp | Hotfix for assignment inspection. Declare record gaps and completeness in `inspect.v1` and check the shared client against the controller before and after closure (item 1110). | Codex | S | V-18a, V-18e | merged (#752) |
| V-18k | The Mac's separate request key provider and Secure Enclave confirmer. At S3 test whether Rust alone ensures user presence on every signature and keeps key material in the Enclave. If either fails, integrate V-18s. Before V-18b allow 15 minutes with the owner on a disposable installation. Test Touch ID and login password separately, cancellation and wrong-act refusal, then delete the test key (items 254 and 266, owner, 2026-12-14) | Codex on the Mac [default] | M (1), L (1.5) only with V-18s [estimate] | V-08b. If S3 requires Swift, V-18s before final integration and the attended check | merged (#710) |
| V-18k-f | Hotfix for the attended Mac signer check. After possession, verify one founding signature and reject it for a changed grant before binding the disposable root key (item 398, owner, 2026-12-15). | Codex | S | V-18k, V-18sc | merged (#755) |
| V-18kc | V-18k's Linux path-safety correction. Check the confirmer installation's ancestors and private directories on a controlled tree on Linux and macOS (item 343) | Codex on Linux | S | V-18k | merged (#715) |
| V-18s | **Conditional** Mac signer package. If V-18k's S3 finds Rust cannot guarantee both presence and confinement, ship a separate versioned, digest-pinned Swift program. It creates the Enclave key and signs exact bytes after confirmation over a narrow local client-side signer contract. The Rust client and app retain parsing, act binding, custody decisions and errors (item 266, owner, 2026-12-14) | Codex on the Mac [default] | M (1 for the package alone) [estimate] | V-08b and the S3 finding. Release before final integration and the switch if needed | merged (#708) |
| V-18sc | The signer's console release, `signer-mac` 0.2.0. Accept the `console-v1` frame beside the two existing prefixes and release with an independent Mac rebuild. Require a strict parse of the entire JSON frame and its exact shape before signing. Test every truncation with `}]` and `]` inside strings. Name IFC-062 on refusal (items 745 and 750). Pin 0.2.0 in `conduit-client` and sign console acts against V-18a's console vectors, with a fake driver in tests. Give every declared output a missing-member negative example (items 288, 356 and 465) | Codex on the Mac | S to M (about 1) [estimate] | V-08r, V-18e and V-18a's console vectors. Before the owner's attended signer check and V-18b B1 | merged (#735) |
| V-18b | Seed CLI, B1. One binary also installed as `conduit`. Shared request handling, private input, JSON lines and refusals naming their rules. Show evidence only to authorized clients. `list`, `inspect`, `close`, `call`, task handoff, `records`, `pending`, `answer` and exact signed approvals (items 231, 237, 239, 260 and 267) | Codex | L (1.5) [estimate] | V-18a, V-18e, V-18k, V-18p, V-18sc and the owner's attended signer check. Check V-13d and V-16v before merge | not started. Await V-18sc's landing and the owner's attended check (item 769) |
| V-18b-b | Seed CLI, B2. Machine list, inspect and admit, Instance list and start, `sign-in` with device codes only for authorized clients and a typed code taken privately once under V-07t (item 485) and `conduit confirmer` enroll, list, revoke and renew-codes (items 100, 231, 257 and 267). A root client enrolls its hardware key through admission. No separate confirmer invitation (item 490, owner, 2026-12-16) | Codex | L (1.5) [estimate] | V-18b, V-13d, V-16v, V-17d. Parallel with B3 | not started; brief ready (item 487) |
| V-18b-c | Seed CLI, B3. `apply`, `remove`, `package install`, `value set`, `secret set` and `conduitd` run, start, stop and status. Show declared destruction at install (items 234, 237, 257 and 267) | Codex | L (1.5) [estimate] | V-18b, V-26s. Use V-19's service contract even if installation slips. Parallel with B2 | not started; brief ready (item 491) |
| V-18f | The change feed. One durable, append-only journal per Fleet in commit order for pending actions, Instance states, Machine status and records. Clients page through history and tail it over HTTP/2 or HTTP/3 with Server-Sent Events (SSE) from the same opaque cursor, with long polling as fallback. Agents use MCP subscriptions and the same cursor read. Deliver at least once and apply each event once by ID. Reauthorize each page, stream and reconnect. Cut reads and pushes on freeze or revocation. A frozen client needs an explicit thaw and a fresh check. Disconnecting leaves the turn running. Live partial turn text belongs to V-36t (items 250 and 266, owner, 2026-12-14). With V-18a document DL8 retention until root purges. Trim referenced journal entries at purge, mark the IFC-076 gap and disclose backup retention until rotation. Expose `sequence` if possible, otherwise V-18r adds it (item 501) [default] | Codex | XL (2.5) [estimate] | V-18a, V-18e. Check V-13d and V-16v before merge | merged (#741) |
| V-18w | Dispatch, cut T. The controller checks each named assignment's turn Conduit and deadline, debits it once at durable dispatch, exposes the remaining bound and honors close (items 177, 179, 181 and 267). Settle each charged attempt and earliest eligible single-use claim once. Refund both only on proven non-dispatch. Keep an uncertain handoff charged with an unknown outcome until corrected. Preserve dispatch facts (items 580 and 589) | Codex | L (1.5) [estimate] | V-08f, V-14 cut A | merged (#728) |
| V-18t | **Beside**. Check both grants, proof and the live attempt. Dispatch concurrently through the machine role to one keyed worker. Record independent outcomes. Prove both stores, admitted HTTP, Agent MCP and CLI parity with a scripted worker (items 547 and 669). Use V-14l's chooser and V-18a's commit pipeline. | Codex | 18 portable, 6 Mac | V-08s, V-18a, V-18e, V-18w, V-16a A including K and L, and V-03. Coordinate with V-17k and V-18f. Spare slots only | brief adopted. Wait for V-18a and remaining inputs (items 735 and 762) |
| V-18w-w | Dispatch, cut W. Ship the external dispatch and completion client at the switch on its own admitted Interface, without a workflow service. Write the core as the Activity layer the Temporal worker later wraps (item 499, owner, 2026-12-16). Use controller records and the feed to wake the coordinator once per completion. Derive the wake's idempotency key from the causing invocation (item 501) [default]. Retire the waiter, handler and preflight scripts (items 153, 177, 179, 218, 242 and 267) | Codex | M (1) [estimate] | V-18w, V-08b, V-08t, V-08p, V-18a, V-18e, V-18p. Prove wake and restart with V-18f | brief ready, Activity layer agreed. Wait for V-18p (items 491, 499 and 776) |
| V-19 | Start `conduitd` at login under launchd from a retained, revision-matched build. Keep the Mac awake during Agent turns (items 191 and 192, owner, 2026-12-13). Packaging belongs to V-19p (item 219, owner, 2026-12-14). **May slip** | Codex | M (items 198 and 207) [estimate] | V-11, V-13. Q3 still gates the launchd test and whether its evidence is required for merge (item 198) | not started |
| V-20a | `agent` and `agent-codex` reset: accepts Codex clients in the tested stable 0.177.x range; its own sandbox off only inside a container; the shared wrapper crate is V-20c's. Ranked first | Codex | L (2.0) | V-04, V-07, V-02 | merged (#691) |
| V-20b | Codex device login inside a container into the model account's login volume. Verify the executable and image digest. Return the code privately to V-17d for display by V-18b-b, never to an Agent. Agree the method selection and input with V-17d and V-34a under V-07t (item 485). Prove the flow on scratch. V-29 is the first real managed sign-in (items 101, 193, 203, 231 and 265). Give container work priority after the chain (item 504). Require matching live `requestState` on retry under PND-013. Refuse a stray `typedCode` (items 612 and 689). | Codex | XL (2.5) [estimate] | V-20a, V-21. Stack on V-17b. S8 needs review and V-21b's verified Arm release. Merge after V-07t [default] | fix 2 built on V-17b's fix 2. After V-17b lands rebase and drop copied #730 definitions. Codex checks both changes. Reseal and run S8 after V-22's windows (items 689, 710 and 738) |
| V-20c | The shared wrapper crate, a library in `packages/agent` (item 409, owner, 2026-12-15). **Beside**; before V-34a | Codex | M | V-20a | not started; brief ready, holds for V-20b (item 409) |
| V-20s | **Beside**. Ship shared Agent contracts and pins. Qualify an opt-in Codex app-server worker with a fake and platform checks. Bind `turn/steer` to `expectedTurnId`. Prove `turn/interrupt`, stale attempts and lost replies. Leave exec unchanged (items 547 and 669) | Codex | 22 portable, 8 Mac | V-08s. Wait for V-20b, V-20c and V-35g to release shared paths. Integrate with V-18t before exposure. Use V-21b for container proof. Spare slots only | brief adopted (items 669 and 735) |
| V-21 | Images. Worker with plugins and telemetry off [default], Envoy by digest and a base image with a supervisor. Ranked first. S7 passed in Docker window 7 on the approved image for V-20b (items 203, 205 and 238) | Codex | L (1.5) [estimate] | V-20a | merged (#720) |
| V-21b | Pack the Codex worker and login archive for Mac and Linux on Arm only. Build `linux/arm64` in the pinned Rust image. Run it and `darwin/arm64` on their platforms and match both Types' `platforms` to that proof. Drop Linux x86-64 until proved (item 263, owner, 2026-12-14). | Codex [default] | S (0.5) [estimate] | V-12, V-21 | portable part built. Mac Arm builds, Docker proof, release digest and verification follow V-23L's UDP window (items 513 and 738) |
| V-22a | The walking skeleton: one container through the runner, the `docker` package and the server gate | Claude | L (1.5) | V-02 | merged (#701) |
| V-22 | Docker provider. Own volumes, internal networks and worker and proxy containers without bind mounts. Read runtime identity, check the image digest at each start and report neighbors and socket holders. Set a default lifetime. Record `expired`, `exited` with `exitCode` and `signal`, and `out-of-memory`. Remove anonymous volumes on stop and restrict writes and executables in the identity folder. Correct the startup wording, staging refusal reasons, exit line's stop claim and test response (items 193, 263 and 271). Set and verify the worker's proxy as its DNS resolver for V-23L | Codex [default] | XL (2.5) [estimate] | V-16b, V-21, V-21b, V-16g, V-26 cut K, V-22a (items 203 and 252) | implementation and offline checks complete. Sealed binaries await Docker windows W1 to W5 with V-21's images after V-21b (items 513 and 738) |
| V-23g | Egress, cut G. The git gateway checks repository and operation on every request and gives V-17e the credential handoff at send. Permit fetch only and refuse pushes until V-23b (items 164, 264 and 267). Stream replies with a 256 MiB limit, 30 seconds idle and ten minutes overall by default (item 497) | Codex [default] | XL (about 3, item 404) [estimate] | V-14 cut A, V-06. Section 1's repository checkpoint before merge | merged (#722) |
| V-egt | Hotfix for the git egress tests. Wait for each request checkpoint in order and fail if progress stops under load (item 1092). | Codex | S | V-23g | merged (#749) |
| V-23 | Egress, cut P. One Envoy per Instance, whole-host TLS passthrough and the machine role's check at use. End the Instance as `proxy-exited` when the proxy dies. Prove both routes in a Docker window (items 164, 264 and 267). Agree the lease-file format with V-24's publisher and V-14l's view before the proxy work. Drain in-flight git requests before the shutdown `recover` (item 481) [default]. Integrate V-23L and prove live grants in P's window (item 504). Show credentialed git waiting for the next start in inspection (items 584 and 588). V-17e follows P for the combined production proof in V-24 (item 639). | Codex on PC, Mac for the window | XL (about 2.7 including 0.2 for integration) [estimate] | V-14, V-06, V-23g. Stack on V-23L and rebase after it. Require its UDP proof, DNS responder, live lookup, git routing and CON-013 amendment before the window. Merge after V-23L, V-14l, V-22, V-16a cut A and section 1's repository checkpoint | built and rebased on V-23L's `584dcbf9` (`64d41030`). Each store passed 581 focused tests after isolated reruns. Claude verifies on the Mac. A test that passes only in isolation is a must unless load explains it. Keep the original seal until the B‴ rebase, then check the changes and reseal in a Docker window (items 757, 758 and 766) |
| V-23L | Make mid-run `http` and uncredentialed `git` grants live. Answer DNS through Envoy's `udp_proxy` and bind git per request. Add only credentialed git to CON-013's next-start exceptions (owner, 2026-12-16). Close blocks new requests immediately. A dispatched fetch may finish after close. A later Instance end cuts even a buffered reply. Use V-14l's chooser and pass its denial unchanged through the runner (items 588 and 598) | Codex [default] | M (1.0–1.2) [estimate] | V-23g. Stack on V-14l. Require the Mac Docker Desktop UDP proof and land before V-23's window | fix 4 (`584dcbf9`) on V-14l fix 5. Rebase onto fix 6 for B‴. The new re-check supersedes the interrupted one. Cover the 14 retries and the interrupted test. The Mac UDP proof then needs a Docker window, currently blocked (section 3, items 727, 738, 757, 765 and 766) |
| V-24 | Controller Docker integration. Rehearse section 1's trial on scratch with test keys, including signed admission of `mac-docker`, delegated creation, a shared device-code login and fetch-only access. Prove the disk floor, image and certificate pins at every start, folder mounts at next start and unmounts (items 164, 203 and 216). Prove production egress with V-23 cut P, V-22, V-14l, V-16a A and V-17e together (item 639). Rehearse V-35g's allow and hold for both roles. Test the trial's spending holds and V-23L's live grants through V-23 cut P, including the next-start exception for credentialed git. Close one live grant on receipt while another works, then prove expiry under lost delivery. Prove the drain before the shutdown `recover` (item 481). Leave real admission and sign-in to V-29 (items 263 to 265, owner, 2026-12-14) | Codex [default] | XL (2.5) [estimate] | V-14l, whose per-grant view feeds the egress files. Release that edge only if an existing trusted reader of committed grants passes this order's two-grant close and lapse proof on both routes. V-16a, V-16v, V-17a, V-17e, V-17b, V-17d, V-13b, V-13d, V-18p, V-22, V-23L, V-23. Require V-35g for the rehearsal and V-16t if it changes these paths. Merge after V-20b and section 1's repository checkpoint | not started |
| V-25 | `github` reset; the name of its read front [default, set at the order] | Codex | S | V-06, V-12 | merged (#693) |
| V-26 | Provider kit, cut K. Identify each Instance by ID at start, inspection and stop. Split workload and server gate delivery for `start-instance.v1`, remove the provider launch's controller address and port the Docker skeleton. Correct PRV-009 status casing and prove controller installation of the Docker archive in a gated test (items 251, 267 and 271) | Codex | XL (2.5) [estimate] | V-08a, V-02, V-22a | merged (#724) |
| V-26kt | Shorten V-26 cut K's three provider inspection tests by splitting each set of 48 cases by transport group. Keep every case, assertion and timeout. Target under 60 seconds per test on the Mac (item 696). | Codex on the Mac | Unpriced | V-26 cut K. One commit on #730 before V-07b re-gates | merged (#732) |
| V-26kt-f | Hotfix. Wait for the provider inspection reader to observe EOF before advancing to the next row. Reproduce the delayed reply race deterministically. | Codex | S | V-26kt | merged (#748) |
| V-26s | File secrets, cut S. One `secrets-file` folder per Machine. Bind reads and atomic `set-secret.v1` writes to that folder, refuse read-only stores and fold SEC-022 into SEC-005. Cover Keychain with test doubles, privacy and recovery (items 72, 267 and 565) | Codex | L (about 1.5) [estimate] | V-08a, V-02, V-22a. Independent of K | merged (#723) |
| V-26p | PRV-017. The controller fetches the archive through the package-source provider claiming its scheme, using `fetch-package.v1`. Check the digest and refuse fallback on a claimed scheme (item 267, V-26 D12 [default]). Order refusal pairs locally until V-14l. Lock installs by version and bound purge waits. Accept consistent pin repeats with a subset of shared client IDs (items 628 and 686). | Codex | M (about 1) [estimate] | V-26 cut K. Land before V-14l and V-29 (item 753) | merged (#753) |
| V-27 | Experiment 035's pre-registration: store recreations and the owner's minutes; after the new dogfood's own questions are answered | coordinator | S | V-01 | merged (#702) |
| V-35g | Implement section 1's included-first Codex guard under LGN-006, LGN-010 and IMP-013. Take the role-margin contract and case from V-35s. Use the shared decision and proof below (items 578, 587, 595 and 623) | Codex | S (0.5) [estimate] | V-20a, V-08f and V-18w cut T. Merge after V-17b and V-20b. Before V-24's rehearsal and V-29 | merged (#739) |
| V-ccr | Hotfix: the Claude Code wrapper's guard bounds every wait by its deadline and reaps its reader child; fixes main's flaky `guard_usage_read_failures_answer_cannot_tell` (item 955). | Codex | S | V-35g | merged (#745) |
| V-mem | Hotfix for the usage guard tests. Keep only the values each fixture needs from a transition so concurrent tests fit in memory on both stores (item 1013). | Codex | S/M | V-35g | merged (#747) |
| V-29 | **The switch sitting** (items 264 to 266, owner, 2026-12-14). Follow section 1. The owner enrolls root, keeps the codes offline, admits the guest, signs the live bundle and signs in afresh through Conduit after notice and the device-code check. Verify the expected model account. Run V-27's fetch-only trial, independent verification and escape test under the spending rule. Check V-35g on every live start. The owner keeps the trial's full JSON Lines export and its SHA-256 off the Mac (item 501) [default]. The owner keeps or defers remaining register rows by owing order. In preparation the coordinator sets `newPromisesOwed` to `refused` [default] | owner | — | Every switch input, excluding all beside and may-slip rows and every app order. Require V-26kt, V-07b, V-15 and V-16t in order, V-14v, V-18a-r, V-35g with a supported client report, V-24's scratch proof, the attended key check, section 1's repository checkpoint, device-code eligibility and the register checks (every promise has a case or row, none owed by a switch input) | brief ready. Blocked on switch inputs including V-35g's proof (items 625 and 678) |
| V-34r | Research for V-34a: Claude Code's sign-in in a headless container with the code kept to the owner's screen; its refresh, in place or by rename; the hosts to allow and refuse; its telemetry switches; a version pin; a non-root user. Text, no slot. **Beside** | coordinator | S | — | done (item 411); its questions answered (item 485) |
| V-34a | `agent-claude-code` on V-20c's shared wrapper crate; a Claude Code layer on V-21's base image; its typed-code sign-in under V-07t: the owner types the browser-issued code privately back to the waiting CLI, and it never reaches an Agent. Pin the newest Claude Code release at dispatch. Report the personal-account result separately; managed seats wait for the Team-account rule (item 485). **Beside**: in the lowest ranks, pausing like the SQLite orders | Codex | M [estimate] | V-20c, V-21, V-34r, V-07t | not started; brief ready (item 487) |
| V-44 | **Beside**. Share a payload-free diagnostic constructor and generate shape tables from schemas. Back up B‴ with a lint for text patterns that bypass the OPS-023 chooser. Cover V-17b's rare disagreement between routes on the deciding rule and pin both directions in the test (items 535, 572, 622, 630, 712 and 718). | Codex [default] | Price at dispatch | V-26 cut K, V-26s and V-14l. Next light slot after switch inputs take priority | not started (item 700) |
| V-36s | **Beside**. V-36w's steering composer. Bind the selected live attempt in Rust. Recover by lookup without a second send | Codex [default] | 6 steps | V-36r, V-36w, V-18e, V-18t, V-20s and V-18b B1 parity. Independent of feed and signer | not started |
| V-36i | **Beside**. Separate native review and signature for each interrupt. Distinguish the receipt from evidence the turn ended | Codex [default] | 6 steps | V-36a, V-36a-b, V-18t, a qualified worker and a signed V-18b B1 call first | not started |
| V-34i | **Beside**. Prove streaming interrupt alone on Claude Code. Never queue text that could start a new turn | Codex | 12 steps | V-34a, V-20c, V-20s shared contracts and V-18t | not started |
| V-36x | **Beside**. Record D-45's timing exception, trace second-client admission and date the option in experiment 035 | Codex on Mac | S (0.5) · 0/2 | D-45 (owner, 2026-12-15), V-27, V-08c, V-08r, V-18a Part 1 | merged (#717) |
| V-36c | **Beside**. Stage 1. Rust views, CLI inventory and forms over V-18e's typed calls and operation descriptors. Check inventory against current contracts and require a reviewed reason per operation (item 569) | Codex | L (1.5) · 12/6 | Reviewed V-36x scope and V-18a Part 1 to start. Land after V-36x and V-18e with an external consumer check | merged (#727) |
| V-36u | **Beside**. Stage 1. Port reviewed layouts, generate read controls and harden Tauri 2 with separate permissions per window | Codex | XL (2) · 10/14 | V-36c, V-36x trace and review of the draft's fifth row (screenshots) | merged (#727) |
| V-36r | **Beside**. Admit the installed app as its own root client. Refresh scoped Dashboard counts, authorized reads and filtered Records. Show sidebar state, two-way grant links and Machine readiness. Hide ended work behind a removable filter. Preserve reading position. One palette runs reads. Preserve drafts on recoverable failure only for matching actor, read and schema (items 534 and 544). List connected clients with `list-clients.v1` (CLT-005). Distinguish prepared from reachable. Show size only when reported and price only from a cloud provider (item 676). | Codex | 35 steps provisional · 16/19 | Stack on V-18a. Require V-36u, V-18e and V-18k. Live use requires the [invitation route](#second-client-admission) through V-08n, V-18a and V-18b and a scratch join | merged (#738) |
| V-36w | **Beside**. Generated writes, single-target calls and task recovery. The same palette opens write forms without submitting. Close the selected grant alone and refresh both ends. Keep unmatched sends visible after a lost reply. A selected decision replaces input and suppresses Send. Preserve drafts and offer the CLI until native review is ready. Offer no steering until V-36s (items 542 and 544). Show “Used by N” or “No one can use this yet” before close as well as on inspection (item 676). | Codex | 23 steps · 15/8 | V-36r, V-18e. Compare with V-18b B1 before landing. Use V-18p and V-16v as their operations land | not started |
| V-36f | **Beside**. Follow Fleet history in commit order. Fold turns into summaries with linked steps, keeping failures and gaps visible. Recover the cursor and reading position on replay. Keep Refresh. Partial text stays with V-36t (item 544) | Codex | 17 steps · 12/5 | V-36r. Agree on the reader at V-18f S1 and land after V-18f and its producers. Independent of V-36w and V-36a | not started |
| V-36a | **Beside**. Pass only the decision reference to Rust. Re-read all members and show the complete controller prompt and changes in native review with no default answer. Sign one exact creation bundle. Verify publication before showing a receipt, refresh both views and restore focus (item 544) | Codex | 33 steps · 7/26 | V-36r, V-36w, V-18p, V-18k through V-18e, V-18sc and V-18b B1 parity. No feed dependency | not started |
| V-36q | **Beside**. Qualify one installed Mac candidate and record the eligible subset and fallback privately. Reserve two of six steps for final comparison and the owner check | Codex on the Mac | S (0.5) · 0/6 | V-36x, V-36r and only the selected landed features. Check against the final trial binaries and dated method | not started |
| V-36a-b | **Beside**. Remaining B1 answers, task handoff, Machine, Instance, sign-in and confirmer paths. Invalidate native admission review on a changed report. Start separately (item 544). Remove connected clients with `remove-client.v1` (CLT-003, item 676). | Codex | 31 steps · 8/23 | V-36a, V-18b, V-18b-b, V-13d, V-16v, V-17d, V-18sc. Recheck V-18i for lifecycle operations | not started |
| V-36a-c | **Beside**. Documents, packages, private writes and CLI coverage. Open settings at the selected source only after checking document identity and digest (item 544). Distinguish inherited from added settings and linked from copied sources (item 676). | Codex | 32 steps · 11/21 | V-36a, V-18b-c, V-18p, V-26s, V-18sc and V-19's service contract. Coordinate shared work with V-36a-b | not started |

**First table at #730.** Count V-01a and V-01b together. Of 107 orders,
54 have merged and V-34r is done without a landing. Of 52 open orders, 34 lead
to or include V-29 (29 priced builds, V-26kt, V-07b, V-15, V-02b and the sitting),
three may slip and 15 run beside the inputs. V-18a remains open after Part 1.
V-19 yields Rust slots to inputs. V-30 runs first through Conduit, then V-02c.
Resume unfinished product work after V-30. V-36q can qualify app use in
experiment 035 only before live setup.

**Turn steering** (items 542, 546 and 547, owner, 2026-12-16). Only the
initiator or, for a worker's live dispatch assignment, root may intervene.
At decision and dispatch root must be able to inspect the worker Agent
through its owning Fleet under ACC-033 row 6A (item 634).
Each needs a separate grant on that Agent. Coordinator, Hook
and Fleet membership confer no authority. Bind the invocation and attempt.
A steer submits text once by deliberate action. Sign every interrupt, including
root's. A receipt proves acceptance or a request for that exact attempt.
Label use unverified. Neither operation starts another turn, releases exclusion
or implies that tools stopped. No fallback to task input, cancel or a fresh turn.
Qualify Codex first and Claude Code for interrupt only where proved.

Use spare slots only. Count six steps for V-08s. V-18t (24), V-20s (30)
and V-36s (6) bring the first slice to **66 steps** [estimate] (item 669).
Build controller and worker against one fixture. V-36i and V-34i follow as inputs
permit, bringing the total to **84**. Keep all six outside the switch. V-36w's
ordinary writes ship independently. Never show a control before the installed
operation, authorized route and worker support exist.

**Dispatch and usage** [default] (items 578, 587, 595 and 623). V-35g pairs
the worker's and verifier's observations separately by approved Agent ID and
revision, model, client version, invocation, attempt, window and reset. A closing sample
must follow its dispatch in harness order. Record gaps and preserve known margins.
Use the newest reading per window by sequence and reset epoch, never arrival time.
Hold on unknown order or conflicting scope. Keep a crossing in the login's durable
ledger for its current epoch until a later reset. If a denial cannot be written,
keep it in memory and block starts until the write succeeds. Ask, dispatch,
recovery and the adapter apply one decision function to the ledger, current
role profile and levers. Recompute stale permissions and name the deciding
live window and rule. Settle held waiters through V-18w alone.

Crossings are monotone. Merge barriers by lattice join so no order of
merges can lose or weaken a recorded crossing. S2 is struck. An unknown
epoch holds until a known reset is observed (D-43, item 747) [reading].

Compare the pure decision to an independent model over at least 10,000 generated
sequences per run in memory. Vary same and unknown epochs, multiple windows,
margins, missing resets, reordering, failed writes, restarts, profile changes
and crossings. Keep a few integration histories on both stores.

**Root app** (items 516, 517, 542 and 544). Aim for CLI parity. Use each piece
against a local controller on the Mac as soon as its admission permits, then daily.
Patch bugs as found. Take the next free slot when each predecessor is built, with
no stage gates. Target root reads 12-20 to 12-21, ordinary writes 12-22 to 12-23
and approvals near the switch once V-18p is ready [estimate]. Follow can land
independently. The CLI remains the control.

Open on Dashboard. Count **Waiting on you**, **Running**, **Failed**, **Needs
checking** and **Ended** within visible coverage. Show partial results as such.
Keep one ID per pending action wherever shown. Navigate to Fleets (Agents),
Pools (Resources), Conduits, Machines and Interfaces. Open Records from results,
inspectors or Metrics. Fleet, Agent and Records detail preserves the reader's
place. Selecting a decision leads to native review when available.

**App allowances** [estimate]. PC/Mac steps include reads, fixes and gate.
V-36r, V-36w, V-36f and V-36a take 108 together. Through V-36q allow 85 for the
reader alone or 158 for all eight cuts. With both parity cuts the ten total
**91 + 130 = 221** (188 base, 29 feature steps and four in reserve). These
figures overlap. Count one qualification. After the scratch join replace the
provisional 22-step base for V-36r with its measured cost and add 199 for
the ten-cut total. Add 12 only if layouts need rebuilding. Reprice a changed
candidate. Count steering separately. Reprice the settings refinements and
additions at dispatch (item 676).

#### Second-client admission

**Root admission.** A client admitted under root can confirm anything root can
("when a client is attached to root it should be able to confirm anything root could",
owner, 2026-12-16). [CLT-013](spec/promises/clients.yaml) covers the invitation.
The [client API](spec/interface/client-api.yaml) still describes separate admission
and enrollment operations. V-18a aligns them for root (item 490). The invitation alone
enrolls nothing. [PRP-006](spec/promises/proposals.yaml) covers a new Interface, so
V-18p's invitation for V-18w-w's dispatch client cannot serve the app.

V-08n specifies root's signed issuance and one private handoff to the intended
installed app. It defines the requester, issuer, grant, confirmation and tool,
binds a single-use invitation to the installation, purpose, existing Interface ID
and expiry, and covers comparison, loss, safe replacement and refusal of reuse.
V-18a implements the contract in the controller. V-18b adds the CLI command.
Prove that route end to end on scratch before live app admission. A seeded
fixture, recovery, another founding client or a borrowed identity cannot clear
the hold. Independent Rust, UI and synthetic work can proceed.
Only app use depends on this proof. V-29 can proceed without it.

1. The CLI remains the sole founding client. Once issuance is supported, the owner
   signs the invitation request through the existing root CLI and privately hands
   the invitation to the installed app outside the page. V-36r pins the controller.
   Using V-18e with V-18a, redeem at `/client/join` for this installation,
   `enroll-client`, root's ID and `device-p256`. Check the reserved client ID,
   nonce and expiry. Only then
   create the app's own non-exportable, program-bound request key through V-18k
   in V-18e. Return its `enroll-v1` proof in the second exchange for a pending
   reference ([CLT-010](spec/promises/interfaces.yaml)).
2. The owner privately compares the pending join and fingerprint or match code.
   With V-18b B1's signed `call` from the existing root CLI, the owner separately
   signs `admit-client.v1` on root's management grant. V-18a binds the compared
   key, kind, name, Interface and reserved ID ([CLT-001](spec/promises/clients.yaml)).
   That admission also enrolls the client's hardware-held confirmer key. Check the
   receipt against the reservation.
   A failed comparison or expired join requires a fresh invitation. Every client
   carries its Interface's full authority even with a read-only UI.
3. For signed decisions Rust re-reads the action by ID and shows the controller's
   complete prompt. The page never supplies an act's terms (D-46, D-74).
   Only V-18k through V-18e with V-18sc's independently rebuilt and pinned
   `signer-mac` 0.2.0 may sign natively. Keep request keys separate from confirmers.

### After the switch, inside v0

Start no new audit order before 12-31, even if the switch is early. V-18r, V-18r-l
and V-43 all wait for V-29 and 12-31 (item 501, owner, 2026-12-16). Until then only
four defaults apply to existing orders. V-18w-w derives the wake key from the causing
invocation, V-18a and V-18f document DL8 retention, V-18f exposes `sequence` if possible
and the owner keeps V-29's export and digest off the Mac [default].

**Fleet role sets** (items 676 and 677, owner, 2026-12-17). V-30f ships two
sets differing only in the reviewer. In “cross-vendor review” (the default)
Codex builds and Claude Code reviews. In “same-vendor review” Codex does both.
Show each set's origin and each role's Agent, model, effort, revision and
Machine. Never upgrade models automatically. Selecting a set grants and
starts nothing. Choose the handler's model at dispatch [default] (item 691).

**Before the Move** (item 697). V-14t states the shared transport rules once.
After V-30 build V-14t and V-22s, then V-41 and V-42. The owner kept both
defaults (item 702, owner, 2026-12-17).

- A running server Resource may hold or reopen its declared database connection
  between invocations under its own lease-scoped grant. Limit PROTO-015 and
  the IFC-021 clarification to that transport exception (D-25).
- After the Move keep PostgreSQL and Temporal together initially on the
  admitted Mac Docker guest, subject to Network's remote-role and availability
  proofs. Controller export leaves Docker volumes in place (D-35).

| ID | What it does | Builder | Size | Depends on | State |
| --- | --- | --- | --- | --- | --- |
| V-39 | The cases still owed for behavior already built (the register's rows that name it), and the promise text trim; split by promise family after the switch ("Add V-39 now", owner, 2026-12-13). Cover ordinary repeats of finished and still-running calls under OPS-012 and OPS-024 for V-18w (item 597). Own REV-007 alongside REV-012 and REV-014. Prove exact application and storage of submitted values with V-35g's `set-guard.v1` first (items 649 and 683). | Codex | about 16 to 30 order-days in all, split [estimate] | V-29 | not started; brief ready (item 492) |
| V-30 | `tracker` and `linear` reset; the first order through the dogfood, which ends phase 0 | Codex | M | V-29 | not started; brief ready (item 491) |
| V-02c | One rename for the sign-in, model-account, sign-out, guard, setup and retire callbacks (item 179, owner, 2026-12-13). Give the implementation protocol and client API distinct ID prefixes. Keep Interface as the family name (item 231, owner, 2026-12-14). Run V-02's rename program with a reviewed map over prose, keys and contracts such as `sign-in-callback.v1`, with a dry run, rebuilt archives, parity and inverse checks. The program also rewrites V-02b's files | Codex | L to XL (about 2.5, item 245) [estimate] | V-29 ("V-02b at switch, V-02c after V-29", owner, 2026-12-16). Through the dogfood right after V-30 [default] | not started |
| V-30f | Build Fleet lifecycle, delegated rights and signed roles, including narrowing and compromise. Apply V-15's FLEET-016 rewrite. Ship both role sets above and enforce the dispatch and review rules. Each Hook has one checked declaration, its own Conduit, a fire count and a deadline. Record its cause and budget. Project questions block only dependent work or record a strikable default. Bind grouped answers and resume within budget (items 173, 174, 177, 179, 231, 239, 240, 260, 267, 533, 538, 677 and 691) | Codex | XL (32 steps, 24 portable and 8 Mac, including two for role sets) [estimate] | V-08f, V-29. Use V-35g and the shared decisions above. Coordinate bounds with V-35 and V-35s | brief adopted (items 691 and 735) |
| V-08g | Spec, the client contract for outside clients (item 310). Give `record.v1` data members to the facts REC-002, CNF-017 and PRP-009 require, starting from the members V-18a and V-18p add, and keep grant provenance out of records (ACC-044, PRP-007). Coordinate local Conduit names with V-37a's grant picker (ACC-033, IFC-064, OPS-036). Even without `management`, authenticated `POST /client/routes` lists only the caller's own open routes by stable identity, with no target selector [default]. Add a typed export query with time bounds, resume and REC-006 gap markers, and publish the feed, task and problem encodings that V-18a, V-18e and V-18f document as defaults. Add a recomputable term set or a per-Type read check only if V-36 proves one necessary | Codex | M to L (18 steps) [estimate] | V-29, V-18a, V-18p, V-18f. Before V-18d, V-36, and the general route discovery and time-bounded Records that V-36r defers | brief adopted (item 705) |
| V-18r | Records integrity. Make record rows write-once, with a Merkle log, signed checkpoints and the Mac client cosigning each checkpoint. For unattended cosigning [default], give the admitted root client a separately pinned, revocable witness key that can sign only checkpoints. It cannot authenticate, approve or purge. While the Mac sleeps, queue signed heads durably and block purge of later history until verification. Add `conduit records verify` and `conduit records follow`. Keep records until root purges. Allow erasure only through a time covered by a verified off-Pi archive. For excluded evidence [default], keep protected bytes out of exports and cover them with a verified, encrypted store copy off the Pi. Block purge of a range until every selected item is covered. Make `purge.v1` an erasing commit that also clears the contents of answered or expired pending actions, their evidence and retained outputs. Keep IDs, state and hashes. After the Move the Mac's root client pulls new records whenever awake and verifies every pull, in addition to the daily store copy (items 226, 493 and 501, owner, 2026-12-16) | Codex | M to L (1 to 1.5) [estimate] | V-29, V-18f, V-08g. From 12-31, before Move | brief adopted (item 705) |
| V-18r-l | Set the record level for Agent communication per Fleet. Keep metadata by default, optionally adding inputs or both inputs and outputs. Always filter secrets under REC-008 (item 501, owner, 2026-12-16). The Fleet level can only narrow Type retention [default]. CTR-004 and REC-002 each require both a permitting level and the Type's affirmative flag. | Codex [default] | S (0.5) [estimate] | V-29, V-18f. From 12-31, independently alongside V-18r. Move need not wait for this order | brief adopted (items 705 and 711) |
| V-43 | An alerting package evaluates the existing `when:` and `rate:` expressions over the record feed. The app notifies (item 501, owner, 2026-12-16). Apply V-31b's ceiling semantics to `rate:` so it caps notices without triggering them or debiting a grant, Hook budget or quota [default]. | Codex [default] | M (1) [estimate] | V-29, V-18f, V-31b. From 12-31. Coordinate notifications with V-36b | brief adopted (item 705) |
| V-14c | A Machine as a Conduit consumer. Check eligible endpoints and combined names, publish only to eligible Instances and record the supplying grant and sender. Prove CON-027, CON-035, OBJ-013 and the multi-sender part of ACC-038 (item 216, owner, 2026-12-14) | Codex | M (about 1) [estimate] | V-29, V-14l, V-14m | not started; brief ready (item 492) |
| V-14t | Spec and build the fifth protocol, `tls`. The enforcer opens mutual TLS to a declared Resource port with a per-Conduit certificate from Conduit's CA. Record the connection and cut it on close or lapse. Cover the machine role, proxy and client route (item 500, owner, 2026-12-16) | Codex [default] | XL (2.5) [estimate] | V-30, V-23, V-14l. Network extends it across Machines | brief adopted (items 697 and 735) |
| V-22s | Run server Resources on the Docker provider for V-41 and V-42 [default] | Codex [default] | M (1) [estimate] | V-30, V-22. Parallel with V-14t | brief adopted (items 697 and 735) |
| V-16t-p | Complete hardware-confirmed `purge.v1` for one retired Resource by ID and revision. Have the provider erase at most once per invocation. Keep a tombstone and record (owner, 2026-12-16). | Codex | XL (2.5) [estimate] | V-16t, V-18a, V-18a-r. Before V-41 | merged (#761) |
| V-41 | The PostgreSQL package. Run `postgres.v1` as a Resource with its own volume. Use PostgreSQL `cert` authentication over V-14t's Conduit, with no stored password. Only signed purge erases the data (items 490, 499 and 500, owner, 2026-12-16) | Codex [default] | L (1.5) [estimate] | V-30, V-14t, V-22s, V-16t. Before Move | brief adopted (items 697 and 735) |
| V-42 | The Temporal package. Run `temporal-server.v1` as a Resource backed by V-41 over `tls`. Set up the schema and namespace. Check per-Conduit client certificates against Conduit's CA, with no stored passwords. The coordinator uses the Temporal CLI through root's Conduit and the owner uses records and the app. No Temporal Web UI (items 499 and 500, owner, 2026-12-16) | Codex [default] | L (1.5) [estimate] | V-30, V-14t, V-41. Before Move | brief adopted (items 697 and 735) |
| V-18w-t | The Temporal worker wraps V-18w-w's Activities as the admitted dispatch client. Keep Conduit's records authoritative and use the feed for wakes (item 499) [default] | Codex [default] | L (1.5) [estimate] | V-18w-w, V-18f, V-42. Before Move | brief adopted (item 734) |
| P-GW | The gateway probe: the loopback half on the agreed terms; the client half in containers | coordinator | S | — | not started |
| V-31a | Pin agentgateway, one per Instance, with its `ExtMcp` hook aimed at the shared server gate. Hide unlisted tools and refuse calls to them by name. Fix `reject_diagnostics` in the controller's `requests.rs`. Choose the error envelope by whether the tool is presented. The current code uses the rule ID (item 268 [default]). Build routes separately from enabling them. Give the chooser a candidate when the supplier is absent. During prompts keep ACC-064 ahead of OPS-023's unavailable tier (item 724). | Codex | M | V-30, P-GW | brief adopted (item 724) |
| V-31g | **The server gate fixed**. Keep one session per server Instance and pass MCP 2026-07-28. One crate and suite cover the library and program. The gateway package ships the program for any Machine provider to run beside the server Instance by default (owner, 2026-12-12). In the controller's `requests.rs`, restore the missing IFC-010 diagnostic for plain reads where `complete_call` sets `rule = None`. In `dispatch_intent`, send IFC-007's `invocation` and `caller` in `_meta` for plain `attributed` operations (DEC-067, item 268 [default]). Classify unsolicited login before ordinary read errors (IFC-016 and IFC-010). Preserve a recorded result on downstream loss (item 724). | Codex | M, may run L | V-30, P-GW | brief adopted (item 724) |
| V-31h | The gateway's guard, where the server gate meets the server: sampling and roots refused, older sessions' elicitations declined, each explicit and recorded | Codex | S | V-31g | brief adopted (item 724) |
| V-31b | Limits. Evaluate live `when:` conditions and `rate:` windows. The controller allocates quota slices across Machines, with Hook budgets and the usage guard joining at V-35 and V-35s (item 216, owner, 2026-12-14). Hold elicitations for the owner's app and return its answers (`input_required` on 2026-07-28 sessions), enforce `elicitation: agent`'s safety rule and record before passing. For CEL use a defaulted argument map, strings for the operation and consumer ID, UTC timestamps, strings for the Git repository and operation, and ordered push-ref maps. Align half-open UTC rate windows to the Unix epoch. Keep a durable high-water mark so clock rollback never refills a window (item 713) [default]. | Codex | L, may run XL | V-31a, V-14l | brief adopted (item 724) |
| V-31s | A stdio bridge for Codex workers; `MCP_PROTOCOL_NEGOTIATION=auto` for Claude Code Agents [default] | Codex | S | V-31g; the clients' container runs | brief adopted (item 724) |
| V-33m | `secrets-github-app` cut 1. Adopt GitHub Apps for all repository access. The store signs a JWT and mints a one-hour installation token for one repository and one permission (item 493). Keep the private key only in the store, with no recovery copy. Replace a lost key through App settings. Renew the token for V-17e before expiry through recorded, enforcer-only reads on one uninterrupted binding (items 714 and 722) [default]. One App per authority level, read-only first and a separate write App when V-23b or V-33 needs it (D-54, D-55, items 499 and 500, owner, 2026-12-16). Section 6 sets the cutover | Codex [default] | M to L (1 to 1.5) [estimate] | V-29, V-26s, V-17a, V-17e, V-18b-c. Use a spare slot after the switch, otherwise right after V-30 | brief adopted (item 730). The owner sets up the App (section 6) |
| V-23b | After the fetch-only trial, enforce the one-branch limit before any worker push (item 264, owner, 2026-12-14). Have the git gateway read every ref update, refuse unreadable pushes, refs outside `refs/heads/` and updates failing `push`'s `when:`. Record each update with its Instance (PROTO-013). Workers push to the main repository. Before forwarding each push, quarantine its pack and check commit identity, private values and gitleaks. Refuse a failed scan. Use the write App (items 493 and 500, owner, 2026-12-16) | Codex | XL (2 to 2.5 including L for the scan) [estimate] | V-23g, V-23, V-29, V-33m and the write App. Before a second team | not started |
| V-32 | Run the merge gate as a Resource on `mac-docker`. For the Darwin gate use a disposable macOS VM on the existing Mac only if licensing and capacity allow. Reassess Mac capacity with the AWS build box (item 714) [default]. | Codex | M | V-29 | brief adopted (item 730) |
| V-33 | `github`'s server Type. Merge through root's Conduit with a one-hour token from the separate write App (D-55, item 500, owner, 2026-12-16) | Codex | M | V-25, V-30, V-17c, V-33m and the write App | not started; brief ready (item 492) |
| V-34b | The Claude Code reader as a container Agent under the controller | Codex | M [estimate] | V-29, V-34a | not started; brief ready (item 492) |
| V-35 | The full usage guard reset after V-35g's Codex minimum. Rebuild the fixtures. Apply section 1's separate holds for ordinary turns and Hooks (item 265, owner, 2026-12-14). Allow only one live Instance per writable Claude login volume. Resolve cached permission after a warning (item 722). | Codex | M | V-29, V-35g, V-34a, V-18b-b, V-18b-c | brief adopted (item 730) |
| V-35s | Spec, beside V-35. Amend D-42, D-43, LGN-006, LGN-010 and PND-002 together. Apply the D-66 exception for Hook firings and assignment turns (CON-038 to CON-041, items 174 and 181 to 186). Cover checks per model account, suspension of new Hook starts, token reporting and item 265's signed spending approval (owner, 2026-12-14). Reuse V-35g's role-margin contract and case (item 578). Root signs spending approvals through an admitted client with an enrolled key (item 714) [default]. Keep requester and signer separate under CNF-015 (item 722). | Codex | M [estimate] | V-29, V-35g | brief adopted (item 730) |
| V-18c | Ship the `conduit-cli` crate and the remaining commands. The seed exposes `tools`, `value list` and `value unset` through `call` (item 267) [default]. Give them dedicated commands here. `conduit tools` is the D-44 exception (item 715) [default]. The owner decides new CLI nouns (item 720). | Codex | M | V-29, V-18b-b, V-18b-c | brief adopted (item 734) |
| V-18h | Confirmers, the rest of v0: security keys over CTAP2; later devices approved from an enrolled one; cross-device approval with the controller's text and a number match. Build and test against a software CTAP2 authenticator (B9). Keep real-key evidence pending without buying a key (item 515, owner, 2026-12-16). Trust test attestation roots only until production review (item 715) [default]. | Codex | L [estimate] | V-18a, V-29 | brief adopted (item 734) |
| V-18d | Give a contributor a read-only Interface for status, records and pending actions after mutual TLS for remote clients. Never grant root. Limit the trial to one demonstration Fleet with expiring read grants (item 715) [default]. | Codex | M | V-18a, V-08g, Network | brief adopted (item 734) |
| V-36m | Measure the same native review scenario in Tauri 2 and GPUI before choosing the full app's shell [default] | Codex | S | V-29. Schedule after V-30 | brief adopted (item 728) |
| V-36 | **Full app integration**. Finish CLI coverage, Metrics tabs for subscription usage windows, Environment, tray and Mac development bundle (D-74). Keep Rust, per-window permissions and native review. Show settings sources and named Fleet role sets. Add the Hook page and authorized standing work controls with Hooks and Temporal. Disable Submit until the allowance sets both fires and a deadline (HOOK-002 and HOOK-003). An incomplete draft may stay local and sends nothing (items 676 and 677, owner, 2026-12-17). Nothing standing is approved by default. Link out for code review in v0. Coordinate ask grants with V-37a and editing with V-37b (items 515, 542 and 544). Test reach and Close, limit disclosure before admission and separate direct grants from escalated asks (ACC-058). Never call the signer for clipped or stale terms. Offer steering controls per supported capability (items 720 and 728). | Codex | Remaining base excluding V-36b, plus 10 steps [estimate] | V-08g, V-18c, V-18f, V-36m. Integrate delivered cuts before Linear. V-30f for role sets and Hooks, V-18w-t for standing work | brief adopted (item 728) |
| V-36b | Native notifications split from V-36. Off, Important only or All supported. Important covers authorized replies, eligible questions, decisions and limit or budget holds. Suppress routine completions. Deduplicate across Fleets, show generic notices and recheck actor and destination on activation. No inline action. Use fixed record kinds until V-43 supplies rules (items 501 and 544) | Codex | 6 steps · 2/4 [estimate] | V-29, V-36r, V-18f. Refresh for items outside Fleets. Use authorized guard and Hook records as available | not started |
| V-36t | Show unfinished turn text only for the matching live attempt. Before each release recheck that the client is active on the initiating Interface and has current IFC-016 `get` rights on the original dispatch grant (item 713) [default]. A pending HTTP 202 supplies only `taskId`. Verify the live invocation and attempt separately (item 720). Mark interruptions. Replace provisional text with a separately authorized result or a gap. Drop it on access loss. Keep it out of Records, notifications and the committed stream (items 266 and 544). | Codex | 14 steps [estimate] | V-29, V-18f. Separate from V-36f's Fleet follow | brief adopted (item 728) |
| V-13c | Machines III covers discoveries, retirement and `machine lost`. Require explicit management grants for ordinary Machine retirement. Only root may declare loss (item 720) [default]. | Codex | M | V-29 | brief adopted (item 735) |
| V-16n | Native objects declared: `unsupervised: true` in an Agent's or Resource's document, a person-only act confirmed by a confirmer key per object, confirmed again when its access grows; `isolation: none` only on computer Machines. Require native-object signatures alongside atomic bundle approval. Mark existing objects through a signed, revision-checked operation (item 715) [default]. | Codex | M | V-13, V-16a and V-30 (item 776) | brief adopted (item 734) |
| V-17c | Own-secret delivery by launch message onto tmpfs into a Resource's own Instance (SEC-025 and SEC-010's own-launch clause). It ends V-16a A's SEC-025 refusal, which `github` and `linear` meet (item 326) | Codex | M | V-29 | not started; brief ready (item 492) |
| V-09 | The core package's index, README and examples | Codex | S | V-29 | brief adopted (item 728) |
| V-10 | The cloud's language (`cloud`, `quota`, `vm` guests); devices, cordon and drain, in words. Use `guests`, `vcpus`, `lifetime`, `hoursPerMonth` and `unavailable` (item 720) [default]. | Codex | M | V-29 | brief adopted (item 735) |
| V-26b | `secrets-1password`: Rust running `op` with a cleared environment; one `op://` reference. Use the owner's existing 1Password subscription (B7), one dedicated Conduit vault and one service account (item 515, owner, 2026-12-16) | Codex | M | V-26s, V-29 | brief adopted (item 730) |
| V-37a | Asks and expiry. Label a grant that asks on every use “Ask each time” (item 676). Give incompatible ask contracts a new major version (item 714) [default]. Distinguish a fresh ask from a transport repeat. Check intervention eligibility before offering or opening an ask (item 722). | Codex | L | V-29 | brief adopted (item 730) |
| V-37b | Restore plan and apply as an Interface package. Assign fresh lifecycle IDs and publish a crosswalk for the restored rules (item 714) [default]. Check for a stale plan atomically with each effect. Cover starts caused by retirement, Fleet cleanup and authority, and cleanup of one-use routes (item 722). | Codex | XL | V-18c | brief adopted (item 730) |
| V-37c | Conformance's provider tier with real Docker, opt-in | Codex | M | V-22 | brief adopted (item 730) |
| V-37d | Adapt `model-check`. Credit the three bounded properties and schedule the remaining safety checks for completion before V-38 (item 714) [default]. | Codex | M | V-15 | brief adopted (item 730) |
| V-37e | The retired-words sweep | Codex | S | V-30 | brief adopted (item 730) |
| V-37f | Finish optimizing the merge gate. Keep advisory Linux Arm work and shard-cache work separate from gate optimization (item 714) [default]. **May slip** | Codex | M | V-30 | brief adopted (item 730) |
| V-40 | Versioning from v0's release. Ship a compatibility record and checker with each release. `conduit upgrade check` shows what an update leaves behind. Check package host ranges, contract and interface revisions, store and role state markers and `role-wire/N` generations. Update the controller first and serve the current and previous generations (item 244, owner, 2026-12-14) | Codex | M | V-29 | brief adopted (item 728) |
| V-02n | The durable namespace. Apply the owner's registered domain with `tools/set_names.py`. Derive the document version, core address and metadata prefix in `spec/names.yaml` from that domain independently of hosting. Preview first, check fixtures, rebuild pinned archives and exercise old inputs (items 313 and 492). Fold it into V-02c's run if registered by dispatch [default]. Use the owner's registered Conduit domain itself in lowercase, with no scheme, path or hosting subdomain (item 713) [default]. | Codex | M (about 1) [estimate] | The registered domain (section 6) and V-02c or its joint run. Before V-38 and v0's first tag | brief adopted (item 730). Held until the owner supplies the domain (items 515 and 713) |
| V-19p | Relocatable installation and D-54's replaceable gateway, egress and docker bundle, with `secrets-file` beside `conduitd` on Unix. Build once per platform with provenance, check the pinned digest on each Machine and test on a clean Machine (item 219, owner, 2026-12-14). Keep in-toto provenance private, signed by the platform and verifiable offline (item 720) [default]. | Codex | M allowance [default], pending a packaging estimate | V-29, V-26, V-26s, V-22, V-23, V-31a, V-31g | brief adopted (item 735) |
| Linear | Linear in use through Conduit | Codex | M | V-30, V-31a, V-17c, V-36 | not started |
| Network | **The network stage**, about 12 orders. First join and admit the PC (item 515, owner, 2026-12-16). On reconnect refuse stale epochs and changed runtime identities before placement (item 528). Controller TLS and CA. Remote clients pin the controller and prove possession of a device-bound credential with mutual TLS or a proof-of-possession token (item 245, owner, 2026-12-14). Network must provide mutual TLS for V-18d's read-only contributor trial (D-45, item 77, owner, 2026-12-12). Standalone machine role (`role: machine`), records kept while disconnected [default] and partition simulation covering close, lapse and renewal (MCH-031 to MCH-035, item 216). Join and admit (`conduit machine token`, `conduitd machine join`, `conduit machine admit`) with an SSH install route, `secrets-keychain` on macOS, trust-domain checks and export and import with a cross-store move test. Cross-Machine typed-code entry, for a code typed on one Machine for a CLI waiting on another (item 485). Until Network proves private delivery, typed codes travel only from the Mac client to `mac-docker` (owner, 2026-12-16). Extend V-14t's `tls` to declared Resource ports on other Machines (item 500, owner, 2026-12-16) | Codex | about 15 order-days with the move [estimate] | V-29, V-14l, V-14t for cross-Machine `tls` | not started |
| Move | **The move to the Pi**: `conduitd export` on the Mac, `conduitd import` on the Pi; the epoch raised at the Pi's first start. Start the verified Mac pulls alongside the daily store copy (item 501) | owner, coordinator | inside the network stage's estimate | Network, V-18r, V-41, V-42, V-18w-t and V-34b, since only the coordinator may stay uncontained ("Count it as a worker", owner, 2026-12-13) | not started |
| V-38a | v0's gate, items 1 and 3: the scenario texts rewritten for Machines and Instances and run end to end, the first two with real Claude Code and Codex Agents [default] | coordinator, Codex | L [estimate] | V-31b, V-37a, V-37b, the network stage | brief adopted (item 735) |
| V-38b | For item 2 of v0's gate, build a second implementation on a different existing tool for each provider contract with only one. Use Podman, Git, 1Password and DNS (item 720) [default]. | Codex | about 3 order-days [estimate] | V-29 | brief adopted (item 735) |
| V-38c | For item 5 of v0's gate, compare authoring measurements with their baseline. Report completion and scoring separately. If a threshold is missed, hold acceptance for the owner's review (item 720) [default]. | coordinator | S | V-37b | brief adopted (item 735) |
| V-38 | **v0's gate**: the seven items run, and their records kept [default]; the register of promises with no case empty ("Owed by later orders only", owner, 2026-12-13) | coordinator | S | all above | brief adopted (item 735) |

Every order marked **may slip** in the first table finishes before V-38.

## 3. The critical path

**V-22 → V-23 (P) → V-17e → V-24** sets the pace after K. Two other
paths join it. **V-14l → V-23L** supplies P's live grants. **V-16a A** feeds
both P and **V-17a A → V-17e**. Builds overlap but land in dependency order.
V-26 cut K merged on 12-16 at 15:14 PST (#724), ahead of its 12-20 noon
checkpoint. V-16a A's #730 rebase preserves K, L and #728. The sleeper's
output is isolated and reaping verified. Stress passed 10,600 executions
without leaks, failures or timeouts. The earlier Mac leak remains unexplained.
The combined re-check covers fixes 1b and 1c, debt on exit, durable restart,
K's independent model, L and all eight resolutions. Account for the three
earlier SQLite dispatch failures, interrupted file run and stale-refresh
failure on both stores. Show that fixes preserved test strength (items 754
and 770). Keep the 12-22 20:00 checkpoint (step 98). Rebase V-16t, V-16v
and V-17a once each on A's final head. Land them after A. If A runs past
12-19 evening, review whether V-17a can land on a narrower cut (item 707).

**12-20 booking review, open.** Use the noon PST checkpoint (step 70) to review
actual landings, Docker proofs, guard and login readiness, gate waits and capacity.
Include V-26kt's cost and check measured gains against section 1's revised deficit.
Keep the section 1 dates pending that review. With enough parallel capacity the
forecast below leaves 7 to 19 steps before the latest start for 12-31. Without
the AWS box the margin is about zero (item 535). Count no unproved capacity.

| Line [estimate] | V-24 starts | V-24 lands | Earliest register clearance | Sitting |
| --- | --- | --- | --- | --- |
| With extra capacity | 145 to 157 | 175 to 187 | 177 to 189 | 12-31 booked |
| Latest for booking | 164 (12-28 08:00) | 194 | 196 | 12-31 |
| Latest for fallback | 188 (12-30 08:00) | 218 | 220 | 01-02 |

Section 1's clock includes 12-24 and 12-25. V-24 takes 30 steps. Allow two register
checks after the last switch input. Allow one landing per step. No app,
steering or diagnostics order sets the date.

- **Containers.** Docker windows are blocked. Sandboxed Codex cannot access
  Docker and only the clerk runs unsandboxed. A sandbox denial cannot start
  item 738's Claude window agents under item 766's content-filter rule.
  After the AWS bake-off, assess whether the box can host Linux windows.
  Once unblocked, run one Mac Docker window at a time in gate gaps. After
  V-23L's re-check prove UDP from proxy to machine role. Then run V-21b's
  Arm builds, Docker execution and release digest, followed by V-22 windows
  W1 to W5 with V-21's images and V-21b's evidence. Last, reseal and run
  V-20b's S8 after its V-17b rebase and review. Independently verify
  restoration after each window. Require proof before each gate (items 513,
  539, 612 and 738).
- **Placement and egress.** V-26p lands before V-14l migrates it to B‴.
  Re-check V-14l fix 6 and rebase V-23L, then P. Check both changes and
  reseal P in a Docker window. Prove both routes and live and waiting grants
  there. Merge P after V-14l, V-23L, V-22, V-16a A and the repository
  checkpoint. V-14v is gate-ready off this chain (items 753, 757 and 782).
- **Secrets.** V-26 cut K, V-26s and the certificate check have landed. Allow
  24 steps for V-17a A and 18 for V-17e. V-17a's fix 1 is complete on
  V-16a A's 1b. Rebase onto A's final head for a short Codex re-check and
  land after A (items 708 and 710). V-17e builds against the gateway contract
  and merges after P. Prove production integration of P, V-22, V-14l, V-16a A
  and V-17e together in V-24 (item 639).
- **Login and inventory.** V-17b is ready for its clerk (item 712). After
  it lands rebase V-20b and check it against #730. S8 needs the V-21 export
  and V-21b release. V-17k follows V-20b. Allow 30 steps for V-17d after
  those inputs, V-16a A and the signed client route. Allow 18 each for
  V-16v and V-16t. V-16v's fix 1 is complete. Codex re-checks after the
  rebase (item 721). Prove V-35g's fix 4 with the login chain before
  rehearsing both roles in V-24.
- **Test timeouts.** V-26kt leads the queue after the fixture fix (item 752).
  Rebase V-07b on it and re-gate #731. Rebase V-15 after V-07b. Bring V-16t
  up to V-15 and drop its duplicate records purge refusal before it lands
  (items 696 and 736).
- **Clients.** V-18a cleared re-check 3. Require the joint scratch proof
  with V-18e. Its landing releases the four rebases in section 2, V-18t
  and V-16t's signed purge. Land V-18a-r's restored `assignments-dispatch`
  before V-29. V-18a feeds V-13d and, with V-08p, V-13s and V-14m, V-18p.
  Proposals feed V-18i and CLI B1. Keep the attended signer check after
  V-18sc and before B1 (items 762, 769 and 775). Check V-13d and
  V-16v before B1 merges. B2 needs B1 and the Machine, Instance and sign-in
  operations. B3 can build in parallel with B2.
  V-18w-w joins cut T to the client and proposal work.
  V-02b, V-26p, V-18f, V-18w-w and all three CLI cuts must land before the register
  checks even with no app.
- **What moves the date.** The sitting waits for the last input. A delayed owner check,
  PC pause, shared usage hold, a longer Docker window, a late token, more gate waits or
  a late audit can consume the margin. Tell the owner when the last input lands (item 101).
- **After the switch**, Network leads to the move and v0's gate. P-GW → V-31a → V-31b
  and V-31g → V-31h build the gateway. V-30 goes first through Conduit, then V-02c's
  rename (item 489). After V-30, V-14t and V-22s release V-41 → V-42 → V-18w-t.
  That chain and V-18r must finish before Move. V-18r-l runs independently.
  V-08g, V-18c, V-18f and V-36m precede full app integration (V-36), which Linear needs.
  Its standing work controls also need V-30f and V-18w-t.

## 4. The hand-step ledger

Each step is done by hand until the order named retires it.

| Hand step | Who | Retired by |
| --- | --- | --- |
| Starting each order in a fresh clone | coordinator | V-29 and V-30 for the Mac dogfood. Network's first admission ends recorded direct PC exceptions |
| Measuring scratch trial merges alongside the one deciding gate | clerk | After ten orders, report results (item 538) |
| Committing each order since Codex's sandbox keeps git read-only | coordinator | V-30 (the worker commits) |
| Pushing branches to the main repository after gitleaks | clerk | V-23b with V-33m and the write App |
| Rotating the read-only repository token through `conduit secret set` around 01-04 (section 6) | owner | V-33m's first live cutover |
| Keeping the trial's JSON Lines export and SHA-256 off the Mac [default] | owner | Once at V-29. V-18r supplies verified pulls after Move |
| The blind code read, preferably on another Machine, with exceptions recorded (item 538) | coordinator | V-30 (the verifier Instance) |
| The blind text read, Codex first (item 710) | coordinator | V-34b (the Claude Code reader) |
| Running the merge gate in its fixed clone; the merge gate's cache job: not kept (V-28 builds incrementally; sccache stays out of the gate) | coordinator | V-32 |
| Work built under any added login: a text read of its build scripts, proc macros, tests and Cargo changes, then its first build in a throwaway container with no network and no login, before anything of it runs natively [default] | coordinator | V-32 |
| Merging after the merge gate: squash, pull request, the check that `main` is the gated base plus the squash | coordinator | V-33 |
| Measuring the Mac alone for one day and reporting builds, merges and gate readings (item 63, section 2) | coordinator | Once after V-28, on delivery of the report |
| Measuring build computers, checkpointing before pauses, checking connectivity on resume and re-estimating daily (items 275, 582 and 591) | coordinator | V-29 |
| Checking the shared sandbox (item 706). The owner answers yes or no for steps 1 to 3, then the coordinator follows the private checklist | owner, then coordinator | Once the checks pass or a prerequisite fails |
| Launching if eligible, signing in by device code with the isolated seat, tracking cost and usage, signing out and revoking (section 2) | owner | At release or a failed prerequisite |
| Probing UDP from the proxy to a machine role port in the next Mac Docker Desktop window | coordinator | V-23L, before landing |
| Order state kept by hand in this file | coordinator | Linear in use through Conduit after full V-36 |
| Rootless Docker setup on the PC (items 281 and 282) | owner, coordinator | Once after the test and its record |
| Mac Docker windows. Start and quit Docker Desktop around image builds and real-Docker tests. Allow at most two Cargo sessions, holding a third at its next Cargo call [default]. Keep the merge gate outside the window | coordinator | V-29 (`mac-docker` stays up after real admission) |
| The walking skeleton's real-Docker test, run in a window | coordinator | V-24 |
| Attended Mac signer check on a disposable installation (item 266) | owner | After V-18sc, before V-18b B1. Independent of the app |
| Check the selected installed app separately and record its eligible actions privately | owner, coordinator | V-36q for that candidate only. Omit for a CLI-only sitting |
| Starting `conduitd` | coordinator | V-19 once installed and observed at login, at or after V-29 with V-16a's start evidence (item 219) |
| Keeping the Mac awake with `caffeinate` while work runs, stopped when the work stops ("Yes, while work runs", owner, 2026-12-13) | coordinator | V-19 once the coordinator's work runs as Agent turns through V-29 and V-30 (item 192) [default] |
| Phase 0's hand steps run by the coordinator's own scripts, outside the repository | coordinator | allowed until the switch (owner, 2026-12-11); after it typed by hand [default], each until its order here |
| Person-only acts in tests, under the owner's narrowed testing exception ("Narrow it", owner, 2026-12-13): before the switch the coordinator works only in test systems; in the owner's real system a typed `y` covers only test values and test secrets; real admissions and sign-ins stay the owner's | coordinator | V-18a and V-18k for real acts; the exception ends when the owner withdraws it |
| Cleaning the test folders a full run leaks | coordinator | V-37f |
| Splitting filtered client and UI steps between Claude and a Codex runner (item 766) | coordinator | V-34a and section 1's Team-account rule for Claude 2 |
| Reading status from the CLI | owner, coordinator | First reliable authorized V-36r view. Keep the CLI as fallback |
| Asking the owner whether an account is paused | coordinator | V-35 |
| Typing the tracker's Linear key into its Instance | owner | V-17c |
| Device-code and typed-code sign-ins, confirmations, admissions, Docker settings, the repository token and PC pause and resume | owner | Kept by design. V-24 rehearses on scratch. The first real managed sign-in is at V-29 (items 264, 265 and 276) |

## 5. After v0: the roadmap

In rough order. The owner's own deferrals each have an entry in the decision log (D-64, D-65,
D-75). The timings of the rest come from their own decisions or are [default]; an accepted
capability among them gets its own entry when it is deferred (D-02).

1. **Publication.** It comes after v0's gate, on the owner's judgment, into an organization.
2. **Agents on cloud guests.** "Language in v0, Agents after" (owner, 2026-12-12).
   - The approved AWS build box and the study of using it as a Machine (section 2,
     D-13) leave the general timing of Agents on cloud guests unchanged (D-64).
   - At stage B decide whether to run Agents in another party's cloud account
     (D-13). This needs a peer or a change to the rule that the owner controls
     each Machine.
   - Stage C [default] tests provisioning separately (items 524 and 528).
     Resolve configuration before use. Test boundaries offline and verify each
     attempt. A provider that swallows a denied send still fails its test.
     Reconcile a lost create reply to one guest and one reservation. Enforce
     quotas and leases. Independent cleanup must spare foreign disks and keep
     uncertain costs reserved. Use only generic deployment patterns.
3. **The Pi's public endpoint, a standby, and links from anywhere.**
   - The endpoint is a port forward and a DNS name, on V-02n's domain.
   - Links beyond LAN and Tailscale, toward connecting from anywhere; SSH is a candidate (D-33).
   - The standby is promoted by the owner. Another Machine becomes the controller only by the
     owner's act [default].
4. **Our own full MCP gateway.** agentgateway plus the gateway's guard is a stopgap. A study of
   agentgateway, for what to learn, comes with it [default].
   - The `remote` items come with the first hosted MCP server (D-49).
   - Tool-definition pinning comes with the first hosted MCP server (D-75).
5. **The peer build**, after the network stage: about 7 orders and about 10 order-days
   [estimate].
   - The peer spec with its cases.
   - Trust: a typed fingerprint of at least 100 bits, then refresh.
   - The control channel, with one peer egress and one ingress per system.
   - Imports.
   - The receiving half and asks.
   - The owner's own second system.
   - A two-system test.
   - Across parties, it needs the public endpoint or an outbound connector. OAuth bound to the
     receiving controller, and receiving-side consent, are v1's.
6. **Confirmers on phones and passkeys.** Phones come once a mobile client exists. Passkeys use
   the domain registered for V-02n. The Apple Developer Program waits until the app or
   `secrets-keychain` must run on a second Mac.
7. **The app's later stages.** Notarized distribution, a mobile client, Windows
   Hello [default] and other platforms. Bring code review into the app through a
   granted read on a repository Resource from the GitHub provider (item 542,
   owner, 2026-12-16). Bind local per-file Viewed marks to reader, comparison
   and revision. Clear stale marks on change or lost access [default].
8. **Windows.** The owner controls pause and resume. The WSL service starts only on the owner's
   explicit resume (item 191, owner, 2026-12-13). It never starts automatically, including at
   boot or sign-in.
   The PC in section 2 can help before the service lands.
9. **Bounded http and ssh**, each with its first scenario.
10. **The rest of the Machine work**, each when first needed: devices built, Machine and guest
    templates, cordon and drain built, spot, several Instances per object, and the end causes
    `drained`, `paused` and `reclaimed`.
11. **Access and clients.**
    - API access, only through a declared gateway route, never as a fallback (D-42).
    - Client tokens' expiry, with a fixed and an idle end (D-47).
12. **v1.**
    - Self-fencing, signed promotions, a witness and automatic failover. Of epoch fencing the owner
      said "extending this will be  a large focus of v1" (owner, 2026-12-11).
    - Duplicated controller stores, the owner's own idea.
    - A typed state, and the long functions split.
13. **Studies named in the decisions.**
    - agentgateway taking over egress once a probe proves it, so each Instance runs one proxy.
    - A2A, ANP and NANDA, watched, none adopted.
    - The cost of keeping finished requests forever, before v1.
14. **The decision log and `HOW-WE-WORK.md` revisited** (D-01).

## 6. Open questions

The coordinator keeps open questions, what they block and their due dates in private notes.
Each is asked before the order it gates. Answers move into `docs/decisions.md`, and this
plan changes to match. The following inputs still need the owner.

- Review the booking on 12-20 against section 3. The review remains open.
  The sandbox sitting is prepared for the evening of 12-17 (items 702 and 706).
  Check the scope of saved workspace logins before extending the pilot beyond
  owner-only work. Include current Mac and PC builders in that review (item 525).
- Choose and register the domain before v0's first tag, outside the switch path.
  Names stay repository-derived until V-02n applies it (item 515, owner,
  2026-12-16). The domain costs a yearly fee and becomes public at the tag.
- Confirm the read-only repository token before merging V-23 cut P or V-24 and
  before V-29 begins. Keep the expiry around 01-07. Rotate through
  `conduit secret set` around 01-04 as V-17e's first live rotation (item 523,
  owner, 2026-12-16). Set up the read-only GitHub App for V-33m's post-switch
  cutover and a separate write App before V-23b or V-33 needs it (D-55).
- Audit the promises and compress promises and decisions to their salient points with the
  owner before setting V-02b's scope ("Let's audit now", owner, 2026-12-13). The sitting is
  held by 12-22 ("Hold the sitting by 12-22", owner, 2026-12-16).
- Arrange the attended Mac key check before V-18b and the switch sitting. Check that
  device-code sign-in is enabled before the live sign-in (items 265 and 266, owner,
  2026-12-14).
- Decide when Claude 2's isolated Team-account seats start (item 489).
