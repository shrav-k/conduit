mod runtime_support;
mod wait_support;
use runtime_support::*;
use serde_json::json;
use std::{path::Path, sync::atomic::Ordering, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
};
const OBJECT: &str = "spiffe://bridge.test/conduit/object/1234";
const CONTROLLER: &str = "spiffe://bridge.test/conduit/controller";
fn files(path: &Path, authority: &TestAuthority, server: &str) {
    let (cert, key) = authority.issue(CONTROLLER);
    for (name, value) in [
        ("root.pem", authority.root.clone()),
        ("peer-id", OBJECT.into()),
        ("pin", pin(server)),
        ("bearer", "synthetic-test-bearer".into()),
        ("client.pem", cert),
        ("client.key", key),
    ] {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path.join(name))
            .unwrap();
        file.write_all(value.as_bytes()).unwrap();
    }
}
fn spawn(path: &Path, url: &str) -> Child {
    bridge(path, url, &[])
}
fn bridge(path: &Path, url: &str, flags: &[&str]) -> Child {
    Command::new(env!("CARGO_BIN_EXE_conduit"))
        .arg("__http-bridge")
        .arg(url)
        .args(flags)
        .env_clear()
        .env("HTTP_BRIDGE_DIR", path)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap()
}
fn options(cert: String, key: String, sse: bool) -> GateOptions {
    GateOptions {
        cert,
        key,
        sse,
        client_root: None,
        auth: None,
        redirect: None,
        count_file: None,
        get_events: false,
        delay_first: false,
        block_initialize: false,
        prime_events: false,
        hold_initialize_body: false,
    }
}
async fn line(lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>) -> String {
    wait_support::future("bridge line", wait_support::HANG, lines.next_line())
        .await
        .unwrap()
        .unwrap()
}
const INIT: &str = r#"{ "jsonrpc" : "2.0", "id": 1, "method":"initialize", "params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"test","version":"1"}} }"#;

#[tokio::test]
async fn bridge_skips_empty_data_priming_events() {
    let authority = TestAuthority::new();
    let (cert, key) = authority.issue(OBJECT);
    let mut config = options(cert.clone(), key, true);
    config.prime_events = true;
    let gate = Gate::start(config).await;
    let temp = tempfile::tempdir().unwrap();
    files(temp.path(), &authority, &cert);
    let mut child = spawn(temp.path(), &gate.url);
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();
    stdin
        .write_all(format!("{INIT}\n").as_bytes())
        .await
        .unwrap();
    let first = wait_support::future(
        "bridge initialization line",
        wait_support::HANG,
        stdout.next_line(),
    )
    .await
    .unwrap()
    .expect("bridge exited on the initialization priming event");
    let first: serde_json::Value = serde_json::from_str(&first).unwrap();
    assert_eq!(first["id"], 1);
    stdin.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"test\"}}\n").await.unwrap();
    let later = line(&mut stdout).await;
    assert!(
        later.starts_with("{  \"jsonrpc\""),
        "the empty data field was lost"
    );
    let later: serde_json::Value = serde_json::from_str(&later).unwrap();
    assert_eq!(later["id"], 2);
    drop(stdin);
    assert!(
        wait_support::async_child(
            "bridge child exit after stdin EOF",
            wait_support::HANG,
            &mut child
        )
        .await
        .success()
    );
}

#[tokio::test]
async fn bridge_exits_zero_on_stdin_eof_during_initialize() {
    let authority = TestAuthority::new();
    let (cert, key) = authority.issue(OBJECT);
    let mut config = options(cert.clone(), key, true);
    config.hold_initialize_body = true;
    let gate = Gate::start(config).await;
    let temp = tempfile::tempdir().unwrap();
    files(temp.path(), &authority, &cert);
    let mut child = spawn(temp.path(), &gate.url);
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();
    stdin
        .write_all(format!("{INIT}\n").as_bytes())
        .await
        .unwrap();
    let notice = line(&mut stdout).await;
    assert!(notice.contains("notifications/test"));
    stdin
        .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}\n")
        .await
        .unwrap();
    drop(stdin);
    let status = wait_support::async_child(
        "bridge exit during initialization",
        wait_support::HANG,
        &mut child,
    )
    .await;
    assert_eq!(status.code(), Some(0));
    assert!(
        gate.ended.load(Ordering::SeqCst),
        "assigned session was not deleted"
    );
    assert!(
        !gate
            .received
            .lock()
            .unwrap()
            .iter()
            .any(|request| request.body.windows(10).any(|bytes| bytes == b"tools/list"))
    );
}

