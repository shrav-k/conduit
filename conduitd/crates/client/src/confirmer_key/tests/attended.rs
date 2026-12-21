//! Exercise the disposable flow through the in-memory signer, never the example.
use super::*;
use crate::attended::founding::{enroll, finish, show};
use std::io::{self, Write};

fn disposable(tmp: &tempfile::TempDir) -> Client {
    let mut s = client(tmp);
    s.identity.controller = "disposable-installation".into();
    s.fake
        .as_ref()
        .unwrap()
        .clock
        .set(chrono::Utc::now().timestamp_millis());
    s
}

fn unbound(s: &Client) {
    assert_eq!(s.enrolled("key-a").err(), Some(Error::Missing));
    for entry in fs::read_dir(&s.root).unwrap() {
        let name = entry.unwrap().file_name();
        assert!(!name.as_encoded_bytes().starts_with(b"bound-"));
        assert!(!name.as_encoded_bytes().starts_with(b"active-"));
    }
}

fn alter_der(proof: &mut Proof, change: impl FnOnce(&mut Vec<u8>)) {
    let mut der = B64
        .decode(proof.fields["signature"].as_str().unwrap())
        .unwrap();
    change(&mut der);
    proof.fields["signature"] = json!(B64.encode(der));
}

impl Client {
    // The pipe has already accepted the synthetic signature. Change only the
    // attached message, the attached key, the signed bytes or the encoding of
    // the same two scalars.
    pub(crate) fn alter_possession(&self, mut proof: Proof) -> Proof {
        match self.fake.as_ref().unwrap().fault.get() {
            "mismatched-possession" => proof.canonical.push(b' '),
            "substituted-possession" => {
                let other = SigningKey::from_slice(&[2; 32]).unwrap();
                proof.public_key =
                    B64.encode(other.verifying_key().to_encoded_point(false).as_bytes());
            }
            "unrelated-possession" => {
                let unrelated: Signature = key().sign(b"unrelated");
                proof.fields["signature"] = json!(B64.encode(unrelated.to_der()));
            }
            "padded-integer" => alter_der(&mut proof, |der| {
                // P-256 uses short lengths for the sequence and its integers.
                der[1] += 1;
                der[3] += 1;
                der.insert(4, 0);
            }),
            "long-length" => alter_der(&mut proof, |der| der.insert(1, 0x81)),
            "trailing-byte" => alter_der(&mut proof, |der| der.push(0)),
            _ => {}
        }
        proof
    }

    pub(crate) fn alter_fixture(&self, terms: &mut Value) {
        match self.fake.as_ref().unwrap().fault.get() {
            "missing-object" => {
                let objects = terms["objects"].as_array_mut().unwrap();
                let other = objects
                    .iter()
                    .position(|o| o["kind"] != "Interface")
                    .unwrap();
                objects.remove(other);
            }
            "missing-grant" => {
                terms["grants"].as_array_mut().unwrap().pop().unwrap();
            }
            "wrong-consumer" => terms["grants"][1]["consumer"] = json!("other-interface"),
            "closed-grant" => terms["grants"][1]["open"] = json!(false),
            _ => {}
        }
    }
}

