//! Interrupt the indexed install at the durable provider start.
use super::*;
use conduit_controller::{
    RecordFault,
    source::{Delivery, Exchange, Route},
    step_with_source,
};

fn fixture() -> (State, Context, Value) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut suite = prepare(&root, Some("providers-package-source")).unwrap();
    let (path, mut case) = suite.prepared.remove(0);
    let index = case.setup_steps + 4;
    let mut request = case.steps[index]["input"]["request"].clone();
    // An alias alone can never attribute evidence to another provider.
    let mut wrong = case.steps[index].clone();
    wrong["input"]["packageSource"]["provider"] = json!("other");
    case.steps.truncate(index);
    case.steps.push(wrong);
    let mismatch = run_case_steps(
        &path,
        &case,
        &suite.spec,
        &suite.context,
        &suite.known_promises,
    )
    .err()
    .unwrap();
    assert!(mismatch.message().contains("/packageSource/provider"));
    case.steps.truncate(index);
    let c = &suite.context;
    let start = run_case_steps(&path, &case, &suite.spec, c, &suite.known_promises)
        .unwrap()
        .state;
    request["identity"]["id"] =
        start.objects.iter().find(|o| o["name"] == "root").unwrap()["id"].clone();
    (start, suite.context, request)
}

fn invoke(request: &Value, n: usize) -> Input {
    let ids = (n..n + 64)
        .map(|i| format!("00000000-0000-4000-8046-b0000000{i:04}"))
        .collect::<Vec<_>>();
    serde_json::from_value(json!({"kind":"invoke","request":request,
        "evidence":{"time":"2026-11-09T13:00:00Z","ids":ids}}))
    .unwrap()
}

