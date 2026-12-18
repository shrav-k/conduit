# Conduit v0: the plan

As of Wed 2026-12-16. This file holds v0's plan and the roadmap after it. The decisions in force
are in `docs/decisions.md` (cited here as D-NN); the spec alone binds behavior. The owner's words
are cited by date, as "(owner, 2026-12-12)". [default] marks a coordinator's proposal that the
owner may strike. [reading] marks the coordinator's reading of the owner's words. [estimate] marks a
size or a date from this plan's own model.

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
    A hardened Tauri 2 shell uses the reviewed layouts (D-45, D-74).
  - A separate read-only Interface for a contributor's remote trial after Network,
    over mutual TLS with an independent key (V-18d).
- **The network and the move.**
  - The controller's own TLS and certificate authority.
  - Device-bound remote client credentials and a pinned controller (item 245, owner, 2026-12-14).
  - Join and admit.
  - v0 ends with the controller moved to the Pi with its store ("Inside v0", owner, 2026-12-11).

Assignments and Hook firings carry a start count and last-start deadline per Conduit
(CON-038 to CON-041, owner, 2026-12-13). V-18w enforces assignment bounds before the switch.
The coordinator records this exception in D-66 when V-18w lands. A general cap on turns per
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
reports (items 265 and 266). The trial grants no spending approval. V-35g must show
that the Codex client's own report can establish room within included usage for both
roles. A guard that always holds under IMP-013 cannot clear V-29 (item 490, owner,
2026-12-16).

