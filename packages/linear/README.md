# Linear tracker provider

Qualified against a stand-in only; not yet run against a real Linear workspace.

`example.org/conduit/linear` version `0.1.1` implements the vendor-neutral [tracker
contracts](../tracker/README.md). [conduit.yaml](conduit.yaml) pins tracker at `0.2.0`
by archive digest
`sha256:41e00172df0eb68e30273d1c5cffe688b65cc78fa25f0f19b749b0afff0f60f4`.
[contracts.yaml](contracts.yaml) exports Resource Type `team.v1`.
One Pool owns the team Resource and its secret Resource once; tickets remain service
data. No Resource or Pool is made per ticket, and no Agent holds the key. Nothing in
this package migrates repository tracking.

Every Type states `machine` with kind `computer` and platforms `darwin/arm64`, `linux/amd64`,
`linux/arm64`.
Resource Types offering a capability state `protocols: {mcp: {}}`.

## Configuration and access

| Place | Required | Delivery |
| --- | --- | --- |
| `baseUrl` | yes | Complete GraphQL URL, bound to `LINEAR_BASE_URL` at startup. |
| `team` | yes | Exact team key from each call's configuration; 1–10 uppercase ASCII letters/digits, starting with a letter. |
| `apiKey` | yes | Core `secret-reference.v1`, bound to `LINEAR_API_KEY` at startup. Call metadata contains only its resolved Resource reference. |
| `testClock` | no | RFC 3339 receipt instant for tests. Omission uses UTC time captured at receipt. |

The Pool's secret Resource is read through the provider Resource's Conduit listing
core `get-secret.v1`; the controller delivers the value to the process. Tests generate
synthetic tokens and set the variable directly. There is no sign-in or secret store
implementation here. Endpoint and key are captured once at startup. Calls must name
that endpoint; rotation needs a new run. Closing the secret Conduit recalls no value
already delivered (SEC-014). Required environment bindings satisfy MAN-017.

The Type offers all four tracker capabilities through item `linear`, with no required
operations, and records inputs but not outputs. Each write is therefore a recorded
request. The item declares `issue-scope.v1` support and is not `plain`. Standard
templates `read`, `work`, `coordinate` and `answer` belong to tracker; `work` carries
the `issue-scope.v1` scope as its required inputs `issues` and `deadline`. The
coordinator capability excludes answer; any Interface may hold the answer capability.
No operation is reserved to root or starts model work.

## Operations

All eight operations return the tracker projection. An issue is open or closed; its
state is the service's name. State types `completed` and `canceled` are closed. An
issue outside the configured team fails as absent, before any mutation. Create
selects an open state of that team and creates there alone. List traverses forward
pages of 100, limits to the team, intersects scopes, deduplicates and sorts exact
identifiers in ASCII order before limiting. Integral limits such as `1.0` work. Lists
include open and closed issues alike. Missing entries are omitted. Relations, parent
and sub-issues never escape; mentions in title/description remain text. Update
preserves omitted fields and clears a null description, changing no team or
placement.

Comment uses `commentCreate`. Set-state requires an open issue and an exact open
state name from that team's workflow states. A closed issue/state fails unchanged.
Closing an already-closed issue fails and changes nothing. For an open issue, close
selects the lowest-position state of type `completed` for resolution `completed`, or
`canceled` for `not-planned`. Equal positions use service order. Every state page is
read before selection. Create selects the lowest-position backlog, unstarted or
started state; no eligible state fails before mutation.

Answer writes one comment beginning with the exact line `Answer recorded through
Conduit.`, an empty line, then the answer. The ordinary comment schema rejects that
marker prefix. Read recognizes a marker only from the Resource login, resolved
through `viewer`, and returns the newest such answer's text or null. It reads all
comment pages, sorts instants newest first, and returns at most 50 comments, each
with body, createdAt and a boolean answer mark. An older answer is still found when
more than 50 ordinary comments follow it. Equal comment times retain service order.
Other authors' marker comments never count as answers. Comments with missing/null
authors are returned with `answer: false`; other comment fields remain strict. A
marker without its following empty line is not an answer.

