//! IFC-064 row 14. Exercise the signed issuer, private reader and both join steps.
use super::*;
use signed_act::{answer, operation, proof, signature};

fn invite() -> Operation {
    operation("invite-client.v1", json!({"interface":"root"}))
}
fn request<'a>(ctx: &'a Context, who: &'a Principal, op: &'a Operation) -> Confirmation<'a> {
    Confirmation {
        context: ctx,
        who,
        operation: op,
        key: None,
    }
}
fn approve(w: &mut Writer<'_>, ctx: &Context, who: &Principal, op: &Operation) -> Value {
    let issue = w.ask(request(ctx, who, op), now()).unwrap();
    let fields = answer(&issue, &key_id(w, "first"), "first", "approve");
    w.answer(ctx, who, fields, now()).unwrap();
    issue
}
fn issue(w: &mut Writer<'_>, ctx: &Context, who: &Principal) -> Value {
    let op = invite();
    let approved = approve(w, ctx, who, &op);
    let receipt = w
        .execute(request(ctx, who, &op), proof(&approved), None, now())
        .unwrap()
        .output;
    json!({"invitationId":receipt["invitationId"]})
}
fn read(w: &mut Writer<'_>, who: &Principal, id: &Value) -> String {
    let result = w.private_evidence(who, id, now()).unwrap();
    assert_eq!(result.as_object().unwrap().len(), 1);
    result["invitation"]
        .as_str()
        .filter(|code| !code.is_empty())
        .unwrap()
        .to_owned()
}
fn reserve(w: &mut Writer<'_>, code: &str) -> Value {
    w.redeem(PEER, first_contact(code, Purpose::EnrollClient), now())
        .unwrap()
}

#[test]
fn signed_lifetime_runs_from_challenge_and_retry_only_returns_receipt() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        enroll(&mut w, &who, "software", false);
        let op = invite();
        let req = || Confirmation {
            key: Some("invite"),
            ..request(ctx, &who, &op)
        };
        for bad in [
            json!({}),
            json!({"interface":"root","extra":false}),
            json!({"interface":ROOT}),
        ] {
            let changed = operation("invite-client.v1", bad);
            assert!(w.ask(request(ctx, &who, &changed), now()).is_err());
        }
        for v in [json!(0), json!(601), json!(2.5), json!("10"), Value::Null] {
            let mut changed = invite();
            changed.inputs["lifetimeSeconds"] = v;
            assert!(
                w.ask(request(ctx, &who, &changed), now())
                    .unwrap_err()
                    .starts_with("OPS-023")
            );
        }
        assert!(
            w.execute(req(), None, None, now())
                .err()
                .unwrap()
                .starts_with("CNF-001")
        );
        let challenge = w.ask(req(), now()).unwrap();
        assert_eq!(challenge["challenge"]["requiredKeyClass"], "any");
        let at = now() + Duration::seconds(12);
        let fields = answer(&challenge, &key_id(&w, "software"), "software", "approve");
        w.answer(ctx, &who, fields, at).unwrap();
        let mut changed = invite();
        changed.inputs["lifetimeSeconds"] = json!(600);
        let other = Confirmation {
            key: Some("invite"),
            ..request(ctx, &who, &changed)
        };
        assert!(
            w.execute(other, proof(&challenge), None, at)
                .err()
                .unwrap()
                .starts_with("CNF-001")
        );
        let receipt = w
            .execute(req(), proof(&challenge), Some("invitation-receipt"), at)
            .unwrap();
        let id = receipt.output["invitationId"].as_str().unwrap();
        assert_eq!(
            receipt.output,
            json!({"invitationId":id,"interfaceId":ROOT,
            "expires":timestamp(now()+Duration::seconds(300))})
        );
        let reference = json!({"invitationId":id});
        let handoff = w.private_evidence(&who, &reference, at).unwrap();
        let code = handoff["invitation"].as_str().unwrap().to_owned();
        let lookup = task::lookup(
            &w.store.snapshot().unwrap(),
            ctx,
            &who,
            &json!({"correlation":"invitation-receipt"}),
            at,
        )
        .unwrap();
        assert_eq!(lookup["result"]["outputs"], receipt.output);
        assert!(!lookup.to_string().contains(&code));
        let prior = w
            .execute(req(), None, None, at + Duration::seconds(3))
            .unwrap();
        assert_eq!(prior.invocation, receipt.invocation);
        assert_eq!(prior.output, receipt.output);
        lab.reopen();
        assert!(lab.writer().private_evidence(&who, &reference, at).is_err());
        let prior = lab.writer().execute(req(), None, None, at).unwrap();
        assert_eq!(prior.output, receipt.output);
        assert_eq!(lab.state().invocations.len(), 1);
        assert!(
            lab.writer()
                .redeem(
                    PEER,
                    first_contact(&code, Purpose::EnrollClient),
                    now() + Duration::seconds(300)
                )
                .unwrap_err()
                .starts_with("CLT-010")
        );
        lab.absent(&[code]);
    })
}

