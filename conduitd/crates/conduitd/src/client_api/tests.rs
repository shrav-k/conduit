mod creation;
mod guest;
mod invitations;
mod parity;
mod signed_act;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod socket;
mod turns;
use super::*;
use crate::store::{
    WriteFault,
    backend::{Backend, Marker},
};
use conduit_controller::{Context, Input};
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use std::{
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::{Barrier, Mutex},
};
use tempfile::TempDir;

const ROOT: &str = "id-5";
const MANAGEMENT: &str = "id-6";
const PEER: Peer = Peer { program: [17; 20] };

fn now() -> Time {
    "2030-01-01T00:00:00Z".parse().unwrap()
}

fn vector(file: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vectors/client")
        .join(file);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn signer(label: &str) -> SigningKey {
    SigningKey::from_bytes(&Sha256::digest(format!("conduit/client/test/{label}"))).unwrap()
}
fn point(label: &str) -> String {
    B64.encode(
        signer(label)
            .verifying_key()
            .to_encoded_point(false)
            .as_bytes(),
    )
}
fn sign(label: &str, bytes: &[u8]) -> String {
    let signature: Signature = signer(label).sign(bytes);
    B64.encode(signature.to_der().as_bytes())
}
fn fingerprint(label: &str) -> Comparison {
    Comparison(Sha256::digest(B64.decode(point(label)).unwrap()).into())
}
fn possession(challenge: &Value, label: &str, hardware: bool) -> Possession {
    let mut payload = challenge.clone();
    payload.as_object_mut().unwrap().remove("clientId");
    payload["publicKey"] = json!(point(label));
    let sig = sign(label, &canonical(&json!(["enroll-v1", payload])).unwrap());
    payload["signature"] = json!(sig);
    let mut request = json!({"proof":payload});
    if hardware {
        request["custody"] = json!("hardware")
    }
    serde_json::from_value(request).unwrap()
}

fn input() -> Value {
    let Input::FirstStart {
        epoch,
        evidence: e,
        machine,
        trust_domain,
    } = console::tests::first_start()
    else {
        panic!()
    };
    json!({"kind":"first-start","epoch":epoch,"machine":machine,"trustDomain":trust_domain,
        "evidence":{"ids":e.ids,"time":e.time,"suffixes":e.suffixes,"revisions":e.revisions}})
}
fn device(label: &str, purpose: Purpose) -> Compared {
    device_at(label, purpose, PEER)
}

fn device_at(label: &str, purpose: Purpose, peer: Peer) -> Compared {
    let check = ConsoleDevice::begin(
        input()["trustDomain"].as_str().unwrap(),
        ROOT,
        purpose,
        peer,
        now(),
    )
    .unwrap();
    let proof = possession(
        check.challenge(),
        label,
        purpose == Purpose::EnrollConfirmer,
    );
    check
        .compare(label, proof, fingerprint(label), now())
        .unwrap()
}

fn start(w: &mut Writer<'_>, ctx: &Context) -> Result<Display> {
    w.begin_founding(
        ctx,
        input(),
        device("first", Purpose::EnrollConfirmer),
        device("primary", Purpose::EnrollClient),
        now(),
    )
}
fn complete(
    w: &mut Writer<'_>,
    ctx: &Context,
    display: &Display,
    label: &str,
) -> Result<PrivateCodes> {
    let completion = sign(label, display.completion.signing_bytes());
    let admission = display
        .admission
        .as_ref()
        .map(|m| sign(label, m.signing_bytes()));
    w.complete_at_console(
        ctx,
        ConsoleSignatures {
            display,
            completion: &completion,
            admission: admission.as_deref(),
        },
        now(),
    )
}
fn receive(w: &mut Writer<'_>, private: PrivateCodes) -> Vec<String> {
    let mut values = vec![];
    w.deliver(private, |codes| {
        values = codes.to_vec();
        Ok(())
    })
    .unwrap();
    assert_eq!(values.iter().collect::<BTreeSet<_>>().len(), 8);
    values
}
fn found(w: &mut Writer<'_>, ctx: &Context) -> Vec<String> {
    let display = start(w, ctx).unwrap();
    let private = complete(w, ctx, &display, "first").unwrap();
    receive(w, private)
}

struct Lab {
    directory: TempDir,
    backend: Backend,
    store: Option<crate::Writer>,
}
impl Lab {
    fn new(backend: Backend) -> Self {
        let directory = tempfile::tempdir_in(crate::store_checks::socket_root()).unwrap();
        std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut lab = Self {
            directory,
            backend,
            store: None,
        };
        lab.reopen();
        lab
    }
    fn open(&self) -> Result<Store> {
        Store::open(
            self.directory.path(),
            self.backend,
            Marker::of(self.backend),
        )
    }
    fn reopen(&mut self) {
        drop(self.store.take());
        self.store = Some(crate::Writer::new(self.open().unwrap(), None, None))
    }
    fn writer(&mut self) -> Writer<'_> {
        Writer::new(self.store.as_mut().unwrap(), Publisher::Offline)
    }
    fn state(&self) -> Arc<State> {
        self.store.as_ref().unwrap().store.snapshot().unwrap()
    }
    fn race<T: Send>(&mut self, run: impl Fn(usize, &mut Writer<'_>) -> T + Sync) -> [T; 2] {
        self.race_with_first(None, run)
    }
    fn race_with_first<T: Send>(
        &mut self,
        first: Option<usize>,
        run: impl Fn(usize, &mut Writer<'_>) -> T + Sync,
    ) -> [T; 2] {
        let mutex = Mutex::new(self.store.take().unwrap());
        let barrier = Barrier::new(2);
        let locked = Barrier::new(2);
        let attempt = |n| {
            barrier.wait();
            // The chosen writer holds the mutex before its peer tries to lock it.
            if first.is_some_and(|i| i != n) {
                locked.wait();
            }
            let mut store = mutex.lock().unwrap();
            if first == Some(n) {
                locked.wait();
            }
            run(n, &mut Writer::new(&mut store, Publisher::Offline))
        };
        let results = std::thread::scope(|s| {
            let first = s.spawn(|| attempt(0));
            let second = s.spawn(|| attempt(1));
            [first.join().unwrap(), second.join().unwrap()]
        });
        self.store = Some(mutex.into_inner().unwrap());
        results
    }
    fn absent(&self, markers: &[String]) {
        for path in crate::store_checks::store_files(self.directory.path()) {
            if !path.exists() {
                continue;
            }
            let bytes = std::fs::read(path).unwrap();
            for marker in markers {
                assert!(
                    !bytes.windows(marker.len()).any(|w| w == marker.as_bytes()),
                    "private value reached the store"
                )
            }
        }
    }
}

fn on_store(test: impl Fn(&mut Lab, &Context)) {
    let ctx = console::tests::context();
    test(&mut Lab::new(crate::store_checks::selected().0), &ctx)
}

#[test]
fn competing_starts_interruption_resume_and_private_delivery() {
    on_store(|lab, ctx| {
        assert!(lab.open().is_err());
        let results = lab.race(|_, w| start(w, ctx));
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        let old = results.into_iter().find_map(Result::ok).unwrap();
        lab.reopen();
        assert!(!lab.state().started && lab.state().objects.is_empty());
        assert!(lab.state().trust.active().is_err());
        let mut w = lab.writer();
        assert!(start(&mut w, ctx).is_err());
        let current = w.resume_at_console(ctx, now()).unwrap();
        assert_eq!(old.transaction, current.transaction);
        assert!(complete(&mut w, ctx, &old, "first").is_err());
        assert!(complete(&mut w, ctx, &current, "other").is_err());
        w.store.fault.replace(Some(WriteFault::Write));
        assert!(complete(&mut w, ctx, &current, "first").is_err());
        lab.reopen();
        assert!(!lab.state().started);
        let mut w = lab.writer();
        let private = complete(&mut w, ctx, &current, "first").unwrap();
        let mut markers = vec![];
        assert!(
            w.deliver(private, |codes| {
                markers.extend_from_slice(codes);
                Err("interrupted".into())
            })
            .is_err()
        );
        lab.reopen();
        let s = lab.state();
        let a = s.trust.active().unwrap();
        assert_eq!(
            (s.objects.len(), a.clients.len(), a.valid_roots()),
            (10, 1, 1)
        );
        assert!(a.codes.delivery == Delivery::Interrupted);
        assert_eq!(a.notices[0]["onlyRootKey"], true);
        assert!(a.notices[0].get("approver").is_none());
        assert_eq!(a.clients(ROOT)[0]["lastUse"], Value::Null);
        assert!(complete(&mut lab.writer(), ctx, &current, "first").is_err());
        assert!(start(&mut lab.writer(), ctx).is_err());
        lab.absent(&markers);
    });
}

fn recover(w: &mut Writer<'_>, ctx: &Context, code: &str, admit: bool) -> Result<Display> {
    w.begin_recovery(
        ctx,
        code,
        device("next", Purpose::EnrollConfirmer),
        admit.then(|| device("replacement", Purpose::EnrollClient)),
        now(),
    )
}

#[test]
fn one_code_one_transaction_and_a_separate_signed_admission() {
    on_store(|lab, ctx| {
        let codes = found(&mut lab.writer(), ctx);
        let results = lab.race(|_, w| recover(w, ctx, &codes[0], true));
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        let first = results.into_iter().find_map(Result::ok).unwrap();
        lab.reopen();
        let mut w = lab.writer();
        assert!(recover(&mut w, ctx, &codes[1], true).is_err());
        let display = w.resume_at_console(ctx, now()).unwrap();
        assert_eq!(first.transaction, display.transaction);
        assert!(complete(&mut w, ctx, &first, "next").is_err());
        let sig = sign("next", display.completion.signing_bytes());
        for admission in [None, Some(sig.as_str())] {
            assert!(
                w.complete_at_console(
                    ctx,
                    ConsoleSignatures {
                        display: &display,
                        completion: &sig,
                        admission
                    },
                    now()
                )
                .is_err()
            );
        }
        assert!(complete(&mut w, ctx, &display, "first").is_err());
        assert_eq!(
            w.store
                .snapshot()
                .unwrap()
                .trust
                .active()
                .unwrap()
                .valid_roots(),
            1
        );
        w.store.fault.replace(Some(WriteFault::DirectorySync));
        assert!(complete(&mut w, ctx, &display, "next").is_err());
        lab.reopen();
        let s = lab.state();
        let a = s.trust.active().unwrap();
        assert!(a.recovery.is_none() && a.codes.delivery == Delivery::Unconfirmed);
        assert_eq!(a.valid_roots(), 1);
        assert_eq!(a.keys.len(), 2);
        assert!(
            a.keys
                .values()
                .any(|k| k.name == "first" && k.revoked.as_ref().unwrap().reason == "loss")
        );
        assert_eq!(a.clients.len(), 2);
        assert!(
            a.clients
                .values()
                .all(|c| c.frozen == (c.name == "primary"))
        );
        assert_eq!(a.approvals.len(), 3);
        assert!(complete(&mut lab.writer(), ctx, &display, "next").is_err());
        assert!(recover(&mut lab.writer(), ctx, &codes[1], false).is_err());
        lab.absent(&codes);
    });
}

#[test]
fn console_lock_abandon_and_recovery_without_a_client() {
    on_store(|lab, ctx| {
        let codes = found(&mut lab.writer(), ctx);
        for _ in 0..5 {
            assert!(recover(&mut lab.writer(), ctx, &codes[0][..10], false).is_err())
        }
        lab.reopen();
        assert!(recover(&mut lab.writer(), ctx, &codes[0], false).is_err());
        lab.writer().clear_attempts_at_console().unwrap();
        let mut w = lab.writer();
        let display = recover(&mut w, ctx, &codes[0], false).unwrap();
        assert!(w.abandon_at_console("other").is_err());
        w.abandon_at_console(&display.transaction).unwrap();
        assert!(recover(&mut w, ctx, &codes[0], false).is_err());
        let current = recover(&mut w, ctx, &codes[1], false).unwrap();
        let private = complete(&mut w, ctx, &current, "next").unwrap();
        let new = receive(&mut w, private);
        assert!(!new.iter().any(|c| codes.contains(c)));
        lab.reopen();
        let s = lab.state();
        let a = s.trust.active().unwrap();
        assert_eq!(a.clients.len(), 1);
        assert!(a.clients.values().all(|c| c.frozen));
        assert_eq!(a.valid_roots(), 1);
        assert!(a.codes.delivery == Delivery::Delivered);
        assert!(recover(&mut lab.writer(), ctx, &codes[2], false).is_err());
        lab.absent(&codes);
        lab.absent(&new);
    })
}

#[cfg(target_os = "macos")]
#[test]
fn unix_peer_checks_owner_then_reads_the_signed_program_from_the_audit_token() {
    use std::os::unix::net::{UnixListener, UnixStream};
    let dir = tempfile::tempdir_in(crate::store_checks::socket_root()).unwrap();
    let socket = dir.path().join("s");
    let listener = UnixListener::bind(&socket).unwrap();
    let _client = UnixStream::connect(socket).unwrap();
    let (server, _) = listener.accept().unwrap();
    let owner = rustix::process::geteuid().as_raw();
    assert!(
        Peer::read(&server, owner.wrapping_add(1))
            .err()
            .unwrap()
            .contains("owner")
    );
    let peer = Peer::read(&server, owner).unwrap();
    assert_ne!(peer.program, [0; 20]);
    assert!(
        peer.require(&[0; 20])
            .err()
            .unwrap()
            .contains("Re-admission")
    );
}
fn authenticated(w: &mut Writer<'_>, label: &str) -> Result<Principal> {
    authenticated_at(w, label, PEER)
}

fn authenticated_at(w: &mut Writer<'_>, label: &str, peer: Peer) -> Result<Principal> {
    let state = w.store.snapshot()?;
    let a = state.trust.active()?;
    let (id, c) = a.clients.iter().find(|(_, c)| c.name == label).unwrap();
    let mut connection = Connection::admitted(peer, &state)?;
    let header = connection.challenge(&state, now())?;
    let nonce = header.split('"').nth(3).unwrap();
    let expires = header.split('"').nth(5).unwrap();
    let headers = vec![
        ("conduit-client".to_string(), B64.encode(canonical(id)?)),
        (
            "conduit-interface".to_string(),
            B64.encode(canonical(&c.interface)?),
        ),
    ];
    let mut envelope = json!({"controller":a.controller,"client":id,"interface":c.interface,
        "nonce":nonce,"expires":expires});
    let mut payload = envelope.clone();
    let path = "/client/inbox";
    let body = b"{}";
    payload["path"] = json!(path);
    payload["headers"] = json!(headers.iter().cloned().collect::<BTreeMap<_, _>>());
    payload["method"] = json!("POST");
    payload["bodyHash"] = json!(digest(body));
    envelope["signature"] = json!(sign(label, &canonical(&json!(["request-v1", payload]))?));
    let authorization = format!("Conduit {}", B64.encode(canonical(&envelope)?));
    w.authenticate(
        &mut connection,
        now(),
        Request {
            method: "POST",
            path,
            body,
            headers: &headers,
            authorization: &authorization,
        },
    )
}

fn manage(who: &Principal) -> Management<'_> {
    Management {
        who,
        subject: ROOT,
        grant: MANAGEMENT,
    }
}

fn first_contact(invitation: &str, purpose: Purpose) -> FirstContact {
    serde_json::from_value(json!({"invitation":invitation,"purpose":purpose,
        "subject":ROOT,"kind":"device-p256"}))
    .unwrap()
}

fn pending(
    w: &mut Writer<'_>,
    who: &Principal,
    label: &str,
    purpose: Purpose,
    hardware: bool,
) -> String {
    let invitation = w
        .invite(ROOT, purpose, now(), now() + Duration::minutes(3))
        .unwrap();
    let contact = w
        .redeem(PEER, first_contact(&invitation, purpose), now())
        .unwrap();
    assert_eq!(
        contact.get("clientId").is_some(),
        purpose == Purpose::EnrollClient
    );
    let proved = w
        .prove(PEER, possession(&contact, label, hardware), now())
        .unwrap();
    let join = proved["join"].as_str().unwrap();
    w.compare(who, join, fingerprint(label), now()).unwrap();
    join.into()
}

// Controlled evidence from the signed-act boundary. No flag or alternate
// verifier in production. These tests exercise the serialized effect recheck.
fn decision(
    w: &mut Writer<'_>,
    who: &Principal,
    key: &str,
    change: &Change<'_>,
) -> Result<(String, String)> {
    decision_for(w, manage(who), key, change)
}

fn decision_for(
    w: &mut Writer<'_>,
    m: Management<'_>,
    key: &str,
    change: &Change<'_>,
) -> Result<(String, String)> {
    let who = m.who;
    w.update(|state| {
        let revision = digest(canonical(&m.terms(state, change, now())?)?);
        let id = fresh(state)?;
        state.trust.active_mut()?.unfinished.insert(
            id.clone(),
            Participants {
                clients: BTreeSet::from([who.client().into()]),
                key: Some(key.into()),
            },
        );
        Ok((id, revision))
    })
}

fn approval<'a>(who: &'a Principal, key: &'a str, d: &'a (String, String)) -> ApprovalAtUse<'a> {
    ApprovalAtUse {
        signer: who,
        key,
        grant: MANAGEMENT,
        decision: &d.0,
        act_hash: None,
        revision: &d.1,
        signed_at: now(),
        expires: now() + Duration::seconds(60),
    }
}

