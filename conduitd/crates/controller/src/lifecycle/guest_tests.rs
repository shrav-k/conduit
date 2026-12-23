// Typed transition double only. No admission event or fake store.
use super::{completion_fixture::Completion, *};
use crate::{
    explain::tests::{evidence, fixture, transition},
    instances::Key,
    placement,
};

struct AdmittedGuest {
    machine: &'static str,
    pin: &'static str,
    provider: &'static str,
    isolation: &'static str,
}

fn guest_fixture() -> (Transition, Context, AdmittedGuest) {
    let guest = AdmittedGuest {
        machine: "guest",
        pin: "trial-runtime",
        provider: "provider",
        isolation: "container",
    };
    let (mut s, mut c) = fixture();
    let contracts = &mut c.core_environment.scopes.get_mut("core").unwrap().contracts;
    contracts.get_mut("type.v1").unwrap()["spec"]["records"] =
        json!({"inputs":true,"outputs":true});
    for name in [
        "start-instance.v1",
        "inspect-instance.v1",
        "stop-instance.v1",
    ] {
        contracts.insert(name.into(),json!({"kind":"Operation","metadata":{"name":name},"spec":{"inputSchema":{"type":"object"},"outputSchema":{"type":"object"}}}));
    }
    let held = json!({"scope":"core","contexts":{},"environment":c.core_environment,
        "indexes":{"core":{"guest.v1":{"kind":"Type","spec":{"family":"Machine","kind":"container-host","isolation":"container"}}}}});
    s.objects[1]["machine"] = json!({"id":guest.machine});
    s.objects[1]["owner"] = json!("owners");
    s.objects[1]["revision"] = json!("workload-revision");
    s.objects[1]["resolved_implementations"] =
        json!({c.qualified("retire-hook.v1"):{"item":{"command":["demo"]}}});
    s.objects.extend([
        json!({"kind":"Pool","name":"core","id":"core","from":c.qualified("core"),"state":"ready"}),
        json!({"kind":"Machine","name":"host","id":"host","state":"ready","first_start":true}),
        json!({"kind":"Machine","name":"guest","type":c.qualified("guest.v1"),"held":held,"id":guest.machine,"host":"host","state":"ready","platform":"linux/arm64"}),
        json!({"kind":"Resource","name":"provider","id":guest.provider,"state":"ready","owner":"core","config":{},"revision":"provider-revision","type":c.qualified("type.v1"),"schema_environment":c.core_environment,"contract_scope":"core","resolved_implementations":{c.qualified("start-instance.v1"):{"selection":"test#private"}}}),
        json!({"kind":"Conduit","id":"grant","name":"placement","revision":"one","open":true,"state":"ready","protocol":"mcp","consumer":"root","target":guest.machine,"operations":[c.qualified("set-up.v1")]}),
    ]);
    s.invocations.push(json!({"id":"setup","state":"in-progress","attempt":1,"operation":c.qualified("set-up.v1"),"sender":"root","caller":"root","target":"management","object":"agent",
        "setup":{"phase":"work","run_phase":"run","cursor":0,"parts":[],"item":{"selection":"test#agent","item":{"command":["demo"]}}}}));
    let mut t = transition(s);
    let mut a = Allocation {
        evidence: &evidence(),
        cursor: 0,
    };
    assert!(placement::start(&mut t, &mut a, &c, 0).unwrap());
    (t, c, guest)
}

#[test]
fn guest_without_a_pin_is_refused_before_allocation() {
    let (mut t, c, _) = guest_fixture();
    let mut a = Allocation {
        evidence: &next_evidence(&t),
        cursor: 0,
    };
    let before = json!(t.state.instances);
    let m = access::object_by_id(&t.state, &json!("guest")).unwrap();
    assert_eq!(
        crate::machines::execution_provider(&t.state, m, &c)
            .unwrap_err()
            .0,
        "MCH-009"
    );
    let refusal = emit(&mut t, &mut a, &c, 0, "start-instance.v1", json!({}), None).unwrap_err();
    assert!(refusal.contains("MCH-009") && refusal.contains("MCH-026"));
    assert_eq!(json!(t.state.instances), before);
    assert_eq!(a.cursor, 0);
    assert!(t.external_intents.is_empty());
}

#[test]
fn guest_reservation_takes_the_core_provider_pin_and_guest_isolation() {
    let (t, _, k) = admitted_guest();
    assert_eq!(
        instances::by_id(&t.state, &json!(k.instance)).unwrap().key,
        k
    );
}

fn admitted_guest() -> (Transition, Context, Key) {
    let (mut t, c, guest) = guest_fixture();
    let mut a = Allocation {
        evidence: &next_evidence(&t),
        cursor: 0,
    };
    crate::machines::admit_fixture(&mut t.state, guest.machine, guest.pin);
    assert_eq!(
        crate::machines::guest_isolation(
            access::object_by_id(&t.state, &json!(guest.machine)).unwrap(),
            &c.core_package
        ),
        Some(guest.isolation)
    );
    emit(&mut t, &mut a, &c, 0, "start-instance.v1", json!({}), None).unwrap();
    let k: Key =
        serde_json::from_value(t.external_intents.pop().unwrap()["instanceKey"].take()).unwrap();
    assert_eq!(k.runtime.as_deref(), Some(guest.pin));
    assert_eq!(k.machine, guest.machine);
    assert_eq!(k.provider, guest.provider);
    assert_eq!(instances::may_spawn(&t.state, &k, "setup"), Ok(()));
    (t, c, k)
}

fn next_evidence(t: &Transition) -> Evidence {
    let mut e = evidence();
    e.ids
        .extend((50..100).map(|n| format!("00000000-0000-4000-8046-a0000000{n:04}")));
    e.ids.retain(|id| !t.state.allocated_ids.contains(id));
    e
}

fn pending_start(t: &mut Transition, c: &Context, k: &Key) {
    assert_eq!(
        t.state.invocations[0]["provider_call"]["operation"],
        c.qualified("start-instance.v1")
    );
    assert_eq!(
        t.state.invocations[0]["provider_call"]["instance"],
        k.instance
    );
    t.state.invocations[0]["provider_call"]["arguments"] = json!({"archive":{"digest":"digest","urls":["private-route"],"size":7},"identity":{"marker":"private"},"secrets":{"marker":"private"}});
}

fn ready(t: &mut Transition, c: &Context, k: &Key) {
    let op = t.state.invocations[0]["provider_call"]["operation"]
        .as_str()
        .unwrap()
        .to_owned();
    report(
        t,
        &next_evidence(t),
        "setup",
        Report::ProviderCallReady {
            operation: op,
            placement: json!(k.placement),
        },
        c,
    )
    .unwrap();
}

#[test]
fn placement_close_after_identity_withholds_provider_start_but_keeps_the_provider() {
    let (mut t, c, k) = admitted_guest();
    pending_start(&mut t, &c, &k);
    t.state
        .objects
        .iter_mut()
        .find(|o| o["id"] == "grant")
        .unwrap()["open"] = json!(false);
    assert_eq!(
        instances::may_spawn(&t.state, &k, "setup"),
        Err(instances::LaunchBlock::Placement)
    );
    ready(&mut t, &c, &k);
    assert_eq!(t.reply["placementLost"], true);
    let e = next_evidence(&t);
    report(
        &mut t,
        &e,
        "setup",
        Report::PlacementLost {
            placement: json!(k.placement),
            cause: Some(instances::LaunchBlock::Placement),
        },
        &c,
    )
    .unwrap();
    assert!(t.records.iter().any(|r| r["type"] == "access-decision"
        && r["data"]["permitted"] == true
        && r["data"]["placement"] == k.placement));
    assert!(t.records.iter().any(|r| r["type"] == "request-ended"
        && r["data"]["ruleId"] == "CON-036"
        && r["data"]["dispatched"] == false
        && r["data"]["placement"] == k.placement));
    assert!(!t.records.iter().any(|r| r["type"] == "provider-call"));
    assert_eq!(
        access::object(&t.state, &json!(k.provider)).unwrap()["state"],
        "ready"
    );
}

#[test]
fn runtime_provider_cancelled_setup_sends_nothing_and_starts_no_bridge() {
    let (mut t, c, k) = admitted_guest();
    pending_start(&mut t, &c, &k);
    let e = next_evidence(&t);
    cancel(
        &mut t,
        &mut Allocation {
            evidence: &e,
            cursor: 0,
        },
        &c,
        0,
    )
    .unwrap();
    ready(&mut t, &c, &k);
    assert_eq!(t.reply["ignored"], true);
    assert!(instances::may_spawn(&t.state, &k, "setup").is_err());
    assert!(!t.records.iter().any(|r| r["type"] == "provider-call"));
    assert!(
        !t.external_intents
            .iter()
            .any(|v| v["kind"] == "provider-call")
    );
}

