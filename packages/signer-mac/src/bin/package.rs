//! Offline builder for the client asset. The pin lives outside the archive.
use anyhow::{Context, Result, ensure};
use flate2::{Compression, GzBuilder};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, io::Write, path::Path, process::Command};

const ROOT: &str = env!("CARGO_MANIFEST_DIR");
const CONTRACT: &str = "example.org/conduit/signer-mac#confirmer-signer.v1";
const BASE: &str = "b2b9a1422b2c74b8acb40aa5c5a5e715c0f51eca";
const MINIMUM: &str = "0.1.0";
const TRIPLE: &str = "arm64-apple-macosx26.0";
const IDENTIFIER: &str = "org.example.conduit.signer-mac";
const ENTRY: &str = "bin/signer-mac";
const MEMBERS: [&str; 5] = [
    "conduit.yaml",
    "contracts.yaml",
    "README.md",
    "release/compatibility.json",
    ENTRY,
];

fn digest(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn compatibility(binary: &[u8], cdhash: &str) -> Result<Value> {
    let core = include_str!("../../../../spec/core/conduit.yaml");
    let cli = include_str!("../../../../conduitd/crates/conduitd/Cargo.toml");
    compatibility_for_manifests(binary, cdhash, core, cli)
}

fn compatibility_for_manifests(
    binary: &[u8],
    cdhash: &str,
    core: &str,
    cli: &str,
) -> Result<Value> {
    let versions: Vec<_> = core
        .lines()
        .filter_map(|s| s.strip_prefix("version: "))
        .collect();
    ensure!(
        versions == [MINIMUM],
        "The core manifest must declare exactly one top-level version matching the tested Conduit minimum {MINIMUM}"
    );
    let manifest = cli
        .parse::<toml::Table>()
        .context("Invalid CLI Cargo.toml")?;
    let cli_version = manifest
        .get("package")
        .and_then(|package| package.get("version"))
        .and_then(toml::Value::as_str)
        .context("The CLI manifest must declare package.version as a string")?;
    ensure!(
        cli_version == MINIMUM,
        "CLI package.version must match the tested Conduit minimum {MINIMUM} before packaging"
    );
    Ok(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "platform": "darwin/arm64", "minimumMacOS": "26.0", "entryPoint": ENTRY,
        "sha256": digest(binary), "cdhash": cdhash, "baselineRevision": BASE,
        "conduit": {"minimum": versions[0], "excludes": []},
        "apiVersion": "github.com/shrav-k/conduit/v0",
        "provides": [CONTRACT],
        "requires": ["github.com/shrav-k/conduit/core#schema.v1"],
        "interfaces": {"purposes": ["enroll-v1", "answer-v1", "console-v1"]}
    }))
}

fn archive(binary: &[u8], record: &Value) -> Result<Vec<u8>> {
    let gzip = GzBuilder::new()
        .mtime(0)
        .operating_system(255)
        .write(Vec::new(), Compression::default());
    let mut tar = tar::Builder::new(gzip);
    for name in MEMBERS {
        let bytes = match name {
            ENTRY => binary.to_vec(),
            "release/compatibility.json" => serde_json::to_vec(record)?,
            _ => fs::read(Path::new(ROOT).join(name))?,
        };
        let mut header = tar::Header::new_ustar();
        header.set_size(bytes.len() as u64);
        header.set_mode(if name == ENTRY { 0o755 } else { 0o644 });
        header.set_uid(0);
        header.set_gid(0);
        header.set_mtime(0);
        header.set_cksum();
        tar.append_data(&mut header, name, bytes.as_slice())?;
    }
    Ok(tar.into_inner()?.finish()?)
}

fn tool(dir: &Path, name: &str) -> Command {
    let mut command = Command::new(name);
    command
        .current_dir(ROOT)
        .env_clear()
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .env("HOME", dir)
        .env("CFFIXED_USER_HOME", dir)
        .env("TMPDIR", dir)
        .env("CLANG_MODULE_CACHE_PATH", dir.join("clang"))
        .env("ZERO_AR_DATE", "1");
    command
}

