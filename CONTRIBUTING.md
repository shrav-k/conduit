# Contributing to Conduit

Conduit is a configuration language for the relationships between independent agents and the
things they share. As of 2026-11-10, this repository holds its draft specification, the records
behind it, and the first build: a strict loader, a pure core, conformance
vectors and a runnable engine shell. The shell ran real Claude Code and Codex as Agents on S1
through T1, T2 and T7 ([dated results](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/first-build/increment-3/closeout-results-2026-11-10.md)).
Increment 4 is in progress: on 2026-11-10 both author runs completed T1 to T7 with real clients
but failed the owner's bar for authoring work. The [build log](docs/implementation/first-build/log-increment-4.md)
records the findings and fixes from orders 025 to 028; the
[roadmap](ROADMAP.md#the-order-of-the-work) puts simplification and a rerun next.
This is not a release or a claim of whole-language conformance.

Read in this order: the [README](README.md), [spec/README.md](spec/README.md),
[spec/definitions.md](spec/definitions.md), then the [plan audit](docs/archive/AUDIT.md) for the state
of the work, and the [roadmap](ROADMAP.md) for the order of the work.
The [documentation map](docs/README.md) lists every other document, and the
[reading paths](spec/README.md#reading-paths) of the specification say what to read for writing
documents, for writing contracts and providers, and for building an engine.
[AGENTS.md](AGENTS.md) states the same rules in short form.
For a review of the text, follow the [cold readers' instructions](docs/guides/cold-readers.md).
To run the build, start with [engine/](engine/README.md#running-it); the
[guides](docs/guides/README.md) cover the owner's setup for later experiments.
A client built in its own repository starts at the [client guide](docs/clients.md).

## What binds

The specification in [spec/](spec/README.md) alone binds. Nothing under `docs/` or
`experiments/` does, nor does the [roadmap](ROADMAP.md). The design as it stood before the
specification was removed from the tree by ruling 39; the
[archive's index](docs/archive/README.md#removed-from-the-tree) links its last version, as
source material for the type contracts still to be written. A behavior that is missing from
`spec/` is a gap in `spec/`.

[IN_FORCE.md](docs/archive/IN_FORCE.md) holds decisions in force outside the specification, including
accepted language decisions marked *spec pending*. Builds and vectors follow `spec/` until those
changes are written. The [ledger](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-log.md) records what was ruled and each
ruling's status; the [records](docs/README.md#records-of-rulings) say why. The owner's words govern
if a line of IN_FORCE.md differs from them ([ruling 67](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-67/README.md)).

## Where work belongs

- **Accepted behavior** is a promise in [spec/](spec/README.md), in the terms of
  [spec/definitions.md](spec/definitions.md). A change needs an owner decision entered in the
  [decision log](docs/decisions/log.md). The one other
  way is a decision on a finding of the re-audit, under
  ruling 37, or a finding of the first build under ruling 46, point 4, logged as the coordinator's
  ([who decides what](docs/archive/AUDIT.md#who-decides-what)).
- **A proposal** goes to the owner with options and a recommendation in the order or pull request
  that needs it. The owner makes the rulings. Do not record a recommendation as accepted.
- **A defect in the language** is fixed in the language, not around it. Give the coordinator a
  dated report for findings against `spec/`. The report stays outside the tree, and its findings
  go to `spec/` with fragments under `spec/changes/`, the decision log, ROADMAP.md or work orders.
  The [defect register](docs/LANGUAGE_DEFECTS.md) holds the first sweep, which read the protocol topics that ruling 39 removed.
- **The state of the work** is tracked in the [plan audit](docs/archive/AUDIT.md), and its order and its
  experiments and probes in the [roadmap](ROADMAP.md).
- **The first build** follows [its increments](docs/implementation/FIRST_BUILD.md) and logs
  findings in the [open log](docs/implementation/first-build/log-increment-4.md), with the
  fix in the specification and a vector. Under [ruling 48](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-48/README.md),
  the coordinator plans and decides and Codex workers carry out
  [work orders](docs/implementation/WORK_ORDERS.md). Workers do not commit or publish; the
  admin session reviews and handles that work.
- **The independent builds** are separate, later work. Their process and the brief each
  builder receives are in [docs/implementation/](docs/implementation/INDEPENDENT_BUILDS.md).
- **Research**, meaning sourced comparisons and the analysis of probe results, goes in
  [docs/research/](docs/research/README.md). Attribute source versions and distinguish inference
  from observed behavior.
- **Evidence** goes in its own directory under [experiments/](experiments/README.md), with its
  scope, instructions and dated results. An expected outcome is never presented as a result.
  Before proposing an experiment or a probe, check the roadmap's
  [register](ROADMAP.md#experiments-and-probes): name the row it serves, or say that it is new
  and what it feeds, and follow [the rules for proposing one](ROADMAP.md#proposing-an-experiment).
- **Code**: the engine is Rust, and a package may be written in any language; other code is Rust
  ([DEC-111](docs/decisions/log.md#dec-111-2026-11-23-only-the-runtime-engine-must-be-rust);
  [DEC-132](docs/decisions/log.md#dec-132-2026-11-23-dec-111-frees-packages-only) keeps experiments
  and tooling in Rust). A package in another language still carries its manifest (`conduit.yaml`)
  and its contracts (`contracts.yaml`), meets the conformance cases of what it provides, and, if it
  is a client, keeps [the client contract](docs/clients.md). Rust code keeps a `Cargo.lock` and a
  pinned toolchain (`rust-toolchain.toml`); code in another language keeps its own lockfile and pins
  its toolchain's version. All of it ignores its build output. Where code goes: a probe or an
  evaluation in its own directory under [experiments/](experiments/README.md); a package under
  [packages/](packages/) (a provider, one per provider, an Agent or an Interface such as the web UI;
  ruling 40), which as of 2026-11-10 holds the Claude Code and Codex Agent packages; and the first
  build, its core and its shell, in the workspace under [engine/](engine/README.md) (ruling 46). The
  only exception is the Python checkers in `tools/`.
- **History** is in [docs/archive/](docs/archive/README.md): completed reviews, attribution and
  dissent.

Under [ruling 57](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-57/README.md), a document that does not bind may be edited, condensed or removed once every piece of relevant Conduit information in it is preserved in `spec/` or a live document, git keeping every version.

- **Reference clones** in the sibling directories of this repository, if present, are the owner's,
  to consult only. Do not edit them; nothing here needs them.
- **Commits and branches.** Commit or push only when asked, and on a branch. The sessions the owner
  asked to write the language, and the coordinator (ruling 48), commit and push each milestone on a
  pull request of its own; a work order's branch is `wo/NNN-name`
  ([work orders](docs/implementation/WORK_ORDERS.md)). Merges to `main` are squashed, with a message
  written by hand. The history of earlier pull requests is in the ledger and in git.

## Keeping decisions and documents current

Write the owner's decision in the [decision log](docs/decisions/log.md), using its
[entry form](docs/decisions/README.md#the-log), with the affected lines of IN_FORCE.md and any
action item. A specification batch turns its *spec pending* lines into pointers. An answer that
confirms or corrects a decision is a new entry citing it.

A proposal record says under its status that it records a ruling, that the specification governs
where they differ, and which later rulings amended it. Put a note beside examples or rules a
later ruling reversed (DA8 of the [documents audit](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/docs-audit/README.md)). Keep
one reading order across entry points (DA10), one description of Conduit, the specification's
own (DA11), and the same check list in AGENTS.md and this guide (DA12).

For removal or condensation, first preserve every relevant piece in `spec/` or a live document:
a ruling and its reasons; what was put to the owner, with the options; an open item; the reason
an alternative was rejected; v0 evidence and the method as run; or instructions. Verify the
extraction against the pinned source before removing it. Keep a file that the specification or a
ruling cites as its reasoning, condensing it in place. Preserve the owner's verbatim words,
decision tables and cited option essays; keep dissent in the archive index. Each removal gets an
[archive row](docs/archive/README.md) with what it was, what it is source material for and its
last version at a pinned commit; repoint incoming links and retarget live instructions. In this
condensation, leave surviving text as written except link targets, one-line superseded or
accepted notes, and live instructions retargeted to where the work now goes.

Dated results, the method as run, prompts and counted artifacts remain as v0 evidence. Raw run
records leave the tree once their results are merged, with links to their last version in git.
Increment 4's raw runs left the tree under work order 235. Its open log and the S1 rerun's plan
are in [docs/implementation/first-build/](docs/implementation/first-build/). At the close of a batch,
increment or investigation, condense working papers into registers and records (point 10).

Some facts still stand in two places, and no check covers them; the coordinator keeps each pair
in step. A68's action and step 3 both name the pieces of the first build. A63's candidates and
the rows of A22 and A73 both name the stores the probes serve. The index of experiments and
the roadmap's rows of Experiments 001 to 005 both say what each did. The priority P1 says that
the native probes run beside it, as the row "In parallel" does.

## Writing promises

1. A promise keeps the exact form `id`, `layer`, `level`, `when`, `then`, `observable`,
   with folded `>-` text indented four spaces and lines under 97 characters; which cases test
   it is recorded only by the cases' `promises` tags.
   `layer` is `language`, `convention` or `interface`. `level` is `must`, `must not`, `should`
   or `may`.
2. IDs are never reused or renumbered. A new promise takes the next number never used in that
   file's prefix; check the head comment's removed-ID register first.
3. A removed promise is deleted and named in its file's head comment with the ruling that
   removed it and where its content went, or "nothing replaces it". The register form is
   `Removed: OLD → NEW (ruling NN).` or `OLD: nothing replaces it (ruling NN).`
4. No promise moves between files. Where content moves, remove the old ID and give the content
   a new ID in its destination. Change a promise's layer in place when that is the ruled change.
5. Every promise about a request that is not dispatched names exactly one of refused, invalid,
   conflict and unavailable, in the order of OPS-023.
6. A reference to another promise by ID must still exist after the pass.
7. A rewrite keeps everything in the promise that the accepted change does not name, apart from
   sentences that cite a removed ID or a term that goes, which are cut or pointed at the ID
   named in its place.
8. A new promise enters `spec/` in the same change as a case under `conformance/` that cites
   it and can fail: a step of the case asserts what the promise says, so that an engine that
   broke the promise would fail the case. Where the first build does not pass the case yet,
   the change lists the case's ID, with its reason, in its own fragment of [the expected
   failures](conformance/README.md#expected-failures), under
   `conformance/expected-failures/`. The runner reports a listed case apart and never as a
   pass, and fails the run when a listed case passes, so the change that makes the build
   pass it removes the entry from the fragment that holds it, deleting a fragment it
   empties. A case that a change to `spec/` rewrites, and that the build does not pass yet,
   is listed the same way. A convention-layer safety promise also gets a named property in a
   model of experiment 012, beside the case and never in its place, unless its row in that
   experiment's model-checking account says why no model checks it (ruling 78, point 3.2).
   No order writes promises alone. The rule holds for the coordinator's own additions and
   for every fix that adds a promise ID. A change that adds no promise ID is exempt. The
   rule makes each promise cost a case, and it limits nothing in number.

A specification head comment holds what the file holds, its standing, reading notes, the
standards it follows, open issues and its register of removed IDs. It carries no change narrative
(ruling 58, point 6); see [the form of a promise](spec/README.md#the-form-of-a-promise).

## Review discipline

The specification is the authority. Code, examples and schemas do not redefine it: where an
example or a schema differs from a promise, the promise governs.

Raise an open question with the promise it affects, a concrete example and the choice needed.
Do not reopen a ruled question because an older document uses different words. Separate
mechanical moves from changes of meaning where practical, repair links, and keep source pins.

What the language promises about versions is in
[spec/promises/naming.yaml](spec/promises/naming.yaml) and
[spec/promises/packages.yaml](spec/promises/packages.yaml). The specification itself is a
draft and not a release.

## Vocabulary changes

One word for one idea, and one idea for one word. Use plain technical words for authoring and
operation; flow imagery only around Conduits. Words belonging to a type or profile are settled
with that type or profile ([vocabulary principles](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/vocabulary/README.md#principles)).
Before offering a proposed shape, check it against the CS/CC list of the
[consolidation audit](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/consolidation/README.md).

The vocabulary is ruled (rulings 17, 18 and 27 to 29 of the plan audit). The terms in force are
in [spec/definitions.md](spec/definitions.md). Write new text in them. Changing a term changes
the specification, so it needs a ruling like any other change. Ruling 42 accepted the twenty
names of the [vocabulary audit](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/vocabulary-audit/README.md) that ruling 41 asked
for, and [spec/definitions.md](spec/definitions.md#words-the-promises-do-not-use) lists each old
name with its new one.

[docs/VOCABULARY.md](https://github.com/shrav-k/conduit/blob/e271d1c711c9baa799c8d3e55708aedbd9be7fd1/docs/VOCABULARY.md) was the map of the working terms from before the
vocabulary ruling. Ruling 39 removed it from the tree, and the link is to its last version. Its
`vxx` anchors are reached through links pinned to that version.

Do not rename terms across the older documents, research or archives. They keep the words they
were written in. Terms that belong to JSON Schema, YAML or the Model Context Protocol keep
their own meanings.

## Checks

Run these from the repository root before each commit:

```sh
python3 tools/check_docs.py          # links, anchors and code fences in every Markdown file
python3 tools/check_parts.py         # each part has an entry and an AGENTS.md, each file a part, and docs/PARTS.md matches the entries
python3 tools/set_names.py --check   # the names under spec/, engine/, conformance/ and packages/ agree with spec/names.yaml
python3 tools/check_schemas.py       # schemas, core package and examples; needs PyYAML and jsonschema
python3 tools/check_roadmap.py       # one row per action item, and the roadmap cites each open one
python3 tools/check_model_account.py # the model-checking account has a row for each convention-layer promise, and none is stale
python3 tools/promise_standing.py --check # engine/STANDING.md agrees with the promises, the case tags, the expected failures and the engine's sources
python3 tools/check_private_paths.py # tracked files contain no private paths, email addresses outside reserved domains, or configured names
git diff --check                     # whitespace errors
(cd engine && cargo test --release)   # the first build: loader, core, vectors and shell
python3 tools/gate.py                # CI's checks, run here for what the branch changes; merges wait on its PASS
```

What each check needs:

- `check_docs.py`, `set_names.py` and `check_roadmap.py` need only Python 3. In a Git working
  tree `check_docs.py` asks Git for the Markdown files. Anywhere else, such as a copy downloaded
  as an archive, it walks the directory, skipping `.git/`, `target/` and what `.gitignore`
  plainly names. Its first line of output says which it did.
- `check_parts.py` needs Python 3, PyYAML and Git. It asks Git for the files, tracked, or
  untracked and not ignored; outside a Git working tree it checks nothing and exits 2. When its
  `python3` lacks PyYAML it runs itself again under `/usr/bin/python3`, as
  `check_model_account.py` does.
- `check_schemas.py` needs the Python packages PyYAML and jsonschema. It was last run with
  PyYAML 6.0.1 and jsonschema 4.20.0. To install them:

  ```sh
  python3 -m pip install pyyaml jsonschema
  ```

  If the `python3` that runs it lacks either package, and `/usr/bin/python3` exists and is a
  different interpreter, it runs itself again under that one. If PyYAML is still missing, it
  stops, says that nothing was checked and exits with status 2. If only jsonschema is missing,
  it runs steps 1, 2, 5 and 6 without the one rule that needs a validator, and says that steps
  3 and 4 and that rule were not run. Its last line then begins "Errors: N in the steps that
  ran", and it exits with status 3 when N is 0. It never reports a check it did not run. Its
  first line of output names the interpreter and the package versions it used.
- `git diff --check` needs Git and a Git working tree.
- `check_private_paths.py` needs Python 3 and Git; `CONDUIT_PRIVATE_NAMES` optionally lists private names, separated by commas.
- `check_model_account.py` needs Python 3 and PyYAML, and runs itself again under
  `/usr/bin/python3` when its `python3` lacks PyYAML, as `check_schemas.py` does. With
  `--history` it also needs Git and the history back to each row's `read`.
- `promise_standing.py` needs Python 3 and PyYAML, and runs itself again under
  `/usr/bin/python3` when its `python3` lacks PyYAML, as `check_model_account.py` does. A
  change to a promise, to a case's `promises`, to the expected failures, to an S1 row or to a
  promise ID in the sources of the loader, core or shell changes `engine/STANDING.md`: run
  the tool with `--write` in the same change, whatever files an order's scope lists, so that
  the file is committed with the change.
- `cargo test --release` in `engine/` needs Rust through rustup, which installs on
  first use the toolchain that `engine/rust-toolchain.toml` pins. Run it from inside
  the directory, so that the pin applies. For a change to its code, run
  `cargo clippy --all-targets -- -D warnings` there too. The tests read `spec/`, and check the
  loader's verdict on every example against the verdicts of `check_schemas.py`, which a
  fixture records.
- `gate.py` needs Python 3 and Git, and what each check it runs needs: the items above
  and, for each Rust directory it runs, the toolchain that directory pins installed
  through rustup and its crates in cargo's cache, since it runs cargo offline and lets
  rustup install nothing. Its discovery runs cargo from the root, which pins no toolchain,
  so it needs rustup's default toolchain too. When its `python3` lacks PyYAML or jsonschema
  it runs itself again under `/usr/bin/python3`, as `check_model_account.py` does. It
  compares the working tree with `origin/main` as last fetched, or with `--base REF`, and
  never fetches, pushes or calls GitHub. It fails a commit since the base whose author or
  committer is neither `Conduit work order <work-orders@conduit.invalid>` nor a contributor that
  `CONTRIBUTORS` lists at the merge base.
  `--target-cache DIR` uses one target directory per Rust directory, rebuilds the tree's own
  crates, and holds `DIR/gate.lock` for the run. Before its first build, with or without that
  option, it sets the time of every file Git lists in the tree, tracked or untracked and not
  ignored, to one instant, so that cargo rebuilds each crate built from the tree over any build
  a target directory held before that instant, whatever times the files carried; the record's
  `freshness` names it (order 402). If listing or setting file times fails, no clippy or test
  command runs: those rows FAIL, or are not run after the merge queue's first failure.
  Without `--target-cache` no gate lock holds, so a build made by another tree's gate, an editor
  or a manual command in a shared target directory after that instant can still be reused.
  Hand builds in DIR's folders bypass the gate's lock and preparation; a clock set back can
  also defeat time comparisons. Cite a `--target-cache` record: its lock and fingerprint
  removal narrow these gaps, but cannot guard against hand builds that bypass the gate.
  `--merge-queue` runs the cheap rows first,
  stops at the first required failure and runs test rows side by side; every record holds the
  load average (DEC-062). The tool tests run with `--all` or when a change
  touches `tools/`, `.github/workflows/`, or a Rust source, `Cargo.toml` or `Cargo.lock` under
  `packages/` or `experiments/`.
  Experiment 011 runs with `--all` or when its own directory changes.
  With `--derive-private-names` it derives the private names from the machine it runs on,
  at each run and with no file: the OS account's short and full names, the host names (on
  macOS the computer and local host names too), git's global `user.name` and the local part
  of its `user.email`, the names of the Git repositories beside this one and of their
  remotes, and the host names of the tailnet's peers where `tailscale` is installed. It
  drops a name shorter than 4 characters, one in the origin remote's URL and one on its list
  of public words, and skips a source it cannot read, naming the source. With
  `--private-names-file` it also reads names from that file, of mode 0600 and outside the
  repository, and drops none of them. It gives the names to `check_private_paths.py` alone,
  redacts them from its output and logs, and prints only how many it derived and from which
  sources; the `CONDUIT_PRIVATE_NAMES` of its own environment it does not use.
  It runs gitleaks only when the release that `.github/workflows/checks.yml` pins is on the
  `PATH`, and otherwise says that it did not. Its last line says PASS only when every
  required gate passed, and it writes its record under `target/gate/`. `--plan` runs
  `rust discovery` alone and lists the other gates without running them, and exits 1 when
  discovery does not pass; `--all` runs every Rust directory and the engine. The admin merges
  on its PASS on the Mac, and CI runs after, as a second opinion ([ruling 80](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-80/README.md)).

The names the specification assigns (the core package's address, `apiVersion`, the prefix of
its `_meta` keys and, since ruling 43, the names of what `identity` carries) are defined once,
in `spec/names.yaml`. Never edit one by hand. Run
`python3 tools/set_names.py` with the new values to see what would change, and add `--write` to
rewrite every occurrence under `spec/` together, and under `engine/`, `conformance/`
and `packages/`. The code under `engine/` reads the names from
`spec/names.yaml` and writes none of them, so the tool finds nothing to rewrite there. The tool
does not change a document outside them that quotes a name, such as the example in
`docs/OVERVIEW.md`: update it once the tool has run.

Run `cargo test --release` in each Rust directory you change, under `experiments/`,
`packages/` or `engine/`, and in `engine/` after any change to `spec/`.

What the checks cover:

- `check_docs.py` validates repository Markdown paths, heading anchors, reference links and
  fenced-code balance without network access. It does not validate external links, and it
  does not check that some document links to each file. `--walk` makes it walk the directory
  in a Git working tree too.
- `set_names.py --check` refuses a retired name, a `_meta` key of Conduit's written with another
  prefix, a value that looks like one of the three names of `spec/names.yaml` and differs from
  it, and a variable that begins as those of `identity` do and is neither. To change the names,
  run it with the new values to see what would change, and add `--write` to apply.
- `check_schemas.py` checks that the files under `spec/core/` and `spec/schemas/` are strict
  YAML within the schema profile, that every example document is accepted or rejected as its
  directory says, and that the core package agrees with itself. Its own header lists each step.
- `check_roadmap.py` checks that each action item, from A1 to the highest, has exactly one row,
  in the plan audit, the roadmap or the plan audit's history; that each one cited has a row;
  that the roadmap's order of the work cites each one not yet done; that each
  directory under `experiments/` is listed in its index and linked from the roadmap; that the
  entry points link the roadmap; that each state begins with an allowed word; and that each row of
  the roadmap's register whose state is done links its dated results in an experiment's directory.
  It cannot tell whether a state is true. Its own header lists each check.
- `cargo test --release` in `engine/` runs the first build's tests: the strict loader
  reads every example under `spec/schemas/examples/` and checks its verdict against the one
  `check_schemas.py` gives, which a fixture records, and reads documents and directories case
  by case. As of 2026-11-10 it also tests the pure core, portable vectors, durable shell,
  runner and HTTP adapter, with scripted clients by default.
  [engine/README.md](engine/README.md) gives the commands and limits.
- `gate.py` runs on the Mac. It fails a commit since `origin/main` as last fetched whose author or
  committer is neither the work-order identity nor a contributor that `CONTRIBUTORS` lists at the
  merge base ([human contributors](#commits-by-a-human-contributor)), and for what the branch
  changes it runs the checks of CI's `checks` workflow: the `docs` job's Python checks, the vector
  changes, the tools' unit tests and `git diff --check`; `cargo fmt --check`, clippy and `cargo test
  --release` in each package the branch reaches, the tests alone of each such experiment, and the
  engine's three when it is reached; and gitleaks when the release that checks.yml pins is
  installed. With `--derive-private-names`, which each merge uses, it derives the private names from
  the machine at each run and gives them to `check_private_paths.py` alone, printing only how many
  it derived and from which sources. It runs each check once and never fetches, pushes or calls
  GitHub; the nightly job and the Linux leg stay CI's. Its last line says PASS only when every
  required gate passed, and merges wait on it ([the method as
  run](docs/implementation/METHOD_AS_RUN.md#7-merge-and-the-record)).

The Python and whitespace checks do not establish engine behavior. As of 2026-11-10, the Rust
tests exercise the implemented slice; real-client evidence is recorded separately in the
[increment 3 closeout](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/first-build/increment-3/closeout-results-2026-11-10.md).
Passing these checks does not establish whole-language conformance.

## Commits by a human contributor

Agents and the coordinator use the work-order identity. A consenting human commits under their own
name. To be listed, give the owner `user.name` and `user.email` as git records them; the coordinator
commits the line in [CONTRIBUTORS](CONTRIBUTORS) as the work-order identity, the owner approves and
merges it, and the contributor rebases onto it before their first branch. A human who declines is
not listed; squash their branch as the work-order identity. While any line of CONTRIBUTORS at the
merge base is faulty, the file admits nobody (the reason shows 0 listed, J faulty) until a fix is
merged. `check_private_paths.py` lets only the entry's e-mail stand there. The gate admits each
author and committer from these identities; other commits get a hash and role, never an identity.
Rebases and [squashes](docs/implementation/METHOD_AS_RUN.md#7-merge-and-the-record) keep the human
as author; add `--author="Name <e-mail>"` as listed, committing as the work-order identity. GitHub's
squash takes the pull request's author, as for `0e937eee` (#9). The contributor opens their pull
request on a branch the coordinator can push to (e.g. allow maintainer edits on a fork); the
coordinator pushes the squash and checks main's author equals the listed line byte for byte. If it
differs, the owner approves and merges a corrected line before further branches.

## Settings this repository relies on

These settings are held by GitHub, not by the tree, and they are the owner's: no pull request
changes them. Here they are as read on 2026-11-15 with read-only `gh api` and `gh run` calls: on the
repository, its `branches/main/protection`, its `rulesets`, its `actions/variables` and
`actions/secrets`, the last two only counted so that no value is printed, and its CI runs.

- **`main` is protected** under [ruling 74, point 1](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-74/README.md): every
  change arrives through a pull request, with no approving review required; the rule binds
  administrators too; and force-pushes and deletion are refused. No ruleset is defined. When the
  protection was first applied is not recorded.
- **No status check is required** by a branch setting. CI's `rust` check aggregates the Rust jobs
  in `checks`. Order 223 moved the macOS jobs to `nightly`. The full review's [decision
  D11](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/full-review/decisions.md#the-pipeline-and-verification) asks the owner to make
  `docs` and `rust` required once the CI fix (#266) has held over three runs and the engine's test
  shards wait on no other job. Since order 152 the shards wait only on the engine's build. [CI's
  first three runs on `main` after #266](https://github.com/shrav-k/conduit/blob/25e754009bf66da94ff590edeaf2e577e19b18de/docs/implementation/HANDOVER.md#the-queue) passed, but
  between them #267's pull request run failed once in `rust (packages/provider-ssh-runtime)`, and
  #268 made two more of that package's tests retry. From #268 on, 46 runs on `main` in a row passed;
  the next, [run 43806163460](https://github.com/shrav-k/conduit/actions/runs/43806163460) on
  `0ed26306`, failed in `macos (packages/provider-local-process)`, a job that order 187 added after
  D11. The coordinator adds `secrets`, which order 151 created after D11. The step and its timing
  are the owner's. [Ruling 80](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-80/README.md) answered D11 on 2026-11-16, and
  with it the owner's question whether `rust` is required now or once the macOS jobs have held: no
  check is made required now. The checks run as local gates before merge in `tools/gate.py` (orders
  193a and 193b), and the merge waits for its PASS on the Mac, as [the checks above](#checks)
  describe. CI keeps running on every pull request as a free second opinion and the Linux leg, but
  merges do not wait for it, and a red run after merge is fixed in a follow-up. The gates are
  formalized into GitHub later; until then [the tracker](docs/archive/AUDIT.md#waiting-for-the-owner) keeps
  D11's step.
- **GitHub's secret scanning and its push protection are on**, the rest of D11. CI's own `secrets`
  job also runs a pinned gitleaks release on the commits each pull request or push to `main` adds;
  its configuration in [.gitleaks.toml](.gitleaks.toml) extends the default secret-detection rules.
- **`CONDUIT_PRIVATE_NAMES` is not set**: the repository has no Actions variable or secret. CI's
  `docs` job passes a repository variable of that name to `tools/check_private_paths.py`, beside the
  checker's eight built-in patterns: home-directory paths, session scratch paths, Codex login files,
  tailnet DNS names, tailnet IPv4 addresses, SSH key fingerprints, Windows home paths and email
  addresses outside the domains reserved for examples. The variable is meant to list, separated by
  commas, the private names that no pattern finds: the user, host, machine and account names that
  never enter the tree. Set as a variable, it would publish them: the job's log prints the step's
  environment, GitHub masks a secret there but not a variable, and this repository's logs are
  public. So the variable stays unset. Whether CI should read the names from a secret instead, which
  would change `.github/workflows/checks.yml` and needs a secret that only the owner can set, was
  the owner's question, and [ruling 80](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-80/README.md), point 10, settled it on
  2026-11-16: not for now. That choice is the coordinator's, applying the owner's answers against
  its own recommendation of a masked secret, and is open to the owner's strike; [the
  tracker](docs/archive/AUDIT.md#waiting-for-the-owner) records it.
  Since then the only name check is the `private paths` gate of `tools/gate.py` before each
  merge ([the method as run](docs/implementation/METHOD_AS_RUN.md#7-merge-and-the-record)). On
  2026-11-17 the owner chose that the gate derive the names itself ([ruling
  80](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-80/README.md), its later answers): with `--derive-private-names`,
  which the merge uses, it reads them from the machine it runs on at each run, keeps them in
  memory, gives them to the checker alone and prints none. No file of names is kept, and
  `--private-names-file` adds names that no source gives.
- **CI was paused once.** On 2026-11-11 CI was paused (the Records of orders
  [104](https://github.com/shrav-k/conduit/blob/b49e8629b087a32f903214ffb517810ab84c471c/docs/work-orders/104-mc1-model-checking-harness.md#record) and
  [105](https://github.com/shrav-k/conduit/blob/b49e8629b087a32f903214ffb517810ab84c471c/docs/work-orders/105-mc2-operation-identity.md#record) say so; how is not recorded). The
  runs of the six commits that reached `main` from `a7c176d8` (#139) to `147f0582` (#144) were
  cancelled or never started, and none of the 54 from `3bc816c5` (#145) to `defee9ba` (#198,
  order 068) has a run. No run was created after `147f0582`'s, at 20:28 UTC, until order 121's
  pull request run at 03:40 UTC on 2026-11-12; the eight pull request runs created from 19:33 to
  20:18 UTC were cancelled too. CI ran again from `1b717c40`, order 121's merge.

## License and attribution

Original Conduit documentation, contracts and code use the [Apache License, Version 2.0](LICENSE).
The repository includes the unmodified official license text. Preserve applicable copyright,
license and attribution notices when adding or adapting material.

This adoption does not relicense reproduced third-party material. The collaborator's
[PR #1](https://github.com/shrav-k/conduit/pull/1) at `2111b0d` and
[PR #2](https://github.com/shrav-k/conduit/pull/2) at `c480e96`, merged as `71d6348` and
`4b3db58`, retain their authorship and source attribution, as does the vocabulary research of
[PR #5](https://github.com/shrav-k/conduit/pull/5) at `2890ef7`. Their history remains in git;
the [archive index](docs/archive/README.md) preserves the source pointers. This does not assert an
additional license grant from their authors. Quoted source material retains its applicable terms.

No separate contributor agreement or DCO/sign-off requirement is introduced by this ruling.
Any future contribution procedure remains an explicit project decision.

## Project ownership and publication

One main repository, one format for every package and Apache-2.0 are accepted. The format is
the manifest and the archive that [the package promises](spec/promises/packages.yaml) give;
the older documents call it the common package envelope. Public naming is
deferred: work continues in `shrav-k/conduit` until the owner selects an organization or transfer.
Until there is a domain, the names the specification assigns come from this repository (rulings
33 to 35 of the plan audit). They are defined once, in `spec/names.yaml`, and
`tools/set_names.py` changes them together.

The repository owner retains final authority over the direction of the language. Collaborators
can propose and review changes; merge and release work uses existing repository permissions and responsibilities
explicitly delegated to appointed maintainers. Work that the owner has already asked for needs no
new approval. This does not introduce an additional approval step for already-authorized work, a fixed review quorum or a
formal committee. Governance can evolve through an explicit project decision when useful.

Public support/security contact details and any additional contribution procedures can be selected
when distribution needs them. The earlier
[review](https://github.com/shrav-k/conduit/blob/e271d1c711c9baa799c8d3e55708aedbd9be7fd1/docs/REVIEW.md#owner-decisions-before-public-distribution) records these boundaries.
This guide adds no promise about releases.

The [organization and publication plan](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-47/README.md) records the
owner's decision for the transition after a v0 engine passes the full experiment program and
the owner judges it worth publishing. Official integrations will then have their own maintainers
and release repositories.
Outside authors can build packages in any language that implements the published contracts.
