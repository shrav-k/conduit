//! V-13: declarations and refusals use synthetic evidence, never a host or provider.
use super::*;

pub(super) fn context() -> Context {
    crate::login_resource_tests::context()
}
pub(super) fn start(c: &Context) -> Transition {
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
pub(super) fn doc(kind: &str, name: &str, fields: Value) -> Value {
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
pub(super) fn call(s: &State, c: &Context, n: usize, tool: &str, arguments: Value) -> Transition {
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
pub(super) fn register(s: &State, c: &Context, docs: Vec<Value>) -> Transition {
    call(
        s,
        c,
        1,
        "management.register.v1",
        json!({"manifest":{"apiVersion":"github.com/shrav-k/conduit/v0","address":"example.org/test/machines"},"documents":docs}),
    )
}
pub(super) fn rule(t: &Transition, reason: &str, rule: &str) {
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
pub(super) fn inspect(s: &State, c: &Context, name: &str) -> Value {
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
    let id = s1.objects.iter().find(|o| o["name"] == guest).unwrap()["id"]
        .as_str()
        .unwrap();
    assert_eq!(machines::guest_facts(&s, id), None);
    assert_eq!(
        machines::guest_facts(&s1, id),
        Some(json!({"hostname":"hidden-host",
        "labels":{"kubernetes.io/hostname":"hidden-host"}}))
    );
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
    // The first write after upgrade must recover the clock before any
    // later loss of registration history. Do not inspect the Machine first.
    let mut purged = call(&old, &c, 30, "management.list.v1", json!({"kind":"Pool"}));
    assert_eq!(purged.reply["isError"], false);
    purged.state.records.retain(|r| r["time"] != first);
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
            json!({"protocol":"mcp","operations":[c.qualified("start-instance.v1")]}),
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
    assert_eq!(placements(&denied).len(), 1);
    let refused = placements(&denied)[0];
    assert_eq!(refused["conduit"], plain["id"]);
    assert_eq!(refused["ruleId"], "ACC-014");
    assert_eq!(refused["document"], 5);
    assert_eq!(denied.state.objects, state.objects);
    plain["id"] = json!("00000000-0000-4000-8000-111111111111");
    plain["name"] = json!("other");
    plain["local_name"] = json!("other");
    state.objects.push(plain);
    let permitted = register(&state, &c, docs);
    assert_eq!(permitted.reply["isError"], false, "{}", permitted.reply);
}

fn placements(t: &Transition) -> Vec<&Value> {
    t.records
        .iter()
        .filter(|r| r["type"] == "access-decision" && r["data"].get("placement").is_some())
        .map(|r| &r["data"])
        .collect()
}

#[test]
fn placement_registration_counts_subjects_once_in_either_order() {
    let c = context();
    for reverse in [false, true] {
        let mut docs = placed_project();
        let mut other = docs[5].clone();
        other["metadata"]["name"] = json!("second");
        docs.push(other);
        if reverse {
            docs.reverse();
        }
        let t = register(&start(&c).state, &c, docs);
        assert_eq!(t.reply["isError"], false, "{}", t.reply);
        let paths = placements(&t);
        assert_eq!(paths.len(), 2);
        assert_ne!(paths[0]["placement"], paths[1]["placement"]);
        assert_ne!(paths[0]["object"], paths[1]["object"]);
        let grant = t
            .state
            .objects
            .iter()
            .find(|p| p["local_name"] == "lab-guest")
            .unwrap();
        for p in paths {
            assert_eq!(p["conduit"], grant["id"]);
            assert_eq!(p["conduitRevision"], grant["revision"]);
            assert_eq!(p["target"], grant["target"]);
            assert_eq!(p["consumer"], grant["consumer"]);
            assert_eq!(p["operation"], c.qualified("register.v1"));
            assert!(p["invocation"].is_string());
            assert_ne!(p["invocation"], p["placement"]);
            assert_eq!(p["permitted"], true);
            assert!(t.state.records.iter().any(|r| r["data"] == *p));
        }
    }
}

#[test]
fn placement_setup_opening_preserves_all_authorizing_paths_in_order() {
    let c = context();
    let mut s = placement_fixture(&c).state;
    let authority = s
        .objects
        .iter()
        .find(|p| p["local_name"] == "access")
        .unwrap()
        .clone();
    let mut second = authority.clone();
    second["id"] = json!("00000000-0000-4000-8000-000000000000");
    second["name"] = json!("second-access");
    second["local_name"] = json!("other-access");
    let mut closed = second.clone();
    closed["id"] = json!("unused");
    closed["open"] = json!(false);
    s.objects.extend([second.clone(), closed]);
    let grant = s
        .objects
        .iter_mut()
        .find(|p| p["local_name"] == "local")
        .unwrap();
    grant["open"] = json!(false);
    let open = json!({"setup_parent":"setup","arguments":{"conduit":{"kind":"Conduit","name":grant["name"]}}});
    let expected = json!({"actor":authority["consumer"],"sentBy":authority["consumer"],
        "invocation":"setup","openedThrough":[second["id"],authority["id"]]});
    assert_eq!(inventory::provenance(&s, &open, &c).unwrap(), expected);
    s.objects.reverse();
    assert_eq!(inventory::provenance(&s, &open, &c).unwrap(), expected);
}

#[test]
fn placement_default_close_removes_only_the_machine_grant() {
    let c = context();
    let state = start(&c).state;
    let grant = state
        .objects
        .iter()
        .find(|p| p["local_name"] == "local")
        .unwrap();
    let t = call(
        &state,
        &c,
        2,
        "access.close.v1",
        json!({"conduit":grant["name"]}),
    );
    assert_eq!(t.reply["isError"], false, "{}", t.reply);
    assert!(!t.state.objects.iter().any(|o| o["id"] == grant["id"]));
    assert!(t.state.tombstones.is_empty());
    let changes = access::tool_list_changes(&state, &t.state, &c).unwrap();
    assert_eq!(
        changes,
        vec![json!({"consumer":grant["consumer"],"method":"notifications/tools/list_changed"})]
    );
    let mut only = state.clone();
    only.objects
        .iter_mut()
        .find(|p| p["id"] == grant["id"])
        .unwrap()["operations"] = json!([c.qualified("set-up.v1"), c.qualified("register.v1")]);
    assert!(
        access::tool_list_changes(&only, &t.state, &c)
            .unwrap()
            .is_empty()
    );
    let mut docs = placed_project();
    docs[5]["machine"] = json!("local");
    let denied = register(&t.state, &c, docs);
    rule(&denied, "refused", "CON-036");
    assert_eq!(placements(&denied).len(), 1);
}

fn placement_fixture(c: &Context) -> Transition {
    let mut docs = placed_project();
    docs[5]["machine"] = json!("local");
    let mut s = register(&start(c).state, c, docs).state;
    let worker = named_mut(&mut s, "worker")["id"].clone();
    let root = named_mut(&mut s, "root")["id"].clone();
    s.invocations.push(json!({"id":"setup","state":"in-progress","object":worker,"target":s.objects[0]["id"],
       "sender":root,"caller":root,"operation":c.qualified("set-up.v1"),"attempt":1,
       "setup":{"phase":"work","run_phase":"inspect-instance","parts":[],"item":{"item":{"command":["/fixture"]}}}}));
    Transition::empty(s)
}
fn placement_evidence() -> Evidence {
    Evidence {
        ids: (0..60)
            .map(|i| format!("00000000-0000-4000-8000-8888888888{i:02}"))
            .collect(),
        ..evidence(10)
    }
}

#[test]
fn start_reply_for_another_instance_holds_the_slot() {
    use crate::{instances, lifecycle};
    let c = context();
    let mut t = placement_fixture(&c);
    let mut e = placement_evidence();
    let mut a = Allocation {
        evidence: &e,
        cursor: 0,
    };
    let i = t.state.invocations.len() - 1;
    secrets::prepare_run(&mut t, &mut a, &c, i).unwrap();
    let key = instances::latest(&t.state, &t.state.invocations[i]["object"])
        .unwrap()
        .key
        .clone();
    e.ids.drain(..a.cursor);
    t.external_intents.clear();
    lifecycle::report(
        &mut t,
        &e,
        "setup",
        lifecycle::Report::StartInstance {
            instance: Some("other".into()),
            object: key.object.clone(),
            machine: key.machine.clone(),
            outcome: "succeeded".into(),
            provider_id: None,
            url: None,
        },
        &c,
    )
    .unwrap();
    let row = instances::latest(&t.state, &json!(key.object)).unwrap();
    assert_eq!(row.key, key);
    assert_eq!(row.phase, instances::Phase::Unknown);
    assert!(row.live());
    assert!(
        t.decisions
            .iter()
            .any(|d| d.action == "conflicting-instance-start")
    );
    assert!(t.external_intents.is_empty());
}

#[test]
fn placement_late_setup_reports_keep_the_first_end() {
    use crate::instances::{self, Cause, Observation};
    use crate::lifecycle::{self, Report};
    let c = context();
    for (inspect, ran, wrong) in [
        (true, true, false),
        (false, true, false),
        (false, false, false),
        (false, false, true),
        (true, true, true),
    ] {
        let mut t = placement_fixture(&c);
        let mut e = placement_evidence();
        let mut a = Allocation {
            evidence: &e,
            cursor: 0,
        };
        let i = t.state.invocations.len() - 1;
        secrets::prepare_run(&mut t, &mut a, &c, i).unwrap();
        let key = instances::latest(&t.state, &t.state.invocations[i]["object"])
            .unwrap()
            .key
            .clone();
        if ran {
            instances::observe(
                &mut t,
                &mut a,
                &c,
                &key,
                Observation::Running { provider_id: None },
            )
            .unwrap();
        }
        if !wrong {
            instances::observe(&mut t, &mut a, &c, &key, Observation::end(Cause::Exited)).unwrap();
        }
        let report = if inspect {
            // Inspection belongs to a later setup, before its placement check.
            t.state.invocations[i]
                .as_object_mut()
                .unwrap()
                .remove("placement");
            t.state.invocations[i]["setup"]["run_phase"] = json!("inspect-instance");
            Report::InspectInstance {
                instance: key.instance.clone(),
                object: key.object.clone(),
                machine: if wrong {
                    "other".into()
                } else {
                    key.machine.clone()
                },
                state: "running".into(),
                provider_id: None,
            }
        } else {
            Report::StartInstance {
                instance: Some(key.instance.clone()),
                object: if wrong {
                    "other".into()
                } else {
                    key.object.clone()
                },
                machine: key.machine.clone(),
                outcome: "succeeded".into(),
                provider_id: None,
                url: None,
            }
        };
        let used = a.cursor;
        e.ids.drain(..used);
        t.external_intents.clear();
        lifecycle::report(&mut t, &e, "setup", report, &c).unwrap();
        if wrong {
            assert_eq!(
                instances::latest(&t.state, &json!(key.object))
                    .unwrap()
                    .phase,
                instances::Phase::Unknown
            );
        } else {
            let ends: Vec<_> = t
                .records
                .iter()
                .filter(|r| {
                    r["data"]["instance"] == key.instance && r["data"]["endCause"].is_string()
                })
                .collect();
            assert_eq!(ends.len(), 1);
            assert_eq!(ends[0]["data"]["endCause"], "exited");
            if inspect {
                assert_ne!(t.state.invocations[i]["instance"], key.instance);
                assert_eq!(t.external_intents.len(), 1);
            } else {
                assert_eq!(
                    t.state.invocations[i]["setup"]["parts"][0]["outcome"],
                    if ran { "succeeded" } else { "unknown" }
                );
            }
        }
    }
}

#[test]
fn placement_withdrawal_between_registration_and_stopped_report() {
    let c = context();
    let mut t = placement_fixture(&c);
    t.state.objects.retain(|o| o["local_name"] != "local");
    let e = placement_evidence();
    let mut a = Allocation {
        evidence: &e,
        cursor: 0,
    };
    let i = t.state.invocations.len() - 1;
    secrets::prepare_run(&mut t, &mut a, &c, i).unwrap();
    assert!(t.external_intents.is_empty());
    assert_eq!(placements(&t)[0]["ruleId"], "CON-036");
    assert_eq!(t.state.invocations.len(), i + 1);
}

fn past_launch(s: &mut Value, machine: Value) {
    s["placement"] = json!({"started":true,"permitted":true,"placement":"granted","consumer":s["sender"],"caller":s["caller"],"object":s["object"],"setup":s["id"],"invocation":s["id"],"operation":s["operation"],"target":machine,"conduit":"earlier","conduitRevision":"old"});
    s["lastLaunch"] =
        json!({"placement":"granted","conduit":"earlier","revision":"old","supersededBy":null});
}

#[test]
fn feed_instance_follows_reachability_and_role_stop() {
    let c = context();
    let mut t = placement_fixture(&c);
    for name in ["lab-host", "lab-guest"] {
        named_mut(&mut t.state, name)["state"] = json!("ready");
    }
    let guest = named_mut(&mut t.state, "lab-guest")["id"].clone();
    machines::admit_fixture(&mut t.state, guest.as_str().unwrap(), "runtime");
    named_mut(&mut t.state, "worker")["machine"] = guest.clone();
    let i = t.state.invocations.len() - 1;
    past_launch(&mut t.state.invocations[i], guest);
    let e = placement_evidence();
    let a = &mut Allocation {
        evidence: &e,
        cursor: 0,
    };
    let provider = named_mut(&mut t.state, "lab-host")["id"].clone();
    let key = instances::reserve(&mut t, a, &c, i, provider.as_str().unwrap()).unwrap();
    instances::observe(
        &mut t,
        a,
        &c,
        &key,
        instances::Observation::Running { provider_id: None },
    )
    .unwrap();
    let mut ids = (1..).map(|i| format!("event-{i}"));
    let mut commit = |mut t: Transition| {
        feed::finalize(&mut t.state, t.feed, 1, || ids.next().unwrap()).unwrap();
        t.state
    };
    let mut s = commit(t);
    for (n, up) in [(11, false), (13, false), (15, true)] {
        let (issued, ticket, provider) = issue(&s, "lab-host", n);
        let report = machines::machine_report(
            &issued,
            &ticket,
            &provider,
            &[fact("reachable", json!(up), n)],
            &evidence(n + 1),
            &c,
        );
        assert_eq!(report.reply["accepted"], true);
        s = commit(report);
    }
    let mut stopped = Transition::empty(s);
    instances::append(
        &mut stopped,
        &key,
        instances::Event::RoleStopReply {
            reply: instances::StopReply::Succeeded,
        },
    )
    .unwrap();
    let s = commit(stopped);
    assert_eq!(
        s.journal
            .iter()
            .filter(|e| e.kind == "instance-state")
            .map(|e| e.change["state"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["starting", "running", "unknown", "running", "unknown"]
    );
}

#[test]
fn placement_restart_cannot_borrow_the_waiters_or_callers_path() {
    let c = context();
    let mut t = placement_fixture(&c);
    let y = json!("sender");
    t.state
        .objects
        .push(json!({"id":y,"kind":"Interface","state":"ready","name":"sender"}));
    let machine = access::id(&named_mut(&mut t.state, "worker")["machine"]).clone();
    let s = t.state.invocations.last_mut().unwrap();
    s["sender"] = y.clone();
    s["state"] = json!("succeeded");
    s["setup"]["parts"] = json!([{"name":"run","outcome":"succeeded"}]);
    s["secret_provider_run"] = json!("restart-needed");
    past_launch(s, machine);
    let provider = s["object"].clone();
    let e = placement_evidence();
    let mut a = Allocation {
        evidence: &e,
        cursor: 0,
    };
    let setup = t.state.invocations.len() - 1;
    let machine = t.state.invocations[setup]["placement"]["target"]
        .as_str()
        .unwrap()
        .to_owned();
    crate::instances::reserve(&mut t, &mut a, &c, setup, &machine).unwrap();
    crate::instances::boot(&mut t, &mut a, &c).unwrap();
    for i in 0..2 {
        let waiter = t.state.invocations.len();
        t.state.invocations.push(json!({"id":format!("reader-{i}"),"object":provider,"operation":c.qualified("set-up.v1"),"attempt":1,"caller":y,"sender":y,"state":"in-progress","provider_call":{"target":provider,"subject":"consumer","operation":c.qualified("inspect-instance.v1")},"setup":{"parts":[],"phase":"work","run_phase":"inspect-instance"}}));
        let _ = secrets::restart_if_needed(
            &mut t,
            &mut a,
            &c,
            waiter,
            Some(&json!({"provider":provider})),
        )
        .unwrap();
        assert!(t.external_intents.is_empty());
    }
    assert_eq!(placements(&t).len(), 1);
    assert_eq!(placements(&t)[0]["consumer"], y);
    assert_eq!(placements(&t)[0]["setup"], "setup");
}

#[test]
fn placement_onward_restart_uses_the_successful_sender_and_new_grant() {
    let c = context();
    let mut t = placement_fixture(&c);
    let y = json!("sender");
    let mut g = t
        .state
        .objects
        .iter()
        .find(|p| p["local_name"] == "local")
        .unwrap()
        .clone();
    let root = g["consumer"].clone();
    let parent_path = g["id"].clone();
    t.state
        .objects
        .push(json!({"kind":"Interface","id":y,"name":"sender","state":"ready"}));
    g["id"] = json!("grant-g");
    g["consumer"] = y.clone();
    g["operations"] = json!({(c.qualified("set-up.v1")):{}});
    t.state.objects.push(g.clone());
    let i = t.state.invocations.len() - 1;
    let worker = t.state.invocations[i]["object"].clone();
    named_mut(&mut t.state, "worker")["state"] = json!("ready");
    t.state.invocations[i]["sender"] = y.clone();
    t.state.invocations[i]["serving"] = json!("parent");
    t.state.invocations.push(json!({"id":"parent","target":y,"caller":root,"sender":root,"conduit":parent_path,"state":"in-progress"}));
    let e = placement_evidence();
    let mut a = Allocation {
        evidence: &e,
        cursor: 0,
    };
    secrets::prepare_run(&mut t, &mut a, &c, i).unwrap();
    assert_eq!(t.external_intents.len(), 1);
    assert_eq!(placements(&t)[0]["conduit"], "grant-g");
    assert_eq!(placements(&t)[0]["serving"], "parent");
    // A held handoff still needs a live parent. Only a later INST-007
    // restart can cite the old setup without continuing its serving chain.
    let mut held = t.clone();
    held.external_intents.clear();
    held.state.invocations[i + 1]["state"] = json!("succeeded");
    let mut held_ids = Allocation {
        evidence: &e,
        cursor: a.cursor,
    };
    assert!(placement::stale(&mut held, &mut held_ids, &c, i).unwrap());
    assert_eq!(placements(&held).len(), 1);
    assert!(held.external_intents.is_empty());
    assert!(held.records.iter().any(|r| r["type"] == "request-ended"
        && r["data"]["placement"] == placements(&held)[0]["placement"]
        && r["data"]["ruleId"] == "ACC-019"
        && r["data"]["dispatched"] == false));
    let mut next = e.clone();
    next.ids.drain(..a.cursor);
    let key = crate::instances::latest(&t.state, &worker)
        .unwrap()
        .key
        .clone();
    lifecycle::report(
        &mut t,
        &next,
        "setup",
        lifecycle::Report::StartInstance {
            instance: Some(key.instance),
            object: key.object,
            machine: key.machine,
            outcome: "succeeded".into(),
            provider_id: None,
            url: None,
        },
        &c,
    )
    .unwrap();
    t.state.invocations[i + 1]["state"] = json!("succeeded");
    t.state.invocations.push(json!({"id":"later","state":"failed","object":worker,"sender":"z","caller":"z","setup":{"parts":[{"name":"run","outcome":"failed"}]}}));
    t.state.objects.retain(|p| p["id"] != "grant-g");
    g["id"] = json!("grant-h");
    g["revision"] = json!("replacement");
    t.state.objects.push(g);
    for mode in ["permit", "closed", "retired", "missing"] {
        let mut s = t.state.clone();
        if mode == "closed" {
            s.objects.retain(|p| p["id"] != "grant-h");
        }
        if mode == "retired" {
            named_mut(&mut s, "sender")["state"] = json!("retired");
        }
        if mode == "missing" {
            // Lose the sender's path and discard old invocation evidence.
            s.objects.retain(|p| p["id"] != "grant-h");
            s.invocations.clear();
        }
        let mut r = Transition::empty(s);
        let mut e = placement_evidence();
        e.ids.drain(..20);
        let mut a = Allocation {
            evidence: &e,
            cursor: 0,
        };
        crate::instances::boot(&mut r, &mut a, &c).unwrap();
        secrets::resume(&mut r, &mut a, &c, &worker).unwrap();
        assert_eq!(placements(&r).len(), 1);
        let p = placements(&r)[0];
        if mode != "missing" {
            assert_eq!(p["setup"], "setup");
            assert_eq!(p["consumer"], y);
            assert_eq!(p["caller"], root);
        }
        assert!(p.get("serving").is_none());
        if mode == "permit" {
            assert_eq!(p["conduit"], "grant-h");
            assert_eq!(r.external_intents.len(), 1);
        } else {
            assert_eq!(
                p["ruleId"],
                if mode == "retired" {
                    "ACC-039"
                } else {
                    "CON-036"
                }
            );
            assert!(r.external_intents.is_empty());
            assert_eq!(named_mut(&mut r.state, "worker")["state"], "ready");
            secrets::recover_resource(&mut r, &e, &c, &worker).unwrap();
            assert_eq!(placements(&r).len(), 1);
        }
    }
}

#[test]
fn placement_currency_rejects_a_changed_revision_or_same_name_successor() {
    let c = context();
    let mut t = placement_fixture(&c);
    let e = placement_evidence();
    let mut a = Allocation {
        evidence: &e,
        cursor: 0,
    };
    let i = t.state.invocations.len() - 1;
    secrets::prepare_run(&mut t, &mut a, &c, i).unwrap();
    let intent = t.external_intents.pop().unwrap();
    let current = |s: &State| {
        placement::current(
            s,
            &intent["invocation"],
            &intent["subject"],
            &intent["placement"],
        )
    };
    assert!(current(&t.state));
    let mut retry = t.state.clone();
    retry.invocations[i]["placement"]["placement"] = json!("later");
    assert!(!current(&retry));
    for field in ["revision", "id", "consumer", "target"] {
        let mut changed = t.state.clone();
        changed
            .objects
            .iter_mut()
            .find(|p| p["local_name"] == "local")
            .unwrap()[field] = json!("different");
        assert!(!current(&changed), "{field}");
    }
    t.state.objects.retain(|p| p["local_name"] != "local");
    assert!(placement::stale(&mut t, &mut a, &c, i).unwrap());
    assert_eq!(placements(&t).len(), 1);
    assert!(t.records.iter().any(|r| r["type"] == "request-ended"
        && r["data"]["placement"] == placements(&t)[0]["placement"]
        && r["data"]["dispatched"] == false));
}

#[test]
fn placement_retirement_uses_its_sender_and_preserves_stop() {
    let c = context();
    let base = placement_fixture(&c).state;
    let e = placement_evidence();
    for mode in [
        "permit",
        "closed",
        "retired",
        "unknown",
        "cancelled",
        "running",
    ] {
        let mut t = Transition::empty(base.clone());
        let i = t.state.invocations.len() - 1;
        let sender = json!("retirer");
        let mut path = t
            .state
            .objects
            .iter()
            .find(|p| p["local_name"] == "local")
            .unwrap()
            .clone();
        path["id"] = json!("retire-grant");
        path["consumer"] = sender.clone();
        path["operations"] = json!([c.qualified("set-up.v1")]);
        if mode != "closed" {
            t.state.objects.push(path);
        }
        t.state.objects.push(json!({"kind":"Interface","id":sender,"name":"retirer","state":if mode=="retired"{"retired"}else{"ready"}}));
        let v = &mut t.state.invocations[i];
        v["sender"] = sender.clone();
        v["operation"] = json!(c.qualified("retire.v1"));
        v["retirement"] = json!({"parts":[],"phase":"inspect-instance"});
        v["cancelled"] = json!(mode == "cancelled");
        let item = v["setup"]["item"].clone();
        let o = named_mut(&mut t.state, "worker");
        o["state"] = json!("retired");
        o["resolved_implementations"] = json!({(c.qualified("retire-hook.v1")):item});
        if mode == "unknown" || mode == "running" {
            let id = t.state.invocations[i]["object"]
                .as_str()
                .unwrap()
                .to_string();
            crate::instances::running(&mut t.state, &c, &id);
        }
        let observation = match mode {
            "unknown" | "running" => mode,
            _ => "stopped",
        };
        retirement::report(
            &mut t,
            &mut Allocation {
                evidence: &e,
                cursor: 0,
            },
            &c,
            i,
            lifecycle::Report::InspectRun {
                state: observation.into(),
            },
        )
        .unwrap();
        let p = placements(&t);
        if observation != "stopped" || mode == "cancelled" {
            assert!(p.is_empty());
        } else {
            assert_eq!(p.len(), 1);
            assert_eq!(p[0]["consumer"], sender);
            match mode {
                "permit" => assert_eq!(p[0]["conduit"], "retire-grant"),
                "closed" => assert_eq!(p[0]["ruleId"], "CON-036"),
                _ => assert_eq!(p[0]["ruleId"], "ACC-039"),
            }
        }
        if mode == "running" {
            assert_eq!(t.state.invocations[i]["retirement"]["phase"], "hook");
        } else if mode == "permit" || mode == "unknown" {
            assert_eq!(t.external_intents.len(), 1);
            assert_eq!(
                t.external_intents[0]["operation"],
                c.qualified(if mode == "permit" {
                    "start-instance.v1"
                } else {
                    "stop-instance.v1"
                })
            );
            assert!(t.external_intents[0]["inputs"]["instance"].is_string());
        } else {
            assert!(
                t.external_intents.is_empty(),
                "a denied start created no ID to stop"
            );
        }
    }
}

#[test]
fn placement_default_close_requires_root_whole_bound_and_machine_provenance() {
    let c = context();
    let base = start(&c).state;
    let path = base
        .objects
        .iter()
        .find(|p| p["local_name"] == "local")
        .unwrap();
    let grant = path["id"].clone();
    let args = json!({"conduit":path["name"]});
    for mode in ["full", "partial", "pool", "fleet", "wrong-target", "onward"] {
        let mut state = base.clone();
        let o = state.objects.iter_mut().find(|o| o["id"] == grant).unwrap();
        match mode {
            "pool" | "fleet" => o["from"] = json!(c.qualified(&format!("root-{mode}"))),
            "wrong-target" => o["target"] = base.objects[0]["id"].clone(),
            "full" | "partial" => {
                let mut ops = path["operations"].clone();
                if mode == "partial" {
                    ops.as_array_mut().unwrap().pop();
                }
                let authority = state
                    .objects
                    .iter_mut()
                    .find(|o| o["local_name"] == "access")
                    .unwrap();
                authority["requirements"] = json!({"limit":{"requirement":c.qualified("bound.v1"),"arguments":{"targets":[path["target"]],"operations":ops}}});
            }
            "onward" => {
                state.invocations.push(json!({"id":"parent","target":path["consumer"],"caller":path["consumer"],"conduit":grant,"state":"in-progress","filters":[]}));
                let req=serde_json::from_value(json!({"kind":"invoke","evidence":{"time":placement_evidence().time,"ids":placement_evidence().ids},"request":{"identity":{"kind":"object","id":path["consumer"]},"serving":"parent","tool":"access.close.v1","arguments":args}})).unwrap();
                let t = step(&state, req, &c).unwrap();
                rule(&t, "refused", "ACC-024");
                continue;
            }
            _ => unreachable!(),
        }
        let t = call(&state, &c, 9, "access.close.v1", args.clone());
        if mode == "full" {
            assert_eq!(t.reply["isError"], false, "{}", t.reply);
        } else {
            rule(
                &t,
                "refused",
                if mode == "partial" {
                    "ACC-029"
                } else {
                    "ACC-024"
                },
            );
            assert_eq!(state.objects, t.state.objects);
        }
    }
}

#[test]
fn placement_one_restart_for_call_and_read_in_either_order() {
    let c = context();
    let base = placement_fixture(&c).state;
    let e = placement_evidence();
    for call_first in [true, false] {
        for mode in [
            "closed",
            "veto",
            "missing",
            "retired",
            "read-failed",
            "sent",
        ] {
            let mut t = Transition::empty(base.clone());
            let mut a = Allocation {
                evidence: &e,
                cursor: 0,
            };
            let i = t.state.invocations.len() - 1;
            let mut parent = t.state.invocations[i].clone();
            let provider = parent["object"].clone();
            let root = parent["sender"].clone();
            let machine = access::id(&named_mut(&mut t.state, "worker")["machine"]).clone();
            let s = &mut t.state.invocations[i];
            s["state"] = json!("succeeded");
            s["setup"]["parts"] = json!([{"name":"run","outcome":"succeeded"}]);
            s["secret_provider_run"] = json!("restart-needed");
            past_launch(s, machine.clone());
            if mode == "read-failed" {
                s["setup"]["item"]["item"]["environment"] = json!({"TEST_KEY":"/key"});
                named_mut(&mut t.state, "worker")["config"] =
                    json!({"key":{"kind":"Resource","id":"no-secret-path"}});
            }
            named_mut(&mut t.state, "worker")["state"] = json!("ready");
            if mode == "closed" {
                t.state.objects.retain(|p| p["local_name"] != "local");
            } else {
                let grant = t
                    .state
                    .objects
                    .iter_mut()
                    .find(|p| p["local_name"] == "local")
                    .unwrap();
                grant["id"] = json!("current-grant");
                grant["revision"] = json!("current-revision");
            }
            if mode == "retired" {
                named_mut(&mut t.state, "root")["state"] = json!("retired");
            }
            crate::instances::reserve(&mut t, &mut a, &c, i, machine.as_str().unwrap()).unwrap();
            crate::instances::boot(&mut t, &mut a, &c).unwrap();
            if mode == "missing" {
                t.state.invocations[i]["placement"]
                    .as_object_mut()
                    .unwrap()
                    .remove("conduit");
            }
            parent["id"] = json!("read-parent");
            let mut call = parent.clone();
            call["id"] = json!("call-parent");
            call["provider_call"] = json!({"target":provider,"subject":provider,"operation":c.qualified("inspect-instance.v1")});
            let read = json!({"id":"read","sender":provider,"target":provider,"caller":root,"state":"in-progress","operation":c.qualified("get-secret.v1"),"serving":"read-parent","secret_read":{"phase":"deciding","run":"read-parent"}});
            t.state.invocations.extend([parent, call, read]);
            let intent =
                json!({"provider":provider,"operation":c.qualified("inspect-instance.v1")});
            for is_call in [call_first, !call_first] {
                assert!(
                    secrets::restart_if_needed(
                        &mut t,
                        &mut a,
                        &c,
                        if is_call { i + 2 } else { i + 3 },
                        is_call.then_some(&intent)
                    )
                    .unwrap(),
                    "{mode}"
                );
            }
            assert_eq!(placements(&t).len(), 1, "{mode}");
            if matches!(mode, "veto" | "sent" | "read-failed") {
                let decision = placements(&t)[0];
                assert_eq!(decision["conduit"], "current-grant");
                assert_eq!(decision["conduitRevision"], "current-revision");
                assert_eq!(decision["setup"], "setup");
                assert!(decision.get("serving").is_none());
            }
            assert_eq!(
                t.external_intents.len(),
                usize::from(matches!(mode, "veto" | "sent")),
                "{mode}"
            );
            let r = i + 4;
            if matches!(mode, "veto" | "sent") {
                let restart = t.state.invocations[r]["id"].clone();
                assert_eq!(
                    t.state.invocations[i + 2]["provider_wait"]["restart"],
                    restart
                );
                assert_eq!(
                    t.state.invocations[i + 3]["secret_read"]["restart"],
                    restart
                );
                t.external_intents.clear();
                if mode == "veto" {
                    t.state.objects.retain(|p| p["local_name"] != "local");
                    assert!(placement::stale(&mut t, &mut a, &c, r).unwrap());
                } else {
                    assert!(placement::current(
                        &t.state,
                        &restart,
                        &provider,
                        &placements(&t)[0]["placement"]
                    ));
                    secrets::restart_ended(&mut t, &mut a, &c, r, "succeeded").unwrap();
                    assert_eq!(t.external_intents, vec![intent.clone()]);
                    assert_eq!(t.state.invocations[i]["secret_provider_launch"], restart);
                    continue;
                }
            }
            assert!(t.external_intents.is_empty());
            assert_ne!(t.state.invocations[r]["state"], "in-progress");
            assert_ne!(t.state.invocations[i + 2]["state"], "in-progress");
            assert_ne!(t.state.invocations[i + 3]["state"], "in-progress");
            if mode != "missing" {
                assert_eq!(t.state.invocations[i]["secret_provider_run"], "ended");
            }
            assert_eq!(t.state.invocations[r]["provider_restart"]["spent"], true);
            assert_eq!(
                t.state
                    .invocations
                    .iter()
                    .filter(|v| v["provider_restart"]["spent"] == true)
                    .count(),
                1
            );
            if mode == "read-failed" {
                assert!(
                    t.records
                        .iter()
                        .any(|r| r["data"]["operation"] == c.qualified("get-secret.v1")
                            && r["data"]["ruleId"] == "ACC-001")
                );
            }
        }
    }
}

#[test]
fn placement_continues_with_a_different_client_of_the_same_interface() {
    let c = context();
    let mut s = start(&c).state;
    let first = json!({"name":"first","id":"00000000-0000-4000-a014-800000000001"});
    let next = json!({"name":"second","id":"00000000-0000-4000-a014-800000000002"});
    let root = named_mut(&mut s, "root");
    root["_clients"] = json!([first, next]);
    let id = root["id"].clone();
    let mut docs = placed_project();
    docs[5]["machine"] = json!("local");
    let invoke = |s: &State, client: &Value, n: usize, documents: &[Value]| {
        let request = json!({"kind":"invoke","key":"same-registration",
            "evidence":{"time":"2026-12-01T12:00:00Z",
                "ids":(0..90).map(|i|format!("00000000-0000-4000-a014-{n:06}{i:06}")).collect::<Vec<_>>(),
                "revisions":(0..32).map(|i|format!("r{i}")).collect::<Vec<_>>(),
                "suffixes":(0..12).map(|i|format!("d{i:04}")).collect::<Vec<_>>()},
            "request":{"identity":{"kind":"object","id":id,"client":client},
                "tool":"management.register.v1","arguments":{"documents":documents,"manifest":{"apiVersion":"github.com/shrav-k/conduit/v0","address":"example.org/test/machines"}}}});
        step(s, serde_json::from_value(request).unwrap(), &c).unwrap()
    };
    let granted = invoke(&s, &first, 1, &docs);
    assert_eq!(granted.reply["isError"], false, "{}", granted.reply);
    assert_eq!(placements(&granted)[0]["client"], first);
    assert_eq!(
        placements(&granted)[0]["idempotencyKey"],
        "same-registration"
    );
    let repeated = invoke(&granted.state, &next, 2, &docs);
    assert_eq!(granted.reply, repeated.reply);
    assert!(placements(&repeated).is_empty());
    assert_eq!(repeated.records.last().unwrap()["data"]["client"], next);
    let g = s
        .objects
        .iter_mut()
        .find(|o| o["local_name"] == "local")
        .unwrap();
    g["operationLimits"] = json!({(c.qualified("register.v1")):{"when":"false"}});
    let denied = invoke(&s, &next, 3, &docs);
    rule(&denied, "unavailable", "ACC-014");
    assert_eq!(placements(&denied)[0]["client"], next);
    assert_eq!(
        placements(&denied)[0]["idempotencyKey"],
        "same-registration"
    );
    assert!(denied.reply.to_string().contains("required evaluator"));
    assert_eq!(denied.state.objects, s.objects);
}
