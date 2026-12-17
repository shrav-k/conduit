# Conduit app

This first-party Interface package targets root. The app needs its own admission
as a client of the existing root Interface. The [template](contracts.yaml) grants
nothing. A client attached to root can confirm anything root can through that same
admission (owner, 2026-12-16). The controller checks every request and required
signature. The current windows offer reads. Use the CLI for control until native
writes and approvals are available.

The desktop build opens Dashboard in Interact with no connected client. It shows
why local access is unavailable. The installed app still needs admission, a verified
request provider and a current inventory.

## Using the reader

With an authorized observation, Dashboard counts distinct eligible actions. The fixed
Fleet strip shows the same Interface inbox. The projection has no Fleet attribution
for these IDs. Inspect a card for its current status, then press Escape to return.
Inspection-only delays carry no answering right. A disappeared action with no proved
result stays under **Needs checking** alongside unresolved requests for this window.
An explicit lookup checks the original invocation without repeating it.

Select a Fleet from the rail. **Back to last Fleet** requires a fresh list entry with
the same immutable ID. Rust checks its revision during inspection. The Fleet view shows
a snapshot of listed Agents. It has no live journal. Declared isolation alone cannot
establish enforcement.

**Read forms** offers List objects, Inspect object, Store size, List issues and Read issue
where available. Choose **Omit** to leave an optional parameter out. A null value and
an empty string have distinct encodings. **Run read** submits only a generation, form
handle and numbered field edits. Rust resolves the operation and checks the export,
read class, route, selection and schema in the [reader](src/client.rs).
On focus, ordinary edits survive a refresh for the same client and matching form
schema. Choose an inspection target again from the refreshed list.
Withheld controls explain the deciding rule. A successful read proves only that read.

## Rust boundary

The native host supplies an independently verified snapshot of the selected installation,
admission, root Interface, objects and open local Conduits. Pass an owned client
and snapshot to `Session::from_client`, or use `Session::connect` with the matching
credential and private socket. The session checks the installation, client and
Interface against the pinned connection. Only
[conduit-client](../../conduitd/README.md#client-api) handles the connection and proof.
The snapshot selects a route. The controller decides the request and each disclosure.

1. Keep the `Window` returned by `Session::open` in Rust. Pass the actual invoking window's
   identity to each method. Opening a replacement supersedes the old generation.
2. In the main window, request a `Form` by `Read` and send `Command::Submit` with its opaque
   handle and field entries. Each field number belongs to that form. Omission and null
   differ. Supply numbers as text. Inspection accepts only a listed selection. Rust looks
   up its kind, name, ID and revision, sets `expectedId` and checks the returned identity.
3. Use `Inbox` for distinct eligible action IDs and `Detail` for fresh status by handle.
   Inspection-only delays never add to the inbox. `Clients` uses the typed root read.
   The pinned management template still omits it, so the actual route is unavailable.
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

Keep `needsChecking` separate from the inbox. `Check` uses a saved handle for a read-only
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
`remove-client.v1` still carries a temporary root marker, while IFC-064 row 2
and CLT-009 also allow the affected Interface and its steward to request removal.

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
allow `npm ci` to fetch missing archives from the npm registry using
[the lockfile](ui/package-lock.json). Include the development tools and
the optional esbuild binary for this platform. Once that cache is populated,
the same install can run with `--offline`. The checks themselves run offline.

```sh
npm --prefix ui ci --include=dev --include=optional --ignore-scripts --no-audit --no-fund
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
