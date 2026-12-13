# Conduit

Conduit is a configuration language for the relationships between independent agents and the
things they share, and `conduitd`, the program that keeps those relationships. An engineer uses it
to declare what each AI agent may reach (a folder, a repository, a service, another agent), over
which protocol, with which operations, on which machine, and who answers for what it did. A
document holds only a reference to a secret, never its value.

Kubernetes, Docker Compose and Terraform declare workloads, which do what their configuration says.
An agent decides for itself what to do. So Conduit declares what surrounds the agent instead: what
it may reach, under which limits, and what is recorded. Conduit invents only the connection and the
access. Everything underneath is an existing standard or a provider the user picks: the container
runtime, the secret store, the network link, the cloud.

## The seven families

Documents declare objects of seven families. An object is made from a template.

| Family | What it is |
| --- | --- |
| **Interface** | Where a person, or another system, acts on the system; `root` is the owner's. |
| **Agent** | A participant whose model decides its own actions, such as a Codex or Claude Code session. |
| **Resource** | A shared thing an agent uses: a folder, a repository, a service, a login. A Resource can be a managed connection, holding the credential so the agent never does. |
| **Pool** | Owns and groups Resources. The Pool `core` holds the system's own. |
| **Fleet** | Owns and groups Agents. |
| **Machine** | Where things are placed: a computer, a container host, a VM, a device, a cloud account. Its Type says whether it is isolated (`isolation: container` or `vm`) or native. The owner declares each Machine and admits it; a cloud account's provider admits its guests. |
| **Conduit** | One consumer's access to one target, over one protocol its Type offers, listing the operations it allows. |

Documents write kinds in PascalCase (`Agent`), keys in camelCase (`providerId`) and every value in
lowercase with hyphens (`lease-ended`), as MCP and JSON Schema do.

A request is permitted only when an open Conduit from its consumer to its target names the protocol
and allows the operation. MCP is one protocol among several: v0 has mcp, filesystem, git and
whole-host http. A model login is a Resource too: each model account signs in once on a Machine,
into a login volume, and that account's Instances there share it, never a copy per Agent.

An **Instance** is the running copy of an Agent or Resource on a Machine; a thing with an Instance
runs there, and anything else is only placed there. Each Instance shows whether it is isolated,
shared with another workload, or native. An Instance that ends records why: an `endCause` such as
`stopped`, `exited`, `conduit-closed` or `lease-ended`, one sentence in `endMessage`, and
`exitCode` and `signal` where they apply.

A **system** is one root, one controller, one store and one identity, with everything it controls.
Its identity rests on a trust domain generated at the controller's first start and fixed for the
store's life, a move included; the system's name is a separate label. Another system, the owner's
own or another party's, is reached as a **peer**, with no eighth family: a `peer.v1` Resource holds
the relationship, an Interface stands for the peer acting here, and an imported Resource stands
for each thing reached there, so a Conduit names it as it names a local one. Another party's
machine is only ever a peer, never one of the system's Machines. The peer language is written for
v0; the protocol between peers is built after v0.

## How it runs

`conduitd` has two roles, named in each computer's `conduitd.yaml`. The **controller** decides
access, keeps the store and the records, and signs identities. The **machine role** runs on each
other computer: it connects out to the controller, starts Instances, and enforces each Conduit
where its consumer runs, with a gateway for MCP and an egress proxy for the rest. The gateway, the
egress proxy and the Docker provider are first-party packages bundled with `conduitd` and
replaceable, so enforcement is tied to no single way of isolating. A `disconnected` Machine stops
what it enforces when its `lease` ends.

In v0 the controller starts on a Mac, with the machine role built in and Docker Desktop's VM as
the first isolated Machine. v0 ends with the controller moved, with its store, to a Raspberry Pi, as
the test of how durably it migrates.

