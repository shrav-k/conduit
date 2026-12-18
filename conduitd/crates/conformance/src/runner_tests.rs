//! Exercise the case boundary independently of the input schema and CLI.
use super::*;

#[test]
fn record_count_identifies_unexpected_placement_before_completion() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut suite = prepare(&root, Some("machines-observation-replay")).unwrap();
    let (path, mut case) = suite.prepared.pop().unwrap();
    // Reproduce the pre-placement projection in memory.
    let records = case.steps[case.setup_steps]["expect"]["records"]
        .as_array_mut()
        .unwrap();
    if records[12]["type"] == "access-decision" {
        records.remove(12);
    }
    assert_eq!(records.len(), 14);
    let error = suite.execute(&path, &case).unwrap_err().message();
    for part in [
        "case.yaml step 1",
        "expected 14 items, found 15",
        "unexpected access-decision",
        "/records/12",
        "position 13",
        "placement",
        "CON-036",
        "[rule=projection]",
    ] {
        assert!(error.contains(part), "missing {part}");
    }
    assert!(!error.contains("00000000-0000-4000-"));
}

#[test]
fn record_count_identifies_missing_items_without_echoing_values() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut suite = prepare(&root, Some("machines-observation-replay")).unwrap();
    let (path, mut case) = suite.prepared.pop().unwrap();
    let marker = "172a18cc-2828-4252-acd2-1acde7c70ce1";
    let records = case.steps[0]["expect"]["records"].as_array_mut().unwrap();
    records.insert(
        1,
        json!({"type":"request-ended","data":{"ruleId":"MCH-009","target":marker}}),
    );
    records.insert(4, json!({"type":marker,"data":{"ruleId":"MARKER-123"}}));
    let error = suite.execute(&path, &case).unwrap_err().message();
    for part in [
        "first-start.yaml step 1",
        "expected 22 items, found 20",
        "missing request-ended",
        "/records/1",
        "position 2",
        "MCH-009",
        "/records/4",
        "position 5",
        "[rule=projection]",
    ] {
        assert!(error.contains(part), "missing {part}");
    }
    assert!(!error.contains(marker) && !error.contains("MARKER-123"));
}

#[test]
fn rejection_keeps_controller_rule_and_field() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut suite = prepare(&root, Some("first-start-store")).unwrap();
    let (path, mut case) = suite.prepared.pop().unwrap();
    let mut inspect = case
        .steps
        .iter()
        .find(|step| step["input"]["request"]["tool"] == "core.inspect.v1")
        .unwrap()
        .clone();
    let evidence = &mut inspect["input"]["evidence"];
    evidence
        .as_object_mut()
        .unwrap()
        .remove("stateBytes")
        .unwrap();
    let draw = evidence["ids"][0].as_str().unwrap().to_owned();
    case.steps.truncate(3);
    case.steps.push(inspect);
    let error = suite.execute(&path, &case).unwrap_err().message();
    assert!(!error.contains(&draw));
    assert!(
        error.contains("step 4:")
            && error.contains("/evidence/stateBytes")
            && error.contains("committed stateBytes")
            && error.contains("[rule=FST-008]"),
        "{error}"
    );

    // A rule-like string in a detail must neither replace the actual rule
    // nor turn a free-text error into a new rule.
    for (message, rule, pointer) in [
        (
            format!("machine.name {draw} is not a name (OBJ-001); nothing changed"),
            "OBJ-001",
            "/machine/name",
        ),
        (
            format!("SCH-015: unresolved {draw} (FST-008)"),
            "SCH-015",
            "/input",
        ),
        (
            "malformed trustDomain (FST-007)".into(),
            "FST-007",
            "/trustDomain",
        ),
        (
            "replacement was not validated: TPL-102".into(),
            "TPL-102",
            "/input",
        ),
        (format!("MARKER-123: {draw}"), "controller-input", "/input"),
        (
            format!("unknown {draw} (FST-008)"),
            "controller-input",
            "/input",
        ),
    ] {
        let text = controller(message).to_string();
        assert!(text.contains(&format!("[rule={rule}]")) && text.contains(pointer));
        assert!(!text.contains(&draw) && !text.contains("MARKER-123") && !text.contains("FST-008"));
    }
}

