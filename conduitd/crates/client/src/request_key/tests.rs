use super::*;
use p256::ecdsa::{SigningKey, signature::Signer};
use serde_json::Value;
use std::cell::Cell;

const NOW: i64 = 1_893_456_000_000;
const EXPIRES: i64 = NOW + 60_000;

#[derive(Clone, Copy, Default)]
enum Fault {
    #[default]
    None,
    Denied,
    Missing,
    Unprotected,
    Substituted,
    OtherProgram,
    BadSignature,
    PermissionChanged,
    ApproveRebuild,
    NullList,
    EmptyList,
    NoSigningList,
    ExtraUnrestricted,
    ReplacedAfterSign,
}

#[derive(Default)]
pub(super) struct Fake {
    tag: Cell<Option<[u8; 32]>>,
    created: Cell<u32>,
    opened: Cell<u32>,
    signed: Cell<u32>,
    approvals: Cell<u32>,
    fault: Cell<Fault>,
}
impl Fake {
    fn key(&self) -> SigningKey {
        if matches!(self.fault.get(), Fault::Substituted) {
            return SigningKey::from_slice(&[8; 32]).unwrap();
        }
        SigningKey::from_slice(&Sha256::digest(b"conduit/client/test/request")).unwrap()
    }
    fn material(&self) -> Material {
        let program = if matches!(self.fault.get(), Fault::OtherProgram) {
            [2; 32]
        } else {
            [1; 32]
        };
        Material {
            public: self
                .key()
                .verifying_key()
                .to_encoded_point(false)
                .as_bytes()
                .to_vec(),
            creation_entry: program,
        }
    }
}
impl Store for Fake {
    type Key = SigningKey;
    fn generate(&self, tag: &[u8]) -> Result<Material> {
        if self.tag.get().is_some() {
            return Err(Unavailable::Exists);
        }
        self.created.set(self.created.get() + 1);
        self.tag.set(Some(tag.try_into().unwrap()));
        Ok(self.material())
    }
    fn open(&self, tag: &[u8]) -> Result<SigningKey> {
        self.opened.set(self.opened.get() + 1);
        if self.tag.get().as_ref().map(|t| t.as_slice()) != Some(tag)
            || matches!(self.fault.get(), Fault::Missing)
        {
            return Err(Unavailable::Missing);
        }
        Ok(self.key())
    }
    fn inspect(&self, _: &SigningKey) -> Result<Inspection> {
        if matches!(self.fault.get(), Fault::Unprotected)
            || (matches!(self.fault.get(), Fault::PermissionChanged) && self.signed.get() != 0)
        {
            return Err(Unavailable::Protection);
        }
        let m = self.material();
        let entry = m.creation_entry;
        let signing_lists = match self.fault.get() {
            Fault::NoSigningList => vec![],
            Fault::NullList => vec![None],
            Fault::EmptyList => vec![Some(vec![])],
            Fault::ExtraUnrestricted => vec![Some(vec![entry]), None],
            Fault::ReplacedAfterSign if self.signed.get() > 0 => vec![Some(vec![[3; 32]])],
            _ if self.approvals.get() == 1 => vec![Some(vec![[3; 32], entry])],
            _ => vec![Some(vec![entry])],
        };
        Ok(Inspection {
            public: m.public,
            signing_lists,
        })
    }
    fn sign(&self, key: &SigningKey, message: &[u8]) -> Result<Vec<u8>> {
        self.signed.set(self.signed.get() + 1);
        match self.fault.get() {
            Fault::ApproveRebuild if self.approvals.get() == 0 => self.approvals.set(1),
            Fault::Denied => return Err(Unavailable::Denied),
            Fault::BadSignature => return Ok(vec![0; 64]),
            _ => {}
        }
        let sig: Signature = key.sign(message);
        Ok(sig.to_der().as_bytes().to_vec())
    }
}