Some acts are a person's alone: admitting a computer or a client, issuing a join token or
declaring a Machine lost, signing in a login, setting a value or a secret, reading a secret's
value, enrolling a later confirmer or revoking one, answering admissions and sign-ins, and, once
peers are built, pairing with a peer. The controller checks each one itself: the act
creates a challenge bound to that act alone, and a person approves it with a confirmer key, a key
held in hardware on an enrolled device that signs only after biometrics or a PIN. A signature for
one act never authorizes another. Any enrolled device may approve an act started on any other: it
shows the controller's own text of the act, and the person picks the number the requesting device
shows. In v0 a confirmer is the Mac's Secure Enclave or a security key; phones and passkeys come
later. The first confirmer is enrolled when the controller is created, later devices are approved
from an enrolled one, and recovery codes are printed once. While the project dogfoods and tests,
the owner also lets the coordinator make these acts, each recorded as the coordinator's, with test
values only for secrets.

On the controller's computer, local programs reach it through a socket file that only the owner's
user can open. The network stage adds TLS under the controller's own certificate authority, with
each Machine and remote client holding a key of its own.

## The commands

```text
conduit list | inspect | open | close | call       Conduits, the default noun
conduit apply | remove                             documents
conduit records | pending | answer | sign-in       history, questions to the owner, sign-in
conduit NOUN VERB ...                              machine, instance, package, client, confirmer, value, secret
conduitd controller init                           a new system and its first confirmer
conduitd run | start | stop | status | restore     the program on each computer
conduitd machine join LINE                         a computer joining the system
```

`conduit` is one client of root's client interface. Its output is JSON lines. Every refusal names
the rule that decided it. A person's confirmers are enrolled, listed and revoked under the
top-level noun `confirmer` (`conduit confirmer enroll`, `list`, `revoke`, `renew-codes`). `conduit plan` returns after
the switch, with the plan, and `conduit peer` (`line`, `pair`, `list`, `remove`) comes with the
peer build. Conduit's own app, a first-party package built after the switch, is another client
holding its own key: a Rust core, sharing one client crate with the CLI, inside a hardened Tauri 2
shell. The core shows each confirmation's prompt as the controller wrote it, from the pending
action, never from the page.

## State of this repository

Conduit is being refactored in place, in one breaking change for v0. Nothing here is released, and
every first-party package starts again at 0.1.0. The specification is edited in place for the
Machines design, and the code kept from the earlier build is renamed and adapted. The git tag
`pre-v0-reset` keeps everything the purge removed. The work runs by hand, under
[HOW-WE-WORK.md](HOW-WE-WORK.md), until the first order runs through the new dogfood (V-30, just
after the switch); from then on, Conduit builds Conduit, and each hand step left stays in the plan's
ledger until its order retires it. [PLAN.md](PLAN.md) gives v0's plan, its dates and the roadmap
after v0.

## What binds

The specification in [`spec/`](spec/README.md) alone binds. Nothing else in this repository does.

- [`docs/decisions.md`](docs/decisions.md) holds the owner's decisions in force, one current rule
  per entry.
- [HOW-WE-WORK.md](HOW-WE-WORK.md) holds the rules of the work.
- [PLAN.md](PLAN.md) holds the work: v0's plan, its orders, and the roadmap after v0.
- The log and the plan say only what is true now. Git keeps every earlier version.
- A behavior missing from `spec/` is a gap in `spec/`.

## Where to start

| Read | For |
| --- | --- |
| [AGENTS.md](AGENTS.md) | You are an Agent given an order. |
| [spec/README.md](spec/README.md) | The language: its definitions, promises and examples. |
| [docs/decisions.md](docs/decisions.md) | What the owner decided, in the owner's words. |
| [PLAN.md](PLAN.md) | What is being built for v0, in what order, and what comes after. |
| [conduitd/README.md](conduitd/README.md) | Building and running the controller and the machine role. |
| [packages/](packages/) | Agents, providers and integrations behind contracts. |
| [CONTRIBUTING.md](CONTRIBUTING.md) | Commits, identity, the checks and the license. |

## License

Original Conduit documentation, contracts and code are licensed under [Apache-2.0](LICENSE).
Copyright 2026 Conduit contributors. Reproduced third-party material keeps its own terms and
attribution; see [CONTRIBUTING.md](CONTRIBUTING.md).
