# Conduit v0: the plan

As of Mon 2026-12-14. This file holds v0's plan and the roadmap after it. The decisions in force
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
  - One Conduit kind gives all access. Protocols are mcp, filesystem, git and whole-host http.
    A secret-only grant has no protocol (V-14).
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
    (items 217, 218, 232 and 245, owner, 2026-12-14). v0 supports device keys and security keys.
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
  - Device-bound remote client credentials and a pinned controller (item 245, owner, 2026-12-14).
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

The trial uses the everyday Codex subscription in a container [default]. The owner signs in
once on the second build computer (item 248, owner, 2026-12-14). The second Claude account
signs in only by V-34a's container route, about the sitting ("Wait for its container route",
owner, 2026-12-13). Team accounts come after the switch's escape test, with V-30, V-32 and
V-35 merged and the push route settled ("After the escape test", owner, 2026-12-13).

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
at a time ("Owed by later orders only", owner, 2026-12-13). Two points of the old log wait for the
new dogfood's design: DEC-058's scrubbing of records and DEC-179's rule on billed credits.

The switch cannot show:
- an order merged through the dogfood (V-30 is the first);
- MCP calls out of an Instance;
- general rate limits (V-31b). The trial still enforces assignment bounds (V-18w).
- the merge gate and the merge through Conduit;
- the Claude reader, the usage guard or the app;
- asks, plan and apply, or discoveries;
- the network stage or the Pi.

### The dates

**Switch forecast** [estimate]. Build capacity limits progress on one computer. With a second
computer for Codex builders and verifiers, the earliest sitting depends on the 14.3-day chain
in section 3. Measure the second computer's first day and re-estimate daily from the remaining
work, build and gate waits and the longest path still open (item 248, owner, 2026-12-14).

| Full scope with separate releases | Estimated sitting |
| --- | --- |
| Mac alone, three Rust slots and short Docker windows | About Thu Jan 7, after the last checks on Jan 6 |
| Mac and a second build computer (WSL) | Toward Dec 31 to Jan 2, subject to measured capacity |

The one-computer schedule starts at noon on 12-14. It counts every day except 12-24 and 12-25,
rounds each order up to a twelfth of a working day and allows the next day for the sitting.
It assumes the owner's decisions and access arrive in time. No date sets a floor on starting work
(item 98, owner, 2026-12-13).

- Allow 58.65 Rust order-days and 15 text order-days. Count all of V-14 cut A, 0.5 left each
  for V-13b and V-21, V-14l's conditional 1.6, V-16a's 0.5 reserve, V-16t and V-18i. V-13rc
  yields. The text allowance includes six days for the decision log, audit and compression.
- One Cargo step occupies one Rust slot for a twelfth of a day. The Rust orders take 705 steps.
  Draft text off the slots, then allow two steps for checks and gate on each of 12 releases.
  One gate for the plan sync and two final register steps bring the total to 732. With seven
  short Docker windows, the Mac has 515 steps through 12-30 or 587 through 01-01.

**Full v0** [estimate]. Section 2's second table allows 34 to 37 order-days before Network,
including the gateway, Machine consumers, versioning and a provisional day for packaging.
Add 15 for Network and the move together and 5.5 for v0's gate. V-39 adds 16 to 30, split by
family. The gate waits for the register to be empty.

| First-table orders that slip | Order-days without V-39 | With V-39 | Codex days without V-39 | Days from sitting at plan rates | At 1.5 times the duration |
| --- | --- | --- | --- | --- | --- |
| None | 54.5 to 57.5 | 70.5 to 87.5 | 45 to 46.5 | 46 to 47 | 69 to 71 |
| All seven | 62.5 to 66 | 78.5 to 96 | 50.5 to 52.5 | 51 to 53 | 77 to 80 |

The seven **may slip** rows add 8 to 8.5 order-days, 5.5 to 6 for Codex and 2.5 for Claude.
V-13rc accounts for the range. Both rows assume the **beside** work finishes by the sitting.
Add any remainder, including up to 1.6 for V-14l if V-24 can proceed without it. The elapsed
days exclude V-39. Count one order-day per day on one Codex login, including V-38a in full.
Other builders take the two orders open to either builder and work alongside it. Add half a
day for V-38, then scale and round up. Team accounts may shorten that time.

## 2. The orders

**How orders are built until the switch** (phase 0):
- **Builders:** both Codex and Claude implement, "both all the time, maximize speed" (owner,
  2026-12-11). Who builds what is in the list below.
- **Build capacity.** The Mac takes up to three Rust sessions, counting builds, reads that build,
  a text order's final checks and the merge gate. The measured load at three builders left no room
  for a fourth (items 145 and 248). Builds and reads use `CARGO_BUILD_JOBS=4` [default]. One gate
  runs at a time on the Mac beside at most two other Cargo sessions. The second computer adds builds
  and verification once it is ready, through the switch (items 248 and 249, owner, 2026-12-14).
  The Mac carries on meanwhile. Only the Mac's gate decides a merge (D-60).
