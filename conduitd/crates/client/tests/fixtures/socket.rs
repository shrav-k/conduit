use super::*;
use crate::request_key::tests::{authenticate, synthetic};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixListener,
};

pub(super) fn fixture_base(path: &Path) -> Option<&Path> {
    let base = path.parent()?;
    (cfg!(target_os = "linux")
        && fs::metadata("/").unwrap().uid() == 65534
        && path.ends_with("socket-fixture")
        && base.parent() == Some(Path::new("/tmp")))
    .then_some(base)
}

fn fixture() -> (tempfile::TempDir, UnixListener, Client) {
    // Keep the socket short. Only an unmapped Linux root needs an isolated
    // test base. The production entry is exercised separately in either case.
    let base = if cfg!(target_os = "macos") {
        "/private/tmp"
    } else {
        "/tmp"
    };
    let dir = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(base)
        .unwrap();
    let parent = &dir.path().join("socket-fixture");
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new().mode(0o700).create(parent).unwrap();
    private_directory(parent)
        .unwrap_or_else(|e| panic!("{e} Socket tests need a trusted path to the private fixture."));
    let path = parent.join("s");
    let listener = UnixListener::bind(&path).unwrap();
    let mut client = Client::new(&path, synthetic()).unwrap();
    client.authenticate = authenticate;
    (dir, listener, client)
}

