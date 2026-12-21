use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
use console::{ConsoleChallenge, ConsoleDisplay, ConsoleKind, ConsoleTransaction};
use custody::Directory;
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

#[cfg(all(feature = "attended", target_os = "macos", target_arch = "aarch64"))]
mod attended;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[path = "native_tests.rs"]
mod native;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[path = "release.rs"]
mod release;

const ACT: &str = include_str!("../../../../../conduitd/vectors/client/act.json");
const ANSWER: &str = include_str!("../../../../../conduitd/vectors/client/answer.json");
const ENROLL: &str = include_str!("../../../../../conduitd/vectors/client/enroll.json");
const REQUEST: &str = include_str!("../../../../../conduitd/vectors/client/request.json");

fn bytes(s: &str) -> &[u8] {
    s.trim_end().as_bytes()
}
fn payload(s: &str) -> Value {
    serde_json::from_str::<Value>(s).unwrap()[1].take()
}
fn key() -> SigningKey {
    SigningKey::from_slice(&Sha256::digest(b"conduit/client/test/confirmer")).unwrap()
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
        interface: "interface-0001".into(),
        client: "client".into(),
    }
}
fn challenge() -> Challenge {
    let data: Value = serde_json::from_str(include_str!(
        "../../../../../conduitd/vectors/client/confirmation.json"
    ))
    .unwrap();
    serde_json::from_value(data["challenge"]["result"]["challenge"].clone()).unwrap()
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

    // Only the new private tree participates in the test walk. On macOS
    // /tmp itself is a symlink.
    let parent = if cfg!(target_os = "macos") {
        "/private/tmp"
    } else {
        "/tmp"
    };
    let tmp = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(parent)
        .unwrap();
    for name in ["install", "install/bin", "install/slots"] {
        fs::DirBuilder::new()
            .mode(0o700)
            .create(tmp.path().join(name))
            .unwrap();
    }
    tmp
}

// The sandbox can report an unmapped root owner as the overflow UID.
// Use real directory modes and supply owners without needing privileged chown.
#[test]
fn home_ownership_in_a_user_namespace() {
    use std::os::unix::fs::MetadataExt;
    let tree = scratch();
    let home = tree.path().join("home");
    fs::create_dir(&home).unwrap();
    fs::set_permissions(&home, fs::Permissions::from_mode(0o755)).unwrap();
    let mode = fs::metadata(&home).unwrap().mode();
    let user = 1000;
    for overflow in [65534, 4242] {
        let check = |owner| {
            custody::check_directory(
                &home,
                owner,
                user,
                mode,
                Directory::Ancestor,
                Some(overflow),
            )
        };
        check(0).unwrap();
        check(user).unwrap();
        let refusal = check(overflow).unwrap_err();
        let message = refusal.to_string();
        assert!(message.contains(&overflow.to_string()), "{message}");
        for detail in [
            "user namespace",
            "owner is mapped",
            "owned by the current user",
        ] {
            assert!(message.contains(detail), "{message}");
        }
        assert_directory_refusal(refusal, &home, "overflow UID");
    }
    // With no overflow mapping the same number is an ordinary UID.
    custody::check_directory(&home, 65534, 65534, mode, Directory::Ancestor, None).unwrap();
}

#[test]
fn only_sticky_root_can_be_a_writable_ancestor() {
    use std::os::unix::fs::MetadataExt;
    let tree = scratch();
    let shared = tree.path().join("shared");
    fs::create_dir(&shared).unwrap();
    let user = 1000;
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o1777)).unwrap();
    let mode = fs::metadata(&shared).unwrap().mode();
    let check =
        |owner, user, mode, kind| custody::check_directory(&shared, owner, user, mode, kind, None);
    check(0, user, mode, Directory::Ancestor).unwrap();
    for (owner, reason) in [(user, "group or world writes"), (65534, "untrusted")] {
        assert_directory_refusal(
            check(owner, user, mode, Directory::Ancestor).unwrap_err(),
            &shared,
            reason,
        );
    }
    for mode in [0o775, 0o757, 0o2777] {
        assert_directory_refusal(
            check(0, user, mode, Directory::Ancestor).unwrap_err(),
            &shared,
            "group or world writes",
        );
    }
    assert_directory_refusal(
        check(0, user, 0o700, Directory::Private).unwrap_err(),
        &shared,
        "differs from the current user",
    );
    assert_directory_refusal(
        check(0, 0, mode, Directory::Private).unwrap_err(),
        &shared,
        "0700",
    );
    assert_directory_refusal(
        check(0, user, mode, Directory::Bin).unwrap_err(),
        &shared,
        "group or world writes",
    );
}

