# Conduit v0: the plan

As of Sun 2026-12-13. This file holds v0's plan and the roadmap after it. The decisions in force
are in `docs/decisions.md` (cited here as D-NN); the spec alone binds behavior. The owner's words
are cited by date, as "(owner, 2026-12-12)". [default] marks a coordinator's proposal that the
owner may strike. [reading] marks the coordinator's reading of the owner's words. [estimate]
marks a size or a date from this plan's own model.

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
  Elicitations go to the owner's app. Tool definitions are pinned through agentgateway's hook
  (D-30).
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

The owner deferred three things past v0, each with its own entry in the decision log:
- Agents on cloud guests;
- the peer protocol;
- the cap on turns per Conduit, which is v1's.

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
Conduit", owner, 2026-12-12). The Claude Code reader follows once its container login route is
researched (V-34). At the sitting the owner enrolls the first confirmer at `conduitd controller
init`, and the recovery codes are printed once and kept offline (D-73).

The change feed is a switch input: "We should build it before the switch" (owner, 2026-12-12).

The store at the switch is SQLite only if its wiring has merged and passed the merge gate by about
12-28. Otherwise the switch starts on the file store ("Yes, but SQLite default at the switch",
owner, 2026-12-11), and the wiring finishes after it (V-11s-b, section 2).

The sitting is booked for **Thu 12-31, with Sat 01-02 as the fallback** (owner, 2026-12-11). It is
confirmed or moved about 12-20, on the measured pace.

At the switch, every accepted item not yet built is listed for the owner to defer or keep, and each
deferral gets its own entry in the decision log (D-02). Two points of the old log wait for the new
dogfood's design: DEC-058's scrubbing of records and DEC-179's rule on billed credits.

The switch cannot show:
- an order merged through the dogfood (V-30 is the first);
- MCP calls out of an Instance;
- limits;
- the merge gate and the merge through Conduit;
- the Claude reader, the usage guard or the app;
- asks, plan and apply, or discoveries;
- the network stage or the Pi.

### The dates

The model is a list scheduler over section 2's graph, starting Sat 12-12, the day the purge
started [estimate]:
- **Rates:** one rate per size (above); work every day except 12-24 and 12-25.
- **Limits:** at most three orders building Rust at once, with text orders beside them; the core
  stack is one serial chain.
- **Graph:** every order before the switch in section 2, with its size and dependencies. Switch
  inputs rank first. The orders that may slip rank next. The SQLite orders, V-15 and V-19 rank last
  and pause rather than hold a Rust slot.
- **The sitting:** the day after the last input.
- **The model also counts:**
  - V-01 as V-01a's 1.5 order-days, merging Sun 12-13 midday; V-01b is written beside it and
    counted only in the sensitivities;
  - V-02 at 2.0, its hook, guard and wire-name renames included: a scripted rename of about 13,400
    measured lines, plus the ID map's references;
  - V-11 at 2.0: L, plus half a day for `conduitd controller init` and the generated trust domain;
  - V-12 and V-12p as one order of 2.0;
  - V-13b and V-17b at 1.5 each: M plus half a day to rebase;
  - date limits: V-11s-a from 12-14; V-18e from 12-15, when the second Claude account is signed
    in; V-27 not before 12-21, after the new dogfood's own questions are answered;
  - merge order: V-02 after V-28, V-11s-a after V-02, V-24 after V-20b;
  - no limit on how many orders one builder carries at once (a sensitivity below).

