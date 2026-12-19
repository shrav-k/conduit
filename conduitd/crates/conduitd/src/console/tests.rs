use super::*;
use crate::boundary;
use conduit_controller::{Evidence, Machine};
use p256::ecdsa::{SigningKey, signature::Signer};
use std::path::Path;

const NOW: &str = "2030-01-01T00:00:00Z";
const EXPIRES: &str = "2030-01-01T00:01:00Z";
const TRANSACTIONS: [&str; 3] = ["founding", "recovery", "recovery-admission"];

fn vector(file: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../conduitd/vectors/client")
            .join(file),
    )
    .unwrap()
}

fn seed(label: &str) -> [u8; 32] {
    Sha256::digest(format!("conduit/client/test/console/{label}")).into()
}

fn test_key(label: &str) -> SigningKey {
    SigningKey::from_bytes(&seed(label).into()).unwrap()
}

fn public(label: &str) -> String {
    B64.encode(
        test_key(label)
            .verifying_key()
            .to_encoded_point(false)
            .as_bytes(),
    )
}

fn sign(key: &SigningKey, bytes: &[u8]) -> String {
    let proof: Signature = key.sign(bytes);
    B64.encode(proof.to_der().as_bytes())
}

pub(crate) fn context() -> Context {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let context = boundary::context(&root).unwrap();
    // IFC-064 and FST-002 are part of the actual founding set.
    let operations = &context.templates["root-management"]["spec"]["operations"];
    assert_eq!(
        *operations,
        context.core_environment.scopes["core"].contracts["object-management.v1"]["spec"]["operations"]
    );
    context
}

pub(crate) fn first_start() -> Input {
    Input::FirstStart {
        epoch: 1,
        trust_domain: format!(
            "{:x}",
            Sha256::digest(b"conduit/client/test/console/trust-domain")
        )[..32]
            .into(),
        evidence: Evidence {
            time: NOW.into(),
            state_bytes: None,
            ids: (1..=30).map(|i| format!("id-{i}")).collect(),
            revisions: (1..=10).map(|i| format!("revision-{i}")).collect(),
            suffixes: (1..=4).map(|i| format!("{i:05}")).collect(),
        },
        machine: Machine {
            name: Some("machine-a".into()),
            machine_type: None,
            platform: None,
            lease: None,
            hostname: "machine-a".into(),
            state: "reachable".into(),
            conduitd_version: Some("0.1.0".into()),
            labels: [
                ("kubernetes.io/hostname".into(), "machine-a".into()),
                ("kubernetes.io/os".into(), "darwin".into()),
                ("kubernetes.io/arch".into(), "arm64".into()),
            ]
            .into(),
        },
    }
}