#[test]
fn package_source_binds_the_permit_program_and_reply() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let (start, context, request) = fixture();
    let c = &context;
    let input = |n| invoke(&request, n);
    let provider = start
        .objects
        .iter()
        .position(|o| o["name"] == "source")
        .unwrap();
    let source = &start.objects[provider];
    let decide = |state| {
        let mut decision = Exchange::Decide(None);
        let t = step_with_source(state, input(1000), c, &mut decision)?;
        let Exchange::Decide(Some(plan)) = decision else {
            panic!("missing source decision")
        };
        Ok::<_, String>((t, plan))
    };
    let (first, plan) = decide(start.clone()).unwrap();
    let mut unattributed = input(1000);
    if let Input::Invoke {
        archive, request, ..
    } = &mut unattributed
    {
        *archive=Some(serde_json::from_value(json!({
            "address":request.arguments["address"],"version":request.arguments["version"],
            "digest":request.arguments["digest"],"name":"fixture","completion":{"status":"unavailable"}
        })).unwrap());
    }
    assert!(conduit_controller::step(&start, unattributed, c).is_err());
    assert_eq!(first.records.len(), 2);
    assert!(plan.current(&first.state, c));
    assert!(matches!(
        plan.route(),
        Route::Provider {
            launch: Some(_),
            ..
        }
    ));
    let mut stopped = start.clone();
    stopped.objects[provider]["state"] = json!("registered");
    assert!(matches!(
        decide(stopped).unwrap().1.route(),
        Route::Provider { launch: None, .. }
    ));
    let mut retired = start.clone();
    retired.objects[provider]["state"] = json!("retired");
    assert!(matches!(
        decide(retired).unwrap().1.route(),
        Route::Direct(_)
    ));
    let mut ambiguous = start.clone();
    let mut other = source.clone();
    other["id"] = json!("another");
    ambiguous.objects.push(other);
    assert!(decide(ambiguous).is_err());
    for field in ["owner", "held", "config"] {
        let mut invalid = start.clone();
        invalid.objects[provider][field] = Value::Null;
        assert!(decide(invalid).is_err(), "{field}");
    }
    let mut missing = start.clone();
    missing.objects[provider]
        .as_object_mut()
        .unwrap()
        .remove("held");
    assert!(decide(missing).is_err());
    let mut malformed = start.clone();
    malformed.objects[provider]["config"]["schemes"] = json!(["file", "not a scheme"]);
    assert!(decide(malformed).is_err());
    let mut extra = start.clone();
    let mut unrelated = source.clone();
    unrelated["id"] = json!("unrelated");
    unrelated["config"]["schemes"] = json!(["test"]);
    extra.objects.push(unrelated);
    assert!(matches!(
        decide(extra).unwrap().1.route(),
        Route::Provider {
            launch: Some(_),
            ..
        }
    ));
    let op = format!("{}#fetch-package.v1", c.core_package);
    let scope = source["resolved_implementations"][&op]["scope"]
        .as_str()
        .unwrap();
    let bytes =
        std::fs::read(root.join("conformance/fixtures/install-archives/filesystem-0.1.1.tar.gz"))
            .unwrap();
    let resume = |state| {
        step_with_source(
            state,
            input(2000),
            c,
            &mut Exchange::Resume(plan.clone(), Delivery::Bytes(bytes.clone()), None),
        )
    };
    for change in [
        "grant",
        "stop",
        "epoch",
        "retire",
        "replace",
        "revision",
        "digest",
        "runtime",
        "plain",
        "program",
        "placement",
        "supersede",
    ] {
        let mut state = first.state.clone();
        if change == "placement" {
            use conduit_controller::instances::{Cause, Observation, recorded_key};

            // INST-012 forbids moving a live Instance. Exercise that boundary
            // and then change placement after the original program exits.
            let mut corrupt = state.clone();
            corrupt.objects[provider]["machine"] = json!("away");
            assert!(!plan.current(&corrupt, c));
            let error = resume(corrupt).err().unwrap();
            assert!(error.starts_with("INST-012:") && error.contains("moved to another Machine"));

            let setup = state
                .invocations
                .iter()
                .find(|i| i["object"] == source["id"])
                .unwrap();
            let Input::Invoke { evidence, .. } = input(1500) else {
                unreachable!()
            };
            let observe = |observation| {
                let input = Input::InstanceObserved {
                    runtime_identity: None,
                    evidence: evidence.clone(),
                    key: recorded_key(&state, setup["instance"].as_str().unwrap())
                        .unwrap()
                        .clone(),
                    observation,
                };
                let observed = conduit_controller::step(&state, input, c).unwrap();
                assert_eq!(observed.reply["accepted"], true);
                observed.state
            };
            let ended = observe(Observation::end(Cause::Exited));
            assert!(!plan.current(&ended, c), "an exited source is stale");
            // Unknown is still live, but cannot accept workload.
            assert!(!plan.current(&observe(Observation::Unknown), c));
            state = ended;
            let mut decision = Exchange::Decide(None);
            let next = step_with_source(state.clone(), input(3000), c, &mut decision).unwrap();
            let Exchange::Decide(Some(unavailable)) = decision else {
                panic!("the exited provider still claims the scheme")
            };
            assert!(matches!(
                unavailable.route(),
                Route::Provider { launch: None, .. }
            ));
            assert!(next.records.iter().all(|r| r["type"] != "provider-call"));
            let refused = step_with_source(
                next.state,
                input(4000),
                c,
                &mut Exchange::Resume(unavailable, Delivery::NotSent, None),
            )
            .unwrap();
            assert_eq!(
                refused.reply["structuredContent"]["diagnostics"][0]["ruleId"],
                "PKG-024"
            );
            assert!(refused.records.iter().all(|r| r["type"] != "provider-call"));
        }
        let o = &mut state.objects[provider];
        match change {
            "grant" => state.objects.retain(|o| o["local_name"] != "management"),
            "stop" => state.stop = Some(conduit_controller::StopState::Stopped),
            "epoch" => {
                state
                    .objects
                    .iter_mut()
                    .find(|o| o["kind"] == "Pool" && o["name"] == "core")
                    .unwrap()["status"]["epoch"] = json!(3)
            }
            "retire" => o["state"] = json!("retired"),
            "replace" => o["id"] = json!("replacement"),
            "revision" => o["revision"] = json!("other"),
            "digest" => o["held"]["contexts"][scope]["digest"] = json!("changed"),
            "runtime" => o["runtime"] = json!("different"),
            "plain" => o["resolved_implementations"][&op]["item"]["plain"] = json!(true),
            "program" => o["held"]["contexts"][scope]["implementations"]["server"] = json!({}),
            "placement" => o["machine"] = json!("away"),
            "supersede" => {
                state
                    .invocations
                    .iter_mut()
                    .find(|i| i["object"] == source["id"])
                    .unwrap()["lastLaunch"]["supersededBy"] = json!("new")
            }
            _ => unreachable!(),
        }
        assert!(!plan.current(&state, c), "{change}");
        let end = resume(state).unwrap();
        assert_eq!(end.state.installed_packages.len(), 1, "{change}");
        assert_eq!(end.records[0]["data"]["outcome"], "unknown", "{change}");
    }
    let end = resume(first.state.clone()).unwrap();
    let mut changed = input(2000);
    if let Input::Invoke { request, .. } = &mut changed {
        request.arguments["version"] = json!("0.2.0");
    }
    let original = step_with_source(
        first.state.clone(),
        changed,
        c,
        &mut Exchange::Resume(plan.clone(), Delivery::Bytes(bytes.clone()), None),
    )
    .unwrap();
    assert!(original.state == end.state);
    assert_eq!(end.state.installed_packages.len(), 2);
    assert!(resume(end.state.clone()).is_err());
    let fail = |input, trial, renamed, state| {
        RecordFault::from_trial(input, trial, renamed)
            .unwrap()
            .step(state, c)
            .unwrap()
    };
    // A landed start can contain Type-authorized inputs. Its REC-007
    // non-dispatch record must not repeat them or expose them through Debug.
    let mut kept = first.clone();
    kept.records[1]["data"]["inputs"] = json!({"fetch":"lab+pkg:retained"});
    *kept.state.records.last_mut().unwrap() = kept.records[1].clone();
    assert!(!format!("{kept:?}").contains("lab+pkg:retained"));
    let failed = fail(input(1000), &kept, true, kept.state.clone());
    assert_eq!(failed.records[0]["type"], "provider-call");
    assert_eq!(failed.records[0]["data"]["ruleId"], "REC-007");
    assert!(failed.records[0]["data"].get("inputs").is_none());
    for fault in [
        fail(input(1000), &first, false, start),
        fail(input(1000), &first, true, first.state.clone()),
        fail(input(2000), &end, false, first.state.clone()),
    ] {
        assert_eq!(
            fault.reply["structuredContent"]["diagnostics"][0]["ruleId"],
            "REC-007"
        );
        assert_eq!(fault.state.installed_packages.len(), 1);
        assert!(fault.state.source_requests.is_empty());
        assert!(!plan.current(&fault.state, c));
        assert!(fault.external_intents.is_empty());
    }
    let mut state = first.state;
    for n in [3000, 4000] {
        let Input::Invoke { evidence, .. } = input(n) else {
            unreachable!()
        };
        let recovery =
            conduit_controller::step_owned(state, Input::Recover { evidence }, c).unwrap();
        state = recovery.state;
        let ends: Vec<_> = state
            .records
            .iter()
            .filter(|r| r["type"] == "provider-call" && r["data"]["finished"] == true)
            .collect();
        assert_eq!(ends.len(), 1);
        assert_eq!(ends[0]["data"]["outcome"], "unknown");
        assert!(!plan.current(&state, c));
        assert!(resume(state.clone()).is_err());
    }
}