#[tokio::test]
async fn bridge_sends_mcp_method_and_name_headers() {
    let authority = TestAuthority::new();
    let (cert, key) = authority.issue(OBJECT);
    let gate = Gate::start(options(cert.clone(), key, false)).await;
    let temp = tempfile::tempdir().unwrap();
    files(temp.path(), &authority, &cert);
    let mut child = spawn(temp.path(), &gate.url);
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();
    let initialize = INIT.replace("2025-11-25", "2026-07-28");
    stdin
        .write_all(format!("{initialize}\n").as_bytes())
        .await
        .unwrap();
    wait(
        "bridge_sends_mcp_method_and_name_headers: upstream request observation",
        || !gate.received.lock().unwrap().is_empty(),
    )
    .await;
    assert!(
        gate.received.lock().unwrap()[0]
            .headers
            .get("mcp-method")
            .is_some_and(|method| method == "initialize"),
        "initialize lacks the required Mcp-Method header"
    );
    let _ = line(&mut stdout).await;
    let request = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"résumé","arguments":{}}});
    let body = request.to_string();
    stdin
        .write_all(format!("{body}\n").as_bytes())
        .await
        .unwrap();
    let reply = line(&mut stdout).await;
    let reply: serde_json::Value = serde_json::from_str(&reply).unwrap();
    assert_eq!(reply["id"], 2);
    {
        let received = gate.received.lock().unwrap();
        let call = received
            .iter()
            .find(|request| request.body == body.as_bytes())
            .unwrap();
        assert_eq!(call.headers["mcp-method"], "tools/call");
        assert_eq!(call.headers["mcp-name"], "=?base64?csOpc3Vtw6k=?=");
    }
    drop(stdin);
    assert!(
        wait_support::async_child("bridge child exit", wait_support::HANG, &mut child)
            .await
            .success()
    );
}
#[tokio::test]
async fn bridge_forwards_nested_tool_arguments_unchanged_with_headers() {
    let authority = TestAuthority::new();
    let (cert, key) = authority.issue(OBJECT);
    let gate = Gate::start(options(cert.clone(), key, false)).await;
    let temp = tempfile::tempdir().unwrap();
    files(temp.path(), &authority, &cert);
    let mut child = spawn(temp.path(), &gate.url);
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();
    let initialize = INIT.replace("2025-11-25", "2026-07-28");
    stdin
        .write_all(format!("{initialize}\n").as_bytes())
        .await
        .unwrap();
    let _ = line(&mut stdout).await;
    let open = "[".repeat(160);
    let close = "]".repeat(160);
    let body = format!(
        r#"{{ "jsonrpc":"2.0", "id":2, "method":"tools/call", "params":{{ "arguments":{{"nested":{open}0{close}}}, "name":"p\u0069ng" }} }} "#
    );
    stdin
        .write_all(format!("{body}\n").as_bytes())
        .await
        .unwrap();
    let reply = wait_support::future("bridge reply line", wait_support::HANG, stdout.next_line())
        .await
        .unwrap()
        .expect("bridge exited before forwarding the nested tool call");
    let reply: serde_json::Value = serde_json::from_str(&reply).unwrap();
    assert_eq!(reply["id"], 2);
    assert_eq!(gate.calls.load(Ordering::SeqCst), 1);
    {
        let received = gate.received.lock().unwrap();
        let call = received
            .iter()
            .find(|request| request.body == body.as_bytes())
            .expect("gate did not receive the original tool call bytes");
        assert_eq!(call.headers["mcp-method"], "tools/call");
        assert_eq!(call.headers["mcp-name"], "ping");
    }
    drop(stdin);
    assert!(
        wait_support::async_child("bridge child exit", wait_support::HANG, &mut child)
            .await
            .success()
    );
}

