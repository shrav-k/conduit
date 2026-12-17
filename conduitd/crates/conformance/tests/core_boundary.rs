//! Check the pure boundary against real built-in templates and the portable first-start input.
use conduit_controller::{Context, Evidence, Input, Request, State, step};
use conduit_loader::{Specification, read_file};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn fixture() -> (Context, Value) {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let specification = Specification::read(&root.join("spec")).unwrap();
    let mut templates = BTreeMap::new();
    for document in read_file(&root.join("spec/core/templates.yaml")).unwrap() {
        let value = document.root.to_json();
        templates.insert(
            value["metadata"]["name"].as_str().unwrap().to_string(),
            value,
        );
    }
    let case = read_file(
        &conduit_conformance::case_fixtures().join("conventions/first-start/initial/case.yaml"),
    )
    .unwrap();
    let input = case[0].root.to_json()["steps"][0]["input"].clone();
    (
        Context {
            builtin: None,
            core_package: specification.names().core_package.clone(),
            meta_prefix: read_file(&root.join("spec/names.yaml")).unwrap()[0]
                .root
                .to_json()["metaPrefix"]
                .as_str()
                .unwrap()
                .into(),
            templates,
            own_launch_receiver: false,
            credential_enforcer: false,
            record_source: "urn:conduit:first-build".into(),
            core_environment: conduit_conformance::core_environment(&root, &specification).unwrap(),
        },
        input,
    )
}

#[test]
fn same_boundary_values_give_the_same_transition_and_restored_state_keeps_ids() {
    let (context, input) = fixture();
    let initial = State::default();
    let first = step(
        &initial,
        serde_json::from_value(input.clone()).unwrap(),
        &context,
    )
    .unwrap();
    let again = step(
        &initial,
        serde_json::from_value(input.clone()).unwrap(),
        &context,
    )
    .unwrap();
    assert_eq!(
        serde_json::to_value(&first).unwrap(),
        serde_json::to_value(again).unwrap()
    );
    let restored: State =
        serde_json::from_slice(&serde_json::to_vec(&first.state).unwrap()).unwrap();
    let mut restart_input = input;
    restart_input["evidence"]["ids"] = serde_json::json!([]);
    let repeat = step(
        &restored,
        serde_json::from_value(restart_input).unwrap(),
        &context,
    )
    .unwrap();
    assert_eq!(repeat.reply, json!({"started":false}));
    assert_eq!(repeat.state, restored);
    assert!(repeat.records.is_empty());
    assert!(repeat.external_intents.is_empty());
}

#[test]
fn partial_allocations_and_reused_ids_never_publish_partial_state() {
    let (context, mut input) = fixture();
    for fault in ["27", "28", "29", "reuse", "revision", "suffix"] {
        let mut partial = input.clone();
        let e = &mut partial["evidence"];
        let expected = match fault {
            "reuse" => {
                e["ids"][29] = e["ids"][0].clone();
                "reused"
            }
            "revision" => {
                e["revisions"].as_array_mut().unwrap().pop();
                "ten revisions"
            }
            "suffix" => {
                e["suffixes"][3] = json!("?");
                "four five-character suffixes"
            }
            _ => {
                e["ids"]
                    .as_array_mut()
                    .unwrap()
                    .truncate(fault.parse().unwrap());
                "exhausted "
            }
        };
        let state = State::default();
        let error = step(&state, serde_json::from_value(partial).unwrap(), &context).unwrap_err();
        assert!(error.contains(expected), "{fault}: {error}");
    }
    // Exhaust only after objects and some records were constructed privately.
    input["evidence"]["ids"]
        .as_array_mut()
        .unwrap()
        .truncate(12);
    let state = State::default();
    let before = state.clone();
    assert!(
        step(
            &state,
            serde_json::from_value(input.clone()).unwrap(),
            &context
        )
        .unwrap_err()
        .contains("exhausted")
    );
    assert_eq!(state, before);
    input["evidence"]["ids"][3] = input["evidence"]["ids"][0].clone();
    assert!(
        step(&state, serde_json::from_value(input).unwrap(), &context)
            .unwrap_err()
            .contains("reused")
    );
    assert_eq!(state, before);
}

#[test]
fn unsupported_input_does_not_become_a_conduit_reason() {
    let (_, mut input) = fixture();
    input["kind"] = serde_json::json!("tick");
    assert!(serde_json::from_value::<Input>(input).is_err());
}