The Claude Code reader follows after the switch (V-34b). Its container sign-in route was
researched before the switch (V-34r) and is built beside the switch inputs (V-34a) ("Split it",
owner, 2026-12-13). V-34a uses the typed-code sign-in, pins the newest Claude Code release and
reports the personal-account result separately ("Yes, report separately", owner, 2026-12-15).
Claude 2 is isolated Team-account seats ("I was thinking of using Team accounts that could be
isolated as Claude 2", owner, 2026-12-16). Each seat signs in only by V-34a's route ("Wait for
its container route", owner, 2026-12-13). Team accounts, managed seats included, come after the
escape test, with V-30, V-32 and V-35 merged and the push route settled ("After the escape
test", owner, 2026-12-13).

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
fallback. With V-26 cut K landing on 12-17, the stacked builds and parallel work in
section 3 put V-24's start between 12-26 18:00 and 12-27 18:00 PST (items 504 to 507).
Recheck daily and review the booking around 12-20 (items 56, 101 and 248).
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
  and about 41 slot steps for the pause (items 484 and 486). Before adding any work
  on 12-24 and 12-25, that gives 6 × (184 − 8 − 24) − 5 − 41 = **866 slot steps**
  through 12-29 and 6 × (196 − 8 − 24) − 5 − 41 = **938** through 12-30. Credit
  extra PC and AWS slots as measured. Cross-machine reads and the one Mac gate share
  the slots. Text drafts use none.
- **Switch work.** At 12 steps per order-day, round up each release and charge work in
  progress in full. The 31 open build inputs take 746 to 749 steps, including V-16a's
  reserve, 60 for V-14v, 33 for V-23 including integration, 12 to 15 for V-23L and
  six for V-35g. Count completed work since step 8 once, including V-14m (18),
  V-18e (36), V-18kc (6), the last half-day of V-21 (6) and V-23g (36). Allow 14
  for seven text landings (V-02b, V-08f and five for log, audit and compression),
  six for V-07t, two for feed text, one plan gate and two register checks.
  That gives **873 to 876 steps**. The six-slot budget alone needs another 7 to 10
  through 12-29 and leaves 62 to 65 spare through 12-30.
- **App work beside the switch.** The first eight app orders add 128 steps. Against
  the same six-slot budget the gaps are 135 to 138 through 12-29 and 63 to 66 through
  12-30. The other two add 60.
  Reprice V-36r once the [invitation route](#second-client-admission) is available.
  Even a positive balance cannot guarantee a free Mac slot. If work conflicts, postpone
  app work first, including its reads and gates.

**Full v0** [estimate]. The 55 rows in section 2's second table include V-36m, V-36t,
V-02c, V-08g and V-02n. Set V-36 aside for repricing. Work before Network takes 53 to
56 order-days excluding V-39. This includes eight for the `tls` route, server support,
packages and Temporal worker, 1 to 1.5 for V-33m, 1.5 for V-23b's scan, 1 to 1.5 for
V-18r, 0.5 for V-18r-l and one for V-43. Count V-18r's build under Codex. Add 15 for
Network and the move, one for V-18d after Network provides mutual TLS, and 5.5 for
v0's gate. V-39 adds 16 to 30, split by family. The gate
waits for the register to be empty.

| First-table orders that slip | Order-days without V-39 | With V-39 | Codex days without V-39 |
| --- | --- | --- | --- |
| None | 74.5 to 77.5 | 90.5 to 107.5 | 64 to 66.5 |
| All six | 81.5 to 84.5 | 97.5 to 114.5 | 68.5 to 71 |

The six **may slip** rows add 7 order-days, 4.5 for Codex and 2.5 for Claude. At the
sitting add unfinished **beside** work once. Price V-36 only for integration and
coverage still missing after those cuts. Its original L to XL allowance covered the
whole app and cannot be added again. Re-estimate elapsed days from the remaining
work per builder and the serial dependencies.

## 2. The orders

**How orders are built until the switch** (phase 0):
- **Builders:** both Codex and Claude implement, "both all the time, maximize speed" (owner,
  2026-12-11). Who builds what is in the list below.
- **Build computers.** The Mac handles coordination, text, Claude reads, the switch's
  Docker proofs, the one deciding gate and all landings (D-60). It has three Rust
  slots. A gate shares the Mac with at most two other Cargo sessions. Count builds,
  reads that build, final text checks and the gate (items 248, 274 and 275).
  The PC runs four Rust-heavy WSL sessions with three Cargo jobs each and a fifth
  with two. Use no-swap scopes (5 GB soft and 5,500 MB hard limits, 4,500 and
  5,000 MB for the fifth). The caps exceed memory. Allow for a compiler retry
  and keep WSL within 90 GB of disk (items 437 and 494).
- **AWS build box.** The owner approved a third build computer, an arm64
  `c8g.12xlarge` in the owner's AWS account (D-13, item 505, owner, 2026-12-16).
  Setup is pending. The owner signs in to Codex by device code on the subscription,
  never with an API key. Watch usage and cost. There is no fixed release date.
  Claude studies how to test cloud support and use the box safely as a Conduit
  Machine as soon as possible. General cloud guests remain on section 5's schedule.
  The box's Linux results are advisory. All three computers share the subscription's
  usage window. The owner checked eligibility on the PC on 12-14 (item 278). V-29
  still needs notice and a fresh check.
- **Measurement.** The Mac has no fourth slot at its measured load. At the PC check
  on 12-16, load was 10 to 12 on 24 cores, 17.5 of 24 GB available and swap healthy,
  with all four sessions at their soft limits (item 494). Re-estimate daily from
  throughput, work left, slot and gate waits and the longest open chain.
- **Pauses.** Checkpoint work before a pause. Only the owner pauses or resumes WSL,
  including a full shutdown. Check connectivity and interrupted work after resume
  before placing work (items 275 and 276, owner, 2026-12-14).
- **App capacity** [default]. Run one interruptible job in spare slots. Use the PC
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
- **PC Docker** (items 281 and 282, owner, 2026-12-14). On 12-15 the owner runs the
  privileged setup steps. The coordinator sets up and tests rootless Docker inside WSL
  and records the result. No one joins the `docker` group. Provider and proxy window
  tests that do not depend on Arm (V-22, V-23 cut P and V-26) may run there in parallel.
  The switch's proofs stay on the Mac's `linux/arm64` guest. Nothing on the critical
  path waits for PC setup. Network still makes the PC a declared container Machine.
- **Gate order.** V-23g merged in #722. V-26s's clerk takes the gate now while
  Claude checks V-26 cut K's rebase. K's clerk follows once that check passes
  (item 510).
- **Priority.** Give section 3's chain orders first claim on build and verifier
  slots, Claude reads, Docker windows and the gate. Rebase chain branches daily
  (item 504). Keep containerization first among the other inputs
  ("Prioritize containerization", owner, 2026-12-13), then rank by longest path.
- **The Mac's load.** Start work as the Mac supports it (owner, 2026-12-13). Look for load
  below about 18, at least 8 GB available and no swap growth [reading]. Check each brief's step
  order before dispatch.
- **Promises without a case:** until the switch, a promise may land without a case if a row in the
  register (`conformance/owed/`) names the order that will give it one; from the switch, a new
  promise needs a case ("Tracked growth", owner, 2026-12-13).
- **Each order** is built, gated, reviewed and merged ("Build, gate, review, merge", owner,
  2026-12-13):
  - a fresh clone on the builder's computer.
  - blind cross-machine verification by Codex from the builder's last commit, in
    parallel with the Claude read where required (items 275 and 504). The PC and Mac
    verify each other's builds. Once available, the box can take portable reads.
    Mac-only proofs stay on the Mac.
  - a blind Claude read for text-facing work. For a plan-only sync, the coordinator reads
    the Codex verifier's summary (item 154, owner, 2026-12-13).
  - one fix turn.
  - the merge gate on the Mac.
  - one merge at a time, once the merge gate passes and the reads find no blocking issue.
- **Choices:** an implementation-level choice takes the recommended default, tagged [default] for
  the owner to strike. Anything about direction, scope, money, accounts or publication waits for
  the owner, and its track pauses ("Take clear defaults, hold direction", owner, 2026-12-13).
- **A login at its limit:** that builder pauses and the others go on; the owner is told, overnight
  in the morning's report [reading]. An API key is never the fallback.
- **Claude usage.** No added Claude spending. The coordinator tells the owner when
  usage runs low. The owner adds Team accounts or resets usage as needed (item 505,
  owner, 2026-12-16). Section 1's rule still governs Claude 2's start.
- **Mac-only measurement.** For one day after V-28, compare builds with merges on
  the Mac alone. Report load, minimum available memory and swap at each gate. Count
  only waits for a slot or the gate. The rental threshold in HOW-WE-WORK rule 35
  applies to machines for the gate. The approved AWS box is for builds and tests.
- **CI** is a second opinion that never blocks.
- **Pins** (item 485). An order that touches a pinned tool or client upgrades it to the
  current release and repeats that pin's acceptance checks ("Let's just upgrade everything",
  owner, 2026-12-15). No separate review order [reading].
- **After the switch:** orders run through the dogfood. The first is V-30, and with it phase 0
  ends.

**Builders:**
- **Codex** builds the new cuts, including the spec text, and verifies orders in a separate
  session (items 144 and 145, owner, 2026-12-13). Direct sessions use the owner's everyday
  subscription until V-30, then the dogfood's Codex worker takes over.
- **Claude** takes the text, Docker work and native steps assigned to it in the table and
  the blind text reads.
- **Claude 2**: the second Claude builder, for the client and UI orders ("it’s a perfect task to
  give to another account along with the rest of the client/ui coding tasks", owner, 2026-12-12).
  It is isolated Team-account seats (owner, 2026-12-16). Each seat signs in only by V-34a's
  container route, never natively ("Wait for its container route", owner, 2026-12-13), under
  section 1's Team-account rule [reading]. A separate coordinator account may also serve as
  Claude 2 (owner, 2026-12-16). It takes filtered and class-repeating steps first (item 486)
  [default]. Until a seat signs in, Codex builds V-18e, the three V-18b cuts
  and V-18f. A native Mac Codex session can build V-18k and the conditional V-18s with
  test doubles [default]. The owner attends the actual key check. A Claude subagent takes
  the native steps of V-18h and V-36 (security keys, macOS signing and the bundle) [default].
- **Either**: a text order, given to whichever builder is free.
- **Mechanical gaps:** a builder fixes, without stopping, a gap that the order's own maps or rules
  already cover, a sort order, a tool's normalization or the interpreter. Each fix is listed in the
  order's pull request and checked at the reads. A real behavior difference, scope outside the
  order, or direction still stops the builder ("Builders fix mechanical gaps", owner, 2026-12-13).

**State (12-17, through #732).** V-01 merged (#670, `a6bd8f79`); V-28 merged (#672,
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
V-14 cut A merged (#711). V-26 cut K is rebased on #721 and V-22 builds on it (item 507).
V-08c merged (#712).
V-08r merged (#713).
V-18a Part 1 merged (#714). The rest needs a fix turn (item 502).
V-18kc merged (#715).
V-08n merged (#716).
V-36x merged (#717).
V-08f (V-08b cut D) merged (#718).
V-14m merged (#719).
V-21 merged (#720) after S7 passed in Docker window 7.
V-18e merged (#721).
V-23g merged (#722).
V-26 cut K merged (#724).
Plan sync 7 (items 489 to 512) merged (#725).
V-03 merged (#726).
V-26s merged (#723).
V-36c and V-36u merged (#727).
V-18w cut T merged (#728).
V-08s merged (#729).
V-07t merged (#730).
V-26kt merged (#732).
Work paused from 18:54 PST on 12-15 to 08:35 PST on 12-16 (items 484 and 486).

### Before the switch

"V-01" means V-01a and V-01b, merged as one change. **May slip** orders can finish after
the switch. **Beside** orders run alongside the inputs and never count as inputs.
V-14l runs in parallel and remains an input because V-24's egress files need its committed
per-grant view (item 216, V-24 review [default]). The edge holds unless an existing trusted
reader of committed grants passes V-24's two-grant close and lapse proof on both routes.
V-14l, V-23 cut P and V-24 agree one lease-file publisher contract (view, file format,
generation, acknowledgment) before P's proxy work [default]. V-14v and V-07t are switch
inputs off the critical chain (items 334 and 485).

Each cut has its own release and State. A dependency on its ID waits for that cut alone.
All five V-08b cuts, three V-16a cuts, both V-17a cuts and three V-17b cuts land before V-29
(full scope, item 248, owner, 2026-12-14). The separate releases and handoffs follow items
252 and 267 [default]. The first cut keeps the original ID. For egress, the earlier git
gateway gets V-23g. V-23L is a separate switch input built in parallel with V-23 cut P.
P keeps the proxy and passthrough cases and integrates V-23L (items 504 and 505).

The 12-14 scope reviews (item 267) allow 4.5 order-days for the CLI (B1, then B2 and B3
in parallel), 2.5 for dispatch (T then W), 4 for the provider kit and file secrets (K and S
in parallel). Allow 6.7 to 6.9 for egress, three for G, 1 to 1.2 for V-23L and 2.7 for P
including 0.2 for integration (items 404, 496, 504 and 505) [estimate].
Before K's gate, V-26 transfers PRV-017 with its reason to V-26p and SEC-005
and SEC-022 to V-26s. Only the receiving rows must exist
for the transfer. The launch work can proceed without waiting for the archive fetch.
Until V-17c, V-16a A refuses an own-secret launch under SEC-025 before any read. At its
closeout V-17a keeps SEC-009 and SEC-010's enforcer branch, moves SEC-014, SEC-017 and
SEC-018 to V-17e, and moves SEC-025 with SEC-010's own-launch clause to V-17c, so no
switch input owes them at V-29 (item 326) [default]. Keep the own-launch delivery
clause with SEC-025 so citing SEC-010 for the enforcer cannot clear it [default].

At S7, V-14 transferred its remaining obligations to V-14m for placement, V-14l for leased
decisions and V-14c for Machine consumers (item 216). ACC-038 went first to V-14l for
inspection per restriction. Only the remaining multi-sender proof goes on to V-14c.

| ID | What it does | Builder | Size | Depends on | State |
| --- | --- | --- | --- | --- | --- |
| V-01a | The purge, in place: the tag; 777 files deleted; `engine/` renamed `conduitd/`; tools and the merge gate re-pointed; gitleaks required; CI trimmed | Codex | L | — | merged (#670) |
| V-01b | `docs/decisions.md` (decisions in force), this plan and the root documents; stacked on V-01a, one merge once the merge gate passes and an independent review finds no blocking issue ("Merge after gate + review", owner, 2026-12-13); the owner reads the log afterward, and anything wrong is fixed in a follow-up order | coordinator | M | V-01a | merged (#670) |
| V-28 | The fast merge gate: nextest with a checked-in configuration; tests chosen by reverse dependencies over one build; a cheaper freshness rebuild; JUnit times per gate record; `plan/` and its six slow test programs dropped | Codex | L | V-01 | merged (#672) |
| V-28c | CI portability: the gate tool test's host-target cache case on Linux runners; conduitd tests that build fixture packages offline without a warm cache (for example no_agent_run_is_given_a_client_token) | Codex | S | — | merged (#689) |
| V-02 | The glossary pass and the promise-ID map, one scripted, invertible change over spec, controller, cases and packages: object, controller, channel, system, `core`, the usage guard; "controller operation" and "hook"; the usage guard's `allow` and `hold`; the `modelAccount` wire names; the crate names (`conduit-controller`, `conduitd`); `secret.v1`; `secrets-file` and `secrets-keychain`; `CONDUIT_HOME`; the 81 movers renumbered; whole promises deleted; a check refusing any ID used at the tag; the renamed old suite must pass | Codex | L (2.0) | V-01; merges after V-28 | merged (#673) |
| V-02b | The spec in its v0 format, a switch input ("YAML, reading view at switch", owner, 2026-12-13): the spec README, the ID rule, the reworded preservation test 9, `definitions.md`; a `title` on every promise; one area per file; the generated index and the Markdown reading view; the cross-reader test. Restore LIF-037's promise text, under a fresh ID if D-50's check refuses it (item 313). It lands at the switch on today's names ("V-02b at switch, V-02c after V-29", owner, 2026-12-16). Its scope, and whether it stays one order, are set at the promise audit with the owner, held by 12-22 (item 489) | Claude | L (1.5) [estimate] | V-08b, V-08t, V-08p, V-08f, V-08i, V-08a, V-07, V-06, V-04b, V-03t and the owner audit (items 118, 119, 252 and 489) | not started; brief ready (item 491) |
| V-03a | The 450 core-tier cases retired after their harvest list; files that unit tests read, moved into crate fixtures; the register of promises with no case (`conformance/owed/`), its runner check on every merge, and its seeded rows ("Amend V-03a now", owner, 2026-12-13) | Codex | M (about 1.5 with the register) [estimate] | V-02; merges right after it | merged (#677) |
| V-03 | The conformance runner adapted; until it lands, new cases are written but not run. **May slip** | Codex | L | V-03a | merged (#726) |
| V-03b | The 242 language-tier cases on the new format. **May slip** | Codex | M | V-03, V-04 | not started |
| V-03t | The register's names checks in `tools/set_names.py --check`: retired IDs since the tag, undefined citations in added lines, order names, the ratchet, rewrites under a kept ID; the rules that describe them | Codex | M (1.0) [estimate] | V-03a | merged (#678) |
| V-04 | Spec, the language base: `machine:`, `protocols:`, `isolation`, "placed" and "runs", a Type "offers"; the casing rule (kinds PascalCase, keys camelCase, values lowercase with hyphens); the breaking-change rule binding from the switch | Claude | L (1.5) | V-02 | merged (#675) |
| V-04b | Spec: what the purge's deletions of Pool entries, `remote` items and plan and apply's own rules leave behind, and the retired words V-04 does not reach (V-04's brief, Appendix C) | Claude | M | V-04 | merged (#682) |
| V-05 | Spec, Machines and Instances: the neighbors mark; isolated, shared or native; the restart rule; Instance IDs and states; the lease; the epoch, raised at the first start on a moved (imported) store; end causes (`endCause`, `endMessage`, `exitCode`, `signal`; `stopped` to `proxy-exited`); the trust domain generated at first start | Claude | L | V-02; merges after V-03a | merged (#679) |
| V-06 | Spec, Conduits and protocols: CEL `when:` and `rate:`; sampling and roots out of v0; reach, not flow, and the trifecta warning; the placer's Conduit to a Machine; a folder grant's end | Claude | L | V-04, V-05 | merged (#690) |
| V-06p | Spec, peer systems, words only: core's `peer.v1` Resource; an Interface for the peer acting here; imported Resources (`import:` in place of `machine:`); what the owner's root Interface may do in the owner's other system; `pair` and the `peer` commands; first trust by a typed fingerprint. **May slip** past the switch, not past v0 | Claude | M | V-05, V-06, V-02b | not started |
| V-07 | Spec: lifecycle, operations, records, pending actions, secrets; logins (one login volume per model account per Machine, signed in by device code); who may read a secret; the write behind `conduit secret set`; `condition.v1`'s values lowercase with hyphens (`sign-in-undone`; statuses `true`, `false`, `unknown` [default]); the request files' design rewrites go to V-07b | Claude | L (1.5) | V-04, V-05 | merged (#683) |
| V-07b | The request files' design rewrites (V-07's brief, Appendix C). **May slip** | Claude | L | V-07 | started; paused so V-21b takes its PC slot (item 489) |
| V-07t | Spec, typed-code sign-in in general beside device code ("Allow for this in general", owner, 2026-12-15). Amend LGN-014 under D-39 and align LGN-004, IFC-049, IFC-073, PND-013, PND-014 and the sign-in hook's declared return where they assume device code only. The owner types a browser-issued code privately once into the waiting sign-in task. It is relayed, validated, to the one waiting CLI on the login's own Machine, never reaches an Agent and is never kept. Before Network only the Mac client to `mac-docker` pair is open (owner, 2026-12-16). Owed rows name V-17d, V-34a and Network. Keep `docs/decisions.md` within its size limit (items 314 and 485) | Codex; Claude if filtered | S [estimate] | V-07, V-08t, V-34r. Before V-17d's build and V-20b's merge [default] | merged (#730) |
| V-08a | Spec, interface I: `start-instance.v1`, the attach stream, conduitd's two roles | Claude | M | V-05 | merged (#685) |
| V-08b | Spec, Interface cut A. Each admitted client carries one whole Interface. Cover stewardship, the owner-only socket, D-46's plain HTTP binding of every controller operation, enrollment, listing and revocation of confirmer keys, freeze, recovery codes and console recovery. Bind a signature to the exact act (items 217, 218, 228, 229, 232, 242 and 245, owner, 2026-12-14) | Codex | L (1.5) | V-06, V-07. First of A to D | merged (#703) |
| V-08t | Spec, V-08b cut B. On task handoff accept new input, void the old challenge and bind a fresh one to the continuing client. Cover the authorized inbox, secrets, filtered status, records and exports, and V-18f's journal and stream for coordinator and Agent turns. Keep past sign-in codes protected and recheck the same readers on every read. Filter participant reports as in section 1 (items 231, 232, 241, 250, 260 and 266, owner, 2026-12-14) | Codex | L (1.5) | V-06, V-07. Draft alongside A, merge after V-08b | merged (#706) |
| V-08c | Align client, steward and confirmer operations with V-08b and V-08t. Specify inbox detail, limited delay status, declared destruction and lookup after a lost reply (items 292, 310 and 312) | Codex | M (1) [estimate] | V-08b, V-08t. Before V-18a | merged (#712) |
| V-08r | Specify `console-v1` signatures for founding, recovery and optional client admission during recovery. Reserve the client ID at invitation redemption, before the device creates its request key (item 356, coordinator reading) | Codex | S [estimate] | V-08c. Before V-18a's S2 and V-18e's client join | merged (#713) |
| V-08n | Specify `invite-client.v1` for an existing Interface. Root signs issuance, the requesting client hands the code to the owner once and root signs admission separately after comparison (item 382, coordinator reading). Allow five minutes by default and at most ten [default] | Codex | S [estimate] | V-08c, V-08r. V-18a builds issuance and V-18b adds `conduit client invite` | merged (#716) |
| V-08p | Spec, V-08b cut C. Proposals, signed approval of a whole bundle, invitations, grants and expiry, eligible targets and the peer boundary. Only V-18a's fixed founding set is exempt. Only root can resume a paused approval after compromise by signing the same terms afresh. Closed grants stay closed (items 227, 235 to 237, 239, 243, 260 and 261, owner, 2026-12-14) | Codex | L (1.5) | V-06, V-07. Draft alongside A, merge after V-08b | merged (#705) |
| V-08f | Spec, V-08b cut D. Fleet rights, signed roles, Hook as the eighth family with one checked declaration and no reusable document, assignment bounds, budgets, causes, project questions and resumption (items 227, 231, 234, 239, 240, 260 and 265, owner, 2026-12-14). Retirement stops the Agent, prevents scheduling and removes its temporary home without a hardware-held key. Idle retirement stays unsigned. Track anything that must persist in a Resource (items 242 and 280, owner, 2026-12-14). V-18w enforces assignment bounds before the switch. Assign later cases to V-30f for Fleet and Hook behavior and project questions | Codex | M (1) | V-08t, V-08p | merged (#718) |
| V-08s | **Beside**. Specify steering and signed interruption of one live Agent turn. Share contracts, wire examples and cases with V-18t and V-20s (items 542, 546 and 547, owner, 2026-12-16) | Codex | 4 text, 2 Mac | V-08f, V-08t, V-18a Part 1 and V-18e. Agree attempt identity with V-18w | merged (#729) |
| V-08i | Spec, V-08b cut E. Compress the remaining implementation protocol, preserving negotiation and failure rules (items 118, 231 and 252) | Codex | L (1.5) | V-08a, V-06. Independent of A to D | merged (#700) |
| V-11 | The workspace trimmed: `conduitd.yaml` (`role`, `identity`, `storeDirectory`, `secretsDirectory`); `conduitd controller init` on a new store, generating the trust domain (at least 128 random bits, kept in the store; `--trust-domain` dropped); the store behind a small interface; the new store marker and epoch; `conduitd run` | Codex | XL (2.5) | V-02 | merged (#676) |
| V-11s-a | The SQLite crate, on its own. **Beside** | Codex | L (2.0) | —; merges after V-02 | merged (#671) |
| V-11s-b | SQLite wired in; one suite on both stores; the default at the switch only if merged by its cut-off (section 1). **Beside** | Claude | M | V-11, V-11s-a | merged (#686) |
| V-12 | Types and packages: `machine:` required; `protocols:`. The `login` key and the `remote` grammar's removal are V-12r's | Codex | L (2.0 with V-12p) | V-02, V-03a, V-04 | merged (#680) |
| V-12p | The kept packages' Types restated; merged with V-12 | Codex | M | V-04 | merged (#680) |
| V-12r | V-12's Part B: the executed `remote` grammar removed; `toolsDirectory` removed; the Agent's `login` key (`loginResource` becomes `login`) | Codex | M | V-12 | merged (#687) |
| V-13 | Machines I, Part A: registration, `host:`, placement naming a Machine, root's default Conduit to each Machine, first start from `conduitd.yaml` | Codex | XL (about 2.6) | V-12, V-05, V-11 | merged (#692) |
| V-13b | Machines II, Part A only. Machine reports, readiness, the "Conduit's alone" mark and Machines in `list` and `inspect` (items 207 and 238). Admission belongs to V-13d | Codex | L to XL (about 1.9 with a rebase) [estimate] | V-13, V-16b | merged (#698) |
| V-13d | Machines II, Part B. Pending guest admission, restricted evidence, signed admit or refuse and changed reports invalidating approval. For a keyless guest, the admitted host's role reads the runtime identity locally against a one-use challenge bound to host, guest and runtime. Record the channel. Root signs those facts (items 207, 222, 223, 243, 260 and 263). Show only a mismatch flag before admission outside root evidence, ask afresh after refusal or expiry and notify on new sharing episodes [default] | Codex | XL [estimate] | V-13b, V-08b, V-08t, V-18a | built through S2; holds at S3 for V-18a and V-16a A (item 406) |
| V-13r | Machines I, Part B. Part 1 deletes the Pool-entry code and schemas, PLC-013 with `shared-host.v1`, PLC-024, ENR-010 and PRV-015 with `place.v1` (items 207 and 230) | Codex | L | V-13, after V-25 | merged (#696) |
| V-13rc | Machines I, Part B. Part 2 moves the commit that creates the store into first start (items 207, 238 and 273) | Codex | M to L [estimate] | V-13r, V-16b | merged (#699) |
| V-13s | The Resource `store` of the Pool `core`, made at first start. Show its size and let Conduits reach it like any Resource. At first start also refuse a nonempty orphan SQLite rollback journal when the database is absent (item 273) | Codex | XL (about 3.0 with a rebase, item 207) [estimate] | V-13, V-16b | merged (#709) |
| V-14 | Cut A. Conduit grammar by `protocol:`, held offers and operation identity, the secret-only form and CEL checks on `when:` at registration. Refuse restricted use without its enforcer (item 216, owner, 2026-12-14) | Codex | XL (about 2.8) [estimate] | V-13, V-06, V-16b, V-13r. Start independently of V-13b Part A. Prefer to merge after it so cut A can rebase over its reports and projections | merged (#711) |
| V-14m | V-14 cut C. Check the placer's own Conduit to the Machine at registration and at every start, including restart and retirement. Keep the original sender even after setup ends. Root may close its default, blocking new placements until it opens another (items 148 and 216) | Codex | XL (about 1.5) [estimate] | V-14 | merged (#719) |
| V-14l | V-14 cut B. The machine role decides locally on per-grant lease state, records before invocation, checks again at send and acts on a pushed close. Cover lapse, renewal and inspection per restriction (items 164 and 216). Supply the per-grant view and final-send fence for V-24's egress files under the lease-file publisher contract agreed with V-23 cut P and V-24 [default]. Show a new folder grant to a running container Agent as unreachable until its next start (item 263, owner, 2026-12-14) | Codex | XL (about 1.6) [estimate] | V-14, V-13b. Build alongside V-14m, land after it [default] | built; rebasing onto #721, then one verification (items 470 and 488) |
| V-14v | Bound schema validation. Cover repeated alternatives, patterns and default checks on long reference chains. Preserve verdicts and diagnostics within the bounds (items 334, 338, 409 and 413). Measure for half a day before upgrading jsonschema to 0.66.x across loader, controller, conformance and client. Keep a local evaluator only for shapes it fails. Prepare once per transition. Finish in three stages (item 506). First translate the tokenized subset to linear-time patterns with the loader's direct `regex` dependency. End this stage by refusing a compiled program over 10 MiB under SUB-011 at document admission or PKG-023 at package install, with no backtracking fallback ("Refuse it, naming the rule", owner, 2026-12-16). Then memoize non-recursive admission walks, prove 10,000 links on a 2 MiB stack and cap SCH-009 at 64 paths. Finally make the direct partial-path regression pass, finish the nine-part proof and closing checks and commit once | Claude on the Mac after Codex's partial build (items 413 and 506) | XL (about 5, item 493) [estimate] | V-14 cut A. Off the critical chain. Sequence shared edits with V-14l, V-16a, V-18a and V-26s. Prefetch the registry (item 494) | S1b and v6 committed across 23 files on the PC, with jsonschema parity on 717 registration transitions and 175,466 generated graphs, batched preparation and first-failure errors. Filter stopped Codex. Work moved to the Mac (item 506) |
| V-15 | Delete only the plan-and-apply operations. Keep `purge.v1` as the sole erasure operation and align CNF-010 (owner, 2026-12-15). **May slip** | Codex | M | V-02 | not started; brief ready (item 487) |
| V-16a | Controller Instances, cut A. One live Instance per object, a durable ID and end cause, `start-instance.v1` with V-14m's placement check, stop and end evidence in place of `Running`. Retiring an Agent stops it, makes it unschedulable and deletes its home. The home holds only temporary working files, so its deletion is non-destructive and needs no hardware-held key. Keep persistent data in Resources (LIF-035, item 280, owner, 2026-12-14). On recovery restart Resources once and leave Agents waiting (items 66, 216 and 252). At integration take both SHOULDs from V-26s (item 509). Check the secret-read and REV-014 restart reasons. Only persisted waiters or a test hook reach them since SEC-005 removed the restart from `decide`. Give an epoch-refused read MCH-036's remedy in place of the lease-expired remedy. That error predates the rebase | Codex | XL (about 3.5 plus 0.5 in reserve for the launch contract) [estimate] | V-14m, V-08a. Merge after V-16b, V-26 cut K and V-16g's certificate check | cut A built in part and read early (items 326 and 328); integration waits for V-26 cut K (item 464) |
| V-16v | V-16a cut V. Authorized Instance inventory and evidence for actual isolation and restrictions, including mounts, socket holders, hidden members and unknowns. V-24 supplies real Docker evidence (items 151, 248 and 252) | Codex | XL (about 1.5) [estimate] | V-16a, V-13b. Can run alongside V-17a | not started; brief ready (item 491) |
| V-16t | V-16a cut T. Broader retirement, cleanup and reconciliation, including name reuse and races between removal and a successor starting. Extend `purge.v1` to one retired Resource by ID and revision, with a hardware-held key, provider cleanup and a tombstone (items 257, 409 and 490, owner, 2026-12-16). Required before the switch (item 248, owner, 2026-12-14) | Codex | XL (about 1.5) [estimate] | V-16a. V-18a for signed purge | not started; brief ready (item 491) |
| V-16b | The machine role, built in: the runner keyed by Instance; lease and epoch fields, an Instance ending as `lease-ended` when its lease lapses; the server gate as the kit has it | Codex | XL (about 3.0, items 198 and 207) [estimate] | V-02, V-11, V-08a | merged (#695) |
| V-16g | The server gate over TLS. Pin the bridge to each Instance's certificate and reject reuse. Under Q26 [default], V-26 and V-16a remove the controller address from provider launches (items 198 and 212) | Codex | M to L (about 1) [estimate] | V-02, V-11, V-08a | merged (#707) |
| V-17a | Secrets, cut A. Check the repository Resource's own secret-read grant, authorize and record the read from `secrets-file` before start and keep the result private. Fail closed on incomplete delivery (items 72, 245 and 252) | Codex | L to XL (about 2) [estimate] | V-14m, V-16a, V-16b, V-26 and V-26s (file secrets) | not started |
| V-17e | V-17a cut E. The trusted git gateway applies the credential only at the final send for that Instance, destination and operation. Prove revocation of the git grant, lapse, rotation, erasure and proxy death (items 216, 245 and 252) | Codex | L to XL (about 1.5) [estimate] | V-17a and the agreed V-23g receiver contract. Merge after V-23 cut P | not started |
| V-17b | Logins, cut G. One real `login` link through a same-Machine filesystem Conduit. Share one login Resource and volume per model account and Machine. Prove that closing one Agent's grant leaves the other working (items 17, 216 and 252) | Codex | XL (about 3 with a rebase) [estimate] | V-14, V-07, V-12r. Runs beside V-20b (item 489) | built in one commit (`d6e332e1`). 282 conformance cases passed. Workspace 1,149/1,151 and file 451/453, with only the gate's special-mode and process-tree cases left. Blind verification running on the PC (item 508) |
| V-17k | V-17b cut K. Keyed discovery and one selected sign-in callback through the dispatcher. Refuse the wrong revision and keep evidence private (items 231 and 252) | Codex | M (about 1) [estimate] | V-20b and the agreed V-17b interface. Can overlap G | not started; brief ready (item 487) |
| V-17d | V-17b cut D. Signed, scoped device-code sign-in through the real login Instance. Select the method under V-07t and hold the typed relay until a Type declares it eligible (item 485). Check the model account, undo a mismatch and cover handoff, expiry, retry and lapse acknowledgment. Only clients of the initiating Interface and root may read the code (items 218, 231, 232 and 241, owner, 2026-12-14) | Codex | XL (about 2.5) [estimate] | V-17b, V-17k, V-16a, V-08b, V-08t, V-18a, V-07t | not started; brief ready (item 487) |
| V-18a | The controller's client API. Require an admitted client on the owner-only socket, retiring root's helper. Until then the helper may read secrets only for testing (D-37, HOW-WE-WORK rule 48). Verify the per-request proof and local peer under V-08b. Serve every controller operation over plain HTTP per D-46. Test parity with MCP's checks, decisions and records, and RFC 9457 errors. Bind remote credentials to the device, with the remote route in Network (items 232 and 245, owner, 2026-12-14). Enforce freeze and protect code reads. Let clients of the same Interface hand off long tasks, supply input, detach, wait and cancel. Enroll, list and revoke confirmers, renew recovery codes and protect the last root key. The controller writes the prompt and checks a signed challenge bound to the act's hash, requester, expiry and nonce. At `conduitd controller init` the first hardware-held root key signs one fixed set covering root, the controller Machine, the core Pool with management, access and store, the four initial grants and the first root client. Root's management grant includes guest admission and refusal. Issue codes once. `conduitd confirmer recover` binds a new root key. Client admission requires its own signature (items 228, 242, 253, 254, 257 and 260). Align V-08n's CLT-013 route with CLT-001, CNF-003 and IFC-064 for root. The signed admission enrolls the client's distinct hardware confirmer key without a separate confirmer invitation (item 490). Document DL8 retention with V-18f [default] | Codex | XL (about 3.5 including 1 for HTTP and tests) [estimate] | V-08b, V-08t, V-02, V-11. V-26s for secret writes. V-08n for invitations | Part 1 merged (#714); PC fix turn after rebase for six musts (ten reproducing tests), seven accepted SHOULDs, Linux Clippy and installation failures (item 502). Claude if filtered |
| V-18p | Durable proposals for new Pools, Resources and Interfaces, from the first project Pool onward, including the trial's Resources and dispatch Interface. Validate documents, grants, lifetimes and any single-use invitation. Proposing changes nothing. Recheck approval rights for every kind and apply the exact signed bundle once as the approver, all or nothing. Test races, replay, expiry and denials with reasons (items 236, 237, 239 and 260, owner, 2026-12-14) | Codex | XL (about 2.5) [estimate] | V-08b, V-08t, V-08p, V-18a, V-13s, V-14m | first hold reached (item 407); signed approval waits for V-18a |
| V-18i | Interface lifecycle beyond the trial. Prove recorded root transfer, replacement of a delegated steward, key rotation and compromise, client exit and retirement across Interfaces. Require root to sign for a suspect steward. If compromise of the first root key dates back to first start, preserve and list founding grants for root review while replacing the key. Keep each path closed until proved. Finish before V-29 (items 217, 228 to 235, 242, 248, 256 and 261, owner, 2026-12-14) | Codex | XL (about 2.5) [estimate] | V-18p | not started |
| V-18e | `conduit-client`, the crate shared by the CLI and app. Bind a proof to each socket request using V-18k's separate client key provider. Handle typed HTTP calls, challenges, handoff, tasks and errors (items 232, 245, 254 and 260, owner, 2026-12-14) | Codex until Claude 2 signs in | XL (3) [estimate] | V-02, V-08b, V-08t | merged (#721) |
| V-18k | The Mac's separate request key provider and Secure Enclave confirmer. At S3 test whether Rust alone ensures user presence on every signature and keeps key material in the Enclave. If either fails, integrate V-18s. Before V-18b allow 15 minutes with the owner on a disposable installation. Test Touch ID and login password separately, cancellation and wrong-act refusal, then delete the test key (items 254 and 266, owner, 2026-12-14) | Codex on the Mac [default] | M (1), L (1.5) only with V-18s [estimate] | V-08b. If S3 requires Swift, V-18s before final integration and the attended check | merged (#710) |
| V-18kc | V-18k's Linux path-safety correction. Check the confirmer installation's ancestors and private directories on a controlled tree on Linux and macOS (item 343) | Codex on Linux | S | V-18k | merged (#715) |
| V-18s | **Conditional** Mac signer package. If V-18k's S3 finds Rust cannot guarantee both presence and confinement, ship a separate versioned, digest-pinned Swift program. It creates the Enclave key and signs exact bytes after confirmation over a narrow local client-side signer contract. The Rust client and app retain parsing, act binding, custody decisions and errors (item 266, owner, 2026-12-14) | Codex on the Mac [default] | M (1 for the package alone) [estimate] | V-08b and the S3 finding. Release before final integration and the switch if needed | merged (#708) |
| V-18sc | The signer's console release, `signer-mac` 0.2.0. Accept the `console-v1` frame beside the two existing prefixes and release with an independent Mac rebuild. Pin 0.2.0 in `conduit-client` and sign console acts against V-18a's console vectors, with a fake driver in tests. Give every declared output a missing-member negative example (items 288, 356 and 465) | Codex on the Mac | S to M (about 1) [estimate] | V-08r, V-18e. Before the owner's attended signer check and V-18b B1 | not started; brief ready |
| V-18b | Seed CLI, B1. One binary also installed as `conduit`. Shared request handling, private input, JSON lines and refusals naming their rules. Show evidence only to authorized clients. `list`, `inspect`, `close`, `call`, task handoff, `records`, `pending`, `answer` and exact signed approvals (items 231, 237, 239, 260 and 267) | Codex until Claude 2 signs in | L (1.5) [estimate] | V-18a, V-18e, V-18k, V-18p, V-18sc and the owner's attended signer check. Check V-13d and V-16v before merge | not started |
| V-18b-b | Seed CLI, B2. Machine list, inspect and admit, Instance list and start, `sign-in` with device codes only for authorized clients and a typed code taken privately once under V-07t (item 485) and `conduit confirmer` enroll, list, revoke and renew-codes (items 100, 231, 257 and 267). A root client enrolls its hardware key through admission. No separate confirmer invitation (item 490, owner, 2026-12-16) | Codex until Claude 2 signs in | L (1.5) [estimate] | V-18b, V-13d, V-16v, V-17d. Parallel with B3 | not started; brief ready (item 487) |
| V-18b-c | Seed CLI, B3. `apply`, `remove`, `package install`, `value set`, `secret set` and `conduitd` run, start, stop and status. Show declared destruction at install (items 234, 237, 257 and 267) | Codex until Claude 2 signs in | L (1.5) [estimate] | V-18b, V-26s. Use V-19's service contract even if installation slips. Parallel with B2 | not started; brief ready (item 491) |
| V-18f | The change feed. One durable, append-only journal per Fleet in commit order for pending actions, Instance states, Machine status and records. Clients page through history and tail it over HTTP/2 or HTTP/3 with Server-Sent Events (SSE) from the same opaque cursor, with long polling as fallback. Agents use MCP subscriptions and the same cursor read. Deliver at least once and apply each event once by ID. Reauthorize each page, stream and reconnect. Cut reads and pushes on freeze or revocation. A frozen client needs an explicit thaw and a fresh check. Disconnecting leaves the turn running. Live partial turn text belongs to V-36t (items 250 and 266, owner, 2026-12-14). With V-18a document DL8 retention until root purges. Trim referenced journal entries at purge, mark the IFC-076 gap and disclose backup retention until rotation. Expose `sequence` if possible, otherwise V-18r adds it (item 501) [default] | Codex until Claude 2 signs in | XL (2.5) [estimate] | V-18a, V-18e. Check V-13d and V-16v before merge | not started |
| V-18w | Dispatch, cut T. The controller checks each named assignment's turn Conduit and deadline, debits it once at durable dispatch, exposes the remaining bound and honors close (items 177, 179, 181 and 267) | Codex | L (1.5) [estimate] | V-08f, V-14 cut A | merged (#728) |
| V-18t | **Beside**. Check both grants, proof and the live attempt. Dispatch concurrently through the machine role and record independent outcomes. Prove both stores, client and CLI parity and a scripted keyed worker (item 547) | Codex | 18 portable, 6 Mac | V-08s, V-18a, V-18e, V-18w, V-16a A and V-03. Coordinate with V-17k and V-18f | not started, spare slots only |
| V-18w-w | Dispatch, cut W. Ship the external dispatch and completion client at the switch on its own admitted Interface, without a workflow service. Write the core as the Activity layer the Temporal worker later wraps (item 499, owner, 2026-12-16). Use controller records and the feed to wake the coordinator once per completion. Derive the wake's idempotency key from the causing invocation (item 501) [default]. Retire the waiter, handler and preflight scripts (items 153, 177, 179, 218, 242 and 267) | Codex | M (1) [estimate] | V-18w, V-08b, V-08t, V-08p, V-18a, V-18e, V-18p. Prove wake and restart with V-18f | not started; brief ready (item 491), Activity layer agreed (item 499) |
| V-19 | Start `conduitd` at login under launchd from a retained, revision-matched build. Keep the Mac awake during Agent turns (items 191 and 192, owner, 2026-12-13). Packaging belongs to V-19p (item 219, owner, 2026-12-14). **May slip** | Codex | M (items 198 and 207) [estimate] | V-11, V-13. Q3 still gates the launchd test and whether its evidence is required for merge (item 198) | not started |
| V-20a | `agent` and `agent-codex` reset: accepts Codex clients in the tested stable 0.177.x range; its own sandbox off only inside a container; the shared wrapper crate is V-20c's. Ranked first | Codex | L (2.0) | V-04, V-07, V-02 | merged (#691) |
| V-20b | Codex device login inside a container into the model account's login volume. Verify the executable and image digest. Return the code privately to V-17d for display by V-18b-b, never to an Agent. Agree the method selection and input with V-17d and V-34a under V-07t (item 485). Prove the flow on scratch. V-29 is the first real managed sign-in (items 101, 193, 203, 231 and 265). Give container work priority after the chain (item 504) | Codex; its Docker-window run by a Claude subagent | L to XL (2 to 2.5, allow 2.25) [estimate] | V-20a, V-21 (#720). Docker proof on V-21's approved image. Dispatch after V-17b and V-21b (item 489). Merge after V-07t [default] | not started; ready, needs a Mac Docker window |
| V-20c | The shared wrapper crate, a library in `packages/agent` (item 409, owner, 2026-12-15). **Beside**; before V-34a | Codex | M | V-20a | not started; brief ready, holds for V-20b (item 409) |
| V-20s | **Beside**. Ship the shared Agent contracts and pins. Qualify an opt-in Codex app-server worker for both operations with a fake and platform checks before exposure (item 547) | Codex | 22 portable, 8 Mac | V-08s, V-20b, V-20c and V-35g. Integrate with V-18t and use V-21b for container proof | not started, spare slots only |
| V-21 | Images. Worker with plugins and telemetry off [default], Envoy by digest and a base image with a supervisor. Ranked first. S7 passed in Docker window 7 on the approved image for V-20b (items 203, 205 and 238) | Codex | L (1.5) [estimate] | V-20a | merged (#720) |
| V-21b | Pack the Codex worker and login archive for Mac and Linux on Arm only. Build `linux/arm64` in the pinned Rust image. Run it and `darwin/arm64` on their platforms and match both Types' `platforms` to that proof. Drop Linux x86-64 until proved (item 263, owner, 2026-12-14). Dispatch with V-17b ahead of V-20b. V-07b yields its PC slot (item 489) | Codex [default] | S (0.5) [estimate] | V-12, V-21 | portable part committed, 100 package tests passed. Mac Arm builds, Docker proof, release digest and verification next (item 505) |
| V-22a | The walking skeleton: one container through the runner, the `docker` package and the server gate | Claude | L (1.5) | V-02 | merged (#701) |
| V-22 | Docker provider. Own volumes, internal networks and worker and proxy containers without bind mounts. Read runtime identity, check the image digest at each start and report neighbors and socket holders. Set a default lifetime. Record `expired`, `exited` with `exitCode` and `signal`, and `out-of-memory`. Remove anonymous volumes on stop and restrict writes and executables in the identity folder. Correct the startup wording, staging refusal reasons, exit line's stop claim and test response (items 193, 263 and 271). Set and verify the worker's proxy as its DNS resolver for V-23L | Codex [default] | XL (2.5) [estimate] | V-16b, V-21, V-21b, V-16g, V-26, V-22a (items 203 and 252). Stack on V-26 cut K's rebased head and merge after K (item 504) | dispatched on the Mac on K's #721 rebase. Build the parts that need no Docker, then stop and report the checks needed in the Docker window (item 507) |
| V-23g | Egress, cut G. The git gateway checks repository and operation on every request and gives V-17e the credential handoff at send. Permit fetch only and refuse pushes until V-23b (items 164, 264 and 267). Stream replies with a 256 MiB limit, 30 seconds idle and ten minutes overall by default (item 497) | Codex [default] | XL (about 3, item 404) [estimate] | V-14 cut A, V-06. Section 1's repository checkpoint before merge | merged (#722) |
| V-23 | Egress, cut P. One Envoy per Instance, whole-host TLS passthrough and the machine role's check at use. End the Instance as `proxy-exited` when the proxy dies. Prove both routes in a Docker window (items 164, 264 and 267). Agree the lease-file format with V-24's publisher and V-14l's view before the proxy work. Drain in-flight git requests before the shutdown `recover` (item 481) [default]. Integrate V-23L and prove live grants in P's window (item 504) | Claude | XL (about 2.7 including 0.2 for integration) [estimate] | V-14, V-06. Build from V-23g's landing against the agreed interfaces of V-23g, V-14l, V-16a cut A and V-22. V-23L must land before P's window. Merge after V-23L, V-14l, V-22, V-16a cut A and section 1's repository checkpoint (item 504) | not started |
| V-23L | Make mid-run `http` and uncredentialed `git` grants live. The machine role answers DNS through Envoy’s `udp_proxy` and binds git routes from V-14l’s View per request. Add only credentialed git to CON-013’s next-start exceptions (owner, 2026-12-16) | Codex [default] | M (1.0–1.2) [estimate] | V-23g, V-14l and a passing Mac Docker Desktop UDP probe. Build beside V-23 cut P and land before its window | dispatched on the PC. Hold implementation until the proxy reaches a machine role port over UDP in the next Mac Docker Desktop window (items 504 and 505) |
| V-24 | Controller Docker integration. Rehearse section 1's trial on scratch with test keys, including signed admission of `mac-docker`, delegated creation, a shared device-code login and fetch-only access. Prove the disk floor, image and certificate pins at every start, folder mounts at next start and unmounts (items 164, 203 and 216). Rehearse V-35g's allow and hold for both roles. Test the trial's spending holds and V-23L's live grants through V-23 cut P, including the next-start exception for credentialed git. Close one live grant on receipt while another works, then prove expiry under lost delivery. Prove the drain before the shutdown `recover` (item 481). Leave real admission and sign-in to V-29 (items 263 to 265, owner, 2026-12-14) | Codex [default] | XL (2.5) [estimate] | V-14l, whose per-grant view feeds the egress files. Release that edge only if an existing trusted reader of committed grants passes this order's two-grant close and lapse proof on both routes. V-16a, V-16v, V-17a, V-17e, V-17b, V-17d, V-13b, V-13d, V-18p, V-22, V-23L, V-23. Require V-35g for the rehearsal and V-16t if it changes these paths. Merge after V-20b and section 1's repository checkpoint | not started |
| V-25 | `github` reset; the name of its read front [default, set at the order] | Codex | S | V-06, V-12 | merged (#693) |
| V-26 | Provider kit, cut K. Identify each Instance by ID at start, inspection and stop. Split workload and server gate delivery for `start-instance.v1`, remove the provider launch's controller address and port the Docker skeleton. Correct PRV-009 status casing and prove controller installation of the Docker archive in a gated test (items 251, 267 and 271) | Codex | XL (2.5) [estimate] | V-08a, V-02, V-22a | merged (#724) |
| V-26kt | Shorten V-26 cut K's three provider inspection tests by splitting each set of 48 cases by transport group. Keep every case, assertion and timeout. Target under 60 seconds per test on the Mac (item 696). | Codex on the Mac | Unpriced | V-26 cut K. One commit on #730 before V-07b re-gates | merged (#732) |
| V-26s | File secrets, cut S. One `secrets-file` folder per Machine. Bind reads and atomic `set-secret.v1` writes to that folder, refuse read-only stores and fold SEC-022 into SEC-005 (items 72 and 267) | Codex | L (about 1.5) [estimate] | V-08a, V-02, V-22a. Independent of K | merged (#723) |
| V-26p | PRV-017. The controller fetches the archive through the package-source provider claiming its scheme, using `fetch-package.v1`. Check the digest and refuse fallback on a claimed scheme (item 267, V-26 D12 [default]) | Codex | M (about 1) [estimate] | V-26 cut K. Parallel with launch work and required before V-29 | not started; brief ready (item 491) |
| V-27 | Experiment 035's pre-registration: store recreations and the owner's minutes; after the new dogfood's own questions are answered | coordinator | S | V-01 | merged (#702) |
| V-35g | Guard the Codex login for the switch. Map the login client’s own report. Hold on unknowns and before exhaustion with a margin per role. Prove turns within included usage and holds under LGN-006, LGN-010 and IMP-013 (owner, 2026-12-16) | Codex | S (0.5) [estimate] | V-20a, V-08f, V-17b, V-20b, V-18w cut T. Before V-29 | not started; brief ready (item 492) |
| V-29 | **The switch sitting** (items 264 to 266, owner, 2026-12-14). Follow section 1. The owner enrolls root, keeps the codes offline, admits the guest, signs the live bundle and signs in afresh through Conduit after notice and the device-code check. Verify the expected model account. Run V-27's fetch-only trial, independent verification and escape test under the spending rule. Check V-35g on every live start. The owner keeps the trial's full JSON Lines export and its SHA-256 off the Mac (item 501) [default]. The owner keeps or defers remaining register rows by owing order. In preparation the coordinator sets `newPromisesOwed` to `refused` [default] | owner | — | Every switch input, excluding all beside and may-slip rows and every app order. Require V-14v, V-35g with a supported client report, V-24's scratch proof, the attended key check, section 1's repository checkpoint, device-code eligibility and the register checks (every promise has a case or row, none owed by a switch input) | not started; brief ready (item 487). Holds on V-35g (item 490) |
| V-34r | Research for V-34a: Claude Code's sign-in in a headless container with the code kept to the owner's screen; its refresh, in place or by rename; the hosts to allow and refuse; its telemetry switches; a version pin; a non-root user. Text, no slot. **Beside** | coordinator | S | — | done (item 411); its questions answered (item 485) |
| V-34a | `agent-claude-code` on V-20c's shared wrapper crate; a Claude Code layer on V-21's base image; its typed-code sign-in under V-07t: the owner types the browser-issued code privately back to the waiting CLI, and it never reaches an Agent. Pin the newest Claude Code release at dispatch. Report the personal-account result separately; managed seats wait for the Team-account rule (item 485). **Beside**: in the lowest ranks, pausing like the SQLite orders | Claude | M [estimate] | V-20c, V-21, V-34r, V-07t | not started; brief ready (item 487) |
| V-36x | **Beside**. Record D-45's timing exception, trace second-client admission and date the option in experiment 035 | Codex on Mac | S (0.5) · 0/2 | D-45 (owner, 2026-12-15), V-27, V-08c, V-08r, V-18a Part 1 | merged (#717) |
| V-36c | **Beside**. Stage 1. Rust views, CLI inventory and forms over V-18e's typed calls and operation descriptors | Codex | L (1.5) · 12/6 | Reviewed V-36x scope and V-18a Part 1 to start. Land after V-36x and V-18e with an external consumer check | merged (#727) |
| V-36u | **Beside**. Stage 1. Port reviewed layouts, generate read controls and harden Tauri 2 with separate permissions per window | Codex | XL (2) · 10/14 | V-36c, V-36x trace and review of the draft's fifth row (screenshots) | merged (#727) |
| V-36r | **Beside**. Stage 1. Admit the installed app independently. Refresh Dashboard, Fleet, filtered Records and authorized generated reads | Codex | L (1.5) · 4/14 withdrawn pending repricing | V-36u, V-08n's [invitation route](#second-client-admission) implemented by V-18a with V-18b's CLI command, merged V-18a and V-18e with their scratch join and V-18k provider | live admission held |
| V-36w | **Beside**. Stage 2. Generated ordinary writes, addressed calls, task status and recovery after a lost reply | Codex | L (1.5) · 12/6 | V-36r, V-18e. Compare with V-18b B1 before landing. Use V-18p and V-16v as their operations land | not started |
| V-36f | **Beside**. Stage 2. Fleet history and live follow with gap recovery. Keep Refresh | Codex | M (1) · 8/4 | V-36r. Agree on the reader at V-18f S1 and land after V-18f and its producers. Independent of V-36w and V-36a | not started |
| V-36a | **Beside**. Stage 3. Native review and one signed creation decision for the entire bundle | Codex | XL (2.5) · 6/24 | V-36r, V-36w, V-18p, V-18k through V-18e, V-18sc and V-18b B1 parity. No feed dependency | not started |
| V-36q | **Beside**. Qualify one installed Mac candidate and record the eligible subset and fallback privately. Reserve two of six steps for final comparison and the owner check | Claude or Codex on Mac [default] | S (0.5) · 0/6 | V-36x, V-36r and only the selected landed features. Check against the final trial binaries and dated method | not started |
| V-36a-b | **Beside**. Stage 3. Remaining B1 answers, task handoff, Machine, Instance, sign-in and confirmer paths | Codex until Claude 2 signs in | XL (2.5) · 8/22 | V-36a, V-18b, V-18b-b, V-13d, V-16v, V-17d, V-18sc. Recheck V-18i for lifecycle operations | not started |
| V-36a-c | **Beside**. Stage 3. Documents, packages, private writes and CLI coverage | Codex until Claude 2 signs in | XL (2.5) · 10/20 | V-36a, V-18b-c, V-18p, V-26s, V-18sc and V-19's service contract. Coordinate shared work with V-36a-b | not started |

**First table at #722.** Count V-01a and V-01b together and keep each other ID separate.
Of 98 orders, 46 have merged, V-34r is done without a landing and 51 remain open. Of those,
34 lead to or include V-29 (31 builds, two text orders and the sitting), six may slip and 11
run beside the inputs. V-02c follows V-29 (item 489). V-18a remains open after Part 1.
V-15 and V-19 yield their Rust slots to switch inputs.
V-30 runs first through Conduit. Resume unfinished product work after V-30.
V-36q can qualify use in 035 only before live setup.

**App allowances** [estimate]. Each of the ten beside rows from V-36x through V-36a-c
has its own release and State. Sizes give order-days and PC/Mac steps including reads,
fixes and gate. Assuming reusable layouts and a supported invitation route, the first
eight through V-36q total 11 order-days and 52 + 76 = 128 steps. A reader through
V-36q alone takes 26 + 42 = 68. The two remaining parity cuts bring the whole family
to 16 order-days and 70 + 118 = 188 steps. Add 12 steps if layouts need rebuilding.
Reprice a changed candidate. These estimates include one qualification only.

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
Reprice V-36r against that route and prove it end to end on scratch before live
app admission. A seeded fixture, recovery, another founding client or a borrowed
identity cannot clear the hold. Independent Rust, UI and synthetic work can proceed.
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

| ID | What it does | Builder | Size | Depends on | State |
| --- | --- | --- | --- | --- | --- |
| V-39 | The cases still owed for behavior already built (the register's rows that name it), and the promise text trim; split by promise family after the switch ("Add V-39 now", owner, 2026-12-13) | Codex | about 16 to 30 order-days in all, split [estimate] | V-29 | not started; brief ready (item 492) |
| V-30 | `tracker` and `linear` reset; the first order through the dogfood, which ends phase 0 | Codex | M | V-29 | not started; brief ready (item 491) |
| V-02c | One rename for the sign-in, model-account, sign-out, guard, setup and retire callbacks (item 179, owner, 2026-12-13). Give the implementation protocol and client API distinct ID prefixes. Keep Interface as the family name (item 231, owner, 2026-12-14). Run V-02's rename program with a reviewed map over prose, keys and contracts such as `sign-in-callback.v1`, with a dry run, rebuilt archives, parity and inverse checks. The program also rewrites V-02b's files | Codex | L to XL (about 2.5, item 245) [estimate] | V-29 ("V-02b at switch, V-02c after V-29", owner, 2026-12-16). Through the dogfood right after V-30 [default] | not started |
| V-30f | Build Fleet lifecycle, delegated rights and signed roles, including narrowing and compromise. A Fleet's Hook has one checked declaration, fires under its own Conduit and records the cause and budget. Project questions block only dependent work or record a strikable default. Bind grouped answers and resume within budget (items 173, 174, 177, 179, 231, 239, 240, 260 and 267) | Codex | XL (2.5) [estimate] | V-08f, V-29. Coordinate common bounds with V-35 and V-35s | not started |
| V-08g | Spec, the client contract for outside clients (item 310). Give `record.v1` data members to the facts REC-002, CNF-017 and PRP-009 require, starting from the members V-18a and V-18p add, and keep grant provenance out of records (ACC-044, PRP-007). Specify how an Interface without `management` learns its own Conduits' local names, designed with V-37a's grant picker (ACC-033, IFC-064, OPS-036). Add a typed export query with time bounds, resume and REC-006 gap markers, and publish the feed, task and problem encodings that V-18a, V-18e and V-18f document as defaults. Add a recomputable term set or a per-Type read check only if V-36 proves one necessary | Codex | M to L (about 1.5) [estimate] | V-29, V-18a, V-18p, V-18f. Before V-18d, V-36, and the general route discovery and time-bounded Records that V-36r defers | not started |
| V-18r | Records integrity. Make record rows write-once, with a Merkle log, signed checkpoints and the Mac client cosigning each checkpoint. Add `conduit records verify` and `conduit records follow`. Keep records until root purges. Allow erasure only through a time covered by a verified off-Pi archive. Make `purge.v1` an erasing commit that also clears the contents of answered or expired pending actions, their evidence and retained outputs. Keep IDs, state and hashes. After the move the Mac's root client pulls new records whenever awake and verifies every pull, in addition to the daily store copy (items 226, 493 and 501, owner, 2026-12-16) | Claude for spec text, Codex for implementation [default] | M to L (1 to 1.5) [estimate] | V-29, V-18f, V-08g. From 12-31, before Move | not started |
| V-18r-l | Set the record level for Agent communication per Fleet. Keep metadata by default, optionally adding inputs or both inputs and outputs. Always filter secrets under REC-008 (item 501, owner, 2026-12-16) | Codex [default] | S (0.5) [estimate] | V-29, V-18f. From 12-31, independently alongside V-18r. Move need not wait for this order | not started |
| V-43 | An alerting package evaluates the existing `when:` and `rate:` expressions over the record feed. The app notifies (item 501, owner, 2026-12-16) | Codex [default] | M (1) [estimate] | V-29, V-18f, V-31b. From 12-31. Coordinate notifications with V-36 | not started |
| V-14c | A Machine as a Conduit consumer. Check eligible endpoints and combined names, publish only to eligible Instances and record the supplying grant and sender. Prove CON-027, CON-035, OBJ-013 and the multi-sender part of ACC-038 (item 216, owner, 2026-12-14) | Codex | M (about 1) [estimate] | V-29, V-14l, V-14m | not started; brief ready (item 492) |
| V-14t | Spec and build the fifth protocol, `tls`. The enforcer opens mutual TLS to a declared Resource port with a per-Conduit certificate from Conduit's CA. Record the connection and cut it on close or lapse. Cover the machine role, proxy and client route (item 500, owner, 2026-12-16) | Codex [default] | XL (2.5) [estimate] | V-30, V-23, V-14l. Network extends it across Machines | not started |
| V-22s | Run server Resources on the Docker provider for V-41 and V-42 [default] | Codex [default] | M (1) [estimate] | V-30, V-22. Parallel with V-14t | not started |
| V-41 | The PostgreSQL package. Run `postgres.v1` as a Resource with its own volume. Use PostgreSQL `cert` authentication over V-14t's Conduit, with no stored password. Only signed purge erases the data (items 490, 499 and 500, owner, 2026-12-16) | Codex [default] | L (1.5) [estimate] | V-30, V-14t, V-22s, V-16t. Before Move | not started |
| V-42 | The Temporal package. Run `temporal-server.v1` as a Resource backed by V-41 over `tls`. Set up the schema and namespace. Check per-Conduit client certificates against Conduit's CA, with no stored passwords. The coordinator uses the Temporal CLI through root's Conduit and the owner uses records and the app. No Temporal Web UI (items 499 and 500, owner, 2026-12-16) | Codex [default] | L (1.5) [estimate] | V-30, V-14t, V-41. Before Move | not started |
| V-18w-t | The Temporal worker wraps V-18w-w's Activities as the admitted dispatch client. Keep Conduit's records authoritative and use the feed for wakes (item 499) [default] | Codex [default] | L (1.5) [estimate] | V-18w-w, V-18f, V-42. Before Move | not started |
| P-GW | The gateway probe: the loopback half on the agreed terms; the client half in containers | coordinator | S | — | not started |
| V-31a | Pin agentgateway, one per Instance, with its `ExtMcp` hook aimed at the shared server gate. Hide unlisted tools and refuse calls to them by name. Fix `reject_diagnostics` in the controller's `requests.rs:843–849`. Choose the error envelope by whether the tool is presented. The current code uses the rule ID (item 268 [default]) | Codex | M | V-30, P-GW | not started |
| V-31g | **The server gate fixed**. Keep one session per server Instance and pass MCP 2026-07-28. One crate and suite cover the library and program. The gateway package ships the program for any Machine provider to run beside the server Instance by default (owner, 2026-12-12). In the controller's `requests.rs`, restore the missing IFC-010 diagnostic for plain reads where `complete_call` sets `rule = None` (`requests.rs:2779–2783`). In `dispatch_intent` (1002–1045) send IFC-007's `invocation` and `caller` in `_meta` for plain `attributed` operations (DEC-067, item 268 [default]) | Codex | M, may run L | V-30, P-GW | not started |
| V-31h | The gateway's guard, where the server gate meets the server: sampling and roots refused, older sessions' elicitations declined, each explicit and recorded | Codex | S | V-31g | not started |
| V-31b | Limits. Evaluate live `when:` conditions and `rate:` windows. The controller allocates quota slices across Machines, with Hook budgets and the usage guard joining at V-35 and V-35s (item 216, owner, 2026-12-14). Hold elicitations for the owner's app and return its answers (`input_required` on 2026-07-28 sessions), enforce `elicitation: agent`'s safety rule and record before passing | Codex | L, may run XL | V-31a, V-14l | not started |
| V-31s | A stdio bridge for Codex workers; `MCP_PROTOCOL_NEGOTIATION=auto` for Claude Code Agents [default] | Codex | S | V-31g; the clients' container runs | not started |
| V-33m | `secrets-github-app` cut 1. Adopt GitHub Apps for all repository access. The store holds the App key as a secret, signs a JWT and mints a one-hour installation token for one repository and one permission. Mint a fresh token hourly for V-17e to apply (item 493). One App per authority level, read-only first and a separate write App when V-23b or V-33 needs it (D-54, D-55, items 499 and 500, owner, 2026-12-16). Section 6 sets the cutover | Codex [default] | M to L (1 to 1.5) [estimate] | V-29, V-26s, V-17a, V-17e, V-18b-c. Use a spare slot after the switch, otherwise right after V-30 | not started |
| V-23b | After the fetch-only trial, enforce the one-branch limit before any worker push (item 264, owner, 2026-12-14). Have the git gateway read every ref update, refuse unreadable pushes, refs outside `refs/heads/` and updates failing `push`'s `when:`. Record each update with its Instance (PROTO-013). Workers push to the main repository. Before forwarding each push, quarantine its pack and check commit identity, private values and gitleaks. Refuse a failed scan. Use the write App (items 493 and 500, owner, 2026-12-16) | Claude | XL (2 to 2.5 including L for the scan) [estimate] | V-23g, V-23, V-29, V-33m and the write App. Before a second team | not started |
| V-32 | The merge gate as a Resource on `mac-docker`, and a darwin merge gate | Codex | M | V-29 | not started |
| V-33 | `github`'s server Type. Merge through root's Conduit with a one-hour token from the separate write App (D-55, item 500, owner, 2026-12-16) | Codex | M | V-25, V-30, V-17c, V-33m and the write App | not started; brief ready (item 492) |
| V-34b | The Claude Code reader as a container Agent under the controller | Codex | M [estimate] | V-29, V-34a | not started; brief ready (item 492) |
| V-35 | The full usage guard reset after V-35g's Codex minimum. Rebuild the fixtures. Apply section 1's separate holds for ordinary turns and Hooks (item 265, owner, 2026-12-14) | Codex | M | V-29, V-35g, V-34a, V-18b-b, V-18b-c | not started |
| V-35s | Spec, beside V-35. Amend D-42, D-43, LGN-006, LGN-010 and PND-002 together. Apply the D-66 exception for Hook firings and assignment turns (CON-038 to CON-041, items 174 and 181 to 186). Cover checks per model account, suspension of new Hook starts, the margin measured per role before paid usage, token reporting and item 265's signed spending approval (owner, 2026-12-14) | Claude | M [estimate] | V-29 | not started |
| V-18c | The `conduit-cli` crate and the rest of the commands, including dedicated `tools`, `value list` and `value unset` verbs available through `call` in the seed (V-18b review, item 267 [default]) | Claude 2 | M | V-29, V-18b-b, V-18b-c | not started |
| V-18h | Confirmers, the rest of v0: security keys over CTAP2; later devices approved from an enrolled one; cross-device approval with the controller's text and a number match | Claude 2; its native steps by a Claude subagent [default] | L [estimate] | V-18a, V-29 | not started |
| V-18d | A read-only Interface for a contributor's trial: status, records and pending actions, never root; after mutual TLS for remote clients | Codex | M | V-18a, V-08g, Network | not started |
| V-36m | Measure the same native review scenario in Tauri 2 and GPUI before choosing the full app's shell [default] | Codex | S | V-29. Schedule after V-30 | not started |
| V-36 | **Full app integration**. Finish CLI coverage, Metrics and Environment, tray, notifications, release signing, bundle and distribution. Keep the Rust core, per-window permissions and native review (D-74). Coordinate one-click native ask grants with V-37a and editing with V-37b. Notify on a fixed list of record kinds until V-43 supplies alerts (item 501) | Claude 2 with a Claude subagent for native steps [default] | Reprice remaining work after crediting completed cuts once | V-08g, V-18c, V-18f, V-36m. Integrate the delivered app cuts before Linear | not started |
| V-36t | Produce live partial turn text and show it to authorized app readers (item 266, owner, 2026-12-14) | Claude 2 [default] | M (1) [estimate] | V-29, V-18f. Separate from V-36f's Fleet follow | not started |
| V-13c | Machines III: discoveries, Machine retirement, `machine lost` | Codex | M | V-29 | not started |
| V-16n | Native objects declared: `unsupervised: true` in an Agent's or Resource's document, a person-only act confirmed by a confirmer key per object, confirmed again when its access grows; `isolation: none` only on computer Machines | Codex | M | V-13, V-16a | not started |
| V-17c | Own-secret delivery by launch message onto tmpfs into a Resource's own Instance (SEC-025 and SEC-010's own-launch clause). It ends V-16a A's SEC-025 refusal, which `github` and `linear` meet (item 326) | Codex | M | V-29 | not started; brief ready (item 492) |
| V-09 | The core package's index, README and examples | either | S | V-29 | not started |
| V-10 | The cloud's language (`cloud`, `quota`, `vm` guests); devices, cordon and drain, in words | either | M | V-29 | not started |
| V-26b | `secrets-1password`: Rust running `op` with a cleared environment; one `op://` reference | Codex | M | V-26s, V-29 | not started |
| V-37a | Asks and expiry | Codex | L | V-29 | not started |
| V-37b | Plan and apply as an Interface package, with the rules deleted now restored | Codex | XL | V-18c | not started |
| V-37c | Conformance's provider tier with real Docker, opt-in | Claude | M | V-22 | not started |
| V-37d | `model-check` adapted | Codex | M | V-15 | not started |
| V-37e | The retired-words sweep | Codex | S | V-30 | not started |
| V-37f | The rest of the fast merge gate. **May slip** | Codex | M | V-30 | not started |
| V-40 | Versioning from v0's release. Ship a compatibility record and checker with each release. `conduit upgrade check` shows what an update leaves behind. Check package host ranges, contract and interface revisions, store and role state markers and `role-wire/N` generations. Update the controller first and serve the current and previous generations (item 244, owner, 2026-12-14) | Codex | M | V-29 | not started |
| V-02n | The durable namespace. Apply the owner's registered domain with `tools/set_names.py`. Derive the document version, core address and metadata prefix in `spec/names.yaml` from that domain independently of hosting. Preview first, check fixtures, rebuild pinned archives and exercise old inputs (items 313 and 492). Fold it into V-02c's run if registered by dispatch [default] | Codex | M (about 1) [estimate] | The registered domain (section 6) and V-02c or its joint run. Before V-38 and v0's first tag | not started |
| V-19p | Relocatable installation and D-54's replaceable gateway, egress and docker bundle, with `secrets-file` beside `conduitd` on Unix. Build once per platform with provenance, check the pinned digest on each Machine and test on a clean Machine (item 219, owner, 2026-12-14) | Codex | M allowance [default], pending a packaging estimate | V-29, V-26, V-26s, V-22, V-23, V-31a, V-31g | not started |
| Linear | Linear in use through Conduit | Codex | M | V-30, V-31a, V-17c, V-36 | not started |
| Network | **The network stage**, about 12 orders. Controller TLS and CA. Remote clients pin the controller and prove possession of a device-bound credential with mutual TLS or a proof-of-possession token (item 245, owner, 2026-12-14). Network must provide mutual TLS for V-18d's read-only contributor trial (D-45, item 77, owner, 2026-12-12). Standalone machine role (`role: machine`), records kept while disconnected [default] and partition simulation covering close, lapse and renewal (MCH-031 to MCH-035, item 216). Join and admit (`conduit machine token`, `conduitd machine join`, `conduit machine admit`) with an SSH install route, `secrets-keychain` on macOS, trust-domain checks and export and import with a cross-store move test. Cross-Machine typed-code entry, for a code typed on one Machine for a CLI waiting on another (item 485). Until Network proves private delivery, typed codes travel only from the Mac client to `mac-docker` (owner, 2026-12-16). Extend V-14t's `tls` to declared Resource ports on other Machines (item 500, owner, 2026-12-16) | Codex | about 15 order-days with the move [estimate] | V-29, V-14l, V-14t for cross-Machine `tls` | not started |
| Move | **The move to the Pi**: `conduitd export` on the Mac, `conduitd import` on the Pi; the epoch raised at the Pi's first start. Start the verified Mac pulls alongside the daily store copy (item 501) | owner, coordinator | inside the network stage's estimate | Network, V-18r, V-41, V-42, V-18w-t and V-34b, since only the coordinator may stay uncontained ("Count it as a worker", owner, 2026-12-13) | not started |
| V-38a | v0's gate, items 1 and 3: the scenario texts rewritten for Machines and Instances and run end to end, the first two with real Claude Code and Codex Agents [default] | coordinator, Codex | L [estimate] | V-31b, V-37a, V-37b, the network stage | not started |
| V-38b | v0's gate, item 2: a second implementation, on a different existing tool, for each provider contract that has only one; which contracts and tools is set at the order [default] | Codex | about 3 order-days [estimate] | V-29 | not started |
| V-38c | v0's gate, item 5: the authoring measurements against their baseline | coordinator | S | V-37b | not started |
| V-38 | **v0's gate**: the seven items run, and their records kept [default]; the register of promises with no case empty ("Owed by later orders only", owner, 2026-12-13) | coordinator | S | all above | not started |

Every order marked **may slip** in the first table finishes before V-38.

## 3. The critical path

**V-26 (K) → V-22 → V-23 (P) → V-17e → V-24** sets the pace. V-16a cut A
feeds both P and the parallel **V-17a → V-17e** work. V-23L must land before P's
Docker window. These are merge dependencies. V-22 and P start earlier (items 504 to 507).

**Target K on 12-17** [estimate]. That is the weakest assumption behind a V-24 start
between **12-26 18:00 and 12-27 18:00 PST**. It also takes enough build and review
capacity for the parallel work. K's outer checkpoint at step 70 (12-20 noon) is too
late for this forecast. Review the booking then against actual landings. Allow one
landing per step and finish each Docker proof before its gate.

| Line [estimate] | V-24 starts | V-24 lands | Earliest register clearance | Sitting |
| --- | --- | --- | --- | --- |
| Forecast | 145 to 157 | 175 to 187 | 177 to 189 | 12-31 booked |
| Latest for booking | 164 (12-28 08:00) | 194 | 196 | 12-31 |
| Latest for fallback | 188 (12-30 08:00) | 218 | 220 | 01-02 |

Section 1's clock includes 12-24 and 12-25. V-24 takes 30 steps. Allow two register
checks after the last switch input. The forecast leaves 7 to 19 steps before the
booking cutoff. All ten app orders, including qualification, stay outside the chain.

- **Containers.** V-21's approved image passed in Docker window 7. V-22 is stacked
  on K's #721 rebase. Build the portable parts now and report the Docker checks before
  the window. Land after K and V-21b. Use the next Mac Docker Desktop window for
  V-23L's UDP probe. Implementation waits for a pass.
- **Placement and egress.** V-14l lands after V-14m. V-14l, P and V-24 agree the
  lease-file publisher contract before P's proxy work. V-14l's per-grant view lets
  V-24 fence the last send and prove close and lapse. With V-23g merged (#722),
  build P on the agreed interfaces. V-23L lands after V-23g and V-14l. P integrates
  it, proves both routes in its window and merges after V-22 and V-16a A. V-14v
  runs in parallel and lands before V-29.
- **Secrets.** K and the certificate check precede A's merge. V-26s supplies secret
  writes and V-17a's read path. Allow 24 steps from A for V-17a and 18 more for
  V-17e. V-17e uses the agreed gateway contract and merges after P. V-24 needs both.
- **Login and inventory.** V-17b runs beside V-20b (item 489). V-17k follows V-20b
  and can overlap V-17b. Both join V-16a A, V-07t and the signed client route at
  V-17d. Allow 30 steps from the last input. V-16v and V-16t each need 18 steps.
  If A lands at 98 and other inputs are ready, the first available landings are
  116 and 117 respectively, and 128 for V-17d. V-17b, V-20b and V-18w release
  V-35g. Allow six steps for the guard before V-24 rehearses both roles.
- **Clients.** V-18a Part 1 supplies wire examples. Require the rest and V-18e's joint
  scratch proof. V-18a feeds V-13d and, with V-08p, V-13s and V-14m, V-18p.
  Proposals feed V-18i and CLI B1. V-18sc follows V-08r and V-18e. Keep the attended
  signer check before B1. Check V-13d and V-16v before B1 merges. B2 needs B1 and
  the Machine, Instance and sign-in operations. B3 can build in parallel with B2.
  V-08f and V-14 release V-18w. V-18w-w joins it to the client and proposal work.
  V-02b, V-26p, V-18f, V-18w-w and all three CLI cuts must land before the register
  checks even with no app.
- **What moves the date.** The sitting waits for the last input. A delayed owner check,
  PC pause, shared usage hold, a longer Docker window, a late token, more gate waits or
  a late audit can consume the margin. Finishing V-16a without the launch reserve saves
  up to six steps. Tell the owner when the last input lands (item 101).
- **After the switch**, Network leads to the move and v0's gate. P-GW → V-31a → V-31b
  and V-31g → V-31h build the gateway. V-30 goes first through Conduit, then V-02c's
  rename (item 489). After V-30, V-14t and V-22s release V-41 → V-42 → V-18w-t.
  That chain and V-18r must finish before Move. V-18r-l runs independently.
  V-08g, V-18c, V-18f and V-36m precede full app integration (V-36), which Linear needs.

## 4. The hand-step ledger

Each step is done by hand until the order named retires it.

| Hand step | Who | Retired by |
| --- | --- | --- |
| Starting each order: a direct Codex session or a Claude subagent in a fresh clone | coordinator | V-29 (worker Instances); for good at V-30 |
| Committing each order since Codex's sandbox keeps git read-only | coordinator | V-30 (the worker commits) |
| Pushing branches to the main repository after gitleaks | clerk | V-23b with V-33m and the write App |
| Rotating the read-only repository token through `conduit secret set` if needed (section 6) | owner | V-33m's first live cutover |
| Keeping the trial's JSON Lines export and SHA-256 off the Mac [default] | owner | Once at V-29. V-18r supplies verified pulls after Move |
| The blind code read, by a second Codex session on another computer (item 275) | coordinator | V-30 (the verifier Instance) |
| The blind text read, by a Claude session | coordinator | V-34b (the Claude Code reader) |
| Running the merge gate in its fixed clone; the merge gate's cache job: not kept (V-28 builds incrementally; sccache stays out of the gate) | coordinator | V-32 |
| Work built under any added login: a text read of its build scripts, proc macros, tests and Cargo changes, then its first build in a throwaway container with no network and no login, before anything of it runs natively [default] | coordinator | V-32 |
| Merging after the merge gate: squash, pull request, the check that `main` is the gated base plus the squash | coordinator | V-33 |
| Measuring the Mac alone for one day and reporting builds, merges and gate readings (item 63, section 2) | coordinator | Once after V-28, on delivery of the report |
| Measuring build computers, returning PC work to the Mac before pauses, checking connectivity on resume and re-estimating daily (items 248, 275 and 276) | coordinator | V-29 |
| Setting up and measuring the approved AWS build box, signing in by device code, watching usage and cost, signing out, revoking access and releasing it (item 505) | owner, coordinator | At release, with no fixed date |
| Probing UDP from the proxy to a machine role port in the next Mac Docker Desktop window | coordinator | V-23L, before implementation |
| Order state kept by hand in this file | coordinator | Linear in use through Conduit after full V-36 |
| Rootless Docker setup on the PC (items 281 and 282) | owner, coordinator | Once on 12-15, after the test and its record |
| Mac Docker windows. Start and quit Docker Desktop around image builds and real-Docker tests. Allow at most two Cargo sessions, holding a third at its next Cargo call [default]. Keep the merge gate outside the window | coordinator | V-29 (`mac-docker` stays up after real admission) |
| The walking skeleton's real-Docker test, run in a window | coordinator | V-24 |
| Attended Mac signer check on a disposable installation (item 266) | owner | After V-18sc, before V-18b B1. Independent of the app |
| Check the selected installed app separately and record its eligible actions privately | owner, coordinator | V-36q for that candidate only. Omit for a CLI-only sitting |
| Starting `conduitd` | coordinator | V-19 once installed and observed at login, at or after V-29 with V-16a's start evidence (item 219) |
| Keeping the Mac awake with `caffeinate` while work runs, stopped when the work stops ("Yes, while work runs", owner, 2026-12-13) | coordinator | V-19 once the coordinator's work runs as Agent turns through V-29 and V-30 (item 192) [default] |
| Phase 0's hand steps run by the coordinator's own scripts, outside the repository | coordinator | allowed until the switch (owner, 2026-12-11); after it typed by hand [default], each until its order here |
| Person-only acts in tests, under the owner's narrowed testing exception ("Narrow it", owner, 2026-12-13): before the switch the coordinator works only in test systems; in the owner's real system a typed `y` covers only test values and test secrets; real admissions and sign-ins stay the owner's | coordinator | V-18a and V-18k for real acts; the exception ends when the owner withdraws it |
| Cleaning the test folders a full run leaks | coordinator | V-37f |
| Claude 2's orders built by Codex until an isolated Team-account seat signs in by V-34a's container route | coordinator | V-34a and section 1's Team-account rule |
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
   - Agents in a cloud account the owner does not control are decided at that stage. They need a
     peer, or the rule that Machines are ones the owner controls revisited.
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
7. **The app's later stages:** a mobile client, Windows Hello [default], and other platforms.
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

- At one dedicated sitting the owner sets up the AWS build box (section 2), chooses
  and registers Conduit's domain and sets up the first GitHub App, for read-only
  access (items 500 and 508). Register the domain before v0's first tag. It costs
  a yearly fee and becomes public at the tag. V-02n applies it (items 313 and 492,
  owner, 2026-12-16). V-33m's build stays after the switch.
- Confirm readiness of the read-only repository token before merging V-23 cut P or
  V-24 and before V-29 begins. Section 1 gives the settled protection and fetch rules
  (item 264, owner, 2026-12-14). Keep the 01-07 expiry [default]. If V-33m has minted
  once by 01-02, replace the token with the read-only App on 01-04. Otherwise rotate it
  around 01-04 through `conduit secret set`, V-17e's first live rotation [default], and
  switch later. Set up the separate write App before V-23b or V-33 needs it (items 489,
  499 and 500).
- Audit the promises and compress promises and decisions to their salient points with the
  owner before setting V-02b's scope ("Let's audit now", owner, 2026-12-13). The sitting is
  held by 12-22 ("Hold the sitting by 12-22", owner, 2026-12-16).
- Arrange the attended Mac key check before V-18b and the switch sitting. Check that
  device-code sign-in is enabled before the live sign-in (items 265 and 266, owner,
  2026-12-14).
- Decide when Claude 2's isolated Team-account seats start (item 489).
