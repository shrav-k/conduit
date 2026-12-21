//! Same two grants and deduplicating worker as the portable case. Send
//! both joins, the separate root approval and all turns over the socket.
use super::*;

struct Worker {
    shell: Weak<Shell>,
    discovered: AtomicUsize,
    sent: AtomicUsize,
}

impl Executor for Worker {
    fn dispatch(&self, intent: &Value) -> Result<Execution> {
        let shell = self.shell.upgrade().unwrap();
        let state = shell.state()?;
        let debits = state
            .records
            .iter()
            .filter(|r| r["type"] == "invocation-dispatched" && r["data"]["debit"].is_object())
            .count();
        let discovery = crate::tests::scripted_discovery(intent);
        if state
            .guard_asks
            .values()
            .any(|ask| intent["invocation"] == ask.invocation)
        {
            // Neither discovery nor the guard hook spends the waiting turn.
            assert_eq!(debits, self.sent.load(Ordering::SeqCst));
            return Ok(discovery
                .unwrap_or_else(|| Execution::Complete(assignment_tests::single_report(&shell))));
        }
        if let Some(reply) = discovery {
            assert_eq!(debits, self.discovered.fetch_add(1, Ordering::SeqCst));
            return Ok(reply);
        }
        let sent = self.sent.fetch_add(1, Ordering::SeqCst);
        assert_eq!(debits, sent + 1);
        Ok(Execution::Complete(if sent == 0 {
            json!({"kind":"missing"})
        } else {
            json!({"kind":"result","result":{"isError":true,"content":[],"_meta":{"io.github.shrav-k.conduit/outcome":"failed"}}})
        }))
    }
}

fn register(shell: &Shell, ids: &Value, peer: Peer) -> (String, zeroize::Zeroizing<String>) {
    let mut registration = assignment_tests::registration(shell, false);
    let at = timestamp(now());
    registration["evidence"] = crate::evidence("register-project", &at, 256).unwrap();
    let input = serde_json::from_value(registration).unwrap();
    let mut clients = portable::Clients::fixture(ids, peer, signer("request"), signer("first"));
    let mut locked = shell.writer.lock().unwrap();
    let subject = Writer::new(&mut locked, Publisher::Shell(shell))
        .update_with_feed(|s, batch| {
            let mut next = conduit_controller::step(s, input, &shell.context)?;
            assert_eq!(next.reply["accepted"], true);
            let draws = (1..=64)
                .map(|n| format!("00000000-0000-4000-b018-{n:012}"))
                .collect();
            clients
                .exchange(&shell.context, &at, 1, draws)?
                .activate(s, &mut next.state)?;
            *s = next.state;
            *batch = next.feed;
            for o in &mut s.objects {
                if matches!(o["name"].as_str(), Some("worker" | "fleet")) {
                    o["state"] = json!("ready");
                }
            }
            Ok(
                s.objects.iter().find(|o| o["name"] == "dispatch").unwrap()["id"]
                    .as_str()
                    .unwrap()
                    .to_owned(),
            )
        })
        .unwrap();
    let code = clients.delivery(&subject);
    (subject, code)
}

