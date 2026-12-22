# Machine provider kit

The standalone Rust crate `runtime_provider_kit` serves the four operations of
`machine-provider.v1` over MCP stdio. A host role starts the provider privately and
discovers the implementation-interface extension at revision `v0`. A caller must
also declare that revision on the call. Missing support returns -32021 before any
backend work. The provider object, configuration, revision and qualified operation
belong in request metadata. The object in the input is the workload.

## Optional Resource erasure

A backend may supply an exclusive private `erasure_directory` outside all workload
homes and implement `storage_generation` and `erase` (IFC-055). The generation
comes from the volume's first home-holding Instance, recorded by the backend.
Return `None` only for verified absence. The kit advertises `resourceErasure: v1`.
It compares the original run ledger, checks stop debt and presence, saves an intent
and returns the committed receipt on a matching repeat. After a lost reply and
reconciliation, a new invocation can obtain its own receipt for the same binding
after another check of current absence. The receipt marks `verifiedAbsence` when
the provider proved absence against the original intent. A matching repeat can
continue an open removal. The controller must reconcile an unknown before sending
a different invocation. The kit records that transfer before removal and refuses
superseded invocations before any other check. Return `ErasureOutcome::Failed` with
`partial_effect` for a definite failure, including refusals before any deletion. The kit
carries forward possible removal from an interrupted attempt and replays recorded failures.
A refusal while the ledger holds a receipt for the Resource reports `partialEffect: true`
and returns that receipt as `priorErasureReceipt`. A new
signed purge can finish the work. A new Instance can start only after a receipt and
a fresh check of absence. The failure archive remains available across that start.
Reserve an error for uncertain effects. Keep the directory with the run ledger across
restarts. The backend must verify ownership, generation, the absence of mounts and
runtime identity on the acting connection and keep those checks valid through removal. Stop alone
never authorizes removal. The default backend interface leaves erasure unavailable.

## Embedding

Supply a `RuntimeBackend`, a durable `StateStore`, a `gate::TlsGate` and `Options` to
`RuntimeServer::new`. Use `serve_stdio` for the role child or `serve_transport` for an
owned stream. Both perform shutdown on channel loss. The role owns the child independently
of its Instance table. This crate ships no Type, package archive or scheduler.

Each Instance call requires the admitted `runtimeIdentity`. The kit passes it to the
backend as `CallContext::runtime_identity` and saves it for recovery. On the connection
used for each effect, check that the runtime still has this identity (MCH-026). A
different runtime cannot confirm absence or receive a stop for the original Instance.

- `list-machines.v1` currently returns an empty inventory. The role supplies an admitted
  Machine to launch. Backend inventory is a separate recovery operation.
- `start-instance.v1` requires the Instance, object and Machine IDs. The declaration
  limits commands, registry types, transports and selectors. Selectors match the call's
  optional `facts`. The machine role sends no `facts` and selects the Machine by its ID, so
  only a selector with no hostname and no labels admits its calls; any other selector
  refuses them as an unsupported form (INST-003). A relative command additionally
  requires packaged-program support and a matching single or platform program and archive.
  Use `ArchiveDescriptor::verify` on the exact bytes before every unpack. The backend must
  confine extraction and links to its private root. The kit never fetches a URL.
- `inspect-instance.v1` observes only that target. It reports the provider as source,
  a timestamp for a known observation and a current route where available. An unknown
  observation keeps the last successful observation time in this process. A backend must
  implement `observe`. The provider ID and terminal facts for a stopped Instance are
  optional. The controller chooses the end cause.
- `stop-instance.v1` cancels that start, closes its gate and requests a whole-unit stop.
  An uncertain stop remains owed. A repeated confirmed stop succeeds. An ended ID cannot
  be started again, including after a reopen.

## Identity and recovery

Only the workload share reaches `deliver` on the attached channel. It contains `ca.crt`,
`jwks.json`, `controller-id` and `token`. The token names the object and is addressed to
the controller credential ID. The gate receives the expected object URI, controller ID,
public verification keys and its own TLS certificate and key. Neither share enters
`stage`. The provider must start the program only after private delivery. The production
gate requires credential validation. Test doubles can use synthetic files.

The transport hides private calls from request tracing. The kit clears the owned line
buffer and recipient strings on drop. This does not guarantee erasure of parser copies,
allocator pages, TLS library storage, kernel buffers or backend allocations. Never log
inputs, echo arbitrary runtime errors, or retain a launch message. Only fixed diagnostics from backend source can
enter failure text. The kit discards dynamic errors. A typed cause lets the role explain
the failure without retaining the provider's prose.

