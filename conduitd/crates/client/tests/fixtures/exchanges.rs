//! Synthetic peers exercise the public methods. No real store or installation.
use super::*;
use crate::{
    challenge::Acknowledged,
    confirmer_key::{Decision, tests::test_signer},
    exchange::{EvidenceFor, Private, Scope},
    join::{Custody, Purpose, Reservation},
    operation::{Id, RemoveClient, TaskId},
    request_key::tests::synthetic_for,
    task::{Action, Response as Answer, Update},
};
use serde_json::{Value, json};

fn selected(base: &Client, client: &str, interface: &str) -> Client {
    let mut c = Client::new(&base.path, synthetic_for(client, interface)).unwrap();
    c.authenticate = authenticate;
    c
}
fn id(v: &Value) -> Id {
    v.as_str().unwrap().parse().unwrap()
}
fn vector(bytes: &str) -> Value {
    serde_json::from_str(bytes).unwrap()
}
fn confirmation() -> Value {
    vector(include_str!(
        "../../../../../conduitd/vectors/client/confirmation.json"
    ))
}

async fn response(io: &mut UnixStream, status: u16, headers: &Value, body: &Value) {
    let mut fields = String::new();
    for (key, v) in headers.as_object().unwrap() {
        if key != "WWW-Authenticate" {
            fields.push_str(&format!("{key}: {}\r\n", v.as_str().unwrap()));
        }
    }
    let data = body.to_string();
    let msg = format!(
        "HTTP/1.1 {status} Reply\r\n{}{fields}Content-Length: {}\r\n\r\n{data}",
        nonce("installation", '2'),
        data.len()
    );
    io.write_all(msg.as_bytes()).await.unwrap();
    io.shutdown().await.unwrap();
}

async fn success(io: &mut UnixStream, actor: Option<&str>, body: &Value) {
    let mut h = json!({"Content-Type":"application/json","Cache-Control":"no-store","Conduit-Outcome":"succeeded"});
    if let Some(a) = actor {
        h["Conduit-Interface"] = json!(encode(a).unwrap())
    }
    response(io, 200, &h, body).await
}

async fn check_join(listener: &UnixListener, example: &Value) {
    for phase in ["redeem", "prove"] {
        let (mut io, head, body) = request_at(listener, "/client/join").await;
        assert!(!head.contains("authorization:") && !head.contains("conduit-"));
        assert!(body == example[phase]["request"]);
        success(&mut io, None, &example[phase]["result"]).await;
    }
}

#[tokio::test]
async fn two_step_join_both_purposes() {
    let examples = vector(include_str!(
        "../../../../../conduitd/vectors/client/joins.json"
    ));
    for (index, purpose) in [Purpose::EnrollClient, Purpose::EnrollConfirmer]
        .into_iter()
        .enumerate()
    {
        let (_dir, listener, base) = fixture();
        let example = &examples[index];
        let redeem = &example["redeem"]["request"];
        let caller = async {
            let reply = Reservation::redeem(
                &base.path,
                "installation".parse().unwrap(),
                id(&redeem["subject"]),
                purpose,
                Private::new(redeem["invitation"].as_str().unwrap().to_owned()),
            )
            .await
            .unwrap();
            let Observation::Succeeded(reserved) = reply.observation else {
                panic!("reservation")
            };
            let reply = if index == 0 {
                assert!(reserved.client_id() == Some("client"));
                reserved.prove_client("synthetic".into()).await.unwrap()
            } else {
                assert!(reserved.client_id().is_none());
                let (_dir, signer) = test_signer("client", "interface-0001", false);
                reserved
                    .prove_confirmer(&signer, "pending", Some(Custody::Software), None, &|| true)
                    .unwrap()
                    .submit()
                    .await
                    .unwrap()
            };
            let Observation::Succeeded(joined) = reply.observation else {
                panic!("proof")
            };
            assert!(
                joined.credential.is_some() == (index == 0)
                    && joined.join.as_str() == example["prove"]["result"]["join"]
            );
        };
        tokio::join!(caller, check_join(&listener, example));
    }
}

