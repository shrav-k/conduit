# Tracker stand-in

**Interface: tracker stand-in v1**, crate `linear-stand-in` 0.1.0, Rust name
`linear_stand_in`. This library and binary provide synthetic, loopback-only test
infrastructure for the [Linear provider](../README.md). They make no outbound
connections. S2's frozen stub remains unchanged. Fidelity to a real service has not
been checked; the differences below are deliberate fixture rules.

## Lifecycle and fixtures

Use the pinned Rust toolchain and a path dev-dependency. From Tokio:

```rust
use linear_stand_in::{IssueFixture, Stub, StubConfig};

# async fn example() -> std::io::Result<()> {
let config = StubConfig::new(vec![IssueFixture::new("SYN-1", "SYN-title")]);
let api_key = config.api_key.clone();
let control_token = config.control_token.clone();
let stub = Stub::start(config).await?;
let graphql_url = stub.graphql_url();
let control_url = stub.control_url();
// Use token.expose() only for HTTP headers or private test connection files.
// Never print tokens, headers or connection file contents.
stub.shutdown().await?;
# Ok(())
# }
```

`StubConfig::new` generates distinct synthetic API/control tokens and binds
127.0.0.1:0. `bind` accepts loopback IPv4/IPv6 only. `address`, `graphql_url` and
`control_url` report the listener. `shutdown` drains requests; dropping Stub aborts
its task. Tokens have redacted Debug and no Display; `SyntheticToken::generate`
creates a new test token. There is no credential store or sign-in.

IssueFixture fields are identifier, title, description (text/null), state, updatedAt,
team (default `SYN`) and comments (default empty). Identifiers are unique `SYN-`
followed by digits. `new` supplies null description, state Todo and fixed time
2026-01-01T00:00:00Z. CommentFixture holds body, createdAt and optional author. An
omitted or null author emits a null GraphQL user, extending v1's fixtures for
authorless comments. All names and content are synthetic. Unknown fixture fields are
rejected.

StubConfig also holds teams and viewer. Defaults are team keys SYN and SYN2, IDs
SYN-team-SYN and SYN-team-SYN2, and viewer ID SYN-login. TeamFixture holds id, key
and states. WorkflowStateFixture holds id, name, stateType and numeric position.
`TeamFixture::new` supplies Todo/unstarted, SYN-active/started, SYN-done/completed
and SYN-canceled/canceled, plus higher-position completed/canceled states placed
earlier in the fixture list so consumers must select by position, not list order.
Issues must name a configured team/state. The library accepts custom fixtures; the
binary uses the default teams/viewer.

The binary takes a JSON fixture array and a new connection-file path:

```sh
CARGO_NET_OFFLINE=true cargo run --offline --release -- fixture.json target/connection.json
```

It creates the connection file exclusively, mode 0600 on Unix, with keys
interface_version (1), graphql_url, control_url, api_key and control_token. It prints
only the interface version and listener address. Ctrl-C drains the server; the
harness removes the connection file. Existing files are never overwritten. Tests make
their own temporary directories. No environment credential is read.

## GraphQL subset

POST JSON `{query, variables?, operationName?}` to `/graphql`. Authorization is the
raw synthetic API key, with no bearer prefix. Authentication occurs at HTTP receipt;
missing, wrong or rotated keys yield HTTP 401 and AUTHENTICATION_ERROR. Async-graphql
7.2.1 executes selection sets, variables, aliases, fragments and introspection.
Unsupported syntax/fields/inputs produce HTTP 200 with errors; malformed JSON is 400.
Axum 0.8.9 bounds bodies to 2 MiB; depth is 16 and complexity 1000.

| Root field | Arguments | Result |
| --- | --- | --- |
| issue | id | Issue |
| issues | first = 50, after | IssueConnection |
| team | id (canonical ID or exact key) | Team |
| viewer | none | User |
| issueCreate | input: teamId, title, optional description/stateId | success, issue |
| commentCreate | input: issueId, body | success, comment |
| issueUpdate | id, input: optional title/description/stateId | success, issue |

