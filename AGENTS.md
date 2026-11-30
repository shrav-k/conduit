# Conduit

> Conduit is a configuration language for the relationships between independent agents and the
> things they share. This repository holds the specification, which alone binds, the engine's
> first build, the packages and the cases. Conduit innovates only on connection and access
> (ruling 40).

The one start point, with its links checked by `tools/check_docs.py`.

**If you were asked to build an engine independently, stop.** Independent builders work only from
the `build-base` branch, which is not yet published, and must not read this branch
([independent builds](docs/implementation/INDEPENDENT_BUILDS.md)). The first build in
[engine/](engine/README.md) is not one of them: it is written beside the language (ruling 46).

## Start here

- [README.md](README.md): the language and what exists.
- [spec/README.md](spec/README.md): the specification and its reading paths.
- [spec/definitions.md](spec/definitions.md): the terms in force.
- [HOW-WE-WORK.md](HOW-WE-WORK.md): the rules of the work.
- [ROADMAP.md](ROADMAP.md): the order of the work and the experiment register.
- [docs/README.md](docs/README.md): the documentation map.
- [The cold readers' instructions](docs/guides/cold-readers.md): how to read the repository cold.
- [docs/PARTS.md](docs/PARTS.md): every part, its kind, owner, status and interfaces,
  generated from each part's `.part.yaml` ([the root's](.part.yaml)); each part's own AGENTS.md
  names its entry and where to read what the part is.

## What holds

1. [spec/](spec/README.md) alone binds behavior. A behavior missing from it is a gap in it;
   where any record and the specification differ, the specification governs.
2. [HOW-WE-WORK.md](HOW-WE-WORK.md): the rules of the work.
3. [The decision log](docs/decisions/log.md): the owner's decisions, and the archived rulings
   it cites as "ruling N" ([the archive](docs/archive/README.md)).
4. Until a later order places each of its lines,
   [the archived IN_FORCE.md](docs/archive/IN_FORCE.md) states the rulings in force that items
   1 to 3 do not hold; the owner's words govern it.

Nothing else binds: not the roadmap, `docs/` or `experiments/`; git keeps every version.

## How we work

- [The rules](HOW-WE-WORK.md#1-the-rules-of-the-work) and
  [preservation tests](HOW-WE-WORK.md#preservation-tests): what each change must keep.
- [Who decides and who does](HOW-WE-WORK.md#2-who-decides-and-who-does): the roles.
- [Branches, gates and merges](HOW-WE-WORK.md#3-branches-gates-and-merges): how work lands.
- [Where work belongs](CONTRIBUTING.md#where-work-belongs): the homes of code and records.
- [Checks](CONTRIBUTING.md#checks): what to run and what each check needs.
- [Proposing an experiment](ROADMAP.md#proposing-an-experiment) and
  [the register](ROADMAP.md#experiments-and-probes): check existing evidence first.

## The decision log

- [The log](docs/decisions/log.md): the owner's decisions.
- [Its README](docs/decisions/README.md): how the log is kept.
- [The archive's index](docs/archive/README.md): retired records and their last versions.

## The spec

- [spec/README.md](spec/README.md): the promises, schemas and examples.
- [spec/CHANGES.md](spec/CHANGES.md): accepted specification changes.
- [Words the promises do not use](spec/definitions.md#words-the-promises-do-not-use): older
  documents keep earlier words; never mass-rename.
- [conformance/README.md](conformance/README.md): the cases and coverage.

## The engine

- [README.md](engine/README.md): the first build and how to run it.
- [STANDING.md](engine/STANDING.md): each promise's standing.
- [CONFORMANCE.md](engine/CONFORMANCE.md): choices and limits.
- [CLI.md](engine/CLI.md): the command line.

## The packages

- [The client guide](docs/clients.md): the client contract.
- [agent-claude-code](packages/agent-claude-code/README.md): agent-claude-code.
- [agent-codex](packages/agent-codex/README.md): agent-codex.
- [git](packages/git/README.md): Git working copy.
- [github](packages/github/README.md): Read one GitHub repository.
- [provider-file](packages/provider-file/README.md): File secret store.
- [provider-keychain](packages/provider-keychain/README.md): macOS keychain secret store.
- [provider-local-directory](packages/provider-local-directory/README.md): Local directory package
  source.
- [provider-local-machine](packages/provider-local-machine/README.md): Local machine provider.
- [provider-local-process](packages/provider-local-process/README.md): Local-process runtime
  provider.
- [provider-ssh-runtime](packages/provider-ssh-runtime/README.md): SSH runtime provider.
- [runtime-provider-kit](packages/runtime-provider-kit/README.md): Runtime provider kit.
- [scenario-s2-linear](packages/scenario-s2-linear/README.md): S2 Conduit-aware Linear
  implementation.
- [scenario-s2-linear-adapter](packages/scenario-s2-linear-adapter/README.md): S2 small Linear
  adapter.
- [scenario-s2-linear-restrictions](packages/scenario-s2-linear-restrictions/README.md): S2 Linear
  restriction contracts.
- [scenario-s4-effect](packages/scenario-s4-effect/README.md): S4 effect servers.

## The work orders

- [WORK_ORDERS.md](docs/implementation/WORK_ORDERS.md): how orders run.
- [The orders' README](docs/work-orders/README.md): the order index.

## If you were given a work order

The coordinator's session plans and decides (ruling 48), and Codex sessions carry out work
orders, as [work orders](docs/implementation/WORK_ORDERS.md) describes. If you were started with
an order from `docs/work-orders/`:

- Apply the decisions the order states. Do not reopen them. Where one cannot be applied as written,
  apply the nearest sound reading and say so in your report.
- Change only the files in the order's scope. Report anything else that needs changing.
- Read the AGENTS.md of each part the order changes, as `docs/PARTS.md` lists them.
- Where the order adds, moves or removes a part, or changes its kind, owner, status or interfaces,
  change that part's `.part.yaml` in the same change and run `python3 tools/check_parts.py --write`
  (DEC-197).
- An order that changes `spec/` writes its changelog lines in its own fragment under
  `spec/changes/`, whatever its scope lists, and adds no count to a README
  ([HOW-WE-WORK section 8](HOW-WE-WORK.md#8-records-where-each-fact-lives)).
- An order that lists a case the build does not pass yet writes the entry in its own fragment
  under `conformance/expected-failures/`, named for its order file, whatever its scope lists;
  an order that makes a listed case pass removes the entry from the fragment that holds it,
  whatever its scope lists, and deletes a fragment that this empties. The order's scope may name
  that fragment
  ([HOW-WE-WORK section 8](HOW-WE-WORK.md#8-records-where-each-fact-lives)).
- Do not commit, push, open a pull request or switch branches: the admin session does.
- Do not edit `~/.claude`, `~/.claude.json`, `~/.codex/config.toml` or any other configuration of
  the owner's, and never read, print or copy a credential.
- Run the order's checks, and [the checks](CONTRIBUTING.md#checks) that apply, before you finish.
- Run the whole engine suite at most once, at the end; a verifier or reader runs only what settles
  a doubt. The gate runs everything before each merge
  ([DEC-033](docs/decisions/log.md#dec-033-2026-11-20-the-testing-audit)).
- An order that changes the text of a promise experiment 012 models marks that row of
  `experiments/012-model-checking/account.yaml` "text changed, not rerun", whatever its scope says
  ([DEC-033](docs/decisions/log.md#dec-033-2026-11-20-the-testing-audit)).
- Answer in the order's report schema. List apart every choice you made yourself and every check's
  last line, and never report a check you did not run.