#[test]
fn graceful_stop_delivers_cut_retirement_to_runtime_provider() {
    let (mut t, c, k) = admitted_guest();
    let mut a = Allocation {
        evidence: &next_evidence(&t),
        cursor: 0,
    };
    instances::observe(
        &mut t,
        &mut a,
        &c,
        &k,
        Observation::Running { provider_id: None },
    )
    .unwrap();
    t.state.invocations[0]["state"] = json!("succeeded");
    t.state.invocations.push(json!({"id":"retire","state":"in-progress","attempt":1,"operation":c.qualified("retire.v1"),"sender":"root","caller":"root","target":"management","object":"agent","contract":{"spec":{"effect":"retire"}},"retirement":{"phase":"hook","unregister":false,"parts":[]}}));
    for grace in [false, true] {
        let e = next_evidence(&t);
        crate::stop::ask(&mut t, &e, Some("token".into()), grace, &c).unwrap();
    }
    assert_eq!(t.reply["stopped"], true);
    assert_eq!(t.state.invocations[1]["state"], "unknown");
    let stops: Vec<_> = t
        .external_intents
        .iter()
        .filter(|i| i["operation"] == c.qualified("stop-instance.v1"))
        .collect();
    assert_eq!(stops.len(), 1);
    assert_eq!(stops[0]["instanceKey"], json!(k));
    let records: Vec<_> = t
        .records
        .iter()
        .filter(|r| r["type"] == "provider-call" && r["data"]["invocation"] == "retire")
        .collect();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0]["data"]["phase"], "made");
    assert_eq!(records[1]["data"]["phase"], "ended");
    assert_eq!(records[1]["data"]["outcome"], "unknown");
    let before = json!(t.state);
    let e = next_evidence(&t);
    report(
        &mut t,
        &e,
        "retire",
        Report::StopInstance {
            instance: k.instance,
            object: k.object,
            machine: k.machine,
            outcome: "succeeded".into(),
        },
        &c,
    )
    .unwrap();
    assert!(json!(t.state) == before);
}

fn finish(t: &mut Transition, c: &Context, k: &Key, input: Completion) {
    let mut a = Allocation {
        evidence: &next_evidence(t),
        cursor: 0,
    };
    provider_completion(
        t,
        &mut a,
        c,
        0,
        k,
        Report::ProviderReply {
            record: input.record,
            observation: input.observation,
            bridge: None,
        },
    )
    .unwrap();
}

#[test]
fn runtime_provider_inspection_failure_keeps_its_outcome_without_inventing_a_state() {
    for (name, outcome, observation, rejected, autonomous) in [
        ("inspect", "unknown", None, false, false),
        ("inspect", "failed", None, false, false),
        ("inspect", "failed", None, true, false),
        ("inspect", "succeeded", Some("unknown"), false, false),
        ("start", "failed", None, true, false),
        ("start", "succeeded", Some("running"), false, false),
        ("stop", "failed", None, true, false),
        ("stop", "failed", None, false, true),
        ("stop", "failed", None, true, true),
    ] {
        let (mut t, c, k) = admitted_guest();
        let operation = format!("{name}-instance.v1");
        if name == "inspect" {
            t.state.invocations[0]["setup"]["run_phase"] = json!("inspect-instance");
        }
        let mut a = Allocation {
            evidence: &next_evidence(&t),
            cursor: 0,
        };
        if name == "start" {
            pending_start(&mut t, &c, &k);
        } else {
            instances::observe(
                &mut t,
                &mut a,
                &c,
                &k,
                Observation::Running { provider_id: None },
            )
            .unwrap();
            if autonomous {
                t.state.invocations[0]["provider_restart"] = json!({"phase":"stop"});
            }
            emit(&mut t, &mut a, &c, 0, &operation, json!({}), None).unwrap();
            let intent = t.external_intents.pop().unwrap();
            assert_eq!(intent["instanceKey"], json!(k));
            assert_eq!(intent["provider"], k.provider);
            assert_eq!(intent["revision"], "provider-revision");
        }
        ready(&mut t, &c, &k);
        assert_eq!(t.reply["accepted"], true);
        if autonomous {
            let mut a = Allocation {
                evidence: &next_evidence(&t),
                cursor: 0,
            };
            instances::observe(&mut t, &mut a, &c, &k, Observation::end(Cause::LeaseEnded))
                .unwrap();
        }
        let mut record = json!({"type":"provider-call","subject":k.object,"data":{"operation":c.qualified(&operation),"instance":k.instance,"machine":k.machine,"provider":k.provider,"attempt":k.placement,"outcome":outcome}});
        if rejected {
            record["data"]["extensionRevision"] = json!("v0");
        }
        if observation.is_none() {
            record["data"]["reason"] = json!("local reason");
        }
        let outputs=observation.map(|state|if name=="start"{
            json!({"instance":k.instance,"state":state,"existing":false,"url":"https://127.0.0.1:8123/mcp"})
        }else{json!({"instance":k.instance,"state":state,"source":k.provider})});
        let input = Completion::from_role(record, outputs.clone()).unwrap();
        let before = instances::project(
            &t.state,
            instances::latest(&t.state, &json!(k.object)).unwrap(),
        );
        finish(
            &mut t,
            &c,
            &k,
            serde_json::from_value(json!(input)).unwrap(),
        );
        let calls: Vec<_> = t
            .records
            .iter()
            .filter(|r| r["type"] == "provider-call")
            .collect();
        assert_eq!(calls.len(), 2);
        assert!(calls.iter().all(|r| r["subject"] == k.object
            && r["epoch"] == k.epoch
            && r["data"]["operation"] == c.qualified(&operation)));
        let made = &calls[0]["data"];
        let ended = &calls[1]["data"];
        assert_eq!(made["phase"], "made");
        assert!(made.get("extensionRevision").is_none());
        assert_eq!(ended["phase"], "ended");
        assert_eq!(ended["outcome"], outcome);
        assert_eq!(
            ended.get("extensionRevision"),
            rejected.then_some(&json!("v0"))
        );
        assert_eq!(ended["outputs"], outputs.unwrap_or_else(|| json!({})));
        if observation.is_none() {
            assert_eq!(ended["reason"], "local reason");
            if name == "start" {
                assert_eq!(
                    instances::latest(&t.state, &json!(k.object)).unwrap().phase,
                    Phase::Ended
                );
                continue;
            }
            assert_eq!(
                instances::project(
                    &t.state,
                    instances::latest(&t.state, &json!(k.object)).unwrap()
                ),
                before
            );
        }
        if name == "start" {
            assert_eq!(made["inputs"], json!({"archive":{"digest":"digest"}}));
        }
        if autonomous {
            assert_eq!(before["endCause"], "lease-ended");
            for data in [made, ended] {
                assert!(data.get("invocation").is_none() && data.get("caller").is_none());
            }
        }
        assert!(t.external_intents.is_empty());
    }
}

#[test]
fn runtime_change_loses_each_live_guest_instance_once() {
    let (mut t, c, k) = admitted_guest();
    let a = &mut Allocation {
        evidence: &next_evidence(&t),
        cursor: 0,
    };
    assert!(instances::runtime_changed(&mut t, a, &c, &k, Some("replacement")).unwrap());
    let n = t.records.len();
    assert!(!instances::runtime_changed(&mut t, a, &c, &k, Some("replacement")).unwrap());
    assert_eq!(t.records.len(), n);
    let r = instances::by_id(&t.state, &json!(k.instance)).unwrap();
    assert_eq!(r.phase, Phase::Lost);
    assert!(serde_json::to_value(r).unwrap()["end"].is_null());
    assert_eq!(
        crate::machines::admitted_runtime(&t.state, &k.machine),
        None
    );
    instances::boot(&mut t, a, &c).unwrap();
    assert!(instances::pending(&t.state).is_empty());
}
#[test]
fn runtime_and_revision_are_checked_again_at_the_claim() {
    for change_pin in [true, false] {
        let (mut t, c, k) = admitted_guest();
        if change_pin {
            crate::machines::admit_fixture(&mut t.state, &k.machine, "changed");
            assert_eq!(
                instances::may_spawn(&t.state, &k, "setup"),
                Err(instances::LaunchBlock::Machine)
            );
        } else {
            t.state
                .objects
                .iter_mut()
                .find(|o| o["id"] == k.provider)
                .unwrap()["revision"] = json!("new");
        }
        ready(&mut t, &c, &k);
        assert_eq!(t.reply["stale"], true);
        assert!(!t.records.iter().any(|r| r["type"] == "provider-call"));
    }
}
#[test]
fn provider_runtime_cause_never_loses_an_instance() {
    let (mut t, c, k) = admitted_guest();
    ready(&mut t, &c, &k);
    let record = json!({"type":"provider-call","subject":k.object,"data":{"operation":c.qualified("start-instance.v1"),"instance":k.instance,"machine":k.machine,"provider":k.provider,"attempt":k.placement,"outcome":"failed","reason":"runtime"}});
    finish(&mut t, &c, &k, Completion::from_role(record, None).unwrap());
    let row = instances::by_id(&t.state, &json!(k.instance)).unwrap();
    assert_eq!(row.phase, Phase::Ended);
    assert_eq!(
        serde_json::to_value(row).unwrap()["end"]["endCause"],
        "start-failed"
    );
}
#[test]
fn owed_stop_keeps_stopping_and_blocks_a_new_start() {
    let (mut t, c, k) = admitted_guest();
    let a = &mut Allocation {
        evidence: &next_evidence(&t),
        cursor: 0,
    };
    instances::observe(
        &mut t,
        a,
        &c,
        &k,
        Observation::Running { provider_id: None },
    )
    .unwrap();
    instances::stopping(&mut t, a, &c, &k).unwrap();
    emit(&mut t, a, &c, 0, "stop-instance.v1", json!({}), None).unwrap();
    ready(&mut t, &c, &k);
    let record = json!({"type":"provider-call","subject":k.object,"data":{"operation":c.qualified("stop-instance.v1"),"instance":k.instance,"machine":k.machine,"provider":k.provider,"attempt":k.placement,"outcome":"unknown"}});
    finish(
        &mut t,
        &c,
        &k,
        Completion::from_role(record, Some(json!({"instance":k.instance,"state":"owed"}))).unwrap(),
    );
    let r = instances::by_id(&t.state, &json!(k.instance)).unwrap();
    assert_eq!(r.phase, Phase::Stopping);
    assert!(r.owed);
    let mut restored = transition(serde_json::from_value(json!(t.state)).unwrap());
    let a = &mut Allocation {
        evidence: &next_evidence(&restored),
        cursor: 0,
    };
    instances::boot(&mut restored, a, &c).unwrap();
    assert!(
        instances::by_id(&restored.state, &json!(k.instance))
            .unwrap()
            .owed
    );
    assert!(
        instances::reserve(&mut restored, a, &c, 0, &k.provider)
            .unwrap_err()
            .contains("INST-004")
    );
    // Before placement or any reads, the public start path also refuses.
    let mut retry = transition(restored.state.clone());
    let a_retry = &mut Allocation {
        evidence: &next_evidence(&retry),
        cursor: 0,
    };
    crate::secrets::prepare_run(&mut retry, a_retry, &c, 0).unwrap();
    assert!(retry.external_intents.is_empty());
    assert_eq!(
        retry.state.invocations[0]["setup"]["parts"][0]["diagnostics"][0]["ruleId"],
        "INST-001"
    );
    instances::observe(
        &mut restored,
        a,
        &c,
        &k,
        Observation::end(instances::Cause::Retired),
    )
    .unwrap();
    assert!(
        !instances::by_id(&restored.state, &json!(k.instance))
            .unwrap()
            .owed
    );
    assert!(instances::may_spawn(&t.state, &k, "setup").is_err());
}

