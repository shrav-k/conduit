# Conduit v0: the plan

As of Mon 2026-12-14. This file holds v0's plan and the roadmap after it. The decisions in force
are in `docs/decisions.md` (cited here as D-NN); the spec alone binds behavior. The owner's words
are cited by date, as "(owner, 2026-12-12)". [default] marks a coordinator's proposal that the
owner may strike. [reading] marks the coordinator's reading of the owner's words. [estimate] marks a
size or a date from this plan's own model.

Sizes: S, M, L and XL are about 200 to 350, 300 to 600, 550 to 900 and over 900 new or changed
lines, tests included. They count as 0.5, 1, 1.5 and 2.5 **order-days**. An order-day is one
working day of one order's progress: build, reads, fix, gate and merge.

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
  - One Conduit kind gives all access and names one protocol: mcp, filesystem, git or whole-host
    http.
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
  - The client API. A person-only act is confirmed with a confirmer key, from any device that runs
    a Conduit client: device keys and security keys in v0 (owner, 2026-12-12).
  - Asks and expiry.
  - Plan and apply, restored as an Interface package.
- **The first isolated Machine.** Docker Desktop's VM is `mac-docker`, a guest of the Mac with
  `isolation: container`.
  - Each Instance has its own egress proxy (Envoy).
  - Each model account has one login volume per Machine, signed in by device code through Conduit.
  - Each Instance shows isolated, shared or native.
- **MCP.** agentgateway, with the gateway's guard (Conduit's own small piece at the server gate),
  as a stopgap: "we should eventually build our own, this is a stopgap" (owner, 2026-12-12).
  Elicitations go to the owner's app.
- **Secrets.** `secrets-file` (bundled with conduitd), `secrets-keychain` (on macOS, once its
  program has a stable code signature) and `secrets-1password`. Values and secrets stay two kinds.
- **Clients.**
  - The CLI.
  - The client crate `conduit-client`.
  - The change feed.
  - Conduit's app: a Rust core, then a hardened Tauri 2 shell.
  - A read-only Interface for a contributor's trial on the owner's controller.
- **The network and the move.**
  - The controller's own TLS and certificate authority.
  - Mutual TLS for remote clients.
  - Join and admit.
  - v0 ends with the controller moved to the Pi with its store ("Inside v0", owner, 2026-12-11).

V-35s will amend D-66 to bring the cap on turns per Conduit into v0 (item 181, owner, 2026-12-13).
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

The logins are signed in by device code through Conduit's own sign-in route ("Device code via
Conduit", owner, 2026-12-12). The Claude Code reader follows after the switch (V-34b). Its
container sign-in route is researched before the switch (V-34r) and built beside the switch inputs
(V-34a) ("Split it", owner, 2026-12-13). At the sitting the owner enrolls the first confirmer at
`conduitd controller init`, and the recovery codes are printed once and kept offline (D-73).

No second Codex login is added for now: V-20b's first run puts the owner's everyday Codex account
in a container [default]. The second Claude account signs in only by V-34a's container route,
about the sitting ("Wait for its container route", owner, 2026-12-13). Team accounts come after
the switch's escape test, with V-30, V-32 and V-35 merged and the push route settled ("After the
escape test", owner, 2026-12-13): about 01-04 to 01-09 at the plan's rates [estimate].

The change feed is a switch input: "We should build it before the switch" (owner, 2026-12-12).

The store at the switch is SQLite: its wiring merged and passed the merge gate before its
cut-off (V-11s-b, section 2), as asked ("Yes, but SQLite default at the switch", owner,
2026-12-11).

The sitting is booked for **Thu 12-31, with Sat 01-02 as the fallback** (owner, 2026-12-11). Thu
12-31 is the deadline: when the last input merges, the coordinator tells the owner, and the
sitting moves earlier, to the owner's next free slot ("As soon as ready", owner, 2026-12-13). The
dates are re-run on the measured pace after the first six merges after V-02 [default].

At the switch, every accepted item not yet built is listed for the owner to defer or keep, and each
deferral gets its own entry in the decision log (D-02). The register of promises with no case
holds no row owed by a switch input, and the owner keeps or defers its other rows one owing order
at a time ("Owed by later orders only", owner, 2026-12-13). Two points of the old log wait for the
new dogfood's design: DEC-058's scrubbing of records and DEC-179's rule on billed credits.

The switch cannot show:
- an order merged through the dogfood (V-30 is the first);
- MCP calls out of an Instance;
- limits;
- the merge gate and the merge through Conduit;
- the Claude reader, the usage guard or the app;
- asks, plan and apply, or discoveries;
- the network stage or the Pi.

### The dates

The model is a list scheduler over section 2's graph as of Sun 12-13, with V-02 merged that day,
in steps of a twelfth of a day [estimate]:
- **Rates:** one rate per size (above), at the size a written brief gives; work every day except
  12-24 and 12-25.
- **No date limits** ("I care about deadlines not floors", owner, 2026-12-13): an order starts
  when its dependencies have merged and the Mac has room.
- **The Mac:** at most three cargo sessions at once (a builder's build, a read's build, a merge
  gate), four once a measured day shows room (section 2). Two while Docker runs. In the planned
  case, the model's stand-in for Docker "as needed" (section 2), Docker runs in the afternoons of
  the days a Docker order is under way, and a cargo session past two waits at its next cargo call.
  The planned case lets a merge gate run inside a window; keeping it out, as section 2 sets, adds
  about 0.1 day to the planned case and up to 1.1 days to B at four Rust (sensitivities). One merge gate at a time, beside at most two other cargo
  sessions. A text order is a cargo session for its last two steps: its one build and conformance
  run, then the merge gate.
- **Ranks:** containerization first: V-20a, V-20b and V-21, with the orders they wait on (V-03a,
  V-04, V-05 and V-07) ("Prioritize containerization", owner, 2026-12-13); then the other switch
  inputs; then the other orders that may slip or run beside (V-03, V-03b, V-06p, V-07b and V-20c);
  then the SQLite orders and V-34a; then V-15 and V-19. The last two ranks pause rather than hold a
  slot. Inside a rank, the longest tail goes first, and a running order is never displaced.
- **The sitting:** the day after the last input.
- **Containerization merged:** the later merge of V-20b and V-21. From then a Codex login can run
  in a container on its own login volume. The owner's next session at a terminal, for the device
  code, comes after it and is not modeled.
