# Tracker contracts

Qualified against a stand-in only; not yet run against a real Linear workspace.

The contracts-only package `example.org/conduit/tracker`, version `0.2.0`, has no
Type, service or implementation binary. [contracts.yaml](contracts.yaml) declares its
operations, capabilities, templates and filter; [conduit.yaml](conduit.yaml) exports
them. Tickets are data in a service. One Pool owns one tracker Resource and its
secret Resource; no Resource or Pool is made per ticket and no Agent holds a copy of
the login key.

## Operations and roles

An issue has `identifier`, `title`, `description` (text or null), `state`, `closed`
and `updatedAt`. `state` is the service's state name. `closed` is true exactly when
the issue is in a state the service counts as resolved (done or not planned), the
states `close-issue.v1` moves to. Every other state is open, and only open states are
valid for `set-issue-state.v1`. Identifiers match `^[A-Za-z0-9-]{1,64}$`, exclude a
leading hyphen and any other character, and compare exactly. Returned objects are
closed schemas, with no relations, parent or sub-issues. Text mentions remain
content.

Read returns one issue and adds `answer` and at most the 50 newest comments. List
returns distinct issues in ascending ASCII identifier order, applying every scope
before its positive integer limit. It returns open and closed issues alike, with
`closed` telling them apart. Neither a count nor a cursor is exposed. Update edits
only supplied title/description; null clears a description. Create makes an open
issue in the Resource's tracker. Comment adds one comment. Set-state moves only an
open issue to an open state; close maps `completed` or `not-planned`. Closing an
already-closed issue fails and changes nothing. Writes return the issue after the
change. No operation starts model work. Read/list have no effect and are idempotent
hints; all six writes declare an effect and set the hint false. No operation is
reserved to root. No implementation retries or deduplicates a write. A write it
cannot confirm answers `unknown` (OPS-012); the controller dispatches no repeat of it, so
a caller seeing `unknown` reads the issue before writing again.

| Template | Capability | Operations | Inputs |
| --- | --- | --- | --- |
| `read` | `issue-reading.v1` | read, list | none |
| `work` | `issue-working.v1` | read, list, comment, set-state | `issues`, `deadline` |
| `coordinate` | `issue-coordinating.v1` | read, list, update, create, comment, set-state, close | none |
| `answer` | `issue-answering.v1` | read, answer | none |

One Conduit holds one capability and may select fewer operations. The coordinator
capability does not include answer. These capabilities may be held by any Interface.

## Recorded answers

Answer writes one comment: the exact first line `Answer recorded through Conduit.`,
an empty line, then the supplied nonempty answer. Ordinary comments cannot begin with
that line. A comment counts as an answer only if that first line matches, an empty
line follows it, and its author is the Resource's own login. A missing empty line or
a missing/null author means the comment is not an answer. Read returns the newest
such comment's text after the marker, or null. Each returned comment has body,
createdAt and a boolean answer mark. An ordinary comment by another author never
records an answer.

GitHub Issues can map read, list, update, create and comment directly; close uses
`state_reason`; set-state can use its sole open state, "open", or labels at the
provider's choice. An answer maps to one comment, without vendor-specific fields.

## Provider-mediated scope

`work` applies `issue-scope.v1` under `scope` from its two required inputs,
`issues` and `deadline`, so a Conduit from it is always scoped. Both must be supplied
under `arguments` or `values`. If either is missing, the declaration is rejected
at registration with a diagnostic naming a missing input (TPL-104), and nothing is
registered.

An input may fill the requirement's `arguments` but cannot remove the requirement
(TPL-112). Even an optional input left out would leave the requirement applied
(TPL-108). A wider worker needs a template of the holder's own, whose width its
reader sees.

`read`, `coordinate` and `answer` apply no requirement, so a Conduit from any of them
reaches every issue of the Resource's tracker through its listed operations. `read`
is an observer's grant over all the work; a scoped worker already reads through
`work`. `answer` serves whatever issue a question is raised on, which no scope can
name ahead. `coordinate` must create, which any scope forbids.

`issues` is a nonempty list of unique identifiers: the only issues a Conduit from
`work` may read, list, comment on or set the state of. A call naming any other issue
is refused before lookup, whether or not it exists, so the refusal reveals nothing
about it. List returns only existing issues from `issues`; multiple scopes are
intersected before limiting (F2).

`deadline` is an offset-bearing RFC 3339 instant. Every call received at or after it
is refused; a call admitted before it remains valid during the call (F4). Providers
judge each call and each received filter independently. The filter's F1-F6 clauses
are in the contract.

Unknown requirement inputs receive an unavailable answer. A refusal (reason
`refused`) or an unavailable answer (reason `unavailable`) carries the received
filter under `restriction` and `isError: true`, with no outcome or issue output
(IFC-019/026).

The filter is mediated by the provider, not enforced outside Conduit. An unconfined
v0 Agent can still reach a key store with its own tools (DEC-018). Closing a Conduit
and controller repeat rules belong to the controller, not this package. No onward call is
made here; F5 governs one if an implementation makes it.

## Build and package

Use the pinned toolchain, offline, one Cargo command at a time:

```sh
CARGO_NET_OFFLINE=true cargo test --offline --release
CARGO_NET_OFFLINE=true cargo run --offline --locked --release --bin package
```

The packaging binary writes `dist/tracker.tar.gz` and its digest file. The archive
holds only conduit.yaml, contracts.yaml and README.md. Fixed USTAR metadata, gzip
header and entry order give identical bytes for identical source. Tests check schemas
against `spec/` when available, contract inputs and outputs, role membership and
deterministic archives. Missing specification sources produce an explicit skip.