#[test]
fn registration_requires_both_open_conduits_listing_the_operation() {
    let (context, input) = fixture();
    let mut state = step(
        &State::default(),
        serde_json::from_value(input).unwrap(),
        &context,
    )
    .unwrap()
    .state;
    let root = state.objects[4]["id"].as_str().unwrap().to_owned();
    let management = state.objects[2]["id"].as_str().unwrap().to_owned();
    let management_conduit = state.objects[5]["id"].as_str().unwrap().to_owned();
    let operation = format!("{}#register.v1", context.core_package);
    let grant = json!({"id":"00000000-0000-4000-8000-000000000050", "kind":"Conduit",
        "state":"ready", "open":true, "consumer":root, "target":state.objects[0]["id"],
        "protocol":"mcp",
        "operations":[operation]});
    state.objects.retain(|o| o["local_name"] != "core");
    let grant_index = state.objects.len();
    state.objects.push(grant);
    let request = Request {
        sender: root.clone(),
        caller: root,
        conduit: management_conduit,
        target: management,
        operation,
    };
    let documents = read_file(
        &conduit_conformance::case_fixtures()
            .join("language/first-start/protected/project/management.yaml"),
    )
    .unwrap()
    .into_iter()
    .map(|d| d.root.to_json())
    .collect::<Vec<_>>();
    for fault in [
        "none",
        "missing",
        "closed",
        "not-ready",
        "unlisted",
        "other-consumer",
        "other-target",
        "management-closed",
        "management-unlisted",
    ] {
        let mut initial = state.clone();
        match fault {
            "none" => {}
            "missing" => {
                initial.objects.pop();
            }
            "closed" => initial.objects[grant_index]["open"] = json!(false),
            "not-ready" => initial.objects[grant_index]["state"] = json!("registered"),
            "unlisted" => initial.objects[grant_index]["operations"] = json!([]),
            "other-consumer" => {
                initial.objects[grant_index]["consumer"] = initial.objects[3]["id"].clone()
            }
            "other-target" => {
                initial.objects[grant_index]["target"] = initial.objects[3]["id"].clone()
            }
            "management-closed" => initial.objects[5]["open"] = json!(false),
            "management-unlisted" => initial.objects[5]["operations"] = json!([]),
            _ => unreachable!(),
        }
        let result = step(
            &initial,
            Input::Submit {
                evidence: Evidence {
                    state_bytes: None,
                    time: "2026-11-09T12:00:00Z".into(),
                    ids: vec![
                        "00000000-0000-4000-8000-000000000100".into(),
                        "00000000-0000-4000-8000-000000000101".into(),
                    ],
                    revisions: vec![],
                    suffixes: vec![],
                },
                request: request.clone(),
                documents: documents.clone(),
            },
            &context,
        )
        .unwrap();
        assert_eq!(result.state.objects, initial.objects, "{fault}");
        assert!(result.external_intents.is_empty(), "{fault}");
        if fault == "none" {
            assert_eq!(result.reply["reason"], "invalid");
            assert_eq!(result.reply["diagnostics"][0]["ruleId"], "FST-006");
        } else {
            assert_eq!(result.reply["reason"], "refused", "{fault}");
            assert_eq!(
                result.reply["diagnostics"][0]["ruleId"],
                if fault.starts_with("management-") {
                    "ACC-001"
                } else {
                    "ACC-033"
                }
            );
            assert_eq!(
                result.reply["diagnostics"][0]["properties"]["refusal"]["tier"],
                2
            );
            assert!(
                result
                    .decisions
                    .iter()
                    .any(|d| d.promises.iter().any(|p| p == "OPS-023"))
            );
        }
    }
}

