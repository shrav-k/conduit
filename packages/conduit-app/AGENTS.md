# Working on the Conduit app

Follow the [root instructions](../../AGENTS.md) and [package instructions](../AGENTS.md).
This [part](.part.yaml) owns the Rust display boundary described in the [README](README.md).
Keep the client binding in Rust. Treat page input as untrusted. Recheck the requesting
window and generation at delivery. Exercise only synthetic data in package tests.
Run Cargo from this directory with the pinned toolchain and lock.
Run the [portable checks](README.md#portable-checks) before native checks. Keep test
observations out of the bundle. Change the command list, permissions and denial tests
together. The page names only bound selections and field edits.