#[test]
fn rejection_keeps_submitted_filename() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let id = "contracts-agent-login";
    let mut suite = prepare(&root, Some(id)).unwrap();
    let (path, mut case) = suite.prepared.pop().unwrap();
    let report = suite
        .verdicts(vec![(&case, suite.execute(&path, &case))])
        .unwrap();
    assert!(report.expected_failures.is_empty());
    assert!(matches!(report.passed.as_slice(), [pass] if pass.id == id && pass.steps == 2));

    // Submit the obsolete login pointer under the same project filename.
    *case.files.get_mut("types.json").unwrap() = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/invalid-login.json"
    )
    .into();
    let failure = suite.execute(&path, &case).unwrap_err();
    assert!(matches!(failure, Failure::Product(_)), "{failure:?}");
    let error = failure.message();
    assert!(
        error.contains("step 1:")
            && error.contains("types.json document 1")
            && error.contains("/spec/login")
            && error.contains("[rule=SUB-005]"),
        "{error}"
    );
}

#[test]
fn identity_positions_are_closed_in_preparation_and_dispatch() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let suite = prepare_cases(&root).unwrap();
    let (path, case) = &suite.prepared[0];
    let run = |v: &Value| {
        steps::run(&steps::Step {
            base: path.parent().unwrap(),
            case,
            input: v,
            kind: v["kind"].as_str().unwrap(),
            state: &State::default(),
            context: &suite.context,
            spec: &suite.spec,
            resolution: None,
        })
    };
    let mut failures = Vec::new();
    let mut reject = |input: &Value, at: &str| {
        let prepared = steps::validate(input);
        let dispatched = run(input);
        if !matches!((&prepared,&dispatched), (Err(a),Err(Failure::Harness(b))) if a==b && a.to_string().contains(at))
        {
            failures.push(format!("{} {at}", input["kind"]));
        }
    };
    // Include every kind in the split schema, even when no case uses a kind.
    let directory = root.join("conformance/case-schema/inputs");
    for entry in std::fs::read_dir(directory).unwrap() {
        let schema = read_value(&entry.unwrap().path()).unwrap();
        let kind = &schema["properties"]["kind"];
        for tag in kind
            .get("const")
            .into_iter()
            .chain(kind["enum"].as_array().into_iter().flatten())
        {
            let mut control = suite.prepared.iter()
                .flat_map(|(_, case)| &case.steps)
                .map(|step| &step["input"])
                .find(|input| input["kind"] == *tag)
                .cloned()
                .unwrap_or_else(|| match tag.as_str().unwrap() {
                    "cancel" | "expire-outputs" => json!({"kind":tag,"invocation":"test"}),
                    "stop" => json!({"kind":tag}),
                    "request" | "registration-orders" => {
                        let mut v = json!({"kind":tag,"request":{"sender":"s","caller":"c","conduit":"a","target":"b","operation":"o"},
                            "evidence":{"time":"2026-12-01T12:00:05Z","ids":[]}});
                        v[if tag == "request" {"object"} else {"file"}] = json!("test");
                        v
                    }
                    _ => panic!("supply a control for {tag}"),
                });
            scenes::supply(&mut control, 0).unwrap();
            steps::validate(&control).unwrap();
            // A typed envelope cannot gain an identity, even if its adapter
            // normally selects only some fields. Opaque payloads stay opaque.
            for field in ["", "/request", "/report", "/completion", "/evidence"] {
                if control.pointer(field).is_none()
                    || (field.is_empty() && matches!(tag.as_str(), Some("respond" | "list-tools")))
                    || (field == "/request" && tag == "invoke")
                {
                    continue;
                }
                for identity in [json!({"kind":"none"}), json!(["none"]), json!(false)] {
                    let mut wrong = control.clone();
                    wrong.pointer_mut(field).unwrap()["identity"] = identity;
                    reject(&wrong, &format!("{field}/identity"));
                }
            }
        }
    }
    for (mut input, path) in [
        (json!({"kind":"list-tools","identity":null}), "/identity"),
        (
            json!({"kind":"invoke","request":{"identity":null,"tool":"abc","arguments":{}}}),
            "/request/identity",
        ),
        (
            json!({"kind":"respond","identity":null,"invocation":"test","attempt":1,"responses":{}}),
            "/identity",
        ),
        (
            json!({"kind":"complete","invocation":"test","attempt":1,"completion":null}),
            "/completion",
        ),
        (
            json!({"kind":"setup-report","invocation":"test","report":null}),
            "/report",
        ),
        (json!({"kind":"restore-state","evidence":{}}), "/evidence"),
    ] {
        scenes::supply(&mut input, 0).unwrap();
        let controls = match path {
            "/completion" => vec![
                json!({"kind":"missing"}),
                json!({"kind":"epoch-refused"}),
                json!({"kind":"result","result":{}}),
            ],
            "/report" => vec![
                json!({"kind":"epoch-refused"}),
                json!({"kind":"start-instance","object":"o","machine":"m","outcome":"succeeded","instance":"i"}),
                json!({"kind":"inspect-instance","object":"o","machine":"m","instance":"i","state":"running"}),
                json!({"kind":"stop-instance","object":"o","machine":"m","instance":"i","outcome":"succeeded"}),
            ],
            "/evidence" => vec![input["evidence"].clone()],
            _ => vec![
                json!({"kind":"none"}),
                json!({"kind":"unreadable"}),
                json!({"kind":"object","id":"test","client":{"id":"a","name":"b"}}),
            ],
        };
        for control in controls {
            *input.pointer_mut(path).unwrap() = control.clone();
            steps::validate(&input).unwrap();
            // The empty controller has no pending invocation or setup.
            if let Err(error) = run(&input) {
                assert_eq!(
                    error.message(),
                    match path {
                        "/completion" =>
                            "/invocation: completion names no invocation [rule=completion]",
                        "/report" => "/invocation: report names no setup [rule=setup-report]",
                        _ => panic!("unexpected refusal of {path}"),
                    }
                );
            }
            let mut extra = control.clone();
            extra["invented"] = json!(true);
            let positional = if control["kind"] == "object" {
                json!(["object", "test"])
            } else if path == "/evidence" {
                json!([null, "2026-12-01T12:00:05Z", [], [], []])
            } else {
                json!([control["kind"]])
            };
            for wrong in [extra, positional, json!(false)] {
                *input.pointer_mut(path).unwrap() = wrong;
                reject(&input, path);
            }
            if control["kind"] == "object" {
                *input.pointer_mut(path).unwrap() = json!({"kind":"object","id":false});
                reject(&input, path);
                for client in [
                    json!(["a", "b"]),
                    json!({"id":"a","name":"b","extra":1}),
                    json!({"id":false,"name":"b"}),
                ] {
                    *input.pointer_mut(path).unwrap() =
                        json!({"kind":"object","id":"test","client":client});
                    reject(&input, &format!("{path}/client"));
                }
            }
        }
    }
    let mut invoke = json!({"kind":"invoke","request":[["none"],"abc",{}]});
    scenes::supply(&mut invoke, 0).unwrap();
    reject(&invoke, "/request");
    assert!(failures.is_empty(), "nonuniform refusals: {failures:?}");
}

