use conduit_conformance::run_matching_with_threads;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const ID: &str = "loader-leading-bom";
const REASON: &str = "the build lacks the changed BOM expectation; order 163 test fixture";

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
        let path = entry.path();
        let target = destination.join(entry.file_name());
        if path.is_dir() {
            copy_tree(&path, &target);
        } else {
            std::fs::copy(path, target).unwrap();
        }
    }
}

impl Repository {
    fn new(name: &str) -> Self {
        let directory = std::env::temp_dir().join(format!(
            "conduit-expected-failures-{name}-{}",
            std::process::id()
        ));
        std::fs::create_dir(&directory).unwrap();
        let repository = Self(directory);
        let original = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        for name in ["spec", "conformance"] {
            copy_tree(&original.join(name), &repository.0.join(name));
        }
        repository
    }

    fn fragments(&self) -> PathBuf {
        self.0.join("conformance").join("expected-failures")
    }

    fn fragment(&self, name: &str, cases: Value) {
        write_value(&self.fragments().join(name), &json!({"cases": cases}));
    }

    fn list(&self, cases: Value) {
        for entry in std::fs::read_dir(self.fragments()).unwrap() {
            let entry = entry.unwrap();
            if entry.file_name() != "README.md" {
                std::fs::remove_file(entry.path()).unwrap();
            }
        }
        if !cases.as_array().unwrap().is_empty() {
            self.fragment("001-a.yaml", cases);
        }
    }

    fn break_case(&self) {
        let path = self
            .0
            .join("conformance")
            .join("language")
            .join("loader")
            .join("bom")
            .join("case.yaml");
        let mut case: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let value = case.pointer_mut("/steps/0/expect/documents/0/a").unwrap();
        assert_eq!(value, "text");
        *value = json!("changed by the test");
        write_value(&path, &case);
    }
}

fn write_value(path: &Path, value: &Value) {
    std::fs::write(path, serde_json::to_string_pretty(value).unwrap() + "\n").unwrap();
}

#[test]
fn a_listed_failing_case_is_reported_apart() {
    let repository = Repository::new("a_listed_failing_case_is_reported_apart");
    repository.break_case();
    repository.list(json!([{"id": ID, "reason": REASON}]));
    let report = run_matching_with_threads(&repository.0, ID, 1).unwrap();
    assert!(report.passed.is_empty());
    assert_eq!(report.expected_failures.len(), 1);
    let failure = &report.expected_failures[0];
    assert_eq!(failure.id, ID);
    assert_eq!(failure.promises, ["SUB-005", "SCH-013"]);
    assert_eq!(failure.reason, REASON);
    assert!(
        failure
            .error
            .contains("language/loader/bom/case.yaml step 1: /documents/0/a")
    );

    let output = std::process::Command::new(env!("CARGO_BIN_EXE_conduit-conformance"))
        .arg(&repository.0)
        .arg(ID)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(!stdout.lines().any(|line| line.starts_with("PASS ")));
    assert!(
        stdout
            .lines()
            .any(|line| { line == format!("EXPECTED FAILURE {ID} (SUB-005, SCH-013): {REASON}") })
    );
    for line in failure.error.lines() {
        assert!(stdout.lines().any(|printed| printed == format!("  {line}")));
    }
    assert_eq!(
        stdout.lines().last(),
        Some("0 cases passed; 1 expected failures")
    );
}

#[test]
fn an_unlisted_failure_fails_the_run() {
    let repository = Repository::new("an_unlisted_failure_fails_the_run");
    repository.break_case();
    repository.list(json!([]));
    let error = run_matching_with_threads(&repository.0, ID, 1).unwrap_err();
    assert!(error.contains("0 cases passed; 1 failed"));
    assert!(error.contains("loader-leading-bom [SUB-005, SCH-013]: loader-leading-bom language/loader/bom/case.yaml step 1: /documents/0/a"));
}

#[test]
fn a_listed_case_that_passes_fails_the_run() {
    let repository = Repository::new("a_listed_case_that_passes_fails_the_run");
    repository.list(json!([{"id": ID, "reason": REASON}]));
    let error = run_matching_with_threads(&repository.0, ID, 1).unwrap_err();
    assert!(error.contains(ID));
    assert!(error.contains(REASON));
    assert!(error.contains("remove its entry"));
    assert!(error.contains(&fragment_path("001-a.yaml")));
}

fn fragment_path(name: &str) -> String {
    format!("conformance/expected-failures/{name}")
}

fn diagnostic(path: &str, problem: &str) -> String {
    format!("{path}: {problem}. See conformance/README.md, \"Expected failures\".")
}