#[test]
fn one_private_read_then_compare_and_sign_a_separate_admission() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let root = authenticated(&mut w, "primary").unwrap();
        admit(&mut w, &root, "sibling");
        let sibling = authenticated(&mut w, "sibling").unwrap();
        let op = invite();
        let issuance = approve(&mut w, ctx, &root, &op);
        let issued = w
            .execute(request(ctx, &root, &op), proof(&issuance), None, now())
            .unwrap();
        let id = json!({"invitationId":issued.output["invitationId"]});
        let denied = w
            .private_evidence(&root, &json!({"invitationId":"unknown"}), now())
            .unwrap_err();
        assert!(denied.starts_with("PND-017"));
        assert_eq!(
            w.private_evidence(&sibling, &id, now()).unwrap_err(),
            denied
        );
        let mut extra = id.clone();
        extra["issuanceId"] = json!("extra");
        assert!(
            w.private_evidence(&root, &extra, now())
                .unwrap_err()
                .starts_with("IFC-068")
        );
        let reads = lab.race(|_, w| w.private_evidence(&root, &id, now()));
        assert_eq!(reads.iter().filter(|r| r.is_ok()).count(), 1);
        let code = reads.into_iter().find_map(Result::ok).unwrap()["invitation"]
            .as_str()
            .unwrap()
            .to_owned();
        let mut w = lab.writer();
        assert_eq!(w.private_evidence(&root, &id, now()).unwrap_err(), denied);
        let r = reserve(&mut w, &code);
        assert!(
            w.redeem(PEER, first_contact(&code, Purpose::EnrollClient), now())
                .is_err()
        );
        let j = w
            .prove(PEER, possession(&r, "fresh", false), now())
            .unwrap();
        assert!(
            w.prove(PEER, possession(&r, "fresh", false), now())
                .is_err()
        );
        let admission = operation(
            "admit-client.v1",
            json!({"interface":"root","name":"fresh",
            "deviceKind":"device-p256","publicKey":point("fresh"),"join":j["join"]}),
        );
        let req = || request(ctx, &root, &admission);
        assert!(w.ask(req(), now()).unwrap_err().starts_with("CLT-010"));
        let enrollment = json!({"enrollment":j["join"]});
        let evidence = w.private_evidence(&root, &enrollment, now()).unwrap();
        assert_eq!(
            evidence["items"][0]["item"]["value"],
            json!({"interfaceId":ROOT,"clientId":r["clientId"],
            "kind":"device-p256","publicKey":point("fresh")})
        );
        assert_eq!(
            evidence["items"][1]["item"]["value"],
            &digest(B64.decode(point("fresh")).unwrap())[..8]
        );
        assert!(w.ask(request(ctx, &sibling, &admission), now()).is_err());
        assert!(w.execute(req(), None, None, now()).is_err());
        assert!(
            w.execute(req(), proof(&issuance), None, now())
                .err()
                .unwrap()
                .starts_with("CNF-001")
        );
        let challenge = approve(&mut w, ctx, &root, &admission);
        let receipt = w.execute(req(), proof(&challenge), None, now()).unwrap();
        assert_eq!(receipt.output["client"]["id"], r["clientId"]);
        assert!(w.ask(req(), now()).is_err());
        assert!(authenticated(&mut w, "fresh").is_ok());
        assert!(
            !w.private_evidence(&root, &enrollment, now())
                .unwrap()
                .to_string()
                .contains(&code)
        );
        lab.absent(&[code]);
    })
}

#[test]
fn replacement_voids_reservation_pending_join_and_stale_authority() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let root = authenticated(&mut w, "primary").unwrap();
        let op = invite();
        let req = || request(ctx, &root, &op);
        let stale = approve(&mut w, ctx, &root, &op);
        let first = issue(&mut w, ctx, &root);
        assert!(
            w.execute(req(), proof(&stale), None, now())
                .err()
                .unwrap()
                .starts_with("CNF-001")
        );
        let next = issue(&mut w, ctx, &root);
        assert!(w.private_evidence(&root, &first, now()).is_err());
        let code = read(&mut w, &root, &next);
        let r = reserve(&mut w, &code);
        let renewed = issue(&mut w, ctx, &root);
        assert!(
            w.prove(PEER, possession(&r, "new", false), now())
                .unwrap_err()
                .starts_with("CLT-010")
        );
        let another = read(&mut w, &root, &renewed);
        assert!(code != another);
        let r = reserve(&mut w, &another);
        let join = w.prove(PEER, possession(&r, "new", false), now()).unwrap();
        let evidence = json!({"enrollment":join["join"]});
        assert!(w.private_evidence(&root, &evidence, now()).is_ok());
        let last = issue(&mut w, ctx, &root);
        assert!(w.private_evidence(&root, &evidence, now()).is_err());
        assert!(lab.state().trust.active().unwrap().pending.is_empty());
        lab.reopen();
        assert!(lab.writer().private_evidence(&root, &last, now()).is_err());
        let final_id = issue(&mut lab.writer(), ctx, &root);
        assert_ne!(final_id, last);
        lab.absent(&[code, another]);
    })
}