async fn join(path: &Path, input: &Value, status: u16) -> Value {
    let mut conn = UnixStream::connect(path).await.unwrap();
    let body = input.to_string();
    let frame = format!(
        "POST /client/join HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    conn.write_all(frame.as_bytes()).await.unwrap();
    let (headers, value) = read(&mut conn).await;
    assert!(
        headers.starts_with(&format!("HTTP/1.1 {status} ")),
        "join {}",
        value["diagnostic"]["ruleId"]
    );
    value
}

async fn approved(path: &Path, root: &Value, op: &str, route: &str, inputs: Value) -> Value {
    let mut ids = root.clone();
    ids["route"] = json!(route);
    let issue = request(
        path,
        &ids,
        "/client/challenge",
        json!({"operation":op,"route":route,"inputs":inputs}),
        None,
        200,
    )
    .await;
    let answer = signed_act::answer(&issue, ids["key"].as_str().unwrap(), "first", "approve");
    request(path, &ids, "/client/answer", answer, None, 200).await;
    request(
        path,
        &ids,
        &format!("/operations/{op}"),
        inputs,
        signed_act::proof(&issue),
        200,
    )
    .await
}

async fn turn(path: &Path, ids: &Value, route: &str, key: &str, status: u16) -> Value {
    let mut who = ids.clone();
    who["route"] = json!(route);
    who["requestKey"] = json!(key);
    let reply = request(
        path,
        &who,
        "/operations/turn.v1",
        json!({"message":"work"}),
        None,
        status,
    )
    .await;
    if status == 202 {
        let ended = request(
            path,
            &who,
            "/client/task",
            json!({"taskId":reply["taskId"],"action":"wait"}),
            None,
            502,
        )
        .await;
        assert_eq!(
            ended["type"],
            if route == "first" {
                "/problems/unknown"
            } else {
                "/problems/failed"
            }
        );
    }
    reply
}

#[tokio::test]
async fn founded_client_dispatch() {
    let (dir, shell, mut root, peer) = serving_fixture().await;
    let (subject, code) = register(&shell, &root, peer);
    assignment_tests::attach_login(&shell, true);
    let socket = service::bind(&shell).unwrap().unwrap();
    let path = socket.path().to_owned();
    let stop = CancellationToken::new();
    let worker = Arc::new(Worker {
        shell: Arc::downgrade(&shell),
        discovered: Default::default(),
        sent: Default::default(),
    });
    let exec = Arc::new(crate::server::ServingExecutor::new(worker.clone()));
    let server = tokio::spawn(service::serve(socket, shell.clone(), exec, stop.clone()));
    let path = path.as_path();
    let contact = json!({"subject":subject,"purpose":"enroll-client","kind":"device-p256","invitation":*code});
    let challenge = join(path, &contact, 200).await;
    assert_eq!(challenge["controller"], root["controller"]);
    let reserved = &challenge["clientId"];
    assert!(
        !shell
            .state()
            .unwrap()
            .trust
            .active()
            .unwrap()
            .clients
            .contains_key(reserved.as_str().unwrap())
    );
    let proof = json!(possession(&challenge, "fixture", false));
    let pending = join(path, &proof, 200).await;
    let evidence = json!({"enrollment":pending["join"]});
    let private = request(path, &root, "/client/evidence", evidence.clone(), None, 200).await;
    assert_eq!(
        private["items"][1]["item"]["value"],
        &digest(B64.decode(point("fixture")).unwrap())[..8]
    );
    let args = json!({"interface":"dispatch","name":"fixture","deviceKind":"device-p256","publicKey":point("fixture"),"join":pending["join"]});
    root["route"] = json!("management");
    let missing = request(
        path,
        &root,
        "/operations/admit-client.v1",
        args.clone(),
        None,
        403,
    )
    .await;
    assert_eq!(missing["diagnostic"]["ruleId"], "CNF-001");
    let receipt = approved(path, &root, "admit-client.v1", "management", args.clone()).await;
    assert_eq!(
        receipt,
        json!({"client":{"id":reserved,"name":"fixture","interface":{"kind":"Interface","id":subject,"name":"dispatch"}}})
    );
    let client = json!({"controller":root["controller"],"client":reserved,"interface":subject,"signer":"fixture"});
    let denied = request(path, &client, "/client/evidence", evidence, None, 403).await;
    assert_eq!(denied["diagnostic"]["ruleId"], "PND-017");
    for name in ["first", "second", "broad"] {
        approved(
            path,
            &root,
            "open.v1",
            "access",
            json!({"conduit":{"kind":"Conduit","name":name}}),
        )
        .await;
    }
    assert_eq!(
        turn(path, &root, "broad", "broad", 403).await["diagnostic"]["ruleId"],
        "ACC-001"
    );
    turn(path, &client, "first", "attempt", 202).await;
    assert_eq!(
        turn(path, &client, "first", "attempt", 502).await["type"],
        "/problems/unknown"
    );
    assert_eq!(
        turn(path, &client, "second", "attempt", 403).await["diagnostic"]["ruleId"],
        "ACC-001"
    );
    assert_eq!(
        turn(path, &client, "first", "fresh", 403).await["diagnostic"]["ruleId"],
        "CON-040"
    );
    assert_eq!(worker.sent.load(Ordering::SeqCst), 1);
    let first = turn(path, &client, "second", "retry", 202).await;
    let second = turn(path, &client, "second", "retry", 202).await;
    assert_eq!(first["taskId"], second["taskId"]);
    root["route"] = json!("access");
    request(
        path,
        &root,
        "/operations/close.v1",
        json!({"conduit":{"kind":"Conduit","name":"second"}}),
        None,
        200,
    )
    .await;
    assert_eq!(
        turn(path, &client, "second", "fresh", 403).await["diagnostic"]["ruleId"],
        "ACC-001"
    );
    stop.cancel();
    server.await.unwrap().unwrap();
    assert_eq!(worker.sent.load(Ordering::SeqCst), 3);
    assert_eq!(worker.discovered.load(Ordering::SeqCst), 3);
    {
        let locked = shell.writer.lock().unwrap();
        locked.reservations.audit();
        assert!(locked.reservations.is_empty());
    }
    let committed = shell.state().unwrap();
    drop(shell);
    let (backend, _) = crate::store::chosen(dir.path(), Some(crate::store_checks::kind())).unwrap();
    let mut lab = Lab {
        directory: dir,
        backend,
        store: None,
    };
    lab.reopen();
    let state = lab.state();
    assert!(state == committed, "dispatch state changed on reopen");
    // This installation has one Fleet and no feed reads. REC-009 projects
    // every record once, from founding through registration and dispatch.
    assert!(
        state
            .journal
            .iter()
            .filter(|e| e.kind == "record")
            .map(|e| &e.change["record"])
            .eq(state.records.iter().map(|r| &r["id"])),
        "committed feed references differ from the record sequence"
    );
    let usage = serde_json::to_value(&state.assignment_usage).unwrap();
    for (name, count) in [("first-job", 1), ("second-job", 2)] {
        assert_eq!(
            usage
                .as_object()
                .unwrap()
                .values()
                .find(|u| u["name"] == name)
                .unwrap()["used"],
            count
        );
    }
    let records = json!(state.records).to_string();
    for marker in [
        &*code,
        &point("fixture"),
        proof["proof"]["signature"].as_str().unwrap(),
        challenge["nonce"].as_str().unwrap(),
    ] {
        assert!(!records.contains(marker), "private evidence in records");
    }
    let mut w = lab.writer();
    assert!(
        w.redeem(peer, serde_json::from_value(contact).unwrap(), now())
            .is_err()
    );
    assert!(
        w.prove(peer, serde_json::from_value(proof).unwrap(), now())
            .is_err()
    );
    let who = authenticated_at(&mut w, "request", peer).unwrap();
    let op = signed_act::operation("admit-client.v1", args);
    assert!(
        w.ask(
            Confirmation {
                context: &console::tests::context(),
                who: &who,
                operation: &op,
                key: None
            },
            now()
        )
        .is_err()
    );
    let locked = lab.store.as_ref().unwrap();
    locked.reservations.audit();
    assert!(locked.reservations.is_empty());
}
