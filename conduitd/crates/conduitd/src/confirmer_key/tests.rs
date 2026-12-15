use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use p256::ecdsa::{
    Signature, SigningKey,
    signature::{Signer, Verifier},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    cell::Cell,
    fs,
    os::unix::fs::{PermissionsExt, symlink},
};

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[path = "native_tests.rs"]
mod native;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[path = "release.rs"]
mod release;

const ACT: &str = include_str!("../../tests/fixtures/confirmer/act.json");
const ANSWER: &str = include_str!("../../tests/fixtures/confirmer/answer.json");
const ENROLL: &str = include_str!("../../tests/fixtures/confirmer/enroll.json");
const REQUEST: &str = include_str!("../../tests/fixtures/confirmer/request.json");

fn bytes(s: &str) -> &[u8] {
    s.trim_end().as_bytes()
}
fn payload(s: &str) -> Value {
    serde_json::from_str::<Value>(s).unwrap()[1].take()
}
fn key() -> SigningKey {
    let mut scalar = [0; 32];
    scalar[31] = 1;
    SigningKey::from_slice(&scalar).unwrap()
}
fn high_s(sig: Signature) -> Signature {
    let low = sig.normalize_s().unwrap_or(sig);
    let (r, s) = low.split_scalars();
    let high = Signature::from_scalars(r.to_bytes(), (-*s).to_bytes()).unwrap();
    assert!(high.normalize_s().is_some());
    high
}
fn point() -> String {
    B64.encode(key().verifying_key().to_encoded_point(false).as_bytes())
}
fn identity() -> Identity {
    Identity {
        controller: "installation".into(),
        interface: "root".into(),
        client: "client".into(),
    }
}
fn challenge() -> Challenge {
    let mut v = payload(ANSWER);
    for f in ["decision", "keyId", "client"] {
        v.as_object_mut().unwrap().remove(f);
    }
    v["prompt"] = json!("review marker");
    serde_json::from_value(v).unwrap()
}
fn pending<'a>(
    identity: &'a Identity,
    c: &'a Challenge,
    key: &'a str,
    act: &'a Value,
) -> Pending<'a> {
    Pending {
        identity,
        challenge: c,
        key_id: "key-a",
        public_key: key,
        effects: &["remove client"],
        resolved: Some(act),
    }
}
fn receipt<'a>(who: &'a Identity, c: &'a Candidate) -> Receipt<'a> {
    Receipt {
        identity: who,
        pending: &c.0.pending,
        public_key: c.public_key(),
        kind: c.kind(),
        key_id: "key-a",
        class: "hardware-claimed",
    }
}
fn scratch() -> tempfile::TempDir {
    use std::os::unix::fs::DirBuilderExt;

    // Cargo puts test binaries in <profile>/deps. Neither the checkout nor
    // the platform temporary directory is a trusted installation parent.
    let exe = std::env::current_exe().unwrap().canonicalize().unwrap();
    let parent = exe.parent().unwrap();
    let profile = if parent.ends_with("deps") {
        parent.parent().unwrap()
    } else {
        parent
    };
    let base = profile.join("confirmer-fixtures");
    if let Err(e) = fs::DirBuilder::new().mode(0o700).create(&base)
        && e.kind() != std::io::ErrorKind::AlreadyExists
    {
        panic!("Cannot create private confirmer fixture directory {base:?} ({e})");
    }
    Store::private_directory(&base).unwrap_or_else(|e| {
        panic!("{e} Use a build target without group- or world-writable ancestors.")
    });
    let tmp = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(base)
        .unwrap();
    for name in ["", "bin", "slots"] {
        let p = tmp.path().join(name);
        if !name.is_empty() {
            fs::create_dir(&p).unwrap()
        }
        fs::set_permissions(p, fs::Permissions::from_mode(0o700)).unwrap();
    }
    tmp
}
fn client(tmp: &tempfile::TempDir) -> Client {
    Client {
        root: tmp.path().canonicalize().unwrap(),
        identity: identity(),
        fake: Some(Fake {
            calls: Cell::new(0),
            fault: Cell::new(""),
            clock: Cell::new(1_893_456_000_000),
            timeout: Duration::from_secs(10),
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            driver: None,
        }),
    }
}
fn active(tmp: &tempfile::TempDir) -> Client {
    let service = client(tmp);
    let c = service.create("pending", &|| true).unwrap();
    service.bind(receipt(&service.identity, &c)).unwrap();
    service
}
pub(super) struct Fake {
    calls: Cell<u32>,
    fault: Cell<&'static str>,
    pub clock: Cell<i64>,
    pub timeout: Duration,
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    driver: Option<native::Driver>,
}
impl Fake {
    pub fn exchange(
        &self,
        _client: &Client,
        _store: &Store,
        frame: &[u8],
        _guard: &Guard<'_>,
    ) -> Result<Vec<u8>> {
        self.calls.set(self.calls.get() + 1);
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        if let Some(driver) = &self.driver {
            return driver.exchange(_client, _store, frame, _guard, self.fault.get());
        }
        if self.fault.get() == "spawn" {
            return Err(Error::Child);
        }
        _guard.before_send(_store)?;
        let req: Value = serde_json::from_slice(frame).unwrap();
        let mut reply = json!({"contract":req["contract"],"id":req["id"],"op":req["op"]});
        let fault = self.fault.get();
        if fault == "crash" {
            return Err(Error::Child);
        }
        if fault == "expiry" {
            self.clock.set(1_893_456_060_000)
        }
        if req["op"] == "create" {
            if fault == "denied" {
                reply["error"] = json!("denied");
            } else {
                reply["publicKey"] = json!(point());
            }
        } else {
            let mut data = B64.decode(req["message"].as_str().unwrap()).unwrap();
            if fault == "changed" {
                data.push(b' ')
            }
            if fault == "double" {
                data = Sha256::digest(&data).to_vec()
            }
            let sig: Signature = if fault == "foreign" {
                SigningKey::from_slice(&[2; 32]).unwrap().sign(&data)
            } else {
                key().sign(&data)
            };
            reply["signature"] = json!(B64.encode(sig.to_der()));
            match fault {
                "high" => reply["signature"] = json!(B64.encode(high_s(sig).to_der())),
                "raw" => reply["signature"] = json!(B64.encode(sig.to_bytes())),
                "der" => reply["signature"] = json!("AA"),
                "padded" => {
                    reply["signature"] = json!(format!("{}=", reply["signature"].as_str().unwrap()))
                }
                "mixed" => reply["error"] = json!("denied"),
                "id" => reply["id"] = json!("other"),
                "op" => reply["op"] = json!("create"),
                "version" => reply["contract"] = json!("confirmer-signer.v2"),
                "denied" | "cancelled" | "unknown" => {
                    reply.as_object_mut().unwrap().remove("signature");
                    reply["error"] = json!(fault)
                }
                _ => {}
            }
        }
        let mut line = signer::line(&reply)?;
        match fault {
            "extra" => line.extend_from_within(..),
            "partial" => {
                line.pop();
            }
            "duplicate" => {
                line.splice(1..1, br#""op":"sign","#.iter().copied());
            }
            _ => {}
        }
        Ok(line)
    }
}

fn confirm(s: &Client, decision: Decision, current: &dyn Fn() -> bool) -> Result<Proof> {
    let c = challenge();
    s.confirm(
        &pending(&s.identity, &c, &point(), &payload(ACT)),
        &serde_json::to_vec(&c).unwrap(),
        |d| {
            assert!(
                d.interface == "root"
                    && d.prompt == c.prompt
                    && d.effects == ["remove client"]
                    && d.expires == c.expires
            );
            Some(decision)
        },
        current,
    )
}

#[test]
fn independent_wrong_act_and_cross_purpose() {
    let tmp = scratch();
    let s = client(&tmp);
    let candidate = s.create("pending", &|| true).unwrap();
    let e: Enrollment = serde_json::from_value(payload(ENROLL)).unwrap();
    let proof = s
        .possess("pending", &serde_json::to_vec(&e).unwrap(), &e, &|| true)
        .unwrap();
    assert!(proof.canonical == bytes(ENROLL));
    assert!(confirm(&s, Decision::Approve, &|| true).is_err());
    s.bind(receipt(&s.identity, &candidate)).unwrap();
    let proof_a = confirm(&s, Decision::Approve, &|| true).unwrap();
    assert!(proof_a.canonical == bytes(ANSWER));
    let vk = *key().verifying_key();
    for (p, valid, others) in [
        (&proof, ENROLL, [ANSWER, REQUEST]),
        (&proof_a, ANSWER, [ENROLL, REQUEST]),
    ] {
        let sig =
            Signature::from_der(&B64.decode(p.fields["signature"].as_str().unwrap()).unwrap())
                .unwrap();
        assert!(vk.verify(bytes(valid), &sig).is_ok());
        for other in others {
            assert!(vk.verify(bytes(other), &sig).is_err())
        }
        let edits: &[(&str, &str)] = if valid == ENROLL {
            &[("root", "guest"), ("enroll-v1", "answer-v1")]
        } else {
            &[
                ("client\"", "client-b\""),
                ("display-a", "display-b"),
                ("00:01:00", "00:01:01"),
                ("1234", "4321"),
                ("approve", "deny"),
                ("key-a", "key-b"),
                ("answer-v1", "enroll-v1"),
            ]
        };
        for (a, b) in edits {
            assert!(vk.verify(bytes(&valid.replace(a, b)), &sig).is_err())
        }
    }
    let sig = Signature::from_der(
        &B64.decode(proof_a.fields["signature"].as_str().unwrap())
            .unwrap(),
    )
    .unwrap();
    for field in ["requester", "client", "challengeId"] {
        let mut v: Value = serde_json::from_str(ANSWER).unwrap();
        v[1][field] = json!("someone-else");
        assert!(vk.verify(&serde_json::to_vec(&v).unwrap(), &sig).is_err());
    }
    let hash_a = format!("{:x}", Sha256::digest(bytes(ACT)));
    for (a, b) in [
        ("target-a", "target-b"),
        ("grant-a", "grant-b"),
        ("first\",\"second", "second\",\"first"),
        (":\"installation\"", ":\"second-installation\""),
        ("root", "guest"),
        ("limited", "full"),
    ] {
        let hash_b = format!("{:x}", Sha256::digest(bytes(&ACT.replace(a, b))));
        let wrong = ANSWER.replace(&hash_a, &hash_b);
        assert!(vk.verify(bytes(&wrong), &sig).is_err());
    }
    let reordered = ACT.replace(
        r#""id":"change","revision":2"#,
        r#""revision":2,"id":"change""#,
    );
    assert!(reordered != ACT);
    let canonical = challenge::canonical(&("act-v1", payload(&reordered))).unwrap();
    assert!(canonical == bytes(ACT));
    assert!(
        vk.verify(
            bytes(&ANSWER.replace(&hash_a, &challenge::hash(&canonical))),
            &sig
        )
        .is_ok()
    );
    assert!(confirm(&s, Decision::Deny, &|| true).unwrap().fields["decision"] == "deny");
}

#[test]
fn enrollment_and_commit_require_the_original_candidate() {
    let tmp = scratch();
    let s = client(&tmp);
    let candidate = s.create("pending", &|| true).unwrap();
    for (field, value) in [
        ("controller", "another"),
        ("purpose", "request-v1"),
        ("subject", "other"),
        ("kind", "software"),
        ("publicKey", "different"),
        ("expires", "2030-01-01T00:00:00Z"),
        ("nonce", "short"),
    ] {
        let mut bad = payload(ENROLL);
        bad[field] = json!(value);
        let expected: Enrollment = serde_json::from_value(bad.clone()).unwrap();
        assert!(
            s.possess(
                "pending",
                &serde_json::to_vec(&bad).unwrap(),
                &expected,
                &|| true
            )
            .is_err()
        );
    }
    assert_eq!(s.fake.as_ref().unwrap().calls.get(), 1);
    let mut r = receipt(&s.identity, &candidate);
    r.class = "hardware-verified";
    assert_eq!(s.bind(r), Err(Error::Binding));
    s.bind(receipt(&s.identity, &candidate)).unwrap();
    assert_eq!(s.bind(receipt(&s.identity, &candidate)), Err(Error::Exists));
    // Model a crash after the intent but before the new ID was published.
    fs::remove_file(s.root.join(format!("active-{}", challenge::hash(b"key-a")))).unwrap();
    let restarted = client(&tmp);
    assert!(restarted.enrolled("key-a").is_err());
    assert!(restarted.pending("pending").is_err());
    let mut r = receipt(&s.identity, &candidate);
    r.key_id = "key-b";
    assert_eq!(restarted.bind(r), Err(Error::Exists));
    restarted.bind(receipt(&s.identity, &candidate)).unwrap();
    assert!(restarted.enrolled("key-a").unwrap() == candidate);
    assert_eq!(restarted.fake.as_ref().unwrap().calls.get(), 0);
}

#[test]
fn invalid_input_never_prompts() {
    let tmp = scratch();
    let s = active(&tmp);
    let fake = s.fake.as_ref().unwrap();
    let c = challenge();
    let raw = serde_json::to_vec(&c).unwrap();
    let key = point();
    let act = payload(ACT);
    let mut p = pending(&s.identity, &c, &key, &act);
    let check = |p: &Pending<'_>, data: &[u8]| {
        assert!(
            s.confirm(
                p,
                data,
                |_| panic!("invalid challenge reached display"),
                &|| true
            )
            .is_err()
        )
    };
    for data in [
        &b"{"[..],
        &[b'x'; 32769],
        bytes(ANSWER),
        &raw[..raw.len() - 1],
        br#"{"version":2}"#,
        br#"{"digest":"invalid"}"#,
    ] {
        check(&p, data)
    }
    let mut duplicate = raw.clone();
    duplicate.splice(1..1, br#""prompt":"other","#.iter().copied());
    check(&p, &duplicate);
    let mut changed = c.clone();
    changed.prompt = "other".into();
    check(&p, &serde_json::to_vec(&changed).unwrap());
    p.key_id = "key-b";
    check(&p, &raw);
    p.key_id = "key-a";
    p.public_key = "wrong";
    check(&p, &raw);
    p.public_key = &key;
    let other = Identity {
        interface: "guest".into(),
        ..identity()
    };
    p.identity = &other;
    check(&p, &raw);
    p.identity = &s.identity;
    let mut wrong = act.clone();
    wrong["targets"][0]["id"] = json!("target-b");
    p.resolved = Some(&wrong);
    check(&p, &raw);
    p.resolved = Some(&act);
    p.effects = &["different effect"];
    check(&p, &raw);
    p.effects = &["remove client"];
    fake.clock.set(1_893_456_060_000);
    check(&p, &raw);
    assert_eq!(fake.calls.get(), 1);
    assert!(matches!(
        s.console(ConsoleTransaction::Founding),
        Err(Error::Console)
    ));
}

#[test]
fn invalid_or_late_reply_is_discarded() {
    let tmp = scratch();
    let s = active(&tmp);
    let fake = s.fake.as_ref().unwrap();
    for (i, fault) in [
        "crash",
        "extra",
        "partial",
        "mixed",
        "duplicate",
        "id",
        "op",
        "version",
        "der",
        "raw",
        "padded",
        "double",
        "changed",
        "foreign",
        "unknown",
        "cancelled",
        "denied",
        "expiry",
    ]
    .iter()
    .enumerate()
    {
        fake.fault.set(fault);
        assert!(confirm(&s, Decision::Approve, &|| true).is_err(), "{fault}");
        assert_eq!(fake.calls.get(), 2 + i as u32);
    }
    fake.clock.set(1_893_456_000_000);
    fake.fault.set("");
    let start = fake.calls.get();
    assert!(matches!(
        confirm(&s, Decision::Approve, &|| fake.calls.get() == start),
        Err(Error::Changed)
    ));
    assert_eq!(fake.calls.get(), start + 1);
    assert!(matches!(
        confirm(&s, Decision::Approve, &|| false),
        Err(Error::Changed)
    ));
    let _held = Store::open(&s.root).unwrap();
    assert!(matches!(
        confirm(&s, Decision::Approve, &|| true),
        Err(Error::Busy)
    ));
    assert_eq!(fake.calls.get(), start + 1);
}

#[test]
fn creation_reports_pre_reservation_failures_and_keeps_sent_reservations() {
    let tmp = scratch();
    let s = client(&tmp);
    let fake = s.fake.as_ref().unwrap();
    let first = Cell::new(true);
    assert_eq!(
        s.create("retry", &|| first.replace(false)).err(),
        Some(Error::Changed)
    );
    assert_eq!(s.pending("retry").err(), Some(Error::Missing));
    fake.fault.set("spawn");
    assert_eq!(s.create("retry", &|| true).err(), Some(Error::Child));
    assert_eq!(s.pending("retry").err(), Some(Error::Missing));
    fake.fault.set("");
    s.create("retry", &|| true).unwrap();

    fake.fault.set("denied");
    assert_eq!(s.create("refused", &|| true).err(), Some(Error::Denied));
    fake.fault.set("");
    assert_eq!(s.create("refused", &|| true).err(), Some(Error::Exists));
}

#[test]
fn exclusive_custody_survives_restart_and_lost_replies() {
    let tmp = scratch();
    let s = active(&tmp);
    let c = s.create("unconfirmed", &|| true).unwrap();
    let restarted = client(&tmp);
    assert!(restarted.pending("unconfirmed").unwrap() == c);
    assert_eq!(
        restarted.create("unconfirmed", &|| true).err(),
        Some(Error::Exists)
    );
    assert_eq!(restarted.bind(receipt(&s.identity, &c)), Err(Error::Exists));
    let mut r = receipt(&s.identity, &c);
    r.key_id = "key-b";
    r.public_key = "different";
    assert_eq!(s.bind(r), Err(Error::Binding));
    assert!(restarted.enrolled("key-a").unwrap().0.pending == "pending");
    restarted.fake.as_ref().unwrap().fault.set("crash");
    assert_eq!(
        restarted.create("lost", &|| true).err(),
        Some(Error::Uncertain)
    );
    assert_eq!(s.pending("lost").err(), Some(Error::Uncertain));
    assert_eq!(s.create("lost", &|| true).err(), Some(Error::Exists));
    for entry in fs::read_dir(&s.root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            assert!(
                !path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with(".pending-")
            );
            assert_eq!(
                path.metadata().unwrap().permissions().mode() & 0o7777,
                0o600
            );
            assert!(!path.to_string_lossy().contains("unconfirmed"));
            if path
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("active-")
            {
                fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
                assert_eq!(s.enrolled("key-a").err(), Some(Error::Unsafe));
                fs::remove_file(&path).unwrap();
                symlink("slots", &path).unwrap();
                assert_eq!(s.enrolled("key-a").err(), Some(Error::Unsafe));
            }
        }
    }
    let link = s.root.join("alias");
    symlink(&s.root, &link).unwrap();
    assert_eq!(Store::open(&link).err(), Some(Error::UnsafeDirectory(link)));
    fs::set_permissions(&s.root, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        Store::open(&s.root).err(),
        Some(Error::UnsafeDirectory(s.root.clone()))
    );
}

