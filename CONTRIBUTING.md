# Contributing to Conduit

What binds, where work goes, commits, the checks, promises, the settings and the license. Read the
[README](README.md) first; an Agent given an order reads [AGENTS.md](AGENTS.md).

## What binds

- The specification in [`spec/`](spec/README.md) alone binds. A behavior missing from `spec/` is a
  gap in `spec/`; a change to behavior is done when spec text and a case that can fail exist (D-01).
- [docs/decisions.md](docs/decisions.md) holds the owner's decisions in force (D-01),
  [PLAN.md](PLAN.md) the work: v0's plan, its orders, the hand-step ledger and the open questions
  (D-03), and [HOW-WE-WORK.md](HOW-WE-WORK.md) the rules of the work.
- Nothing else binds. Git, and the tag `pre-v0-reset`, keep every earlier version (D-03, D-57).

## Where work belongs

- **Behavior** is a promise in `spec/`, in the terms of [spec/definitions.md](spec/definitions.md),
  with a case under [`conformance/`](conformance/README.md). Changing it needs the owner's decision.
- **A proposal** goes to the owner with its options, the recommendation first, and is never
  recorded as accepted; a choice the coordinator takes is labeled as such and open to the owner's
  strike (D-02). A contributor's proposed change to the spec, the controller, the client contract,
  the log or the rules of the work goes to the owner (D-45).
- **A defect in the language** is fixed in the language, not around it.
- **Orders** live in `PLAN.md` and their squash messages, never as files (D-08).
- **Code.** `conduitd/` is Rust. A package under [`packages/`](packages/) may be in any language,
  carries its `conduit.yaml` and `contracts.yaml`, and meets the cases of what it provides. Tooling
  is Rust, the Python checkers in `tools/` excepted (D-52). Code keeps a lockfile and a pinned
  toolchain. Nothing does Conduit's own job: a step Conduit cannot do yet is an order, never a
  script (D-52, D-58).
- **Parts** each have a `.part.yaml` and an AGENTS.md, listed in [docs/PARTS.md](docs/PARTS.md).
  A change writes its changelog lines in its own fragment, `changes/<order>-<subject>.md` in
  `spec/`, `conduitd/` and each package it changes, in the form of
  [HOW-WE-WORK.md](HOW-WE-WORK.md) rule 42, and its expected failures in its own fragment under
  [`conformance/expected-failures/`](conformance/expected-failures/README.md) (D-61).
- **Research** goes in [`docs/research/`](docs/research/README.md), redacted, each redaction named
  (D-03), with its sources' versions and inference kept apart from observation.
- **Private values** (accounts, hosts, addresses, paths, people) never enter the tree (D-38, D-58).

## Commits and pull requests

- Agents and the coordinator commit as `Conduit work order <work-orders@conduit.invalid>`, as
  author and committer (D-61).
- One branch and one pull request per piece of work. Dependent orders may stack; small orders on
  different files may share one pull request and gate run, with one record per order (D-57).
- Every order is read blind before it merges (D-59), and a merge waits for the gate's PASS
  (D-60). Merges to `main` are squashed, the message carrying the order's record.

A human contributor commits under their own name, if they agree (D-61). They give the owner their
`user.name` and `user.email` exactly as git records them; the coordinator commits the line in
[CONTRIBUTORS](CONTRIBUTORS) as the work-order identity, the owner approves and merges it, and the
contributor rebases onto it before their first branch. The gate reads `CONTRIBUTORS` at the merge
base, and while any line there is faulty it accepts no contributor. A squash keeps the contributor as author,
exactly as listed, with the work-order identity as committer; the coordinator then checks that the
author on `main` matches the line byte for byte. One who declines is not listed, and their branch is
squashed as the work-order identity.

## Checks

Run these from the repository root before each commit:

```sh
python3 tools/check_docs.py          # links, anchors, reference links, code fences
python3 tools/check_parts.py         # part entries, AGENTS.md files, docs/PARTS.md
python3 tools/set_names.py --check   # names, promise IDs and the register of promises owed a case
python3 tools/check_private_paths.py # no private paths, e-mail addresses or names
python3 tools/check_decisions.py     # the D- log, HOW-WE-WORK.md's lines, AGENTS.md
python3 -m unittest discover -s tools/tests  # the tools' own tests
git diff --check                     # whitespace errors
python3 tools/gate.py                # these, Rust and gitleaks for the branch; merges wait on PASS
```

In `conduitd/` and each package Rust directory a change reaches, run `cargo fmt --check`,
`cargo clippy --all-targets -- -D warnings` and `cargo test --release` from inside the directory,
so its `rust-toolchain.toml` applies. In `conduitd/`, the gate runs
`cargo nextest run --release --workspace --profile gate` and
`cargo test --release --doc --workspace`, choosing tests by what a change reaches.
Run by hand, `cargo test --release` still runs every test.

- The checkers need Python 3 and Git; `check_parts.py` also needs PyYAML.
  `set_names.py --check` needs full Git history and the `pre-v0-reset` tag.
- `gate.py` also needs rustup and the crates in cargo's cache, since it runs cargo offline. It
  compares the tree with `origin/main` as last fetched (or `--base REF`) and never fetches, pushes
  or calls GitHub. It fails a commit whose author or committer is neither the work-order identity
  nor a contributor `CONTRIBUTORS` lists. It runs CI's Python checks, the Rust checks of each
  directory reached, and the gitleaks release [checks.yml](.github/workflows/checks.yml) pins;
  without it on the `PATH` the `secrets` row fails. It also needs cargo-nextest at the version
  `conduitd/.config/nextest.toml` pins; without it the `conduitd test` row fails.
  With `--derive-private-names`, which every merge
  uses, it derives private names from its computer at each run and prints only their count. Its last
  line says PASS only when every required row passed; its record is under `target/gate/`.

