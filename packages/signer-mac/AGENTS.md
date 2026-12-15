# Instructions for agents working in the Mac signer

See [.part.yaml](.part.yaml), [README.md](README.md) and the [root rules](../../AGENTS.md).
Only SignerNative may import CryptoKit and LocalAuthentication. Exercise valid frames only
through the test driver linked to SignerCore. Even a create without a prompt would make a
real key. Leave device testing to the owner. Run the locked Rust tests to include Swift
tests and the reproducibility check on the Mac.
