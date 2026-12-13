use sha2::{Digest, Sha256};
use std::{fs, io::Read, process::Command};
#[test]
fn deterministic_host_archive_metadata_and_digest() {
    for document in include_str!("../contracts.yaml").split("\n---\n") {
        if !document.contains("kind: Type\n") {
            continue;
        }
        assert!(document.contains(
            "  machine: {kinds: [computer], platforms: [darwin/arm64, linux/amd64, linux/arm64]}\n"
        ));
        if document.contains("  family: Resource\n") && document.contains("  offers:") {
            if document.contains("core#secret.v1") {
                assert!(!document.contains("  protocols:"));
            } else {
                assert!(document.contains("  protocols: {mcp: {}}\n"));
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let pack = || {
        let o = Command::new(env!("CARGO_BIN_EXE_package"))
            .output()
            .unwrap();
        assert!(o.status.success(), "package build failed");
        String::from_utf8(o.stdout).unwrap().trim().to_string()
    };
    let first = pack();
    let hash = first.split_once("sha256:").unwrap().1;
    let archive_path = root.join("dist/secrets-file.tar.gz");
    let path = archive_path.to_str().unwrap();
    let bytes = fs::read(path).unwrap();
    assert!(format!("{:x}", Sha256::digest(&bytes)) == hash);
    assert!(fs::read_to_string(format!("{path}.sha256")).unwrap() == format!("{hash}\n"));
    assert!(pack() == first);
    assert!(fs::read(path).unwrap() == bytes, "archive bytes differ");
    assert!(bytes[4..8] == [0; 4]);
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(bytes.as_slice()));
    let mut names = Vec::new();
    for e in tar.entries().unwrap() {
        let mut e = e.unwrap();
        let name = e.path().unwrap().display().to_string();
        let h = e.header();
        assert!(h.as_ustar().is_some());
        assert!(h.uid().unwrap() == 0);
        assert!(h.gid().unwrap() == 0);
        assert!(h.mtime().unwrap() == 0);
        assert!(
            h.mode().unwrap()
                == if name.starts_with("bin/") {
                    0o755
                } else {
                    0o644
                }
        );
        let mut content = Vec::new();
        e.read_to_end(&mut content).unwrap();
        if name.starts_with("bin/") {
            assert!(
                content == fs::read(env!("CARGO_BIN_EXE_secrets-file")).unwrap(),
                "archive binary differs"
            );
        } else {
            assert!(
                content == fs::read(root.join(&name)).unwrap(),
                "archive document differs"
            );
        }
        names.push(name);
    }
    assert!(
        names
            == vec![
                format!("bin/{}", secrets_file::BINARY),
                "conduit.yaml".into(),
                "contracts.yaml".into(),
                "README.md".into()
            ]
    );
}
