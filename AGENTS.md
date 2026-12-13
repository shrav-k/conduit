# Conduit: instructions for Agents

Conduit is a configuration language for what AI agents may reach, and `conduitd` is the program
that keeps it: its `controller` role decides access, and its `machine` role enforces it on each
computer. [`spec/`](spec/README.md) alone binds; [README.md](README.md) says what exists.

## Where things are

- `spec/`: the language. `conduitd/`: the controller, the machine role and the CLI's commands.
  `packages/`: Agents, providers, integrations.
- `conformance/`: the cases. `tools/`: the checks and the gate.
- [docs/decisions.md](docs/decisions.md): the owner's decisions in force.
  [HOW-WE-WORK.md](HOW-WE-WORK.md): the rules of the work. [PLAN.md](PLAN.md): v0's plan, its
  orders and hand-step ledger, and the roadmap after v0.
- Each part has its own AGENTS.md and `.part.yaml` ([the root's](.part.yaml)); [docs/PARTS.md](docs/PARTS.md) lists them.

## Words

- Words follow D-14 and D-15: Machine, Instance, object, controller, machine role, placed and
  runs, native, link, lease, guard (the usage guard). "engine", "node" and "core operation" are
  retired.
- A controller operation is one the controller serves itself. A hook is defined by the core
  package, served by a package and called by the controller.
- The usage guard's verdicts are `allow` and `hold`. "Admit" means only letting a Machine or a
  client in; each side of a peer relationship pairs its own half.
- In spec text, never write a bare "account": say model account, cloud account or service
  account (D-49).
- Casing follows MCP and JSON Schema: kinds in PascalCase (`Agent`), keys in camelCase
  (`providerId`, `endCause`), and every value lowercase with hyphens, such as `lease-ended` (D-67).
- Spelling is US; a quote keeps its own. Spec examples are vendor-neutral, such as
  `worker-7@lab-containers`; guides use real names (D-05, D-49).

## If you were given an order

The coordinator plans and assigns; you carry out one order. You may be a Codex session or a Claude
session (D-10). The order's text (a goal, the files in scope, "done when") comes in your session,
not as a file in the tree (D-08).

1. Apply the decisions the order states and do not reopen them. Where one cannot be applied as
   written, apply the nearest sound reading and say so in your report.
2. Change only the files in the order's scope. Report anything else that needs changing.
3. Read the AGENTS.md of each part you change. If you add, move or remove a part, or change what
   its `.part.yaml` says, update it and run `python3 tools/check_parts.py --write` (D-61).
4. A change writes its changelog lines in its own fragment, `changes/<order>-<subject>.md` in
   `spec/`, `conduitd/` and each package it touches, in the form of HOW-WE-WORK.md rule 42, and
   stores no count. A case the build does not pass yet goes in your order's expected-failures
   fragment; a case you make pass comes out of its fragment (D-61). The folders and the form are
   the coordinator's default, which the owner may strike. Until the switch, a promise you add
   without a case takes a row in the owing order's fragment under `conformance/owed/`, and your
   own order's fragment there is deleted before your order merges
   ([its README](conformance/owed/README.md)).
5. If the order adapts code from the tag `pre-v0-reset`, account for every item its source list
   names: carried, changed or dropped.
6. Do not commit, push, open a pull request or switch branches unless the order says so; the
   coordinator does (D-10). Your order may share a pull request with orders it stacks on or is
   batched with; keep to its own scope, and your report is its record (D-57).
7. Write nothing that does Conduit's own job: no dispatch, launch, merge or sign-in script. If
   Conduit cannot yet do a step, report the gap; it becomes an order (D-52, D-58).
8. Every result, refusal and diagnostic you write says what happened and why, and a refusal names
   the rule that decided it (D-06).
9. In text, cite the owner's words by the date they were said, as "(owner, 2026-12-12)", never by
   a line of a file outside the tree (D-01).
10. Run the order's checks and the gate rows that apply. Run the whole suite at most once, at the
    end (D-58).
11. Answer in the order's report schema. List apart every choice you made yourself and every
    check's last line. Never report a check you did not run.

## If you are reading an order

A verifier, or a reader for text-facing orders, reads blind: the order and its commit, not the
other read (D-59). Change nothing. Run only what settles a doubt. A must is a failing case or test,
not a prose finding (D-58).

## Never

- Never print the environment: no `env`, `printenv`, `set` or `export` listing, in a check, a log
  or a report. A probe that needs an environment starts from an empty one (`env -i`), with fake
  keys.
- Never read, print or copy a credential, a login file or a key file. No probe or test reaches the
  owner's real credentials, the macOS Keychain included; a client that reads them when it starts
  is measured from its source instead (D-40).
- Keep secrets and private names (accounts, hosts, addresses, paths, people) out of the tree;
  documents hold references only (D-58, D-37).
- Never edit the owner's own Claude Code or Codex configuration.
- Never run a sign-in, an admission or a pairing, never enroll or use a confirmer key, and never
  answer a pending action meant for the owner (D-41).
- Never use an API key as a fallback. If your usage runs out, stop and report it (D-42).
- Never copy a shared thing into an Agent's own space; share it through a Resource (D-04, test 3).
