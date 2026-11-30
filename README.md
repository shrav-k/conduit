# Conduit

Conduit is a configuration language for the relationships between independent agents and the
things they share. In practice, an engineer uses it to declare what each AI agent may reach
through Conduit (files, folders, services such as GitHub, other agents) and which operations it
may call there. A document holds only a reference to a secret, never its value.

Languages such as Kubernetes, Docker Compose and Terraform declare workloads, which do what
their configuration says. An agent decides for itself what to do. So Conduit declares what
surrounds the agent: what it may reach, under which limits, and who answers for what it did.

An author writes documents. They describe objects of five families. An Agent is a participant
whose model decides its own actions. An Interface is where a person, or a system outside, acts
on the system. A Resource is a shared thing that agents use, such as a project directory or a
service login. A Pool is what owns and groups Resources. A Conduit is a relationship: it joins
one consumer to one target and lists the operations it permits. A request is permitted only
when an open Conduit from its consumer to its target lists the operation. Conduit invents only
the connection and the access. Everything underneath is existing infrastructure the user
chooses, reached through a contract: a secret store such as the macOS keychain or 1Password, the
runtime that runs things, the machines they run on, the source of packages. An engine is a
running program that implements the language. The work behind an operation is done by an
implementation, and the shared wire between an engine and an implementation is the Model
Context Protocol (MCP).

## What exists

| Part | What it is |
| --- | --- |
| [Specification](spec/README.md) | A draft, incomplete and not a release, with [limits](spec/README.md#limits-of-this-version), promises, schemas, examples and the built-in core package. |
| [Engine](engine/README.md) | The first build, with each promise's standing in [STANDING.md](engine/STANDING.md) and each choice and limit in [CONFORMANCE.md](engine/CONFORMANCE.md). |
| [Cases](conformance/README.md) | Conformance vectors check promises, and the [manifest](conformance/manifest.yaml) records coverage and gaps. |
| [Packages](packages/) | Agents, providers, integrations and scenarios behind contracts. |
| [Roadmap](ROADMAP.md) | The nonbinding order of work and experiment register; check it before proposing an experiment. |
| [Experiments](experiments/README.md) | Methods, results and retained probes supply evidence. |
| [Decision log](docs/decisions/log.md) | The owner's decisions and their status. |

## What binds

The specification in [spec/](spec/README.md) alone binds. Nothing else in this repository does.

- Everything under `docs/` and `experiments/` is explanation, record, research or evidence, and
  the [roadmap](ROADMAP.md) is the plan of the work.
- The design as it stood before the specification, and the other documents that the
  specification superseded, were removed from the tree. The
  [archive's index](docs/archive/README.md#removed-from-the-tree) lists them, with a link to
  each last version, as source material for the type contracts still to be written.
- A behavior that is missing from `spec/` is a gap in `spec/`. It is not supplied by an older
  document.
- Accepted behavior changes by an owner's decision in the [decision log](docs/decisions/log.md),
  with its lines in a fragment under `spec/changes/`. [HOW-WE-WORK.md](HOW-WE-WORK.md) holds the
  rules of the work, [who decides what](HOW-WE-WORK.md#2-who-decides-and-who-does) among them.

## Start here

Follow these links in order, stopping at the path you need:

| # | Read | For |
| --- | --- | --- |
| 1 | [Overview](docs/OVERVIEW.md) | Understand the language through a plain-language tour and one worked example. |
| 2 | [Specification](spec/README.md) | Read the rules that bind, beginning with its definitions and the reading path for your role. |
| 3 | [Run the first build](engine/README.md#running-it) | Run the tests and vectors, then follow the shell and live S1 instructions for real Agents. |
| 4 | [Guides](docs/guides/README.md) | Find the owner's setup guides and the collaborators' cold-reading instructions. |

Then, as needed:

| Read | For |
| --- | --- |
| [Overview](docs/OVERVIEW.md) | A plain-language tour of the language with one worked example. Not binding. |
| [Example documents](spec/schemas/examples/) | Valid and invalid documents, checked against the schemas. |
| [Documentation map](docs/README.md) | Every other document, with what it is and whether it is current. |
| [Roadmap](ROADMAP.md) and [decision log](docs/decisions/log.md) | The order of work, the experiment register and the owner's decisions; check the register before proposing an experiment. |
| [AGENTS.md](AGENTS.md) | The one start point: an index of the live documents, and the rules for a work order. |
| [Contributing](CONTRIBUTING.md) | Where each kind of work belongs, and the license. |

## License

Original Conduit documentation, contracts and code are licensed under [Apache-2.0](LICENSE).
Copyright 2026 Conduit contributors. Reproduced third-party material retains its own terms and
attribution; see the [license scope](CONTRIBUTING.md#license-and-attribution).
