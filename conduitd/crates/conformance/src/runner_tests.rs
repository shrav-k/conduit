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
    let report = run_exact(&root, "contracts-agent-login").unwrap();
    let error = &report.expected_failures[0].error;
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
            symbols: &BTreeMap::new(),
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
                json!({"kind":"stop","outcome":"succeeded"}),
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
            &suite.portable,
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
