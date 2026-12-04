use root_adopts_probe::{double_text, is_client_operation, management, older_store, repository};
use serde_json::Value;
use std::{fs, process::Command};

fn output() -> (tempfile::TempDir, tempfile::TempDir, std::process::Output) {
    let home = tempfile::tempdir().unwrap();
    let temporary = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_adopt-probe"))
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", home.path())
        .env("TMPDIR", temporary.path())
        .output()
        .unwrap();
    (home, temporary, output)
}

#[test]
fn probe_writes_only_in_its_temporary_directories() {
    let (home, temporary, output) = output();
    assert!(output.status.success(), "probe itself failed");
    for directory in [home.path(), temporary.path()] {
        assert_eq!(fs::read_dir(directory).unwrap().count(), 0);
        for bytes in [&output.stdout, &output.stderr] {
            assert!(!String::from_utf8_lossy(bytes).contains(directory.to_str().unwrap()));
        }
    }
}

#[test]
fn probe_store_lacks_only_the_two_operations() {
    let directory = tempfile::tempdir().unwrap();
    let (shell, before, _written) = older_store(directory.path()).unwrap();
    // Observe the persisted fixture through the reopened shell, not the proposed edit.
    let after = management(&shell).unwrap();
    let mut expected = before.clone();
    expected["operations"]
        .as_array_mut()
        .unwrap()
        .retain(|op| !is_client_operation(op.as_str().unwrap()));
    assert_eq!(
        before["operations"].as_array().unwrap().len(),
        after["operations"].as_array().unwrap().len() + 2,
        "reopened management must lack exactly the two operations"
    );
    assert_eq!(
        after, expected,
        "reopened management must match the fixture"
    );
    let source = fs::read_to_string(repository().join("spec/core/templates.yaml")).unwrap();
    let template = source
        .split("  name: root-management\n")
        .nth(1)
        .unwrap()
        .split("---")
        .next()
        .unwrap();
    let operations: Vec<_> = template
        .lines()
        .filter_map(|line| line.strip_prefix("  - "))
        .filter(|op| !is_client_operation(op))
        .collect();
    assert_eq!(after["operations"], serde_json::json!(operations));
    drop(shell);
}

#[test]
fn probe_double_removes_only_the_two_operations() {
    let core = repository().join("spec/core");
    let mut removed_documents = 0;
    let mut removed_items = 0;
    for entry in fs::read_dir(core).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "yaml") {
            continue;
        }
        let original = fs::read_to_string(path).unwrap();
        let (modified, documents, items) = double_text(&original);
        removed_documents += documents;
        removed_items += items;
        // Independent line walk: every kept line is unchanged and in order; a removed
        // line must be in an operation document or itself name a removed list item.
        let mut kept = modified.lines().peekable();
        for document in original.split("---\n") {
            let operation = document.lines().any(|l| l == "kind: Operation")
                && document
                    .lines()
                    .any(|l| l == "  name: admit-client.v1" || l == "  name: remove-client.v1");
            for line in document.lines() {
                if kept.peek() == Some(&"---") {
                    kept.next();
                }
                if kept.peek() == Some(&line) {
                    kept.next();
                } else {
                    assert!(
                        operation
                            || (line.trim_start().starts_with("- ")
                                && is_client_operation(line.trim())),
                        "unexpected removed line"
                    );
                }
            }
        }
        assert!(kept.next().is_none(), "line added");
    }
    assert_eq!(removed_documents, 2);
    assert!(removed_items >= 2);
}

#[test]
fn probe_prints_one_object_per_step() {
    let (_home, _temporary, output) = output();
    assert!(output.status.success(), "probe itself failed");
    assert!(output.stderr.is_empty());
    let lines = String::from_utf8(output.stdout).unwrap();
    let mut steps = std::collections::BTreeSet::new();
    for line in lines.lines() {
        let value: Value = serde_json::from_str(line).unwrap();
        let keys: Vec<_> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, ["arm", "observed", "step"]);
        assert!(steps.insert((
            value["arm"].clone().to_string(),
            value["step"].clone().to_string()
        )));
    }
    for (arm, count) in [("A", 7), ("B", 4)] {
        for step in 0..count {
            assert!(steps.contains(&(
                serde_json::json!(arm).to_string(),
                serde_json::json!(format!("{arm}{step}")).to_string()
            )));
        }
    }
}