fn fetching() -> (State, Context, Value, Box<conduit_controller::source::Plan>) {
    let (state, c, request) = fixture();
    let mut decision = Exchange::Decide(None);
    let first = step_with_source(state, invoke(&request, 1000), &c, &mut decision).unwrap();
    let Exchange::Decide(Some(plan)) = decision else {
        panic!("missing fetch")
    };
    (first.state, c, request, plan)
}

fn release() -> Delivery {
    Delivery::Bytes(
        std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../conformance/fixtures/install-archives/filesystem-0.1.1.tar.gz"),
        )
        .unwrap(),
    )
}

#[test]
fn verify_pins() {
    let (started, c, request, plan) = fetching();
    let op = format!("{}#fetch-package.v1", c.core_package);
    let mut forgotten = started.clone();
    forgotten.source_requests.clear();
    assert!(!plan.current(&forgotten, &c));
    for change in [
        "address",
        "command",
        "access",
        "start",
        "target",
        "link",
        "operation",
        "caller",
        "started",
        "id",
        "type",
        "decision",
    ] {
        let mut state = started.clone();
        let o = state
            .objects
            .iter_mut()
            .find(|o| o["name"] == "source")
            .unwrap();
        let scope = o["resolved_implementations"][&op]["scope"]
            .as_str()
            .unwrap()
            .to_owned();
        match change {
            "address" => o["held"]["contexts"][&scope]["address"] = json!("example.org/different"),
            "command" => {
                state.installed_packages[0]
                    .package
                    .project
                    .manifest
                    .as_mut()
                    .unwrap()["implementations"]["server"]["command"] = json!(["/fixture/other"])
            }
            "access" => state.records.retain(|r| r["data"]["fetching"] != true),
            "start" => state.records.retain(|r| r["type"] != "provider-call"),
            "id" | "type" => state.records.last_mut().unwrap()[change] = json!("different"),
            "decision" => {
                state
                    .records
                    .iter_mut()
                    .find(|r| r["data"]["fetching"] == true)
                    .unwrap()["data"]["permitted"] = json!(false)
            }
            "link" => {
                state.records.last_mut().unwrap()["data"]["sourceRequest"] = json!("different")
            }
            _ => state.records.last_mut().unwrap()["data"][change] = json!("different"),
        }
        if matches!(change, "address" | "command") {
            let mut decision = Exchange::Decide(None);
            let next =
                step_with_source(state.clone(), invoke(&request, 3000), &c, &mut decision).unwrap();
            let Exchange::Decide(Some(other)) = decision else {
                panic!("lost claim")
            };
            assert!(matches!(
                other.route(),
                Route::Provider { launch: None, .. }
            ));
            let rejected = step_with_source(
                next.state,
                invoke(&request, 4000),
                &c,
                &mut Exchange::Resume(other, release(), None),
            )
            .unwrap();
            assert_eq!(rejected.state.installed_packages.len(), 1);
        }
        let current = plan.current(&state, &c);
        let end = step_with_source(
            state,
            invoke(&request, 2000),
            &c,
            &mut Exchange::Resume(plan.clone(), release(), None),
        )
        .unwrap();
        assert!(end.state.source_requests.is_empty());
        assert!(
            end.reply["structuredContent"]["diagnostics"][0]["message"]["text"]
                .as_str()
                .unwrap()
                .contains("PRV-017")
        );
        assert!(!current, "{change}");
        assert_eq!(end.state.installed_packages.len(), 1, "{change}");
        assert_eq!(end.records[0]["data"]["ruleId"], "PRV-017", "{change}");
        assert_eq!(
            end.reply["structuredContent"]["diagnostics"][0]["ruleId"], "PKG-024",
            "{change}"
        );
    }
}