- **Owner-held inputs:** V-27 after the new dogfood's own questions; V-23 and V-24 merge after the
  ruleset and the repository-scoped token; V-02b after the promise audit with the owner, which the
  model takes as done before V-02b starts.
- **Ranges:** 120 to 150 paired runs, each order 0.85 to 1.15 times its size; medians with the
  10th to 90th percentile.
- **The model also counts:** V-11 at 2.5; V-12 at 2.0 with V-12p, and V-12r; V-20a at 2.0, and
  V-20c; V-03a at 1.5 with the register; V-04, V-07 and V-22a at 1.5; V-13b and V-17b at 1.5 each
  (M plus half a day to rebase); V-03t at S, not its brief's M, as it is off the path; V-24
  merging after V-20b; no limit on how many orders one builder carries at once (a sensitivity
  below).

| Case | Sitting, median (10th to 90th) | By Thu 12-31 | Containerization merged |
| --- | --- | --- | --- |
| **Planned** (W): Docker in afternoon windows, two cargo sessions in them, 3 Rust | Fri 01-01 (01-01 to 01-01) | 6% | Sun 12-20 |
| W at 4 Rust, once a measured day shows room | **Thu 12-31** (12-30 to 12-31) | 95% | Sun 12-20 |
| W, two sessions kept by hand (a window opens only when at most one other cargo session runs): 3 / 4 / 5 Rust | 01-03 / 01-02 / 01-01 | 0% / 1% / 40% | Mon 12-21 |
| B: two cargo sessions whenever a Docker order runs: 3 / 4 Rust | Mon 01-04 / Sun 01-03 | 0% | Mon 12-21 |
| Every order 1.3 times as long: W 3 / W 4 / B 3 / B 4 | 01-05 / 01-04 / 01-10 / 01-07 | 0% | 12-22 to 12-26 |
| Orders half as long (the pace of 12-13), the ruleset and token and the dogfood's questions answered by 12-15: W 3 / B 3 | 12-23 / 12-26 | 100% | Thu 12-17 |
| The same, the ruleset and token at 12-26 | 12-29 / 12-29 | 100% | Thu 12-17 |
| Orders a third as long, W 3: the ruleset and token by 12-15 / at 12-26 | 12-20 / 12-28 | 100% | Wed 12-16 |
| No capacity limit at all (the core stack alone) | Tue 12-29 | 100% | Sat 12-19 |

- **Planned: Fri 01-01 at three Rust; Thu 12-31, the booked day, at four**, once a measured day
  shows the Mac has room. B (two cargo sessions whenever a Docker order runs) gives Sun 01-03 to
  Mon 01-04. Orders 1.3 times as long give 01-04 to 01-10.
- **Containerization** merges about Sun 12-20 in the planned case, and about Thu 12-17 at the pace
  of 12-13.
- **At the pace measured on 12-13 (orders a third to half as long as planned) the sitting is about
  12-20 to 12-26**, and the owner's answers set it: the ruleset and token held to 12-26 move it to
  12-28 or 12-29. They are settled this week (section 6).
- **These dates start from V-02's merge on Sun 12-13.**
- **Sensitivities** [estimate], each one change; the sittings are for W 3 / W 4 / B 3 / B 4 Rust.
  Dates are one run each; shifts in days are means of paired runs.

  | Change | Sittings |
  | --- | --- |
  | none | 01-01 / 12-31 / 01-04 / 01-03 |
  | V-12, V-20a and V-07 not split | 01-01 / 12-31 / 01-05 / 01-04; containerization 12-22 to 12-23 |
  | A text order a cargo session for its last three steps | 01-01 / 12-31 / 01-04 / 01-03 |
  | Text orders free (no build, no gate) | 12-31 / 12-30 / 01-03 / 01-02 |
  | The whole Docker branch ranked first | 01-01 / 12-31 / 01-03 / 01-02 |
  | V-34a a switch input, ranked with containerization | about a day later (+0.7 to +0.9 days); V-34a 12-22 |
  | The merge gate never in a Docker window | +0.1 / +0.1 / +0.2 / +1.1 days |
  | At most two orders per builder | +2.1 / +2.6 / +1.0 / +2.5 days |
  | Docker kept up all day from 12-21 | +2.6 / +2.6 / +1.2 / +1.8 days |

  - The window rule decides more than the slot count: at the plan's rates a fourth slot gains
    about a day in every case in the table, but only under the planned window rule does it reach
    the booked Thu 12-31.
- **SQLite at the switch.** Its wiring merged before its 12-28 cut-off, so the switch starts on
  SQLite (section 1).
- **Full v0** [estimate]. The hand count starts with 31 to 34 order-days in section 2's second
  table including the gateway, plus 15 for the network stage and move together and 5.5 for
  v0's gate. Allow up to 10 more for orders that slipped past the switch.
  - All eight orders marked **may slip** in the first table total 9.5 to 10 order-days.
    Six add 7 to 7.5 for Codex and two add 2.5 for Claude. V-13rc accounts for the range (M to L).
  - V-39 adds 16 to 30 order-days, split by family. The gate waits for the register to be empty.
  - The dates below leave V-39 aside, as do the Codex figures. From the planned 01-01 sitting,
    count one order-day per day on one Codex login, including V-38a in full. Other builders work
    alongside it and take the two orders open to either builder. Add half a day for V-38 after
    that work and round up to a whole day. The slower case multiplies the time by 1.5 before
    rounding. Team accounts from about 01-04 to 01-09 may bring the dates forward.

  | Orders that slip | Order-days without V-39 | With V-39 | Codex order-days | Finish at plan rates | Finish at 1.5 times the duration |
  | --- | --- | --- | --- | --- | --- |
  | None | 51.5 to 54.5 | 67.5 to 84.5 | 42 to 43.5 | 02-13 to 02-14 | 03-06 to 03-08 |
  | All eight | 61 to 64.5 | 77 to 94.5 | 49 to 51 | 02-20 to 02-22 | 03-17 to 03-20 |

## 2. The orders

**How orders are built until the switch** (phase 0):
- **Builders:** both Codex and Claude implement, "both all the time, maximize speed" (owner,
  2026-12-11). Who builds what is in the list below.