#[test]
fn fragments_are_read_as_one_list() {
    let repository = Repository::new("fragments_are_read_as_one_list");
    repository.break_case();
    repository.list(json!([]));
    // The other case exists but does not match the requested prefix.
    repository.fragment("002-b.yaml", json!([{"id": ID, "reason": REASON}]));
    repository.fragment(
        "001-a.yaml",
        json!([{"id": "loader-depth-limit", "reason": "not run"}]),
    );
    let report = run_matching_with_threads(&repository.0, ID, 1).unwrap();
    assert!(report.passed.is_empty());
    assert_eq!(report.expected_failures.len(), 1);
    let failure = &report.expected_failures[0];
    assert_eq!(failure.id, ID);
    assert_eq!(failure.promises, ["SUB-005", "SCH-013"]);
    assert_eq!(failure.reason, REASON);
    assert!(
        failure
            .error
            .contains("language/loader/bom/case.yaml step 1: /documents/0/a")
    );
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_conduit-conformance"))
        .arg(&repository.0)
        .arg(ID)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(!stdout.lines().any(|line| line.starts_with("PASS ")));
    assert!(
        stdout
            .lines()
            .any(|line| line == format!("EXPECTED FAILURE {ID} (SUB-005, SCH-013): {REASON}"))
    );
    for line in failure.error.lines() {
        assert!(stdout.lines().any(|printed| printed == format!("  {line}")));
    }
    assert_eq!(
        stdout.lines().last(),
        Some("0 cases passed; 1 expected failures")
    );
}

#[test]
fn a_case_listed_twice_is_refused() {
    let repository = Repository::new("a_case_listed_twice_is_refused");
    repository.break_case();
    let entry = json!({"id": ID, "reason": REASON});
    repository.list(json!([entry]));
    repository.fragment("002-b.yaml", json!([entry]));
    assert_eq!(
        run_matching_with_threads(&repository.0, ID, 1).unwrap_err(),
        diagnostic(
            &fragment_path("002-b.yaml"),
            &format!(
                "{ID}: is listed again as entry 1, after entry 1 of {}; keep only one entry for this ID",
                fragment_path("001-a.yaml")
            )
        )
    );
    repository.list(json!([entry, entry]));
    assert_eq!(
        run_matching_with_threads(&repository.0, ID, 1).unwrap_err(),
        diagnostic(
            &fragment_path("001-a.yaml"),
            &format!(
                "{ID}: is listed again as entry 2, after entry 1; keep only one entry for this ID"
            )
        )
    );
}

#[test]
fn the_directory_holds_only_fragments() {
    let repository = Repository::new("the_directory_holds_only_fragments");
    repository.list(json!([]));
    let refused = "not a fragment; a fragment is a regular file directly in conformance/expected-failures/, named as its order's file with .yaml for .md (DEC-190)";
    let retired = repository
        .0
        .join("conformance")
        .join("expected-failures.yaml");
    write_value(&retired, &json!({"cases": []}));
    assert_eq!(
        run_matching_with_threads(&repository.0, ID, 1).unwrap_err(),
        diagnostic(
            "conformance/expected-failures.yaml",
            "retired; move its entries to a fragment under conformance/expected-failures/ named for the order (DEC-190)"
        )
    );
    std::fs::remove_file(retired).unwrap();
    for name in ["Order.yaml", "001.json", "index.yaml", "case.yaml"] {
        let path = repository.fragments().join(name);
        std::fs::write(&path, "not a document").unwrap();
        assert_eq!(
            run_matching_with_threads(&repository.0, ID, 1).unwrap_err(),
            diagnostic(&fragment_path(name), refused)
        );
        std::fs::remove_file(path).unwrap();
    }
    let sub = repository.fragments().join("sub");
    std::fs::create_dir(&sub).unwrap();
    std::fs::write(sub.join("001.yaml"), "not a document").unwrap();
    assert_eq!(
        run_matching_with_threads(&repository.0, ID, 1).unwrap_err(),
        diagnostic(&fragment_path("sub"), refused)
    );
    std::fs::remove_dir_all(sub).unwrap();
    repository.fragment("001-a.yaml", json!([]));
    assert_eq!(
        run_matching_with_threads(&repository.0, ID, 1).unwrap_err(),
        diagnostic(
            &fragment_path("001-a.yaml"),
            "the root's cases is empty; delete the fragment"
        )
    );
    repository.list(json!([]));
    let before = run_matching_with_threads(&repository.0, ID, 1).unwrap();
    std::fs::write(repository.fragments().join("README.md"), "prose, not JSON").unwrap();
    std::fs::write(repository.fragments().join(".hidden.yaml"), "not JSON").unwrap();
    let after = run_matching_with_threads(&repository.0, ID, 1).unwrap();
    assert_eq!(before, after);
    std::fs::remove_dir_all(repository.fragments()).unwrap();
    assert_eq!(
        run_matching_with_threads(&repository.0, ID, 1).unwrap_err(),
        diagnostic(
            "conformance/expected-failures/",
            "not found; restore the directory with its README.md"
        )
    );
}