#[test]
fn inspection_without_state_cannot_succeed() {
    for (outcome, rejected, rule) in [
        ("succeeded", false, "IFC-055"),
        ("unknown", true, "IFC-008"),
    ] {
        let (mut t, c, k) = admitted_guest();
        let a = &mut Allocation {
            evidence: &next_evidence(&t),
            cursor: 0,
        };
        emit(&mut t, a, &c, 0, "inspect-instance.v1", json!({}), None).unwrap();
        ready(&mut t, &c, &k);
        let mut record = json!({"type":"provider-call","subject":k.object,"data":{"operation":c.qualified("inspect-instance.v1"),"instance":k.instance,"machine":k.machine,"provider":k.provider,"attempt":k.placement,"outcome":outcome}});
        if rejected {
            record["data"]["extensionRevision"] = json!("v0");
        }
        assert!(
            provider_completion(
                &mut t,
                a,
                &c,
                0,
                &k,
                Report::ProviderReply {
                    record,
                    observation: None,
                    bridge: None
                }
            )
            .is_err_and(|e| e.contains(rule))
        );
    }
}

#[test]
fn machine_provider_retirement_blocked_by_live_instances() {
    let (t, _, k) = admitted_guest();
    let provider = access::object_by_id(&t.state, &json!(k.provider)).unwrap();
    assert_eq!(
        crate::retirement::preflight(&t.state, provider, false),
        Some(("conflict", "PRV-013"))
    );
}

#[test]
fn guest_requires_admission_and_exactly_one_owner_provider() {
    let (mut t, c, k) = admitted_guest();
    let select = |s: &crate::State| {
        crate::machines::execution_provider(
            s,
            access::object_by_id(s, &json!(k.machine)).unwrap(),
            &c,
        )
    };
    let provider = access::object_by_id(&t.state, &json!(k.provider))
        .unwrap()
        .clone();
    let mut duplicate = provider.clone();
    duplicate["id"] = json!("second");
    t.state.objects.push(duplicate);
    assert_eq!(select(&t.state).unwrap_err().0, "PRV-013");
    t.state.objects.pop();
    t.state
        .objects
        .iter_mut()
        .find(|v| v["id"] == k.provider)
        .unwrap()["owner"] = json!("other");
    assert_eq!(select(&t.state).unwrap_err().0, "PRV-013");
    crate::machines::revoke_runtime(&mut t.state, &k.machine);
    assert_eq!(select(&t.state).unwrap_err().0, "MCH-009");
}

#[test]
fn provider_reply_cannot_settle_a_different_attempt() {
    let (mut t, c, k) = admitted_guest();
    ready(&mut t, &c, &k);
    let before = t.state.invocations[0].clone();
    let record = json!({"type":"provider-call","subject":k.object,"data":{"operation":c.qualified("start-instance.v1"),"instance":k.instance,"machine":k.machine,"provider":k.provider,"attempt":"old","outcome":"failed"}});
    finish(&mut t, &c, &k, Completion::from_role(record, None).unwrap());
    assert_eq!(t.reply["ignored"], true);
    assert_eq!(t.state.invocations[0], before);
    assert_eq!(
        instances::by_id(&t.state, &json!(k.instance))
            .unwrap()
            .phase,
        Phase::Starting
    );
}

#[test]
fn guest_teardown_remains_owed_until_group_absence() {
    let (mut t, c, k) = admitted_guest();
    let a = &mut Allocation {
        evidence: &next_evidence(&t),
        cursor: 0,
    };
    assert!(instances::teardown(&mut t, a, &c, &k, false).unwrap());
    let r = instances::by_id(&t.state, &json!(k.instance)).unwrap();
    assert_eq!(r.phase, Phase::Unknown);
    assert!(r.owed);
    assert!(instances::teardown(&mut t, a, &c, &k, true).unwrap());
    assert!(!instances::by_id(&t.state, &json!(k.instance)).unwrap().owed);
    assert!(!instances::teardown(&mut t, a, &c, &k, false).unwrap());
}

fn verify_cut_facts(
    cause: &str,
    flag: &str,
    code: Option<Value>,
    signal: Value,
    expected: Option<Value>,
) {
    let (mut t, c, k) = admitted_guest();
    let e = next_evidence(&t);
    let a = &mut Allocation {
        evidence: &e,
        cursor: 0,
    };
    instances::observe(
        &mut t,
        a,
        &c,
        &k,
        Observation::Running { provider_id: None },
    )
    .unwrap();
    emit(&mut t, a, &c, 0, "inspect-instance.v1", json!({}), None).unwrap();
    ready(&mut t, &c, &k);
    let record = json!({"type":"provider-call","subject":k.object,"data":{"operation":c.qualified("inspect-instance.v1"),"instance":k.instance,"machine":k.machine,"provider":k.provider,"attempt":k.placement,"outcome":"succeeded"}});
    let mut o = json!({"instance":k.instance,"state":"stopped","source":k.provider,"observedAt":"2026-12-12T00:01:00Z","signal":signal,(flag):true});
    if let Some(code) = code {
        assert!(crate::schemas::standalone_valid(&json!({"type":"integer"}), &code).unwrap());
        o["exitCode"] = code;
    }
    let e = next_evidence(&t);
    let a = &mut Allocation {
        evidence: &e,
        cursor: 0,
    };
    provider_completion(
        &mut t,
        a,
        &c,
        0,
        &k,
        Report::ProviderReply {
            record,
            observation: Some(o),
            bridge: None,
        },
    )
    .unwrap()
    .unwrap();
    let state = serde_json::from_slice(&serde_json::to_vec(&t.state).unwrap()).unwrap();
    instances::validate(&state).unwrap();
    let row = instances::by_id(&state, &json!(k.instance)).unwrap();
    let view = instances::project(&state, row);
    let data = &state
        .records
        .iter()
        .find(|r| r["data"]["endCause"] == cause)
        .unwrap()["data"];
    for surface in [&view, data] {
        assert_eq!(surface["endCause"], cause);
        assert_eq!(surface.get("exitCode"), expected.as_ref(), "INST-014");
        assert_eq!(surface["signal"], signal, "INST-014");
    }
}
#[test]
fn verify_cut_oom() {
    verify_cut_facts(
        "out-of-memory",
        "outOfMemory",
        Some(json!(137)),
        json!(9),
        Some(json!(137)),
    )
}
#[test]
fn verify_cut_expiry() {
    verify_cut_facts(
        "expired",
        "expired",
        Some(json!(137)),
        json!(9),
        Some(json!(137)),
    )
}

#[test]
fn inspection_preserves_schema_integers_and_omission() {
    for (code, expected) in [
        (None, None),
        (Some(json!(0)), Some(json!(0))),
        (Some(json!(0.0)), Some(json!(0))),
        (Some(json!(2147483648_i64)), Some(json!(2147483648_i64))),
        (Some(json!(u64::MAX)), Some(json!(u64::MAX))),
        (Some(json!(-2147483649_i64)), Some(json!(-2147483649_i64))),
        (Some(json!(1e30)), Some(json!(1e30))),
    ] {
        verify_cut_facts("out-of-memory", "outOfMemory", code, json!(9), expected);
    }
    verify_cut_facts("expired", "expired", None, json!(2147483648_i64), None);
}

