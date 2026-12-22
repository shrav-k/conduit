//! A disposable, founded installation. Only the provider channel is doubled.
use super::*;
use conduit_controller::{admission, machines};
use parity::post;
use signed_act::{answer, operation, proof, signature};

const PIN: &str = "review-only-runtime";
const ADMIT: &str = "admit-machine.v1";
const REFUSE: &str = "refuse-machine.v1";

struct Provider(&'static str);

impl GuestReader for Provider {
    fn read(&self, challenge: &HostChallenge) -> Option<HostResponse> {
        Some(challenge.bind(admission::RuntimeReading {
            host: challenge.host().into(),
            guest: challenge.guest().into(),
            runtime: self.0.into(),
            channel: "local".into(),
            completed: vec!["host-runtime".into()],
        }))
    }
}

fn request<'a>(
    ctx: &'a Context,
    root: &'a Principal,
    op: &'a Operation,
    key: Option<&'a str>,
) -> Confirmation<'a> {
    Confirmation {
        context: ctx,
        who: root,
        operation: op,
        key,
    }
}

fn report(w: &mut Writer<'_>, ctx: &Context, guest: &str, runtime: &str, confirm: bool) -> Value {
    let data = json!({"os":"linux","arch":"arm64","reachable":true,"runtimeIdentity":runtime,
        "hostname":"review-only-host","neighbors":[{"id":"shared"}],"socketHolders":[{"id":"holder"}]});
    let facts = data
        .as_object()
        .unwrap()
        .iter()
        .map(|(name, value)| machines::Fact {
            name: name.clone(),
            value: value.clone(),
            observed_at: timestamp(now()),
        })
        .collect::<Vec<_>>();
    let issued = w
        .observe_guest(
            ctx,
            guest,
            confirm.then_some(admission::Confirmation::default()),
            now(),
        )
        .unwrap();
    let ticket = serde_json::from_value(issued["observation"].clone()).unwrap();
    let reply = w
        .report_guest(
            ctx,
            &ticket,
            issued["provider"].as_str().unwrap(),
            &facts,
            now(),
        )
        .unwrap();
    assert_eq!(reply["accepted"], true, "{reply}");
    reply
}

fn setup(lab: &mut Lab, ctx: &Context, marked: bool) -> (String, String) {
    let mut w = lab.writer();
    found(&mut w, ctx);
    let who = authenticated(&mut w, "primary").unwrap();
    let mut docs: Vec<Value> = serde_json::from_str(include_str!(
        "../../../../../../conformance/conventions/machines/reported-facts/objects.json"
    ))
    .unwrap();
    docs.truncate(2);
    docs[1]["host"] = json!("machine-a");
    docs[1]["exclusive"] = json!(marked);
    docs.insert(
        0,
        json!({"apiVersion":"github.com/shrav-k/conduit/v0","kind":"Type",
        "metadata":{"name":"lab-containers.v1"},"spec":{"family":"Machine","kind":"container-host",
        "platforms":["linux/arm64"],"isolation":"container"}}),
    );
    let register = operation(
        "register.v1",
        json!({"manifest":{"apiVersion":"github.com/shrav-k/conduit/v0",
        "address":"example.org/test/admission"},"documents":docs}),
    );
    let reply = w
        .invoke(request(ctx, &who, &register, None), None, None, now(), None)
        .unwrap();
    assert_eq!(
        dispatch::meta(&reply, ctx, "outcome"),
        "succeeded",
        "{reply}"
    );
    let s = w.store.snapshot().unwrap();
    let guest = s
        .objects
        .iter()
        .find(|o| o["name"] == "lab-guest" && o["kind"] == "Machine")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        report(&mut w, ctx, &guest, PIN, false)
            .get("pendingAction")
            .is_none()
    );
    let id = report(&mut w, ctx, &guest, PIN, true)["pendingAction"][0]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        report(&mut w, ctx, &guest, PIN, true)["pendingAction"],
        json!([id])
    );
    w.attach_guest_reader(Arc::new(Provider(PIN)));
    (guest, id)
}

fn private(w: &mut Writer<'_>, who: &Principal, id: &str) -> Value {
    w.private_evidence(who, &json!({"action":id}), now())
        .unwrap()
}

fn read_and_sign(
    w: &mut Writer<'_>,
    ctx: &Context,
    who: &Principal,
    op: &Operation,
    key: Option<&str>,
) -> Value {
    private(w, who, op.inputs["action"].as_str().unwrap());
    let asked = w.ask(request(ctx, who, op, key), now()).unwrap();
    let good = answer(&asked, &key_id(w, "first"), "first", "approve");
    w.answer(ctx, who, good, now()).unwrap();
    asked
}

