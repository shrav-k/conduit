//! Real peer credentials, a disposable installation and synthetic signers.
use super::*;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
};
use tokio_util::sync::CancellationToken;

fn setup(mut w: Writer<'_>, ctx: &Context, peer: Peer, domain: &str) -> Value {
    let mut start = input();
    start["machine"]["name"] = json!("local");
    start["trustDomain"] = json!(domain);
    let device = |label, purpose, peer| {
        let check = ConsoleDevice::begin(domain, ROOT, purpose, peer, now()).unwrap();
        let proof = possession(
            check.challenge(),
            label,
            purpose == Purpose::EnrollConfirmer,
        );
        check
            .compare(label, proof, fingerprint(label), now())
            .unwrap()
    };
    let display = w
        .begin_founding(
            ctx,
            start,
            device("first", Purpose::EnrollConfirmer, PEER),
            device("request", Purpose::EnrollClient, peer),
            now(),
        )
        .unwrap();
    let codes = complete(&mut w, ctx, &display, "first").unwrap();
    receive(&mut w, codes);
    let who = authenticated_at(&mut w, "request", peer).unwrap();
    let other = admit(&mut w, &who, "other");
    let key = key_id(&w, "first");
    json!({"client":who.client(),"key":key,"interface":who.interface(),
        "controller":domain,"other":other})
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
    socket_fixture(false).await
}
async fn socket_fixture(reopen: bool) -> (TempDir, Arc<crate::Shell>, Value, Peer) {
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
        let start = input();
        let mut locked = shell.writer.lock().unwrap();
        setup(
            Writer::new(&mut locked, Publisher::Shell(&shell)),
            &ctx,
            peer,
            if reopen {
                shell.authority.trust_domain()
            } else {
                start["trustDomain"].as_str().unwrap()
            },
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
    } else if endpoint == "/client/challenge"
        && let Some(key) = ids["requestKey"].as_str()
    {
        headers.insert(
            "conduit-idempotency-key",
            B64.encode(canonical(&key).unwrap()),
        );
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

// The synthetic executor serves the setup reserved by instances::running.
fn running_source(shell: &crate::Shell) {
    let mut locked = shell.writer.lock().unwrap();
    Writer::new(&mut locked, Publisher::Shell(shell))
        .update(|state| {
            let provider = state.objects.iter_mut().find(|o| o["name"] == "source").unwrap();
            provider["state"] = json!("ready");
            let id = provider["id"].as_str().unwrap().to_owned();
            let op = format!("{}#fetch-package.v1", shell.context.core_package);
            state.invocations.push(json!({"id":"original-setup","object":id,
                "state":"succeeded","secret_provider_run":"asked","lastLaunch":{"supersededBy":null},
                "setup":{"item":provider["resolved_implementations"][op]}}));
            conduit_controller::instances::running(state, &shell.context, &id);
            Ok(())
        }).unwrap();
}

#[tokio::test]
async fn package_source_signed_install_uses_the_reviewed_provider_bytes() {
    use conduit_controller::source::{Delivery, Plan, Route};
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Source {
        shell: std::sync::Weak<crate::Shell>,
        bytes: Vec<u8>,
        calls: AtomicUsize,
    }
    impl crate::Executor for Source {
        fn fetch_package(&self, plan: &Plan) -> Delivery {
            let shell = self.shell.upgrade().unwrap();
            let state = shell.state().unwrap();
            assert!(plan.current(&state, &shell.context));
            assert!(matches!(
                plan.route(),
                Route::Provider {
                    launch: Some(_),
                    ..
                }
            ));
            let mut release = self.bytes.clone();
            if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                release[4] ^= 1;
            }
            Delivery::provider(
                json!({"archive":base64::engine::general_purpose::STANDARD.encode(release)}),
            )
        }
    }
    let (_dir, shell, mut ids, _) = serving_fixture().await;
    crate::tests::package_store_tests::claim_file(&shell, &json!(ROOT));
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../conformance/fixtures/install-archives/filesystem-0.1.1.tar.gz");
    let bytes = std::fs::read(&file).unwrap();
    let args = json!({"address":"example.org/s1/filesystem","version":"0.1.1",
        "digest":conduit_controller::packages::bytes_digest(&bytes),
        "fetch":url::Url::from_file_path(file).unwrap().as_str()});
    let challenge = json!({"route":"management","operation":"install.v1","inputs":args});
    ids["route"] = challenge["route"].clone();
    let adapter = Arc::new(Source {
        shell: Arc::downgrade(&shell),
        bytes,
        calls: AtomicUsize::new(0),
    });
    let listener = service::bind(&shell).unwrap().unwrap();
    let path = listener.path().to_owned();
    let stop = CancellationToken::new();
    let executor = Arc::new(crate::server::ServingExecutor::new(adapter.clone()));
    let server = tokio::spawn(service::serve(
        listener,
        shell.clone(),
        executor,
        stop.clone(),
    ));
    let ask = || signed_request(&path, &ids, "/client/challenge", challenge.clone(), None);
    let (headers, refusal) = read(&mut ask().await).await;
    assert!(headers.starts_with("HTTP/1.1 503"));
    assert_eq!(refusal["diagnostic"]["ruleId"], "PKG-024");
    assert_eq!(shell.direct_archive_reads(), 0);
    assert_eq!(adapter.calls.load(Ordering::SeqCst), 0);

    running_source(&shell);
    let (headers, refusal) = read(&mut ask().await).await;
    assert_eq!(refusal["diagnostic"]["ruleId"], "PKG-026");
    assert!(headers.starts_with("HTTP/1.1 400"));
    let (headers, issue) = read(&mut ask().await).await;
    assert!(
        headers.starts_with("HTTP/1.1 200"),
        "{}",
        issue["diagnostic"]
    );
    assert!(
        issue["challenge"]["prompt"]
            .as_str()
            .unwrap()
            .contains("destructiveOperations")
    );
    let answer = signed_act::answer(&issue, ids["key"].as_str().unwrap(), "first", "approve");
    let mut conn = signed_request(&path, &ids, "/client/answer", answer, None).await;
    assert!(read(&mut conn).await.0.starts_with("HTTP/1.1 200"));
    assert_eq!(shell.state().unwrap().installed_packages.len(), 1);
    let mut conn = signed_request(
        &path,
        &ids,
        "/operations/install.v1",
        args,
        signed_act::proof(&issue),
    )
    .await;
    let (headers, result) = read(&mut conn).await;
    assert!(
        headers.starts_with("HTTP/1.1 200"),
        "{}",
        result["diagnostic"]
    );
    assert_eq!(result["destructiveOperations"], json!([]));
    stop.cancel();
    server.await.unwrap().unwrap();
    let state = shell.state().unwrap();
    assert_eq!(shell.direct_archive_reads(), 0);
    assert_eq!(adapter.calls.load(Ordering::SeqCst), 2);
    assert!(state.source_requests.is_empty());
    assert_eq!(state.installed_packages.len(), 2);
    let installed = state
        .records
        .iter()
        .find(|r| {
            r["type"] == "invocation-dispatched"
                && r["data"]["operation"] == format!("{}#install.v1", shell.context.core_package)
        })
        .unwrap();
    assert_eq!(
        installed["data"]["approvalId"],
        issue["challenge"]["challengeId"]
    );
    assert!(shell.writer.lock().unwrap().reservations.is_empty());
}

// REC-004 / CNF-010. A fetch that starts after the purge's wait snapshot
// can have both its decision and provider start covered by the cutoff.
#[tokio::test]
async fn package_source_signed_purge_preserves_a_pending_fetch() {
    use conduit_controller::{
        source::{Delivery, Exchange},
        step_with_source,
    };

    let (_dir, shell, ids, peer) = serving_fixture().await;
    crate::tests::package_store_tests::claim_file(&shell, &json!(ROOT));
    running_source(&shell);
    let ctx = &shell.context;
    let mut locked = shell.writer.lock().unwrap();
    let mut w = Writer::new(&mut locked, Publisher::Shell(&shell));
    let who = authenticated_at(&mut w, "request", peer).unwrap();
    let install = |time| Input::Invoke {
        request: serde_json::from_value(json!({
            "identity":{"kind":"object","id":ROOT,"client":{"id":who.client(),"name":"request"}},
            "tool":"management.install.v1",
            "arguments":{"address":"example.org/s1/filesystem","version":"0.1.1",
                "digest":format!("sha256:{}", "a".repeat(64)), "fetch":"lab+pkg:fixture"}
        }))
        .unwrap(),
        key: None,
        archive: None,
        evidence: dispatch::evidence(time).unwrap(),
    };
    let mut decision = Exchange::Decide(None);
    w.update_with_store(None, |trial, times, _| {
        let start = step_with_source(
            std::mem::take(&mut trial.state),
            install(now()),
            ctx,
            &mut decision,
        )?;
        assert_eq!(start.records[1]["type"], "provider-call");
        dispatch::stage(trial, times, start, now());
        Ok(())
    })
    .unwrap();
    let Exchange::Decide(Some(plan)) = decision else {
        panic!("missing fetch")
    };

    let at = now() + Duration::seconds(1);
    let cutoff = timestamp(at);
    let purge = signed_act::operation("purge.v1", json!({"before":cutoff}));
    let req = || Confirmation {
        context: ctx,
        who: &who,
        operation: &purge,
        key: None,
    };
    let issue = w.ask(req(), at).unwrap();
    assert_eq!(issue["challenge"]["requiredKeyClass"], "hardware");
    assert_eq!(issue["challenge"]["destroysData"], true);
    let answer = signed_act::answer(&issue, ids["key"].as_str().unwrap(), "first", "approve");
    w.answer(ctx, &who, answer, at).unwrap();
    let reply = w
        .invoke(req(), signed_act::proof(&issue), None, at, None)
        .unwrap();
    assert_eq!(dispatch::meta(&reply, ctx, "outcome"), "succeeded");
    let restored = w.store.read().unwrap().state;
    let invocation = restored.invocations.last().unwrap();
    assert_eq!(invocation["approvalId"], issue["challenge"]["challengeId"]);
    assert_eq!(invocation["approvalRecord"]["keyClass"], "hardware-claimed");
    assert!(
        restored
            .records
            .iter()
            .all(|r| r["type"] != "provider-call")
    );
    let gap = restored.record_gaps.last().unwrap();
    assert_eq!(gap["cause"], "purged");
    assert_eq!(gap["before"], cutoff);
    assert!(
        restored
            .records
            .iter()
            .any(|r| r["data"]["action"] == "records-purged"
                && r["data"]["invocation"] == invocation["id"]
                && r["data"]["purged"] == gap["records"])
    );
    assert_eq!(restored.source_requests.len(), 1);
    assert!(plan.current(&restored, ctx));
    let mut unrelated = restored.clone();
    unrelated.record_gaps.last_mut().unwrap()["cause"] = json!("other");
    assert!(!plan.current(&unrelated, ctx));
    let access_id = restored.source_requests.keys().next().unwrap();
    let mut incomplete = restored.clone();
    incomplete.record_gaps.last_mut().unwrap()["records"]
        .as_array_mut()
        .unwrap()
        .retain(|r| r["id"] != access_id.as_str());
    assert!(!plan.current(&incomplete, ctx));

    let resume = |state| {
        step_with_source(
            state,
            install(at),
            ctx,
            &mut Exchange::Resume(plan.clone(), Delivery::Failed, None),
        )
    };
    let end = resume(restored.clone()).unwrap();
    assert!(end.state.source_requests.is_empty());
    assert_eq!(end.records[0]["data"]["outcome"], "failed");
    assert_eq!(
        end.reply["structuredContent"]["diagnostics"][0]["ruleId"],
        "PKG-024"
    );
    assert!(resume(end.state).is_err());
    let mut state = restored;
    for _ in 0..2 {
        let evidence = dispatch::evidence(at).unwrap();
        state = conduit_controller::step_owned(state, Input::Recover { evidence }, ctx)
            .unwrap()
            .state;
        assert!(state.source_requests.is_empty());
        assert_eq!(
            state
                .records
                .iter()
                .filter(|r| r["type"] == "provider-call" && r["data"]["outcome"] == "unknown")
                .count(),
            1
        );
        assert!(resume(state.clone()).is_err());
    }
}

#[tokio::test]
async fn signed_resource_erasure_keeps_shutdown_and_requires_separate_removal() {
    for guest in [false, true] {
        signed_erasure(guest, Recovery::Repeat).await
    }
}

#[tokio::test]
async fn reconciled_native_erasure_requires_fresh_proof() {
    signed_erasure(false, Recovery::Reconcile).await
}

#[tokio::test]
async fn reconciled_guest_erasure_requires_fresh_proof() {
    signed_erasure(true, Recovery::Reconcile).await
}

#[tokio::test]
async fn guest_erasure_reports_invalid_program_before_handoff() {
    signed_erasure(true, Recovery::InvalidProgram).await
}

#[tokio::test]
async fn erasure_read_only_descendant() {
    signed_erasure(false, Recovery::ReadOnly).await
}

#[tokio::test]
async fn erasure_mount_after_partial_removal() {
    signed_erasure(false, Recovery::Mount).await
}

#[tokio::test]
async fn erasure_guest_attachment_after_partial_removal() {
    signed_erasure(true, Recovery::Mount).await
}

#[tokio::test]
async fn erasure_matching_repeat_continues_open_intent() {
    signed_erasure(false, Recovery::Intent).await
}

#[tokio::test]
async fn erasure_native_absence_after_crash_before_receipt() {
    signed_erasure(false, Recovery::Removed).await
}

#[tokio::test]
async fn erasure_guest_absence_after_crash_before_receipt() {
    signed_erasure(true, Recovery::Removed).await
}

#[tokio::test]
async fn erasure_native_unknown_blocks_new_key() {
    signed_erasure(false, Recovery::NewKey).await
}

#[tokio::test]
async fn erasure_guest_unknown_blocks_new_key() {
    signed_erasure(true, Recovery::NewKey).await
}

#[tokio::test]
async fn erasure_drift_matching_repeat_after_restart() {
    signed_erasure(false, Recovery::DriftRepeat).await
}

#[tokio::test]
async fn erasure_drift_reconciled_absent_home_after_restart() {
    signed_erasure(false, Recovery::DriftAbsent).await
}

enum Recovery {
    DriftRepeat,
    DriftAbsent,
    ReadOnly,
    Mount,
    Intent,
    Removed,
    NewKey,
    Repeat,
    Reconcile,
    InvalidProgram,
}

async fn signed_erasure(guest: bool, recovery: Recovery) {
    let reconcile = matches!(
        recovery,
        Recovery::Reconcile | Recovery::Removed | Recovery::DriftAbsent
    );
    let partial = matches!(recovery, Recovery::Mount);
    let continued = matches!(recovery, Recovery::Intent | Recovery::DriftRepeat);
    let missing_receipt = matches!(recovery, Recovery::Removed | Recovery::DriftAbsent);
    let fresh = reconcile || partial;
    let invalid_program = matches!(recovery, Recovery::InvalidProgram);
    let (dir, mut shell, mut ids, peer) = socket_fixture(true).await;
    let id = uuid::Uuid::new_v4().to_string();
    let provider = uuid::Uuid::new_v4().to_string();
    let home = dir
        .path()
        .join(if guest { "volume" } else { "objects" })
        .join(&id);
    if guest {
        crate::store::private_directory(home.parent().unwrap()).unwrap();
    }
    crate::store::private_directory(&home).unwrap();
    if partial {
        // Both children are directories. The provider marks the second one
        // in descriptor enumeration order as a foreign mount.
        for child in ["one", "two"] {
            std::fs::create_dir(home.join(child)).unwrap();
            std::fs::write(home.join(child).join("foreign"), b"keep").unwrap();
        }
    } else {
        std::fs::write(home.join("sentinel"), b"disposable").unwrap();
    }
    if matches!(recovery, Recovery::ReadOnly) {
        let nested = home.join("cache/module");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(nested.join("data"), b"disposable").unwrap();
        std::os::unix::fs::symlink(dir.path(), nested.join("link")).unwrap();
        std::fs::set_permissions(nested, std::fs::Permissions::from_mode(0o555)).unwrap();
    }
    let other = dir
        .path()
        .join("objects")
        .join(uuid::Uuid::new_v4().to_string());
    crate::store::private_directory(&other).unwrap();
    {
        let mut writer = shell.writer.lock().unwrap();
        Writer::new(&mut writer,Publisher::Shell(&shell)).update(|s| {
            let pool=s.objects.iter().find(|o| o["kind"]=="Pool" && o["name"]=="core").unwrap()["id"].clone();
            s.allocated_ids.insert(id.clone());
            s.objects.push(json!({"kind":"Resource","id":id,"name":"kept","owner":{"kind":"Pool","id":pool},"revision":"current","state":"registered"}));
            if guest{
                guest_storage(s,&shell.context,&id,&provider,dir.path(),&pool)?;
                if invalid_program {
                    s.objects.iter_mut().find(|o|o["id"]==provider).unwrap()["resolved_implementations"]
                        [format!("{}#start-instance.v1",shell.context.core_package)]["item"]["plain"]=json!(true);
                }
            }
            Ok(())
        }).unwrap();
    }
    let object = json!({"kind":"Resource","name":"kept"});
    let listener = service::bind(&shell).unwrap().unwrap();
    let path = listener.path().to_owned();
    let mut cancel = CancellationToken::new();
    let serve = |shell: &Arc<crate::Shell>| {
        let executor: Arc<dyn crate::Executor> = if guest {
            let bin = std::env::current_exe().unwrap();
            Arc::new(
                crate::runner::Runner::new(
                    shell,
                    &dir.path().join("test-role"),
                    bin.parent().unwrap().parent().unwrap().join("conduit"),
                )
                .unwrap(),
            )
        } else {
            Arc::new(crate::MissingExecutor)
        };
        Arc::new(crate::server::ServingExecutor::new(executor))
    };
    let executor = serve(&shell);
    let mut server = tokio::spawn(service::serve(
        listener,
        shell.clone(),
        executor.clone(),
        cancel.clone(),
    ));
    let post = async |ids: &Value, endpoint: &str, input: Value, issue: Option<&Value>| {
        read(
            &mut signed_request(
                &path,
                ids,
                endpoint,
                input,
                issue.and_then(signed_act::proof),
            )
            .await,
        )
        .await
    };
    ids["route"] = json!("core");
    let (h, reply) = post(
        &ids,
        "/operations/retire.v1",
        json!({"object":object}),
        None,
    )
    .await;
    assert!(h.starts_with("HTTP/1.1 200"), "{reply}");
    let inspect = async |ids: &Value| {
        let (h, body) = post(
            ids,
            "/operations/inspect.v1",
            json!({"object":object}),
            None,
        )
        .await;
        assert!(h.starts_with("HTTP/1.1 200"), "{body}");
        assert_eq!(body["status"]["state"], "retired");
        assert_eq!(body["status"]["shutdown"], "confirmed");
        body["status"].clone()
    };
    assert_eq!(inspect(&ids).await["removalBlocker"], "resource-data");
    ids["route"] = json!("management");
    let input = json!({"resourceId":id,"revision":"current"});
    ids["requestKey"] = json!("erase-one");
    let purge = "/operations/purge.v1";
    let (h, err) = post(&ids, purge, input.clone(), None).await;
    assert!(h.starts_with("HTTP/1.1 403"), "{err}");
    assert_eq!(err["diagnostic"]["ruleId"], "CNF-001");
    let (h, challenge) = post(
        &ids,
        "/client/challenge",
        json!({"route":"management","operation":"purge.v1","inputs":input}),
        None,
    )
    .await;
    assert!(h.starts_with("HTTP/1.1 200"), "{challenge}");
    assert_eq!(challenge["challenge"]["requiredKeyClass"], "hardware");
    let answer = signed_act::answer(&challenge, ids["key"].as_str().unwrap(), "first", "approve");
    let (h, body) = post(&ids, "/client/answer", answer, None).await;
    assert!(h.starts_with("HTTP/1.1 200"), "{body}");
    assert!(home.is_dir());
    let spends = shell
        .state()
        .unwrap()
        .trust
        .active()
        .unwrap()
        .approvals
        .len();
    if !invalid_program {
        *shell.dispatch_fault.lock().unwrap() = Some(match recovery {
            Recovery::Intent | Recovery::DriftRepeat => "erase-intent",
            Recovery::Removed | Recovery::DriftAbsent => "erase-removed",
            Recovery::Mount => "erase-mount",
            _ => "erase-reply",
        });
        if guest && missing_receipt {
            std::fs::write(dir.path().join("interrupt"), b"before receipt").unwrap();
        }
    }
    let (h, task) = post(&ids, purge, input.clone(), Some(&challenge)).await;
    assert!(h.starts_with("HTTP/1.1 202"), "{task}");
    let (h, done) = post(
        &ids,
        "/client/task",
        json!({"action":"wait","taskId":task["taskId"]}),
        None,
    )
    .await;
    if invalid_program {
        assert!(h.starts_with("HTTP/1.1 503"), "{done}");
        assert_eq!(done["diagnostic"]["ruleId"], "MCH-019", "{done}");
        assert!(
            shell
                .state()
                .unwrap()
                .records
                .iter()
                .any(|r| r["type"] == "provider-call" && r["data"]["ruleId"] == "MCH-019")
        );
        assert!(home.join("sentinel").exists());
        assert!(shell.writer.lock().unwrap().reservations.is_empty());
        cancel.cancel();
        server.await.unwrap().unwrap();
        tokio::task::spawn_blocking(move || drop(executor))
            .await
            .unwrap();
        return;
    }
    if partial {
        let remaining = std::fs::read_dir(&home).unwrap().collect::<Vec<_>>();
        assert_eq!(remaining.len(), 1);
        assert!(
            remaining[0]
                .as_ref()
                .unwrap()
                .path()
                .join("foreign")
                .is_file()
        );
        assert_eq!(done["type"], "/problems/failed", "{done}");
        assert_eq!(done["diagnostic"]["ruleId"], "LIF-035");
        assert!(
            done["detail"]
                .as_str()
                .unwrap()
                .contains("removing some data")
        );
        assert!(
            shell
                .state()
                .unwrap()
                .records
                .iter()
                .any(|r| r["type"] == "provider-call"
                    && r["data"]["outcome"] == "failed"
                    && r["data"]["partialEffect"] == true)
        );
    } else {
        assert!(h.starts_with("HTTP/1.1 502"), "{done}");
        assert_eq!(done["type"], "/problems/unknown", "{done}");
    }
    assert_eq!(home.exists(), continued || partial);
    assert!(other.is_dir());
    let ledger = if guest {
        dir.path().join("scripted-receipt")
    } else {
        dir.path().join("erasures").join(&id)
    };
    let original = if guest && (missing_receipt || partial) {
        assert!(!ledger.exists());
        None
    } else {
        let row: Value = serde_json::from_slice(&std::fs::read(&ledger).unwrap()).unwrap();
        if partial {
            assert_eq!(row["failed"], true);
            assert_eq!(row["partialEffect"], true);
        }
        if continued || missing_receipt {
            assert!(row.get("receipt").is_none());
        }
        Some(std::fs::metadata(&ledger).unwrap().modified().unwrap())
    };
    let invocation = &task["taskId"];
    assert!(shell.writer.lock().unwrap().reservations.is_empty());
    cancel.cancel();
    server.await.unwrap().unwrap();
    tokio::task::spawn_blocking(move || drop(executor))
        .await
        .unwrap();
    drop(shell);
    shell = Arc::new(
        crate::Shell::open_with_role(
            dir.path(),
            console::tests::context(),
            crate::Config {
                store: Some(crate::store_checks::kind()),
                ..Default::default()
            },
            Some(&dir.path().join("test-role")),
        )
        .unwrap(),
    );
    if matches!(recovery, Recovery::DriftRepeat | Recovery::DriftAbsent) {
        let mut writer = shell.writer.lock().unwrap();
        Writer::new(&mut writer, Publisher::Shell(&shell))
            .update(|s| {
                let host = s
                    .objects
                    .iter_mut()
                    .find(|m| m["kind"] == "Machine" && m["first_start"] == true)
                    .unwrap();
                host["revision"] = json!("after-restart");
                Ok(())
            })
            .unwrap();
    }
    let listener = service::bind(&shell).unwrap().unwrap();
    assert_eq!(listener.path(), path);
    cancel = CancellationToken::new();
    let executor = serve(&shell);
    server = tokio::spawn(service::serve(
        listener,
        shell.clone(),
        executor.clone(),
        cancel.clone(),
    ));
    ids["route"] = json!("core");
    ids.as_object_mut().unwrap().remove("requestKey");
    let blocked = inspect(&ids).await;
    assert_eq!(blocked["removalBlocker"], "resource-data");
    if partial {
        assert_eq!(blocked["unreconciled"], json!([]));
    } else {
        assert_eq!(blocked["unreconciled"], json!([invocation]));
    }
    ids["route"] = json!("management");
    if partial {
        ids["requestKey"] = json!("after-detach");
    } else if reconcile {
        let (h, body) = post(&ids, "/operations/reconcile.v1",
            json!({"invocation":invocation,"occurred":true,"checked":"Verified the original provider ledger"}),None).await;
        assert!(h.starts_with("HTTP/1.1 200"), "{body}");
        ids["route"] = json!("core");
        let blocked = inspect(&ids).await;
        assert_eq!(blocked["removalBlocker"], "resource-data");
        assert_eq!(blocked["unreconciled"], json!([]));
        ids["route"] = json!("management");
        ids["requestKey"] = json!("erase-one");
        if !missing_receipt {
            let (h, body) = post(&ids, purge, input.clone(), None).await;
            assert!(h.starts_with("HTTP/1.1 409"), "{h} {body}");
            assert_eq!(body["diagnostic"]["ruleId"], "LIF-035");
            assert!(body.to_string().contains("fresh"));
        }
        ids["requestKey"] = json!("verify-absence");
    } else {
        if matches!(recovery, Recovery::Repeat | Recovery::NewKey) {
            if matches!(recovery, Recovery::NewKey) {
                ids["requestKey"] = json!("another");
            }
            let (_, denied) = post(&ids, purge, input.clone(), None).await;
            assert_eq!(denied["diagnostic"]["ruleId"], "OPS-012", "{denied}");
            assert!(denied.to_string().contains("reconcile"));
            let (_, denied) = post(
                &ids,
                "/client/challenge",
                json!({"route":"management","operation":"purge.v1","inputs":input}),
                None,
            )
            .await;
            assert_eq!(denied["diagnostic"]["ruleId"], "OPS-012", "{denied}");
            assert_eq!(
                shell
                    .state()
                    .unwrap()
                    .trust
                    .active()
                    .unwrap()
                    .approvals
                    .len(),
                spends + 1
            );
        }
        ids["requestKey"] = json!("erase-one");
        let (_, changed) = post(
            &ids,
            purge,
            json!({"resourceId":id,"revision":"changed"}),
            None,
        )
        .await;
        assert_eq!(changed["diagnostic"]["ruleId"], "OPS-010", "{changed}");
        let (_, denied) = post(&ids, purge, input.clone(), Some(&challenge)).await;
        assert_eq!(denied["diagnostic"]["ruleId"], "CNF-001", "{denied}");
    }
    let (h, next) = post(
        &ids,
        "/client/challenge",
        json!({"route":"management","operation":"purge.v1","inputs":input}),
        None,
    )
    .await;
    assert!(h.starts_with("HTTP/1.1 200"), "{next}");
    let answer = signed_act::answer(&next, ids["key"].as_str().unwrap(), "first", "approve");
    let (h, body) = post(&ids, "/client/answer", answer, None).await;
    assert!(h.starts_with("HTTP/1.1 200"), "{body}");
    let (first, mapped) = mapped_erasure(&shell, peer, &ids, &input, &next);
    let (h, retry) = post(&ids, purge, input.clone(), Some(&next)).await;
    assert!(h.starts_with("HTTP/1.1 202"), "{retry}");
    let proved = &retry["taskId"];
    assert_eq!(proved != invocation, fresh);
    let invocation = proved;
    let (_, done) = post(
        &ids,
        "/client/task",
        json!({"action":"wait","taskId":invocation}),
        None,
    )
    .await;
    assert_eq!(done["result"]["outcome"], "succeeded", "{done}");
    assert_eq!(
        &done["result"]["outcome"],
        dispatch::meta(&mapped.reply, &shell.context, "outcome")
    );
    let after = shell.state().unwrap();
    if matches!(recovery, Recovery::ReadOnly) {
        assert!(
            after.records[first..]
                .iter()
                .any(|r| r["type"] == "provider-call"
                    && r["data"]["phase"] == "end"
                    && r["data"]["ownerAccessRestored"] == true)
        );
    }
    let recorded = erasure_records(&after.records[first..], invocation);
    assert!(
        recorded
            .iter()
            .any(|r| r[0] == "access-decision" && r[1] == true)
    );
    assert!(
        recorded
            .iter()
            .any(|r| r[0] == "object-change" && r[8] == "resource-purged")
    );
    assert_eq!(
        recorded,
        erasure_records(
            &mapped.state.records[first..],
            dispatch::meta(&mapped.reply, &shell.context, "invocation")
        )
    );
    if missing_receipt {
        let row: Value = serde_json::from_slice(&std::fs::read(&ledger).unwrap()).unwrap();
        let receipt = if guest { &row } else { &row["receipt"] };
        assert_eq!(receipt["verifiedAbsence"], true);
        assert_eq!(&receipt["invocation"], invocation);
        assert_eq!(
            after
                .invocations
                .iter()
                .find(|v| v["id"] == *invocation)
                .unwrap()["purgeTombstone"]["verifiedAbsence"],
            true
        );
    } else if !continued && !partial {
        assert_eq!(
            std::fs::metadata(&ledger).unwrap().modified().unwrap(),
            original.unwrap()
        );
    }
    assert!(shell.writer.lock().unwrap().reservations.is_empty());
    assert!(done["result"].get("outputs").is_none());
    let (h, body) = post(&ids, purge, input, None).await;
    assert!(
        h.starts_with("HTTP/1.1 200")
            && h.contains("conduit-outcome: succeeded")
            && h.contains(&format!(
                "conduit-invocation: {}",
                B64.encode(canonical(invocation).unwrap())
            )),
        "{h} {body}"
    );
    // purge.v1 declares no output schema. MCP omits structuredContent,
    // the completed task omits outputs and HTTP encodes that as {}.
    assert!(mapped.reply.get("structuredContent").is_none());
    assert_eq!(mapped.reply["content"], json!([]));
    assert_eq!(body, json!({}));
    if fresh {
        ids["requestKey"] = json!("erase-one");
        let (_, stale) = post(
            &ids,
            purge,
            json!({"resourceId":id,"revision":"current"}),
            None,
        )
        .await;
        assert_eq!(stale["diagnostic"]["ruleId"], "OPS-012", "{stale}");
        assert!(stale.to_string().contains("superseded"));
    }
    ids.as_object_mut().unwrap().remove("requestKey");
    assert!(!home.exists() && other.exists());
    ids["route"] = json!("core");
    let status = inspect(&ids).await;
    assert!(status.get("removal").is_none() && status.get("removalBlocker").is_none());
    ids["route"] = json!("management");
    {
        let (h, body) = post(
            &ids,
            "/operations/unregister.v1",
            json!({"object":object,"revision":"current"}),
            None,
        )
        .await;
        if guest {
            assert!(h.starts_with("HTTP/1.1 202"), "{body}");
            let (_, done) = post(
                &ids,
                "/client/task",
                json!({"action":"wait","taskId":body["taskId"]}),
                None,
            )
            .await;
            assert_eq!(done["result"]["outcome"], "succeeded", "{done}");
            assert!(dir.path().join("stopped").exists());
        } else {
            assert!(h.starts_with("HTTP/1.1 200"), "{body}");
        }
    }
    let s = shell.state().unwrap();
    assert!(!s.objects.iter().any(|o| o["id"] == id));
    if guest {
        assert_eq!(
            std::fs::read_to_string(dir.path().join("calls")).unwrap(),
            "xx"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("effects")).unwrap(),
            "x"
        );
    }
    assert_eq!(s.trust.active().unwrap().approvals.len(), spends + 2);
    let v = s
        .invocations
        .iter()
        .find(|v| v["id"] == *invocation)
        .unwrap();
    assert_eq!(v["attempt"], if fresh { 1 } else { 2 });
    assert_eq!(v["purgeTombstone"]["resourceId"], id);
    assert_eq!(v["purgeTombstone"]["keyClass"], "hardware-claimed");
    assert_eq!(
        s.records
            .iter()
            .filter(|r| r["type"] == "provider-call" && r["data"]["invocation"] == *invocation)
            .count(),
        if fresh { 2 } else { 4 }
    );
    assert!(s.record_gaps.is_empty());
    assert_eq!(
        s.records
            .iter()
            .filter(|r| r["data"]["action"] == "resource-purged"
                && r["data"]["invocation"] == *invocation)
            .count(),
        1
    );
    assert!(s.tombstones.values().any(|t| t["object"]["id"] == id));
    cancel.cancel();
    server.await.unwrap().unwrap();
    tokio::task::spawn_blocking(move || drop(executor))
        .await
        .unwrap();
}