#[test]
fn verify_cut_implicit_host_boot() {
    for explicit in [true, false] {
        let (mut t, c, guest) = guest_fixture();
        let mut a = Allocation {
            evidence: &next_evidence(&t),
            cursor: 0,
        };
        if !explicit {
            t.state
                .objects
                .iter_mut()
                .find(|o| o["id"] == guest.machine)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove("host");
        }
        crate::machines::admit_fixture(&mut t.state, guest.machine, guest.pin);
        emit(&mut t, &mut a, &c, 0, "start-instance.v1", json!({}), None).unwrap();
        let k: Key =
            serde_json::from_value(t.external_intents.pop().unwrap()["instanceKey"].take())
                .unwrap();
        assert_eq!(k.provider, guest.provider);
        instances::observe(
            &mut t,
            &mut a,
            &c,
            &k,
            Observation::Running { provider_id: None },
        )
        .unwrap();
        instances::boot(&mut t, &mut a, &c).unwrap();
        let view = instances::project(
            &t.state,
            instances::by_id(&t.state, &json!(k.instance)).unwrap(),
        );
        assert_eq!(
            view["endCause"], "controller-restarted",
            "MCH-019 explicit host={explicit} phase={}",
            view["state"]
        );
    }
}
fn verify_cut_disconnected_operation(op: &str) {
    let (mut t, c, k) = admitted_guest();
    let mut a = Allocation {
        evidence: &next_evidence(&t),
        cursor: 0,
    };
    instances::observe(
        &mut t,
        &mut a,
        &c,
        &k,
        Observation::Running { provider_id: None },
    )
    .unwrap();
    if op == "stop-instance.v1" {
        t.state.invocations[0]["retirement"] =
            json!({"phase":"stop","unregister":false,"parts":[]});
        instances::stopping(&mut t, &mut a, &c, &k).unwrap();
    } else {
        t.state.invocations[0]["setup"]["run_phase"] = json!("inspect-instance");
    }
    emit(&mut t, &mut a, &c, 0, op, json!({}), None).unwrap();
    t.state
        .objects
        .iter_mut()
        .find(|o| o["id"] == k.machine)
        .unwrap()["status"] = json!({"disconnected":true});
    assert!(crate::machines::unready(&t.state, &t.state.objects[1]).is_some());
    ready(&mut t, &c, &k);
    assert_ne!(
        t.reply["accepted"], true,
        "MCH-011 accepted {op} after disconnect"
    );
    assert_eq!(t.reply["ruleId"], "MCH-011");
    let e = next_evidence(&t);
    report(
        &mut t,
        &e,
        "setup",
        Report::ProviderCallUnavailable {
            operation: c.qualified(op),
        },
        &c,
    )
    .unwrap();
    assert!(t.records.iter().any(|r| r["type"] == "provider-call"
        && r["data"]["reason"] == "unavailable"
        && r["data"]["ruleId"] == "MCH-011"));
    assert_eq!(
        instances::project(
            &t.state,
            instances::by_id(&t.state, &json!(k.instance)).unwrap()
        )["state"],
        "unknown"
    );
}
#[test]
fn verify_cut_disconnect_inspect() {
    verify_cut_disconnected_operation("inspect-instance.v1")
}
#[test]
fn verify_cut_disconnect_stop() {
    verify_cut_disconnected_operation("stop-instance.v1")
}

#[test]
fn verify_cut_unsupported() {
    let (mut t, c, k) = admitted_guest();
    pending_start(&mut t, &c, &k);
    ready(&mut t, &c, &k);
    assert_eq!(t.reply["accepted"], true);
    let record = json!({"type":"provider-call","subject":k.object,"data":{"operation":c.qualified("start-instance.v1"),"instance":k.instance,"machine":k.machine,"provider":k.provider,"attempt":k.placement,"outcome":"failed","reason":"Unsupported command (INST-003). Select a provider supporting commands on this Machine."}});
    let e = next_evidence(&t);
    report(
        &mut t,
        &e,
        "setup",
        Report::ProviderReply {
            record,
            observation: None,
            bridge: None,
        },
        &c,
    )
    .unwrap();
    let v = &t.state.invocations[0];
    assert_eq!(v["setup"]["parts"][0]["outcome"], "failed");
    assert_eq!(
        instances::project(
            &t.state,
            instances::by_id(&t.state, &json!(k.instance)).unwrap()
        )["endCause"],
        "start-failed"
    );
    let results = json!([
        v["setup"]["parts"],
        v["diagnostic"],
        t.reply,
        t.request_replies
    ]);
    let public = results.to_string();
    let reply = json!([t.reply, t.request_replies]).to_string();
    assert!(
        reply.contains("OPS-022") && reply.contains("INST-003"),
        "{reply}"
    );
    assert!(
        public.contains("INST-003") && public.contains("command") && public.contains(&k.provider),
        "missing rule, form, or provider in {public}"
    );
}

fn guest_reply(c: &Context, key: &Key, op: &str, outcome: &str, state: Option<&str>) -> Report {
    Report::ProviderReply {
        record: json!({"type":"provider-call","subject":key.object,"data":{"operation":c.qualified(op),"instance":key.instance,"machine":key.machine,"provider":key.provider,"attempt":key.placement,"outcome":outcome}}),
        observation: state.map(|state| json!({"instance":key.instance,"state":state})),
        bridge: None,
    }
}

fn guest_stop(lost: bool) -> (Transition, Context, Key) {
    let (mut t, c, k) = admitted_guest();
    let work = json!({"demo":{"item":{"command":["demo"]}}});
    t.state.objects[1]["resolved_implementations"] = work;
    ready(&mut t, &c, &k);
    let e = next_evidence(&t);
    report(
        &mut t,
        &e,
        "setup",
        guest_reply(&c, &k, "start-instance.v1", "succeeded", Some("running")),
        &c,
    )
    .unwrap();
    assert_eq!(t.state.invocations[0]["state"], "succeeded");
    let e = next_evidence(&t);
    let a = &mut Allocation {
        evidence: &e,
        cursor: 0,
    };
    if lost {
        instances::observe(
            &mut t,
            a,
            &c,
            &k,
            Observation::Gone {
                evidence: instances::Loss::MachineLost,
            },
        )
        .unwrap();
        assert!(t.external_intents.is_empty());
        t.state
            .objects
            .iter_mut()
            .find(|m| m["id"] == k.machine)
            .unwrap()["state"] = json!("retired");
    }
    t.state.invocations.push(json!({"id":"retire","state":"in-progress","attempt":1,"operation":c.qualified("retire.v1"),"sender":"root","caller":"root","target":"management","object":"agent","contract":{"spec":{"effect":"retire"}}}));
    let object = t.state.objects[1].clone();
    crate::retirement::execute(&mut t, a, &c, 1, &object).unwrap();
    assert_eq!(t.external_intents.len(), 1);
    assert_eq!(
        t.external_intents[0]["operation"],
        c.qualified("stop-instance.v1")
    );
    assert_eq!(t.external_intents[0]["instanceKey"], json!(k));
    let e = next_evidence(&t);
    report(
        &mut t,
        &e,
        "retire",
        Report::ProviderCallReady {
            operation: c.qualified("stop-instance.v1"),
            placement: Value::Null,
        },
        &c,
    )
    .unwrap();
    assert_eq!(t.reply["accepted"], true, "{}", t.reply);
    (t, c, k)
}

#[test]
fn declared_loss_keeps_the_guest_pin_and_the_final_row() {
    let (t, _, k) = guest_stop(true);
    let row = instances::by_id(&t.state, &json!(k.instance)).unwrap();
    assert_eq!(row.phase, Phase::Lost);
    assert!(row.end.is_none());
    assert!(row.retirement.is_none());
}

#[test]
fn verify_boot_debt() {
    let (mut t, c, k) = guest_stop(false);
    let e = next_evidence(&t);
    report(
        &mut t,
        &e,
        "retire",
        guest_reply(&c, &k, "stop-instance.v1", "unknown", Some("owed")),
        &c,
    )
    .unwrap();
    assert_eq!(t.state.invocations[1]["state"], "unknown");
    t.state = serde_json::from_value(json!(t.state)).unwrap();
    assert_eq!(
        json!(t.state.instances)["rows"][&k.instance]["builtInRole"],
        true
    );
    let e = next_evidence(&t);
    let a = &mut Allocation {
        evidence: &e,
        cursor: 0,
    };
    instances::boot(&mut t, a, &c).unwrap();
    let row = instances::by_id(&t.state, &json!(k.instance)).unwrap();
    assert_eq!(row.phase, Phase::Ended);
    assert_eq!(
        row.end.as_ref().unwrap().end_cause,
        Cause::ControllerRestarted
    );
    assert!(row.owed && row.blocks_start() && !row.restart);
    assert!(instances::pending(&t.state).is_empty());
    instances::validate(&t.state).unwrap();
}

fn exit_before_stop_reply(outcome: &str, state: Option<&str>) {
    let (mut t, c, k) = guest_stop(false);
    let e = next_evidence(&t);
    instances::observe(
        &mut t,
        &mut Allocation {
            evidence: &e,
            cursor: 0,
        },
        &c,
        &k,
        Observation::end(Cause::Exited),
    )
    .unwrap();
    let e = next_evidence(&t);
    if outcome == "lost" {
        requests::recover(&mut t, &e, &c).unwrap();
    } else {
        report(
            &mut t,
            &e,
            "retire",
            guest_reply(&c, &k, "stop-instance.v1", outcome, state),
            &c,
        )
        .unwrap();
        assert!(t.records.iter().any(|r| r["type"] == "provider-call"
            && r["data"]["operation"] == c.qualified("stop-instance.v1")
            && r["data"]["outcome"] == outcome));
    }
    assert_eq!(t.state.invocations[1]["state"], "succeeded");
    let row = instances::by_id(&t.state, &json!(k.instance)).unwrap();
    assert_eq!(row.end.as_ref().unwrap().end_cause, Cause::Exited);
    assert_eq!(row.owed, matches!(outcome, "unknown" | "lost"));
    assert_eq!(
        t.records
            .iter()
            .filter(|r| r["data"]["endCause"].is_string())
            .count(),
        1
    );
}

#[test]
fn verify_exit_failed() {
    exit_before_stop_reply("failed", None)
}
#[test]
fn verify_exit_owed() {
    exit_before_stop_reply("unknown", Some("owed"))
}
#[test]
fn verify_exit_lost() {
    exit_before_stop_reply("lost", None)
}
#[test]
fn exit_before_ordinary_reply() {
    exit_before_stop_reply("unknown", None);
    exit_before_stop_reply("succeeded", Some("stopped"));
}

