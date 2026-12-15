//! V-13: declarations and refusals use synthetic evidence, never a host or provider.
use super::*;

fn context() -> Context {
    crate::login_resource_tests::context()
}
fn start(c: &Context) -> Transition {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../conformance/conventions/machines/registered-not-ready/case.yaml"
    ))
    .unwrap();
    step(
        &State::default(),
        serde_json::from_value(fixture["steps"][0]["input"].clone()).unwrap(),
        c,
    )
    .unwrap()
}
fn doc(kind: &str, name: &str, fields: Value) -> Value {
    let mut document =
        json!({"apiVersion":"github.com/shrav-k/conduit/v0","kind":kind,"metadata":{"name":name}});
    document
        .as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    document
}
fn computer(name: &str) -> Value {
    doc(
        "Machine",
        name,
        json!({"from":"github.com/shrav-k/conduit/core#computer","platform":"darwin/arm64"}),
    )
}
fn call(s: &State, c: &Context, n: usize, tool: &str, arguments: Value) -> Transition {
    let input = json!({
        "kind": "invoke",
        "request": {
            "identity": {"kind":"object","id":"00000000-0000-4000-8000-000000000005"},
            "tool": tool,
            "arguments": arguments
        },
        "evidence": {
            "time": "2026-12-01T12:00:00Z",
            "ids": (1..200).map(|i|format!("00000000-0000-4000-a013-{n:06}{i:06}")).collect::<Vec<_>>(),
            "revisions": (0..50).map(|i|format!("r{n}-{i}")).collect::<Vec<_>>(),
            "suffixes": (0..50).map(|i|format!("{n:02}{i:03}")).collect::<Vec<_>>()
        }
    });
    step(s, serde_json::from_value(input).unwrap(), c).unwrap()
}
fn register(s: &State, c: &Context, docs: Vec<Value>) -> Transition {
    call(
        s,
        c,
        1,
        "management.register.v1",
        json!({"manifest":{"apiVersion":"github.com/shrav-k/conduit/v0","address":"example.org/test/machines"},"documents":docs}),
    )
}
fn rule(t: &Transition, reason: &str, rule: &str) {
    assert_eq!(
        t.reply["_meta"]["io.github.shrav-k.conduit/reason"], reason,
        "{}",
        t.reply
    );
    assert_eq!(
        t.reply["structuredContent"]["diagnostics"][0]["ruleId"], rule,
        "{}",
        t.reply
    );
    assert!(t.external_intents.is_empty());
}
#[test]
fn first_start_keeps_original_ids_and_appends_machine_default() {
    let t = start(&context());
    assert_eq!(t.state.objects.len(), 10);
    assert_eq!(t.state.allocated_ids.len(), 30);
    assert_eq!(t.records.len(), 20);
    assert!(t.external_intents.is_empty());
    for (i, n) in (1..=8).chain([25, 28]).enumerate() {
        assert_eq!(
            t.state.objects[i]["id"],
            format!("00000000-0000-4000-8000-{n:012}")
        );
    }
    for (i, n) in (9..=24).chain([26, 27, 29, 30]).enumerate() {
        assert_eq!(
            t.records[i]["id"],
            format!("00000000-0000-4000-8000-{n:012}")
        );
    }
    let store = &t.state.objects[9];
    assert_eq!(store["owner"], t.state.objects[0]["id"]);
    assert_eq!(store["revision"], "r10");
    assert_eq!(store["from"], context().qualified("store"));
    assert_eq!(
        t.state.objects.iter().filter(|o| o["open"] == true).count(),
        4
    );
    let made = &t.decisions[t.decisions.len() - 2];
    assert_eq!(made.action, "make-ready-first-start-object");
    assert_eq!(
        made.promises,
        [
            "FST-001", "FST-002", "FST-003", "FST-005", "NAM-020", "REV-001"
        ]
    );
    assert_eq!(made.implementation_choices, ["DL6"]);
    assert_eq!(t.decisions.last().unwrap().affected[9], store["id"]);
    for (j, action) in ["registered", "lifecycle-changed"].iter().enumerate() {
        let r = &t.records[18 + j];
        assert_eq!(r["data"]["action"], *action);
        assert_eq!(r["data"]["target"], store["id"]);
        assert_eq!(r["data"]["cause"], "first-start");
        assert_eq!(r["epoch"], 1);
    }
    let machine = &t.state.objects[1];
    assert_eq!(machine["kind"], "Machine");
    assert_eq!(machine["platform"], "darwin/arm64");
    assert_eq!(machine["lease"], "5m");
    assert_eq!(machine["exclusive"], false);
    assert!(machine.get("owner").is_none());
    assert_eq!(
        t.state.objects[8]["id"],
        "00000000-0000-4000-8000-000000000025"
    );
    assert_eq!(t.records[0]["id"], "00000000-0000-4000-8000-000000000009");
    assert_eq!(t.records[15]["id"], "00000000-0000-4000-8000-000000000024");
    assert_eq!(t.records[16]["id"], "00000000-0000-4000-8000-000000000026");
    assert_eq!(t.records[17]["id"], "00000000-0000-4000-8000-000000000027");
    assert_eq!(t.state.objects[8]["provenance"]["cause"], "default");
}
#[test]
fn controller_reachability_is_reported_but_does_not_block_its_own_setup() {
    let c = context();
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../conformance/conventions/machines/registered-not-ready/case.yaml"
    ))
    .unwrap();
    let mut input = fixture["steps"][0]["input"].clone();
    input["machine"]["state"] = json!("unreachable");
    let s = step(
        &State::default(),
        serde_json::from_value(input).unwrap(),
        &c,
    )
    .unwrap()
    .state;
    let status = &inspect(&s, &c, "local")["status"];
    assert_eq!(status["facts"]["reachable"], false);
    assert_eq!(status["available"], true);
    let placed = json!({"machine":{"kind":"Machine","id":controller_id(&s)}});
    assert_eq!(lifecycle::machine_unready(&s, &placed), None);
}