fn key_id(w: &Writer<'_>, label: &str) -> String {
    w.store
        .snapshot()
        .unwrap()
        .trust
        .active()
        .unwrap()
        .keys
        .iter()
        .find(|(_, k)| k.name == label)
        .unwrap()
        .0
        .clone()
}

fn signed(w: &mut Writer<'_>, who: &Principal, key: &str, change: Change<'_>) -> Result<Value> {
    let d = decision(w, who, key, &change)?;
    w.change(manage(who), change, Some(approval(who, key, &d)), now())
        .map(|r| r.0)
}

fn admit(w: &mut Writer<'_>, who: &Principal, label: &str) -> String {
    let key = key_id(w, "first");
    let join = pending(w, who, label, Purpose::EnrollClient, false);
    signed(
        w,
        who,
        &key,
        Change::Admit {
            join: &join,
            name: label,
            public_key: &point(label),
        },
    )
    .unwrap()["client"]["id"]
        .as_str()
        .unwrap()
        .into()
}

fn enroll(w: &mut Writer<'_>, who: &Principal, label: &str, hardware: bool) -> String {
    let first = key_id(w, "first");
    let join = pending(w, who, label, Purpose::EnrollConfirmer, hardware);
    signed(
        w,
        who,
        &first,
        Change::Enroll {
            join: &join,
            name: label,
            public_key: &point(label),
            owner: Some(who.client()),
        },
    )
    .unwrap();
    join
}