#[test]
fn disconnected_unregister_and_reachable_sibling_are_allowed() {
    for unregister in [true, false] {
        let (mut t, c, k) = admitted_guest();
        let e = next_evidence(&t);
        let a = &mut Allocation {
            evidence: &e,
            cursor: 0,
        };
        t.state.invocations[0]["retirement"] =
            json!({"phase":"stop","unregister":unregister,"stopEpoch":k.epoch,"parts":[]});
        instances::stopping(&mut t, a, &c, &k).unwrap();
        emit(&mut t, a, &c, 0, "stop-instance.v1", json!({}), None).unwrap();
        if unregister {
            t.state
                .objects
                .iter_mut()
                .find(|m| m["id"] == k.machine)
                .unwrap()["status"] = json!({"disconnected":true});
        } else {
            t.state.objects.push(json!({"kind":"Machine","id":"other","state":"ready","status":{"disconnected":true}}));
        }
        ready(&mut t, &c, &k);
        assert_eq!(t.reply["accepted"], true);
    }
}

#[test]
fn unsupported_form_never_uses_child_prose() {
    let (_, _, k) = admitted_guest();
    for (_, form, safe) in UNSUPPORTED_FORMS {
        let diagnostic = unsupported(&json!(safe), &k).unwrap();
        assert!(
            diagnostic["message"]["text"]
                .as_str()
                .unwrap()
                .contains(form)
        );
        assert!(unsupported(&json!(format!("{safe} child prose")), &k).is_none());
    }
}

fn queued_stop() -> (Transition, Context, Key) {
    let (mut t, c, k) = admitted_guest();
    let a = &mut Allocation {
        evidence: &next_evidence(&t),
        cursor: 0,
    };
    instances::observe(
        &mut t,
        a,
        &c,
        &k,
        Observation::Running { provider_id: None },
    )
    .unwrap();
    t.state.invocations[0]["state"] = json!("succeeded");
    t.state.invocations.push(json!({"id":"retire","state":"in-progress","attempt":1,"operation":c.qualified("retire.v1"),"sender":"root","caller":"root","target":"management","object":"agent","contract":{"spec":{"effect":"retire"}},"retirement":{"phase":"stop","unregister":false,"parts":[]}}));
    instances::stopping(&mut t, a, &c, &k).unwrap();
    t.state.invocations[1]["instance"] = json!(k.instance);
    emit(&mut t, a, &c, 1, "stop-instance.v1", json!({}), None).unwrap();
    (t, c, k)
}

#[test]
fn shutdown_rechecks_each_waiting_stop_binding() {
    for field in [
        "current",
        "disconnected",
        "instanceKey",
        "epoch",
        "invocation",
        "subject",
        "provider",
        "revision",
        "inputs/instance",
        "inputs/object",
        "inputs/machine",
        "owner",
        "absent",
        "denied",
    ] {
        let (mut t, c, k) = queued_stop();
        let mut intent = t.external_intents.pop().unwrap();
        match field {
            "current" => {}
            "absent" => t.state.invocations[1]["instance"] = json!("absent"),
            "owner" => t.state.invocations[1]["object"] = json!("provider"),
            "denied" => t.state.invocations[1]["provider_call"]["denial"] = json!("machine"),
            "disconnected" => {
                t.state
                    .objects
                    .iter_mut()
                    .find(|o| o["id"] == k.machine)
                    .unwrap()["status"] = json!({"disconnected":true})
            }
            _ => *intent.pointer_mut(&format!("/{field}")).unwrap() = json!("other"),
        }
        t.state.invocations[1]["provider_wait"] = json!({"restart":"recovery","intent":intent});
        for grace in [false, true] {
            let e = next_evidence(&t);
            crate::stop::ask(&mut t, &e, Some("token".into()), grace, &c).unwrap();
        }
        let sent: Vec<_> = t
            .external_intents
            .iter()
            .filter(|i| i["operation"] == c.qualified("stop-instance.v1"))
            .collect();
        if field == "current" {
            assert_eq!(sent, [&intent]);
        } else {
            assert!(sent.is_empty(), "{field}");
            let rule = if field == "disconnected" {
                "MCH-011"
            } else {
                "INST-004"
            };
            assert!(
                t.records
                    .iter()
                    .any(|r| r["type"] == "provider-call" && r["data"]["ruleId"] == rule),
                "{field}"
            );
        }
    }
}

#[test]
fn shutdown_withholds_a_disconnected_queued_stop() {
    let (mut t, c, k) = queued_stop();
    t.state
        .objects
        .iter_mut()
        .find(|o| o["id"] == k.machine)
        .unwrap()["status"] = json!({"disconnected":true});
    for grace in [false, true] {
        let e = next_evidence(&t);
        crate::stop::ask(&mut t, &e, Some("token".into()), grace, &c).unwrap();
    }
    assert!(
        !t.external_intents
            .iter()
            .any(|i| i["operation"] == c.qualified("stop-instance.v1"))
    );
    assert!(
        t.records
            .iter()
            .any(|r| r["type"] == "provider-call" && r["data"]["ruleId"] == "MCH-011")
    );
}

#[test]
fn claim_must_name_every_original_binding() {
    for field in ["instance", "subject", "machine", "target", "attempt"] {
        let (mut t, c, k) = admitted_guest();
        t.state.invocations[0]["provider_call"][field] = json!("other");
        ready(&mut t, &c, &k);
        assert_eq!(t.reply["accepted"], false, "{field}");
        assert!(!t.records.iter().any(|r| r["type"] == "provider-call"));
    }
}

#[test]
fn lost_grant_precedes_a_machine_outage_at_claim() {
    for pin_changed in [false, true] {
        let (mut t, c, k) = admitted_guest();
        t.state
            .objects
            .iter_mut()
            .find(|o| o["id"] == "grant")
            .unwrap()["open"] = json!(false);
        if pin_changed {
            crate::machines::admit_fixture(&mut t.state, &k.machine, "changed");
        } else {
            t.state
                .objects
                .iter_mut()
                .find(|o| o["id"] == k.machine)
                .unwrap()["status"] = json!({"disconnected":true});
        }
        ready(&mut t, &c, &k);
        assert_eq!(t.reply["accepted"], false);
        assert_eq!(t.reply["ruleId"], "CON-036");
        assert_eq!(t.reply["placementLost"], true);
    }
}

#[test]
fn restack_guest_exit_after_owed() {
    let (mut t, c, k) = guest_stop(false);
    let e = next_evidence(&t);
    report(
        &mut t,
        &e,
        "retire",
        guest_reply(&c, &k, "stop-instance.v1", "unknown", Some("owed")),
        &c,
    )
    .unwrap();
    let before = instances::by_id(&t.state, &json!(k.instance)).unwrap();
    assert!(before.owed && before.blocks_start());
    let a = &mut Allocation {
        evidence: &next_evidence(&t),
        cursor: 0,
    };
    instances::observe(&mut t, a, &c, &k, Observation::end(Cause::Exited)).unwrap();
    let after = instances::by_id(&t.state, &json!(k.instance)).unwrap();
    assert_eq!(after.end.as_ref().unwrap().end_cause, Cause::Exited);
    assert_eq!((after.owed, after.blocks_start()), (true, true));
    assert!(!instances::teardown(&mut t, a, &c, &k, false).unwrap());
    assert!(instances::by_id(&t.state, &json!(k.instance)).unwrap().owed);
    assert!(instances::teardown(&mut t, a, &c, &k, true).unwrap());
    let cleared = instances::by_id(&t.state, &json!(k.instance)).unwrap();
    assert!(!cleared.owed && !cleared.blocks_start());
    assert_eq!(cleared.end.as_ref().unwrap().end_cause, Cause::Exited);
    assert_eq!(
        t.records
            .iter()
            .filter(|r| r["data"]["endCause"].is_string())
            .count(),
        1
    );
    instances::validate(&t.state).unwrap();
}

fn role_answer(t: Transition, c: &Context, k: &Key, outcome: &str, state: &str) -> Transition {
    role_response(
        t,
        c,
        k,
        outcome,
        json!({"instance":k.instance, "state":state}),
    )
}

fn role_response(
    mut t: Transition,
    c: &Context,
    k: &Key,
    outcome: &str,
    outputs: Value,
) -> Transition {
    for sent in [false, true] {
        let input = crate::Input::RoleProviderStop {
            evidence: next_evidence(&t),
            instance: k.instance.clone(),
            subject: k.object.clone(),
            target: k.provider.clone(),
            reason: None,
            extension_rejected: false,
            outcome: sent.then(|| outcome.into()),
            outputs: sent.then(|| outputs.clone()),
        };
        t = crate::step(&t.state, input, c).unwrap();
    }
    let data = &t
        .records
        .iter()
        .find(|r| r["data"]["phase"] == "ended")
        .unwrap()["data"];
    assert_eq!(data["outcome"], outcome);
    assert_eq!(data["outputs"], outputs);
    t.state = serde_json::from_slice(&serde_json::to_vec(&t.state).unwrap()).unwrap();
    instances::validate(&t.state).unwrap();
    t
}
#[test]
fn role_owed_survives_exit_and_replay() {
    let (mut t, c, k) = admitted_guest();
    ready(&mut t, &c, &k);
    let e = next_evidence(&t);
    report(
        &mut t,
        &e,
        "setup",
        guest_reply(&c, &k, "start-instance.v1", "succeeded", Some("running")),
        &c,
    )
    .unwrap();
    let mut t = role_answer(t, &c, &k, "unknown", "owed");
    let r = instances::by_id(&t.state, &json!(k.instance)).unwrap();
    assert!(r.owed && r.retirement.is_none() && r.end.is_none());
    let a = &mut Allocation {
        evidence: &next_evidence(&t),
        cursor: 0,
    };
    instances::observe(&mut t, a, &c, &k, Observation::end(Cause::Exited)).unwrap();
    let r = instances::by_id(&t.state, &json!(k.instance)).unwrap();
    assert_eq!(
        (r.phase, r.owed, r.blocks_start()),
        (Phase::Ended, true, true)
    );
    assert!(r.retirement.is_none());
    let t = role_answer(t, &c, &k, "unknown", "unknown");
    assert!(instances::by_id(&t.state, &json!(k.instance)).unwrap().owed);
    let t = role_answer(t, &c, &k, "succeeded", "stopped");
    let r = instances::by_id(&t.state, &json!(k.instance)).unwrap();
    assert!(!r.owed && !r.blocks_start() && r.retirement.is_none());
    assert_eq!(r.end.as_ref().unwrap().end_cause, Cause::Exited);
}
#[test]
fn role_confirmation_pays_retirement_debt_without_changing_the_cause() {
    let (mut t, c, k) = guest_stop(false);
    let e = next_evidence(&t);
    report(
        &mut t,
        &e,
        "retire",
        guest_reply(&c, &k, "stop-instance.v1", "unknown", Some("owed")),
        &c,
    )
    .unwrap();
    assert!(instances::by_id(&t.state, &json!(k.instance)).unwrap().owed);
    let mut t = role_answer(t, &c, &k, "succeeded", "stopped");
    let r = instances::by_id(&t.state, &json!(k.instance)).unwrap();
    assert!(!r.owed && r.end.is_none());
    let a = &mut Allocation {
        evidence: &next_evidence(&t),
        cursor: 0,
    };
    instances::observe(&mut t, a, &c, &k, Observation::end(Cause::LeaseEnded)).unwrap();
    let r = instances::by_id(&t.state, &json!(k.instance)).unwrap();
    assert_eq!(
        (r.phase, r.owed, r.blocks_start()),
        (Phase::Ended, false, false)
    );
    assert_eq!(r.end.as_ref().unwrap().end_cause, Cause::LeaseEnded);
}