| Case | Last switch input | Sitting |
| --- | --- | --- |
| **Best** (A): three Rust orders even while Docker runs | Wed 12-30 midday | **Thu 12-31**, the booked day |
| The core stack alone, with no capacity limit | Tue 12-29 midday | Wed 12-30 |
| **Planned** (W): Docker in set windows, Rust held at two in those half-days | Thu 12-31 midday | **Fri 01-01**, a day past the booking, inside the fallback |
| B: Rust held at two whenever a Docker order runs | Fri 01-01 evening | Sat 01-02, the fallback |
| Every order 1.3 times as long: A / W / B | 01-06 / 01-06 / 01-09 | 01-07 / 01-07 / 01-10 |
| 1.5 times: A / W / B | 01-09 / 01-12 / 01-12 | 01-10 / 01-13 / 01-13 |
| 1.6 times, the salvage studies' likely rate: A / W / B | 01-11 / 01-11 / 01-15 | 01-12 / 01-12 / 01-16 |
| Weekdays only: A / W / B | 01-07 / 01-08 / 01-11 | 01-08 / 01-09 / 01-12 |
| The purge merging Tue 12-15 instead of Sun 12-13: A / W / B | 01-01 / 01-02 / 01-03 | 01-02 / 01-03 / 01-04 |

- **Best: Thu 12-31.** **Planned: Fri 01-01**, a day past the booked Thu 12-31 and inside the Sat
  01-02 fallback. **Likely: about 01-02 to 01-07.** That range is case B, or orders taking 1.3
  times as long. It is 01-10 if both happen, and mid-January (01-12 to 01-16) at the salvage
  studies' likely rate.
- **Each row is one deterministic run.** The greedy scheduler is not monotonic: case W at 1.5 times
  ends a day after 1.6 times. Read neighboring rows together.
- **Sensitivities** [estimate]. Each changes one input; the sittings are for A / W / B.

  | Change | Sittings |
  | --- | --- |
  | none | 12-31 / 01-01 / 01-02 |
  | V-02 half a day longer (2.5) | 12-31 / 01-02 / 01-03 |
  | V-11 at 1.5, as if `controller init` and the trust domain cost nothing | 12-31 / 12-31 / 01-02 |
  | V-11 at 2.5 | 12-31 / 01-01 / 01-02 |
  | V-16a at 3.0 (the end causes) | 12-31 / 01-01 / 01-03 |
  | V-01b holding the purge's merge a day (V-01 at 2.5) | 01-01 / 01-02 / 01-03 |
  | The second Claude account signed in 12-17, not 12-15 | 12-31 / 01-01 / 01-03 |
  | At most two orders per builder at once | 01-01 / 01-02 / 01-05 |
  | The change feed beside, not a switch input | 12-30 / 01-01 / 01-02 |

  - Half a day more on V-02, a purge merge a day late, or a limit of two orders per builder moves
    the planned sitting to Sat 01-02, the fallback.
  - Each 10% the orders run over moves the switch about two to two and a half days.
- **These dates assume the purge merges Sun 12-13 midday.** Each day its merge slips moves every
  date about a day.
- **SQLite at the switch.** In this model its wiring misses 12-28 in every case and at every rate,
  because the client and confirmer orders share the three Rust slots. A sampled estimate of 12-12
  gave about even odds; it was not re-run. If the wiring misses, the switch starts on the file
  store, as decided.
- **Full v0** [estimate, by hand]: about early February with one Codex login, or late January with
  a second Codex login from the switch. It is late February to early March if orders take half
  again as long.
  - The count: about 30 order-days of orders after the switch (section 2's second table before
    v0's gate, SQLite's wiring included); up to 6 more for orders that slipped; about 5.5 for v0's
    gate (V-38a to V-38); and about 15 for the network stage and the move.
  - Codex carries about 40 of these, and its share sets the date. The gateway's orders (P-GW and
    V-31a to V-31s) are inside the count.

## 2. The orders

**How orders are built until the switch** (phase 0):
- **Builders:** both Codex and Claude implement, "both all the time, maximize speed" (owner,
  2026-12-11), with "3 Rust + text freely" (owner, 2026-12-11) as the limit.
- **Docker windows:** Docker runs only in set windows, with at most two Rust orders while it runs.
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
- **The build box is measured first** ("Measure first", owner, 2026-12-11). After V-28 merges
  (about Mon 12-14 evening in the model), the Mac runs alone for a day, and the coordinator then
  reports merges per day against orders built per day, from the merge gate's records. A box is
  rented only if merges fall behind.