// Compare the MCP mapper on a discarded snapshot with the HTTP socket.
// Use the same signed decision and verify it again at dispatch. Only the
// socket publishes the intent. The trial supplies the matching provider proof.
fn mapped_erasure(
    shell: &crate::Shell,
    peer: Peer,
    ids: &Value,
    input: &Value,
    issue: &Value,
) -> (usize, conduit_controller::Transition) {
    use conduit_controller::{Delivery, RecordFault, confirmation::Review, requests::Completion};
    let ctx = &shell.context;
    let mut locked = shell.writer.lock().unwrap();
    let mut writer = Writer::new(&mut locked, Publisher::Shell(shell));
    let who = authenticated_at(&mut writer, "request", peer).unwrap();
    let op = signed_act::operation("purge.v1", input.clone());
    let request = Confirmation {
        context: ctx,
        who: &who,
        operation: &op,
        key: ids["requestKey"].as_str(),
    };
    let issued = writer
        .store
        .confirmations
        .proof(&request, signed_act::proof(issue).as_ref())
        .unwrap();
    let mut state = (*writer.store.snapshot().unwrap()).clone();
    writer.store.observe_resource_data(&mut state);
    let first = state.records.len();
    let client = &state.trust.active().unwrap().clients[who.client()];
    let actor = json!({"kind":"object","id":who.interface(),"client":{"id":who.client(),"name":client.name}});
    let mut mcp = crate::server::tool_input(
        actor,
        "management.purge.v1",
        input.clone(),
        Value::Null,
        ids["requestKey"].clone(),
    );
    // Use the listener's clock for the approval window.
    let at = chrono::Utc::now();
    mcp["evidence"] = crate::evidence("invoke", &timestamp(at), 256).unwrap();
    let mut trial = conduit_controller::step_reviewed(
        state,
        serde_json::from_value(mcp).unwrap(),
        ctx,
        Some(Review {
            verify: &mut |s, plan| issued.at_dispatch(s, &who, plan, at).map(Some),
        }),
    )
    .unwrap();
    assert_eq!(trial.reply["pending"], true);
    let intent = &trial.external_intents[0];
    let id = &intent["invocation"];
    let invocation = id.as_str().unwrap().to_owned();
    let attempt = intent["attempt"].as_u64().unwrap();
    writer.store.observe_resource_data(&mut trial.state);
    let mut claim = RecordFault::delivery(
        dispatch::evidence(at).unwrap(),
        invocation.clone(),
        attempt,
        Delivery::Handed,
    )
    .step(trial.state, ctx)
    .unwrap();
    writer.store.observe_resource_data(&mut claim.state);
    // Model the observation at completion, after a continued removal.
    claim.state.resource_storage.insert(
        input["resourceId"].as_str().unwrap().into(),
        "absent".into(),
    );
    let result = json!({"content":[],"_meta":{format!("{}outcome",ctx.meta_prefix):"succeeded"},
        "structuredContent":conduit_controller::cleanup::receipt(&intent["binding"], id)});
    let done = conduit_controller::step_owned(
        claim.state,
        Input::Complete {
            evidence: dispatch::evidence(at).unwrap(),
            invocation,
            attempt,
            completion: Completion::Result { result },
        },
        ctx,
    )
    .unwrap();
    (first, done)
}

