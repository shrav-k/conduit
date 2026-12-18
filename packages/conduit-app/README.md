# Conduit app

This first-party Interface package targets root. The app needs its own admission
as a client of the existing root Interface. The [template](contracts.yaml) grants
nothing. A client attached to root can confirm anything root can through that same
admission (owner, 2026-12-16). The controller checks every request and required
signature. The current windows offer reads. Use the CLI for control until native
writes and approvals are available.

The desktop build can resume an independently admitted selection. First use is
on hold. The CLI must first support issuing the expiring invitation for an existing
root (CLT-013). The app also needs the shared client's combined request and hardware
confirmer enrollment path. The reader cannot found an installation, borrow the
CLI's admission or enroll a client. A missing selection leaves it offline.

First use requires a private native handoff outside both webviews. Verify the
installation, root ID, purpose, device kind, nonce, expiration and fresh reserved
client ID before proving possession. Compare the pending reference and fingerprint
privately. Another active root client must admit the exact request. The request
provider and the hardware confirmer have distinct keys. Keep the CLI available
and repeat admission for a changed program. Do not provision a selection by hand.

## Using the reader

Dashboard opens in Interact. Opening, returning to the window, reconnecting,
pressing Refresh and each visible minute request a fresh snapshot. Overlapping
refreshes share one follow-up. The header identifies the installation, client
and Interface. A failed inbox read leaves the previous check dated and stale.

- **Waiting on you** counts distinct eligible action IDs across the Interface.
  A Fleet strip uses only disclosed subjects. An unplaced wait stays on Dashboard.
  Inspect the current status by ID. Inspection-only delays confer no answering
  right. Disappearance alone proves no outcome.
- **Needs checking** counts distinct unreconciled invocations across inspected
  objects. Historical unknowns and local request lookups stay separate.
- **Failed** counts distinct failed invocation attempts in the loaded filtered
  Records. Missing attempt identity or a gap prevents a complete count.
- **Running** and **Ended** need observed Instance IDs. The installed producer
  does not provide those yet. A placement or a running condition cannot supply
  one. Ended work is hidden until selected.

Select a count to filter its rows. **Command** searches loaded places, objects,
the next wait and available reads locally. Select a Fleet or Agent to see activity
linked by disclosed IDs. Open an inspector and press Escape to return to its row.
Related Conduits retain their own IDs. A visible endpoint needs its own authorized
inspection route. Machine facts keep their source and heartbeat when supplied.
The reader distinguishes placement, reachability and effective availability.

**Settings · Connected clients** shows CLT-005 names, IDs, device kinds, states
and last use for the selected Interface. The contract supplies no admission time.
Use the CLI for changes. A frozen client needs explicit thaw and a fresh check.
A paused admission requires root review.

**Read forms** offers List objects, Inspect object, Store size, List issues and Read issue
where available. Choose **Omit** to leave an optional parameter out. A null value and
an empty string have distinct encodings. **Run read** submits only a generation, form
handle and numbered field edits. Rust resolves the operation and checks the export,
read class, route, selection and schema in the [reader](src/client.rs).
On focus, ordinary edits survive a refresh for the same client and matching form
schema. Choose an inspection target again from the refreshed list.
Withheld controls explain the deciding rule. A successful read proves only that read.

## Rust boundary