- **CI** is a second opinion that never blocks.
- **After the switch:** orders run through the dogfood. The first is V-30, and with it phase 0
  ends.

**Builders:**
- **Codex**: direct Codex sessions on the owner's everyday login until V-30, then the dogfood's
  Codex worker.
- **Claude**: the coordinator's Claude subagents, for orders that need Docker or the whole suite.
- **Claude 2**: the second Claude account, which takes the client and UI orders. It runs natively
  on the Mac until Conduit can run it, and shares the three-Rust limit. "it’s a perfect task to give
  to another account along with the rest of the client/ui coding tasks" (owner, 2026-12-12). Codex
  stands in if it is not yet signed in.
- **Either**: a text order, given to whichever builder is free.

**State:** V-01a is built and V-01b written; both are in verification. Every other order is not
started.

### Before the switch

Rows marked **beside** are not switch inputs. Rows marked **may slip** may land after the switch.
"V-01" means V-01a and V-01b, merged as one change.

| ID | What it does | Builder | Size | Depends on | State |
| --- | --- | --- | --- | --- | --- |
| V-01a | The purge, in place: the tag; 777 files deleted; `engine/` renamed `conduitd/`; tools and the merge gate re-pointed; gitleaks required; CI trimmed | Codex | L | — | built, in verification |
| V-01b | `docs/decisions.md` (decisions in force), this plan and the root documents; stacked on V-01a, one merge once the merge gate passes and an independent review finds no blocking issue ("Merge after gate + review", owner, 2026-12-13); the owner reads the log afterward, and anything wrong is fixed in a follow-up order | coordinator | M | V-01a | written, in verification |
| V-28 | The fast merge gate: nextest with a checked-in configuration; tests chosen by reverse dependencies over one build; a cheaper freshness rebuild; JUnit times per gate record; `plan/` and its six slow test programs dropped | Codex | L | V-01 | not started |
| V-02 | The glossary pass and the promise-ID map, one scripted, invertible change over spec, controller, cases and packages: object, controller, channel, system, `core`, the usage guard; "controller operation" and "hook"; the usage guard's `allow` and `hold`; the `modelAccount` wire names; the crate names (`conduit-controller`, `conduitd`); `secret.v1`; `secrets-file` and `secrets-keychain`; `CONDUIT_HOME`; the 81 movers renumbered; whole promises deleted; a check refusing any ID used at the tag; the renamed old suite must pass | Codex | L (2.0) | V-01; merges after V-28 | not started |
| V-02b | Spec README, the ID rule, the reworded preservation test 9, the generated ID index, `definitions.md`. **May slip** | either | M | V-02 | not started |
| V-03a | The 450 core-tier cases retired after their harvest list; files unit tests read moved into crate fixtures | Codex | M | V-02 | not started |
| V-03 | The conformance runner adapted; until it lands, new cases are written but not run. **May slip** | Codex | L | V-03a | not started |
| V-03b | The 242 language-tier cases on the new format. **May slip** | Codex | M | V-03, V-04 | not started |
| V-04 | Spec, the language base: `machine:`, `protocols:`, `isolation`, "placed" and "runs", a Type "offers"; the casing rule (kinds PascalCase, keys camelCase, values lowercase with hyphens); the breaking-change rule binding from the switch | either | M | V-02 | not started |
| V-05 | Spec, Machines and Instances: the neighbors mark; isolated, shared or native; the restart rule; Instance IDs and states; the lease; the epoch, raised at the first start on a moved (imported) store; end causes (`endCause`, `endMessage`, `exitCode`, `signal`; `stopped` to `proxy-exited`); the trust domain generated at first start | either | L | V-02 | not started |
| V-06 | Spec, Conduits and protocols: CEL `when:` and `rate:`; sampling and roots out of v0; reach, not flow, and the trifecta warning; the placer's Conduit to a Machine; a folder grant's end | either | L | V-04, V-05 | not started |
| V-06p | Spec, peer systems, words only: core's `peer.v1` Resource; an Interface for the peer acting here; imported Resources (`import:` in place of `machine:`); what the owner's root Interface may do in the owner's other system; `pair` and the `peer` commands; first trust by a typed fingerprint. **May slip** past the switch, not past v0 | either | M | V-05, V-06, V-02b | not started |
| V-07 | Spec: lifecycle, operations, records, pending actions, secrets; logins (one login volume per model account per Machine, signed in by device code); who may read a secret; the write behind `conduit secret set`; `condition.v1`'s values lowercase with hyphens (`sign-in-undone`; statuses `true`, `false`, `unknown` [default]) | either | M | V-04, V-05 | not started |
| V-08a | Spec, interface I: `start-instance.v1`, the attach stream, conduitd's two roles | either | M | V-05 | not started |
| V-08b | Spec, interface II: the client API; the owner-only socket; **confirmer keys: controller operations to enroll, list and revoke confirmers, a confirmation challenge and its answer, every person-only act taking a confirmation**; long turns; the device code shown only to an admitted client | either | L | V-06, V-07 | not started |
| V-11 | The workspace trimmed: `conduitd.yaml` (`role`, `identity`, `storeDirectory`, `secretsDirectory`); `conduitd controller init` on a new store, generating the trust domain (at least 128 random bits, kept in the store; `--trust-domain` dropped); the store behind a small interface; the new store marker and epoch; `conduitd run` | Codex | L (2.0) | V-02 | not started |
| V-11s-a | The SQLite crate, on its own. **Beside** | Codex | L (2.0) | —; merges after V-02 | not started |
| V-11s-b | SQLite wired in; one suite on both stores; the default at the switch only if merged by about 12-28. **Beside** | Claude | M | V-11, V-11s-a | not started |
| V-12 | Types and packages: `machine:` required; `protocols:`; the Agent's `login` key; the executed `remote` grammar removed | Codex | L (2.0 with V-12p) | V-02, V-03a, V-04 | not started |
| V-12p | The kept packages' Types restated; merged with V-12 | Codex | M | V-04 | not started |
| V-13 | Machines I: registration, `host:`, placement naming a Machine, root's default Conduit to each Machine, first start from `conduitd.yaml`; Pool-entry code deleted | Codex | L | V-12, V-05, V-11 | not started |
| V-13b | Machines II: admission as a pending action; the "Conduit's alone" mark; Machines in `list` and `inspect` | Codex | M (1.5 with a rebase) | V-13 | not started |
| V-14 | Conduits with `protocol:`: operations per protocol; `when:` checked at registration; leases handed to the machine role | Codex | L | V-13, V-06 | not started |
| V-15 | Requests trimmed; the plan-and-apply operations and `purge.v1` deleted. **May slip** | Codex | M | V-02 | not started |
| V-16a | Instances in the controller: the record with its end cause; the `Running` condition replaced by the Instance's state and end cause; one live per object; `start-instance.v1`; merged with V-16b and V-26 | Claude | XL | V-14, V-08a | not started |
| V-16b | The machine role, built in: the runner keyed by Instance; lease and epoch fields, an Instance ending as `lease-ended` when its lease lapses; the server gate as the kit has it, over TLS with per-Instance certificates | Codex | XL | V-02, V-11, V-08a | not started |
| V-17a | Secrets, the seed's part: injection at the egress proxy while the Instance runs; the seed's store is `secrets-file` | Codex | M | V-16a, V-16b, V-14 | not started |
| V-17b | Logins: the `login` key; the controller's side of device-code sign-in into a login volume | Codex | M (1.5 with a rebase) | V-14, V-07 | not started |
| V-18a | The client API in the controller: the owner-only socket; person-only acts refused to root's helper; long turns (detach, wait, cancel); the device code; **confirmer keys: enroll, list, revoke; a challenge bound to the exact act (its hash, the requester, an expiry, a nonce); the controller's own prompt text; the signature checked; the first confirmer and the recovery codes at `conduitd controller init`** | Codex | XL | V-08b, V-02 | not started |
| V-18e | `conduit-client`, the client crate the CLI and later the app link: the client key, the socket, the typed calls, answering a challenge | Claude 2 | M | V-02 | not started |
| V-18k | The Mac's confirmer key: a helper that enrolls a Secure Enclave key behind biometrics (Touch ID), with the login password as its fallback [default], and signs a challenge | Claude 2 | M | V-08b | not started |
| V-18b | The seed's commands, in the one binary installed also as `conduit`: `apply`, `remove`, `list`, `inspect`, `close`, `call`, `records`, `pending`, `answer`, `machine list`, `inspect` and `admit`, `instance list` and `start`, `value set`, `secret set`, `package install`, `sign-in`, and the confirmer commands under `client` [default: `conduit client confirmer enroll`, `list` and `revoke`]; JSON lines; each refusal naming its rule; person-only acts confirmed with the confirmer key; `conduitd run`, `start`, `stop`, `status` | Claude 2 | L | V-18a, V-18e, V-18k | not started |
| V-18f | **The change feed**, a switch input: pending actions added or answered, Instance states, Machine status, records appended; MCP notifications on the open session, polling as the fallback [default] | Claude 2 | M | V-18a, V-18e | not started |
| V-19 | `conduitd` under launchd. **May slip** | Codex | S | V-11 | not started |
| V-20a | `agent` and `agent-codex` reset: Codex pinned; its own sandbox off only inside a container; the shared wrapper crate in `packages/agent`, as a library [default] | Codex | L | V-04, V-07, V-02 | not started |
| V-20b | Sign-in inside a container: Codex's device login into the model account's login volume; the code shown on the owner's screen, never to an Agent; the owner told before its first run | Codex | M | V-20a | not started |
| V-21 | Images: the worker image, with plugins and telemetry off [default]; Envoy by digest; a base image with a supervisor | Claude | M | V-20a | not started |
| V-22a | The walking skeleton: one container through the runner, the `docker` package and the server gate | Claude | M | V-02 | not started |
| V-22 | The docker provider: volumes, internal networks, worker and proxy containers, neighbors and socket holders, no bind mounts; a lifetime default, an Instance past it ending as `expired`; `exited` (with `exitCode` and `signal`) and `out-of-memory` detected | Claude | XL | V-16b, V-21, V-26, V-22a | not started |
| V-23 | The `egress` package: one Envoy per Instance; whole-host passthrough; the git gateway; an Instance stopped, as `proxy-exited`, when its egress proxy dies | Claude | M | V-22, V-06 | not started |
| V-24 | The controller's Docker side: `mac-docker` admitted; folder mounts; each login volume signed in by device code; a disk floor; leases in the egress files | Claude | XL | V-16a, V-17a, V-17b, V-13b, V-22, V-23; merges after V-20b | not started |
| V-25 | `github` reset; the name of its read front [default, set at the order] | Codex | S | V-06, V-12 | not started |
| V-26 | The provider kit and `secrets-file` reset: `start-instance.v1`; one secrets folder per Machine; `set-secret.v1` | Codex | L | V-08a, V-02 | not started |
| V-27 | Experiment 035's pre-registration: store recreations and the owner's minutes; after the new dogfood's own questions are answered | coordinator | S | V-01 | not started |
| V-29 | **The switch sitting**: the owner enrolls the first confirmer at `conduitd controller init`, the recovery codes printed once and kept offline; the trial order and the escape test | owner | — | every input above; the ruleset on `main` and the repository-scoped token in place; device-code sign-in allowed for each model account | not started |

