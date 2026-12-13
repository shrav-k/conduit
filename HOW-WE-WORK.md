# How we work

Status: in force (D-01). This file holds the rules of the work, one per line. The owner's decisions
are in [docs/decisions.md](docs/decisions.md), the work in [PLAN.md](PLAN.md), and Conduit's own
behavior in [`spec/`](spec/README.md), which alone binds. Each line ends with the decision it comes
from and how it is enforced: `checked: tools/…` (a check in the gate), `refused: <operation>` (a
Conduit refusal), or `by review` (the reads of each order). A rule names no date and no order.

## 1. Decisions

1. **The owner decides.** A decision or reading that is not the owner's is labeled as the coordinator's, stays open to the owner's strike until confirmed, and is never logged as the owner's. (D-02) `by review`
2. **`spec/` alone binds.** A change is done when spec text and a case that can fail exist. (D-01) `by review`
3. **The log's form.** Each D- entry quotes the owner, states its rule, and names the old numbers it carries, with its tag. (D-01) `checked: tools/check_decisions.py`
4. **The owner is cited by date**, as `(owner, YYYY-MM-DD)`; no public file cites a line of a private file, though an entry may name the private item it comes from. (D-01) `by review`
5. **The log holds decisions in force only**: one current rule per entry, a later decision folded into the entry it changes, a superseded entry deleted in the change that supersedes it; an open question never enters it. (D-01, reading) `by review`
6. **Deferring or dropping an accepted capability needs its own log entry**; there is no freeze. (D-02) `by review`
7. **A contributor's proposals.** A change a contributor proposes to the spec, the controller, the client contract, the log or these rules goes to the owner, who rules. (D-45) `by review`

## 2. The rules of the work

8. **Purpose gate.** Every order names the preservation tests it serves (D-04); one that copies a shared thing to an Agent is refused; an order over 20 KB is a sign the controller should do the work. (D-58) `by review`
9. **Languages.** `conduitd` is Rust; a package may be in any language; tooling and experiments are Rust; the Python checkers in `tools/` and the Workflow tool's JavaScript are the named exceptions. (D-52) `by review`
10. **No private code, no glue.** Code is tested against the real binary, private values live only outside the tree, and a gap in Conduit is a finding and an order, never a script. (D-58, D-52) `by review`
11. **"Should this exist", once, before dispatch**: which existing tool does this and, if none, which promise makes it Conduit's. (D-58, D-05) `by review`
12. **Token discipline.** No read rounds on order texts; a must is a failing case or test, not a prose finding; every turn records its tokens. (D-58) `by review`
13. **One place per fact.** A fact is stated once and cited everywhere else. (D-58) `by review`
14. **Access must be exercised.** A scenario passes only when the access it exists to show was exercised: a refusal, a close, a shared thing never copied. (D-58) `by review`
15. **Vendors stay out of the spec.** Its own text names no vendor and no one tool's flags, and its examples are vendor-neutral, such as `worker-7@lab-containers`; packages, guides, the dogfood and the app use real names. (D-05) `by review`
16. **The spec's words.** US spelling, a quote keeping its own; kinds in PascalCase, keys in camelCase and values lowercase with hyphens, as MCP and JSON Schema write them; never a bare "account". (D-49, D-67) `by review`
17. **No admin-console change as a guard.** Conduit tracks usage itself. (D-43) `by review`

## 3. Orders and phase 0