Persist intent before staging and before a stop. The durable key comprises provider,
Machine, object and Instance IDs. Configuration and Machine facts are transient. Each
object serializes changes to its slot. An atomic claim binds an Instance ID to one tuple
across all slots and keeps the Machine's original runtime identity. A conflicting call
cannot cancel work, use a gate, observe a unit or change a stop obligation (MCH-026).
Recovery refuses conflicting claims before attempting stops. An unmatched inspection
creates no cleanup work. A stop advances only the target's cancellation
counter. A gate or channel that ends always triggers cleanup for its own Instance.
Only the current generation can cancel the slot or take its gate.
A live incumbent keeps its original route and credentials. An uncertain incumbent or an
owed stop on that Machine excludes a fresh start. Other Machines may proceed.

A backend returns state and presence together from one scoped read in `observe()`.
The kit uses that snapshot for both inspection and incumbent checks. A disputed stop
uses `presence()`. If launch fails, report the cleanup result in `StartFailed.cleanup`.
Return `Cleanup::Absent` when nothing remains,
`Cleanup::Present` for a surviving unit (even if it has exited), and `Cleanup::Unknown`
when the check fails. Only the kit records the result. An exit alone cannot prove removal.

The server reads the full inventory only at startup. No old stream survives, so it stops
surviving units. An incomplete inventory prevents serving. A timer, subsequent calls and
shutdown reconcile each obligation separately. If a new obligation contradicts a confirmed
end, the kit checks that Instance's presence before deciding whether to stop it again. If a stop succeeded but
saving its result failed, the live server retries only the write. While that write is
pending, it cannot distinguish its original intent from a new obligation published by
another writer. A retry could clear that obligation without checking for a survivor.
Give the server exclusive ownership. Run `drain_owed_stops` only after the server has
exited and only from one supervisor at a time. Keep the ledger accessible
after provider retirement. Enforce the configured lifetime at the unit too.

## Shared TLS gate

`gate::TlsGate::new(gate::GateConfig::default())` implements the existing `Gate` interface.
Each `open` consumes one stdio `Channel` and binds a new port for that run. It serves the run's
PEM certificate and key from `identity` in memory, with TLS 1.3 and ALPN `http/1.1` only. The
certificate must have exactly one SAN, the expected object URI in the gate recipient. No client
certificate is requested. Missing or mismatched identity fails opening and drops the channel.
Nothing is logged or persisted by the gate.

The default bind IP and advertised host are both `127.0.0.1`. Set them separately for a routed
provider: the bind IP must be a specific interface, never `0.0.0.0` or `::`; the advertised host
is a bare DNS name or IP, with IPv6 bracketed in the resulting `https://<host>:<port>/mcp` URL.
A provider must still put its runtime and runs under separate OS principals (IFC-059).

Every POST, GET and DELETE requires the controller's ES256 bearer JWT: its `kid` selects a P-256
key in the run's JWKS, its `sub` equals the trimmed controller ID, its sole audience equals the
expected object URI, and its integer expiry is in the future. Critical JWT headers are refused.
A failed proof returns an empty 401 with `WWW-Authenticate: Bearer` before the channel is used.
Host, Origin, MCP protocol version and GET Accept are not checked.

`GateConfig` defaults to a 30-second keepalive idle time, 5-second interval and 3 probes;
`silent_cut_bound()` reports 45 seconds. Every accepted TCP socket gets these settings. Linux
also gets `TCP_USER_TIMEOUT` at that bound. macOS has no equivalent, so outstanding
unacknowledged data can exceed this bound there; the TCP keepalive bound applies when probes
can run. A silent packet-drop test needs privileged network controls and is not part of these
tests. The configuration requires positive whole seconds and positive counts.

One session is live at a time. Each initialize assigns a fresh random 256-bit session ID and
ends the previous session, including its GET stream. The gate forwards the first initialize
to the run. Later sessions receive the server's result under their own request ID, waiting
if the server is still answering the first. The gate keeps that result even if the HTTP
response is cut. If the server answers with an error, the next initialize is forwarded to it.
The gate forwards the first `notifications/initialized` after a successful initialize and
answers later ones with an empty 202. Session IDs are required on later messages. DELETE
ends the session and cancels its open requests, leaving the channel alive.