#[tokio::test]
async fn bridge_initial_stdin_eof_exits_successfully_without_a_session() {
    let authority = TestAuthority::new();
    let temp = tempfile::tempdir().unwrap();
    files(temp.path(), &authority, &authority.issue(OBJECT).0);
    let mut child = spawn(temp.path(), "https://127.0.0.1:1/mcp");
    drop(child.stdin.take());
    let result = wait_support::child_output(
        "bridge output and exit on initial EOF",
        wait_support::HANG,
        child,
    )
    .await;
    assert_eq!(result.status.code(), Some(0));
    assert!(result.stdout.is_empty());
}

#[tokio::test]
async fn bridge_preserves_bytes_headers_credentials_after_directory_removal_and_deletes() {
    for sse in [false, true] {
        let authority = TestAuthority::new();
        let (cert, key) = authority.issue(OBJECT);
        let gate = Gate::start(options(cert.clone(), key, sse)).await;
        let temp = tempfile::tempdir().unwrap();
        files(temp.path(), &authority, &cert);
        let mut child = spawn(temp.path(), &gate.url);
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();
        stdin
            .write_all(format!("{INIT}\n").as_bytes())
            .await
            .unwrap();
        let reply = line(&mut stdout).await;
        assert!(reply.starts_with("{ \"jsonrpc\" :"));
        let parsed: serde_json::Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(parsed["result"]["protocolVersion"], "2025-11-25");
        std::fs::remove_dir_all(temp.path()).unwrap();
        let body = r#"{  "jsonrpc":"2.0", "id" : 2, "method":"tools/call", "params": {"name":"odd", "arguments":{"s":"a\\b\t\u1234\""}} }"#;
        stdin
            .write_all(format!("{body}\r\n").as_bytes())
            .await
            .unwrap();
        let reply = line(&mut stdout).await;
        assert_eq!(
            reply,
            r#"{ "jsonrpc": "2.0", "id": 2, "result": {"content":[],"structuredContent":{},"_meta":{"io.github.shrav-k.conduit/outcome":"succeeded"}} }"#
        );
        stdin
            .write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n")
            .await
            .unwrap();
        wait("bridge_preserves_bytes_headers_credentials_after_directory_removal_and_deletes: upstream initialized notification", || {
            gate.received.lock().unwrap().iter().any(|r| {
                r.body == b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}"
            })
        })
        .await;
        drop(stdin);
        assert!(
            wait_support::async_child("bridge child exit", wait_support::HANG, &mut child)
                .await
                .success()
        );
        wait("bridge_preserves_bytes_headers_credentials_after_directory_removal_and_deletes: upstream session deletion", || gate.ended.load(Ordering::SeqCst)).await;
        let records = gate.received.lock().unwrap();
        assert!(records.iter().any(|r| r.body == INIT.as_bytes()));
        assert!(records.iter().any(|r| r.body == body.as_bytes()));
        assert!(records.iter().all(|r| {
            r.headers
                .get("authorization")
                .is_some_and(|v| v == "Bearer synthetic-test-bearer")
        }));
        assert!(
            records
                .iter()
                .filter(|r| r.body != INIT.as_bytes())
                .all(|r| r.headers.contains_key("mcp-session-id")
                    && r.headers
                        .get("mcp-protocol-version")
                        .is_some_and(|v| v == "2025-11-25"))
        );
        assert!(records.iter().any(|r| r.method == "GET"));
        assert!(records.iter().any(|r| r.method == "DELETE"));
    }
}
#[tokio::test]
async fn bridge_refuses_wrong_uri_self_signed_other_root_and_http_without_http_bytes() {
    for kind in [
        "uri",
        "no-uri",
        "extra-uri",
        "self-signed",
        "other-root",
        "http",
        "userinfo",
        "empty-userinfo",
        "fragment",
    ] {
        let authority = TestAuthority::new();
        let (cert, key) = match kind {
            "no-uri" => authority.issue_for(&[]),
            "extra-uri" => authority.issue_for(&[OBJECT, CONTROLLER]),
            "uri" => authority.issue("spiffe://bridge.test/conduit/object/other"),
            "self-signed" => TestAuthority::self_signed(OBJECT),
            "other-root" => TestAuthority::new().issue(OBJECT),
            _ => authority.issue(OBJECT),
        };
        let gate = Gate::start(options(cert.clone(), key, false)).await;
        let temp = tempfile::tempdir().unwrap();
        files(temp.path(), &authority, &cert);
        let url = match kind {
            "http" => gate.url.replacen("https:", "http:", 1),
            "userinfo" => gate.url.replacen("://", "://name@", 1),
            "empty-userinfo" => gate.url.replacen("://", "://@", 1),
            "fragment" => format!("{}#fragment", gate.url),
            _ => gate.url.clone(),
        };
        let mut child = spawn(temp.path(), &url);
        // Child::wait closes its owned stdin. Hold it separately so EOF
        // does not win over the proof refusal this test is observing.
        let mut stdin = child.stdin.take().unwrap();
        let _ = stdin.write_all(format!("{INIT}\n").as_bytes()).await;
        let status =
            wait_support::async_child("bridge child exit", wait_support::HANG, &mut child).await;
        assert_eq!(
            status.code(),
            Some(conduitd::http_bridge::PROOF_REFUSED),
            "{kind}"
        );
        assert!(gate.received.lock().unwrap().is_empty());
    }
}
#[tokio::test]
async fn bridge_refuses_nonexplicit_authorities_before_reading_identity() {
    let urls = [
        "https:/@127.0.0.1/mcp",
        "https:@127.0.0.1/mcp",
        "https:///127.0.0.1/mcp",
        r"https://127.0.0.1\mcp",
    ];
    let mut exits = Vec::new();
    for url in urls {
        let mut child = Command::new(env!("CARGO_BIN_EXE_conduit"))
            .args(["__http-bridge", url])
            .env_clear()
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let status =
            wait_support::async_child("bridge child exit", wait_support::HANG, &mut child).await;
        exits.push(status.code());
    }
    assert_eq!(
        exits,
        [Some(conduitd::http_bridge::PROOF_REFUSED); 4],
        "exit codes for {urls:?}"
    );
}

