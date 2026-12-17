# macOS keychain secret store

Package `example.org/conduit/secrets-keychain`, version 0.1.0, supplies the Resource Type
`keychain-secret.v1`. It offers only the core `secret.v1` capability, implements
`get-secret.v1` through `bin/secrets-keychain` over stdio, and records neither inputs nor
outputs. Installation fails under SEC-005 because this read-only declaration lacks
`set-secret.v1`. The controller checks it without running the binary.

The locator is `{keychain, service, account}`. The keychain path is absolute and names a
regular file. The other two fields are the non-empty service and account attributes of
one generic password item in that keychain. All three fields are required. Extra fields
are refused.

The owner creates a dedicated file-based keychain for Conduit and configures its absolute
path. The dedicated keychain must sit in a directory only its owner can write to.
The provider resolves the locator through links and always refuses the login keychain
and the user's default keychain before opening a keychain. It also refuses files with
multiple hard links, whose other names cannot be determined from the locator. The
default-keychain path is queried read-only, and the provider compares paths and file
identities in memory without logging.

Each request disables user interaction, checks that it is off, and reopens the selected
keychain. A read never waits for a person. The value comes from that item alone and is
returned as UTF-8, up to 65,536 bytes, with every byte preserved. The provider discards
the value if it cannot verify the file's identity again after the read. The provider
caches no values and logs none. A failed read returns a fixed explanation and no value.
This store serves the owner's logged-in macOS session. Daemon operation is open under A22. A binary
built for another operating system serves discovery and reports failed for a well-formed
read.

The owner adds the item to the dedicated keychain with Apple's tools and authorizes the
provider binary by naming it with `-T <the binary>`. For a dedicated keychain in the
partitioned format, the owner also adds the binary's `cdhash:` to the item's partition list.
A rebuild that changes the code-directory hash
loses access, so each such upgrade repeats the owner's authorization step A63-OKC.
[Experiment 005](https://github.com/shrav-k/conduit/blob/ef0c3231c32cb622d2ad4b24efdaabd0d2645cf6/experiments/005-macos-keychain/README.md#what-it-means-for-a-macos-keychain-provider-package)
tested the rebuild and the two keychain formats. Package tests double only the settings
command's output and the Security framework calls.

Conduit dispatches the operation as the reading object through its own Conduit. Discovery
advertises the implementation-interface extension at revision `v0`. The provider checks
that extension and the controller's request metadata. A nonempty filter list returns
`unavailable` with the first restriction before opening a file. The controller supplies
authorization, delivery, and recording.

Every Type states `machine` with kind `computer` and platforms `darwin/arm64`.
The secret provider Type has no `protocols` (CTR-016).

## D15 inventory

| Field | Status and evidence |
| --- | --- |
| (a) Own operations and custom code | Locator checks and the MCP surface are in [src/lib.rs](src/lib.rs). Selected-keychain reads and fixed failure outcomes are in [src/keychain.rs](src/keychain.rs). [MCP tests](tests/mcp.rs) and [keychain tests](tests/keychain/mod.rs) exercise discovery and simulated reads. |
| (b) Delegated backing-tool operations | Apple's Security framework performs explicit-file generic password reads. rmcp handles MCP over stdio. The deterministic archive builder uses tar, flate2, and sha2. |
| (c) Persistent state, ownership and stop/restart | The owner retains the keychain. The provider reopens it each time and creates no persistent state. The keychain tests cover item updates and the lock and unlock of the simulated store. |
| (d) Operator setup, credentials, gate and recovery | The owner configures the locator and authorizes the binary in the logged-in session. A locked keychain must be unlocked by its owner. Re-run A63-OKC when the binary's hash changes. The package tests simulate denied access. |

The crate adapts [secrets-file](../secrets-file/README.md)'s discovery, extension and
metadata checks, archive builder, and schema drift tests. It has no repository crate
dependency.

## Build and check

Run one Cargo command at a time with the pinned Rust 1.97.1 toolchain:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --release
cargo run --release --bin package
```

The builder writes `dist/secrets-keychain.tar.gz` and its SHA-256 digest. Archive tests
compare two builds. The schema drift tests validate the package documents and compare the
copied output schema with the core contract when the specification is present.

The tests replace the settings command's output and the Security framework calls with
doubles and use ordinary scratch files. The default-path parsing, interaction guard, status
mapping and MCP handler run as built. The tests never query settings, create a Keychain or
ask for consent. The production binary starts only for discovery, listing and a clean
shutdown with silent stderr. Every request that could reach a lookup goes to the doubled
in-process server. The doubles cover selection, rotation, lock and status bits, missing and
refused items, a failed settings command or framework step with no later call, aliases,
oversized data and invalid UTF-8.