#[test]
fn evidence_is_withheld_across_assertions_and_capture_reuse() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let suite = prepare(&root, Some("first-start-store")).unwrap();
    let (path, mut case) = suite.prepared.into_iter().next().unwrap();
    let run = |case: &Case| {
        run_case_steps(
            &path,
            case,
            &suite.spec,
            &suite.context,
            &suite.known_promises,
        )
        .map(|r| r.trace)
        .map_err(Failure::message)
    };
    let markers = [
        ("clock", "2026-12-01T11:57:41Z"),
        ("draw", "b19ed1f1-6980-4518-a2a7-cf47a962d778"),
        ("revision", "revision-sentinel-814"),
        ("suffix", "f91z3"),
        ("size", "856721349"),
    ];
    let mut start = case.steps[0].clone();
    start["input"]["evidence"]["time"] = json!(markers[0].1);
    start["input"]["evidence"]["ids"][27] = json!(markers[1].1);
    start["input"]["evidence"]["revisions"][9] = json!(markers[2].1);
    start["input"]["evidence"]["suffixes"][0] = json!(markers[3].1);
    start["capture"] = json!({"clock":"/records/0/time"});
    let inspect = |tool: &str, object: Value, index| {
        let mut input = json!({"kind":"invoke","request":{"identity":{"kind":"object","id":start["input"]["evidence"]["ids"][4]},
            "tool":tool,"arguments":{"object":object}}});
        scenes::supply(&mut input, index).unwrap();
        json!({"input":input,"expect":{"reply":{"isError":false},"external_intents":[]}})
    };
    let mut store = inspect(
        "core.inspect.v1",
        json!({"kind":"Resource","name":"store"}),
        1,
    );
    store["input"]["evidence"]["stateBytes"] = json!(markers[4].1.parse::<u64>().unwrap());
    store["capture"] = json!({"draw":"/reply/structuredContent/id","revision":"/reply/structuredContent/revision","size":"/reply/structuredContent/status/store/stateBytes"});
    let mut route = inspect(
        "management.inspect.v1",
        json!({"kind":"Conduit","name":format!("root-management-{}",markers[3].1)}),
        2,
    );
    route["capture"] = json!({"suffix":"/reply/structuredContent/declared/name"});
    case.steps = vec![start, store, route];
    let trace = run(&case).unwrap();
    for (name, marker) in markers {
        assert!(
            json!(trace).to_string().contains(marker),
            "unobserved {name}"
        );
    }
    let fields: BTreeSet<_> = std::fs::read_dir(root.join("conformance/case-schema/expect"))
        .unwrap()
        .map(|entry| {
            entry
                .unwrap()
                .path()
                .file_stem()
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    let mut failures = vec![];
    let mut check = |kind: &str, name: &str, error: String, step: usize, field: &str| {
        let rule = match field {
            "capture" => "capture",
            "absent" => "absent",
            "absent_objects" | "absent_tombstones" => "absence",
            "object_facts" | "invocation_facts" | "tombstone_facts" => "facts",
            "record_facts" | "stored_record_facts" => "record-facts",
            "inventory_facts" => "inventory-facts",
            "diagnostic_facts" => "diagnostic-facts",
            "required_promises" => "required-promises",
            "stateUnchanged" => "state-unchanged",
            "schema_samples" => "schema-samples",
            "record_ids" => "record-ids",
            _ => "projection",
        };
        if markers.iter().any(|(_, m)| error.contains(m))
            || !error.contains(&format!("step {step}"))
            || !error.contains(&format!("[rule={rule}]"))
            || !error.contains(&format!("/{field}"))
        {
            failures.push((kind.to_owned(), name.to_owned()));
        }
    };
    for (name, _) in markers {
        let reference = format!("${name}");
        // Exercise even combinations the file schema rejects. Expansion happens
        // after preparation, and the captured value can have any JSON type.
        for field in &fields {
            let value = match field.as_str() {
                "absent" => json!([{"text":reference,"under":["/reply"]},"/reply/complete"]),
                "required_promises" => json!([reference]),
                "diagnostic_facts" => json!([{"index":0,"keyword":reference}]),
                "reply" => json!({"complete":reference}),
                "records" | "external_intents" => json!([{"target":reference}]),
                _ => json!(reference),
            };
            case.steps
                .push(json!({"input":{"kind":"export-records"},"expect":{(field):value}}));
            check(field, name, run(&case).expect_err(field), 4, field);
            case.steps.pop();
        }
        case.steps.push(json!({"input":{"kind":"export-records"},
            "expect":{"absent":[{"text":"missing","under":[reference]}]}}));
        check(
            "scope",
            name,
            run(&case).expect_err("missing scope passed"),
            4,
            "absent",
        );
        case.steps.pop();
        let producer = match name {
            "clock" => 0,
            "suffix" => 2,
            _ => 1,
        };
        case.steps[producer]["capture"]["missing"] = json!("/reply/not-present");
        check(
            "capture",
            name,
            run(&case).expect_err("missing capture passed"),
            producer + 1,
            "capture",
        );
        case.steps[producer]["capture"]
            .as_object_mut()
            .unwrap()
            .remove("missing");
    }
    assert!(
        failures.is_empty(),
        "unsafe or incomplete refusals: {failures:?}"
    );
}

// Include the old removed-template and retired object shapes here only. They
// cannot be prerequisites for an independent implementation's installation.
#[test]
fn synthetic_holder_shapes_keep_their_install_verdicts() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let suite = prepare_cases(&root).unwrap();
    let mut holders: BTreeMap<String, Vec<Value>> =
        serde_json::from_str(include_str!("../tests/fixtures/holders.json")).unwrap();
    for (path, case) in suite.prepared {
        let Some(objects) = holders.remove(&case.id) else {
            continue;
        };
        let state = State {
            started: true,
            objects,
            ..State::default()
        };
        let input = case
            .steps
            .iter()
            .find(|s| s["input"]["kind"] == "install-archive")
            .unwrap();
        let result = packages::install(
            path.parent().unwrap(),
            &input["input"],
            &case.files,
            &state,
            &suite.spec,
            &suite.context,
        )
        .unwrap();
        assert_eq!(result.state.objects, state.objects, "{}", case.id);
        if matches!(
            case.id.as_str(),
            "archives-package-holder" | "archives-no-project-holder" | "archives-project-unheld"
        ) {
            assert_eq!(result.reply["accepted"], true, "{}", case.id);
            assert_eq!(result.state.installed_packages.len(), 1);
        } else {
            assert_eq!(result.reply["reason"], "conflict", "{}", case.id);
            assert_eq!(result.reply["diagnostics"][0]["ruleId"], "PKG-029");
            assert!(result.state == state);
        }
    }
    assert!(holders.is_empty(), "synthetic holder lost its case");
}