#[tokio::test]
async fn bridge_presents_controller_client_certificate_and_does_not_follow_redirect() {
    let authority = TestAuthority::new();
    let (cert, key) = authority.issue(OBJECT);
    let mut config = options(cert.clone(), key, false);
    config.client_root = Some(authority.root.clone());
    let gate = Gate::start(config).await;
    let temp = tempfile::tempdir().unwrap();
    files(temp.path(), &authority, &cert);
    let mut child = spawn(temp.path(), &gate.url);
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();
    stdin
        .write_all(format!("{INIT}\n").as_bytes())
        .await
        .unwrap();
    let _ = line(&mut stdout).await;
    assert!(
        gate.received
            .lock()
            .unwrap()
            .iter()
            .all(|r| r.client_uri.as_deref() == Some(CONTROLLER))
    );
    drop(stdin);
    assert!(
        wait_support::async_child("bridge child exit", wait_support::HANG, &mut child)
            .await
            .success()
    );
    let (cert, key) = authority.issue(OBJECT);
    let mut config = options(cert.clone(), key, false);
    config.redirect = Some(gate.url.clone());
    let redirect = Gate::start(config).await;
    let before = gate.received.lock().unwrap().len();
    let temp = tempfile::tempdir().unwrap();
    files(temp.path(), &authority, &cert);
    let mut child = spawn(temp.path(), &redirect.url);
    let mut stdin = child.stdin.take().unwrap();
    stdin
        .write_all(format!("{INIT}\n").as_bytes())
        .await
        .unwrap();
    let status = wait_support::async_child(
        "bridge child exit after reconnect",
        wait_support::HANG,
        &mut child,
    )
    .await;
    assert!(!status.success());
    assert_ne!(status.code(), Some(conduitd::http_bridge::PROOF_REFUSED));
    assert_eq!(gate.received.lock().unwrap().len(), before);
    assert_eq!(redirect.received.lock().unwrap().len(), 1);
}
#[tokio::test]
async fn bridge_restarts_with_fresh_initialize_and_never_reuses_session() {
    let authority = TestAuthority::new();
    let (cert, key) = authority.issue(OBJECT);
    let gate = Gate::start(options(cert.clone(), key, true)).await;
    let mut old_session = String::new();
    for _ in 0..2 {
        let temp = tempfile::tempdir().unwrap();
        files(temp.path(), &authority, &cert);
        let mut child = spawn(temp.path(), &gate.url);
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();
        stdin
            .write_all(format!("{INIT}\n").as_bytes())
            .await
            .unwrap();
        let _ = line(&mut stdout).await;
        let session = gate.session.lock().unwrap().clone();
        assert!(session != old_session);
        old_session = session;
        drop(stdin);
        assert!(
            wait_support::async_child("bridge child exit", wait_support::HANG, &mut child)
                .await
                .success()
        );
    }
    let records = gate.received.lock().unwrap();
    assert_eq!(
        records.iter().filter(|r| r.body == INIT.as_bytes()).count(),
        2
    );
    assert!(
        records
            .iter()
            .filter(|r| r.body == INIT.as_bytes())
            .all(|r| !r.headers.contains_key("mcp-session-id"))
    );
    assert_eq!(
        json!(records.iter().filter(|r| r.method == "DELETE").count()),
        json!(2)
    );
}

