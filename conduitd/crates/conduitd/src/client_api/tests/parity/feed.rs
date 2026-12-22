//! Expected inputs come from the producer, never from the scanner or its filters.
use super::*;

mod results;

fn fleets(s: &mut State) {
    for id in ["red", "blue"] {
        s.objects
            .push(json!({"id":id,"kind":"Fleet","state":"ready","name":id}));
    }
    s.objects
        .push(json!({"id":"shared","kind":"Machine","state":"ready"}));
    for (agent, owner) in [("coordinator", "red"), ("one", "red"), ("two", "blue")] {
        s.objects.push(json!({"id":agent,"owner":owner,"machine":"shared","kind":"Agent","state":"ready","name":agent}));
    }
}

fn publish(s: &mut State, batch: &mut Batch, id: &str, subject: &str) -> Result<()> {
    let evidence = conduit_controller::Evidence {
        time: "2020-01-01T00:00:00Z".into(),
        ids: vec![id.into()],
        revisions: vec![],
        suffixes: vec![],
        state_bytes: None,
    };
    conduit_controller::records::client_event(
        s,
        batch,
        &evidence,
        "object-change",
        json!({"subject":subject,"question":"private-marker","data":{"answer":"private-marker"}}),
        "fixture",
    )
}

async fn page(lab: &mut Lab, ctx: &Context, input: Value) -> Value {
    post(lab, ctx, "/client/history", input, None, 200).await
}

