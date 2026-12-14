//! Host packaging with deterministic USTAR metadata and gzip header, adapted from
//! `secrets-file`'s packer.
use flate2::{Compression, GzBuilder};
use sha2::{Digest, Sha256};
use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// Whether `cargo run` or `cargo test` sets this variable for the program it runs. Build scripts
/// may read these, and a nested build that inherits them rebuilds what the outer build just
/// built; without them it finds the outer build's output current, and compiles nothing.
fn set_for_programs(name: &str) -> bool {
    matches!(
        name,
        "CARGO_MANIFEST_DIR"
            | "CARGO_MANIFEST_PATH"
            | "CARGO_MANIFEST_LINKS"
            | "CARGO_CRATE_NAME"
            | "CARGO_BIN_NAME"
            | "CARGO_PRIMARY_PACKAGE"
            | "CARGO_TARGET_TMPDIR"
            | "CARGO_RUSTC_CURRENT_DIR"
            | "OUT_DIR"
    ) || name.starts_with("CARGO_PKG_")
        || name.starts_with("CARGO_BIN_EXE_")
}

fn cargo(root: &Path) -> Command {
    let mut command = Command::new("cargo");
    command.current_dir(root);
    for name in std::env::vars_os().map(|(name, _)| name) {
        if set_for_programs(&name.to_string_lossy()) {
            command.env_remove(name);
        }
    }
    command
}

fn run() -> Result<(), Box<dyn Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let built = cargo(root)
        .args(["build", "--locked", "--release", "--bin", docker::PROGRAM])
        .status()?;
    if !built.success() {
        return Err("the provider's build failed".into());
    }
    // Locate custom Cargo target directories through cargo metadata, rather than assumptions.
    let metadata = cargo(root)
        .args(["metadata", "--locked", "--no-deps", "--format-version", "1"])
        .output()?;
    if !metadata.status.success() {
        return Err("cargo metadata failed".into());
    }
    let metadata: serde_json::Value = serde_json::from_slice(&metadata.stdout)?;
    let binary = PathBuf::from(
        metadata["target_directory"]
            .as_str()
            .ok_or("cargo metadata named no target directory")?,
    )
    .join("release")
    .join(docker::PROGRAM);
    let gzip = GzBuilder::new()
        .mtime(0)
        .operating_system(255)
        .write(Vec::new(), Compression::default());
    let mut tar = tar::Builder::new(gzip);
    for (name, bytes, mode) in [
        (format!("bin/{}", docker::PROGRAM), fs::read(binary)?, 0o755),
        (
            "conduit.yaml".into(),
            fs::read(root.join("conduit.yaml"))?,
            0o644,
        ),
        (
            "contracts.yaml".into(),
            fs::read(root.join("contracts.yaml"))?,
            0o644,
        ),
        ("README.md".into(), fs::read(root.join("README.md"))?, 0o644),
    ] {
        let mut header = tar::Header::new_ustar();
        header.set_size(bytes.len() as u64);
        header.set_mode(mode);
        header.set_uid(0);
        header.set_gid(0);
        header.set_mtime(0);
        header.set_cksum();
        tar.append_data(&mut header, name, bytes.as_slice())?;
    }
    let bytes = tar.into_inner()?.finish()?;
    let digest = format!("{:x}", Sha256::digest(&bytes));
    fs::create_dir_all(root.join("dist"))?;
    let path = root.join("dist/docker.tar.gz");
    fs::write(&path, &bytes)?;
    fs::write(path.with_extension("gz.sha256"), format!("{digest}\n"))?;
    println!("docker.tar.gz sha256:{digest}");
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("packing the docker package failed: {error}");
        std::process::exit(1);
    }
}
