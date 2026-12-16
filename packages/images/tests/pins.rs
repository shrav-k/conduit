use conduit_images::*;
use std::{fs, path::Path};

fn read(path: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap()
}

fn hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

fn pinned(image: &str) -> bool {
    image
        .split_once("@sha256:")
        .is_some_and(|(name, digest)| !name.is_empty() && hash(digest))
}

fn instruction(line: &str, name: &str) -> bool {
    line.split_whitespace()
        .next()
        .is_some_and(|word| word.eq_ignore_ascii_case(name))
}

fn ordered(mut text: &str, parts: &[&str]) {
    for part in parts {
        text = text
            .split_once(part)
            .unwrap_or_else(|| panic!("expected next build step {part}"))
            .1;
    }
}

#[test]
fn every_from_is_pinned_by_digest() {
    let file = read("Dockerfile");
    let mut stages = Vec::new();
    for line in file.lines().filter(|l| instruction(l, "FROM")) {
        let words: Vec<_> = line.split_whitespace().collect();
        let ["FROM", image, "AS", stage] = words[..] else {
            panic!("unexpected FROM syntax")
        };
        assert!(
            pinned(image) || stages.contains(&image),
            "FROM requires a digest or earlier stage"
        );
        stages.push(stage);
    }
    assert_eq!(stages, ["base", "codex-worker"]);
}

#[test]
fn every_download_is_checked_for_both_architectures() {
    let file = read("Dockerfile");
    assert!(
        approved_steps(&file),
        "images must omit VOLUME and EXPOSE and verify each download before first use"
    );
    let mut accepted = Vec::new();
    for (name, before, after) in [
        (
            "unchecked init",
            "    exit 1\n}\ninstall -D",
            "}\ninstall -D",
        ),
        (
            "unchecked archive",
            "    exit 1\n}\nrefuse()",
            "}\nrefuse()",
        ),
        (
            "early probe",
            "echo \"$payload",
            "\"$cli\" --version\necho \"$payload",
        ),
        (
            "inline install",
            "rm /tmp/elf",
            "rm /tmp/elf && cargo install ripgrep",
        ),
        (
            "unapproved install",
            "USER root\n",
            "USER root\nRUN cargo install ripgrep\n",
        ),
        (
            "anonymous volume",
            "USER root\n",
            "USER root\nVOLUME /conduit/state\n",
        ),
        (
            "exposed port",
            "USER 10001:10001\n",
            "USER 10001:10001\nEXPOSE 443\n",
        ),
    ] {
        let changed = file.replacen(before, after, 1);
        assert_ne!(file, changed, "stale mutation for {name}");
        if approved_steps(&changed) {
            accepted.push(name);
        }
    }
    assert!(accepted.is_empty(), "accepted unsafe steps: {accepted:?}");
}

// Treat these shell programs as an allowlist. Match the whole
// body, including each error branch, so neither a later exit nor a second
// probe can hide an unsafe first use. No shell or image is run by this test.
fn approved_steps(file: &str) -> bool {
    let mut runs = Vec::new();
    let mut lines = file.lines();
    let mut stage = 0;
    let mut args = Vec::new();
    while let Some(line) = lines.next() {
        if instruction(line, "FROM") {
            stage += 1;
        }
        if instruction(line, "ARG") {
            if line != "ARG TARGETARCH" {
                return false;
            }
            args.push((stage, runs.len()));
        }
        if ["ADD", "SHELL", "ONBUILD", "VOLUME", "EXPOSE"]
            .iter()
            .any(|key| instruction(line, key))
        {
            return false;
        }
        if instruction(line, "RUN") {
            if !matches!((stage, runs.len()), (1, 0) | (2, 1..=3)) {
                return false;
            }
            if !line.ends_with("<<'SH'") {
                runs.push(line.to_owned());
                continue;
            }
            let mut body = vec![line];
            for next in lines.by_ref() {
                body.push(next);
                if next == "SH" {
                    break;
                }
            }
            runs.push(body.join("\n"));
        }
    }
    if args != [(1, 0), (2, 1)]
        || ![
            TINI_SHA256_ARM64,
            TINI_SHA256_AMD64,
            CODEX_PACKAGE_SHA256_ARM64,
            CODEX_PACKAGE_SHA256_AMD64,
        ]
        .into_iter()
        .all(hash)
    {
        return false;
    }
    let download = |tool: &str, file: &str, url: &str| {
        format!(
            r#"curl -fsSL --proto '=https' --proto-redir '=https' -o /tmp/{file} \
    "{url}"
echo "$sum  /tmp/{file}" | sha256sum -c - || {{
    echo "{tool}: $TARGETARCH SHA-256 differs from the release pin. Verify the download." >&2
    exit 1
}}"#
        )
    };
    let tini = download(
        "tini",
        "tini",
        &format!(
            "https://github.com/krallin/tini/releases/download/{TINI_VERSION}/tini-static-${{TARGETARCH}}"
        ),
    );
    let codex = download(
        "Codex",
        "codex.tar.gz",
        &format!(
            "https://github.com/openai/codex/releases/download/rust-v{CODEX_VERSION}/codex-package-${{triple}}.tar.gz"
        ),
    );
    let base = format!(
        r#"RUN <<'SH'
set -eu
case "$TARGETARCH" in
    arm64) sum={TINI_SHA256_ARM64} ;;
    amd64) sum={TINI_SHA256_AMD64} ;;
    *) echo "tini: no pinned release for $TARGETARCH. Select arm64 or amd64." >&2; exit 1 ;;
