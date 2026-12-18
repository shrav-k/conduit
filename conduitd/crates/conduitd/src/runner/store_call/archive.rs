//! Build the installed file program. For the read-only store take only its two
//! declarations, with an inert member where the program would be.
use super::*;
pub(super) const READ_ONLY: &str = "secrets-keychain";

pub(super) fn archive(repo: &Path, dir: &Path, name: &str) -> (String, String) {
    use conduit_controller::packages::bytes_digest;
    let package = repo.join("packages/secrets-file");
    let (program, manifest, contracts) = if name == "secrets-file" {
        // A parallel build can unlink Cargo's executable alias after the
        // build exits. Serialize just the build and copy across test processes.
        let build = fs::File::open(package.join("Cargo.toml")).unwrap();
        build.lock().unwrap();
        let output = Command::new("cargo")
            .current_dir(&package)
            .args([
                "build",
                "--release",
                "--locked",
                "--offline",
                "--message-format=json",
                "--bin",
                name,
            ])
            .output()
            .unwrap();
        assert!(output.status.success());
        let path = output
            .stdout
            .split(|b| *b == b'\n')
            .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
            .find(|v| v["target"]["name"] == name && v["executable"].is_string())
            .unwrap();
        (
            fs::read(path["executable"].as_str().unwrap()).unwrap(),
            fs::read(package.join("conduit.yaml")).unwrap(),
            fs::read(package.join("contracts.yaml")).unwrap(),
        )
    } else {
        // Only the actual read-only declarations are relevant. No native binary.
        (
            b"unexecutable".to_vec(),
            fs::read(repo.join("packages/secrets-keychain/conduit.yaml")).unwrap(),
            fs::read(repo.join("packages/secrets-keychain/contracts.yaml")).unwrap(),
        )
    };
    let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(gzip);
    for (path, bytes, mode) in [
        (format!("bin/{name}"), program, 0o755),
        ("conduit.yaml".into(), manifest, 0o644),
        ("contracts.yaml".into(), contracts, 0o644),
    ] {
        let mut header = tar::Header::new_ustar();
        header.set_size(bytes.len() as u64);
        header.set_mode(mode);
        header.set_cksum();
        tar.append_data(&mut header, path, &bytes[..]).unwrap();
    }
    let bytes = tar.into_inner().unwrap().finish().unwrap();
    let digest = bytes_digest(&bytes);
    let path = dir.join(format!("{name}.tar.gz"));
    fs::write(&path, bytes).unwrap();
    (format!("{}#{digest}", path.display()), digest)
}