#[test]
fn invitation_and_admission_have_separate_winners_across_reopen() {
    on_store(|lab, ctx| {
        found(&mut lab.writer(), ctx);
        let who = authenticated(&mut lab.writer(), "primary").unwrap();
        let purpose = Purpose::EnrollClient;
        let invitation = lab
            .writer()
            .invite(ROOT, purpose, now(), now() + Duration::minutes(2))
            .unwrap();
        let results = lab.race(|_, w| w.redeem(PEER, first_contact(&invitation, purpose), now()));
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        let challenge = results.into_iter().find_map(Result::ok).unwrap();
        lab.reopen();
        let results =
            lab.race(|_, w| w.prove(PEER, possession(&challenge, "second", false), now()));
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        let proved = results.into_iter().find_map(Result::ok).unwrap();
        let join = proved["join"].as_str().unwrap();
        let public = point("second");
        let change = || Change::Admit {
            join,
            name: "second",
            public_key: &public,
        };
        let mut w = lab.writer();
        let key = key_id(&w, "first");
        assert!(decision(&mut w, &who, &key, &change()).is_err());
        w.compare(&who, join, fingerprint("second"), now()).unwrap();
        assert!(w.change(manage(&who), change(), None, now()).is_err());
        let d = decision(&mut w, &who, &key, &change()).unwrap();
        let changed = Change::Admit {
            join,
            name: "other",
            public_key: &public,
        };
        assert!(
            w.change(manage(&who), changed, Some(approval(&who, &key, &d)), now())
                .is_err()
        );
        w.store.fault.replace(Some(WriteFault::Write));
        assert!(
            w.change(
                manage(&who),
                change(),
                Some(approval(&who, &key, &d)),
                now()
            )
            .is_err()
        );
        lab.reopen();
        assert_eq!(lab.state().trust.active().unwrap().clients.len(), 1);
        let results = lab.race(|_, w| {
            w.change(
                manage(&who),
                change(),
                Some(approval(&who, &key, &d)),
                now(),
            )
        });
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        let result = results.into_iter().find_map(Result::ok).unwrap().0;
        assert_eq!(result["client"]["id"], challenge["clientId"]);
        lab.reopen();
        let a = lab.state();
        assert_eq!(a.trust.active().unwrap().clients.len(), 2);
        assert!(a.trust.active().unwrap().pending.is_empty());
        let mut w = lab.writer();
        assert!(
            w.change(
                manage(&who),
                change(),
                Some(approval(&who, &key, &d)),
                now()
            )
            .is_err()
        );
        let second = authenticated(&mut w, "second").unwrap();
        assert_eq!(challenge["clientId"], second.client());
        assert!(
            w.redeem(PEER, first_contact(&invitation, purpose), now())
                .is_err()
        );
        lab.absent(&[invitation]);
    });
}

