FROM rust:1.97.1-bookworm@sha256:0e2bcaef56d041a486784e54104a81aebe0da44bd03019bd70bc0401e42e4a97 AS base
LABEL org.opencontainers.image.title="Conduit base" \
      org.opencontainers.image.description="Linux build tools and tini as init" \
      org.opencontainers.image.version="0.1.0" \
      org.opencontainers.image.base.name="rust:1.97.1-bookworm" \
      org.opencontainers.image.base.digest="sha256:0e2bcaef56d041a486784e54104a81aebe0da44bd03019bd70bc0401e42e4a97" \
      conduit.image="base"

ARG TARGETARCH
RUN <<'SH'
set -eu
case "$TARGETARCH" in
    arm64) sum=eae1d3aa50c48fb23b8cbdf4e369d0910dfc538566bfd09df89a774aa84a48b9 ;;
    amd64) sum=c5b0666b4cb676901f90dfcb37106783c5fe2077b04590973b885950611b30ee ;;
    *) echo "tini: no pinned release for $TARGETARCH. Select arm64 or amd64." >&2; exit 1 ;;
esac
curl -fsSL --proto '=https' --proto-redir '=https' -o /tmp/tini \
    "https://github.com/krallin/tini/releases/download/v0.19.0/tini-static-${TARGETARCH}"
echo "$sum  /tmp/tini" | sha256sum -c - || {
    echo "tini: $TARGETARCH SHA-256 differs from the release pin. Verify the download." >&2
    exit 1
}
install -D -o root -g root -m 0755 /tmp/tini /opt/conduit/bin/tini
rm /tmp/tini
groupadd --gid 10001 conduit
useradd --uid 10001 --gid 10001 --home-dir /conduit/state/home --no-create-home conduit
install -d -o root -g root -m 0755 /conduit
install -d -o 10001 -g 10001 -m 0700 /conduit/state /conduit/state/home /conduit/login
test "$RUSTUP_HOME" = /usr/local/rustup
test "$(command -v rustc)" = /usr/local/cargo/bin/rustc
SH
ENV HOME=/conduit/state/home CARGO_HOME=/conduit/state/cargo
ENTRYPOINT ["/opt/conduit/bin/tini", "-g", "--"]
USER 10001:10001

FROM base AS codex-worker
USER root
LABEL org.opencontainers.image.title="Conduit Codex worker" \
      org.opencontainers.image.description="Standalone Codex CLI for Linux under tini" \
      org.opencontainers.image.version="0.1.0" \
      org.opencontainers.image.base.name="example.org/conduit/base:0.1.0" \
      org.opencontainers.image.base.digest="" \
      conduit.image="codex-worker" \
      conduit.codex="0.177.3"

ARG TARGETARCH
RUN <<'SH'
set -eu
case "$TARGETARCH" in
    arm64) triple=aarch64-unknown-linux-musl
           sum=a2cc80cb84f729216d0c52304acb358cde6f0899b15306bbc81e995ecee55002
           payload=84ca8a7c07da3efff57c517d4e7936b73c6297d6be744c2281acebcd48de82f8
           machine=AArch64 ;;
    amd64) triple=x86_64-unknown-linux-musl
           sum=385ad23ba6e5c83fecd3dba8e01f03b1aa3f86d183e0828a0e7af8699f0db850
           payload=09896056e5ecc23fa753f5bc300cdde6bf0226f5d09aa2fe9f3e7271bfc72d5e
           machine="Advanced Micro Devices X86-64" ;;
    *) echo "Codex: no pinned release for $TARGETARCH. Select arm64 or amd64." >&2; exit 1 ;;
esac
curl -fsSL --proto '=https' --proto-redir '=https' -o /tmp/codex.tar.gz \
    "https://github.com/openai/codex/releases/download/rust-v0.177.3/codex-package-${triple}.tar.gz"
