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

#[test]
fn adapted_runner_preserves_owed_checks() {
    let repo =
        Repository(std::env::temp_dir().join(format!("conduit-adapted-{}", std::process::id())));
    std::fs::create_dir(&repo.0).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    for name in ["spec", "conformance"] {
        copy_tree(&root.join(name), &repo.0.join(name));
    }
    let spec = repo.0.join("spec/promises/contracts.yaml");
    let mut bytes = std::fs::read(&spec).unwrap();
    bytes.extend_from_slice(b"\n---\n");
    let promises = ["TST-991", "TST-992"];
    bytes.extend(serde_json::to_vec(&promises.map(|id|
        json!({"id":id,"when":"A case is waiting.","then":"The register accounts for it."}))).unwrap());
    std::fs::write(spec, bytes).unwrap();

    let directory = repo.0.join("conformance");
    let fragment = directory.join("owed/register-test.yaml");
    let list = |rows: &[(&str, &str)]| {
        let promises = rows
            .iter()
            .map(|(id, kind)| Row {
                id,
                kind,
                reason: "The synthetic case is waiting.",
            })
            .collect();
        std::fs::write(
            &fragment,
            serde_json::to_string_pretty(&Fragment { promises }).unwrap() + "\n",
        )
        .unwrap();
    };
    let loader = directory.join("language/loader");
    let index = loader.join("index.yaml");
    let read =
        |path: &Path| serde_json::from_slice::<Value>(&std::fs::read(path).unwrap()).unwrap();
    let write = |path: &Path, v: &Value| {
        std::fs::write(path, serde_json::to_string_pretty(v).unwrap() + "\n").unwrap()
    };
    let mut catalog = read(&index);
    let add = |catalog: &mut Value, id: &str, promise: &str| {
        let mut case = read(&loader.join("bom/case.yaml"));
        case["id"] = json!(id);
        case["promises"] = json!([promise]);
        for path in case["files"].as_object_mut().unwrap().values_mut() {
            *path = json!(format!("../bom/{}", path.as_str().unwrap()));
        }
        std::fs::create_dir(loader.join(id)).unwrap();
        write(&loader.join(id).join("case.yaml"), &case);
        let rows = catalog["cases"].as_array_mut().unwrap();
        rows.push(
            json!({"id":id,"case":format!("language/loader/{id}/case.yaml"),"promises":[promise]}),
        );
        rows.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
        write(&index, catalog);
    };
    add(&mut catalog, "waiting", "TST-992");
    let subset = || run_matching_with_threads(&repo.0, "loader-leading-bom", 1);
    let refusal = |rule: u8, id: &str| {
        let message = standing(&repo.0).unwrap_err();
        assert_eq!(message, subset().unwrap_err());
        assert!(
            message.contains(&format!("{id}: register check {rule}:")),
            "{message}"
        );
        assert!(message.contains("conformance/owed/") || message.contains("manifest.yaml"));
    };
    let waiting = ("TST-991", "unrun");
    let cited = ("TST-992", "ahead-of-build");
    for (check, id, rows) in [
        (1, "TST-991", vec![cited]),
        (2, "TST-992", vec![waiting, ("TST-992", "unbuilt")]),
        (3, "TST-991", vec![("TST-991", "ahead-of-build"), cited]),
        (4, "TST-991", vec![waiting, waiting, cited]),
        (4, "TST-993", vec![waiting, cited, ("TST-993", "unbuilt")]),
    ] {
        list(&rows);
        refusal(check, id);
        list(&[waiting, cited]);
        assert!(standing(&repo.0).unwrap().contains("register-test (unrun)"));
        assert_eq!(subset().unwrap().passed.len(), 1);
    }
    let manifest = directory.join("manifest.yaml");
    let original = read(&manifest);
    for policy in [None, Some("sometimes")] {
        let mut meta = original.clone();
        meta.as_object_mut().unwrap().remove("newPromisesOwed");
        if let Some(value) = policy {
            meta["newPromisesOwed"] = json!(value);
        }
        write(&manifest, &meta);
        refusal(4, "newPromisesOwed");
        write(&manifest, &original);
    }
    // A single new citation makes an unrun row invalid. Clear it, then
    // show that the longer ID really executes and cannot affect exact selection.
    add(&mut catalog, "waiting-longer", "TST-991");
    refusal(2, "TST-991");
    list(&[cited]);
    assert!(
        standing(&repo.0)
            .unwrap()
            .contains("TST-991: cases: waiting-longer; owed: none")
    );
    let longer = loader.join("waiting-longer/case.yaml");
    let good = read(&longer);
    let mut broken = good.clone();
    broken["steps"][0]["expect"]["document_count"] = json!(42);
    write(&longer, &broken);
    let exact = |id| conduit_conformance::run_exact(&repo.0, id);
    assert_eq!(exact("waiting").unwrap().passed[0].id, "waiting");
    assert!(
        exact("waiting-longer")
            .unwrap_err()
            .contains("document_count")
    );
    assert!(
        run_matching_with_threads(&repo.0, "waiting", 1)
            .unwrap_err()
            .contains("waiting-longer")
    );
    write(&longer, &good);
    assert_eq!(exact("waiting-longer").unwrap().passed.len(), 1);
    assert_eq!(
        run_matching_with_threads(&repo.0, "waiting", 1)
            .unwrap()
            .passed
            .len(),
        2
    );
    assert!(run_matching_with_threads(&repo.0, "absent-prefix", 1).is_err());
}