- **Docker windows** ("Yes, as needed", owner, 2026-12-13): Docker runs while a containerization
  order needs it and is quit when the window ends. Its settings never change, no login is ever
  mounted, every container, network and volume an order creates is removed, and at most two cargo
  sessions run on the Mac at that time. A third waits at its next Cargo call [default]. The
  merge gate runs outside a window [default].
- **Ranks:** containerization first, V-20a, V-20b and V-21 with the orders they wait on
  ("Prioritize containerization", owner, 2026-12-13), then the other switch inputs by their
  longest path to the switch.
- **The Mac's load.** Start work as the Mac supports it (owner, 2026-12-13). Look for load
  below about 18, at least 8 GB available and no swap growth [reading]. Check each brief's step
  order before dispatch.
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
- **Mac-only measurement.** For one day after V-28, compare orders built per day on the Mac
  alone with merges per day. Report load, minimum available memory and swap during each gate.
  Count only waits for a slot or the merge gate. Rent a build box only if merges fall behind
  builds (item 63, owner, 2026-12-11, HOW-WE-WORK rule 35). This report need not delay the
  second build computer or its separate first-day measurement (section 1).
- **CI** is a second opinion that never blocks.
- **After the switch:** orders run through the dogfood. The first is V-30, and with it phase 0
  ends.

**Builders:**
- **Codex** builds the new cuts, including the spec text, and verifies orders in a separate
  session (items 144 and 145, owner, 2026-12-13). Direct sessions use the owner's everyday
  subscription until V-30, then the dogfood's Codex worker takes over.
- **Claude** takes the text, Docker work and native steps assigned to it in the table and
  the blind text reads.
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

