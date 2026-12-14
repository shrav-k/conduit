# conduit-store-sqlite

This crate keeps one JSON object and one string map in a SQLite file. Each commit
writes only the rows that changed, and a read returns the exact document bytes
last committed. The crate knows no host data types. `conduitd` keeps its store here when
`conduitd.yaml` says `store: sqlite` (D-36).

The public API is in [src/lib.rs](src/lib.rs):

- `Store::open(dir, marker)` opens the writer handle. The caller holds its
  writer lease for the handle's lifetime; this crate takes no separate lock.
- `read()` returns `Option<Committed>`, with `document: Vec<u8>` and
  `output_times: BTreeMap<String, String>`. Every read uses the tables.
- `marker()` returns the stored list of string pairs. Only creation stores the
  marker passed to `open`; its order and repeated names are preserved.
- `commit(document, output_times)` commits both together and returns
  `Written { written_bytes }` or `CommitError { outcome, message }`.
- `erasing_commit(document, output_times)` commits the same way, then erases (the erasure
  rule below). It erases even when the commit changes nothing.
- `read_only(dir)` returns `Option<ReadOnly>`, containing the commit and marker
  from one read transaction, without requiring the writer lease.

**Store directory rule.** The directory must already exist; `open` never creates
it. A missing database stays missing until the first commit. A refusal says
whether the directory was missing, had another file type, or could not be checked.

`written_bytes` counts the logical bytes of affected rows: UTF-8 text and raw
bodies at their byte lengths, integer columns at eight bytes, and null at zero.
It includes the counter, the old row contents for deletes, and the whole row for
an order-only move. It does not measure
SQLite pages, filesystem traffic, or internal erasure bookkeeping. A commit that
changes nothing returns zero and does not raise the counter. An unchanged erasing
commit still rebuilds the database.

## Mapping and order

**JSON document rule.** The document must be one JSON object.
[src/document.rs](src/document.rs) splits each top-level member by its shape.
An array becomes rows keyed by the SHA-256 of each element's bytes plus its
duplicate occurrence number. An object becomes rows keyed by member name. Scalars
stay in a skeleton that preserves top-level member order and empty containers.
Element bodies stay as raw JSON, including deeply nested values.

**Byte-exact document rule.** A read rebuilds compact separators, keeps array order, and sorts object members
by the bytes of their names. Names are encoded by serde_json. Before writing, a
commit rebuilds its input and compares bytes. If they differ, it refuses with
`NotLanded` and the first differing offset. Duplicate top-level or object-member
names, unsorted object members, and extra separator whitespace are refused.
Whitespace inside an opaque element body is preserved.

**Row-shape rule.** Array rows must have order keys and object rows must not.
A refusal identifies the field whose rows disagree with the skeleton.

[src/order.rs](src/order.rs) assigns fractional order keys over `0-9A-Za-z`.
Surviving rows keep their keys along a longest increasing subsequence. Other
elements receive keys between their neighbors. Appends advance a length-prefixed
integer, so repeated appends keep short keys. Without equal elements, a single
insert, delete, or move writes at most one entry row; an element edit deletes its
old content key and inserts its new one, at most two rows. A move updates only
the order column.

When an array holds equal elements, a change can write more rows than those bounds.
Equal means byte-identical JSON bodies. The position-derived `#n` suffixes stay in
use. For a single insert or delete, at most one extra row is written for each
later element equal to the inserted or deleted element. For a single move, at
most one extra row is written for each equal element crossed by the move. For a
single edit, the two-row bound gains at most one row for each later element equal
to the old body and each later element equal to the new body. These are entry-row
bounds, excluding the counter and any separate field or string-map changes.

The unaffected content identities still form an increasing subsequence, so at
most the affected identities need extra order updates. Tests exhaust all single
inserts, deletes, moves, and edits over arrays of length zero through five with
three distinct bodies. Deleting the first element of `[1,2,1]`, inserting `1`
before `[2,1]`, and moving the first element of `[1,2,1,3]` to the end each write
exactly two rows. Each read remains byte-exact.

## Files, tables, and settings

**Store file rule.** The store uses `state.db` and SQLite's `state.db-wal` and
`state.db-shm`. The database must be a regular file. Writer and read-only opens
check with `lstat`, name any other file type found, and use `NOFOLLOW`. Neither
passes SQLite's create flag for `state.db`.

**Store mode rule.** The database must have mode 0600. A refusal names the mode
found and the expected mode.

**Store meta rule.** `meta(key, value)` stores format, layout, and counter as text.
The format must be `conduit-store-sqlite/1`, and the layout must be `1`. A missing
meta table or required row is reported as "not a Conduit store". Other read
failures name the meta read and preserve SQLite's error; a wrong value names
what was found and expected.