esac
{tini}
install -D -o root -g root -m 0755 /tmp/tini {INIT}
rm /tmp/tini
groupadd --gid 10001 conduit
useradd --uid 10001 --gid 10001 --home-dir {STATE_DIRECTORY}/home --no-create-home conduit
install -d -o root -g root -m 0755 /conduit
install -d -o 10001 -g 10001 -m 0700 {STATE_DIRECTORY} {STATE_DIRECTORY}/home {LOGIN_DIRECTORY}
test "$RUSTUP_HOME" = /usr/local/rustup
test "$(command -v rustc)" = /usr/local/cargo/bin/rustc
SH"#
    );
    let worker = format!(
        r#"RUN <<'SH'
set -eu
case "$TARGETARCH" in
    arm64) triple=aarch64-unknown-linux-musl
           sum={CODEX_PACKAGE_SHA256_ARM64}
           payload={CODEX_PAYLOAD_SHA256_ARM64}
           machine=AArch64 ;;
    amd64) triple=x86_64-unknown-linux-musl
           sum={CODEX_PACKAGE_SHA256_AMD64}
           payload={CODEX_PAYLOAD_SHA256_AMD64}
           machine="Advanced Micro Devices X86-64" ;;
    *) echo "Codex: no pinned release for $TARGETARCH. Select arm64 or amd64." >&2; exit 1 ;;
esac
{codex}
refuse() {{
    echo "codex.v1 client check: $TARGETARCH $1. Verify the standalone release and rebuild." >&2
    exit 1
}}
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
install -d -o 10001 -g 10001 -m 0700 {CODEX_HOME}
SH"#
    );
    let probe = format!(
        r#"RUN --network=none --mount=type=tmpfs,target=/tmp <<'SH'
set -eu
test -x /etc/codex && test -r /etc/codex/config.toml && test -r /etc/codex/requirements.toml || {{
    echo "codex.v1 client check: the worker cannot read both system files. Check /etc/codex permissions." >&2
    exit 1
}}
probe=$(mktemp -d)
version=$(HOME="$probe" CODEX_HOME="$probe" /opt/codex/bin/codex --version)
test "$version" = "codex-cli {CODEX_VERSION}" || {{
    echo "codex.v1 client check: unexpected version. Verify the {CODEX_VERSION} package and rebuild." >&2
    exit 1
}}
SH"#
    );
    runs == [base, worker, "RUN chmod 0755 /etc/codex".to_owned(), probe]
}