fn assert_directory_refusal(error: Error, path: &Path, reason: &str) {
    assert!(
        matches!(&error, Error::UnsafeDirectory { path: bad, .. } if bad == path),
        "{error}"
    );
    assert_path_refusal(error, path, reason);
}

fn assert_path_refusal(error: Error, path: &Path, reason: &str) {
    let message = error.to_string();
    assert!(message.contains("IFC-071"), "{message}");
    assert!(message.contains(&format!("{path:?}")), "{message}");
    assert!(message.contains(reason), "{message}");
    assert!(message.contains("No proof released"), "{message}");
}

#[test]
fn walk_refuses_indirection_at_the_offending_component() {
    let tmp = scratch();
    let base = tmp.path();
    let link = base.join("alias");
    symlink(base, &link).unwrap();
    let open = |path: &Path| Store::open_from(base, path).err().unwrap();
    assert_directory_refusal(open(&link.join("install")), &link, "Symlink");
    let parent = base.join("install/..");
    assert_directory_refusal(open(&parent.join("install")), &parent, "Parent traversal");
    let relative = Path::new("install");
    assert_directory_refusal(Store::open(relative).err().unwrap(), relative, "absolute");
}

#[test]
fn slots_are_private_and_bin_is_not_writable_by_others() {
    let tmp = scratch();
    let s = client(&tmp);
    let bin = s.root.join("bin");
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o777)).unwrap();
    let error = s.store().unwrap().executable().unwrap_err();
    assert_directory_refusal(error, &bin, "group or world writes");
    let slots = s.root.join("slots");
    fs::set_permissions(&slots, fs::Permissions::from_mode(0o755)).unwrap();
    assert_directory_refusal(s.store().err().unwrap(), &slots, "0700");
    fs::remove_dir(&slots).unwrap();
    symlink(&s.root, &slots).unwrap();
    assert_directory_refusal(s.store().err().unwrap(), &slots, "Symlink");
}

#[cfg(target_os = "macos")]
#[test]
fn production_walk_from_the_filesystem_root() {
    // /private/tmp is root-owned and sticky. /tmp is a symlink to it.
    let tree = scratch();
    let install = tree.path().join("install");
    Store::open(&install).unwrap();
    let alias = Path::new("/tmp").join(install.strip_prefix("/private/tmp").unwrap());
    assert_directory_refusal(
        Store::open(&alias).err().unwrap(),
        Path::new("/tmp"),
        "Symlink",
    );
    fs::set_permissions(tree.path(), fs::Permissions::from_mode(0o775)).unwrap();
    assert_directory_refusal(
        Store::open(&install).err().unwrap(),
        tree.path(),
        "group or world writes",
    );
    fs::set_permissions(tree.path(), fs::Permissions::from_mode(0o700)).unwrap();
    Store::open(&install).unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn search_only_ancestor_allows_a_private_installation() {
    let tmp = scratch();
    let parent = tmp.path().join("parent");
    fs::create_dir(&parent).unwrap();
    let install = parent.join("install");
    fs::rename(tmp.path().join("install"), &install).unwrap();
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o111)).unwrap();
    let result = Store::open_from(tmp.path(), &install);
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).unwrap();
    result.unwrap();
}