- **The Mac's limit:** "3 Rust + text freely" (owner, 2026-12-11), counted on cargo sessions: a
  builder's build, a read's build, a text order's one build and conformance run, and the merge
  gate [reading]. Work starts "as the Mac supports them" (owner, 2026-12-13): while the load is
  under about 18 (one and a half times its 12 cores), at least 8 GB is available and swap does not
  grow [reading]. The fourth slot opens once a measured day shows that room, one of the Mac's
  levers ("Yes, all four", owner, 2026-12-13). Every builder and read runs at
  `CARGO_BUILD_JOBS=4` [default]. One merge gate runs at a time, never beside more than two other
  cargo sessions, so its timings stay meaningful.
- **Docker windows** ("Yes, as needed", owner, 2026-12-13): Docker runs while a containerization
  order needs it and is quit when the window ends. Its settings never change, no login is ever
  mounted, every container, network and volume an order creates is removed, and at most two cargo
  sessions run while it runs. A session past two waits at its next cargo call [default]. The
  merge gate runs outside a window [default].
- **Ranks:** containerization first, V-20a, V-20b and V-21 with the orders they wait on
  ("Prioritize containerization", owner, 2026-12-13), then the other switch inputs by their
  longest path to the switch.
- **The Mac's other levers** ("Yes, all four", owner, 2026-12-13): the longest test is split if
  V-03a's merge gate shows it still dominates, and each brief's step order is checked before
  dispatch.
- **Promises without a case:** until the switch, a promise may land without a case if a row in the
  register (`conformance/owed/`) names the order that will give it one; from the switch, a new
  promise needs a case ("Tracked growth", owner, 2026-12-13).
- **Each order** is built, gated, reviewed and merged ("Build, gate, review, merge", owner,
  2026-12-13):
  - a fresh clone;
  - a blind read by a Codex session;
  - a blind Claude read if the order is text-facing;
  - one fix turn;
  - the merge gate on the Mac;
  - one merge at a time, once the merge gate passes and the reads find no blocking issue.
- **Choices:** an implementation-level choice takes the recommended default, tagged [default] for
  the owner to strike. Anything about direction, scope, money, accounts or publication waits for
  the owner, and its track pauses ("Take clear defaults, hold direction", owner, 2026-12-13).
- **A login at its limit:** that builder pauses and the others go on; the owner is told, overnight
  in the morning's report [reading]. An API key is never the fallback.
- **The build box is measured first** ("Measure first", owner, 2026-12-11). After V-28 merged
  (12-13), the Mac runs alone for a day, and the coordinator then reports merges per day against
  orders built per day, and the load, the lowest available memory and the swap during each merge
  gate, from the merge gate's records. In that report, only waits on a slot or on the merge gate
  count as waits ("Yes, all four", owner, 2026-12-13). The fourth Rust slot opens on that report.
  A box is rented only if merges fall behind.
- **CI** is a second opinion that never blocks.
- **After the switch:** orders run through the dogfood. The first is V-30, and with it phase 0
  ends.