#[test]
fn listing_cannot_hide_bad_controls_a_missing_file_or_a_failed_scene() {
    let repo = Repository::new("prerequisites");
    let id = "machines-observation-replay";
    repo.list(json!([{"id":id,"reason":"Test product gap."}]));
    let directory = repo.0.join("conformance");
    let path = directory.join("conventions/machines/observation-replay/case.yaml");
    let source = std::fs::read_to_string(&path).unwrap();
    let scene = directory.join("scenes/first-start.yaml");
    let setup = std::fs::read_to_string(&scene).unwrap();
    let run = || run_matching_with_threads(&repo.0, id, 1);
    let controls = |needle: &str| {
        let error = conduit_conformance::standing(&repo.0).unwrap_err();
        assert_eq!(
            error,
            run_matching_with_threads(&repo.0, ID, 1).unwrap_err()
        );
        assert!(error.contains(needle), "{error}");
    };
    for (old, new, error) in [
        ("from: first-start", "from: missing", "unknown scene"),
        (
            "../reported-facts/project.json",
            "../../../../../outside",
            "invalid file alias",
        ),
        ("file: project", "file: unknown", "undeclared file alias"),
        (
            "tool: management.inspect.v1",
            "unexpected: true\n        tool: management.inspect.v1",
            "invalid request",
        ),
        (
            "from: first-start",
            "from: first-start\nprofile: first-build",
            "schema violation",
        ),
        (
            "kind: machine-observe",
            "kind: machine-observe, fake: true",
            "schema violation",
        ),
        (
            "kind: machine-observe",
            "kind: invented",
            "schema violation",
        ),
        ("$guest", "$future", "unresolved symbol"),
        (
            "guest: /reply/structuredContent/id",
            "root: /reply/structuredContent/id",
            "invalid capture",
        ),
        (
            "/reply/structuredContent/id",
            "/state/objects/0",
            "step 2 capture",
        ),
        ("external_intents: []", "private: true", "schema violation"),
    ] {
        assert!(source.contains(old));
        std::fs::write(&path, source.replacen(old, new, 1)).unwrap();
        controls(error);
    }
    std::fs::write(&path, &source).unwrap();
    std::fs::write(&scene, format!("from: first-start\n{setup}")).unwrap();
    controls("scene cycle");
    std::fs::write(
        &scene,
        setup.replace("files: {}", "files: {objects: other.json}"),
    )
    .unwrap();
    controls("invalid file alias");
    for private in ["/state/objects/0/id", "/records/0/data/~2", "$root"] {
        std::fs::write(&scene, setup.replace("/records/19/data/target", private)).unwrap();
        controls("/record_ids");
    }
    std::fs::write(&scene, &setup).unwrap();
    let (_, original) = repo.document("scenes/first-start.yaml");
    for extra in [false, true] {
        let mut changed = original.clone();
        let records = changed["steps"][0]["expect"]["records"]
            .as_array_mut()
            .unwrap();
        if extra {
            records.insert(0, records[0].clone());
        } else {
            records.remove(0);
        }
        write_value(&scene, &changed);
        let error = run().unwrap_err();
        assert!(error.contains("/records: expected") && error.contains("found 20"));
    }
    for (old, new, needle) in [
        ("started: true", "started: false", "/reply/started"),
        (
            "suffixes:",
            "ids: [00000000-0000-4000-8000-000000000001, 00000000-0000-4000-8000-000000000001]\n        suffixes:",
            "reused ID",
        ),
        (
            "      external_intents: []",
            "      external_intents: []\n      absent: [{text: '00000000-0000-4000-8000-0000000000', under: [/records]}]",
            "unexpected text",
        ),
    ] {
        std::fs::write(&scene, setup.replacen(old, new, 1)).unwrap();
        let error = run().unwrap_err();
        assert!(
            error.contains("first-start.yaml step 1") && error.contains(needle),
            "{error}"
        );
        assert!(!error.contains("00000000-0000-4000-8000-0000000000"));
    }
    std::fs::write(&scene, setup).unwrap();
    // An unlisted case must detect changes to multiplicity and correlation.
    let list = directory.join("conventions/machines/list-repeat-after-removal/case.yaml");
    let original: Value = serde_json::from_slice(&std::fs::read(&list).unwrap()).unwrap();
    for size in [1, 3] {
        let mut case = original.clone();
        let objects = case["steps"][2]["expect"]["reply"]["structuredContent"]["objects"]
            .as_array_mut()
            .unwrap();
        assert_eq!(objects.len(), 2);
        objects.resize(size, objects[0].clone());
        write_value(&list, &case);
        let error = conduit_conformance::run_exact(&repo.0, "machines-list-repeat-after-removal")
            .unwrap_err();
        assert!(error.contains("/objects: expected") && error.contains("found 2"));
    }
    let mut changed = original.clone();
    let meta = changed["steps"][4]["expect"]["reply"]["_meta"]
        .as_object_mut()
        .unwrap();
    let invocation = meta.values_mut().find(|v| **v == "$listed").unwrap();
    *invocation = json!("other-invocation");
    write_value(&list, &changed);
    assert!(
        conduit_conformance::run_exact(&repo.0, "machines-list-repeat-after-removal")
            .unwrap_err()
            .contains("/reply/_meta/io.github.shrav-k.conduit~1invocation")
    );
    write_value(&list, &original);
    std::fs::write(
        &path,
        source.replace(
            "reported-facts/project.json",
            "reported-facts/not-there.json",
        ),
    )
    .unwrap();
    assert!(conduit_conformance::standing(&repo.0).is_ok());
    assert!(run().unwrap_err().contains("file alias project"));
    std::fs::write(
        &path,
        source.replace("/reply/structuredContent/id", "/reply/missing"),
    )
    .unwrap();
    assert!(run().unwrap_err().contains("capture pointer missing"));
    std::fs::write(&path, source).unwrap();
    let fragment = repo.fragments().join("001-a.yaml");
    std::fs::write(
        &fragment,
        serde_json::to_vec(&json!({"cases":[{"id":id,"reason":"gap"}]})).unwrap(),
    )
    .unwrap();
    controls("noncanonical");
}

const EXAMPLE: &str = "conventions/machines/observation-replay/case.yaml";
const REPLAY: &str = "machines-observation-replay";
const HOLDER: &str = "language/archives/registered-project-holder/case.yaml";