#[test]
fn possession_then_one_founding_review_and_one_binding() {
    let tmp = scratch();
    let s = disposable(&tmp);
    let fake = s.fake.as_ref().unwrap();
    let mut transaction = None;
    enroll(
        &s,
        &s.identity,
        &mut |d| {
            assert_eq!(fake.calls.get(), 2); // create and possession
            assert!(
                transaction
                    .replace(d.challenge.transaction_id.to_owned())
                    .is_none()
            );
            assert!(d.challenge.transaction == ConsoleKind::Founding);
            assert_eq!(d.challenge.epoch, 1);
            assert_eq!(d.challenge.key_id, "key-a");
            assert_eq!(d.controller, s.identity.controller);
            assert_eq!(d.interface, s.identity.interface);
            assert_eq!(d.public_key, point());
            assert!(
                challenge::expiry(d.challenge.nonce, d.challenge.expires).unwrap()
                    > fake.clock.get()
            );

            let t = d.terms;
            assert_eq!(t.as_object().unwrap().len(), 5);
            let objects = t["objects"].as_array().unwrap();
            assert_eq!(objects.len(), 6);
            assert!(objects.iter().all(|o| o["state"] == "ready"));
            assert!(objects.iter().any(|o| o["kind"] == "Interface"
                && o["id"] == d.interface
                && o["name"] == "root"));
            let grants = t["grants"].as_array().unwrap();
            assert_eq!(grants.len(), 4);
            assert!(
                grants
                    .iter()
                    .all(|g| g["consumer"] == d.interface && g["open"] == true)
            );
            let management = grants
                .iter()
                .find(|g| g["localName"] == "management")
                .unwrap();
            for op in ["admit-machine.v1", "refuse-machine.v1"] {
                assert!(
                    management["operations"]
                        .as_array()
                        .unwrap()
                        .contains(&json!(format!("github.com/shrav-k/conduit/core#{op}")))
                );
            }
            assert_eq!(t["enrollment"]["publicKey"], d.public_key);
            assert_eq!(t["enrollment"]["interface"], d.interface);
            assert_eq!(t["admission"]["interface"], d.interface);
            assert_eq!(t["admission"]["clientId"], s.identity.client);
            assert_ne!(t["admission"]["publicKey"], d.public_key);
            signer::point(t["admission"]["publicKey"].as_str().unwrap()).unwrap();
            assert!(t["generation"].as_str().is_some_and(id));
            let header = d.challenge;
            let mut screen = Vec::new();
            assert!(show(&mut screen, d));
            let screen = String::from_utf8(screen).unwrap();
            for field in [
                "founding",
                header.transaction_id,
                header.expires,
                &format!("{t:#}"),
            ] {
                assert!(screen.contains(field));
            }
            true
        },
        &|| true,
    )
    .unwrap();
    assert_eq!(fake.calls.get(), 3); // changed grant must not ask again
    let bound = s.enrolled("key-a").unwrap();
    assert_eq!(bound.public_key(), point());
    assert_eq!(bound.0.pending, transaction.unwrap());
    assert_eq!(s.bind(receipt(&s.identity, &bound)), Err(Error::Exists));

    let restarted = disposable(&tmp);
    assert_eq!(
        restarted.pending(&bound.0.pending).err(),
        Some(Error::Exists)
    );
    assert_eq!(
        enroll(&restarted, &restarted.identity, &mut |_| panic!(), &|| true),
        Err(Error::Exists)
    );
    assert_eq!(restarted.fake.as_ref().unwrap().calls.get(), 0);
}

fn refused_before_review(fault: &'static str, expected: Error) {
    let tmp = scratch();
    let s = disposable(&tmp);
    let fake = s.fake.as_ref().unwrap();
    fake.fault.set(fault);
    assert_eq!(
        enroll(
            &s,
            &s.identity,
            &mut |_| panic!("review reached with {fault}"),
            &|| true
        ),
        Err(expected),
        "{fault}"
    );
    assert_eq!(fake.calls.get(), 2);
    unbound(&s);
}

#[test]
fn failed_possession_never_starts_founding() {
    refused_before_review("foreign", Error::Reply);
}

#[test]
fn enrollment_rechecks_possession_after_the_pipe_accepts_it() {
    for (fault, error) in [
        ("mismatched-possession", Error::Binding),
        ("substituted-possession", Error::Binding),
        ("unrelated-possession", Error::Reply),
    ] {
        refused_before_review(fault, error);
    }
}

// Strict decoding at the independent boundary. Signature::from_der (ecdsa 0.16
// on der 0.7) already refuses each of these non-canonical encodings, so the
// DER round-trip comparison in attended::verify is equivalent to it and is not
// a separately tested guard.
#[test]
fn independent_verifier_requires_strict_der() {
    for fault in ["padded-integer", "long-length", "trailing-byte"] {
        refused_before_review(fault, Error::Reply);
    }
}

#[test]
fn founding_refuses_a_missing_object_before_review() {
    refused_before_review("missing-object", Error::Console);
}

#[test]
fn founding_refuses_a_missing_grant_before_review() {
    refused_before_review("missing-grant", Error::Console);
}

#[test]
fn founding_refuses_a_wrong_consumer_before_review() {
    refused_before_review("wrong-consumer", Error::Console);
}

#[test]
fn founding_refuses_a_closed_grant_before_review() {
    refused_before_review("closed-grant", Error::Console);
}

fn display_failure_cancels(mut out: impl Write) {
    let tmp = scratch();
    let s = disposable(&tmp);
    let result = enroll(&s, &s.identity, &mut |d| show(&mut out, d), &|| true);
    assert_eq!(result, Err(Error::Cancelled));
    assert_eq!(s.fake.as_ref().unwrap().calls.get(), 2);
    unbound(&s);
}

#[test]
fn founding_cancels_on_display_write_failure() {
    // An empty slice cannot accept the first byte, but flush succeeds.
    display_failure_cancels(&mut [][..]);
}

#[test]
fn founding_cancels_on_display_flush_failure() {
    struct FailsOnFlush;
    impl Write for FailsOnFlush {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Err(io::Error::other("synthetic flush failure"))
        }
    }
    display_failure_cancels(FailsOnFlush);
}