#[test]
fn wrong_purpose_program_expiry_and_comparison_burn_reservations() {
    on_store(|lab, ctx| {
        found(&mut lab.writer(), ctx);
        let who = authenticated(&mut lab.writer(), "primary").unwrap();
        let purpose = Purpose::EnrollClient;
        let mut ids = BTreeSet::new();
        for bad in ["program", "purpose", "expired", "comparison", "signature"] {
            let mut w = lab.writer();
            let code = w
                .invite(ROOT, purpose, now(), now() + Duration::minutes(3))
                .unwrap();
            let challenge = w
                .redeem(PEER, first_contact(&code, purpose), now())
                .unwrap();
            assert!(ids.insert(challenge["clientId"].as_str().unwrap().to_owned()));
            let mut proof = possession(&challenge, "test", false);
            match bad {
                "program" => assert!(w.prove(Peer { program: [9; 20] }, proof, now()).is_err()),
                "purpose" => {
                    proof.proof.purpose = Purpose::EnrollConfirmer;
                    assert!(w.prove(PEER, proof, now()).is_err());
                }
                "expired" => assert!(w.prove(PEER, proof, now() + Duration::seconds(60)).is_err()),
                "signature" => {
                    proof.proof.signature = sign("other", b"");
                    assert!(w.prove(PEER, proof, now()).is_err());
                }
                _ => {
                    let result = w.prove(PEER, proof, now()).unwrap();
                    let id = result["join"].as_str().unwrap();
                    assert!(w.compare(&who, id, fingerprint("other"), now()).is_err());
                    assert!(w.compare(&who, id, fingerprint("test"), now()).is_err());
                }
            }
            lab.reopen();
            assert!(
                lab.writer()
                    .prove(PEER, possession(&challenge, "test", false), now())
                    .is_err()
            );
            assert!(lab.state().trust.active().unwrap().pending.is_empty());
            assert_eq!(lab.state().trust.active().unwrap().clients.len(), 1);
            assert!(ids.is_subset(&lab.state().allocated_ids));
        }
    })
}