impl Repository {
    fn document(&self, relative: &str) -> (PathBuf, Value) {
        let path = self.0.join("conformance").join(relative);
        let value = conduit_loader::read_file(&path).unwrap()[0].root.to_json();
        (path, value)
    }

    fn rejected_before_selection(&self, id: &str, at: &str, cause: &str) {
        let error =
            conduit_conformance::standing(&self.0).expect_err("standing accepted an invalid case");
        assert!(
            error.contains(id) && error.contains(at) && error.contains(cause),
            "{error}"
        );
        assert_eq!(conduit_conformance::inventory(&self.0).unwrap_err(), error);
        for prefix in [ID, id] {
            assert_eq!(
                run_matching_with_threads(&self.0, prefix, 1).unwrap_err(),
                error
            );
        }
        assert_eq!(
            conduit_conformance::run_exact(&self.0, id).unwrap_err(),
            error
        );
    }
}

#[test]
fn retained_archive_cannot_capture_private_state() {
    let repo = Repository::new("private-capture");
    let (path, mut case) = repo.document(HOLDER);
    for pointer in ["/state", "/state/objects/0/id"] {
        case["steps"][0]["capture"]["private"] = json!(pointer);
        write_value(&path, &case);
        repo.rejected_before_selection(
            "archives-registered-project-holder",
            "case.yaml",
            "step 1 capture",
        );
    }
}

#[test]
fn evidence_diagnostics_withhold_observation_draws_and_times() {
    let repo = Repository::new("evidence");
    let (path, mut case) = repo.document(EXAMPLE);
    let marker = "synthetic-marker";
    for (evidence, pointer, requirement) in [
        (json!({"ids":[marker]}), "/evidence/ids/0", "UUID"),
        (
            json!({"ids":["10000000-0000-4000-8000-000000000001",marker]}),
            "/evidence/ids/1",
            "UUID",
        ),
        (json!({"time":marker}), "/evidence/time", "date-time"),
    ] {
        case["steps"][2]["input"]["evidence"] = evidence;
        write_value(&path, &case);
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_conduit-conformance"))
            .arg(&repo.0)
            .arg(REPLAY)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(
            !error.contains(marker) && !String::from_utf8(output.stdout).unwrap().contains(marker)
        );
        for detail in [REPLAY, "case.yaml step 3", pointer, requirement] {
            assert!(error.contains(detail), "{error}");
        }
    }
}

#[test]
fn a_private_draw_cannot_reach_an_evidence_diagnostic() {
    let repo = Repository::new("private-draw");
    let (path, mut case) = repo.document(HOLDER);
    case["steps"][0]["input"]["evidence"]["revisions"] =
        json!(["synthetic-marker", "next", "third", "fourth"]);
    case["steps"][0]["capture"]["private"] = json!("/state/objects/10/revision");
    let mut ids: Vec<_> = (1..=10)
        .map(|i| format!("10000000-0000-4000-8000-{i:012}"))
        .collect();
    ids.push("$private".into());
    case["steps"].as_array_mut().unwrap().push(json!({
        "input":{"kind":"stop","evidence":{"time":"2026-12-01T12:00:05Z","ids":ids}},
        "expect":{"reply":{},"records":[],"external_intents":[]}
    }));
    write_value(&path, &case);
    let error =
        conduit_conformance::run_exact(&repo.0, "archives-registered-project-holder").unwrap_err();
    assert!(!error.contains("synthetic-marker"));
    assert!(error.contains("step 1 capture"), "{error}");
}

#[test]
fn fieldless_inputs_reject_extra_members_before_selection() {
    let repo = Repository::new("fieldless");
    let (path, mut case) = repo.document(EXAMPLE);
    case["steps"].as_array_mut().unwrap().push(json!({
        "input":{"kind":"list-tools","identity":{"kind":"none"}},
        "expect":{"reply":{"reason":"refused","diagnostics":[{"ruleId":"IFC-032"}]},
                  "records":[],"external_intents":[]}
    }));
    write_value(&path, &case);
    conduit_conformance::run_exact(&repo.0, REPLAY).unwrap();
    for kind in ["none", "unreadable"] {
        let identity = json!({"kind":kind,"invented":true});
        for input in [
            json!({"kind":"list-tools","identity":identity}),
            json!({"kind":"invoke","request":{"identity":identity,"tool":"test","arguments":{}}}),
            json!({"kind":"respond","identity":identity,"invocation":"test","attempt":1,"responses":{}}),
        ] {
            case["steps"][6]["input"] = input;
            write_value(&path, &case);
            let error = conduit_conformance::run_exact(&repo.0, REPLAY)
                .expect_err("extra identity field accepted");
            assert!(
                error.contains("case.yaml step 7")
                    && error.contains("identity")
                    && error.contains("invented"),
                "{error}"
            );
        }
    }
    for input in [
        json!({"kind":"complete","invocation":"test","attempt":1,"completion":{"kind":"missing","invented":true}}),
        json!({"kind":"complete","invocation":"test","attempt":1,"completion":{"kind":"epoch-refused","invented":true}}),
        json!({"kind":"setup-report","invocation":"test","report":{"kind":"epoch-refused","invented":true}}),
    ] {
        case["steps"][6]["input"] = input;
        write_value(&path, &case);
        let error = conduit_conformance::standing(&repo.0).expect_err("extra field accepted");
        assert!(
            error.contains("case.yaml step 7") && error.contains("invented"),
            "{error}"
        );
    }
}

