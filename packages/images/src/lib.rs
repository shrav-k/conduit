//! Build inputs for the Linux images. Local names identify build targets.
//! Consumers need the separately reviewed platform manifest digest of the
//! final image, including any layers added after the worker build.

/// Rust 1.97.1 on Debian Bookworm, pinned to the upstream index.
pub const RUST_IMAGE: &str =
    "rust:1.97.1-bookworm@sha256:0e2bcaef56d041a486784e54104a81aebe0da44bd03019bd70bc0401e42e4a97";
/// Release tag of the static init.
pub const TINI_VERSION: &str = "v0.19.0";
/// PID 1 in both images.
pub const INIT: &str = "/opt/conduit/bin/tini";
/// Local base tag.
pub const BASE_IMAGE: &str = "example.org/conduit/base:0.1.0";
/// Local worker tag.
pub const CODEX_WORKER_IMAGE: &str = "example.org/conduit/codex-worker:0.1.0";
/// Standalone release selected for this build. The wrapper tests a range.
pub const CODEX_VERSION: &str = "0.177.3";
/// Scratch home of the bare CLI. Managed clients use their own homes.
pub const CODEX_HOME: &str = "/conduit/state/codex";
/// Published distroless proxy, pinned to the upstream index.
pub const ENVOY_IMAGE: &str = "envoyproxy/envoy:distroless-v1.40.2@sha256:09ca6f2140a61ad8df11779a4a30d52b48433d444466328494f9188c9c35eded";
/// Expected release and crypto library in Envoy's version report.
pub const ENVOY_VERSION: &str = "1.40.2/Clean/RELEASE/BoringSSL";
/// Runtime UID and GID.
pub const USER: &str = "10001:10001";
/// Writable state volume.
pub const STATE_DIRECTORY: &str = "/conduit/state";
/// Empty mount point reserved for the login Resource.
pub const LOGIN_DIRECTORY: &str = "/conduit/login";

/// SHA-256 of tini-static-arm64.
pub const TINI_SHA256_ARM64: &str =
    "eae1d3aa50c48fb23b8cbdf4e369d0910dfc538566bfd09df89a774aa84a48b9";
/// SHA-256 of tini-static-amd64.
pub const TINI_SHA256_AMD64: &str =
    "c5b0666b4cb676901f90dfcb37106783c5fe2077b04590973b885950611b30ee";
/// SHA-256 of the vendor's aarch64 Linux musl package.
pub const CODEX_PACKAGE_SHA256_ARM64: &str =
    "a2cc80cb84f729216d0c52304acb358cde6f0899b15306bbc81e995ecee55002";
/// SHA-256 of the vendor's x86_64 Linux musl package.
pub const CODEX_PACKAGE_SHA256_AMD64: &str =
    "385ad23ba6e5c83fecd3dba8e01f03b1aa3f86d183e0828a0e7af8699f0db850";
/// SHA-256 of bin/codex in the verified arm64 package.
pub const CODEX_PAYLOAD_SHA256_ARM64: &str =
    "84ca8a7c07da3efff57c517d4e7936b73c6297d6be744c2281acebcd48de82f8";
/// SHA-256 of bin/codex in the verified amd64 package.
pub const CODEX_PAYLOAD_SHA256_AMD64: &str =
    "09896056e5ecc23fa753f5bc300cdde6bf0226f5d09aa2fe9f3e7271bfc72d5e";