fn erasure_records(records: &[Value], id: &Value) -> Vec<Value> {
    records
        .iter()
        .filter_map(|r| {
            let d = &r["data"];
            // Access is decided before an invocation ID is allocated.
            let access = r["type"] == "access-decision"
                && d["operation"]
                    .as_str()
                    .is_some_and(|op| op.ends_with("#purge.v1"));
            if (!access && d["invocation"] != *id)
                || !matches!(
                    r["type"].as_str(),
                    Some(
                        "access-decision"
                            | "invocation-dispatched"
                            | "provider-call"
                            | "object-change"
                            | "invocation-ended"
                            | "request-ended"
                    )
                )
            {
                return None;
            }
            Some(json!([
                r["type"],
                d["permitted"],
                d["caller"],
                d["target"],
                d["operation"],
                d["attempt"],
                d["approvalMode"],
                d["keyClass"],
                d["action"],
                d["resourceId"],
                d["phase"],
                d["outcome"],
                d["ruleId"],
                d["conduit"],
                d["signer"],
                d["revision"],
                d["effect"]
            ]))
        })
        .collect()
}

// Seed an ended guest and its original provider without enrolling a Machine.
fn guest_storage(
    s: &mut State,
    c: &Context,
    id: &str,
    provider: &str,
    dir: &Path,
    pool: &Value,
) -> Result<()> {
    let machine = uuid::Uuid::new_v4().to_string();
    let unit = uuid::Uuid::now_v7().to_string();
    let host_machine = s
        .objects
        .iter()
        .find(|o| o["first_start"] == true && o["kind"] == "Machine")
        .unwrap();
    let host = host_machine["id"].clone();
    let host_revision = host_machine["revision"].clone();
    let mut environment = c.core_environment.clone();
    let contracts = &mut environment.scopes.get_mut("core").unwrap().contracts;
    let guest = json!({"kind":"Type","spec":{"family":"Machine","kind":"container-host","isolation":"container"}});
    let runtime = json!({"kind":"Type","spec":{"family":"Resource","machine":{"kinds":["computer"],"platforms":["darwin/arm64","linux/amd64","linux/arm64"]}}});
    contracts.insert("guest.v1".into(), guest.clone());
    contracts.insert("provider.v1".into(), runtime.clone());
    let held = json!({"scope":"core","contexts":{},"environment":environment,
        "indexes":{"core":{"guest.v1":guest,"provider.v1":runtime}}});
    let command = json!([
        "/bin/sh",
        "-c",
        r#""$@" | while IFS= read -r line; do case "$line" in '{'*) printf '%s\n' "$line";; esac; done"#,
        "peer",
        std::env::current_exe().unwrap(),
        "--exact",
        "client_api::tests::socket::erasure_provider",
        "--ignored",
        "--nocapture"
    ]);
    s.allocated_ids
        .extend([unit.clone(), machine.clone(), provider.to_owned()]);
    s.objects.iter_mut().find(|o| o["id"] == id).unwrap()["machine"] = json!({"id":machine});
    let core = &c.core_package;
    s.objects.push(json!({"kind":"Machine","id":machine,"name":"guest","type":format!("{core}#guest.v1"),"state":"ready","revision":"guest-one","host":host,"platform":"linux/arm64","held":held}));
    s.objects.push(json!({"kind":"Resource","id":provider,"name":"provider","type":format!("{core}#provider.v1"),"state":"ready","revision":"provider-one",
        "owner":pool,"config":{"directory":dir},"held":held,
        "resolved_implementations":{
            format!("{core}#start-instance.v1"):{"selection":"fixture#private","item":{"command":command}},
            format!("{core}#stop-instance.v1"):{"selection":"fixture#private","item":{"command":command}}
        }}));
    // MCH-026 rechecks the original pin against the closed admission on every reopen.
    let at = timestamp(now());
    let expiry = timestamp(now() + Duration::minutes(5));
    let runtime = "scripted-runtime";
    let action = fresh(s)?;
    let observation = fresh(s)?;
    let nonce = fresh(s)?;
    let status = s.core_status().unwrap();
    let subject = json!({"kind":"Machine","name":"guest","id":machine});
    let snapshot = json!({
        "guest":subject,"revision":"guest-one","host":host,"hostRevision":host_revision,
        "declaredPlatform":"linux/arm64","reportedPlatform":"linux/arm64","exclusive":false,
        "facts":{"os":"linux","arch":"arm64","runtimeIdentity":runtime},"steps":["host-runtime"]
    });
    let challenge = json!({
        "nonce":nonce,"installation":status["trustDomain"],"epoch":status["epoch"],
        "action":action,"observation":observation,"revision":1,"issued":at,"expiry":expiry,
        "host":host,"guest":machine,"runtimeIdentity":runtime,"channel":"local",
        "snapshotDigest":conduit_controller::packages::document_digest(&snapshot)?,"steps":snapshot["steps"]
    });
    let response = json!({
        "binding":conduit_controller::packages::document_digest(&challenge)?,"at":at,
        "host":host,"guest":machine,"runtimeIdentity":runtime,"channel":"local","steps":snapshot["steps"]
    });
    s.pending_actions.insert(
        action.clone(),
        json!({
            "action":{"id":action,"kind":"admission","subject":[subject],"expiry":expiry,"evidence":[],
                "answer":{"value":"admitted","actor":ROOT,"at":at,"invocation":"fixture-admission"}},
            "snapshot":snapshot,"observation":observation,"observedAt":at,"revision":1,"history":[],
            "proof":{"challenge":challenge,"response":response},"spent":at
        }),
    );
    s.machine_reports.insert(
        machine.clone(),
        serde_json::from_value(json!({"observed":{},"admitted_runtime":runtime,
            "pin":{"action":action,"runtime":runtime,"exclusive":false,"neighbors":[]}}))
        .unwrap(),
    );
    conduit_controller::admission::validate_store(s)?;
    s.instances=serde_json::from_value(json!({"highWater":unit,"issued":[unit],"rows":{&unit:{
        "key":{"instance":unit,"object":id,"machine":machine,"provider":provider,"runtime":runtime,"epoch":1,"placement":"placed"},
        "label":"kept","owner":pool,"revision":"current","item":{},"setup":"setup","caller":ROOT,"sender":ROOT,"invocation":"setup","attempt":1,
        "grant":{"permitted":true,"target":machine,"providerRevision":"provider-one","placement":"placed"},
        "local":false,"builtInRole":false,"startedAt":at,"resource":true,"home":true,
        "events":[{"event":"start","automatic":false,"retired":false},{"event":"stop-reserved"},{"event":"stop-reply","reply":"succeeded","at":at}],
        "phase":"ended","ran":false,"end":{"endCause":"retired"},"owed":false,"retirement":"succeeded","restart":false,"disconnected":false,"observedAt":at
    }}})).unwrap();
    conduit_controller::instances::validate(s)
}

