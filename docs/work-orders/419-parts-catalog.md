# Work order 419: each part has a checked catalog entry and its own AGENTS.md, and the parts map is generated (DEC-197)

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

**The owner's words.** [DEC-197](../decisions/log.md#dec-197-2026-11-24-a-checked-catalog-entry-for-each-part):
a map of all of Conduit's parts -> "Catalog file per part, checked (Recommended)", landing as
"each part has a catalog entry (owner, interfaces, status) and its own AGENTS.md; a check fails
any part or file nobody claims and renders the parts map; kept current by every order that touches
a part". It serves [DEC-181](../decisions/log.md#dec-181-2026-11-24-a-durable-ongoing-record-and-parallel-work-at-the-split-planned-by-fable):
"so new agents and coordinators can get full context on conduit and all of its constituent
parts". The owners are roles, the two tracks of
[DEC-196](../decisions/log.md#dec-196-2026-11-24-one-fleet-per-track) ("One Fleet per track
(Recommended)") and the coordinator.

**Today**, on `main` at `6d3a1f14`, the tree tracks 3,513 files: 11 at the root, the rest in
`.github/` and seven top-level directories, with five crates in `engine/crates/` and fifteen
directories in `packages/`. No file names a part's owner, interfaces or status; the only AGENTS.md
is the root's; nothing lists the parts, and no check finds a directory nobody answers for. The
loader reads, as a package's document, every file beside its manifest whose name ends in `.yaml`,
`.yml` or `.json` and does not begin with a dot (MAN-011). Each package's archive is built today
from a fixed list of files, so a `part.yaml` would be harmless now. But MAN-011 would read it if
a package's directory were ever read or archived whole, and a leading dot keeps an entry out of
every such read.

**Preservation tests** ([the tests](../../HOW-WE-WORK.md#preservation-tests); HOW-WE-WORK rule 1): none
served and none at risk. No promise, case, engine source or package code changes, and no
package's documents change: MAN-011 reads neither `.part.yaml` nor `AGENTS.md`.

**Should this exist** ([HOW-WE-WORK rule 3](../../HOW-WE-WORK.md#1-the-rules-of-the-work)). Yes,
by existing practice. Backstage keeps one `catalog-info.yaml` beside each component, with its
kind, owner, lifecycle, `dependsOn` and `providesApis`, and builds its catalog from those files.
Kubernetes keeps OWNERS files, the nearest one applying to a file, and generates `sig-list.md`
from `sigs.yaml` with a check that the two agree. agents.md nests an AGENTS.md in each
subproject, the nearest one applying. This order takes those forms. Not taken: the name
`part.yaml`, which the question the owner answered used, since MAN-011 would read it in a
package's directory read whole (a leading dot is the one change); `wo check parts`, as that
question also put it, since the coordinator's crate is not in the tree (DEC-174) and the gate's
checks live in `tools/` (HOW-WE-WORK rule 2's named exception); an entry per experiment, since
ROADMAP's register holds each one's state (HOW-WE-WORK rule 7); path patterns per entry, as
MAINTAINERS' `F:` lines, since the nearest entry claims a file; a date, count or description in
an entry (DEC-177; each README says what its part is); and `.github/CODEOWNERS`, kept for the
split (DEC-191).

**When it runs.** On `main` at `6d3a1f14` or later, which holds DEC-197. Through Conduit: one
Codex worker turn, the blind Codex verifier and Claude reader at once (DEC-189), one fix turn, the
gate (DEC-046, DEC-071, DEC-033). By ruling 89, each decision says what must hold; how is yours.
Each choice beyond DEC-197's words is the coordinator's, open to the owner's strike (DEC-029): the
file's name, the claim rule, the roles, kinds and statuses, decision 4's values, the check's home
and its output. At the merge the gate runs every package's rows and the engine's, since a file
changes in each directory. It fits one turn: one checker with six tests, and 55 small files from
decision 4's values and decision 7's form. Were it not to, decision 7 goes second, as 419b, with
the check's AGENTS.md rule and its test, the map linking each `.part.yaml` until then.

**Shared files.** Order 417 rewrites AGENTS.md as an index ("Read first" becomes "Start here",
and "Checks" moves to CONTRIBUTING.md) and edits HOW-WE-WORK.md; orders 400 and 415 edit both
files too, and gate orders `tools/gate.py` and `test_gate.py`. The later to merge rebases and
keeps both. An order merged first that adds a top-level directory, an engine crate or a package
adds a part decision 4 lacks; the start check then prints otherwise, and you stop.

**Stop rule.** Stop, change nothing further, and report only for a contradiction between promises
(give both), a step that needs a change outside Scope, or a file outside Scope. Where this order's
wording contradicts a promise it does not change, the promise governs: apply it and list it under
`own_choices`, beside any choice no decision governs.

## The decisions

In a given text, "[text] (target)" is a Markdown link. Wrap each paragraph at its file's width.

1. **What holds** (DEC-197). Every part has a catalog entry and its own AGENTS.md.
   `tools/check_parts.py` fails a part without an entry, a file no part claims, an entry it
   cannot verify and a parts map out of step, and renders that map, `docs/PARTS.md`. An order
   that changes a part keeps its entry true.
2. **The entry** is a file named `.part.yaml` in the part's directory, a YAML mapping of six keys
   and no other. An entry holds no date, count or description.
   - `name`: lower-case letters, digits and hyphens, beginning with a letter; unique.
   - `kind`: `group` (a directory whose own files serve the parts inside it), `spec` (the binding
     text), `crate` (a Rust crate that is not a Conduit package), `package` (a Conduit package),
     `cases` (the conformance cases), `evidence` (experiments), `tools` (the gate and its
     checkers) or `documents` (documents that do not bind).
   - `owner`, a role, never a person or an account: `core` or `packages`, DEC-196's tracks, whose
     pairs take the part's orders; or `coordinator`, who answers for a part outside both tracks
     and plans and merges its orders (DEC-029).
   - `status`: `built` (in use); `partial` (in use, with a named piece of its own work still to
     build); `planned` (not built yet); `retiring` (a decision names its move or removal).
   - `provides`, a list, each name unique across the catalog: the names by which other parts use
     it. Where its directory holds a `conduit.yaml` with a top-level `address`, that address is
     listed; where it holds none but a `Cargo.toml` with a `[package]` line, that table's `name`.
   - `dependsOn`, a list of names other entries provide: each path dependency, of any section, in
     a `Cargo.toml` among its files; each package its manifest's `packages` names; `core-package`
     where it implements or calls a capability of the core package, or its code reads
     `spec/core/`; `promises` where its code reads other files under `spec/`; `cases` where its
     code reads `conformance/`. Its tests count only through Cargo.
3. **Parts and claims.** The part directories are the root, each top-level directory but
   `.github`, and each directory directly under `engine/crates/` and `packages/`; each holds an
   entry. Any other directory may hold one, and is then a part too. A file belongs to the entry in
   the nearest directory above it, but the root's entry claims only the files at the root and
   under `.github/`. The files are those Git lists, tracked, or untracked and not ignored.
4. **The catalog.** One entry per row ("—" is an empty list):

| Directory | `name` | `kind` | `owner` | `status` | `provides` | `dependsOn` |
| --- | --- | --- | --- | --- | --- | --- |
| `.` | `repository` | group | coordinator | built | — | — |
| `conformance` | `conformance` | cases | core | built | `cases` | — |
| `docs` | `docs` | documents | coordinator | built | — | — |
| `engine` | `engine` | group | core | partial | — | — |
| `engine/crates/conformance` | `engine-conformance` | crate | core | built | `conduit-conformance` | `conduit-core`, `conduit-loader`, `promises`, `core-package`, `cases` |
| `engine/crates/core` | `engine-core` | crate | core | built | `conduit-core` | `conduit-loader`, `promises`, `core-package` |
| `engine/crates/loader` | `engine-loader` | crate | core | built | `conduit-loader` | `promises`, `core-package` |
| `engine/crates/model-check` | `engine-model-check` | crate | core | built | `conduit-model-check` | `conduit-core`, `conduit-conformance` |
| `engine/crates/shell` | `engine-shell` | crate | core | partial | `conduit-shell`, `conduit` | `conduit-core`, `conduit-loader`, `promises`, `core-package`, `cases` |
| `experiments` | `experiments` | evidence | coordinator | partial | `s2-linear-stub` | `conduit-core`, `conduit-loader`, `promises`, `core-package`, `cases` |
| `packages` | `packages` | group | packages | built | — | — |
| `spec` | `spec` | spec | core | partial | `promises`, `core-package` | — |
| `tools` | `tools` | tools | coordinator | built | — | `promises`, `core-package`, `cases` |

   And one per directory of `packages/`: its directory's name, `package`, `packages`, `built`,
   providing its `conduit.yaml`'s address and depending on `core-package`. But `git`, `github`,
   `provider-keychain` and `provider-ssh-runtime` are `partial`; `provider-local-process` and
   `provider-ssh-runtime` also depend on `runtime-provider-kit`; `scenario-s2-linear` and
   `scenario-s2-linear-adapter` also on `example.org/conduit/scenario-s2-linear-restrictions` and
   `s2-linear-stub`; `scenario-s2-linear-restrictions` and `scenario-s4-effect` on nothing; and
   `runtime-provider-kit`, with no manifest, is a `crate` providing `runtime-provider-kit` and
   still depending on `core-package`, whose `runtime-provider.v1` it implements.

   The statuses are the coordinator's reading (DEC-029) and stand as written. Each `partial` has
   its ground: `spec`, its README ("Incomplete, and not a release"); `engine`, its README (no
   claim of whole-language conformance); `engine-shell`, DEC-064's access requests, which it does
   not serve yet, and DEC-176's graceful stop; `experiments`, the register's items not done;
   `git`, DEC-034's push; `github`, DEC-173's pull-request write; `provider-keychain`, DEC-153's
   `stdio-json`; `provider-ssh-runtime`, its README (fake-remote evidence, not qualified against
   sshd). Where order 412 has merged (the start check's line for `packages/github/README.md`),
   DEC-173's write is built and `github` is `built`. The `provides` and `dependsOn` values were
   read from the tree at `6d3a1f14` by decision 2's rules; audit none by reading code. Where you
   meet one that contradicts those rules, follow the rules and list it under `own_choices`.
5. **The check**, `tools/check_parts.py`, in the other checkers' form: a docstring saying what it
   checks and how to run it, `ROOT` from its own path, `main(args)`. Under a `python3` without
   PyYAML it runs itself again under `/usr/bin/python3`, as `check_model_account.py` does. It asks
   Git for the files as `check_docs.py` does, at the top of a working tree that is `ROOT`; with
   no Git, outside such a tree, or with PyYAML still missing, it says that it checked nothing and
   why, and exits 2. Paths are relative to the root, the root itself `.`. One line per fault:
   - `DIR: no .part.yaml in a part's directory`, for each part directory without one;
   - `PATH: no part claims this file`;
   - `ENTRY: KEY: …`, for a fault of decision 2: a key missing or unknown, a value outside its
     set or form, a name or a provided name that another entry also has (on each, naming the
     other), a `dependsOn` name no other entry provides, a manifest's name missing from
     `provides`; and `ENTRY: not a mapping`;
   - `DIR/AGENTS.md: missing, or no link to .part.yaml`, where an entry's directory has no
     AGENTS.md with an inline link whose target is `.part.yaml` (the root's is `AGENTS.md: …`);
   - `docs/PARTS.md: not in step with the entries; run python3 tools/check_parts.py --write`.

   Its first line is `Parts: N entries, M files`, its last `Errors: N`; it exits 1 when N is not
   zero. With `--write`, and only when it finds no fault but the map's own, it first writes
   `docs/PARTS.md` and prints `Wrote docs/PARTS.md`. It writes nothing else, ever.
6. **The map**, `docs/PARTS.md`, titled `# The parts of Conduit`. A paragraph says that it is
   generated by `python3 tools/check_parts.py --write` from each part's `.part.yaml`, so an entry
   is edited and not this file (DEC-197, linked), and gives decision 3's claim rule and decision
   2's roles and statuses, a clause each. Then one table, a row per entry by directory, the root
   first: the name linked to the part's AGENTS.md; the directory in backticks; kind, owner and
   status; each list's names in backticks joined by ", ", or nothing. Its head, and `git`'s row:

   ```text
   | Part | Directory | Kind | Owner | Status | Provides | Depends on |
   | --- | --- | --- | --- | --- | --- | --- |
   | [git](../packages/git/AGENTS.md) | `packages/git` | package | packages | partial | `example.org/conduit/git` | `core-package` |
   ```

7. **Each part's AGENTS.md**, beside its entry, for the 27 parts but the root:

   "# Instructions for agents working in `DIR`

   This directory is Conduit's part `NAME`. Its catalog entry, [.part.yaml] (.part.yaml), gives
   its kind, owner, status and interfaces, and [README.md] (README.md) says what it is. [The root
   AGENTS.md] (UP/AGENTS.md) holds here too, and [the parts map] (UP/docs/PARTS.md) lists every
   part. An order that changes what the entry says changes the entry, and runs `python3
   tools/check_parts.py --write` from the root (DEC-197)."

   UP leads to the root. For `engine-conformance`, `engine-core`, `engine-loader` and
   `engine-shell`, which have no README, "[engine/README.md] (../../README.md) says what the
   engine's crates are"; for `packages`, "each package's README says what it is"; for `tools`,
   "[the checks] (../CONTRIBUTING.md#checks) say what each tool does".
8. **Kept current and checked.**
   - `AGENTS.md`. In "Read first", a new item 6, the coordinator's becoming 7: "6.
     [docs/PARTS.md] (docs/PARTS.md): every part, its kind, owner, status and interfaces,
     generated from each part's `.part.yaml` ([the root's] (.part.yaml)); each part's own
     AGENTS.md names its entry and its README." In "If you were given a work order", after the
     bullet "Change only the files in the order's scope.", two bullets: "- Read the AGENTS.md of
     each part the order changes, as `docs/PARTS.md` lists them." and "- Where the order adds,
     moves or removes a part, or changes its kind, owner, status or interfaces, change that
     part's `.part.yaml` in the same change and run `python3 tools/check_parts.py --write`
     (DEC-197)." Conduit's own Agents run with automatic AGENTS.md discovery off, so the first
     bullet is how a part's AGENTS.md reaches them.
     In "Checks", after the `check_docs.py` line, `python3 tools/check_parts.py` with the comment
     "# each part has an entry and an AGENTS.md, each file a part, and docs/PARTS.md matches the
     entries", its `#` in the others' column; after the first bullet of "What each check needs":
     "- `check_parts.py` needs Python 3, PyYAML and Git. It asks Git for the files, tracked, or
     untracked and not ignored; outside a Git working tree it checks nothing and exits 2. When its
     `python3` lacks PyYAML it runs itself again under `/usr/bin/python3`, as
     `check_model_account.py` does." Where order 417 has merged (the start check's next-to-last
     line), item 6 goes last in "Start here", in that list's form, and the two Checks lines in
     CONTRIBUTING.md's "Checks"; AGENTS.md stays within 150 lines.
   - `HOW-WE-WORK.md`, section 8, a fourth item: "4. **Each part has a catalog entry**,
     `.part.yaml` in its directory, with its kind, owner, status and interfaces, and its own
     AGENTS.md; every file belongs to a part, an order that changes what an entry says changes
     the entry, and [docs/PARTS.md] (docs/PARTS.md) is generated from the entries. (DEC-197)
     `checked: tools/check_parts.py`"
   - The gate. In `tools/gate.py`'s `PYTHON_GATES`, after the `docs` row,
     `('parts', ('tools/check_parts.py',)),`. In `test_gate.py`'s
     `test_python_gates_follow_the_docs_job`, `('parts', 'python3 tools/check_parts.py')` second
     in the expected list, and the slice `[2:14]`. The new row is one more gate passed, called
     and planned, so three other tests change with it: in
     `test_result_is_pass_only_when_every_required_gate_passed`, `12 passed` becomes `13 passed`
     and `len(self.fake.calls), 11` becomes `12`; in `test_plan_lists_the_gates_and_runs_none`,
     `len(would), 12` becomes `13`, `12 other gates` becomes `13 other gates` and `10 other gates
     would run` becomes `11 other gates would run`; in
     `test_rust_directories_are_found_as_ci_finds_them`, the slice `[14:]` becomes `[15:]`. In
     `.github/workflows/checks.yml`'s docs job,
     after the `check_docs.py` step, a step of its form named and running
     `python3 tools/check_parts.py`, with `if: ${{ !cancelled() }}`.
   - `spec/CHANGES.md`, first under `## [Unreleased]`, on one line, since `check_decisions.py`
     couples every file under `spec/` to an item that names a subject: "- Added: beside the files
     `spec/README.md#contents` lists, `.part.yaml`, the specification's catalog entry, and
     `AGENTS.md`, its pointer for agents; no promise changes (DEC-197)." Where order 400 has
     merged (the start check's last line), the item goes in `spec/changes/419-parts-catalog.md`.
9. **Tests**, new in `tools/tests/test_parts.py`, set up as `test_work_order_index.py`'s (`ROOT`
   patched, `main` called with its arguments, its output captured), each tree a Git working tree
   with its files untracked (`git init -q`); a test skips where `git` is not found. Write them
   first and report each one's line before the check exists. A helper writes the smallest claimed
   tree, each part with an AGENTS.md linking its entry: the root (`group`), `docs` (`documents`),
   `spec` (`spec`, providing `promises`), `engine` (`group`), `engine/crates/a` (`crate`, a
   `Cargo.toml` `[package]` named `a`, providing `a`, depending on `promises`), `packages`
   (`group`) and `packages/p` (`package`, a `conduit.yaml` with `address: example.org/x/p`,
   providing it, depending on `a`); a `README.md`, a `.gitignore` naming `target/`, and
   `.github/workflows/checks.yml`; then it runs `--write`.
   - `test_a_claimed_tree_passes_and_renders_its_map`: `--write` exits 0, `Errors: 0` last. The
     map holds seven rows, the root's first; `packages/p`'s cells are `p` linked to
     `../packages/p/AGENTS.md`, `` `packages/p` ``, package, packages, built,
     `` `example.org/x/p` `` and `` `a` ``. A run without `--write` exits 0 and keeps the map's
     bytes; a file under `target/` draws no line.
   - `test_a_part_or_a_file_nobody_claims_fails` (a subTest each, each exiting 1):
     `engine/crates/b/src/lib.rs` gives `engine/crates/b: no .part.yaml in a part's directory`;
     `web/index.html` gives that line for `web` and `web/index.html: no part claims this file`.
     A new `notes.txt` at the root and `.github/labels.yml` give neither.
   - `test_an_entrys_faults_are_found` (a subTest each, each exiting 1 with a line beginning with
     the entry's path and the key): an unknown key; no `status`; `kind: library`;
     `owner: worker-3`; a `name` used twice; `spec` also providing `a`; `dependsOn: [nobody]`;
     `packages/p` or `engine/crates/a` without its manifest's name in `provides`. A file holding
     a list gives `ENTRY: not a mapping`.
   - `test_each_part_has_an_agents_md_that_links_its_entry`: `packages/p/AGENTS.md` removed, and
     then written without the link: each gives
     `packages/p/AGENTS.md: missing, or no link to .part.yaml`, exit 1.
   - `test_the_map_is_kept_in_step`: `spec`'s status set to `partial` gives the
     `docs/PARTS.md: not in step …` line, exit 1; `--write` then exits 0 and the row reads
     `partial`. With `kind: library` in an entry, `--write` exits 1 and the map keeps its bytes.
   - `test_outside_a_git_working_tree_nothing_is_checked`: without `git init`, exit 2, the
     output saying that nothing was checked, and why.
10. **Nothing else.** No promise, case, engine source, package code, manifest or README changes.
    DEC-197's Status line is the coordinator's.

## Start check

From the repository root. Any line that prints otherwise means stop, change nothing and report it.

```sh
k() { f=$1; shift; for p in "$@"; do tr -s ' \n' '  ' < "$f" | grep -oF -- "$p" | wc -l | tr -d ' '; done | paste -sd' ' -; }
git merge-base --is-ancestor 6d3a1f14b2a9d3815c425e433ef5284a1ea6883d HEAD; echo "base $?"  # base 0
sed -n '/^## DEC-197, /,/^## DEC-/p' docs/decisions/log.md | grep -c '^Status: accepted, not done'  # 1
git ls-files -co --exclude-standard -- '*.part.yaml' '*AGENTS.md' | paste -sd' ' -  # AGENTS.md
ls tools/check_parts.py tools/tests/test_parts.py docs/PARTS.md 2>/dev/null | wc -l | tr -d ' '  # 0
git ls-files | grep / | cut -d/ -f1 | sort -u | paste -sd' ' -  # .github conformance docs engine experiments packages spec tools
echo "$(git ls-files -- engine/crates | cut -d/ -f3 | sort -u | paste -sd' ' -); $(git ls-files -- packages | cut -d/ -f2 | sort -u | wc -l | tr -d ' ')"  # conformance core loader model-check shell; 15
k spec/promises/manifest.yaml 'do not begin with a dot'  # 1
k tools/gate.py "('docs', ('tools/check_docs.py',))," 'check_parts'  # 1 0
k tools/tests/test_gate.py "self.record()['gates'][2:13]]" 'check_parts'  # 1 0
k tools/tests/test_gate.py "'Gate: PASS. 12 passed;" 'len(self.fake.calls), 11)' 'len(would), 12)' 'passed; 12 other gates' 'passed; 10 other gates would run' "['gates']][14:]"  # 1 1 1 1 1 1
k .github/workflows/checks.yml 'run: python3 tools/check_docs.py' 'check_parts'  # 1 0
k HOW-WE-WORK.md '## 8. Records: where each fact lives' '3. **Tracking stays in the repository**' 'DEC-197'  # 1 1 0
k AGENTS.md "Change only the files in the order's scope." 'PARTS.md' '.part.yaml' 'check_parts'  # 1 0 0 0
grep -c '^## Create and merge pull requests' packages/github/README.md  # 0, or 1 once order 412 has merged (decision 4)
echo "$(grep -c '^## Read first$' AGENTS.md) $(grep -c '^## Checks$' AGENTS.md)"  # 1 1, or 0 0 once order 417 has merged (decision 8)
ls spec/changes/README.md 2>/dev/null | wc -l | tr -d ' '  # 0, or 1 once order 400 has merged (decision 8)
```

## Scope

Change: the 28 `.part.yaml` and 27 AGENTS.md files of decisions 4 and 7; `docs/PARTS.md`, by
the tool; `tools/check_parts.py` and `tools/tests/test_parts.py`; `tools/gate.py`,
`tools/tests/test_gate.py` and `.github/workflows/checks.yml` for decision 8's lines; the root
`AGENTS.md`, `HOW-WE-WORK.md` and `spec/CHANGES.md` (or its fragment) for decision 8, and
`CONTRIBUTING.md` only where order 417 has merged. An existing test changes only under decision 8.
Change nothing else: under `spec/`, `engine/` and `packages/` nothing but the new entries and
AGENTS.md files; no case, README, `Cargo.toml`, `Cargo.lock` or manifest; not `docs/decisions/`
(DEC-197 stays not done). Report anything else that needs changing.

## Done when

The first group prints otherwise today and passes after; the second, guards, passes today and
after. Run each new test by name, once, then the whole tool tests once, last.

```sh
export PYTHONDONTWRITEBYTECODE=1
k() { f=$1; shift; for p in "$@"; do tr -s ' \n' '  ' < "$f" | grep -oF -- "$p" | wc -l | tr -d ' '; done | paste -sd' ' -; }
u() { /usr/bin/python3 -m unittest discover -s tools/tests -p "$1" -k "$2" -v 2>&1 | grep -c ' \.\.\. ok$'; }
for t in test_a_claimed_tree_passes_and_renders_its_map test_a_part_or_a_file_nobody_claims_fails test_an_entrys_faults_are_found test_each_part_has_an_agents_md_that_links_its_entry test_the_map_is_kept_in_step test_outside_a_git_working_tree_nothing_is_checked; do u test_parts.py "$t"; done  # 1 six times; 0 today
[ -f docs/PARTS.md ] && a=$(cksum < docs/PARTS.md) && python3 tools/check_parts.py --write | tail -1 && [ "$a" = "$(cksum < docs/PARTS.md)" ] && echo same  # Errors: 0, then same; today nothing
echo "$(git ls-files -co --exclude-standard -- '*.part.yaml' | wc -l | tr -d ' ') $(git ls-files -co --exclude-standard -- '*AGENTS.md' | wc -l | tr -d ' ') $(grep -c '^| \[' docs/PARTS.md)"  # 28 28 28; today 0 1, no map
grep -cF '| [git](../packages/git/AGENTS.md) | `packages/git` | package | packages | partial | `example.org/conduit/git` | `core-package` |' docs/PARTS.md  # 1
echo "$(k tools/gate.py "('parts', ('tools/check_parts.py',)),") $(k tools/tests/test_gate.py "('parts', 'python3 tools/check_parts.py')," "self.record()['gates'][2:14]]") $(k .github/workflows/checks.yml 'python3 tools/check_parts.py')"  # 1 1 1 2; today 0 0 0 0
k tools/tests/test_gate.py "'Gate: PASS. 13 passed;" 'len(self.fake.calls), 12)' 'len(would), 13)' 'passed; 13 other gates' 'passed; 11 other gates would run' "['gates']][15:]"  # 1 1 1 1 1 1; today 0 0 0 0 0 0
cat AGENTS.md CONTRIBUTING.md | tr -s ' \n' '  ' | grep -oF -e '# each part has an entry and an AGENTS.md' -e '`check_parts.py` needs Python 3, PyYAML and Git' -e 'run `python3 tools/check_parts.py --write` (DEC-197)' -e 'Read the AGENTS.md of each part the order changes, as `docs/PARTS.md` lists them.' | wc -l | tr -d ' '  # 4; today 0
echo "$(k AGENTS.md '](docs/PARTS.md)' '](.part.yaml)') $(k HOW-WE-WORK.md '(DEC-197) `checked: tools/check_parts.py`')"  # 1 1 1; today 0 0 0
```

```sh
export PYTHONDONTWRITEBYTECODE=1
u() { /usr/bin/python3 -m unittest discover -s tools/tests -p "$1" -k "$2" -v 2>&1 | grep -c ' \.\.\. ok$'; }
git ls-files -z -o --exclude-standard | xargs -0 -r git add -N --  # each new file, intent to add
for t in check_docs check_private_paths; do python3 tools/$t.py | tail -1; done  # Errors: 0, twice
python3 tools/set_names.py --check | tail -1 | grep -o 'Errors: [0-9]*$'  # Errors: 0
python3 tools/check_decisions.py HEAD WORKTREE | grep -c 'spec change needs a new Unreleased item'  # 0
python3 tools/check_decisions.py HEAD WORKTREE | tail -1  # Errors: 0
git diff --check  # prints nothing, the new files included
git reset -q  # stage nothing
for t in test_python_gates_follow_the_docs_job test_result_is_pass_only_when_every_required_gate_passed test_plan_lists_the_gates_and_runs_none test_rust_directories_are_found_as_ci_finds_them; do u test_gate.py "$t"; done  # 1 four times
git status --short -uall | sed 's/^...//' | grep -vE '^(\.part\.yaml|AGENTS\.md|HOW-WE-WORK\.md|CONTRIBUTING\.md|docs/PARTS\.md|spec/CHANGES\.md|spec/changes/419-parts-catalog\.md|tools/check_parts\.py|tools/gate\.py|tools/tests/test_(parts|gate)\.py|\.github/workflows/checks\.yml|(spec|engine|engine/crates/[^/]+|packages|packages/[^/]+|conformance|experiments|tools|docs)/(\.part\.yaml|AGENTS\.md))$' | wc -l | tr -d ' '  # 0
/usr/bin/python3 -m unittest discover -s tools/tests 2>&1 | tail -1 | cut -d' ' -f1  # OK, the whole tool tests, once, last
```

`/usr/bin/python3` is the Mac's interpreter with PyYAML. Your report gives, per decision, what
changed and where; each new test's line before the check existed, then its passing line; each
existing test you changed, and why; each value of decision 4 you changed, and why; your own
choices; and every check's last line. Stage nothing.

## What follows

- **Each part's AGENTS.md grows** as orders touch the part, with its own rules and checks, under
  200 lines; the root's stays the index.
- **Routing.** An order's pair and reader follow the owners of the parts it touches, by hand now
  and from the queue's `edits:` once order 401 lands.
- **The split** (DEC-191): `.github/CODEOWNERS` generated from the entries.
- **The check grows** where drift shows: `dependsOn` compared with Cargo's path dependencies and
  the manifests' `packages`, and a move into `wo check` once it exists (DEC-174).
- **New parts** get their entries in the order that makes them: the agent kit (DEC-193) and the
  coordinator's crate (DEC-174) among them.
- DEC-197's status is the coordinator's once this order merges.

## Record

Run on 2026-11-24 through Conduit itself, in Pacific time, on `main` at its start. Drafted and
checked by the coordinator's Workflow; built and read through Conduit.

**Worker-1's turn**, on the primary ChatGPT account, wrote 28 catalog entries and 28 AGENTS.md
files, the generated parts map, its checker with tests, and the gate's new row.

**Two blind reads.** The Codex verifier, `root-verifier-1.turn.v1`, passed it with no finding. The
Claude reader, `root-reader-a.turn.v1`, on the Team seat, found it carried out as written, with one
should (an agent sent to a `partial` part learned the word but not what is missing) and two nits.
One fix turn by worker-1 answered all three. The gate's run on the squash is the coordinator's,
at the merge.