Of these 44 orders, 36 are switch inputs, 6 may slip (V-02b, V-03, V-03b, V-06p, V-15, V-19) and 2
run beside (V-11s-a, V-11s-b). The SQLite orders and V-15 and V-19 pause rather than hold a Rust
slot.

### After the switch, inside v0

| ID | What it does | Builder | Size | Depends on | State |
| --- | --- | --- | --- | --- | --- |
| V-11s-b | If the wiring missed 12-28: it keeps the lowest rank, pauses through the sitting, finishes as phase-0 work until V-30, then through the dogfood. The dogfood's store is then recreated once on SQLite at a quiet point the owner picks, before the move [default] | Claude | M, started before | V-11, V-11s-a | not started |
| V-30 | `tracker` and `linear` reset; the first order through the dogfood, which ends phase 0 | Codex | M | V-29 | not started |
| P-GW | The gateway probe: the loopback half on the agreed terms; the client half in containers | coordinator | S | — | not started |
| V-31a | agentgateway, pinned, one per Instance, with its `ExtMcp` hook, aimed at the shared server gate; an unlisted tool hidden, and a call to it refused by name | Codex | M | V-30, P-GW | not started |
| V-31g | **The server gate fixed**: one session per server Instance, and MCP 2026-07-28 passes. The server gate is a combination, a program by default (owner, 2026-12-12): one crate builds a library and a program; the gateway package ships the program, which any Machine provider starts next to a server Instance; one suite covers both forms | Codex | M, may run L | V-30, P-GW | not started |
| V-31h | The gateway's guard, where the server gate meets the server: sampling and roots refused, older sessions' elicitations declined, each explicit and recorded | Codex | S | V-31g | not started |
| V-31b | Limits: `when:` and `rate:`; tool definitions pinned through the hook (D-30); elicitation to the owner's app, held and then handed back (`input_required` on 2026-07-28 sessions); `elicitation: agent` with its safety rule; a record before passing | Codex | L, may run XL | V-31a | not started |
| V-31s | A stdio bridge for Codex workers; `MCP_PROTOCOL_NEGOTIATION=auto` for Claude Code Agents [default] | Codex | S | V-31g; the clients' container runs | not started |
| V-32 | The merge gate as a Resource on `mac-docker`, and a darwin merge gate | Codex | M | V-29 | not started |
| V-33 | `github`'s server Type; merges through root's Conduit with a repository-scoped token | Codex | M | V-25, V-30 | not started |
| V-34 | `agent-claude-code` on the shared wrapper crate; its container sign-in route, researched first; the Claude Code reader as a container Agent | Codex | L | V-29 | not started |
| V-35 | The usage guard reset (its words and verdicts renamed in V-02); its tests' fixtures rebuilt | Codex | M | V-34, V-18b | not started |
| V-18c | The `conduit-cli` crate and the rest of the commands | Claude 2 | M | V-29 | not started |
| V-18h | Confirmers, the rest of v0: security keys over CTAP2; later devices approved from an enrolled one; cross-device approval with the controller's text and a number match | Claude 2 | L [estimate] | V-18a, V-29 | not started |
| V-18d | A read-only Interface for a contributor's trial: status, records and pending actions, never root; after mutual TLS for remote clients | Codex | M | V-18a, the network stage | not started |
| V-36m | One small order: Codex builds the same screen in both app stacks, measured [default] | Codex | S | V-29 | not started |
| V-36 | **Conduit's app**: a Rust core, then a hardened Tauri 2 shell (owner, 2026-12-12), in three stages: screens on fixtures; the live client, with confirmations, tray and notifications; signing and the bundle. Each window calls only its own commands; an act's details come from the pending action, never the page; an ask grant takes a one-click native dialog | Claude 2 | L, may run XL | V-18c, V-18f, V-36m | not started |
| V-13c | Machines III: discoveries, Machine retirement, `machine lost` | Codex | M | V-29 | not started |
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
| Move | **The move to the Pi**: `conduitd export` on the Mac, `conduitd import` on the Pi; the epoch raised at the Pi's first start | owner, coordinator | inside the network stage's estimate | the network stage; V-34, since only the coordinator may stay uncontained [reading] | not started |
| V-38a | v0's gate, items 1 and 3: the scenario texts rewritten for Machines and Instances and run end to end, the first two with real Claude Code and Codex Agents [default] | coordinator, Codex | L [estimate] | V-31b, V-37a, V-37b, the network stage | not started |
| V-38b | v0's gate, item 2: a second implementation, on a different existing tool, for each provider contract that has only one; which contracts and tools is set at the order [default] | Codex | about 3 order-days [estimate] | V-29 | not started |
| V-38c | v0's gate, item 5: the authoring measurements against their baseline | coordinator | S | V-37b | not started |
| V-38 | **v0's gate**: the seven items run, and their records kept [default] | coordinator | S | all above | not started |