#[test]
#[ignore = "private stdio peer for the signed socket test"]
fn erasure_provider() {
    use std::io::Write;
    let prefix = "io.github.shrav-k.conduit/";
    let key = |name: &str| format!("{prefix}{name}");
    for line in std::io::stdin().lines() {
        let msg: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let response = match msg["method"].as_str().unwrap() {
            "initialize" => {
                json!({"protocolVersion":msg["params"]["protocolVersion"],"serverInfo":{"name":"volume","version":"1"},"capabilities":{"tools":{}}})
            }
            "notifications/initialized" => continue,
            "server/discover" => {
                json!({"supportedVersions":["2026-07-28"],"capabilities":{"extensions":{key("implementation-interface"):{"revision":"v0","resourceErasure":"v1"}}}})
            }
            "tools/call" if msg["params"]["name"] == "stop-instance.v1" => {
                let params = &msg["params"];
                let dir = Path::new(
                    params["_meta"][key("config")]["directory"]
                        .as_str()
                        .unwrap(),
                );
                std::fs::write(dir.join("stopped"), b"stop").unwrap();
                json!({"content":[],"_meta":{key("outcome"):"succeeded"},"structuredContent":{"instance":params["arguments"]["instance"],"state":"stopped"}})
            }
            "tools/call" => {
                let params = &msg["params"];
                assert_eq!(params["name"], "erase-resource.v1");
                let m = &params["_meta"];
                let mut receipt = params["arguments"].clone();
                assert_eq!(receipt["runtimeIdentity"], "scripted-runtime");
                assert_eq!(receipt["storage"], receipt["instance"]);
                assert_eq!(m[key("revision")], "provider-one");
                assert_eq!(m[key("caller")], ROOT);
                for field in [
                    "conduit",
                    "filters",
                    "idempotencyKey",
                    "approvalId",
                    "signature",
                ] {
                    assert!(m.get(key(field)).is_none());
                }
                let dir = Path::new(m[key("config")]["directory"].as_str().unwrap());
                let count = |file: &str| {
                    std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(dir.join(file))
                        .unwrap()
                        .write_all(b"x")
                        .unwrap()
                };
                count("calls");
                receipt["invocation"] = m[key("invocation")].clone();
                receipt["erased"] = json!(true);
                let ledger = dir.join("scripted-receipt");
                let home = dir
                    .join("volume")
                    .join(receipt["resourceId"].as_str().unwrap());
                if home.join("one").is_dir() {
                    std::fs::remove_dir_all(home.join("one")).unwrap();
                    json!({"content":[],"isError":true,"_meta":{key("outcome"):"failed",key("partialEffect"):true}})
                } else {
                    if dir.join("interrupted").exists() {
                        let prior: Value = serde_json::from_slice(
                            &std::fs::read(dir.join("interrupted")).unwrap(),
                        )
                        .unwrap();
                        assert_eq!(prior, params["arguments"]);
                        assert!(
                            !dir.join("volume")
                                .join(receipt["resourceId"].as_str().unwrap())
                                .try_exists()
                                .unwrap()
                        );
                        receipt["verifiedAbsence"] = json!(true);
                        std::fs::write(&ledger, receipt.to_string()).unwrap();
                    } else if ledger.exists() {
                        let mut prior: Value =
                            serde_json::from_slice(&std::fs::read(ledger).unwrap()).unwrap();
                        prior["invocation"] = receipt["invocation"].clone();
                        assert_eq!(prior, receipt);
                        assert!(
                            !dir.join("volume")
                                .join(receipt["resourceId"].as_str().unwrap())
                                .try_exists()
                                .unwrap()
                        );
                    } else {
                        if home.join("two").is_dir() {
                            std::fs::remove_dir_all(home.join("two")).unwrap();
                        } else {
                            std::fs::remove_file(home.join("sentinel")).unwrap();
                        }
                        std::fs::remove_dir(home).unwrap();
                        count("effects");
                        if dir.join("interrupt").exists() {
                            std::fs::write(
                                dir.join("interrupted"),
                                params["arguments"].to_string(),
                            )
                            .unwrap();
                            break;
                        }
                        std::fs::write(ledger, receipt.to_string()).unwrap();
                    }
                    json!({"content":[],"_meta":{key("outcome"):"succeeded"},"structuredContent":receipt})
                }
            }
            _ => continue,
        };
        println!(
            "{}",
            json!({"jsonrpc":"2.0","id":msg["id"],"result":response})
        );
    }
}