18. **Order texts live in `PLAN.md` and the squash message**, never as files in the tree. (D-08) `by review`
19. **Phase 0.** Until the first order runs through the new dogfood, the coordinator works as Claude Code normally does, with subagents and Workflow scripts; Codex sessions and Claude sessions both build, the client and UI orders going to a second Claude account once it signs in by its container route, never natively, Codex or a Claude subagent standing in until then; the gate and the merge are by hand. (D-10; that account's orders, reading) `by review`
20. **Concurrency.** Rust orders build as the Mac supports them: three at once, a fourth once a measured day shows room; spec and text orders run beside them. (D-10; the fourth, reading) `by review`
21. **The ledger.** Every hand step is a row in `PLAN.md` naming the order that retires it. (D-10; D-08, reading) `by review`
22. **Logins in phase 0.** Codex builds on the owner's everyday login (one subscription login, CLI pinned); a login is added when usage runs out, signing in fresh into its own login volume, never onto the Mac. (D-10; D-40, reading) `by review`
23. **Workflow scripts** may run phase 0's hand steps until the switch, and never enter the tree. (D-10) `by review`
24. **After phase 0, Conduit builds Conduit**, directly through Conduit. Its first container Agents are the Codex worker and verifier, signed in by device code into their login volumes; the Claude Code reader follows once its container sign-in is researched. (D-62, D-21, D-39) `by review`
25. **When a login hits its limit**, that model account's work pauses and never moves to another model account, and the coordinator tells the owner at once; overnight, the other builders go on and the morning's state report says so; an API key is never a fallback. (D-10, D-42, D-62; overnight, reading) `by review`
26. **Testing stays minimal until v0.** A builder runs the whole suite at most once, at the end; a verifier or reader runs only what settles a doubt; the gate chooses tests by what a change reaches. (D-58) `by review`
27. **Every promise without a case is listed**: each has a row in the file named for the order that owes its case; a promise with a case keeps a citing case (one the build does not pass is listed as an expected failure); until the switch a new promise may land owed, and from the switch it needs a case. The conformance runner checks the rows too. (D-58) `checked: tools/set_names.py`
28. **AGENTS.md stays at most 150 lines.** (D-59) `checked: tools/check_decisions.py`

## 4. Reads, gate and merge

29. **Every order is read before it merges.** A Codex verifier reads it blind; a Claude reader also reads, blind and at the same time, an order that changes `spec/`, a diagnostic or refusal, agent- or owner-facing text, or a README; one fix turn covers both; nothing merges unread. (D-59) `by review`
30. **A merge waits for `tools/gate.py` to pass** on the Mac; CI is a second opinion until it matches. (D-60, D-56) `checked: tools/gate.py`
31. **A second machine's results never decide a merge.** A build box's Linux leg is advisory: a failure there is a finding with one recorded fix turn, and a merge goes ahead while the box is down, saying so in its record. (D-60, D-13) `by review`
32. **Commit identity.** A commit passes the gate only when its author and its committer are each the work-order identity that [CONTRIBUTING.md](CONTRIBUTING.md) gives or a human contributor that [CONTRIBUTORS](CONTRIBUTORS) lists; only the owner approves a line there. (D-61) `checked: tools/gate.py`
33. **A listed human commits under their own name**, and the squash merge keeps them as author. (D-61) `by review`
34. **Batching in the queue.** Once a queue exists, it may gate up to three orders as one tree while fewer than 10% of the last 20 gate runs failed; a failure splits the batch. (D-60) `by review`
35. **No machine is bought or rented for the gate** until measured merges per day fall below orders built per day; each gate run records the machine's load. (D-60) `by review`
36. **One branch and one pull request per piece of work.** Dependent orders may stack and merge in order; several small independent orders that touch different files may be batched into one pull request and one gate run, with one record per order inside it. (D-57) `by review`
37. **`main` is protected**: it changes only through pull requests, administrators included, with no force-push or deletion. (D-57) `by review`
38. **CI runs only on free runners.** (D-57) `by review`
39. **The gate stores no private names**; it derives them at each run. (D-57) `by review`

## 5. Records

40. **Git is the archive.** A retired file leaves the tree; there is no archive folder. (D-03, reading) `by review`
41. **Records are judged by relevance, not kept as a perfect record**: what is not currently needed is deleted, git history is the only record of what was removed, and no index of removed files is kept. (D-57) `by review`
42. **Changelog fragments, no stored counts.** A change writes its lines in its own fragment, one file per order and part, `changes/<order>-<subject>.md` in `spec/`, `conduitd/` and each package it changes; each line reads `- Kind: what changed (decision).`, Kind one of Added, Changed, Deprecated, Removed, Fixed or Security, as Keep a Changelog names them; a fragment holds no links and no counts, which the checkers compute. (D-61; the form and the folders, default) `by review`
43. **Expected-failure fragments.** An order that lists a case the build does not pass writes it in its own fragment; the order that makes it pass removes it. (D-61) `by review`
44. **Each part has a catalog entry** (`.part.yaml`) and its own AGENTS.md, and every file belongs to a part. (D-61) `checked: tools/check_parts.py`
45. **Tracking moves to a tracker reached through Conduit**; until then `PLAN.md` holds the work. (D-62, reading) `by review`
46. **A durable record, kept current.** `PLAN.md` and the log take the place of bespoke handoffs, and each says only what is true now, with no revision layers and no "what changed" sections; git keeps what it said before. (D-03, reading) `by review`
47. **A study the log cites is published** under `docs/research/`, redacted, each redaction named. (D-03) `by review`

## 6. What stays the owner's

48. **Person-only acts** (admitting a Machine or a client, a Machine's join token or loss, sign-in, setting a value or a secret, reading a secret's value, enrolling a later confirmer or revoking one, answering admissions and sign-ins, and pairing once peers are built) need a confirmation the controller verifies: a challenge bound to the exact act, signed by a confirmer key enrolled on one of the owner's devices. D-41 holds the one list. Root's helper never makes them, and reads a secret only for testing until it is retired. (D-41, D-72, D-37, D-70; the confirmer acts, default) `by review`
49. **No model runs a sign-in, an admission or a pairing**, except the coordinator under the owner's exception while dogfooding and testing, each act recorded as the coordinator's, until the owner withdraws it. The secrets it sets, or reads through root's helper, are test values only, and only for test values may a typed `y` stand in for a confirmer key. (D-41; the exception's terms and the helper's reads, reading) `by review`
50. **Only root, by the owner's hand, registers a private value.** (D-38) `by review`
51. **No Agent holds a model service's API key.** (D-42) `by review`
52. **A contributor's Agents use only the contributor's own accounts**, and run only on the contributor's own machines, never on the owner's Machines. (D-39, D-45; the second clause for every contributor, reading) `by review`
53. **The coordinator never reads a login file.** No login is ever mounted in a Docker window; tests use the container's own login volume. (D-40; the login volume, reading) `by review`
54. **No probe or test reaches the owner's real credentials**, the macOS Keychain included; a client that reads them when it starts is measured from its source instead. (D-40, reading) `by review`
55. **The coordinator never ends a running `conduit call`.** (D-63, reading) `by review`

## Preservation tests

Every change keeps the five things and passes the nine preservation tests listed in D-04. (D-04) `by review`