#[test]
fn first_start_validates_name_type_platform_and_lease() {
    let mut c = context();
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../conformance/conventions/machines/registered-not-ready/case.yaml"
    ))
    .unwrap();
    let machine: Machine =
        serde_json::from_value(fixture["steps"][0]["input"]["machine"].clone()).unwrap();
    for (key, value, needle) in [
        ("name", "management", "IFC-014"),
        ("name", "access", "IFC-014"),
        ("name", "core", "IFC-014"),
        ("name", "Bad", "OBJ-001"),
        ("type", "example.org/types#other.v1", "D-33"),
        ("platform", "linux/arm64", "OBJ-029"),
        ("lease", "0m", "OBJ-029"),
        ("lease", "01h", "OBJ-029"),
        ("lease", "5d", "OBJ-029"),
    ] {
        let mut value_json = serde_json::to_value(&machine).unwrap();
        value_json[key] = json!(value);
        let error =
            first_start_machine_declaration(&serde_json::from_value(value_json).unwrap(), &c)
                .unwrap_err();
        assert!(error.contains(needle), "{error}");
    }
    let mut unsupported = machine;
    unsupported
        .labels
        .insert("kubernetes.io/arch".into(), "other".into());
    assert!(
        first_start_machine_declaration(&unsupported, &c)
            .unwrap_err()
            .contains("darwin/arm64")
    );
    let contracts = &mut c.core_environment.scopes.get_mut("core").unwrap().contracts;
    contracts.get_mut("computer.v1").unwrap()["spec"]["platforms"] = json!(["darwin/other"]);
    assert_eq!(
        first_start_machine_declaration(&unsupported, &c).unwrap().1,
        "darwin/other"
    );
}
#[test]
fn machine_platform_is_required_listed_or_absent_by_type() {
    let c = context();
    let s = start(&c).state;
    for value in [Value::Null, json!("linux/other")] {
        let mut d = computer("lab");
        if value.is_null() {
            d.as_object_mut().unwrap().remove("platform");
        } else {
            d["platform"] = value;
        }
        rule(&register(&s, &c, vec![d]), "invalid", "OBJ-029");
    }
    let docs = vec![
        doc(
            "Type",
            "empty.v1",
            json!({"spec":{"family":"Machine","kind":"printer"}}),
        ),
        doc("Machine", "empty-t", json!({"spec":{"type":"#empty.v1"}})),
        doc(
            "Machine",
            "lab",
            json!({"from":"#empty-t","platform":"darwin/arm64"}),
        ),
    ];
    rule(&register(&s, &c, docs), "invalid", "OBJ-029");
}
#[test]
fn machine_without_declared_isolation_omits_it_in_inspect_and_list() {
    let c = context();
    let t = register(
        &start(&c).state,
        &c,
        vec![
            doc(
                "Type",
                "printer.v1",
                json!({"spec":{"family":"Machine","kind":"printer"}}),
            ),
            doc(
                "Machine",
                "printer-t",
                json!({"spec":{"type":"#printer.v1"}}),
            ),
            doc("Machine", "printer", json!({"from":"#printer-t"})),
        ],
    );
    assert_eq!(t.reply["isError"], false, "{}", t.reply);
    let status = &inspect(&t.state, &c, "printer")["status"];
    assert!(status.get("isolation").is_none());
    let listed = call(
        &t.state,
        &c,
        41,
        "management.list.v1",
        json!({"kind":"Machine"}),
    );
    let rows = listed.reply["structuredContent"]["objects"]
        .as_array()
        .unwrap();
    let printer = rows.iter().find(|row| row["name"] == "printer").unwrap();
    assert!(printer.get("isolation").is_none());
    let local = rows.iter().find(|row| row["name"] == "local").unwrap();
    assert_eq!(local["isolation"], "none");
}