#[test]
fn unkeyed_instance_reports_are_rejected_before_selection() {
    let repo = Repository::new("instance-reports");
    let (path, mut case) = repo.document(EXAMPLE);
    case["steps"].as_array_mut().unwrap().push(json!({
        "input":{"kind":"setup-report","invocation":"test"},
        "expect":{"reply":{},"records":[],"external_intents":[]}
    }));
    for report in [
        json!({"kind":"inspect-instance","instances":[]}),
        json!({"kind":"start-instance","instance":"i","outcome":"succeeded","providerId":"p"}),
        json!({"kind":"stop-instance","object":"o","machine":"m","outcome":"succeeded"}),
    ] {
        case["steps"][6]["input"]["report"] = report;
        write_value(&path, &case);
        repo.rejected_before_selection(REPLAY, "case.yaml step 7", "/steps/6/input");
    }
}

#[test]
fn a_missing_reason_precedes_an_absence_mismatch_and_names_the_step_once() {
    let repo = Repository::new("reason");
    let (path, mut case) = repo.document(EXAMPLE);
    let expect = &mut case["steps"][4]["expect"];
    expect["reply"] = json!({"accepted":false});
    expect["absent"] = json!(["/reply/reason"]);
    write_value(&path, &case);
    let error = conduit_conformance::run_exact(&repo.0, REPLAY).unwrap_err();
    assert_eq!(error.matches("step 5").count(), 1, "{error}");
    assert!(
        error.contains("reason invalid") && error.contains("ruleId"),
        "{error}"
    );
}

#[test]
fn a_missing_scan_scope_is_never_a_product_failure() {
    let repo = Repository::new("scan");
    let id = "instances-root-stops-an-instance";
    let (path, original) = repo.document("conventions/instances/root-stops-an-instance/case.yaml");
    let mut case = original.clone();
    case["steps"][0]["expect"]["absent"] = json!([{"text":"sentinel","under":["/input_required"]}]);
    write_value(&path, &case);
    let run = || conduit_conformance::run_exact(&repo.0, id);
    let listed = run().unwrap_err();
    assert!(
        listed.contains("step 1")
            && listed.contains("absence scope missing")
            && listed.contains("/input_required"),
        "{listed}"
    );
    write_value(&path, &original);
    let control = run().unwrap();
    assert!(control.expected_failures[0].error.starts_with("step 8:"));
    // An actual text match can satisfy a listing, unless another scope is missing.
    let mut matched = original.clone();
    matched["steps"][0]["expect"]["absent"] = json!([{"text":"started","under":["/reply"]}]);
    write_value(&path, &matched);
    assert!(
        run().unwrap().expected_failures[0]
            .error
            .contains("unexpected text under /reply")
    );
    matched["steps"][0]["expect"]["absent"][0]["under"] = json!(["/reply", "/input_required"]);
    write_value(&path, &matched);
    assert!(listed.contains("/expect/absent/0/under/0"));
    assert_eq!(run().unwrap_err(), listed.replace("/under/0", "/under/1"));
    repo.list(json!([]));
    write_value(&path, &case);
    assert_eq!(run().unwrap_err(), listed);
}

#[test]
fn restore_evidence_is_checked_before_selection() {
    let repo = Repository::new("restore");
    let (path, mut case) = repo.document(EXAMPLE);
    case["steps"].as_array_mut().unwrap().push(json!({
        "input":{"kind":"restore-state","evidence":{"invented":true}},
        "expect":{"reply":{"restored":true},"records":[],"external_intents":[]}
    }));
    write_value(&path, &case);
    repo.rejected_before_selection(REPLAY, "case.yaml step 7", "invalid evidence");
    let error = conduit_conformance::standing(&repo.0).unwrap_err();
    assert!(
        error.contains("invented")
            && error.contains("time, ids, revisions, suffixes and stateBytes")
    );
    case["steps"][6]["input"]["evidence"] = json!({"stateBytes":"synthetic-size-marker"});
    write_value(&path, &case);
    let error = conduit_conformance::standing(&repo.0).unwrap_err();
    assert!(error.contains("case.yaml step 7") && error.contains("/evidence/stateBytes"));
    assert!(error.contains("unsigned integer or null") && !error.contains("synthetic-size-marker"));
    case["steps"][6]["input"] = json!({"kind":"restore-state"});
    write_value(&path, &case);
    conduit_conformance::run_exact(&repo.0, REPLAY).unwrap();
    // Legacy cases do not receive deterministic fill.
    let (legacy, mut body) = repo.document("language/loader/interface-declared/case.yaml");
    body["steps"]
        .as_array_mut()
        .unwrap()
        .push(case["steps"][6].clone());
    write_value(&legacy, &body);
    conduit_conformance::run_exact(&repo.0, "loader-interface-declared").unwrap();
}