#[test]
fn diagnostics_never_echo_protected_input() {
    for s in [
        "no-enclave",
        "no-session",
        "missing",
        "invalidated",
        "unsafe-store",
        "exists",
        "key-mismatch",
        "cancelled",
        "denied",
        "unavailable",
        "uncertain",
        "private-marker",
    ] {
        let r = json!({"contract":signer::CONTRACT,"op":"sign","id":"private-marker","error":s});
        let error = signer::reply(&signer::line(&r).unwrap(), &r, None).unwrap_err();
        let output = format!("{error:?} {error}");
        assert!(!output.contains("private-marker") && output.contains("IFC-071"));
    }
}

#[test]
fn high_s_verifies_only_the_original_act() {
    let tmp = scratch();
    let s = active(&tmp);
    s.fake.as_ref().unwrap().fault.set("high");
    let proof = confirm(&s, Decision::Approve, &|| true).unwrap();
    let sig = Signature::from_der(
        &B64.decode(proof.fields["signature"].as_str().unwrap())
            .unwrap(),
    )
    .unwrap();
    assert!(sig.normalize_s().is_some());
    let changed = ACT.replace("target-a", "target-b");
    let other = ANSWER.replace(
        &challenge::hash(bytes(ACT)),
        &challenge::hash(bytes(&changed)),
    );
    let vk = *key().verifying_key();
    vk.verify(bytes(ANSWER), &sig).unwrap();
    assert!(vk.verify(bytes(&other), &sig).is_err());
}