#[tokio::test]
async fn feed_resume_follows_committed_prefix() {
    let (mut lab, ctx, _) = verifier_lab();
    lab.writer()
        .update_with_feed(|s, batch| {
            fleets(s);
            publish(s, batch, "guest", "unknown")
        })
        .unwrap();
    let before_reads = lab.state().journal.len();
    let mut through = page(&mut lab, &ctx, json!({"fleet":"red"})).await["through"].clone();
    assert_eq!(lab.state().journal.len(), before_reads);
    let mut expected = vec![];
    let mut ids = vec![];
    for (record, subject, red) in [
        ("early", "coordinator", true),
        ("foreign", "two", false),
        ("both", "shared", true),
        ("late", "one", true),
    ] {
        lab.writer()
            .update_with_feed(|s, batch| publish(s, batch, record, subject))
            .unwrap();
        lab.reopen();
        let result = page(&mut lab, &ctx, json!({"fleet":"red","after":through})).await;
        assert_eq!(result["more"], false);
        assert_eq!(result["events"].as_array().unwrap().len(), usize::from(red));
        assert!(!result.to_string().contains("private-marker"));
        if red {
            let event = &result["events"][0];
            assert_eq!(event["kind"], "record");
            let change = json!({"record":record,"time":"2020-01-01T00:00:00Z","source":lab.state().trust.active().unwrap().record_source});
            expected.push(Sha256::digest(change.to_string()));
            assert_eq!(
                Sha256::digest(event["change"].to_string()),
                *expected.last().unwrap()
            );
            ids.push(event["eventId"].clone());
        }
        through = result["through"].clone();
        let all = page(&mut lab, &ctx, json!({"fleet":"red"})).await;
        let events = all["events"].as_array().unwrap();
        assert_eq!(
            events
                .iter()
                .map(|e| e["eventId"].clone())
                .collect::<Vec<_>>(),
            ids
        );
        assert_eq!(
            events
                .iter()
                .map(|e| Sha256::digest(e["change"].to_string()))
                .collect::<Vec<_>>(),
            expected
        );
    }
    let blue = page(&mut lab, &ctx, json!({"fleet":"blue"})).await;
    assert_eq!(blue["events"].as_array().unwrap().len(), 2);
    assert_eq!(blue["events"][1]["eventId"], ids[1]);
    let guest = page(&mut lab, &ctx, json!({"fleet":null})).await;
    assert!(
        guest["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["change"]["record"] == "guest")
    );
}
#[tokio::test]
async fn feed_cut_backfill_scope_and_repair() {
    let (mut lab, ctx, _) = verifier_lab();
    lab.writer()
        .update_with_feed(|s, batch| {
            fleets(s);
            for id in ["a", "b", "c"] {
                publish(s, batch, id, "coordinator")?;
            }
            Ok(())
        })
        .unwrap();
    let cut = page(&mut lab, &ctx, json!({"fleet":"red","limit":1})).await;
    assert_eq!(cut["events"][0]["change"]["record"], "c");
    assert_eq!(cut["more"], true);
    lab.writer()
        .update_with_feed(|s, batch| publish(s, batch, "d", "one"))
        .unwrap();
    let older = page(&mut lab, &ctx, json!({"fleet":"red","older":cut["older"]})).await;
    assert_eq!(older["through"], cut["through"]);
    assert_eq!(older["events"][0]["change"]["record"], "a");
    assert_eq!(older["events"][1]["change"]["record"], "b");
    assert_eq!(older["more"], false);
    assert!(older.get("older").is_none());
    let next = page(
        &mut lab,
        &ctx,
        json!({"fleet":"red","after":cut["through"]}),
    )
    .await;
    assert_eq!(next["events"][0]["change"]["record"], "d");
    let after = &cut["through"];
    let stable = lab.state();
    let mut fork = (*stable).clone();
    fork.journal
        .iter_mut()
        .find(|e| e.scope == "red" && e.position == 3)
        .unwrap()
        .id = "fork".into();
    let identity = dispatch::identity(
        &stable,
        &authenticated(&mut lab.writer(), "primary").unwrap(),
    )
    .unwrap();
    let query =
        crate::client_api::feed::Query::parse(&json!({"fleet":"red","after":after}), false, None)
            .unwrap();
    assert!(
        matches!(query.scan(&Arc::new(fork),&ctx,&identity,None,now()), Err(e) if e==crate::client_api::feed::GAP)
    );
    let mut restored = (*stable).clone();
    restored
        .objects
        .iter_mut()
        .find(|o| o["kind"] == "Pool" && o["name"] == "core")
        .unwrap()["status"]["epoch"] = json!(2);
    assert!(
        matches!(query.scan(&Arc::new(restored),&ctx,&identity,None,now()), Err(e) if e==crate::client_api::feed::GAP)
    );
    // Reuse the query after a real append. Its previous offsets still
    // name valid rows but cannot describe the new head.
    drop(stable);
    lab.writer()
        .update_with_feed(|s, batch| publish(s, batch, "e", "one"))
        .unwrap();
    let caught = query
        .scan(&lab.state(), &ctx, &identity, None, now())
        .unwrap();
    let Ok(caught) = caught.delivery else {
        panic!("unexpected gap after append");
    };
    assert_eq!(caught["events"][1]["change"]["record"], "e");
    let mut tampered = after.as_str().unwrap().to_owned();
    tampered.replace_range(
        10..11,
        if tampered.as_bytes()[10] == b'A' {
            "B"
        } else {
            "A"
        },
    );
    for (input, status, rule, repair) in [
        (
            json!({"fleet":"red","after":tampered}),
            400,
            "IFC-076",
            "Send the cursor exactly as issued.",
        ),
        (
            json!({"fleet":"red","after":after,"older":cut["older"]}),
            400,
            "IFC-076",
            "Send the cursor exactly as issued.",
        ),
        (
            json!({"fleet":"blue","after":after}),
            409,
            "IFC-076",
            "Open a new history read for this scope.",
        ),
        (
            json!({"fleet":"red","filter":["record"],"after":after}),
            409,
            "IFC-076",
            "Open a new history read for this scope.",
        ),
        (
            json!({"fleet":"red","after":cut["older"]}),
            409,
            "IFC-076",
            "Open a new history read for this scope.",
        ),
        (
            json!({"fleet":"absent","after":"garbage"}),
            403,
            "ACC-001",
            "",
        ),
        (json!({"fleet":"red","limit":101}), 400, "IFC-074", ""),
        (
            json!({"fleet":"red","after":after,"wait":31}),
            400,
            "IFC-074",
            "",
        ),
        (
            json!({"fleet":"red","filter":["unrecognized"]}),
            400,
            "IFC-074",
            "",
        ),
    ] {
        let problem = post(&mut lab, &ctx, "/client/history", input, None, status).await;
        assert_eq!(problem["diagnostic"]["ruleId"], rule);
        assert_eq!(problem["status"], status);
        if !repair.is_empty() {
            assert_eq!(problem["detail"], repair);
        }
        let state = lab.state();
        let denial = state.records.last().unwrap();
        assert_eq!(denial["data"]["ruleId"], rule);
        assert_eq!(denial["data"]["decision"], "deny");
        assert!(!denial.to_string().contains(after.as_str().unwrap()));
    }
    let f = page(
        &mut lab,
        &ctx,
        json!({"fleet":"red","filter":["record","turn-started"]}),
    )
    .await;
    let empty = page(
        &mut lab,
        &ctx,
        json!({"fleet":"red","filter":["turn-started","record","record"],"after":f["through"]}),
    )
    .await;
    assert_eq!(empty["events"], json!([]));
    lab.writer()
        .update(|s| {
            s.journals.get_mut("red").unwrap().generation += 1;
            Ok(())
        })
        .unwrap();
    let gap = post(
        &mut lab,
        &ctx,
        "/client/history",
        json!({"fleet":"red","after":after}),
        None,
        503,
    )
    .await;
    assert_eq!(gap["diagnostic"]["ruleId"], "IFC-076");
    assert!(gap["gap"].is_object());
    assert_eq!(
        gap["detail"],
        "Start a fresh history read. The missing range is no longer retained."
    );
}

#[test]
fn feed_store_faults_never_split_a_fact() {
    let (mut lab, _, _) = verifier_lab();
    lab.writer()
        .update(|s| {
            fleets(s);
            Ok(())
        })
        .unwrap();
    for (label, fault) in [
        ("before", WriteFault::Write),
        ("renamed", WriteFault::DirectorySync),
        ("uncertain", WriteFault::AtCommit),
    ] {
        if label == "uncertain" && lab.backend != Backend::Sqlite {
            continue;
        }
        lab.writer().store.fault.replace(Some(fault));
        let result = lab
            .writer()
            .update_with_feed(|s, batch| publish(s, batch, label, "one"));
        assert!(result.is_err());
        if label == "uncertain" {
            assert!(lab.writer().store.snapshot().is_err());
        }
        lab.reopen();
        let s = lab.state();
        let kept = s.records.iter().any(|r| r["id"] == label);
        if label != "uncertain" {
            assert_eq!(kept, label == "renamed");
        }
        assert_eq!(
            s.journal
                .iter()
                .filter(|e| e.scope == "red" && e.change["record"] == label)
                .count(),
            usize::from(kept)
        );
        drop(s);
        if !kept {
            lab.writer()
                .update_with_feed(|s, batch| publish(s, batch, label, "one"))
                .unwrap();
        }
        let committed = lab.state();
        lab.reopen();
        assert_eq!(lab.state(), committed);
        for _ in 0..2 {
            assert!(
                lab.writer()
                    .update_with_feed(|s, batch| publish(s, batch, label, "one"))
                    .is_err()
            );
        }
        assert_eq!(
            lab.state()
                .journal
                .iter()
                .filter(|e| e.change["record"] == label)
                .count(),
            1
        );
    }
}

#[tokio::test]
async fn feed_fresh_authority_before_cursor_and_at_release() {
    let (mut lab, ctx, root) = verifier_lab();
    let key = key_id(&lab.writer(), "first");
    viewer_path(&mut lab.writer(), "observer", "viewer");
    let other = invitations::delegated(&mut lab.writer(), &root, &key, "observer", "limited");
    let sibling = admit(&mut lab.writer(), &root, "other");
    lab.writer()
        .update(|s| {
            fleets(s);
            Ok(())
        })
        .unwrap();
    let cursor = page(&mut lab, &ctx, json!({"fleet":"red"})).await;
    lab.writer()
        .update_with_feed(|s, batch| {
            publish(s, batch, "new", "red")?;
            publish(s, batch, "not-inspectable", "one")
        })
        .unwrap();
    let mut open = vec![];
    for label in ["other", "limited"] {
        let s = lab.state();
        let mut conn = Connection::admitted(PEER, &s).unwrap();
        let (parts, bytes) = signed_as(
            &s,
            &mut conn,
            "/client/history",
            &json!({"fleet":"red","after":cursor["through"]}),
            None,
            None,
            label,
        );
        let mut reply = lab
            .writer()
            .http(&ctx, &mut conn, &parts, &bytes, now())
            .unwrap();
        assert_eq!(reply.status(), 200);
        open.push(reply.extensions_mut().remove::<http::Release>().unwrap());
        let page = json_body_axum(reply).await;
        assert_eq!(page["events"][0]["change"]["record"], "new");
        assert_eq!(
            page["events"].as_array().unwrap().len(),
            if label == "limited" { 1 } else { 2 }
        );
        assert_eq!(page["more"], false);
        assert_eq!(
            page["through"].as_str().unwrap().len(),
            cursor["through"].as_str().unwrap().len()
        );
    }
    // A truncated page also depends on the first omitted, visible row.
    let s = lab.state();
    let mut conn = Connection::admitted(PEER, &s).unwrap();
    let (parts, bytes) = signed_as(
        &s,
        &mut conn,
        "/client/history",
        &json!({"fleet":"red","limit":1,"after":cursor["through"]}),
        None,
        None,
        "other",
    );
    let mut reply = lab
        .writer()
        .http(&ctx, &mut conn, &parts, &bytes, now())
        .unwrap();
    let truncated = reply.extensions_mut().remove::<http::Release>().unwrap();
    assert_eq!(json_body_axum(reply).await["more"], true);
    let mut hidden = (*s).clone();
    hidden.records.retain(|r| r["id"] != "not-inspectable");
    assert!(
        truncated
            .check(&hidden, &lab.writer().store.turns, &ctx, now())
            .is_err()
    );
    assert_eq!(open[1].who.client(), other.client());
    let check = |lab: &mut Lab, index: usize| {
        open[index].check(&lab.state(), &lab.writer().store.turns, &ctx, now())
    };
    assert!(check(&mut lab, 0).is_ok());
    assert!(check(&mut lab, 1).is_ok());
    lab.writer()
        .update(|s| {
            s.objects.iter_mut().find(|o| o["id"] == "viewer").unwrap()["open"] = json!(false);
            s.trust.active_mut()?.cut_client(&sibling, false)
        })
        .unwrap();
    assert!(check(&mut lab, 0).is_err());
    assert!(check(&mut lab, 1).is_err());
    lab.writer()
        .update(|s| {
            s.trust
                .active_mut()?
                .clients
                .get_mut(&sibling)
                .unwrap()
                .frozen = false;
            Ok(())
        })
        .unwrap();
    assert!(check(&mut lab, 0).is_err());
    assert!(authenticated(&mut lab.writer(), "other").is_ok());
}

async fn json_body_axum(response: axum::response::Response) -> Value {
    serde_json::from_slice(
        &body::to_bytes(response.into_body(), http::LIMIT)
            .await
            .unwrap(),
    )
    .unwrap()
}

async fn wire(
    socket: &std::path::Path,
    ids: &Value,
    path: &str,
    input: Value,
    last: Option<&str>,
) -> hyper::Response<hyper::body::Incoming> {
    use hyper::{Request, client::conn::http2};
    use hyper_util::rt::{TokioExecutor, TokioIo};
    let io = tokio::net::UnixStream::connect(socket).await.unwrap();
    let (mut tx, conn) =
        http2::handshake::<_, _, axum::body::Body>(TokioExecutor::new(), TokioIo::new(io))
            .await
            .unwrap();
    tokio::spawn(conn);
    let req = || {
        Request::post(format!("http://localhost{path}"))
            .version(hyper::Version::HTTP_2)
            .header("content-type", "application/json")
    };
    let probe = tx
        .send_request(req().body(axum::body::Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(probe.status(), 401);
    let nonce = probe.headers()["www-authenticate"].to_str().unwrap();
    let headers = BTreeMap::from([
        ("conduit-interface", B64.encode(canonical(&ROOT).unwrap())),
        (
            "conduit-client",
            B64.encode(canonical(&ids["client"]).unwrap()),
        ),
    ]);
    let body = input.to_string();
    let mut envelope = json!({"controller":ids["controller"],"client":ids["client"],"interface":ROOT,
        "nonce":nonce.split('"').nth(3).unwrap(),"expires":nonce.split('"').nth(5).unwrap()});
    let mut payload = envelope.clone();
    payload["headers"] = json!(headers);
    payload["method"] = json!("POST");
    payload["path"] = json!(path);
    payload["bodyHash"] = json!(digest(&body));
    envelope["signature"] = json!(sign(
        "request",
        &canonical(&json!(["request-v1", payload])).unwrap()
    ));
    let mut request = req().header(
        "authorization",
        format!("Conduit {}", B64.encode(canonical(&envelope).unwrap())),
    );
    for (k, v) in headers {
        request = request.header(k, v);
    }
    if let Some(last) = last {
        request = request.header("last-event-id", last);
    }
    let reply = tx
        .send_request(request.body(axum::body::Body::from(body)).unwrap())
        .await
        .unwrap();
    assert_eq!(reply.version(), hyper::Version::HTTP_2);
    assert_eq!(reply.headers()["cache-control"], "no-store");
    reply
}

async fn json_body(reply: hyper::Response<hyper::body::Incoming>) -> Value {
    serde_json::from_slice(
        &axum::body::to_bytes(axum::body::Body::new(reply.into_body()), http::LIMIT)
            .await
            .unwrap(),
    )
    .unwrap()
}

fn change(shell: &Arc<crate::Shell>, f: impl FnOnce(&mut State, &mut Batch) -> Result<()>) {
    let mut locked = shell.writer.lock().unwrap();
    Writer::new(&mut locked, Publisher::Shell(shell))
        .update_with_feed(f)
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn feed_tail_on_verified_socket() {
    use futures_util::StreamExt;
    use tokio::time::{Duration as Wall, timeout};
    let (_dir, shell, ids, _) = socket::serving_fixture().await;
    change(&shell, |s, _| {
        fleets(s);
        Ok(())
    });
    let socket = service::bind(&shell).unwrap().unwrap();
    let path = socket.path().to_owned();
    let end = tokio_util::sync::CancellationToken::new();
    let executor = Arc::new(crate::server::ServingExecutor::new(Arc::new(
        crate::MissingExecutor,
    )));
    let task = tokio::spawn(service::serve(socket, shell.clone(), executor, end.clone()));
    let first = wire(&path, &ids, "/client/history", json!({"fleet":"red"}), None).await;
    assert_eq!(first.status(), 200);
    let page = json_body(first).await;
    let cursor = page["through"].as_str().unwrap();
    let input = json!({"fleet":"red","cursor":cursor});
    let mismatch = wire(&path, &ids, "/client/stream", input.clone(), Some("wrong")).await;
    assert_eq!(mismatch.status(), 400);
    assert_eq!(json_body(mismatch).await["diagnostic"]["ruleId"], "IFC-076");
    change(&shell, |s, batch| publish(s, batch, "between", "one"));
    let start = std::time::Instant::now();
    let response = wire(&path, &ids, "/client/stream", input, Some(cursor)).await;
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-type"], "text/event-stream");
    let mut frames = axum::body::Body::new(response.into_body()).into_data_stream();
    let frame = timeout(Wall::from_secs(5), frames.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    eprintln!(
        "first event {} us, {} frame bytes",
        start.elapsed().as_micros(),
        frame.len()
    );
    let text = std::str::from_utf8(&frame).unwrap();
    assert!(text.ends_with("\n\n"));
    let next = text.lines().next().unwrap().strip_prefix("id: ").unwrap();
    let event: Value =
        serde_json::from_str(text.lines().nth(1).unwrap().strip_prefix("data: ").unwrap()).unwrap();
    assert_eq!(event["prev"], cursor);
    assert_eq!(event["change"]["record"], "between");
    let catch = wire(
        &path,
        &ids,
        "/client/history",
        json!({"fleet":"red","after":cursor,"wait":0}),
        None,
    )
    .await;
    assert_eq!(
        json_body(catch).await["events"][0]["eventId"],
        event["eventId"]
    );
    let poll = wire(
        &path,
        &ids,
        "/client/history",
        json!({"fleet":"red","after":next,"wait":10}),
        None,
    );
    tokio::pin!(poll);
    tokio::select! {
        _=&mut poll=>panic!("idle poll returned early"),
        _=tokio::time::sleep(Wall::from_millis(50))=>()
    }
    change(&shell, |s, batch| publish(s, batch, "hidden", "two"));
    // A slow machine can already have reached the regular five-second
    // bookmark. Only that empty link may precede the next visible record.
    let mut previous = next.to_owned();
    let mut bookmarks = 0;
    let mut link = |bytes: &[u8]| {
        let frame = std::str::from_utf8(bytes).unwrap();
        let mut lines = frame.lines();
        let through = lines.next().unwrap().strip_prefix("id: ").unwrap();
        let data: Value =
            serde_json::from_str(lines.next().unwrap().strip_prefix("data: ").unwrap()).unwrap();
        assert_eq!(data["prev"], previous);
        if data["kind"] == "bookmark" {
            bookmarks += 1;
            assert!(start.elapsed() >= Wall::from_secs(5 * bookmarks));
            assert_eq!(data, json!({"kind":"bookmark","prev":previous}));
        }
        previous = through.into();
        data
    };
    if let Ok(chunk) = timeout(Wall::from_millis(50), frames.next()).await {
        assert_eq!(link(&chunk.unwrap().unwrap())["kind"], "bookmark");
    }
    change(&shell, |s, batch| publish(s, batch, "new", "coordinator"));
    let later = timeout(Wall::from_secs(15), poll).await.unwrap();
    let result = json_body(later).await;
    assert_eq!(result["events"][0]["change"]["record"], "new");
    loop {
        let new = timeout(Wall::from_secs(15), frames.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let data = link(&new);
        if data["kind"] != "bookmark" {
            assert_eq!(data["eventId"], result["events"][0]["eventId"]);
            break;
        }
    }
    let before = shell.state().unwrap().invocations.clone();
    change(&shell, |s, _| {
        s.trust
            .active_mut()?
            .cut_client(ids["client"].as_str().unwrap(), false)
    });
    assert!(!matches!(
        timeout(Wall::from_secs(3), frames.next()).await.unwrap(),
        Some(Ok(_))
    ));
    drop(frames);
    let start = shell.state().unwrap().records.len();
    let frozen = wire(
        &path,
        &ids,
        "/client/history",
        json!({"fleet":"red","after":"invalid"}),
        None,
    )
    .await;
    assert_eq!(frozen.status(), 401);
    let reason = frozen.headers()["conduit-reason"]
        .to_str()
        .unwrap()
        .to_owned();
    let problem = json_body(frozen).await;
    assert_eq!(problem["diagnostic"]["ruleId"], "CLT-004");
    let state = shell.state().unwrap();
    let mut reads = state.records[start..]
        .iter()
        .filter(|r| r["type"] == "feed-read");
    let data = &reads.next().unwrap()["data"];
    assert!(reads.next().is_none());
    assert_eq!(data["reason"], reason);
    assert_eq!(data["ruleId"], problem["diagnostic"]["ruleId"]);
    assert_eq!(data["identityStatus"], "not-established");
    assert!(data.get("caller").is_none());
    assert_eq!(shell.state().unwrap().invocations, before);
    end.cancel();
    timeout(Wall::from_secs(5), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

struct AgentFeed {
    ids: Value,
    dir: TempDir,
    shell: Arc<crate::Shell>,
    agent: String,
    client: rmcp::service::RunningService<rmcp::RoleClient, ()>,
    stop: tokio_util::sync::CancellationToken,
    task: tokio::task::JoinHandle<std::io::Result<()>>,
}

async fn agent_feed() -> AgentFeed {
    use crate::server::{ServingExecutor, listener_router};
    use rmcp::{
        ClientServiceExt,
        model::ProtocolVersion,
        service::ClientLifecycleMode,
        transport::{
            StreamableHttpClientTransport,
            streamable_http_client::StreamableHttpClientTransportConfig,
        },
    };
    use tokio_util::sync::CancellationToken;
    let (dir, mut shell, ids, _) = socket::serving_fixture().await;
    // NAM-023 checks the current manifest as well as the held contract.
    // Export history only in this fixture's in-memory core.
    let context = &mut Arc::get_mut(&mut shell).unwrap().context;
    let builtin = context.builtin.as_mut().unwrap();
    builtin.manifest.as_mut().unwrap()["exports"]
        .as_array_mut()
        .unwrap()
        .push(json!("history.v1"));
    let scope = context.core_environment.scopes.get_mut("core").unwrap();
    scope.contracts.insert("history.v1".into(),json!({"kind":"Operation","metadata":{"name":"history.v1"},"spec":{"description":"Read permitted changes","inputSchema":{"type":"object"}}}));
    if let Some(exports) = &mut scope.exports {
        exports.push("history.v1".into());
    }
    let agent = uuid::Uuid::new_v4().to_string();
    let core = &shell.context.core_package;
    change(&shell, |s, _| {
        fleets(s);
        let red = s.objects.iter_mut().find(|o| o["id"] == "red").unwrap();
        red["type"] = json!(format!("{core}#fleet.v1"));
        red["resolved_implementations"][format!("{core}#history.v1")] =
            json!({"source":"controller"});
        s.allocated_ids.insert(agent.clone());
        s.objects.push(
            json!({"kind":"Agent","state":"ready","name":"listener","id":agent,"owner":"red"}),
        );
        // An explicit, synthetic controller grant. The bundled Agent's history
        // operation has a different address and must never permit this read.
        s.objects.push(json!({"id":"journal","kind":"Conduit","consumer":agent,"target":"red","protocol":"mcp","name":"journal","local_name":"log","state":"ready","open":true,"operations":[format!("{core}#history.v1"),format!("{core}#inspect.v1")]}));
        Ok(())
    });
    crate::install_crypto_provider();
    let socket = dir.path().join("mcp");
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    let stop = CancellationToken::new();
    let executor = Arc::new(ServingExecutor::new(Arc::new(crate::MissingExecutor)));
    let router = listener_router(shell.clone(), executor, stop.clone(), Arc::default());
    let task = tokio::spawn(async move {
        axum::serve(
            crate::client_api::AgentListener(listener),
            router.into_make_service_with_connect_info::<crate::client_api::AgentGate>(),
        )
        .await
    });
    let token = shell
        .authority
        .token(&agent, &shell.config.controller_url)
        .unwrap();
    let http = reqwest::Client::builder()
        .no_proxy()
        .unix_socket(socket)
        .build()
        .unwrap();
    let client = ()
        .serve_with_lifecycle(
            StreamableHttpClientTransport::with_client(
                http,
                StreamableHttpClientTransportConfig::with_uri("http://localhost/mcp")
                    .auth_header(token),
            ),
            ClientLifecycleMode::Discover {
                preferred_versions: vec![ProtocolVersion::V_2026_07_28],
            },
        )
        .await
        .unwrap();
    AgentFeed {
        ids,
        dir,
        shell,
        agent,
        client,
        stop,
        task,
    }
}

fn history_call(args: Value) -> rmcp::model::CallToolRequestParams {
    serde_json::from_value(json!({"name":"log.history.v1","arguments":args})).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn feed_oversize_agent_history_audits_the_returned_gap() {
    agent_gap(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn feed_oversize_agent_poll_audits_the_returned_gap() {
    agent_gap(true).await;
}

async fn agent_gap(wait: bool) {
    use tokio::time::{Duration as Wall, timeout};
    let AgentFeed {
        dir: _dir,
        shell,
        agent,
        client,
        stop,
        task,
        ..
    } = agent_feed().await;
    let initial = client
        .call_tool(history_call(json!({"fleet":"red"})))
        .await
        .unwrap()
        .structured_content
        .unwrap();
    assert_eq!(initial["events"], json!([]));
    let mut input = json!({"fleet":"red","after":initial["through"]});
    if wait {
        input["wait"] = json!(30);
    } else {
        change(&shell, publish_oversize);
    }
    let start = shell.state().unwrap().records.len();
    let reply = {
        let poll = client.call_tool(history_call(input));
        tokio::pin!(poll);
        if wait {
            tokio::select! {
                _=&mut poll=>panic!("empty Agent poll returned before publication"),
                ok=timeout(Wall::from_secs(5),wait_for_reader(&shell, start))=>ok.unwrap()
            }
            change(&shell, publish_oversize);
        }
        timeout(Wall::from_secs(10), poll).await.unwrap()
    };
    let Err(rmcp::ServiceError::McpError(error)) = reply else {
        panic!("expected unavailable history");
    };
    let data = error.data.unwrap();
    let reason = &data[format!("{}reason", shell.context.meta_prefix)];
    let rule = &data["diagnostics"][0]["ruleId"];
    assert_eq!(reason, "unavailable");
    assert_eq!(rule, "IFC-076");
    let snapshot = shell.state().unwrap();
    let rows = &snapshot.records[start..];
    if !wait {
        assert_eq!(rows.len(), 1);
    }
    let audit = gap_audit(rows, "history", rule, &data["gap"]);
    assert_eq!(&audit["reason"], reason);
    assert_eq!(audit["caller"], agent);
    assert_eq!(audit["conduit"], "journal");
    assert_eq!(audit["target"], "red");
    let resumed = client
        .call_tool(history_call(
            json!({"fleet":"red","after":audit["gap"]["cursor"]}),
        ))
        .await
        .unwrap()
        .structured_content
        .unwrap();
    assert_eq!(resumed["events"].as_array().unwrap().len(), 1);
    assert_eq!(resumed["events"][0]["change"]["record"], "next");
    client.cancel().await.unwrap();
    stop.cancel();
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn feed_agent_subscription_subset_and_periodic_read() {
    use rmcp::model::{ServerNotification, SubscriptionFilter};
    use tokio::time::{Duration as Wall, timeout};
    let AgentFeed {
        dir,
        shell,
        agent,
        client,
        stop,
        task,
        ..
    } = agent_feed().await;
    let uri = "conduit://journal/red/log";
    let filter = SubscriptionFilter::builder()
        .resource_subscriptions(["conduit://journal/blue/log", uri])
        .tools_list_changed()
        .build();
    let mut sub = client.listen(filter.clone()).await.unwrap();
    assert_eq!(
        sub.acknowledged().resource_subscriptions,
        Some(vec![uri.to_owned()])
    );
    assert_eq!(sub.acknowledged().tools_list_changed, Some(true));
    let initial = client
        .call_tool(history_call(json!({"fleet":"red"})))
        .await
        .unwrap()
        .structured_content
        .unwrap();
    assert_eq!(initial["events"], json!([]));
    change(&shell, |s, batch| publish(s, batch, "unrelated", "two"));
    assert!(timeout(Wall::from_millis(100), sub.next()).await.is_err());
    change(&shell, |s, batch| publish(s, batch, "noticed", "one"));
    assert!(matches!(
        timeout(Wall::from_secs(10), sub.next())
            .await
            .unwrap()
            .unwrap(),
        Some(ServerNotification::ResourceUpdatedNotification(_))
    ));
    drop(sub);
    change(&shell, |s, batch| {
        publish(s, batch, "missed", "coordinator")
    });
    let mut again = client.listen(filter).await.unwrap();
    assert_eq!(
        again.acknowledged().resource_subscriptions,
        Some(vec![uri.into()])
    );
    let args = json!({"fleet":"red","after":initial["through"]});
    let current = client
        .call_tool(history_call(args.clone()))
        .await
        .unwrap()
        .structured_content
        .unwrap();
    assert_eq!(
        current["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["change"]["record"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["noticed", "missed"]
    );
    let held = crate::client_api::feed::Agent::open(&shell, &agent, "log", &args, false).unwrap();
    change(&shell, |s, batch| {
        for i in 0..1025 {
            publish(s, batch, &format!("hint-{i}"), "one")?;
        }
        Ok(())
    });
    let hints = timeout(Wall::from_secs(30), async {
        let mut count = 0;
        while let Some(event) = again.next().await.unwrap() {
            assert!(matches!(
                event,
                ServerNotification::ResourceUpdatedNotification(_)
            ));
            count += 1;
        }
        count
    })
    .await
    .unwrap();
    assert_eq!(hints, 11);
    let Some(rmcp::service::SubscriptionEnd::Graceful(result)) = again.end() else {
        panic!("missing completion after the last hint");
    };
    let end = &result.meta[&format!("{}end", shell.context.meta_prefix)];
    assert_eq!(end["ruleId"], "IFC-078");
    assert!(end["detail"].as_str().unwrap().contains("committed"));
    let resumed = client
        .call_tool(history_call(json!({"fleet":"red","after":end["cursor"]})))
        .await
        .unwrap()
        .structured_content
        .unwrap();
    assert_eq!(resumed["events"].as_array().unwrap().len(), 1);
    assert_eq!(resumed["events"][0]["change"]["record"], "hint-1024");
    use axum::serve::Listener;
    use tokio::io::AsyncWriteExt;
    let path = dir.path().join("blocked");
    let mut listener =
        crate::client_api::AgentListener(tokio::net::UnixListener::bind(&path).unwrap());
    let _peer = tokio::net::UnixStream::connect(path).await.unwrap();
    let (mut io, gate) = listener.accept().await;
    let reader = Arc::new(std::sync::Mutex::new(Some(held.clone())));
    assert!(gate.protect(&shell, &reader));
    assert!(gate.protect(&shell, &reader));
    assert!(!gate.protect(&shell, &Arc::default()));
    let queued = vec![0u8; 4 * 1024 * 1024];
    let mut pending = std::pin::pin!(io.write_all(&queued));
    assert!(timeout(Wall::from_millis(50), &mut pending).await.is_err());
    change(&shell, |s, _| {
        let grant = s.objects.iter_mut().find(|o| o["id"] == "journal").unwrap();
        grant["open"] = json!(false);
        Ok(())
    });
    assert_eq!(
        timeout(Wall::from_secs(3), pending)
            .await
            .unwrap()
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::PermissionDenied
    );
    assert!(held.check(&shell.state().unwrap(), &shell.context).is_err());
    assert!(client.call_tool(history_call(args)).await.is_err());
    assert!(shell.state().unwrap().invocations.is_empty());
    drop(again);
    client.cancel().await.unwrap();
    stop.cancel();
    task.abort();
}

#[tokio::test]
async fn feed_turn_reference_expiry_and_original_grant() {
    let (mut lab, ctx, _) = verifier_lab();
    let op = "example.org/worker#work.v1";
    lab.writer().update_with_feed(|s, batch|{
        fleets(s);
        s.objects.extend([
            json!({"kind":"Conduit","id":"inspect-red","protocol":"mcp","open":true,"state":"ready","consumer":ROOT,"target":"red","operations":[format!("{}#inspect.v1",ctx.core_package)]}),
            json!({"kind":"Conduit","id":"original","name":"worker","protocol":"mcp","open":true,"state":"ready","consumer":ROOT,"target":"coordinator","operations":[op]})]);
        s.invocations.push(json!({"id":"turn","caller":ROOT,"sender":ROOT,"target":"coordinator","attempt":2,"state":"in-progress","operation":op,"contract":{"spec":{"startsModelWork":true}},"conduit":"original"}));
        let evidence=conduit_controller::Evidence{time:"2024-06-30T12:00:00Z".into(),ids:vec!["start".into()],revisions:vec![],suffixes:vec![],state_bytes:None};
        conduit_controller::records::client_event(s,batch,&evidence,"invocation-dispatched",json!({"invocation":"turn","target":"coordinator","attempt":2,"arguments":"private-marker"}),"fixture")
    }).unwrap();
    let filter = json!(["turn-started", "turn-ended"]);
    let start = page(&mut lab, &ctx, json!({"fleet":"red","filter":filter})).await;
    assert_eq!(start["events"][0]["kind"], "turn-started");
    let before = lab.state();
    let size = serde_json::to_vec(before.as_ref()).unwrap().len();
    lab.writer().update_with_feed(|s, batch|{
        let v=s.invocations.last_mut().unwrap();
        v["state"]=json!("succeeded");
        v["retained"]=json!({"outputs":{"text":"private-marker"},"content":[]});
        let evidence=conduit_controller::Evidence{time:"2024-06-30T12:00:04Z".into(),ids:vec!["end".into()],revisions:vec![],suffixes:vec![],state_bytes:None};
        conduit_controller::records::client_event(s,batch,&evidence,"invocation-ended",json!({"invocation":"turn","target":"coordinator","attempt":2,"partial":"private-marker"}),"fixture")?;
        // Enrichment happens after allocation.
        s.records.last_mut().unwrap()["data"]["outcome"]=json!("succeeded");
        Ok(())
    }).unwrap();
    let state = lab.state();
    let mut plain = (*state).clone();
    plain.journal.clear();
    plain.journals.clear();
    plain.cursor_seal = None;
    eprintln!(
        "turn state bytes {} before, {} after, {} without feed fields",
        size,
        serde_json::to_vec(state.as_ref()).unwrap().len(),
        serde_json::to_vec(&plain).unwrap().len()
    );
    assert!(
        !serde_json::to_string(&state.journal)
            .unwrap()
            .contains("private-marker")
    );
    lab.reopen();
    let args = json!({"fleet":"red","filter":filter,"after":start["through"]});
    let end = page(&mut lab, &ctx, args.clone()).await;
    assert_eq!(end["events"][0]["kind"], "turn-ended");
    assert_eq!(end["events"][0]["change"]["state"], "succeeded");
    assert_eq!(
        end["events"][0]["change"]["output"],
        json!({"invocation":"turn","attempt":2})
    );
    assert!(!end.to_string().contains("private-marker"));
    lab.writer()
        .update(|s| {
            s.invocations
                .last_mut()
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove("retained");
            Ok(())
        })
        .unwrap();
    let expired = page(&mut lab, &ctx, args.clone()).await;
    assert_eq!(expired["events"][0]["change"]["gap"]["missing"], "output");
    lab.writer()
        .update(|s| {
            let path = s
                .objects
                .iter_mut()
                .find(|o| o["id"] == "original")
                .unwrap();
            let mut next = path.clone();
            next["id"] = json!("replacement");
            path["open"] = json!(false);
            s.objects.push(next);
            s.invocations.last_mut().unwrap()["retained"] =
                json!({"outputs":{"text":"private-marker"}});
            Ok(())
        })
        .unwrap();
    let closed = page(&mut lab, &ctx, args).await;
    assert!(closed["events"][0]["change"].get("output").is_none());
    assert_eq!(closed["events"][0]["eventId"], end["events"][0]["eventId"]);
}

#[tokio::test]
async fn feed_bound_readers_and_fail_closed_on_audit_loss() {
    let (mut lab, ctx, _) = verifier_lab();
    let mut held = vec![];
    for _ in 0..4 {
        let s = lab.state();
        let mut conn = Connection::admitted(PEER, &s).unwrap();
        let (parts, bytes) = signed_frame(
            &s,
            &mut conn,
            "/client/history",
            &json!({"fleet":null}),
            None,
            None,
        );
        let response = lab
            .writer()
            .http(&ctx, &mut conn, &parts, &bytes, now())
            .unwrap();
        assert_eq!(response.status(), 200);
        held.push(response);
    }
    let problem = post(
        &mut lab,
        &ctx,
        "/client/history",
        json!({"fleet":null}),
        None,
        503,
    )
    .await;
    assert_eq!(problem["diagnostic"]["ruleId"], "ACC-037");
    held.clear();
    let s = lab.state();
    let mut conn = Connection::admitted(PEER, &s).unwrap();
    let (parts, bytes) = signed_frame(
        &s,
        &mut conn,
        "/client/history",
        &json!({"fleet":null}),
        None,
        None,
    );
    lab.writer().store.fault.replace(Some(WriteFault::Write));
    let response = lab.writer().http(&ctx, &mut conn, &parts, &bytes, now());
    assert!(response.is_err() || response.unwrap().status() == 503);
    assert_eq!(lab.state().journal, s.journal);
}

#[tokio::test(start_paused = true)]
async fn feed_blocked_socket_rechecks_on_freeze_and_times_out() {
    use axum::serve::Listener;
    use tokio::{
        io::AsyncWriteExt,
        net::UnixStream,
        time::{Duration as Wall, timeout},
    };
    let (_dir, shell, ids, peer) = socket::serving_fixture().await;
    let mut socket = service::bind(&shell).unwrap().unwrap();
    let mut readers = vec![];
    for _ in 0..2 {
        let client = UnixStream::connect(socket.path()).await.unwrap();
        let (writer, session) = socket.accept().await;
        let s = shell.state().unwrap();
        let mut conn = Connection::admitted(peer, &s).unwrap();
        let (parts, bytes) = signed_as(
            &s,
            &mut conn,
            "/client/history",
            &json!({"fleet":null}),
            None,
            None,
            "request",
        );
        let mut reply = Writer::new(&mut shell.writer.lock().unwrap(), Publisher::Shell(&shell))
            .http(&shell.context, &mut conn, &parts, &bytes, now())
            .unwrap();
        let release = reply.extensions_mut().remove::<http::Release>().unwrap();
        session.protect(&shell, release).unwrap();
        readers.push((client, writer));
    }
    let block = vec![0; 4 * 1024 * 1024];
    let [(_, one), (_, two)] = readers.as_mut_slice() else {
        unreachable!()
    };
    let mut first = std::pin::pin!(one.write_all(&block));
    assert!(timeout(Wall::from_millis(30), &mut first).await.is_err());
    tokio::time::advance(Wall::from_secs(31)).await;
    let stalled = timeout(Wall::from_secs(1), first)
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(stalled.kind(), std::io::ErrorKind::TimedOut);
    let mut second = std::pin::pin!(two.write_all(&block));
    assert!(timeout(Wall::from_millis(30), &mut second).await.is_err());
    change(&shell, |s, _| {
        s.trust
            .active_mut()?
            .cut_client(ids["client"].as_str().unwrap(), false)
    });
    let cut = timeout(Wall::from_secs(1), second)
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(cut.kind(), std::io::ErrorKind::PermissionDenied);
}

#[tokio::test]
async fn feed_purge_invalidates_pinned_history() {
    let (mut lab, ctx, _) = verifier_lab();
    lab.writer()
        .update(|s| {
            fleets(s);
            Ok(())
        })
        .unwrap();
    let start = page(&mut lab, &ctx, json!({"fleet":"red"})).await;
    lab.writer()
        .update_with_feed(|s, batch| {
            publish(s, batch, "late", "one")?;
            publish(s, batch, "other", "coordinator")
        })
        .unwrap();
    let cut = page(&mut lab, &ctx, json!({"fleet":"red","limit":1})).await;
    ready::ready_call(
        &mut lab,
        &ctx,
        "management",
        "purge.v1",
        json!({"before":"2021-01-01T00:00:00Z"}),
        200,
    )
    .await;
    lab.reopen();
    for input in [
        json!({"fleet":"red","after":start["through"]}),
        json!({"fleet":"red","older":cut["older"]}),
    ] {
        let problem = post(&mut lab, &ctx, "/client/history", input, None, 503).await;
        assert_eq!(problem["diagnostic"]["ruleId"], "IFC-076");
        assert!(problem["gap"].is_object());
    }
    let fresh = page(&mut lab, &ctx, json!({"fleet":"red"})).await;
    assert_eq!(fresh["events"], json!([]));
    assert_eq!(fresh["gap"]["missing"], "prefix");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn feed_poll_without_hints_and_gap_after_headers() {
    use futures_util::StreamExt;
    use tokio::time::{Duration as Wall, timeout};
    let (_dir, shell, ids, _) = socket::serving_fixture().await;
    change(&shell, |s, batch| {
        fleets(s);
        publish(s, batch, "first", "one")
    });
    let socket = service::bind(&shell).unwrap().unwrap();
    let path = socket.path().to_owned();
    let end = tokio_util::sync::CancellationToken::new();
    let executor = Arc::new(crate::server::ServingExecutor::new(Arc::new(
        crate::MissingExecutor,
    )));
    let task = tokio::spawn(service::serve(socket, shell.clone(), executor, end.clone()));
    let initial =
        json_body(wire(&path, &ids, "/client/history", json!({"fleet":"red"}), None).await).await;
    let wait = std::time::Instant::now();
    let idle = json_body(
        wire(
            &path,
            &ids,
            "/client/history",
            json!({"fleet":"red","after":initial["through"],"wait":1}),
            None,
        )
        .await,
    )
    .await;
    assert!(wait.elapsed() >= Wall::from_secs(1));
    assert_eq!(idle["events"], json!([]));
    let through = idle["through"].as_str().unwrap();
    let stream = wire(
        &path,
        &ids,
        "/client/stream",
        json!({"fleet":"red","cursor":through}),
        Some(through),
    )
    .await;
    assert_eq!(stream.status(), 200);
    let mut frames = axum::body::Body::new(stream.into_body()).into_data_stream();
    let poll = wire(
        &path,
        &ids,
        "/client/history",
        json!({"fleet":"red","after":through,"wait":10}),
        None,
    );
    tokio::pin!(poll);
    let changes = shell.writer.lock().unwrap().store.publications.clone();
    let registered = async {
        while changes.receiver_count() < 2 {
            tokio::time::sleep(Wall::from_millis(5)).await;
        }
    };
    tokio::select! {
        _=&mut poll=>panic!("empty poll returned before its deadline"),
        ok=timeout(Wall::from_secs(6),registered)=>ok.unwrap()
    }
    // Both readers keep the old, live channel. No further commit wakes either.
    shell.writer.lock().unwrap().store.publications = tokio::sync::watch::channel(()).0;
    change(&shell, |s, batch| {
        publish(s, batch, "missed-wake", "coordinator")
    });
    let result = json_body(timeout(Wall::from_secs(4), poll).await.unwrap()).await;
    assert_eq!(result["events"][0]["change"]["record"], "missed-wake");
    let event = timeout(Wall::from_secs(4), frames.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(std::str::from_utf8(&event).unwrap().contains("missed-wake"));
    change(&shell, |s, _| {
        s.journals.get_mut("red").unwrap().generation += 1;
        Ok(())
    });
    let gap = timeout(Wall::from_secs(4), frames.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let gap = std::str::from_utf8(&gap).unwrap();
    assert!(gap.starts_with("event: gap\ndata: ") && gap.ends_with("\n\n"));
    assert!(gap.contains("IFC-076") && !gap.contains("id: "));
    // HTTP/2 can carry END_STREAM on an empty DATA frame.
    timeout(Wall::from_secs(4), async {
        while let Some(chunk) = frames.next().await {
            assert!(chunk.unwrap().is_empty());
        }
    })
    .await
    .unwrap();
    end.cancel();
    timeout(Wall::from_secs(5), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn feed_tail_bound_resumes_exactly_with_linear_rechecks() {
    use futures_util::TryStreamExt;
    use tokio::time::{Duration as Wall, timeout};
    let (_dir, shell, ids, _) = socket::serving_fixture().await;
    change(&shell, |s, _| {
        fleets(s);
        Ok(())
    });
    let socket = service::bind(&shell).unwrap().unwrap();
    let path = socket.path().to_owned();
    let end = tokio_util::sync::CancellationToken::new();
    let executor = Arc::new(crate::server::ServingExecutor::new(Arc::new(
        crate::MissingExecutor,
    )));
    let task = tokio::spawn(service::serve(socket, shell.clone(), executor, end.clone()));
    let initial =
        json_body(wire(&path, &ids, "/client/history", json!({"fleet":"red"}), None).await).await;
    let mut cursor = initial["through"].as_str().unwrap().to_owned();
    let rechecks = shell.writer.lock().unwrap().store.feed_rechecks.clone();
    change(&shell, |s, batch| {
        for i in 0..1024 {
            publish(s, batch, &format!("r{i}"), "one")?;
        }
        Ok(())
    });
    let stream = |cursor: String| {
        let path = &path;
        let ids = &ids;
        async move {
            let reply = wire(
                path,
                ids,
                "/client/stream",
                json!({"fleet":"red","cursor":cursor}),
                Some(&cursor),
            )
            .await;
            assert_eq!(reply.status(), 200);
            // Each batch commits its audit results before delivery. Bound idle
            // time between reads and require EOF even after the terminal frame.
            let mut chunks = body::Body::new(reply.into_body())
                .into_data_stream()
                .try_filter(|chunk| std::future::ready(!chunk.is_empty()));
            let mut bytes = Vec::new();
            while let Some(chunk) = timeout(Wall::from_secs(30), chunks.try_next())
                .await
                .expect("stream stalled before EOF")
                .unwrap()
            {
                assert!(bytes.len() + chunk.len() <= 2 * 1024 * 1024);
                bytes.extend_from_slice(&chunk);
            }
            String::from_utf8(bytes).unwrap()
        }
    };
    // No further event is needed to trigger the terminal frame.
    let start = shell.state().unwrap().records.len();
    let text = stream(cursor.clone()).await;
    {
        let state = shell.state().unwrap();
        let mut reads = state.records[start..]
            .iter()
            .filter(|r| r["type"] == "feed-read");
        for _ in 0..1024 {
            let data = &reads.next().expect("missing frame result")["data"];
            assert_eq!(data["outcome"], "succeeded");
            assert_eq!(data["ruleId"], "IFC-075");
        }
        assert!(reads.next().is_none());
    }
    let mut frames = text.split_terminator("\n\n");
    for i in 0..1024 {
        let frame = frames.next().unwrap();
        let (id, data) = frame.split_once("\ndata: ").unwrap();
        let event: Value = serde_json::from_str(data).unwrap();
        assert_eq!(event["prev"], cursor);
        assert_eq!(event["change"]["record"], format!("r{i}"));
        cursor = id.strip_prefix("id: ").unwrap().to_owned();
    }
    let end_data = |frame: &str| -> Value {
        let data = frame.strip_prefix("event: end\ndata: ").unwrap();
        let end: Value = serde_json::from_str(data).unwrap();
        assert_eq!(end["ruleId"], "IFC-075");
        assert!(end["detail"].is_string());
        end
    };
    let terminal = end_data(frames.next().expect("missing stream end"));
    assert!(frames.next().is_none() && text.ends_with("\n\n"));
    assert_eq!(terminal["cursor"], cursor);
    assert!(terminal["detail"].as_str().unwrap().contains("limit"));
    let work = rechecks.load(std::sync::atomic::Ordering::Relaxed);
    eprintln!("1024 events, {work} item rechecks");
    // Allow fragmented writes and several coalesced frames per flush. A
    // replay of the growing prefix takes over half a million projections.
    assert!((1024..=16 * 1024).contains(&work), "{work} item rechecks");
    change(&shell, |s, batch| {
        publish(s, batch, "r1024", "coordinator")?;
        publish(s, batch, "hidden", "two")?;
        publish(s, batch, "r1025", "one")
    });
    let resumed = json_body(
        wire(
            &path,
            &ids,
            "/client/history",
            json!({"fleet":"red","after":terminal["cursor"]}),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(resumed["events"].as_array().unwrap().len(), 2);
    assert_eq!(resumed["events"][0]["change"]["record"], "r1024");
    assert_eq!(resumed["events"][1]["change"]["record"], "r1025");
    assert_eq!(resumed["more"], false);

    // A retained reference can be too large for SSE but still fit a page.
    let large = "x".repeat(65536);
    change(&shell, |s, batch| publish(s, batch, &large, "one"));
    let text = stream(resumed["through"].as_str().unwrap().to_owned()).await;
    let oversized = end_data(text.trim_end());
    assert!(oversized["detail"].as_str().unwrap().contains("frame"));
    assert_eq!(oversized["cursor"], resumed["through"]);
    let page = json_body(
        wire(
            &path,
            &ids,
            "/client/history",
            json!({"fleet":"red","after":oversized["cursor"]}),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(page["events"][0]["change"]["record"], large);
    assert!(page.get("gap").is_none());
    end.cancel();
    timeout(Wall::from_secs(5), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

fn inspect_red(s: &mut State, ctx: &Context) {
    fleets(s);
    s.objects
        .push(json!({"kind":"Conduit","id":"inspect-red","protocol":"mcp",
        "open":true,"state":"ready","consumer":ROOT,"target":"red",
        "operations":[format!("{}#inspect.v1",ctx.core_package)]}));
}

#[tokio::test]
async fn feed_instance_observation_resumes_once() {
    use conduit_controller::instances::{Observation, starting};
    instance_change(
        starting,
        |key, evidence| Input::InstanceObserved {
            runtime_identity: None,
            key,
            evidence,
            observation: Observation::Running { provider_id: None },
        },
        "instance-state",
        "running",
    )
    .await;
}

#[tokio::test]
async fn feed_instance_teardown_resumes_once() {
    instance_change(
        conduit_controller::instances::running,
        |key, evidence| Input::InstanceTeardown {
            key,
            evidence,
            group_absent: false,
        },
        "instance-teardown",
        "unknown",
    )
    .await;
}

async fn instance_change(
    seed: fn(&mut State, &Context, &str) -> conduit_controller::instances::Key,
    input: fn(conduit_controller::instances::Key, conduit_controller::Evidence) -> Input,
    action: &str,
    state: &str,
) {
    let (mut lab, ctx, _) = verifier_lab();
    let key = lab
        .writer()
        .update_with_feed(|s, batch| {
            inspect_red(s, &ctx);
            let local = s
                .objects
                .iter()
                .find(|o| o["first_start"] == true && o["kind"] == "Machine")
                .unwrap()["id"]
                .clone();
            s.objects.iter_mut().find(|o| o["id"] == "one").unwrap()["machine"] = local;
            publish(s, batch, "before", "one")?;
            Ok(seed(s, &ctx, "one"))
        })
        .unwrap();
    let before = page(&mut lab, &ctx, json!({"fleet":"red"})).await;
    assert_eq!(before["events"][0]["change"]["record"], "before");
    // Repeating the same evidence after reopening must add neither a
    // second state transition nor a second record.
    for id in ["change", "repeat"] {
        let evidence = conduit_controller::Evidence {
            time: timestamp(now()),
            ids: vec![id.into()],
            revisions: vec![],
            suffixes: vec![],
            state_bytes: None,
        };
        lab.writer()
            .update_with_store(None, |trial, times, _| {
                let next = conduit_controller::step_owned(
                    std::mem::take(&mut trial.state),
                    input(key.clone(), evidence),
                    &ctx,
                )?;
                dispatch::stage(trial, times, next, now());
                Ok(())
            })
            .unwrap();
        lab.reopen();
    }
    let snapshot = lab.state();
    let record = snapshot
        .records
        .iter()
        .find(|r| r["id"] == "change")
        .unwrap();
    assert_eq!(record["data"]["action"], action);
    assert_eq!(record["data"]["instance"], key.instance);
    assert!(!snapshot.journals.contains_key("blue"));
    let after = &before["through"];
    let all = page(&mut lab, &ctx, json!({"fleet":"red","after":after})).await;
    let events = all["events"].as_array().unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["kind"], "instance-state");
    assert_eq!(
        events[0]["change"],
        json!({"object":"one","instance":key.instance,"state":state})
    );
    assert_eq!(events[1]["kind"], "record");
    assert_eq!(events[1]["change"]["record"], "change");
    assert_ne!(events[0]["eventId"], events[1]["eventId"]);
    let first = page(
        &mut lab,
        &ctx,
        json!({"fleet":"red","after":after,"limit":1}),
    )
    .await;
    assert_eq!(first["events"], json!([events[0]]));
    assert_eq!(first["more"], true);
    lab.reopen();
    let rest = page(
        &mut lab,
        &ctx,
        json!({"fleet":"red","after":first["through"]}),
    )
    .await;
    assert_eq!(rest["events"], json!([events[1]]));
    assert_eq!(rest["more"], false);
    let done = page(
        &mut lab,
        &ctx,
        json!({"fleet":"red","after":rest["through"]}),
    )
    .await;
    assert_eq!(done["events"], json!([]));
}

#[tokio::test]
async fn feed_instance_state_round_trip() {
    use conduit_client::feed::{Checkpoint, Event, Page, Reader};
    #[derive(Default)]
    struct Applied(Vec<Value>);
    impl Checkpoint for Applied {
        fn cursor(&self) -> Option<String> {
            None
        }
        fn seen(&self, _: &str) -> Option<[u8; 32]> {
            None
        }
        fn commit(
            &mut self,
            _: Option<&str>,
            events: &[&Event],
            _: &str,
        ) -> std::result::Result<(), conduit_client::Error> {
            self.0.extend(events.iter().map(|e| e.change.clone()));
            Ok(())
        }
    }
    let (mut lab, ctx, _) = verifier_lab();
    let changes = [
        "starting", "running", "stopping", "unknown", "ended", "lost",
    ]
    .map(|state| json!({"object":"one","instance":format!("id-{state}"),"state":state}));
    lab.writer()
        .update_with_feed(|s, batch| {
            inspect_red(s, &ctx);
            for i in 0..changes.len() + 4 {
                publish(s, batch, &format!("fixture-{i}"), "one")?;
            }
            Ok(())
        })
        .unwrap();
    // K owns the transition decision. Supply the stored shape only here.
    let invalid = [
        json!({"object":"one","state":"running"}),
        json!({"object":"one","instance":"id","state":"ready"}),
        json!({"instance":"one","state":"running"}),
        json!({"object":"absent","instance":"one","state":"running"}),
    ];
    lab.writer()
        .update(|s| {
            for (entry, change) in s
                .journal
                .iter_mut()
                .filter(|e| e.scope == "red")
                .zip(changes.iter().chain(&invalid))
            {
                entry.kind = "instance-state".into();
                entry.change = change.clone();
            }
            Ok(())
        })
        .unwrap();
    lab.reopen();
    let wire = page(
        &mut lab,
        &ctx,
        json!({"fleet":"red","filter":["instance-state"]}),
    )
    .await;
    let mut page: Page = serde_json::from_value(wire).unwrap();
    let mut applied = Applied::default();
    let session = Reader::default().take_over();
    session.apply(&mut applied, None, &page, false).unwrap();
    assert_eq!(applied.0, changes);
    for bad in &invalid[..3] {
        page.events[0].change = bad.clone();
        assert!(session.apply(&mut applied, None, &page, false).is_err());
    }
}

fn gap_audit<'a>(rows: &'a [Value], exchange: &str, rule: &Value, gap: &Value) -> &'a Value {
    let mut reads = rows.iter().filter(|r| r["type"] == "feed-read");
    let audit = &reads.next().expect("missing feed-read")["data"];
    assert!(reads.next().is_none(), "duplicate feed-read");
    assert_eq!(audit["exchange"], exchange);
    assert_eq!(audit["reason"], "unavailable");
    assert_eq!(&audit["ruleId"], rule);
    assert_eq!(gap["missing"], "event");
    assert!(!gap["cursor"].as_str().unwrap().is_empty());
    assert_eq!(&audit["gap"], gap);
    assert_ne!(audit["decision"], "allow");
    assert_eq!(audit["permitted"], true);
    assert!(audit.get("outcome").is_none());
    assert!(
        !rows
            .iter()
            .any(|r| r["data"]["exchange"] == exchange && r["data"]["decision"] == "deny")
    );
    audit
}

fn http_gap_audit(shell: &crate::Shell, start: usize, exchange: &str, reply: &Value) {
    let snapshot = shell.state().unwrap();
    let rule = reply
        .get("ruleId")
        .unwrap_or(&reply["diagnostic"]["ruleId"]);
    gap_audit(&snapshot.records[start..], exchange, rule, &reply["gap"]);
}

fn capacity_gap(reply: &Value) -> &str {
    let detail = reply["detail"].as_str().unwrap();
    assert!(detail.contains("page size"));
    assert!(!detail.contains("purge") && !detail.contains("no longer retained"));
    let gap = &reply["gap"];
    assert_eq!(gap["missing"], "event");
    let cursor = gap["cursor"].as_str().unwrap();
    assert!(!cursor.is_empty());
    cursor
}

async fn capacity_problem(reply: hyper::Response<hyper::body::Incoming>) -> Value {
    assert_eq!(reply.status(), 503);
    assert_eq!(reply.headers()["content-type"], "application/problem+json");
    assert_eq!(reply.headers()["conduit-reason"], "unavailable");
    let problem = json_body(reply).await;
    assert_eq!(problem["diagnostic"]["ruleId"], "IFC-076");
    problem
}

async fn resume_after_gap(path: &std::path::Path, ids: &Value, reply: &Value) {
    let cursor = capacity_gap(reply);
    assert_eq!(reply["gap"], json!({"missing":"event","cursor":cursor}));
    let resumed = wire(
        path,
        ids,
        "/client/history",
        json!({"fleet":"red","after":cursor}),
        None,
    )
    .await;
    assert_eq!(resumed.status(), 200);
    let page = json_body(resumed).await;
    assert_eq!(page["events"].as_array().unwrap().len(), 1);
    assert_eq!(page["events"][0]["change"]["record"], "next");
    assert_eq!(page["more"], false);
}

fn publish_oversize(s: &mut State, batch: &mut Batch) -> Result<()> {
    publish(s, batch, &"x".repeat(256 * 1024), "one")?;
    publish(s, batch, "next", "one")
}

async fn wait_for_reader(shell: &crate::Shell, start: usize) {
    // The HTTP challenge also briefly subscribes to publications. Wait for
    // the history request's own record as well as its registered receiver.
    let changes = shell.writer.lock().unwrap().store.publications.clone();
    while changes.receiver_count() == 0
        || !shell.state().unwrap().records[start..]
            .iter()
            .any(|r| r["data"]["exchange"] == "history")
    {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
}

#[tokio::test]
async fn feed_oversize_page_reports_capacity_without_claiming_a_purge() {
    use tokio::time::{Duration as Wall, timeout};
    let (_dir, shell, ids, _) = socket::serving_fixture().await;
    change(&shell, |s, _| {
        fleets(s);
        Ok(())
    });
    let socket = service::bind(&shell).unwrap().unwrap();
    let path = socket.path().to_owned();
    let end = tokio_util::sync::CancellationToken::new();
    let executor = Arc::new(crate::server::ServingExecutor::new(Arc::new(
        crate::MissingExecutor,
    )));
    let task = tokio::spawn(service::serve(socket, shell.clone(), executor, end.clone()));
    let empty =
        json_body(wire(&path, &ids, "/client/history", json!({"fleet":"red"}), None).await).await;
    change(&shell, |s, batch| publish(s, batch, "previous", "one"));
    let initial =
        json_body(wire(&path, &ids, "/client/history", json!({"fleet":"red"}), None).await).await;
    let cursor = initial["through"].as_str().unwrap();
    let start = shell.state().unwrap().records.len();
    let stream = wire(
        &path,
        &ids,
        "/client/stream",
        json!({"fleet":"red","cursor":cursor}),
        Some(cursor),
    )
    .await;
    assert_eq!(stream.status(), 200);
    change(&shell, publish_oversize);
    let bytes = timeout(
        Wall::from_secs(10),
        body::to_bytes(body::Body::new(stream.into_body()), 65536),
    )
    .await
    .unwrap()
    .unwrap();
    let text = std::str::from_utf8(&bytes).unwrap();
    let data = text
        .strip_prefix("event: gap\ndata: ")
        .unwrap()
        .strip_suffix("\n\n")
        .unwrap();
    let terminal: Value = serde_json::from_str(data).unwrap();
    assert_eq!(terminal["ruleId"], "IFC-076");
    http_gap_audit(&shell, start, "stream", &terminal);
    resume_after_gap(&path, &ids, &terminal).await;

    // The same position, encountered before stream headers, is an HTTP problem.
    let work = shell.writer.lock().unwrap().store.feed_rechecks.clone();
    let before = work.load(std::sync::atomic::Ordering::Relaxed);
    let start = shell.state().unwrap().records.len();
    let stream = wire(
        &path,
        &ids,
        "/client/stream",
        json!({"fleet":"red","cursor":cursor}),
        Some(cursor),
    )
    .await;
    let problem = capacity_problem(stream).await;
    assert!(work.load(std::sync::atomic::Ordering::Relaxed) > before);
    http_gap_audit(&shell, start, "stream", &problem);
    resume_after_gap(&path, &ids, &problem).await;
    let start = shell.state().unwrap().records.len();
    let reply = wire(
        &path,
        &ids,
        "/client/history",
        json!({"fleet":"red","after":cursor}),
        None,
    )
    .await;
    let problem = capacity_problem(reply).await;
    http_gap_audit(&shell, start, "history", &problem);
    resume_after_gap(&path, &ids, &problem).await;

    // A stream that already sent a good event must also record its terminal gap.
    let start = shell.state().unwrap().records.len();
    let stream = wire(
        &path,
        &ids,
        "/client/stream",
        json!({"fleet":"red","cursor":empty["through"]}),
        empty["through"].as_str(),
    )
    .await;
    assert_eq!(stream.status(), 200);
    let bytes = timeout(
        Wall::from_secs(10),
        body::to_bytes(body::Body::new(stream.into_body()), 65536),
    )
    .await
    .unwrap()
    .unwrap();
    let (event, gap) = std::str::from_utf8(&bytes)
        .unwrap()
        .split_once("\n\nevent: gap\ndata: ")
        .unwrap();
    assert!(event.contains("previous"));
    let terminal: Value = serde_json::from_str(gap).unwrap();
    assert_eq!(terminal["ruleId"], "IFC-076");
    let snapshot = shell.state().unwrap();
    let reads: Vec<_> = snapshot.records[start..]
        .iter()
        .filter(|r| r["type"] == "feed-read")
        .collect();
    assert_eq!(reads.len(), 2);
    assert_eq!(reads[0]["data"]["outcome"], "succeeded");
    gap_audit(
        std::slice::from_ref(reads[1]),
        "stream",
        &terminal["ruleId"],
        &terminal["gap"],
    );
    end.cancel();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn feed_oversize_long_poll_wakes_with_a_resumable_gap() {
    use tokio::time::{Duration as Wall, timeout};
    let (_dir, shell, ids, _) = socket::serving_fixture().await;
    change(&shell, |s, _| {
        fleets(s);
        Ok(())
    });
    let socket = service::bind(&shell).unwrap().unwrap();
    let path = socket.path().to_owned();
    let end = tokio_util::sync::CancellationToken::new();
    let executor = Arc::new(crate::server::ServingExecutor::new(Arc::new(
        crate::MissingExecutor,
    )));
    let task = tokio::spawn(service::serve(socket, shell.clone(), executor, end.clone()));
    let initial =
        json_body(wire(&path, &ids, "/client/history", json!({"fleet":"red"}), None).await).await;
    let start = shell.state().unwrap().records.len();
    let poll = wire(
        &path,
        &ids,
        "/client/history",
        json!({"fleet":"red","after":initial["through"],"wait":30}),
        None,
    );
    tokio::pin!(poll);
    tokio::select! {
        _=&mut poll=>panic!("empty poll returned before its deadline"),
        ok=timeout(Wall::from_secs(5),wait_for_reader(&shell, start))=>ok.unwrap()
    }
    let work = shell.writer.lock().unwrap().store.feed_rechecks.clone();
    change(&shell, publish_oversize);
    let reply = timeout(Wall::from_secs(10), poll).await.unwrap();
    let problem = capacity_problem(reply).await;
    assert!(work.load(std::sync::atomic::Ordering::Relaxed) > 0);
    http_gap_audit(&shell, start, "history", &problem);
    resume_after_gap(&path, &ids, &problem).await;
    end.cancel();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn feed_oversize_paging_keeps_both_sides_of_the_gap() {
    let (mut lab, ctx, _) = verifier_lab();
    lab.writer()
        .update(|s| {
            fleets(s);
            Ok(())
        })
        .unwrap();
    let start = page(&mut lab, &ctx, json!({"fleet":"red"})).await;
    lab.writer()
        .update_with_feed(|s, batch| {
            publish(s, batch, "previous", "one")?;
            publish(s, batch, &"x".repeat(256 * 1024), "one")
        })
        .unwrap();
    let before = lab.state().records.len();
    let recent = post(
        &mut lab,
        &ctx,
        "/client/history",
        json!({"fleet":"red"}),
        None,
        503,
    )
    .await;
    assert_eq!(recent["diagnostic"]["ruleId"], "IFC-076");
    gap_audit(
        &lab.state().records[before..],
        "history",
        &recent["diagnostic"]["ruleId"],
        &recent["gap"],
    );
    let cut = capacity_gap(&recent);
    lab.writer()
        .update_with_feed(|s, batch| publish(s, batch, "next", "one"))
        .unwrap();
    let first = page(
        &mut lab,
        &ctx,
        json!({"fleet":"red","after":start["through"]}),
    )
    .await;
    assert_eq!(first["events"][0]["change"]["record"], "previous");
    assert_eq!(first["more"], true);
    let last = page(&mut lab, &ctx, json!({"fleet":"red"})).await;
    assert_eq!(last["events"][0]["change"]["record"], "next");
    assert_eq!(last["more"], true);
    let forward_gap = post(
        &mut lab,
        &ctx,
        "/client/history",
        json!({"fleet":"red","after":first["through"]}),
        None,
        503,
    )
    .await;
    let older_gap = post(
        &mut lab,
        &ctx,
        "/client/history",
        json!({"fleet":"red","older":last["older"]}),
        None,
        503,
    )
    .await;
    for problem in [&recent, &forward_gap, &older_gap] {
        assert_eq!(problem["diagnostic"]["ruleId"], "IFC-076");
        let resume = capacity_gap(problem);
        let forward = page(&mut lab, &ctx, json!({"fleet":"red","after":resume})).await;
        assert_eq!(forward["events"][0]["change"]["record"], "next");
    }
    for (problem, pinned) in [
        (&recent, cut),
        (&older_gap, last["through"].as_str().unwrap()),
    ] {
        let back = &problem["gap"]["older"];
        let older = page(&mut lab, &ctx, json!({"fleet":"red","older":back})).await;
        assert_eq!(older["through"], pinned);
        assert_eq!(older["events"][0]["change"]["record"], "previous");
        assert_eq!(older["more"], false);
    }
}