#[test]
fn pointers_require_json_pointer_escapes_even_for_absence() {
    let repo = Repository::new("pointers");
    let (path, mut case) = repo.document(EXAMPLE);
    for pointer in [
        "/reply/structuredContent/na~me",
        "/reply/end~",
        "reply/missing",
    ] {
        case["steps"][1]["expect"]["absent"] = json!([pointer]);
        write_value(&path, &case);
        let error =
            conduit_conformance::standing(&repo.0).expect_err("invalid absence pointer accepted");
        assert!(
            error.contains("step 2") && error.contains("pointer"),
            "{error}"
        );
    }
    case["steps"][1]["expect"]["absent"] = json!(["/reply/na~0me~1missing"]);
    write_value(&path, &case);
    conduit_conformance::run_exact(&repo.0, REPLAY).unwrap();
    case["steps"][1]["capture"]["guest"] = json!("/reply/na~me");
    write_value(&path, &case);
    repo.rejected_before_selection(REPLAY, "case.yaml step 2", "pointer");
}

#[test]
fn missing_scene_file_names_the_alias_and_first_read() {
    let repo = Repository::new("file-source");
    let (path, mut scene) = repo.document("scenes/first-start.yaml");
    scene["files"]["scene_input"] = json!("missing.yaml");
    scene["steps"].as_array_mut().unwrap().push(json!({
        "input":{"kind":"read","file":"scene_input","syntax":"yaml"},
        "expect":{"accepted":true,"diagnostics":[],"document_count":1,"documents":[{"a":"text"}]}
    }));
    write_value(&path, &scene);
    conduit_conformance::standing(&repo.0).unwrap();
    let error = conduit_conformance::run_exact(&repo.0, REPLAY).unwrap_err();
    assert!(
        error.contains("scenes/first-start.yaml step 2") && error.contains("scene_input"),
        "{error}"
    );
    scene["files"]["scene_input"] = json!("../language/loader/bom/bom-1.yaml");
    write_value(&path, &scene);
    conduit_conformance::run_exact(&repo.0, REPLAY).unwrap();
}

#[test]
fn test_withhold_evidence() {
    let repo = Repository::new("expanded-evidence");
    let id = "archives-registered-project-holder";
    let (path, original) = repo.document(HOLDER);
    conduit_conformance::run_exact(&repo.0, id).unwrap();
    let draw = "f7d5b163-a5dd-4407-8c1f-f3e89ad72bc6";
    let time = "2026-11-09T12:37:41Z";
    let withheld = |text: &str| !text.contains(draw) && !text.contains(time);
    for (field, marker, capture) in [
        ("ids", draw, "/records/2/data/target"),
        ("time", time, "/records/0/time"),
    ] {
        let mut case = original.clone();
        let step = &mut case["steps"][0];
        step["input"]["evidence"][field] = if field == "ids" {
            let mut ids: Vec<_> = (1..=32)
                .map(|n| format!("10000000-0000-4000-8000-{n:012}"))
                .collect();
            ids[0] = draw.into();
            json!(ids)
        } else {
            // This variant supplies a different time and checks it by capture on inspection.
            for record in step["expect"]["records"].as_array_mut().unwrap() {
                assert_eq!(
                    record.as_object_mut().unwrap().remove("time"),
                    Some(json!("2026-11-09T12:00:00Z"))
                );
            }
            json!(time)
        };
        step["capture"]["observed"] = json!(capture);
        // Check that inspection returns this same draw or time from registration.
        let registered = if field == "ids" {
            json!({"data":{"target":"$observed"}})
        } else {
            json!({"time":"$observed"})
        };
        case["steps"][1]["expect"]["reply"]["structuredContent"]["records"] =
            json!([registered,{"type":"access-decision"},{"type":"invocation-dispatched"}]);
        write_value(&path, &case);
        conduit_conformance::run_exact(&repo.0, id).unwrap();

        let pointer = "/reply/structuredContent/declared/name";
        *case["steps"][1]["expect"].pointer_mut(pointer).unwrap() = json!("$observed");
        assert_eq!(case.to_string().matches(marker).count(), 1);
        write_value(&path, &case);
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_conduit-conformance"))
            .arg(&repo.0)
            .arg(id)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(
            withheld(&error) && withheld(&String::from_utf8(output.stdout).unwrap()),
            "CLI disclosed {field}"
        );
        assert!(
            error.contains("case.yaml step 2") && error.contains(pointer),
            "{error}"
        );

        // Listed mismatches take the report's success channel.
        repo.list(json!([{"id":id,"reason":"Test product gap."}]));
        let listed = conduit_conformance::run_exact(&repo.0, id).unwrap();
        let diagnostic = listed.expected_failures[0].to_string();
        assert!(
            diagnostic.contains("case.yaml step 2")
                && diagnostic.contains(pointer)
                && withheld(&diagnostic)
        );
        repo.list(json!([]));
    }
}