GitHub Issues can implement read/list/update/create/comment directly, close through
`state_reason`, and set-state through its sole "open" state or labels at its
provider's choice. The answer is one comment, with no custom vendor field.

## Refusals and failures

The stdio MCP server advertises Conduit's implementation extension revision `v0`.
Missing/different extension declarations receive -32021 before service access;
unknown tools receive -32602 after that check. All IFC-006 keys are validated:
nonempty IDs/revision, matching operation, declared configuration, and mandatory
array `filters`. Only an explicit empty array means unfiltered. Malformed metadata,
arguments, filter shapes or required inputs fail closed with fixed diagnostics.
Unsupported requirements or inputs answer unavailable with the received filter.
Duplicate filters are evaluated independently; no authorization answer is cached.

Every issue input is checked against every scope before any lookup. Any scope forbids
create. Deadline checks use one receipt instant, comparing offsets; an admitted call
completes even past its deadline. Filter denial returns refused, the received
restriction, `isError: true`, and no outcome or issue output. A schema rejection is a
failed outcome, not a filter refusal (IFC-026).

Scoped create says "create-issue.v1 is forbidden under any issue-scope filter".
Set-state distinguishes "state is a closed state; use close-issue.v1" from "no open
state of that exact name". These fixed diagnostics echo no service bodies and list no
state names.

The filter is mediated by this provider, not enforced outside Conduit. An unconfined
v0 Agent can reach a key store with its own tools (DEC-018). The provider makes no
onward Conduit calls. Controller close, revocation and repeat behavior are not tested
here; package tests do not establish controller conformance.

Endpoints require HTTPS or literal loopback IPv4/IPv6 HTTP. Hostname HTTP, URL user
information, queries and fragments are rejected. Proxies and redirects are disabled.
The key goes only in Authorization. Connect/response timeout is two seconds; response
bodies are bounded to 2 MiB. There is no retry. Failures in issue or team-state
lookups before a mutation answer failed: nothing was written. Only an unconfirmed
mutation or a failed read after it answers unknown; ordinary reads fail.
Authentication/authorization rejection and absent entities fail. After a confirmed
comment, failure to read back its issue is unknown, even if it disappears. All
outputs are schema-validated before success. Responses containing the held key are
suppressed. Every stdout line passes a raw/JSON-escaped key redactor, including SDK
errors. Stderr diagnostics are fixed; no logging subscriber exists. Service error
bodies, headers and values are never diagnostic text.

## Qualification and packaging

[tests/mcp.rs](tests/mcp.rs) drives the real binary through rmcp against [tracker
stand-in v1](stand-in/README.md), including the preserved S2 metadata, deadline,
rotation, timeout and redaction cases. It tests all eight operations, worker refusal
before lookup, scoped create denial, missing filters, state mapping, answer
authorship and key suppression. No real service or model is run.

Run one command at a time with the pinned toolchain:

```sh
CARGO_NET_OFFLINE=true cargo fmt -- --check
CARGO_NET_OFFLINE=true cargo clippy --offline --all-targets -- -D warnings
CARGO_NET_OFFLINE=true cargo test --offline --release
CARGO_NET_OFFLINE=true cargo build --offline --locked --release --bins
CARGO_NET_OFFLINE=true cargo run --offline --locked --release --bin package
```

Packaging consumes the adjacent built binary, never starts Cargo, and writes
`dist/conduit-linear.tar.gz` and its digest file. Fixed USTAR metadata, gzip header,
entry order and modes make the same host binary/documents produce identical bytes.
Entries are bin/conduit-linear (0755), conduit.yaml, contracts.yaml and README.md
(0644); no source, test or stand-in ships. This is host packaging reproducibility,
not cross-platform binary reproducibility. Tests validate documents against `spec/`
and embedded schemas against tracker sources when present, explicitly skipping
comparisons when those sources are absent. No live fidelity or isolation is claimed.