#[test]
fn minimum_os_is_checked_before_launch() {
    for version in ["", "?", "25.9.1", "15.7"] {
        assert_eq!(require_macos(version.as_bytes()), Err(Error::Platform));
    }
    require_macos(b"26.0").unwrap();
    require_macos(b"27.1").unwrap();
}

#[test]
fn review_uses_challenge_expiry_and_preserves_the_transport_budget() {
    let tmp = scratch();
    let mut s = active(&tmp);
    s.fake.as_mut().unwrap().timeout = Duration::from_millis(250);
    let fake = s.fake.as_ref().unwrap();
    let challenge = challenge();
    let raw = serde_json::to_vec(&challenge).unwrap();
    let (point, act) = (point(), payload(ACT));
    let p = pending(&s.identity, &challenge, &point, &act);
    s.confirm(
        &p,
        &raw,
        |_| {
            std::thread::sleep(Duration::from_millis(300));
            Some(Decision::Approve)
        },
        &|| true,
    )
    .unwrap();
    let calls = fake.calls.get();
    assert_eq!(
        s.confirm(&p, &raw, |_| None, &|| true).err(),
        Some(Error::Cancelled)
    );
    assert_eq!(
        s.confirm(
            &p,
            &raw,
            |_| {
                fake.clock.set(1_893_456_060_000);
                Some(Decision::Approve)
            },
            &|| true
        )
        .err(),
        Some(Error::Expired)
    );
    assert_eq!(fake.calls.get(), calls);
}

