# Instructions for agents working in `conduit-client`

Follow the [root instructions](../../../AGENTS.md). This [crate](.part.yaml) serves the
CLI and app. Keep controller decisions out of the client. See the [workspace
guide](../../README.md) and the [client API](../../../spec/interface/client-api.yaml).

Use synthetic peers and the test stores. Never run the attended example, open a live
Keychain or prompt for consent in a test. Keep protected exchanges out of diagnostics.

The [crate guide](README.md) gives the compile-only check for the attended example.
Keep signing entry points crate-private and the `attended` feature off in consumers.

Still to build: history and stream (V-18f), console signing (V-18sc) and the live join
(the second lander with V-18a).