#[test]
fn enrollment_vectors_and_negative_proofs() {
    for v in vector("joins.json").as_array().unwrap() {
        let challenge = &v["redeem"]["result"];
        let check = |input: &Value| {
            serde_json::from_value::<Possession>(input.clone())
                .unwrap()
                .verify(challenge.clone(), now())
        };
        assert!(check(&v["prove"]["request"]).is_ok());
        if let Some(cases) = v["negatives"].as_array() {
            for bad in cases {
                assert!(
                    check(&bad["request"])
                        .err()
                        .unwrap()
                        .starts_with(bad["ruleId"].as_str().unwrap())
                )
            }
        }
    }
}

#[test]
fn only_current_peer_and_fresh_proof_can_authenticate_a_request() {
    on_store(|lab, ctx| {
        found(&mut lab.writer(), ctx);
        let mut state = (*lab.state()).clone();
        let a = state.trust.active_mut().unwrap();
        a.controller = "installation".into();
        let mut client = a.clients.pop_first().unwrap().1;
        client.interface = "interface-0001".into();
        client.public_key = point("request");
        a.clients.insert("client".into(), client);
        state
            .objects
            .push(json!({"id":"interface-0001","kind":"Interface","name":"other","state":"ready"}));
        assert!(
            Connection::admitted(Peer { program: [8; 20] }, &state)
                .err()
                .unwrap()
                .contains("Re-admission")
        );
        let vectors = vector("requests.json");
        let negatives = vector("request-negative.json");
        let cases = vectors.as_array().unwrap().iter().map(|v| (v, true)).chain(
            negatives
                .as_array()
                .unwrap()
                .iter()
                .filter(|v| v["ruleId"] == "IFC-032")
                .map(|v| (v, false)),
        );
        for (v, expected) in cases {
            let r = &v["request"];
            let authorization = r["authorization"].as_str().unwrap();
            let envelope: Value = serde_json::from_slice(
                &B64.decode(authorization.strip_prefix("Conduit ").unwrap())
                    .unwrap(),
            )
            .unwrap();
            let mut c = Connection::admitted(PEER, &state).unwrap();
            if v["nonceState"].is_null() || v["nonceState"] == "fresh" {
                c.issued.insert(
                    envelope["nonce"].as_str().unwrap().into(),
                    (now() + Duration::seconds(60), 0),
                );
            }
            let headers = r["headers"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_owned()))
                .collect::<Vec<_>>();
            let request = || Request {
                method: r["method"].as_str().unwrap(),
                path: r["path"].as_str().unwrap(),
                body: r["body"].as_str().unwrap().as_bytes(),
                headers: &headers,
                authorization,
            };
            assert_eq!(
                c.verify(&state, now(), request()).is_ok(),
                expected,
                "{}",
                v["name"]
            );
            assert!(c.verify(&state, now(), request()).is_err());
            assert!(
                Connection::admitted(PEER, &state)
                    .unwrap()
                    .verify(&state, now(), request())
                    .is_err()
            );
        }
    });
}
#[test]
fn freeze_thaw_name_reuse_and_combined_exit_check_live_authority() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let primary = authenticated(&mut w, "primary").unwrap();
        let key = key_id(&w, "first");
        let last = Change::Remove {
            name: "primary",
            client: primary.client(),
            revoke: None,
        };
        assert!(
            w.change(manage(&primary), last, None, now())
                .err()
                .unwrap()
                .contains("last root")
        );
        let id = admit(&mut w, &primary, "second");
        let second = authenticated(&mut w, "second").unwrap();
        let snapshot = w.store.snapshot().unwrap();
        let identity = conduit_controller::access::Identity::Object {
            id: ROOT.into(),
            client: Some(conduit_controller::access::Client {
                id: id.clone(),
                name: "second".into(),
            }),
        };
        assert!(identity.is_current(&snapshot));
        let denied = Management {
            who: &primary,
            subject: ROOT,
            grant: "id-7",
        };
        assert!(
            w.change(denied, Change::Freeze(primary.client()), None, now())
                .err()
                .unwrap()
                .contains("ACC-033")
        );
        let pair = [&primary, &second];
        let results = lab.race(|n, w| {
            w.change(
                manage(pair[n]),
                Change::Freeze(pair[1 - n].client()),
                None,
                now(),
            )
        });
        for r in results {
            assert!(r.err().unwrap().contains("CNF-001"))
        }
        let mut w = lab.writer();
        let reply = w
            .change(manage(&second), Change::Freeze(&id), None, now())
            .unwrap()
            .0;
        assert_eq!(reply["clients"][0]["state"], "frozen");
        assert!(
            authenticated(&mut w, "second")
                .err()
                .unwrap()
                .contains("CLT-004")
        );
        assert!(!identity.is_current(&w.store.snapshot().unwrap()));
        assert!(
            w.change(manage(&primary), Change::Thaw(&id), None, now())
                .is_err()
        );
        signed(&mut w, &primary, &key, Change::Thaw(&id)).unwrap();
        assert!(second.recheck(&w.store.snapshot().unwrap()).is_err());
        let second = authenticated(&mut w, "second").unwrap();
        assert!(identity.is_current(&w.store.snapshot().unwrap()));
        let removal = Change::Remove {
            name: "second",
            client: &id,
            revoke: Some(&key),
        };
        assert!(
            signed(&mut w, &second, &key, removal)
                .err()
                .unwrap()
                .contains("last valid root")
        );
        second.recheck(&w.store.snapshot().unwrap()).unwrap();
        w.change(
            manage(&second),
            Change::Remove {
                name: "second",
                client: &id,
                revoke: None,
            },
            None,
            now(),
        )
        .unwrap();
        let replacement = pending(&mut w, &primary, "other", Purpose::EnrollClient, false);
        let result = signed(
            &mut w,
            &primary,
            &key,
            Change::Admit {
                join: &replacement,
                name: "second",
                public_key: &point("other"),
            },
        )
        .unwrap();
        assert_ne!(result["client"]["id"], id);
        assert!(!identity.is_current(&w.store.snapshot().unwrap()));
        assert!(second.recheck(&w.store.snapshot().unwrap()).is_err());
        assert!(
            w.change(
                manage(&primary),
                Change::Remove {
                    name: "second",
                    client: &id,
                    revoke: None
                },
                None,
                now()
            )
            .err()
            .unwrap()
            .contains("conflict")
        );
        let all = w
            .change(manage(&primary), Change::FreezeInterface, None, now())
            .unwrap()
            .0;
        assert_eq!(all["clients"].as_array().unwrap().len(), 2);
        assert!(primary.recheck(&w.store.snapshot().unwrap()).is_err());
        assert_eq!(
            w.store
                .snapshot()
                .unwrap()
                .trust
                .active()
                .unwrap()
                .valid_roots(),
            1
        );
    });
}

