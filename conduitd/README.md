# The controller

Not binding. The specification in [spec/](../spec/README.md) alone binds, and this code follows
it: where the two differ, the code is wrong, or the difference is a finding of the first build.

This is the codebase of the first build, as [ruling 46](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-46/README.md)
shaped it: one Cargo workspace in Rust holding the pure core (A38),
in which every decision cites a promise, and the shell that makes it runnable, the first
slice of the reference controller (A50). [The first build](https://github.com/shrav-k/conduit/blob/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/docs/implementation/FIRST_BUILD.md)
pre-registers its increments and what each must show, and the
[roadmap](https://github.com/shrav-k/conduit/blob/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/ROADMAP.md#the-order-of-the-work) says where it stands. Each increment logs what it
finds in the [open log](https://github.com/shrav-k/conduit/blob/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/docs/implementation/first-build/log-increment-4.md).

It holds the strict loader of increment 1 (A43), in [crates/loader](crates/loader), whose
package is `conduit-loader`; the pure `conduit-controller` in [crates/controller](crates/controller); and the
`conduit-conformance` runner in [crates/conformance](crates/conformance);
the `conduitd` library with its `conduit` and `conduitd` programs in [crates/conduitd](crates/conduitd);
and the `conduit-store-sqlite` crate in [crates/store-sqlite](crates/store-sqlite), which keeps
the controller's store when `conduitd.yaml` says `store: sqlite`.

Where the controller stands is generated, not narrated: [STANDING.md](https://github.com/shrav-k/conduit/blob/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/engine/STANDING.md) gives each
promise's standing, [CONFORMANCE.md](https://github.com/shrav-k/conduit/blob/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/engine/CONFORMANCE.md) each choice and limit, and the
[roadmap](https://github.com/shrav-k/conduit/blob/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/ROADMAP.md) the work still to do. The sections below describe the code; they do not
claim whole-language conformance.

## Mac client keys

For local HTTP authentication the Mac request provider creates a separate non-extractable
P-256 request key in the user's login Keychain. Its class is `software`. The access
list initially names the creating program. A different program running as the same
user needs consent in a macOS dialog. The user can grant or deny that use. Each
ad hoc rebuild needs one re-approval. For the rebuilt client, enter the
**login keychain password** when macOS asks and choose **Always Allow**.
Keep the original access-list entry. The provider refuses if that entry is
missing or all applications are trusted. macOS checks the calling code.
This uses the deprecated file-based Keychain APIs under D-73.

Any process running as the same user can start the admitted client itself and
make requests through it without a per-request dialog. Acts requiring confirmation
still need the separate confirmer.

The unpublished [conduit-client crate](crates/client/README.md) binds one explicitly selected
Interface and client to a private socket. Use `Credential::load` with the expected
selection, then `Client::new`. The transport checks the socket, peer user and installation
before requesting proof. It signs the exact request with the selected provider off the
async worker. An unavailable provider, refused consent or a changed binding stops the
call. The controller independently checks admission, program identity, nonce and access.

For a new client use `Reservation::redeem` with its invitation and pinned installation.
Only after redemption does `prove_client` create a request key for the reserved client ID.
For a confirmer use `prove_confirmer` and submit its proof. Compare the pending reference
and public point before the separate signed admission or enrollment (CLT-010).
Save public admission metadata with `Credential::save` in an owner-only directory.

Prepare an operation with its local route. For example, `ListClients` takes a named
Interface and returns a `ClientList`. Use `Descriptor::core` for other bundled exports
and `Descriptor::new` for resolved package schemas. Save the generated correlation
and any idempotency key before `Client::call` consumes the request. After a lost
operation reply, use `Client::lookup` with a saved reference. An inconclusive lookup
leaves the effect uncertain. Never repeat an effect to find out.

Use `Client::challenge` to retain a final request through review. Pass the selected
signer and enrolled key ID to the blocking `Pending::review` step. The signer checks
the class in the enrollment binding. Keep the full display visible. Submit the
signed answer once. Only an acknowledged approval releases the original call for
a single send. The controller decides whether it can still run. Keep private values,
matching numbers, answers and process tokens out of logs.

Pass the accepted `Task<T>` to `Client::task` to check the result against the original
operation. Use `Action::Get` for input or `Action::Takeover` to continue with fresh
state. Submit input through the client that received it. Dropping a wait leaves
the task running. Use `Client::cancel` for reviewed cancellation and retain the
actual terminal outcome. The private reads and signed replacements follow the
[client API](#client-api) below.

For confirmation on Apple silicon with macOS 26 or later, the client pins
[`signer-mac`](../packages/signer-mac/README.md) 0.2.0 and `confirmer-signer.v1`.
It checks the executable digest and the suspended process's CodeDirectory hash before
writing to a private pipe. Swift alone manages the opaque Secure Enclave representation
in `slots/`. Rust keeps public metadata and binds a candidate once the protected
enrollment receipt matches. Possession alone leaves it pending. The controller decides
authority and key class. Without independent attestation the claim is `hardware-claimed`.

The client passes the original challenge bytes to the signer, shows the Interface,
controller prompt, destruction mark, required key class and exact expiry, and checks
for cancellation or changes in client and key status. Rust verifies each signature over the original canonical
`enroll-v1`, `answer-v1` or [`console-v1`](#console-signatures) bytes. The controller
must recheck the act and consume the challenge once. Keep the process token and
match number with the requester.

A program running as the same user could read the opaque file and choose its own
prompt text. Checking the signer's identity cannot authenticate the caller or the
display to the signer (D-73). The CLI and controller still need to join these interfaces.
Automated tests use synthetic signatures. Only the owner can check Keychain consent and
fresh Touch ID and login password prompts on a disposable installation.

## Client API

These are the reference build's **wire defaults** for the
[client API](../spec/interface/client-api.yaml) and
[continuations](../spec/interface/tasks.yaml). The [shared test vectors](vectors/client/)
use synthetic values and a fixed clock.

On macOS the controller serves active installations on the private Unix socket.
A connection alone cannot establish an Interface. The Instance listener stays
separate. The older unsigned setup and local token instructions below cannot
bootstrap this service. Until the console commands use the signer, founding and
recovery stop under CNF-002 and CNF-008. Client commands require
`--client REF` and custody of the client signing key. Until the signer is available,
they stop under IFC-061 without sending. A process running as the same operating system user
can still reach files readable by that user outside Conduit's managed paths.

### One request

After the private socket and peer checks (IFC-061), send HTTP POST. An operation uses
`/operations/{name}` with the versioned export name, its JSON input object and the local
Conduit name in `Conduit-Route`. A private exchange uses `/client/{exchange}`. Send
`application/json`. An admitted call carries `Conduit-Client` and `Conduit-Interface`.
Check the echoed Interface before accepting a result. The connection confers no rights.
Each effect and disclosure depends on current authority.

For the first nonce, send the intended method and path with no proof and zero body
bytes. The 401 dispatches nothing. The challenge has this exact form, with quoted
values and a single space after each comma.

```http
WWW-Authenticate: Conduit controller="installation", nonce="12345678901234567890123456789012", expires="2030-01-01T00:01:00Z"
```

Check `controller` against the selected installation. The nonce is 16 to 512 ID-safe
characters (ASCII letters, digits, hyphen and underscore). `expires` is an RFC 3339
timestamp of at most 40 characters. Copy both verbatim. Each later response, including
a success, carries a fresh challenge in the same field. Several nonces can be outstanding
on one connection. Each is single-use on that connection and valid strictly before its
expiry (60 seconds by default). If it expires before sending, obtain another. After an
uncertain send, use lookup.

Use IFC-065's unpadded base64url of canonical JSON for Conduit fields except bare
`Conduit-Reason` and `Conduit-Outcome`. Sign the exact encoded values under lowercase
names, including correlation and, when applicable, IFC-049's object-valued
`Conduit-Client-Capabilities` and `Conduit-Sign-In-Login`. Hash the original body bytes.
`Authorization` contains `Conduit ` followed by the encoded IFC-066 envelope. Send the
proved call once. A nonce request carries no confidential input.

### Joining and confirming

Under CLT-010 a client join reserves an ID before request key creation. Each join in
[joins.json](vectors/client/joins.json) uses two POSTs to `/client/join` for first
contact. A reservation alone grants no access.

1. Send `{invitation, purpose, subject, kind}`. Use `enroll-client` for the
   request key. One root admission can also enroll its hardware confirmer.
   `subject` is the Interface ID
   and `kind` is `device-p256`. Check the returned `{controller, purpose, subject, kind,
   nonce, expires}`. Only the `enroll-client` response also has `clientId`. That
   exchange atomically redeems the invitation and reserves the ID, binding the
   nonce to the reservation. An abandoned ID stays unused.
2. Send `{proof}`. The proof is the seven IFC-071 fields plus `signature`. Sign the
   six common response fields and `publicKey` under `enroll-v1`. The public point is
   uncompressed X9.63 in unpadded base64url. For a confirmer the request may also
   carry `custody` (`software` or `hardware`) and `attestation` (unpadded base64url
   bytes). Bind them to the verified proof. A claim alone cannot establish verified
   hardware (CNF-004). The result is `{join}`, the pending ID for comparison and
   separate signed admission.

   To attach the hardware key to a root client, send `confirmer` alongside
   `proof` in step 2. Its value holds a second `proof`, `custody` set to
   `hardware` and any `attestation`. Use the same challenge with purpose
   `enroll-confirmer` and the distinct signing point. Compare both public
   keys on the protected read. Root signs both bindings together with a
   hardware key. After admission this client can confirm any act root can.
   There is no second invitation.

For an operation send `{operation, route, inputs}` to `/client/challenge`. Use the
versioned export name and local route. For a private call send `exchange` alongside the
exact final body members. Send the final `Conduit-Idempotency-Key` **header** on the
challenge when applicable. Keep it out of the body. Carry applicable login selection
and capabilities on both calls. Correlation belongs on the original operation.

[confirmation.json](vectors/client/confirmation.json) walks through one removal.
The closed result is `{challenge, requestToken, matchNumber}`. Keep the two strings
with the asking process, including leading zeros in the match number. Pass the raw
`challenge` JSON bytes to the signer unchanged. Its members are `challengeId`,
`actHash`, `requester` (client ID), `expires`, `nonce`, `promptRef`, `prompt`,
`destroysData` (boolean) and `requiredKeyClass` (`any` or `hardware`). Show the
acting Interface, complete controller prompt, both terms and exact expiry.

POST the IFC-069 answer fields and `signature` as one object to `/client/answer`.
The result `{"acknowledged":true}` acknowledges the signed decision alone.
Denial ends the challenge. After approval only the asking process can submit the
unchanged call with both `Conduit-Challenge-Id` and `Conduit-Request-Token`. The
controller rechecks the terms, prompt and authority strictly before expiry and
serializes one spend with the effect or durable dispatch (CNF-016).

### Tasks and lost replies

For `/client/task` send `{taskId, action}` with the additions below. The task belongs
to its initiating Interface. Every request and delivery rechecks the original grant.
The [task examples](vectors/client/tasks.json) show a sibling continuing with its own
state. A dropped reader detaches.

| Action | Request and reply |
| --- | --- |
| `get` | Read state. Only `takeover: true` supersedes all earlier input states and voids unspent approvals. On input, return private `input` and a fresh opaque `requestState` string for this client. |
| `wait` | Wait for input or completion. On an input signal, use `get` for the prompt and state. |
| `listen` | Return one state change as JSON. Use `get` for input. |
| `detach` | Return only `taskId` while work continues. |
| `input` | Add `requestState` and private `response`. A properly bound submission consumes its state even on rejection. Get fresh state to correct it. Acceptance voids competing states. |
| `cancel` | Request cancellation. Completion can win the race. Preserve the actual outcome under OPS-027. |

An initial 202 has `taskId`. Pending task replies use 202 with `taskId` and `state`
(`pending` or `input`), except the ID-only detach receipt. Neither final header is
present. For URL input, `input` holds `{message, url}`. Login metadata travels only
in `Conduit-Sign-In-Login` (IFC-049). The response has `action` (`accept`, `decline`
or `cancel`). Only acceptance can carry a requested private `signInReturn` with
`{value, via}` under PND-013 or a separate typed step's `value` under PND-014.
In the device URL example, consent allows polling only (IFC-049). It needs client
proof and fresh input state without a second confirmation. Tool questions use
the inbox. For signed input or effective cancellation, challenge the exact task
body with `exchange: task`, then send the body without `exchange` with the two
final headers. Never hand over another client's proof or input.

Terminal success returns 200 with `{taskId, state, result}`, state `ended` and
IFC-080's retained result shape. Terminal failed or unknown returns 502 with
`taskId` and `state` (`ended`) on the problem. A continuation refusal or conflict
says nothing about completion. Used, superseded or expired state gives 409 after
authorization. A mismatched state gives 400. If required confirmation is missing
or invalid, CNF-001 takes precedence over either state error (OPS-023).

Save the decoded `Conduit-Correlation` string before sending. For a lost reply send
`{correlation}` or `{target, idempotencyKey}` to `/client/lookup` (IFC-080). Use the
original target ID for `target`. A successful lookup returns `invocation`, `attempt`,
`authority`, `taskId` if assigned and `result` only when ended. The nested outcome
describes the earlier invocation. Lookup neither dispatches nor takes over.

### Private reads and replacement

[exchanges.json](vectors/client/exchanges.json) gives request and result bodies.
Apply `Cache-Control: no-store` and check each release against current rights. Cut
open responses and discard queued content on loss of access (REC-008).

- **Inbox.** Send `{}` to `/client/inbox` for all eligible `actions`, including those
  outside a Fleet. Send `{action}` for IFC-079 detail and allowed answers. Inspection
  alone gives limited delay status. Protected items stay on the evidence read.
- **Evidence (DL22).** Send `{action}` or `{enrollment}` to `/client/evidence`. An
  optional `issuanceId` selects one issuance. Otherwise return all permitted items,
  filtering each independently. Each entry in `items` wraps an `item` of
  `evidence-item.v1` and a boolean `current`. Include `issuanceId` for an issued
  code. Replaced, answered, void, expired and spent items have `current: false`.
  For a code, keep the pinned declaration reference in `item.where` and resolve
  `verificationPage` from that declaration for the authorized private reader only.
  Root and the initiating Interface for that issuance can read it. Only active root
  clients may read enrollment evidence. A spent device proof is a `fact` whose
  value contains the original `challenge` and signed `proof`. Never return a spent
  invitation. Reading an item grants no right to continue the task.
- **Client invitations.** An active client requests `invite-client.v1` on its own
  Interface through `management`. Root signs the issuance. The lifetime runs from
  the challenge, with a default of 300 seconds and a range of 1 through 600.
  Only the requesting client can exchange `{invitationId}` at `/client/evidence`
  for `{invitation}` once. A lost code requires a fresh signed issue, which also
  voids any reservation or pending join from the previous invitation. After both
  join exchanges, root reads `{enrollment}` with the join ID to compare the
  device fingerprint privately before signing admission separately (CLT-013).
- **Secrets.** Send `{secretRef}` to `/client/secret-read` for one private `{value}`
  string result. For `/client/secret-write` add the replacement string `value`.
  Use a named `secret-reference.v1`. Every read and write needs a fresh root
  confirmation. A write binds its bytes in memory only (CNF-014) and requires
  hardware. Its receipt has `message` explaining the irreversible replacement and
  `instances`, an array of IDs still holding the old value until each Instance ends.
  Never replay private values.

### Export and records (DL8)

POST `{scope}` to `/client/export`. Use `filtered` for the records and fields the
Interface can inspect. Only an active root client can request `full`, including
records naming only removed objects. Both views withhold REC-008's protected data.
Record the read without copying the records into its audit entry.

Each bounded page has `records` (CloudEvents in `record.v1` form, in source order),
`gaps` and `complete`. If `next` is present, pass that opaque string as `after`
with the same scope to continue through the original cut. Recheck disclosure on
each page. Only a last page with no known gap across the export has `complete: true`.
Each visible gap names `source`, `ids` and `cause`, for example `unreadable`.
Do not reveal hidden positions or counts. An unreadable known record or a recorded
loss is detectable. Undetected outside deletion or alteration has no marker (REC-006).

Alongside the existing `data.client` pair of ID and name, these `record.v1` data
members apply where the corresponding fact exists (REC-002, CNF-017).

| Fact | Members |
| --- | --- |
| Request and effect | `interface`, `requester` (original client ID), `subjectIds`, `revisions` keyed by ID, positive `attempt`, `decision` (`approve` or `deny`), `effect` |
| Approval | `approvalMode` (`one-click`, `signature`, `initialization`, `recovery` or `test`), `approver` (Interface ID), `keyId`, `keyKind`, `keyStatus`, `keyClass` |
| Verification | `verificationStep`, `channel`, `peerCheck` with `owner` (boolean) and `program` (check method), `transactionId` for a console ceremony |
| Links | `actionId`, `actionRevision`, `proposalId`, `proposalRevision`, `approvalId`, `approvalRevision` |

On a task continuation, `requester` remains the client that began the task and
`client` identifies the client that continued it. Console records identify the
transaction and signer without inventing a client. Keep protected evidence separate.

### Fleet history and follow (DL8)

POST to `/client/history` on the private socket. Set `fleet` to one immutable Fleet ID.
The local default for a change with no Fleet is a separate controller journal selected
by `"fleet": null`. Each scope has its own publication order. A Machine shared by two
Fleets has the same event ID at two independent positions. A late record keeps its
original source and time. Never sort a page by observation time.

Use an optional `filter` array of one or more event kinds. Reordering or repeating
kinds has no effect. Omit the filter to read all kinds. `limit` defaults to 100 and
accepts 1 through 100. Pages fit in 256 KiB. Results contain `events` oldest first,
an opaque `through` cursor and `more` for remaining visible changes.

* Start without a cursor. Save the recent page and its `through` together. If the page
  has `older`, send it with the same Fleet and filter for the preceding page. The
  returned `through` stays at the original cut. Keep the live checkpoint unchanged.
* Supply `after` instead to read strictly later changes. Continue while `more` is true.
  With `after`, `wait` is an integer number of seconds from 0 (default) to 30.
  An empty result can still advance the cursor.
* To follow over HTTP/2 use one connection for the challenge and one proved POST to
  `/client/stream`. Use authority `localhost` and the same Fleet and filter. Send
  the committed cursor in both `Last-Event-ID` and body `cursor`. The 200 response
  is `text/event-stream`. Each frame ends with a blank line. Its `id` is the next
  cursor and its JSON `data` adds `prev` to the event. A five-second idle bookmark
  has only `kind` (`bookmark`) and `prev`. Comments advance nothing.

Each event has `eventId`, `kind` and `change`. These references tell a reader what to
refresh. A private detail, task result or confirmation requires its own authorized read.

| Kind | Members of `change` |
| --- | --- |
| `record` | `record` (ID), `source`, `time` |
| `machine-status` | `machine` (ID), `source`, `time` |
| `instance-state` | `object` (ID for inspection), `instance` (immutable Instance ID), `state` (INST-013) |
| `pending-added`, `pending-answered` | `action` (ID) |
| `turn-started`, `turn-ended` | `agent`, `invocation`, `attempt`, `time`. The end includes `state` and, when authorized, `output` with the invocation and attempt for a task read. |

An Agent's Instance changes appear in its owning Fleet. A Resource's appear in
the controller journal. Each new Instance starts with its own ID. A change to
the state shown by inspection produces one `instance-state` event. A record of
the same change has its own `record` event. Settling a stop after an end leaves
the terminal state intact.

The controller writes the journal with the change in the same store transaction.
It retains entries until root purges records. In each affected journal it trims the
prefix through the last removed reference, including a late record. Fresh pages report
a missing prefix as `gap.missing` equal to `prefix`. Backup copies may retain purged
data until rotation. Final output remains subject to the seven-day and 64 MiB limits
and the original dispatch grant. Expired output gives `gap.missing` equal to `output`
on the change. The feed carries no partial turn text or protected evidence. Feed read
audits remain available through export and stay out of the live sequence.

The cursor authenticates the controller, Fleet, journal generation, filter, position
and event identity at that position. It conveys no authority. IFC-076 lets a sibling
client or another authorized Interface resume under its own current rights. The
controller checks the presenter and current visibility before opening the cursor
and again at each write. An incompatible scope, direction or filter
gives 409, malformed input gives 400 and a lost position gives 503 with `gap`
(IFC-076). The gap names the interval from `after-cursor` to `retained-boundary`
without positions or counts. After stream headers, a gap frame has `event: gap` and
JSON `data` with `ruleId`, `detail` and `gap`, then the stream ends. Start a fresh
history read and preserve the missing interval. Freeze cuts delivery. Resume only
after explicit thaw and fresh authentication. A disconnected reader leaves work running.

The shared Rust client uses `Client::history` and `feed::Reader`. Implement
`Checkpoint::commit` as one transaction over unseen event IDs, their fingerprints,
the applied changes and the cursor. Call `take_over` before switching routes. The
`feed-http2` feature enables SSE. The fallback is long polling from committed
progress. A reader discards a partial frame and stops on a broken link, unknown kind
or conflicting duplicate. Catch up from the last commit. Frames fit in 64 KiB. The
server pulls a frame on demand, cuts blocked writes after 30 seconds and limits each
client to four concurrent readers. It rechecks at most four pending frames per write
until the transport consumes and flushes their bytes. HTTP/3 awaits a network route.

After 1,024 events, excluding bookmarks, the stream sends `event: end` with JSON
`data` containing `ruleId` (`IFC-075`), `detail` and `cursor`. This frame has no
`id`. Its cursor must match the last committed link. Resume with `after` or open
a new stream from that cursor. If the next event exceeds 64 KiB but fits on a
page, the end directs the reader to history from the same position.

If the next visible event exceeds the page limit, history, long polling and
stream opening return 503 under IFC-076. An open stream sends `event: gap` and
ends. The event remains retained. In either response, `gap.missing` is `event`
and `gap.cursor` resumes just after that event. The Rust reader returns this
cursor in `End::Gap` and leaves the last checkpoint intact. Record the gap
before resuming with `after`. For recent and older pages, use `gap.older`
to continue backfill while keeping the original cut.

On MCP 2026-07-28 an Agent requests `conduit://journal/{fleet}/{local}` in
`resourceSubscriptions` on `subscriptions/listen`. Check the acknowledged subset.
Read `{local}.history.v1` immediately, on hints, periodically and after reconnect.
After hints covering 1,024 events, the final `subscriptions/listen` result carries
the Conduit-prefixed `end` in `_meta` with `ruleId` (`IFC-078`), `detail` and the
hint `cursor`. Hints never commit events. Resubscribe and read history from your
own committed cursor, even when the hint cursor is farther ahead.
Poll on older revisions or if the subscription was omitted. The adapter accepts one
authorized journal per subscription and keeps tool-list changes independent. This
requires a published core `history.v1` grant on that Fleet. The bundled core still
lacks this operation, so the adapter currently works only with a fixture contract.
Membership and Hook events await their producers.

### Problems

[problems.json](vectors/client/problems.json) uses RFC 9457 `application/problem+json`.
The `type` is the URI reference `/problems/` followed by the bare header value.
Clients compare the unresolved string.
The body has `title`, matching integer `status`, safe `detail` and one `diagnostic`
in `diagnostic.v1` form. A refusal carries `diagnostic.properties.refusal` under
ACC-056. No error carries outputs. Preserve IFC-025's invocation and restriction
fields where applicable. Over HTTP, `refusal.named.tool` echoes the request path
and `refusal.named.conduit` echoes the decoded `Conduit-Route` value when supplied. For a
private route, `refusal.operation` is its path.

| HTTP | Header | Value | Title |
| --- | --- | --- | --- |
| 400 | Conduit-Reason | invalid | Invalid request |
| 401 or 403 | Conduit-Reason | refused | Request refused |
| 409 | Conduit-Reason | conflict | Request conflict |
| 503 | Conduit-Reason | unavailable | Service unavailable |
| 502 | Conduit-Outcome | failed | Operation failed |
| 502 | Conduit-Outcome | unknown | Outcome unknown |

Missing proof, frozen admission and paused admission give 401 under IFC-032,
CLT-004 and CNF-006 respectively. Unreadable authority gives 503 under ACC-037.
For PROTO-007 exhaustion, `Retry-After` gives whole seconds and
`diagnostic.properties.rate` gives `conduit` (local name), qualified `operation`,
`window` with `calls` and `per`, and `reset` as an RFC 3339 timestamp.

### Reproducing the examples

- [nonces.json](vectors/client/nonces.json) pairs the probe and a later response.
  [requests.json](vectors/client/requests.json) gives the exact UTF-8 body string,
  signed header map and full Authorization field value. Each `signed` filename
  identifies the canonical IFC-069 JSON array. Exclude the file's final
  line feed. `sha256` covers those bytes. `bodyHash` covers the body alone.
- [keys.json](vectors/client/keys.json) holds only public points and signature
  examples. In test code derive each P-256 scalar from the big-endian SHA-256
  digest of the UTF-8 label `conduit/client/test/request` or
  `conduit/client/test/confirmer`, without a line feed. Use RFC 6979 ECDSA with
  SHA-256 once and unpadded base64url DER. Both S forms verify. The stored
  signatures use RFC 6979 output without low-S normalization. Among the positive
  socket examples, the `operation` and `capabilities` requests, `enroll-client`
  proof and answer are high-S. Reject a redundant DER sign byte and a compressed point.
- In [joins.json](vectors/client/joins.json), `redeem` labels the first step for
  both purposes. Each `negatives` entry independently replaces the client's
  `prove` request. For `compressed-point`, substitute the compressed `publicKey` in
  the enrollment payload before signing with the request test key. For `wrong-key`,
  sign the unchanged client payload with the confirmer test key.
- [request-negative.json](vectors/client/request-negative.json) supplies whole
  requests, nonce preconditions and expected diagnostics. The reused nonce also
  fails with the other valid S form. The unknown field, duplicate member and lossy
  number cases have valid request signatures.
- [act.json](vectors/client/act.json) is the resolved `act-v1` input to `actHash`.
  [answer.json](vectors/client/answer.json) is the corresponding `answer-v1`
  input. [enroll-client.json](vectors/client/enroll-client.json) and
  [enroll.json](vectors/client/enroll.json) cover the two possession purposes.
  The device-code example's declaration digest is SHA-256 of the UTF-8 text
  `synthetic login declaration` without a line feed.
  Exchanges showing only bodies or selected headers assume the normal transport
  fields above. Examples are independent unless linked by name or ID. The Interface
  named `root` has ID `interface-0001`. The route `management` reaches Resource
  `resource-0001`. The lookup of `task-report` precedes the `wait-ended` reply.

### Console signatures

[console.json](vectors/client/console.json) follows a separate synthetic installation
through initialization and recovery. Display the complete resolved `terms`. Hash the
RFC 8785 bytes of that object alone for `termsHash`. Each `signed` file gives the
exact `["console-v1", payload]` bytes before its final line feed. Its `sha256` and
signature cover those bytes under IFC-069 and IFC-071. Rebuild the terms at commit
and require the same transaction, key and unexpired challenge. No socket exchange
accepts a console signature.

- [Founding](vectors/client/console-founding.json) binds the first key, client,
  code generation and first-start objects and grants (CNF-002). The example
  includes the IFC-064 additions to the management template in row order, then
  both FST-002 guest operations. It describes the grant at the client API switch.
- [Recovery](vectors/client/console-recovery.json) binds the replacement key,
  next generation, client freezes, key revocations for loss and invalidation of
  unfinished approvals (CNF-008). It requires no approving client.
- [Recovery admission](vectors/client/console-recovery-admission.json) uses the
  same recovery transaction ID and replacement key. Admitting the compared
  client requires this separate signature with its own nonce.

For these tests only, append a label to `conduit/client/test/console/` and hash
the UTF-8 text once with SHA-256. Use the digest as a big-endian scalar for
`founding-signer`, `founding-client`, `recovery-signer` or `recovery-client`.
Use the first 16 bytes of the `trust-domain` digest and the first 20 bytes of
each `founding-program` or `recovery-program` digest as lowercase hex. For each
nonce use the unpadded base64url digest of the transaction name followed by
`-nonce` under the same prefix. Founding and recovery use high-S signatures.
All custody and program facts are simulated. The examples use no real recovery
codes and enable no production signer.

## The core's boundary

This describes the current code, including the retirement and install workflows added after
increment 2. The API is [`conduit_controller::step`](crates/controller/src/lib.rs):
`step(&State, Input, &Context) -> Result<Transition, String>`. No filesystem, clock, network,
process or ambient allocation runs inside it. Unsupported paths and malformed embedding
facts are errors, not invented Conduit reasons. Consult [CONFORMANCE.md](https://github.com/shrav-k/conduit/blob/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/engine/CONFORMANCE.md) for
remaining implementation limits before exposing a management operation.

`cargo clippy` enforces this boundary. The core's [clippy.toml](crates/controller/clippy.toml) names the
functions, types and macros through which code reaches a file, the environment, a process, the
network, a thread, a clock or the terminal, or depends on a random seed; Clippy applies it to
`conduit-controller` alone, and the core's `lib.rs` forbids allowing those lints. It forbids unsafe code
too, so that no foreign function can be declared. The list names entry points only: input or output
inside a dependency's function that it does not name, a new dependency of the core, a module
under `std::os`, and the files the core embeds when it is built are left to review.

`State` holds started, objects, records, allocated_ids, tombstones, pending_actions, sign_in_holds, bound_targets,
record_gaps, invocations, installed_packages and preinstalled_snapshots. The invocation index includes held
contexts, setup/retirement progress and retained replies; records alone cannot reconstruct it.
`Context` supplies builtin, core_package, meta_prefix, templates, record_source and core_environment
from the names file and core documents. `Evidence` supplies time, ids, revisions and suffixes;
allocation exhaustion/invalidity fails the embedding input.

### Inputs

The kebab-case tagged variants of `Input` are:

| Input | Values besides kind | Purpose |
| --- | --- | --- |
| first-start | evidence, machine, trustDomain | Bootstrap once and refresh the controller Machine's observations on repeat |
| resolve-project | snapshots, builtin, project | Resolve documents without registration/effects |
| register-project | snapshots, builtin, project, evidence, request | Resolve and register atomically |
| install-archive | archive, snapshots, builtin | Pure byte/hash/archive admission |
| invoke | evidence, request, key?, archive? | Current-authority invocation, including supported controller workflows |
| complete | evidence, invocation, attempt, completion | Settle the identified dispatch attempt |
| cancel | evidence, invocation, confirmation? | Trusted cancellation and optional implementation confirmation |
| setup-report | evidence, invocation, report | Resume outstanding setup or retirement phase |
| recover | evidence | End interrupted work unknown without implicit replay |
| builtin-run-stopped | evidence, object | Record an observed built-in process exit and stopped state |
| expire-outputs | invocation | Explicit retention boundary, preserving invocation state |
| access | evidence, request | Access-only verdict, no invocation; a permit cannot outlive a state change |
| list-tools | identity | Current consumer-private tool list |
| tool-definition | consumer, conduit, operation | Standalone tool schema publication |
| export-records | unreadable? | Records and read-availability gaps |
| check-authored | environment, scope, documents | Authored schema admission |
| evaluate-schema | environment, scope, schema, value, mode | Schema validation/defaulting |
| submit | evidence, request, documents | Lower-level protected-template test boundary |
| request | evidence, request, object | Lower-level resolved lifecycle test boundary |

Invoke/Access use [`AccessRequest`](crates/controller/src/access.rs): identity, tool, arguments,
serving?, readable? and authority_readable?. Identity is object/id, none or unreadable;
the availability booleans default true. The shell authenticates and supplies these trusted
facts; a consumer cannot assert its identity or original caller. The lower-level `Request`
contains resolved sender, caller, conduit, target and qualified operation. Its target is the
actual Conduit target, distinct from an object named in arguments.

A [`Project`](crates/controller/src/packages.rs) retains manifest, ordinary loaded documents and
directory; preserve the original manifest for SUB-008. Snapshots carry source, address,
version, digest and project. An [`ArchiveInput`](crates/controller/src/archives.rs) carries name,
address, version, digest, directory and completion (complete/bytes or unavailable). Installed
archives retain virtual file bytes/modes and directory/link entries. Case aliases, captures,
observation recipes and fixture patches belong to the runner, not the core or consumer wire.

### Worker assignments

Put `assignment` on a standalone Conduit from `example.org/conduit/agent#turn`.
Give it a name, a positive integer `turns` and an absolute `deadline`.
The [example grants](../conformance/conventions/assignments/dispatch/project/grants.yaml)
let one Interface start work on the same Agent under two separate assignments.
Each call must use that Interface's admitted client and name the exact grant. An
ordinary conversation grant cannot start model work on an assigned worker.

Inspect the Conduit for `status.assignment`. It gives the name, turns, deadline,
`used`, `remaining`, `expired`, `closed` and enforcement of each bound. Close
retains the final assignment in the tombstone. A start must precede the deadline.
Close and expiry block a waiting start and leave dispatched work running.

Each dispatched attempt spends a turn, including a failed attempt and any permitted
retry. A guard wait, discovery and a retained reply spend none. The earliest
eligible waiter keeps its place through discovery. If its final check fails,
the next waiter can take the single use. Once a call dispatches, later waiters
receive an `after-call` hold.

Proof that the machine role sent nothing restores the turn and its single use.
A closed grant stays closed, with the corrected count in history. A newer report
or an independent end still stands. An uncertain dispatch stays charged and
cannot replay, even if the worker offers deduplication.

### Transitions, intents and completions

A `Transition` returns state, decisions, new records, external_intents, reply and
request_replies. Decisions carry promises, separate implementation_choices, facts and
affected IDs. A request reply carries invocation, attempt and its reply even if invocation
state was removed or restored. A pending reply is internal until completion. The shell must
persist the transition and records before performing any intent or returning a success.

The current intent producers are [requests.rs](crates/controller/src/requests.rs),
[lifecycle.rs](crates/controller/src/lifecycle.rs) and [retirement.rs](crates/controller/src/retirement.rs):

| kind | Correlation and action | Returning input |
| --- | --- | --- |
| dispatch | invocation, attempt, target, held implementation and tools/call | complete with same invocation/attempt |
| refresh-tools-and-call | Same fields; one permitted header/tool refresh and safe resend within the attempt | complete |
| builtin-runner | operation, invocation, caller, subject, inputs; inspect, run or stop | setup-report |
| provider-call | Same fields plus provider, config and revision; Machine provider selected by placement | setup-report |
| connect | part, invocation, subject and selected implementation | setup-report connected with the matching part |
| cancel | invocation and attempt; notify an already-ended invocation | No settling completion |
| cancel-setup-parts | invocation and subject; cancel outstanding parts, begin none later | No settling completion |

Use held implementation selection, not a new name lookup. A plain dispatch carries only the
operation arguments; no Conduit metadata/config/revision/identity goes to that server.
Conduit-aware calls carry the names-file-prefixed metadata; a setup hook omits conduit.
The consumer’s serving key is interpreted by the controller and is not forwarded.

[`Completion`](crates/controller/src/requests.rs) is result/result, protocol-error/code/data?
or missing. The machine role can also prove non-dispatch with `epoch-refused`,
`lease-expired` with `sent` false, or `not-sent` when no run or writer took the
call. A lease expiry after send leaves the outcome unknown. Late or duplicate
completions do not change a settled or cancelled outcome.
Plain content survives successful replay; nonplain envelopes/outputs are validated. A plain
-32602 is failed only with no effect, control or model work, unknown otherwise. Only the safe
category gets one -32020 repair; an effectful call is not implicitly sent again.
[`Report`](crates/controller/src/lifecycle.rs) correlates a start, inspection or stop with
its Instance, object and Machine. A late reply can settle the waiting part without replacing
the Instance's end. A late start counts as successful only if the Instance was seen running.
Cancellation confirmation is
trusted evidence, not the caller’s assertion that an effect failed.

### Identity and the shell

A run intent’s identity is a descriptor, with materializeFor, environmentNames and fileNames
read from the current run contract. The core creates no credential or directory. The shell’s
[`materialize_identity`](crates/conduitd/src/lib.rs) constructs the actual identity environment
and files through its authority for the named object. An active installation issues no store-owner helper token. Native runs and local helpers use
the loopback URL. The provider token's audience is the controller credential ID. The
controller serves only its loopback listener. It leaves obsolete listener files in the store
and reports that the owner may remove them. The provider handoff still requires the matching
runtime provider kit. Credentials stay out of decisions and records.

The shell loads bytes, supplies time/IDs and provider/process observations, owns durable
state/record publication, timers, output expiry, restart recovery, process supervision,
artifact installation and cancellation. Its Executor implements each intent and submits
correlated completions/reports; it supplies no second interpretation of access or lifecycle.
It presents authenticated MCP, current private lists and version-appropriate results/errors,
checks cancellation ownership, and owns transport/Origin/authentication behavior. After a
committed change, `access::tool_list_changes` computes consumer-specific list notifications;
it is a helper, not an intent from step. Client model catalogs and routes around the controller
need observed shell evidence; the core cannot establish confinement. Future shell evidence
and unfinished choices belong in [CONFORMANCE.md](https://github.com/shrav-k/conduit/blob/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/engine/CONFORMANCE.md) and the open increment’s
[log](https://github.com/shrav-k/conduit/blob/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/docs/implementation/first-build/log-increment-4.md); vector work belongs in
[Planned work](../conformance/README.md#planned-work).

## Running it

The toolchain is pinned in [rust-toolchain.toml](rust-toolchain.toml), Rust 1.97.1, which
rustup installs on first use. Run the commands from this directory, so that the pin applies:

```sh
cargo test --release
cargo clippy --all-targets -- -D warnings
cargo fmt --check
cargo run --release --locked -p conduit-conformance
cargo run --release --locked -p conduit-conformance -- --standing
```

The gate uses the cargo-nextest version pinned in
[.config/nextest.toml](.config/nextest.toml). Install it separately from Rust.
Run the workspace, doctests and a selected case with these commands.

```sh
CONDUIT_VECTOR_THREADS=4 cargo nextest run --release --locked --workspace --profile gate --test-threads 4
cargo test --release --locked --workspace --doc
cargo nextest run --release --locked -p conduit-conformance --test vectors -E 'test(=case_machines_observation_replay)'
```

The [case guide](../conformance/README.md) explains how to start empty,
replay a scene and check public observations. The build generates one
`vectors` test per indexed case, including listed failures. Each uses its
own calling thread. The gate reserves four slots for the binary. A separate
inventory test compares the generated list with discovery. The CLI uses
`CONDUIT_VECTOR_THREADS` for its worker limit and defaults to available
parallelism.

Every build with test targets turns on the `conduitd` crate's `store-checks` feature: the
crate names itself as a dev-dependency with it. Under it, a store opened in a directory that
holds none takes `CONDUITD_TEST_STORE` (`file` or `sqlite`; unset, `sqlite`), and each commit
is read back from disk and compared with what was written. The tests' own `conduitd.yaml`
files take the same store. To run the suite on the file store:

```sh
CONDUITD_TEST_STORE=file CONDUIT_VECTOR_THREADS=4 cargo nextest run --release -E 'package(conduitd)'
```

A program built with test targets keeps the feature until the next build without them, and
its `--version` line then ends in ` (store-checks)`; install programs only from
`cargo build --release --bins`. The merge gate runs `conduitd test` alone; when a change
touches the store (`src/store.rs`, `src/store/`, `tests/conduitd_support/`, the SQLite crate,
or the `rusqlite` and `libsqlite3-sys` entries of `Cargo.lock`), that row runs on SQLite and a
second row, `conduitd test (file store)`, runs the `conduitd` package's tests on the file
store; a parity group of tests runs both stores side by side in every run.

`Cargo.lock` is committed, and the build output, `target/`, is ignored. The tests read the
specification from `../spec/`, so they run inside a checkout of this repository.

For real Agents, follow [live S1](examples/s1/README.md): build and pack both Agent packages,
set their host archive digests in a copy of the project, prepare the shared and history
directories, start `conduitd run`, then explicitly install the dependencies and submit the project.
Claude Code and Codex must be installed, on the runner's PATH and signed in.
Setup starts wrappers only, and each `conduit call` to a turn tool starts model work explicitly.
The owner's [setup guides](https://github.com/shrav-k/conduit/blob/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/docs/guides/README.md) prepare later experiments.

## The store, runner and command line

> The configuration below describes the store layout. The older unsigned
> initialization and helper commands in these examples are historical.
> An active store requires a signed founding. See the [client API](../spec/interface/client-api.yaml)
> for admission, proof and renewal. The integration tests use disposable
> installations with synthetic signers. They cannot enable a daemon option.

From this directory, write `conduitd.yaml`. The store's parent directory must exist;
`controller init` accepts a missing or empty store directory and generates the trust domain.
An existing empty store directory must have mode 0700. `controller init` creates the secrets
directory if missing; `run` refuses a missing one. Either way it must be a real directory,
mode 0700, owned by the running user.
Every directory conduitd creates itself (the store and its folders, missing
`secretsDirectory` components, the configuration directory and its `machine-role` evidence)
is set to exactly the mode it intends on the opened directory before any use: 0700, or 0555
once a program copy is sealed. On Linux a directory made inside a setgid directory inherits
the setgid bit; conduitd clears it, so a setgid parent does not stop `init` or `run`. A
directory conduitd finds rather than creates keeps its mode and its usual check, so an
existing `packages` or `secretsDirectory` with a set-ID or sticky bit is refused, naming the
mode found.

```yaml
role: controller
machine:
  name: local
store: file
storeDirectory: /tmp/conduit-store
secretsDirectory: /tmp/conduit-secrets
listen:
  local: http://127.0.0.1:3000/mcp
runner:
  callTimeoutSeconds: 120
  initializeTimeoutSeconds: 30
  guardAskTimeoutSeconds: 30
  outputCapBytes: 67108864
  outputAgeSeconds: 604800
  passEnvironment: []
stop:
  gracePeriodSeconds: 30
```

`--config FILE` selects the file. On macOS the default is
`~/Library/Application Support/Conduit/conduitd.yaml`; elsewhere `--config` is required.
Paths are absolute or begin `~/`, and the store and secrets directories differ. Unknown or
missing keys, wrong types and multiple YAML documents are refused before opening a store.
This build accepts `role: controller`, and `store: file` or `store: sqlite`; it refuses
`role: machine`. `controller init` makes a store of the kind named; `run` opens only that kind.
The required `machine.name` declares the controller's Machine (D-33).
Optional `type` accepts only the core `computer.v1`; `platform` defaults to the report
and must match it, and `lease` defaults to `5m`. Names `management`, `access` and `core`
are refused because they would collide with root's local Conduit names (IFC-014).
Before recovery, `run` compares the Machine's name and any supplied `type`, `platform` or
`lease` with the stored Machine. It refuses a difference under D-33. Omitted fields keep
their stored values.

```sh
cargo run --release -p conduitd --bin conduitd -- controller init --config conduitd.yaml
mkdir -p /tmp/conduit-s1/shared /tmp/conduit-s1/history
cargo run --release -p conduitd --bin conduitd -- run --config conduitd.yaml
# In another terminal, install filesystem, history and agents in this order.
# Use the SHA-256 of each archive (the checked-in project's manifest pins it).
cargo run --release -p conduitd -- install --store /tmp/conduit-store ../conformance/fixtures/s1/archives/filesystem.tar.gz#SHA256
cargo run --release -p conduitd -- install --store /tmp/conduit-store ../conformance/fixtures/s1/archives/history.tar.gz#SHA256
cargo run --release -p conduitd -- install --store /tmp/conduit-store ../conformance/fixtures/s1/archives/agents.tar.gz#SHA256
cargo run --release -p conduitd -- submit --store /tmp/conduit-store ../conformance/fixtures/s1/project
cargo run --release -p conduitd -- inspect --store /tmp/conduit-store
# Export records through conduitd run while it runs.
cargo run --release -p conduitd -- records --store /tmp/conduit-store
```

Bare `conduit init` creates `conduit.yaml` in the current directory with the API version and
`packages: {}`. If `conduit.yaml`, `conduit.yml` or `conduit.json` already exists, it reports
that file and leaves it as is. This command opens no store. `conduitd controller init` prints
two JSON lines: the first-start reply and an `initialized` object containing `store`,
`identity` and `epoch`. A second init refuses the existing store and changes nothing.
After init, the optional `identity: spiffe://T/conduit/controller` key pins the file to that
store; init itself refuses an identity pin because it generates the trust domain (D-33).
`conduitd run` checks that pin, the secrets directory and the fixed address before taking
the store's writer lock. With `listen.local` omitted, run uses the address stored at init;
init's default is `http://127.0.0.1:3000/mcp`. A different address is refused.

The CLI stores the current controller context and package cache in the absolute directory named by
`CONDUIT_CONFIG_DIR`, or in `$HOME/.config/conduit` when the variable is unset or empty.
`install ARCHIVE#SHA256` installs the named archive's missing dependencies first, one request per
archive, and pins only the named archive at its exact version and digest in the current manifest.
Without an archive, `install` restores the manifest's pins. The CLI looks in the per-user package
cache, then at an absolute `file:` fetch, then in the repeatable `--mirror DIR` directories and
the absolute mirrors in the per-user `config.json`. It keeps each verified archive in the
per-user packages directory, named by its lowercase hex digest, even if the controller refuses the
install. A cache write failure is reported on standard error and the install continues.
`--dry-run` prints the proposed requests and pin without sending any install or writing files.

The controller chooses the source for each permitted `management.install.v1` request. Even a
`file:` URL chosen from the CLI's cache or a mirror goes to the non-retired provider claiming
that scheme. A stopped provider keeps its claim. If it cannot supply the archive, the request
reports unavailable (PKG-024). An installed address and version needs no fetch. A supplied
`fetch` must still be absolute and contain no user information (PKG-023).
Root must confirm every client ID a new package shares with Types at other addresses.
A fresh request for the installed pin introduces no sharing, so root can omit
`confirmClientIds` or list any subset of the shared IDs (LGN-012, PKG-027).
Reusing an idempotency key with changed arguments still conflicts (OPS-010).

Before checking the closure, install prints `list Package/* as=root` and sends
`management.list.v1` as root, including during a dry run. An already installed dependency is reported as
`present Package/ADDRESS version=VERSION digest=sha256:HEX needed-by=[NEEDER,...] with its dependencies (PKG-028)`.
The walk treats that package’s closure as present and skips its descendants.

First start uses the Machine's hostname, OS and architecture, with no custom labels. S1 installs
filesystem, history and the registration-only agents package. Registration and first start leave
package installation to the CLI.
`submit` reads the directory through the strict loader, registers it,
then explicitly requests opening root's submitted Conduits and setup. Registry package items
are refused under D-51. The retained S1 filesystem fixtures still describe registry items;
the scripted tests supply local commands for them. `register` waits for
initialization and setup to end. This local command owns its runs and ends them when it exits;
`conduitd run` owns the persistent runner and consumer HTTP server. Opening a directory
without a store takes the writer lock and prepares the controller's identity and addresses.
Only first start creates the store. Its first commit includes the initialized controller
state, the format marker and the epoch. Reopening a committed store first commits recovery,
ending interrupted invocations unknown without replay. Inspection makes
core inspect requests as root, one JSON line per object, including authority refusals.
Records exports ordered CloudEvents as JSON lines and reports gaps on stderr. The export goes
through `conduitd run` while it runs. Any printed error result, rejection, or outcome other than
`succeeded` gives a nonzero exit. Inspection still prints every object's result when some
inspections are refused. `submit` stops at its first failed step and prints JSON summary
lines with `step` and `outcome` after the result lines, including the failed step. Earlier
successful steps persist; inspect and resume explicitly through `call`.

`conduit --help` and `conduit COMMAND --help` describe arguments and examples without a store.
`conduit --version` prints the crate version and build commit without a store. Uncommitted changes
are omitted.
The CLI rejects direct caller selection with `--as` under IFC-061.
Client initialization waits up to 10 seconds per attempt, with three attempts. Errors name
the initialization step and elapsed wait. Authentication runs its blocking store read off
the async workers. A sent request is never automatically retried, including after an expired
session. Run observations are updated when startup succeeds; CLI inspection shows ended
observations separately as `pastConditions` with `endedAt`, while current `conditions` holds
the latest observation. The specification has no defined ended-condition form; this history
is a CLI supplement, like `consumedConduits`.

The shell holds the store's exclusive writer lock. One mutex serializes read/step/commit; executors
run outside it, and their completions reenter it. The whole State and records are committed
in one atomic, fsynced file before work or final replies. Pending requests have an internal
Ticket that waits for a core ending. Transition.request_replies carries the core's exact
final replies, correlated by invocation and attempt, so a refusal is delivered even if the
core removes the invocation or restores its previous success. The [runner](crates/conduitd/src/runner.rs)
executes committed run, dispatch, refresh and cancellation intents outside that mutex, returning
completions through the shell. A secret Resource selects a program on its Machine
without starting an Instance. The [file store](../packages/secrets-file/README.md)
uses a directory pinned at role startup. Installation checks both operations even
when the package exports only a Type. A Conduit can never grant replacement.
Private client confirmation and delivery are pending. Each launch read needs its
receiver before it is sent, in every build: an own-secret read needs the launch
receiver, which production lacks until V-17c (SEC-025), and a consumer's repository
credential needs the credential enforcer, which production lacks until V-17e (SEC-010).
Without one, the read is decided and recorded but not sent, and no Instance starts.
Only unit tests register a test receiver. A credential that is read is held in private
custody for one start. It holds at most 8 KiB, never prints or serializes the value,
and clears the bytes on drop. The Instance key binds the controller epoch. The enforcer
must check the role's fence and activate that same Instance at its current generation.
Tests exercise the installed program’s private calls with synthetic decisions.

The machine role also accepts a committed Instance ID and attempt from the controller
embedding. It supervises the Machine provider as a private stdio child outside the Instance
table. Before starting it, the role checks the provider Type against its own host. The
child serves `start-instance.v1`, `inspect-instance.v1` and `stop-instance.v1` privately.
The role checks the committed runtime identity against the admission and sends it as
`runtimeIdentity` on each call. The provider must check the connected runtime (MCH-026).
The [Docker package](../packages/docker/README.md#not-yet-conforming) still needs that check.
A configuration-only change keeps the child. Each call sends the current configuration
and revision and, when available, the guest's reported hostname and labels. A program
change or replacement waits for all live Instances to end. The role closes the old
child's input, waits up to the shutdown grace and ends any remaining process group.
If that same program also implements an unrelated operation, authorized clients can
call it through a Conduit while the child is attached.
A guest receives four workload files and no controller address. A separate gate receives
the TLS key. The role keeps the certificate pin from the original start for that Instance.
Without the pin it refuses to open a bridge (IFC-060). The controller selects
these calls by placement. A registered guest alone cannot start. After signed
admission, setup reserves an Instance with the guest's pinned runtime and the
core Pool's Machine provider. Inspection, retirement and lease cleanup use that
original binding. Live Instances block retirement of their provider (PRV-013).

Only a matching, accepted reply can
settle a call. An incomplete tool result or a malformed reply followed by EOF leaves the
outcome unknown and supplies no observation. On every HTTPS connection, before sending
even MCP initialization, the private bridge checks the gate's chain against the
store root, the object's URI and the exact leaf issued for this Instance (IFC-060).
It follows no redirects. In return the bridge presents the controller's certificate
when asked and sends a signed bearer with every request. The controller is its subject
and the object's credential ID is its audience. The provider's gate checks this proof
before forwarding the request to the program (IFC-059).

The [scripted provider](crates/conduitd/tests/provider_calls.rs) exercises the bridge
against a gate double. The [provider kit](../packages/runtime-provider-kit/README.md)
supplies the actual TLS gate. The common gateway program and library come later.
If TLS proof fails, the part is unavailable under IFC-060 and IFC-017. If proof succeeds
and MCP initialization fails, the part is unavailable under IFC-017. Both preserve
the provider's running report. A provider whose
discovery lacks Conduit's extension receives no call, and the part reports unavailable with
the missing extension named. After a lost session, inspection of the same Instance must precede reuse.
Package-relative `command` items stay on the controller's
own runner under INST-001. Secrets for runs on providers and the controller's own inspections
remain unserved. The base S1 fixture used above has no executable Agent;
[live S1](examples/s1/README.md) supplies the real-client wrappers instead.

The `runner` and `stop` keys above show the defaults. Each run has a private empty working
directory, a process group, a lifetime guard and one MCP session with no Roots capability.
Dropping the runner or killing the controller ends the group and its descendants. Relative
commands run from one read-only copy of the package's files per digest, checked before each
run; absolute commands run as given, and bare program names use the permitted PATH.
Native workloads use the local controller address. Guest launches carry no controller
address. The HTTPS connection from the bridge to the gate is separate.

### Machine reports and readiness

At initialization and on each `conduitd run`, the daemon trims and lowercases the OS
hostname, normalizes the OS and architecture, and supplies its version and the observation
time. Only the initial ready change records `check` as `first-start`. On restart, the
controller compares the new observations with the stored declaration. A platform change
can block setup until the reported platform matches again. The controller's own reported
reachability does not block setup (MCH-011).

A repeat keeps the original Machine, grants and runner inputs. Those inputs carry only
the original hostname and labels, including extra labels supplied by an embedding. A
missing input stops the instruction before launch. Reading a store alone does not refresh
observations.

Under DL5 the controller exposes typed functions in `conduit_controller::machines`.
`request_machine_observation` binds one fresh ID to the Machine, its revision and the
provider's Machine. That provider runs on the declared host or, for another hostless
Machine, on the controller's Machine. A later request supersedes the ticket. Only the
embedding supplies the provider identity to `machine_report`. These functions are
internal to the embedding. There is no poller, omission timer or live guest provider yet.

A report is a snapshot. Each fact's time must fall between issue and receipt, inclusive.
A duplicate name, invalid value, wrong provider or stale ticket leaves the last report
intact. Use a fresh ticket after a revision change. The controller names the first-start
source `urn:conduit:first-start` and other sources by the provider Machine ID. Each
`machine-` condition gives a fact's status and last successful time, if any. Omitted
facts become unknown and lose their current values. `capacity` maps measurement names to
nonnegative numbers. `neighbors` and `socketHolders` list provider-local IDs with optional
names. Neither sharing nor `providerId` decides placement or access.

Use `management.list.v1` with `kind` set to `Machine` to check availability. Inspect
the Machine through management or its own Conduit for the cause. A guest follows its
declared host chain. Restore the host and correct any platform mismatch at its source.
A subsequent matching report clears the mismatch. Retry setup explicitly. A registered
Machine stays unavailable until admitted. First start admits the local Machine.
Other reported values beyond reachability and the mismatch flag stay private before
admission.

For a registered `container-host` or `sandbox` on the controller's Machine, the
embedding can issue `request_guest_confirmation`. A report with a runtime identity
then raises one admission for the guest. DL19 gives it seven days or the earlier
supplied deadline. Changed or omitted observations invalidate the review, even
after a return to the same values. Polling never opens or reopens an admission.
The built-in role's local runtime challenge lasts at most five minutes and ends
no later than the action. `GuestReader::read` receives the `HostChallenge` and
binds its own local reading to it. A response to an earlier challenge fails even
when the host, guest and runtime match. The response and the reviewed facts stay
separate from the action's wire view for DL22.

On the owner socket, use an active root client to read the action from
`/client/inbox`. The client signing the decision must first review `{action}`
through `/client/evidence`. Check the declared and reported platform, host,
runtime and local proof there. Historical items remain readable after closure
and record purge. The prompt binds the reviewed version and shows `exclusive`,
including false. After a change, read again and request a new challenge.

Use `admit-machine.v1` or `refuse-machine.v1` through `management` with only
`{action}` as inputs. Follow the signed operation procedure above. A second
root client approving the request signs the selected `pick` with the answer.
A wrong selection locks the challenge. The requester can deny it and start
again. Denial leaves the action open. Root's signed refusal closes the action
and leaves the Machine registered even if its host is unavailable. Refusal
starts nothing and neither requires nor spends a host proof. If the host is
unavailable, the controller rejects admission under MCH-025 and leaves the
action open.

Admission requires a fresh local comparison by the host role at dispatch.
If the reviewed facts change after signing, including a new runtime identity
on the same channel, the controller refuses the approval under CNF-001.
A replayed or substituted host challenge conflicts under MCH-026.
The controller commits the pin with readiness and confirms the declared
`exclusive` mark. A later identity change permanently blocks use. A marked
guest's neighbors raise a root notice, acknowledged with `answer.v1`. The
test embedding supplies the local reader. Production has no reader yet and
cannot complete guest admission.
The first verified change and the loss of every starting, running, stopping
or unknown Instance on that Machine commit together (INST-015). Inspect the
Machine for both runtime identities and the Instance for `runtime-changed`.
For `instance-observed` with `gone` and `runtime-changed`, the host supplies
the observed `runtimeIdentity` alongside the reservation key. A missing,
blank or unchanged identity cannot establish loss.
Returning to the original identity leaves the block in place. Register a new
Machine for a replacement. A live provider must still compare the runtime on
the same connection before acting, including after reconnect and during cleanup.

### The built-in machine role

Both `conduitd run` and local `conduit register` attach the
[machine role](crates/conduitd/src/machine/mod.rs) to the controller before setup.
It provides the computer's native runs without fetching a provider package. Each
run gets a time-ordered UUID and its own MCP session and discovery result. This
includes a Resource serving secrets. A Machine provider child is supervised separately.
A bridge belongs to the Instance it reaches. A repeated start for that ID keeps the
original pin, ID, start time and identity. Inspection
always proves that one leaf again, even at a cached address. A changed URL or
a new bridge can serve the same Instance. A failed proof disables the route.
An end or replacement removes the old binding. After controller restart the role
has no live binding, so inspection alone cannot restore the route.

The controller takes the lease length from its stored Machine, defaulting to
five minutes. The role asks for renewal after one third of the term and checks
both deadlines before work. During renewal the role holds new requests for up to
ten seconds. A controller that misses that bound counts as declining renewal.
The current lease can still be used until either deadline. The role uses wall
time and a clock that includes sleep (`CLOCK_MONOTONIC` on macOS and
`CLOCK_BOOTTIME` on Linux).
Reaching either deadline makes the built-in role ask the controller to renew
before passing another request. If it succeeds, even after sleep, sessions stay
live. Issuing and renewing a lease write no controller records.

If renewal fails at expiry, the role refuses new requests under ACC-001.
An operation already sent to its target whose reply the role can no longer
accept ends as `unknown`. The role ends its native Instances as `lease-ended`,
removes run files and detaches bridges.
It asks a live provider to stop its runs. Only provider inspection can establish
their end. The controller still serves its own operations. Conduits keep their
state, so a close remains effective through renewal. A new lease permits work
again. Run setup again for an ended Instance. Renewal never restarts it.

The controller assigns each start a durable UUIDv7 and records it before handing it
to the machine role. Inspect the object for `status.instance` or pass the ID or its
current label as `instance` to `inspect.v1` through the same owner. An uncertain
outcome holds the slot. A later report must name the same Instance.

On boot the controller ends the built-in role's live Instances with
`controller-restarted`. This includes guests that default to this computer as host.
An independent machine role keeps supervising its own Instances. Only a nonretired
Resource whose live Instance ended at this boot can receive a restart attempt.
An interrupted automatic attempt stays spent. Agents wait for setup.

Each Instance keeps its ordered events under its original ID. On reopen the controller
replays them and checks the stored state. A stop reply cannot change a recorded exit.
An owed stop or uncertain cleanup can still block a new start after an end. The role
must confirm absence for that same Instance. Disconnecting masks live status as
`unknown`. An ordinary stop or inspection still waiting for dispatch is withheld.
Unregistration asks the original provider for one last stop for each retained Instance
ID, including ended and lost Instances. A declared Machine loss never redirects a stop.

Native work runs with networking on and without a confirmation step. The role
reads the Type of the stored controller Machine. A computer must declare isolation
`none` (CTR-019). The role supplies that value as `CONDUIT_ISOLATION` to every
process it starts on the computer, including providers and bridges. This describes
the host process and carries no credential. A selected template binding is rejected
even with different case.
Inherited values, pass lists and package defaults cannot override the setting.

### Reading the size of the store

First start makes a ready Resource named `store` owned by the Pool `core`. It has no
Machine or program. Call `core.inspect.v1` with `{"object":{"kind":"Resource","name":"store"}}`
through the Pool to see its size in `status.store`. Lists omit the observation.

To give a consumer just the size and warning, open a Conduit to this Resource with
`protocol: mcp` and operation
`github.com/shrav-k/conduit/core#store-size.v1`. No initial grant includes this read.
For a Conduit named `meter`, run `conduit call meter.store-size.v1 '{}'`. Its
`structuredContent` has the same fields. Either reader can infer activity from growth.

`stateBytes` counts the last committed document and compact JSON of `output_times`
before the deciding transition, including durable replay and expiry writes. The current
request is excluded. A fresh read may count earlier reads. A permitted keyed repeat
keeps its retained result. This logical size excludes markers, wrappers, SQLite layout,
free pages and sidecars, separately kept archives, private folders, logs and measurements.
It gives no measure of remaining disk space.

At `warningAtBytes` (1 GiB, 1,073,741,824 bytes) and above, `warning` is true and
`message` reads “Stored state reached the review threshold. Check growth and available disk
space. Work continues (D-36).” Below it, `warning` is false and `message` is absent.
This threshold prompts review of accumulated history. Size alone never blocks work.

### Epoch and store formats

The Pool `core` keeps the controller epoch beside its trust domain. The epoch
starts at 1. Each new record, instruction and lease carries the epoch. Earlier
records keep their original fields.

Before recovery, both programs check the store format and controller document
version (D-07). They then compare the validated marker with the epoch in the
Pool's status. A missing or mismatched status epoch stops startup (FST-007).
Only then do they check the highest epoch the role has accepted (MCH-036).

Both programs check the same private file under the user's Conduit configuration
directory, even with a custom daemon config. In `machine-role/DIGEST/epoch`,
`DIGEST` is the lowercase hexadecimal SHA-256 of the trust domain's UTF-8 bytes.
The file holds the highest accepted epoch in decimal and stays on the computer
when a store is copied. An older copy cannot direct the role. On an MCH-036
refusal, check both epochs and use the current store. Restore damaged evidence
before retrying.

The store's `StateBackend` interface supplies the validated marker. Its `StateWriter`
reads and commits the encoded State document and its output retention times together.
The file backend uses atomic, fsynced writes, skipping commits that change nothing.
The shared store retains the writer lock, cache, kept archives and
files beside the state. The wrapper contains `format: conduit-store-file/8`, `epoch: 1`,
`state` and `output_times`; an old or foreign wrapper is refused, never converted (D-07).

With `store: sqlite`, the [SQLite store](crates/store-sqlite/README.md) keeps the same
document and times in `state.db`, mode 0600, created whole by its first commit; a commit
writes only the rows that changed. Its format is `conduit-store-sqlite/1`, and its marker
pairs say `epoch: 1` and `controllerDocumentVersion: 8`. Both the controller and the CLI
refuse a different marker or format by name before recovery, including stores made before
Machines, the founding Resource `store`, protocol grants or placement history. Version 6 added
client and recovery state. Version 7 added Instance history, runtime pins and teardown
evidence. Version 8 adds each Agent's held login Resource, Conduit and revision (LGN-013).
Both stores require a fresh version 8 document (D-07). Recovery checks the held link
and the original placement and sender before a launch.
Initialize a new empty directory with `conduitd controller init`. Creation also refuses an
orphan `state.db-wal` or `state.db-journal` that is nonempty, linked or not a regular file
because it could replace the first committed state (D-36).
On refusal, `state.db` is unchanged. A read of a stopped store may leave
`state.db-wal` and `state.db-shm` beside it. A commit that drops a value no rule lets
the store keep (a sign-in hook's request state, PND-013, PND-014) is an erasing commit.
Removed values can survive in free page space until an erasing commit succeeds.
SQLite records the erasure obligation in the data transaction so the next writer
finishes any interrupted erasure before serving. On the file store, which rewrites
its file whole, it is the ordinary commit. Stores are told apart by their files
alone, before anything opens (D-36): `run` refuses a store of the other kind, and a folder
holding both `state.json` and `state.db`; the `conduit` program, which reads no
`conduitd.yaml`, opens the kind the folder holds, and refuses the two. `controller init`
refuses a folder holding either as "already holds a store". A store changes kind only by
`conduitd export` and `import`, which come with the network stage.

The `conduit` program's readers around the store (the committed document, a typed read, and
whether a store is there) read either kind without the writer lock and never write `state.db`.
The next writer's open and close remove the empty `state.db-wal` and the 32,768-byte
`state.db-shm` that a read may leave. Each commit's line in
`commit-measures.jsonl` carries `stateBytes`, the document and `output_times` without the
marker, the same on either store, and `writtenBytes`, what the commit wrote: the whole file,
or SQLite's changed rows. If SQLite reports an error from `COMMIT` itself, the outcome cannot
be told (D-04): the controller sends no reply, commits nothing more, refuses every later input
with "store commit outcome unknown", and `conduitd run` stops serving and exits non-zero with
that text; the next open lets SQLite's recovery settle what landed.
The trust domain stays in the signing authority's file and is checked against the core Pool.
Until the switch, new State fields enter with defaults and the format changes only on a
declared breaking change; this rule across builds ends at the v0 tag (D-36).

Credential directories and authority files are private,
and actual credentials never enter core inputs or output. The same-key CA file checks
nothing at the loopback HTTP address. The supported choices and remaining boundaries are in
[CONFORMANCE.md](https://github.com/shrav-k/conduit/blob/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/engine/CONFORMANCE.md); implementation details and tests are in
[the increment 3 log](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/first-build/README.md#settlements-register).

## What increment 2 covers

I2-01 implements deterministic first start: exactly six ready objects and four open
Conduits for root. The controller's Machine keeps its declared platform and observed facts.
The fourth Conduit is root's default to that Machine. `conduit-controller::step` takes immutable state, an input and a supplied context,
and returns state, promise-citing decisions, records, external intents, a semantic reply and
correlated final replies for dispatched request attempts.
Time, UUID allocations, revisions, generated suffixes and the local machine report enter as
values. No core code reads a file, clock, network or process. Allocation errors leave the
caller's state untouched. Restart uses retained state and makes no new identities.

The [portable cases](../conformance/README.md) run through `conduit-conformance`, the file
boundary. They include protected-template rejection, root's LIF-034 lifecycle refusals and
the four original loader settlements. Every decision cites known promise IDs, each record
is checked against `record.v1`, and exact object and record arrays detect omissions and extra
effects. The runner validates cases against their JSON Schema and checks the coverage index.
The loader adds a public compiler for a built-in Schema contract with resolved references and
rejects two initial YAML byte order marks under SUB-005, applying the admin's settlement 2-01.
A permitted byte order mark before a later YAML document remains accepted.

I2-02 adds [authored schema evaluation](crates/controller/src/schemas.rs) and E05 tool publication.
Supplied exact package/project scopes keep each manifest's release pins and each Schema
contract's local root. Authored validation uses separate in-memory resources; publication
copies each reached contract once into the tool root and rewrites its references, preserving
siblings, local definitions and recursion. Both paths reuse the loader's validator, formats
and ECMA pattern matcher. Each `patternProperties` position sees the keys of the objects
that reach it,
with original schema positions retained for references and `additionalProperties` handled by
the validator. The published schema itself contains the original patterns.

The controller exposes `evaluate-schema`, `check-authored` and `tool-definition` inputs. The first
fills supplied values (with an operation-input mode and an output mode that fills nothing).
The second is the semantic admission check for schemas after strict loading, shared by
archive admission and registration. It checks default validity and reserved root copy keys.
The third reads the operation and schemas held by an explicitly supplied target and open
Conduit. It handles control narrowing and omission, handles, descriptions and hints. These
vectors start with established snapshots and claim no package installation, registration or
opening. The runner checks every snapshot contract through the loader, uses the actual core
contracts, and compares authored and standalone verdicts for every E05 sample in both schema
directions. Standalone validation checks all references are local and resolve before compiling
with no package resolver. As of 2026-11-10, conflicting unconditional defaults are rejected
under SCH-009 when installed or submitted; equal defaults are one default. Finding
[2-03](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/first-build/README.md#2-03)
records the admin's settlement and its vectors; the owner can strike it.

These I2-02 cases do not exercise registration, access, invocation handling or the shell.
Unsupported inputs are embedding errors, not invented Conduit reasons. The
[increment's log](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/first-build/README.md#settlements-register) records the settled BOM case
and the verification corrections: registration checks the existing owning Pool's authority
before exposing protected-template diagnostics, and lifecycle records keep the Conduit's
target distinct from the named object. The registered project holder retains its initial snapshot. A separate test
replays first start, registers through the management route and checks that installation
refuses the occupied address.

## What increment 1 covers

The loader reads Conduit's documents as the specification says, and rejects what it must
reject. Every rejection is a value, a `Diagnostic`, which names the promise it rests on, the
file, the document within the file and the place within the document, as a JSON Pointer and as
a line and a column, and nothing panics on any input. A file that is not YAML or JSON is
rejected for that alone; otherwise every fault of every document is reported, so that the same
documents in any order give the same diagnostics (SUB-001), and a fault is named alike in the
YAML and the JSON form of a document (SCH-013). Reading takes time in proportion to the size of
a file. What reads the file system is at the edge: `read_file`, `read_project` and
`Specification::read`. Everything else takes what was read, so the core can use it unchanged.

- **One document, strictly** (`yaml.rs`, `json.rs`, `number.rs`). YAML 1.2.2 with its core
  schema, narrowed as the [schema profile](../spec/schema-profile.md#yaml-features-not-accepted)
  says: a duplicate key, an anchor, an alias, a merge key, a tag and a key that is not a string
  are rejected (SCH-012), and so are `.inf`, `.nan`, `0x1F` and `0o17` (SCH-017) and numbers out
  of range (SCH-006, SCH-021), and a character that YAML 1.2.2 does not allow where it stands.
  A number with no fractional part is an integer however it is written (SCH-005); one with a
  fractional part is binary64 (SCH-020), and an integer where that value is whole, held to the
  range of SCH-006, so `9007199254740993.5` is rejected. JSON as RFC 8259 writes it, with the
  same narrowings, so that it means the same as YAML (SCH-013); a JSON file whose value is an
  array holds its items as documents, and any other holds its value as one (SCH-018). Files are
  UTF-8, with one leading byte order mark accepted and ignored in either syntax; a noncharacter may stand in a
  string, and a surrogate that is not paired may not, nor, in YAML, a pair written as two
  escapes. Values nest at most 128 levels deep, a limit that DL10 leaves to a controller, past
  which a document is rejected under SUB-011.
- **A project's directory** (`project.rs`). The manifest is the one file named `conduit.yaml`,
  `conduit.yml` or `conduit.json`, and it holds one document (MAN-001); more than one is
  rejected (MAN-002). The documents are the other files of the directory itself whose names
  end in `.yaml`, `.yml` or `.json` and do not begin with a dot, names and endings compared
  exactly; nothing below it is read, and no other file (MAN-011, SUB-010). A link is followed,
  and one to a directory is not entered; one that leads nowhere, or an entry that cannot be
  read, under such a name, is rejected under SUB-010 and never skipped. Files handed over
  without a directory are read by the same rules.
- **Validation** (`schemas.rs`, `formats.rs`). Each document is validated against `document.v1`
  and the manifest against `manifest.v1`, after the Schema contracts of `spec/schemas/` and
  `spec/core/` are bundled exactly as `bundle()` in `tools/check_schemas.py` bundles them. The
  validator is JSON Schema 2020-12 with the profile's formats asserted (SCH-001), `uuid` and
  `duration` checked by the grammars that the profile cites (SCH-004), and `pattern` matched as
  ECMA-262 with the `u` flag, in the edition that JSON Schema 2020-12 cites (SCH-016). The loader
  also rejects a document whose own schemas hold a pattern outside the interoperable tokens
  of JSON Schema 2020-12, core, section 6.4, or one that is not ECMA-262 in Unicode mode
  (`authored.rs`), as SCH-016 says. `Specification::check` gives that verdict beside the
  schemas', as reading a project does; `Specification::validate` applies the schemas alone. A
  rejection by a schema rests on SUB-005, and names the Schema contract, the object's place
  and the failing keyword's location (`keywordLocation`, and `absoluteKeywordLocation` where
  known, to be carried in the SARIF result's `properties`).

The loader does not resolve references, instantiate templates or apply the rules of
`tools/check_schemas.py` that no schema can express: the core implements those in increment 2.

## The tests, and the done-when

The tests are in [crates/loader/tests](crates/loader/tests). `examples.rs` and `formats.rs` hold
increment 1's done-when; the others test the rest of what it covers.

| Test | What it shows |
| --- | --- |
| `tests/examples.rs` | Every directory under `spec/schemas/examples/valid/` is read as a project and accepted, and the file there whose name begins with a dot is not read; every file under `invalid/` is rejected by the step that `check_schemas.py` rejects it by, when read or by a schema, as the fixture `tests/expected/invalid-verdicts.txt` records, a rejection by a schema always under SUB-005; every document under `invalid-by-rule/` passes the schemas, and `Specification::check` rejects those named for SCH-016 and no other; the core package's own documents are valid; every example means the same written again as JSON (SCH-013); and the trees of examples are flat, so these tests read every file that the tool reads |
| `tests/reading.rs` | The syntax rules, case by case, in YAML and in JSON: the characters YAML allows; a number read as a whole binary64 value, held to the range of SCH-006; I-JSON's two rules, and a surrogate that is not paired; every fault of a file reported, in any order of its documents and of their members (SUB-001); each fault with the same rule and place in YAML and in JSON (SCH-013); a document marker that the parser would read as content; and a file of some megabytes read in linear time |
| `tests/pattern_rewrites.rs` | All eight historical patterns compared with their rewrites, on example strings and generated and boundary strings, using `regress` for both |
| `tests/formats.rs` | The grammars of `uuid`, with its edges of version and variant, and of `duration`; each format asserted; patterns matched as ECMA-262 where Python's `re` and Rust's `regex` read them otherwise; a pattern that is not ECMA-262 or uses tokens outside the interoperable subset; and the verdict of `Specification::check` on one |
| `tests/project.rs` | Two manifests; a manifest that is not one document; documents in a directory below, not read; a file with another ending, or whose name begins with a dot, ignored; a link followed, and one that leads nowhere rejected; the order of documents, within a file and across files, which means nothing (SUB-001) |
| `tests/rules.rs` | Every promise the loader cites is one that `spec/` defines, with an ID in the form of a diagnostic's `ruleId` |

## Choices

**The schemas are read from `spec/` when the loader runs**, not embedded when it is built. The
specification is the source of truth, and the first build's findings change it: read at run
time, the tests always run against the specification as it stands, and nothing is copied. The
names that [spec/names.yaml](../spec/names.yaml) defines, the core package's address among
them, are read from that file too, and never written here: `tools/set_names.py --check` scans
this directory, and a test writes its documents with the names it reads. As of 2026-11-10 the
shell CLI also reads `spec/` from this checkout; a standalone distribution carrying the core
package (NAM-020) remains work for later.

**Model checking.** The controller tests use Stateright 0.31.0 for breadth-first searches and
seeded simulations of the real core. It reuses the explorer and trace conventions from
[experiment 012](https://github.com/shrav-k/conduit/blob/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/experiments/012-model-checking/README.md). The order considered writing
a new explorer, simulating a runtime or a network with Turmoil or madsim, exploring thread
interleavings with Loom or Shuttle, and restating the rules in TLA+ or Quint. Stateright
already explores the deterministic core transitions and prints fault traces.

The loader choices below record the work of 2026-11-09. Their upstream status is as
recorded then.

**YAML: [saphyr-parser](https://crates.io/crates/saphyr-parser) 0.3.3.** `serde_yaml` is no
longer maintained: its last release is `0.9.34+deprecated`. `serde_yml`, a fork of it, is
deprecated too. `yaml-rust2` and `saphyr` come from the same maintainers, both from `yaml-rust`
with fixes toward the YAML test suite, and `yaml-rust2` says that it will have only basic
maintenance and that new work goes into `saphyr`. The loader uses `saphyr`'s parser alone, which
gives every event with its anchor, its tag, the style of a scalar and its place, and builds the
values itself, so every narrowing of the profile is a decision written in `yaml.rs` and none is
a default of a crate. Where the parser does not do what YAML 1.2.2 says, the loader does,
in its own code, and none of it is left to chance:

- It does not check the characters of the stream, `c-printable`: it takes a C0 control
  character anywhere, and DEL, a C1 control character, U+FFFE and U+FFFF outside a quoted
  scalar. The loader rejects each as not YAML.
- It does not check the version of a `%YAML` directive, which YAML 1.2.2 has a reader reject
  when it is not 1.x. The loader does, for a directive named `YAML` exactly.
- It reads a line `---` into a block scalar at the root as content, where YAML 1.2.2 has it
  begin a document. The loader rejects such a text as not YAML rather than read it otherwise
  than YAML does; the fault is to be reported to the parser's maintainers.
- Its lookahead stops at 255 levels of flow collections, which the loader reports, under
  SUB-011, as the limit that DL10 leaves to a controller. The loader's own limit is 128 levels.

**JSON: [serde_json](https://crates.io/crates/serde_json)**, with its `raw_value` feature. It
checks the syntax. The values are built from the raw text of each, so that two members with one
key are found, which `serde_json` would otherwise keep one of silently, and so that a number is
read from the digits that write it.

**The validator: [jsonschema](https://crates.io/crates/jsonschema) 0.66.1**, without its default
features, so it fetches nothing. It asserts formats when asked, and checks `date-time` and
`date` by RFC 3339 and `uri` and `uri-reference` by RFC 3986. Three things it does otherwise
than the profile asks, the loader gives it. Its `uuid` is replaced by a check written from the
grammar of RFC 9562 that SCH-004 cites, and its `duration`, which takes the letters as capitals
only, by one written from the grammar of RFC 3339, appendix A, whose letters match either case,
as ABNF has it (finding 1-13). For `pattern` and `patternProperties`, the loader checks
the interoperable tokens of JSON Schema 2020-12, core, section 6.4, plus escaped pattern
punctuation. It checks ECMA-262 syntax with [regress](https://crates.io/crates/regress)
in Unicode mode, on the pattern with its alternation bars left out: `regress` holds a run of
alternatives as nested pairs, and a pattern of some 30,000 alternatives exhausted a 2 MiB
stack. The tokens leave out backreferences and lookaround, so every accepted pattern is a
regular expression; the loader translates it for [regex](https://crates.io/crates/regex),
which matches without backtracking, and nothing falls back to a backtracking matcher. The
tests compare both readings on every pattern in `spec/`, `conformance/` and `packages/`, on
generated expressions and on Unicode strings.

The controller's diagnostics are those of the previous pin, 0.61.0, byte for byte. Since then
the crate reports a lone `required` before the other failures of its object, and words a
bare `additionalProperties: false`, an empty `enum`, `minContains` and `maxContains`
otherwise. The controller restores each of these, and shows a negated schema as it was
written, without the conditions it wraps around alternatives (`schema_diagnostics.rs`).
`schema_parity_tests.rs` pins the previous pin's first failure, first failure beside a
pending input, and every error in order, for one fixture of each keyword.

**Schema limits (DL10).** The loader and controller reject references that cycle at the
same value location (SUB-005). Recursion into child values is allowed. A direct check of a
schema with such a cycle, which admission would have refused, is Unknown beside a pending
input and refused otherwise; nothing in it reaches the validator. The controller walks
reference chains iteratively, with no limit on their length, and counts only value nesting
and default expansion against the 128-level limit (SUB-011).

The validator checks a value by recursion, a call or more for each schema position it
enters inside another, on the 2 MiB stack of the thread that runs the step. Before it
compiles a prepared schema, the controller points each reference past every schema on its
chain that holds nothing but a reference, so a chain of any length costs one position;
keyword locations and messages are unchanged, and a reference inside a `not` keeps its
text, which the validator prints. A walk on the heap measures the longest path through
the graph, once per pair of schema position and value location. If a path would pass
2,048 positions, the walk stops before the provider compiles the check. Registration
reports SUB-011 for the value or default. Installation reports invalid under PKG-023
with that diagnostic. Measured alone on a 2 MiB thread in a release build, the validator
overflowed between 4,004 and 6,004 such positions for the costliest shape, closed objects
nested through a property, and at 12,004 or more for every other shape measured; the tests
check 2,048 and refuse 2,049. Chains of references that hold nothing else stay unlimited
(10,000 links are checked); a chain whose links each hold more than a reference counts each
link. The controller's own walks over a schema recurse only along
its nesting as a document, which the loader and the request parser limit to 128 levels.

Admission prepares one offline registry for all the defaults of a submission, and a check
prepares only the contracts its schema reaches. The SCH-009 check follows references and
`allOf` even without a supplied value. It stores the places its use sites share once, so a
schema node is analyzed once per set of places, and retains distinct property paths. A
document with more than 64 conflicting paths reports the first 64 and the total.
Pure local aliases share the target's place, including its child index. Each use still
has its own path for reporting conflicts.

Only the compile module can construct a `Compiled` check. It resolves the references in
the held schema before visiting the value. For expansion, the provider compiles each
node's local assertions once. The controller combines their verdicts in the order the
depth walk finishes each node and value location, children first. The walk that expands
a bare name reads those verdicts and resolved targets. It never checks a subtree again.
An Agent template's configuration goes through the same depth check even when it has
no bare names. The full Type verdict is due when the object is made.

A pattern's matching program is limited to 10 MiB (10,485,760 bytes), the `regex` crate's
default size limit (owner, 2026-12-16). Nested counted repetition multiplies the program:
`^(a{1000}){1000}$` passes the limit and rejects its document under SUB-011, and its package
at installation, which reports invalid under PKG-023. Matching takes time proportional to the
text's length times the program's size. A program near the limit takes milliseconds to build
and tens of MiB to hold, and the limit applies to each pattern, not to their sum in a
document.

A validation decision uses a fixed value and its held releases. A repaired value or a
different set of pending inputs gets a fresh decision. The validator checks branch truth
before the controller asks for a diagnostic. Conditional schemas around alternatives let
the validator discard their internal failures, so a failure under shared, recursive or
nested alternatives costs the provider's work for their truth, not one error tree per
discarded branch. The validator's list of errors repeats a failure under a shared `allOf`
once for each path to it, so a caller that asks for every failure can double its work with
each level; only a Type's guard-pair check asks that of an authored schema. For a first
failure, the controller takes the validator's first error. Where the previous pin ordered
that object's failures differently, it checks again only that object's own properties, one
level of the value at a time. The same provider build includes the entry checks and the
checks that order the errors of reachable closed objects. A private property selects
which check to run. The controller removes that property from reported locations.

The tests count work instead of timing it, so a loaded machine cannot fail them. They count
the steps of the controller's and the loader's schema walks, the environments prepared, the
validators compiled and the schema positions those can reach, the errors received from the
validator, the patterns compiled, and the pattern matches and the text they read. For each
shape at two or more sizes, every count grows at most in proportion to the size, and
preparations do not grow. Copies of a value are not counted, so one test counts the
allocations of the transition instead: a first error moved at every level copies the value
once, not once per level. The shapes are 32 levels of shared `anyOf`, 40 of `oneOf` and 80
of a shared `allOf` that ends in a closed object, ten kinds of shared level over five such
bottoms, an expression union with a wrong leaf 64 operators deep, a ladder of two recursive
definitions 40 levels deep, values 80 levels deep that move their first error at every
level, and reference chains of up to 10,000 links. They run on a 2 MiB thread through
registration and installation, with and without a pending input, and most also through the
direct check, EvaluateSchema or admission. The previous controller took seconds to minutes,
or gigabytes, on these. Patterns that a backtracking matcher could not finish, such as
`^(a+)+$` on 64 letters and a `!`, finish here; the matcher's linear time is the `regex`
crate's guarantee. On the same 2 MiB thread, values 100 levels deep with 100 links between
levels, which aborted the controller before, are checked, and 1,000 levels are checked
directly and refused for their nesting at registration. Registration compiles a pattern that
100 alternatives of a login place reach once, and the end of a chain of 200 links that a
decided branch reaches once. A registration test varies the number of assertions and
the number of array items that share them. Another nests alternatives that name a
Pool at each of 20, 40 and 80 levels, with and without 20 unused properties per level.
A direct check counts work at 10, 100 and 1,000 levels for both a recursive schema and
a different schema at each level.

What remains is not refused. Work includes the branches at each reached location, the
names matched there and the diagnostics a caller requests, so many branches over many
values cost their product. The compiler cuts references at absent properties and other
unreached positions before handing the schema to the provider. This keeps a long chain
under an absent member out of both the entry and the checks that order its failures.
The counts cover the controller's walks, the positions the
validator compiles and the errors it returns, not the validator's own steps: its work
inside a check is held by these tests only through what they count and by their finishing
within the gate's time limit, so a slower release of the validator would show there only as
time. SCH-009's work grows with the distinct sets of places that
reach each position, which a chain that adds a new defaulted property at every link makes
quadratic in its length. There is no time budget for validation. A bridge result can be
larger than the request that led to it.

## Snapshot catalogs and project contexts (I2-03, first part)

[The package module](crates/controller/src/packages.rs) owns an immutable catalog of explicit
preinstalled snapshots plus a separately supplied built-in package. Its `resolve-project`
input derives schema scopes and resolves selections through each manifest's exact pins,
without I/O. SemVer comparison ignores build metadata; digests must match exactly. The core
address cannot be supplied as a snapshot, claimed by a submitted project, or listed as a pin.
External references require exports; local selections can reach private documents/items.
Missing or mismatched pins return invalid diagnostics without any fetch or installation.
The reply retains package identities and implementation items, including the provenance of
programs supplied as relative paths. No first-start object or its provenance is changed.

`project_digest` uses SHA-256 of RFC 8785 JSON, sorting only the contract documents by kind
and name in UTF-8 order, with the original submitted manifest. Runtime path expansion and
fixture metadata never enter it. The canonicalizer is pinned, and an independent digest test
covers number serialization and UTF-16 map-member ordering. Resolving also checks manifest
bindings, selected required scalar configuration places and plain tool coverage.

[The runner boundary](crates/conformance/src/packages.rs) strictly loads ordinary files,
adds the actual built-in package, and supplies directory URLs as evidence. Retained archive
and Package artifact bytes are hashed only as fixture evidence. The
[S1 vector](../conformance/language/packages/s1/case.yaml) resolves the filesystem, history,
and Agent packages and S1's project, with real computed pins and no state changes or intents.
Other vectors exercise accepted and rejected names, pins, exports, path expansion and digest
invariance. This input performs context resolution only; registration, object arguments,
object references and execution are described in the later sections, as is archive admission.

## Registration and resolving objects (I2-04)

[The registration module](crates/controller/src/registration.rs) adds `register-project`, carrying
loaded documents, their manifest, installed snapshots, the separately supplied built-in
package, a request and allocation evidence. It checks root's established registration path
and the additional authority for an existing owning Pool before returning object diagnostics.
A new Pool in the submission requires management authority alone (ACC-033).

Registration plans templates and objects privately and publishes them together only after
all checks succeed (SUB-003). Traversal is deterministic by family, name and document value;
nested slots use their names. Evidence supplies object IDs, revisions, record IDs and DL15
suffix candidates. Generated names retry collisions, including collisions with named objects
later in the submission. The reply lists every new object and each nested object's parent,
slot and declaration name. Rejections preserve all existing objects; existing-name clashes
report conflict, other defects invalid, after authorization (OBJ-023, OBJ-025, OPS-023).

Templates retain their schema environment, exact package identities and resolved implementation
items. Objects use that frozen context (NAM-009/010), assign whole argument/default values,
validate configuration, and resolve references only where reference schemas govern them.
References in configuration, standard fields and retained nested declarations hold kind/ID.
Ordinary maps with `kind` and `name` remain data. Inputs are removed from the stored object;
nested declarations retain their filled arguments for a future replacement (TPL-113).
Missing object references reject; missing template references are reported as notes (OBJ-008).
An omitted Type schema is unconstrained (CTR-004). Applied requirement arguments are checked,
default-filled and resolved through the Requirement's own context (CON-033, OBJ-009/021).
Instantiation checks retained package identities against the supplied installed catalog without
changing the frozen context (PKG-007). An object's `machine` and `runtime` references are
retained by ID. Standard argument names are
rejected under `arguments` even if the template declares an input of that name (OBJ-013).

S1 registers nine templates, six named objects and four nested Conduits. Objects are
registered, Conduits unopened, and no setup, run, call or external intent is made (TPL-116,
SUB-006). Placement vectors use the controller's Machine and the controller's own runner;
later sections describe the access, invocation and setup transitions. The earlier
`submit` input remains the protected-first-start compatibility path.

## Archive installation (I2-03, second part)

The [controller](crates/controller/src/source.rs) records the installation decision and any
provider call before the [daemon](crates/conduitd/src/archive_io.rs) reads the archive.
A ready claimant receives `fetch-package.v1` over its existing MCP stdio session. Without
a claimant, the daemon reads a regular file or makes a timed HTTPS GET with WebPKI roots,
without redirects, ambient credentials or content decoding. It releases the store writer
during I/O and queues requests for the same address and version, ignoring SemVer build
metadata. The controller checks the caller, source and catalog again before using the reply.
Restart ends an interrupted fetch without repeating it. Submit a fresh request to try again.

[Archive admission](crates/controller/src/archives.rs) consumes requested package identity, expected
SHA-256 and a fetching completion containing compressed bytes. It performs no I/O. The core
verifies the digest before decoding gzip/USTAR, checks member and link safety, and reads root
manifest/documents through the loader's pure interface using supplied built-in Schema contracts.
It rejects objects and mismatched manifest identity, then reuses the catalog resolver for
dependency, export, contract and implementation checks. Only success publishes an
`installed-archive` entry, retaining the virtual directory and regular-file modes in state.
Subsequent resolving and registration include these entries alongside supplied snapshots.

The profile's DL7 choice and [archive fixtures](../conformance/fixtures/install-archives/README.md)
document the exact dialect and reproduction command. The S1 vector compares all resolved
context fields before and after installing its three archives. Failed installs leave objects
and installed entries unchanged. Repeats and conflicting digests use the existing catalog,
even with an unavailable completion. The input represents archive admission; general
management request authorization, dispatch records and physical package storage belong to
the convention and shell inputs. As of 2026-11-10, public `install.v1` is implemented as
[Change a serving project](#change-a-serving-project) describes. No vector fetches a package
or runs a provider.

I2-05 adds the pure `access` and `list-tools` inputs and `access::tool_list_changes`.
Identity and whether authority can be read are supplied boundary facts. Each access reply
is a reason or a permit carrying the resolved consumer, caller, Conduit, target, operation,
default-filled arguments and filters. The access record is kept before the permit is returned;
no invocation is created or dispatched by this stage. The following invocation stage must use
it atomically with the same state. A later request always decides access again.

Tool publication reads registration's frozen contract contexts and resolved references, and
first-start objects use the supplied core contract environment. Each object's current list
is private and comes only from its open Conduits. The list-change helper compares established
states and returns notifications addressed to consumers; the shell delivers them to subscribed
streams. Supplied serving invocations retain `id`, `target`, `caller`, `conduit`, `state`,
optional `serving` and carried `filters`; `retirement_of` identifies retirement work for
ACC-039. They are trusted state, never caller-supplied trace metadata. The invocation stage
produces that state itself. These observations exercise access without claiming lifecycle
transitions or provider execution.


I2-06 adds `invoke`, `complete`, `cancel`, `recover` and `expire-outputs` in the pure core's `requests`
module. Access and invocation dispatch are one transition. The invocation index in `State`
is independent of records and survives serialization. Recovery ends interrupted attempts
unknown and emits no dispatch intent.
Results and reasons use IFC-025's envelope, with the prefix read from `spec/names.yaml` at
the boundary. Selected contracts are retained for output validation; attempt numbers reject
stale completions. Succeeded plain content is retained with outputs until explicit DL10
expiry. Reconciliation uses current ACC-033 authority and records checked evidence.

Dispatch, parameter-header repair and cancellation return intents only; the shell must
persist state and records before carrying them out. Control reconciliation uses REV-010
and current Pool or Fleet authority (ACC-033). Reconciling a setup or open records its
outcome and leaves readiness and grants unchanged. Records purge is
described under I2-08 below. The old core-tier request cases were retired (D-07). The
[finding log](https://github.com/shrav-k/conduit/blob/f1cb473493fbb7b8667686d6fdf639ae96579ec3/docs/proposals/first-build/log-increment-2.md#i2-06-request-endings-work-order-015)
records the admin’s narrowing of header repair and the return-review regressions.

I2-07 adds the pure `lifecycle` module. `invoke` now carries out `set-up.v1`,
`open.v1` and `close.v1` through the same access and
invocation index. Setup stores its parts with its invocation. Declared opens are
separate invocations, with the sending object's authority and the
original caller; runner actions are intents, not requests through invented Conduits.
A failed required part stops later parts and leaves successful earlier parts in place.

`setup-report` completes a start, inspection or stop. The built-in runner receives
the Instance, object and Machine IDs. An empty history permits a first start after
placement. Reuse inspects the current ID. A missing ID in a start reply leaves the
Instance unknown. The role materializes native identity only after commit and a
currency check. For a launch that needs its own secret, the controller checks access to
each Resource. Without a private delivery channel the run part ends unavailable (SEC-025,
LIF-044) before any read, provider restart or launch. The diagnostic names the bindings
and routes. A consumer's open git Conduit to a repository whose Type governs
`config.credential` plans that credential's read as the repository's own, through its one
open Conduit to the secret Resource (SEC-010, SEC-011). Without an enforcer the run part
ends unavailable under SEC-010, naming the consumer, git Conduits, repository and route.
Retirement preserves a Resource's home. Inspection shows the original
retirement invocation in `status.retirement`, its shutdown state in `status.shutdown`
and any removal blocker in `status.removal`. Only `purge.v1` can erase Resource data.
The Resource form takes `resourceId` and `revision` together and requires proof of
erasure from the provider. The separate `before` form applies only to earlier records.
Both forms require root's hardware confirmation through the admitted-client listener.
A Resource purge binds the placement and storage generation. A private native home
or an original Machine provider offering erasure can return an exact receipt. If a reply
is lost, inspect the invocation and retry with the same key and fresh confirmation.
A different or missing key conflicts while the outcome is unknown. Reconciliation
leaves the data claim in place. The old key reports that blocker. Use a new key and
fresh approval to finish removal or verify absence against the original intent.
A native retry checks the Resource ID, owning Machine, provider and storage generation
even when the Machine revision changes. Native removal restores missing owner permissions
on verified directories and records `ownerAccessRestored` on the provider call. On Linux a
directory without owner read permission needs `fchmodat2` (Linux 6.6 or later) or a
mounted `/proc`; without either the failure records `erasureCause:
owner-access-unavailable`. A refusal from the directory itself, such as an immutable or
append-only attribute, is reported as the kernel's own error without that cause. On
macOS such a directory is changed by name on its held, verified parent without following
links, then reopened and checked again.
A definite failure records `partialEffect` if permissions changed or an attempt
may have removed data, including any attempt that stopped with its intent still open.
A refusal over an earlier receipt reports that receipt's invocation. Each failed
invocation's row is kept when a new one takes over. Release any mounts and retry with a
new key and fresh approval.
Only a verified receipt clears the blocker. Unsupported storage stays unavailable.
A cutoff preserves both kinds of purge records and never removes Resource data.
Unregister refuses under LIF-035 while data remains. Empty removal needs no erasure signature.

Closing removes the Conduit immediately and records the consumer's lost reach without
changing its lifecycle or revision. Pending results still complete through their retained
invocation. Later requests check access again. Actor-authored resolved references remain
invalid. Full inspection is described under I2-08 below.

To reconcile an unknown retirement, send `reconcile.v1` through the original authorizing
target, or through `management` after removal or retirement of the owner. Supply the
invocation ID, `occurred` set to true and a description of what you checked, including
the relevant Instance state. The result confirms shutdown. The original record, any
unknown hook outcome and the provider's Instance history remain independent.

Setup propagates hook reasons and cancellation outcomes and collects every dispatched part
after retirement. Required parts prevented by retirement count as unsuccessful; no later
part starts. Instance observations record the reported state and time. Inspection masks
live status as unknown while the Machine is unavailable. Replacement configuration accepts references frozen by
registration while actor-authored IDs remain rejected.

I2-08 completes the records of registration and provider completion, adds `inspect.v1`,
revision-checked `replace.v1` and values-only `register.v1` through the invocation boundary.
Replacement uses registration's resolver with the new project's
contracts and manifest; it preserves the template ID and every old object's held context.
An equal replacement preserves its revision. Expected IDs are checked after authority and
input validity, with both IDs in a conflict diagnostic. The E08 fixture explicitly models a
trusted broker's onward request; its approval logic is provider evidence, not a controller policy.

Root can purge records with `purge.v1` and a `before` cutoff. The client API requires
hardware confirmation even when no records match (CNF-010). Without active trust the
controller reports unavailable before dispatch. No refusal creates a gap.

`export-records` is the profile's explicit record export boundary. It returns the exact ordered
CloudEvents, `gaps` and `complete`. Its optional `unreadable` IDs simulate a temporarily
unreadable range without deleting it. Record purge keeps permanent `object-change`
certificates with `action: records-purged`, the cutoff and the IDs and sources removed.
Object and template inspections include the resolved declaration, packages, all matching
records in source order, `recordGaps` and `recordsComplete` (REC-006). Objects also show
lifecycle and observed status, conditions and the complete `unreconciled` list from invocation state.
The controller lists every known gap in its single source even if it lost the association
with the object. It sets `recordsComplete` to true exactly when `recordGaps` is empty.
Neither inspection nor export initiates repair or provider work.

The runner validates every emitted and retained record against the actual `record.v1`, then
checks applicable invocation fields, provider subjects and access before dispatch. Inspection
records and unknown invocations are checked as exact lists, including after purge. Each `D19`
line contains a case and step, serialized UTF-8 JSON bytes of the record array and invocation
index separately, their signed growth since the preceding step, and each invocation's bytes,
keyed status and outcome. A one-based ordinal identifies each invocation within its case.
The runner reports record-gap metadata separately. The counts measure the serialized
representation, including retained outputs and held contexts. Storage costs can vary by
backend. An empty array occupies two bytes. Purge leaves prior invocation
entries and retained results intact; there is no key expiry, and no compaction but the held
copy an ended invocation drops (order 311).

The return review validates successful built-in outputs against their core contracts and
checks supplied keys on outer access/ending records independently of invocation correlation.
Template inspection omits status, as LIF-012 gives a template no lifecycle state. Keyed
successful registration/replacement repeats return their retained result without reapplying
state-changing preconditions, after current authority checks. Registration results use
`object.v1`'s portable nested `object`/`name` fields rather than internal storage fields.

## Integrated S1 and the shell boundary (I2-09)

The old core-tier S1 case and its inventory were retired (D-07). The
[register of promises owed a case](../conformance/owed/README.md) records the cases
later orders owe, and the runner checks it on every run.

[CONFORMANCE.md](https://github.com/shrav-k/conduit/blob/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/engine/CONFORMANCE.md) documents implemented and pending DL choices. The
[increment 3 handoff](https://github.com/shrav-k/conduit/blob/f1cb473493fbb7b8667686d6fdf639ae96579ec3/docs/proposals/first-build/increment-3-handoff.md) lists the inputs,
intents, completions, consumer tool contract and shell work items as increment 2 left them.
At that handoff, archive admission lacked the complete `install.v1` request workflow, and
public retirement/stop-run paths still needed core work. Orders 025 and 027 supplied those
paths on 2026-11-10; [Change a serving project](#change-a-serving-project) gives the commands,
and CONFORMANCE.md states what remains unfinished.

## Consumer HTTP adapter (I3-03)

The Instance listener verifies the Bearer audience and Origin on each request.
It presents only the current tools of the authenticated Instance. Active stores
expose no root Interface or records endpoint there. An admitted client uses
the private socket and proves each request separately (IFC-061, IFC-062).

A stop allows existing calls to finish during the grace period (OPS-037).
For a ready Resource with a program, recovery uses the sender and caller of the setup that
last started it, even when that setup retried an earlier key. Once a later launch may have
taken effect, recovery cannot use the earlier setup. Until the guard process exists,
a refused or failed native launch leaves the earlier proof valid. That proof also holds
if the guard returns the reserved program-not-started status before execution.
That proof alone never authorizes restarting an already ended Instance. Without such a report, a failed
MCP initialization leaves the launch uncertain, even if the runner stops the process
or its lease ends.
If proof is incomplete or the sender lacks a current Machine grant,
recovery refuses the start. A fresh private read uses native store discovery.
A secret store has no Instance to restart (SEC-005). A retained waiter can still
report the refusal of the runnable Resource setup it depended on.
An explicit setup during a restart reports conflict (REV-014). Wait for the restart to end
before requesting setup again. After an uncertain launch, request explicit setup with
current Machine permission.
A ready Agent waits for explicit setup. On shutdown the controller ends every run.

Registration checks the registrant's `register.v1` grant to the Machine for each placed object.
An actual start, including one for a retirement hook, checks the sender's `set-up.v1` grant
before reading launch secrets. Inspection shows these permissions. Neither is a callable
Machine tool. Root can close its own Machine default through `access.close.v1`. Running
programs continue. A new placement requires another open grant. The default scripted
HTTP tests cover A/B tools and calls, durable records, cancellation and T7's close and explicit
replacement followed by setup. These tests use scripted implementations and make no model calls.
See [CONFORMANCE.md](https://github.com/shrav-k/conduit/blob/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/engine/CONFORMANCE.md#consumer-server-order-022) for these boundaries.

## Runnable Agent packages (work order 023)

> These examples document the earlier helper CLI. Direct store selection is retired.

[Live S1](examples/s1/README.md) replaces the registration-only Agent fixtures with the
standalone [Claude Code](../packages/agent-claude-code/README.md) and
[Codex](../packages/agent-codex/README.md) packages. Each crate builds and packs on its own.
`conduit install --store DIR ARCHIVE#SHA256` admits each archive through the serving controller;
`conduit submit --store DIR PROJECT_DIR` then registers and sets up the project. The CLI checks each
compressed archive's digest and leaves package admission to the core; it does not rewrite
project pins. Pins in a live working copy must match the generated host archives. The checked-in
example instead pins portable metadata-only archives for the registration vector.

Setup starts wrappers only. `conduit call --store DIR turn-a.turn.v1 '{"message":"..."}'`
and the corresponding turn-b tool are explicit model-work requests through authorizing
Conduits. The same request can use `conduit call --store DIR turn-a.turn.v1 --arguments-file PATH`,
with `-` for standard input. No real client was run by order 023. Its default release tests build
both standalone packages, exercise unmodified archives through the CLI, then install test archives
with the explicit scripted-client argument and run S1's two Agents through the actual runner/HTTP
server. A scripted filesystem supplies local commands in this test; each Agent makes a controller-recorded
request with its own run identity. This needs only crates and loopback networking.

The admin subsequently ran the real clients on 2026-11-10; the
[closeout results](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/first-build/increment-3/closeout-results-2026-11-10.md)
record T1, T2 and T7, project-instruction exclusion, refused outside-file reads, request
records and shutdown observations. Access remains mediated, with both Agents and the controller
running as one operating-system user. Codex still reads its home's `AGENTS.md` (finding 3-07).
Account-service refusal, incoming peer-message refusal, reach inputs set true, Codex's own
tool list and independent proof of conversation continuity were not shown in that closeout.
On 2026-11-10, the admin settled finding 4-06: Codex's six `collaboration.*` tools remain,
but a spawned sub-agent in its trial had no shell, could not read outside its sandbox and
was refused a write by the read-only sandbox. Controller requests carry the parent Agent's
credential. This permits parallel model work within that Agent's access; see
[CONFORMANCE.md](https://github.com/shrav-k/conduit/blob/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/engine/CONFORMANCE.md#i4-02-startup-repair-retirement-parts-and-inspection).
The other unshown checks carry forward.

## Change a serving project

> These examples document the earlier helper CLI. Direct store selection is retired.

As of 2026-11-10, orders 025 to 028 supply the commands below, help for every command and
nonzero exit status for any unsuccessful result. Use `install` to install an archive and its
missing dependencies before registration. `submit` requires absolute
fetch and program values: a request carrying documents has no submitted directory against
which to resolve them (SUB-010, finding 4-03, ruling 52).

These commands are requests of `conduitd run`, as the root Interface. Keep it running in
another terminal. `register` remains the command for first registration; `submit` adds a
project to the serving store and explicitly opens its new root Conduits and sets up its new
objects. Each request prints one JSON result line, including revision inspections.
After startup setup and listener binding, `conduitd run` prints one ready line of the form
`{"ready":{"store":"STORE","url":"http://127.0.0.1:3000/mcp"}}`, where STORE is the store's
canonical path; parse it as JSON, since the order of its keys is not fixed.
Before printing it, `conduitd run` replaces `context.json` in the per-user directory
with the canonical store path, URL and the line printed by `conduit --version`. The context
stays after `conduitd run` exits. A context write failure is reported on standard error and `conduitd run`
continues.
A failed startup setup leaves `conduitd run` listening so a missing Conduit can be submitted and the
object set up through it with `call`.

`install`, `submit`, `replace`, `retire`, `unregister`, `inspect`, `pending`, `answer`,
`sign-in`, `records`, `tools` and `call` use that context when `--store DIR` is omitted. They
verify that the initialized store fixes the recorded URL and that the controller there answers as
that store's root, then print the context file, store and URL on standard error. If the context
is missing, invalid or stale, they exit with status 2 before sending the command and say to
start `conduitd run` or give `--store DIR`. An explicit `--store DIR` bypasses the
context. `register` requires `--store`; `conduitd run` reads its startup file.

`conduit inspect --store DIR` works while serving as root MCP inspection requests, and locally
when the store is not held. `conduit inspect --store DIR --setup` shows each object's last setup
outcome and any parts that did not succeed. The full object rows include a CLI-only
`consumedConduits` list beside `result`: declared and standalone Conduits with name, target and
open boolean, projected from the authorized `inspect.v1` result's `inventory.consumes` (LIF-013).
The inventory also returns incoming Conduits, opening provenance and visible Conduit tombstones,
with scope for Interfaces
and Agents and administrators for Pools. Templates and Conduits have no inventory. Enumeration
and route selection use a read-only snapshot, and each request rechecks authority; inspection
across multiple objects is not atomic with concurrent changes.

`conduit pending --store DIR` lists, through `conduitd run`, the pending actions raised at root,
one JSON line each, as `list.v1`'s `pending` output gives them, and prints nothing on
standard output when none is raised. `conduit pending --store DIR --agent NAME` limits the list
to actions naming that Agent. `conduit answer --store DIR ACTION ANSWER` answers
one of them through root's Conduit to the target that authorizes inspection of its
subject (PND-009): a setup action takes `dismissed`. It answers only an action it finds
raised at root, and only of the setup kind in this build; for any other it sends nothing
and says so. After any other command whose last result through `conduitd run` counts unanswered
actions at root, the command line says how many on standard error and names
`conduit pending`. `conduit sign-in --store DIR Resource/NAME [--login NAME]` signs a login
Resource in through `conduitd run` and root's Conduit to the Resource's owning Pool,
declaring URL elicitation and, with `--login`, asking for one of its Type's stated logins,
which the controller refuses before any part where the Resource's sign-in hook is plain;
without it, the hook chooses among the Type's stated logins. Only a login Resource signs in.
An Agent never does: it uses the login through its declared login Conduit (LGN-013). The
browser behavior below is transitional until device-code sign-in lands (V-17d). It shows the
controller's message and the full URL on
standard error, opens the browser only after you type `y`, and retries each time you press
Enter, until the controller answers: signed in, failed where you type `n` or input ends, or
ended once the URL action's wait ends (DL18). It prints the result as one JSON line and
exits 0 only where the sign-in succeeded. It carries no return from another machine (order
051b-3, with the keyed release). An interrupt at the prompt leaves the sign-in waiting until
that wait ends, and an interrupt while a call is in flight cancels the sign-in and each part
in progress, so a new `conduit sign-in` may follow at once.

```sh
conduitd/target/release/conduit install --store /tmp/conduit-live-store \
  conformance/fixtures/s1/archives/filesystem-0.2.0.tar.gz#afecd6b9c2c59144853957fbd0acee63e3528d2ace080ed6d650e69271357f11
conduitd/target/release/conduit submit --store /tmp/conduit-live-store /absolute/new-project
conduitd/target/release/conduit replace --store /tmp/conduit-live-store \
  /absolute/edited-project Conduit/directory-read
conduitd/target/release/conduit retire --store /tmp/conduit-live-store Resource/old-directory
conduitd/target/release/conduit unregister --store /tmp/conduit-live-store Resource/old-template
```

`install` reads the archive's manifest for its address/version, verifies the supplied digest,
and requests public `install.v1` with an absolute file URL. Filesystem 0.2.0 describes a
registry implementation, which this build refuses to run under D-51. Its
[fixture README](../conformance/fixtures/s1/README.md) gives the retained archive's measured
pins and form. Existing objects keep the versions they resolved; history keeps 0.1.0.

`replace` reads the selected template from the directory and submits it with that project's
manifest/contracts at its inspected revision. Existing objects keep their held definitions.
Closing a declared Conduit or lifting its tombstone never recreates it.

`retire` closes target Conduits at once and requests shutdown. Confirmation closes the
object's remaining Conduits and removes an eligible object. A Resource with retained data
stays retired and inspectable. Inspection shows its shutdown and removal blocker separately.
`unregister` requires the current revision, refuses retained Resource data under LIF-035
and reports conflict for a live object without retained data. Only `purge.v1` can erase
Resource data. Before unregistration removes an object, the controller requests one last
stop for each retained Instance ID from the original provider, regardless of state (LIF-036).
Both operations preserve records. A tombstone holds the name until an authorized `lift.v1`
through `access`.

The controller cannot verify storage at a provider or on another Machine until V-22
supplies that proof. A Resource whose storage is uncertain stays retired and blocks
retirement and unregistration of its Machine (MCH-006), even after a loss declaration.
The local runner removes temporary homes only after a committed removal identifies the
Agent, Interface, Hook or Machine by ID. It leaves unrecognized directories alone.

A missing serving controller makes every command above exit nonzero.
