# How we work

Status: in force ([DEC-187](docs/decisions/log.md#dec-187-2026-11-24-how-we-work-and-the-decision-log-are-in-force-now)).

Under DEC-187, IN_FORCE.md and the audit are archived. This file holds the rules of the work
and the [preservation tests](#preservation-tests); the [decision log](docs/decisions/log.md)
holds the owner's decisions, [spec/](spec/README.md) alone binds behavior, and
[ROADMAP.md](ROADMAP.md) holds the work. Until a later order places each line,
[the archived IN_FORCE.md](docs/archive/IN_FORCE.md) states the rulings in force those homes
do not hold, as [AGENTS.md](AGENTS.md#what-holds) explains. The
[archived audit](docs/archive/AUDIT.md) still supplies action items to `tools/check_roadmap.py`.
[AGENTS.md](AGENTS.md#start-here) replaces the removed handover as the one start point; the
coordinator's state stays outside the tree until `wo status` computes it (DEC-183).

The owner chose a separate file for the rules of the work, at the root, ruling 92's rules first
([DEC-001](docs/decisions/log.md#dec-001-2026-11-20-the-decision-framework),
[DEC-028](docs/decisions/log.md#dec-028-2026-11-20-ruling-92s-rules)).

The form: one rule per line, current rules only, at most 12 KB in all. Each line ends with the
decision it comes from (`DEC-NNN`, or `ruling N pt M`) and one label saying how it is enforced:

- `checked: tools/…`, a check in the gate;
- `refused: <operation>`, a Conduit operation that refuses the breach;
- `by review`, the read of each order, until a check or a refusal replaces it.

A rule names no date and no order number. Conduit's own behavior is not here: it is in
[`spec/`](spec/README.md).

## 1. The rules of the work

1. **Purpose gate.** Every order names the [preservation tests](#preservation-tests) it serves; an order that adds a per-Agent copy of a shared thing fails test 3 and is refused; an order over 20 KB is a sign that the engine should do the work, not a document. (DEC-028, ruling 92 pt 1) `by review`
2. **No private code.** The engine is Rust, and a package may be written in any language; other code in the tree is Rust, and the Python checkers in `tools/` and the Workflow tool's JavaScript are the named exceptions. Code in the tree is tested against the real binary, private values live only in configuration outside the tree, and a gap in the engine is a finding and an order, never a script. (DEC-025, DEC-028, DEC-111, ruling 92 pt 2) `by review`
3. **"Should this exist", once, before dispatch.** Each order answers which existing tool does this and, if none, which promise makes it Conduit's; "none" is a finding against the contract, not a licence to build. (DEC-028, DEC-003, ruling 92 pt 3) `by review`
4. **Token discipline.** An order gets one read, of its diff, after the local gate passes, and no read rounds on order texts; a must is a failing case or test, not a prose finding; every run records its tokens; the target is a fresh reader's orientation under 10k tokens. (DEC-028, ruling 92 pt 4) `by review`
5. **Milestone check-ins are scenarios**: S2 live, A78's stage 2 through Conduits, a provider called; between them the owner sees one ratio each week, of lines under `spec/` and `engine/` to lines under `docs/work-orders/` and `docs/proposals/`, and if it falls, orders stop until it recovers. (DEC-028, ruling 92 pt 5) `by review`
6. **The coordinator's decisions are not the owner's.** A decision the owner did not make is a Record line marked as the coordinator's, which the owner may strike until the owner confirms it, and never a log entry. (DEC-029, DEC-028, ruling 92 pt 6) `by review`
7. **One place per fact.** A fact is stated in one place and cited, not restated, everywhere else. (DEC-028, ruling 92 pt 7) `by review`
8. **A scenario passes only when the access it exists to show was exercised**: a refusal, a close, a shared thing never copied. (DEC-028, ruling 92 pt 8) `by review`

## 2. Who decides and who does

From [DEC-029](docs/decisions/log.md#dec-029-2026-11-20-who-decides-and-who-does).
The live rules below come from
[the audit's authority section](docs/archive/AUDIT.md#who-decides-what), with later
qualifications kept in
[the archived rulings](docs/archive/IN_FORCE.md#15-how-the-work-is-governed). Historical
settlements and handover details stay in those sources.

- The owner makes rulings. The specification binds behavior, whatever a record's standing.
  (DEC-029) `by review`
- The coordinator may settle a cold reader's finding unless it changes what Conduit is for,
  and may settle a build finding; a fix that adds or removes a feature goes to the owner.
  A coordinator may settle a small finding that adds a feature, logged for the owner to
  strike, except, until the S1 rerun, one that could move S1's author counts: CLI flags,
  short-form keys, templates and defaults. (DEC-029, ruling 37, ruling 46 pt 4, ruling 71 pt 4)
  `by review`
- The coordinator is the admin session: it plans and decides, writes the orders, reviews
  workers' reports and accepts or undoes each worker's own choice. It is not the owner.
  A worker carries out one order, changes only what it allows, lists its own choices apart
  and commits nothing; [work orders](docs/implementation/WORK_ORDERS.md) define the process.
  (DEC-029, ruling 48) `by review`
- Until the S1 rerun's pin, one coordinator, the admin session, settles the remaining findings,
  and no lane runs beside it; from the pin, two or three coordinators do so. Each plans,
  decides and reviews, and logs each decision for the owner to strike. The admin session
  keeps merge authority for the core, the conformance runner and manifest, `spec/`, the
  archived IN_FORCE.md and the ledger. A lane coordinator merges only pull requests confined
  to its lane's paths, once the local gate passes and the fresh read finds no must; a conflict
  between lanes goes to the merge authority. (DEC-029, ruling 78 pt 1, ruling 80 pt 10)
  `by review`
- Sessions writing the language commit and push at milestones to their pull-request branch.
  (DEC-029, ruling 38) `by review`
- A cold reader is a separate session started with no context, given only `spec/` or the whole
  repository. It changes nothing and writes a report, which is kept outside the tree; the
  counts of findings for a round are the counts of those reports. (DEC-029) `by review`
- An editor is a separate session started to apply decisions to named files. It logs each
  choice it makes and lists what needs a new decision without deciding it.
  (DEC-029) `by review`
- The records distinguish owner rulings, coordinator decisions on findings and editor choices.
  A coordinator's logged choice stays open to the owner's confirmation or strike. Acceptance
  does not stop a later reader from challenging a decision. (DEC-029, ruling 39 pt 6)
  `by review`

## 3. Branches, gates and merges

From [DEC-030](docs/decisions/log.md#dec-030-2026-11-20-how-an-order-runs-and-merges).

- A worker runs the whole engine suite at most once, at the end; a verifier or reader runs only
  what settles a doubt; the gate runs everything before each merge. (DEC-033) `by review`
- An order that changes a modelled promise's text marks its row of 012's account "text changed,
  not rerun". (DEC-033) `checked: tools/check_model_account.py`
- A commit passes the gate only when its author and its committer are each `Conduit work
  order <work-orders@conduit.invalid>` or a human contributor that [CONTRIBUTORS](CONTRIBUTORS)
  lists at the merge base. (DEC-089) `checked: tools/gate.py`
- Agents and the coordinator commit as the work-order identity; a listed human commits under
  their own name and opens their branch's pull request, and its rebase and squash keep them as
  author; only the owner approves a line of `CONTRIBUTORS`. (DEC-089) `by review`

## 4. Proof: scenarios, experiments and measurement

From [DEC-026](docs/decisions/log.md#dec-026-2026-11-20-proof-cases-experiments-measurement).

## 5. The dogfood

From [DEC-027](docs/decisions/log.md#dec-027-2026-11-20-conduit-builds-conduit-directly-through-conduit).
Rules about the owner's own accounts and machines are private, held by the coordinator.

## 6. Model access and allowances

From [DEC-019](docs/decisions/log.md#dec-019-2026-11-20-model-access-subscriptions-now-a-gateway-route-later).

## 7. Scope

From [DEC-004](docs/decisions/log.md#dec-004-2026-11-20-the-scope-guard-and-v0s-scope).

## 8. Records: where each fact lives

1. **Git is the archive.** A retired file leaves the tree, and a link to it points at its last commit. (DEC-031) `checked: tools/check_docs.py`
2. **The archive's index** ([docs/archive/README.md](docs/archive/README.md)) keeps one line per retired item. (DEC-031) `by review`
3. **Tracking stays in the repository**, as rows of [ROADMAP.md](ROADMAP.md), with no GitHub issues for now; the scheme for tracking is discussed when the repository becomes a GitHub organization. (DEC-031) `by review`
4. **Changelog fragments.** A change to `spec/` writes its lines in its own fragment under `spec/changes/`, in the form [spec/CHANGES.md](spec/CHANGES.md) states; a release moves them into that file. (DEC-177) `checked: tools/check_decisions.py`
5. **No stored counts.** The READMEs of `spec/`, `spec/core/` and `spec/schemas/` state no count; the checkers print the totals. (DEC-177) `checked: tools/check_schemas.py`
6. **Expected-failure fragments.** A change that lists a case the build does not pass yet writes the entry in its own fragment under `conformance/expected-failures/`, in the form [conformance/README.md](conformance/README.md#expected-failures) states, and the change that makes the case pass removes the entry from the fragment that holds it, deleting a fragment it empties; the runner and `tools/promise_standing.py` read every fragment as one list and refuse a case listed twice. (DEC-190) `checked: tools/gate.py`
7. **Each part has a catalog entry**, `.part.yaml` in its directory, with its kind, owner, status and interfaces, and its own AGENTS.md; every file belongs to a part, an order that changes what an entry says changes the entry, and [docs/PARTS.md](docs/PARTS.md) is generated from the entries. (DEC-197) `checked: tools/check_parts.py`

## 9. Publication and organization

From [DEC-005](docs/decisions/log.md#dec-005-2026-11-20-v0s-gate-publication-and-stewardship) and
[DEC-021](docs/decisions/log.md#dec-021-2026-11-20-how-packages-are-organized).

## Preservation tests

From ruling 17; each change is checked against them. A grant is the access an open Conduit
carries, and "provision" is setting up (rulings 27 to 29); the tests are not reworded.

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