#[test]
fn competing_root_revocations_retain_public_history_and_ownership() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        let join = enroll(&mut w, &who, "other", true);
        let keys = [key_id(&w, "first"), key_id(&w, "other")];
        let revoke = |n: usize| Change::Revoke {
            key: &keys[n],
            reason: "loss",
            since: None,
        };
        assert!(signed(&mut w, &who, &keys[0], revoke(0)).is_err());
        let decisions = [
            decision(&mut w, &who, &keys[1], &revoke(0)).unwrap(),
            decision(&mut w, &who, &keys[0], &revoke(1)).unwrap(),
        ];
        let results = lab.race(|i, w| {
            w.change(
                manage(&who),
                revoke(i),
                Some(approval(&who, &keys[1 - i], &decisions[i])),
                now(),
            )
        });
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        lab.reopen();
        let state = lab.state();
        let a = state.trust.active().unwrap();
        assert_eq!(a.valid_roots(), 1);
        assert_eq!(a.keys.len(), 2);
        let listed = manage(&who).list_confirmers(&state).unwrap();
        assert_eq!(listed["reviews"], json!([]));
        assert_eq!(
            listed["confirmers"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|k| k["status"] == "revoked")
                .count(),
            1
        );
        assert!(!listed.to_string().contains("publicKey"));
        let evidence = lab.writer().evidence(&who, &join).unwrap();
        let item = &evidence["items"][0];
        assert_eq!(item["current"], false);
        let mut payload = item["item"]["value"]["proof"].clone();
        let sig = payload
            .as_object_mut()
            .unwrap()
            .remove("signature")
            .unwrap();
        let bytes = canonical(&json!(["enroll-v1", payload])).unwrap();
        verify(&point("other"), &bytes, sig.as_str().unwrap()).unwrap();
        for v in [&a.notices, &state.records] {
            let text = json!(v).to_string();
            assert!(!text.contains(sig.as_str().unwrap()) && !text.contains(&point("other")));
        }
    })
}

#[test]
fn renewed_codes_replace_the_generation_and_invalidate_a_pending_recovery() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        let codes = found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        let display = recover(&mut w, ctx, &codes[0], false).unwrap();
        assert!(w.change(manage(&who), Change::Renew, None, now()).is_err());
        let key = key_id(&w, "first");
        let d = decision(&mut w, &who, &key, &Change::Renew).unwrap();
        let (result, batch) = w
            .change(
                manage(&who),
                Change::Renew,
                Some(approval(&who, &key, &d)),
                now(),
            )
            .unwrap();
        let private = batch.unwrap();
        assert_eq!(result, json!({"generation":private.generation()}));
        let replacements = receive(&mut w, private);
        assert!(
            w.change(
                manage(&who),
                Change::Renew,
                Some(approval(&who, &key, &d)),
                now()
            )
            .is_err()
        );
        assert!(complete(&mut w, ctx, &display, "next").is_err());
        lab.reopen();
        assert!(recover(&mut lab.writer(), ctx, &codes[1], false).is_err());
        assert!(recover(&mut lab.writer(), ctx, &replacements[0], false).is_ok());
        lab.absent(&codes);
        lab.absent(&replacements);
    });
}