// Overlay projections only in this test, after public controls have been checked.
// Rows are keyed by surviving ID. Step positions include the scene, so a change
// to a prerequisite cannot silently move an assertion to a different operation.
#[test]
fn retained_private_projections() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let suite = prepare_cases(&root).unwrap();
    let mut checks: BTreeMap<String, Vec<Value>> =
        serde_json::from_str(include_str!("../tests/fixtures/retained.json")).unwrap();
    for (path, mut case) in suite.prepared {
        let Some(rows) = checks.remove(&case.id) else {
            continue;
        };
        for row in rows {
            let index = row["step"].as_u64().unwrap() as usize - 1;
            let step = &mut case.steps[index];
            assert_eq!(
                row["kind"],
                step["input"]["kind"],
                "{} step {}",
                case.id,
                index + 1
            );
            step["expect"]
                .as_object_mut()
                .unwrap()
                .extend(row["expect"].as_object().unwrap().clone());
        }
        run_case_steps(
            &path,
            &case,
            &suite.spec,
            &suite.context,
            &suite.known_promises,
        )
        .unwrap_or_else(|e| panic!("{}: {}", case.id, e.message()));
    }
    assert!(checks.is_empty(), "private assertion lost its case");
}

#[test]
fn secret_marker_scans_cover_keys_values_and_missing_scopes() {
    let checks: Value =
        serde_json::from_str(include_str!("../tests/fixtures/retained.json")).unwrap();
    for id in [
        "sections-secret-framed",
        "sections-secret-long-chain",
        "sections-secret-sectioned",
        "sections-secret-unresolved-duplicate",
    ] {
        let rows = checks[id].as_array().unwrap();
        for row in &rows[1..] {
            let mut expected = row["expect"].clone();
            let marker = "synthetic-value-for-redaction";
            for state in [
                json!({"nested":[{(marker):false}]}),
                json!({"nested":[marker]}),
            ] {
                let error =
                    expect::absence_mismatch(&mut expected.clone(), &json!({"state":state}))
                        .unwrap()
                        .unwrap()
                        .to_string();
                assert!(
                    error.contains("/state") && !error.contains(marker),
                    "{id}: {error}"
                );
            }
            expected["absent"][0]["under"][0] = json!("/records");
            let wrong = expect::absence_mismatch(&mut expected, &json!({"state":{}}))
                .unwrap_err()
                .to_string();
            assert!(
                wrong.contains("absence scope missing") && wrong.contains("/under/0"),
                "{id}: {wrong}"
            );
        }
    }
}