Orders that slipped past the switch (any of V-02b, V-03, V-03b, V-06p, V-15, V-19) finish before
V-38.

## 3. The critical path

- **The core stack**, serial, because its orders write the same core files:
  V-01 → V-02 → V-04 → V-12 (with V-12p) → V-13 → V-14 → V-16a (with V-16b and V-26) → V-17a →
  V-24 → V-29.
  - It is 15.5 order-days. From Sat 12-12 it ends Tue 12-29 midday with no capacity limit at all,
    so nothing but a shorter stack order or an earlier start brings the switch before Wed 12-30.
- **The Docker branch:** V-05 → V-07 → V-20a → V-21 → V-22 → V-23 → V-24, 14.5 order-days counted
  from V-01, as the stack is.
  - It also runs through V-11 → V-16b → V-22 (14.0) and through V-08a → V-26 → V-22.
  - V-20a → V-20b feeds V-24's merge.
  - In the planned case V-24 is the last input.
- **The client path:** V-05 → V-06 → V-08b → V-18a → V-18b, and V-18a → V-18f. Under three Rust
  slots it is the last input in the best case, half a day after V-24. V-18e and V-18k feed V-18b
  from the second Claude account.
- **Beside everything:** V-11s-a and V-11s-b take only Rust slots the inputs leave free.
- **Off the path:** V-02b, V-03, V-03b, V-06p, V-15 and V-19 may slip. V-27 is small; it waits for
  the new dogfood's own questions.