#[test]
fn compromise_includes_the_boundary_but_only_lists_founding_grants() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let primary = authenticated(&mut w, "primary").unwrap();
        let first = key_id(&w, "first");
        enroll(&mut w, &primary, "other", true);
        let other = key_id(&w, "other");
        let second = admit(&mut w, &primary, "second");
        let before = timestamp(now() - Duration::seconds(1));
        let at = timestamp(now());
        let after = timestamp(now() + Duration::seconds(1));
        w.update(|state| {
            for (label, time) in [("before", &before), ("equal", &at), ("after", &after)] {
                let id = fresh(state)?;
                let mut grant = state
                    .objects
                    .iter()
                    .find(|o| o["id"] == MANAGEMENT)
                    .unwrap()
                    .clone();
                grant["id"] = json!(label);
                grant["name"] = json!(label);
                grant["local_name"] = json!(label);
                state.objects.push(grant);
                state.trust.active_mut()?.approvals.insert(
                    id,
                    Approval {
                        revision: label.into(),
                        signer: first.clone(),
                        signed_at: time.clone(),
                        paused: false,
                        founding: false,
                        changes: vec![],
                        grants: BTreeMap::from([(label.into(), time.clone())]),
                    },
                );
            }
            Ok(())
        })
        .unwrap();
        w.change(manage(&primary), Change::Freeze(&second), None, now())
            .err()
            .expect("sole active requester");
        signed(&mut w, &primary, &other, Change::Freeze(&second)).unwrap();
        let revoke = Change::Revoke {
            key: &first,
            reason: "compromise",
            since: None,
        };
        let d = decision(&mut w, &primary, &other, &revoke).unwrap();
        w.change(
            manage(&primary),
            revoke,
            Some(approval(&primary, &other, &d)),
            now() + Duration::seconds(2),
        )
        .unwrap();
        lab.reopen();
        let s = lab.state();
        let a = s.trust.active().unwrap();
        let reviews = a.reviews(ROOT);
        assert_eq!(reviews.len(), 1);
        let review = &reviews[0];
        assert_eq!(review["suspectedSince"], at);
        assert_eq!(review["reviewGrants"].as_array().unwrap().len(), 5);
        let closed = review["closedGrants"].as_array().unwrap();
        assert_eq!(closed.len(), 2);
        for grant in closed {
            assert_eq!(grant["enforcementPending"], false)
        }
        assert_eq!(review["pausedApprovals"].as_array().unwrap().len(), 5);
        assert_eq!(review["changes"].as_array().unwrap().len(), 3);
        for o in s.objects.iter().filter(|o| o["kind"] == "Conduit") {
            assert_eq!(o["open"], o["id"] != "equal" && o["id"] != "after");
        }
        assert_eq!(a.key_status(&a.keys[&other]), "paused");
        assert_eq!(a.client_status(&a.clients[&second]), "paused");
        assert!(a.clients[&second].frozen);
        assert!(
            authenticated(&mut lab.writer(), "second")
                .err()
                .unwrap()
                .contains("CNF-006")
        );
        assert!(
            authenticated(&mut lab.writer(), "primary")
                .err()
                .unwrap()
                .contains("CNF-006")
        );
    })
}

#[test]
fn reopen_checks_the_verified_class_public_point_and_evidence() {
    on_store(|lab, ctx| {
        found(&mut lab.writer(), ctx);
        let original = lab.state();
        for case in ["class", "point", "signature", "installation", "incomplete"] {
            let mut damaged = (*original).clone();
            let a = damaged.trust.active_mut().unwrap();
            let key = a.keys.values_mut().next().unwrap();
            match case {
                "class" => key.class = Class::Software,
                "point" => key.public_key = point("other"),
                "signature" => {
                    a.evidence.get_mut(&key.evidence).unwrap()["proof"]["signature"] =
                        json!(sign("other", b""))
                }
                "installation" => a.controller = "other".into(),
                _ => a.clients.clear(),
            }
            let store = &lab.store.as_ref().unwrap().store;
            store.write_state(&damaged, &BTreeMap::new()).unwrap();
            assert!(store.read().err().unwrap().contains("ACC-037"));
        }
        lab.store
            .as_ref()
            .unwrap()
            .store
            .write_state(&original, &BTreeMap::new())
            .unwrap();
        lab.reopen();
        authenticated(&mut lab.writer(), "primary").unwrap();
    })
}

#[test]
fn a_software_enrollment_cannot_sign_a_root_key_change_or_thaw_its_own_device() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let primary = authenticated(&mut w, "primary").unwrap();
        let other = admit(&mut w, &primary, "second");
        let second = authenticated(&mut w, "second").unwrap();
        let first = key_id(&w, "first");
        enroll(&mut w, &second, "software", false);
        let software = key_id(&w, "software");
        let state = w.store.snapshot().unwrap();
        let a = state.trust.active().unwrap();
        assert!(a.keys[&software].class == Class::Software);
        assert!(
            signed(
                &mut w,
                &primary,
                &software,
                Change::Revoke {
                    key: &first,
                    reason: "loss",
                    since: None
                }
            )
            .err()
            .unwrap()
            .contains("CNF-001")
        );
        let fresh = pending(&mut w, &primary, "third", Purpose::EnrollConfirmer, true);
        let change = Change::Enroll {
            join: &fresh,
            name: "third",
            public_key: &point("third"),
            owner: None,
        };
        assert!(
            signed(&mut w, &primary, &software, change)
                .err()
                .unwrap()
                .contains("CNF-001")
        );
        let duplicate = Change::Enroll {
            join: &fresh,
            name: "software",
            public_key: &point("third"),
            owner: None,
        };
        assert!(
            signed(&mut w, &primary, &first, duplicate)
                .err()
                .unwrap()
                .contains("conflict")
        );
        w.change(manage(&second), Change::Freeze(&other), None, now())
            .unwrap();
        assert!(
            signed(&mut w, &primary, &software, Change::Thaw(&other))
                .err()
                .unwrap()
                .contains("CNF-001")
        );
        signed(&mut w, &primary, &first, Change::Thaw(&other)).unwrap();
        let state = w.store.snapshot().unwrap();
        assert_eq!(state.trust.active().unwrap().valid_roots(), 2);
        assert_eq!(
            manage(&primary).list_clients(&state).unwrap()["clients"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
    })
}

#[test]
fn revoked_or_invalidated_decisions_cannot_spend_after_a_thaw() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let primary = authenticated(&mut w, "primary").unwrap();
        let id = admit(&mut w, &primary, "second");
        let second = authenticated(&mut w, "second").unwrap();
        let key = key_id(&w, "first");
        let d = decision(&mut w, &second, &key, &Change::Renew).unwrap();
        w.change(manage(&second), Change::Freeze(&id), None, now())
            .unwrap();
        signed(&mut w, &primary, &key, Change::Thaw(&id)).unwrap();
        lab.reopen();
        let mut w = lab.writer();
        let second = authenticated(&mut w, "second").unwrap();
        assert!(
            w.change(
                manage(&second),
                Change::Renew,
                Some(approval(&second, &key, &d)),
                now()
            )
            .err()
            .unwrap()
            .contains("CNF-001")
        );
        w.change(
            manage(&second),
            Change::Remove {
                name: "second",
                client: &id,
                revoke: None,
            },
            None,
            now(),
        )
        .unwrap();
        let receipt = w
            .change(
                manage(&primary),
                Change::Freeze(primary.client()),
                None,
                now(),
            )
            .unwrap()
            .0;
        assert_eq!(receipt["clients"][0]["state"], "frozen");
        assert!(primary.recheck(&w.store.snapshot().unwrap()).is_err());
    })
}