#[test]
fn machine_setup_is_invalid() {
    let c = context();
    let s = start(&c).state;
    let t = register(&s, &c, vec![computer("lab")]);
    assert_eq!(t.reply["isError"], false, "{}", t.reply);
    rule(
        &call(
            &t.state,
            &c,
            2,
            "management.set-up.v1",
            json!({"object":{"kind":"Machine","name":"lab"}}),
        ),
        "invalid",
        "MCH-023",
    );
    rule(
        &call(
            &t.state,
            &c,
            3,
            "management.set-up.v1",
            json!({"object":{"kind":"Machine","name":"lab"},"expectedId":s.objects[1]["id"]}),
        ),
        "invalid",
        "MCH-023",
    );
}
#[test]
fn same_submission_hosts_resolve_and_cycles_do_not() {
    let c = context();
    let s = start(&c).state;
    let mut guest = computer("guest");
    guest["host"] = json!("host");
    let t = register(&s, &c, vec![guest.clone(), computer("host")]);
    assert_eq!(t.reply["isError"], false, "{}", t.reply);
    let held = t
        .state
        .objects
        .iter()
        .find(|o| o["name"] == "guest")
        .unwrap();
    assert_eq!(held["host"]["kind"], "Machine");
    let missing = register(&s, &c, vec![guest.clone()]);
    rule(&missing, "invalid", "MCH-024");
    let mut host = computer("host");
    host["host"] = json!("guest");
    rule(&register(&s, &c, vec![guest, host]), "invalid", "MCH-024");
}
#[test]
fn guest_host_is_fixed_and_retired_hosts_are_refused() {
    let c = context();
    let s = start(&c).state;
    let mut guest = computer("guest");
    guest["host"] = json!("host");
    let t = register(&s, &c, vec![computer("host"), guest.clone()]);
    assert_eq!(t.reply["isError"], false, "{}", t.reply);
    guest["host"] = json!("local");
    rule(
        &call(
            &t.state,
            &c,
            2,
            "management.replace.v1",
            json!({"template":guest,"revision":"r1-0"}),
        ),
        "invalid",
        "MCH-024",
    );
    let mut state = t.state;
    state
        .objects
        .iter_mut()
        .find(|o| o["name"] == "host")
        .unwrap()["state"] = json!("retired");
    let mut other = computer("other");
    other["host"] = json!("host");
    rule(
        &call(
            &state,
            &c,
            3,
            "management.register.v1",
            json!({"documents":[other]}),
        ),
        "invalid",
        "MCH-024",
    );
}
#[test]
fn root_default_name_collisions_reject_the_submission() {
    let c = context();
    let s = start(&c).state;
    for name in ["management", "access", "core", "local"] {
        rule(
            &register(&s, &c, vec![computer(name)]),
            "invalid",
            "IFC-014",
        );
    }
}
#[test]
fn machine_explanations_have_the_required_sentences() {
    for (id, line) in [
        (
            "CON-036",
            "Placing on a Machine needs an open Conduit to it listing the operation.",
        ),
        ("MCH-005", "An object's Machine is fixed for its life."),
        (
            "MCH-006",
            "Retiring or unregistering a Machine requires no object to remain placed on it and no guest to name it as host.",
        ),
        (
            "MCH-009",
            "Setting up an object needs its Machine available: admitted, reachable, connected, on its declared platform, with its host chain available.",
        ),
        (
            "MCH-020",
            "No provider starts programs on that Machine in this version.",
        ),
        (
            "MCH-023",
            "A Machine becomes ready only by admission; it has no setup.",
        ),
        ("MCH-024", "A Machine's host is fixed for its life."),
    ] {
        assert!(
            explain::REFUSAL_CAUSES
                .iter()
                .chain(explain::REASON_CAUSES)
                .any(|entry| *entry == (id, line)),
            "{id}"
        );
    }
}

fn placed_project() -> Vec<Value> {
    let mut docs: Vec<Value> = serde_json::from_str(include_str!(
        "../../../../conformance/conventions/machines/placed-objects/placed-documents.json"
    ))
    .unwrap();
    docs.truncate(6);
    docs
}