#[test]
fn verify_purge() {
    let (started, c, request, plan) = fetching();
    let mut purge = request.clone();
    purge["tool"] = json!("management.purge.v1");
    purge["arguments"] = json!({"before":"2026-11-09T13:00:01Z"});
    let mut input = invoke(&purge, 2000);
    if let Input::Invoke { evidence, .. } = &mut input {
        evidence.time = "2026-11-09T13:00:02Z".into();
    }
    // CNF-010 / REC-004. The first-start fixture cannot sign a cutoff.
    let refused = conduit_controller::step(&started, input, &c).unwrap();
    assert_eq!(refused.reply["isError"], true);
    assert_eq!(
        refused.reply["_meta"][format!("{}reason", c.meta_prefix)],
        "unavailable"
    );
    assert_eq!(
        refused.reply["structuredContent"]["diagnostics"][0]["ruleId"],
        "CNF-010"
    );
    assert_eq!(refused.records.last().unwrap()["data"]["ruleId"], "CNF-010");
    assert!(refused.external_intents.is_empty());
    assert_eq!(refused.state.invocations, started.invocations);
    assert!(refused.state.records.starts_with(&started.records));
    assert!(
        !refused
            .records
            .iter()
            .any(|r| r["data"]["action"] == "records-purged")
    );
    assert!(refused.state.record_gaps.is_empty());
    assert_eq!(refused.state.source_requests, started.source_requests);
    let restored: State =
        serde_json::from_slice(&serde_json::to_vec(&refused.state).unwrap()).unwrap();
    let resume = |state| {
        step_with_source(
            state,
            invoke(&request, 3000),
            &c,
            &mut Exchange::Resume(plan.clone(), Delivery::Failed, None),
        )
    };
    assert_eq!(restored.source_requests.len(), 1);
    assert!(plan.current(&restored, &c));
    // The signed client fixture checks damaged purge gaps. Here neither
    // missing record can be justified by the rejected cutoff.
    for kind in ["access-decision", "provider-call"] {
        let mut missing = restored.clone();
        missing.records.retain(|r| r["type"] != kind);
        assert!(!plan.current(&missing, &c));
    }
    let end = resume(restored.clone()).unwrap();
    assert!(end.state.source_requests.is_empty());
    assert_eq!(end.records[0]["data"]["outcome"], "failed");
    assert_eq!(
        end.reply["structuredContent"]["diagnostics"][0]["ruleId"],
        "PKG-024"
    );
    assert!(resume(end.state).is_err());
    let mut state = restored;
    for n in [4000, 5000] {
        let Input::Invoke { evidence, .. } = invoke(&request, n) else {
            unreachable!()
        };
        let recovered =
            conduit_controller::step_owned(state, Input::Recover { evidence }, &c).unwrap();
        state = recovered.state;
        assert!(state.source_requests.is_empty());
        assert_eq!(
            state
                .records
                .iter()
                .filter(|r| r["type"] == "provider-call" && r["data"]["outcome"] == "unknown")
                .count(),
            1
        );
        assert!(resume(state.clone()).is_err());
    }
}

#[test]
fn verify_holder() {
    let (mut state, c, request) = fixture();
    let address = request["arguments"]["address"].clone();
    state.objects[0]["held"]["contexts"]["project"]["address"] = address.clone();
    state.objects[0]["packages"] = json!([{"address":address}]);
    let rules = [None, Some("unknown:pkg"), Some("file:///pkg")].map(|uri| {
        let mut request = request.clone();
        request["arguments"]
            .as_object_mut()
            .unwrap()
            .remove("fetch");
        if let Some(uri) = uri {
            request["arguments"]["fetch"] = json!(uri);
        }
        let mut decision = Exchange::Decide(None);
        let t = step_with_source(state.clone(), invoke(&request, 1000), &c, &mut decision).unwrap();
        assert!(matches!(decision, Exchange::Decide(None)));
        t.reply["structuredContent"]["diagnostics"][0]["ruleId"].clone()
    });
    assert_eq!(rules, ["PKG-023", "PKG-023", "PKG-029"]);
}