fn viewer_path(w: &mut Writer<'_>, subject: &str, grant: &str) {
    w.update(|s| {
        let mut path = s
            .objects
            .iter()
            .find(|p| p["id"] == MANAGEMENT)
            .unwrap()
            .clone();
        path["consumer"] = json!({"kind":"Interface","id":subject});
        path["id"] = json!(grant);
        path["name"] = json!(grant);
        s.objects.extend([
            path,
            json!({"id":subject,"name":subject,"kind":"Interface","state":"ready"}),
        ]);
        s.allocated_ids.extend([grant.into(), subject.into()]);
        Ok(())
    })
    .unwrap();
}

#[test]
fn equal_management_grants_do_not_transfer_rights_and_exit_is_atomic() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let root = authenticated(&mut w, "primary").unwrap();
        let key = key_id(&w, "first");
        let subject = "viewer";
        let grant = "viewer-management";
        viewer_path(&mut w, subject, grant);
        let m = || Management {
            who: &root,
            subject,
            grant: MANAGEMENT,
        };
        let mut client = None;
        let mut enrollment = String::new();
        for (purpose, label) in [
            (Purpose::EnrollClient, "viewer-device"),
            (Purpose::EnrollConfirmer, "viewer-key"),
        ] {
            let token = w
                .invite(subject, purpose, now(), now() + Duration::minutes(3))
                .unwrap();
            let request = serde_json::from_value(json!({"invitation":token,"purpose":purpose,
                "subject":subject,"kind":"device-p256"}))
            .unwrap();
            let challenge = w.redeem(PEER, request, now()).unwrap();
            let result = w
                .prove(PEER, possession(&challenge, label, false), now())
                .unwrap();
            let id = result["join"].as_str().unwrap();
            w.compare(&root, id, fingerprint(label), now()).unwrap();
            let public_key = &point(label);
            let change = if purpose == Purpose::EnrollClient {
                Change::Admit {
                    join: id,
                    name: label,
                    public_key,
                }
            } else {
                enrollment = id.into();
                Change::Enroll {
                    join: id,
                    name: label,
                    public_key,
                    owner: client.as_deref(),
                }
            };
            let d = decision_for(&mut w, m(), &key, &change).unwrap();
            let receipt = w
                .change(m(), change, Some(approval(&root, &key, &d)), now())
                .unwrap()
                .0;
            if purpose == Purpose::EnrollClient {
                client = Some(receipt["client"]["id"].as_str().unwrap().to_string())
            }
        }
        let viewer = authenticated(&mut w, "viewer-device").unwrap();
        let own = || Management {
            who: &viewer,
            subject,
            grant,
        };
        let state = w.store.snapshot().unwrap();
        let foreign = Management {
            who: &viewer,
            subject: ROOT,
            grant,
        };
        assert!(
            foreign
                .list_clients(&state)
                .unwrap_err()
                .contains("CLT-009")
        );
        assert!(
            own()
                .list_confirmers(&state)
                .unwrap()
                .get("reviews")
                .is_none()
        );
        assert!(
            w.evidence(&viewer, &enrollment)
                .unwrap_err()
                .contains("CLT-012")
        );
        assert!(w.evidence(&root, &enrollment).is_ok());
        let id = key_id(&w, "viewer-key");
        let exit = || Change::Remove {
            client: viewer.client(),
            name: "viewer-device",
            revoke: Some(&id),
        };
        w.store.fault.replace(Some(WriteFault::Write));
        assert!(w.change(own(), exit(), None, now()).is_err());
        let state = w.store.snapshot().unwrap();
        viewer.recheck(&state).unwrap();
        assert!(state.trust.active().unwrap().keys[&id].revoked.is_none());
        let receipt = w.change(own(), exit(), None, now()).unwrap().0;
        assert_eq!(receipt.as_object().unwrap().len(), 1);
        assert_eq!(receipt["client"]["id"], viewer.client());
        lab.reopen();
        let state = lab.state();
        assert!(state.trust.active().unwrap().keys[&id].revoked.is_some());
        assert!(viewer.recheck(&state).is_err());
        root.recheck(&state).unwrap();
    })
}

#[test]
fn admitted_key_material_is_blocked_but_unrelated_values_are_not() {
    use p256::pkcs8::{EncodePrivateKey, LineEnding};
    on_store(|lab, ctx| {
        found(&mut lab.writer(), ctx);
        let state = lab.state();
        let fixture = signer("primary");
        let encoding = fixture.to_pkcs8_pem(LineEnding::LF).unwrap();
        assert!(client_material(&state, &encoding));
        assert!(client_material(&state, encoding.trim()));
        assert!(client_material(&state, &B64.encode(fixture.to_bytes())));
        assert!(!client_material(
            &state,
            &B64.encode(signer("independent").to_bytes())
        ));
        assert!(!client_material(&state, "synthetic-value"));
    })
}

#[test]
fn a_writer_without_a_receiver_cannot_publish_work() {
    let mut lab = Lab::new(crate::store_checks::selected().0);
    let mut writer = lab.writer();
    let result = writer.update_with_store(None, |trial, _, _| {
        trial.external_intents.push(json!({"kind":"cancel"}));
        Ok(())
    });
    assert!(result.unwrap_err().starts_with("IFC-064"));
}
