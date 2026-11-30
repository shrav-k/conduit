# Work order 417: HOW-WE-WORK and the decision log in force, the old trackers archived, and AGENTS.md an index (DEC-187, DEC-184)

You are a Codex worker carrying out one work order in this repository. Read
[AGENTS.md](../../AGENTS.md), its section "If you were given a work order" above all, then this
order. Report in the shared schema, `004-i2-01-vectors-and-first-start.schema.json`; leave
`vectors` empty, since no case changes. This order needs no network, and every crate it builds is
cached: run cargo offline, and if a crate is missing, stop and report, and fetch nothing. Run one
cargo command at a time, and not `tools/gate.py` or the whole engine suite. Never print a whole
large file, case, diff or log: use `head`, `tail`, `grep`, `sed -n` or a count. Never run `env`,
`printenv`, `set` or `export -p`, never print an environment variable's value, and never read or
print a key, a token or any credential, even one a test made. Run no `conduit` outside a test, no
`codex` or `claude`, and sign in nowhere: every implementation a test meets is scripted. Open,
list or sweep no store but one a test makes in a temporary directory: never the dogfood's. Prefix
each `python3` with `PYTHONDONTWRITEBYTECODE=1`. Every file you write is public: no absolute
local path, user, machine or account name, or private repository name.

## What and why

**The owner's words.** [DEC-187](../decisions/log.md#dec-187-2026-11-24-how-we-work-and-the-decision-log-are-in-force-now):
whether HOW-WE-WORK and the decision framework go in force -> "In force now (Recommended)", landing
as "IN_FORCE.md, the audit and the old handover are archived; AGENTS.md is the one start point,
an index checked for its links". [DEC-184](../decisions/log.md#dec-184-2026-11-24-the-cited-studies-are-published-redacted-and-outdated-documents-are-swept-out):
"Publish each, and let's also sweep and delete all outdated docs/information"; this order starts
that sweep with the entry documents. DEC-030: AGENTS.md at most 150 lines, gate-checked.

**Today**, on `main` at `25e75400`, the four framework files open "Status: draft, not yet in force",
so `tools/check_decisions.py` only reports its coupling, no-third-copy and HOW-WE-WORK-form rules;
in force they fail, and two items of HOW-WE-WORK section 3 cite no decision. AGENTS.md has 242
lines, which that tool's cap (DEC-030) reports, and fails once a base is within 150; "Read first"
sends readers to IN_FORCE.md, `docs/AUDIT.md` and `docs/implementation/HANDOVER.md`, and "Checks"
is a longer copy of CONTRIBUTING.md's. 255 links in 145 files reach the three, 94 to
`docs/AUDIT.md#preservation-tests` (HOW-WE-WORK rule 1). `tools/check_roadmap.py` reads the
audit's action items, and the no-third-copy count reads the root IN_FORCE.md alone. README.md,
spec/README.md and engine/README.md narrate by date.