#[test]
fn verify_confirmation() {
    let (state, c, mut request, plan) = fetching();
    let end = step_with_source(
        state,
        invoke(&request, 2000),
        &c,
        &mut Exchange::Resume(plan, release(), None),
    )
    .unwrap();
    assert_eq!(end.state.installed_packages.len(), 2);
    request["arguments"]["confirmClientIds"] = json!(["unused"]);
    let mut decision = Exchange::Decide(None);
    let t = step_with_source(end.state, invoke(&request, 3000), &c, &mut decision).unwrap();
    assert!(matches!(decision, Exchange::Decide(None)));
    assert_eq!(
        t.reply["structuredContent"]["diagnostics"][0]["ruleId"],
        "LGN-012"
    );
}

#[test]
fn verify_invalid_precedes_unavailable() {
    let (mut state, c, request) = fixture();
    restrict_install(&mut state, &c);
    let rules = [
        None,
        Some("unknown:pkg"),
        Some("bad uri"),
        Some("file:///pkg"),
    ]
    .map(|uri| {
        let mut request = request.clone();
        request["arguments"]
            .as_object_mut()
            .unwrap()
            .remove("fetch");
        if let Some(uri) = uri {
            request["arguments"]["fetch"] = json!(uri);
        }
        let mut decision = Exchange::Decide(None);
        let t = step_with_source(state.clone(), invoke(&request, 1000), &c, &mut decision).unwrap();
        assert!(matches!(decision, Exchange::Decide(None)));
        t.reply["structuredContent"]["diagnostics"][0]["ruleId"].clone()
    });
    assert_eq!(rules, ["PKG-023", "PKG-023", "PKG-023", "ACC-014"]);
}

fn matrix_input(request: &Value, n: usize, keyed: bool) -> Input {
    let mut input = invoke(request, n);
    if let Input::Invoke { key, .. } = &mut input {
        *key = keyed.then(|| "confirmation-repeat".into());
    }
    input
}

pub(super) fn restrict_install(state: &mut State, c: &Context) {
    let management = state
        .objects
        .iter_mut()
        .find(|o| o["local_name"] == "management")
        .unwrap();
    let op = format!("{}#install.v1", c.core_package);
    management["operationLimits"][&op] = json!({"when":"true"});
}

#[test]
fn restricted_install_records_access_and_the_deciding_reason() {
    let (mut installed, c, request) = keyed_install();
    restrict_install(&mut installed, &c);
    for (why, rule) in [
        ("unavailable", "ACC-014"),
        ("invalid", "LGN-012"),
        ("conflict", "PKG-029"),
    ] {
        let mut state = installed.clone();
        let mut req = request.clone();
        if rule == "LGN-012" {
            req["arguments"]["confirmClientIds"] = json!(["unused"]);
        } else if rule == "PKG-029" {
            let address = &req["arguments"]["address"];
            state.objects[0]["held"]["contexts"]["project"]["address"] = address.clone();
            state.objects[0]["packages"] = json!([{"address":address}]);
        }
        let mut exchange = Exchange::Decide(None);
        let t = step_with_source(state, invoke(&req, 3000), &c, &mut exchange).unwrap();
        assert!(matches!(exchange, Exchange::Decide(None)));
        assert!(t.external_intents.is_empty());
        // REC-001 records the access decision separately from the OPS-023 result.
        let [access, end] = t.records.as_slice() else {
            panic!("expected access and ending")
        };
        assert_eq!(access["type"], "access-decision");
        assert_eq!(access["data"]["permitted"], false);
        assert_eq!(access["data"]["dispatched"], false);
        assert_eq!(access["data"]["reason"], "unavailable");
        assert_eq!(access["data"]["ruleId"], "ACC-014");
        assert_eq!(access["data"]["restriction"], json!(["when"]));
        assert_eq!(end["type"], "request-ended");
        assert_eq!(end["data"]["reason"], why);
        assert_eq!(end["data"]["ruleId"], rule);
        assert_eq!(t.reply["_meta"][format!("{}reason", c.meta_prefix)], why);
        assert_eq!(
            t.reply["structuredContent"]["diagnostics"][0]["ruleId"],
            rule
        );
    }
}