#[test]
fn expiry_revocation_and_wrong_binding_refuse_without_authority() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let root = authenticated(&mut w, "primary").unwrap();
        let mut op = invite();
        op.inputs["lifetimeSeconds"] = json!(1);
        let challenge = approve(&mut w, ctx, &root, &op);
        let end = now() + Duration::seconds(1);
        assert_eq!(challenge["challenge"]["expires"], timestamp(end));
        assert!(
            w.execute(request(ctx, &root, &op), proof(&challenge), None, end)
                .err()
                .unwrap()
                .starts_with("CNF-001")
        );
        op.inputs["lifetimeSeconds"] = json!(600);
        let approved = approve(&mut w, ctx, &root, &op);
        let receipt = w
            .execute(request(ctx, &root, &op), proof(&approved), None, now())
            .unwrap()
            .output;
        let id = json!({"invitationId":receipt["invitationId"]});
        assert!(
            w.private_evidence(&root, &id, now() + Duration::seconds(600))
                .unwrap_err()
                .starts_with("PND-017")
        );
        for (subject, purpose) in [
            ("unrelated", Purpose::EnrollClient),
            (ROOT, Purpose::EnrollConfirmer),
        ] {
            let id = issue(&mut w, ctx, &root);
            let code = read(&mut w, &root, &id);
            let contact = serde_json::from_value(json!({"invitation":code,"subject":subject,
                "purpose":purpose,"kind":"device-p256"}))
            .unwrap();
            assert!(
                w.redeem(PEER, contact, now())
                    .unwrap_err()
                    .starts_with("CLT-010")
            );
        }
        let id = issue(&mut w, ctx, &root);
        let pending = approve(&mut w, ctx, &root, &op);
        w.update(|state| {
            state
                .objects
                .iter_mut()
                .find(|o| o["id"] == MANAGEMENT)
                .unwrap()["open"] = json!(false);
            Ok(())
        })
        .unwrap();
        assert!(
            w.private_evidence(&root, &id, now())
                .unwrap_err()
                .starts_with("PND-017")
        );
        assert!(
            w.execute(request(ctx, &root, &op), proof(&pending), None, now())
                .is_err()
        );
    })
}

#[test]
fn simultaneous_replacement_wins_even_if_redemption_or_proof_commits_first() {
    on_store(|lab, ctx| {
        found(&mut lab.writer(), ctx);
        let root = authenticated(&mut lab.writer(), "primary").unwrap();
        let op = invite();
        for prove in [false, true] {
            let mut w = lab.writer();
            let id = issue(&mut w, ctx, &root);
            let code = read(&mut w, &root, &id);
            let reservation = prove.then(|| reserve(&mut w, &code));
            let replacement = approve(&mut w, ctx, &root, &op);
            let results = lab.race(|n, w| {
                if n == 0 {
                    w.execute(request(ctx, &root, &op), proof(&replacement), None, now())
                        .map(|e| e.output)
                } else if let Some(r) = &reservation {
                    w.prove(PEER, possession(r, "race", false), now())
                } else {
                    w.redeem(PEER, first_contact(&code, Purpose::EnrollClient), now())
                }
            });
            let next = results[0].as_ref().unwrap();
            if let Err(why) = &results[1] {
                assert!(why.starts_with("CLT-010"))
            }
            let s = lab.state();
            let a = s.trust.active().unwrap();
            assert_eq!(a.invitations.len(), 1);
            assert_eq!(a.clients.len(), 1);
            assert!(a.pending.is_empty());
            let live = a.invitations.values().next().unwrap();
            assert_eq!(live.issuance.as_ref().unwrap().id, next["invitationId"]);
            assert!(live.challenge.is_none());
            if let Ok(first) = &results[1] {
                if prove {
                    assert!(
                        lab.writer()
                            .private_evidence(&root, &json!({"enrollment":first["join"]}), now())
                            .is_err()
                    );
                } else {
                    assert!(
                        lab.writer()
                            .prove(PEER, possession(first, "race", false), now())
                            .is_err()
                    );
                }
            }
            lab.absent(&[code]);
        }
    })
}