#[tokio::test]
async fn bridge_get_events_reconnect_with_a_bound_and_posts_complete_concurrently() {
    let authority = TestAuthority::new();
    let (cert, key) = authority.issue(OBJECT);
    let mut config = options(cert.clone(), key, true);
    config.get_events = true;
    config.delay_first = true;
    let gate = Gate::start(config).await;
    let temp = tempfile::tempdir().unwrap();
    files(temp.path(), &authority, &cert);
    let mut child = spawn(temp.path(), &gate.url);
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();
    stdin
        .write_all(format!("{INIT}\n").as_bytes())
        .await
        .unwrap();
    let _ = line(&mut stdout).await;
    let event = line(&mut stdout).await;
    assert_eq!(
        event,
        r#"{ "jsonrpc":"2.0", "method":"notifications/test", "params":{"s":"x\n"} }"#
    );
    for id in [2, 3] {
        let call = json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"ping","arguments":{}}});
        stdin
            .write_all(format!("{call}\n").as_bytes())
            .await
            .unwrap();
    }
    let mut replies = Vec::new();
    while replies.len() < 2 {
        let parsed: serde_json::Value = serde_json::from_str(&line(&mut stdout).await).unwrap();
        if let Some(id) = parsed["id"].as_i64() {
            replies.push(id);
        }
    }
    replies.sort();
    assert_eq!(replies, vec![2, 3]);
    wait("bridge_get_events_reconnect_with_a_bound_and_posts_complete_concurrently: upstream request observation", || {
        gate.received
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.method == "GET")
            .count()
            >= 2
    })
    .await;
    {
        let records = gate.received.lock().unwrap();
        let gets = records
            .iter()
            .filter(|r| r.method == "GET")
            .collect::<Vec<_>>();
        assert!(gets[1].at.duration_since(gets[0].at) >= Duration::from_millis(950));
    }
    drop(stdin);
    assert!(
        wait_support::async_child("bridge child exit", wait_support::HANG, &mut child)
            .await
            .success()
    );
}

#[tokio::test]
async fn bridge_session_404_exits_while_stdin_stays_open() {
    let authority = TestAuthority::new();
    let (cert, key) = authority.issue(OBJECT);
    let gate = Gate::start(options(cert.clone(), key, true)).await;
    let temp = tempfile::tempdir().unwrap();
    files(temp.path(), &authority, &cert);
    let mut child = spawn(temp.path(), &gate.url);
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();
    stdin
        .write_all(format!("{INIT}\n").as_bytes())
        .await
        .unwrap();
    let _ = line(&mut stdout).await;
    gate.ended.store(true, Ordering::SeqCst);
    stdin
        .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\",\"params\":{}}\n")
        .await
        .unwrap();
    let status = wait_support::async_child(
        "bridge child exit after session 404",
        wait_support::HANG,
        &mut child,
    )
    .await;
    assert_eq!(status.code(), Some(1));
    drop(stdin);
}

