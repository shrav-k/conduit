//! A provider double and a private post-verification fixture. Never issue a
//! credential, inject a ready Machine or accept a signed act on the wire.
use super::*;
use crate::machine_tests::{call, context, doc, inspect, register, rule, start};
use machines::{
    Fact, Ticket, admitted_runtime, machine_report, request_guest_confirmation,
    request_machine_observation,
};

const TIME: &str = "2026-12-01T12:00:00Z";
const HOST_ID: &str = "00000000-0000-4000-8000-000000000002";
const ROOT: &str = "00000000-0000-4000-8000-000000000005";
const NAME: &str = "lab-guest";
const RUNTIME: &str = "withheld-a";
const CLIENT: &str = "00000000-0000-4000-b013-000000000001";

fn evidence(n: usize) -> Evidence {
    Evidence {
        time: TIME.into(),
        ids: (0..8)
            .map(|i| format!("00000000-0000-4000-ad13-{n:010}{i:02}"))
            .collect(),
        state_bytes: None,
        revisions: vec![],
        suffixes: vec![],
    }
}

fn registered(c: &Context, exclusive: bool, kind: &str) -> (State, String) {
    let mut docs: Vec<Value> = serde_json::from_str(include_str!(
        "../../../../conformance/conventions/machines/reported-facts/objects.json"
    ))
    .unwrap();
    docs.truncate(2);
    if !exclusive {
        docs[1].as_object_mut().unwrap().remove("exclusive");
    }
    docs.insert(0,doc("Type","lab-containers.v1",json!({"spec":{"family":"Machine","kind":kind,"platforms":["linux/arm64"],"isolation":"container"}})));
    let t = register(&start(c).state, c, docs);
    assert_eq!(t.reply["isError"], false, "{}", t.reply);
    let id = t.state.objects.iter().find(|o| o["name"] == NAME).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    (t.state, id)
}

fn observe(s: &State, c: &Context, id: &str, n: usize, confirm: bool, facts: Value) -> State {
    let issue = if confirm {
        request_guest_confirmation(s, id, &evidence(n), c, Confirmation::default())
    } else {
        request_machine_observation(s, id, &evidence(n))
    };
    assert_eq!(issue.reply["provider"], HOST_ID, "{}", issue.reply);
    let ticket: Ticket = serde_json::from_value(issue.reply["observation"].clone()).unwrap();
    let facts: Vec<_> = facts
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| Fact {
            name: k.clone(),
            value: v.clone(),
            observed_at: TIME.into(),
        })
        .collect();
    let report = machine_report(&issue.state, &ticket, HOST_ID, &facts, &evidence(n + 1), c);
    assert_eq!(report.reply["accepted"], true, "{}", report.reply);
    assert!(report.external_intents.is_empty() && report.records.is_empty());
    assert_eq!(s.objects, report.state.objects);
    validate_store(&report.state).unwrap();
    report.state
}

fn facts() -> Value {
    json!({"runtimeIdentity":RUNTIME,"os":"linux","arch":"arm64","hostname":"withheld-name",
        "reachable":true,"providerId":"withheld-provider","socketHolders":[{"id":"holder"}]})
}

fn pending(c: &Context, exclusive: bool, facts: Value) -> (State, String, String) {
    let (s, guest) = registered(c, exclusive, "container-host");
    let s = observe(&s, c, &guest, 2, true, facts);
    let action = open(&s, &json!(guest), "admission").unwrap();
    (s, guest, action)
}

fn reading(guest: &str) -> LocalReading<'_> {
    LocalReading {
        host: HOST_ID,
        guest,
        runtime: RUNTIME,
        channel: "local",
        completed: &[HOST],
    }
}

fn prove(s: &State, action: &str, n: usize) -> (State, Review) {
    let (s, ch) = challenge(s, action, &evidence(n)).unwrap();
    let s = respond(&s, &ch, reading(ch.guest()), TIME).unwrap();
    let r = review(&s, action, TIME).unwrap();
    (s, r)
}

// These tests use commit. guest_http_review_dispatch_refusal_history_and_purge covers authorize and finish.
fn decide(
    s: &State,
    c: &Context,
    r: &Review,
    admit: bool,
    live: Option<LocalReading<'_>>,
    e: &Evidence,
) -> Checked<Transition> {
    commit(
        s,
        VerifiedAnswer {
            review: r,
            operation: &c.qualified(if admit {
                "admit-machine.v1"
            } else {
                "refuse-machine.v1"
            }),
            actor: ROOT,
            invocation: "00000000-0000-4000-b013-000000000002",
            requester: &json!({"id":CLIENT,"name":"requester"}),
            approving_client: "00000000-0000-4000-b013-000000000003",
            signer: "00000000-0000-4000-b013-000000000004",
            key_class: "software",
        },
        live,
        e,
        c,
    )
}

fn reopen(s: &State) -> State {
    let disk = serde_json::to_value(s.with_installed_packages::<Value>(&[])).unwrap();
    assert_eq!(disk, serde_json::to_value(s).unwrap());
    let s: State = serde_json::from_value(disk).unwrap();
    validate_store(&s).unwrap();
    s
}

// Finalize only the batch returned by this transition, as the store does.
fn staged(t: &Transition) -> Vec<feed::Entry> {
    let mut state = t.state.clone();
    let start = state.journal.len();
    let mut ids = evidence(90).ids.into_iter().chain(evidence(91).ids);
    feed::finalize(&mut state, t.feed.clone(), 1, || ids.next().unwrap()).unwrap();
    state.journal.split_off(start)
}

fn pending_event(t: &Transition, kind: &str, id: &str) {
    assert_eq!(
        staged(t)
            .iter()
            .filter(|e| e.kind == kind && e.change == json!({"action":id}))
            .count(),
        1,
        "{kind}"
    );
}

