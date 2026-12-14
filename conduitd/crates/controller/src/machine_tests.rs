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
    assert_eq!(t.state.objects.len(), 9);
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
            "Setting up an object needs its Machine ready: admitted, with its host ready.",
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
fn entry_placement_refusal_precedes_bad_arguments_without_mutation() {
    let c = context();
    let mut state = start(&c).state;
    state.objects[8]["open"] = json!(false);
    for supplied in [false, true] {
        let mut docs = placed_project();
        docs.truncate(2);
        let mut spec = json!({"type":c.qualified("pool.v1"),
            "entries":{"seat":{"from":"#resource","arguments":{"bogus":true}}}});
        let mut pool = doc("Pool", "team", json!({"from":"#team-t"}));
        if supplied {
            spec["inputs"] = json!({"where":{"schema":{"$ref":c.qualified("machine-reference.v1")},"to":["/entries/seat/machine"]}});
            pool["arguments"] = json!({"where":"local"});
        } else {
            spec["entries"]["seat"]["machine"] = json!("local");
        }
        docs.extend([doc("Pool", "team-t", json!({"spec":spec})), pool]);
        let result = register(&state, &c, docs);
        rule(&result, "refused", "CON-036");
        assert_eq!(result.state.objects, state.objects);
        assert_eq!(result.state.tombstones, state.tombstones);
        assert_eq!(result.state.installed_packages, state.installed_packages);
        assert!(result.external_intents.is_empty());
    }
}