#[test]
fn inconsistent_claims_only_block_an_otherwise_needed_fetch() {
    let (mut state, c, request) = keyed_install();
    let mut other = state
        .objects
        .iter()
        .find(|o| o["name"] == "source")
        .unwrap()
        .clone();
    other["id"] = json!("another");
    state.objects.push(other);
    // Supplied archive evidence must never bypass an unreadable choice.
    let mut evidence = invoke(&request, 3000);
    if let Input::Invoke {
        archive, request, ..
    } = &mut evidence
    {
        request.arguments["address"] = json!("example.org/new");
        *archive = Some(conduit_controller::archives::ArchiveInput {
            name: "fixture".into(),
            address: "example.org/new".into(),
            version: request.arguments["version"].as_str().unwrap().into(),
            digest: request.arguments["digest"].as_str().unwrap().into(),
            directory: None,
            completion: conduit_controller::archives::FetchCompletion::Complete { bytes: vec![] },
        });
    }
    assert!(
        conduit_controller::step(&state, evidence, &c)
            .err()
            .unwrap()
            .contains("PRV-013")
    );
    for rule in [
        "OPS-033", "PKG-001", "NAM-021", "OPS-010", "PKG-029", "ACC-014", "PRV-013",
    ] {
        let mut state = state.clone();
        let mut req = request.clone();
        let args = &mut req["arguments"];
        args["address"] = json!("example.org/new");
        match rule {
            "OPS-033" => args["version"] = json!("not-semver"),
            // Matches the schema pattern, but overflows the version parser.
            "PKG-001" => args["version"] = json!("18446744073709551616.0.0"),
            "NAM-021" => args["address"] = json!(c.core_package),
            "PKG-029" => {
                state.objects[0]["held"]["contexts"]["project"]["address"] =
                    args["address"].clone();
                state.objects[0]["packages"] = json!([{"address":args["address"]}]);
            }
            "ACC-014" => restrict_install(&mut state, &c),
            _ => {}
        }
        let mut exchange = Exchange::Decide(None);
        let result = step_with_source(
            state,
            matrix_input(&req, 3000, rule == "OPS-010"),
            &c,
            &mut exchange,
        );
        assert!(matches!(exchange, Exchange::Decide(None)));
        if rule == "PRV-013" {
            assert!(result.err().unwrap().contains("PRV-013"));
        } else {
            let t = result.unwrap_or_else(|error| panic!("{rule}: {error}"));
            assert_eq!(
                t.reply["structuredContent"]["diagnostics"][0]["ruleId"],
                rule
            );
            assert!(t.state.source_requests.is_empty());
            assert!(t.external_intents.is_empty());
        }
    }
}

fn keyed_install() -> (State, Context, Value) {
    let (state, c, request) = fixture();
    let mut decision = Exchange::Decide(None);
    let first =
        step_with_source(state, matrix_input(&request, 1000, true), &c, &mut decision).unwrap();
    let Exchange::Decide(Some(plan)) = decision else {
        panic!("missing provider start")
    };
    let end = step_with_source(
        first.state,
        matrix_input(&request, 2000, true),
        &c,
        &mut Exchange::Resume(plan, release(), None),
    )
    .unwrap();
    assert_eq!(
        end.reply["_meta"][format!("{}outcome", c.meta_prefix)],
        "succeeded"
    );
    (end.state, c, request)
}