// Each perturbation should fail only at the asserted public observation.
fn break_sample(id: &str, group: usize, change: &str, replacement: Value, error: &str) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut suite = prepare(&root, Some(id)).unwrap();
    let (path, mut case) = suite.prepared.pop().unwrap();
    suite.execute(&path, &case).unwrap();
    let step = case
        .steps
        .iter_mut()
        .find(|s| s["expect"].get("schema_samples").is_some())
        .unwrap();
    let sample = &mut step["expect"]["schema_samples"][group];
    *sample.pointer_mut(change).unwrap() = replacement;
    let message = suite.execute(&path, &case).unwrap_err().message();
    assert!(
        message.contains("case.yaml step")
            && message.contains(&format!("/schema_samples/{group}{error}")),
        "{message}"
    );
    assert!(!message.contains("synthetic-marker"));
}

#[test]
fn read_format_verdict_is_checked() {
    break_sample(
        "loader-format-letter-case",
        0,
        "/valid/0",
        json!(false),
        "/valid",
    );
}
#[test]
fn installed_type_filling_is_checked() {
    break_sample(
        "agents-v2-defaults",
        1,
        "/samples/0/filled/model",
        json!("synthetic-marker"),
        "/samples/0/filled",
    );
}
#[test]
fn resolved_contract_verdict_is_checked() {
    break_sample(
        "schema-formats",
        0,
        "/samples/1/valid",
        json!(true),
        "/samples/1/valid",
    );
}
#[test]
fn published_copy_count_is_checked() {
    break_sample(
        "e05-two-contexts",
        0,
        "/copy_count",
        json!(3),
        "/copy_count",
    );
}
#[test]
fn published_verdict_is_checked() {
    break_sample(
        "e05-recursive",
        0,
        "/outputSchema/0/valid",
        json!(false),
        "/outputSchema/0",
    );
}