fn with_challenge(name: &str, context: &Context, check: impl FnOnce(Challenge<'_>, &SigningKey)) {
    let phase = if name == "founding" {
        "founding"
    } else {
        "recovery"
    };
    let signer = format!("{phase}-signer");
    let client = format!("{phase}-client");
    let client_key = public(&client);
    let admission = Admission {
        id: &format!("client-{phase}"),
        name: &client,
        public_key: &client_key,
        cdhash: seed(&format!("{phase}-program"))[..20].try_into().unwrap(),
    };
    let start = first_start();
    let freeze_clients = BTreeSet::from(["client-founding".into()]);
    let revoke_keys = BTreeSet::from(["key-founding".into()]);
    let transaction = match name {
        "founding" => Transaction::Founding {
            context,
            first_start: &start,
            admission,
            generation: "generation-first",
        },
        "recovery" => Transaction::Recovery {
            generation: "generation-next",
            freeze_clients: &freeze_clients,
            revoke_keys: &revoke_keys,
        },
        "recovery-admission" => Transaction::RecoveryAdmission(admission),
        _ => unreachable!(),
    };
    check(
        Challenge {
            controller: "installation-console",
            epoch: 1,
            root: "id-5",
            transaction_id: &format!("transaction-{phase}"),
            transaction,
            signer: RootKey {
                id: &format!("key-{phase}"),
                name: &signer,
                public_key: &public(&signer),
                custody: Custody::HardwareClaimed,
            },
            nonce: &B64.encode(seed(&format!("{name}-nonce"))),
            expires: EXPIRES,
        },
        &test_key(&signer),
    )
}

fn now() -> DateTime<Utc> {
    NOW.parse().unwrap()
}

#[test]
fn all_three_console_messages_reproduce_from_controller_terms() {
    let context = context();
    let mut cases = Vec::new();
    for name in TRANSACTIONS {
        with_challenge(name, &context, |challenge, key| {
            let message = challenge.message(now()).unwrap();
            let bytes = message.signing_bytes();
            let file = format!("console-{name}.json");
            assert_eq!(vector(&file).strip_suffix(b"\n"), Some(bytes));
            let signature = sign(key, bytes);
            cases.push(json!({
                "name":name, "signed":file, "terms":message.terms(),
                "sha256":format!("{:x}", Sha256::digest(bytes)), "signature":signature,
            }));
            challenge.verify(now(), bytes, &signature).unwrap();
            let proof = Signature::from_der(&B64.decode(&signature).unwrap()).unwrap();
            assert_eq!(proof.normalize_s().is_some(), name == "recovery");
            let (r, s) = proof.split_scalars();
            let other = Signature::from_scalars(r.to_bytes(), (-*s).to_bytes()).unwrap();
            challenge
                .verify(now(), bytes, &B64.encode(other.to_der().as_bytes()))
                .unwrap();
        });
    }
    let mut index = serde_json::to_vec_pretty(&cases).unwrap();
    index.push(b'\n');
    assert_eq!(vector("console.json"), index);
}

#[test]
fn a_valid_signature_must_cover_the_current_closed_console_message() {
    let context = context();
    for name in TRANSACTIONS {
        with_challenge(name, &context, |challenge, key| {
            let message = challenge.message(now()).unwrap();
            let bytes = message.signing_bytes();
            let original: Value = serde_json::from_slice(bytes).unwrap();
            let payload = original[1].as_object().unwrap();
            assert_eq!(payload.len(), 9);
            let refuse = |b: &[u8]| {
                let signature = sign(key, b);
                // Neither a freshly signed substitution nor its signature
                // attached to the expected bytes can approve this message.
                for supplied in [b, bytes] {
                    let error = challenge.verify(now(), supplied, &signature).unwrap_err();
                    assert!(error.contains("CNF-001"), "{error}");
                }
            };
            for member in payload.keys() {
                let mut changed = original.clone();
                changed[1][member] = match member.as_str() {
                    "epoch" => json!(2),
                    "expires" => json!("2030-01-01T00:01:01Z"),
                    "transaction" => json!(if name == "founding" {
                        "recovery"
                    } else {
                        "founding"
                    }),
                    "publicKey" => json!(public("different-signer")),
                    "termsHash" => json!("0".repeat(64)),
                    _ => json!("changed"),
                };
                refuse(&canonical(&changed).unwrap());
                changed[1].as_object_mut().unwrap().remove(member);
                refuse(&canonical(&changed).unwrap());
            }
            for purpose in ["request-v1", "enroll-v1", "act-v1", "answer-v1"] {
                refuse(&canonical(&json!([purpose, payload])).unwrap());
            }
            for file in ["act.json", "answer.json", "request.json", "enroll.json"] {
                refuse(vector(file).strip_suffix(b"\n").unwrap());
            }
            let mut extra = original.clone();
            extra[1]["client"] = json!("client");
            refuse(&canonical(&extra).unwrap());
            let duplicate = std::str::from_utf8(bytes)
                .unwrap()
                .replace("\"epoch\":1", "\"epoch\":1,\"epoch\":1");
            refuse(duplicate.as_bytes());
            let signature = sign(key, bytes);
            let mut noncanonical = B64.decode(&signature).unwrap();
            // A redundant sign byte leaves the integer unchanged.
            noncanonical.insert(4, 0);
            noncanonical[1] += 1;
            noncanonical[3] += 1;
            assert!(
                challenge
                    .verify(now(), bytes, &B64.encode(noncanonical))
                    .unwrap_err()
                    .contains("IFC-071")
            );
            let expires: DateTime<Utc> = EXPIRES.parse().unwrap();
            challenge
                .verify(
                    expires - chrono::Duration::nanoseconds(1),
                    bytes,
                    &signature,
                )
                .unwrap();
            assert!(
                challenge
                    .verify(expires, bytes, &signature)
                    .unwrap_err()
                    .contains("expired")
            );
            assert!(
                challenge
                    .verify(now(), bytes, &sign(&test_key("other"), bytes))
                    .is_err()
            );
            assert!(
                challenge
                    .verify(now(), bytes, &format!("{signature}="))
                    .unwrap_err()
                    .contains("IFC-071")
            );
        });
    }
}

#[test]
fn compare_current_custody_key_and_admission_before_accepting() {
    let context = context();
    for name in TRANSACTIONS {
        with_challenge(name, &context, |mut challenge, key| {
            let original = challenge.message(now()).unwrap();
            let bytes = original.signing_bytes();
            let proof = sign(key, bytes);
            challenge.signer.custody = Custody::Software;
            assert!(
                challenge
                    .verify(now(), bytes, &proof)
                    .unwrap_err()
                    .contains("CNF-004")
            );
            challenge.signer.custody = Custody::HardwareClaimed;
            let public = challenge.signer.public_key;
            let compressed = B64.encode(key.verifying_key().to_encoded_point(true).as_bytes());
            let compressed_key = Challenge {
                signer: RootKey {
                    public_key: &compressed,
                    ..challenge.signer
                },
                ..challenge
            };
            assert!(
                compressed_key
                    .verify(now(), bytes, &proof)
                    .unwrap_err()
                    .contains("IFC-071")
            );
            let changed = Challenge {
                signer: RootKey {
                    public_key: public,
                    ..compressed_key.signer
                },
                transaction_id: "other-transaction",
                ..compressed_key
            };
            assert!(
                changed
                    .verify(now(), bytes, &proof)
                    .unwrap_err()
                    .contains("CNF-001")
            );
        });
    }
    for name in ["founding", "recovery-admission"] {
        with_challenge(name, &context, |mut challenge, key| {
            let original = challenge.message(now()).unwrap();
            let bytes = original.signing_bytes();
            let proof = sign(key, bytes);
            match &mut challenge.transaction {
                Transaction::Founding { admission, .. }
                | Transaction::RecoveryAdmission(admission) => admission.cdhash[0] ^= 1,
                _ => unreachable!(),
            }
            assert!(
                challenge
                    .verify(now(), bytes, &proof)
                    .unwrap_err()
                    .contains("CNF-001")
            );
            match &mut challenge.transaction {
                Transaction::Founding { admission, .. }
                | Transaction::RecoveryAdmission(admission) => {
                    admission.public_key = challenge.signer.public_key
                }
                _ => unreachable!(),
            }
            assert!(challenge.message(now()).err().unwrap().contains("IFC-062"));
        });
    }
}

#[test]
fn founding_needs_both_guest_operations_and_binds_other_grants() {
    let expected = context();
    let case: Value = serde_json::from_slice(&vector("console.json")).unwrap();
    let signed = vector("console-founding.json");
    let bytes = signed.strip_suffix(b"\n").unwrap();
    let signature = case[0]["signature"].as_str().unwrap();
    with_challenge("founding", &expected, |mut challenge, _| {
        challenge.epoch = 2;
        assert!(
            challenge
                .verify(now(), bytes, signature)
                .unwrap_err()
                .contains("CNF-002")
        );
        challenge.epoch = 1;
        let Transaction::Founding { generation, .. } = &mut challenge.transaction else {
            unreachable!()
        };
        *generation = "another-generation";
        assert!(
            challenge
                .verify(now(), bytes, signature)
                .unwrap_err()
                .contains("CNF-001")
        );
    });
    for op in [
        "admit-machine.v1",
        "refuse-machine.v1",
        "propose-creation.v1",
        "approve-creation.v1",
    ] {
        let mut changed = expected.clone();
        let operations =
            changed.templates.get_mut("root-management").unwrap()["spec"]["operations"]
                .as_array_mut()
                .unwrap();
        operations.retain(|name| name != &format!("{}#{op}", changed.core_package));
        with_challenge("founding", &changed, |challenge, _| {
            let err = challenge.verify(now(), bytes, signature).unwrap_err();
            assert!(err.contains(op) && err.contains("FST-002"), "{err}");
        });
    }
    let mut changed = expected;
    changed.templates.get_mut("root-access").unwrap()["spec"]["operations"]
        .as_array_mut()
        .unwrap()
        .pop();
    with_challenge("founding", &changed, |challenge, _| {
        assert!(
            challenge
                .verify(now(), bytes, signature)
                .unwrap_err()
                .contains("CNF-001")
        );
    });
}

#[test]
fn recovery_rechecks_generation_affected_ids_and_the_separate_admission() {
    let context = context();
    let vectors: Value = serde_json::from_slice(&vector("console.json")).unwrap();
    let recovery = &vectors[1];
    let admission = &vectors[2];
    let bytes = vector("console-recovery.json");
    let bytes = bytes.strip_suffix(b"\n").unwrap();
    let proof = recovery["signature"].as_str().unwrap();
    let separate = admission["signature"].as_str().unwrap();
    with_challenge("recovery", &context, |mut challenge, _| {
        assert!(
            challenge
                .verify(now(), bytes, separate)
                .unwrap_err()
                .contains("CNF-001")
        );
        challenge.signer.id = "key-founding";
        assert!(
            challenge
                .verify(now(), bytes, proof)
                .unwrap_err()
                .contains("CNF-008")
        );
    });
    with_challenge("recovery-admission", &context, |challenge, _| {
        let signed = challenge.message(now()).unwrap();
        assert!(challenge.verify(now(), bytes, proof).is_err());
        assert!(
            challenge
                .verify(now(), signed.signing_bytes(), proof)
                .is_err()
        );
    });
    let more_clients = BTreeSet::from(["client-founding".into(), "client-next".into()]);
    let more_keys = BTreeSet::from(["key-founding".into(), "key-other".into()]);
    for change in ["generation", "clients", "keys"] {
        with_challenge("recovery", &context, |challenge, _| {
            let Transaction::Recovery {
                generation,
                freeze_clients,
                revoke_keys,
            } = challenge.transaction
            else {
                unreachable!()
            };
            let changed = Challenge {
                transaction: Transaction::Recovery {
                    generation: if change == "generation" {
                        "different"
                    } else {
                        generation
                    },
                    freeze_clients: if change == "clients" {
                        &more_clients
                    } else {
                        freeze_clients
                    },
                    revoke_keys: if change == "keys" {
                        &more_keys
                    } else {
                        revoke_keys
                    },
                },
                ..challenge
            };
            assert!(
                changed
                    .verify(now(), bytes, proof)
                    .unwrap_err()
                    .contains("CNF-001")
            );
        });
    }
}