#[test]
fn machine_placement_checks_the_declaration_before_registration() {
    let c = context();
    let state = start(&c).state;
    for (machine, supplied, expected) in [
        (json!("none"), Some(json!("lab-guest")), "MCH-001"),
        (
            json!("none"),
            Some(json!({"kind":"Machine","name":"lab-guest"})),
            "MCH-001",
        ),
        (json!({"kinds":["computer"]}), None, "MCH-001"),
        (
            json!({"kinds":["printer"]}),
            Some(json!("lab-guest")),
            "MCH-004",
        ),
        (
            json!({"kinds":["computer"],"platforms":["linux/amd64"]}),
            Some(json!("lab-guest")),
            "MCH-004",
        ),
    ] {
        let mut docs = placed_project();
        docs[0]["spec"]["machine"] = machine;
        if let Some(reference) = &supplied {
            docs[5]["machine"] = reference.clone();
        } else {
            docs[5].as_object_mut().unwrap().remove("machine");
        }
        let t = register(&state, &c, docs);
        rule(&t, "invalid", expected);
        if expected == "MCH-001" {
            let message = t.reply["structuredContent"]["diagnostics"][0]["message"]["text"]
                .as_str()
                .unwrap();
            assert!(
                message.contains("worker") && message.contains("resource.v1"),
                "{message}"
            );
            if supplied.is_some() {
                assert!(
                    message.contains(r#"Machine "lab-guest""#)
                        && message.contains("Remove machine"),
                    "{message}"
                );
            } else {
                assert!(message.contains("machine key is missing"), "{message}");
            }
        }
        assert_eq!(t.state.objects, state.objects);
    }
}

#[test]
fn a_placement_is_fixed_and_a_retired_machine_takes_no_new_object() {
    let c = context();
    let docs = placed_project();
    let mut worker = docs[5].clone();
    let state = register(&start(&c).state, &c, docs).state;
    worker["machine"] = json!("lab-host");
    let changed = call(
        &state,
        &c,
        2,
        "management.replace.v1",
        json!({"template":worker,"revision":"r1-0"}),
    );
    rule(&changed, "invalid", "MCH-005");
    assert_eq!(changed.state.objects, state.objects);

    let retired = call(
        &state,
        &c,
        3,
        "management.retire.v1",
        json!({"object":{"kind":"Machine","name":"empty"}}),
    );
    assert_eq!(retired.reply["isError"], false, "{}", retired.reply);
    worker["from"] = json!("resource");
    worker["metadata"]["name"] = json!("other");
    worker["machine"] = json!("empty");
    let refused = call(
        &retired.state,
        &c,
        4,
        "management.register.v1",
        json!({"documents":[worker]}),
    );
    rule(&refused, "invalid", "MCH-008");
    assert_eq!(refused.state.objects, retired.state.objects);
}

#[test]
fn setup_of_a_retired_object_conflicts_before_machine_readiness() {
    let c = context();
    let registered = register(&start(&c).state, &c, placed_project());
    assert_eq!(registered.reply["isError"], false, "{}", registered.reply);
    let mut state = registered.state;
    let guest = state
        .objects
        .iter()
        .find(|o| o["name"] == "lab-guest")
        .unwrap();
    assert_eq!(guest["state"], "registered");
    let guest_id = guest["id"].clone();
    let worker = state
        .objects
        .iter_mut()
        .find(|o| o["name"] == "worker")
        .unwrap();
    assert_eq!(worker["machine"]["id"], guest_id);
    worker["state"] = json!("retired");
    let setup = call(
        &state,
        &c,
        2,
        "core.set-up.v1",
        json!({"object":{"kind":"Resource","name":"worker"}}),
    );
    rule(&setup, "conflict", "LIF-015");
    assert_eq!(setup.state.objects, state.objects);
}

#[test]
fn machine_defaults_authorize_placement_but_setup_waits_for_admission() {
    let c = context();
    let state = start(&c).state;
    let t = register(&state, &c, placed_project());
    assert_eq!(t.reply["isError"], false, "{}", t.reply);
    let mut state = t.state;
    let guest = state
        .objects
        .iter()
        .find(|o| o["name"] == "lab-guest")
        .unwrap()["id"]
        .clone();
    let worker = state
        .objects
        .iter()
        .find(|o| o["name"] == "worker")
        .unwrap();
    assert_eq!(worker["machine"], json!({"kind":"Machine","id":guest}));
    assert!(state.objects.iter().any(|o| o["local_name"] == "lab-guest"
        && o["open"] == true
        && access::id(&o["target"]) == &guest));
    for (machine, dependent) in [("lab-guest", "worker"), ("lab-host", "lab-guest")] {
        let retired = call(
            &state,
            &c,
            2,
            "management.retire.v1",
            json!({"object":{"kind":"Machine","name":machine}}),
        );
        rule(&retired, "conflict", "MCH-006");
        let message = retired.reply["structuredContent"]["diagnostics"][0]["message"]["text"]
            .as_str()
            .unwrap();
        assert!(
            message.contains("Remove or unregister") && message.contains("guests"),
            "{message}"
        );
        assert!(
            retired.reply["structuredContent"]["diagnostics"][0]["message"]["text"]
                .as_str()
                .unwrap()
                .contains(dependent),
            "{}",
            retired.reply
        );
    }
    for (ready, detail) in [(false, "not yet admitted"), (true, "lab-host")] {
        if ready {
            state.objects.iter_mut().find(|o| o["id"] == guest).unwrap()["state"] = json!("ready");
        }
        let setup = call(
            &state,
            &c,
            3,
            "core.set-up.v1",
            json!({"object":{"kind":"Resource","name":"worker"}}),
        );
        rule(&setup, "unavailable", "MCH-009");
        assert!(
            setup.reply["structuredContent"]["diagnostics"][0]["message"]["text"]
                .as_str()
                .unwrap()
                .contains(detail),
            "{}",
            setup.reply
        );
    }
}

#[test]
fn machine_placement_requires_the_registrants_open_conduit() {
    let c = context();
    let mut state = start(&c).state;
    state.objects[8]["open"] = json!(false);
    let mut docs = placed_project();
    docs[5]["machine"] = json!("local");
    let refused = register(&state, &c, docs);
    rule(&refused, "refused", "CON-036");
    let d = &refused.reply["structuredContent"]["diagnostics"][0];
    assert_eq!(d["properties"]["machine"], "local", "{}", refused.reply);
    assert_eq!(refused.state.objects, state.objects);
}

#[test]
fn registration_preserves_authored_machine_reference_faults() {
    let c = context();
    let state = start(&c).state;
    let local = json!({"kind":"Machine","id":state.objects[1]["id"]});
    for (key, index) in [("host", 3), ("machine", 5)] {
        for (reference, expected) in [(json!("lab-t"), "OBJ-007"), (local.clone(), "OBJ-009")] {
            let mut docs = placed_project();
            docs[index][key] = reference;
            docs.push(doc(
                "Machine",
                "lab-t",
                json!({"spec":{"type":c.qualified("computer.v1")}}),
            ));
            let result = register(&state, &c, docs);
            rule(&result, "invalid", expected);
            let diagnostic = &result.reply["structuredContent"]["diagnostics"][0];
            let location = &diagnostic["locations"][0]["logicalLocations"][0]["fullyQualifiedName"];
            assert!(
                location
                    .as_str()
                    .is_some_and(|s| s.ends_with(&format!("/{key}"))),
                "{diagnostic}"
            );
            assert!(
                diagnostic["message"]["text"]
                    .as_str()
                    .unwrap()
                    .contains("kind: Machine"),
                "{diagnostic}"
            );
            assert_eq!(result.state.objects, state.objects);
        }
    }
}

#[test]
fn resource_placement_refusal_precedes_bad_arguments_without_mutation() {
    let c = context();
    let mut state = start(&c).state;
    state
        .objects
        .iter_mut()
        .find(|o| o["kind"] == "Conduit" && o["local_name"] == "local")
        .unwrap()["open"] = json!(false);
    for supplied in [false, true] {
        let mut docs = placed_project();
        docs.truncate(2);
        let machine = if supplied {
            json!({"kind":"Machine","name":"local"})
        } else {
            json!("local")
        };
        docs.extend([doc("Pool","team",json!({"from":c.qualified("pool")})),
          doc("Resource","seat",json!({"from":"#resource","owner":"team","machine":machine,"arguments":{"bogus":true}}))]);
        let result = register(&state, &c, docs);
        rule(&result, "refused", "CON-036");
        assert_eq!(result.state.objects, state.objects);
        assert_eq!(result.state.tombstones, state.tombstones);
        assert_eq!(result.state.installed_packages, state.installed_packages);
        assert!(result.external_intents.is_empty());
    }
}

fn evidence(n: u64) -> Evidence {
    Evidence {
        state_bytes: None,
        time: format!("2026-12-01T12:00:{n:02}Z"),
        ids: vec![format!("00000000-0000-4000-8000-9999999999{n:02}")],
        revisions: vec![],
        suffixes: vec![],
    }
}
fn issue(s: &State, name: &str, n: u64) -> (State, machines::Ticket, String) {
    let id = s.objects.iter().find(|o| o["name"] == name).unwrap()["id"]
        .as_str()
        .unwrap();
    let t = machines::request_machine_observation(s, id, &evidence(n));
    assert!(t.records.is_empty() && t.external_intents.is_empty());
    (
        t.state,
        serde_json::from_value(t.reply["observation"].clone()).unwrap(),
        t.reply["provider"].as_str().unwrap().into(),
    )
}

fn fact(name: &str, value: Value, n: u64) -> machines::Fact {
    machines::Fact {
        name: name.into(),
        value,
        observed_at: evidence(n).time,
    }
}

#[test]
fn observation_is_bound_once_and_whole_or_inert() {
    let c = context();
    let s = register(&start(&c).state, &c, placed_project()).state;
    let (s, old, provider) = issue(&s, "lab-guest", 1);
    let (s, id, p) = issue(&s, "lab-guest", 2);
    assert_eq!(provider, p);
    let good = fact("reachable", json!(false), 2);
    let rejected =
        |s: &State, id: &machines::Ticket, p: &str, facts: &[machines::Fact], rule: &str| {
            let t = machines::machine_report(s, id, p, facts, &evidence(3), &c);
            assert_eq!(t.reply["diagnostics"][0]["ruleId"], rule, "{}", t.reply);
            assert_eq!(&t.state, s);
            assert!(t.records.is_empty() && t.external_intents.is_empty());
        };
    rejected(&s, &old, &p, &[], "MCH-021");
    rejected(&s, &id, "foreign", &[], "MCH-021");
    rejected(&s, &id, &p, &[good.clone(), good.clone()], "MCH-021");
    rejected(
        &s,
        &id,
        &p,
        &[good.clone(), fact("capacity", json!(-1), 2)],
        "MCH-021",
    );
    for n in [1, 4] {
        rejected(&s, &id, &p, &[fact("reachable", json!(true), n)], "OBS-002");
    }
    let mut changed = s.clone();
    let index = changed
        .objects
        .iter()
        .position(|o| o["id"] == id.machine)
        .unwrap();
    changed.objects[index]["revision"] = json!("different");
    rejected(&changed, &id, &p, &[], "OBS-001");
    changed.objects[index]["state"] = json!("retired");
    rejected(&changed, &id, &p, &[], "LIF-015");
    changed.objects.remove(index);
    rejected(&changed, &id, &p, &[], "MCH-021");
    let t = machines::machine_report(
        &s,
        &id,
        &p,
        &[good, fact("hostname", json!("guest.example"), 3)],
        &evidence(3),
        &c,
    );
    assert_eq!(t.reply, json!({"accepted":true}));
    assert_eq!(t.state.objects, s.objects);
    assert_eq!(t.state.records, s.records);
    assert!(t.state.pending_actions.is_empty());
    rejected(&t.state, &id, &p, &[], "MCH-021");
    rejected(&t.state, &old, &p, &[], "MCH-021");
    let again = machines::request_machine_observation(&t.state, &id.machine, &evidence(2));
    assert_eq!(again.state, t.state);
    assert_eq!(again.reply["accepted"], false);
    let e = json!({"time":evidence(1).time,"ids":evidence(1).ids});
    for input in [
        json!({"kind":"machine-observe","machine":id.machine,"evidence":e}),
        json!({"kind":"machine-report","observation":{"id":id.id,"machine":id.machine},
               "provider":p,"facts":[],"evidence":e}),
    ] {
        assert!(serde_json::from_value::<Input>(input).is_err());
    }
}

fn supply(s: &State, c: &Context, name: &str, n: u64, facts: Vec<machines::Fact>) -> State {
    let (s, ticket, provider) = issue(s, name, n);
    let t = machines::machine_report(&s, &ticket, &provider, &facts, &evidence(n + 1), c);
    assert_eq!(t.reply, json!({"accepted":true}));
    assert!(t.records.is_empty() && t.external_intents.is_empty());
    t.state
}
fn inspect(s: &State, c: &Context, name: &str) -> Value {
    let t = call(
        s,
        c,
        40,
        "management.inspect.v1",
        json!({"object":{"kind":"Machine","name":name}}),
    );
    assert_eq!(t.reply["isError"], false, "{}", t.reply);
    t.reply["structuredContent"].clone()
}
fn named_mut<'a>(s: &'a mut State, name: &str) -> &'a mut Value {
    s.objects.iter_mut().find(|o| o["name"] == name).unwrap()
}