Edit promise YAML and run `python3 tools/set_names.py --write` from the repository root.
Commit the regenerated [index](spec/INDEX.md), [JSON index](spec/index.json) and
[reading view](spec/READING.md) with the source. The names check reads YAML with PyYAML
and verifies these files byte for byte without rewriting them.

The names the specification assigns are defined once, in [spec/names.yaml](spec/names.yaml).
Never edit one by hand: run `python3 tools/set_names.py` with the new values, then `--write`.

These checks prove links, names and form, not behavior.

## Writing promises

1. Write one area per top-level YAML file in `spec/promises`, `spec/conventions` or
   `spec/interface`. Each promise has exactly `id`, `title`, `layer`, `level`, `when`, `then`,
   `observable` in that order. Use a bare `- id: PREFIX-NNN` line. Give each a unique nonblank
   one-line title of at most 12 words without a final period. Case and spacing do not distinguish
   titles. A `must not` title contains the word `no` or `never`. Use `language`, `convention`
   or `interface` for layer and `must`, `must not`, `should` or `may` for level. Fold prose
   with `>-`, indent bodies four spaces and keep lines under 97 characters. Keep literal tables
   as `|-` with whitespace and rows intact. Only case tags record which cases test a promise.
2. IDs are never reused or renumbered. A new promise takes the next number never used under its
   prefix (for TPL, the next below TPL-100: the TPL-1NN block is closed) when the change that
   lands it is written; no number is reserved ahead. No ID that existed at `pre-v0-reset`, or
   was defined on `main` since, returns; `tools/set_names.py --check` refuses both, from git
   (D-50).
3. A removed promise is deleted, with its row under `conformance/owed/` if it has one, and the
   change's changelog fragment (HOW-WE-WORK rule 42) names it, the decision that removed it
   and where its content went: `- Removed: OLD → NEW (D-NN).` or
   `- Removed: OLD; nothing replaces it (D-NN).`
   `tools/set_names.py --check` refuses a deletion no such line names. No file head keeps a
   register: git keeps the text, and the names check the number (D-50, D-57).
4. A promise keeps its ID while it stays in its family, even reworded or moved to another file; one
   that moves to another family is removed, its content taking a new ID there (D-50).
5. Every promise about a request that is not dispatched names exactly one of refused, invalid,
   conflict and unavailable, in the order of OPS-023.
6. A reference to another promise by ID must still resolve after the change.
7. A rewrite keeps everything the accepted change does not name, apart from sentences citing a
   removed ID or a retired word, which are cut or pointed at the replacement.
8. A new promise enters `spec/` in the same change as a case under `conformance/` that cites it
   and can fail, or, while `conformance/manifest.yaml`'s `newPromisesOwed` reads `allowed`
   (until the switch), with a row in the owing order's fragment of
   [the register](conformance/owed/README.md), the file named for the `PLAN.md` order that
   will give it one. A case the build does not pass yet is listed, with its reason,
   in the change's own fragment of [the expected
   failures](conformance/README.md#expected-failures), and the change that makes it pass removes
   the entry. A change that rewrites the `when`, `then` or `observable` of a promise a case
   cites also changes a citing case, lists one as an expected failure, or leaves the promise
   with an `ahead-of-build` row. A promise with a case keeps a citing case (one the build does
   not pass is listed as an expected failure), and an order deletes its own fragment of the
   register before it merges. The conformance runner and
   `tools/set_names.py --check` check this (D-58).

A head comment holds what its file holds, its standing, reading notes, standards, open issues,
and no change narrative
([the form of a promise](spec/README.md#the-form-of-a-promise)). Write in the words of
`spec/definitions.md`, D-14, D-15 and D-67, in US spelling (quotes keep theirs), never a bare
"account" (D-49), with vendor-neutral examples (D-05). A changed word is a spec change.

## Settings this repository relies on

GitHub holds these, not the tree. They are the owner's; no pull request changes them.

- **`main` is protected**: only pull requests change it, administrators included; force-pushes and
  deletion are refused (D-57). No branch setting requires a status check.
- **CI is a second opinion**, on GitHub's free hosted runners only (D-57):
  [checks.yml](.github/workflows/checks.yml) on each pull request and push to `main`, `nightly.yml`
  daily. Merges wait for the local gate, not CI; a red run after a merge is fixed in a follow-up
  (D-56, D-60).
- **Secrets are scanned**: GitHub's secret scanning and push protection are on, and CI's `secrets`
  job runs the pinned gitleaks over each pull request's or push's commits, with
  [.gitleaks.toml](.gitleaks.toml).
- **No private name is stored**: there is no Actions variable or secret of private names, since a
  variable prints in public logs; the gate derives them at each run (D-57).

## License and publication

Original Conduit documentation, contracts and code are licensed under the
[Apache License, Version 2.0](LICENSE) (D-57). Keep applicable copyright, license and attribution
notices when adding or adapting material. Reproduced third-party material keeps its own terms and
attribution, and earlier contributions keep their authorship in git. No contributor agreement or
sign-off is required.

Publication comes only after v0, on the owner's judgment; the owner then designates the official
packages and their maintainers (D-57). Until then nothing here is a release; the first spec tag
comes at v0's gate (D-56). The owner keeps final authority over the language's direction;
contributors propose and review.
