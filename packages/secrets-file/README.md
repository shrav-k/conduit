# File secret store

The Unix package `example.org/conduit/secrets-file` at 0.1.0 supplies the Resource
Type `file-secret.v1`. The locator is a single configuration field, for example
`{entry: build_token}`. Use 1 to 127 lowercase ASCII letters, digits, underscores
or hyphens, starting with a letter or digit. Changing the locator requires another
Resource. Replacing its contents leaves the Resource revision unchanged.

## Who can reach an entry

The machine role opens the service user's `secretsDirectory` at startup. Keep it
separate from `storeDirectory`, mode 0700, with no links along the path or extended
ACLs. Restart the role to select a different directory. Only the installed file
program selected for that Machine inherits the handle on descriptor 3. Every name
is relative to that handle. A missing descriptor fails closed.

Each call uses a fresh private MCP stdio connection without a running Instance.
Discovery and the call require the implementation-interface extension at revision
`v0`. The controller checks authority. Metadata alone confers none. An unsupported
filter returns `unavailable` with the first restriction before file access.

- `get-secret.v1` takes no arguments and returns one private string `value`.
  A launch read uses the referring Resource's open Conduit. A private read uses
  no Conduit. An absent or unsafe file fails the read. There is no fallback.
- `set-secret.v1` takes only `value` and returns no value. Replacement is destructive
  and cannot be undone. No Conduit or public tool grants it. The private client
  route awaits confirmation support. Only isolated tests exercise writes today.

Both operations preserve exact UTF-8 up to 65,536 bytes inclusive, including empty
values, carriage returns and trailing newlines. Each read opens anew without
following links or blocking on FIFOs. It verifies ownership, a single link, private
permissions and ACLs on the regular file itself. Use mode 0600 or 0400. The read
checks file size and consumes at most one additional byte to detect growth.

## Replacement and recovery

Writers lock `.<entry>.lock` across processes. Leave that file in place. When two
writers create it at once, macOS can answer one with `ENOENT`; that writer retries
the create a few times with a short pause, and any other error fails at once. Under the
lock a writer clears a verified leftover `.<entry>.tmp`, exclusively creates a
0600 temporary, writes and syncs it, rechecks both names, then renames within the
directory. It acknowledges success only after syncing the directory. Readers can
keep an open handle to the previous complete value during replacement. An Instance
already holding a value retains it until it ends.

A failure before rename leaves the previous entry intact. After an uncertain
rename or directory sync the outcome is `unknown`. Check the current value through
an authorized read before acting. The program never retries a replacement or
restores a previous file over a later writer. An interrupted write can leave a
private temporary until the next replacement.

These guarantees rely on local Unix file locking, atomic rename and the filesystem
and device honoring sync. They make no power-loss guarantee beyond those facilities.
A process with the same user ID or superuser privileges can interfere with files
and memory. Use a dedicated service user. Neither operation logs values or caches
them. Keep backups and crash dumps private.

## D15 inventory

| Field | Implementation |
| --- | --- |
| Operations | [MCP handler](src/lib.rs) and [file operations](src/store.rs) |
| Delegation | rmcp handles stdio. Unix supplies descriptors, locks, rename and sync. |
| Persistent state | The service user owns the entry, lock and any interrupted temporary. |
| Setup and recovery | Configure the private directory as above. Check permissions and the selected entry after a failure. |

## Build and check

Rust is pinned to 1.97.1. Run these commands one at a time.

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --release
cargo run --release --bin package
```

The package builder writes `dist/secrets-file.tar.gz` and its `.sha256` digest with
fixed USTAR metadata, gzip timestamp and archive entry order. Repeated builds on the
same host with the same binary must produce identical bytes; no cross-host binary
reproducibility is claimed. `target/` and `dist/` are ignored.

Tests use synthetic markers created at run time and assertions that never display
them. They capture the child's stderr and require it to be empty, validate successful
answers against the copied [output schema](src/output-schema.json), and compare the
copy to `get-secret.v1` when `spec/` is present. They validate both package YAML files
against `spec/schemas/` and announce skips if `spec/` is absent. The unreadable-file
test announces its skip when run as root. Refusal tests check the file's access time
as additional evidence of no read; access-time tracking depends on the filesystem.
The archive test builds twice and compares both bytes and digest, and checks metadata
and contents. These tests establish package behavior, not the controller's secret delivery.