**Builders:**
- **Codex**: direct Codex sessions on the owner's everyday login until V-30, then the dogfood's
  Codex worker. Several sessions run at once on the one login ("Can we not parallelize more on the
  same codex account", owner, 2026-12-13): the Rust orders that need no Docker, every blind code
  read, and text and briefs beside the slots.
- **Claude**: the coordinator's Claude subagents, for the spec orders ("Spec orders by Claude
  builders", owner, 2026-12-13), the orders that need Docker or the whole suite, and the blind text
  reads. If the coordinator's login pauses at its limit, the spec orders go to Codex [default].
- **Claude 2**: the second Claude account, for the client and UI orders ("it’s a perfect task to
  give to another account along with the rest of the client/ui coding tasks", owner, 2026-12-12).
  It signs in only by V-34a's container route, about the sitting, never natively ("Wait for its
  container route", owner, 2026-12-13). Until then Codex builds V-18e, V-18b and V-18f. A step that
  needs the Mac itself, which no container reaches, is a Claude subagent's [default]: all of V-18k
  (the Secure Enclave), and the native steps of V-18h (security keys) and V-36 (macOS signing and
  the bundle).
- **Either**: a text order, given to whichever builder is free.
- **Mechanical gaps:** a builder fixes, without stopping, a gap that the order's own maps or rules
  already cover, a sort order, a tool's normalization or the interpreter. Each fix is listed in the
  order's pull request and checked at the reads. A real behavior difference, scope outside the
  order, or direction still stops the builder ("Builders fix mechanical gaps", owner, 2026-12-13).

**State (12-14, after V-25's merge):** V-01 merged (#670, `a6bd8f79`); V-28 merged (#672,
`76de9ef7`); V-02 merged (#673, `1de6b9ba`); V-11s-a merged (#671, `42f4c371`); V-11 merged
(#676, `fdfa9bb4`); V-03a merged (#677, `844714f7`); V-04 merged (#675, `ec4ce76f`);
V-03t merged (#678, `26ac7344`); V-05 merged (#679, `4a18131c`); V-12 merged (#680, `1696f1b6`);
V-04b merged (#682); V-07 merged (#683). V-08a merged (#685). V-11s-b merged (#686).
V-12r merged (#687). V-28c merged (#689). V-06 merged (#690).
V-20a merged (#691) with support for the tested stable Codex 0.177.x range.
V-13 merged (#692). V-25 merged (#693).
V-16b merged (#695).
V-13r Part 1 (item 208) merged (#696).
V-21 (items 203 and 205) is in progress.
The brief for V-22a is written. Every other order is not started.

### Before the switch

Rows marked **beside** are not switch inputs. Rows marked **may slip** may land after the switch.
"V-01" means V-01a and V-01b, merged as one change.

| ID | What it does | Builder | Size | Depends on | State |
| --- | --- | --- | --- | --- | --- |
| V-01a | The purge, in place: the tag; 777 files deleted; `engine/` renamed `conduitd/`; tools and the merge gate re-pointed; gitleaks required; CI trimmed | Codex | L | — | merged (#670) |
| V-01b | `docs/decisions.md` (decisions in force), this plan and the root documents; stacked on V-01a, one merge once the merge gate passes and an independent review finds no blocking issue ("Merge after gate + review", owner, 2026-12-13); the owner reads the log afterward, and anything wrong is fixed in a follow-up order | coordinator | M | V-01a | merged (#670) |
| V-28 | The fast merge gate: nextest with a checked-in configuration; tests chosen by reverse dependencies over one build; a cheaper freshness rebuild; JUnit times per gate record; `plan/` and its six slow test programs dropped | Codex | L | V-01 | merged (#672) |
| V-28c | CI portability: the gate tool test's host-target cache case on Linux runners; conduitd tests that build fixture packages offline without a warm cache (for example no_agent_run_is_given_a_client_token) | Codex | S | — | merged (#689) |
| V-02 | The glossary pass and the promise-ID map, one scripted, invertible change over spec, controller, cases and packages: object, controller, channel, system, `core`, the usage guard; "controller operation" and "hook"; the usage guard's `allow` and `hold`; the `modelAccount` wire names; the crate names (`conduit-controller`, `conduitd`); `secret.v1`; `secrets-file` and `secrets-keychain`; `CONDUIT_HOME`; the 81 movers renumbered; whole promises deleted; a check refusing any ID used at the tag; the renamed old suite must pass | Codex | L (2.0) | V-01; merges after V-28 | merged (#673) |
| V-02b | The spec in its v0 format, a switch input ("YAML, reading view at switch", owner, 2026-12-13): the spec README, the ID rule, the reworded preservation test 9, `definitions.md`; a `title` on every promise; one area per file; the generated index and the Markdown reading view; the cross-reader test. Its scope, and whether it stays one order, are set after the promise audit with the owner | Claude | L (1.5) [estimate] | V-08b, V-08a, V-07, V-06, V-04b, V-03t | not started |
| V-02c | Rename today's hooks to callbacks for sign-in, model-account, sign-out, guard, setup and retire (item 179, owner, 2026-12-13). Run V-02's rename program with a reviewed map over prose, keys and contracts such as `sign-in-callback.v1`. Dry-run the map, rebuild the fixture archives and check the inverse | Codex | M [default] | V-02 | not started |
| V-03a | The 450 core-tier cases retired after their harvest list; files that unit tests read, moved into crate fixtures; the register of promises with no case (`conformance/owed/`), its runner check on every merge, and its seeded rows ("Amend V-03a now", owner, 2026-12-13) | Codex | M (about 1.5 with the register) [estimate] | V-02; merges right after it | merged (#677) |
| V-03 | The conformance runner adapted; until it lands, new cases are written but not run. **May slip** | Codex | L | V-03a | not started |
| V-03b | The 242 language-tier cases on the new format. **May slip** | Codex | M | V-03, V-04 | not started |
| V-03t | The register's names checks in `tools/set_names.py --check`: retired IDs since the tag, undefined citations in added lines, order names, the ratchet, rewrites under a kept ID; the rules that describe them | Codex | M (1.0) [estimate] | V-03a | merged (#678) |
| V-04 | Spec, the language base: `machine:`, `protocols:`, `isolation`, "placed" and "runs", a Type "offers"; the casing rule (kinds PascalCase, keys camelCase, values lowercase with hyphens); the breaking-change rule binding from the switch | Claude | L (1.5) | V-02 | merged (#675) |
| V-04b | Spec: what the purge's deletions of Pool entries, `remote` items and plan and apply's own rules leave behind, and the retired words V-04 does not reach (V-04's brief, Appendix C) | Claude | M | V-04 | merged (#682) |
| V-05 | Spec, Machines and Instances: the neighbors mark; isolated, shared or native; the restart rule; Instance IDs and states; the lease; the epoch, raised at the first start on a moved (imported) store; end causes (`endCause`, `endMessage`, `exitCode`, `signal`; `stopped` to `proxy-exited`); the trust domain generated at first start | Claude | L | V-02; merges after V-03a | merged (#679) |
| V-06 | Spec, Conduits and protocols: CEL `when:` and `rate:`; sampling and roots out of v0; reach, not flow, and the trifecta warning; the placer's Conduit to a Machine; a folder grant's end | Claude | L | V-04, V-05 | merged (#690) |
| V-06p | Spec, peer systems, words only: core's `peer.v1` Resource; an Interface for the peer acting here; imported Resources (`import:` in place of `machine:`); what the owner's root Interface may do in the owner's other system; `pair` and the `peer` commands; first trust by a typed fingerprint. **May slip** past the switch, not past v0 | Claude | M | V-05, V-06, V-02b | not started |
| V-07 | Spec: lifecycle, operations, records, pending actions, secrets; logins (one login volume per model account per Machine, signed in by device code); who may read a secret; the write behind `conduit secret set`; `condition.v1`'s values lowercase with hyphens (`sign-in-undone`; statuses `true`, `false`, `unknown` [default]); the request files' design rewrites go to V-07b | Claude | L (1.5) | V-04, V-05 | merged (#683) |
| V-07b | The request files' design rewrites (V-07's brief, Appendix C). **May slip** | Claude | L | V-07 | not started |
| V-08a | Spec, interface I: `start-instance.v1`, the attach stream, conduitd's two roles | Claude | M | V-05 | merged (#685) |
| V-08b | Spec, interface II: the client API; the owner-only socket; **confirmer keys: controller operations to enroll, list and revoke confirmers and to renew the recovery codes; recovery at the console; a confirmation challenge and its answer; every person-only act taking a confirmation**; long turns; the device code shown only to an admitted client | Claude | L | V-06, V-07 | not started |
| V-11 | The workspace trimmed: `conduitd.yaml` (`role`, `identity`, `storeDirectory`, `secretsDirectory`); `conduitd controller init` on a new store, generating the trust domain (at least 128 random bits, kept in the store; `--trust-domain` dropped); the store behind a small interface; the new store marker and epoch; `conduitd run` | Codex | XL (2.5) | V-02 | merged (#676) |
| V-11s-a | The SQLite crate, on its own. **Beside** | Codex | L (2.0) | —; merges after V-02 | merged (#671) |
| V-11s-b | SQLite wired in; one suite on both stores; the default at the switch only if merged by its cut-off (section 1). **Beside** | Claude | M | V-11, V-11s-a | merged (#686) |
| V-12 | Types and packages: `machine:` required; `protocols:`. The `login` key and the `remote` grammar's removal are V-12r's | Codex | L (2.0 with V-12p) | V-02, V-03a, V-04 | merged (#680) |
| V-12p | The kept packages' Types restated; merged with V-12 | Codex | M | V-04 | merged (#680) |
| V-12r | V-12's Part B: the executed `remote` grammar removed; `toolsDirectory` removed; the Agent's `login` key (`loginResource` becomes `login`) | Codex | M | V-12 | merged (#687) |
| V-13 | Machines I, Part A: registration, `host:`, placement naming a Machine, root's default Conduit to each Machine, first start from `conduitd.yaml` | Codex | XL (about 2.6) | V-12, V-05, V-11 | merged (#692) |
| V-13b | Machines II, Part A covers Machine reports and readiness, the "Conduit's alone" mark and Machines in `list` and `inspect` (item 207) | Codex | L to XL (about 1.9 with a rebase) [estimate] | V-13, V-16b | not started |
| V-13d | Machines II, Part B makes admission a pending action and adds admit and refuse, the Machine branch of the evidence read and neighbor notices (item 207) | Codex | XL [estimate] | V-13b, V-08b and V-18a [default]. Waits for the owner's Interface answers and decisions on admission scope (Q1), when to ask or notify again (Q3) and who can see reported facts (Q4) | not started |
| V-13r | Machines I, Part B. Part 1 deletes the Pool-entry code and schemas, PLC-013 with `shared-host.v1`, PLC-024, ENR-010 and PRV-015 with `place.v1` (item 207). **May slip** past the switch. Due before v0 | Codex | L | V-13, after V-25 | merged (#696) |
| V-13rc | Machines I, Part B. Part 2 moves the commit that creates the store into first start (item 207). **May slip** past the switch. Due before v0 | Codex | M to L [estimate] | V-13r, V-16b | not started |
| V-13s | The Resource `store` of the Pool `core`, made at first start: inspectable, reachable by Conduits like any Resource, its size reported | Codex | XL (about 3.0 with a rebase, item 207) [estimate] | V-13, V-16b | not started |
| V-14 | Conduits with `protocol:`: operations per protocol; `when:` checked at registration; leases handed to the machine role | Codex | L | V-13, V-06, V-16b | not started |
| V-15 | Requests trimmed; the plan-and-apply operations and `purge.v1` deleted. **May slip** | Codex | M | V-02 | not started |
| V-16a | Instances in the controller: the record with its end cause; the `Running` condition replaced by the Instance's state and end cause; one live per object; `start-instance.v1` | Claude | XL | V-14, V-08a; merges after V-16b and V-26, which merge on their own | not started |
| V-16b | The machine role, built in: the runner keyed by Instance; lease and epoch fields, an Instance ending as `lease-ended` when its lease lapses; the server gate as the kit has it | Codex | XL (about 3.0, items 198 and 207) [estimate] | V-02, V-11, V-08a | merged (#695) |
| V-16g | The server gate over TLS with per-Instance certificates: provider runs without an HTTPS address; the bridge pinned to each Instance's certificate | Codex | L | V-02, V-11, V-08a | not started |
| V-17a | Secrets, the seed's part: injection at the egress proxy while the Instance runs; the seed's store is `secrets-file` | Codex | M | V-16a, V-16b, V-14 | not started |
| V-17b | Logins: the `login` key; the controller's side of device-code sign-in into a login volume | Codex | M (1.5 with a rebase) | V-14, V-07, V-12r | not started |
| V-18a | The client API in the controller: the owner-only socket; person-only acts refused to root's helper; long turns (detach, wait, cancel); the device code; **confirmer keys: enroll, list, revoke, and the recovery codes renewed; a challenge bound to the exact act (its hash, the requester, an expiry, a nonce); the controller's own prompt text; the signature checked; the first confirmer and the recovery codes at `conduitd controller init`; recovery at the console, `conduitd confirmer recover [--admit-client NAME [--fingerprint FP]]` ("conduit confirmer", owner, 2026-12-13)** | Codex | XL | V-08b, V-02, V-11 | not started |
| V-18e | `conduit-client`, the client crate the CLI and later the app link: the client key, the socket, the typed calls, answering a challenge | Claude 2; Codex until it is signed in | M | V-02 | not started |
| V-18k | The Mac's confirmer key: a helper that enrolls a Secure Enclave key behind Touch ID or the login password, and signs a challenge | a Claude subagent, since a container cannot reach the Secure Enclave | M | V-08b | not started |
| V-18b | The seed's commands, in the one binary installed also as `conduit`: `apply`, `remove`, `list`, `inspect`, `close`, `call`, `records`, `pending`, `answer`, `machine list`, `inspect` and `admit`, `instance list` and `start`, `value set`, `secret set`, `package install`, `sign-in`, and the confirmer commands `conduit confirmer enroll`, `list`, `revoke` and `renew-codes` ("conduit confirmer", owner, 2026-12-13); JSON lines; each refusal naming its rule; person-only acts confirmed with the confirmer key; `conduitd run`, `start`, `stop`, `status` | Claude 2; Codex until it is signed in | L | V-18a, V-18e, V-18k | not started |
| V-18f | **The change feed**, a switch input: pending actions added or answered, Instance states, Machine status, records appended; MCP notifications on the open session, polling as the fallback [default] | Claude 2; Codex until it is signed in | M | V-18a, V-18e | not started |
| V-18w | The completion client: policy on an existing workflow provider behind a thin Interface client, waking the coordinator on finished turns; retires the waiter, handler and preflight scripts | Codex | M | V-08b | not started |
| V-19 | `conduitd` under launchd. **May slip** | Codex | M (items 198 and 207) [estimate] | V-11, V-13 and the owner's answers on installation and bundle scope (Q2) and where to test launchd (Q3, item 198) | not started |
| V-20a | `agent` and `agent-codex` reset: accepts Codex clients in the tested stable 0.177.x range; its own sandbox off only inside a container; the shared wrapper crate is V-20c's. Ranked first | Codex | L (2.0) | V-04, V-07, V-02 | merged (#691) |
| V-20b | Sign-in inside a container: Codex's device login into the model account's login volume; the code shown on the owner's screen, never to an Agent; the owner told before its first run; a containerization order, its real-Docker test run in a Docker window. After it merges, its first run puts the owner's everyday Codex account in a container [default], needs the owner at a terminal for the device code, and checks that device-code sign-in is allowed. Ranked first | Codex; its Docker-window run by a Claude subagent | L (1.5) | V-20a | not started |
| V-20c | The shared wrapper crate in `packages/agent`, as a library [default]. **Beside**; before V-34a | Codex | M | V-20a | not started |
| V-21 | Images: the worker image, with plugins and telemetry off [default]; Envoy by digest; a base image with a supervisor. Ranked first | Claude | M | V-20a | in progress |
| V-21b | The wrapper's Linux program built for `linux/arm64` in the pinned Rust image and packed per pair; the Types' `platforms` matched to the pairs built. Ranked with the Docker branch, not ahead of V-20b | Claude | S | V-12, V-21 | not started |
| V-22a | The walking skeleton: one container through the runner, the `docker` package and the server gate | Claude | L (1.5) | V-02 | brief written |
| V-22 | The docker provider: volumes, internal networks, worker and proxy containers, neighbors and socket holders, no bind mounts; a lifetime default, an Instance past it ending as `expired`; `exited` (with `exitCode` and `signal`) and `out-of-memory` detected | Claude | XL | V-16b, V-21, V-26, V-22a | not started |
| V-23 | The `egress` package: one Envoy per Instance; whole-host passthrough; the git gateway; an Instance stopped, as `proxy-exited`, when its egress proxy dies | Claude | M | V-22, V-06; merges after the ruleset on `main` and the repository-scoped token | not started |
| V-24 | The controller's Docker side: `mac-docker` admitted; folder mounts; each login volume signed in by device code; a disk floor; leases in the egress files | Claude | XL | V-16a, V-17a, V-17b, V-13b, V-13d (admission, item 207), V-22, V-23; merges after V-20b, and after the ruleset on `main` and the repository-scoped token | not started |
| V-25 | `github` reset; the name of its read front [default, set at the order] | Codex | S | V-06, V-12 | merged (#693) |
| V-26 | The provider kit and `secrets-file` reset: `start-instance.v1`; one secrets folder per Machine; `set-secret.v1` | Codex | L | V-08a, V-02, V-22a | not started |
| V-27 | Experiment 035's pre-registration: store recreations and the owner's minutes; after the new dogfood's own questions are answered | coordinator | S | V-01 | not started |
| V-29 | **The switch sitting**: the owner enrolls the first confirmer at `conduitd controller init`, the recovery codes printed once and kept offline; the trial order and the escape test; the register's other rows kept or deferred, one owing order at a time. In the coordinator's preparation for it, the register's policy key is turned to `refused`, so that from the switch a new promise needs a case [default] | owner | — | every input above; the ruleset on `main` and the repository-scoped token in place; device-code sign-in allowed for each model account; the register's switch checks (every promise has a case or a row; no row owed by a switch input) | not started |
| V-34r | Research for V-34a: Claude Code's sign-in in a headless container with the code kept to the owner's screen; its refresh, in place or by rename; the hosts to allow and refuse; its telemetry switches; a version pin; a non-root user. Text, no slot. **Beside** | coordinator | S | — | not started |
| V-34a | `agent-claude-code` on V-20c's shared wrapper crate; a Claude Code layer on V-21's base image; its container sign-in, the code shown only on the owner's screen. **Beside**: in the lowest ranks, pausing like the SQLite orders | Claude | M [estimate] | V-20c, V-21, V-34r | not started |

Of these 60 orders (V-01a and V-01b as one), 47 lead to the switch (including V-29, the sitting),
8 may slip and 5 run beside the switch inputs. The SQLite orders, V-34a, V-15 and V-19 pause
rather than hold a Rust slot. A beside order not merged at the sitting finishes as phase-0 work
until V-30, then through the dogfood.

### After the switch, inside v0

| ID | What it does | Builder | Size | Depends on | State |
| --- | --- | --- | --- | --- | --- |
| V-39 | The cases still owed for behavior already built (the register's rows that name it), and the promise text trim; split by promise family after the switch ("Add V-39 now", owner, 2026-12-13) | Codex | about 16 to 30 order-days in all, split [estimate] | V-29 | not started |
| V-30 | `tracker` and `linear` reset; the first order through the dogfood, which ends phase 0 | Codex | M | V-29 | not started |
| P-GW | The gateway probe: the loopback half on the agreed terms; the client half in containers | coordinator | S | — | not started |
| V-31a | agentgateway, pinned, one per Instance, with its `ExtMcp` hook, aimed at the shared server gate; an unlisted tool hidden, and a call to it refused by name | Codex | M | V-30, P-GW | not started |
| V-31g | **The server gate fixed**: one session per server Instance, and MCP 2026-07-28 passes. The server gate is a combination, a program by default (owner, 2026-12-12): one crate builds a library and a program; the gateway package ships the program, which any Machine provider starts next to a server Instance; one suite covers both forms | Codex | M, may run L | V-30, P-GW | not started |
| V-31h | The gateway's guard, where the server gate meets the server: sampling and roots refused, older sessions' elicitations declined, each explicit and recorded | Codex | S | V-31g | not started |
| V-31b | Limits: `when:` and `rate:`; elicitation to the owner's app, held and then handed back (`input_required` on 2026-07-28 sessions); `elicitation: agent` with its safety rule; a record before passing | Codex | L, may run XL | V-31a | not started |
| V-31s | A stdio bridge for Codex workers; `MCP_PROTOCOL_NEGOTIATION=auto` for Claude Code Agents [default] | Codex | S | V-31g; the clients' container runs | not started |
| V-23b | The git gateway's branch limits: each push's ref updates read; refs outside `refs/heads/`, updates failing `push`'s `when:`, and pushes it cannot read refused, failing closed; each update recorded with its Instance (PROTO-013) | Claude | S to M [estimate] | V-23, V-29; before a second team | not started |
| V-32 | The merge gate as a Resource on `mac-docker`, and a darwin merge gate | Codex | M | V-29 | not started |
| V-33 | `github`'s server Type; merges through root's Conduit with a repository-scoped token | Codex | M | V-25, V-30 | not started |
| V-34b | The Claude Code reader as a container Agent under the controller | Codex | M [estimate] | V-29, V-34a | not started |
| V-35 | The usage guard reset (its words and verdicts renamed in V-02); its tests' fixtures rebuilt | Codex | M | V-34a, V-18b | not started |
| V-35s | Spec, beside V-35. Amend D-42, D-43, D-66, LGN-006, LGN-010 and PND-002 together. The usage rules (items 181 to 186, owner, 2026-12-13) give hook fires and assignment turns a shared turn count and deadline per Conduit. Cover checks per model account, suspension of new hook starts, the margin measured per role before paid usage and token reporting | Claude | M [estimate] | V-29 | not started |
| V-18c | The `conduit-cli` crate and the rest of the commands | Claude 2 | M | V-29 | not started |
| V-18h | Confirmers, the rest of v0: security keys over CTAP2; later devices approved from an enrolled one; cross-device approval with the controller's text and a number match | Claude 2; its native steps by a Claude subagent [default] | L [estimate] | V-18a, V-29 | not started |
| V-18d | A read-only Interface for a contributor's trial: status, records and pending actions, never root; after mutual TLS for remote clients | Codex | M | V-18a, the network stage | not started |
| V-36m | One small order: Codex builds the same screen in both app stacks, measured [default] | Codex | S | V-29 | not started |
| V-36 | **Conduit's app**: a Rust core, then a hardened Tauri 2 shell (owner, 2026-12-12), in three stages: screens on fixtures; the live client, with confirmations, tray and notifications; signing and the bundle. Each window calls only its own commands; an act's details come from the pending action, never the page; an ask grant takes a one-click native dialog | Claude 2; its native steps (signing, the bundle) by a Claude subagent [default] | L, may run XL | V-18c, V-18f, V-36m | not started |
| V-13c | Machines III: discoveries, Machine retirement, `machine lost` | Codex | M | V-29 | not started |
| V-16n | Native objects declared: `unsupervised: true` in an Agent's or Resource's document, a person-only act confirmed by a confirmer key per object, confirmed again when its access grows; `isolation: none` only on computer Machines | Codex | M | V-13, V-16a | not started |
| V-17c | Injection by launch message into a Resource's own Instance | Codex | M | V-29 | not started |
| V-09 | The core package's index, README and examples | either | S | V-29 | not started |
| V-10 | The cloud's language (`cloud`, `quota`, `vm` guests); devices, cordon and drain, in words | either | M | V-29 | not started |
| V-26b | `secrets-1password`: Rust running `op` with a cleared environment; one `op://` reference | Codex | M | V-26, V-29 | not started |
| V-37a | Asks and expiry | Codex | L | V-29 | not started |
| V-37b | Plan and apply as an Interface package, with the rules deleted now restored | Codex | XL | V-18c | not started |
| V-37c | Conformance's provider tier with real Docker, opt-in | Claude | M | V-22 | not started |
| V-37d | `model-check` adapted | Codex | M | V-15 | not started |
| V-37e | The retired-words sweep | Codex | S | V-30 | not started |
| V-37f | The rest of the fast merge gate. **May slip** | Codex | M | V-30 | not started |
| Linear | Linear in use through Conduit | Codex | M | V-30, V-31a, V-17c, V-36 | not started |
| Network | **The network stage**, about 12 orders: the controller's TLS and CA; mutual TLS for remote clients; the standalone machine role (`role: machine`); records kept while the controller is unreachable [default]; join and admit (`conduit machine token`, `conduitd machine join`, `conduit machine admit`) with an SSH install route; `secrets-keychain` on macOS; certificates checked by trust domain; export and import with a cross-store move test | Codex | about 15 order-days with the move [estimate] | V-29 | not started |
| Move | **The move to the Pi**: `conduitd export` on the Mac, `conduitd import` on the Pi; the epoch raised at the Pi's first start | owner, coordinator | inside the network stage's estimate | the network stage; V-34b, since only the coordinator may stay uncontained ("Count it as a worker", owner, 2026-12-13) | not started |
| V-38a | v0's gate, items 1 and 3: the scenario texts rewritten for Machines and Instances and run end to end, the first two with real Claude Code and Codex Agents [default] | coordinator, Codex | L [estimate] | V-31b, V-37a, V-37b, the network stage | not started |
| V-38b | v0's gate, item 2: a second implementation, on a different existing tool, for each provider contract that has only one; which contracts and tools is set at the order [default] | Codex | about 3 order-days [estimate] | V-29 | not started |
| V-38c | v0's gate, item 5: the authoring measurements against their baseline | coordinator | S | V-37b | not started |
| V-38 | **v0's gate**: the seven items run, and their records kept [default]; the register of promises with no case empty ("Owed by later orders only", owner, 2026-12-13) | coordinator | S | all above | not started |

Every order marked **may slip** in the first table finishes before V-38.

## 3. The critical path

Dates and durations use section 1's 12-13 model. V-24 now waits for both parts of Machines II
(item 207). Part A takes about 0.4 order-days more than the model allows. Part B's start depends
on the owner's answers.

- **Containerization**, ranked first: V-04 and V-05 → V-07 → V-20a → V-20b and V-21, 6.0
  order-days from V-02's merge. It merges about Sun 12-20 in the planned case. From then a Codex
  login can run in a container on its own login volume.
- **The core stack**, serial, because its orders write the same core files:
  V-01 → V-02 → V-04 → V-12 (with V-12p) → V-13 → V-14 → V-16a → V-17a → V-24 → V-29. V-16a
  merges after V-16b and V-26, which merge on their own.
  - From V-02's merge it is 12.5 order-days; begun Mon 12-14, as the model takes it, it ends Mon
    12-28 with no capacity limit at all, so nothing but a shorter stack order brings the switch before Tue 12-29.
- **The Docker branch:** V-05 → V-07 → V-20a → V-21 → V-22 → V-23 → V-24, 12.0 order-days from
  V-02's merge.
  - It also runs through V-11 → V-16b → V-22 (11.0) and through V-08a → V-26 → V-22.
  - V-20a → V-20b feeds V-24's merge.
  - In the planned case V-24 and the client path (V-18a → V-18b and V-18f) end within half a day
    of each other.
- **The client path:** V-05 → V-06 → V-08b → V-18a → V-18b, and V-18a → V-18f. V-18e (built by
  Codex) and V-18k (built by a Claude subagent) feed V-18b.
- **Beside everything:** V-11s-a, V-11s-b, V-20c and V-34a take only the Rust slots the inputs
  leave free. V-34r is text and takes none.
- **Off the path:** V-03, V-03b, V-06p, V-07b, V-13r, V-13rc, V-15 and V-19 may slip.
  V-27 is small; it waits for the new dogfood's own questions.
- **After the switch, to full v0:**
  - The longest chain is the network stage, then the move, then v0's gate (V-38a, V-38).
  - The gateway chain is P-GW → V-31a → V-31b, 3.0 order-days, with V-31g → V-31h beside it.
  - The app chain is V-18c → V-36, on the second account.

The re-date after the first six merges after V-02 uses their measured pace and the logins' pauses
[default].

## 4. The hand-step ledger

Each step is done by hand until the order named retires it.

| Hand step | Who | Retired by |
| --- | --- | --- |
| Starting each order: a direct Codex session or a Claude subagent in a fresh clone | coordinator | V-29 (worker Instances); for good at V-30 |
| Committing and pushing each order, after gitleaks, since Codex's sandbox keeps git read-only | coordinator | V-30 (the worker commits) |
| The blind code read, by a second Codex session | coordinator | V-30 (the verifier Instance) |
| The blind text read, by a Claude session | coordinator | V-34b (the Claude Code reader) |
| Running the merge gate in its fixed clone; the merge gate's cache job: not kept (V-28 builds incrementally; sccache stays out of the gate) | coordinator | V-32 |
| Work built under any added login: a text read of its build scripts, proc macros, tests and Cargo changes, then its first build in a throwaway container with no network and no login, before anything of it runs natively [default] | coordinator | V-32 |
| Merging after the merge gate: squash, pull request, the check that `main` is the gated base plus the squash | coordinator | V-33 |
| The build box's day of measurement and its report | coordinator | done once, after V-28 |
| Order state kept by hand in this file | coordinator | Linear in use, then the app (V-36) |
| Docker windows: starting and quitting Docker Desktop around image builds and real-Docker tests; at most two cargo sessions while it runs, a session past two held by the coordinator's own wait at its next cargo call [default]; no merge gate in a window | coordinator | V-24 (`mac-docker` stays up) |
| The walking skeleton's real-Docker test, run in a window | coordinator | V-24 |
| Starting `conduitd` | coordinator | V-19 |
| Keeping the Mac awake with `caffeinate` while work runs, stopped when the work stops ("Yes, while work runs", owner, 2026-12-13) | coordinator | V-19 |
| Phase 0's hand steps run by the coordinator's own scripts, outside the repository | coordinator | allowed until the switch (owner, 2026-12-11); after it typed by hand [default], each until its order here |
| Person-only acts in tests, under the owner's narrowed testing exception ("Narrow it", owner, 2026-12-13): before the switch the coordinator works only in test systems; in the owner's real system a typed `y` covers only test values and test secrets; real admissions and sign-ins stay the owner's | coordinator | V-18a and V-18k for real acts; the exception ends when the owner withdraws it |
| Cleaning the test folders a full run leaks | coordinator | V-37f |
| The second Claude account's orders built by Codex until it signs in by V-34a's container route | coordinator | V-34a |
| Reading status from the CLI | owner, coordinator | V-36 |
| Asking the owner whether an account is paused | coordinator | V-35 |
| Typing the tracker's Linear key into its Instance | owner | V-17c |
| Device-code sign-ins, confirmations, admissions, Docker settings, the repository ruleset and token | owner | kept by design. From V-24 sign-ins run through Conduit; from V-18a and V-18k, confirmations use a confirmer key |

## 5. After v0: the roadmap

In rough order. The owner's own deferrals each have an entry in the decision log (D-64, D-65,
D-75). The timings of the rest come from their own decisions or are [default]; an accepted
capability among them gets its own entry when it is deferred (D-02).

1. **Publication.** It comes after v0's gate, on the owner's judgment, into an organization.
2. **Agents on cloud guests.** "Language in v0, Agents after" (owner, 2026-12-12).
   - AWS is the first candidate. For now it would only be a build box, rented only if measurement
     shows the need, and holding no login.
   - Agents in a cloud account the owner does not control are decided at that stage. They need a
     peer, or the rule that Machines are ones the owner controls revisited.
3. **The Pi's public endpoint, a standby, and links from anywhere.**
   - The endpoint is a port forward and a DNS name, on a domain the owner buys.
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
6. **Confirmers on phones and passkeys.** Phones come once a mobile client exists. Passkeys come
   once the owner's domain exists. The Apple Developer Program waits until the app or
   `secrets-keychain` must run on a second Mac.
7. **The app's later stages:** a mobile client, Windows Hello [default], and other platforms.
8. **Windows**, after the language. Whether it runs natively or under WSL is open. It is paused and
   resumed on demand.
9. **Bounded http and ssh**, each with its first scenario.
10. **The rest of the Machine work**, each when first needed: devices built, Machine and guest
    templates, cordon and drain built, spot, several Instances per object, and the end causes
    `drained`, `paused` and `reclaimed`.
11. **Access and clients.**
    - API access, only through a declared gateway route, never as a fallback (D-42).
    - Client tokens' expiry, with a fixed and an idle end (D-47).
    - Root's helper deprecated; until then it reads secrets only for testing (D-37).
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

The owner's open questions, each with what it blocks and when it is due, are kept in the
coordinator's private notes, not in this repository. Each is asked before the order it gates.
Answers move into `docs/decisions.md`, and this plan changes to match. These gate orders here:
- the ruleset on `main`, the repository-scoped token and the push route: settled this week ("This
  week", owner, 2026-12-13). The ruleset and the token gate V-23's and V-24's merges and V-29, and
  at the measured pace they set the sitting (section 1). Until then the coordinator pushes every
  branch after gitleaks;
- the promise audit, and the compression of promises and decisions to their salient points, with
  the owner ("Let's audit now", owner, 2026-12-13): before V-02b's scope is set;
- the new dogfood's own questions: settled this week ("This week", owner, 2026-12-13), before V-27
  and the switch;
- the owner's points to discuss before the network stage's spec (a `conduitd` service per OS, the
  tailnet and other links, paths, identity and TLS) and before the move (where the controller runs,
  the durability theory and epoch fencing).
