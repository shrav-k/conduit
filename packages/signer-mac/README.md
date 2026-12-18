# Conduit Mac signer

`example.org/conduit/signer-mac` 0.2.0 supplies a local Swift executable for Apple silicon
on macOS 26 or later. It creates a Secure Enclave P-256 confirmer key and signs a possession
proof, answer or console transaction after fresh local authentication. It exports one Schema,
`example.org/conduit/signer-mac#confirmer-signer.v1`. It has no listener, controller
implementation or access to the controller.

The Rust client owns the trusted display, challenge parsing, canonicalization, act and
Interface binding, expiration, custody records, signature verification and user-facing
errors (IFC-069 through IFC-071). Keep the display visible until the system dialog closes.
The separate client key for request authentication never comes here. Having a key grants
no access. The controller decides enrollment, grants and class. Without independent key
attestation the hardware claim is `hardware-claimed`, even after a successful prompt.

## One child per call

Use private pipes. Each direction carries one compact JSON object, one LF and EOF, at most
65,536 bytes including LF. Use ASCII strings only, sorted keys, no escapes or spaces,
no duplicate or extra fields and canonical unpadded base64url for binary values.
The signer waits for EOF. Every frame has `contract` equal to `confirmer-signer.v1`, a
fresh `id` of 32 lowercase hex digits and `op`. The reply echoes those three fields.
Rust independently chooses a random 32-digit lowercase hex `slot` for each new candidate.

| Operation | Other request fields | Only other success field |
| --- | --- | --- |
| `create` | `slot` | `publicKey`, a 65-byte uncompressed X9.63 point, after durable publication |
| `sign` | `slot`, expected `publicKey`, `message` | `signature`, DER ECDSA P-256 with SHA-256 |

The decoded message is 1 to 32,768 bytes of UTF-8. Rust supplies the full RFC 8785
purpose and payload pair. Before opening storage, Swift parses the whole message as a
compact JSON array of exactly a literal `"enroll-v1"`, `"answer-v1"` or `"console-v1"`
and one object. The purpose selects a fixed local reason. The parse rejects whitespace
between tokens, bytes after the closing bracket, a duplicate name in any object and
lone surrogates, so a bracket inside a string cannot end a message early (IFC-069).
This check cannot establish the payload's meaning or origin.
CryptoKit signs the unchanged bytes once, including a signed decision to deny.
The client must verify the strict DER signature over its original bytes and expected key.

For `console-v1` Rust shows the complete resolved terms at the controller console and
binds their hash to the compared root key and transaction. Founding and recovery each
require a signature. Admitting a compared client during recovery requires a separate
signature from the same provisional key (CNF-002, CNF-008).

A framed refusal adds only `error`. A complete reply exits zero. Invalid framing, an
unsupported purpose or transport failure exits nonzero without a usable reply. Require
the matching frame, EOF and successful exit by the deadline. On timeout or cancellation
close the pipes, send SIGTERM, then reap the child and discard any late result.
SIGTERM and parent exit invalidate the active authentication context. Never retry
automatically.

The first LocalAuthentication error in the underlying error chain takes precedence.
Otherwise the signer uses the first recognized CryptoTokenKit or Security error.
Only the local contract code crosses the pipe.

| Error | What happened under the local contract |
| --- | --- |
| `no-enclave` | CryptoKit reports the Secure Enclave unavailable. There is no software fallback. |
| `no-session` | LocalAuthentication reports noninteractive use, Security refuses interaction or CryptoTokenKit reports authentication needed. |
| `missing` | No published file or pending create exists for the slot. |
| `invalidated` | The file was empty, too large, short or could not reopen, including CryptoTokenKit reporting corrupt data during reload. Do not replace it. |
| `unsafe-store` | Directory, file, backup exclusion or access checks failed. |
| `exists` | An occupied slot prevents creation. |
| `key-mismatch` | The restored public key differs. The signer refuses before enabling interaction. |
| `cancelled` | LocalAuthentication reports user, fallback, system or app cancellation, or Security or CryptoTokenKit reports user cancellation. This supplies no decision. |
| `denied` | LocalAuthentication, Security or CryptoTokenKit reports failed user authentication. |
| `unavailable` | Key protection, creation or signing failed without a more specific result. This includes a CryptoKit verification failure or a corrupt-data error during signing. |
| `uncertain` | A reservation exists or a write, sync or publication may have taken effect. Preserve the slot and reconcile it. |