#[test]
fn delegate_requests_root_signs_and_only_the_requesting_client_reads() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let root = authenticated(&mut w, "primary").unwrap();
        let key = key_id(&w, "first");
        let subject = "viewer";
        let grant = "viewer-management";
        viewer_path(&mut w, subject, grant);
        let token = w
            .invite(
                subject,
                Purpose::EnrollClient,
                now(),
                now() + Duration::minutes(3),
            )
            .unwrap();
        let first = serde_json::from_value(json!({"invitation":token,"purpose":"enroll-client",
            "subject":subject,"kind":"device-p256"}))
        .unwrap();
        let r = w.redeem(PEER, first, now()).unwrap();
        let j = w
            .prove(PEER, possession(&r, "viewer-device", false), now())
            .unwrap();
        let join = j["join"].as_str().unwrap();
        w.compare(&root, join, fingerprint("viewer-device"), now())
            .unwrap();
        let m = || Management {
            who: &root,
            subject,
            grant: MANAGEMENT,
        };
        let change = Change::Admit {
            join,
            name: "viewer-device",
            public_key: &point("viewer-device"),
        };
        let d = decision_for(&mut w, m(), &key, &change).unwrap();
        w.change(m(), change, Some(approval(&root, &key, &d)), now())
            .unwrap();
        let viewer = authenticated(&mut w, "viewer-device").unwrap();
        let op = operation("invite-client.v1", json!({"interface":subject}));
        assert!(
            w.ask(request(ctx, &root, &op), now())
                .unwrap_err()
                .starts_with("CLT-009")
        );
        assert!(
            w.ask(request(ctx, &viewer, &invite()), now())
                .unwrap_err()
                .starts_with("CLT-009")
        );
        let req = || request(ctx, &viewer, &op);
        let challenge = w.ask(req(), now()).unwrap();
        let mut fields = answer(&challenge, &key, "first", "approve");
        assert!(w.answer(ctx, &viewer, fields.clone(), now()).is_err());
        fields["client"] = json!(root.client());
        signature(&mut fields, "first", "answer-v1");
        let set_open = |w: &mut Writer<'_>, id: &str, open: bool| {
            w.update(|state| {
                state.objects.iter_mut().find(|o| o["id"] == id).unwrap()["open"] = json!(open);
                Ok(())
            })
            .unwrap()
        };
        for path in [grant, MANAGEMENT] {
            set_open(&mut w, path, false);
            assert!(w.answer(ctx, &root, fields.clone(), now()).is_err());
            set_open(&mut w, path, true);
        }
        w.answer(ctx, &root, fields, now()).unwrap();
        for path in [grant, MANAGEMENT] {
            set_open(&mut w, path, false);
            assert!(w.execute(req(), proof(&challenge), None, now()).is_err());
            set_open(&mut w, path, true);
        }
        let receipt = w
            .execute(req(), proof(&challenge), None, now())
            .unwrap()
            .output;
        assert_eq!(receipt["interfaceId"], subject);
        let state = w.store.snapshot().unwrap();
        let ended = &state
            .records
            .iter()
            .rev()
            .find(|r| r["type"] == "invocation-ended")
            .unwrap()["data"];
        assert_eq!(ended["requester"], viewer.client());
        assert_eq!(ended["interface"], subject);
        assert_eq!(ended["approver"], root.interface());
        assert_eq!(ended["keyId"], key);
        assert!(ended["revisions"].get(grant).is_some());
        assert!(ended["revisions"].get(MANAGEMENT).is_some());
        let id = json!({"invitationId":receipt["invitationId"]});
        assert!(
            w.private_evidence(&root, &id, now())
                .unwrap_err()
                .starts_with("PND-017")
        );
        let code = read(&mut w, &viewer, &id);
        let first = serde_json::from_value(json!({"invitation":code,"purpose":"enroll-client",
            "subject":subject,"kind":"device-p256"}))
        .unwrap();
        let r = w.redeem(PEER, first, now()).unwrap();
        let j = w
            .prove(PEER, possession(&r, "check", false), now())
            .unwrap();
        let enrollment = json!({"enrollment":j["join"]});
        assert!(
            w.private_evidence(&viewer, &enrollment, now())
                .unwrap_err()
                .starts_with("PND-017")
        );
        assert!(w.private_evidence(&root, &enrollment, now()).is_ok());
        lab.absent(&[code]);
    })
}

#[test]
fn foreign_installation_frozen_reader_and_failed_comparison_have_no_continuation() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let root = authenticated(&mut w, "primary").unwrap();
        admit(&mut w, &root, "sibling");
        let other = authenticated(&mut w, "sibling").unwrap();
        let id = issue(&mut w, ctx, &root);
        let code = read(&mut w, &root, &id);
        w.update(|state| {
            let a = state.trust.active_mut()?;
            let i = a.invitations.get_mut(&digest(&code)).unwrap();
            i.issuance.as_mut().unwrap().installation = "foreign".into();
            Ok(())
        })
        .unwrap();
        assert!(
            w.redeem(PEER, first_contact(&code, Purpose::EnrollClient), now())
                .unwrap_err()
                .starts_with("CLT-010")
        );
        let id = issue(&mut w, ctx, &root);
        let code = read(&mut w, &root, &id);
        let r = reserve(&mut w, &code);
        let j = w
            .prove(PEER, possession(&r, "another", false), now())
            .unwrap();
        let enrollment = json!({"enrollment":j["join"]});
        w.private_evidence(&root, &enrollment, now()).unwrap();
        let wrong = operation(
            "admit-client.v1",
            json!({"interface":"root","name":"another",
            "deviceKind":"device-p256","publicKey":point("different"),"join":j["join"]}),
        );
        assert!(
            w.ask(request(ctx, &other, &wrong), now())
                .unwrap_err()
                .starts_with("CLT-010")
        );
        assert!(w.private_evidence(&root, &enrollment, now()).is_ok());
        assert!(
            w.ask(request(ctx, &root, &wrong), now())
                .unwrap_err()
                .starts_with("CLT-010")
        );
        assert!(w.private_evidence(&root, &enrollment, now()).is_err());
        let id = issue(&mut w, ctx, &root);
        let freeze = operation(
            "freeze-client.v1",
            json!({"interface":"root","clientId":root.client()}),
        );
        w.execute(request(ctx, &root, &freeze), None, None, now())
            .unwrap();
        assert!(
            w.private_evidence(&root, &id, now())
                .unwrap_err()
                .starts_with("CLT-004")
        );
        assert!(
            w.private_evidence(&other, &id, now())
                .unwrap_err()
                .starts_with("PND-017")
        );
        assert_eq!(
            lab.state().trust.active().unwrap().notices.last().unwrap()["outcome"],
            "refused"
        );
        lab.absent(&[code]);
    })
}