#[test]
fn test_tagged_identity() {
    let repo = Repository::new("tagged-identity");
    let (path, original) = repo.document(EXAMPLE);
    for (tag, reason, rule) in [
        ("object", "", ""),
        ("none", "refused", "IFC-032"),
        ("unreadable", "unavailable", "ACC-037"),
    ] {
        let mut case = original.clone();
        let (index, positional) = if tag == "object" {
            (1, json!(["object", "$root"]))
        } else {
            case["steps"].as_array_mut().unwrap().push(json!({
                "input":{"kind":"invoke","request":{"identity":{"kind":tag},"tool":"abc","arguments":{}}},
                "expect":{
                    "reply":{"isError":true,"_meta":{"io.github.shrav-k.conduit/reason":reason},
                        "structuredContent":{"diagnostics":[{"ruleId":rule}]}},
                    "records":[{"type":"access-decision"},{"type":"request-ended"}],
                    "external_intents":[]
                }
            }));
            (6, json!([tag]))
        };
        write_value(&path, &case);
        conduit_conformance::run_exact(&repo.0, REPLAY).unwrap();
        case["steps"][index]["input"]["request"]["identity"] = positional;
        write_value(&path, &case);
        repo.rejected_before_selection(
            REPLAY,
            &format!("case.yaml step {}", index + 1),
            "/request/identity",
        );
        let error = conduit_conformance::standing(&repo.0).unwrap_err();
        assert!(error.contains("map") && error.contains("kind"), "{error}");
    }
}

const DRAW: &str = "172a18cc-2828-4252-acd2-1acde7c70ce1";

fn replay_with_draw(case: &mut Value) {
    let mut ids: Vec<_> = (513..=520)
        .map(|n| format!("00000000-0000-4000-8000-{n:012}"))
        .collect();
    ids[1] = DRAW.into();
    case["steps"][1]["input"]["evidence"]["ids"] = json!(ids);
    assert_eq!(case.to_string().matches(DRAW).count(), 1);
}

fn streams(repo: &Repository, mode: &str, status: i32) -> String {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_conduit-conformance"));
    if mode == "--standing" {
        command.arg(mode).arg(&repo.0);
    } else {
        command.arg(&repo.0).arg(mode);
    }
    let output = command.output().unwrap();
    assert_eq!(output.status.code(), Some(status));
    let text = String::from_utf8([output.stdout, output.stderr].concat()).unwrap();
    for marker in [
        DRAW,
        "2026-12-02T12:00:41Z",
        "revision-marker-781",
        "h74pz",
        "935027814",
    ] {
        assert!(!text.contains(marker), "evidence in {mode} output");
    }
    text
}

#[test]
fn test_d19() {
    let repo = Repository::new("storage");
    let (path, mut case) = repo.document(EXAMPLE);
    replay_with_draw(&mut case);
    write_value(&path, &case);
    let text = streams(&repo, REPLAY, 0);
    assert!(text.contains("1 cases passed"));
    let report = conduit_conformance::run_exact(&repo.0, REPLAY).unwrap();
    let samples = &report.passed[0].storage;
    assert_eq!(samples.len(), 7);
    assert!(!json!(samples).to_string().contains(DRAW));
    for sample in &samples[2..] {
        let entry = &sample["invocations"][1];
        assert!(entry.get("id").is_none());
        assert_eq!(entry["ordinal"], 2);
        assert!(entry["bytes"].is_number() && entry["keyed"].is_boolean());
        assert!(entry["state"].is_string());
    }
    // Check the same channels with markers in all five evidence fields.
    let evidence = &mut case["steps"][1]["input"]["evidence"];
    evidence["time"] = json!("2026-12-02T12:00:41Z");
    evidence["revisions"] = json!(["revision-marker-781"]);
    evidence["suffixes"] = json!(["h74pz"]);
    evidence["stateBytes"] = json!(935027814);
    write_value(&path, &case);
    streams(&repo, REPLAY, 0);
    case["steps"][4]["expect"]["reply"]["diagnostics"][0]["ruleId"] = json!("MCH-009");
    write_value(&path, &case);
    for listed in [false, true] {
        if listed {
            repo.list(json!([{"id":REPLAY,"reason":"Test product gap."}]));
        }
        let text = streams(&repo, REPLAY, i32::from(!listed));
        for part in [
            "case.yaml step 5",
            "/reply/diagnostics/0/ruleId",
            "rule=projection",
        ] {
            assert!(text.contains(part), "missing {part}");
        }
    }
}

#[test]
fn test_identity_keeps_location() {
    let repo = Repository::new("identity-location");
    let (path, original) = repo.document(EXAMPLE);
    for (n, evidence) in [
        (5, json!({"stateBytes":2})),
        (1, json!({"stateBytes":2})),
        (5, json!({"revisions":["kind"]})),
        (5, json!({"stateBytes":8})),
    ] {
        let mut case = original.clone();
        case["steps"][n]["input"]["evidence"] = evidence;
        write_value(&path, &case);
        conduit_conformance::run_exact(&repo.0, REPLAY).unwrap();
        case["steps"][1]["input"]["request"]["identity"] = json!(["object", "$root"]);
        write_value(&path, &case);
        for mode in [REPLAY, "--standing", ID] {
            let text = streams(&repo, mode, 1);
            for part in [
                REPLAY,
                "case.yaml step 2",
                "/request/identity",
                "supply a map containing kind",
                "rule=identity-map",
            ] {
                assert!(text.contains(part), "missing {part} in {mode}");
            }
        }
    }
}

#[test]
fn test_recovery_keeps_location() {
    let repo = Repository::new("recovery-location");
    let (path, mut case) = repo.document(EXAMPLE);
    case["steps"].as_array_mut().unwrap().push(json!({
        "input":{"kind":"restore-state","evidence":{"stateBytes":7,"invented":true}},
        "expect":{"reply":{"restored":true},"records":[],"external_intents":[]}
    }));
    write_value(&path, &case);
    let text = streams(&repo, "--standing", 1);
    for part in [
        "case.yaml step 7",
        "/evidence",
        "recovery evidence accepts only",
        "rule=recovery-evidence",
    ] {
        assert!(text.contains(part), "missing {part}");
    }
}