#[test]
fn only_deliberate_reports_raise_one_private_action_and_unsigned_answers_fail() {
    let c = context();
    let (s, g) = registered(&c, true, "sandbox");
    let s = observe(&s, &c, &g, 2, false, facts());
    let s = observe(&s, &c, &g, 4, true, json!({"os":"linux"}));
    assert!(s.pending_actions.is_empty());
    let mut f = facts();
    f["arch"] = json!("withheld-arch");
    let s = observe(&s, &c, &g, 6, true, f.clone());
    let s2 = observe(&s, &c, &g, 8, true, f);
    assert_eq!(s2.pending_actions, s.pending_actions);
    assert_eq!(s.pending_actions.len(), 1);
    let (id, entry) = s.pending_actions.first_key_value().unwrap();
    assert_eq!(
        entry["action"]["subject"],
        json!([{"kind":"Machine","name":NAME,"id":g}])
    );
    assert_eq!(entry["action"]["expiry"], "2026-12-08T12:00:00Z");
    assert_eq!(entry["snapshot"]["reportedPlatform"], "linux/withheld-arch");
    assert_eq!(entry["snapshot"]["declaredPlatform"], "linux/arm64");
    for item in items(entry) {
        for field in ["kind", "value", "where", "proves"] {
            assert!(item.get(field).is_some());
        }
    }
    let visible = inspect(&s, &c, NAME);
    assert!(!visible.to_string().contains("withheld"));
    assert_eq!(visible["status"]["available"], false);
    let row = &visible["status"]["pending"][0];
    assert_eq!(row["id"], id.as_str());
    // Without the client service the legacy controller offers no signed
    // routes. Root still sees the PND-019 delay on the registered Machine.
    assert!(row.get("evidence").is_none());
    assert!(row.get("answerState").is_none());
    assert_eq!(row["state"], "awaiting-enrollment");
    assert_eq!(admitted_runtime(&s, &g), None);
    let rejected = call(
        &s,
        &c,
        20,
        "management.answer.v1",
        json!({"action":id,"answer":"admitted"}),
    );
    rule(&rejected, "invalid", "PND-009");
    for op in ["admit-machine.v1", "refuse-machine.v1"] {
        assert!(rejected.reply.to_string().contains(op));
    }
    assert_eq!(rejected.state.pending_actions, s.pending_actions);
    for kind in ["admit-machine", "guest-confirmation", "host-response"] {
        assert!(
            serde_json::from_value::<Input>(json!({"kind":kind,"action":id,"confirmed":true}))
                .is_err()
        );
    }
    let (s, r) = prove(&s, id, 10);
    assert_eq!(
        decide(&s, &c, &r, true, Some(reading(&g)), &evidence(11))
            .unwrap_err()
            .rule,
        "MCH-021"
    );
}

#[test]
fn type_order_minimum_host_and_guest_kind_are_checked_before_allocation() {
    let c = context();
    let (mut s, g) = registered(&c, false, "container-host");
    let offered = Verification {
        strongest_first: &[&[HOST, "additional"], &[HOST]],
        supported: &[HOST, "additional"],
        required: &[HOST],
    };
    assert_eq!(offered.select().unwrap(), [HOST, "additional"]);
    let strict = Verification {
        required: &["additional"],
        supported: &[HOST],
        ..offered
    };
    let rejected = request_guest_confirmation(
        &s,
        &g,
        &evidence(1),
        &c,
        Confirmation {
            verification: strict,
            ..Default::default()
        },
    );
    assert_eq!(rejected.reply["diagnostics"][0]["ruleId"], "CLT-011");
    assert_eq!(rejected.state, s);
    let issued = request_guest_confirmation(
        &s,
        &g,
        &evidence(1),
        &c,
        Confirmation {
            verification: offered,
            ..Default::default()
        },
    );
    let ticket = serde_json::from_value(issued.reply["observation"].clone()).unwrap();
    let f = Fact {
        name: "runtimeIdentity".into(),
        value: json!(RUNTIME),
        observed_at: TIME.into(),
    };
    let report = machine_report(&issued.state, &ticket, HOST_ID, &[f], &evidence(2), &c);
    let id = report.state.pending_actions.keys().next().unwrap();
    let (waiting, ch) = challenge(&report.state, id, &evidence(3)).unwrap();
    assert_eq!(
        respond(&waiting, &ch, reading(&g), TIME).unwrap_err(),
        STALE
    );
    let full = LocalReading {
        completed: &[HOST, "additional"],
        ..reading(&g)
    };
    assert!(respond(&waiting, &ch, full, TIME).is_ok());
    s.objects.iter_mut().find(|o| o["id"] == HOST_ID).unwrap()["state"] = json!("registered");
    let t = request_guest_confirmation(&s, &g, &evidence(2), &c, Default::default());
    assert_eq!(t.reply["diagnostics"][0]["ruleId"], "MCH-026");
    let (s, g) = registered(&c, false, "vm");
    let t = request_guest_confirmation(&s, &g, &evidence(2), &c, Default::default());
    assert_eq!(t.reply["diagnostics"][0]["ruleId"], "MCH-022");
}