#[test]
fn the_constants_match_the_dockerfile() {
    let file = read("Dockerfile");
    let (base, worker) = file.split_once("FROM base AS codex-worker").unwrap();
    assert!(base.starts_with(&format!("FROM {RUST_IMAGE} AS base\n")));
    let (name, digest) = RUST_IMAGE.split_once('@').unwrap();
    assert!(base.contains(&format!("image.base.name=\"{name}\"")));
    assert!(base.contains(&format!("image.base.digest=\"{digest}\"")));
    assert_eq!(USER, "10001:10001");
    assert_eq!(INIT, "/opt/conduit/bin/tini");
    assert!(base.contains(&format!("0755 /tmp/tini {INIT}")));
    assert!(base.contains(&format!("ENTRYPOINT [\"{INIT}\", \"-g\", \"--\"]")));
    assert!(!file.contains("CMD ") && file.matches("ENTRYPOINT ").count() == 1);
    assert!(base.contains(&format!(
        "0700 {STATE_DIRECTORY} {STATE_DIRECTORY}/home {LOGIN_DIRECTORY}"
    )));
    assert!(base.contains(&format!(
        "HOME={STATE_DIRECTORY}/home CARGO_HOME={STATE_DIRECTORY}/cargo"
    )));
    assert!(base.contains("test \"$RUSTUP_HOME\" = /usr/local/rustup"));
    assert!(base.contains("/usr/local/cargo/bin/rustc"));
    assert!(!base.contains("PATH=") && !file.contains("RUSTUP_HOME="));
    assert_eq!(file.matches("PATH=").count(), 1);
    ordered(
        worker,
        &[
            &format!("0700 {CODEX_HOME}\n"),
            &format!(
                "ENV PATH=\"/opt/codex/bin:/opt/codex/codex-path:${{PATH}}\" CODEX_HOME={CODEX_HOME}\n"
            ),
        ],
    );
    for (stage, tag, target) in [
        (base, BASE_IMAGE, "base"),
        (worker, CODEX_WORKER_IMAGE, "codex-worker"),
    ] {
        assert_eq!(
            tag,
            format!("example.org/conduit/{target}:{}", env!("CARGO_PKG_VERSION"))
        );
        assert_eq!(
            stage.lines().rfind(|l| l.starts_with("USER ")),
            Some(format!("USER {USER}").as_str())
        );
        assert!(stage.contains(&format!("conduit.image=\"{target}\"")));
        assert!(stage.contains(&format!("image.version=\"{}\"", env!("CARGO_PKG_VERSION"))));
        for label in [
            "title",
            "description",
            "version",
            "base.name",
            "base.digest",
        ] {
            assert_eq!(
                stage
                    .matches(&format!("org.opencontainers.image.{label}="))
                    .count(),
                1
            );
        }
    }
    assert!(worker.contains(&format!("image.base.name=\"{BASE_IMAGE}\"")));
    assert!(worker.contains("image.base.digest=\"\""));
    assert!(worker.contains(&format!("conduit.codex=\"{CODEX_VERSION}\"")));
    assert!(worker.contains(&format!("codex-cli {CODEX_VERSION}\"")));
    assert!(pinned(ENVOY_IMAGE));
    assert!(ENVOY_IMAGE.starts_with(&format!(
        "envoyproxy/envoy:distroless-v{}@",
        ENVOY_VERSION.split('/').next().unwrap()
    )));
    assert!(!file.contains("envoyproxy/"));
    for payload in [CODEX_PAYLOAD_SHA256_ARM64, CODEX_PAYLOAD_SHA256_AMD64] {
        assert!(
            hash(payload),
            "missing native payload SHA-256. Measure bin/codex in both verified vendor archives before building."
        );
        assert!(![CODEX_PACKAGE_SHA256_AMD64, CODEX_PACKAGE_SHA256_ARM64].contains(&payload));
    }
    assert_ne!(CODEX_PAYLOAD_SHA256_ARM64, CODEX_PAYLOAD_SHA256_AMD64);
}

#[test]
fn the_codex_files_turn_off_plugins_telemetry_and_api_keys() {
    assert_eq!(
        read("codex/config.toml"),
        "# The system default for worker analytics (D-51).\n[analytics]\nenabled = false\n"
    );
    assert_eq!(
        read("codex/requirements.toml"),
        r#"# Subscription login only (D-42).
allowed_login_methods = ["chatgpt"]

[features]
plugins = false

[feedback]
enabled = false

[otel]
metrics_exporter = "none"
"#
    );
}

#[test]
fn the_build_context_admits_only_the_codex_files() {
    assert_eq!(
        read(".dockerignore"),
        "**\n!codex/config.toml\n!codex/requirements.toml\n"
    );
    let file = read("Dockerfile");
    let copies: Vec<_> = file
        .lines()
        .map(str::trim)
        .filter(|l| instruction(l, "COPY") || instruction(l, "ADD"))
        .collect();
    assert_eq!(
        copies,
        [
            "COPY --chown=0:0 --chmod=0644 codex/config.toml /etc/codex/config.toml",
            "COPY --chown=0:0 --chmod=0644 codex/requirements.toml /etc/codex/requirements.toml"
        ]
    );
    // COPY --chmod can also set the parent mode. Restore search permission
    // after both copies, then prove the worker user can read both files.
    ordered(
        &file,
        &[
            copies[0],
            copies[1],
            "RUN chmod 0755 /etc/codex\n",
            "USER 10001:10001\n",
            "test -x /etc/codex",
            "test -r /etc/codex/config.toml",
            "test -r /etc/codex/requirements.toml",
            "/opt/codex/bin/codex --version",
        ],
    );
    assert!(!file.contains("--mount=type=bind"));
}
