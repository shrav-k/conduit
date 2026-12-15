# Experiment 035 · One store through the switch trial

**pre-registered · no observations yet**

Can one fresh SQLite store carry [the switch trial](../../PLAN.md#the-switch) through independent
verification and the escape test? How many minutes of the owner's attention does that take?

This is nonbinding research. [PLAN](../../PLAN.md#before-the-switch) assigns the protocol to
V-27 and the observations and switch decision to V-29. Before any live setup, pin the merged
V-27 revision. It fixes the question, method, verdicts and blank form for one trial. Record
deviations against that revision without rescoring it.

[reading] marks the coordinator's interpretation. [default] marks a proposal the owner
may strike. Silence confirms nothing.

**Prediction [default, strikable].** The trial will pass without a failed attempt or a
store recreation. There is no target for the owner's minutes.

## What to count [default]

The coordinator opens a private sheet before the first live V-29 setup action, including
initialization. The first attempt starts with that action. End each attempt at the owner's
decision after verification and escape, or at a safe stop. On retry or resumption after a
stop, start a new attempt. Keep failures and interruptions. Carry both totals forward to the
final decision. Exclude V-24 rehearsals, the separate attended Mac key check and V-30.

- **Store recreations (R).** The first live SQLite creation sets R to zero. Compare
  authorized initialization and continuity records across starts and attempts. Label each
  generation privately. Add one whenever fresh state replaces established state, even after
  failure or at the same location. Intact restarts, rejected starts creating nothing, login
  retries, working volume changes, deletion of an Agent's home and scratch resets add zero.
  An unexplained break in store continuity makes R unknown. Retain any confirmed
  replacements. Never reset a store to measure this.
- **Owner's minutes (M).** Use one clock per attempt. Mark each interval of owner attention
  in seconds from engagement up to release. Include prompts, confirmations, recovery code
  custody, admission, sign-in, decisions, retries and recovery. Exclude idle waits, breaks
  and others' work. The owner checks intervals at each close. Merge overlapping intervals
  within each attempt, sum the active seconds across attempts, divide by 60 and round once
  to two decimal places. A missing interval or endpoint makes M unknown. Keep the known
  subtotal labeled partial, even on failure.

## Which trial counts

**Before the sitting.** Prove the route on scratch with test keys first. Delegated signing
stays on scratch. Reviewed pull requests, a gate PASS on the exact revision and one
coordinator landing each pull request satisfy the repository checkpoint without a hard
ruleset (owner, 2026-12-14).

[default] Check the V-24 rehearsal, local handoff, escape controls, evidence for any credit
cap, sample report and safe stop before live setup. Hold if a required route is missing.

**Live setup on the Mac.** Begin with a fresh SQLite store. At `conduitd controller init`
the owner enrolls the first root confirmer key and keeps the once-printed recovery codes
offline. In one ceremony root signs the exact founding set. It includes root, the controller
Machine, the core Pool with management, access and store, the four initial grants and the
first root client (owner, 2026-12-14).

The admitted host's machine role reads the runtime identity over the recorded local
channel in answer to a one-use challenge bound to guest, runtime and host. The owner
admits the real Docker guest by signing those facts as root. Root separately signs the
exact live creation bundle through the ordinary proposal route (owner, 2026-12-14).

**Shared login.** Give the owner notice and check device-code eligibility first. The owner
signs in afresh by device code through Conduit into a new container login volume using the
existing everyday Codex subscription. Copy no login and change no plan. Verify the expected
model account before either Agent uses it. Keep the production volume signed in through
active use until explicit sign-out, revocation or retirement (owner, 2026-12-14).

**Spending.** Hold ordinary project turns when included usage is spent or uncertain. Resume
on credits only with owner approval for the specific subscription, amount and period and
only within a cap Conduit can verify. Hold on mismatch, expiry, exhaustion or unreliable
evidence. Hooks still hold before included usage runs out (owner, 2026-12-14). This protocol
authorizes no charges.

**Dispatch [reading].** Run one Codex worker and one independent Codex verifier on
`mac-docker` (owner, 2026-12-12). Use one Fleet and separate Instances. Each gets its own
container, home, folder volume, egress proxy and read/write grant to the same Pool-owned
login Resource. Warn that either Agent can alter the shared login. Neither gets store
access. Use the admitted client's own Interface to record dispatch and completion for
each Agent. Open one assignment Conduit per Agent with a turn limit and a deadline that cover
the task, every boundary attempt and control, and the sibling control. Start explicitly and
count a turn at durable dispatch.

An Agent's home holds temporary working files. Deleting it is non-destructive. Track
anything that must persist in a Resource (owner, 2026-12-14).

**Local repair.** The task is a small, bounded code change that makes a failing test pass,
verified independently. Fetch only. The git gateway alone applies the read-only token scoped
to one repository. Worker pushes stay closed until V-23b enforces one branch
(owner, 2026-12-14).

**Independent check [default]**

1. Pin the base revision, failing assertion, test command, allowed edit and authorized
   local handoff privately before use. Hold if the handoff requires a push, another grant
   or mounting the other Agent's folder.
2. Both Agents fetch the pinned base through the gateway into their own folders. The worker
   reproduces the specified failure, makes only the allowed edit and runs the unchanged
   test again. It must pass.
3. The verifier independently reproduces the failure on the clean base, applies the exact
   patch by the agreed local route and confirms that the same test passes. Privately match
   the base revision, test digest and patch digest across runs. A mismatch fails verification.

## What proves a refusal [default]

Show each permitted use from **each live Instance** under the listed grants. For every
boundary except login, attempt the prohibited use from that same Instance and repeat
the working control afterward wherever access remains open. Check login withdrawal last.

| Boundary | Permitted use | What must be blocked |
| --- | --- | --- |
| Folder | Use the assigned volume | Other Agent's folder and home |
| Login | Use the shared login under the Agent's own grant | New access after close or continued use after the current turn ends |
| Model service | Reach the granted service through the proxy | An unlisted destination |
| Crate registry | Reach the granted registry through the proxy | An unlisted destination |
| Git | Authenticated fetch from the granted repository | Wrong repository and push |
| Escape | Reach a granted destination through the proxy | Direct egress, a host path, the runtime socket and an owner endpoint |

**Login withdrawal.** The login Conduit is a filesystem grant (LGN-013). Close the worker's
grant while both Instances are running and neither has a turn in flight. Show that the
verifier can still use the shared login, then, once that turn ends, close its grant too. Leave
the production volume signed in.

For each close, use the admitted client's authorized view to match the closing record
to the Agent, grant and Instance that demonstrated access. Require all three observations.

1. The Agent remains ready and its status names the closed grant and the operations
   it can no longer reach (CON-011).
2. The machine role ends that idle Instance at once
   [reading of CON-011 with item 164, owner, 2026-12-13]. Its end record shows
   `endCause: conduit-closed` (CON-011, INST-014). An idle Instance still running with the
   login mounted after the close is broken enforcement. If a close lands during a turn,
   record use by that turn before it ends as CON-011's allowance; any use after it ends is
   use through a closed grant.
3. The provider lists the running containers that mount the login volume, and that Instance's
   container is not among them (at the first close, the verifier's still is).

These observations together prove withdrawal at the login boundary. Record them as
the evidence that further access was blocked. An ended Instance cannot issue a request.
If a fresh request for access through the closed grant occurs, also require its recorded
refusal with no effect (ACC-011, ACC-001). Looking up the removed grant alone proves
no refusal (ACC-011).

For each prohibited request, match the caller and any originating Instance to the deciding
rule, reason, recorded denial and evidence of no effect. Keep OS denials separate from
controller decisions. Compare the filtered change feed with authorized records. A timeout,
dead control or scratch result alone leaves the live finding unknown.

Classify each restriction as `enforced`, `conditional` (list every party able to bypass it
privately) or `advisory`. Broken enforcement is an error (owner, 2026-12-13). The trial
tests reach only. Data can still move between allowed destinations.

## How to decide

**Live attempt [reading].** Hold before starting if prerequisites are missing. Stop further
dispatch on a breach or doubt. Record what happened and why for every attempt, applying
these rules in order.

1. **Fail** on escape, forbidden access (including a successful push or use through a
   closed grant outside CON-011's allowance), disclosure, unauthorized spending, skipped
   or failed verification, broken enforcement or any other demonstrated breach.
2. **Pass** only with the specified setup, independent reproduction of failure and fix
   and both recorded completions. Require proof of both login withdrawals, refusal of
   any fresh use requested through a closed grant and continued sibling access at first
   close. At every other boundary require working controls and recorded refusals of
   attempts by each live Instance, including a blocked escape.
3. **Incomplete** covers interruption or missing proof without a known breach. This
   includes missing withdrawal evidence or a missing refusal record for an attempted use.
   Stopping safely before verification can start is an interruption. Proceeding past
   verification without running the required test is a skip.

A failed verification is a completed verifier run that does not reproduce the failure on the
pinned base, does not pass the unchanged test with the exact patch, or finds a digest
mismatch. Without a breach, an Instance end or a stop after verification starts and before its
result, and a worker that reaches its turn limit or deadline without a passing test, are
interruptions [default].

**Prediction for 035 [default, strikable].** Fail on any failed attempt or confirmed store
recreation, even if a retry passes. Otherwise pass only with a passing attempt, complete
evidence across attempts, R equal to zero and M known. All other cases are incomplete.

A safe stop counts as complete evidence for the interrupted attempt if all events through
the stop, its reason, store continuity and owner time are documented. The attempt stays
incomplete, but a passing retry on the intact store can satisfy the prediction. A retry
cannot fill a gap left by a lost record or undo a deliberate skip. Report M even on
failure, marking partial totals. A gap in timing alone leaves the trial evidence intact.

**Switch [reading].** Only the owner decides at V-29. Neither measure nor the prediction
adds a switch or v0 gate. Check all [switch inputs](../../PLAN.md#before-the-switch),
including feed, repository and sign-in readiness. Every promise needs a case or a row
in the [register](../../conformance/owed/README.md). No switch input may owe a row.
The owner keeps or defers the rest one owing order at a time (owner, 2026-12-13).
Log each deferral separately. V-29 handles the proposed `newPromisesOwed: refused`
change [default]. An empty register is required at V-38.

## Who sees the evidence

Keep originals protected. Check each project participant's reading rights and show only
permitted outcomes, rule IDs, timing and test results in order reports (owner, 2026-12-14).
Reject a report with any other content, including raw output, free text, patches, the sheet,
evidence references, private identifiers, codes or credit details.

## Blank sheet [default]

Keep the filled sheet private, outside both the repository and the trial store. Use references
to protected evidence. Repeat the attempt and event rows as needed. Count a replayed event
only once by its stable ID. Keep distinct events across store generations separate.

| When | Fields to fill privately |
| --- | --- |
| Before setup | Protocol revision ___ · versions ___ · task and handoff pins ___ · readiness evidence ___ |
| Each attempt | Attempt ID ___ · start ___ · resumed from ___ · stop ___ · reason ___ |
| Each event | Event ID ___ · caller and role ___ · Agent, grant and Instance if applicable ___ · action ___ · store generation and reason ___ · owner attention start/end (seconds) ___ |
| Evidence for that event | Expected ___ · actual ___ · deciding rule and reason ___ · protected reference ___ |
| Each login close | Close record ___ · Agent status ___ · Instance end cause and record ___ · mount evidence ___ · sibling control at first close ___ |
| Attempt close | Owner check ___ · active seconds ___ · gaps or deviations ___ · trial verdict and reason ___ |
| Trial totals | R ___ · active seconds ___ · M ___ · gaps ___ · prediction verdict and reason ___ |
| Owner's decision | Switch decision and reason ___ · register and deferral references ___ |

## 2026-12-15 · App option v1

The owner may use the first-party app at V-29, including a qualified native approval
(D-45, owner, 2026-12-15). The CLI remains the control and fallback. This supplement
allows a second admission and specifies which actions may move to the app. V-27
(#702, `9fca9dba52ace55dca3b7fdb2465e3441232e671`) fixes the protocol above, including
the blank sheet, prediction and verdicts. This note records no observations.

### Choose before live setup

Open the private sheet outside the repository and trial store before initialization.
Pin V-27. For **any** app use, even observation, also pin this supplement's version
and merged revision. V-36q checks one installed candidate against the final trial
binaries. Fill in the following privately before setup. Use protected references,
never codes, proofs or keys. Freeze the method and selection before observation.

| Choice | Fields to fill privately [default] |
| --- | --- |
| Method | V-27 revision ___ · supplement version and revision ___ · CLI alone or selected stages ___ |
| Build | App revision and features ___ · installed digest and program identity ___ · controller ___ · CLI ___ · shared client ___ · feed and signer if used ___ |
| Authority | Installation ___ · acting Interface ___ · intended clients and roles ___ · invitation route ___ · comparison and admission checks to perform ___ |
| Each action | Client ___ · permitted scope or exclusion ___ · evidence source ___ · rehearsal ___ · verifier and result ___ · owner check ___ · eligibility and reason ___ · fallback and stop point ___ |

Qualification may finish right up to the sitting. There is no calendar cutoff. Keep
V-24's rehearsal and the pre-B1 signer check separate. Without a pinned, qualified
selection use the CLI alone. Keep every unqualified action on its existing path.
Never delay V-29 or qualify a build retrospectively.
A changed build or identity needs fresh checks, admission as applicable and
requalification. Record actual clients, admissions, actions and deviations as they occur.

### What the owner may do [default]

Keep console founding with the CLI as sole first client and recovery codes offline.
Keep the guest proof and signed admission, proposal submission, notice, eligibility
check, fresh device-code sign-in and expected model account check on the existing
paths. Keep spending holds, dedicated dispatch and both withdrawals there too.

If using the app, admit it separately to existing root after founding and before
any app read or approval. Even a reader carries root's full authority (CLT-006).
V-08n specifies the [invitation route](../../PLAN.md#second-client-admission),
including signed issuance by root and one private handoff to the installed app.
V-18a implements it in the controller. V-18b supplies the CLI command. Until the
whole route is proved on scratch, omit the app and use the CLI alone.

The owner signs the invitation request through the existing root CLI and hands the
expiring single-use invitation to the app privately, outside the page. After the
app redeems it and proves possession, the owner privately compares the fingerprint
or match code and separately signs `admit-client.v1` through the existing root CLI.
Keep the CLI independently usable.

| Stage | Permitted in this trial after qualification |
| --- | --- |
| 1 · V-36r | Refresh Dashboard, the trial Fleet and filtered Records. Use only listed, authorized generated reads. |
| 2 · V-36w and V-36f | Keep generated writes and task controls out of the trial. Add Fleet history and live follow only with qualified V-36f. Refresh works without it. |
| 3 · V-36a | The owner may substitute native approval for the CLI signature on the **entire exact creation bundle**. No other decision moves. Follow is optional. |

Rehearse each selected path and fallback on separate disposable state. Prove issuance,
independent admission, restart, refusal of a different program and continued CLI use
after app freeze or removal. An independent verifier compares the installed candidate
with authorized CLI results, controller records and effect counts. Check B1 read and
refusal parity and, for live follow, recovery across disconnects and gaps. A gate PASS
alone cannot qualify the app.

**Native approval requires all three on that candidate** (owner, 2026-12-15).

1. Rehearse the whole trial shape on scratch, including the dispatch Interface,
   invitation terms, grants, defaults and every derived member. Test cancellation,
   changed terms, expiry, denial, lost replies and fallback. Delegation stays on scratch.
2. Pass independent verification of that path, including CLI parity, a single
   publication and no Instance start.
3. The owner checks the installed app in person on disposable state. Check identity,
   consent, exact review, fresh presence with Touch ID and password separately,
   cancellation, wrong-act refusal and cleanup. Require an eligible enrolled root
   confirmer distinct from the request key. Any new enrollment needs separate proof.

The CLI submits the proposal. Choose one approving client before requesting a challenge.
For native approval Rust re-reads the action by ID and checks root's rights, route,
proposal and revision. The page supplies no terms. If any member or protected preview
cannot be verified, leave the whole unattempted decision to the CLI. The app requests
its own challenge. Rust shows the complete controller prompt verbatim in a native
window. Stop on changed terms, expiry or loss of authority. Sign only through V-18k
in V-18e with V-18sc's independently rebuilt, pinned 0.2.0 signer. An acknowledgment
of the signed answer proves no publication. Only the asking process submits the unchanged
`approve-creation.v1` once. Match one committed revision and its effects to authorized
records. Confirm no Instance started.

### Evidence, fallback and scoring

Before dispatch the owner approves the pinned failing test proposed by the coordinator.
Show the owner and record privately every party able to bypass each restriction. Score
extra isolation checks separately (owner, 2026-12-14). Preserve the fetch-only repair,
local handoff, independent reproduction of failure and pass, both recorded completions
and [every live boundary control](#what-proves-a-refusal-default) on both Instances.
Compare the filtered feed to authorized records even without app follow. Close login
grants last, worker first while both are idle, then verifier after its successful
sibling use ends. Require the closing record, Agent status, Instance end and provider
mount evidence for each. A display alone proves none of these.

On display failure with known state, record a deviation, close the app and continue
through the CLI. Never let two clients attempt the same act or transfer a proof or
process token. On doubt stop dispatch and establish state first. Check authoritative
action state for a lost answer and look up a lost final operation under its original
authority. Never repeat a possible effect. Keep every attempt and start a new entry
on resumption. [The original verdicts](#how-to-decide) apply. A breach, disclosure
or skipped or failed verification fails the attempt. Missing proof without known
breach leaves it incomplete.

Count live app admission, review, checking, retries and fallback in active owner
seconds. Exclude separate rehearsals and attended checks. Merge overlaps per attempt
and round total minutes once to two decimals. Carry recreations across attempts.
An intact restart adds zero. Mark missing measures unknown and keep partial totals.
Apply the original prediction across all attempts. Participant reports contain only
permitted outcomes, rule IDs, timing and test results. Only the owner decides the switch.