#[test]
fn tool_without_outputs_must_omit_output_schema() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let suite = prepare(&root, Some("e05-core-replace")).unwrap();
    let (path, case) = &suite.prepared[0];
    let run = run_case_steps(
        path,
        case,
        &suite.spec,
        &suite.context,
        &suite.known_promises,
    )
    .unwrap();
    let index = case.setup_steps;
    let groups = expand(
        &case.steps[index]["expect"]["schema_samples"],
        &BTreeMap::new(),
        &suite.spec,
    )
    .unwrap();
    let check =
        |actual: &Value| schemas::samples("list-tools", &suite.context, None, actual, &groups);
    let mut actual = json!({"reply":run.trace[index][0]});
    check(&actual).unwrap();
    let purge = actual["reply"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .position(|tool| tool["name"] == "management.purge.v1")
        .unwrap();
    for unexpected in [json!({"type":"object"}), Value::Null] {
        actual["reply"]["tools"][purge]["outputSchema"] = unexpected;
        let error = check(&actual).unwrap_err().to_string();
        assert!(
            error.contains("/schema_samples/1/outputSchema") && error.contains("[rule=IFC-033]"),
            "{error}"
        );
    }
}

#[test]
fn declared_outputs_require_samples() {
    break_sample(
        "e05-core-replace",
        0,
        "/outputSchema",
        json!([]),
        "/outputSchema",
    );
}

#[test]
fn tool_without_outputs_rejects_output_samples() {
    break_sample(
        "e05-core-replace",
        1,
        "/outputSchema",
        json!([{"value": {}, "valid": true}]),
        "/outputSchema",
    );
}

#[test]
fn tool_without_outputs_still_requires_input_samples() {
    break_sample(
        "e05-core-replace",
        1,
        "/inputSchema",
        json!([]),
        "/inputSchema",
    );
}

#[test]
fn original_control_intersection_is_checked() {
    break_sample(
        "e05-control",
        0,
        "/narrowings/limit/maximum",
        json!(100),
        "/inputSchema/1",
    );
}

#[test]
fn standalone_publication_is_checked() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let suite = prepare(&root, Some("e05-recursive")).unwrap();
    let (path, case) = &suite.prepared[0];
    let run = run_case_steps(
        path,
        case,
        &suite.spec,
        &suite.context,
        &suite.known_promises,
    )
    .unwrap();
    let index = case.setup_steps + 3;
    let group = &case.steps[index]["expect"]["schema_samples"];
    let mut actual = json!({"reply":run.trace[index][0]});
    let check = |actual: &Value| {
        schemas::samples(
            "list-tools",
            &suite.context,
            Some(&run.trace[case.setup_steps][0]["environment"]),
            actual,
            group,
        )
    };
    check(&actual).unwrap();
    let tool = actual["reply"]["tools"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|tool| tool["name"] == "use.test.v1")
        .unwrap();
    tool["outputSchema"]["not"] = json!({});
    let error = check(&actual).unwrap_err().to_string();
    assert!(
        error.contains("/schema_samples/0/outputSchema/0") && error.contains("[rule=IFC-033]"),
        "{error}"
    );
}