#[test]
fn enrollment_rechecks_current_after_the_console_reply() {
    let tmp = scratch();
    let s = disposable(&tmp);
    let fake = s.fake.as_ref().unwrap();
    let mut transaction = String::new();
    let result = enroll(
        &s,
        &s.identity,
        &mut |d| {
            transaction = d.challenge.transaction_id.into();
            true
        },
        // The console holds the store through its last check. Withdraw only
        // once the reply has been accepted and the store released.
        &|| fake.calls.get() < 3 || matches!(s.store(), Err(Error::Busy)),
    );
    assert_eq!(result, Err(Error::Changed));
    assert_eq!(fake.calls.get(), 3);
    assert_eq!(s.pending(&transaction).unwrap().public_key(), point());
    unbound(&s);
}

#[test]
fn founding_refusals_leave_only_the_pending_candidate() {
    for (fault, error, calls) in [
        ("local", Error::Cancelled, 2),
        ("cancelled", Error::Cancelled, 3),
        ("changed", Error::Reply, 3),
        ("foreign", Error::Reply, 3),
        ("late", Error::Expired, 2),
    ] {
        let tmp = scratch();
        let s = disposable(&tmp);
        let fake = s.fake.as_ref().unwrap();
        let mut transaction = String::new();
        let result = enroll(
            &s,
            &s.identity,
            &mut |d| {
                transaction = d.challenge.transaction_id.into();
                fake.fault.set(fault);
                if fault == "late" {
                    fake.clock
                        .set(challenge::expiry(d.challenge.nonce, d.challenge.expires).unwrap());
                }
                fault != "local"
            },
            &|| true,
        );
        assert_eq!(result, Err(error), "{fault}");
        assert_eq!(fake.calls.get(), calls, "{fault}");
        assert_eq!(s.pending(&transaction).unwrap().public_key(), point());
        unbound(&s);
    }
}

// Supply synthetic evidence directly at the independent verifier. The pipe
// would otherwise reject several of these before this guard could be tested.
#[test]
fn founding_receipt_requires_a_current_signature_and_a_failed_grant_replay() {
    for (fault, error) in [
        ("wrong", Error::Reply),
        ("foreign", Error::Reply),
        ("substituted", Error::Binding),
        ("terms", Error::Binding),
        ("transaction", Error::Binding),
        ("expired", Error::Expired),
        ("withdrawn", Error::Changed),
        ("unchanged", Error::Binding),
    ] {
        let tmp = scratch();
        let s = disposable(&tmp);
        let c = ConsoleChallenge {
            transaction: ConsoleKind::Founding,
            transaction_id: "current-founding",
            epoch: 1,
            key_id: "key-a",
            nonce: "test-founding-nonce",
            expires: if fault == "expired" {
                "2000-01-01T00:00:00Z"
            } else {
                "2099-01-01T00:00:00Z"
            },
        };
        let mut candidate = s.create(c.transaction_id, &|| true).unwrap();
        let mut terms = json!({"grants":[{"open":fault != "unchanged"}]});
        let mut fields = json!({
            "controller":s.identity.controller,"epoch":1,"transaction":"founding",
            "transactionId":c.transaction_id,"keyId":c.key_id,"publicKey":point(),
            "nonce":c.nonce,"expires":c.expires,
            "termsHash":challenge::hash(&challenge::canonical(&terms).unwrap()),
        });
        let canonical = challenge::canonical(&("console-v1", &fields)).unwrap();
        let other = SigningKey::from_slice(&[2; 32]).unwrap();
        let signature: Signature = match fault {
            "wrong" => key().sign(b"unrelated"),
            "foreign" | "substituted" => other.sign(&canonical),
            _ => key().sign(&canonical),
        };
        fields["signature"] = json!(B64.encode(signature.to_der()));
        let mut proof = Proof {
            fields,
            public_key: point(),
            canonical,
        };
        match fault {
            "substituted" => {
                proof.public_key =
                    B64.encode(other.verifying_key().to_encoded_point(false).as_bytes());
            }
            "terms" => terms["grants"][0]["target"] = json!("different"),
            "transaction" => candidate.0.pending = "other-founding".into(),
            _ => {}
        }
        // With "unchanged" the negative message is the original message, so
        // accepting the replay or skipping its verification must fail closed.
        let result = finish(&s, &s.identity, &candidate, c, terms, proof, &|| {
            fault != "withdrawn"
        });
        assert_eq!(result, Err(error), "{fault}");
        assert_eq!(s.fake.as_ref().unwrap().calls.get(), 1);
        unbound(&s);
    }
}