#[test]
fn management_inventory_lists_each_once_and_publishes_the_guest_operations() {
    on_store(|lab, ctx| {
        found(&mut lab.writer(), ctx);
        let state = lab.state();
        let view = conduit_controller::access::PublicationView::new(&state, ctx);
        let exports = [
            "freeze-client.v1",
            "unfreeze-client.v1",
            "freeze-interface.v1",
            "list-clients.v1",
            "change-steward.v1",
            "enroll-confirmer.v1",
            "list-confirmers.v1",
            "revoke-confirmer.v1",
            "renew-codes.v1",
            "transfer-root.v1",
            "resume-approval.v1",
            "invite-client.v1",
            "admit-machine.v1",
            "refuse-machine.v1",
        ];
        let ids = exports.map(|op| json!(format!("{}#{op}", ctx.core_package)));
        let manifest = ctx.builtin.as_ref().unwrap().manifest.as_ref().unwrap();
        for list in [
            &manifest["implementations"]["controller"]["implements"],
            &ctx.templates["root-management"]["spec"]["operations"],
            &ctx.core_environment.scopes["core"].contracts["object-management.v1"]["spec"]["operations"],
        ] {
            let names = list.as_array().unwrap();
            assert!(names.ends_with(&ids));
            for id in &ids {
                assert_eq!(names.iter().filter(|name| *name == id).count(), 1);
            }
        }
        for id in ids {
            let op = id.as_str().unwrap();
            assert!(conduit_controller::access::current_management_grant(
                &state,
                ROOT,
                MANAGEMENT,
                op.split_once('#').unwrap().1
            ));
            let (publication, decision) =
                conduit_controller::schemas::publish(&view, ROOT, MANAGEMENT, op, ctx).unwrap();
            if op.ends_with("#admit-machine.v1") || op.ends_with("#refuse-machine.v1") {
                assert!(publication["tool"].is_object(), "{publication}");
                assert_eq!(
                    publication["tool"]["inputSchema"]["required"],
                    json!(["action"])
                );
            } else {
                assert!(publication["tool"].is_null());
                assert_eq!(decision.action, "omit-unavailable-tool");
            }
        }
    })
}

#[test]
fn a_failed_store_commit_cannot_publish_replace_or_disclose() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let root = authenticated(&mut w, "primary").unwrap();
        let first = issue(&mut w, ctx, &root);
        let op = invite();
        let challenge = approve(&mut w, ctx, &root, &op);
        let before = w.store.snapshot().unwrap();
        w.store.fault.replace(Some(WriteFault::Write));
        assert!(
            w.execute(request(ctx, &root, &op), proof(&challenge), None, now())
                .is_err()
        );
        assert_eq!(before, w.store.snapshot().unwrap());
        let code = read(&mut w, &root, &first);
        let receipt = w
            .execute(request(ctx, &root, &op), proof(&challenge), None, now())
            .unwrap();
        assert!(
            w.redeem(PEER, first_contact(&code, Purpose::EnrollClient), now())
                .is_err()
        );
        let id = json!({"invitationId":receipt.output["invitationId"]});
        let before = w.store.snapshot().unwrap();
        w.store.fault.replace(Some(WriteFault::Write));
        assert!(w.private_evidence(&root, &id, now()).is_err());
        assert_eq!(before, w.store.snapshot().unwrap());
        let next = read(&mut w, &root, &id);
        assert!(next != code);
        assert!(w.private_evidence(&root, &id, now()).is_err());
        lab.absent(&[code, next]);
    })
}

pub(super) fn delegated(
    w: &mut Writer<'_>,
    root: &Principal,
    key: &str,
    subject: &str,
    label: &str,
) -> Principal {
    let token = w
        .invite(
            subject,
            Purpose::EnrollClient,
            now(),
            now() + Duration::minutes(3),
        )
        .unwrap();
    let first = serde_json::from_value(json!({"invitation":token,"purpose":"enroll-client",
            "subject":subject,"kind":"device-p256"}))
    .unwrap();
    let r = w.redeem(PEER, first, now()).unwrap();
    let j = w.prove(PEER, possession(&r, label, false), now()).unwrap();
    let join = j["join"].as_str().unwrap();
    w.compare(root, join, fingerprint(label), now()).unwrap();
    let m = || Management {
        who: root,
        subject,
        grant: MANAGEMENT,
    };
    let change = Change::Admit {
        join,
        name: label,
        public_key: &point(label),
    };
    let d = decision_for(w, m(), key, &change).unwrap();
    w.change(m(), change, Some(approval(root, key, &d)), now())
        .unwrap();

    authenticated(w, label).unwrap()
}