#[tokio::test]
async fn production_walk_checks_root_and_fixture_requires_private_mode() {
    let (_dir, _listener, client) = fixture();
    let path = client.path.parent().unwrap();
    if fixture_base(path).is_some() {
        assert!(
            matches!(Store::private_directory(path), Err(crate::confirmer_key::Error::UnsafeDirectory {path, ..}) if path == Path::new("/"))
        );
    } else {
        Store::private_directory(path).unwrap();
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(private_directory(path).is_err());
}

fn wire() -> Wire {
    Wire {
        path: "/operations/store-size.v1".into(),
        read_only: false,
        headers: BTreeMap::from([("conduit-route".into(), encode("meter").unwrap())]),
        body: Bytes::from_static(b"{}"),
        correlation: Some("saved".into()),
    }
}

async fn read_head(io: &mut UnixStream) -> String {
    let mut buf = vec![];
    while !buf.ends_with(b"\r\n\r\n") {
        assert!(buf.len() < 8192);
        buf.push(io.read_u8().await.unwrap());
    }
    String::from_utf8(buf).unwrap()
}

fn nonce(id: &str, suffix: char) -> String {
    let end = (Utc::now() + chrono::TimeDelta::minutes(1))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    format!(
        "WWW-Authenticate: Conduit controller=\"{id}\", nonce=\"0123456789abcde{suffix}\", expires=\"{end}\"\r\n"
    )
}

async fn probe(listener: &UnixListener, id: &str) -> UnixStream {
    probe_at(listener, id, "/operations/store-size.v1").await
}

async fn probe_at(listener: &UnixListener, id: &str, path: &str) -> UnixStream {
    let (mut io, _) = listener.accept().await.unwrap();
    let head = read_head(&mut io).await.to_ascii_lowercase();
    assert!(head.starts_with(&format!("post {path} http/1.1\r\n")));
    assert!(!head.contains("authorization") && !head.contains("conduit-"));
    let reply = format!(
        "HTTP/1.1 401 Unauthorized\r\n{}Conduit-Reason: refused\r\nContent-Length: 0\r\n\r\n",
        nonce(id, '1')
    );
    io.write_all(reply.as_bytes()).await.unwrap();
    io
}

#[tokio::test]
async fn private_binding_and_socket_must_still_match() {
    let (_dir, listener, client) = fixture();
    assert_eq!(client.controller(), "installation");
    assert_eq!(client.client_id(), "client");
    assert_eq!(client.interface(), "root");
    let root = client.path.parent().unwrap();
    let c = synthetic();
    c.save(root).unwrap();
    assert!(Credential::load(root, c.selection()).unwrap() == c);
    assert_eq!(c.save(root), Err(Unavailable::Exists));
    let mut expected = synthetic().selection().reference.clone();
    expected.push_str("/..");
    let mut stale = request_key::Selection {
        controller: "installation".into(),
        interface: "other".into(),
        client: "client".into(),
        reference: c.selection().reference.clone(),
    };
    assert!(matches!(
        Credential::load(root, &stale),
        Err(Unavailable::Binding)
    ));
    stale.reference = expected;
    assert!(matches!(
        Credential::load(root, &stale),
        Err(Unavailable::Missing)
    ));
    let alias = root.join("alias");
    symlink(&client.path, &alias).unwrap();
    assert!(matches!(
        Client::new(&alias, synthetic()),
        Err(Error::Unavailable { .. })
    ));
    let wrong = rustix::process::geteuid().as_raw() ^ 1;
    assert!(matches!(
        client.connect(wrong).await,
        Err(Error::Unavailable { .. })
    ));
    let (mut peer, _) = listener.accept().await.unwrap();
    assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
    fs::rename(&client.path, root.join("old")).unwrap();
    let replacement = UnixListener::bind(&client.path).unwrap();
    assert!(matches!(
        client.send_once(wire()).await,
        Err(Error::Replaced { .. })
    ));
    assert!(
        timeout(Duration::from_millis(30), replacement.accept())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn no_proved_call_to_foreign_installation_or_without_provider() {
    for id in ["foreign", "installation"] {
        let (_dir, listener, mut client) = fixture();
        if id == "installation" {
            client.authenticate = |_, _, _| Err(Unavailable::Missing);
        }
        let peer = async {
            let mut io = probe(&listener, id).await;
            assert_eq!(io.read(&mut [0]).await.unwrap(), 0);
        };
        let (result, ()) = tokio::join!(client.send_once(wire()), peer);
        assert_eq!(
            result.err(),
            Some(if id == "foreign" {
                Error::Challenge {
                    check: "Nonce belongs to another installation.",
                }
            } else {
                Error::Proof(Unavailable::Missing)
            })
        );
    }
}

fn check_request(head: &str, body: &[u8]) {
    use p256::ecdsa::{Signature, VerifyingKey, signature::Verifier};
    use serde_json::{Value, json};
    use sha2::{Digest, Sha256};

    let auth = head
        .lines()
        .find_map(|l| l.strip_prefix("authorization: Conduit "))
        .unwrap();
    let proof: Value = serde_json::from_slice(&B64.decode(auth).unwrap()).unwrap();
    let sig =
        Signature::from_der(&B64.decode(proof["signature"].as_str().unwrap()).unwrap()).unwrap();
    let headers: BTreeMap<_, _> = head
        .lines()
        .filter(|l| l.starts_with("conduit-"))
        .map(|l| l.split_once(": ").unwrap())
        .collect();
    assert!(
        headers.len() == 4
            && headers["conduit-interface"] == encode("root").unwrap()
            && headers["conduit-client"] == encode("client").unwrap()
            && headers["conduit-route"] == encode("meter").unwrap()
            && headers["conduit-correlation"] == encode("saved").unwrap()
    );
    let signed = json!(["request-v1", {
        "controller":"installation", "interface":"root", "client":"client",
        "expires":proof["expires"], "nonce":"0123456789abcde1",
        "method":"POST", "path":"/operations/store-size.v1", "headers":headers,
        "bodyHash":format!("{:x}", Sha256::digest(body))
    }]);
    let verifier =
        VerifyingKey::from_sec1_bytes(&B64.decode(synthetic().public_key()).unwrap()).unwrap();
    assert!(
        verifier
            .verify(&serde_json_canonicalizer::to_vec(&signed).unwrap(), &sig)
            .is_ok()
    );
}

#[tokio::test]
async fn one_proved_call_even_after_cut_reply() {
    for case in ["ok", "cut", "foreign", "duplicate"] {
        let (_dir, listener, client) = fixture();
        let peer = async {
            let mut io = probe(&listener, "installation").await;
            let head = read_head(&mut io).await;
            assert!(head.starts_with("POST /operations/store-size.v1 HTTP/1.1\r\n"));
            assert_eq!(head.matches("authorization: Conduit ").count(), 1);
            let mut body = [0; 2];
            io.read_exact(&mut body).await.unwrap();
            assert!(body == *b"{}");
            check_request(&head, &body);
            let end = if case == "cut" { "{" } else { "{}" };
            let actor = encode(if case == "foreign" { "other" } else { "root" }).unwrap();
            let extra = if case == "duplicate" {
                format!("conduit-interface: {actor}\r\n")
            } else {
                String::new()
            };
            let reply = format!(
                "HTTP/1.1 200 OK\r\n{}Conduit-Interface: {actor}\r\n{extra}Content-Length: 2\r\n\r\n{end}",
                nonce("installation", '2')
            );
            io.write_all(reply.as_bytes()).await.unwrap();
            io.shutdown().await.unwrap();
            assert_eq!(io.read(&mut [0]).await.unwrap(), 0);
            assert!(
                timeout(Duration::from_millis(30), listener.accept())
                    .await
                    .is_err()
            );
        };
        let (result, ()) = tokio::join!(client.send_once(wire()), peer);
        if case != "ok" {
            assert!(
                matches!(result, Err(Error::Uncertain { correlation: Some(ref id), .. }) if id == "saved")
            );
        } else {
            assert!(result.is_ok_and(|(_, r)| r.status == 200 && r.body.as_slice() == b"{}"));
        }
    }
}

use crate::{
    Observation,
    operation::{Descriptor, Lookup, Outcome},
};
use serde_json::{Value, json};

async fn request_at(listener: &UnixListener, path: &str) -> (UnixStream, String, Value) {
    let mut io = probe_at(listener, "installation", path).await;
    let head = read_head(&mut io).await;
    assert!(head.starts_with(&format!("POST {path} HTTP/1.1\r\n")));
    assert_eq!(
        head.matches("authorization: Conduit ").count(),
        usize::from(path != "/client/join")
    );
    let size: usize = head
        .lines()
        .find_map(|s| s.strip_prefix("content-length: "))
        .unwrap()
        .parse()
        .unwrap();
    assert!(size <= LIMIT);
    let mut body = vec![0; size];
    io.read_exact(&mut body).await.unwrap();
    (io, head, serde_json::from_slice(&body).unwrap())
}

async fn respond(io: &mut UnixStream, status: u16, control: &str, value: &Value) {
    let body = value.to_string();
    let actor = if status == 401 || status == 503 && value["diagnostic"]["ruleId"] == "ACC-037" {
        String::new()
    } else {
        format!("Conduit-Interface: {}\r\n", encode("root").unwrap())
    };
    let mime = if status < 400 {
        "application/json"
    } else {
        "application/problem+json"
    };
    let reply = format!(
        "HTTP/1.1 {status} Response\r\n{}{actor}{control}Cache-Control: no-store\r\nContent-Type: {mime}\r\nContent-Length: {}\r\n\r\n{body}",
        nonce("installation", '2'),
        body.len()
    );
    io.write_all(reply.as_bytes()).await.unwrap();
    io.shutdown().await.unwrap();
}

fn synthetic_op() -> Descriptor {
    let object = json!({"type":"object","additionalProperties":false});
    Descriptor::new("example.org/jobs#start.v2", &object, &object).unwrap()
}

#[tokio::test]
async fn lost_reply_reconciles_once_by_either_saved_reference() {
    let (_dir, listener, client) = fixture();
    let call = synthetic_op()
        .prepare("jobs", b"{}")
        .unwrap()
        .correlate("saved")
        .unwrap()
        .idempotent("once")
        .unwrap()
        .with_url_elicitation();
    let idempotency_key = call.idempotency_key().unwrap().to_owned();
    let mut effects = 0;
    let peer = async {
        let (mut io, head, body) = request_at(&listener, "/operations/start.v2").await;
        for (key, value) in [
            ("correlation", encode("saved").unwrap()),
            ("idempotency-key", encode("once").unwrap()),
            ("route", encode("jobs").unwrap()),
            (
                "client-capabilities",
                B64.encode(br#"{"elicitation":{"url":{}}}"#),
            ),
        ] {
            assert!(head.contains(&format!("conduit-{key}: {value}\r\n")));
        }
        assert!(body == json!({}));
        effects += 1;
        io.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{")
            .await
            .unwrap();
        io.shutdown().await.unwrap();
        for expected in [
            json!({"correlation":"saved"}),
            json!({"target":"object","idempotencyKey":"once"}),
        ] {
            let (mut read, head, body) = request_at(&listener, "/client/lookup").await;
            assert!(body == expected);
            assert_eq!(
                head.lines().filter(|s| s.starts_with("conduit-")).count(),
                2
            );
            let result = json!({"invocation":"original","attempt":1,"taskId":"task",
                "authority":{"interface":"root","operation":"example.org/jobs#start.v2","target":"object","conduit":"jobs-id"},
                "result":{"outcome":"succeeded","outputs":{}}});
            respond(&mut read, 200, "Conduit-Outcome: succeeded\r\n", &result).await;
        }
        assert!(
            timeout(Duration::from_millis(30), listener.accept())
                .await
                .is_err()
        );
    };
    let caller = async {
        let Err(Error::Uncertain {
            correlation: Some(saved),
            ..
        }) = client.call(call).await
        else {
            panic!("expected uncertain delivery")
        };
        for lookup in [
            Lookup::Correlation(saved),
            Lookup::Idempotency {
                target: "object".parse().unwrap(),
                idempotency_key,
            },
        ] {
            let reply = client.lookup(lookup).await.unwrap();
            let Observation::Succeeded(result) = reply.observation else {
                panic!("lookup failed")
            };
            assert!(
                result.invocation.as_str() == "original"
                    && result.attempt.get() == 1
                    && result.task_id.unwrap().as_str() == "task"
            );
            assert!(result.result.unwrap().outcome == Outcome::Succeeded);
        }
    };
    tokio::join!(caller, peer);
    assert_eq!(effects, 1);
}

fn encoded(v: &Value) -> String {
    B64.encode(serde_json_canonicalizer::to_vec(v).unwrap())
}

#[tokio::test]
async fn public_observations_keep_outcomes_distinct_from_reasons() {
    let (_dir, listener, client) = fixture();
    for (status, rule, verdict, expected) in [
        (200, "", "succeeded", "succeeded"),
        (202, "", "", "accepted"),
        (400, "OPS-023", "invalid", "invalid"),
        (401, "IFC-032", "refused", "unauthenticated"),
        (401, "CLT-004", "refused", "frozen"),
        (401, "CNF-006", "refused", "paused"),
        (403, "ACC-056", "refused", "refused"),
        (403, "PROTO-006", "refused", "refused"),
        (409, "OPS-032", "conflict", "conflict"),
        (503, "ACC-037", "unavailable", "unavailable"),
        (503, "ACC-014", "unavailable", "unavailable"),
        (503, "PROTO-007", "unavailable", "unavailable"),
        (502, "OPS-005", "failed", "failed"),
        (502, "REC-007", "unknown", "unknown"),
    ] {
        let mut fields = String::new();
        if status == 200 || status == 502 {
            fields.push_str(&format!("Conduit-Outcome: {verdict}\r\n"));
        } else if status != 202 {
            fields.push_str(&format!("Conduit-Reason: {verdict}\r\n"));
        }
        if matches!(status, 200 | 409 | 502) {
            fields.push_str(&format!(
                "Conduit-Invocation: {}\r\n",
                encode("id").unwrap()
            ));
        }
        if matches!(rule, "PROTO-006" | "ACC-014") {
            fields.push_str(&format!(
                "Conduit-Restriction: {}\r\n",
                encoded(&json!({"requirement":"example.org/jobs#bound.v1","arguments":{"max":3}}))
            ));
        }
        let mut body = match status {
            200 => json!({}),
            202 => json!({"taskId":"task"}),
            _ => {
                json!({"type":"about:blank","title":"Request ended","detail":"Check the deciding rule.","status":status,
                "diagnostic":{"ruleId":rule,"level":"error","message":{"text":"The requested operation could not complete."},
                    "locations":[{"logicalLocations":[{"fullyQualifiedName":"/name"}]}]},"extra":{"count":2}})
            }
        };
        if status >= 400 {
            body["type"] = json!(format!("/problems/{verdict}"));
            body["title"] = json!(match verdict {
                "invalid" => "Invalid request",
                "refused" => "Request refused",
                "conflict" => "Request conflict",
                "unavailable" => "Service unavailable",
                "failed" => "Operation failed",
                _ => "Outcome unknown",
            });
        }
        if matches!(status, 401 | 403) {
            body["diagnostic"]["properties"] = json!({"refusal":{"tier":1,"named":{"conduit":"jobs"},"operation":"start.v2","cause":"Access is closed."}});
        }
        if rule == "PROTO-007" {
            fields.push_str("Retry-After: 60\r\n");
            body["diagnostic"]["properties"] = json!({"rate":{"conduit":"jobs","operation":"example.org/jobs#start.v2","window":{"calls":1,"per":"1m"},"reset":"2026-01-01T00:01:00Z"}});
            body["window"] = json!("1m");
            body["reset"] = json!("2026-01-01T00:01:00Z");
        }
        let peer = async {
            let (mut io, _, _) = request_at(&listener, "/operations/start.v2").await;
            respond(&mut io, status, &fields, &body).await;
        };
        let call = synthetic_op().prepare("jobs", b"{}").unwrap();
        let (reply, ()) = tokio::join!(client.call(call), peer);
        let reply = reply.unwrap();
        assert!(reply.interface.is_some() == (status != 401 && rule != "ACC-037"));
        assert!(reply.invocation.is_some() == matches!(status, 200 | 409 | 502));
        assert!(reply.restriction.is_some() == matches!(rule, "PROTO-006" | "ACC-014"));
        let encoded = serde_json::to_value(reply).unwrap();
        let value = &encoded["observation"][expected];
        assert!(!value.is_null(), "{status} {rule}");
        if status >= 400 {
            assert!(
                value["diagnostic"] == body["diagnostic"]
                    && value["extensions"]["extra"] == body["extra"]
            );
            if rule == "PROTO-007" {
                assert!(
                    value["extensions"]["window"] == "1m"
                        && value["extensions"]["reset"] == body["reset"]
                        && value["retryAfter"] == "60"
                );
            }
        }
    }
    assert!(
        timeout(Duration::from_millis(30), listener.accept())
            .await
            .is_err()
    );
}

#[path = "exchanges.rs"]
mod exchanges;

#[tokio::test]
async fn feed_history_uses_fresh_proof_and_bounded_windows() {
    use crate::feed::{Feed, Window};
    let (_dir, listener, client) = fixture();
    let server = tokio::spawn(async move {
        for expected in [
            json!({"fleet":"red","limit":1}),
            json!({"fleet":"red","limit":1,"after":"first","wait":1}),
        ] {
            let (mut socket, _, body) = request_at(&listener, "/client/history").await;
            assert_eq!(body, expected);
            let page = if body.get("after").is_some() {
                json!({"events":[],"more":false,"through":"second"})
            } else {
                json!({"events":[{"eventId":"a","kind":"record","change":{"record":"a","source":"fixture","time":"then"}}],"through":"first","older":"back","more":true})
            };
            respond(&mut socket, 200, "Conduit-Outcome: succeeded\r\n", &page).await;
        }
    });
    let view = Feed {
        fleet: Some("red".into()),
        filter: vec![],
    };
    let Observation::Succeeded(page) = client
        .history(&view, Window::Recent, 1)
        .await
        .unwrap()
        .observation
    else {
        panic!("initial page refused")
    };
    assert_eq!(page.events[0].event_id, "a");
    let Observation::Succeeded(next) = client
        .history(
            &view,
            Window::After {
                cursor: &page.through,
                wait: 1,
            },
            1,
        )
        .await
        .unwrap()
        .observation
    else {
        panic!("catch-up refused")
    };
    assert!(next.events.is_empty() && !next.more);
    server.await.unwrap();
}

#[cfg(feature = "feed-http2")]
#[tokio::test]
async fn feed_tail_proves_http2_and_resumes_poll_after_partial_frame() {
    follow_ending("id: C42\ndata: {", Expected::Poll).await;
}

#[cfg(feature = "feed-http2")]
#[tokio::test]
async fn feed_tail_named_end_resumes_only_from_committed_progress() {
    follow_ending(
        "event: end\ndata: {\"ruleId\":\"IFC-075\",\"cursor\":\"C41\"}\n\n",
        Expected::Poll,
    )
    .await;
    follow_ending(
        "event: end\ndata: {\"ruleId\":\"IFC-075\",\"cursor\":\"C42\"}\n\n",
        Expected::Broken,
    )
    .await;
}

#[cfg(feature = "feed-http2")]
#[tokio::test]
async fn feed_oversize_stream_returns_the_cursor_without_committing_the_gap() {
    follow_ending(
        "event: gap\ndata: {\"ruleId\":\"IFC-076\",\"gap\":{\"missing\":\"event\",\"cursor\":\"C42\"}}\n\n",
        Expected::Gap,
    ).await;
}

#[cfg(feature = "feed-http2")]
enum Expected {
    Poll,
    Broken,
    Gap,
}

#[cfg(feature = "feed-http2")]
async fn follow_ending(ending: &'static str, expected: Expected) {
    use crate::feed::{Checkpoint, End, Event, Feed, Reader};
    use hyper::{server::conn::http2, service::service_fn};
    use hyper_util::rt::TokioExecutor;
    struct Seen(String, BTreeMap<String, [u8; 32]>);
    impl Checkpoint for Seen {
        fn cursor(&self) -> Option<String> {
            Some(self.0.clone())
        }
        fn seen(&self, id: &str) -> Option<[u8; 32]> {
            self.1.get(id).copied()
        }
        fn commit(&mut self, prev: Option<&str>, new: &[&Event], next: &str) -> Result<(), Error> {
            assert_eq!(prev, Some(self.0.as_str()));
            for e in new {
                assert!(self.1.insert(e.event_id.clone(), e.fingerprint()).is_none())
            }
            self.0 = next.into();
            Ok(())
        }
    }
    let (_dir, listener, client) = fixture();
    let server = tokio::spawn(async move {
        let (io, _) = listener.accept().await.unwrap();
        let service = service_fn(move |req: Request<hyper::body::Incoming>| async move {
            assert_eq!(req.uri().path(), "/client/stream");
            let signed = req.headers().contains_key("authorization");
            let mut response = hyper::Response::builder().header("cache-control", "no-store");
            let mut data = Bytes::new();
            if signed {
                assert_eq!(req.headers()["last-event-id"], "C40");
                let bytes = req.into_body().collect().await.unwrap().to_bytes();
                let input: Value = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(input, json!({"cursor":"C40","fleet":"red"}));
                response = response
                    .header("conduit-outcome", "succeeded")
                    .header("conduit-interface", encode("root").unwrap())
                    .header("content-type", "text/event-stream");
                let first = "id: C41\ndata: {\"prev\":\"C40\",\"kind\":\"record\",\"eventId\":\"E41\",\"change\":{\"record\":\"r\",\"time\":\"then\",\"source\":\"here\"}}\n\n";
                data = Bytes::from(format!("{first}{ending}"));
            } else {
                assert!(req.headers().get("last-event-id").is_none());
                response = response.status(401).header("conduit-reason", "refused");
            }
            let challenge = nonce("installation", if signed { '2' } else { '1' });
            Ok::<_, std::convert::Infallible>(
                response
                    .header(
                        "www-authenticate",
                        challenge.split_once(": ").unwrap().1.trim(),
                    )
                    .body(Full::new(data))
                    .unwrap(),
            )
        });
        let peer = tokio::spawn(
            http2::Builder::new(TokioExecutor::new()).serve_connection(TokioIo::new(io), service),
        );
        let (mut io, _, body) = request_at(&listener, "/client/history").await;
        assert_eq!(body["after"], "C41");
        respond(&mut io,200,"Conduit-Outcome: succeeded\r\n",&json!({
          "events":[{"eventId":"E42","kind":"turn-ended","change":{"agent":"worker","invocation":"turn","attempt":1,"time":"later","state":"succeeded"}}],
          "through":"C42","more":false
        })).await;
        peer.abort();
    });
    let mut store = Seen("C40".into(), BTreeMap::new());
    let view = Feed {
        fleet: Some("red".into()),
        filter: vec![],
    };
    let session = Reader::default().take_over();
    let end = timeout(
        Duration::from_secs(10),
        session.follow(&client, &view, &mut store, Some("turn")),
    )
    .await
    .unwrap();
    match expected {
        Expected::Broken => assert!(matches!(end, Err(Error::Unread { .. }))),
        Expected::Gap => assert!(matches!(end, Ok(End::Gap { cursor: Some(c) }) if c == "C42")),
        Expected::Poll => {
            assert!(matches!(end.unwrap(), End::Turn));
            server.await.unwrap();
            assert_eq!(store.0, "C42");
            assert_eq!(store.1.len(), 2);
            return;
        }
    }
    assert_eq!(store.0, "C41");
    assert_eq!(store.1.len(), 1);
    server.abort();
}