#[test]
fn guest_expiry_is_in_the_observation_or_evidence_read_commit() {
    for observe in [false, true] {
        on_store(|lab, c| {
            let (guest, id) = setup(lab, c, false);
            let before = lab.state();
            let deadline = before.pending_actions[&id]["action"]["expiry"]
                .as_str()
                .unwrap()
                .parse::<Time>()
                .unwrap();
            let mut w = lab.writer();
            if observe {
                let issued = w.observe_guest(c, &guest, None, deadline).unwrap();
                assert!(issued["observation"]["id"].is_string());
            } else {
                let root = authenticated(&mut w, "primary").unwrap();
                let history = w
                    .private_evidence(&root, &json!({"action":id}), deadline)
                    .unwrap();
                assert!(
                    history["items"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .all(|i| i["current"] == false)
                );
            }
            lab.reopen();
            let after = lab.state();
            assert_eq!(
                after.pending_actions[&id]["action"]["answer"]["value"],
                "expired"
            );
            let changes = &after.journal[before.journal.len()..];
            assert_eq!(
                changes
                    .iter()
                    .filter(|e| e.kind == "pending-answered" && e.change == json!({"action":id}))
                    .count(),
                1,
                "observe={observe}"
            );
            if !observe {
                let record = after.records.last().unwrap();
                assert_eq!(record["type"], "evidence-read");
                assert!(
                    changes
                        .iter()
                        .any(|e| e.kind == "record" && e.change["record"] == record["id"])
                );
            }
        });
    }
}

#[test]
fn guest_portable_read_stages_its_evidence_record() {
    on_store(|lab, c| {
        let (_, id) = setup(lab, c, false);
        let mut w = lab.writer();
        let root = authenticated(&mut w, "primary").unwrap();
        let ids = json!({"client":root.client(),"key":key_id(&w,"first"),
            "interface":ROOT,"controller":input()["trustDomain"]});
        let mut clients =
            portable::Clients::fixture(&ids, PEER, signer("primary"), signer("first"));
        let before = lab.state();
        let mut trial = Transition::empty((*before).clone());
        let draws = (1..=8).map(|i| format!("read-{i}")).collect();
        clients
            .exchange(c, &timestamp(now()), 1, draws)
            .unwrap()
            .machine_evidence(&mut trial, &id)
            .unwrap();
        let s = &mut trial.state;
        assert_eq!(s.records.len(), before.records.len() + 1);
        let record = s.records.last().unwrap()["id"].clone();
        assert_eq!(s.records.last().unwrap()["type"], "evidence-read");
        assert_eq!(s.journal, before.journal);
        conduit_controller::feed::finalize(s, trial.feed, 1, || uuid::Uuid::new_v4().to_string())
            .unwrap();
        assert_eq!(
            s.journal[before.journal.len()..]
                .iter()
                .filter(|e| e.kind == "record" && e.change["record"] == record)
                .count(),
            1
        );
    });
}

#[test]
fn guest_disconnected_host_blocks_signed_admission_but_allows_signed_refusal() {
    on_store(|lab, c| {
        let (guest, id) = setup(lab, c, false);
        let mut w = lab.writer();
        let who = authenticated(&mut w, "primary").unwrap();
        let key = key_id(&w, "first");
        w.prove_guest(&id, now()).unwrap();
        let op = operation(ADMIT, json!({"action":id}));
        let signed = read_and_sign(&mut w, c, &who, &op, None);
        w.update(|s| {
            let host = &s.pending_actions[&id]["snapshot"]["host"];
            s.objects.iter_mut().find(|m| m["id"] == *host).unwrap()["status"]["disconnected"] =
                json!(true);
            Ok(())
        })
        .unwrap();
        let before = w.store.snapshot().unwrap();
        let reply = w
            .invoke(
                request(c, &who, &op, None),
                proof(&signed),
                None,
                now(),
                None,
            )
            .unwrap();
        assert_eq!(dispatch::meta(&reply, c, "reason"), "unavailable");
        let diagnostic = &reply["structuredContent"]["diagnostics"][0];
        assert_eq!(diagnostic["ruleId"], "MCH-025");
        assert!(
            diagnostic["message"]["text"]
                .as_str()
                .unwrap()
                .contains("host is unavailable")
        );
        let open = w.store.snapshot().unwrap();
        assert!(open.pending_actions[&id]["action"].get("answer").is_none());
        assert_eq!(open.pending_actions[&id], before.pending_actions[&id]);
        assert_eq!(machines::admitted_runtime(&open, &guest), None);

        let refuse = operation(REFUSE, json!({"action":id}));
        let signed = read_and_sign(&mut w, c, &who, &refuse, None);
        let shown = w.store.snapshot().unwrap();
        let reply = w
            .invoke(
                request(c, &who, &refuse, None),
                proof(&signed),
                None,
                now(),
                None,
            )
            .unwrap();
        assert_eq!(dispatch::meta(&reply, c, "outcome"), "succeeded", "{reply}");
        lab.reopen();
        let s = lab.state();
        let entry = &s.pending_actions[&id];
        assert_eq!(entry["action"]["answer"]["value"], "refused");
        let answer = s.records[shown.records.len()..]
            .iter()
            .find(|r| r["type"] == "pending-action-answered")
            .unwrap();
        assert_eq!(answer["subject"], guest);
        let data = &answer["data"];
        assert_eq!(data["answer"], entry["action"]);
        assert_eq!(data["client"]["id"], who.client());
        assert_eq!(data["approvingClient"], who.client());
        assert_eq!(data["confirmer"], key);
        assert_eq!(data["check"], "confirmed");
        assert!(!answer.to_string().contains("fingerprint"));
        let reviewed = &shown.pending_actions[&id];
        let digest = &reviewed["readers"][who.client()]["digest"];
        assert!(digest.is_string());
        assert_eq!(entry["decision"]["review"]["digest"], *digest);
        assert_eq!(entry["snapshot"], reviewed["snapshot"]);
        assert!(reviewed["proof"]["response"].is_object());
        assert_eq!(entry["proof"], reviewed["proof"]);
        assert!(!entry.to_string().contains("fingerprint"));
        assert!(entry.get("spent").is_none());
        assert_eq!(
            s.journal
                .iter()
                .filter(|e| e.kind == "pending-answered" && e.change == json!({"action":id}))
                .count(),
            1
        );
        assert_eq!(s.instances, before.instances);
        assert_eq!(s.objects, before.objects);
        assert_eq!(machines::admitted_runtime(&s, &guest), None);
    });
}

#[test]
fn guest_reader_cannot_replay_a_reading_for_the_same_host_guest_and_runtime() {
    // Return the first challenge's answer even when asked to read for a fresh one.
    struct Replay(Mutex<Vec<HostChallenge>>);
    impl GuestReader for Replay {
        fn read(&self, challenge: &HostChallenge) -> Option<HostResponse> {
            let mut seen = self.0.lock().unwrap();
            seen.push(challenge.clone());
            Provider(PIN).read(&seen[0])
        }
    }

    on_store(|lab, c| {
        let (guest, id) = setup(lab, c, false);
        let mut w = lab.writer();
        let reader = Arc::new(Replay(Mutex::new(vec![])));
        w.attach_guest_reader(reader.clone());
        w.prove_guest(&id, now()).unwrap();
        let first = w.store.snapshot().unwrap();
        let rejection = w.prove_guest(&id, now()).unwrap_err();
        assert!(rejection.starts_with("MCH-026"));
        assert!(first == w.store.snapshot().unwrap());

        w.attach_guest_reader(Arc::new(Provider(PIN)));
        w.prove_guest(&id, now()).unwrap();
        let current = w.store.snapshot().unwrap();
        let who = authenticated(&mut w, "primary").unwrap();
        let op = operation(ADMIT, json!({"action":id}));
        let issue = read_and_sign(&mut w, c, &who, &op, None);
        w.attach_guest_reader(reader.clone());
        let reply = w
            .invoke(
                request(c, &who, &op, None),
                proof(&issue),
                None,
                now(),
                None,
            )
            .unwrap();
        assert_eq!(dispatch::meta(&reply, c, "reason"), "conflict");
        assert_eq!(
            reply["structuredContent"]["diagnostics"][0]["ruleId"],
            "MCH-026"
        );
        assert_eq!(
            machines::admitted_runtime(&w.store.snapshot().unwrap(), &guest),
            None
        );

        let seen = reader.0.lock().unwrap();
        assert_eq!(seen.len(), 3);
        for ch in seen.iter() {
            assert_eq!(ch.host(), first.pending_actions[&id]["snapshot"]["host"]);
            assert_eq!(ch.guest(), guest);
            assert_eq!(ch.runtime(), PIN);
        }
        assert!(seen[0].nonce() != seen[1].nonce());
        assert!(seen[0].nonce() == first.pending_actions[&id]["proof"]["challenge"]["nonce"]);
        assert!(seen[2].nonce() == current.pending_actions[&id]["proof"]["challenge"]["nonce"]);
        assert!(seen[0].nonce() != seen[2].nonce());
    });
}

#[tokio::test]
async fn guest_http_review_dispatch_refusal_history_and_purge() {
    let mut lab = Lab::new(crate::store_checks::selected().0);
    let c = console::tests::context();
    let (g, id) = setup(&mut lab, &c, true);
    let arg = json!({"action":id});
    let key = key_id(&lab.writer(), "first");
    let initial = lab.state().objects.len();
    let ids = post(&mut lab, &c, "/client/inbox", json!({}), None, 200).await;
    assert_eq!(ids, json!({"actions":[id]}));
    let detail = post(&mut lab, &c, "/client/inbox", arg.clone(), None, 200).await;
    assert_eq!(
        detail["answers"],
        json!([{"operation":ADMIT,"route":"management","allowedAnswers":[]},
        {"operation":REFUSE,"route":"management","allowedAnswers":[]}])
    );
    assert!(!detail.to_string().contains("review-only"));
    let view = post(
        &mut lab,
        &c,
        "/operations/inspect.v1",
        json!({"object":{"kind":"Machine","name":"lab-guest"}}),
        None,
        200,
    )
    .await;
    assert_eq!(view["status"]["pending"][0]["evidence"], json!([]));
    assert!(view["status"]["pending"][0].get("answerState").is_none());
    assert!(!view.to_string().contains("review-only"));
    for name in [ADMIT, REFUSE] {
        let path = format!("/operations/{name}");
        let unsigned = post(&mut lab, &c, &path, arg.clone(), None, 403).await;
        assert_eq!(unsigned["diagnostic"]["ruleId"], "CNF-001");
        for bad in [
            json!({"enrollment":"pending"}),
            json!({"machine":"guest","enrollment":"pending"}),
            json!({"action":id,"fingerprint":"wrong"}),
            json!({"action":id,"proof":true}),
        ] {
            post(&mut lab, &c, &path, bad, None, 400).await;
        }
    }
    let at = lab.state().records.len();
    let unknown = post(
        &mut lab,
        &c,
        "/client/evidence",
        json!({"action":"missing"}),
        None,
        403,
    )
    .await;
    assert_eq!(unknown["diagnostic"]["ruleId"], "PND-017");
    assert!(unknown["detail"].as_str().unwrap().contains("No repair"));
    assert_eq!(lab.state().records.len(), at + 1);
    let show = post(&mut lab, &c, "/client/evidence", arg.clone(), None, 200).await;
    assert!(show.to_string().contains(PIN));
    let ask = json!({"operation":REFUSE,"route":"management","inputs":arg});
    let issued = post(&mut lab, &c, "/client/challenge", ask, None, 200).await;
    assert!(!issued.to_string().contains("review-only"));
    post(
        &mut lab,
        &c,
        "/client/answer",
        answer(&issued, &key, "first", "approve"),
        None,
        200,
    )
    .await;
    assert!(
        lab.state().pending_actions[&id]["action"]
            .get("answer")
            .is_none()
    );
    post(
        &mut lab,
        &c,
        "/operations/refuse-machine.v1",
        arg.clone(),
        proof(&issued),
        200,
    )
    .await;
    assert_eq!(
        lab.state().pending_actions[&id]["action"]["answer"]["value"],
        "refused"
    );
    assert_eq!(machines::admitted_runtime(&lab.state(), &g), None);
    let history = post(&mut lab, &c, "/client/evidence", arg.clone(), None, 200).await;
    assert!(
        history["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["current"] == false)
    );
    let fresh = report(&mut lab.writer(), &c, &g, PIN, true)["pendingAction"][0]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(id, fresh);
    lab.writer().prove_guest(&fresh, now()).unwrap();
    let args = json!({"action":fresh});
    let evidence = post(&mut lab, &c, "/client/evidence", args.clone(), None, 200).await;
    assert!(
        evidence["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["current"] == true && e["item"]["value"]["response"]["channel"] == "local")
    );
    let issue = post(
        &mut lab,
        &c,
        "/client/challenge",
        json!({"operation":ADMIT,"route":"management","inputs":args}),
        None,
        200,
    )
    .await;
    assert_eq!(issue["challenge"]["requiredKeyClass"], "any");
    assert_eq!(issue["challenge"]["destroysData"], false);
    assert!(
        issue["challenge"]["prompt"]
            .as_str()
            .unwrap()
            .contains("\"exclusive\":true")
    );
    assert!(!issue.to_string().contains("review-only"));
    let signed = answer(&issue, &key, "first", "approve");
    post(&mut lab, &c, "/client/answer", signed.clone(), None, 200).await;
    post(&mut lab, &c, "/client/answer", signed, None, 403).await;
    let at = lab.state().records.len();
    post(
        &mut lab,
        &c,
        "/operations/admit-machine.v1",
        args.clone(),
        proof(&issue),
        200,
    )
    .await;
    let s = lab.state();
    assert_eq!(s.objects.len(), initial);
    assert_eq!(machines::admitted_runtime(&s, &g), Some(PIN));
    let trace = &s.records[at..];
    let events = trace
        .iter()
        .map(|r| r["type"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        events,
        [
            "access-decision",
            "invocation-dispatched",
            "object-change",
            "pending-action-answered",
            "invocation-ended",
            "request-ended"
        ]
    );
    let data = &trace[3]["data"];
    assert_eq!(data["answer"]["evidence"], json!([]));
    assert_eq!(data["invocation"], trace[1]["data"]["invocation"]);
    for index in [1, 4, 5] {
        assert_eq!(trace[index]["data"]["pendingAction"], json!([fresh]));
        assert!(trace[index]["data"].get("inputs").is_none());
    }
    assert_eq!(data["client"]["id"], issue["challenge"]["requester"]);
    assert_eq!(data["confirmer"], key);
    assert_eq!(data["channel"], "local");
    assert_eq!(data["answer"]["answer"]["value"], "admitted");
    assert!(!json!(trace).to_string().contains("review-only"));
    assert!(
        s.pending_actions
            .values()
            .any(|e| e["action"]["kind"] == "notice")
    );
    let replay = post(
        &mut lab,
        &c,
        "/operations/admit-machine.v1",
        args.clone(),
        proof(&issue),
        403,
    )
    .await;
    assert_eq!(replay["diagnostic"]["ruleId"], "CNF-001");
    for scope in ["full", "filtered"] {
        let out = post(
            &mut lab,
            &c,
            "/client/export",
            json!({"scope":scope}),
            None,
            200,
        )
        .await;
        assert!(!out.to_string().contains("review-only"));
        assert!(
            out["records"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|r| r["type"] == "pending-action-answered")
                .all(|r| r["data"]["answer"]["evidence"] == json!([]))
        );
    }
    let purge = json!({"before":"2030-01-01T00:00:01Z"});
    post(
        &mut lab,
        &c,
        "/operations/purge.v1",
        purge.clone(),
        None,
        403,
    )
    .await;
    let issue = post(
        &mut lab,
        &c,
        "/client/challenge",
        json!({"operation":"purge.v1","route":"management","inputs":purge}),
        None,
        200,
    )
    .await;
    assert_eq!(issue["challenge"]["requiredKeyClass"], "hardware");
    post(
        &mut lab,
        &c,
        "/client/answer",
        answer(&issue, &key, "first", "approve"),
        None,
        200,
    )
    .await;
    post(
        &mut lab,
        &c,
        "/operations/purge.v1",
        purge,
        proof(&issue),
        200,
    )
    .await;
    lab.reopen();
    assert!(
        !lab.state()
            .records
            .iter()
            .any(|r| r["type"] == "pending-action-answered")
    );
    assert_eq!(machines::admitted_runtime(&lab.state(), &g), Some(PIN));
    assert_eq!(
        history,
        post(&mut lab, &c, "/client/evidence", arg, None, 200).await
    );
    let past = post(&mut lab, &c, "/client/evidence", args, None, 200).await;
    assert!(
        past["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["current"] == false)
    );
}

#[test]
fn guest_changed_reports_void_approval_and_live_substitution_cannot_spend() {
    on_store(|lab, c| {
        let (g, id) = setup(lab, c, false);
        let mut w = lab.writer();
        let who = authenticated(&mut w, "primary").unwrap();
        let op = operation(ADMIT, json!({"action":id}));
        let req = || request(c, &who, &op, None);
        let missing = read_and_sign(&mut w, c, &who, &op, None);
        let failed = w.invoke(req(), proof(&missing), None, now(), None).unwrap();
        assert_eq!(dispatch::meta(&failed, c, "reason"), "invalid");
        assert_eq!(
            failed["structuredContent"]["diagnostics"][0]["ruleId"],
            "MCH-026"
        );
        w.prove_guest(&id, now()).unwrap();
        let old = w.ask(req(), now()).unwrap();
        assert!(
            old["challenge"]["prompt"]
                .as_str()
                .unwrap()
                .contains("\"exclusive\":false")
        );
        let approval = answer(&old, &key_id(&w, "first"), "first", "approve");
        assert!(w.answer(c, &who, approval.clone(), now()).is_err());
        private(&mut w, &who, &id);
        w.answer(c, &who, approval, now()).unwrap();
        report(&mut w, c, &g, "other", false);
        report(&mut w, c, &g, PIN, false);
        let stale = w.invoke(req(), proof(&old), None, now(), None).unwrap();
        assert_eq!(
            stale["structuredContent"]["diagnostics"][0]["ruleId"],
            "CNF-001"
        );
        w.prove_guest(&id, now()).unwrap();
        let current = read_and_sign(&mut w, c, &who, &op, Some("current"));
        w.attach_guest_reader(Arc::new(Provider("other")));
        let req = || request(c, &who, &op, Some("current"));
        let changed = w.invoke(req(), proof(&current), None, now(), None).unwrap();
        assert_eq!(dispatch::meta(&changed, c, "reason"), "refused");
        assert_eq!(
            changed["structuredContent"]["diagnostics"][0]["ruleId"],
            "CNF-001"
        );
        assert!(
            changed["structuredContent"]["diagnostics"][0]["message"]["text"]
                .as_str()
                .unwrap()
                .contains("Review a fresh observation")
        );
        let s = w.store.snapshot().unwrap();
        assert_eq!(machines::admitted_runtime(&s, &g), None);
        assert!(s.pending_actions[&id].get("spent").is_none());
        assert!(
            !s.trust
                .active()
                .unwrap()
                .approvals
                .contains_key(current["challenge"]["challengeId"].as_str().unwrap())
        );
        w.attach_guest_reader(Arc::new(Provider(PIN)));
        let replay = w.invoke(req(), proof(&current), None, now(), None).unwrap();
        assert_eq!(
            replay["structuredContent"]["diagnostics"][0]["ruleId"],
            "CNF-001"
        );
    })
}

#[test]
fn guest_atomic_write_lost_reply_lookup_and_closed_action() {
    on_store(|lab, c| {
        let (g, id) = setup(lab, c, false);
        let mut w = lab.writer();
        let who = authenticated(&mut w, "primary").unwrap();
        w.prove_guest(&id, now()).unwrap();
        let op = operation(ADMIT, json!({"action":id}));
        let req = || request(c, &who, &op, Some("once"));
        let issue = read_and_sign(&mut w, c, &who, &op, Some("once"));
        assert!(w.ask(req(), now()).unwrap_err().starts_with("OPS-032"));
        let before = w.store.snapshot().unwrap();
        w.store.fault.replace(Some(WriteFault::Write));
        assert!(
            w.invoke(req(), proof(&issue), Some("saved"), now(), None)
                .is_err()
        );
        assert_eq!(before, w.store.snapshot().unwrap());
        let accepted = w
            .invoke(req(), proof(&issue), Some("saved"), now(), None)
            .unwrap();
        assert_eq!(dispatch::meta(&accepted, c, "outcome"), "succeeded");
        lab.reopen();
        let s = lab.state();
        let result = task::lookup(&s, c, &who, &json!({"correlation":"saved"}), now()).unwrap();
        assert_eq!(
            dispatch::meta(&accepted, c, "invocation"),
            &result["invocation"]
        );
        assert!(!result.to_string().contains("review-only"));
        assert_eq!(machines::admitted_runtime(&s, &g), Some(PIN));
        let mut w = lab.writer();
        let repeat = w.invoke(req(), None, None, now(), None).unwrap();
        assert_eq!(
            dispatch::meta(&repeat, c, "invocation"),
            &result["invocation"]
        );
        assert!(!repeat.to_string().contains("review-only"));
        let changed = operation(REFUSE, json!({"action":id}));
        let conflict = w
            .invoke(
                request(c, &who, &changed, Some("once")),
                None,
                None,
                now(),
                None,
            )
            .unwrap();
        assert_eq!(
            conflict["structuredContent"]["diagnostics"][0]["ruleId"],
            "OPS-010"
        );
        let closed = read_and_sign(&mut w, c, &who, &op, None);
        let denied = w
            .invoke(
                request(c, &who, &op, None),
                proof(&closed),
                None,
                now(),
                None,
            )
            .unwrap();
        assert_eq!(
            denied["structuredContent"]["diagnostics"][0]["ruleId"],
            "PND-003"
        );
        assert_eq!(
            lab.state()
                .records
                .iter()
                .filter(|r| r["type"] == "pending-action-answered")
                .count(),
            1
        );
    })
}

#[test]
fn guest_decisions_and_report_share_one_writer() {
    for (race_report, first) in [(false, 0), (false, 1), (true, 0), (true, 1)] {
        on_store(|lab, c| {
            let (g, id) = setup(lab, c, false);
            let mut w = lab.writer();
            let who = authenticated(&mut w, "primary").unwrap();
            w.prove_guest(&id, now()).unwrap();
            let ops = [ADMIT, REFUSE].map(|name| operation(name, json!({"action":id})));
            let approvals = ops
                .each_ref()
                .map(|op| read_and_sign(&mut w, c, &who, op, None));
            let outcomes = lab.race_with_first(Some(first), |i, w| {
                if race_report && i == 1 {
                    report(w, c, &g, "changed", false)
                } else {
                    w.invoke(
                        request(c, &who, &ops[i], None),
                        proof(&approvals[i]),
                        None,
                        now(),
                        None,
                    )
                    .unwrap()
                }
            });
            lab.reopen();
            let s = lab.state();
            let admitted = dispatch::meta(&outcomes[0], c, "outcome") == "succeeded";
            assert_eq!(admitted, first == 0);
            assert_eq!(
                machines::admitted_runtime(&s, &g),
                (admitted && !race_report).then_some(PIN)
            );
            let count = s
                .records
                .iter()
                .filter(|r| r["type"] == "pending-action-answered")
                .count();
            assert_eq!(count, usize::from(!race_report || admitted));
            if !race_report {
                assert_ne!(
                    admitted,
                    dispatch::meta(&outcomes[1], c, "outcome") == "succeeded"
                );
            }
            if !race_report || !admitted {
                assert_eq!(
                    outcomes[usize::from(admitted)]["structuredContent"]["diagnostics"][0]["ruleId"],
                    "CNF-001"
                );
            }
        })
    }
}

#[test]
fn guest_signed_pick_needs_review_and_only_requester_can_commit() {
    on_store(|lab, c| {
        let (_, id) = setup(lab, c, false);
        let mut w = lab.writer();
        let root = authenticated(&mut w, "primary").unwrap();
        admit(&mut w, &root, "other");
        let other = authenticated(&mut w, "other").unwrap();
        enroll(&mut w, &other, "software", false);
        let key = key_id(&w, "software");
        w.prove_guest(&id, now()).unwrap();
        let op = operation(ADMIT, json!({"action":id}));
        let req = || request(c, &root, &op, None);
        let issue = w.ask(req(), now()).unwrap();
        let choose = |ask: &Value, pick: Option<Value>| {
            let mut signed = answer(ask, &key, "software", "approve");
            signed["client"] = json!(other.client());
            if let Some(number) = pick {
                signed["pick"] = number;
            }
            signature(&mut signed, "software", "answer-v1");
            signed
        };
        let correct = |ask: &Value| choose(ask, Some(ask["matchNumber"].clone()));
        private(&mut w, &root, &id);
        assert!(w.answer(c, &other, correct(&issue), now()).is_err());
        private(&mut w, &other, &id);
        assert!(w.answer(c, &other, choose(&issue, None), now()).is_err());
        let wrong = if issue["matchNumber"] == "123" {
            "456"
        } else {
            "123"
        };
        assert!(
            w.answer(c, &other, choose(&issue, Some(json!(wrong))), now())
                .is_err()
        );
        assert!(w.answer(c, &other, correct(&issue), now()).is_err());
        let deny = answer(&issue, &key_id(&w, "first"), "first", "deny");
        w.answer(c, &root, deny, now()).unwrap();
        assert!(
            w.store.snapshot().unwrap().pending_actions[&id]["action"]
                .get("answer")
                .is_none()
        );
        let second = w.ask(req(), now()).unwrap();
        w.answer(c, &other, correct(&second), now()).unwrap();
        let stolen = w
            .invoke(
                request(c, &other, &op, None),
                proof(&second),
                None,
                now(),
                None,
            )
            .unwrap();
        assert_eq!(
            stolen["structuredContent"]["diagnostics"][0]["ruleId"],
            "CNF-001"
        );
        let success = w.invoke(req(), proof(&second), None, now(), None).unwrap();
        assert_eq!(dispatch::meta(&success, c, "outcome"), "succeeded");
        let s = lab.state();
        let data = &s
            .records
            .iter()
            .find(|r| r["type"] == "pending-action-answered")
            .unwrap()["data"];
        assert_eq!(data["approvingClient"], other.client());
        assert_eq!(data["client"]["id"], root.client());
        assert_eq!(data["confirmer"], key);
        assert_eq!(data["keyClass"], "software");
    })
}

#[test]
fn guest_review_is_private_and_cut_on_freeze() {
    on_store(|lab, c| {
        let (_, id) = setup(lab, c, false);
        let mut w = lab.writer();
        let root = authenticated(&mut w, "primary").unwrap();
        let key = key_id(&w, "first");
        viewer_path(&mut w, "viewer", "viewer-management");
        let viewer = invitations::delegated(&mut w, &root, &key, "viewer", "phone");
        let query = json!({"action":id});
        let state = w.store.snapshot().unwrap();
        let authority = state.trust.active().unwrap();
        viewer.recheck(&state).unwrap();
        assert_ne!(viewer.interface(), authority.root);
        assert_eq!(
            invitation::admission_reader(authority, &root, None).unwrap(),
            root.client()
        );
        assert!(
            invitation::admission_reader(authority, &viewer, None)
                .unwrap_err()
                .starts_with("PND-017")
        );
        assert!(admission::evidence(&state, &id, root.client(), &timestamp(now())).is_some());
        assert!(admission::evidence(&state, &id, viewer.client(), &timestamp(now())).is_none());
        // Losing the last qualifying key changes the signed action detail,
        // independently of the operation grant and client admission.
        let mut no_key = (*w.store.snapshot().unwrap()).clone();
        let identity = dispatch::identity(&no_key, &root).unwrap();
        no_key.trust.active_mut().unwrap().keys.clear();
        let detail =
            conduit_controller::records::inbox(&no_key, c, &identity, &timestamp(now()), Some(&id))
                .unwrap();
        assert_eq!(detail["state"], "awaiting-enrollment");
        assert_eq!(detail["answers"].as_array().unwrap().len(), 2);
        let at = w.store.snapshot().unwrap().records.len();
        let denial = w.private_evidence(&viewer, &query, now()).unwrap_err();
        assert!(denial.starts_with("PND-017"));
        assert_eq!(
            denial,
            w.private_evidence(&viewer, &json!({"action":"missing"}), now())
                .unwrap_err()
        );
        let s = w.store.snapshot().unwrap();
        let events = &s.records[at..];
        assert_eq!(events.len(), 2);
        assert!(
            events
                .iter()
                .all(|r| r["type"] == "evidence-read" && r["data"]["reason"] == "refused")
        );
        assert_eq!(events[0]["data"]["pendingAction"], json!([id]));
        assert!(!json!(events).to_string().contains("review-only"));
        // Even the full management operation list cannot confer reservation.
        for name in [ADMIT, REFUSE] {
            for target in [id.as_str(), "missing"] {
                let op = operation(name, json!({"action":target}));
                let denied = w
                    .invoke(request(c, &viewer, &op, None), None, None, now(), None)
                    .unwrap();
                assert_eq!(
                    denied["structuredContent"]["diagnostics"][0]["ruleId"],
                    "ACC-032"
                );
            }
        }
        let inspect = operation(
            "inspect.v1",
            json!({"object":{"kind":"Machine","name":"lab-guest"}}),
        );
        let list = operation("list.v1", json!({"kind":"Machine"}));
        for (op, path) in [(&inspect, "/status/pending"), (&list, "/pending")] {
            let view = w
                .invoke(request(c, &viewer, op, None), None, None, now(), None)
                .unwrap();
            assert_eq!(dispatch::meta(&view, c, "outcome"), "succeeded");
            let pending = view["structuredContent"].pointer(path).unwrap();
            assert_eq!(pending[0]["id"], id);
            assert_eq!(pending[0]["state"], "pending");
            assert_eq!(pending[0].as_object().unwrap().len(), 5);
            assert!(pending[0].get("evidence").is_none());
            assert!(dispatch::meta(&view, c, "unanswered").is_null());
            assert!(!view.to_string().contains("review-only"));
        }
        admit(&mut w, &root, "other");
        let other = authenticated(&mut w, "other").unwrap();
        let before = w.store.snapshot().unwrap();
        w.store.fault.replace(Some(WriteFault::Write));
        assert!(w.private_evidence(&other, &query, now()).is_err());
        assert_eq!(before, w.store.snapshot().unwrap());
        let response = private(&mut w, &other, &id);
        let guard = reads::Read::evidence(&query, &response).unwrap().unwrap();
        guard
            .check(&w.store.snapshot().unwrap(), c, &other, now())
            .unwrap();
        signed(&mut w, &root, &key, Change::Freeze(other.client())).unwrap();
        assert!(
            guard
                .check(&w.store.snapshot().unwrap(), c, &other, now())
                .is_err()
        );
        assert!(w.private_evidence(&other, &query, now()).is_err());
    })
}

#[test]
fn guest_rechecks_grant_and_signer_after_approval() {
    for revoke in [false, true] {
        on_store(|lab, c| {
            let (g, id) = setup(lab, c, false);
            let mut w = lab.writer();
            let root = authenticated(&mut w, "primary").unwrap();
            let first = key_id(&w, "first");
            enroll(&mut w, &root, "software", false);
            let key = key_id(&w, "software");
            w.prove_guest(&id, now()).unwrap();
            private(&mut w, &root, &id);
            let op = operation(ADMIT, json!({"action":id}));
            let req = || request(c, &root, &op, Some("signed"));
            let issue = w.ask(req(), now()).unwrap();
            let signed_fields = answer(&issue, &key, "software", "approve");
            let mut extra = signed_fields.clone();
            extra["pick"] = Value::Null;
            assert!(w.answer(c, &root, extra, now()).is_err());
            for field in [
                "actHash",
                "requester",
                "nonce",
                "promptRef",
                "expires",
                "client",
                "keyId",
                "challengeId",
            ] {
                let mut changed = signed_fields.clone();
                changed[field] = json!("different");
                signature(&mut changed, "software", "answer-v1");
                assert!(w.answer(c, &root, changed, now()).is_err(), "{field}");
            }
            w.answer(c, &root, signed_fields, now()).unwrap();
            if revoke {
                signed(
                    &mut w,
                    &root,
                    &first,
                    Change::Revoke {
                        key: &key,
                        reason: "loss",
                        since: None,
                    },
                )
                .unwrap();
            } else {
                w.update(|state| {
                    state
                        .objects
                        .iter_mut()
                        .find(|g| g["id"] == MANAGEMENT)
                        .unwrap()["revision"] = json!("changed");
                    Ok(())
                })
                .unwrap();
            }
            let denied = w.invoke(req(), proof(&issue), None, now(), None).unwrap();
            assert_eq!(
                denied["structuredContent"]["diagnostics"][0]["ruleId"],
                "CNF-001"
            );
            assert_eq!(machines::admitted_runtime(&lab.state(), &g), None);
            assert!(
                lab.state().pending_actions[&id]["action"]
                    .get("answer")
                    .is_none()
            );
        })
    }
}