- **After the switch, to full v0:**
  - The longest chain is the network stage, then the move, then v0's gate (V-38a, V-38).
  - The gateway chain is P-GW → V-31a → V-31b, 3.0 order-days, with V-31g → V-31h beside it.
  - The app chain is V-18c → V-36, on the second Claude account.

The re-date about 12-20 uses the measured pace of V-01, V-02 and V-12, and the logins' pauses.

## 4. The hand-step ledger

Each step is done by hand until the order named retires it.

| Hand step | Who | Retired by |
| --- | --- | --- |
| Starting each order: a direct Codex session or a Claude subagent in a fresh clone | coordinator | V-29 (worker Instances); for good at V-30 |
| Staging, committing and pushing each order, since Codex's sandbox keeps `.git` read-only: Codex deletes and moves files with plain file operations, and the coordinator stages and commits them under the work-order identity | coordinator | V-30 (the worker commits) |
| The blind code read, by a second Codex session | coordinator | V-30 (the verifier Instance) |
| The blind text read, by a Claude session | coordinator | V-34 (the Claude Code reader) |
| Keeping the merge gate's fixed clone and running the merge gate there; loading the merge gate's cache job if V-28 keeps it | coordinator | V-32 |
| Putting the pinned gitleaks on `PATH` for the merge gate and checking its version first, since the gate's `secrets` row is required and fails without it | coordinator | V-32 [default] |
| Merging after the merge gate: squash, pull request, the check that `main` is the gated base plus the squash | coordinator | V-33 |
| The build box's day of measurement and its report | coordinator | done once, after V-28 |
| Order state kept by hand in this file | coordinator | Linear in use, then the app (V-36) |
| Docker windows: starting and quitting Docker Desktop around image builds and real-Docker tests | coordinator | V-24 (`mac-docker` stays up) |
| Test windows with a real Codex login file mounted read-only, a refresh blocked three ways, the login folder shared with Docker Desktop only for the window; the file is never read. Order texts say "an age check; expiry is covered by the proxy refusal and the override variables" [default] | coordinator | V-20b and V-24 (device code through Conduit) |
| The walking skeleton's real-Docker test, run in a window | coordinator | V-24 |
| Starting `conduitd` | coordinator | V-19 |
| Keeping the Mac awake with `caffeinate` while work runs, stopped when the work stops ("Yes, while work runs (Recommended)", owner, 2026-12-13) | coordinator | V-19 |
| Phase 0's hand steps run by the coordinator's own scripts, outside the repository | coordinator | allowed until the switch (owner, 2026-12-11); after it typed by hand [default], each until its order here |
| Person-only acts in tests, under the owner's testing exception: a typed `y`, test values only | coordinator | V-18a and V-18k for real acts; the exception ends when the owner withdraws it |
| Cleaning the test folders a full run leaks | coordinator | V-37f |
| The second Claude account running natively on the Mac | coordinator | V-34 (Claude Code as a container Agent) |
| Reading status from the CLI | owner, coordinator | V-36 |
| Asking the owner whether a model account is paused | coordinator | V-35 |
| Typing the tracker's Linear key into its Instance | owner | V-17c |
| Device-code sign-ins, confirmations, admissions, Docker settings, the repository ruleset and token | owner | kept by design. From V-24 sign-ins run through Conduit; from V-18a and V-18k, confirmations use a confirmer key |