#[tokio::test]
async fn compare_review_answer_and_single_spend() {
    let (_dir, listener, base) = fixture();
    let client = selected(&base, "client", "interface-0001");
    let example = confirmation();
    let request = &example["challenge"]["request"];
    let peer = async {
        let (mut io, headers, body) = request_at(&listener, "/client/challenge").await;
        assert!(
            body == *request
                && !headers.contains("conduit-correlation")
                && headers.contains("conduit-idempotency-key:")
        );
        success(
            &mut io,
            Some("interface-0001"),
            &example["challenge"]["result"],
        )
        .await;
        let (mut io, _, body) = request_at(&listener, "/client/answer").await;
        assert!(body == example["answer"]["request"]);
        success(
            &mut io,
            Some("interface-0001"),
            &example["answer"]["result"],
        )
        .await;
        let (mut io, headers, body) = request_at(&listener, "/operations/remove-client.v1").await;
        assert!(body == request["inputs"]);
        for (name, v) in [
            (
                "request-token",
                &example["challenge"]["result"]["requestToken"],
            ),
            (
                "challenge-id",
                &example["challenge"]["result"]["challenge"]["challengeId"],
            ),
            ("correlation", &json!("saved")),
            ("idempotency-key", &json!("once")),
        ] {
            assert!(headers.contains(&format!("conduit-{name}: {}\r\n", encoded(v))));
        }
        let reply = &example["final"]["response"];
        response(&mut io, 200, &reply["headers"], &reply["body"]).await;
        assert!(
            timeout(Duration::from_millis(30), listener.accept())
                .await
                .is_err()
        );
    };
    let caller = async {
        let op: RemoveClient = serde_json::from_value(request["inputs"].clone()).unwrap();
        let call = op
            .prepare("management")
            .unwrap()
            .idempotent("once")
            .unwrap()
            .correlate("saved")
            .unwrap();
        let Observation::Succeeded(pending) = client.challenge(call).await.unwrap().observation
        else {
            panic!("challenge")
        };
        assert!(pending.match_number() == example["challenge"]["result"]["matchNumber"]);
        let (_dir, signer) = test_signer("client", "interface-0001", true);
        let signed = pending
            .review(
                &signer,
                &"key-a".parse().unwrap(),
                |display| {
                    assert!(
                        display.prompt == example["challenge"]["result"]["challenge"]["prompt"]
                            && display.interface == "interface-0001"
                    );
                    Some(Decision::Approve)
                },
                &|| true,
            )
            .unwrap();
        let Observation::Succeeded(Acknowledged::Approved(final_call)) =
            signed.answer().await.unwrap().observation
        else {
            panic!("acknowledgment")
        };
        assert!(matches!(
            final_call.send().await.unwrap().observation,
            Observation::Succeeded(_)
        ));
    };
    tokio::join!(caller, peer);
}

#[tokio::test]
async fn frozen_problem_table() {
    let (_dir, listener, client) = fixture();
    let examples = vector(include_str!(
        "../../../../../conduitd/vectors/client/problems.json"
    ));
    for example in examples.as_array().unwrap() {
        let r = &example["response"];
        let actor = r["headers"]["Conduit-Interface"]
            .as_str()
            .map(|s| serde_json::from_slice::<String>(&B64.decode(s).unwrap()).unwrap());
        let selected = selected(&client, "client", actor.as_deref().unwrap_or("root"));
        let peer = async {
            let (mut io, _, _) = request_at(&listener, "/operations/start.v2").await;
            response(
                &mut io,
                r["status"].as_u64().unwrap() as u16,
                &r["headers"],
                &r["body"],
            )
            .await;
        };
        let call = synthetic_op().prepare("jobs", b"{}").unwrap();
        let (reply, ()) = tokio::join!(selected.call(call), peer);
        let reply = reply.unwrap();
        assert!(reply.interface.is_some() == actor.is_some());
        let rule = &r["body"]["diagnostic"]["ruleId"];
        match reply.observation {
            Observation::Frozen(p)
            | Observation::Paused(p)
            | Observation::Unauthenticated(p)
            | Observation::Refused(p)
            | Observation::Invalid(p)
            | Observation::Conflict(p)
            | Observation::Unavailable(p)
            | Observation::Failed(p)
            | Observation::Unknown(p) => assert!(p.rule() == rule),
            _ => panic!("unexpected completion"),
        }
    }
}

async fn issue(
    listener: &UnixListener,
    client: &str,
    actor: &str,
    request: &Value,
    hardware: bool,
) {
    let (mut io, headers, body) = request_at(listener, "/client/challenge").await;
    assert!(body == *request && !headers.contains("conduit-request-token"));
    let mut result = confirmation()["challenge"]["result"].take();
    result["challenge"]["requester"] = json!(client);
    result["challenge"]["challengeId"] = json!(format!("review-{client}"));
    if hardware {
        result["challenge"]["requiredKeyClass"] = json!("hardware")
    }
    success(&mut io, Some(actor), &result).await;
}

async fn acknowledge(listener: &UnixListener, actor: &str) {
    let (mut io, _, answer) = request_at(listener, "/client/answer").await;
    assert!(answer["decision"] == "approve" && answer.get("signature").is_some());
    success(&mut io, Some(actor), &json!({"acknowledged":true})).await;
}

async fn approve<T>(
    pending: crate::challenge::Pending<T>,
    client: &str,
) -> crate::challenge::Approved<T> {
    let (_dir, signer) = test_signer(
        client,
        if client == "reader-client" {
            "reader"
        } else {
            "interface-0001"
        },
        true,
    );
    let signed = pending
        .review(
            &signer,
            &"key-a".parse().unwrap(),
            |_| Some(Decision::Approve),
            &|| true,
        )
        .unwrap();
    let Observation::Succeeded(Acknowledged::Approved(approved)) =
        signed.answer().await.unwrap().observation
    else {
        panic!("approval")
    };
    approved
}