**State (12-14, through #703).** V-01 merged (#670, `a6bd8f79`); V-28 merged (#672,
`76de9ef7`); V-02 merged (#673, `1de6b9ba`); V-11s-a merged (#671, `42f4c371`); V-11 merged
(#676, `fdfa9bb4`); V-03a merged (#677, `844714f7`); V-04 merged (#675, `ec4ce76f`);
V-03t merged (#678, `26ac7344`); V-05 merged (#679, `4a18131c`); V-12 merged (#680, `1696f1b6`);
V-04b merged (#682); V-07 merged (#683). V-08a merged (#685). V-11s-b merged (#686).
V-12r merged (#687). V-28c merged (#689). V-06 merged (#690).
V-20a merged (#691) with support for the tested stable Codex 0.177.x range.
V-13 merged (#692). V-25 merged (#693). Plan sync 4 (item 209) merged (#694).
V-16b (item 212) merged (#695). V-13r Part 1 (item 230) merged (#696).
V-13b Part A merged (#698). V-13rc merged (#699). V-08i merged (#700).
V-14 cut A and V-21 are in progress.
V-21's S7 waits for a Docker window (item 238). V-22a merged (#701).
V-27 merged (#702).
V-08b cut A merged (#703).

### Before the switch

"V-01" means V-01a and V-01b, merged as one change. **May slip** orders can finish after
the switch. **Beside** orders run alongside the inputs. Only V-14l can become an input, on
V-24's condition below (item 216, owner, 2026-12-14).

Each cut has its own release and State. A dependency on its ID waits for that cut alone.
V-08b's five text cuts (about 7 order-days), V-16a's three, V-17a's two and V-17b's three
all land before V-29 (full scope, item 248, owner, 2026-12-14). The separate releases and
their handoffs follow item 252 [default]. Each first cut keeps the original order ID.

At S7, V-14 transfers its remaining obligations to V-14m for placement, V-14l for leased
decisions and V-14c for Machine consumers (item 216). ACC-038 goes first to V-14l for
inspection per restriction. Only the remaining multi-sender proof goes on to V-14c.

| ID | What it does | Builder | Size | Depends on | State |
| --- | --- | --- | --- | --- | --- |
| V-01a | The purge, in place: the tag; 777 files deleted; `engine/` renamed `conduitd/`; tools and the merge gate re-pointed; gitleaks required; CI trimmed | Codex | L | — | merged (#670) |
| V-01b | `docs/decisions.md` (decisions in force), this plan and the root documents; stacked on V-01a, one merge once the merge gate passes and an independent review finds no blocking issue ("Merge after gate + review", owner, 2026-12-13); the owner reads the log afterward, and anything wrong is fixed in a follow-up order | coordinator | M | V-01a | merged (#670) |
| V-28 | The fast merge gate: nextest with a checked-in configuration; tests chosen by reverse dependencies over one build; a cheaper freshness rebuild; JUnit times per gate record; `plan/` and its six slow test programs dropped | Codex | L | V-01 | merged (#672) |
| V-28c | CI portability: the gate tool test's host-target cache case on Linux runners; conduitd tests that build fixture packages offline without a warm cache (for example no_agent_run_is_given_a_client_token) | Codex | S | — | merged (#689) |
| V-02 | The glossary pass and the promise-ID map, one scripted, invertible change over spec, controller, cases and packages: object, controller, channel, system, `core`, the usage guard; "controller operation" and "hook"; the usage guard's `allow` and `hold`; the `modelAccount` wire names; the crate names (`conduit-controller`, `conduitd`); `secret.v1`; `secrets-file` and `secrets-keychain`; `CONDUIT_HOME`; the 81 movers renumbered; whole promises deleted; a check refusing any ID used at the tag; the renamed old suite must pass | Codex | L (2.0) | V-01; merges after V-28 | merged (#673) |
| V-02b | The spec in its v0 format, a switch input ("YAML, reading view at switch", owner, 2026-12-13): the spec README, the ID rule, the reworded preservation test 9, `definitions.md`; a `title` on every promise; one area per file; the generated index and the Markdown reading view; the cross-reader test. Its scope, and whether it stays one order, are set after the promise audit with the owner | Claude | L (1.5) [estimate] | V-08b, V-08t, V-08p, V-08f, V-08i, V-02c, V-08a, V-07, V-06, V-04b, V-03t and the owner audit (items 118, 119 and 252) | not started |
| V-02c | One rename for the sign-in, model-account, sign-out, guard, setup and retire callbacks (item 179, owner, 2026-12-13). Give the implementation protocol and client API distinct ID prefixes. Keep Interface as the family name (item 231, owner, 2026-12-14). Run V-02's rename program with a reviewed map over prose, keys and contracts such as `sign-in-callback.v1`, with a dry run, rebuilt archives, parity and inverse checks | Codex | L to XL (about 2.5, item 245) [estimate] | V-02. Schedule after V-20b [default] | not started |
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
| V-08b | Spec, Interface cut A. Each admitted client carries one whole Interface. Cover stewardship, the owner-only socket, D-46's plain HTTP binding of every controller operation, enrollment, listing and revocation of confirmer keys, freeze, recovery codes and console recovery. Bind a signature to the exact act (items 217, 218, 228, 229, 232, 242 and 245, owner, 2026-12-14) | Codex | L (1.5) | V-06, V-07. First of A to D | merged (#703) |
| V-08t | Spec, V-08b cut B. Long tasks and handoff including new input, the authorized inbox, protected sign-in codes and secrets, filtered status, records and exports, and V-18f's journal and stream contract covering coordinator and Agent turns (items 231, 232, 241 and 250, owner, 2026-12-14) | Codex | L (1.5) | V-06, V-07. Draft alongside A, merge after V-08b | not started |
| V-08p | Spec, V-08b cut C. Proposals, signed approval of a whole bundle, invitations, grants and expiry, eligible targets and the peer boundary (items 227, 235 to 237, 239 and 243, owner, 2026-12-14) | Codex | L (1.5) | V-06, V-07. Draft alongside A, merge after V-08b | not started |
| V-08f | Spec, V-08b cut D. Fleet rights, signed roles, Hook as the eighth family, assignment bounds, budgets, causes, questions and resuming work (items 227, 231, 234, 239 and 240, owner, 2026-12-14). Hook execution follows the switch | Codex | M (1) | V-08t, V-08p | not started |
| V-08i | Spec, V-08b cut E. Compress the remaining implementation protocol, preserving negotiation and failure rules (items 118, 231 and 252) | Codex | L (1.5) | V-08a, V-06. Independent of A to D | merged (#700) |
| V-11 | The workspace trimmed: `conduitd.yaml` (`role`, `identity`, `storeDirectory`, `secretsDirectory`); `conduitd controller init` on a new store, generating the trust domain (at least 128 random bits, kept in the store; `--trust-domain` dropped); the store behind a small interface; the new store marker and epoch; `conduitd run` | Codex | XL (2.5) | V-02 | merged (#676) |
| V-11s-a | The SQLite crate, on its own. **Beside** | Codex | L (2.0) | —; merges after V-02 | merged (#671) |
| V-11s-b | SQLite wired in; one suite on both stores; the default at the switch only if merged by its cut-off (section 1). **Beside** | Claude | M | V-11, V-11s-a | merged (#686) |
| V-12 | Types and packages: `machine:` required; `protocols:`. The `login` key and the `remote` grammar's removal are V-12r's | Codex | L (2.0 with V-12p) | V-02, V-03a, V-04 | merged (#680) |
| V-12p | The kept packages' Types restated; merged with V-12 | Codex | M | V-04 | merged (#680) |
| V-12r | V-12's Part B: the executed `remote` grammar removed; `toolsDirectory` removed; the Agent's `login` key (`loginResource` becomes `login`) | Codex | M | V-12 | merged (#687) |
| V-13 | Machines I, Part A: registration, `host:`, placement naming a Machine, root's default Conduit to each Machine, first start from `conduitd.yaml` | Codex | XL (about 2.6) | V-12, V-05, V-11 | merged (#692) |
| V-13b | Machines II, Part A only. Machine reports, readiness, the "Conduit's alone" mark and Machines in `list` and `inspect` (items 207 and 238). Admission belongs to V-13d | Codex | L to XL (about 1.9 with a rebase) [estimate] | V-13, V-16b | merged (#698) |
| V-13d | Machines II, Part B. Pending guest admission, signed admit or refuse, restricted evidence, changed reports invalidating approval and neighbor notices (items 207, 222, 223 and 243) | Codex | XL [estimate] | V-13b, V-08b, V-08t and V-18a. Waits for admission scope (Q1), when to ask or notify again (Q3) and which reported facts inspectors see (Q4) | not started |
| V-13r | Machines I, Part B. Part 1 deletes the Pool-entry code and schemas, PLC-013 with `shared-host.v1`, PLC-024, ENR-010 and PRV-015 with `place.v1` (items 207 and 230) | Codex | L | V-13, after V-25 | merged (#696) |
| V-13rc | Machines I, Part B. Part 2 moves the commit that creates the store into first start (items 207 and 238). **May slip** past the switch. Due before v0 | Codex | M to L [estimate] | V-13r, V-16b | merged (#699) |
| V-13s | The Resource `store` of the Pool `core`, made at first start: inspectable, reachable by Conduits like any Resource, its size reported | Codex | XL (about 3.0 with a rebase, item 207) [estimate] | V-13, V-16b | not started |
| V-14 | Cut A. Conduit grammar by `protocol:`, held offers and operation identity, the secret-only form and CEL checks on `when:` at registration. Refuse restricted use without its enforcer (item 216, owner, 2026-12-14) | Codex | XL (about 2.8) [estimate] | V-13, V-06, V-16b, V-13r. Start independently of V-13b Part A. Prefer to merge after it so cut A can rebase over its reports and projections | in progress |
| V-14m | V-14 cut C. Check the placer's own Conduit to the Machine at registration and at every start, including restart and retirement. Keep the original sender even after setup ends. Root may close its default, blocking new placements until it opens another (items 148 and 216) | Codex | XL (about 1.5) [estimate] | V-14 | not started |
| V-14l | V-14 cut B. The machine role decides locally on per-grant lease state, records before invocation, checks again at send and acts on a pushed close. Cover lapse, renewal and inspection per restriction (items 164 and 216). **Beside** unless V-24 needs that state. Land before Network, never between A and C | Codex | XL (about 1.6) [estimate] | V-14, V-13b | not started |
| V-15 | Requests trimmed; the plan-and-apply operations and `purge.v1` deleted. **May slip** | Codex | M | V-02 | not started |
| V-16a | Controller Instances, cut A. One live Instance per object, a durable ID and end cause, `start-instance.v1` with V-14m's placement check, stop and end evidence in place of `Running`. On recovery restart Resources once and leave Agents waiting (items 66, 216 and 252) | Codex | XL (about 3.5 plus 0.5 in reserve for the launch contract) [estimate] | V-14m, V-08a. Merge after V-16b and V-26, with V-16g's certificate check in place | not started |
| V-16v | V-16a cut V. Authorized Instance inventory and evidence for actual isolation and restrictions, including mounts, socket holders, hidden members and unknowns. V-24 supplies real Docker evidence (items 151, 248 and 252) | Codex | XL (about 1.5) [estimate] | V-16a, V-13b. Can run alongside V-17a | not started |
| V-16t | V-16a cut T. Broader retirement, cleanup and reconciliation, including name reuse and races between removal and a successor starting. Required before the switch (item 248, owner, 2026-12-14) | Codex | XL (about 1.5) [estimate] | V-16a | not started |
| V-16b | The machine role, built in: the runner keyed by Instance; lease and epoch fields, an Instance ending as `lease-ended` when its lease lapses; the server gate as the kit has it | Codex | XL (about 3.0, items 198 and 207) [estimate] | V-02, V-11, V-08a | merged (#695) |
| V-16g | The server gate over TLS. Pin the bridge to each Instance's certificate and reject reuse. The estimate assumes V-26 and V-16a remove the controller address from provider launches (items 198 and 212) | Codex | M to L (about 1) or L to XL (about 2 with the contract work) [estimate] | V-02, V-11, V-08a. Await the launch contract choice (Q26) | not started |
| V-17a | Secrets, cut A. Check the repository Resource's own secret-read grant, authorize and record the read from `secrets-file` before start and keep the result private. Fail closed on incomplete delivery (items 72, 245 and 252) | Codex | L to XL (about 2) [estimate] | V-14m, V-16a, V-16b, V-26 | not started |
| V-17e | V-17a cut E. The trusted git gateway applies the credential only at the final send for that Instance, destination and operation. Prove revocation of the git grant, lapse, rotation, erasure and proxy death (items 216, 245 and 252) | Codex | L to XL (about 1.5) [estimate] | V-17a and the agreed V-23 receiver contract. Merge after V-23 | not started |
| V-17b | Logins, cut G. One real `login` link through a same-Machine filesystem Conduit. Share one login Resource and volume per model account and Machine. Prove that closing one Agent's grant leaves the other working (items 17, 216 and 252) | Codex | XL (about 3 with a rebase) [estimate] | V-14, V-07, V-12r. Schedule after V-20b [default] | not started |
| V-17k | V-17b cut K. Keyed discovery and one selected sign-in callback through the dispatcher. Refuse the wrong revision and keep evidence private (items 231 and 252) | Codex | M (about 1) [estimate] | V-20b and the agreed V-17b interface. Can overlap G | not started |
| V-17d | V-17b cut D. Signed, scoped device-code sign-in through the real login Instance. Check the model account, undo a mismatch and cover handoff, expiry, retry and lapse acknowledgment. Only clients of the initiating Interface and root may read the code (items 218, 231, 232 and 241, owner, 2026-12-14) | Codex | XL (about 2.5) [estimate] | V-17b, V-17k, V-16a, V-08b, V-08t, V-18a | not started |
| V-18a | The controller's client API. Require an admitted client on the owner-only socket, retiring root's helper. Until then the helper may read secrets only for testing (D-37, HOW-WE-WORK rule 48). Serve every controller operation over plain HTTP per D-46. Test parity with MCP's checks, decisions and records, and RFC 9457 errors. Bind remote credentials to the device, with the remote route in Network (items 232 and 245, owner, 2026-12-14). Enforce freeze and protect code reads. Let clients of the same Interface hand off long tasks, supply input, detach, wait and cancel. Enroll, list and revoke confirmers, renew recovery codes and protect the last root key. The controller writes the prompt and checks a signed challenge bound to the act's hash, requester, expiry and nonce. First enrollment and codes at `conduitd controller init`, console recovery by `conduitd confirmer recover [--admit-client NAME [--fingerprint FP]]` (items 228 and 242) | Codex | XL (about 3.5 including 1 for HTTP and tests) [estimate] | V-08b, V-08t, V-02, V-11 | not started |
| V-18p | Durable proposals for new Pools, Resources and Interfaces, including the seed Pools and Resources and the dispatch Interface. Validate documents, grants, lifetimes and any single-use invitation. Proposing changes nothing. Recheck approval rights for every kind and apply the exact signed bundle once as the approver, all or nothing. Test races, replay, expiry and denials with reasons (items 236, 237 and 239, owner, 2026-12-14) | Codex | XL (about 2.5) [estimate] | V-08b, V-08t, V-08p, V-18a, V-13s, V-14m | not started |
| V-18i | Interface lifecycle beyond the trial. Prove recorded root transfer, replacement of a delegated steward, key rotation and compromise, client exit and retirement across Interfaces. Keep each path closed until proved. Finish before V-29 (items 217, 228 to 235, 242 and 248, owner, 2026-12-14) | Codex | XL (about 2.5) [estimate] | V-18p | not started |
| V-18e | `conduit-client`, the crate shared by the CLI and the app. Handle admitted credentials, typed HTTP calls over the socket, challenges, tasks and errors (items 232 and 245) | Claude 2; Codex until it is signed in | M | V-02, V-08b, V-08t | not started |
| V-18k | The Mac's confirmer key: a helper that enrolls a Secure Enclave key behind Touch ID or the login password, and signs a challenge | a Claude subagent, since a container cannot reach the Secure Enclave | M | V-08b | not started |
| V-18b | The seed's commands, in the one binary installed also as `conduit`: `apply`, `remove`, `list`, `inspect`, `close`, `call`, `records`, `pending`, `answer`, `machine list`, `inspect` and `admit`, `instance list` and `start`, `value set`, `secret set`, `package install`, `sign-in`, and the confirmer commands `conduit confirmer enroll`, `list`, `revoke` and `renew-codes` ("conduit confirmer", owner, 2026-12-13); JSON lines; each refusal naming its rule. Show evidence and device codes only to authorized clients. Confirm approvals with a confirmer key (items 231, 237 and 239). Include `conduitd run`, `start`, `stop`, `status` | Claude 2; Codex until it is signed in | L | V-18a, V-18e, V-18k, V-18p. Check V-13d and V-16v before merge | not started |
| V-18f | The change feed. One durable, append-only journal per Fleet in commit order for pending actions, Instance states, Machine status and records. Clients page through history and tail it over HTTP/2 or HTTP/3 with Server-Sent Events (SSE) from the same opaque cursor, with long polling as fallback. Agents use MCP subscriptions and the same cursor read. Deliver at least once and apply each event once by ID. Reauthorize each page, stream and reconnect. Cut reads and pushes on freeze or revocation. A frozen client needs an explicit thaw and a fresh check. Disconnecting leaves the turn running (item 250, owner, 2026-12-14) | Claude 2; Codex until it is signed in | M | V-18a, V-18e. Check V-13d and V-16v before merge | not started |
| V-18w | The external dispatch and completion client uses its own admitted Interface, with policy on an existing workflow provider. Charge bounded assignments on dispatch, honor close and wake the coordinator on completion. Retire the waiter, handler and preflight scripts (items 153, 177, 179, 218 and 242) | Codex | M | V-08b, V-08t, V-08p, V-18a, V-18e, V-18p | not started |
| V-19 | Start `conduitd` at login under launchd from a retained, revision-matched build. Keep the Mac awake during Agent turns (items 191 and 192, owner, 2026-12-13). Packaging belongs to V-19p (item 219, owner, 2026-12-14). **May slip** | Codex | M (items 198 and 207) [estimate] | V-11, V-13. Q3 still gates the launchd test and whether its evidence is required for merge (item 198) | not started |
| V-20a | `agent` and `agent-codex` reset: accepts Codex clients in the tested stable 0.177.x range; its own sandbox off only inside a container; the shared wrapper crate is V-20c's. Ranked first | Codex | L (2.0) | V-04, V-07, V-02 | merged (#691) |
| V-20b | Codex device login inside a container into the model account's login volume. Verify the executable and image digest. Return the code privately to V-17d for display by V-18b, never to an Agent. Notify the owner before the first real run and check device-code eligibility (items 101, 193, 203 and 231). Ranked first | Codex; its Docker-window run by a Claude subagent | L to XL (2 to 2.5, allow 2.25) [estimate] | V-20a. Docker proof on V-21's image after its S7 window | not started |
| V-20c | The shared wrapper crate in `packages/agent`, as a library [default]. **Beside**; before V-34a | Codex | M | V-20a | not started |
| V-21 | Images. Worker with plugins and telemetry off [default], Envoy by digest and a base image with a supervisor. Ranked first. S7 waits for a Docker window ahead of V-20b's test (items 203, 205 and 238) | Codex | L (1.5) [estimate] | V-20a | in progress |
| V-21b | The wrapper's Linux program built for `linux/arm64` in the pinned Rust image and packed per pair; the Types' `platforms` matched to the pairs built. Ranked with the Docker branch, not ahead of V-20b | Claude | S | V-12, V-21 | not started |
| V-22a | The walking skeleton: one container through the runner, the `docker` package and the server gate | Claude | L (1.5) | V-02 | merged (#701) |
| V-22 | The docker provider: volumes, internal networks, worker and proxy containers, neighbors and socket holders, no bind mounts; a lifetime default, an Instance past it ending as `expired`; `exited` (with `exitCode` and `signal`) and `out-of-memory` detected | Claude | XL | V-16b, V-21, V-21b, V-16g, V-26, V-22a (items 203 and 252) | not started |
| V-23 | The `egress` package: one Envoy per Instance; whole-host passthrough; the git gateway; an Instance stopped, as `proxy-exited`, when its egress proxy dies | Claude | M | V-22, V-06; merges after the ruleset on `main` and the repository-scoped token | not started |
| V-24 | The controller's Docker integration. Prove admission of `mac-docker`, image and certificate pins, disk floor, folder mounts and unmounts, shared device-code login and leased egress. With two live grants, close one, stop its next use on receipt, keep the other working and prove expiry if delivery fails (items 164, 203 and 216) | Claude | XL | V-16a, V-16v, V-17a, V-17e, V-17b, V-17d, V-13b, V-13d, V-18p, V-22, V-23. Require V-16t if it changes these paths and V-14l only if the egress files need its per-grant state. Merge after V-20b and the ruleset on `main` and repository-scoped token | not started |
| V-25 | `github` reset; the name of its read front [default, set at the order] | Codex | S | V-06, V-12 | merged (#693) |
| V-26 | The provider kit and `secrets-file` reset: `start-instance.v1`; one secrets folder per Machine; `set-secret.v1` | Codex | L | V-08a, V-02, V-22a | not started |
| V-27 | Experiment 035's pre-registration: store recreations and the owner's minutes; after the new dogfood's own questions are answered | coordinator | S | V-01 | merged (#702) |
| V-29 | **The switch sitting**: the owner enrolls the first confirmer at `conduitd controller init`, the recovery codes printed once and kept offline; the trial order and the escape test; the register's other rows kept or deferred, one owing order at a time. In the coordinator's preparation for it, the register's policy key is turned to `refused`, so that from the switch a new promise needs a case [default] | owner | — | every input above; the ruleset on `main` and the repository-scoped token in place; device-code sign-in allowed for each model account; the register's switch checks (every promise has a case or a row; no row owed by a switch input) | not started |
| V-34r | Research for V-34a: Claude Code's sign-in in a headless container with the code kept to the owner's screen; its refresh, in place or by rename; the hosts to allow and refuse; its telemetry switches; a version pin; a non-root user. Text, no slot. **Beside** | coordinator | S | — | not started |
| V-34a | `agent-claude-code` on V-20c's shared wrapper crate; a Claude Code layer on V-21's base image; its container sign-in, the code shown only on the owner's screen. **Beside**: in the lowest ranks, pausing like the SQLite orders | Claude | M [estimate] | V-20c, V-21, V-34r | not started |

Of these 73 orders (V-01a and V-01b as one), 60 lead to the switch including V-29, 7 may
slip and 6 run beside the inputs. If V-24 needs V-14l, 61 lead to the switch and 5 run
beside them. V-15 and V-19 yield their Rust slots to switch inputs. Beside work left at
the sitting continues in phase 0 until V-30, then through the dogfood.

### After the switch, inside v0

| ID | What it does | Builder | Size | Depends on | State |
| --- | --- | --- | --- | --- | --- |
| V-39 | The cases still owed for behavior already built (the register's rows that name it), and the promise text trim; split by promise family after the switch ("Add V-39 now", owner, 2026-12-13) | Codex | about 16 to 30 order-days in all, split [estimate] | V-29 | not started |
| V-30 | `tracker` and `linear` reset; the first order through the dogfood, which ends phase 0 | Codex | M | V-29 | not started |
| V-14c | A Machine as a Conduit consumer. Check eligible endpoints and combined names, publish only to eligible Instances and record the supplying grant and sender. Prove CON-027, CON-035, OBJ-013 and the multi-sender part of ACC-038 (item 216, owner, 2026-12-14) | Codex | M (about 1) [estimate] | V-29, V-14l, V-14m | not started |
| P-GW | The gateway probe: the loopback half on the agreed terms; the client half in containers | coordinator | S | — | not started |
| V-31a | agentgateway, pinned, one per Instance, with its `ExtMcp` hook, aimed at the shared server gate; an unlisted tool hidden, and a call to it refused by name | Codex | M | V-30, P-GW | not started |
| V-31g | **The server gate fixed**: one session per server Instance, and MCP 2026-07-28 passes. The server gate is a combination, a program by default (owner, 2026-12-12): one crate builds a library and a program; the gateway package ships the program, which any Machine provider starts next to a server Instance; one suite covers both forms | Codex | M, may run L | V-30, P-GW | not started |
| V-31h | The gateway's guard, where the server gate meets the server: sampling and roots refused, older sessions' elicitations declined, each explicit and recorded | Codex | S | V-31g | not started |
| V-31b | Limits. Evaluate live `when:` conditions and `rate:` windows. The controller allocates quota slices across Machines, with Hook budgets and the usage guard joining at V-35 and V-35s (item 216, owner, 2026-12-14). Hold elicitations for the owner's app and return its answers (`input_required` on 2026-07-28 sessions), enforce `elicitation: agent`'s safety rule and record before passing | Codex | L, may run XL | V-31a, V-14l | not started |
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
| V-40 | Versioning from v0's release. Ship a compatibility record and checker with each release. `conduit upgrade check` shows what an update leaves behind. Check package host ranges, contract and interface revisions, store and role state markers and `role-wire/N` generations. Update the controller first and serve the current and previous generations (item 244, owner, 2026-12-14) | Codex | M | V-29 | not started |
| V-19p | Relocatable installation and D-54's replaceable gateway, egress and docker bundle, with `secrets-file` beside `conduitd` on Unix. Build once per platform with provenance, check the pinned digest on each Machine and test on a clean Machine (item 219, owner, 2026-12-14) | Codex | M allowance [default], pending a packaging estimate | V-29, V-26, V-22, V-23, V-31a, V-31g | not started |
| Linear | Linear in use through Conduit | Codex | M | V-30, V-31a, V-17c, V-36 | not started |
| Network | **The network stage**, about 12 orders. Controller TLS and CA. Remote clients pin the controller and prove possession of a device-bound credential with mutual TLS or a proof-of-possession token (item 245, owner, 2026-12-14). Network must provide mutual TLS for V-18d's read-only contributor trial (D-45, item 77, owner, 2026-12-12). Standalone machine role (`role: machine`), records kept while disconnected [default] and partition simulation covering close, lapse and renewal (MCH-031 to MCH-035, item 216). Join and admit (`conduit machine token`, `conduitd machine join`, `conduit machine admit`) with an SSH install route, `secrets-keychain` on macOS, trust-domain checks and export and import with a cross-store move test | Codex | about 15 order-days with the move [estimate] | V-29, V-14l | not started |
| Move | **The move to the Pi**: `conduitd export` on the Mac, `conduitd import` on the Pi; the epoch raised at the Pi's first start | owner, coordinator | inside the network stage's estimate | the network stage; V-34b, since only the coordinator may stay uncontained ("Count it as a worker", owner, 2026-12-13) | not started |
| V-38a | v0's gate, items 1 and 3: the scenario texts rewritten for Machines and Instances and run end to end, the first two with real Claude Code and Codex Agents [default] | coordinator, Codex | L [estimate] | V-31b, V-37a, V-37b, the network stage | not started |
| V-38b | v0's gate, item 2: a second implementation, on a different existing tool, for each provider contract that has only one; which contracts and tools is set at the order [default] | Codex | about 3 order-days [estimate] | V-29 | not started |
| V-38c | v0's gate, item 5: the authoring measurements against their baseline | coordinator | S | V-37b | not started |
| V-38 | **v0's gate**: the seven items run, and their records kept [default]; the register of promises with no case empty ("Owed by later orders only", owner, 2026-12-13) | coordinator | S | all above | not started |

Every order marked **may slip** in the first table finishes before V-38.

## 3. The critical path

The serial chain to V-24 takes **14.3 order-days** [estimate] before the final register checks
(items 216, 248 and 252).

**V-14 (A) → V-14m (C) → V-16a (A) → V-17a (A) → V-17e (E) → V-24**

The six orders take 2.8 + 1.5 + 4 + 2 + 1.5 + 2.5 days, including V-16a's half-day reserve.
Rounding each up to a twelfth gives 172 steps. The two register checks use the rest of the
174 available through 12-30 even with unlimited build capacity.

- **Placement and leases.** V-14l builds alongside V-14m after V-14 and V-13b. It never holds
  up V-14m or V-16a. If V-24 needs V-14l, only the work left at that point delays V-24.
  Otherwise its remaining register rows go to the owner at V-29 like other later work.
- **Containerization comes first.** V-21's Docker proof precedes V-20b's. V-22a → V-26 → V-22
  → V-23 → V-24 also needs V-21b and V-16g at V-22. V-26 and the certificate check must be
  ready when V-16a lands. V-17e can start on the agreed receiver contract before V-23 lands.
- **Login.** V-17b and V-17k can overlap after V-20b. V-17d needs both, V-16a and the signed
  client route. V-17d and V-16v both feed V-24.
- **Clients and admission.** V-08b releases V-18k. With V-08t it releases V-18a and V-18e.
  V-18a feeds V-13d and, with V-08p, V-13s and V-14m, V-18p. Both admission and proposals
  feed V-24. V-18p also feeds the CLI, dispatch and V-18i. All five spec cuts feed V-02b.
- **The sitting** waits for every input, including V-16t, V-18i, the CLI, feed and completion
  client, even if V-24 finishes first. The owner-held inputs are in section 6.
- **After the switch**, Network leads to the move and v0's gate. P-GW → V-31a → V-31b and
  V-31g → V-31h build the gateway. The app follows V-18c and the feed.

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
| Measuring the Mac alone for one day and reporting builds, merges and gate readings for the rental decision (item 63, section 2) | coordinator | Once after V-28, on delivery of the report |
| Measuring the second build computer's first day and re-estimating daily (item 248) | coordinator | V-29 |
| Order state kept by hand in this file | coordinator | Linear in use, then the app (V-36) |
| Docker windows: starting and quitting Docker Desktop around image builds and real-Docker tests; at most two cargo sessions while it runs, a session past two held by the coordinator's own wait at its next cargo call [default]; no merge gate in a window | coordinator | V-24 (`mac-docker` stays up) |
| The walking skeleton's real-Docker test, run in a window | coordinator | V-24 |
| Starting `conduitd` | coordinator | V-19 once installed and observed at login, at or after V-29 with V-16a's start evidence (item 219) |
| Keeping the Mac awake with `caffeinate` while work runs, stopped when the work stops ("Yes, while work runs", owner, 2026-12-13) | coordinator | V-19 once the coordinator's work runs as Agent turns through V-29 and V-30 (item 192) [default] |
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
8. **Windows.** The owner controls pause and resume. The WSL service starts only on the owner's
   explicit resume (item 191, owner, 2026-12-13). It never starts automatically, including at
   boot or sign-in.
   The second build computer in section 1 can help before the service lands.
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

The owner's open questions, each with what it blocks and when it is due, are kept in the
coordinator's private notes, not in this repository. Each is asked before the order it gates.
Answers move into `docs/decisions.md`, and this plan changes to match. These gate orders here:
- the ruleset on `main`, the repository-scoped token and the push route: settled this week ("This
  week", owner, 2026-12-13). The ruleset and the token gate V-23's and V-24's merges and V-29, and
  late clearance can delay the sitting. Until then the coordinator pushes every branch after
  gitleaks;
- the promise audit, and the compression of promises and decisions to their salient points, with
  the owner ("Let's audit now", owner, 2026-12-13): before V-02b's scope is set;
- the new dogfood's own questions: settled this week ("This week", owner, 2026-12-13), before V-27
  and the switch;
- the remaining switch questions, each with its brief (item 248, owner, 2026-12-14). They cover
  initial authority and creation, local proof and recovery, launch and secret delivery, repository
  evidence and the first real run.