#[tokio::test]
async fn unreachable_gate_is_not_a_proof_refusal() {
    let authority = TestAuthority::new();
    let dir = tempfile::tempdir().unwrap();
    files(dir.path(), &authority, &authority.issue(OBJECT).0);
    for (flags, expected) in [
        (&["--prove-only"][..], 1),
        (&["--await-initialize"][..], 1),
        (&["--invalid"][..], conduitd::http_bridge::PROOF_REFUSED),
        (
            &["--prove-only", "--extra"][..],
            conduitd::http_bridge::PROOF_REFUSED,
        ),
    ] {
        let mut child = bridge(dir.path(), "https://127.0.0.1:1/mcp", flags);
        let status = wait_support::async_child("bridge exit", wait_support::HANG, &mut child).await;
        assert_eq!(status.code(), Some(expected), "{flags:?}");
        assert!(!dir.path().join("peer-proved").exists());
    }
}

#[tokio::test]
async fn proof_only_distinguishes_starts_of_the_same_object_without_http() {
    let authority = TestAuthority::new();
    let (cert, key) = authority.issue(OBJECT);
    let gate = Gate::start(options(cert.clone(), key, false)).await;
    for valid in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let other = authority.issue(OBJECT).0;
        files(dir.path(), &authority, if valid { &cert } else { &other });
        let mut child = bridge(dir.path(), &gate.url, &["--prove-only"]);
        let status = wait_support::async_child("TLS proof", wait_support::HANG, &mut child).await;
        assert_eq!(status.code(), Some(if valid { 0 } else { 78 }));
        assert!(gate.received.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn invalid_pin_or_stale_marker_refuses_before_initialize() {
    let authority = TestAuthority::new();
    let (cert, key) = authority.issue(OBJECT);
    let gate = Gate::start(options(cert.clone(), key, false)).await;
    let valid = pin(&cert);
    let other = pin(&authority.issue(OBJECT).0);
    for (data, select) in [
        (None, false),
        (Some(String::new()), false),
        (Some(valid.trim_end().into()), false),
        (Some(format!("{}\n", "A".repeat(64))), false),
        (Some(format!("{valid}\n")), false),
        (Some(format!("{other}{valid}")), false),
        (Some(format!("{valid}{valid}")), true),
        (Some(format!("{valid}{other}{valid}")), true),
        (Some(format!("{valid}{}\n", "z".repeat(64))), true),
        (Some(other), false),
        (Some("unreadable".into()), false),
        (Some("stale".into()), false),
        (Some("empty-marker".into()), false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        files(dir.path(), &authority, &cert);
        let path = dir.path().join("pin");
        match data.as_deref() {
            None => std::fs::remove_file(path).unwrap(),
            Some("unreadable") => {
                std::fs::remove_file(&path).unwrap();
                std::fs::create_dir(path).unwrap();
            }
            Some("stale") => std::fs::write(dir.path().join("peer-proved"), &valid).unwrap(),
            Some("empty-marker") => std::fs::write(dir.path().join("peer-proved"), []).unwrap(),
            Some(value) => std::fs::write(path, value).unwrap(),
        }
        let flags: &[&str] = if select { &["--select-start"] } else { &[] };
        let mut child = bridge(dir.path(), &gate.url, flags);
        let mut stdin = child.stdin.take().unwrap();
        let _ = stdin.write_all(format!("{INIT}\n").as_bytes()).await;
        let status = wait_support::async_child("refused pin", wait_support::HANG, &mut child).await;
        assert_eq!(status.code(), Some(78));
        assert!(gate.received.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn ambiguous_start_locks_one_leaf_across_connections() {
    for incumbent_first in [true, false] {
        let authority = TestAuthority::new();
        let (cert, key) = authority.issue(OBJECT);
        let (other, other_key) = authority.issue(OBJECT);
        let gate = Gate::start(options(cert.clone(), key, false)).await;
        let dir = tempfile::tempdir().unwrap();
        files(dir.path(), &authority, &cert);
        let pins = if incumbent_first {
            pin(&cert) + &pin(&other)
        } else {
            pin(&other) + &pin(&cert)
        };
        std::fs::write(dir.path().join("pin"), pins).unwrap();
        let mut child = bridge(dir.path(), &gate.url, &["--select-start"]);
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();
        stdin
            .write_all(format!("{INIT}\n").as_bytes())
            .await
            .unwrap();
        let _ = line(&mut stdout).await;
        assert!(std::fs::read_to_string(dir.path().join("peer-proved")).unwrap() == pin(&cert));
        wait("initial GET", || {
            gate.received
                .lock()
                .unwrap()
                .iter()
                .any(|r| r.method == "GET")
        })
        .await;
        dir.close().unwrap();
        let port = url::Url::parse(&gate.url).unwrap().port().unwrap();
        gate.shutdown().await;
        let replacement = Gate::start_on(
            options(other, other_key, false),
            (std::net::Ipv4Addr::LOCALHOST, port).into(),
            false,
        )
        .await;
        stdin
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"server/discover\"}\n")
            .await
            .unwrap();
        let status =
            wait_support::async_child("swapped gate", wait_support::HANG, &mut child).await;
        assert_eq!(status.code(), Some(78));
        assert!(replacement.received.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn gate_double_checks_controller_proof_before_dispatch() {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
    use p256::ecdsa::{Signature, SigningKey, signature::Signer};
    let signing = SigningKey::random(&mut p256::elliptic_curve::rand_core::OsRng);
    let other = SigningKey::random(&mut p256::elliptic_curve::rand_core::OsRng);
    let point = signing.verifying_key().to_encoded_point(false);
    let jwks = json!({"keys":[{"kid":"store", "x":B64.encode(point.x().unwrap()),"y":B64.encode(point.y().unwrap())}]});
    let sign = |key: &SigningKey, sub: &str, aud: &str, exp: i64| {
        let header = B64.encode(br#"{"alg":"ES256","kid":"store"}"#);
        let claims = B64.encode(json!({"sub":sub,"aud":[aud],"exp":exp}).to_string());
        let input = format!("{header}.{claims}");
        let signature: Signature = key.sign(input.as_bytes());
        format!("{input}.{}", B64.encode(signature.to_bytes()))
    };
    let future = chrono::Utc::now().timestamp() + 600;
    let valid = sign(&signing, CONTROLLER, OBJECT, future);
    let authority = TestAuthority::new();
    let (cert, key) = authority.issue(OBJECT);
    let mut config = options(cert.clone(), key, false);
    config.auth = Some((CONTROLLER.into(), OBJECT.into(), jwks.clone()));
    let gate = Gate::start(config).await;
    for proof in [
        sign(&other, CONTROLLER, OBJECT, future),
        sign(&signing, OBJECT, OBJECT, future),
        sign(&signing, CONTROLLER, CONTROLLER, future),
        sign(&signing, CONTROLLER, OBJECT, 1),
        valid.clone(),
    ] {
        let dir = tempfile::tempdir().unwrap();
        files(dir.path(), &authority, &cert);
        std::fs::write(dir.path().join("bearer"), &proof).unwrap();
        let mut child = spawn(dir.path(), &gate.url);
        let mut stdin = child.stdin.take().unwrap();
        stdin
            .write_all(format!("{INIT}\n").as_bytes())
            .await
            .unwrap();
        if proof == valid {
            let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();
            let _ = line(&mut stdout).await;
            drop(stdin);
            assert!(
                wait_support::async_child("authorized gate", wait_support::HANG, &mut child)
                    .await
                    .success()
            );
        } else {
            let status =
                wait_support::async_child("gate refusal", wait_support::HANG, &mut child).await;
            assert_eq!(status.code(), Some(1));
            assert!(gate.session.lock().unwrap().is_empty());
        }
    }
    let other_object = "spiffe://bridge.test/conduit/object/other";
    assert!(!verify_token(&valid, CONTROLLER, other_object, &jwks));
    assert!(!admits(&Default::default(), CONTROLLER, OBJECT, &jwks));
    assert!(gate.calls.load(Ordering::SeqCst) == 0);
}