**Store layout rule.** Layout 1 requires `marker(position, key, value)` for the
host's pairs and one `skeleton(id, body)` row with identifier 1.
`entries(field, key, ord, body)` has a primary key on `(field, key)` and an index
on `(field, ord)`. Names and order keys are text with binary collation; bodies
are blobs. `strings(key, value)` holds the string map as text. Integer positions
and the skeleton's identifier use SQLite integer columns. Read failures name
the required row or table and the failing read step.

**Store setting rule.** Creation sets `auto_vacuum=INCREMENTAL` before the tables and `journal_mode=WAL`.
Every database connection sets `synchronous=FULL`, `fullfsync=ON`,
`checkpoint_fullfsync=ON`, and `secure_delete=ON`; the writer then checks all six settings.
Locking stays normal, and the default five-second busy timeout stays in place. Only an erasing
commit runs `VACUUM`.

**Erasure rule.** A removed or overwritten value can survive in free page space until the next
erasing commit. Once it returns `Written`, no store file holds a value removed or overwritten
by that commit or an earlier one. `secure_delete=ON` zeroes deleted cells and freed pages,
but rebalancing can leave old copies in a page's unused space. Every writing commit runs a
TRUNCATE checkpoint that must report busy 0 and log 0 to empty `state.db-wal`.

An erasing commit writes an `erasure-owed` row in `meta` in the same transaction as the data
change. It then runs `VACUUM` to rebuild the database from live rows and attempts the checked
checkpoint even if the rebuild fails. Only after both succeed does it clear the row and
checkpoint the metadata write. A failure after the data commit returns `Landed` and names
this rule and each failed step. Creation finishes erasure when it reopens the published file.

Before returning a writer, open checkpoints any WAL frames left by a crash. If the row is
present, open completes the same rebuild, checkpoint and cleanup before serving anything.
An interruption before cleanup leaves the row for another attempt. A busy or failed
checkpoint or a failed erasure refuses the open and names this rule. A read-only open leaves
recovery to the writer.

**Creation rule.** The first commit clears leftover temporary files, creates `.state.db.new` with
mode 0600, and writes the schema, marker, and first commit in one transaction.
It explicitly runs a TRUNCATE checkpoint and requires busy 0 and the whole WAL
checkpointed, then closes SQLite and checks the close result. Before rename,
`.state.db.new-wal` must be absent or an empty regular file. Only then does it
rename the database to `state.db`, flush the directory, and reopen the writer.
Any failure before rename returns `NotLanded`, names the creation rule and failed
step, and removes the temporary database and its WAL and shared-memory files.
Errors after rename return `Landed`. The after-commit fault runs after rename
and directory flush.

**Store setting rule.** Read-only access disables checkpointing on close and leaves the database bytes
unchanged. With a writer open it creates no files. On a stopped store SQLite
creates an empty WAL and a 32,768-byte shared-memory file, both mode 0600. The next
writer open and close removes them.

## Commit outcomes

**Settle rule.** Each write uses `BEGIN IMMEDIATE`, row changes, a counter increment, and `COMMIT`.
An error before `COMMIT` returns `NotLanded`; rollback is issued only while a
transaction remains open. An error returned by `COMMIT` on an existing store
returns `CannotTell`. Every later call on that handle refuses, naming the earlier
error. Drop it and open again so SQLite recovery determines what landed.
A later commit on that poisoned handle also returns `CannotTell`, even though
that refused call writes nothing; the outcome describes the earlier unresolved
commit. An injected error after a successful `COMMIT` returns `Landed`.
Every error drops the in-memory baseline; an unpoisoned handle reloads it from
the tables before further use.

## Test hooks

Unit tests and the `test-hooks` feature expose `Fault`, `commit_with_fault`,
`erasing_commit_with_fault`, `forget_baseline`, `last_row_count`, `count_wal_frames`, and
`last_wal_frames`.
Faults act before, at, or after commit, or pause inside the transaction after
writing a caller-specified barrier file. A no-change commit leaves its fault armed.
`Fault::CreationCheckpoint` injects `Full`, `Busy`, or `Incomplete` checkpoint
results while retaining committed temporary WAL frames. It is taken only at
creation's explicit checkpoint and is available with the other test hooks.
Forgetting the baseline forces all document and string-map rows to be written.
The row count describes the last commit call, excludes the counter, and is zero
if the call failed or changed nothing. A poisoned handle refuses the query.

**WAL measurement rule.** WAL counting resets the WAL before measuring,
then replaces automatic checkpointing on that database connection. Each measured commit
starts from the empty WAL the erasure rule leaves, so its count is the WAL's frames when it
commits; an erasing commit's count is its commit's, not `VACUUM`'s. The tests are in
[src/tests.rs](src/tests.rs).
