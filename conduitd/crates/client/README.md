# conduit-client

The CLI and app use this crate for [local HTTP calls](../../README.md#client-api)
and [Mac client keys](../../README.md#mac-client-keys). The controller decides access.

## Select a client

Load the public binding with `Credential::load` and the expected `Selection`. Pin the
private socket with `Client::new`. Display `controller()`, `interface()` and `client_id()`
together. Clones share that selection and socket pin. After `Error::Replaced`, verify
the installation and construct a new client. `Error::Unavailable` names the failed
connection check.

## Prepare a call

Use a typed request when one exists. For other bundled operations, use
`Descriptor::core("inspect.v1")` or the corresponding versioned export. Register and
replace check authored documents and manifests against the bundled contracts.
For direct and retained inspections of objects and templates, the client checks the
declared document or the resolved form of a turn assignment or its basic Interface.
It requires `recordGaps` and `recordsComplete` and rejects a completeness flag that
disagrees with the list. Instance inspections return the Instance status separately.

For a package, pass the qualified operation and its resolved schemas to
`Descriptor::new`. The descriptor defaults to `unevaluatedProperties: false` on
the top-level result. Declare additional properties explicitly for an open result.
The input schema determines what a package member means, including a field named
`token`. IFC-065 reserves transport controls at the top level. An invalid argument
reports the first failing JSON Pointer without the rejected value.

HTTP sends the export alone. `Reply.operation` is the caller's label. A package
label on a management route gives no guarantee of a typed receipt. Use the dedicated
request types for those calls. Only `LookupResult.authority.operation` verifies the
effective operation.

Save `Call::correlation()` before sending. Each call starts with a random 128-bit
reference. Use `correlate` to supply your own. An optional idempotency key remains
separate. The [consumer test](tests/consumer.rs) shows how to look up a lost reply.

## Review and continue

A pending review owns a clone of the client and can move to a blocking worker.
The signer reads the enrolled class from the binding. `Error::Confirmation` carries
the provider's cause and repair. After a lost answer request a fresh challenge.
Never replay an approval. Keep private exchanges out of logs and ordinary results.

`Observation::Accepted` carries a `Task<T>`. Pass it by reference to `Client::task`
or `Client::cancel` to keep the operation and decoder through input, handoff and
completion. `Update::Ended` returns the retained outputs as `T` when present.
Rejoining with only a saved `TaskId` returns structured outputs without a typed
operation declaration.

The controller sets the operation deadline. A caller may bound a wait or listen
by dropping its future. This detaches the reader and leaves the task running.
`Error::Unread` means a passive read can be repeated. `Error::Uncertain` means a
request may have taken effect. Follow its recovery instruction before acting.

## Review a console transaction

On Apple silicon with macOS 26 or later, `confirmer_key::Client` pins
[`signer-mac` 0.2.0](../../../packages/signer-mac/README.md) for `confirmer-signer.v1`.
Like the other signing entry points, `Client::console` is crate-private. Only tests
and the disposable attended check call it. Until the trusted controller console
adapter is built, the CLI's founding and recovery stop under CNF-002 and CNF-008.
The adapter owns both callbacks. Its `show` keeps the full display visible
through authentication and returns false on cancellation. Its `current` check stops
review if the transaction, key or comparison changes.

Create the candidate under the transaction ID. The adapter supplies the expected
`ConsoleChallenge` from the current ceremony together with the
[controller's resolved terms and signing bytes](../../README.md#console-signatures).
The client compares the pending key and checks the entire canonical message
before calling `show`. If the admitted client's request key equals the confirmer
key, review stops before display under IFC-062.

Recovery needs no approving client. For an optional compared admission, review a
separate `RecoveryAdmission` challenge with its own nonce and the same pending
candidate. Give each proof only to the console transaction that requested it.
Bind the key only after the controller commits.

## Check the attended example

The `attended` feature is off by default. On Apple silicon macOS, the owner's
disposable example requests one founding signature after verifying possession.
It checks the signature against the displayed terms and rejects it for a changed
grant before binding the fixture key. No controller starts or admits a client.
From the workspace directory, compile the example without running it.

```sh
cargo check --locked -p conduit-client --example attended_confirmer --features attended
```