#[test]
fn registration_allocation_failures_leave_objects_records_and_allocations_untouched() {
    use conduit_controller::packages::Project;
    let (mut context, input) = fixture();
    let initial = step(
        &State::default(),
        serde_json::from_value(input).unwrap(),
        &context,
    )
    .unwrap()
    .state;
    let repository = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let spec = Specification::read(&repository.join("spec")).unwrap();
    let core = conduit_loader::read_project(&repository.join("spec/core"), &spec).unwrap();
    let mut documents = core
        .documents
        .iter()
        .map(|d| d.root.to_json())
        .collect::<Vec<_>>();
    for entry in std::fs::read_dir(repository.join("spec/schemas")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|s| s == "yaml") {
            documents.extend(read_file(&path).unwrap().iter().map(|d| d.root.to_json()));
        }
    }
    let evidence = Evidence {
        state_bytes: None,
        time: "2026-11-09T12:00:00Z".into(),
        ids: (100..112)
            .map(|i| format!("00000000-0000-4000-8000-{i:012}"))
            .collect(),
        revisions: vec!["t".into(), "i".into(), "default".into()],
        suffixes: vec!["d0000".into()],
    };
    let request = Request {
        sender: initial.objects[4]["id"].as_str().unwrap().into(),
        caller: initial.objects[4]["id"].as_str().unwrap().into(),
        conduit: initial.objects[5]["id"].as_str().unwrap().into(),
        target: initial.objects[2]["id"].as_str().unwrap().into(),
        operation: format!("{}#register.v1", context.core_package),
    };
    let project = Project {
        manifest: None,
        directory: None,
        documents: vec![
            json!({"apiVersion":spec.names().api_version,"kind":"Pool","from":"pool","metadata":{"name":"p"}}),
            json!({"apiVersion":spec.names().api_version,"kind":"Pool","metadata":{"name":"pool"},"spec":{"type":format!("{}#pool.v1",context.core_package)}}),
        ],
    };
    let builtin = Project {
        manifest: core.manifest.map(|d| d.root.to_json()),
        documents,
        directory: None,
    };
    let resolution =
        conduit_controller::packages::Catalog::new(builtin.clone(), vec![], &context.core_package)
            .unwrap()
            .resolve(&Project {
                manifest: None,
                documents: vec![],
                directory: None,
            })
            .unwrap();
    context.core_environment =
        serde_json::from_value(resolution.reply["environment"].clone()).unwrap();
    context.builtin = Some(builtin.clone());
    let original = initial.clone();
    for fault in ["exhausted", "reused"] {
        let mut allocations = evidence.clone();
        if fault == "exhausted" {
            allocations.ids.truncate(3);
        } else {
            allocations.ids[1] = allocations.ids[0].clone();
        }
        let result = step(
            &initial,
            Input::RegisterProject {
                snapshots: vec![],
                builtin: builtin.clone(),
                project: project.clone(),
                evidence: allocations,
                request: request.clone(),
            },
            &context,
        );
        assert!(result.unwrap_err().contains(fault));
        assert_eq!(initial, original);
    }
    let accepted = step(
        &initial,
        Input::RegisterProject {
            snapshots: vec![],
            builtin,
            project,
            evidence,
            request,
        },
        &context,
    )
    .unwrap();
    assert_eq!(accepted.reply["accepted"], true);
    assert_eq!(accepted.state.objects.len(), initial.objects.len() + 3);
    assert_eq!(accepted.records.len(), 8);
    assert!(accepted.external_intents.is_empty());
}

#[test]
fn archive_transition_is_deterministic_and_installed_state_survives_serialization() {
    use conduit_controller::{
        archives::{ArchiveInput, FetchCompletion},
        packages::{Project, bytes_digest},
    };
    let (context, _) = fixture();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let spec = Specification::read(&root.join("spec")).unwrap();
    let core = conduit_loader::read_project(&root.join("spec/core"), &spec).unwrap();
    let mut documents: Vec<_> = core.documents.iter().map(|d| d.root.to_json()).collect();
    let mut paths: Vec<_> = std::fs::read_dir(root.join("spec/schemas"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "yaml"))
        .collect();
    paths.sort();
    for path in paths {
        documents.extend(read_file(&path).unwrap().iter().map(|d| d.root.to_json()));
    }
    let builtin = Project {
        manifest: core.manifest.map(|d| d.root.to_json()),
        documents,
        directory: None,
    };
    let bytes =
        std::fs::read(root.join("conformance/fixtures/s1/archives/filesystem.tar.gz")).unwrap();
    let archive = ArchiveInput {
        name: "filesystem.tar.gz".into(),
        address: "example.org/s1/filesystem".into(),
        version: "0.1.0".into(),
        digest: bytes_digest(&bytes),
        directory: None,
        completion: FetchCompletion::Complete { bytes },
    };
    let input = Input::InstallArchive {
        archive: archive.clone(),
        snapshots: vec![],
        builtin: builtin.clone(),
    };
    let empty = State::default();
    let first = step(&empty, input.clone(), &context).unwrap();
    let again = step(&empty, input, &context).unwrap();
    assert_eq!(
        serde_json::to_value(&first).unwrap(),
        serde_json::to_value(again).unwrap()
    );
    assert_eq!(first.reply["accepted"], true);
    assert_eq!(empty, State::default());
    let restored: State =
        serde_json::from_slice(&serde_json::to_vec(&first.state).unwrap()).unwrap();
    assert_eq!(restored, first.state);
    let mut repeat = archive;
    repeat.completion = FetchCompletion::Unavailable;
    let repeated = step(
        &restored,
        Input::InstallArchive {
            archive: repeat,
            snapshots: vec![],
            builtin,
        },
        &context,
    )
    .unwrap();
    assert_eq!(repeated.reply["outcome"], "succeeded");
    assert_eq!(repeated.state, restored);
    assert!(repeated.records.is_empty());
    assert!(repeated.external_intents.is_empty());
}