echo "$sum  /tmp/codex.tar.gz" | sha256sum -c - || {
    echo "Codex: $TARGETARCH SHA-256 differs from the release pin. Verify the download." >&2
    exit 1
}
refuse() {
    echo "codex.v1 client check: $TARGETARCH $1. Verify the standalone release and rebuild." >&2
    exit 1
}
tar -tzf /tmp/codex.tar.gz > /tmp/members
test "$(grep -Fxc 'bin/codex' /tmp/members)" = 1 || refuse 'requires one bin/codex'
test "$(grep -Fxc 'codex-path/' /tmp/members)" = 1 || refuse 'requires one codex-path directory'
install -d -m 0755 /opt/codex
tar --no-same-owner -xzf /tmp/codex.tar.gz -C /opt/codex
rm /tmp/members /tmp/codex.tar.gz
cd /opt/codex
chmod -R go-w .
test -d codex-path && test ! -L codex-path || refuse 'missing native tool directory'
test -z "$(find . -type l -print -quit)" || refuse 'unexpected package link'
for program in bin/codex bin/codex-code-mode-host bin/codex-exec-server codex-path/rg \
               codex-resources/bwrap codex-resources/voice/bin/codex-voice-host; do
    test -f "$program" && test "$(stat -c %u:%g:%a "$program")" = 0:0:755 || refuse "expected root-owned executable $program"
done
cli=/opt/codex/bin/codex
test -f "$cli" && test -x "$cli" && test "$(readlink -f "$cli")" = "$cli" || refuse 'invalid native path'
echo "$payload  $cli" | sha256sum -c - || refuse 'bin/codex SHA-256 differs from the release payload'
readelf -h -l -d -W "$cli" > /tmp/elf || refuse 'invalid ELF'
grep -Eq 'Class: +ELF64$' /tmp/elf && grep -q 'little endian' /tmp/elf &&
    grep -Eq 'Type: +(EXEC|DYN) ' /tmp/elf && grep -Eq "Machine: +$machine$" /tmp/elf &&
    grep -Eq '^ +LOAD ' /tmp/elf || refuse 'wrong executable type or architecture'
if grep -Eq '\((RPATH|RUNPATH)\)|\(NEEDED\).*\[[^]]*/' /tmp/elf; then
    refuse 'unsupported library search path'
fi
case "$(grep -Ec '^ +INTERP ' /tmp/elf)" in
    0) if grep -q '(NEEDED)' /tmp/elf; then refuse 'shared libraries without loader'; fi ;;
    1) loader=$(sed -n 's/.*Requesting program interpreter: \(.*\)\]/\1/p' /tmp/elf)
       case "$TARGETARCH:$loader" in
           arm64:/lib/ld-linux-aarch64.so.1|arm64:/lib/ld-musl-aarch64.so.1|amd64:/lib64/ld-linux-x86-64.so.2|amd64:/lib/ld-musl-x86_64.so.1) ;;
           *) refuse 'unsupported ELF interpreter' ;;
       esac ;;
    *) refuse 'ambiguous ELF interpreter' ;;
esac
rm /tmp/elf
install -d -o 10001 -g 10001 -m 0700 /conduit/state/codex
SH
COPY --chown=0:0 --chmod=0644 codex/config.toml /etc/codex/config.toml
COPY --chown=0:0 --chmod=0644 codex/requirements.toml /etc/codex/requirements.toml
# COPY can give the new parent the file mode. Restore directory traversal.
RUN chmod 0755 /etc/codex
ENV PATH="/opt/codex/bin:/opt/codex/codex-path:${PATH}" CODEX_HOME=/conduit/state/codex
USER 10001:10001
RUN --network=none --mount=type=tmpfs,target=/tmp <<'SH'
set -eu
test -x /etc/codex && test -r /etc/codex/config.toml && test -r /etc/codex/requirements.toml || {
    echo "codex.v1 client check: the worker cannot read both system files. Check /etc/codex permissions." >&2
    exit 1
}
probe=$(mktemp -d)
version=$(HOME="$probe" CODEX_HOME="$probe" /opt/codex/bin/codex --version)
test "$version" = "codex-cli 0.177.3" || {
    echo "codex.v1 client check: unexpected version. Verify the 0.177.3 package and rebuild." >&2
    exit 1
}
SH