#[test]
fn nested_guest_recovers_only_the_inherited_restriction() {
    let c = context();
    let mut docs = placed_project();
    docs[2]["host"] = json!("empty");
    let mut s = register(&start(&c).state, &c, docs).state;
    // Simulate existing ready lifecycle states without introducing an admission route.
    for name in ["lab-guest", "lab-host", "empty"] {
        named_mut(&mut s, name)["state"] = json!("ready");
    }
    s.objects.reverse();
    let initial = inspect(&s, &c, "lab-guest");
    assert_eq!(initial["status"]["available"], true);
    assert_eq!(inspect(&s, &c, "empty")["status"]["under"]["name"], "local");
    let s = supply(&s, &c, "empty", 1, vec![fact("reachable", json!(false), 1)]);
    let view = inspect(&s, &c, "lab-guest");
    assert_eq!(view["declared"], initial["declared"]);
    assert_eq!(view["revision"], initial["revision"]);
    assert_eq!(view["status"]["state"], "ready");
    assert_eq!(view["status"]["available"], false);
    assert_eq!(view["status"]["reachable"], false);
    assert_eq!(view["status"]["cause"]["name"], "lab-host");
    assert_eq!(
        inspect(&s, &c, "lab-host")["status"]["blocking"][0]["name"],
        "lab-guest"
    );
    let setup = call(
        &s,
        &c,
        31,
        "core.set-up.v1",
        json!({"object":{"kind":"Resource","name":"worker"}}),
    );
    rule(&setup, "unavailable", "MCH-009");
    assert_eq!(setup.state.objects, s.objects);
    assert!(
        setup.reply["structuredContent"]["diagnostics"][0]["message"]["text"]
            .as_str()
            .unwrap()
            .contains("Machine lab-guest cannot be used while its host lab-host is unreachable.")
    );
    let s = supply(
        &s,
        &c,
        "lab-guest",
        3,
        vec![
            fact("os", json!("linux"), 3),
            fact("arch", json!("arm64"), 4),
        ],
    );
    let s = supply(&s, &c, "empty", 5, vec![fact("reachable", json!(true), 6)]);
    let s = supply(
        &s,
        &c,
        "lab-guest",
        4,
        vec![fact("arch", json!("arm64"), 5)],
    );
    let view = inspect(&s, &c, "lab-guest");
    assert!(view["status"].get("cause").is_none());
    assert_eq!(view["status"]["available"], false);
    assert!(
        view["status"]["conditions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|cond| cond["type"] == "machine-platform-mismatch"
                && cond["lastHeartbeatTime"] == evidence(4).time)
    );
    let mut s = supply(
        &s,
        &c,
        "lab-guest",
        7,
        vec![
            fact("os", json!("darwin"), 7),
            fact("arch", json!("arm64"), 8),
        ],
    );
    assert_eq!(inspect(&s, &c, "lab-guest")["status"]["available"], true);
    named_mut(&mut s, "empty")["status"] = json!({"disconnected":true});
    assert_eq!(inspect(&s, &c, "lab-guest")["status"]["disconnected"], true);
    named_mut(&mut s, "empty")["status"] = json!({});
    assert_eq!(inspect(&s, &c, "lab-guest")["status"]["available"], true);
    named_mut(&mut s, "empty")["host"] = json!({"kind":"Machine","id":view["id"]});
    assert_eq!(inspect(&s, &c, "lab-guest")["status"]["available"], false);
}

