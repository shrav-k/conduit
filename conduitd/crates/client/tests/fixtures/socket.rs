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