#[test]
fn action_evidence_filters_each_issuance_at_read_and_release() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let root = authenticated(&mut w, "primary").unwrap();
        let key = key_id(&w, "first");
        viewer_path(&mut w, "viewer", "viewer-management");
        viewer_path(&mut w, "other", "other-management");
        let first = delegated(&mut w, &root, &key, "viewer", "phone");
        let sibling = delegated(&mut w, &root, &key, "viewer", "tablet");
        let other = delegated(&mut w, &root, &key, "other", "desktop");
        let request = json!({"action":"device-action"});
        let past = json!({"action":"device-action","issuanceId":"issuance-a"});
        let prefix = "https://example.invalid/";
        let issued = |id: &str, who: &Principal, page: &str, code: &str| ProtectedItem::Device {
            issuance: id.into(),
            initiator: who.interface().into(),
            attempt: format!("sign-in-{page}"),
            pinned_login: format!("pinned#login.v1/{page}"),
            verification_page: format!("{prefix}{page}"),
            code: code.into(),
            current: true,
        };
        w.update(|s|{
            s.trust.active_mut()?.protected.insert("device-action".into(),vec![
                issued("issuance-a",&first,"old","TEST-OLD"),
                ProtectedItem::Machine{item:json!({"kind":"fingerprint","where":"machine","proves":"identity","value":"TEST-PRINT"}),current:true}
            ]);
            Ok(())
        }).unwrap();
        let read = |w: &mut Writer<'_>, who: &Principal, query: &Value| {
            w.private_evidence(who, query, now())
        };
        let before = read(&mut w, &first, &request).unwrap();
        assert_eq!(before["items"].as_array().unwrap().len(), 1);
        assert_eq!(before["items"][0]["current"], true);
        let guard = reads::Read::evidence(&request, &before).unwrap().unwrap();
        assert_eq!(read(&mut w, &sibling, &request).unwrap(), before);
        let denied = read(&mut w, &other, &request).unwrap_err();
        assert!(denied.starts_with("PND-017") && denied.contains("No repair"));
        assert_eq!(
            read(&mut w, &other, &json!({"action":"missing"})).unwrap_err(),
            denied
        );
        w.update(|s| {
            let items = s
                .trust
                .active_mut()?
                .protected
                .get_mut("device-action")
                .unwrap();
            let ProtectedItem::Device { current, .. } = &mut items[0] else {
                panic!()
            };
            *current = false;
            items.push(issued("issuance-b", &other, "new", "TEST-NEW"));
            Ok(())
        })
        .unwrap();
        assert!(
            guard
                .check(&w.store.snapshot().unwrap(), ctx, &first, now())
                .is_err()
        );
        lab.reopen();
        let mut w = lab.writer();
        let history = read(&mut w, &sibling, &past).unwrap();
        assert_eq!(
            history["items"][0]["verificationPage"],
            "https://example.invalid/old"
        );
        assert_eq!(history["items"][0]["current"], false);
        assert_eq!(history["items"][0]["item"]["value"], "TEST-OLD");
        assert_eq!(read(&mut w, &first, &request).unwrap(), history);
        assert_eq!(read(&mut w, &other, &past).unwrap_err(), denied);
        let current = read(&mut w, &other, &request).unwrap();
        assert_eq!(current["items"].as_array().unwrap().len(), 1);
        assert_eq!(current["items"][0]["item"]["value"], "TEST-NEW");
        let all = read(&mut w, &root, &request).unwrap();
        assert_eq!(all["items"].as_array().unwrap().len(), 3);
        assert_eq!(all["items"][1]["item"]["value"], "TEST-PRINT");
        let snap = w.store.snapshot().unwrap();
        let audit = &snap.trust.active().unwrap().notices;
        let evidence = audit
            .iter()
            .filter(|v| v["rule"] == "PND-017" && v["pendingAction"] == "device-action")
            .count();
        assert_eq!(evidence, 8);
        assert!(!json!(audit).to_string().contains("TEST-"));
        w.update(|s| {
            s.trust
                .active_mut()?
                .clients
                .get_mut(first.client())
                .unwrap()
                .frozen = true;
            Ok(())
        })
        .unwrap();
        assert!(
            read(&mut w, &first, &past)
                .unwrap_err()
                .starts_with("CLT-004")
        );
        assert_eq!(read(&mut w, &sibling, &past).unwrap(), history);
    })
}

#[test]
fn a_root_client_enrolls_its_own_hardware_in_the_same_admission() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let root = authenticated(&mut w, "primary").unwrap();
        for hardware in [false, true] {
            let receipt = issue(&mut w, ctx, &root);
            let code = read(&mut w, &root, &receipt);
            let r = reserve(&mut w, &code);
            let mut other = r.clone();
            other["purpose"] = json!("enroll-confirmer");
            let mut body = json!(possession(&r, "attached", false));
            body["confirmer"] = json!(possession(&other, "attached-sign", hardware));
            let joined = w.prove(PEER, serde_json::from_value(body).unwrap(), now());
            if !hardware {
                assert!(joined.is_err());
                continue;
            }
            let join = joined.unwrap()["join"].clone();
            let evidence = w
                .private_evidence(&root, &json!({"enrollment":join}), now())
                .unwrap();
            assert!(
                evidence["items"][0]["item"]["value"]["confirmer"]["publicKey"]
                    == point("attached-sign")
            );
            let admission = operation(
                "admit-client.v1",
                json!({"interface":"root","name":"attached",
                "deviceKind":"device-p256","publicKey":point("attached"),"join":join}),
            );
            let challenge = approve(&mut w, ctx, &root, &admission);
            assert_ne!(challenge["challenge"]["requiredKeyClass"], "any");
            w.execute(
                request(ctx, &root, &admission),
                proof(&challenge),
                None,
                now(),
            )
            .unwrap();
        }
        lab.reopen();
        let mut w = lab.writer();
        let who = authenticated(&mut w, "attached").unwrap();
        let key = key_id(&w, "attached");
        let state = w.store.snapshot().unwrap();
        let a = state.trust.active().unwrap();
        assert_eq!(a.keys[&key].owner.as_deref(), Some(who.client()));
        assert_eq!(a.keys[&key].enrollment, a.clients[who.client()].admission);
        let op = operation("renew-codes.v1", json!({}));
        let req = || request(ctx, &who, &op);
        let issue = w.ask(req(), now()).unwrap();
        w.answer(
            ctx,
            &who,
            answer(&issue, &key, "attached-sign", "approve"),
            now(),
        )
        .unwrap();
        assert!(
            w.execute(req(), proof(&issue), None, now())
                .unwrap()
                .codes
                .is_some()
        );
    })
}