fn selection() -> Selection {
    Selection {
        controller: "installation".into(),
        client: "client".into(),
        interface: "interface-0001".into(),
        reference: "test-client".into(),
    }
}
fn headers() -> BTreeMap<String, String> {
    BTreeMap::from([
        ("conduit-client".into(), B64.encode(br#""client""#)),
        (
            "conduit-interface".into(),
            B64.encode(br#""interface-0001""#),
        ),
        ("conduit-route".into(), B64.encode(br#""management""#)),
    ])
}
fn request(headers: &BTreeMap<String, String>) -> Request<'_> {
    Request {
        controller: "installation",
        client: "client",
        interface: "interface-0001",
        expires: "2030-01-01T00:01:00Z",
        nonce: "12345678901234567890123456789012",
        method: "POST",
        path: "/operations/list-clients.v1",
        headers,
        body: br#"{"interface":"root"}"#,
    }
}

#[test]
fn request_proof_is_exact_and_separate() {
    let fake = Fake::default();
    let credential = selection().provision(&fake).unwrap();
    assert_eq!(credential.key_class(), "software");
    let saved = serde_json::to_vec(&credential).unwrap();
    let reopened: Credential = serde_json::from_slice(&saved).unwrap();
    let service = Local::new(&reopened, &|| true);
    let (header, reference) = service
        .prove(request(&headers()), &fake, || NOW)
        .unwrap()
        .into_header();
    assert_eq!(reference, "test-client");
    assert_eq!(
        (fake.created.get(), fake.opened.get(), fake.signed.get()),
        (1, 2, 1)
    );
    let encoded = header.strip_prefix("Conduit ").unwrap();
    let proof: Value = serde_json::from_slice(&B64.decode(encoded).unwrap()).unwrap();
    assert!(encoded == B64.encode(serde_json::to_vec(&proof).unwrap()));
    let mut names: Vec<_> = proof
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "client",
            "controller",
            "expires",
            "interface",
            "nonce",
            "signature"
        ]
    );
    let sig =
        Signature::from_der(&B64.decode(proof["signature"].as_str().unwrap()).unwrap()).unwrap();
    let v = VerifyingKey::from_sec1_bytes(&B64.decode(credential.public_key()).unwrap()).unwrap();
    let exact = include_str!("../../../../../conduitd/vectors/client/request.json").trim_end();
    assert!(v.verify(exact.as_bytes(), &sig).is_ok());
    for (from, to) in [
        ("e8257b5e", "54136fa3"),
        ("list-clients", "admit-client"),
        ("Im1hbmFnZW1lbnQi", "InJvdXRlIg"),
        ("request-v1", "answer-v1"),
        ("request-v1", "enroll-v1"),
        ("installation", "different"),
        ("1234", "4321"),
        ("POST", "GET"),
    ] {
        assert!(v.verify(exact.replace(from, to).as_bytes(), &sig).is_err());
    }
}

#[test]
fn missing_peer_protection_or_provider_never_authenticates() {
    let fake = Fake::default();
    let credential = selection().provision(&fake).unwrap();
    let h = headers();
    let local = Local::new(&credential, &|| true);
    // Unit-test builds cannot even link this interface to a real Keychain.
    assert_eq!(selection().create().err(), Some(Unavailable::Platform));
    assert_eq!(
        local.prove(request(&h), &Platform, || NOW).err(),
        Some(Unavailable::Platform)
    );
    assert_eq!(
        Local::new(&credential, &|| false)
            .prove(request(&h), &fake, || NOW)
            .err(),
        Some(Unavailable::Peer)
    );
    assert_eq!(
        local.prove(request(&h), &fake, || EXPIRES).err(),
        Some(Unavailable::Expired)
    );
    assert_eq!(fake.opened.get(), 1);
    for (fault, error) in [
        (Fault::Missing, Unavailable::Missing),
        (Fault::Unprotected, Unavailable::Protection),
        (Fault::Substituted, Unavailable::Protection),
        (Fault::OtherProgram, Unavailable::Protection),
        (Fault::NullList, Unavailable::Protection),
        (Fault::EmptyList, Unavailable::Protection),
        (Fault::NoSigningList, Unavailable::Protection),
        (Fault::ExtraUnrestricted, Unavailable::Protection),
    ] {
        fake.fault.set(fault);
        assert_eq!(local.prove(request(&h), &fake, || NOW).err(), Some(error));
    }
    assert_eq!(fake.signed.get(), 0);
    assert_eq!(fake.created.get(), 1);
}

#[test]
fn no_request_after_denial_handoff_or_protection_change() {
    let h = headers();
    for (fault, error) in [
        (Fault::Denied, Unavailable::Denied),
        (Fault::PermissionChanged, Unavailable::Protection),
        (Fault::ReplacedAfterSign, Unavailable::Protection),
        (Fault::BadSignature, Unavailable::Signature),
        (Fault::None, Unavailable::Peer),
        (Fault::None, Unavailable::Expired),
    ] {
        let fake = Fake::default();
        let credential = selection().provision(&fake).unwrap();
        fake.fault.set(fault);
        let current = || error != Unavailable::Peer || fake.signed.get() == 0;
        let now = || {
            if error == Unavailable::Expired && fake.signed.get() > 0 {
                EXPIRES
            } else {
                NOW
            }
        };
        let refused = Local::new(&credential, &current)
            .prove(request(&h), &fake, now)
            .err();
        assert_eq!(refused, Some(error));
        assert_eq!(fake.signed.get(), 1);
        let text = format!("{error} {error:?}");
        assert!(
            text.contains("IFC-061") && !text.contains("12345678") && !text.contains("test-client")
        );
    }
}

#[test]
fn cannot_rebind_recreate_or_silently_repair() {
    let fake = Fake::default();
    fake.fault.set(Fault::Missing);
    assert_eq!(
        selection().provision(&fake).err(),
        Some(Unavailable::Uncertain)
    );
    assert_eq!(
        selection().provision(&fake).err(),
        Some(Unavailable::Exists)
    );
    assert_eq!(fake.created.get(), 1);
    let fake = Fake::default();
    let mut c = selection().provision(&fake).unwrap();
    let h = headers();
    c.selection.reference = "switched".into();
    assert_eq!(
        Local::new(&c, &|| true)
            .prove(request(&h), &fake, || NOW)
            .err(),
        Some(Unavailable::Missing)
    );
    c.selection.reference.clear();
    assert_eq!(
        Local::new(&c, &|| true)
            .prove(request(&h), &fake, || NOW)
            .err(),
        Some(Unavailable::Binding)
    );
    c.selection = selection();
    let mut altered = serde_json::to_value(&c).unwrap();
    altered["keyClass"] = json!("hardware-claimed");
    assert!(serde_json::from_value::<Credential>(altered).is_err());
    assert_eq!(fake.signed.get(), 0);
}

#[test]
fn require_positive_protection_evidence() {
    assert!(require_software_key(Some(false), Some(true), false).is_ok());
    for (extractable, can_sign, token) in [
        (None, Some(true), false),
        (Some(true), Some(true), false),
        (Some(false), None, false),
        (Some(false), Some(false), false),
        (Some(false), Some(true), true),
    ] {
        assert_eq!(
            require_software_key(extractable, can_sign, token),
            Err(Unavailable::Protection)
        );
    }
}

#[test]
fn reject_foreign_or_malformed_request_before_key_lookup() {
    let fake = Fake::default();
    let c = selection().provision(&fake).unwrap();
    let local = Local::new(&c, &|| true);
    let h = headers();
    for r in [
        Request {
            client: "other",
            ..request(&h)
        },
        Request {
            controller: "other",
            ..request(&h)
        },
        Request {
            interface: "other",
            ..request(&h)
        },
        Request {
            expires: "not-a-time",
            ..request(&h)
        },
        Request {
            method: "GET",
            ..request(&h)
        },
        Request {
            nonce: "",
            ..request(&h)
        },
        Request {
            path: "/client/../other",
            ..request(&h)
        },
    ] {
        assert_eq!(
            local.prove(r, &fake, || NOW).err(),
            Some(Unavailable::Binding)
        );
    }
    for (name, value) in [
        ("conduit-client", "wrong"),
        ("conduit-interface", "wrong"),
        ("Conduit-Route", "bad"),
        ("conduit-challenge-id", "missing-token"),
        ("conduit-route", "bad\r\nvalue"),
        ("conduit-caller", "injected"),
    ] {
        let mut changed = h.clone();
        changed.insert(name.into(), value.into());
        assert_eq!(
            local.prove(request(&changed), &fake, || NOW).err(),
            Some(Unavailable::Binding)
        );
    }
    assert_eq!(fake.opened.get(), 1);
    assert_eq!(fake.signed.get(), 0);
}

#[test]
fn persistent_consent_survives_reopen_without_authorizing_stale_peers() {
    let fake = Fake::default();
    let unexpected = Fake::default();
    unexpected.approvals.set(1);
    assert_eq!(
        selection().provision(&unexpected).err(),
        Some(Unavailable::Uncertain)
    );
    let saved = serde_json::to_vec(&selection().provision(&fake).unwrap()).unwrap();
    let h = headers();
    let prove = |live| {
        let c = serde_json::from_slice(&saved).unwrap();
        Local::new(&c, &|| live).prove(request(&h), &fake, || NOW)
    };
    fake.fault.set(Fault::ApproveRebuild);
    prove(true).unwrap();
    prove(true).unwrap();
    assert_eq!(fake.approvals.get(), 1);
    assert_eq!(prove(false).err(), Some(Unavailable::Peer));
    assert_eq!(fake.signed.get(), 2);
    fake.fault.set(Fault::Denied);
    assert_eq!(prove(true).err(), Some(Unavailable::Denied));
    assert_eq!(fake.created.get(), 1);
    // Security may also replace an entry in place or keep both builds at
    // the same path. Neither arrangement authorizes the calling code here.
    let c: Credential = serde_json::from_slice(&saved).unwrap();
    for list in [vec![c.creation_entry], vec![c.creation_entry; 2]] {
        c.check(Inspection {
            public: fake.material().public,
            signing_lists: vec![Some(list)],
        })
        .unwrap();
    }
}

#[test]
fn interaction_unavailable_is_distinct_from_denied() {
    assert_eq!(signing_failure(-25308), Unavailable::NoSession);
    assert_eq!(signing_failure(-128), Unavailable::Denied);
    assert_eq!(signing_failure(-25293), Unavailable::Denied);
    assert_eq!(signing_failure(-1), Unavailable::Protection);
}

#[test]
fn correlation_is_part_of_the_signed_request() {
    let fake = Fake::default();
    let credential = selection().provision(&fake).unwrap();
    let mut h = headers();
    h.insert("conduit-correlation".into(), B64.encode(br#""saved""#));
    let proof = Local::new(&credential, &|| true)
        .prove(request(&h), &fake, || NOW)
        .unwrap();
    let envelope: Value = serde_json::from_slice(&B64.decode(&proof.value[8..]).unwrap()).unwrap();
    let signature =
        Signature::from_der(&B64.decode(envelope["signature"].as_str().unwrap()).unwrap()).unwrap();
    let mut signed: Value = serde_json::from_str(include_str!(
        "../../../../../conduitd/vectors/client/request.json"
    ))
    .unwrap();
    let verify = |v: &Value| {
        fake.key()
            .verifying_key()
            .verify(&canonical(v).unwrap(), &signature)
    };
    assert!(verify(&signed).is_err());
    signed[1]["headers"] = json!(h);
    assert!(verify(&signed).is_ok());
}

pub(crate) fn synthetic() -> Credential {
    synthetic_for("client", "root")
}
pub(crate) fn synthetic_for(client: &str, interface: &str) -> Credential {
    Selection {
        client: client.into(),
        interface: interface.into(),
        ..selection()
    }
    .provision(&Fake::default())
    .unwrap()
}
pub(crate) fn authenticate(
    credential: &Credential,
    current: &dyn Fn() -> bool,
    r: Request<'_>,
) -> Result<Authorization> {
    let store = Fake::default();
    store.tag.set(Some(credential.selection().tag()?));
    Local::new(credential, current).prove(r, &store, || Utc::now().timestamp_millis())
}

#[test]
fn url_capability_accepts_only_the_ifc_049_object() {
    let mut h = headers();
    let binding = selection();
    let key = "conduit-client-capabilities";
    h.insert(key.into(), capabilities());
    assert!(request(&h).validate(&binding).is_ok());
    for bytes in [
        br#""url""#.as_slice(),
        br#"{"elicitation":{"url":true}}"#,
        br#"{"elicitation":{"url":{}},"extra":{}}"#,
        br#"{"elicitation": {"url":{}}}"#,
    ] {
        h.insert(key.into(), B64.encode(bytes));
        assert!(matches!(
            request(&h).validate(&binding),
            Err(Unavailable::Binding)
        ));
    }
}

#[test]
fn shared_requests_include_login_and_capability() {
    let vectors: Value = serde_json::from_str(include_str!(
        "../../../../../conduitd/vectors/client/requests.json"
    ))
    .unwrap();
    let fake = Fake::default();
    let credential = selection().provision(&fake).unwrap();
    for (row, signed) in vectors.as_array().unwrap().iter().zip([
        include_str!("../../../../../conduitd/vectors/client/request.json"),
        include_str!("../../../../../conduitd/vectors/client/request-correlation.json"),
        include_str!("../../../../../conduitd/vectors/client/request-challenge.json"),
        include_str!("../../../../../conduitd/vectors/client/request-final.json"),
        include_str!("../../../../../conduitd/vectors/client/request-capabilities.json"),
    ]) {
        let req = &row["request"];
        let fields: Value = serde_json::from_str(signed).unwrap();
        let payload = &fields[1];
        let headers = serde_json::from_value(req["headers"].clone()).unwrap();
        let r = Request {
            body: req["body"].as_str().unwrap().as_bytes(),
            path: req["path"].as_str().unwrap(),
            nonce: payload["nonce"].as_str().unwrap(),
            expires: payload["expires"].as_str().unwrap(),
            ..request(&headers)
        };
        let (header, _) = Local::new(&credential, &|| true)
            .prove(r, &fake, || NOW)
            .unwrap()
            .into_header();
        assert!(req["authorization"] == header.as_str());
        assert!(format!("{:x}", Sha256::digest(signed.trim_end().as_bytes())) == row["sha256"]);
    }
}

#[test]
fn reserved_possession_is_not_an_http_signature() {
    let joins: Value = serde_json::from_str(include_str!(
        "../../../../../conduitd/vectors/client/joins.json"
    ))
    .unwrap();
    let mut reserved: crate::join::ReservationFields =
        serde_json::from_value(joins[0]["redeem"]["result"].clone()).unwrap();
    let store = Fake::default();
    let credential = selection().provision(&store).unwrap();
    let request = credential.possession(&reserved, &store, &|| true).unwrap();
    let proof: Value = serde_json::from_slice(&request).unwrap();
    let signature = Signature::from_der(
        &B64.decode(proof["proof"]["signature"].as_str().unwrap())
            .unwrap(),
    )
    .unwrap();
    let signed =
        include_str!("../../../../../conduitd/vectors/client/enroll-client.json").trim_end();
    let key = store.key();
    assert!(
        key.verifying_key()
            .verify(signed.as_bytes(), &signature)
            .is_ok()
    );
    for purpose in ["answer-v1", "console-v1", "request-v1"] {
        assert!(
            key.verifying_key()
                .verify(signed.replace("enroll-v1", purpose).as_bytes(), &signature)
                .is_err()
        );
    }
    assert!(
        key.verifying_key()
            .verify(
                include_str!("../../../../../conduitd/vectors/client/request.json")
                    .trim_end()
                    .as_bytes(),
                &signature
            )
            .is_err()
    );
    reserved.client_id = Some("other".into());
    assert!(matches!(
        credential.possession(&reserved, &store, &|| true),
        Err(Unavailable::Binding)
    ));
    reserved.client_id = Some("client".into());
    reserved.purpose = "enroll-confirmer".into();
    assert!(matches!(
        credential.possession(&reserved, &store, &|| true),
        Err(Unavailable::Binding)
    ));
    assert_eq!(store.signed.get(), 1);
}

#[test]
fn malformed_metadata_or_inputs_never_reach_the_provider() {
    let cases: Value = serde_json::from_str(include_str!(
        "../../../../../conduitd/vectors/client/request-negative.json"
    ))
    .unwrap();
    let mut covered = 0;
    for row in cases.as_array().unwrap() {
        let r = &row["request"];
        match row["name"].as_str().unwrap() {
            "unknown-header" => {
                let h = serde_json::from_value(r["headers"].clone()).unwrap();
                assert!(request(&h).validate(&selection()).is_err());
            }
            "duplicate-member" | "lossy-number" => {
                assert!(crate::operation::strict(r["body"].as_str().unwrap().as_bytes()).is_none())
            }
            // Replay and the connection nonce are controller checks.
            _ => continue,
        }
        covered += 1;
    }
    assert_eq!(covered, 3);
    let mut h = headers();
    for text in [
        r#""device""#,
        r#"{"name":"bad!"}"#,
        r#"{"name":"a","name":"b"}"#,
        r#"{"name":"a","machine":{}}"#,
    ] {
        h.insert("conduit-sign-in-login".into(), B64.encode(text));
        assert!(request(&h).validate(&selection()).is_err());
    }
}