#[test]
fn matrix_confirm_only() {
    let (installed, c, request) = keyed_install();
    let mut failures = Vec::new();
    // Retained success and both single-cause controls precede the collisions.
    for (keyed, restricted, change, unused, reason, rule) in [
        (true, false, "", false, "", ""),
        (true, false, "uri", false, "conflict", "OPS-010"),
        (false, true, "", false, "unavailable", "ACC-014"),
        (false, false, "", true, "invalid", "LGN-012"),
        (false, false, "digest", true, "invalid", "LGN-012"),
        (true, false, "", true, "invalid", "LGN-012"),
        (false, true, "", true, "invalid", "LGN-012"),
    ] {
        let mut state = installed.clone();
        if restricted {
            restrict_install(&mut state, &c);
        }
        let mut req = request.clone();
        let args = &mut req["arguments"];
        if unused {
            args["confirmClientIds"] = json!(["unused"]);
        }
        match change {
            "uri" => args["fetch"] = json!("file:///different"),
            "digest" => args["digest"] = json!(format!("sha256:{}", "0".repeat(64))),
            _ => {}
        }
        let mut decision = Exchange::Decide(None);
        let t =
            step_with_source(state, matrix_input(&req, 3000, keyed), &c, &mut decision).unwrap();
        assert!(matches!(decision, Exchange::Decide(None)));
        assert!(t.external_intents.is_empty());
        assert!(t.records.iter().all(|r| r["type"] != "provider-call"));
        assert_eq!(t.state.installed_packages.len(), 2);
        let actual = t.reply["_meta"][format!("{}reason", c.meta_prefix)]
            .as_str()
            .unwrap_or("");
        let first = t.reply["structuredContent"]["diagnostics"][0]["ruleId"]
            .as_str()
            .unwrap_or("");
        if (actual, first) != (reason, rule) {
            failures.push(format!("keyed={keyed} restricted={restricted} change={change} unused={unused}: {actual} {first}, expected {reason} {rule}"));
        }
        if rule.is_empty() {
            assert_eq!(
                t.reply["_meta"][format!("{}outcome", c.meta_prefix)],
                "succeeded"
            );
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

// Cross the re-check's source and installed-pin tables. Include the three
// valid dispatch controls too, with a claimant that cannot launch.
#[test]
fn matrix_source_order() {
    let (installed, c, request) = keyed_install();
    let check = |mut state: State, req: Value, keyed, restricted, expected: &str| {
        if restricted {
            restrict_install(&mut state, &c);
        }
        let mut exchange = Exchange::Decide(None);
        let t =
            step_with_source(state, matrix_input(&req, 3000, keyed), &c, &mut exchange).unwrap();
        let t = if let Exchange::Decide(Some(plan)) = exchange {
            assert_eq!(expected, "PKG-024");
            assert!(!matches!(
                plan.route(),
                Route::Provider {
                    launch: Some(_),
                    ..
                }
            ));
            step_with_source(
                t.state,
                matrix_input(&req, 4000, keyed),
                &c,
                &mut Exchange::Resume(plan, Delivery::NotSent, None),
            )
            .unwrap()
        } else {
            assert_ne!(expected, "PKG-024");
            assert!(t.records.iter().all(|r| r["type"] != "provider-call"));
            t
        };
        let why = match expected {
            "" => {
                assert_eq!(
                    t.reply["_meta"][format!("{}outcome", c.meta_prefix)],
                    "succeeded"
                );
                ""
            }
            "PKG-023" | "LGN-012" => "invalid",
            "ACC-014" | "PKG-024" => "unavailable",
            _ => "conflict",
        };
        let observed = (
            t.reply["_meta"][format!("{}reason", c.meta_prefix)]
                .as_str()
                .unwrap_or(""),
            t.reply["structuredContent"]["diagnostics"][0]["ruleId"]
                .as_str()
                .unwrap_or(""),
        );
        assert_eq!(
            observed,
            (why, expected),
            "keyed={keyed} restricted={restricted} {}",
            req["arguments"]
        );
        assert!(t.external_intents.is_empty());
        assert!(t.state.source_requests.is_empty());
    };
    for keyed in [false, true] {
        for restricted in [false, true] {
            for held in [false, true] {
                for (uri, valid) in [
                    (None, false),
                    (Some("unknown:pkg"), false),
                    (Some("relative"), false),
                    (Some("file://@localhost/pkg"), false),
                    (Some("bad uri"), false),
                    (Some("file:///pkg"), true),
                    (Some("lab+pkg:pkg"), true),
                    (Some("https://example.org/pkg"), true),
                ] {
                    let mut state = installed.clone();
                    state
                        .objects
                        .iter_mut()
                        .find(|o| o["name"] == "source")
                        .unwrap()["state"] = json!("registered");
                    let mut req = request.clone();
                    let args = &mut req["arguments"];
                    args["address"] = json!("example.org/new");
                    args.as_object_mut().unwrap().remove("fetch");
                    if let Some(uri) = uri {
                        args["fetch"] = json!(uri);
                    }
                    if held {
                        state.objects[0]["held"]["contexts"]["project"]["address"] =
                            args["address"].clone();
                        state.objects[0]["packages"] = json!([{"address":args["address"]}]);
                    }
                    let expected = match (valid, keyed, held, restricted) {
                        (false, ..) => "PKG-023",
                        (_, true, ..) => "OPS-010",
                        (_, _, true, _) => "PKG-029",
                        (_, _, _, true) => "ACC-014",
                        _ => "PKG-024",
                    };
                    check(state, req, keyed, restricted, expected);
                }
            }
            for malformed in [false, true] {
                for unused in [false, true] {
                    for changed in [false, true] {
                        let mut req = request.clone();
                        let args = &mut req["arguments"];
                        if malformed {
                            args["fetch"] = json!("bad uri");
                        }
                        if unused {
                            args["confirmClientIds"] = json!(["unused"]);
                        }
                        if changed {
                            args["digest"] = json!(format!("sha256:{}", "0".repeat(64)));
                        }
                        let expected = match (malformed, unused, changed, keyed, restricted) {
                            (true, ..) => "PKG-023",
                            (_, true, ..) => "LGN-012",
                            (_, _, true, true, _) => "OPS-010",
                            (_, _, true, _, _) => "PKG-025",
                            (_, _, _, _, true) => "ACC-014",
                            _ => "",
                        };
                        check(installed.clone(), req, keyed, restricted, expected);
                    }
                }
            }
        }
    }
}

// At settlement a project may have acquired the address, a key may have
// been used, or access may have changed. Only current replies supply bytes.
#[test]
fn matrix_settlement_order() {
    let (state, c, request) = fixture();
    let mut exchange = Exchange::Decide(None);
    let first =
        step_with_source(state, matrix_input(&request, 1000, true), &c, &mut exchange).unwrap();
    let Exchange::Decide(Some(plan)) = exchange else {
        panic!("missing fetch")
    };
    let bad = || Delivery::Bytes(vec![1]);
    for (change, delivery, why, rule) in [
        ("none", Delivery::NotSent, "unavailable", "PKG-024"),
        ("none", bad(), "invalid", "PKG-026"),
        ("held", Delivery::NotSent, "conflict", "PKG-029"),
        ("held", bad(), "invalid", "PKG-026"),
        ("held", release(), "conflict", "PKG-029"),
        ("key", Delivery::NotSent, "conflict", "OPS-010"),
        ("key", bad(), "invalid", "PKG-026"),
        ("key", release(), "conflict", "OPS-010"),
        ("restricted", bad(), "unavailable", "ACC-014"),
        ("denied", bad(), "refused", "ACC-001"),
        ("stopping", bad(), "unavailable", "OPS-037"),
    ] {
        let mut state = first.state.clone();
        match change {
            "held" => {
                let address = &request["arguments"]["address"];
                state.objects[0]["held"]["contexts"]["project"]["address"] = address.clone();
                state.objects[0]["packages"] = json!([{"address":address}]);
            }
            "key" => {
                // Commit a different request under the key during the wait.
                let pin = &state.installed_packages[0].package;
                let mut other = request.clone();
                other["arguments"] =
                    json!({"address":pin.address,"version":pin.version,"digest":pin.digest});
                let taken =
                    conduit_controller::step_owned(state, matrix_input(&other, 2000, true), &c)
                        .unwrap();
                assert_eq!(
                    taken.reply["_meta"][format!("{}outcome", c.meta_prefix)],
                    "succeeded"
                );
                state = taken.state;
            }
            "restricted" => restrict_install(&mut state, &c),
            "denied" => state.objects.retain(|o| o["local_name"] != "management"),
            "stopping" => state.stop = Some(conduit_controller::StopState::Stopped),
            _ => {}
        }
        let end = step_with_source(
            state,
            matrix_input(&request, 3000, true),
            &c,
            &mut Exchange::Resume(plan.clone(), delivery, None),
        )
        .unwrap();
        let data = end
            .reply
            .pointer("/error/data")
            .unwrap_or(&end.reply["structuredContent"]);
        let meta = end
            .reply
            .pointer("/error/data")
            .unwrap_or(&end.reply["_meta"]);
        assert_eq!(
            meta[format!("{}reason", c.meta_prefix)],
            why,
            "{change} {rule}"
        );
        assert_eq!(data["diagnostics"][0]["ruleId"], rule, "{change} {rule}");
        assert_eq!(end.state.installed_packages.len(), 1);
        assert!(end.state.source_requests.is_empty());
    }
}

// A matching key is mutually exclusive with OPS-010. Check the other
// repeat conflicts against ordinary unavailability without new source I/O.
#[test]
fn matrix_repeat_order() {
    let (installed, c, request) = keyed_install();
    for (status, rule) in [
        ("in-progress", "OPS-032"),
        ("succeeded", "OPS-034"),
        ("failed", ""),
    ] {
        let mut state = installed.clone();
        let old = state
            .invocations
            .iter_mut()
            .find(|i| i["key"] == "confirmation-repeat")
            .unwrap();
        old["state"] = json!(status);
        if status == "succeeded" {
            old["needs_result"] = json!(true);
            old.as_object_mut().unwrap().remove("retained");
        }
        if status != "failed" {
            restrict_install(&mut state, &c);
        }
        let mut exchange = Exchange::Decide(None);
        let t =
            step_with_source(state, matrix_input(&request, 3000, true), &c, &mut exchange).unwrap();
        assert!(matches!(exchange, Exchange::Decide(None)));
        assert!(t.external_intents.is_empty());
        assert!(t.records.iter().all(|r| r["type"] != "provider-call"));
        if status == "failed" {
            // OPS-024 dispatches a fresh attempt, including archive admission.
            assert_eq!(
                t.reply["_meta"][format!("{}outcome", c.meta_prefix)],
                "succeeded"
            );
            assert!(t.decisions.iter().any(|d| d.action == "already-installed"));
        } else {
            assert_eq!(
                t.reply["_meta"][format!("{}reason", c.meta_prefix)],
                "conflict"
            );
            assert_eq!(
                t.reply["structuredContent"]["diagnostics"][0]["ruleId"],
                rule
            );
        }
    }
}