#[test]
fn founded_client_evidence_notice_matches_the_live_writer() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let root = authenticated(&mut w, "primary").unwrap();
        let mut state = (*w.store.snapshot().unwrap()).clone();

        let id = issue(&mut w, ctx, &root);
        let code = read(&mut w, &root, &id);
        let challenge = reserve(&mut w, &code);
        let pending = w
            .prove(PEER, possession(&challenge, "guest", false), now())
            .unwrap();
        w.private_evidence(&root, &json!({"enrollment":pending["join"]}), now())
            .unwrap();
        let live = w.store.snapshot().unwrap();
        let mut expected = live.trust.active().unwrap().notices.last().unwrap().clone();
        assert_eq!(expected["enrollment"], pending["join"]);

        let ids = json!({"client":root.client(),"key":key_id(&w,"first"),"interface":ROOT,"controller":input()["trustDomain"]});
        let mut clients =
            portable::Clients::fixture(&ids, PEER, signer("primary"), signer("first"));
        let draws = (1..=64).map(|i| format!("call-{i}")).collect();
        let receipt = clients
            .exchange(ctx, &timestamp(now()), 0, draws)
            .unwrap()
            .admit(&mut state, "root", "guest")
            .unwrap();
        let a = state.trust.active().unwrap();
        let notice = a.notices.iter().rfind(|n| n["rule"] == "PND-017").unwrap();
        // The two joins allocate different IDs. Match each to its own enrollment.
        let client = receipt["client"]["id"].as_str().unwrap();
        expected["enrollment"] = json!(a.clients[client].evidence);
        assert_eq!(notice, &expected);
    });
}

#[test]
fn founded_client_rejects_substitutions_before_dispatch_even_after_reopen() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let root = authenticated(&mut w, "primary").unwrap();
        for bad in [
            "subject",
            "purpose",
            "key",
            "signature",
            "expired",
            "comparison",
            "issuance",
        ] {
            let mut w = lab.writer();
            let op = invite();
            let issued = approve(&mut w, ctx, &root, &op);
            let output = w
                .execute(request(ctx, &root, &op), proof(&issued), None, now())
                .unwrap()
                .output;
            let code = read(
                &mut w,
                &root,
                &json!({"invitationId":output["invitationId"]}),
            );
            let challenge = reserve(&mut w, &code);
            let mut response = possession(&challenge, "guest", false);
            let before = w.store.snapshot().unwrap();
            let mut at = now();
            match bad {
                "subject" | "purpose" => {
                    let mut changed = challenge.clone();
                    changed[bad] = if bad == "subject" {
                        json!("another")
                    } else {
                        json!("enroll-confirmer")
                    };
                    response = possession(&changed, "guest", false);
                }
                "key" => response.proof.public_key = point("another"),
                "signature" => response.proof.signature = sign("another", b"wrong"),
                "expired" => at += Duration::seconds(60),
                _ => (),
            }
            let result = w.prove(PEER, response, at);
            if matches!(bad, "comparison" | "issuance") {
                let pending = result.unwrap();
                let enrollment = json!({"enrollment":pending["join"]});
                w.private_evidence(&root, &enrollment, now()).unwrap();
                let args = json!({"interface":"root","name":"guest","join":pending["join"],
                    "publicKey":point(if bad=="comparison" {"other"} else {"guest"}),"deviceKind":"device-p256"});
                let admit = operation("admit-client.v1", args);
                let req = || request(ctx, &root, &admit);
                let prompt = w.ask(req(), now());
                if bad == "comparison" {
                    assert!(prompt.unwrap_err().starts_with("CLT-010"));
                } else {
                    let prompt = prompt.unwrap();
                    let key = key_id(&w, "first");
                    let mut swapped = answer(&prompt, &key, "first", "approve");
                    swapped["signature"] =
                        answer(&issued, &key, "first", "approve")["signature"].clone();
                    assert!(
                        w.answer(ctx, &root, swapped, now())
                            .unwrap_err()
                            .starts_with("CNF-001")
                    );
                    assert!(w.execute(req(), proof(&prompt), None, now()).is_err());
                    assert!(w.execute(req(), None, None, now()).is_err());
                }
            } else {
                assert!(result.unwrap_err().starts_with("CLT-010"), "{bad}");
            }
            lab.reopen();
            let mut w = lab.writer();
            assert!(
                w.redeem(PEER, first_contact(&code, Purpose::EnrollClient), now())
                    .is_err()
            );
            assert!(
                w.prove(PEER, possession(&challenge, "guest", false), now())
                    .is_err()
            );
            let after = lab.state();
            assert_eq!(after.trust.active().unwrap().clients.len(), 1);
            assert_eq!(after.invocations.len(), before.invocations.len());
            assert!(after.assignment_usage.is_empty());
            assert!(
                !after.records[before.records.len()..]
                    .iter()
                    .any(|r| r["type"] == "invocation-dispatched"
                        || r["data"].get("debit").is_some())
            );
            lab.absent(&[code]);
        }
    })
}

