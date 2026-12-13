use conduit_conformance::{run_matching_with_threads, standing};
use serde::Serialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

struct Repository(PathBuf);
impl Drop for Repository {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}
fn copy_tree(source: &Path, destination: &Path) {
    std::fs::create_dir(destination).unwrap();
    for entry in std::fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let target = destination.join(entry.file_name());
        if entry.path().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}
#[derive(Serialize)]
struct Row<'a> {
    id: &'a str,
    kind: &'a str,
    reason: &'a str,
}
#[derive(Serialize)]
struct Fragment<'a> {
    promises: Vec<Row<'a>>,
}
fn write_rows(path: &Path, ids: &[&str]) {
    let promises = ids
        .iter()
        .map(|id| Row {
            id,
            kind: "unbuilt",
            reason: "Added by the register integration test.",
        })
        .collect();
    std::fs::write(
        path,
        serde_json::to_string_pretty(&Fragment { promises }).unwrap() + "\n",
    )
    .unwrap();
}

#[test]
fn the_runner_reads_the_register() {
    let repository = Repository(
        std::env::temp_dir().join(format!("conduit-owed-integration-{}", std::process::id())),
    );
    std::fs::create_dir(&repository.0).unwrap();
    let original = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    for name in ["spec", "conformance"] {
        copy_tree(&original.join(name), &repository.0.join(name));
    }
    // This test creates all of its rows; it does not depend on any live fragment.
    let id = "TST-999999";
    let before = standing(&repository.0).unwrap();
    assert!(
        !before
            .lines()
            .any(|line| line.starts_with(&format!("{id}:")))
    );
    let promise_file = repository
        .0
        .join("spec")
        .join("promises")
        .join("contracts.yaml");
    let mut promises = std::fs::read(&promise_file).unwrap();
    promises.extend_from_slice(b"\n---\n");
    promises.extend(serde_json::to_vec(&json!([{"id":id,"when":"The register test runs.","then":"Its added promise needs a case or row."}])).unwrap());
    std::fs::write(&promise_file, promises).unwrap();
    let case_path = repository
        .0
        .join("conformance")
        .join("language")
        .join("loader")
        .join("bom")
        .join("case.yaml");
    let case: Value = serde_json::from_slice(&std::fs::read(&case_path).unwrap()).unwrap();
    let case_id = case["id"].as_str().unwrap();
    let message = run_matching_with_threads(&repository.0, case_id, 1).unwrap_err();
    assert!(
        message.contains(id) && message.contains("add a case"),
        "{message}"
    );
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_conduit-conformance"))
        .arg("--standing")
        .arg(&repository.0)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .starts_with("FAIL ")
    );
    let owed = repository.0.join("conformance").join("owed");
    std::fs::create_dir_all(&owed).unwrap();
    let fragment = owed.join("register-test.yaml");
    assert!(!fragment.exists());
    write_rows(&fragment, &[id]);
    assert_eq!(
        run_matching_with_threads(&repository.0, case_id, 1)
            .unwrap()
            .passed
            .len(),
        1
    );
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_conduit-conformance"))
        .arg("--standing")
        .arg(&repository.0)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains(&format!("{id}: cases: none; owed: register-test (unbuilt)")));
    assert!(!text.lines().any(|line| line.starts_with("PASS ")));
    let index: Value = serde_json::from_slice(
        &std::fs::read(
            repository
                .0
                .join("conformance")
                .join("language")
                .join("loader")
                .join("index.yaml"),
        )
        .unwrap(),
    )
    .unwrap();
    let cited = index["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == case_id)
        .unwrap()["promises"][0]
        .as_str()
        .unwrap();
    let mut ids = [id, cited];
    ids.sort();
    write_rows(&fragment, &ids);
    let message = run_matching_with_threads(&repository.0, case_id, 1).unwrap_err();
    assert!(
        message.contains(cited) && message.contains("remove its row"),
        "{message}"
    );
}