#[test]
fn challenge_and_immutable_review_reject_substitution_omission_and_return() {
    let c = context();
    let (s, g, id) = pending(&c, false, facts());
    let r = review(&s, &id, TIME).unwrap();
    assert_eq!(
        decide(&s, &c, &r, true, None, &evidence(5)).unwrap_err(),
        MISSING
    );
    let (s, ch) = challenge(&s, &id, &evidence(6)).unwrap();
    for key in ch.0.as_object().unwrap().keys() {
        let mut other = ch.clone();
        other.0[key] = json!("other");
        assert_eq!(respond(&s, &other, reading(&g), TIME).unwrap_err(), STALE);
    }
    for bad in [
        LocalReading {
            host: "other",
            ..reading(&g)
        },
        LocalReading {
            guest: "other",
            ..reading(&g)
        },
        LocalReading {
            channel: "remote",
            ..reading(&g)
        },
        LocalReading {
            runtime: "other",
            ..reading(&g)
        },
    ] {
        assert_eq!(respond(&s, &ch, bad, TIME).unwrap_err(), STALE);
    }
    assert_eq!(
        respond(&s, &ch, reading(&g), "2026-12-01T12:05:00Z").unwrap_err(),
        STALE
    );
    let mut other = s.clone();
    other
        .objects
        .iter_mut()
        .find(|o| o["name"] == "core" && o["kind"] == "Pool")
        .unwrap()["status"]["epoch"] = json!(2);
    assert_eq!(respond(&other, &ch, reading(&g), TIME).unwrap_err(), STALE);
    let s = respond(&s, &ch, reading(&g), TIME).unwrap();
    let r = review(&s, &id, TIME).unwrap();
    assert_eq!(respond(&s, &ch, reading(&g), TIME).unwrap_err(), STALE);
    assert_eq!(
        decide(
            &s,
            &c,
            &r,
            true,
            Some(LocalReading {
                runtime: "changed",
                ..reading(&g)
            }),
            &evidence(7)
        )
        .unwrap_err(),
        CHANGED
    );
    let same = observe(&s, &c, &g, 8, false, facts());
    assert_eq!(review(&same, &id, TIME).unwrap(), r);
    let mut changed = facts();
    changed["runtimeIdentity"] = json!("withheld-b");
    let changed = observe(&same, &c, &g, 10, false, changed);
    let back = observe(&changed, &c, &g, 12, false, facts());
    assert_eq!(back.pending_actions[&id]["revision"], 3);
    assert_eq!(
        decide(&back, &c, &r, true, Some(reading(&g)), &evidence(15)).unwrap_err(),
        CHANGED
    );
    let omitted = observe(&back, &c, &g, 16, false, json!({}));
    assert_eq!(omitted.pending_actions[&id]["revision"], 4);
    assert_eq!(
        omitted.pending_actions[&id]["history"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(challenge(&omitted, &id, &evidence(18)).err(), Some(MISSING));
    assert!(admitted_runtime(&omitted, &g).is_none());
}

#[test]
fn disconnected_host_blocks_admission_but_allows_refusal_with_unchanged_facts() {
    let c = context();
    let (s, guest, id) = pending(&c, false, facts());
    let review = review(&s, &id, TIME).unwrap();
    for (mut state, reviewed) in [prove(&s, &id, 4), (s, review)] {
        let host = state
            .objects
            .iter()
            .position(|m| m["id"] == HOST_ID)
            .unwrap();
        state.objects[host]["status"]["disconnected"] = json!(true);
        let before = &state.pending_actions[&id];
        let denied = decide(
            &state,
            &c,
            &reviewed,
            true,
            Some(reading(&guest)),
            &evidence(5),
        )
        .unwrap_err();
        assert_eq!(denied.rule, "MCH-025");
        assert_eq!(denied.reason, "unavailable");
        assert_eq!(open(&state, &json!(guest), "admission").as_ref(), Some(&id));
        assert_eq!(before["revision"], reviewed.revision);
        assert!(HostChallenge::for_dispatch(&state, &id, TIME).is_none());

        let refused = decide(&state, &c, &reviewed, false, None, &evidence(6)).unwrap();
        pending_event(&refused, "pending-answered", &id);
        assert!(!staged(&refused).iter().any(|e| e.kind == "machine-status"));
        assert!(refused.external_intents.is_empty());
        let after = reopen(&refused.state);
        let entry = &after.pending_actions[&id];
        assert_eq!(entry["action"]["answer"]["value"], "refused");
        assert_eq!(entry["decision"]["review"], json!(reviewed));
        assert_eq!(entry["proof"], before["proof"]);
        assert!(entry.get("spent").is_none());
        assert_eq!(after.objects, state.objects);
        assert_eq!(after.instances, state.instances);
        assert_eq!(admitted_runtime(&after, &guest), None);

        state.objects[host]["revision"] = json!("changed");
        assert_eq!(
            decide(&state, &c, &reviewed, false, None, &evidence(7)).unwrap_err(),
            CHANGED
        );
    }
}

#[test]
fn expiry_and_refusal_keep_the_snapshot_and_require_a_new_request() {
    let c = context();
    let (s, g, id) = pending(&c, false, facts());
    let (s, r) = prove(&s, &id, 4);
    let old = request_guest_confirmation(&s, &g, &evidence(5), &c, Default::default());
    let refused = decide(&old.state, &c, &r, false, None, &evidence(6)).unwrap();
    pending_event(&refused, "pending-answered", &id);
    assert!(!staged(&refused).iter().any(|e| e.kind == "machine-status"));
    assert_eq!(refused.state.objects, s.objects);
    assert_eq!(
        refused.state.pending_actions[&id]["action"]["answer"]["value"],
        "refused"
    );
    assert_eq!(admitted_runtime(&refused.state, &g), None);
    let ticket = serde_json::from_value(old.reply["observation"].clone()).unwrap();
    let f = Fact {
        name: "runtimeIdentity".into(),
        value: json!("later"),
        observed_at: TIME.into(),
    };
    let late = machine_report(&refused.state, &ticket, HOST_ID, &[f], &evidence(7), &c);
    assert_eq!(late.state.pending_actions, refused.state.pending_actions);
    let polled = observe(&reopen(&late.state), &c, &g, 8, false, facts());
    assert_eq!(polled.pending_actions, refused.state.pending_actions);
    let fresh = observe(&polled, &c, &g, 10, true, facts());
    assert_eq!(fresh.pending_actions.len(), 2);
    assert_ne!(open(&fresh, &json!(g), "admission").unwrap(), id);
    let mut offline = reopen(&s);
    expire(&mut offline, "2026-12-08T11:59:59Z");
    assert_eq!(offline, s);
    let mut clock = evidence(14);
    clock.time = "2026-12-08T12:00:00Z".into();
    let recovered = step(
        &offline,
        Input::Recover {
            evidence: clock.clone(),
        },
        &c,
    )
    .unwrap();
    pending_event(&recovered, "pending-answered", &id);
    let retry = step(&recovered.state, Input::Recover { evidence: clock }, &c).unwrap();
    assert!(!staged(&retry).iter().any(|e| e.kind == "pending-answered"));
    expire(&mut offline, "2026-12-08T12:00:00Z");
    assert_eq!(recovered.state.pending_actions, offline.pending_actions);
    assert_eq!(
        offline.pending_actions[&id]["action"]["answer"],
        json!({"value":"expired","at":"2026-12-08T12:00:00Z"})
    );
    assert_eq!(
        offline.pending_actions[&id]["snapshot"],
        s.pending_actions[&id]["snapshot"]
    );
    assert_eq!(offline.records, s.records);
    assert_eq!(
        decide(
            &reopen(&offline),
            &c,
            &r,
            true,
            Some(reading(&g)),
            &evidence(15)
        )
        .unwrap_err(),
        CLOSED
    );
}

#[test]
fn pin_and_readiness_commit_together_and_the_first_substitution_is_permanent() {
    let c = context();
    let (before, g, id) = pending(&c, false, facts());
    let (s, r) = prove(&before, &id, 4);
    let mut short = evidence(5);
    short.ids.truncate(1);
    assert_eq!(
        decide(&s, &c, &r, true, Some(reading(&g)), &short).unwrap_err(),
        WRITE
    );
    assert_eq!(admitted_runtime(&s, &g), None);
    let t = decide(&s, &c, &r, true, Some(reading(&g)), &evidence(6)).unwrap();
    pending_event(&t, "pending-answered", &id);
    assert_eq!(
        staged(&t)
            .iter()
            .filter(|e| e.kind == "machine-status"
                && e.change == json!({"machine":g,"source":"controller","time":TIME}))
            .count(),
        1
    );
    assert_eq!(t.state.objects.len(), s.objects.len());
    assert_eq!(t.records.len(), 2);
    assert_eq!(t.records[0]["type"], "object-change");
    assert_eq!(
        t.records[1]["data"]["answer"]["answer"]["value"],
        "admitted"
    );
    assert_eq!(t.records[1]["data"]["channel"], "local");
    assert_eq!(t.records[1]["data"]["exclusive"], false);
    assert_eq!(t.records[1]["data"]["answer"]["evidence"], json!([]));
    assert!(!json!(t.records).to_string().contains("withheld"));
    assert!(t.external_intents.is_empty());
    let s = reopen(&t.state);
    assert_eq!(admitted_runtime(&s, &g), Some(RUNTIME));
    assert_eq!(
        decide(&s, &c, &r, true, Some(reading(&g)), &evidence(7)).unwrap_err(),
        CLOSED
    );
    let mut revoked = s.clone();
    machines::revoke_runtime(&mut revoked, &g);
    let revoked = reopen(&revoked);
    assert_eq!(admitted_runtime(&revoked, &g), None);
    assert_eq!(inspect(&revoked, &c, NAME)["status"]["available"], false);
    assert_eq!(
        inspect(&revoked, &c, NAME)["status"]["pinnedRuntimeIdentity"],
        RUNTIME
    );
    let mut damaged = s.clone();
    damaged
        .machine_reports
        .get_mut(&g)
        .unwrap()
        .admitted_runtime = Some("other".into());
    assert!(validate_store(&damaged).is_err());
    damaged.machine_reports.get_mut(&g).unwrap().pin = None;
    assert!(validate_store(&damaged).is_err());
    let s = observe(&s, &c, &g, 8, false, json!({"providerId":"changed"}));
    assert_eq!(admitted_runtime(&s, &g), Some(RUNTIME));
    let view = inspect(&s, &c, NAME);
    assert_eq!(view["status"]["available"], true);
    assert_eq!(view["status"]["pinnedRuntimeIdentity"], RUNTIME);
    let mut f = facts();
    f["arch"] = json!("amd64");
    let s = observe(&s, &c, &g, 10, false, f);
    let s = observe(&s, &c, &g, 12, false, json!({}));
    let view = inspect(&s, &c, NAME);
    assert_eq!(view["status"]["available"], false);
    for platform in ["linux/amd64", "linux/arm64"] {
        assert!(view["status"]["conditions"].to_string().contains(platform));
    }
    let s = observe(&s, &c, &g, 14, false, facts());
    assert_eq!(inspect(&s, &c, NAME)["status"]["available"], true);
    let s = observe(
        &s,
        &c,
        &g,
        16,
        false,
        json!({"runtimeIdentity":"substitute"}),
    );
    assert_eq!(admitted_runtime(&s, &g), None);
    // A restored copy can retain the original active value alongside the
    // permanent change. The stored change alone must veto use of the pin.
    let mut retained = s.clone();
    retained
        .machine_reports
        .get_mut(&g)
        .unwrap()
        .admitted_runtime = Some(RUNTIME.into());
    let retained = reopen(&retained);
    assert_eq!(admitted_runtime(&retained, &g), None);
    let guest = access::object_by_id(&s, &json!(g)).unwrap();
    assert_eq!(
        machines::execution_provider(&s, guest, &c).unwrap_err().0,
        "MCH-009"
    );
    let s = observe(&s, &c, &g, 18, false, facts());
    assert_eq!(admitted_runtime(&s, &g), None);
    let purged = call(
        &s,
        &c,
        46,
        "management.purge.v1",
        json!({"before":"2026-12-01T12:00:01Z"}),
    );
    rule(&purged, "unavailable", "CNF-010");
    assert!(
        purged
            .state
            .records
            .iter()
            .any(|r| r["type"] == "pending-action-answered")
    );
    assert_eq!(purged.state.pending_actions, s.pending_actions);
    let s = reopen(&purged.state);
    assert_eq!(admitted_runtime(&s, &g), None);
    let view = inspect(&s, &c, NAME);
    assert_eq!(view["status"]["pinnedRuntimeIdentity"], RUNTIME);
    assert_eq!(view["status"]["available"], false);
    assert!(
        view["status"]["conditions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| {
                let msg = v["message"].as_str().unwrap();
                msg.contains(RUNTIME) && msg.contains("substitute") && msg.contains("MCH-026")
            })
    );
    assert!(
        machines::unready(&s, &json!({"machine":{"id":g}}))
            .unwrap()
            .contains("MCH-026")
    );
    assert_eq!(
        decide(&s, &c, &r, true, Some(reading(&g)), &evidence(20)).unwrap_err(),
        BLOCKED
    );
    assert_eq!(
        s.pending_actions[&id]["action"]["answer"]["value"],
        "admitted"
    );
}

#[test]
fn marked_neighbors_are_one_root_notice_per_episode() {
    let c = context();
    for exclusive in [true, false] {
        let mut f = facts();
        f["neighbors"] = json!([{"id":"b"},{"id":"a","name":"first"}]);
        let (s, g, id) = pending(&c, exclusive, f.clone());
        let (s, r) = prove(&s, &id, 4);
        let admitted = decide(&s, &c, &r, true, Some(reading(&g)), &evidence(6)).unwrap();
        let s = admitted.state.clone();
        let notice = open(&s, &json!(g), "notice");
        assert_eq!(notice.is_some(), exclusive);
        let view = inspect(&s, &c, NAME);
        assert_eq!(view["status"]["available"], true);
        assert_eq!(view["status"]["sharing"]["neighbors"], 2);
        assert_eq!(
            view["status"]["sharing"]["socketHolders"],
            f["socketHolders"]
        );
        let Some(notice) = notice else { continue };
        pending_event(&admitted, "pending-added", &notice);
        let mut clock = evidence(7);
        clock.time = s.pending_actions[&notice]["action"]["expiry"]
            .as_str()
            .unwrap()
            .into();
        let expired = step(&s, Input::Recover { evidence: clock }, &c).unwrap();
        pending_event(&expired, "pending-answered", &notice);
        f["neighbors"].as_array_mut().unwrap().reverse();
        let same = observe(&s, &c, &g, 8, false, f.clone());
        assert_eq!(s.pending_actions, same.pending_actions);
        let added = observe(&same, &c, &g, 10, false, json!({"neighbors":[{"id":"c"}]}));
        assert_eq!(added.pending_actions.len(), 2);
        let card = &added.pending_actions[&notice];
        assert_eq!(
            card["action"]["evidence"][0]["value"]["neighbors"],
            json!([{"id":"c"}])
        );
        let cleared = observe(&added, &c, &g, 12, false, json!({"neighbors":[]}));
        assert_eq!(&cleared.pending_actions[&notice], card);
        let ack = call(
            &cleared,
            &c,
            50,
            "management.answer.v1",
            json!({"action":notice,"answer":"acknowledged"}),
        );
        assert_eq!(ack.reply["isError"], false, "{}", ack.reply);
        assert_eq!(
            ack.state.pending_actions[&notice]["action"]["answer"]["value"],
            "acknowledged"
        );
        let again = call(
            &ack.state,
            &c,
            51,
            "management.answer.v1",
            json!({"action":notice,"answer":"acknowledged"}),
        );
        rule(&again, "conflict", "PND-003");
        let s = observe(&reopen(&ack.state), &c, &g, 14, false, f.clone());
        let second = open(&s, &json!(g), "notice").unwrap();
        assert_ne!(notice, second);
        let ack = call(
            &s,
            &c,
            52,
            "management.answer.v1",
            json!({"action":second,"answer":"acknowledged"}),
        );
        let s = observe(&ack.state, &c, &g, 16, false, facts());
        let s = observe(&s, &c, &g, 18, false, f);
        assert_eq!(open(&s, &json!(g), "notice"), None);
        let s = observe(&s, &c, &g, 20, false, json!({"neighbors":[{"id":"a"}]}));
        assert_eq!(open(&s, &json!(g), "notice"), None);
        let s = observe(
            &s,
            &c,
            &g,
            22,
            false,
            json!({"neighbors":[{"id":"a"},{"id":"d"}]}),
        );
        assert!(open(&s, &json!(g), "notice").is_some());
    }
}

#[test]
fn issuer_links_one_invocation_and_expiry_wins_at_equality_even_after_recovery() {
    let c = context();
    let (mut s, g) = registered(&c, true, "container-host");
    let deadline = "2026-12-01T12:00:01Z";
    let invocation = &evidence(31).ids[0];
    s.invocations
        .push(json!({"id":invocation,"state":"in-progress"}));
    let issued = request_guest_confirmation(
        &s,
        &g,
        &evidence(32),
        &c,
        Confirmation {
            deadline: Some(deadline),
            raised_by: Some(invocation),
            ..Default::default()
        },
    );
    let ticket = serde_json::from_value(issued.reply["observation"].clone()).unwrap();
    let fact = Fact {
        name: "runtimeIdentity".into(),
        value: json!(RUNTIME),
        observed_at: TIME.into(),
    };
    let invalid = machine_report(
        &issued.state,
        &ticket,
        HOST_ID,
        &[fact.clone(), fact.clone()],
        &evidence(33),
        &c,
    );
    assert_eq!(invalid.state, issued.state);
    let accepted = machine_report(&issued.state, &ticket, HOST_ID, &[fact], &evidence(33), &c);
    let id = accepted.reply["pendingAction"][0].as_str().unwrap();
    pending_event(&accepted, "pending-added", id);
    let s = reopen(&accepted.state);
    assert_eq!(s.pending_actions[id]["raisedBy"], *invocation);
    let (s, ch) = challenge(&s, id, &evidence(34)).unwrap();
    assert_eq!(ch.0["expiry"], deadline);
    assert_eq!(respond(&s, &ch, reading(&g), deadline).unwrap_err(), STALE);
    let mut offline = reopen(&s);
    expire(&mut offline, deadline);
    let after = reopen(&offline);
    assert_eq!(
        after.pending_actions[id]["action"]["answer"],
        json!({"value":"expired","at":deadline})
    );
    assert_eq!(after.invocations, s.invocations);
    assert_eq!(after.objects, s.objects);
    assert_eq!(after.records, s.records);
}

#[test]
fn sockets_alone_raise_no_notice_and_a_review_cannot_be_retargeted() {
    let c = context();
    let (s, g, id) = pending(&c, true, facts());
    let (s, r) = prove(&s, &id, 4);
    let original = s.pending_actions[&id].clone();
    for (field, value, rejection) in [
        ("exclusive", json!(false), CHANGED),
        ("platform", json!("linux/amd64"), CHANGED),
        ("revision", json!("later"), CHANGED),
        ("state", json!("retired"), STALE),
        ("id", json!("another"), STALE),
        ("host", json!({"kind":"Machine","id":"another"}), STALE),
    ] {
        let mut altered = s.clone();
        altered.objects.iter_mut().find(|m| m["id"] == g).unwrap()[field] = value;
        assert_eq!(
            decide(&altered, &c, &r, true, Some(reading(&g)), &evidence(5)).unwrap_err(),
            rejection
        );
        assert_eq!(altered.pending_actions[&id], original);
    }
    let t = decide(&s, &c, &r, true, Some(reading(&g)), &evidence(5)).unwrap();
    assert_eq!(open(&t.state, &json!(g), "notice"), None);
    let mut corrupt = t.state.clone();
    corrupt.pending_actions.get_mut(&id).unwrap()["proof"]["response"]["channel"] = json!("other");
    assert!(validate_store(&corrupt).is_err());
    let s = observe(
        &t.state,
        &c,
        &g,
        8,
        false,
        json!({"neighbors":[{"id":"new"}]}),
    );
    let notice = open(&s, &json!(g), "notice").unwrap();
    let subject = &s.pending_actions[&notice]["action"]["subject"];
    assert_eq!(*subject, json!([{"kind":"Machine","name":NAME,"id":g}]));
    assert_eq!(admitted_runtime(&s, &g), Some(RUNTIME));
    assert_eq!(s.pending_actions[&id]["snapshot"], original["snapshot"]);
    let export = step(&s, Input::ExportRecords { unreadable: vec![] }, &c).unwrap();
    assert!(!export.reply.to_string().contains("withheld"));
    assert!(!export.reply.to_string().contains("nonce"));
    assert!(!export.reply.to_string().contains("snapshotDigest"));
}

#[test]
fn neither_guest_operation_can_be_granted_to_another_interface() {
    let c = context();
    let start = start(&c).state;
    let docs = vec![
        doc(
            "Interface",
            "viewer-t",
            json!({"spec":{"type":c.qualified("interface.v1")}}),
        ),
        doc("Interface", "viewer", json!({"from":"#viewer-t"})),
    ];
    let registered = register(&start, &c, docs.clone());
    assert_eq!(registered.reply["isError"], false);
    let state = registered.state;
    let viewer = state
        .objects
        .iter()
        .find(|o| o["name"] == "viewer")
        .unwrap();
    for name in ["admit-machine.v1", "refuse-machine.v1"] {
        let op = c.qualified(name);
        let mut submitted = docs.clone();
        submitted.extend([
            doc(
                "Conduit",
                "reserved-t",
                json!({"spec":{"protocol":"mcp","operations":[op]}}),
            ),
            doc(
                "Conduit",
                "reserved",
                json!({"from":"#reserved-t","consumer":{"kind":"Interface","name":"viewer"},
                "target":{"kind":"Resource","name":"management"},"as":"system"}),
            ),
        ]);
        rule(&register(&start, &c, submitted), "refused", "ACC-032");

        // A previously stored, closed grant is independently checked at open.
        let mut old = state.clone();
        let mut grant = state
            .objects
            .iter()
            .find(|o| o["kind"] == "Conduit" && o["local_name"] == "management")
            .unwrap()
            .clone();
        let id = "00000000-0000-4000-b013-000000000077";
        grant["id"] = json!(id);
        grant["name"] = json!("reserved");
        grant["local_name"] = json!("system");
        grant["consumer"] = inventory::object(viewer);
        grant["operations"] = json!([op]);
        grant["open"] = json!(false);
        grant["state"] = json!("registered");
        old.objects.push(grant);
        old.allocated_ids.insert(id.into());
        let attempt = call(&old, &c, 3, "access.open.v1", json!({"conduit":"reserved"}));
        rule(&attempt, "refused", "ACC-032");
        assert_eq!(attempt.state.objects, old.objects);
    }
}

// Reserve every ID through setup. The controller tests supply typed observations
// for interleavings that cannot all be held open at the stdio boundary.
#[test]
fn s4_guest_loss_is_atomic_and_scoped_to_nonterminal_reservations() {
    use instances::{Cause, Key, Loss, Observation, Phase};
    let c = context();
    let mut manifest: Value = serde_json::from_str(include_str!(
        "../../../../conformance/conventions/machines/provider-ownership/valid-manifest.json"
    ))
    .unwrap();
    let ledger: Value = serde_json::from_str(include_str!(
        "../../../../conformance/fixtures/machines/conduit.json"
    ))
    .unwrap();
    manifest["implementations"]["ledger-server"] =
        ledger["implementations"]["ledger-server"].clone();
    let mut docs: Vec<Value> = serde_json::from_str(include_str!(
        "../../../../conformance/conventions/machines/provider-ownership/valid-documents.json"
    ))
    .unwrap();
    let types: Vec<Value> = serde_json::from_str(include_str!(
        "../../../../conformance/fixtures/machines/types.json"
    ))
    .unwrap();
    docs.extend(types);
    let mut objects: Vec<Value> = serde_json::from_str(include_str!(
        "../../../../conformance/conventions/machines/reported-facts/objects.json"
    ))
    .unwrap();
    docs.extend(objects.drain(..3));
    for name in [
        "starting",
        "running",
        "unknown",
        "stopping",
        "ended",
        "lost",
        "local-work",
    ] {
        let machine = if name == "local-work" { "local" } else { NAME };
        docs.push(doc(
            "Resource",
            name,
            json!({"from":"#ledger-t","owner":"core","machine":machine}),
        ));
    }
    let registered = call(
        &start(&c).state,
        &c,
        1,
        "management.register.v1",
        json!({"manifest":manifest,"documents":docs}),
    );
    assert_eq!(registered.reply["isError"], false, "{}", registered.reply);
    let s = registered.state;
    let guest = s.objects.iter().find(|o| o["name"] == NAME).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let setup = |s: &State, name: &str, n| {
        call(
            s,
            &c,
            n,
            "core.set-up.v1",
            json!({"object":{"kind":"Resource","name":name}}),
        )
    };
    let provider = setup(&s, "first", 3);
    assert_eq!(provider.reply["isError"], false, "{}", provider.reply);
    assert!(provider.external_intents.is_empty());
    assert_eq!(provider.state.instances, s.instances);
    let s = provider.state;
    let refused = setup(&s, "starting", 2);
    rule(&refused, "unavailable", "MCH-009");
    assert!(refused.external_intents.is_empty());
    assert_eq!(refused.state.instances, s.instances);
    let s = observe(&refused.state, &c, &guest, 4, true, facts());
    let action = open(&s, &json!(guest), "admission").unwrap();
    let (s, review) = prove(&s, &action, 6);
    let mut s = decide(&s, &c, &review, true, Some(reading(&guest)), &evidence(7))
        .unwrap()
        .state;
    let mut keys = Vec::new();
    for (n, name) in [
        "starting",
        "running",
        "unknown",
        "stopping",
        "ended",
        "lost",
        "local-work",
    ]
    .iter()
    .enumerate()
    {
        let mut t = setup(&s, name, 10 + n);
        assert_eq!(t.external_intents.len(), 1, "{name} {}", t.reply);
        let k: Key = serde_json::from_value(t.external_intents[0]["instanceKey"].clone()).unwrap();
        let a = &mut Allocation {
            evidence: &evidence(30 + n),
            cursor: 0,
        };
        if n != 0 {
            let observation = match n {
                2 => Observation::Unknown,
                4 => Observation::end(Cause::Exited),
                5 => Observation::Gone {
                    evidence: Loss::ProgramGone,
                },
                _ => Observation::Running { provider_id: None },
            };
            instances::observe(&mut t, a, &c, &k, observation).unwrap();
            if n == 3 {
                instances::stopping(&mut t, a, &c, &k).unwrap();
            }
        }
        let row = instances::by_id(&t.state, &json!(k.instance)).unwrap();
        assert_eq!(
            row.phase,
            [
                Phase::Starting,
                Phase::Running,
                Phase::Unknown,
                Phase::Stopping,
                Phase::Ended,
                Phase::Lost,
                Phase::Running
            ][n]
        );
        keys.push(k);
        s = t.state;
    }
    s = observe(
        &s,
        &c,
        &guest,
        42,
        false,
        json!({"providerId":"another-provider-id"}),
    );
    assert_eq!(admitted_runtime(&s, &guest), Some(RUNTIME));
    let issue = request_machine_observation(&s, &guest, &evidence(44));
    let ticket = serde_json::from_value(issue.reply["observation"].clone()).unwrap();
    let change = [Fact {
        name: "runtimeIdentity".into(),
        value: json!("substitute"),
        observed_at: TIME.into(),
    }];
    let send = |s: &State, e: &Evidence| machine_report(s, &ticket, HOST_ID, &change, e, &c);
    let role_change = |state: &State, runtime: Option<&str>| {
        step(
            state,
            Input::InstanceObserved {
                runtime_identity: runtime.map(str::to_owned),
                key: keys[0].clone(),
                observation: Observation::Gone {
                    evidence: Loss::RuntimeChanged,
                },
                evidence: evidence(70),
            },
            &c,
        )
        .unwrap()
    };
    for runtime in [None, Some(" "), Some(RUNTIME)] {
        let ignored = role_change(&s, runtime);
        assert_eq!(ignored.reply["accepted"], false);
        assert_eq!(ignored.state.instances, s.instances);
        assert_eq!(admitted_runtime(&ignored.state, &guest), Some(RUNTIME));
        assert!(staged(&ignored).is_empty());
    }
    let changed = role_change(&s, Some("substitute"));
    assert_eq!(changed.reply["accepted"], true);
    assert_eq!(changed.records.len(), 4);
    let events = staged(&changed);
    assert_eq!(events[0].kind, "machine-status");
    assert_eq!(events[0].change["machine"], guest);
    let restored = reopen(&changed.state);
    assert_eq!(admitted_runtime(&restored, &guest), None);
    let view = inspect(&restored, &c, NAME);
    assert_eq!(view["status"]["available"], false);
    assert!(
        view["status"]["conditions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|condition| {
                let message = condition["message"].as_str().unwrap();
                condition["type"] == "machine-runtime-changed"
                    && message.contains(RUNTIME)
                    && message.contains("substitute")
            })
    );
    // The newer controller can establish a Machine-wide loss. An old
    // role cannot supply that evidence on the strength of its old key.
    let mut later = s.clone();
    let pool = later
        .objects
        .iter_mut()
        .find(|o| o["kind"] == "Pool" && o["name"] == "core")
        .unwrap();
    pool["status"]["epoch"] = json!(keys[0].epoch + 1);
    let stale = role_change(&later, Some("substitute"));
    assert_eq!(stale.reply["accepted"], false);
    assert_eq!(stale.state.instances, later.instances);
    assert!(stale.records.is_empty());
    let issued = request_machine_observation(&stale.state, &guest, &evidence(71));
    let fresh = serde_json::from_value(issued.reply["observation"].clone()).unwrap();
    let losses = machine_report(&issued.state, &fresh, HOST_ID, &change, &evidence(72), &c);
    assert_eq!(losses.reply["accepted"], true);
    assert_eq!(losses.records.len(), 4);
    for k in &keys[..4] {
        assert_eq!(
            instances::by_id(&losses.state, &json!(k.instance))
                .unwrap()
                .phase,
            Phase::Lost
        );
    }
    let mut short = evidence(45);
    short.ids.truncate(3);
    let failed = send(&issue.state, &short);
    assert_eq!(failed.reply["accepted"], false);
    assert_eq!(failed.reply["diagnostics"][0]["ruleId"], "REC-007");
    let mut discarded = failed.state.clone();
    feed::finalize(&mut discarded, failed.feed, 1, || panic!("discarded feed")).unwrap();
    assert_eq!(failed.state, issue.state);
    assert!(failed.records.is_empty() && failed.external_intents.is_empty());
    let changed = send(&issue.state, &evidence(46));
    assert_eq!(changed.reply["accepted"], true);
    let mut journal = changed.state.clone();
    let mut ids = evidence(49).ids.into_iter().chain(evidence(50).ids);
    feed::finalize(&mut journal, changed.feed.clone(), 1, || {
        ids.next().unwrap()
    })
    .unwrap();
    let entries = &journal.journal[issue.state.journal.len()..];
    assert_eq!(entries[0].kind, "machine-status");
    assert_eq!(entries[0].change["machine"], guest);
    for event in &changed.records {
        let id = &event["data"]["instance"];
        assert_eq!(
            entries
                .iter()
                .filter(|e| e.kind == "instance-state"
                    && e.change["instance"] == *id
                    && e.change["state"] == "lost")
                .count(),
            1
        );
        assert_eq!(
            entries
                .iter()
                .filter(|e| e.kind == "record" && e.change["record"] == event["id"])
                .count(),
            1
        );
    }
    assert_eq!(changed.state.objects, s.objects);
    assert_eq!(changed.records.len(), 4);
    assert!(changed.external_intents.is_empty());
    for k in &keys[..4] {
        let events: Vec<_> = changed
            .records
            .iter()
            .filter(|r| r["data"]["instance"] == k.instance)
            .collect();
        assert_eq!(events.len(), 1);
        let data = &events[0]["data"];
        assert_eq!(data["state"], "lost");
        assert_eq!(data["evidence"], "runtime-changed");
        assert!(data.get("endCause").is_none());
        assert!(instances::workload(&changed.state, k).is_err());
    }
    for k in &keys[4..] {
        let id = json!(k.instance);
        assert_eq!(
            instances::by_id(&s, &id),
            instances::by_id(&changed.state, &id)
        );
    }
    let replay = send(&changed.state, &evidence(47));
    assert_eq!(replay.reply["accepted"], false);
    assert_eq!(replay.state, changed.state);
    let mut s = observe(&reopen(&changed.state), &c, &guest, 48, false, facts());
    assert!(admitted_runtime(&s, &guest).is_none());
    for (i, k) in keys[..6].iter().enumerate() {
        let id = json!(k.instance);
        let before = instances::project(&s, instances::by_id(&s, &id).unwrap());
        for observation in [
            Observation::Running { provider_id: None },
            Observation::end(Cause::Exited),
        ] {
            let late = step(
                &s,
                Input::InstanceObserved {
                    runtime_identity: None,
                    key: k.clone(),
                    observation,
                    evidence: evidence(51 + i),
                },
                &c,
            )
            .unwrap();
            assert_eq!(late.reply["accepted"], false);
            assert!(late.records.is_empty() && late.external_intents.is_empty());
            assert_eq!(
                instances::project(&late.state, instances::by_id(&late.state, &id).unwrap()),
                before
            );
            s = late.state;
        }
    }
    instances::validate(&s).unwrap();
}
