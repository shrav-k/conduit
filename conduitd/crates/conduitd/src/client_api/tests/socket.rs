//! Real peer credentials, a disposable installation and synthetic signers.
use super::*;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
};
use tokio_util::sync::CancellationToken;

fn setup(mut w: Writer<'_>, ctx: &Context, peer: Peer) -> Value {
    let mut start = input();
    start["machine"]["name"] = json!("local");
    let display = w
        .begin_founding(
            ctx,
            start,
            device("first", Purpose::EnrollConfirmer),
            device_at("request", Purpose::EnrollClient, peer),
            now(),
        )
        .unwrap();
    let codes = complete(&mut w, ctx, &display, "first").unwrap();
    receive(&mut w, codes);
    let who = authenticated_at(&mut w, "request", peer).unwrap();
    let other = admit(&mut w, &who, "other");
    let key = key_id(&w, "first");
    json!({"client":who.client(),"key":key,"interface":who.interface(),
        "controller":input()["trustDomain"],"other":other})
}

async fn read(io: &mut UnixStream) -> (String, Value) {
    let mut bytes = vec![];
    while !bytes.ends_with(b"\r\n\r\n") {
        assert!(bytes.len() < 8192);
        bytes.push(io.read_u8().await.unwrap());
    }
    let headers = String::from_utf8(bytes).unwrap();
    let size = headers
        .lines()
        .find_map(|h| h.strip_prefix("content-length: "))
        .unwrap()
        .parse()
        .unwrap();
    let mut body = vec![0; size];
    io.read_exact(&mut body).await.unwrap();
    (headers, serde_json::from_slice(&body).unwrap())
}

pub(super) async fn serving_fixture() -> (TempDir, Arc<crate::Shell>, Value, Peer) {
    let directory = tempfile::tempdir_in(crate::store_checks::socket_root()).unwrap();
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let ctx = console::tests::context();
    // LOCAL_PEERTOKEN is available on an accepted connection.
    let bootstrap = directory.path().join("bootstrap");
    let listener = UnixListener::bind(&bootstrap).unwrap();
    let client = UnixStream::connect(&bootstrap).await.unwrap();
    let (socket, _) = listener.accept().await.unwrap();
    drop(listener);
    #[cfg(target_os = "macos")]
    let peer = Peer::read(&socket, rustix::process::geteuid().as_raw()).unwrap();
    #[cfg(target_os = "linux")]
    let peer = {
        assert_eq!(
            socket.peer_cred().unwrap().uid(),
            rustix::process::geteuid().as_raw()
        );
        assert!(Peer::read(&socket, rustix::process::geteuid().as_raw()).is_err());
        fixture::synthetic_peer()
    };
    drop(client);
    std::fs::remove_file(bootstrap).unwrap();
    let shell = Arc::new(
        crate::Shell::open(
            directory.path(),
            ctx.clone(),
            crate::Config {
                store: Some(crate::store_checks::kind()),
                ..Default::default()
            },
        )
        .unwrap(),
    );
    let ids = {
        let mut locked = shell.writer.lock().unwrap();
        setup(
            Writer::new(&mut locked, Publisher::Shell(&shell)),
            &ctx,
            peer,
        )
    };
    (directory, shell, ids, peer)
}