#[test]
fn role_cleanup_requires_current_matching_positive_evidence() {
    let (t, c, k) = admitted_guest();
    let owed = role_answer(t.clone(), &c, &k, "unknown", "owed");
    for debt in [false, true] {
        for (outcome, state, wrong_id, stale) in [
            ("succeeded", "stopped", true, false),
            ("succeeded", "stopped", false, true),
            ("unknown", "stopped", false, false),
            ("unknown", "unknown", false, false),
            ("succeeded", "unknown", false, false),
            ("failed", "stopped", false, false),
            ("unknown", "owed", true, false),
            ("unknown", "owed", false, true),
            ("succeeded", "owed", false, false),
        ] {
            let mut original = if debt { owed.clone() } else { t.clone() };
            if stale {
                crate::machines::revoke_runtime(&mut original.state, &k.machine);
            }
            let id = if wrong_id { "different" } else { &k.instance };
            let after = role_response(
                original,
                &c,
                &k,
                outcome,
                json!({"instance":id,"state":state}),
            );
            let row = instances::by_id(&after.state, &json!(k.instance)).unwrap();
            assert_eq!(
                row.owed,
                debt || (!stale && outcome != "failed"),
                "{outcome} {state} wrong_id={wrong_id} stale={stale}"
            );
            assert!(row.teardown.is_none() && row.end.is_none() && row.retirement.is_none());
        }
    }
}

#[test]
fn role_stop_releases_only_a_confirmed_teardown() {
    let (mut t, c, k) = admitted_guest();
    let e = next_evidence(&t);
    instances::teardown(
        &mut t,
        &mut Allocation {
            evidence: &e,
            cursor: 0,
        },
        &c,
        &k,
        false,
    )
    .unwrap();
    let t = role_answer(t, &c, &k, "unknown", "unknown");
    let r = instances::by_id(&t.state, &json!(k.instance)).unwrap();
    assert!(r.owed && r.teardown == Some(false));
    let t = role_answer(t, &c, &k, "succeeded", "stopped");
    let r = instances::by_id(&t.state, &json!(k.instance)).unwrap();
    assert!(!r.owed && r.teardown == Some(true) && r.end.is_none());
}

#[test]
fn role_reply_from_an_old_epoch_is_only_a_receipt() {
    let (mut t, c, k) = admitted_guest();
    t.state
        .objects
        .iter_mut()
        .find(|o| o["kind"] == "Pool" && o["name"] == "core")
        .unwrap()["status"] = json!({"epoch": k.epoch + 1});
    let t = role_answer(t, &c, &k, "unknown", "owed");
    assert!(!instances::by_id(&t.state, &json!(k.instance)).unwrap().owed);
}

#[test]
fn unregister_does_not_follow_a_changed_or_missing_provider() {
    for change in [
        "absent",
        "revision",
        "unready",
        "epoch",
        "extension",
        "owed",
        "exit",
        "sent",
    ] {
        let (mut t, c, k) = admitted_guest();
        let a = &mut Allocation {
            evidence: &next_evidence(&t),
            cursor: 0,
        };
        instances::observe(
            &mut t,
            a,
            &c,
            &k,
            Observation::Running { provider_id: None },
        )
        .unwrap();
        t.state.invocations[0]["state"] = json!("succeeded");
        let provider = t
            .state
            .objects
            .iter_mut()
            .find(|o| o["id"] == k.provider)
            .unwrap();
        match change {
            "absent" => t.state.objects.retain(|o| o["id"] != k.provider),
            "revision" => provider["revision"] = json!("new"),
            "unready" => provider["state"] = json!("registered"),
            _ => {}
        }
        let o = access::object_by_id(&t.state, &json!(k.object))
            .unwrap()
            .clone();
        t.state.invocations.push(json!({"id":"remove","state":"in-progress","attempt":1,"operation":c.qualified("unregister.v1"),"sender":"root","caller":"root","target":"management","object":k.object,"contract":{"spec":{"effect":"unregister"}}}));
        crate::retirement::execute(&mut t, a, &c, 1, &o).unwrap();
        if matches!(change, "epoch" | "extension" | "sent" | "owed" | "exit") {
            assert_eq!(t.external_intents.pop().unwrap()["instanceKey"], json!(k));
            let operation = c.qualified("stop-instance.v1");
            t.state.invocations[1]["cancelled"] = json!(true);
            let reply = match change {
                "epoch" => Report::EpochRefused,
                "extension" => Report::ProviderDiscoveryUnavailable { operation },
                _ => {
                    let e = next_evidence(&t);
                    report(
                        &mut t,
                        &e,
                        "remove",
                        Report::ProviderCallReady {
                            operation,
                            placement: json!(k.placement),
                        },
                        &c,
                    )
                    .unwrap();
                    assert_eq!(t.reply["accepted"], true);
                    if change == "exit" {
                        let a = &mut Allocation {
                            evidence: &next_evidence(&t),
                            cursor: 0,
                        };
                        instances::observe(
                            &mut t,
                            a,
                            &c,
                            &k,
                            Observation::end(instances::Cause::Exited),
                        )
                        .unwrap();
                    }
                    if change == "owed" {
                        Report::ProviderReply {
                            record: json!({"type":"provider-call","subject":k.object,"data":{
                                "operation":c.qualified("stop-instance.v1"),"instance":k.instance,"machine":k.machine,
                                "provider":k.provider,"attempt":k.placement,"outcome":"unknown"}}),
                            observation: Some(json!({"instance":k.instance,"state":"owed"})),
                            bridge: None,
                        }
                    } else {
                        Report::LeaseExpired {
                            provider: None,
                            not_started: false,
                            extension_rejected: false,
                        }
                    }
                }
            };
            let e = next_evidence(&t);
            report(&mut t, &e, "remove", reply, &c).unwrap();
        }
        assert!(t.external_intents.is_empty(), "{change}");
        assert_eq!(t.state.invocations[1]["state"], "succeeded", "{change}");
        assert_eq!(
            t.state.invocations[1]["retirement"]["parts"][0]["outcome"],
            if change == "exit" {
                "succeeded"
            } else if matches!(change, "sent" | "owed") {
                "unknown"
            } else {
                "unavailable"
            },
            "{change}"
        );
        assert!(access::object_by_id(&t.state, &json!(k.object)).is_none());
        assert_eq!(
            t.state.invocations[1]["retirement"]["parts"][0]["instance"], k.instance,
            "{change}"
        );
        let row = instances::by_id(&t.state, &json!(k.instance)).unwrap();
        // INST-005: an unknown delivery leaves debt even after an exit.
        assert_eq!(
            row.owed,
            matches!(change, "owed" | "sent" | "exit"),
            "{change}"
        );
        if change == "sent" {
            assert_eq!(row.phase, Phase::Unknown);
        }
        assert_eq!(
            row.retirement.unwrap().outcome(),
            t.state.invocations[1]["retirement"]["parts"][0]["outcome"],
            "{change}"
        );
        if change == "exit" {
            assert_eq!(
                row.end.as_ref().unwrap().end_cause,
                instances::Cause::Exited
            );
        }
        if row.owed {
            let mut restored = transition(serde_json::from_value(json!(t.state)).unwrap());
            let a = &mut Allocation {
                evidence: &next_evidence(&restored),
                cursor: 0,
            };
            instances::boot(&mut restored, a, &c).unwrap();
            assert!(
                instances::by_id(&restored.state, &json!(k.instance))
                    .unwrap()
                    .owed
            );
            assert!(restored.external_intents.is_empty());
            instances::observe(
                &mut restored,
                a,
                &c,
                &k,
                Observation::end(instances::Cause::Retired),
            )
            .unwrap();
            assert!(
                !instances::by_id(&restored.state, &json!(k.instance))
                    .unwrap()
                    .owed
            );
        }
    }
}

#[test]
fn verify_unready_at_claim() {
    let (mut t, c, k) = admitted_guest();
    t.state
        .objects
        .iter_mut()
        .find(|o| o["id"] == k.provider)
        .unwrap()["state"] = json!("registered");
    ready(&mut t, &c, &k);
    assert_eq!(t.reply["stale"], true);
    assert_eq!(t.reply["ruleId"], "MCH-011");
    assert!(!t.records.iter().any(|r| r["type"] == "provider-call"));
}