#[test]
fn schema_and_projection_keep_their_locations() {
    let repo = Repository::new("schema-location");
    let (path, original) = repo.document(EXAMPLE);
    let mut schema = original.clone();
    schema["steps"][2]["input"]["evidence"] = json!({"ids":"synthetic-array-marker"});
    write_value(&path, &schema);
    let invalid = streams(&repo, "--standing", 1);
    assert!(invalid.contains("(/properties/steps/items/properties/input/oneOf)"));
    let mut projection = original;
    projection["steps"][1]["input"]["evidence"] = json!({"stateBytes":0});
    projection["steps"][4]["expect"]["reply"]["diagnostics"][0]["ruleId"] = json!("MCH-009");
    write_value(&path, &projection);
    let mismatch = streams(&repo, REPLAY, 1);
    assert!(!invalid.contains("synthetic-array-marker"));
    for (error, parts) in [
        (
            invalid,
            ["case.yaml step 3", "/steps/2/input", "rule=case-schema"],
        ),
        (
            mismatch,
            [
                "case.yaml step 5",
                "/reply/diagnostics/0/ruleId",
                "rule=projection",
            ],
        ),
    ] {
        for part in parts {
            assert!(error.contains(part), "missing {part}");
        }
    }
}

#[test]
fn listed_core_tool_cannot_skip_declared_output_samples() {
    let repo = Repository::new("output-samples");
    let id = "e05-core-replace";
    let (path, mut case) = repo.document("interface/schemas/e05-core-replace/case.yaml");
    repo.list(json!([{"id":id,"reason":"Test product gap."}]));
    case["steps"][0]["expect"]["schema_samples"][0]["outputSchema"] = json!([]);
    write_value(&path, &case);
    repo.rejected_before_selection(
        id,
        "case.yaml step 1",
        "/expect/schema_samples/0/outputSchema",
    );
}

#[test]
fn listed_controls_cannot_defer_an_invalid_sample_source() {
    let repo = Repository::new("sample-source");
    let (path, original) = repo.document(EXAMPLE);
    let mut case = original.clone();
    repo.list(json!([{"id":REPLAY,"reason":"Test product gap."}]));
    case["steps"][0]["expect"]["schema_samples"] = json!([{"format":"duration","valid":[true]}]);
    write_value(&path, &case);
    repo.rejected_before_selection(REPLAY, "case.yaml step 1", "/expect/schema_samples/0");
    case["steps"][0]["expect"]["schema_samples"][0]["state"] = json!({});
    write_value(&path, &case);
    repo.rejected_before_selection(REPLAY, "case.yaml step 1", "case-schema");

    write_value(&path, &original);
    let id = "e05-core-register";
    let (path, mut case) = repo.document("interface/schemas/e05-core-register/case.yaml");
    repo.list(json!([{"id":id,"reason":"Test product gap."}]));
    for operation in [
        "register.v1",
        "synthetic-marker#register.v1",
        "@core#register",
        "@core#register.v1#extra",
    ] {
        case["steps"][0]["expect"]["schema_samples"][0]["operation"] = json!(operation);
        write_value(&path, &case);
        repo.rejected_before_selection(
            id,
            "case.yaml step 1",
            "/expect/schema_samples/0/operation",
        );
        let error = conduit_conformance::standing(&repo.0).unwrap_err();
        assert!(
            !error.contains(operation) && !error.contains("synthetic-marker"),
            "{error}"
        );
    }
    // An earlier public capture can supply the entire qualified selection.
    let (_, setup) = repo.document("language/sectioned/located-existing/case.yaml");
    let mut registration = setup["steps"][0].clone();
    registration["capture"] = json!({"op":"/records/0/data/operation"});
    for name in ["initial.json", "existing.json"] {
        case["files"][name] = json!(format!(
            "../../../language/sectioned/located-existing/{name}"
        ));
    }
    case["steps"][0]["expect"]["schema_samples"][0]["operation"] = json!("$op");
    case["steps"]
        .as_array_mut()
        .unwrap()
        .insert(0, registration);
    write_value(&path, &case);
    repo.list(json!([]));
    conduit_conformance::run_exact(&repo.0, id).unwrap();
}

#[test]
fn listed_recovery_checks_literal_draws_and_time_before_selection() {
    let repo = Repository::new("recovery-literals");
    let (path, mut case) = repo.document(EXAMPLE);
    repo.list(json!([{"id":REPLAY,"reason":"Test product gap."}]));
    case["steps"].as_array_mut().unwrap().push(json!({
        "input":{"kind":"restore-state"},
        "expect":{"reply":{"restored":true},"records":[],"external_intents":[]}
    }));
    for (value, pointer) in [
        (json!({"ids":["synthetic-marker"]}), "/evidence/ids/0"),
        (json!({"time":"synthetic-marker"}), "/evidence/time"),
    ] {
        case["steps"][6]["input"]["evidence"] = value;
        write_value(&path, &case);
        repo.rejected_before_selection(REPLAY, "case.yaml step 7", pointer);
        assert!(
            !conduit_conformance::standing(&repo.0)
                .unwrap_err()
                .contains("synthetic-marker")
        );
    }
}