A lost create reply can also leave a published file. Rust keeps the candidate and
installation mapping separate. The signer has no overwrite, list, deletion or recovery verb.

## Custody and limits

Creation binds private-key use to any enrolled Touch ID finger or the Mac login password,
using device-only protection while unlocked. The SDK requires enrolled biometrics for
the biometry constraint. If the combination is unavailable, creation fails closed.
Creation alone proves no presence. Each signature, including possession, uses a new
authentication context with zero reuse and invalidation on return (CNF-015).

Rust selects a dedicated, verified 0700 directory under the installation's Application
Support area as the working directory. Swift checks it again. Only the opaque CryptoKit
representation goes into the 0600 file named by the slot plus `.se-key`. The signer
rejects links, ACLs, wrong ownership, other file types or devices and extra hard links.
It reserves the same name with `.tmp` appended, fully syncs the file, publishes with
exclusive rename and fully syncs the directory. It excludes the directory from Time
Machine. Local APFS snapshots may retain a deleted file until they expire.

The private key stays in the Secure Enclave.
[Apple documents](https://developer.apple.com/documentation/cryptokit/storing-cryptokit-keys-in-the-keychain)
that a copy of the representation cannot reopen on another Mac. Conduit has not tested
this. On this Mac any program running as the same OS user can read a copy, use CryptoKit
directly and supply its own reason for a prompt. It can also run this signer with its
own `answer-v1` message, which shows the signer's fixed reason. Presence prevents
silent use. A person can still approve a misleading prompt. File permissions, the prompt
and the executable pin cannot attest the caller or display to the controller.

## Build and acceptance

Use macOS 26.6.2 (25G83) for its system `codesign`, Rust 1.97.1, the checked-in
lockfile, Xcode 27.1 (27A9275), Swift 6.4, macOS SDK 27.0 (26A425) and ld 27037.1.
Run from this package. Set the temporary directory to
private scratch outside the checkout. Supply a new archive path outside the checkout.

```sh
cargo test --offline --locked --release
cargo run --offline --locked --release --bin package -- <archive-path>
```

The Rust packer fixes the target to `arm64-apple-macosx26.0`, remaps source paths,
disables debug information and preserves the content-derived UUID. It uses SwiftPM's
native build system for its SDK stamp. This backend is deprecated in Swift 6.4.
The final ad hoc signature has the hardened runtime and no developer identity.
The compatibility record in `release/compatibility.json` binds the executable and
its CodeDirectory hash to the tested Conduit minimum and required revisions.
It lists the document `apiVersion` separately from the signing purposes under
`interfaces`. The `provides` list names the signer export and `requires` names the
core Schema contract.
While the package major is zero a minor version may break compatibility. A patch
preserves it. A breaking contract needs a new contract major.

Before acceptance a separate verifier rebuilds on a Mac and compares the bytes with
the retained archive and release statement. The Rust client must pin the reviewed
archive and executable SHA-256 digests and the code hash in source. It must check
compatibility at acceptance and verify the running image before sending each frame.
These checks prevent a substituted signer from signing different bytes during an
expected prompt. The release has no platform attestation or publication.

On macOS the Rust tests run Swift tests, link a separate pipe driver against SignerCore
and compare two clean builds. `Tests/Fixtures/frames.json` holds synthetic requests and
replies. Their sample payloads test byte fidelity only. Encode each object using the
framing rules above. **Never send a valid test frame to the production executable.**
Only the owner's separate attended check can exercise a real key, restart, both local
methods, cancellation and rejection of a signature for another act. At cancellation,
record the returned contract code and check that it is `cancelled`.