#[tokio::test]
async fn private_reads_and_replacement_follow_frozen_shapes() {
    let (_dir, listener, base) = fixture();
    let client = selected(&base, "client", "interface-0001");
    let reader = selected(&base, "reader-client", "reader");
    let examples = vector(include_str!(
        "../../../../../conduitd/vectors/client/exchanges.json"
    ));
    let peer = async {
        for example in examples.as_array().unwrap() {
            let path = example["path"].as_str().unwrap();
            if let Some(challenge) = example.get("challenge") {
                issue(
                    &listener,
                    "client",
                    "interface-0001",
                    challenge,
                    path.ends_with("write"),
                )
                .await;
                acknowledge(&listener, "interface-0001").await;
            }
            let (mut io, headers, request) = request_at(&listener, path).await;
            assert!(request == example["request"] && headers.contains("cache-control: no-store"));
            assert!(
                headers.contains("conduit-request-token:") == example.get("challenge").is_some()
            );
            let actor = example["result"]["authority"]["interface"]
                .as_str()
                .unwrap_or("interface-0001");
            success(&mut io, Some(actor), &example["result"]).await;
        }
    };
    let caller = async {
        let req = |i: usize| &examples[i]["request"];
        assert!(matches!(
            client.inbox().await.unwrap().observation,
            Observation::Succeeded(_)
        ));
        for i in 1..=2 {
            let reply = client.detail(&id(&req(i)["action"])).await.unwrap();
            assert!(matches!(reply.observation, Observation::Succeeded(_)));
        }
        for i in 3..=5 {
            let lookup = if let Some(c) = req(i)["correlation"].as_str() {
                Lookup::Correlation(c.into())
            } else {
                Lookup::Idempotency {
                    target: id(&req(i)["target"]),
                    idempotency_key: req(i)["idempotencyKey"].as_str().unwrap().into(),
                }
            };
            let client = if i == 5 { &reader } else { &client };
            let Observation::Succeeded(original) = client.lookup(lookup).await.unwrap().observation
            else {
                panic!("lookup")
            };
            assert!(original.result.is_some() == (i != 5));
        }
        for i in 6..=8 {
            let subject = if i < 8 {
                EvidenceFor::Action(id(&req(i)["action"]))
            } else {
                EvidenceFor::Enrollment(id(&req(i)["enrollment"]))
            };
            let Observation::Succeeded(e) = client
                .evidence(subject, req(i).get("issuanceId").map(id))
                .await
                .unwrap()
                .observation
            else {
                panic!("evidence")
            };
            assert!(e.items.len() == examples[i]["result"]["items"].as_array().unwrap().len());
        }
        let Observation::Succeeded(first) = client.export(Scope::Full).await.unwrap().observation
        else {
            panic!("export")
        };
        assert!(first.has_next() && !first.page.complete);
        let Observation::Succeeded(last) = first.next(&client).await.unwrap().observation else {
            panic!("export continuation")
        };
        assert!(!last.has_next() && !last.page.complete && !last.page.gaps.is_empty());
        assert!(matches!(
            client.export(Scope::Filtered).await.unwrap().observation,
            Observation::Succeeded(_)
        ));
        let name = |i| {
            req(i)["secretRef"]["name"]
                .as_str()
                .unwrap()
                .parse()
                .unwrap()
        };
        let Observation::Succeeded(read) = client.secret_read(name(12)).await.unwrap().observation
        else {
            panic!("read")
        };
        let Observation::Succeeded(secret) = approve(read, "client")
            .await
            .send()
            .await
            .unwrap()
            .observation
        else {
            panic!("private delivery")
        };
        assert!(secret.value.expose() == examples[12]["result"]["value"]);
        let replacement = Private::new(req(13)["value"].as_str().unwrap().into());
        let Observation::Succeeded(write) = client
            .secret_write(name(13), replacement)
            .await
            .unwrap()
            .observation
        else {
            panic!("replacement")
        };
        let Observation::Succeeded(receipt) = approve(write, "client")
            .await
            .send()
            .await
            .unwrap()
            .observation
        else {
            panic!("receipt")
        };
        assert!(serde_json::to_value(receipt).unwrap() == examples[13]["result"]);
    };
    tokio::join!(caller, peer);
}

async fn task_reply(listener: &UnixListener, row: &Value) {
    let (mut io, h, args) = request_at(listener, "/client/task").await;
    assert!(args == row["request"]);
    assert!(h.contains(&format!("conduit-client: {}\r\n", encoded(&row["client"]))));
    let r = &row["response"];
    response(
        &mut io,
        r["status"].as_u64().unwrap() as u16,
        &r["headers"],
        &r["body"],
    )
    .await;
}

