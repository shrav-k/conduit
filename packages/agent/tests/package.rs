use sha2::{Digest, Sha256};
use std::{fs, io::Read, path::Path, process::Command};

#[test]
fn deterministic_contract_archive_metadata_and_digest() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let pack = || {
        let output = Command::new(env!("CARGO_BIN_EXE_package"))
            .output()
            .unwrap();
        assert!(output.status.success(), "package build failed: {output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    let first = pack();
    let (printed, digest) = first.rsplit_once('#').unwrap();
    let path = root.join("dist/agent.tar.gz");
    assert_eq!(Path::new(printed), path);
    let bytes = fs::read(&path).unwrap();
    assert_eq!(format!("{:x}", Sha256::digest(&bytes)), digest);
    assert_eq!(
        fs::read_to_string(path.with_extension("gz.sha256")).unwrap(),
        format!("{digest}\n")
    );
    assert_eq!(pack(), first);
    assert_eq!(fs::read(path).unwrap(), bytes, "archive bytes differ");
    assert_eq!(&bytes[4..8], &[0; 4]);
    assert_eq!(bytes[9], 255);
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(bytes.as_slice()));
    let mut names = Vec::new();
    for entry in archive.entries().unwrap() {
        let mut entry = entry.unwrap();
        let name = entry.path().unwrap().display().to_string();
        let header = entry.header();
        assert!(header.as_ustar().is_some());
        assert_eq!(header.uid().unwrap(), 0);
        assert_eq!(header.gid().unwrap(), 0);
        assert_eq!(header.mtime().unwrap(), 0);
        assert_eq!(header.mode().unwrap(), 0o644);
        assert_eq!(header.username().unwrap(), Some(""));
        assert_eq!(header.groupname().unwrap(), Some(""));
        let mut content = Vec::new();
        entry.read_to_end(&mut content).unwrap();
        assert_eq!(content, fs::read(root.join(&name)).unwrap());
        names.push(name);
    }
    assert_eq!(names, ["conduit.yaml", "contracts.yaml", "README.md"]);
}

#[test]
fn standard_conduit_templates_keep_their_operations() {
    let manifest = include_str!("../conduit.yaml");
    let exports: Vec<_> = manifest
        .split_once("\nexports:\n")
        .unwrap()
        .1
        .lines()
        .take_while(|line| line.starts_with("- "))
        .collect();
    assert!(
        exports.ends_with(&["- turn", "- conversation", "- history"]),
        "exports must end with turn, conversation and history"
    );
    let contracts = include_str!("../contracts.yaml");
    let turn = contracts
        .split("\n---\n")
        .find(|document| document.contains("\n  name: turn.v1\n"))
        .unwrap();
    let output = turn.split_once("\n  outputSchema:\n").unwrap().1;
    assert!(output.contains("\n      structured: {type: object}\n"));
    assert!(output.contains("\n    required: [text, clientTools]\n"));
    for template in [
        r#"---
apiVersion: github.com/shrav-k/conduit/v0
kind: Conduit
metadata:
  name: turn
spec:
  capability: '#conversation.v1'
  operations: ['#turn.v1']
"#,
        r#"---
apiVersion: github.com/shrav-k/conduit/v0
kind: Conduit
metadata:
  name: conversation
spec:
  capability: '#conversation.v1'
  operations: ['#turn.v1', '#new-conversation.v1']
"#,
        r#"---
apiVersion: github.com/shrav-k/conduit/v0
kind: Conduit
metadata:
  name: history
spec:
  capability: '#history-reading.v1'
  operations: ['#history.v1']
"#,
    ] {
        assert_eq!(
            contracts.matches(template).count(),
            1,
            "expected one copy of:\n{template}"
        );
    }
}

#[test]
fn history_documents_the_boundary_between_turn_text_and_events() {
    let contracts = include_str!("../contracts.yaml");
    let (_, history) = contracts.split_once("\n  name: history.v1\n").unwrap();
    let (description, _) = history.split_once("\nspec:\n").unwrap();
    let (source, text) = ("contract", description);
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        text.contains("message and final text as written"),
        "{source} must state that turn text is kept as written"
    );
    assert!(
        text.contains("even when the client stream carries them"),
        "{source} must state that excluded events are discarded"
    );
    let document = |name: &str| {
        contracts
            .split("\n---\n")
            .find(|doc| doc.lines().any(|line| line == format!("  name: {name}")))
            .unwrap_or_else(|| panic!("missing contract {name}"))
    };
    let capability = document("history-reading.v1");
    assert!(capability.contains("kind: Capability\n"));
    assert!(capability.ends_with("  operations: ['#history.v1']"));
    let operation = document("history.v1");
    assert!(operation.contains("kind: Operation\n"));
    assert!(operation.contains("  startsModelWork: false\n"));
    assert!(!operation.contains("\n  effect:"));
    for shape in [
        "since: {type: integer, minimum: 0, default: 0}",
        "count: {type: integer, minimum: 1, maximum: 50, default: 20}",
        "maxItems: 50",
        "latest: {type: integer, minimum: 0}",
        "enum: [running, completed, failed, interrupted]",
        "required: [index, invocation, caller, message, text, state, startedAt, endedAt]",
        "required: [turns, latest]",
    ] {
        assert!(operation.contains(shape), "missing history shape: {shape}");
    }
    assert_eq!(operation.matches("additionalProperties: false").count(), 3);
}