fn guest_report(t: &mut Transition, c: &Context, id: &str, reply: Report) {
    let e = next_evidence(t);
    report(t, &e, id, reply, c).unwrap();
}

fn running_guest(kind: &str) -> (Transition, Context, Key) {
    let (mut t, c, guest) = guest_fixture();
    t.state.objects[1]["kind"] = json!(kind);
    t.state.objects[1]["resolved_implementations"] = json!({"work":{"item":{"command":["demo"]}}});
    crate::machines::admit_fixture(&mut t.state, guest.machine, guest.pin);
    let a = &mut Allocation {
        evidence: &next_evidence(&t),
        cursor: 0,
    };
    emit(&mut t, a, &c, 0, "start-instance.v1", json!({}), None).unwrap();
    let k: Key =
        serde_json::from_value(t.external_intents.pop().unwrap()["instanceKey"].take()).unwrap();
    ready(&mut t, &c, &k);
    assert_eq!(t.reply["accepted"], true);
    if kind == "Resource" {
        assert!(instances::holds_home(&t.state, &json!(k.object)));
    }
    guest_report(
        &mut t,
        &c,
        "setup",
        guest_reply(&c, &k, "start-instance.v1", "succeeded", Some("running")),
    );
    assert_eq!(t.state.invocations[0]["state"], "succeeded");
    (t, c, k)
}

fn stop_guest(t: &mut Transition, c: &Context, k: &Key, id: &str, unregister: bool) {
    let operation = if unregister {
        "unregister.v1"
    } else {
        "retire.v1"
    };
    let o = access::object_by_id(&t.state, &json!(k.object))
        .unwrap()
        .clone();
    let i = t.state.invocations.len();
    t.state.invocations.push(json!({"id":id,"state":"in-progress","attempt":1,"operation":c.qualified(operation),"sender":"root","caller":"root","target":"management","object":k.object,"contract":{"spec":{"effect":"retire"}}}));
    let a = &mut Allocation {
        evidence: &next_evidence(t),
        cursor: 0,
    };
    crate::retirement::execute(t, a, c, i, &o).unwrap();
}

fn claim_stop(t: &mut Transition, c: &Context, k: &Key, id: &str) {
    let stop = t.external_intents.pop().unwrap();
    assert_eq!(stop["instanceKey"], json!(k));
    assert_eq!(stop["operation"], c.qualified("stop-instance.v1"));
    guest_report(
        t,
        c,
        id,
        Report::ProviderCallReady {
            operation: c.qualified("stop-instance.v1"),
            placement: json!(k.placement),
        },
    );
    assert_eq!(t.reply["accepted"], true);
}

#[test]
fn verify_pin_at_emit() {
    let (mut t, c, k) = running_guest("Agent");
    crate::machines::admit_fixture(&mut t.state, &k.machine, "changed");
    stop_guest(&mut t, &c, &k, "remove", true);
    assert!(t.external_intents.is_empty());
    assert_eq!(
        t.state.invocations[1]["retirement"]["parts"][0]["outcome"],
        "unavailable"
    );
}

fn reboot_guest(t: &mut Transition, c: &Context) {
    t.state = serde_json::from_value(json!(t.state)).unwrap();
    let a = &mut Allocation {
        evidence: &next_evidence(t),
        cursor: 0,
    };
    instances::boot(t, a, c).unwrap();
    instances::validate(&t.state).unwrap();
    assert!(t.external_intents.is_empty());
}

#[test]
fn verify_guest_volume() {
    let (mut t, c, k) = running_guest("Resource");
    assert!(
        instances::stop_ended(&t.state, &k)
            .unwrap_err()
            .contains("INST-008")
    );
    stop_guest(&mut t, &c, &k, "retire", false);
    claim_stop(&mut t, &c, &k, "retire");
    guest_report(
        &mut t,
        &c,
        "retire",
        guest_reply(&c, &k, "stop-instance.v1", "succeeded", Some("stopped")),
    );
    assert_eq!(t.state.invocations[1]["state"], "succeeded");
    reboot_guest(&mut t, &c);
    t.state
        .resource_storage
        .insert(k.object.clone(), "absent".into());
    let binding = |s: &State| {
        crate::cleanup::binding(
            s,
            &c,
            access::object_by_id(s, &json!(k.object)).unwrap(),
            None,
        )
    };
    let held = binding(&t.state).expect("stopped guest storage");
    assert_eq!(held["storage"], k.instance);
    // The next ID is monotonic even when the wall clock rolls back.
    let mut history = serde_json::to_value(&t.state.instances).unwrap();
    let mut later = history["rows"][&k.instance].clone();
    let second = "ffffffff-ffff-7fff-bfff-ffffffffffff";
    assert!(second > k.instance.as_str());
    later["key"]["instance"] = json!(second);
    later["startedAt"] = json!("2000-12-01T00:00:00Z");
    history["rows"][second] = later;
    let mut two = t.state.clone();
    two.instances = serde_json::from_value(history).unwrap();
    assert_eq!(binding(&two).unwrap()["storage"], k.instance);
    assert_eq!(held["runtimeIdentity"], json!(k.runtime));
    assert_eq!(held["provider"], k.provider);
    for (id, field) in [
        (&k.provider, "revision"),
        (&k.provider, "state"),
        (&k.machine, "state"),
        (&k.object, "volume"),
        (&k.object, "shutdown"),
    ] {
        let mut stale = t.state.clone();
        stale.objects.iter_mut().find(|o| o["id"] == *id).unwrap()[field] = json!("changed");
        assert!(binding(&stale).is_none(), "{id} {field}");
    }
    let mut replaced = t.state.clone();
    crate::machines::admit_fixture(&mut replaced, &k.machine, "foreign");
    assert!(binding(&replaced).is_none());
    let mut debt = Transition::empty(t.state.clone());
    instances::append(
        &mut debt,
        &k,
        instances::Event::StopReply {
            reply: instances::StopReply::Owed,
            at: "2026-12-01T00:00:00Z".into(),
        },
    )
    .unwrap();
    let debt = debt.state;
    assert!(binding(&debt).is_none());
    let o = access::object_by_id(&t.state, &json!(k.object)).unwrap();
    assert_eq!(o["shutdown"], "confirmed");
    assert_eq!(
        crate::retirement::preflight(&t.state, o, true),
        Some(("refused", "LIF-035"))
    );
}

#[test]
fn exit_does_not_pay_a_provider_debt() {
    let (mut t, c, k) = running_guest("Agent");
    stop_guest(&mut t, &c, &k, "retire", false);
    claim_stop(&mut t, &c, &k, "retire");
    guest_report(&mut t, &c, "retire", stop_reply(&c, &k, "owed"));
    let a = &mut Allocation {
        evidence: &next_evidence(&t),
        cursor: 0,
    };
    instances::observe(&mut t, a, &c, &k, Observation::end(Cause::Exited)).unwrap();
    assert!(instances::by_id(&t.state, &json!(k.instance)).unwrap().owed);
    assert!(!instances::teardown(&mut t, a, &c, &k, false).unwrap());
    assert!(instances::teardown(&mut t, a, &c, &k, true).unwrap());
    assert!(!instances::teardown(&mut t, a, &c, &k, true).unwrap());
    let row = instances::by_id(&t.state, &json!(k.instance)).unwrap();
    assert!(!row.owed);
    assert_eq!(row.phase, Phase::Ended);
    assert_eq!(row.end.as_ref().unwrap().end_cause, Cause::Exited);
}

#[test]
fn verify_retirement_boot_debt() {
    let (mut t, c, k) = running_guest("Agent");
    stop_guest(&mut t, &c, &k, "retire", false);
    claim_stop(&mut t, &c, &k, "retire");
    guest_report(
        &mut t,
        &c,
        "retire",
        guest_reply(&c, &k, "stop-instance.v1", "unknown", Some("owed")),
    );
    reboot_guest(&mut t, &c);
    let row = instances::by_id(&t.state, &json!(k.instance)).unwrap();
    assert_eq!(json!(row)["builtInRole"], true);
    assert_eq!(row.phase, Phase::Ended);
    assert_eq!(
        row.end.as_ref().unwrap().end_cause,
        Cause::ControllerRestarted
    );
    assert!(row.owed);
}

fn stop_reply(c: &Context, k: &Key, reply: &str) -> Report {
    match reply {
        "lost" => Report::LeaseExpired {
            provider: None,
            not_started: false,
            extension_rejected: false,
        },
        "owed" => guest_reply(c, k, "stop-instance.v1", "unknown", Some("owed")),
        "succeeded" => guest_reply(c, k, "stop-instance.v1", "succeeded", Some("stopped")),
        other => guest_reply(c, k, "stop-instance.v1", other, None),
    }
}