The [installed reader](src/installed.rs) checks the protected public selection
in the app's private data directory. It binds the controller, Interface, client,
absolute socket and executable digest to a distinct request-provider reference.
It checks for changes before each request and at delivery. Only
[conduit-client](../../conduitd/README.md#client-api) handles the socket, peer
checks and fresh proofs. The controller decides each request and disclosure.

The installed reader checks the root inventory with List and Inspect through
the declared management route. Contract rows and templates supply no lifecycle
bindings. The current controller's List projection omits revisions and owners.
Until it supplies those facts, the reader withholds reads that depend on them,
including Connected clients when management lacks a revision. A verified inbox,
action details and filtered history remain independent. Loss of a grant or
operation invalidates the session. The [snapshot](src/snapshot.rs) uses the same generated
forms and typed reads as explicit requests. Each refresh samples at most 32
action details, 32 object inspections and eight filtered export pages. The
inbox includes all eligible IDs. Missing details can be requested explicitly.
If the controller refuses a detail under PND-009, the reader drops that action.
Its outcome remains unknown. Refresh checks eligibility again.
A final gap-free page is required for complete history. No time range or
lifetime total is inferred.

1. Keep the `Window` returned by `Session::open` in Rust. Pass the actual invoking window's
   identity to each method. Opening a replacement supersedes the old generation.
2. In the main window, request a `Form` by `Read` and send `Command::Submit` with its opaque
   handle and field entries. Each field number belongs to that form. Omission and null
   differ. Supply numbers as text. Inspection accepts only a listed selection. Rust looks
   up its kind, name, ID and revision, sets `expectedId` and checks the returned identity.
3. Use `Inbox` for distinct eligible action IDs and `Detail` for fresh status by handle.
   Inspection-only delays never add to the inbox. `Clients` uses the typed root read.
   This read requires the management route to list `list-clients.v1`.
4. A Records window accepts only `Records` and `Next`. Rust keeps the filtered export
   continuation. Completeness requires the controller's final mark and no gap on any page.
5. Deliver `Report` directly in the callback to `Session::read`. The callback runs under
   the delivery lock. Do not reenter the session, queue a broadcast or cache a private
   result. A newer request supersedes the older callback. Close a discarded window.
   Invalidate the session before changing identity or replacing the snapshot and on
   revocation or freeze. Clear visible state and reopen only after fresh authorization.

The two display roots are [Form](src/forms.rs) and [Report](src/results.rs).
`Report.actor` identifies the selection, including on an unauthenticated request.
When a first read fails without revoking access, the window labels the selected
Interface without claiming a verified caller. An unreadable request or unreadable
admission state may have no Interface echo. A success always needs a matching echo.
`outcome.state` distinguishes accepted work with its task ID, completion, controller problems
and local results. A local result distinguishes an unread reply, a replaced socket,
unavailable access, withheld data and an uncertain send. A controller problem gives
its rule, status, type, title, permitted tier and reviewed detail. Unrecognized
text stays local. [View](src/views.rs) projects specific fields. IDs, revisions, byte totals
and attempt numbers stay strings. Only text rendering is appropriate for display data.

Keep the window's `needsChecking` separate from the inbox and inspected invocation
totals. `Check` uses a saved handle for a read-only
lookup of the original invocation. It checks the returned authority and omits retained
outputs. A session keeps the client's correlations in memory only, confined to
their originating window generation. An uncertain send needs a lookup. An unread
passive reply has no effect to reconcile and can be read again. Both retain IFC-062
if the client discarded a mismatched reply. Replacing the
socket invalidates the session. A pending task exposes only its ID. The typed
result decoder, private input and native review stay outside the page.

Root's grants are independent of the read catalog. Rust must obtain any future
act's terms from the controller by ID and keep native inputs and signed approvals
outside page commands. No native admission, write or approval flow ships here.

## Native boundary

The [command list](src/commands.rs) feeds the Tauri app manifest. The
[permissions](permissions/reader.json) and separate capabilities apply to exact local
window labels. Rust also checks the paired window and webview labels, rejects unknown
fields and compares the installation, client and Interface before opening the
reader and again at delivery.

| Window | Commands | Scope |
| --- | --- | --- |
| [main](capabilities/main.json) | `refresh`, `select_entry`, `submit_read`, `open_records` | Inbox, detail or lookup by handle, generated reads and the current Records reference |
| [records](capabilities/records.json) | `records_page` | First page and then the bound generation and continuation only |

Records opens on filtered Interface records for a list, or one observed invocation for
a selected read. A Fleet inspection can show its own invocation, never a whole Fleet
history inferred from row text. Missing invocation evidence withholds that link. Each
row retains its source and ID. A gap anywhere prevents a complete result.

A native host supplies one verified session and matching identity to `Reader::new`.
Keep that selection fixed. Invalidate before any authority change and discard the
windows. Each response goes directly to its caller. A new refresh invalidates old
forms and inbox action handles even if the refresh fails. Inspection requires a
fresh list. The host alone creates Records.
There is no review, signing or write command.

## Operation inventory

The [operation table](tests/fixtures/coverage.tsv) covers versioned exports and private
exchanges. Each row names its source, binding, route, caller, effect, protected
content, confirmation source, view, CLI comparison, owner and test. Reviewers
choose `expose` or `withhold` and write a reason for every operation.
The [verb index](tests/fixtures/cli.tsv) separates the current CLI and daemon
from planned cuts B1 through B3. The table lists named verb comparisons where
available. Otherwise, `call` and `B1 call` compare by exact qualified export.
An exposed row describes a reader projection. No row proves live parity.

The [contract checks](tests/inventory/contracts.rs) follow qualified operations
through capabilities to the Types that offer them. A slash separates possible
targets. The applicable rule determines which grants a request needs, including
combined grants under ACC-033. The table records `reservedToRoot` and
`destroysData` from each Operation separately from the caller. For example,
`remove-client.v1` has no root reservation. IFC-064 row 2 and CLT-009 determine
when root, the affected Interface or its steward can request removal.

The verb index labels excluded exports **no CLI**. Only the controller can call
the Machine's provider under IFC-055. No Conduit lists `start-instance.v1`,
`inspect-instance.v1` or `stop-instance.v1`. The app withholds all three,
including the inspection read. B2 needs visible Instance facts for its list
and a separate request under placement authority for a start. The management
stop reserved to root under INST-018 also requires a separate request.

The app withholds `set-secret.v1`. Only the controller dispatches this irreversible
write to the store program, through no Conduit. The separate private
`/client/secret-write` exchange requires a client of root and hardware confirmation
of the exact replacement under SEC-026, CNF-010 and CNF-014. The reader offers
neither path.

The [test decoder](tests/decoder/lib.rs) compiles the client's own modules as a
development dependency. This lets synthetic tests feed the public problem vectors
through the private response decoder without opening a connection. The packaged
app uses the public client alone.

The [catalog](src/catalog.rs) generates page forms only for reviewed ordinary reads
under IFC-033. The client lacks a typed `invite-client.v1` request and invitation
code read. The inventory marks these gaps under IFC-064 and IFC-068.
List prefers the declared management Conduit. Inspection needs management or the
specified owning Pool or Fleet under ACC-033. Store size needs a grant to the store.
Issue reads require a unique Resource route listing the exact tracker export. The host
must verify its package and supply the reviewed contract file digest. The digest of an
archive covers different bytes. Where identity, revision, grant or package evidence
is missing, withhold the read. General route discovery and retired-owner fallback remain
unavailable.

Input and output schemas are bundled offline. The field tree and descriptor share the
same input. The model supports nested objects and arrays, typed scalar fields, string
choices, nullable fields, alternatives, presence constraints and bounds. A template
can further constrain a control under TPL-010. The resolver keeps both constraints,
and read forms exclude all controls. Unsupported shapes stop form construction.
The limits are 256 fields, depth 12, 1,024 input values and 64 KiB of text.

## Portable checks

Run inside this directory with the pinned Rust toolchain and crates already
fetched. The [local gate](../../tools/gate.py) runs the first three checks
offline. Changes under `spec/` or to a package's `conduit.yaml` or
`contracts.yaml` also select the app because its inventory reads those files.

```sh
cargo fmt --check
cargo clippy --locked --offline --all-targets -- -D warnings
cargo test --locked --offline --release
cargo tree --locked --offline --edges normal
```

Run the UI checks separately with Node 26.13.1 and npm 11.20.0. Keep npm
settings, cache and browser data in isolated scratch. On a clean checkout,
use a populated offline cache for [the lockfile](ui/package-lock.json), including
the development tools and the optional esbuild binary for this platform.

```sh
npm --prefix ui ci --offline --ignore-scripts --no-audit --no-fund
npm --offline --prefix ui run typecheck
npm --offline --prefix ui run contrast
npm --offline --prefix ui test
```

[Inventory tests](tests/inventory.rs) compare the table with the current core
and installed package contracts, client bindings and CLI. Review the row and
projection whenever an operation changes. Add a decision and reason for each
new export, and remove rows for vanished exports. Unrelated edits to shared
files require no table update. Run
`cargo test --locked --offline --release --test inventory` to check the result.

[Cases](tests/fixtures/cases.rs) use public synthetic exchanges and
[local replies](tests/fixtures/replies.json) with [independent expectations](tests/fixtures/expected.json).
The responder exists only in test builds. No test opens a socket or uses a key provider.
Native custody, admission and installed window checks still require separate evidence.

The [generation test](tests/types.rs) parses only allowlisted display and edit types
with pinned syn. Unsupported Serde mappings fail. The [binding tests](tests/reader.rs)
compile the reader modules with their test-only responder. Their form snapshots replace
random handles with stable test names. After reviewing a producer change, regenerate
with the two commands below, inspect the diff and rerun the checks.

```sh
cargo test --locked --offline --release --test types regenerate -- --ignored --exact
cargo test --locked --offline --release --test reader regenerate -- --ignored --exact
```

For visual checks, provision the locked Chromium headless shell once with
`node ui/tests/install.mjs`. Run `npm --offline --prefix ui run visual`. The
[replay](ui/tests/visual.mjs) serves the built assets in memory. It compares the pixels
and accessible tree of two runs in the same environment. Local captures stay in
`ui/test-results`. Browser checks cannot establish installed focus or VoiceOver behavior.

## macOS checks

Build the UI with `npm --offline --prefix ui run build`, then run
`cargo build --release --locked --offline --features desktop` on the Mac.
[Portable policy tests](tests/policy.rs) resolve the application grants for macOS.
Compare the native generated permissions with the matrix above. Check the built assets,
CSP, navigation, drops, pop-ups, keyboard focus, VoiceOver, window isolation and loss
of authority separately on an installed candidate with synthetic observations.