#[tokio::test]
async fn detach_takeover_voids_answer_and_reissues_input() {
    let (_dir, listener, base) = fixture();
    let client = selected(&base, "client", "interface-0001");
    let sibling = selected(&base, "sibling", "interface-0001");
    let mut rows = vector(include_str!(
        "../../../../../conduitd/vectors/client/tasks.json"
    ));
    // A separate signed step, not the device poll in the unmodified vectors.
    for row in &mut rows.as_array_mut().unwrap()[..8] {
        row["request"]["taskId"] = json!("task-reviewed");
        row["response"]["headers"]
            .as_object_mut()
            .unwrap()
            .remove("Conduit-Sign-In-Login");
        if row["response"]["body"].get("taskId").is_some() {
            row["response"]["body"]["taskId"] = json!("task-reviewed");
        }
        if row["response"]["body"].get("input").is_some() {
            row["response"]["body"]["input"] = json!({"message":"Review the proposed change.","url":"https://example.invalid/review"});
        }
    }
    let task: TaskId = rows[0]["request"]["taskId"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let peer = async {
        let (mut io, _, _) = request_at(&listener, "/operations/start.v2").await;
        response(&mut io,202,&json!({"Content-Type":"application/json","Conduit-Interface":encode("interface-0001").unwrap()}),&json!({"taskId":task})).await;
        for i in 0..=4 {
            task_reply(&listener, &rows[i]).await
        }
        for (i, client) in [(6, "client"), (7, "sibling")] {
            if i == 7 {
                task_reply(&listener, &rows[5]).await
            }
            let mut ask = rows[i]["request"].clone();
            ask["exchange"] = json!("task");
            issue(&listener, client, "interface-0001", &ask, false).await;
            acknowledge(&listener, "interface-0001").await;
        }
        task_reply(&listener, &rows[7]).await;
        assert!(
            timeout(Duration::from_millis(30), listener.accept())
                .await
                .is_err()
        );
    };
    let caller = async {
        let call = synthetic_op().prepare("jobs", b"{}").unwrap();
        let Observation::Accepted(start) = client.call(call).await.unwrap().observation else {
            panic!("start")
        };
        assert!(start.id() == &task);
        for action in [Action::Get, Action::Detach, Action::Listen, Action::Wait] {
            let Observation::Progress(update) =
                client.task(&start, action).await.unwrap().observation
            else {
                panic!("state")
            };
            assert!(matches!(
                (action, update),
                (Action::Get, Update::Pending(_))
                    | (Action::Detach, Update::Detached(_))
                    | (Action::Listen | Action::Wait, Update::InputReady(_))
            ));
        }
        let Observation::Progress(Update::Input(input)) =
            client.task(&start, Action::Get).await.unwrap().observation
        else {
            panic!("input")
        };
        let Observation::Succeeded(pending) =
            input.challenge(Answer::Accept).await.unwrap().observation
        else {
            panic!("review")
        };
        let old = approve(pending, "client").await;
        let Observation::Progress(Update::Input(fresh)) = sibling
            .task(&start, Action::Takeover)
            .await
            .unwrap()
            .observation
        else {
            panic!("takeover")
        };
        assert!(matches!(old.send().await, Err(Error::Stale)));
        let Observation::Succeeded(review) =
            fresh.challenge(Answer::Accept).await.unwrap().observation
        else {
            panic!("fresh review")
        };
        assert!(review.requester() == "sibling" && review.challenge_id() == "review-sibling");
        let submitted = approve(review, "sibling").await.send().await.unwrap();
        assert!(matches!(
            submitted.observation,
            Observation::Progress(Update::Pending(_))
        ));
    };
    tokio::join!(caller, peer);
}

#[tokio::test]
async fn device_poll_has_no_second_confirmation_and_reports_remote_conflicts() {
    let (_dir, listener, base) = fixture();
    let client = selected(&base, "client", "interface-0001");
    let sibling = selected(&base, "sibling", "interface-0001");
    let rows = vector(include_str!(
        "../../../../../conduitd/vectors/client/tasks.json"
    ));
    let task: TaskId = "task-login".parse().unwrap();
    // Each conflict simulates a change in another process. Never manufacture
    // a local replay of a consumed Input just to exercise a controller reply.
    for (actor, action, i, j) in [
        (&client, Action::Get, 4, 6),
        (&sibling, Action::Takeover, 5, 7),
        (&sibling, Action::Takeover, 5, 8),
    ] {
        let peer = async {
            task_reply(&listener, &rows[i]).await;
            let (mut io, h, args) = request_at(&listener, "/client/task").await;
            assert!(args == rows[j]["request"]);
            assert!(h.contains(&format!(
                "conduit-client: {}\r\n",
                encoded(&rows[j]["client"])
            )));
            assert!(!h.contains("conduit-request-token:") && !h.contains("conduit-challenge-id:"));
            let r = &rows[j]["response"];
            response(
                &mut io,
                r["status"].as_u64().unwrap() as u16,
                &r["headers"],
                &r["body"],
            )
            .await;
        };
        let caller = async {
            let Observation::Progress(Update::Input(input)) =
                actor.task(&task, action).await.unwrap().observation
            else {
                panic!("device input")
            };
            let reply = input.submit(Answer::Accept).await.unwrap();
            match reply.observation {
                Observation::Conflict(p) if j != 7 => assert_eq!(p.rule(), "IFC-073"),
                Observation::Progress(Update::Pending(t)) if j == 7 => assert!(t == task),
                _ => panic!("device result"),
            }
        };
        tokio::join!(caller, peer);
    }
}

#[tokio::test]
async fn signed_cancel_wait_and_dropped_reader() {
    let (_dir, listener, base) = fixture();
    let client = selected(&base, "reader-client", "reader");
    let rows = vector(include_str!(
        "../../../../../conduitd/vectors/client/tasks.json"
    ));
    let task = |i: usize| {
        rows[i]["request"]["taskId"]
            .as_str()
            .unwrap()
            .parse::<TaskId>()
            .unwrap()
    };
    let peer = async {
        issue(
            &listener,
            "reader-client",
            "reader",
            &rows[9]["challenge"],
            false,
        )
        .await;
        acknowledge(&listener, "reader").await;
        task_reply(&listener, &rows[9]).await;
        task_reply(&listener, &rows[10]).await;
    };
    let caller = async {
        let Observation::Succeeded(review) = client.cancel(&task(9)).await.unwrap().observation
        else {
            panic!("cancel challenge")
        };
        let submitted = approve(review, "reader-client").await.send().await.unwrap();
        assert!(matches!(submitted.observation, Observation::Unknown(_)));
        assert!(matches!(
            client
                .task(&task(10), Action::Wait)
                .await
                .unwrap()
                .observation,
            Observation::Succeeded(Update::Ended { .. })
        ));
    };
    tokio::join!(caller, peer);
    let waiting = task(9);
    let mut io = tokio::select! {
        _=client.task(&waiting,Action::Wait)=>panic!("reader unexpectedly completed"),
        (io,_,args)=request_at(&listener,"/client/task")=>{assert!(args["action"]=="wait");io}
    };
    assert_eq!(
        timeout(Duration::from_secs(2), io.read(&mut [0]))
            .await
            .unwrap()
            .unwrap(),
        0
    );
    assert!(
        timeout(Duration::from_millis(30), listener.accept())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn login_selection_survives_challenge_but_denial_cannot_spend() {
    let (_dir, listener, base) = fixture();
    let client = selected(&base, "client", "interface-0001");
    let rows = vector(include_str!(
        "../../../../../conduitd/vectors/client/requests.json"
    ));
    let example = &rows[4]["request"];
    let peer = async {
        let (mut io, headers, args) = request_at(&listener, "/client/challenge").await;
        for (k, v) in example["headers"].as_object().unwrap() {
            assert!(headers.contains(&format!("{k}: {}\r\n", v.as_str().unwrap())));
        }
        assert!(args == vector(example["body"].as_str().unwrap()));
        success(
            &mut io,
            Some("interface-0001"),
            &confirmation()["challenge"]["result"],
        )
        .await;
        let (mut io, _, body) = request_at(&listener, "/client/answer").await;
        assert!(body["decision"] == "deny");
        success(
            &mut io,
            Some("interface-0001"),
            &json!({"acknowledged":true}),
        )
        .await;
        assert!(
            timeout(Duration::from_millis(30), listener.accept())
                .await
                .is_err()
        );
    };
    let caller = async {
        let core = vector(include_str!(
            "../../../../../conduitd/vectors/client/act.json"
        ))[1]["operation"]
            .as_str()
            .unwrap()
            .replace("remove-client", "sign-in");
        let op =
            Descriptor::new(&core, &json!({"type":"object"}), &json!({"type":"object"})).unwrap();
        let args = vector(example["body"].as_str().unwrap());
        let call = op
            .prepare("core", &serde_json::to_vec(&args["inputs"]).unwrap())
            .unwrap()
            .with_login("device".parse().unwrap())
            .unwrap();
        let Observation::Succeeded(pending) = client.challenge(call).await.unwrap().observation
        else {
            panic!("challenge")
        };
        let (_dir, signer) = test_signer("client", "interface-0001", true);
        let signed = pending
            .review(
                &signer,
                &"key-a".parse().unwrap(),
                |_| Some(Decision::Deny),
                &|| true,
            )
            .unwrap();
        assert!(matches!(
            signed.answer().await.unwrap().observation,
            Observation::Succeeded(Acknowledged::Denied)
        ));
    };
    tokio::join!(caller, peer);
}

#[tokio::test]
async fn rejects_substituted_or_expired_reservations_before_possession() {
    let (_dir, listener, client) = fixture();
    let cases = vector(include_str!(
        "../../../../../conduitd/vectors/client/joins.json"
    ));
    let original = &cases[0]["redeem"]["result"];
    for (field, changed) in [
        ("purpose", json!("enroll-confirmer")),
        ("subject", json!("other")),
        ("controller", json!("other")),
        ("nonce", json!("bad")),
        ("kind", json!("other")),
        ("expires", json!("2000-01-01T00:00:00Z")),
        ("clientId", Value::Null),
    ] {
        let mut bad = original.clone();
        bad[field] = changed;
        let peer = async {
            let (mut io, _, _) = request_at(&listener, "/client/join").await;
            success(&mut io, None, &bad).await;
        };
        let call = Reservation::redeem(
            &client.path,
            id(&original["controller"]),
            id(&original["subject"]),
            Purpose::EnrollClient,
            Private::new("synthetic".into()),
        );
        let (reply, ()) = tokio::join!(call, peer);
        assert!(matches!(reply, Err(Error::JoinUncertain)));
    }
    assert!(
        timeout(Duration::from_millis(30), listener.accept())
            .await
            .is_err()
    );
}

#[test]
fn shared_nonce_syntax_and_next_nonce() {
    let v = vector(include_str!(
        "../../../../../conduitd/vectors/client/nonces.json"
    ));
    let parse = |key: &str| {
        let mut headers = HeaderMap::new();
        let h = v[key]["response"]["headers"]["WWW-Authenticate"]
            .as_str()
            .unwrap();
        headers.insert("www-authenticate", h.parse().unwrap());
        let r = super::Response {
            headers,
            status: 401,
            body: Zeroizing::new(Vec::new()),
        };
        assert!(r.nonce("other").is_err());
        r.nonce("installation").unwrap()
    };
    assert!(parse("probe").value != parse("later").value);
    for bad in [
        "short",
        "abcdefghijklmnop!",
        "abcdefghijklmnop/",
        "abcdefghijklmnopé",
    ] {
        assert!(!nonce_chars(bad))
    }
}

#[tokio::test]
async fn independent_wrong_receipt() {
    let (_dir, listener, base) = fixture();
    let client = selected(&base, "operator", "steward");
    for (id, name, interface, ok) in [
        ("target-b", "sample", "viewer", false),
        ("target-a", "other", "viewer", false),
        ("target-a", "sample", "other", false),
        ("target-a", "sample", "viewer", true),
    ] {
        let op: RemoveClient = serde_json::from_value(
            json!({"interface":"viewer","clientId":"target-a","name":"sample"}),
        )
        .unwrap();
        let call = op
            .prepare("management")
            .unwrap()
            .correlate("saved")
            .unwrap();
        let peer = async {
            let (mut io, _, _) = request_at(&listener, "/operations/remove-client.v1").await;
            response(&mut io,200,&json!({"Content-Type":"application/json","Conduit-Interface":encode("steward").unwrap(),
                "Conduit-Invocation":encode("invocation").unwrap(),"Conduit-Outcome":"succeeded"}),
                &json!({"client":{"id":id,"name":name,"interface":{"kind":"Interface","name":interface,"id":"viewer-id"}}})).await;
        };
        let (result, ()) = tokio::join!(client.call(call), peer);
        if ok {
            assert!(matches!(
                result.unwrap().observation,
                Observation::Succeeded(_)
            ))
        } else {
            assert!(matches!(result,Err(Error::Uncertain{correlation:Some(c),..}) if c=="saved"))
        }
    }
}

#[tokio::test]
async fn task_plain_and_structured() {
    let (_dir, listener, base) = fixture();
    let client = selected(&base, "reader-client", "reader");
    let rows = vector(include_str!(
        "../../../../../conduitd/vectors/client/tasks.json"
    ));
    let mut row = rows[10].clone();
    let task: TaskId = "structured-report".parse().unwrap();
    row["response"]["body"]["taskId"] = json!(task);
    row["request"]["taskId"] = json!(task);
    for ok in [true, false] {
        row["response"]["body"]["result"]["content"] = if ok {
            json!([{"type":"text","text":"done"}])
        } else {
            json!([{"type":"text"}])
        };
        let (result, ()) = tokio::join!(
            client.task(&task, Action::Wait),
            task_reply(&listener, &row)
        );
        if ok {
            let Observation::Succeeded(Update::Ended { result, .. }) = result.unwrap().observation
            else {
                panic!("wait")
            };
            assert!(result.outputs.is_some() && result.content.is_some());
        } else {
            assert!(matches!(result, Err(Error::Unread { .. })))
        }
    }
}

#[tokio::test]
async fn task_prompt_is_object() {
    let (_dir, listener, base) = fixture();
    let client = selected(&base, "client", "interface-0001");
    let rows = vector(include_str!(
        "../../../../../conduitd/vectors/client/tasks.json"
    ));
    let mut row = rows[4].clone();
    row["response"]["body"]["input"] = json!(["Message", "https://example.invalid/device"]);
    let task: TaskId = "prompt-shape".parse().unwrap();
    row["request"]["taskId"] = json!(task);
    row["response"]["body"]["taskId"] = json!(task);
    let (result, ()) = tokio::join!(client.task(&task, Action::Get), task_reply(&listener, &row));
    assert!(matches!(result, Err(Error::Unread { .. })));
}

#[tokio::test]
async fn private_evidence_requires_named_wrappers_and_items() {
    let (_dir, listener, client) = fixture();
    for item in [
        json!([true,{"kind":"fact","value":"sample","where":"origin","proves":"test"},"issuance","https://example.invalid"]),
        json!({"current":true,"item":["fact","origin","test","sample"]}),
        json!({"current":true,"item":{"kind":"fingerprint","value":"short","where":"origin","proves":"test"}}),
    ] {
        let peer = async {
            let (mut io, _, _) = request_at(&listener, "/client/evidence").await;
            success(&mut io, Some(client.interface()), &json!({"items":[item]})).await;
        };
        let (reply, ()) = tokio::join!(
            client.evidence(EvidenceFor::Action("action".parse().unwrap()), None),
            peer
        );
        assert!(matches!(reply, Err(Error::Unread { .. })));
    }
}

#[tokio::test]
async fn probe_wait_longer_than_thirty_seconds() {
    let (_dir, listener, base) = fixture();
    let client = selected(&base, "reader-client", "reader");
    let rows = vector(include_str!(
        "../../../../../conduitd/vectors/client/tasks.json"
    ));
    let task: TaskId = "long-report".parse().unwrap();
    for action in [Action::Wait, Action::Listen] {
        let mut waiting = std::pin::pin!(client.task(&task, action));
        let mut io = tokio::select! {
            result = &mut waiting => panic!("ended before request: {:?}", result.err()),
            (io,_,_) = request_at(&listener,"/client/task") => io
        };
        // Start the virtual clock only after the real socket and blocking provider are ready.
        tokio::time::pause();
        if let Ok(early) = timeout(Duration::from_secs(31), &mut waiting).await {
            panic!("ended before the controller replied: {:?}", early.err());
        }
        tokio::time::resume();
        let mut r = rows[10]["response"].clone();
        r["body"]["taskId"] = json!(task);
        response(&mut io, 200, &r["headers"], &r["body"]).await;
        assert!(matches!(
            waiting.await.unwrap().observation,
            Observation::Succeeded(Update::Ended { .. })
        ));
    }
}

#[tokio::test]
async fn probe_passive_read_has_no_effect_on_disconnect() {
    let (_dir, listener, client) = fixture();
    let id: TaskId = "task".parse().unwrap();
    for action in [Action::Get, Action::Wait, Action::Listen, Action::Detach] {
        let peer = async {
            drop(request_at(&listener, "/client/task").await);
        };
        let (reply, ()) = tokio::join!(client.task(&id, action), peer);
        let error = reply.err().unwrap();
        assert!(matches!(error, Error::Unread { .. }));
        assert!(error.to_string().contains("No effect"), "{error}");
    }
}

#[tokio::test]
async fn probe_review_keeps_signer_diagnostic() {
    let (_dir, listener, base) = fixture();
    let client = selected(&base, "client", "interface-0001");
    let example = confirmation();
    let request = &example["challenge"]["request"];
    let op: RemoveClient = serde_json::from_value(request["inputs"].clone()).unwrap();
    let (reply, ()) = tokio::join!(
        client.challenge(op.prepare("management").unwrap()),
        issue(&listener, "client", "interface-0001", request, false)
    );
    let Observation::Succeeded(pending) = reply.unwrap().observation else {
        panic!("challenge")
    };
    let (_dir, signer) = test_signer("client", "interface-0001", false);
    let error = pending
        .review(
            &signer,
            &"missing".parse().unwrap(),
            |_| panic!("unexpected review"),
            &|| true,
        )
        .err()
        .unwrap();
    assert_eq!(
        error,
        Error::Confirmation(crate::confirmer_key::Error::Missing)
    );
    assert!(error.to_string().contains("No such local key"), "{error}");
}

#[tokio::test]
async fn accepted_install_checks_the_original_result_on_every_read() {
    use crate::operation::{Install, Installation};
    let (_dir, listener, client) = fixture();
    let install = Install {
        address: "example.org/files".into(),
        version: "1.2.3".into(),
        digest: format!("sha256:{}", "a".repeat(64)),
        fetch: None,
        confirm_client_ids: None,
    };
    let call = install.prepare("management").unwrap();
    let operation = call.operation().to_owned();
    let saved = call.correlation().unwrap().to_owned();
    assert_eq!(B64.decode(&saved).unwrap().len(), 16);
    let peer = async {
        let (mut io, head, _) = request_at(&listener, "/operations/install.v1").await;
        assert!(head.contains(&format!("conduit-correlation: {}", encode(&saved).unwrap())));
        respond(&mut io, 202, "", &json!({"taskId":"installation-task"})).await;
    };
    let (started, ()) = tokio::join!(client.call(call), peer);
    let Observation::Accepted(task) = started.unwrap().observation else {
        panic!("expected accepted install")
    };
    assert_eq!(task.operation(), Some(operation.as_str()));
    assert_eq!(task.id().as_str(), "installation-task");
    let headers = format!(
        "Conduit-Invocation: {}\r\nConduit-Outcome: succeeded\r\n",
        encode("install").unwrap()
    );
    for (outputs, ok) in [
        (json!({"diagnostics":[]}), false),
        (
            json!({"diagnostics":[],"destructiveOperations":["example.org/files#remove.v1"]}),
            true,
        ),
    ] {
        let peer = async {
            let (mut io, _, request) = request_at(&listener, "/client/task").await;
            assert_eq!(request, json!({"taskId":task.id(),"action":"wait"}));
            respond(&mut io,200,&headers,&json!({"state":"ended","taskId":task.id(),"result":{"outcome":"succeeded","outputs":outputs}})).await;
        };
        let (read, ()) = tokio::join!(client.task(&task, Action::Wait), peer);
        if ok {
            let Observation::Succeeded(Update::Ended { result, .. }) = read.unwrap().observation
            else {
                panic!("missing completion")
            };
            let value: Installation = result.outputs.unwrap();
            assert_eq!(
                value.destructive_operations[0].as_str(),
                "example.org/files#remove.v1"
            );
        } else {
            assert!(matches!(read, Err(Error::Unread { .. })));
        }
    }
}

#[tokio::test]
async fn proved_operation_waits_for_controller_and_has_a_default_lookup() {
    let (_dir, listener, client) = fixture();
    let op = synthetic_op();
    let call = op.prepare("jobs", b"{}").unwrap();
    let saved = call.correlation().unwrap().to_owned();
    assert_ne!(
        Some(saved.as_str()),
        op.prepare("jobs", b"{}").unwrap().correlation()
    );
    let mut waiting = std::pin::pin!(client.call(call));
    let io = tokio::select! {
        result = &mut waiting => panic!("ended before request: {:?}", result.err()),
        (io,_,_) = request_at(&listener,"/operations/start.v2") => io
    };
    tokio::time::pause();
    assert!(
        timeout(Duration::from_secs(121), &mut waiting)
            .await
            .is_err()
    );
    tokio::time::resume();
    drop(io);
    assert!(matches!(waiting.await,Err(Error::Uncertain{correlation:Some(id),..}) if id==saved));
}

#[test]
fn lost_private_replies_distinguish_reads_and_effects() {
    for exchange in ["inbox", "lookup", "evidence", "export", "challenge"] {
        let error = Wire::private(exchange, Zeroizing::new(vec![])).reply_error("IFC-067");
        assert!(matches!(error, Error::Unread { .. }));
        assert!(!error.to_string().contains("IFC-080"));
    }
    for exchange in ["answer", "secret-write", "task"] {
        let error = Wire::private(exchange, Zeroizing::new(vec![])).reply_error("IFC-067");
        assert!(matches!(error, Error::Uncertain { .. }));
        if exchange == "answer" {
            assert!(error.to_string().contains("fresh challenge"));
        }
    }
}

#[tokio::test]
async fn lost_join_proof_needs_reconciliation_without_resubmission() {
    let (_dir, listener, client) = fixture();
    let examples = vector(include_str!(
        "../../../../../conduitd/vectors/client/joins.json"
    ));
    let redeem = &examples[0]["redeem"];
    let peer = async {
        let (mut io, _, _) = request_at(&listener, "/client/join").await;
        success(&mut io, None, &redeem["result"]).await;
        drop(request_at(&listener, "/client/join").await);
    };
    let caller = async {
        let reserved = Reservation::redeem(
            &client.path,
            "installation".parse().unwrap(),
            id(&redeem["request"]["subject"]),
            Purpose::EnrollClient,
            Private::new("synthetic".into()),
        )
        .await
        .unwrap();
        let Observation::Succeeded(reservation) = reserved.observation else {
            panic!("reservation")
        };
        let result = reservation.prove_client("synthetic".into()).await;
        assert!(matches!(
            result,
            Err(Error::Uncertain {
                check: "CLT-010",
                correlation: None,
                ..
            })
        ));
    };
    tokio::join!(peer, caller);
}