#[test]
fn record_ids_are_checked_within_and_between_groups() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut suite = prepare(&root, Some("e05-core-register")).unwrap();
    let (path, mut case) = suite.prepared.pop().unwrap();
    suite.execute(&path, &case).unwrap();
    let original = case.steps[0]["expect"]["record_ids"].clone();
    for (group, member, replacement, cause) in [
        (0, 1, "/records/3/data/target", "ID differs"),
        (1, 0, "/records/0/data/target", "distinct IDs"),
        (0, 1, "/records/1/data/placement", "expected a returned ID"),
    ] {
        case.steps[0]["expect"]["record_ids"] = original.clone();
        case.steps[0]["expect"]["record_ids"][group][member] = json!(replacement);
        let message = suite.execute(&path, &case).unwrap_err().message();
        assert!(
            message.contains("[rule=record-ids]")
                && message.contains(replacement)
                && message.contains(cause),
            "{message}"
        );
    }
}

// Stop at the altered observation so a failure in a later step cannot mask
// an accepted result. Keep emitted and retained records in sync (REC-003).
fn altered_result(id: &str, kind: &str, alter: impl Fn(&mut Value)) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut suite = prepare(&root, Some(id)).unwrap();
    let (path, mut case) = suite.prepared.pop().unwrap();
    let index = case
        .steps
        .iter()
        .position(|s| s["input"]["kind"] == kind)
        .unwrap();
    case.steps.truncate(index + 1);
    let mut current = 0;
    let result = run_steps(
        &path,
        &case,
        &suite.spec,
        &suite.context,
        &suite.known_promises,
        &mut current,
        |clients, step, index| {
            let (mut actual, mut next) = clients.run(step, index)?;
            if step.kind == kind {
                alter(&mut actual);
                next.records[step.state.records.len()..]
                    .clone_from_slice(actual["records"].as_array().unwrap());
            }
            Ok((actual, next))
        },
    );
    assert_eq!(current, index);
    match result {
        Err(Failure::Product(error)) => error.to_string(),
        Err(error) => panic!("{id}: {}", error.message()),
        Ok(_) => panic!("{id} accepted the altered {kind} result"),
    }
}

#[test]
fn founded_client_rejects_an_altered_receipt() {
    let error = altered_result("assignments-dispatch", "founded-client", |actual| {
        actual["reply"]["client"]["name"] = json!("changed");
    });
    assert!(
        error.contains("/reply/client/name") && error.contains("[rule=projection]"),
        "{error}"
    );
}

#[test]
fn registration_rejects_reuse_of_founding_ids() {
    for id in ["explain-agent-results", "explain-outcome-causes"] {
        for (source, object, first, last) in [("conduit", 21, 24, 25), ("caller", 0, 2, 2)] {
            let error = altered_result(id, "register-project", |actual| {
                let prior = actual["records"][0]["data"][source].clone();
                let returned = &mut actual["reply"]["objects"][object]["id"];
                assert_ne!(*returned, prior);
                *returned = prior.clone();
                for index in first..=last {
                    actual["records"][index]["data"]["target"] = prior.clone();
                }
            });
            assert!(
                error.contains(&format!("/records/{first}/data/target"))
                    && error.contains("[rule=record-ids]"),
                "{id}: {error}"
            );
        }
    }
}

fn check_tool_description(id: &str, change: impl Fn(&str) -> String) {
    let error = altered_result(id, "list-tools", |actual| {
        let tool = actual["reply"]["tools"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|tool| tool["name"] == "use.test.v1")
            .unwrap();
        let text = tool["description"].as_str().unwrap();
        tool["description"] = json!(change(text));
    });
    assert!(
        error.contains("/description") && error.contains("[rule=projection]"),
        "{error}"
    );
}

#[test]
fn local_tool_requires_the_type_description() {
    check_tool_description("e05-local", |text| {
        text.split("\n\n").take(2).collect::<Vec<_>>().join("\n\n")
    });
}

#[test]
fn tool_skips_an_absent_type_description() {
    check_tool_description("e05-target-version", |text| {
        format!("{text}\n\nExtra text.")
    });
}