The gate sends each forwarded POST as one stdio line, preserving its bytes when it can use
the original request ID. Notifications and client responses return empty 202s. Requests
receive the matching response in one SSE event if Accept allows
`text/event-stream`, otherwise as JSON. Only messages with a `method` enter GET, including
server requests whose IDs equal controller request IDs. Unmatched responses are discarded. A lost
response connection, DELETE, session replacement or close writes `notifications/cancelled` for
pending requests sent to stdio, except initialize. Client and gate cancellation notifications
use the request ID sent to the run. An explicit client cancellation keeps a dispatched POST
open until the run replies or the session ends. If the request is still waiting to be sent,
the gate answers with a cancellation error without sending the request. `close` waits for
the listener, connections and channel to close and is idempotent. `ended` also resolves on
channel EOF/error. A stalled channel gets at most one second to drain queued cancellations
at shutdown, then its writer is dropped.

The following are kit choices and limits of this bridge, rather than additions to the language:

- The GET buffer defaults to 256 messages, and an active GET has the same queue capacity. Overflow
  ends the session and cancels pending requests, leaving the channel alive. Without a session,
  the gate discards run-originated messages except the response to an in-flight initialize.
  A new GET replaces the old one. There is no GET replay.
- The message limit defaults to 8 MiB per POST or line read from stdio. Oversize POSTs return empty 413s;
  malformed, oversized or unfinished stdio messages close the gate. CRLF stdio delimiters are
  accepted. POSTs must be single-line JSON-RPC objects; malformed objects, batches, raw CR/LF
  and null request IDs return empty 400s, rather than being rewritten for stdio.
- Active duplicate IDs and IDs cancelled earlier in the same session return empty 409s.
  A later session may reuse an ID. The gate gives a request a distinct stdio ID when an old
  reply could still come for its original ID, then restores the original ID in the response.
  This also protects against late replies to a cut initialize. The gate discards replies
  after their POSTs have ended, except the initial server response used to finish initialization.
  Once the gate receives a reply, the stdio ID is available for reuse.
- GET carries no SSE event IDs, resumption, replay or `Last-Event-ID` handling. The bridge does
  not implement `Mcp-Param`, protocol-version negotiation, task-specific behavior or heartbeat
  events. The server selects the initialization result, including the negotiated version and
  capabilities. The gate inspects JSON envelope fields for framing and correlation and
  keeps the raw initialization reply for later sessions. ID substitution changes only
  the bytes of the ID value.
- Content-Type and JSON Accept negotiation are not enforced; POST Accept only selects SSE or
  JSON. Other methods return empty 405s, and other paths or query strings return empty 404s.
  A refusal carries no JSON-RPC body, since the controller bridge would forward one.

## Schema copies and checks

[src/schemas.json](src/schemas.json) contains the input, output and destruction declarations
for every required operation and only the Schema definitions they reach. The drift test
derives membership from the core capability. Each qualified reference becomes
`#/$defs/name` and a definition's local `#/$defs/member` becomes `#/$defs/name/$defs/member`. Tool schemas attach
the complete shared `$defs` map, so both input and output schemas stand alone and resolution
never fetches anything from the network. Identity filenames are read from this copy, rather
than repeated as Rust literals. Assigned protocol/environment names appear in one Rust module.

The drift test independently reads the operation contracts, walks all reached definitions and
performs that same reference rebasing, then compares the complete copies. It also checks the
assigned names and identity filenames against `spec/names.yaml`. In a standalone copy with no
sibling specification it skips that repository-only comparison; compilation and runtime schema
validation never read the specification. Inside this repository, any schema change fails the
test until its copy is deliberately updated.

Run from this directory:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --release
```

The tests use an rmcp client, a fake backend/gate and a file-backed fake store with durable
writes. They cover lifecycle races, provider transport loss, startup orphans, restart recovery,
external draining, schema drift and synthetic sensitive markers in answers, records and
trace-level server logs. The gate tests additionally use test-time authorities, signed ES256 tokens and real loopback
TLS clients that check the certificate chain and SPIFFE URI. They cover authentication, sessions,
byte preservation, GET buffering, connection resets, cancellation, keepalive socket readback and
shutdown. They make no claim to remote-machine or OS-isolation qualification.

Regression tests also pause a run's initial ledger read until a later stop succeeds, lose the
provider transport with ledger reads failing, stop active and pending runs with unreadable
ledgers, drain obligations written during read failures, and change machine labels between calls.