#[test]
fn signer_file_refusals_identify_the_opened_installation() {
    let tmp = scratch();
    let s = client(&tmp);
    let store = s.store().unwrap();
    let signer = s.root.join("bin/signer-mac");
    let refusal = || store.executable().unwrap_err();
    assert_path_refusal(refusal(), &signer, "Missing signer");
    symlink("absent", &signer).unwrap();
    assert_file_refusal(refusal(), &signer, "Symlink");
    fs::remove_file(&signer).unwrap();
    fs::write(&signer, b"synthetic fixture").unwrap();
    // A sandbox can silently clear setuid and setgid on chmod. Exercise each
    // bit independently and use the sticky bit for the filesystem round trip.
    for mode in [0o4700, 0o2700, 0o1700] {
        assert_file_refusal(
            custody::check_signer_mode(&signer, mode).unwrap_err(),
            &signer,
            "special bits",
        );
    }
    for (mode, reason) in [
        (0o600, "execute"),
        (0o720, "group or world writes"),
        (0o1700, "special bits"),
    ] {
        fs::set_permissions(&signer, fs::Permissions::from_mode(mode)).unwrap();
        assert_file_refusal(refusal(), &signer, reason);
    }
    fs::set_permissions(&signer, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(store.executable().unwrap().0, signer);
    fs::hard_link(&signer, s.root.join("alias")).unwrap();
    assert_file_refusal(refusal(), &signer, "hard link");
}

#[test]
fn overflow_user_cannot_validate_any_owner() {
    use std::os::unix::fs::MetadataExt;
    let tmp = scratch();
    for (path, kind) in [
        (tmp.path().to_owned(), Directory::Ancestor),
        (tmp.path().join("install"), Directory::Private),
    ] {
        let mode = fs::metadata(&path).unwrap().mode();
        for user in [65534, 4242] {
            let err =
                custody::check_directory(&path, user, 1000, mode, kind, Some(user)).unwrap_err();
            assert_directory_refusal(err, &path, "user namespace");
            for owner in [user, 0] {
                let err = custody::check_directory(&path, owner, user, mode, kind, Some(user))
                    .unwrap_err();
                assert!(err.to_string().contains("with its UID mapped"), "{err}");
                assert_directory_refusal(err, &path, "unmapped");
            }
        }
    }
}

fn assert_file_refusal(error: Error, path: &Path, reason: &str) {
    assert!(
        matches!(&error, Error::UnsafeFile { path: bad, .. } if bad == path),
        "{error}"
    );
    assert_path_refusal(error, path, reason);
}

fn client(tmp: &tempfile::TempDir) -> Client {
    Client {
        root: tmp.path().join("install"),
        identity: identity(),
        fake: Some(Fake {
            base: tmp.path().to_owned(),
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
    pub base: PathBuf,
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
    ) -> Result<Zeroizing<Vec<u8>>> {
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
                d.interface == "interface-0001"
                    && d.prompt == c.prompt
                    && !d.destroys_data
                    && d.required_key_class == RequiredKeyClass::Any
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
            &[("interface-0001", "guest"), ("enroll-v1", "answer-v1")]
        } else {
            &[
                ("client\"", "client-b\""),
                ("display-a", "display-b"),
                ("00:01:00", "00:01:01"),
                ("challenge-a", "challenge-b"),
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
    for field in [
        "requester",
        "client",
        "challengeId",
        "nonce",
        "actHash",
        "promptRef",
    ] {
        let mut v: Value = serde_json::from_str(ANSWER).unwrap();
        v[1][field] = json!("someone-else");
        assert!(vk.verify(&serde_json::to_vec(&v).unwrap(), &sig).is_err());
    }
    let hash_a = format!("{:x}", Sha256::digest(bytes(ACT)));
    for (a, b) in [
        ("target-a", "target-b"),
        ("grant-a", "grant-b"),
        ("Stop its requests", "Keep its requests"),
        (":\"installation\"", ":\"second-installation\""),
        ("interface-0001", "guest"),
        ("g1", "g2"),
    ] {
        let hash_b = format!("{:x}", Sha256::digest(bytes(&ACT.replace(a, b))));
        let wrong = ANSWER.replace(&hash_a, &hash_b);
        assert!(vk.verify(bytes(&wrong), &sig).is_err());
    }
    let reordered = ACT.replace(
        r#""id":"grant-a","revision":"g1""#,
        r#""revision":"g1","id":"grant-a""#,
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
    let mut wrong = act.clone();
    wrong["effects"] = json!(["different effect"]);
    p.resolved = Some(&wrong);
    check(&p, &raw);
    p.resolved = Some(&act);
    fake.clock.set(1_893_456_060_000);
    check(&p, &raw);
    assert_eq!(fake.calls.get(), 1);
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
const CONSOLE_CASES: [(ConsoleKind, &str); 3] = [
    (
        ConsoleKind::Founding,
        include_str!("../../../../vectors/client/console-founding.json"),
    ),
    (
        ConsoleKind::Recovery,
        include_str!("../../../../vectors/client/console-recovery.json"),
    ),
    (
        ConsoleKind::RecoveryAdmission,
        include_str!("../../../../vectors/client/console-recovery-admission.json"),
    ),
];

#[test]
fn signer_message_requires_a_known_purpose_and_object() {
    for (purpose, payload) in [("request-v1", json!({})), ("console-v1", json!([]))] {
        assert_eq!(
            Message::new(purpose, payload, 0).err(),
            Some(Error::Challenge)
        );
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn console_refuses_invalid_terms_even_when_the_digest_matches() {
    use ConsoleKind::*;
    let rows: Value =
        serde_json::from_str(include_str!("../../../../vectors/client/console.json")).unwrap();
    for ((kind, signed), row) in CONSOLE_CASES.into_iter().zip(rows.as_array().unwrap()) {
        let tmp = scratch();
        let mut s = client(&tmp);
        s.identity.controller = "installation-console".into();
        s.identity.interface = "id-5".into();
        let payload = payload(signed);
        let c = ConsoleChallenge {
            transaction: kind,
            transaction_id: payload["transactionId"].as_str().unwrap(),
            epoch: 1,
            key_id: payload["keyId"].as_str().unwrap(),
            nonce: payload["nonce"].as_str().unwrap(),
            expires: payload["expires"].as_str().unwrap(),
        };
        let key = s.create(c.transaction_id, &|| true).unwrap();
        let mut terms = row["terms"].clone();
        if kind != RecoveryAdmission {
            terms["enrollment"]["publicKey"] = json!(key.public_key());
        }
        // Change one guard's input at a time. Rebuild the wire message even
        // for invalid terms, so byte inequality cannot mask a missing guard.
        let review = |challenge: ConsoleChallenge<'_>, terms: &Value, accept: bool| {
            let mut wire = payload.clone();
            wire["epoch"] = json!(challenge.epoch);
            wire["keyId"] = json!(challenge.key_id);
            wire["publicKey"] = json!(key.public_key());
            wire["termsHash"] = json!(challenge::hash(&challenge::canonical(terms).unwrap()));
            s.console(ConsoleTransaction {
                challenge,
                terms,
                signing_bytes: &challenge::canonical(&("console-v1", wire)).unwrap(),
                show: &mut |_| {
                    assert!(accept, "unexpected display for {}", row["name"]);
                    true
                },
                current: &|| true,
            })
        };
        review(c, &terms, true).unwrap();
        // RFC 8785 would round this integer, so the shown terms would differ.
        let mut lossy = terms.clone();
        lossy["lossy"] = json!(9_007_199_254_740_993_u64);
        assert_eq!(review(c, &lossy, false).err(), Some(Error::Console));
        let refuse = |path: &str, value: Value| {
            let mut changed = terms.clone();
            *changed.pointer_mut(path).unwrap() = value;
            assert_eq!(
                review(c, &changed, false).err(),
                Some(Error::Console),
                "{path}"
            );
        };
        if kind != RecoveryAdmission {
            for path in [
                "/enrollment/interface",
                "/enrollment/keyId",
                "/enrollment/publicKey",
                "/enrollment/class",
                "/enrollment/kind",
            ] {
                refuse(path, json!("other"));
            }
            refuse("/generation", json!(""));
        }
        if kind != Founding {
            refuse("/transactionId", json!("other"));
        }
        if kind != Recovery {
            refuse("/admission/interface", json!("other"));
            refuse("/admission/clientId", json!(""));
            refuse("/admission/deviceKind", json!("other"));
            refuse("/admission/publicKey", json!("invalid"));
            let mut shared = terms.clone();
            shared["admission"]["publicKey"] = json!(key.public_key());
            let error = review(c, &shared, false).err().unwrap();
            let detail = error.to_string();
            assert!(detail.contains("IFC-062"), "{detail}");
            assert!(detail.contains("client request key") && detail.contains("confirmer key"));
            assert!(!detail.contains(key.public_key()));
            assert_eq!(error, Error::SharedRequestKey);
        }
        match kind {
            Founding => {
                refuse("/objects", Value::Null);
                refuse("/grants", Value::Null);
            }
            Recovery => {
                refuse("/freezeClients/0", json!(9_007_199_254_740_993_u64));
                refuse("/freezeClients", Value::Null);
                refuse("/revokeKeys", Value::Null);
                refuse("/reason", json!("other"));
                refuse("/invalidateApprovals", json!(false));
                let mut mixed = terms.clone();
                mixed["admission"] = rows[2]["terms"]["admission"].clone();
                assert_eq!(review(c, &mixed, false).err(), Some(Error::Console));
            }
            RecoveryAdmission => {
                let mut mixed = terms.clone();
                mixed["enrollment"] = rows[1]["terms"]["enrollment"].clone();
                assert_eq!(review(c, &mixed, false).err(), Some(Error::Console));
                assert_eq!(
                    review(ConsoleChallenge { key_id: "", ..c }, &terms, false).err(),
                    Some(Error::Console)
                );
            }
        }
        for epoch in [0, 9_007_199_254_740_992] {
            assert_eq!(
                review(ConsoleChallenge { epoch, ..c }, &terms, false).err(),
                Some(Error::Console)
            );
        }
        assert_eq!(s.fake.as_ref().unwrap().calls.get(), 2);
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn console_binds_the_provisional_key_and_review_before_signing() {
    let tmp = scratch();
    let mut s = client(&tmp);
    s.identity.controller = "installation-console".into();
    s.identity.interface = "id-5".into();
    let c = ConsoleChallenge {
        transaction: ConsoleKind::Recovery,
        transaction_id: "transaction-recovery",
        epoch: 1,
        key_id: "key-recovery",
        nonce: "1ano80jCnHATePetrLpYj4zUV7ExeZ1cra19Mjfu_Zk",
        expires: "2030-01-01T00:01:00Z",
    };
    let key = s.create(c.transaction_id, &|| true).unwrap();
    let fake = s.fake.as_ref().unwrap();
    let mut rows: Value =
        serde_json::from_str(include_str!("../../../../vectors/client/console.json")).unwrap();
    let mut terms = rows[1]["terms"].take();
    terms["enrollment"]["publicKey"] = json!(key.public_key());
    let mut wire: Value = serde_json::from_str(include_str!(
        "../../../../vectors/client/console-recovery.json"
    ))
    .unwrap();
    wire[1]["publicKey"] = json!(key.public_key());
    wire[1]["termsHash"] = json!(challenge::hash(&challenge::canonical(&terms).unwrap()));
    let raw = challenge::canonical(&wire).unwrap();
    let invalid = |challenge, terms: &Value, signing_bytes: &[u8]| {
        s.console(ConsoleTransaction {
            challenge,
            terms,
            signing_bytes,
            show: &mut |_| panic!("unexpected console display"),
            current: &|| true,
        })
        .err()
        .unwrap()
    };
    for field in wire[1].as_object().unwrap().keys() {
        let mut changed = wire.clone();
        changed[1][field] = json!("other");
        assert_eq!(
            invalid(c, &terms, &challenge::canonical(&changed).unwrap()),
            Error::Console
        );
    }
    for purpose in ["enroll-v1", "request-v1", "act-v1", "answer-v1"] {
        let changed = challenge::canonical(&(purpose, &wire[1])).unwrap();
        assert_eq!(invalid(c, &terms, &changed), Error::Console);
    }
    // Deliberately keep the old digest for this valid change of terms.
    let mut changed = terms.clone();
    changed["freezeClients"] = json!([]);
    assert_eq!(invalid(c, &changed, &raw), Error::Console);
    assert_eq!(
        invalid(
            ConsoleChallenge {
                transaction_id: "",
                ..c
            },
            &terms,
            &raw
        ),
        Error::Console
    );
    assert_eq!(
        invalid(
            ConsoleChallenge {
                transaction_id: "unrelated",
                ..c
            },
            &terms,
            &raw
        ),
        Error::Missing
    );
    let review = |show: &mut dyn FnMut(ConsoleDisplay<'_>) -> bool, current: &dyn Fn() -> bool| {
        s.console(ConsoleTransaction {
            challenge: c,
            terms: &terms,
            signing_bytes: &raw,
            show,
            current,
        })
    };
    assert_eq!(
        review(&mut |_| false, &|| true).err(),
        Some(Error::Cancelled)
    );
    let live = Cell::new(true);
    assert_eq!(
        review(
            &mut |_| {
                live.set(false);
                true
            },
            &|| live.get()
        )
        .err(),
        Some(Error::Changed)
    );
    assert_eq!(fake.calls.get(), 1);
    // Seven status checks: before the store, after the message, after the
    // display, at the exchange's start, before sending, after the reply and
    // before release. Failing any one stops the review with no proof.
    for (fail, displayed, sent) in [
        (1, false, 0),
        (2, false, 0),
        (3, true, 0),
        (4, true, 0),
        (5, true, 1),
        (6, true, 1),
        (7, true, 1),
        (8, true, 1),
    ] {
        let (checks, shown, calls) = (Cell::new(0), Cell::new(false), fake.calls.get());
        let result = review(
            &mut |_| {
                shown.set(true);
                true
            },
            &|| {
                checks.set(checks.get() + 1);
                checks.get() != fail
            },
        );
        assert_eq!(result.is_ok(), fail == 8, "check {fail}");
        if fail < 8 {
            assert_eq!(result.err(), Some(Error::Changed), "check {fail}");
        }
        assert_eq!(checks.get(), fail.min(7), "check {fail}");
        assert_eq!((shown.get(), fake.calls.get() - calls), (displayed, sent));
    }
    let proof = review(&mut |_| true, &|| true).unwrap();
    assert_eq!(proof.canonical, raw);
    assert!(s.pending(c.transaction_id).unwrap() == key);
    for (fault, error) in [
        ("foreign", Error::Reply),
        ("changed", Error::Reply),
        ("cancelled", Error::Cancelled),
        ("expiry", Error::Expired),
    ] {
        fake.fault.set(fault);
        assert_eq!(review(&mut |_| true, &|| true).err(), Some(error));
    }
    assert_eq!(invalid(c, &terms, &raw), Error::Expired);
    fake.clock.set(1_893_456_000_000);
    let calls = fake.calls.get();
    let candidate = s.root.join(format!(
        "candidate-{}",
        challenge::hash(c.transaction_id.as_bytes())
    ));
    assert_eq!(
        review(
            &mut |_| {
                fs::rename(&candidate, s.root.join("withdrawn")).unwrap();
                true
            },
            &|| true
        )
        .err(),
        Some(Error::Uncertain)
    );
    assert_eq!(fake.calls.get(), calls);

    fs::rename(s.root.join("withdrawn"), &candidate).unwrap();
    fake.fault.set("");
    // The fake increments calls before its before_send check. Withdraw on
    // the next status check, after the successful synthetic reply.
    let during_exchange = Cell::new(false);
    let current = || {
        if fake.calls.get() > calls && during_exchange.replace(true) && candidate.exists() {
            fs::rename(&candidate, s.root.join("withdrawn")).unwrap();
        }
        true
    };
    assert_eq!(
        review(&mut |_| true, &current).err(),
        Some(Error::Uncertain)
    );
    assert_eq!(fake.calls.get(), calls + 1);
    assert!(!candidate.exists());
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
    let _held = s.store().unwrap();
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
fn metadata_refusals_name_the_file_without_echoing_its_contents() {
    let tmp = scratch();
    let s = active(&tmp);
    let path = s.root.join(format!("active-{}", challenge::hash(b"key-a")));
    fs::write(&path, br#"{"protected-marker":true}"#).unwrap();
    let error = s.enrolled("key-a").err().unwrap();
    assert!(!format!("{error:?} {error}").contains("protected-marker"));
    assert_file_refusal(error, &path, "Invalid metadata format");
    fs::write(&path, [0; 16385]).unwrap();
    assert_file_refusal(s.enrolled("key-a").err().unwrap(), &path, "16 KiB");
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
                assert_file_refusal(s.enrolled("key-a").err().unwrap(), &path, "0600");
                fs::remove_file(&path).unwrap();
                symlink("slots", &path).unwrap();
                assert_file_refusal(s.enrolled("key-a").err().unwrap(), &path, "Symlink");
            }
        }
    }
    let link = s.root.join("alias");
    symlink(&s.root, &link).unwrap();
    assert_directory_refusal(
        Store::open_from(tmp.path(), &link).err().unwrap(),
        &link,
        "Symlink",
    );
    fs::set_permissions(&s.root, fs::Permissions::from_mode(0o755)).unwrap();
    assert_directory_refusal(s.store().err().unwrap(), &s.root, "0700");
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
    let home = tmp.path().join("home");
    fs::create_dir(&home).unwrap();
    let dir = home.join("install");
    fs::rename(tmp.path().join("install"), &dir).unwrap();
    for (mode, safe) in [
        (0o755, true),
        (0o1700, true),
        (0o2700, true),
        (0o1777, rustix::process::geteuid().is_root()),
        (0o720, false),
        (0o702, false),
        (0o2770, false),
    ] {
        fs::set_permissions(&home, fs::Permissions::from_mode(mode)).unwrap();
        let result = Store::open_from(tmp.path(), &dir);
        if safe {
            result.unwrap();
        } else {
            assert_directory_refusal(result.err().unwrap(), &home, "group or world writes");
        }
    }
    fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o1700)).unwrap();
    assert_directory_refusal(
        Store::open_from(tmp.path(), &dir).err().unwrap(),
        &dir,
        "0700",
    );
}

#[test]
fn failed_metadata_write_removes_its_unpublished_file() {
    use std::io::Write;
    let tmp = scratch();
    let s = client(&tmp);
    let store = s.store().unwrap();
    let before = fs::read_dir(&s.root).unwrap().count();
    let result = Store::write_exclusive(&store.root, &s.root, "test", |mut file| {
        file.write_all(b"partial").unwrap();
        Err(Error::Uncertain)
    });
    assert_eq!(result, Err(Error::Uncertain));
    assert_eq!(fs::read_dir(&s.root).unwrap().count(), before);
    assert!(!s.root.join("test").exists());
}

#[test]
fn both_resolved_terms_are_mandatory_and_displayed() {
    let mut v = payload(ANSWER);
    for f in ["decision", "keyId", "client"] {
        v.as_object_mut().unwrap().remove(f);
    }
    v["prompt"] = json!("Review the entire change");
    v["destroysData"] = json!(true);
    v["requiredKeyClass"] = json!("hardware");
    let c: Challenge = serde_json::from_value(v.clone()).unwrap();
    let who = identity();
    let mut p = pending(&who, &c, "", &Value::Null);
    p.resolved = None;
    p.check(&serde_json::to_vec(&v).unwrap(), &who).unwrap();
    let shown = p.display();
    assert!(shown.destroys_data && shown.required_key_class == RequiredKeyClass::Hardware);
    for (field, other) in [
        ("requiredKeyClass", json!("any")),
        ("destroysData", json!(false)),
        ("promptRef", json!("other")),
    ] {
        let mut different = v.clone();
        different[field] = other;
        assert!(
            p.check(&serde_json::to_vec(&different).unwrap(), &who)
                .is_err()
        );
    }
    for field in ["destroysData", "requiredKeyClass"] {
        let mut missing = v.clone();
        missing.as_object_mut().unwrap().remove(field);
        assert!(serde_json::from_value::<Challenge>(missing).is_err());
    }
}

pub(crate) fn test_signer(
    client_id: &str,
    interface: &str,
    enrolled: bool,
) -> (tempfile::TempDir, Client) {
    let dir = scratch();
    let mut signer = client(&dir);
    signer.identity.client = client_id.into();
    signer.identity.interface = interface.into();
    let candidate = signer.create("pending", &|| true).unwrap();
    if enrolled {
        signer.bind(receipt(&signer.identity, &candidate)).unwrap();
    }
    (dir, signer)
}
