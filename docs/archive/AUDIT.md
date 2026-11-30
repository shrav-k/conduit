# Plan audit and refinement tracker

**Archived** under [DEC-187](../decisions/log.md#dec-187-2026-11-24-how-we-work-and-the-decision-log-are-in-force-now), as last kept: [ROADMAP.md](../../ROADMAP.md) holds the work, [HOW-WE-WORK.md](../../HOW-WE-WORK.md) the rules and the preservation tests, and [the decision log](../decisions/log.md) the owner's decisions; `tools/check_roadmap.py` still reads its action items.

Opened: 2026-11-05. State: 2026-11-12.

This tracker holds the state of the work, what waits for the owner, what is known to be open,
the priorities and the action items. The [roadmap](../../ROADMAP.md) holds the order of the work and
every experiment and probe. Neither binds: the [specification](../../spec/README.md) alone binds
behavior, [IN_FORCE.md](IN_FORCE.md) holds every other decision in force, including accepted
changes marked spec pending, and the [ledger](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-log.md) records the rulings. Ruling
1's external audit report is not kept as a file; its [findings](plan-audit-history.md#findings)
and this tracker's earlier sections are in [the tracker's history](plan-audit-history.md).

## Identifiers

A bare identifier in this document is one of the tracker's own:

| Prefix | Meaning |
| --- | --- |
| **A** | Action item |
| **Q**, **D** | Question and disagreement, in the [findings](plan-audit-history.md#findings) |
| **E** | Standing probe or comparison of the plan audit, E1 to E5, E8, E10 and E11, first worded in [its history](plan-audit-history.md#standing-probes-and-comparisons). Each is an action item now (A4, A5, A6, A7, A10, A19, A22 and A8), whose row is in the roadmap's [experiments and probes](../../ROADMAP.md#experiments-and-probes) and is written there as "probe E10 of the plan audit". The earlier ideas E0, E6, E7, E9 and E12 were superseded by A42, A14, A40, A43 and A34, whose rows are here |
| **S** | Scenario of the experiment program, in the [roadmap](../../ROADMAP.md#scenarios) |
| **P** | Priority, P0 to P3 |
| **LD** | [Layer decision](#layer-decisions) |
| **G** | Condition of the [readiness gate](../implementation/INDEPENDENT_BUILDS.md#readiness-gate), G1 to G11 |
| **DL** | Implementation-defined entry in [the specification](../../spec/implementation-defined.yaml) |
| **L** | Language defect, in the [register](../LANGUAGE_DEFECTS.md) |

Record-specific prefixes are in the ledger's [historical appendix](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-log.md#history-record-specific-id-prefixes). A promise ID, such as `CON-001`, names its file through the [specification contents](../../spec/README.md#contents).

## How to use this document

- An action item has one row here, in the roadmap, or in the [history](plan-audit-history.md). Its done-when is kept until met. Statuses are open, in progress, ruled, done, answered, dropped or superseded, with a note where needed; ruled means written as promises, with vectors still to come.
- Whoever starts an item records in progress, with the branch or pull request carrying it. Experiments keep fixtures and dated results under [experiments/](../../experiments/README.md); consult the [roadmap's register](../../ROADMAP.md#experiments-and-probes) before proposing one.
- Give the coordinator a dated report outside the tree. Findings go to `spec/` with fragments under `spec/changes/`, the decision log, ROADMAP.md or work orders. A behavior missing from `spec/` is a gap there.
- The ledger's status column changes when a later ruling changes a decision. Its historical appendices preserve the old wording. Promise counts in old records are as first written; current contents are in [spec/README.md](../../spec/README.md#contents).

**How the readiness gate reads (ruling 38, point 4).** The gate of two consecutive clean rounds
of cold reading is withdrawn: four rounds showed that reading alone does not reach it. The scenario reader found fifteen
gaps in each of rounds 3 and 4, where features specified apart meet, and round 5's readers who
walked scenarios on one engine and across machines reported 16 and 23. Convergence is judged
instead on two things: the latest round of readers reports no unsafe finding (judged on the read
after the first build), and the core and the conformance vectors agree with the promises (judged
on the build; they exist on S1, with gaps in the [manifest](../../conformance/manifest.yaml)).
Round 5's ten unsafe findings are fixed, and its fix verifiers classed none of theirs unsafe.
Round 6 reported two findings its reader classed as wrong and safety-critical: procedures that could not be followed
without breaking a general safety promise, a conflict round 5 classed as unsafe (M32); both are
fixed, so none is open, but round 6 was not clean.

**Unsafe.** A reader reports every finding, and marks as unsafe any by which an engine that keeps
every promise could grant access it should not, leak a secret, lose or repeat an effect, or
report a wrong result, and any such conflict between a procedure and a safety promise.

## Where things stand

| Item | State on 2026-11-12 |
| --- | --- |
| Specification | Draft; [contents](../../spec/README.md#contents), [coverage manifest](../../conformance/manifest.yaml), 494 portable vectors. Spec batch 1 is written (orders 036a to 038c): the Fleet family and access additions with their core package and schemas, the short form, refusals, pending actions, sign-in, enrollment and a browser login's return. What is ruled but not written is the spec pending lines of [IN_FORCE.md](IN_FORCE.md), each naming its batch or order. Builds follow the promises as written. |
| Checks and cold reads | Six rounds, none clean; all reported findings settled. [Round 5](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/reaudit/round-5/README.md) and [round 6](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/reaudit/round-6/README.md) preserve counts, decisions and limits. Text changed since has not been read cold in full. Model checking (A40): [experiment 012](../../experiments/012-model-checking/README.md) ran MC1 to MC7b on 2026-11-11, and its G5 account gives the standing of the 217 convention-layer safety promises. |
| First build | Increments 1 to 3 done. [Increment 4](../implementation/first-build/log-increment-4.md) is open: both authors completed T1 to T7 with real clients and failed the owner's authoring bar. Its simplification is written as batch 1, whose build (orders 039 on) is in progress; the S1 rerun runs on the build it pins, under ruling 71's bar, scored in two groups by [ruling 78](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-78/README.md), point 2. Order 070 removed finding 4-18's whole-state copies, except registration's four (the shell's library tests: 1900 s to 100 s); order 042 then added two, so registration copies the whole state at six sites. |
| Secrets and machines | Present in `spec/`; [secret reasoning](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/secrets/README.md), [multi-machine reasoning](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/multi-machine/README.md). Enrollment is in `spec/` (order 038b); the first half of its core, order 049a1, for the side branch `s3/m2`, is checkpointed unmerged after five rounds; the second half, 049a2 (PND-008's pending actions for enrollment and ENR-012's removal question), follows orders 047 and 048a and is not written. The Windows computer is the second machine (ruling 72), joined through an SSH provider and run as `conduit-run` (ruling 77); [the second-machine guide](../guides/second-machine.md) gives its setup. |
| Readiness gate | [G1 to G11](../implementation/INDEPENDENT_BUILDS.md#readiness-gate). The coordinator assessed G8 to G10 on 2026-11-11, under ruling 58 point 7, and found none met ([the assessment](../implementation/INDEPENDENT_BUILDS.md#current-assessment-of-g8-g9-and-g10)); it stays the coordinator's until G11. G1 to G7 have no current assessment: the last, confirmed before rulings 40 to 43, met none and partly G1 and G3, and is historical. Round 6 was unsafe; the next cold read judges G7. |
| Language defects | [First-sweep register](../LANGUAGE_DEFECTS.md): 48 language, 39 convention, 30 type contract, 50 conformance-document rows. The 30 type rows wait for their contracts. Counts and historical triage remain there; current coverage is in the manifest. |
| Independent builds | [Process](../implementation/INDEPENDENT_BUILDS.md) and [brief](../implementation/ENGINE_BUILD_BRIEF.md) drafted, not issued; `build-base` unpublished. The first build is separate (ruling 46). |
| Code and evidence | [Engine](../../engine/README.md), [packages](../../packages), [experiments](../../experiments/README.md). The packages: the two Agent packages, A63's first providers (its row below) and S2's and S4's scenario servers. The plans of S2 to S10 and A63 are written (orders 117 to 121). Current choices and limits are in [CONFORMANCE.md](../../engine/CONFORMANCE.md); no broader result is claimed. |
| How the work runs | Codex workers carry out the [work orders](../implementation/WORK_ORDERS.md) (ruling 48), dispatched by the admin session alone until the S1 rerun's pin ([ruling 78](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-78/README.md), point 1), and from the pin also by a lane coordinator (ruling 71); some run on the Windows computer over SSH (ruling 76, point 6). Since 2026-11-11 orders also run through Conduit's own Agents (A78, ruling 70): order 042, merged on 2026-11-12, is the first. When the Codex allowance runs out, the workers pause and the owner is told (ruling 71's later answer). |
| Publication | v0 gate in [ruling 47](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-47/README.md); ConduitLang chosen in [ruling 65](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-65/README.md). The owner's account steps wait in [the transition guide](../guides/move-to-conduitlang.md). |

### At the handover of 2026-11-12

Near the owner's usage limits, the coordinator hands the work to a new coordinator session. The
work stopped for that checkpoint with `main` at `57813f06`:

- Merged on 2026-11-12: order 042 (tombstones, lift, inventory and provenance; #264), the first
  order whose four rounds ran entirely through Conduit's own Agents (the fix round after its rebase
  ran on the plain runner), and order 077 (fenced reconciliation; #263), on local evidence while
  CI's engine shards were skipped. 494 vectors pass.
- Checkpointed, not merged, their branches pushed: order 049a1 (enrollment in the core, for
  `s3/m2`), one must and one should left; order 080 (the shell's runtime-provider calls, for
  `s3/m2`), three musts in the shell's HTTP bridge; order 071 (the conformance manifest in
  pieces), one must in its piece merger; and the lane's order 144 (S4's hook server), two musts.
  Lane SP checkpointed (#262).
- Nothing runs, and the Windows computer is idle: part 2 of ruling 77's setup can run, with the
  owner's word.
- `main`'s CI, red at times since #260, was fixed on 2026-11-14 (#266): three tests in three
  provider packages now wait for what they test.
- The [full review](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/full-review/README.md) of 2026-11-14 is done. The owner answered its
  questions the same day, each as recommended, in [ruling 78](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-78/README.md), and
  the queue follows the review's orders.
- The dogfood engine is still pinned before order 070: re-pin it to `main` before the next order
  through Conduit.

Merged since 2026-11-11, among others: orders 070, 074, 081 and 082; ruling 77, and later answers to
rulings 42, 52, 71, 72 and 75; the runtime-provider kit and the SSH runtime provider, its drainer
simplified by order 150; the provider-contract harness (experiment 022); S2's contracts, Linear
stub, Conduit-aware server and adapter; SCR1, the scripted MCP Agent client; and S4-SRV1. The git
log of `main` is the full list.

### What happens next

The [roadmap's order](../../ROADMAP.md#the-order-of-the-work) governs. Finish batch 1's build and pin
it; rerun S1 with both authors and have the owner judge the bar; then batch 2, Fleet authority,
from the pin. The pin waits for the sign-in chain's orders
([ruling 78](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-78/README.md), point 1), none of which is written yet: 050 (separate
Agent homes, hooks and the account check), 048a (sign-in in the core), 048b (the shell's relay)
and 051b (the shell's pending-action commands); A81 and A82 come after them
([S2's plan](../../experiments/013-s2-shared-login/plan.md#logins-through-the-interface-ruling-72s-later-answer)).
The second subscription accounts wait for it: they are used only through Conduit, as the test of
each Agent's own subscription and of the model as a whole, and give the work orders no capacity
outside it ([ruling 72's later answer](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-72/README.md#later-answers)). Then S2 to
S10, A63's second providers, and a cold read before independent builds begin.

### For the next reader

Start at [the cold readers' instructions](../guides/cold-readers.md), or, for a full review of the
repository and the progress so far, at [the full review's instructions](../guides/full-review.md).
Use the convergence rule above and the known-open list below. Give the coordinator a
[dated report](../guides/full-review.md#what-to-produce) with IDs, severity, promises, exact quotes, a
concrete situation and the least fix. The report stays outside the tree, and its findings go to
`spec/` with fragments under `spec/changes/`, the decision log, ROADMAP.md or work orders.
A reader changes no promise. Read the head of `main`, not
round 6's old commit.

### Who decides what

The owner makes rulings. The specification binds behavior, whatever a record's standing. The
coordinator may settle a cold reader's finding unless it changes what Conduit is for (ruling 37,
confirmed by ruling 38 point 13), and a build finding too (ruling 46 point 4), but a fix that adds
or removes a feature goes to the owner. Ruling 71 lets any coordinator settle a small finding that
adds a feature, logged for the owner to strike, except, until the S1 rerun, one that could move
S1's author counts.

Ruling 48 makes the coordinator the admin session: it plans and decides, writes the orders, reviews
the workers' reports and accepts or undoes each worker's own choice before merging. A worker lists
its choices apart and commits nothing; [work orders](../implementation/WORK_ORDERS.md) define the
process. Sessions writing the language commit and push at milestones to their pull-request branch
(ruling 38). Ruling 71 adds one or two lane coordinators; until the S1 rerun's pin, ruling 78
point 1 has one coordinator and no lane. The admin session stays the merge authority for the core,
the conformance runner and manifest, `spec/`, IN_FORCE.md and the ledger; a lane coordinator merges
only pull requests confined to its lane's paths.

Ruling 58 point 1 accepts every coordinator decision, editor choice and work-order decision logged
before ruling 57, except review-list items 15 to 19 and increment 4's open decisions. On
2026-11-12 the owner reviewed items 15 to 29, and they stand
([the review list](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/first-build/to-review-with-the-owner.md)); findings 4-01 and 4-11
stay open until S1's bar is judged. Choices logged after the cutoff stay open to the owner to
strike. Ruling 67 is the coordinator's, under explicit delegation. Acceptance does not stop a later
reader from challenging a decision (ruling 39 point 6).

The records distinguish owner rulings, coordinator decisions on findings, and editor choices:

- [The ledger](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-log.md) links every ruling record and states its status.
- [Re-audit records](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/reaudit/README.md) and the [documents audit](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/docs-audit/README.md) keep findings, coordinator decisions and reasons.
- The rewrite's choices are in [ruling 41's open decisions](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-41/open-decisions.md), the “After the ruling” sections of [42](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-42/README.md#after-the-ruling) and [43](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-43/README.md#after-the-ruling), and their adjacent editor logs. Ruling 41 accepted P1 to P20 with P2 changed.
- [Round 5 decisions](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/reaudit/round-5/DECISIONS.md) and [fix log](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/reaudit/round-5/log-fixes.md) hold the integration's PLC-023/LIF-036 choice and verification. [Round 6 decisions](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/reaudit/round-6/DECISIONS.md) and its editor logs hold the later details of ruling 44.
- [The roadmap log](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-45/log-roadmap.md#the-coordinators-decisions) keeps A72's choices. [First-build logs](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/first-build/README.md) and the [review list](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/first-build/to-review-with-the-owner.md) keep build decisions; work-order records keep coordinator decisions and workers' own choices.

| Word | Who it is |
| --- | --- |
| The coordinator | The Claude session that the owner asked to write the language, and that keeps this tracker. It decides a finding where ruling 37 lets it, starts the readers and editors, checks their work and commits it. Since ruling 48 it is the admin session, which writes the work orders that Codex workers carry out, and since ruling 71 the merge authority beside one or two lane coordinators. From 2026-11-12 a new session holds the role ([the handover](#at-the-handover-of-2026-11-12)). It is not the owner. |
| A worker | A Codex session that carries out one work order (ruling 48). It changes only what the order allows, and commits nothing. |
| A cold reader | A separate session that the coordinator starts with no context. It is given only `spec/`, or the whole repository, and writes a report, which is kept. It changes nothing. The counts of findings for a round are the counts of these reports. In round 2 the editors of the closing pass and of the last pass also started three readers of their own, whose findings are rows of [the closing log](https://github.com/shrav-k/conduit/blob/f1cb473493fbb7b8667686d6fdf639ae96579ec3/docs/proposals/reaudit/round-2/log-closing.md) and of [the log of the last pass](https://github.com/shrav-k/conduit/blob/f1cb473493fbb7b8667686d6fdf639ae96579ec3/docs/proposals/reaudit/round-2/log-tail.md), outside the 125. |
| An editor | A separate session that the coordinator starts to apply decisions to named files. "Editor P" and "Editor S" in round 2 were the editors of the promises and of the core package and schemas. An editor logs each choice it makes, and lists what needs a new decision without deciding it. |

## Waiting for the owner

Only the owner settles these questions; later-stage questions below retain their stated trigger.
[Ruling 78](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-78/README.md) answered the full review's questions on 2026-11-14, and
with them A20, S3-OF (option E: the Mac's firewall) and S2's plain server (the coordinator picks it).
[Ruling 82](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-82/README.md) answered the questions of
[the targeted review of 0.2.0's sign-in and home surface](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/review-signin-2026-11-16/README.md)
on 2026-11-16, so 048a-1, 048a-2, 048b-join, 050 and 051b may now be written; if the live check of
its point 1 fails, the Codex question returns here.

| What | Where it is recorded |
| --- | --- |
| The joint review of the coordinator's decisions, items 30 to 52 of the review list | [The list at 077fa47e](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/first-build/to-review-with-the-owner.md) |
| The targeted review's parked list, ten lines, with no trigger (of line 5, only its offers entry; ruling 82 point 4 answers its logins, and point 2, as ruling 83 amends it, answers line 9) | [The review's record, section 7](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/review-signin-2026-11-16/README.md#7-the-parked-list); [ruling 82](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-82/README.md); [ruling 83](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-83/README.md) |
| Ruling 83's tension, not put to the owner in its discussion: the Agent packages 0.2.0 offer no API key, while experiment 010's reading, on which finding 4-02 rests, is that a product running Claude Code may not remove or restrict an authentication method built into it. Point 3's study notes it, but gates nothing in 0.2.0, so it waits here for the owner | [Ruling 83](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-83/README.md), point 3; [experiment 010](https://github.com/shrav-k/conduit/blob/b49e8629b087a32f903214ffb517810ab84c471c/experiments/010-subscription-terms/results-2026-11-10.md); [increment 4](../implementation/first-build/log-increment-4.md) |
| The written answer to NAM-024's rationale when a `.v2` package later lists its sign-in operation as keyed (option D), so that a named login that 0.2.0 refuses starts then (the coordinator's reading, open to the owner's strike, is that NAM-024 allows it); and, if order 208's probe shows a write to the login, the route of `codex.v2`'s account check | [Ruling 86](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-86/README.md), points 2 and 5 |
| Whether PND-013's first check alone, the not-accepted refusal with `signInLogin` returned: refused, joins 048a-5ef, so that 0.2.0 refuses a carried return explicitly; and whether order 050o stays tied to 051b-3, and so after dogfood. Its third question, whether the S1 rerun's pin still waits for 048a-7, 048a-8 and 051b-3, ruling 89 answered: the pin comes at the first dogfood milestone | [Ruling 88](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-88/README.md), point 1; [ruling 89](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-89/README.md), point 7 |
| With batch 2's plan: what A78's orders 4 and 5 test (D59), and when a sandbox method must be in place and what it gates (ruling 84, point 1) | [Ruling 84](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-84/README.md), point 1; [the full review's D59](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/full-review/decisions.md#dogfooding-and-the-evidence-kept-in-the-tree) |
| After the S1 rerun: S1's bar, with findings 4-01 and 4-11, and C6 to C12 | [Ruling 71](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-71/README.md), points 2 and 3, and [ruling 78](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-78/README.md), point 2; [increment 4](../implementation/first-build/log-increment-4.md); [ruling 62](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-62/README.md) |
| Ruling 77's setup on the Windows computer, which needs the owner's sudo: `conduit-run`, the coordinator's key moved to it, the lockdown, and Codex signed in as `conduit-run`; before the end-to-end run, the Mac renamed in the tailnet and HTTPS certificates turned on. Part 1 was done on 2026-11-12: `conduit-run` has its tools and its Codex, signed in by the owner; the coordinator signs nothing in. Part 2, bubblewrap if missing, the restart that applies the lockdown and the coordinator's key taken out of the owner's account, can run now: order 080 is checkpointed and the computer is idle | [Ruling 77](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-77/README.md#what-follows); [the second-machine guide](../guides/second-machine.md) |
| S3's one administrator rule on the Mac, under which the coordinator's locked-down script cuts the network; the owner adds it once, before S3's fault harness runs | [Ruling 78](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-78/README.md), point 4 |
| The scenario plans' other questions: A74's unmeasured cells; S7-NO (the author's repository and npm scope); S8-A (accepting S8's contracts once drafted); the admin's decision that S2's plain row runs only in the owner's runs, against the test workspace, logged for the owner to strike | The "For the owner" sections of the plans of [S2](../../experiments/013-s2-shared-login/plan.md#for-the-owner), [S3](../../experiments/014-s3-two-machines/plan.md#for-the-owner), [S7](../../experiments/018-s7-outside-package/plan.md#for-the-owner) and [S8](../../experiments/019-s8-filtered-search/plan.md#for-the-owner) |
| Readiness G8: close open questions or put them outside builders' scope (ruling 78, point 3.3, put the native probes outside it); G11: owner's sign-off | [Readiness gate](../implementation/INDEPENDENT_BUILDS.md#readiness-gate) |
| Required status checks on `main` (D11): make `docs` and `rust` required, and `secrets` with them, so that GitHub refuses to merge a pull request before they pass, administrators included. `secrets` is the coordinator's addition, which the owner may drop. Secret scanning and its push protection, the rest of D11, are on. As read on 2026-11-15: the engine's shards wait only on its build (order 152), and from #268 on 46 runs on `main` in a row passed; the next, on `0ed26306`, failed in `macos (packages/provider-local-process)`, a job that `rust` has gathered since order 187. The owner's question was whether to require `rust` now or once the macOS jobs have passed three runs on `main` in a row, and a second, in `CONTRIBUTING.md`'s settings section, whether CI should read `CONDUIT_PRIVATE_NAMES` from a secret, which only the owner can set and which would change `.github/workflows/checks.yml`. [Ruling 80](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-80/README.md), point 10, settled both on 2026-11-16, applying the owner's answers 11 to 13. No check is made required now: the checks run as local gates before merge in `tools/gate.py` (orders 193a and 193b), and the merge waits for its PASS on the Mac; GitHub CI keeps running on every pull request as a free second opinion and the Linux leg, but merges do not wait for it, and a red run after merge is fixed in a follow-up. `CONDUIT_PRIVATE_NAMES` stays unset in CI, the coordinator's choice against its own recommendation of a masked secret, open to the owner's strike, and the gate's `private paths` gate before each merge is the only name check, with the names that the gate derives from the coordinator's machine at each run, as the owner chose on 2026-11-17 ([ruling 80](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-80/README.md), its later answers); no file of names is kept. What waits: the owner may strike the choice on the names; the gates are formalized into GitHub later, and D11's step with them. | [The settings this repository relies on](../../CONTRIBUTING.md#settings-this-repository-relies-on); [D11](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/full-review/decisions.md#the-pipeline-and-verification); [ruling 80](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-80/README.md) |

## Known to be open

Do not report these again unless there is something new:

- Secrets. The specification has them since ruling 41
  ([secrets.yaml](../../spec/promises/secrets.yaml)); what its guarantee does not cover is listed in
  [spec/README.md](../../spec/README.md). 032-G1 and 032-G2: two passages of
  `spec/promises/secrets.yaml`'s head have no promise: that a file store ships in the standard
  library and no store reads the engine's own variables (032-G1), and what a store package's
  contract states (032-G2); kept until a secrets change writes promises
  ([order 032's record](../implementation/WORK_ORDERS.md#order-032)).
- The full shape of an inspection result beyond the implemented S1 slice
  ([what the core package leaves](../../spec/core/README.md#what-this-package-does-not-settle)).
  Increment 2 supplies S1's inspection and record vectors and
  [documents its choices](../../engine/CONFORMANCE.md). Since ruling 41 (item 24) a diagnostic is
  SARIF's `result`, reduced, and a condition and a record each have a core schema.
- Coverage beyond the build's implemented slice. On 2026-11-12 there are 494 portable vectors, the
  pure core and the runnable engine shell. The [manifest](../../conformance/manifest.yaml) states the
  coverage gaps, and the [conformance document](../../engine/CONFORMANCE.md) the implementation's limits.
- `tools/check_schemas.py` does not reject an item selected for `get-secret.v1` at an `http`
  URL whose host is not a loopback address, nor an item that is run for an Interface or a Pool.
  The [schemas README](../../spec/schemas/README.md) says what it checks.
- A consumer that can speak only stdio. Round 5 rejected a finding on it (M78 of its
  [decisions](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/reaudit/round-5/DECISIONS.md)): every engine accepts the token in the
  `Authorization` header, so an existing stdio bridge that sends it works under all of them.
- Two limits of delegation that v0 keeps on purpose, and states plainly since ruling 44 (option a
  of D03 and D04 of round 6): a bound does not limit the filters of the Conduits that its holder
  opens, and access to management cannot be narrowed to one template
  ([what access does not narrow](../../spec/README.md#what-access-does-not-narrow), ACC-029,
  ACC-030). Narrow provisioning goes through a broker, a trusted operation of a Resource whose own
  contract allows only what it should. S1 and S2 measure whether that is good enough.
- What a client and a model see, which the owner wants examined (ruling 38, point 11). A call to a
  tool the engine does not present is answered as the protocol prescribes at the revision in use,
  -32602 at the baseline, and the error's `message` says that no tool of that name is presented to
  the instance (IFC-012). A result has `isError` true where the request ended with a reason or its
  outcome is failed or unknown, and then begins its `content` with one text block stating the
  reason or outcome (IFC-025). Ruling 41 (item 6b) replaced the earlier rule, under which every
  result that carried none of its operation's declared outputs had it, and round 5 changed both
  texts (M71 and M75 of its [decisions](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/reaudit/round-5/DECISIONS.md)). Two things
  follow: the protocol lets a client keep a protocol error from its model, so an Agent's model may
  never see that a request was refused; and SEP-2145, an open proposal to the protocol, would turn
  an unknown tool into an error result, reversing IFC-012's answer. Round 6 found no further defect
  in either at `c4d7d33`
  ([its report](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/reaudit/round-6/reader-1.md#the-two-interface-questions-singled-out-by-the-tracker)):
  the message helps a client that shows the error to its model and cannot make one do so, which is
  the protocol's limit, and SEP-2145 was still open on 2026-11-07.
  [Experiment 008](https://github.com/shrav-k/conduit/blob/b49e8629b087a32f903214ffb517810ab84c471c/experiments/008-real-client/README.md) measured what the real clients show,
  early, for E17 of round 6: 68 runs and a 12-session later-turn follow-up, both reviewed by the
  admin in the dated results. S2 uses that evidence.
- A request repeated without its idempotency key is new work (OPS-011). Whether a client keeps
  the key across the retries it makes is a property of the client, measured in S4 (D02 of
  round 6), and not a gap in the language.
- MAN-010 cannot bind a repeated named argument, and no promise binds its several values through `isRepeated`; waits for S7 and A63. PLC-024 needs a portable record field for its cause (A39). OPS-028's late onward request rule stays in v0, is tested in E20, and is revisited with local enforcement (A65). [Round 6's four open points](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/reaudit/round-6/design-critique.md#the-four-open-points) records them.
- Round 6's integration left: directory-based replacement, now tied to S1's edit-cycle measurement; INS-010's destination comparison; and no checker rule for SEC-005. Its root-copy-key collision is settled by [2-02](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/first-build/README.md#2-02); escaped `$ref` copies are covered by e05-escaping. [Integration](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/reaudit/round-6/log-integration.md#left-for-a-decision) keeps the older list.
- The protocol watch list: issue 3003 asks whether an `isError` result must conform to `outputSchema` (IFC-025's reading); the tasks extension is “Beta, to Core”, where breaking changes are allowed (IFC-016). These are the recorded observations, not a fresh protocol check. [MCP recheck](../guides/cold-readers.md#what-to-watch).
- Text not read cold since it changed. Round 5 changed 22 interface promises and added 2 without a later protocol recheck, and changed 101 promises and added 3 without a complete cold read; [its record](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/reaudit/round-5/README.md#known-after-the-round) lists the decisions the owner may want to read first, where V2-15 is now reversed by ruling 44. The text that round 6, ruling 44 and later rulings changed has not been read cold in full: [round 6's decisions](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/reaudit/round-6/DECISIONS.md) say what changed, and the logs beside them list each promise. Among them are interface promises resting on the published protocol at the baseline revision: the reading of the error -32021 (IFC-007, IFC-010, IFC-045, IFC-047 and OPS-007), the tool definition presented as a self-contained bundle, narrowed by the target's template (IFC-033, IFC-012), and the root of an ordinary Operation's schemas (CTR-012). The independent check read the published protocol on each of the three; the editors' logs say what they read.
- Increment 4: 4-17, whether and how ended conditions appear ([the finding log](../implementation/first-build/log-increment-4.md)). 4-18, the core copying the whole state on each commit, is fixed by order 070, merged on 2026-11-12, except registration's four copies, which the order left ([its Record](../work-orders/070-build-state-copies.md#record)). Order 042 then added two such copies, so registration copies the whole state at six sites. 4-29, which identity a deduplicating implementation keys on, waits for a wording fix in `spec/`; 4-30, whether an operation outside an Agent's Type may be marked `startsModelWork: true`, is the coordinator's to decide before S4's runs; and 4-34, whether the engine's duty to start no login and hold no token a login yields gets a convention-layer promise of its own, is the coordinator's.
- S1 safety tagging: the plan counted 74 manifest cases with no `safety_rows` and 38 with an empty list, historical counts and not a safety classification; order 030 found 21 distinct tags, only four naming proposed traces. A safety vector, with a field naming the safety promise it tests, is defined by ruling 68 point 2; the field and the tagging are spec pending, with the vectors (IN_FORCE.md, topic 13). [The safety catalogue](../implementation/SAFETY_CATALOGUE.md) (order 100) classes 394 of the 502 promises it read as safety, the coordinator's classification. [Order 030](../implementation/WORK_ORDERS.md#order-030), [G5](../implementation/INDEPENDENT_BUILDS.md#readiness-gate), [proposed traces](../../conformance/s1-safety-cases.md).
- The adjacent S1 safety boundaries: the old -32602 no-effect assumption (since corrected by increment 2 decision 8a after work order 018), IFC-046 wire resends versus repeats, and filtered-replay variants of 6-1-02 needing Conduit-aware fixtures. [Plan](https://github.com/shrav-k/conduit/blob/f1cb473493fbb7b8667686d6fdf639ae96579ec3/docs/proposals/first-build/increment-2/plan.md), [plain-errors check](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/first-build/increment-2/decisions.md#evidence-for-decision-8a), [decision 8a](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/first-build/increment-2/decisions.md).
- Increment 3 closeout: the required user-settings sentinels (`owner_sentinel` MCP server and output style) were neither run nor listed as not shown; Claude Code's user skills were not tried. [Closeout](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/first-build/increment-3/closeout-results-2026-11-10.md).
- Loader remainder: `saphyr-parser` accepts a `---` line inside a root block scalar as content; report upstream. The earlier `patternProperties`/`additionalProperties` remainder is settled for author schemas by the core's matching from increment 2; [1-04](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/first-build/README.md#1-04) and [1-17](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/first-build/README.md#1-17) keep the decision. The loader itself delegates those keywords for document schemas, which do not use them.
- The [Codex package](../../packages/agent-codex/README.md) records the real-client follow-up: six `collaboration.*` tools remained listed under every switch tried. Finding 4-06 was settled by the admin on 2026-11-10 in [increment 4](../implementation/first-build/log-increment-4.md) as a stated route to parallel model work within the parent Agent's access, for `codex.v1` and for `codex.v2` with no directory; what offers the tools is still not found. With `codex.v2` and a directory the client's sandbox is off, so its sub-agents' reach is unconfined, as ruling 70 allows (4-27); confinement waits for ruling 75 B2's provider and for the engine to call a runtime provider.
- Fleet papers' unverified gaps: how bounds judge `reconcile.v1` through `access`; no prohibition on registering another core management/access Resource; which Conduit carries ACC-033 row 1. [Authority inventory](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/projects/brief.md#unverified-authority-gaps). PKG-006 and NAM-011 speak of removing a package, but no operation removes one: [ownership inventory](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/projects/brief.md#ownership-and-lifecycle-constraints).
- The [multi-machine proposal](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/multi-machine/README.md) says “No wider survey of spec/ was made”; A65's done-when still requires that wider design. The [defect register](../LANGUAGE_DEFECTS.md) says runtime rows are recorded and tested, while [CONFORMANCE.md](../../engine/CONFORMANCE.md) cites no L-ID. The 30 type-layer defects wait on their type contracts.
- Order 082's remaining questions, the coordinator's to settle as defects, logged for the owner
  to strike: what an engine owes when it cannot store invocation state, tombstones, provenance or
  installed packages (with existing outcomes, failing the request rather than acting unrecorded),
  and races across addresses, between two Types claiming one client ID or an install and a
  project's registration. Records restored from a copy older than a purge fall under the limit
  the owner kept on 2026-11-12: they are read as found, and root purges them again
  ([what the promises on records cover](../../spec/README.md#what-the-promises-on-records-cover);
  [order 082's Record](https://github.com/shrav-k/conduit/blob/b49e8629b087a32f903214ffb517810ab84c471c/docs/work-orders/082-spec-records-and-installs.md#record)).
  F15, accepted by [ruling 78](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-78/README.md) point 17, answers what an engine owes
  when it cannot write or read its store: every request is refused and reports unavailable (spec
  pending). Under point 10 only root installs.

## Purpose

Ruled 2026-11-05 (ruling 15).

This section is kept in the words of the ruling, except one sentence that ruling 39 amended.
Since rulings 27 to 29 there is no separate grant: a grant is the access an open Conduit carries, to issue one is to open a Conduit, and to
revoke one is to close it. "Provision" is setting up, and a plugin is an implementation. Read
the section with those words.

**The relationship is the product.** Infrastructure languages such as Kubernetes, Docker Compose
and Terraform declare workloads, which do what their specification says. An agent does what it
decides. An agent-first language therefore declares what surrounds the agent: what it may reach,
under which limits, and who answers for what it did. That is why the family that carries grants
gives the project its name.

- **First user:** a single developer running agents from several vendors on their own machine.
- **Teams:** not in v0, but the language must be able to support them later, most likely through
  Interfaces. No rule may assume there is exactly one owner.
- **Enforcement:** a future, optional part of the language. By default a restriction applies to
  what passes through Conduit. An author can opt in to a selected isolation framework through the
  language and plugins, as with Docker, to have it enforced.

What is distinctly Conduit's, and must survive the rework:

- **Establish once, share under restriction.** A login, checkout or memory is owned by a Pool and
  used by agents from any vendor, each under its own limits, with the credential never handed
  over.
- **The Conduit is an object.** Each agent's access to each resource can be inspected, narrowed
  and revoked independently of both ends. (Amended by ruling 39, point 7: the ruling said "the
  grant".)
- **Agents can operate the system.** An agent can provision a resource, start a peer and delegate
  a narrower slice of access, through the same contract a human uses.
- **Nothing implicit spends tokens or repeats an effect.** Actions are explicit, an unknown
  outcome stays unknown, and there is no background reconciler or automatic wake.
- **Private and shared stay separate.** An agent's subscription and context are its own; anything
  shared goes through a Resource.

Not differentiating, and so free to simplify: the graph engine, the package system, the schema
profile, persistence and export. For graphs and schemas the owner's standing instruction
(ruling 23) is to do nothing revolutionary and to rely heavily on existing frameworks and
paradigms; the same applies to packages (ruling 24).

### Preservation tests

Accepted 2026-11-05 (ruling 17). Each rework decision is checked against them.

Since rulings 27 to 29 a grant is the access an open Conduit carries, and "provision" is setting
up; read the tests with those words. The tests themselves are not reworded.

| # | Test |
| --- | --- |
| 1 | An agent is a participant, never a workload: the language does not specify its reasoning. |
| 2 | Every access is a relationship with a grant that can be inspected and revoked. |
| 3 | A shared thing is owned once and never copied to an agent. |
| 4 | Nothing assumes a particular vendor's agent. |
| 5 | Every management action is available to an agent under a grant, and delegation only narrows. |
| 6 | Nothing starts model work or repeats an effect implicitly. |
| 7 | Everything an agent does through Conduit is attributable. |
| 8 | No rule assumes exactly one owner: a human's access is an Interface holding grants. |
| 9 | A restriction always reports whether it is enforced or only mediated, and enforcement is opted into through the language. |

Two additions to the shared conventions were accepted with them. There is a seventh convention,
for test 6: nothing starts model work or repeats an effect implicitly. And the access convention
states, for test 5, that an agent may issue grants to others only within a bound it was given.

## Scope guard

The acceptance scenario is the first thing that must work. It does not define what Conduit is.

- Passing the scenario removes nothing from the accepted model. A capability is not dropped or
  narrowed because the scenario does not exercise it.
- "Never exercised by a scenario" is evidence about sequencing, not about scope. Moving anything
  to later scope, or dropping it, takes an explicit owner ruling (A18).
- The object model is checked against scenarios unlike the acceptance scenario before any
  pruning (S3 to S9), so that a design fitted to one scenario is caught early.
- Simplifications made to reach the scenario sooner are recorded here as shortcuts with the
  general behavior they stand in for, so they can be replaced rather than inherited.

| Shortcut taken for the first slice | General behavior it stands in for | Status |
| --- | --- | --- |
| — | — | — |

## Current direction

The [decisions in force](IN_FORCE.md) state the direction by topic. Conduit innovates only on
connection and access (ruling 40); other infrastructure is a provider behind a contract. Work that
makes the language concise, concrete and provable comes first, and Conduit builds Conduit: its own
work orders run through it as early as possible, its Agents' own tools on and unconfined for now
(ruling 70, as ruling 75 amended it: the folder is the grant).

Outside v0: work that the engine arranges to outlast its invocation (ruling 38 point 6); policies,
composite Conduits, requirement composition, `obliges`, re-exports and rename (ruling 41).
Policies remain a candidate access feature (A66).

The first user is one developer with agents from different vendors, on one machine; this must not
narrow the accepted scope. Native macOS paths come first; cross-machine support is claimed only
with a test across two machines. The first build is the core plus shell of ruling 46. The S1 rerun
precedes Fleet authority and the remaining scenarios; publication waits for ruling 47's whole gate
and the owner's decision. [ROADMAP.md](../../ROADMAP.md) gives the sequence.

## Ruling log

The [ledger of rulings](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-log.md) holds every ruling, its status and historical appendices.
[IN_FORCE.md](IN_FORCE.md) holds every other decision in force and accepted language changes marked spec pending.
The specification alone binds behavior; the owner's words govern a conflicting IN_FORCE line until fixed, and builds follow spec/ until pending changes are written (ruling 67).

### Later amendments

See the ledger's [status column](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-log.md) and [historical amendment tables](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-log.md#history-later-amendments).

#### Changes that no ruling has accepted

Historical heading retained for links. Ruling 58 point 1 accepted the [round-5 changes](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-log.md#history-round-5-changes), with its stated exceptions.

## Layered claim

This section and its table of layer decisions keep the words of rulings 13 and 14.
[Ruling 78](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-78/README.md), point 15, corrects them without changing a promise:
the convention layer also holds the provider contracts and the core's own procedures, and LD1 is
restated for the three layers; until the order that writes this lands, read them with that point.
Read "declarations" as documents, "grant" as the access an open Conduit carries, "plugin" as
implementation, "normative surface" as the specification, and, since ruling 42 (vocabulary audit,
N18 and N15), "runtime profile" as the conformance document and "operation identity" as the
idempotency key. MCP is the Model Context Protocol.

Ruled 2026-11-05 (ruling 13). An earlier working claim, that the documents determine one
observable outcome for every situation, is the bar for a programming-language specification. It
is withdrawn. Conduit is a configuration language, and by that bar even Kubernetes would fail:
its control plane has one implementation, its conformance suite tests a core subset, and most of
its behavior lives in controllers rather than in the language.

**The claim:** the language fully determines what a set of declarations means: which objects
exist, how they relate and which invariants always hold. How a runtime gets there is the
runtime's contract.

| Layer | What it holds | Comparable part of Kubernetes | How precise |
| --- | --- | --- | --- |
| Language | The five families, template and instance, identity and references, instantiation, placement, Conduits and grants as declared data, schemas | Resource schemas and API conventions | Fully specified; small |
| Shared conventions | The few behaviors every part must agree on, such as operation identity, the outcome set, revisions and what a grant permits | Resource versions, optimistic concurrency, finalizers | Specified as invariants, not step by step |
| Type contracts | How each type behaves: an Agent's conditions (running, paused, idle), a directory's edge cases, message read positions | Each controller's behavior | Owned by the type's author; versioned separately |
| Runtime profile | Engine choices: outage handling, retries, cursors, process layout | The reference control plane's behavior | Decided and tested for the reference engine; other engines may differ |

Behavioral decisions are still made and recorded, in the type contracts and the runtime profile
rather than in the language. The critical concepts are unchanged: Pools owning Resources and
shared logins, Conduits carrying grants, placement, instantiation, explicit actions rather than
a background reconciler, control and observation through the Interface, and plugins over MCP.

The specification holds three layers: language, convention and interface. The third is the
implementation interface of layer decisions LD3 and LD4, which this section calls the plugin
interface. Type contracts and the runtime profile stay outside the specification.

Ruling 40 adds one layer beside these: **provider contracts**. A provider is existing
infrastructure that the user chooses (a secret store, a runtime, a set of machines, a source of
packages), reached through a contract that Conduit states and any tool can implement, as
Kubernetes reaches runtimes, storage and networks through CRI, CSI and CNI. The contracts belong
to the specification; the providers do not. What a runtime profile held about process layout and
placement now belongs to the chosen provider.

### Layer decisions

| ID | Decision | Ruling | Status |
| --- | --- | --- | --- |
| LD1 | The test that assigns a rule to a layer. | Language if it can be answered by reading the declarations alone. Shared convention if two independently written parts would break each other, or a safety promise, by disagreeing. Type contract if it matters only to instances of one type. Runtime profile otherwise. | done: accepted as recommended |
| LD2 | Where setup graphs sit. | Keep graphs. The language defines their static meaning (steps, bindings, dependencies, validity) and two invariants: a step never runs before its prerequisites succeed, and setup succeeds only if every required step does. Scheduling, retry, cancellation and partial outputs move to the runtime profile. | done: accepted as recommended. Overtaken: ruling 40, point 3c, reduced graphs to declared dependencies, and ruling 41, item 1, removed them. An instance's own setup and retirement work are two hooks |
| LD3 | The list of shared conventions, and whether one engine's internal services must work with another's. | Six conventions: operation identity and outcome set; revision-checked change; no managed access without a recorded grant, checked at the target, with restrictions only narrowing; declarations distinct from observed state, with no effect from registration; single Pool ownership and retire-before-unregister; an inspectable record of every managed operation. Cross-engine interoperation of internal services is not a v0 goal; the plugin interface is the shared wire. | done: accepted as recommended. There are seven conventions since ruling 17 |
| LD4 | What the two independent builds must cover. | The language layer in full (declarations in, resolved objects and diagnostics out), the shared conventions through vectors, and the plugin interface. One reference engine; a second full engine is optional later. | done: accepted as recommended |
| LD5 | Where each layer is written down. | The language and shared conventions in the normative surface as promises with vectors. Each type contract with its type, in a standard library shipped beside the reference engine. The runtime profile with the reference engine. | done: accepted as recommended |

## Priorities

The priorities group the action items by theme. The order of the work is the
[roadmap](../../ROADMAP.md#the-order-of-the-work).

| Priority | Theme | Why it comes here |
| --- | --- | --- |
| P0 | Make the language concrete, complete and free of known defects | The owner's goal, and the precondition for everything else. |
| P1 | Prove the language can be rebuilt and its promises kept | The engine, vectors, model checking and the two engine builds; native probes run alongside. |
| P2 | Prune and re-baseline, under the scope guard | Uses the evidence to re-sequence what the first slice does not need. |
| P3 | Vocabulary | Moved up by ruling 16: decided now and applied with the rework. |

## Action items

Open, in progress and ruled items are below, except the experiments and probes: they are
action items too, and their rows are in the roadmap's
[experiments and probes](../../ROADMAP.md#experiments-and-probes). Completed and superseded items
are in [the history](plan-audit-history.md#completed-and-superseded-action-items),
except the experiments and probes, which the roadmap lists among
[what is done](../../ROADMAP.md#done-removed-dropped-or-not-adopted).

Promise ranges and counts in the status notes are as first written; the current files and
counts are in [spec/README.md](../../spec/README.md#contents).

### P0 — make the language concrete and complete

| ID | Action | Source | Done when | Status |
| --- | --- | --- | --- | --- |
| A32 | Define the specification: the exact set of documents from which an engine must be rebuildable. | Goal, Q2, Q10 | The contents list exists and everything outside it is marked as not binding (G1). | in progress: all areas written; secrets since ruling 41. The specification alone binds. |
| A33 | Build the promise register: restate accepted behavior as numbered promises, each with a vector. | Goal, D8 | Every topic is converted, with word counts before and after (G2). | in progress: all areas written; S1 vectors only, gaps in the [manifest](../../conformance/manifest.yaml); word counts not done. |
| A42 | Re-triage the defects by layer and close those in the language and shared conventions, per the [defect closure plan](../LANGUAGE_DEFECTS.md#triage-by-layer). | Rulings 12, 13 | Readiness condition G7, as ruling 38 restated it: the latest round of readers reports no unsafe finding, and the core and the vectors agree with the promises. It was: two consecutive sweeps of the language and shared conventions are clean. | in progress: triage complete; 87 language/convention rows. Gate judged after the first build. |
| A51 | First batch of fixes: relationships and access. Eight decisions and sixteen rules are proposed in the [relationships record](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/relationships/README.md). | Rulings 15, 17 | The owner has ruled, and the rules are promises in the specification with vectors. | in progress: written; remaining vector coverage in the manifest. Composite Conduits and policies removed by ruling 41. |
| A13 | Second batch of fixes: operations, outcomes and revisions. Five decisions and nine rules are proposed in the [operations record](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/operations/README.md). | Q6, L1, L10 | It is ruled, model-checked and swept clean. | in progress: written, S1 vectors; promises not model-checked. Experiment 004 evaluated the tool against older text only. |
| A52 | Third batch of fixes: declarations. Five decisions and thirteen rules, in the [declarations record](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/declarations/README.md). | Ruling 14 | The owner has ruled, and the rules are promises in the specification with vectors. | in progress: written, S1 vectors; rename removed, fixed definitions remain (OBJ-011). |
| A53 | Fourth batch of fixes: graphs and the schema profile. Four decisions and nine rules, in the [graphs and schemas record](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/graphs-and-schemas/README.md). | Ruling 14 | The owner has ruled, and the rules are promises in the specification with vectors. | in progress: schema profile remains, S1 vectors; graphs removed by ruling 41. |
| A54 | Fifth batch of fixes: packages, first start and conformance. Five decisions and eight rules, in the [packages and start record](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/packages-and-start/README.md). | Rulings 14, 23 | The owner has ruled, and the rules are promises in the specification with vectors. | in progress: written, S1 vectors; PD1 settled by 25 and 27; missing packages reject, no re-exports. |
| A59 | Consolidate the promises and audit the whole specification again with cold readers who see only `spec/`. | Ruling 30 | As restated by ruling 38, point 4: the latest round of readers reports no unsafe finding, and the core and the conformance vectors agree with the promises. It was: two consecutive rounds with no finding in the language, conventions or interface, which four rounds showed reading alone does not reach. | in progress: six rounds, none clean; all findings settled. The convergence rule above governs the next read. |
| A61 | Audit the documents outside `spec/` and make the repository ready for a cold read. | Ruling 37 | Every decision of the audit is applied, and a cold reader can tell from the entry points what binds. | in progress: DA1 to DA13 applied; later entry-point findings fixed. Done when a cold reader reports nothing misleading. |
| A41 | Fix the uncertain-write rule (L1) with A13. | L1 | The convention states when reissue is safe and a vector covers it. | ruled: OPS-012 to OPS-014; S1 vectors, broader coverage pending. |
| A12 | Name the target MCP revision and specify the implementation interface and its profile. Whether the wire between an engine's own services is shared is layer decision LD3. | Q2, G9 | An implementation written against the interface works with any conforming engine. | ruled: baseline 2026-07-28; S1 shell and vectors, full interface coverage pending. |
| A11 | State what the language requires of caller authentication, then choose the mechanism from the native probes. | Q3 | Both are in the specification. | in progress: IFC-022, IFC-030, IFC-042 and DL13 state proof; A4 recorded on 2026-11-09 how native Agents obtain and present the token. |
| A16 | Conduit instance granularity, participation and grant lifetime. | Q5 | Ruled in the layer it is assigned to and swept clean. | ruled: pairwise Conduits; closure coverage incomplete. Closed Conduits removed (LIF-035). |
| A25 | Agent lifecycle, including what survives replacement. | Q8 | Ruled in the layer it is assigned to and swept clean. | ruled: replacement has a new ID and none of the retired instance's Conduits; own declared Conduits open at setup; vector pending. |
| A17 | State what runs with no frontend attached and what starts it. | Q7 | It is a promise. | ruled: closes on F39, which [ruling 78](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-78/README.md) (point 17) accepted: `conduit serve` sets up nothing at start, and one explicit command brings a project back; the promise is written after the S1 rerun's pin |
| A35 | Specify the declare-lost operation, which is reserved to the root Interface. | Ruling 7 | Its contract, fencing and effects are promises. | ruled: PLC-017; provider-reported loss also acts through PLC-024; vector pending. |

### P1 — prove the language can be rebuilt and its promises kept

| ID | Action | Source | Done when | Status |
| --- | --- | --- | --- | --- |
| A68 | The first build: a working demonstration, not another round of review of the prose. The strict loader in Rust first (A43, ruling 45), then the S1 scenario through a core in Rust (A38), conformance vectors for the safety cases first (A39), and the first providers (A63), with round 6's evidence cases placed in the [roadmap](../../ROADMAP.md#round-6s-evidence-and-measurements). Each run measures what a new author must do: the files edited, the concepts met, the grants made by hand, the adapters written, and the steps of recovery that need a person (D22 of round 6). | Ruling 44 | S1 runs end to end on the engine and the first providers, its safety vectors pass, and the author measurements are recorded with dated results, beside what they show for the simplifications that round 6 proposed. Report the disposition and S1 cost effects: none of round 6’s applied D06, D07, D11, D12, D14, D18 and D21 saved an S1 author line. Ruling 41’s cuts 3a (policies), 10 (rename) and 17 (removal after retirement) moved cost into T4, T5/T6 and T7. Compare these costs again on the rerun ([map-round6 §1](../implementation/first-build/measurement-plan.md#the-s1-rerun)). | in progress: increments 1 to 3 done; both increment 4 authors ran T1 to T7 but failed the authoring bar. The simplification is written as spec batch 1, and the rerun runs on the build of it that it pins (ruling 71). Of [round 6's simplifications](../implementation/first-build/measurement-plan.md#the-s1-rerun), immutability, naming and root-Conduit costs were measured, not removed. |
| A38 | Write the executable core in Rust for the language layer and the shared conventions: a pure, deterministic library in which every case cites a promise. | Rulings 10, 14 | It passes every vector with no unhandled case (G4). | in progress: S1 core runs; S2 to S9 extend it. Measures keyed, unkeyed, failed and unknown invocation storage for A14 (D19). |
| A39 | Publish the conformance vectors, with a held-out set. | Ruling 10 | Any engine can run them through an adapter; coverage by promise is reported. | in progress: [manifest](../../conformance/manifest.yaml) indexes coverage. PLC-024's loss cause needs its portable record field. Lean fixtures remain proposed: [measured costs and migration constraints](../../conformance/README.md#lean-vectors); A79 is already the short-form spike in the roadmap. |
| A44 | Mutation-test the core against the conformance vectors, by promise: the mutants that cargo-mutants generates, scoped by file, function or diff, each attributed to the promise IDs that its enclosing function cites, and hand-written mutants for the convention-layer safety promises that the core cites. Only a conformance vector counts as catching a mutant; catches by the workspace's other tests are reported apart. | G6; [resolver probes](../../conformance/README.md#evidence-of-vector-strength-so-far), [regression mutations](../../conformance/README.md#evidence-of-vector-strength-so-far), [record-omission probes](../../conformance/README.md#evidence-of-vector-strength-so-far); the full review's [FR-452](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/full-review/findings/G1a-model-checking-register.md#fr-452) and D39 | No unexplained surviving mutant: each survivor is in one of three classes, fixed before the first pass: no difference observable at the conformance boundary; an engine choice that `engine/CONFORMANCE.md` or a DL item lists; or a promise the vectors do not pin, with its case written or the order that writes it named. Every convention-layer safety promise that the core cites has a mutant that a case naming the promise catches. | open: the first pass runs on the build that the S1 rerun pins, scoped by file or diff under a machine-time ceiling registered before it runs, with its dated results in `experiments/031-a44-mutation/` and the measures of [the full review's A44 row](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/full-review/experiments.md#register-rows); from the pin, each engine order's Record lists the mutants in its own diff, each caught or classed (D39). A44 is not on v0's list and delays nothing (ruling 47). The evidence so far is increment 2's: [mutation results and limits](../../conformance/README.md#evidence-of-vector-strength-so-far). |
| A40 | Model-check the safety promises with Stateright in small configurations, in the ordinary test run, including two machines with message loss, reordering, a partition and a lost machine (ruling 40). | [Experiment 004](https://github.com/shrav-k/conduit/blob/b49e8629b087a32f903214ffb517810ab84c471c/experiments/004-stateright-evaluation/README.md) | Each modelled safety promise holds under loss and reordering, and also under a cut and its repair where its parts sit on two machines. Every other safety promise has a safety vector or a stated reason, and every model finding is fixed or stated as a limit ([ruling 78](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-78/README.md), point 3.2). | in progress: [experiment 012](../../experiments/012-model-checking/README.md)'s harness (order 104) and models MC2 to MC7b (orders 105 and 107 to 115) ran on 2026-11-11, before later specification orders, 077, 081 and 082 among them, changed text they read; MC2 ran again on ruling 78's reading on 2026-11-15 (order 160). Its [G5 account](../../experiments/012-model-checking/G5.md) (order 116) gives each row its standing, and `tools/check_model_account.py` (order 153) fails while a row whose promise changed after its model ran still claims that run; such a row reads "text changed, not rerun". The reruns are ordered in experiment 012's row of the [register](../../ROADMAP.md#experiments-and-probes). The tool was evaluated in experiment 004 |
| A45 | Publish the build base: the orphan branch, the brief as `BUILD.md`, agent instruction files, and a pilot run of the brief on S1. | Ruling 12 | G10 passes and the owner signs off (G11). | open: brief and process drafted |
| A34 | Two independent builds in Rust, by Codex and by Claude, of the language layer, the shared conventions and the implementation interface (LD4). | Rulings 10, 14 | Both pass the public and held-out vectors; every divergence is traced to the language and fixed. | open: blocked by the readiness gate |
| A50 | Build one reference engine, with a standard library of core type contracts and a recorded conformance document. | LD4, LD5; [Resource contract source material](https://github.com/shrav-k/conduit/blob/f1cb473493fbb7b8667686d6fdf639ae96579ec3/docs/research/RESOURCES.md#L148-L250) | It runs the scenarios S1 to S10. | in progress: S1 core and shell; remaining scenarios on this codebase. [Choices and limits](../../engine/CONFORMANCE.md). |
| A62 | Write the provider contracts of ruling 40 in the specification: the runtime that runs an instance's implementation (run, stop, status); the machines, their labels and the loss of one; the secret store; the source of packages. | Ruling 40 | Each is a contract any existing tool can implement, and the specification names no backing system. | in progress: provider and secret contracts written under 41 to 43; broader vectors pending. |
| A63 | Build the first providers, as packages under a top-level `packages/` directory, one per provider, each in any language (ruling 40, after the ruling; DEC-111): two for each provider contract, on different existing tools. Candidates: secret stores on a file (the file store of the standard library: under ruling 41, item 13a, no store is built into the engine, and none reads the engine's own variables), the macOS keychain and 1Password; runtimes on a local process and Docker; machines on the local machine and a second host reached over the network; package sources on Git and a local directory. | Ruling 40 | Each passes the vectors of its contract, and S10 passes with every provider swapped. | in progress: built so far, the runtime-provider kit with the local-process runtime and the SSH runtime for the Windows computer (a third runtime beside the local-process and Docker pair); the local machine provider; the local-directory package source; the file secret store; and the provider-contract harness, [experiment 022](../../experiments/022-provider-contracts/README.md). [The providers' plan](../implementation/PROVIDERS.md) orders the rest. Where its providers come in the order of the work is in steps 3 and 4 of the [roadmap](../../ROADMAP.md#the-order-of-the-work). The keychain store: [Experiment 005](../../experiments/005-macos-keychain/README.md) measured it in the user's logged-in session, and [its record](../../experiments/005-macos-keychain/README.md#what-it-means-for-a-macos-keychain-provider-package) says what that means for the package; a real background daemon is untested (A22). The 1Password store has its own probe (A73). Round 6's measures of the providers under ruling 44 (D01, D15 and D16 of round 6, and a real package whose server repeats a named argument, MAN-010) are under S2, S7 and S10 in the roadmap's [table of round 6's evidence](../../ROADMAP.md#round-6s-evidence-and-measurements) |
| A64 | Require proof of the sender on every request that crosses machines, in both directions, with the mechanism swappable (mutual TLS, SPIFFE, the authorization of the Model Context Protocol). | Ruling 40, point 3e; ruling 43 (D5, Q1) | Written as promises; one vector shows a request to the engine without proof refused, and one shows a direct call to a gated server, from anything but an enforcement point, refused. | in progress: IFC-022, IFC-032, IFC-042, PRV-025 and DL13 written; no cross-machine gate run shown. Plain remote servers stay outside the gate, taking no Conduit keys or sender proof (IFC-007, IFC-041); S2/S3 measure credential exposure. |
| A65 | Design local enforcement for v1: each machine enforces access from configuration pushed to it, with a stated bound on how long a revocation takes to arrive. | Ruling 40, point 3f; ruling 43 (Q4) | A proposal for the owner, before v1. Nothing in v0 may assume that every decision is made in one place. | in progress: [v1 design and changed promises](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/multi-machine/README.md#in-v1-for-a65), Q4's leased local decision state and monotonic clock. No wider spec survey was made; detailed proposal still to write. |
| A66 | Design policies again as an access feature of Conduit's own, for a later version: a limit placed on an open Conduit without closing it. | Ruling 41, on item 3a of the principles review; [authorization reasoning](https://github.com/shrav-k/conduit/blob/f1cb473493fbb7b8667686d6fdf639ae96579ec3/docs/research/AUTHORIZATION.md) §2/§4 and [cloud authority](https://github.com/shrav-k/conduit/blob/f1cb473493fbb7b8667686d6fdf639ae96579ec3/docs/research/CLOUD_AUTHORITY.md) §9: an Agent never inherits its launcher's full rights; a skipped required restriction is never satisfied; revocation needs admission and consistency; administering a grant differs from using it; Cedar, OPA and Biscuit are options behind contracts | A proposal for the owner, before the version that would carry it. | open |
| A67 | Consider three candidate features that no one has asked for yet, which the questions after the rewrite turned up: a forced removal of an instance whose shutdown can never be confirmed; a verb that restarts a ready instance's run and keeps its identity and Conduits, as `kubectl rollout restart` does; an address owned by the project that first submitted it. | [Open questions after the rewrite](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-41/open-decisions.md) | A proposal for the owner, if one is wanted. | open. Round 6's D09 measures a credential's rotation by explicit replacement first, in S2 and S10; if that is disproportionately disruptive, the restart verb comes to the owner with its exact semantics |
| A14 | Run the acceptance scenario on a built engine and use it for a week. | Ruling 4 | Each promise is scored exercised, contradicted or never needed. | open. With it, the state kept for every invocation, measured by the core (D19 of round 6), is projected for the week's workload; dropping any of it would change OPS-008 and is the owner's |

### P2 — prune and re-baseline, under the scope guard

| ID | Action | Source | Done when | Status |
| --- | --- | --- | --- | --- |
| A18 | Present promises that no scenario exercised as candidates for later sequencing, each for an owner ruling. Nothing leaves the accepted scope by default. | D1 | Each candidate under [deferrable scope](plan-audit-history.md#deferrable-scope) has a ruling. | open |
| A24 | Adopt a review rule: a new ruling carries a vector that can fail. | D8 | The contributor guide states it. | open |
| A27 | Citation hygiene. | [Reference repositories](plan-audit-history.md#reference-repositories) | The Pi pins are confirmed upstream and the Pi helper probes are retained or their claims removed. | open |
| A80 | Carry out the rest of [the condensation plan](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/condensation/plan.md): its removal orders, steps 4 to 11, and its close. | Ruling 58 | Every step is merged, each removed path is in [the archive's index](README.md#removed-from-the-tree), and the plan's working papers have condensed into the records. | open. [Ruling 90](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-90/README.md), point 4: a merged order's archived file is its record, so no row is owed for order 037 or any later order; what remains for merged orders is A87 and the moves after it |
| A86 | Refresh the entry documents at the first dogfood milestone (step A): README.md for visitors first, then contributors, in about 110 lines with a quick start; the documentation map; AGENTS.md and CONTRIBUTING.md; the tracker's and the roadmap's live tops; the Overview's named lines; the engine's README and live S1's steps, and `spec/README.md`'s non-normative lines (point 7); the guides and the method's pages, with the record page's new form (point 4); the indexes repaired, with the directory's README split into live and merged tables, the archive row ruling 58 owes, the archive's index split, an index of `docs/proposals/`, `docs/archive/work-orders/README.md` created empty, the archive index's heading `#additional-roadmap-candidates` kept as a pointer (point 6), or the link to it repointed and listed, and a check of one index row per order file; no order file and no declaration moves. Then the Overview's full re-read, an order of its own, which discharges the condensation plan's later trigger "Rewrite OVERVIEW". | [Ruling 90](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-90/README.md), points 1 to 9 | Step A has merged on the local gate's pass, every link and anchor resolving, and the Overview's re-read has merged. | next: at the first dogfood milestone, after orders 050n and 051b-2 merge ([ruling 89](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-89/README.md), point 3) |
| A87 | Move the merged work orders whole into `docs/archive/work-orders/` (step B): each order whose Record is filled and that no file staying in `docs/work-orders/` other than its README links or names, a merged order held back counting as staying, the README's row of each moved order dropped and the archive's index listing it, with its declaration, every link to it rewritten by script in the same change, the record page linking each archived Record. | [Ruling 90](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-90/README.md), points 3, 4 and 6 | The move has merged on the local gate's pass; every merged order that the rule does not hold back has moved; `tools/check_docs.py` passes, every link and anchor resolving; no file staying in `docs/work-orders/` and no live document (README.md, docs/README.md, AGENTS.md, CONTRIBUTING.md, IN_FORCE.md, ROADMAP.md, docs/AUDIT.md, `spec/`, `tools/`, `engine/`, `conformance/`) names a moved order by its old path (`docs/work-orders/<name>`, or a relative link that resolves there) or by its file name standing alone, a path under `docs/archive/work-orders/` and a branch name `wo/<stem>` aside, in a link, in text or in code, the archive index's table of moves excepted; text mentions in dated records and working papers stay as written and are listed in the order's report; the open orders, the verifier's order and the schemas are where the runners read them; and the archive's index lists each move. | next: in the next quiet merge window after A86 |
| A89 | Consolidate the rulings: go through every ruling and make it consistent with the current version of Conduit, on Opus and lean; which document is the home of which fact (point 7) is settled here, with the triage's allocation as its input. | [Ruling 92](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-92/README.md), points 7 and 10 | Every ruling's record and IN_FORCE.md's lines agree with the current version of Conduit, each fact is stated in one place and cited elsewhere, and the change has merged on the local gate's pass. | next ([ruling 92](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-92/README.md), point 10) |

### P3 — vocabulary

| ID | Action | Source | Done when | Status |
| --- | --- | --- | --- | --- |
| A29 | Apply the chosen names as each area is converted into the specification, recording old and new spellings in the vocabulary map. | A28 | No area is rewritten twice for naming. | in progress: ruled names applied; [retired meanings](../../spec/definitions.md#words-the-promises-do-not-use) kept; no mass renaming of history. |

### Organization and publication after v0

| ID | Action | Source | Done when | Status |
| --- | --- | --- | --- | --- |
| A75 | Bring the v0 engine and the full experiment evidence to the owner for a publication decision. | Ruling 47 | The required experiments have passed, observational findings are recorded, and the owner has judged whether the system works and is worth publishing. | open |
| A76 | Carry out the organization transition and first public preview. | Ruling 47 | The project owns the main repo and public namespace, and a released runtime, an independently released official integration and an external package-author path meet the [preview criteria](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-47/README.md#actions-after-a-decision-to-publish). | open: after a positive A75 decision and the owner's [account steps](../guides/move-to-conduitlang.md). |

### Done since ruling 39

| ID | Action | Source | Done when | Status |
| --- | --- | --- | --- | --- |
| A88 | Write [ruling 91](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-91/README.md)'s two decisions into `spec/` and the engine, in one order: an account check already in flight as a sign-in's wait ended that answers another account holds the Agent, with no hook after the wait (point 1); and IFC-049's message for `carried: false` names no method (point 2); each as IN_FORCE.md, topic 9, words it, the coordinator's readings included: the hold is PND-011's `SignInUndone` condition, and the message and the core `carried` description keep "at it or over a connection Conduit manages". | [Ruling 91](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-91/README.md), points 1 and 2 | PND-011, PND-010, `sign-in.v1`'s description, IFC-049 and the `carried` description say what IN_FORCE.md's two lines of ruling 91 give, with one case showing the hold; the engine holds the instance on such a late answer and writes the new message, each with a test; the limits in `spec/README.md`, "Pending actions, sign-in and the network", topic 9's line that a sign-in to another account is undone under PND-011, and IN_FORCE.md's line for ruling 80 point 8, which cites IFC-049's message and the `carried` description, are rechecked and each extended or recorded as standing, with why; the order has merged on the local gate's pass, and neither line is spec pending any more. | done 2026-11-20: [order 216](https://github.com/shrav-k/conduit/blob/b49e8629b087a32f903214ffb517810ab84c471c/docs/work-orders/216-ruling-91-spec-and-engine.md) wrote both decisions into `spec/` and the engine. |
| A20 | Rule on v0 authorization scope. | D5 | The cross-path, issuer-independence and provider-scope questions each have an answer. | done 2026-11-14: [ruling 78](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-78/README.md), point 3.3. Cross-path rests on ACC-009, issuer-independence on ACC-030, and provider scope on its promises or is stated as open, in [v0's drafted security claim](../../engine/CONFORMANCE.md#v0s-security-claim-drafted). |
| A72 | Show the roadmap where a reader finds it: the order of the work, what comes next, and each experiment and probe with its state and what it feeds. | Ruling 45 | A reader can tell from the entry points, without reading this tracker, what is next and whether an experiment they have in mind is already planned. | done 2026-11-09: roadmap at root, ruling 45. |
| A69 | Apply D06 and D12 of round 6 as the owner accepted them, revised, after ruling 44: a package's own Operation contract states no default implementation, and the engine implements the operations of the core package by rule; names stay the only address, and `set-up.v1`, `retire.v1`, `inspect.v1` and `unregister.v1` take an optional expected ID, which reports conflict where the object that the name resolves to has another. | Ruling 44, [after the ruling](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-44/README.md#after-the-ruling) | Written as promises, in the core package, the schemas and the examples, and logged beside round 6's decisions. | done 2026-11-07: D06/D12 revised and applied; CTR-002, TPL-003/004, LIF-037; LIF-031 unchanged. |
| A43 | Write the schemas and a strict loader in Rust. | G3 | Every scenario file validates and the negative cases are rejected. | done 2026-11-09: strict loader, increment 1. |
| A21 | Repair status and consistency defects in the documents. | Q10 | Each item under [known inconsistencies](https://github.com/shrav-k/conduit/blob/f1cb473493fbb7b8667686d6fdf639ae96579ec3/docs/archive/plan-audit-history.md#known-inconsistencies) is fixed or dropped. | done: ruling 55 dropped the five remaining inconsistencies. |

## Experiment program

The experiment program, accepted by ruling 9 and amended by later rulings, among them 16, 40,
41, 44 and 45, is in the roadmap: its
[claim, methods and scenarios](../../ROADMAP.md#the-experiment-program), the
[order of the work](../../ROADMAP.md#the-order-of-the-work) and the row of every
[experiment and probe](../../ROADMAP.md#experiments-and-probes). It moved there under A72, and
[the log](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-45/log-roadmap.md) says what moved from where.

### Round 6's evidence and measurements

Round 6's evidence cases and measurements, placed by scenario, are in the
[roadmap](../../ROADMAP.md#round-6s-evidence-and-measurements).