## 5. After v0: the roadmap

In rough order. The owner's own deferrals each have an entry in the decision log (D-64 to D-66).
The timings of the rest come from their own decisions or are [default]; an accepted capability
among them gets its own entry when it is deferred (D-02).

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
   - Tool-definition pinning is in v0, through the hook (V-31b). Moving it to the first hosted MCP
     server is the coordinator's proposal, open with the owner.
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
    - Self-fencing, signed promotions, a witness and automatic failover ("extending this will be  a
      large focus of v1", owner, 2026-12-11, said of epoch fencing).
    - Duplicated controller stores, the owner's own idea.
    - The cap on turns per Conduit.
    - A typed state, and the long functions split.
13. **Studies named in the decisions.**
    - agentgateway taking over egress once a probe proves it, so each Instance runs one proxy.
    - A2A, ANP and NANDA, watched, none adopted.
    - The cost of keeping finished requests forever, before v1.
14. **The decision log and `HOW-WE-WORK.md` revisited** (D-01).

## 6. Open questions

The full list of the owner's open questions is kept in the coordinator's notes, outside this
repository. The list below is the set that gates orders in this plan, each with the order it gates
and when it is due. Each is asked before that order; answers move into `docs/decisions.md`, and
this plan changes to match:
- the D- log's size caps [default]: `docs/decisions.md` at most 64 KB and each entry at most 3,072
  bytes, `HOW-WE-WORK.md` at most 12 KB, as `tools/check_decisions.py` checks them. The log is
  about 450 bytes under its cap, so the first order that grows it past the cap raises the cap in its
  own change, and no entry is cut to fit;
- confirming or moving the switch sitting, on the measured pace: before V-29, about 12-20;
- the ruleset on `main` and the repository-scoped token: before V-23's and V-24's real push test
  and the switch, about 12-26;
- how the dogfood's store reaches SQLite if the wiring misses 12-28: about 12-20;
- the new dogfood's own questions: before V-27 and the switch, about 12-20;
- whether the coordinator's testing exception narrows to test systems, and to test values in the
  real system: before V-08b;
- the confirmers' command word, `conduit client confirmer` under the existing noun [default] or a
  new top-level word, which only the owner adds: before V-18b;
- whether a security key with a PIN is enrolled as a second confirmer: before V-18h;
- tool-definition pinning's timing: before V-31b;
- whether the second Claude account counts as a worker for the move, so that the move waits for
  V-34, as this plan assumes, or as the coordinator's: before the move;
- v0's gate, restated in the new words (section 1), for the owner to check: before V-38a;
- the owner's points to discuss before the network stage's spec (a `conduitd` service per OS, the
  tailnet and other links, paths, identity and TLS) and before the move (where the controller runs,
  the durability theory and epoch fencing).