fn check_stop_race(first: Option<Cause>, response: StopReply) {
    let reply = match response {
        StopReply::Lost => "lost",
        StopReply::Owed => "owed",
        StopReply::Succeeded => "succeeded",
        StopReply::Failed => "failed",
        StopReply::Unknown => "unknown",
        StopReply::Unavailable => unreachable!(),
    };
    let (mut t, c, k) = running_guest("Agent");
    stop_guest(&mut t, &c, &k, "retire", false);
    claim_stop(&mut t, &c, &k, "retire");
    match first {
        Some(Cause::Exited) => {
            let a = &mut Allocation {
                evidence: &next_evidence(&t),
                cursor: 0,
            };
            instances::observe(&mut t, a, &c, &k, Observation::end(Cause::Exited)).unwrap();
        }
        Some(Cause::ControllerRestarted) => reboot_guest(&mut t, &c),
        None => (),
        _ => unreachable!(),
    };
    guest_report(&mut t, &c, "retire", stop_reply(&c, &k, reply));
    let row = instances::by_id(&t.state, &json!(k.instance)).unwrap();
    instances::model::check_guest_history(row);
    let end = first.or((reply == "succeeded").then_some(Cause::Retired));
    let expected = if end.is_some() {
        "succeeded"
    } else if reply == "failed" {
        "failed"
    } else {
        "unknown"
    };
    assert_eq!(
        row.end.as_ref().map(|end| end.end_cause),
        end,
        "{first:?}/{reply}"
    );
    assert_eq!(row.phase == Phase::Ended, end.is_some());
    assert_eq!(
        t.state.invocations[1]["state"], expected,
        "{first:?}/{reply}"
    );
    assert_eq!(
        row.owed,
        matches!(reply, "owed" | "unknown" | "lost"),
        "{first:?}/{reply}"
    );
    let provider = if matches!(reply, "lost" | "owed") {
        "unknown"
    } else {
        reply
    };
    let facts: Vec<_> = t
        .records
        .iter()
        .map(|r| &r["data"])
        .filter(|d| d["operation"] == c.qualified("stop-instance.v1") && d["phase"] == "ended")
        .collect();
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0]["outcome"], provider);
    assert_eq!(facts[0]["outputs"]["state"] == "owed", reply == "owed");
    assert_eq!(
        t.records
            .iter()
            .filter(|r| r["data"]["instance"] == k.instance && r["data"]["state"] == "ended")
            .count(),
        usize::from(end.is_some())
    );
    assert_eq!(
        t.records
            .iter()
            .filter(|r| r["data"]["action"] == "retirement-ended")
            .count(),
        1
    );
    instances::validate(&t.state).unwrap();
    let before = t.records.len();
    guest_report(&mut t, &c, "retire", stop_reply(&c, &k, reply));
    assert_eq!(t.reply["ignored"], true);
    assert_eq!(t.records.len(), before);
}

#[test]
fn end_retirement_and_debt_are_independent() {
    for first in instances::model::PRIOR_ENDS {
        for reply in instances::model::STOP_REPLIES {
            check_stop_race(first, reply);
        }
    }
}

#[test]
fn verify_retirement_exit_failed() {
    check_stop_race(Some(Cause::Exited), StopReply::Failed);
}

#[test]
fn verify_retirement_exit_owed() {
    check_stop_race(Some(Cause::Exited), StopReply::Owed);
}

// INST-005 permits a provider to block all starts on its Machine. The
// scripted provider remembers receipt independently of the controller.
fn successor_claim(t: &mut Transition, c: &Context, object: &Value, id: &str) -> Key {
    let i = t.state.invocations.len();
    t.state.invocations.push(json!({"id":id,"state":"in-progress","attempt":1,
        "operation":c.qualified("set-up.v1"),"sender":"root","caller":"root","target":"owners","object":object,
        "setup":{"phase":"work","run_phase":"run","cursor":0,"parts":[],"item":{"selection":"test#agent","item":{"command":["demo"]}}}}));
    let a = &mut Allocation {
        evidence: &next_evidence(t),
        cursor: 0,
    };
    assert!(placement::start(t, a, c, i).unwrap());
    emit(t, a, c, i, "start-instance.v1", json!({}), None).unwrap();
    let intent = t.external_intents.pop().unwrap();
    let k: Key = serde_json::from_value(intent["instanceKey"].clone()).unwrap();
    assert_eq!(object, &k.object);
    guest_report(
        t,
        c,
        id,
        Report::ProviderCallReady {
            operation: c.qualified("start-instance.v1"),
            placement: json!(k.placement),
        },
    );
    assert_eq!(t.reply["accepted"], true);
    k
}

fn duplicate_old_stop(t: &mut Transition, c: &Context, old: &Key) {
    let saved = t.state.clone();
    let count = t.records.len();
    for id in ["retire", "remove"] {
        guest_report(t, c, id, stop_reply(c, old, "succeeded"));
        assert_eq!(t.reply["ignored"], true);
    }
    assert!(t.state == saved);
    assert_eq!(t.records.len(), count);
    assert!(t.external_intents.is_empty());
}

#[test]
fn removal_and_guest_start_race() {
    for (received, before_commit) in [(true, true), (true, false), (false, true), (false, false)] {
        let (mut t, c, old) = running_guest("Agent");
        let mut successor = access::object_by_id(&t.state, &json!(old.object))
            .unwrap()
            .clone();
        stop_guest(&mut t, &c, &old, "retire", false);
        claim_stop(&mut t, &c, &old, "retire");
        guest_report(&mut t, &c, "retire", stop_reply(&c, &old, "lost"));
        assert_eq!(t.state.invocations[1]["state"], "unknown");
        stop_guest(&mut t, &c, &old, "remove", true);
        claim_stop(&mut t, &c, &old, "remove");
        let ledger = received.then(|| old.clone());
        guest_report(
            &mut t,
            &c,
            "remove",
            stop_reply(&c, &old, if received { "owed" } else { "lost" }),
        );
        assert_eq!(t.state.invocations[2]["removed_temporary_home"], old.object);
        assert!(access::object_by_id(&t.state, &json!(old.object)).is_none());
        assert!(
            t.state
                .objects
                .iter()
                .all(|o| !access::open(o) || access::id(&o["consumer"]) != &old.object)
        );
        reboot_guest(&mut t, &c);
        let prior = instances::by_id(&t.state, &json!(old.instance)).unwrap();
        assert_eq!(prior.phase, Phase::Ended);
        // The controller cannot infer non-delivery from a missing reply.
        // Only the scripted provider knows whether it received this stop.
        assert!(prior.owed);
        let stone = crate::inventory::matching(&t.state, &successor).unwrap()["id"].clone();
        let path = access::object_by_id(&t.state, &json!("root-access"))
            .unwrap()
            .clone();
        crate::inventory::lift(&mut t, &path, &json!("root"), &stone, &c);
        assert!(crate::inventory::matching(&t.state, &successor).is_none());
        // Reuse the declaration only. The daemon namesake test exercises
        // registration and filesystem cleanup through the public requests.
        let new_id = json!("new-agent");
        successor["id"] = new_id.clone();
        successor["state"] = json!("registered");
        t.state.objects.push(successor);
        assert!(!instances::holds_home(&t.state, &new_id));
        let grant = json!({"id":"new-access","kind":"Conduit","name":"new-access",
            "consumer":new_id,"target":"access","open":true,"state":"ready",
            "protocol":"mcp","operations":[c.qualified("list.v1")]});
        t.state.objects.push(grant.clone());
        if let Some(debt) = ledger {
            let blocked = successor_claim(&mut t, &c, &new_id, "blocked");
            assert_eq!(blocked.machine, debt.machine);
            guest_report(
                &mut t,
                &c,
                "blocked",
                guest_reply(&c, &blocked, "start-instance.v1", "failed", None),
            );
            assert_eq!(t.state.invocations.last().unwrap()["state"], "failed");
            assert_eq!(
                instances::by_id(&t.state, &json!(blocked.instance))
                    .unwrap()
                    .end
                    .as_ref()
                    .unwrap()
                    .end_cause,
                Cause::StartFailed
            );
            let a = &mut Allocation {
                evidence: &next_evidence(&t),
                cursor: 0,
            };
            assert!(instances::teardown(&mut t, a, &c, &debt, true).unwrap());
        }
        let next = successor_claim(&mut t, &c, &new_id, "successor");
        assert_ne!(next.instance, old.instance);
        assert_ne!(next.placement, old.placement);
        if before_commit {
            duplicate_old_stop(&mut t, &c, &old);
        }
        let mut start = guest_reply(&c, &next, "start-instance.v1", "succeeded", Some("running"));
        let Report::ProviderReply {
            observation: Some(ref mut obs),
            ..
        } = start
        else {
            unreachable!()
        };
        obs["url"] = json!("https://127.0.0.1:8123/mcp");
        obs["providerId"] = json!("new-unit");
        guest_report(&mut t, &c, "successor", start);
        if !before_commit {
            duplicate_old_stop(&mut t, &c, &old);
        }
        duplicate_old_stop(&mut t, &c, &old);
        assert_eq!(t.state.invocations.last().unwrap()["state"], "succeeded");
        let row = instances::latest(&t.state, &new_id).unwrap();
        assert_eq!(row.key, next);
        assert_eq!(row.phase, Phase::Running);
        assert_eq!(json!(row)["providerId"], "new-unit");
        assert_eq!(row.grant["object"], new_id);
        assert_eq!(row.grant["conduit"], "grant");
        assert_eq!(access::object_by_id(&t.state, &grant["id"]), Some(&grant));
        assert_eq!(json!(row)["home"], true);
        let prior = instances::by_id(&t.state, &json!(old.instance)).unwrap();
        assert_eq!(prior.owed, !received);
        assert_eq!(
            prior.end.as_ref().unwrap().end_cause,
            Cause::ControllerRestarted
        );
        assert!(t.records.iter().any(|r| r["subject"] == new_id
            && r["data"]["instance"] == next.instance
            && r["data"]["outputs"]["url"] == "https://127.0.0.1:8123/mcp"));
        let stops: Vec<_> = t
            .records
            .iter()
            .filter(|r| {
                r["data"]["operation"] == c.qualified("stop-instance.v1")
                    && r["data"]["phase"] == "made"
            })
            .collect();
        assert_eq!(stops.len(), 2);
        assert!(
            stops
                .iter()
                .all(|r| r["subject"] == old.object && r["data"]["instance"] == old.instance)
        );
        instances::validate(&t.state).unwrap();
    }
}