#[test]
fn founded_client_approval_is_affirmative_single_use_and_bound_to_its_challenge() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        let op = invite();
        let req = request(ctx, &who, &op);
        let mut state = (*w.store.snapshot().unwrap()).clone();
        let (requirement, terms) = op
            .plan(&state, ctx, &who, now())
            .unwrap()
            .resolve(&state, None, now())
            .unwrap();
        let plan = conduit_controller::confirmation::Resolved { requirement, terms };
        let mut draws = Draws::Case {
            ids: (1..=32)
                .map(|i| format!("case-{i}"))
                .collect::<Vec<_>>()
                .into_iter(),
            step: 1,
            next: 0,
        };
        let (mut issued, prompt) = Pending::default()
            .issue(
                &mut state,
                &req,
                &plan,
                now(),
                dispatch::Call::default(),
                &mut draws,
            )
            .unwrap();
        let key = key_id(&w, "first");
        let sign = |choice| answer(&prompt, &key, "first", choice);
        assert!(
            issued
                .approve(&mut state, ctx, &who, &plan, sign("deny"), now())
                .is_err(),
            "denial"
        );
        issued
            .approve(&mut state, ctx, &who, &plan, sign("approve"), now())
            .unwrap();
        assert!(
            issued
                .approve(&mut state, ctx, &who, &plan, sign("approve"), now())
                .is_err(),
            "repeat"
        );
        let proof = proof(&prompt).unwrap();
        let wrong = Proof {
            challenge: "another",
            token: proof.token,
        };
        let mut batch = Batch::default();
        assert!(
            req.execute(
                (&mut state, &mut batch),
                Some(&wrong),
                Some(&issued),
                None,
                now(),
                &mut draws
            )
            .is_err(),
            "challenge"
        );
        req.execute(
            (&mut state, &mut batch),
            Some(&proof),
            Some(&issued),
            None,
            now(),
            &mut draws,
        )
        .unwrap();
    });
}

#[test]
fn founded_client_existing_interface_needs_its_own_signer_and_route() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        let mut state = (*w.store.snapshot().unwrap()).clone();
        let ids = json!({"client":who.client(),"key":key_id(&w,"first"),"interface":ROOT,"controller":input()["trustDomain"]});
        let mut clients =
            portable::Clients::fixture(&ids, PEER, signer("primary"), signer("first"));
        let at = timestamp(now());
        let draws = (1..=64).map(|i| format!("call-{i}")).collect();
        let mut exchange = clients.exchange(ctx, &at, 0, draws).unwrap();
        assert_eq!(
            exchange.issuer(&state, ROOT).unwrap(),
            (who.client().into(), "management".into())
        );
        // A valid ID with the wrong name cannot inherit the signer's authority.
        let call = json!({"kind":"invoke","evidence":{"time":at,"ids":(1..=32).map(|i|format!("request-{i}")).collect::<Vec<_>>()},
            "request":{"identity":{"kind":"object","id":ROOT,"client":{"id":who.client(),"name":"stale"}},
            "tool":"management.inspect.v1","arguments":{"object":{"kind":"Interface","name":"root"}}}});
        let refused = exchange
            .invoke(state.clone(), serde_json::from_value(call).unwrap())
            .unwrap();
        assert!(refused.reply.to_string().contains("IFC-022"));
        let mut missing = portable::Clients::default();
        assert!(
            missing
                .exchange(ctx, &at, 0, vec![])
                .unwrap()
                .issuer(&state, ROOT)
                .is_err()
        );
        let client = |s: &mut State, interface: &str, frozen: bool| {
            let c = s
                .trust
                .active_mut()
                .unwrap()
                .clients
                .get_mut(who.client())
                .unwrap();
            c.interface = interface.into();
            c.frozen = frozen;
        };
        client(&mut state, "another", false);
        assert!(exchange.issuer(&state, ROOT).is_err(), "Interface");
        client(&mut state, ROOT, true);
        assert!(exchange.issuer(&state, ROOT).is_err(), "frozen");
        client(&mut state, ROOT, false);
        let grant = state
            .objects
            .iter()
            .position(|o| o["id"] == MANAGEMENT)
            .unwrap();
        state.objects[grant]["expires"] = json!(at);
        assert!(exchange.issuer(&state, ROOT).is_err(), "expired route");
        state.objects[grant]
            .as_object_mut()
            .unwrap()
            .remove("expires");
        state.objects[grant]["open"] = json!(false);
        assert!(exchange.issuer(&state, ROOT).is_err(), "closed route");
    });
}