#[test]
fn ancestor_special_bits_never_override_write_checks() {
    let tmp = scratch();
    let dir = tmp.path().join("install");
    fs::create_dir(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    fs::rename(tmp.path().join("slots"), dir.join("slots")).unwrap();
    for (mode, safe) in [
        (0o1700, true),
        (0o2700, true),
        (0o1777, false),
        (0o720, false),
    ] {
        fs::set_permissions(tmp.path(), fs::Permissions::from_mode(mode)).unwrap();
        if safe {
            Store::open(&dir).unwrap();
        } else {
            let error = Store::open(&dir).err().unwrap();
            assert_eq!(error, Error::UnsafeDirectory(tmp.path().into()));
            assert!(error.to_string().contains(&format!("{:?}", tmp.path())));
        }
    }
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o1700)).unwrap();
    assert_eq!(Store::open(&dir).err(), Some(Error::UnsafeDirectory(dir)));
}

#[test]
fn failed_metadata_write_removes_its_unpublished_file() {
    use std::io::Write;
    let tmp = scratch();
    let store = Store::open(tmp.path()).unwrap();
    let before = fs::read_dir(tmp.path()).unwrap().count();
    let result = store.write_exclusive("test", |mut file| {
        file.write_all(b"partial").unwrap();
        Err(Error::Uncertain)
    });
    assert_eq!(result, Err(Error::Uncertain));
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), before);
    assert!(!tmp.path().join("test").exists());
}