**Preservation tests** ([the tests](../../HOW-WE-WORK.md#preservation-tests); HOW-WE-WORK rule 1): none
served and none at risk: no promise, case, engine source or package changes, and the tests move,
unreworded, to the file whose rule cites them.

**Should this exist** ([HOW-WE-WORK rule 3](../../HOW-WE-WORK.md#1-the-rules-of-the-work)). Yes,
by existing practice: the index takes llms.txt's form (an H1, a quoted summary, sections of
links); a superseded document names what replaced it, as an RFC's "Obsoleted by" and a PEP's
"Superseded-By"; `tools/check_docs.py` already checks links offline, and `check_decisions.py`
already caps AGENTS.md. A retired file leaves the tree (HOW-WE-WORK rule 8.1, DEC-031): the
handover does. IN_FORCE.md and the audit are not yet retired, as "What holds" item 4 and
`check_roadmap.py` still need them, so they wait in `docs/archive/`, as `plan-audit-history.md`
does (the coordinator's choice, DEC-029). Not taken: a generated index; a check that every live
file is indexed (DEC-197's catalog).

**When it runs.** On `main` at `25e75400` or later. Through Conduit: one Codex worker turn, the
blind Codex verifier and Claude reader at once (DEC-189), one fix turn, the gate (DEC-046, DEC-071,
DEC-033). By ruling 89, each decision says what must hold; how is yours. Each choice beyond
DEC-187's words is the coordinator's, open to the owner's strike (DEC-029). It fits one turn:
decision 4 is one script. Were it not to, decision 7 goes second, as 417b.

**Shared files.** Order 400 (DEC-177) edits spec/README.md's Contents, `spec/CHANGES.md`,
HOW-WE-WORK, the decisions' README, AGENTS.md, CONTRIBUTING.md, `docs/AUDIT.md` and
`check_decisions.py` with its test; order 415, AGENTS.md, CONTRIBUTING.md, HOW-WE-WORK and
`check_docs.py`. The later to merge rebases and keeps both: a work-order bullet in AGENTS.md, a
Checks change in CONTRIBUTING.md, 400's audit edits in `docs/archive/AUDIT.md`. Orders 321, 400,
401, 403, 415 and 416 link the audit's tests: decision 4 repoints one merged first, and one merged
later repoints its own to `../../HOW-WE-WORK.md#preservation-tests` at its rebase.

**Stop rule.** Stop, change nothing further, and report only for a contradiction between promises
(give both), a step that needs a change outside Scope, or an `error:` line of
`check_decisions.py` on a file this order does not change (give it). Where this order's wording
contradicts a promise it does not change, the promise governs: apply it and list it under
`own_choices`, beside any choice no decision governs.

## The decisions

In a given text, "[text] (target)" is a Markdown link, and "(…)" its plain target from that file.
Wrap each changed paragraph at its file's width.

1. **In force** (DEC-187). `HOW-WE-WORK.md` lines 3 to 7: "Status: in force ([DEC-187] (…)).",
   then its sentence "The owner chose a separate file …" as today. In
   `docs/decisions/README.md`, "Status: draft" to "nothing here binds." becomes "Status: in force
   ([DEC-187] (…))."; `docs/decisions/log.md` line 3, "Status: in force (DEC-187); [the README]
   (README.md) says how it is kept."; `spec/CHANGES.md` lines 3 and 4, "Status: in force
   (DEC-187). This file adds no behavior: [`spec/`] (README.md) binds alone." HOW-WE-WORK section
   3's items ending "before each merge. `by review`" and "not rerun". `checked:
   tools/check_model_account.py`" each gain "(DEC-033) " before the label.
2. **The tests' home** (HOW-WE-WORK rule 1). HOW-WE-WORK's last section, "Waiting for the owner",
   becomes "## Preservation tests": "From ruling 17; each change is checked against them. A grant
   is the access an open Conduit carries, and "provision" is setting up (rulings 27 to 29); the
   tests are not reworded.", then the audit's table of nine tests, verbatim. Rule 1 links
   `#preservation-tests`.
3. **Archived** (DEC-187, HOW-WE-WORK rule 8.1). `mv` IN_FORCE.md and `docs/AUDIT.md` into
   `docs/archive/`, same names. Each keeps its text; its relative links reach their old targets
   from the new place, but for decision 4's; under its title come a blank line and one line,
   beginning "**Archived** under [DEC-187] (…), as last kept: ", then:
   - IN_FORCE.md: "[HOW-WE-WORK.md] (…) holds the rules of the work, [the decision log] (…) the
     owner's decisions, and [spec/] (…) alone binds behavior; until a later order places each
     line, this file states the rulings in force that those do not hold ([AGENTS.md]
     (../../AGENTS.md#what-holds))."
   - AUDIT.md: "[ROADMAP.md] (…) holds the work, [HOW-WE-WORK.md] (…) the rules and the
     preservation tests, and [the decision log] (…) the owner's decisions;
     `tools/check_roadmap.py` still reads its action items."

   `docs/implementation/HANDOVER.md` leaves the tree. In `docs/archive/README.md`, the first
   paragraph's second sentence becomes "The specification is [`spec/`] (…); the work is in [the
   roadmap] (…), the rules in [HOW-WE-WORK.md] (…), the owner's decisions in [the decision log]
   (…), and the archived rulings in the [ledger] (…).", the ledger's permalink kept; a paragraph
   follows: "IN_FORCE.md and the plan audit moved here under DEC-187, and the line under each title
   names what replaced it." Last in "Removed from the tree": "| `docs/implementation/HANDOVER.md` |
   The coordinator's handover. | [AGENTS.md] (../../AGENTS.md#start-here), the one start point;
   the coordinator's state is outside the tree until `wo status` computes it (DEC-183). |
   [25e7540] (…) |", a repository permalink to the file at
   `25e754009bf66da94ff590edeaf2e577e19b18de`.
4. **Every inbound link.** In every Markdown file, this order's own too, outside code fences, each
   link (inline or a reference definition, its text wrapped or not) whose target resolves to one of
   the three leads, anchor kept, to its new place, and for the handover to a repository permalink
   at `25e754009bf66da94ff590edeaf2e577e19b18de`; one to `docs/AUDIT.md#preservation-tests`, in
   the moved files too, leads to `HOW-WE-WORK.md#preservation-tests`. Link text, prose and fenced
   quotes stay (twelve in order 212, one in 235). Add no script to the tree. In
   `tools/check_roadmap.py`, `AUDIT` is `ROOT / "docs" / "archive" / "AUDIT.md"` and the docstring
   says so; in `tools/check_docs.py`, `PATH_EXCEPTIONS` gains `"docs/AUDIT.md": "retired path"`
   (for `check_decisions.py`). In `tools/check_decisions.py`, the no-third-copy count reads
   `docs/archive/IN_FORCE.md` in a tree that has it, else `IN_FORCE.md`; new in
   `tools/tests/test_decisions.py`, `test_third_copy_follows_the_archived_file`: the move with one
   bullet more fails in force, and the move alone passes.
5. **AGENTS.md, the index** (DEC-187, DEC-030): at most 150 lines, every link local. First `#
   Conduit`; one `>` paragraph: README.md's first sentence, that the repository holds the
   specification, which alone binds, the engine's first build, the packages and the cases, and
   that Conduit innovates only on connection and access (ruling 40); a line: the one start point,
   its links checked by `tools/check_docs.py`; the paragraph "**If you were asked to build an
   engine independently, stop.**" as today. Then sections of links with short notes:
   - "Start here": README.md, spec/README.md, spec/definitions.md, HOW-WE-WORK.md, ROADMAP.md,
     docs/README.md, the cold readers' instructions.
   - "What holds": "1. [spec/] (…) alone binds behavior. A behavior missing from it is a gap in
     it; where any record and the specification differ, the specification governs. 2.
     [HOW-WE-WORK.md] (…): the rules of the work. 3. [The decision log] (…): the owner's
     decisions, and the archived rulings it cites as "ruling N" ([the archive] (…)). 4. Until a
     later order places each of its lines, [the archived IN_FORCE.md] (…) states the rulings in
     force that items 1 to 3 do not hold; the owner's words govern it." Then "Nothing else binds:
     not the roadmap, `docs/` or `experiments/`; git keeps every version."
   - "How we work": HOW-WE-WORK's rules, preservation tests and sections 2 and 3; CONTRIBUTING.md
     "Where work belongs" and "Checks"; ROADMAP.md "Proposing an experiment" and its register.
   - "The decision log": the log, its README, the archive's index.
   - "The spec": spec/README.md, spec/CHANGES.md, "Words the promises do not use" (older
     documents keep earlier words; never mass-rename), conformance/README.md.
   - "The engine": its README, STANDING.md, CONFORMANCE.md, CLI.md.
   - "The packages": `docs/clients.md`, then each directory of `packages/` by its README.md.
   - "The work orders": `docs/implementation/WORK_ORDERS.md`, `docs/work-orders/README.md`.
   - "If you were given a work order", as today, but "(ruling 48)" for its permalink and "[the
     checks] (CONTRIBUTING.md#checks)" for "the checks below".

   "Read first", "The goal", "Where things go", "Rules" and "Checks" go, but the "Reference
   clones" and "Commits and branches" bullets of "Rules" move, verbatim, to the end of
   CONTRIBUTING.md's "Where work belongs". Links to `#read-first` lead to `#start-here`, to
   `#checks` to `CONTRIBUTING.md#checks`, to `#rules` and `#where-things-go` to `#how-we-work`; in
   `docs/work-orders/`, to AGENTS.md at `25e754009bf66da94ff590edeaf2e577e19b18de` as a repository
   permalink.
6. **The checks in one place** (HOW-WE-WORK rule 7). CONTRIBUTING.md's lines 205 to 256, "Run these
   from the repository root" up to "What the checks cover:", give way to AGENTS.md's lines 134 to
   242, verbatim, with CONTRIBUTING's "Experiment 011 runs with `--all` or when its own directory
   changes." kept after the `gate.py` bullet's "under `packages/` or `experiments/`.". "as
   [AGENTS.md] (AGENTS.md#checks) describes" (line 344) becomes "as [the checks
   above] (#checks) describe"; spec/README.md's "[AGENTS.md] (../AGENTS.md#checks) lists" (line
   672), "[CONTRIBUTING.md] (../CONTRIBUTING.md#checks) lists".
7. **No dated narration** (DEC-184).
   - README.md, "What exists" (lines 27 to 44): a table "| Part | What it is |", a sentence a row,
     with no date, count, increment, round or order number: the specification (not a release; its
     limits), the engine (STANDING.md, CONFORMANCE.md), the cases, `packages/`, the roadmap (not
     binding; check it before proposing an experiment), the experiments, the log. Line 58's bullet:
     "Accepted behavior changes by an owner's decision in the [decision log] (…), with a line in
     [spec/CHANGES.md] (…). [HOW-WE-WORK.md] (…) holds the rules of the work, [who decides what]
     (HOW-WE-WORK.md#2-who-decides-and-who-does) among them.", where order 400 has merged with
     "its lines in a fragment under `spec/changes/`" for "a line in [spec/CHANGES.md] (…)". Line
     82's row: "| [Roadmap] (ROADMAP.md) and [decision log] (docs/decisions/log.md) | The order of
     work, the experiment register and the owner's decisions; check the register before proposing
     an experiment. |"; line 83's "For": "The one start point: an index of the live documents, and
     the rules for a work order."
   - spec/README.md: line 90's "Status on 2026-11-11: draft, begun 2026-11-05. Incomplete, and not
     a release." becomes "Status: a draft, incomplete, and not a release."; line 104: "Accepted
     decisions still waiting to be written are the [decision log] (…)'s entries not done, and the
     spec-pending lines of the [archived IN_FORCE.md] (…) until a later order places them." Its
     Contents and counts are order 400's.
   - engine/README.md: lines 20 to 33, from "State on 2026-11-10", become "Where the engine stands
     is generated, not narrated: [STANDING.md] (…) gives each promise's standing,
     [CONFORMANCE.md] (…) each choice and limit, and the [roadmap] (…) the work still to do. The
     sections below describe the code; they do not claim whole-language conformance." In "Running
     it", "As of the 2026-11-10 closeout they use the owner's shared logins;" goes ("Setup" then
     capitalized), and so does "The separate homes … supplied by this shell."
   - docs/README.md, lines 9 to 15: "Start at [AGENTS.md] (../AGENTS.md#start-here), the index of
     every live document."
8. **The changelog item.** First under `## [Unreleased]` in `spec/CHANGES.md`: "- Changed:
   `spec/README.md#status` holds no date, and the accepted decisions still to be written are the
   decision log's entries not done (DEC-184, DEC-187)." Where order 400 has merged (the start
   check's last line), it goes in `spec/changes/417-how-we-work-in-force.md` instead.
9. **The index rule** (`tools/check_docs.py`). Where `ROOT` holds AGENTS.md, each of its links
   with a scheme or a host is one error, `AGENTS.md:L: index link is not local TARGET`; its local
   links are checked as every file's. Its 150 lines are `check_decisions.py`'s cap (DEC-030), and a
   missing AGENTS.md is `check_roadmap.py`'s. The docstring says so. New tests in
   `tools/tests/test_agents_index.py`, set up as `test_work_order_index.py`'s:
   `test_index_of_local_links_passes` (an inline and a reference link) and
   `test_index_link_that_is_not_local_fails` (an https link and a permalink: two errors, none for
   the same links in README.md).
10. **Nothing else.** No promise, case, engine source or package changes, none to
    `check_decisions.py` but decision 4's, and no log entry. DEC-184's and DEC-187's Status lines
    are the coordinator's.

## Start check

From the repository root. Any line that prints otherwise means stop, change nothing and report it.
`links` leaves out the order files added since the base, this one among them.

```sh
b=25e754009bf66da94ff590edeaf2e577e19b18de
new() { git diff --no-renames --name-only --diff-filter=A $b -- docs/work-orders | sed 's/^/:!/'; }
k() { f=$1; shift; for p in "$@"; do tr -s ' \n' '  ' < "$f" | grep -oF -- "$p" | wc -l | tr -d ' '; done | paste -sd' ' -; }
count() { git grep --untracked -ohE "$@" | wc -l | tr -d ' '; }
drafts() { for f in HOW-WE-WORK.md spec/CHANGES.md docs/decisions/README.md docs/decisions/log.md; do grep -c '^Status: draft, not yet in force' $f; done | paste -sd' ' -; }
rules() { k HOW-WE-WORK.md '(DEC-033) `by review`' '(DEC-033) `checked: tools/check_model_account.py`' '## Preservation tests' '## Waiting for the owner'; }
links() { echo "$(git grep --untracked -ohE '\]\([^)[:space:]]*(IN_FORCE|AUDIT|HANDOVER)\.md' -- '*.md' ':!docs/archive/' $(new) | grep -vcE "archive/(IN_FORCE|AUDIT)\.md|/$b/docs/implementation/HANDOVER\.md") $(count '\]\((\.\./)+(IN_FORCE|AUDIT)\.md|\]\(\.\./implementation/HANDOVER\.md' -- docs/archive) $(count 'AUDIT\.md#preservation-tests\)' -- '*.md' ':!docs/archive/' $(new))"; }
dates() { echo "$(grep -cE '20[0-9]{2}-[0-9]{2}-[0-9]{2}' README.md) $(grep -c 'Status on 20' spec/README.md) $(sed -n '1,/^## The shell.s store/p' engine/README.md | grep -cE '20[0-9]{2}-[0-9]{2}-[0-9]{2}')"; }
git rev-parse HEAD  # 25e754009bf66da94ff590edeaf2e577e19b18de, or a later main
for n in 184 187; do sed -n "/^## DEC-$n, /,/^## DEC-/p" docs/decisions/log.md | grep -c '^Status: accepted, not done'; done | paste -sd' ' -  # 1 1
drafts  # 1 1 1 1
rules  # 0 0 0 1
links  # 258 9 94
dates  # 6 1 8
echo "$(ls IN_FORCE.md docs/AUDIT.md docs/implementation/HANDOVER.md | wc -l | tr -d ' ') $(wc -l < AGENTS.md | tr -d ' ') $(grep -c '^## Checks$' CONTRIBUTING.md)"  # 3 242 1
echo "$(grep -cF 'AUDIT = ROOT / "docs" / "AUDIT.md"' tools/check_roadmap.py) $(grep -cF '"docs/AUDIT.md": "retired path"' tools/check_docs.py) $(ls tools/tests/test_agents_index.py 2>/dev/null | wc -l | tr -d ' ') $(grep -cF 'self.after.text("IN_FORCE.md")' tools/check_decisions.py)"  # 1 0 0 1
ls spec/changes/README.md 2>/dev/null | wc -l | tr -d ' '  # 0, or 1 once order 400 has merged (decision 8)
```

## Scope

Change, as the decisions say: `HOW-WE-WORK.md`, `AGENTS.md`, `CONTRIBUTING.md`, `README.md`,
`docs/README.md`, `docs/decisions/README.md`, `docs/decisions/log.md` (line 3),
`spec/README.md`, `spec/CHANGES.md` (or decision 8's fragment), `engine/README.md`,
`docs/archive/README.md`, the two moved files and the removed handover, `tools/check_docs.py`,
`tools/check_roadmap.py`, decision 4's count in `tools/check_decisions.py`,
`tools/tests/test_decisions.py` and a new `tools/tests/test_agents_index.py`. In any other
Markdown file, link targets alone (decisions 4 and 5). Nothing else under `spec/`, `engine/`,
`packages/`, `conformance/` or `tools/`. Report anything else that needs changing.

## Done when

The first group prints otherwise today and passes after; the second are guards. With the start
check's functions defined, and the moves are staged for the checks alone, and unstaged at the end:

```sh
export PYTHONDONTWRITEBYTECODE=1
drafts  # 0 0 0 0; today 1 1 1 1
rules  # 1 1 1 0; today 0 0 0 1
links  # 13 0 0 (the fenced quotes); today 258 9 94
dates  # 0 0 0; today 6 1 8
for f in IN_FORCE AUDIT; do sed -n 3p docs/archive/$f.md | grep -c '^\*\*Archived\*\* under \[DEC-187\]'; done | paste -sd' ' -  # 1 1; today no files
grep -c '^| `docs/implementation/HANDOVER\.md` |' docs/archive/README.md  # 1; today 0
echo "$(k CONTRIBUTING.md '**Reference clones**' '**Commits and branches.**') $(grep -c 'docs/AUDIT.md' tools/check_roadmap.py) $(grep -c 'def test_third_copy_follows_the_archived_file' tools/tests/test_decisions.py)"  # 1 1 0 1; today 0 0 4 0
echo "$(ls IN_FORCE.md docs/AUDIT.md docs/implementation/HANDOVER.md 2>/dev/null | wc -l | tr -d ' ') $(head -1 AGENTS.md) $(grep -c '^## Checks$' AGENTS.md) $(grep -c 'https\?://' AGENTS.md)"  # 0 # Conduit 0 0; today 3, a longer title, 1 4
[ "$(wc -l < AGENTS.md)" -le 150 ]; echo "cap $?"  # cap 0; today cap 1
for h in 'Start here' 'What holds' 'How we work' 'The decision log' 'The spec' 'The engine' 'The packages' 'The work orders' 'If you were given a work order'; do grep -c "^## $h\$" AGENTS.md; done | paste -sd' ' -  # nine 1s
/usr/bin/python3 -m unittest tools/tests/test_agents_index.py 2>&1 | tail -1  # OK; today no such file
m='IN_FORCE.md docs/AUDIT.md docs/implementation/HANDOVER.md'; n=$(git ls-files -o --exclude-standard)
git rm -q --cached -- $m; [ -z "$n" ] || git add -N -- $n
python3 tools/check_decisions.py HEAD WORKTREE | grep -E '^(Framework|Errors)'  # Framework: in force. then Errors: 0; today not in force
python3 tools/check_decisions.py HEAD WORKTREE | grep -cE ': HOW-WE-WORK form:|AGENTS\.md: cap:'  # 0; today 3
```

```sh
for t in check_docs check_roadmap check_schemas check_model_account check_private_paths; do python3 tools/$t.py | tail -1; done  # Errors: 0, five times
python3 tools/promise_standing.py --check | tail -1  # Errors: 0
/usr/bin/python3 -m unittest tools/tests/test_work_order_index.py tools/tests/test_roadmap.py tools/tests/test_condensation_checks.py tools/tests/test_decisions.py 2>&1 | tail -1  # OK
/usr/bin/python3 tools/vector_delta.py HEAD WORKTREE; echo "exit $?"  # 0 changes; 0 flips; 0 undeclared; 0 errors; then exit 0
git diff --check  # prints nothing
git status --short -uall | sed 's/^...//' | grep -vE '\.md$|^tools/check_(docs|roadmap|decisions)\.py$|^tools/tests/test_(agents_index|decisions)\.py$' | wc -l | tr -d ' '  # 0
git status --short -uall | sed 's/^...//' | grep -E '^(spec|engine|packages|conformance)/' | grep -vxE 'spec/(README|CHANGES)\.md|spec/changes/417-how-we-work-in-force\.md|engine/(README|CONFORMANCE)\.md' | wc -l | tr -d ' '  # 0
git reset -q -- $m $n  # stage nothing
```

Report what changed per decision; how many links decisions 4 and 5 repointed, and any left and
why; which way decision 8 went; your own choices; every check's last line.

## What follows

- **The placement**: each line of the archived IN_FORCE.md goes to `spec/`, the log, HOW-WE-WORK
  or ROADMAP (order 228's map); then "What holds" item 4 goes.
- **The audit's open action items** become ROADMAP rows; then the two archived files leave the
  tree (HOW-WE-WORK section 8), each link pinned to its last commit.
- **What waits for the owner**: the decision log's open index (DEC-194).
- **Prose still pointing at the archive**: CONTRIBUTING.md (its dated opening, "What binds",
  "Where work belongs", "Keeping decisions and documents current"), docs/README.md's map,
  `docs/guides/`, `docs/implementation/`, `docs/research/`, engine/CONFORMANCE.md, ROADMAP.md's
  opening, the experiments' READMEs; `server.rs`'s "AUDIT.md A35" (an engine order's).
- **engine/README.md from "The shell's store" on**, dated: what holds moves to CONFORMANCE.md.
- **The packages list**: DEC-197's catalog renders it. DEC-181's durable record starts here.

## Record

Run on 2026-11-24 through Conduit itself, in Pacific time, on `main` at its start. Drafted and
checked by the coordinator's Workflow; built and read through Conduit.

**Worker-1's turn**, on the primary ChatGPT account, carried out the whole order in 18 minutes:
HOW-WE-WORK and the decision log in force, IN_FORCE.md, the audit and the handover archived with
headers naming what replaced each, every inbound link repointed, AGENTS.md rewritten as the one
start point under the cap with its check, and the entry READMEs' dated narration removed.

**Two blind reads.** The Codex verifier, `root-verifier-1.turn.v1`, passed it with no finding. The
Claude reader, `root-reader-a.turn.v1`, on the Team seat, read it as a fresh agent and asked for
three shoulds and two nits: the first path's pointer to who decides what led to an empty section
whose live text was only in the archived audit; the in-force files did not say what replaced the
archived documents; and the cold readers' instructions still sent a reader to the archived
tracker. One fix turn by worker-1 answered all five. The gate's run on the squash is the
coordinator's, at the merge.