#[tokio::test]
async fn management_on_verified_socket_requires_fresh_proof_for_each_call() {
    let (_directory, shell, ids, _) = serving_fixture().await;
    let listener = service::bind(&shell).unwrap().unwrap();
    let path = listener.path().to_owned();
    let cancel = CancellationToken::new();
    let executor = Arc::new(crate::server::ServingExecutor::new(Arc::new(
        crate::MissingExecutor,
    )));
    let server = tokio::spawn(service::serve(
        listener,
        shell.clone(),
        executor,
        cancel.clone(),
    ));
    let socket_path = path;
    let mut client = UnixStream::connect(&socket_path).await.unwrap();
    let path = "/operations/list-clients.v1";
    let start =
        format!("POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\n");
    client
        .write_all(format!("{start}Content-Length: 0\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let (h, v) = read(&mut client).await;
    assert!(h.starts_with("HTTP/1.1 401") && !h.contains("conduit-interface"));
    assert_eq!(v["diagnostic"]["ruleId"], "IFC-032");
    let nonce = h
        .lines()
        .find(|line| line.starts_with("www-authenticate:"))
        .unwrap();
    let body = r#"{"interface":"root"}"#;
    let mut envelope = json!({"controller":ids["controller"],"client":ids["client"],"interface":ROOT,
        "nonce":nonce.split('"').nth(3).unwrap(),"expires":nonce.split('"').nth(5).unwrap()});
    let headers = BTreeMap::from([
        ("conduit-interface", B64.encode(canonical(&ROOT).unwrap())),
        (
            "conduit-client",
            B64.encode(canonical(&ids["client"]).unwrap()),
        ),
        (
            "conduit-route",
            B64.encode(canonical(&"management").unwrap()),
        ),
    ]);
    let mut payload = envelope.clone();
    payload["headers"] = json!(headers);
    payload["method"] = json!("POST");
    payload["path"] = json!(path);
    payload["bodyHash"] = json!(digest(body));
    envelope["signature"] = json!(sign(
        "request",
        &canonical(&json!(["request-v1", payload])).unwrap()
    ));
    let auth = B64.encode(canonical(&envelope).unwrap());
    let metadata: String = headers
        .iter()
        .map(|(k, v)| format!("{k}: {v}\r\n"))
        .collect();
    let msg = format!(
        "{start}{metadata}Authorization: Conduit {auth}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    client.write_all(msg.as_bytes()).await.unwrap();
    let (h, v) = read(&mut client).await;
    assert!(
        h.starts_with("HTTP/1.1 200")
            && h.contains("conduit-invocation:")
            && h.contains("cache-control: no-store")
    );
    assert_eq!(v["clients"].as_array().unwrap().len(), 2);
    client.write_all(msg.as_bytes()).await.unwrap();
    let (h, v) = read(&mut client).await;
    assert!(h.starts_with("HTTP/1.1 401") && !h.contains("conduit-outcome"));
    assert_eq!(v["diagnostic"]["ruleId"], "IFC-032");
    assert_eq!(shell.state().unwrap().invocations.len(), 1);
    drop(client);
    let mut client = UnixStream::connect(&socket_path).await.unwrap();
    client
        .write_all(format!("{start}Content-Length: 0\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let (h, _) = read(&mut client).await;
    let nonce = h
        .lines()
        .find(|line| line.starts_with("www-authenticate:"))
        .unwrap();
    let path = "/operations/freeze-client.v1";
    let body = json!({"interface":"root","clientId":ids["client"]}).to_string();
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
    let proof = B64.encode(canonical(&envelope).unwrap());
    let message = format!(
        "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\n{metadata}Authorization: Conduit {proof}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    client.write_all(message.as_bytes()).await.unwrap();
    let (h, v) = read(&mut client).await;
    assert!(
        h.starts_with("HTTP/1.1 200") && h.contains("connection: close"),
        "{}",
        v["diagnostic"]
    );
    assert_eq!(v["clients"][0]["state"], "frozen");
    assert_eq!(client.read(&mut [0]).await.unwrap(), 0);
    cancel.cancel();
    server.await.unwrap().unwrap();
    assert!(!socket_path.exists());
}

#[tokio::test]
async fn owner_only_socket_checks_collisions_and_removes_only_its_own_entry() {
    use std::os::unix::fs::symlink;
    let mut lab = Lab::new(crate::store_checks::selected().0);
    let path = lab.directory.path().join("client.sock");
    let mut w = lab.writer();
    assert!(w.bind_clients().is_err());
    found(&mut w, &console::tests::context());
    std::fs::write(&path, b"regular").unwrap();
    assert!(w.bind_clients().is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"regular");
    std::fs::remove_file(&path).unwrap();
    symlink("missing", &path).unwrap();
    assert!(w.bind_clients().is_err());
    assert!(path.is_symlink());
    std::fs::remove_file(&path).unwrap();
    let stale = UnixListener::bind(&path).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(w.bind_clients().is_err());
    drop(stale);
    let live = w.bind_clients().unwrap();
    assert_eq!(
        std::fs::symlink_metadata(&path)
            .unwrap()
            .permissions()
            .mode()
            & 0o7777,
        0o600
    );
    assert!(w.bind_clients().is_err());
    drop(live);
    assert!(!path.exists());
    let first = w.bind_clients().unwrap();
    std::fs::remove_file(&path).unwrap();
    let replacement = UnixListener::bind(&path).unwrap();
    drop(first);
    assert!(UnixStream::connect(&path).await.is_ok());
    drop(replacement);
}

mod assignment;

async fn signed_request(
    path: &Path,
    ids: &Value,
    endpoint: &str,
    input: Value,
    proof: Option<Proof<'_>>,
) -> UnixStream {
    let mut client = UnixStream::connect(path).await.unwrap();
    let start = format!(
        "POST {endpoint} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\n"
    );
    client
        .write_all(format!("{start}Content-Length: 0\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let (h, _) = read(&mut client).await;
    let nonce = h
        .lines()
        .find(|line| line.starts_with("www-authenticate:"))
        .unwrap();
    let body = input.to_string();
    let mut envelope = json!({"controller":ids["controller"],"client":ids["client"],"interface":ids["interface"],
        "nonce":nonce.split('"').nth(3).unwrap(),"expires":nonce.split('"').nth(5).unwrap()});
    let mut headers = BTreeMap::from([
        (
            "conduit-interface",
            B64.encode(canonical(&ids["interface"]).unwrap()),
        ),
        (
            "conduit-client",
            B64.encode(canonical(&ids["client"]).unwrap()),
        ),
    ]);
    if let Some(route) = ids["route"]
        .as_str()
        .filter(|_| endpoint.starts_with("/operations/"))
    {
        headers.insert("conduit-route", B64.encode(canonical(&route).unwrap()));
        if let Some(key) = ids["requestKey"].as_str() {
            headers.insert(
                "conduit-idempotency-key",
                B64.encode(canonical(&key).unwrap()),
            );
        }
    } else if endpoint == "/operations/turn.v1" {
        headers.insert("conduit-route", B64.encode(canonical(&"first").unwrap()));
        headers.insert(
            "conduit-idempotency-key",
            B64.encode(canonical(&"head").unwrap()),
        );
    }
    if let Some(proof) = proof {
        headers.insert(
            "conduit-challenge-id",
            B64.encode(canonical(&proof.challenge).unwrap()),
        );
        headers.insert(
            "conduit-request-token",
            B64.encode(canonical(&proof.token).unwrap()),
        );
    }
    let mut payload = envelope.clone();
    payload["headers"] = json!(headers);
    payload["method"] = json!("POST");
    payload["path"] = json!(endpoint);
    payload["bodyHash"] = json!(digest(&body));
    envelope["signature"] = json!(sign(
        ids["signer"].as_str().unwrap_or("request"),
        &canonical(&json!(["request-v1", payload])).unwrap()
    ));
    let proof = B64.encode(canonical(&envelope).unwrap());
    let header: String = headers
        .iter()
        .map(|(k, v)| format!("{k}: {v}\r\n"))
        .collect();
    let message = format!(
        "{start}{header}Authorization: Conduit {proof}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    client.write_all(message.as_bytes()).await.unwrap();
    client
}

async fn waiting(
    path: &Path,
    ids: &Value,
    task: &Value,
    action: &str,
    shell: &crate::Shell,
) -> UnixStream {
    let mut commits = shell.writer.lock().unwrap().store.publications.subscribe();
    let client = signed_request(
        path,
        ids,
        "/client/task",
        json!({"taskId":task,"action":action}),
        None,
    )
    .await;
    commits.changed().await.unwrap();
    client
}

#[tokio::test]
async fn losing_two_http_waits_leaves_one_invocation_and_close_cuts_the_next() {
    let (_dir, shell, ids, peer) = serving_fixture().await;
    let id = {
        let mut locked = shell.writer.lock().unwrap();
        let mut w = Writer::new(&mut locked, Publisher::Shell(&shell));
        let who = authenticated_at(&mut w, "request", peer).unwrap();
        signed_act::start_task(&mut w, &shell.context, &who)
    };
    let listener = service::bind(&shell).unwrap().unwrap();
    let path = listener.path().to_owned();
    let cancel = CancellationToken::new();
    let executor = Arc::new(crate::server::ServingExecutor::new(Arc::new(
        crate::MissingExecutor,
    )));
    let server = tokio::spawn(service::serve(
        listener,
        shell.clone(),
        executor,
        cancel.clone(),
    ));
    for _ in 0..2 {
        drop(waiting(&path, &ids, &id, "wait", &shell).await);
    }
    let mut pending = waiting(&path, &ids, &id, "listen", &shell).await;
    {
        let mut locked = shell.writer.lock().unwrap();
        let mut writer = Writer::new(&mut locked, Publisher::Shell(&shell));
        writer
            .update(|s| {
                assert_eq!(s.invocations.len(), 1);
                assert_eq!(s.invocations[0]["state"], "in-progress");
                s.objects.iter_mut().find(|o| o["id"] == "work").unwrap()["open"] = json!(false);
                Ok(())
            })
            .unwrap();
    }
    let (h, v) = read(&mut pending).await;
    assert!(h.starts_with("HTTP/1.1 403"));
    assert_eq!(v["diagnostic"]["ruleId"], "ACC-001");
    assert!(v.get("input").is_none() && v.get("result").is_none());
    drop(pending);
    cancel.cancel();
    server.await.unwrap().unwrap();
    let state = shell.state().unwrap();
    assert_eq!(state.invocations.len(), 1);
    assert_eq!(state.invocations[0]["state"], "in-progress");
    assert_eq!(state.invocations[0]["attempt"], 1);
}

#[tokio::test]
async fn a_blocked_unix_write_rechecks_freeze_without_readiness() {
    use axum::serve::Listener;
    use tokio::time::{Duration as Wall, timeout};
    let (_dir, shell, _, peer) = serving_fixture().await;
    let mut socket = service::bind(&shell).unwrap().unwrap();
    let mut reader = UnixStream::connect(socket.path()).await.unwrap();
    let (mut writer, session) = socket.accept().await;
    let who = {
        let mut locked = shell.writer.lock().unwrap();
        authenticated_at(
            &mut Writer::new(&mut locked, Publisher::Shell(&shell)),
            "request",
            peer,
        )
        .unwrap()
    };
    session
        .protect(
            &shell,
            http::Release {
                who: who.clone(),
                task_id: None,
                grant: None,
                waiting: None,
                revision: None,
                read: None,
            },
        )
        .unwrap();
    let data = vec![7; http::LIMIT * 2];
    {
        let mut writing = std::pin::pin!(writer.write_all(&data));
        assert!(timeout(Wall::from_millis(50), &mut writing).await.is_err());
        {
            let mut locked = shell.writer.lock().unwrap();
            Writer::new(&mut locked, Publisher::Shell(&shell))
                .update(|s| s.trust.active_mut()?.cut_client(who.client(), false))
                .unwrap();
        }
        let cut = timeout(Wall::from_secs(2), writing)
            .await
            .unwrap()
            .unwrap_err();
        assert_eq!(cut.kind(), std::io::ErrorKind::PermissionDenied);
    }
    drop(writer);
    drop(socket);
    // No pending write or duplicate endpoint can outlive the test.
    let mut received = Vec::new();
    timeout(Wall::from_secs(2), reader.read_to_end(&mut received))
        .await
        .unwrap()
        .unwrap();
    assert!(received.len() < data.len());
}

#[tokio::test]
async fn readable_socket_errors_preserve_the_deciding_rule() {
    let ctx = console::tests::context();
    for rule in ["ACC-037", "REC-007", "OPS-037", "SEC-016"] {
        let response = service::failure(&ctx, "/client/task", &format!("{rule}: private-marker"));
        assert_eq!(response.status(), 503);
        assert_eq!(
            response.headers()["content-type"],
            "application/problem+json"
        );
        assert_eq!(response.headers()["cache-control"], "no-store");
        assert_eq!(response.headers()["conduit-reason"], "unavailable");
        let bytes = axum::body::to_bytes(response.into_body(), http::LIMIT)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["diagnostic"]["ruleId"], rule);
        assert!(!body.to_string().contains("private-marker"));
    }
}

#[tokio::test]
async fn machine_provider_rejects_admitted_client_material() {
    use crate::runner::machine_provider::safe_bindings;
    let (_dir, shell, _, _) = serving_fixture().await;
    let state = shell.state().unwrap();
    let check = |name| {
        let config = json!({"nested":[B64.encode(signer(name).to_bytes())]});
        safe_bindings(&shell, &state, &config, &json!({}))
    };
    assert!(check("independent").is_ok());
    assert!(check("request").is_err());
}

#[tokio::test]
async fn private_pipe_rejects_admitted_client_material() {
    use crate::runner::PrivateAnswer::{ClientCredential, Read};
    let (_dir, shell, _, _) = serving_fixture().await;
    let check =
        |name| Read(zeroize::Zeroizing::new(B64.encode(signer(name).to_bytes()))).screen(&shell);
    assert!(matches!(check("independent"), Read(_)));
    assert!(matches!(check("request"), ClientCredential));
}