#[test]
fn trust_domain_is_validated_before_allocation_and_never_changes() {
    let (context, input) = fixture();
    for domain in [
        "".to_owned(),
        "UPPER.example".into(),
        "space domain".into(),
        "a/b".into(),
        "é".into(),
        "a".repeat(256),
    ] {
        let mut invalid = input.clone();
        invalid["trustDomain"] = json!(domain);
        let empty = State::default();
        assert!(
            step(&empty, serde_json::from_value(invalid).unwrap(), &context)
                .unwrap_err()
                .contains("FST-007")
        );
        assert_eq!(empty, State::default());
    }
    let state = step(
        &State::default(),
        serde_json::from_value(input.clone()).unwrap(),
        &context,
    )
    .unwrap()
    .state;
    let mut changed = input;
    changed["trustDomain"] = json!("another.example");
    assert!(
        step(&state, serde_json::from_value(changed).unwrap(), &context)
            .unwrap_err()
            .contains("never changes")
    );
    assert!(conduit_controller::valid_trust_domain(&"a".repeat(255)));
    assert!(conduit_controller::valid_trust_domain(
        "tenant_1.example-domain"
    ));
}

#[test]
fn condition_contract_and_first_start_observations_agree() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let spec = Specification::read(&root.join("spec")).unwrap();
    let schema = spec.contract_validator("condition.v1").unwrap();
    let condition = json!({"type":"running","reason":"run-running","status":"true","message":"The run is running.","source":"urn:test","lastTransitionTime":"2026-12-01T12:00:00Z"});
    assert!(schema.is_valid(&condition));
    for (field, value) in [
        ("status", json!("True")),
        ("status", json!(false)),
        ("reason", json!("BadReason")),
        ("type", json!("Running")),
    ] {
        let mut bad = condition.clone();
        bad[field] = value;
        assert!(!schema.is_valid(&bad));
    }
    let mut missing = condition;
    missing.as_object_mut().unwrap().remove("source");
    assert!(!schema.is_valid(&missing));
    let (c, input) = fixture();
    let t = step(
        &State::default(),
        serde_json::from_value(input.clone()).unwrap(),
        &c,
    )
    .unwrap();
    let machine = t
        .state
        .objects
        .iter()
        .find(|o| o["kind"] == "Machine" && o["first_start"] == true)
        .unwrap();
    let mut marked = t
        .records
        .iter()
        .filter(|r| r["data"].get("check").is_some());
    let check = &marked.next().unwrap()["data"];
    assert!(marked.next().is_none());
    assert_eq!(check["check"], "first-start");
    assert_eq!(check["target"], machine["id"]);
    assert_eq!(t.state.allocated_ids.len(), 30);
    let mut old = serde_json::to_value(t.state).unwrap();
    old["objects"][0]["status"]["conditions"] = json!([{"type":"Running","reason":"RunStopped","status":"False"},{"type":"SignInUndone","reason":"SignOutFailed","status":"False"}]);
    let loaded: State = serde_json::from_value(old).unwrap();
    assert_eq!(
        loaded.objects[0]["status"]["conditions"],
        json!([{"type":"running","reason":"run-stopped","status":"false"},{"type":"sign-in-undone","reason":"sign-out-failed","status":"false"}])
    );
}