Issue has id, identifier, title, description, state, team, updatedAt and comments.
State has id, name, type and position. Team has id, key and states. User has id.
Comment has body, createdAt and user. Team.states and Issue.comments accept first
(default 50, maximum 250) and after, returning nodes and pageInfo. Comments sort
newest first. Their cursors and state cursors are decimal offsets. PageInfo has
hasNextPage, hasPreviousPage, startCursor and endCursor.

Issue IDs accept exact identifiers or canonical `stub:SYN-...`. Missing/inaccessible
issues give ENTITY_NOT_FOUND. Issues lists include only service-visible entries, sort
in ASCII identifier order, use identifier cursors, and accept first 1–250. They
return nodes, edges (node/cursor) and pageInfo, with no total count. Empty pages have
null cursors. A valid cursor need not identify an existing issue.

Create assigns the next global SYN number and makes the issue service-visible. It
uses the supplied team's stateId, or first unstarted state when omitted. Comment
writes as viewer; callers cannot choose its author. Update preserves omitted fields,
null clears description, null title preserves it, and stateId must belong to the
issue's team. Invalid state changes have no effect. Edits advance updatedAt using UTC
with a minimum 1 ms increment. Comments advance their time past prior comments. No
operation in the stand-in applies Conduit's filters or restricts closed states: those
are provider responsibilities, deliberately tested against an unrestricted API.

## Control endpoint v1

Controls use the separate raw control token in Authorization; wrong tokens yield 401.
Bodies reject unknown fields; successful POSTs return `{ok: true}` except barrier
controls. No response echoes tokens.

| Method/path under `/control/v1` | Body | Result |
| --- | --- | --- |
| GET count | none | api_requests |
| POST service-authorization | key, issues | ok |
| POST rotate-key | key | ok |
| POST barrier/arm | match: {field, identifier?}, timeout_ms | id, state |
| POST barrier/wait | id, timeout_ms | id, state |
| POST barrier/release | id, timeout_ms | id, state |

Service authorization requires the current synthetic API key and selects its visible
issue IDs (empty hides all); nonexistent valid IDs are allowed. It is separate from
Conduit's scope. Visibility is checked at resolver execution, after a barrier. Key
rotation requires a generated synthetic token different from control, retains the
visible set, and does not cancel already admitted calls. The count includes every
GraphQL POST before authentication/validation, including failures and held requests;
controls do not count. Start another object for a fresh count.

Barriers match issue, issues, team, issueUpdate, issueCreate, commentCreate or any.
The team matcher pauses team-state lookup before reading team data. Optional
identifier is exact SYN data, normalized from canonical issue IDs. Matchers for
issues or team cannot name an identifier. One validated matching resolver claims the
barrier before reading/changing data; later requests run normally. At most one
barrier is claimed per HTTP request. Arm over an active barrier yields 409. IDs
increase when rearmed. Timeout values are 1–60000 ms, otherwise 400. Wait timeout is
408 without canceling the barrier; unknown/replaced IDs are 404. Expired barriers
yield 409. An unreleased claimed barrier returns STUB_BARRIER_TIMEOUT without
mutation. Release may wait for arrival and is repeatable. Unreached barriers also
expire on schedule.

## Differences from the real API

This subset has no OAuth, remote service, web UI, persistence, retries, rate limits,
subscriptions, history, relations or sub-issues. IDs, default states, ordering,
permissions, cursor formats, nullability, error envelopes and mutation timestamps are
deterministic fixture choices. Team lookup accepts exact keys here; a live run must
verify that and every real schema shape before claiming live qualification. Only one
API key and one viewer are modeled. Controls, barriers and request counts have no
real-service equivalent. Custom authors come from fixtures only. Linear may have
richer or nullable data; these tests establish compatibility with this stand-in
alone. The stand-in neither implements nor proves controller repeat or access semantics.

Run commands one at a time, offline: `CARGO_NET_OFFLINE=true cargo fmt -- --check`,
`CARGO_NET_OFFLINE=true cargo clippy --offline --all-targets -- -D warnings`, and
`CARGO_NET_OFFLINE=true cargo test --offline --release`. Tests exercise actual
loopback HTTP and the binary's private connection-file interface without printing
synthetic tokens.
