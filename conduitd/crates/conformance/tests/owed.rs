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

#[test]
fn standing_checks_cases_before_counting_their_citations() {
    let repository = Repository(std::env::temp_dir().join(format!(
        "conduit-standing-integration-{}",
        std::process::id()
    )));
    std::fs::create_dir(&repository.0).unwrap();
    let message = standing(&repository.0).unwrap_err();
    assert!(message.starts_with("conformance/:"), "{message}");
    assert!(message.ends_with("pass the repository root"), "{message}");
    let original = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    for name in ["spec", "conformance"] {
        copy_tree(&original.join(name), &repository.0.join(name));
    }
    // Add a promise and index entry of our own; no live register row is changed.
    let id = "TST-999";
    assert!(!standing(&repository.0).unwrap().contains(id));
    let promise_file = repository.0.join("spec/promises/contracts.yaml");
    let mut promises = std::fs::read(&promise_file).unwrap();
    promises.extend_from_slice(b"\n---\n");
    promises.extend(serde_json::to_vec(&json!([{"id":id,"when":"The standing test runs.","then":"A citation needs an actual matching case."}])).unwrap());
    std::fs::write(promise_file, promises).unwrap();
    let loader = repository.0.join("conformance/language/loader");
    let index_path = loader.join("index.yaml");
    let mut index: Value = serde_json::from_slice(&std::fs::read(&index_path).unwrap()).unwrap();
    let case_id = "standing-test-case";
    index["cases"].as_array_mut().unwrap().push(json!({
        "id":case_id,
        "case":format!("language/loader/{case_id}/case.yaml"),
        "promises":[id],
        "safety_rows":[]
    }));
    std::fs::write(index_path, serde_json::to_vec_pretty(&index).unwrap()).unwrap();
    let message = standing(&repository.0).unwrap_err();
    assert!(message.contains(case_id), "{message}");
    assert!(message.contains("entry lists a missing case"), "{message}");
    assert_eq!(
        run_matching_with_threads(&repository.0, "loader-leading-bom", 1).unwrap_err(),
        message
    );
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_conduit-conformance"))
        .arg("--standing")
        .arg(&repository.0)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8(output.stderr).unwrap().contains(&message));

    let case_directory = loader.join(case_id);
    std::fs::create_dir(&case_directory).unwrap();
    let case_path = case_directory.join("case.yaml");
    let mut case = json!({
        "id":case_id,"layers":["language"],"promises":[id],
        "title":"Standing validates a case without executing it.",
        "profile":"first-build","initial":{"recipe":"empty"},
        "files":{"not-read.json":"missing.json"},
        "steps":[{"input":{"kind":"read","file":"not-read.json","syntax":"json"},
                  "expect":{"accepted":true,"diagnostics":[],"document_count":1}}]
    });
    std::fs::write(&case_path, serde_json::to_vec_pretty(&case).unwrap()).unwrap();
    // Executing this case would fail because its input file deliberately does not exist.
    let text = standing(&repository.0).unwrap();
    assert!(
        text.contains(&format!("{id}: cases: {case_id}; owed: none")),
        "{text}"
    );
    case["promises"] = index["cases"][0]["promises"].clone();
    std::fs::write(case_path, serde_json::to_vec_pretty(&case).unwrap()).unwrap();
    let message = standing(&repository.0).unwrap_err();
    assert!(
        message.contains("coverage index differs from case"),
        "{message}"
    );
}