fn checked(command: &mut Command) -> Result<String> {
    let output = command.output()?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    ensure!(
        output.status.success(),
        "{:?} failed ({})\n{}",
        command.get_program(),
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(text)
}

fn swift(dir: &Path, action: &str) -> Command {
    let mut command = tool(dir, "/usr/bin/xcrun");
    command.args([
        "swift",
        action,
        "--disable-sandbox",
        "--jobs",
        "2",
        "--triple",
        TRIPLE,
    ]);
    for path in ["scratch", "cache", "config", "security"] {
        command.arg(format!("--{path}-path")).arg(dir.join(path));
    }
    command
        .args([
            "-Xswiftc",
            "-gnone",
            "-Xswiftc",
            "-file-prefix-map",
            "-Xswiftc",
        ])
        .arg(format!("{ROOT}=/signer-mac"));
    command
}

fn versions(dir: &Path) -> Result<()> {
    // The system supplies codesign independently of the Xcode toolchain.
    let build = checked(tool(dir, "/usr/bin/sw_vers").arg("-buildVersion"))?;
    ensure!(
        build.trim() == "25G83",
        "Release requires macOS build 25G83 for codesign"
    );
    println!("macOS build {}", build.trim());
    for (program, args, required) in [
        (
            "/usr/bin/xcodebuild",
            &["-version"][..],
            "Xcode 27.1\nBuild version 27A9275",
        ),
        (
            "/usr/bin/xcrun",
            &["swift", "--version"],
            "6.4 (swiftlang-6.4.0.34.1 clang-2100.3.34.1)",
        ),
        ("/usr/bin/xcrun", &["--show-sdk-version"], "27.0"),
        ("/usr/bin/xcrun", &["--show-sdk-build-version"], "26A425"),
        ("/usr/bin/xcrun", &["ld", "-v"], "PROJECT:ld-27037.1"),
    ] {
        let output = checked(tool(dir, program).args(args))?;
        ensure!(output.contains(required), "Build requires {required}");
        println!("{required}");
    }
    Ok(())
}

fn build(dir: &Path) -> Result<(Vec<u8>, Value)> {
    // The Swift 6.4 native backend stamps the actual SDK (27.0) and keeps LC_UUID.
    checked(swift(dir, "build").args([
        "--build-system",
        "native",
        "-debug-info-format",
        "none",
        "-c",
        "release",
        "--product",
        "signer-mac",
    ]))
    .context("Swift release build")?;
    let file = dir.join("scratch/release/signer-mac");
    let sign = || tool(dir, "/usr/bin/codesign");
    checked(
        sign()
            .args([
                "--sign",
                "-",
                "--identifier",
                IDENTIFIER,
                "--options",
                "runtime",
                "--force",
            ])
            .arg(&file),
    )?;
    checked(sign().args(["--verify", "--strict"]).arg(&file))?;
    let details = checked(sign().args(["-d", "--verbose=4"]).arg(&file))?;
    ensure!(
        details.contains("(adhoc,runtime)")
            && details.contains("Mach-O thin (arm64)")
            && details.contains(&format!("Identifier={IDENTIFIER}")),
        "Wrong signer identity or platform"
    );
    let cdhash = details
        .lines()
        .find_map(|line| line.strip_prefix("CDHash="))
        .filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .context("Missing SHA-256 CodeDirectory hash")?;
    let binary = fs::read(file)?;
    let record = compatibility(&binary, cdhash)?;
    Ok((binary, record))
}

fn main() -> Result<()> {
    ensure!(
        cfg!(all(target_os = "macos", target_arch = "aarch64")),
        "Release requires darwin/arm64"
    );
    let path = std::env::args_os()
        .nth(1)
        .context("Supply a new archive path")?;
    let dir = tempfile::tempdir()?;
    versions(dir.path())?;
    let (binary, record) = build(dir.path())?;
    let bytes = archive(&binary, &record)?;
    let mut file = fs::File::create_new(path)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    println!("{record}");
    println!("archive {}", digest(&bytes));
    Ok(())
}

#[cfg(test)]
#[path = "../../Tests/package.rs"]
mod tests;