#[test]
fn sharing_is_observed_separately_from_the_mark_and_never_grants_or_refuses() {
    let c = context();
    let base = start(&c).state;
    let mut docs: Vec<Value> = serde_json::from_str(include_str!(
        "../../../../conformance/conventions/machines/reported-facts/objects.json"
    ))
    .unwrap();
    docs.truncate(2);
    docs.insert(0,doc("Type","lab-containers.v1",json!({"spec":{"family":"Machine","kind":"container-host","platforms":["linux/arm64"],"isolation":"container"}})));
    let t = register(&base, &c, docs);
    assert_eq!(t.reply["isError"], false, "{}", t.reply);
    let mut s = t.state;
    let guest = "lab-guest";
    let first = inspect(&s, &c, guest);
    let s1 = supply(
        &s,
        &c,
        guest,
        1,
        vec![
            fact(
                "neighbors",
                json!([{"id":"hidden-neighbor","name":"hidden-label"}]),
                1,
            ),
            fact("socketHolders", json!([{"id":"hidden-holder"}]), 2),
            fact("providerId", json!("hidden-local"), 2),
            fact("runtimeIdentity", json!("hidden-identity"), 1),
            fact("hostname", json!("hidden-host"), 1),
            fact("runtimeVersion", json!("hidden-version"), 1),
            fact("capacity", json!({"hidden-capacity":4}), 2),
            fact("runtime", json!("hidden-runtime"), 1),
        ],
    );
    assert_eq!(s1.objects, s.objects);
    let view = inspect(&s1, &c, guest);
    assert_eq!(view["declared"], first["declared"]);
    assert!(view["status"].get("sharing").is_none());
    let read = call(
        &s1,
        &c,
        19,
        "lab-guest.inspect.v1",
        json!({"object":{"kind":"Machine","name":guest}}),
    );
    let list = call(
        &read.state,
        &c,
        20,
        "management.list.v1",
        json!({"kind":"Machine"}),
    );
    let exported = step(&list.state, Input::ExportRecords { unreadable: vec![] }, &c).unwrap();
    for wire in [
        view,
        read.reply,
        list.reply,
        exported.reply,
        json!(list.state.invocations),
        json!(list.state.records),
    ] {
        assert!(!wire.to_string().contains("hidden-"));
    }
    assert!(machines::legacy(&s1, named_mut(&mut s, guest)).is_err());
    s = s1;
    named_mut(&mut s, guest)["state"] = json!("ready");
    for mark in [false, true] {
        named_mut(&mut s, guest)["exclusive"] = json!(mark);
        let view = inspect(&s, &c, guest);
        assert_eq!(view["status"]["sharing"]["neighbors"], 1);
        assert_eq!(
            view["status"]["facts"]["neighbors"][0]["id"],
            "hidden-neighbor"
        );
        assert_eq!(
            view["status"]["sharing"]["socketHolders"][0]["id"],
            "hidden-holder"
        );
        assert_eq!(view["status"]["sharing"]["observedAt"], evidence(2).time);
        assert_eq!(view["status"]["isolation"], "container");
        assert_eq!(view["status"]["available"], true);
        assert_eq!(view["declared"]["exclusive"], mark);
        let list = call(&s, &c, 21, "management.list.v1", json!({"kind":"Machine"}));
        let item = list.reply["structuredContent"]["objects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["name"] == guest)
            .unwrap();
        assert_eq!(item["sharing"], view["status"]["sharing"]);
    }
    let s = supply(
        &s,
        &c,
        guest,
        3,
        vec![
            fact("neighbors", json!([]), 4),
            fact("socketHolders", json!([{"id":"one"}]), 4),
        ],
    );
    assert_eq!(inspect(&s, &c, guest)["status"]["sharing"]["neighbors"], 0);
    let s = supply(&s, &c, guest, 5, vec![]);
    let status = &inspect(&s, &c, guest)["status"];
    assert_eq!(
        status["sharing"],
        json!({"neighbors":"unknown","socketHolders":"unknown"})
    );
    assert!(status["facts"].get("neighbors").is_none());
    let condition = status["conditions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["type"] == "machine-neighbors")
        .unwrap();
    assert_eq!(condition["status"], "unknown");
    assert_eq!(condition["lastHeartbeatTime"], evidence(4).time);
    assert_eq!(condition["lastTransitionTime"], evidence(6).time);
    assert!(s.pending_actions.is_empty());
}

#[test]
fn provider_local_ids_do_not_identify_machines_or_bind_observations() {
    let c = context();
    let s = register(&start(&c).state, &c, placed_project()).state;
    let (s, a, one) = issue(&s, "lab-host", 1);
    let (s, b, two) = issue(&s, "lab-guest", 2);
    assert_ne!(one, two);
    assert_eq!(two, a.machine);
    let crossed = machines::Ticket {
        machine: a.machine.clone(),
        id: b.id.clone(),
    };
    let rejected = machines::machine_report(&s, &crossed, &one, &[], &evidence(3), &c);
    assert_eq!(rejected.state, s);
    assert_eq!(rejected.reply["accepted"], false);
    let mut s = s;
    for (ticket, p, host) in [(a, one, "a.example"), (b, two, "b.example")] {
        let t = machines::machine_report(
            &s,
            &ticket,
            &p,
            &[
                fact("providerId", json!("common"), 3),
                fact("hostname", json!(host), 3),
            ],
            &evidence(3),
            &c,
        );
        assert_eq!(t.reply["accepted"], true);
        s = t.state;
    }
    for (name, host) in [("lab-host", "a.example"), ("lab-guest", "b.example")] {
        named_mut(&mut s, name)["state"] = json!("ready");
        let view = inspect(&s, &c, name);
        assert_eq!(view["status"]["facts"]["hostname"], host);
        assert_eq!(view["status"]["facts"]["providerId"], "common");
    }
    let own = controller_id(&s);
    s.objects
        .push(json!({"id":"template","kind":"Machine","spec":{}}));
    for (id, rule) in [
        (own, "MCH-021"),
        ("template".into(), "LIF-012"),
        ("common".into(), "MCH-021"),
    ] {
        let t = machines::request_machine_observation(&s, &id, &evidence(9));
        assert_eq!(t.reply["diagnostics"][0]["ruleId"], rule);
        assert_eq!(s, t.state);
    }
}

fn controller_id(s: &State) -> String {
    s.objects
        .iter()
        .find(|o| o["kind"] == "Machine" && o["first_start"] == true)
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn legacy_machine_only_recovers_facts_with_an_original_clock() {
    let c = context();
    let mut old = start(&c).state;
    let local = controller_id(&old);
    let input = machines::legacy(&old, &old.objects[1]).unwrap();
    old.objects[1]["status"] = input.clone();
    old.machine_reports.clear();
    let first = old.records[0]["time"].clone();
    // Purge is the first write to a store that has not been inspected since upgrade.
    let purged = call(
        &old,
        &c,
        30,
        "management.purge.v1",
        json!({"before":"2026-11-30T12:00:00Z"}),
    );
    assert_eq!(purged.reply["isError"], false);
    assert!(!purged.state.records.iter().any(|r| r["time"] == first));
    let view = inspect(&purged.state, &c, "local");
    assert_eq!(view["status"]["facts"]["hostname"], input["hostname"]);
    assert!(
        view["status"]["conditions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["type"] == "machine-hostname" && c["lastHeartbeatTime"] == first)
    );
    assert_eq!(
        machines::legacy(&purged.state, &old.objects[1]).unwrap(),
        input
    );

    // An earlier version could already have purged the registration records.
    // The adapter still has labels, but a read supplies no observation clock.
    let mut clockless = purged.state;
    clockless.machine_reports.remove(&local);
    let view = inspect(&clockless, &c, "local");
    assert_eq!(view["status"]["facts"], json!({}));
    assert_eq!(view["status"]["reachable"], "unknown");
    assert_eq!(view["status"]["conditions"], json!([]));
    assert_eq!(
        machines::legacy(&clockless, &old.objects[1]).unwrap(),
        input
    );
}

#[test]
fn legacy_projection_has_exactly_the_reported_runner_inputs() {
    let c = context();
    let mut input: Value = serde_json::from_str(include_str!(
        "../../../../conformance/conventions/machines/registered-not-ready/case.yaml"
    ))
    .unwrap();
    let first = &mut input["steps"][0]["input"];
    first["machine"]["labels"]["extra"] = json!("kept");
    let s = step(
        &State::default(),
        serde_json::from_value(first.clone()).unwrap(),
        &c,
    )
    .unwrap()
    .state;
    let m = &s.objects[1];
    let legacy = machines::legacy(&s, m).unwrap();
    assert_eq!(
        legacy,
        json!({"hostname":first["machine"]["labels"]["kubernetes.io/hostname"],"labels":first["machine"]["labels"]})
    );
    let mut old = m.clone();
    old["status"] = legacy.clone();
    old["status"]["neighbors"] = json!(["never"]);
    assert_eq!(machines::legacy(&State::default(), &old).unwrap(), legacy);
    old["status"]["labels"] = json!({});
    assert!(machines::legacy(&State::default(), &old).is_err());
    old["status"] = legacy;
    old["status"]["hostname"] = Value::Null;
    assert!(machines::legacy(&State::default(), &old).is_err());
}

#[test]
fn protocol_registration_checks_unused_templates_and_legacy_selectors() {
    let c = context();
    let state = start(&c).state;
    let inspect = c.qualified("inspect.v1");
    for (spec, expected) in [
        (
            json!({"capability":c.qualified("object-management.v1"),"operations":[inspect]}),
            "OPS-033",
        ),
        (
            json!({"protocol":"mcp","capability":c.qualified("object-management.v1"),"operations":[inspect]}),
            "OPS-033",
        ),
        (
            json!({"protocol":"git","operations":{"push":{"when":"refs.all(r, r.name.startsWith('refs/heads/topic/'))"}}}),
            "",
        ),
        (
            json!({"protocol":"git","operations":{"push":{"when":"refs.all(r, r.name != '') || r"}}}),
            "PROTO-005",
        ),
        (
            json!({"protocol":"git","operations":{"fetch":{"when":"refs.all(r, true)"}}}),
            "PROTO-005",
        ),
        (
            json!({"protocol":"mcp","operations":{(&inspect):{"when":"false && refs"}}}),
            "PROTO-005",
        ),
        (
            json!({"protocol":"mcp","operations":{(&inspect):{"when":"args."}}}),
            "PROTO-005",
        ),
        (
            json!({"protocol":"git","operations":{"push":{"when":"false && args"}}}),
            "PROTO-005",
        ),
        (
            json!({"protocol":"filesystem","operations":{"read":{"when":"true"}}}),
            "PROTO-005",
        ),
        (json!({"protocol":"http"}), ""),
        (json!({"protocol":"http","operations":[]}), ""),
        (json!({"protocol":"git","operations":["read"]}), "CON-017"),
        (
            json!({"protocol":"mcp","operations":[c.qualified("run.v1")]}),
            "CON-034",
        ),
    ] {
        let t = register(
            &state,
            &c,
            vec![doc("Conduit", "sample", json!({"spec":spec}))],
        );
        if expected.is_empty() {
            assert_eq!(t.reply["isError"], false, "{spec}: {}", t.reply);
        } else {
            assert_eq!(t.reply["isError"], true, "{spec}: {}", t.reply);
            assert!(
                t.reply.to_string().contains(expected),
                "{spec}: {}",
                t.reply
            );
            assert_eq!(state.objects, t.state.objects);
        }
    }
}

#[test]
fn restricted_placement_unavailable_before_placement_check() {
    let c = context();
    let mut state = start(&c).state;
    let mut docs = placed_project();
    docs[5]["machine"] = json!("local");
    let path = state
        .objects
        .iter_mut()
        .find(|o| o["local_name"] == "local")
        .unwrap();
    let mut plain = path.clone();
    path["operationLimits"] = json!({(c.qualified("register.v1")):{"when":"true"}});
    let denied = register(&state, &c, docs.clone());
    rule(&denied, "unavailable", "ACC-014");
    assert_eq!(denied.state.objects, state.objects);
    plain["id"] = json!("00000000-0000-4000-8000-111111111111");
    plain["name"] = json!("other");
    plain["local_name"] = json!("other");
    state.objects.push(plain);
    let permitted = register(&state, &c, docs);
    assert_eq!(permitted.reply["isError"], false, "{}", permitted.reply);
}
