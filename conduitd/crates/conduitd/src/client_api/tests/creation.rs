use super::*;
use signed_act::{answer, operation, proof};

const API: &str = "github.com/shrav-k/conduit/v0";
const END: &str = "2030-01-02T00:00:00Z";

fn pool(ctx: &Context) -> Value {
    json!({"apiVersion":API,"kind":"Pool","metadata":{"name":"lab"},"from":format!("{}#pool",ctx.core_package)})
}

pub(super) fn bundle(ctx: &Context) -> Operation {
    let mut docs: Vec<Value> = serde_json::from_str(include_str!(
        "../../../../../../conformance/conventions/machines/placed-objects/placed-documents.json"
    ))
    .unwrap();
    docs[5]["owner"] = json!("lab");
    docs[5]["machine"] = json!("machine-a");
    operation(
        "propose-creation.v1",
        json!({"action":"propose","manifest":{"apiVersion":API,"address":"example.org/lab"},
        "documents":[docs[5],docs[0],docs[1],pool(ctx),
        {"apiVersion":API,"kind":"Interface","metadata":{"name":"draft"},"spec":{"type":format!("{}#interface.v1",ctx.core_package)}},
        {"apiVersion":API,"kind":"Interface","metadata":{"name":"dispatch"},"from":"draft"},
        {"apiVersion":API,"kind":"Conduit","metadata":{"name":"measure"},"spec":{"protocol":"mcp","operations":[format!("{}#store-size.v1",ctx.core_package)]}},
        {"apiVersion":API,"kind":"Conduit","metadata":{"name":"meter"},"from":"measure","target":{"kind":"Resource","name":"store"},"consumer":{"kind":"Interface","name":"dispatch"}}],
        "openings":[{"document":7,"expires":END}],
        "interfaces":[{"document":5,"lifetime":"shared","steward":"root","invitation":{"purpose":"client","expiry":END}}]}),
    )
}

fn req<'a>(
    context: &'a Context,
    who: &'a Principal,
    operation: &'a Operation,
    key: &'a str,
) -> Confirmation<'a> {
    Confirmation {
        context,
        who,
        operation,
        key: Some(key),
    }
}

fn approval(r: &Value) -> Operation {
    assert_eq!(r["state"], "pending", "{r}");
    operation(
        "approve-creation.v1",
        json!({"action":"approve","proposalId":r["proposalId"],"revision":r["revision"]}),
    )
}

fn sign_act(
    w: &mut Writer<'_>,
    ctx: &Context,
    who: &Principal,
    op: &Operation,
    key: &str,
) -> Value {
    sign_as(w, req(ctx, who, op, key), "first")
}

fn sign_as(w: &mut Writer<'_>, request: Confirmation<'_>, label: &str) -> Value {
    let (ctx, who) = (request.context, request.who);
    let issue = w.ask(request, now()).unwrap();
    let fields = answer(&issue, &key_id(w, label), label, "approve");
    w.answer(ctx, who, fields, now()).unwrap();
    issue
}

fn submit_bundle(w: &mut Writer<'_>, ctx: &Context, who: &Principal) -> Operation {
    let sent = w
        .invoke(
            req(ctx, who, &bundle(ctx), "submit"),
            None,
            None,
            now(),
            None,
        )
        .unwrap();
    approval(&sent["structuredContent"])
}

fn refused_replay(w: &mut Writer<'_>, request: Confirmation<'_>, issue: &Value, rule: &str) {
    let before = w.store.snapshot().unwrap();
    let who = request.who;
    let id = request.operation.inputs["proposalId"].as_str().unwrap();
    let reference = &before.pending_actions[id]["interfaces"][0]["commitment"];
    assert!(reference.is_string());
    let response = w.invoke(request, proof(issue), None, now(), None);
    match response {
        Err(error) => assert!(error.starts_with(rule), "{error}"),
        Ok(reply) => {
            assert_eq!(reply["isError"], true);
            assert_eq!(reply["structuredContent"]["diagnostics"][0]["ruleId"], rule);
            assert!(reply["structuredContent"].get("invitations").is_none());
        }
    }
    let after = w.store.snapshot().unwrap();
    // Objects include both declared and default Conduits and their open state.
    assert_eq!(before.objects, after.objects);
    assert_eq!(before.pending_actions, after.pending_actions);
    assert_eq!(before.invocations, after.invocations);
    let old = before.trust.active().unwrap();
    let new = after.trust.active().unwrap();
    assert!(old.invitations == new.invitations);
    assert!(old.approvals == new.approvals);
    assert!(
        w.private_evidence(who, &json!({"invitationId":reference}), now())
            .is_err()
    );
    assert!(
        after.records[before.records.len()..]
            .iter()
            .all(|r| r["type"] != "pending-action-answered" && r["type"] != "object-change")
    );
}

#[test]
fn creation_replay_refuses_a_revoked_signer() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        enroll(&mut w, &who, "second", false);
        let approve = submit_bundle(&mut w, ctx, &who);
        let request = || req(ctx, &who, &approve, "apply");
        let issue = sign_as(&mut w, request(), "second");
        let signer = key_id(&w, "second");
        // Isolate the status check. Normal revocation also voids the challenge.
        w.update(|s| {
            s.trust.active_mut()?.keys.get_mut(&signer).unwrap().revoked = Some(Revocation {
                at: timestamp(now()),
                reason: "loss".into(),
                suspected_since: None,
            });
            Ok(())
        })
        .unwrap();
        refused_replay(&mut w, request(), &issue, "CNF-001");
    });
}

#[test]
fn creation_replay_refuses_a_frozen_answering_client() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        let approve = submit_bundle(&mut w, ctx, &who);
        let issue = sign_act(&mut w, ctx, &who, &approve, "apply");
        // Keep the generation and challenge intact so neither can mask the freeze.
        w.update(|s| {
            s.trust
                .active_mut()?
                .clients
                .get_mut(who.client())
                .unwrap()
                .frozen = true;
            Ok(())
        })
        .unwrap();
        refused_replay(&mut w, req(ctx, &who, &approve, "apply"), &issue, "CLT-004");
    });
}

#[test]
fn creation_replay_refuses_spent_proof_under_a_fresh_request_key() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        let approve = submit_bundle(&mut w, ctx, &who);
        let issue = sign_act(&mut w, ctx, &who, &approve, "apply");
        let reply = w
            .invoke(
                req(ctx, &who, &approve, "apply"),
                proof(&issue),
                None,
                now(),
                None,
            )
            .unwrap();
        let result = &reply["structuredContent"];
        assert_eq!(result["state"], "applied");
        let id = json!({"invitationId":result["invitations"][0]["reference"]});
        assert!(w.private_evidence(&who, &id, now()).unwrap()["invitation"].is_string());
        let challenge = proof(&issue).unwrap().challenge;
        let state = w.store.snapshot().unwrap();
        let authority = state.trust.active().unwrap();
        assert!(authority.approvals.contains_key(challenge));
        assert!(!authority.unfinished.contains_key(challenge));
        assert!(w.store.confirmations.issued(challenge).is_err());
        refused_replay(&mut w, req(ctx, &who, &approve, "fresh"), &issue, "CNF-001");
    });
}

#[test]
fn creation_replay_refuses_another_installation_with_matching_ids() {
    on_store(|lab, ctx| {
        let mut other = Lab::new(lab.backend);
        let mut w = lab.writer();
        found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        let approve = submit_bundle(&mut w, ctx, &who);
        let issue = sign_act(&mut w, ctx, &who, &approve, "apply");
        let signed = w.store.snapshot().unwrap();
        // Even a matching synthetic client, signer, proposal and live challenge
        // must not make an approval portable between installations.
        let mut second = other.writer();
        second
            .update(|s| {
                *s = (*signed).clone();
                let domain = "00000000000000000000000000000002";
                s.trust.active_mut()?.controller = domain.into();
                s.objects
                    .iter_mut()
                    .find(|o| o["kind"] == "Pool" && o["name"] == "core")
                    .unwrap()["status"]["trustDomain"] = json!(domain);
                Ok(())
            })
            .unwrap();
        let local = authenticated(&mut second, "primary").unwrap();
        let request = || req(ctx, &local, &approve, "apply");
        let plan = dispatch::preview(
            &second.store.snapshot().unwrap(),
            &request(),
            now(),
            &second.store.directory,
            &None,
            &dispatch::Call::default(),
        )
        .unwrap();
        // Verify the binding independently of the connection's own domain check.
        let issued = w
            .store
            .confirmations
            .issued(proof(&issue).unwrap().challenge)
            .unwrap();
        assert!(issued.at_dispatch(&signed, &who, &plan, now()).is_err());
        second.store.confirmations = std::mem::take(&mut w.store.confirmations);
        refused_replay(&mut second, request(), &issue, "CNF-001");
    });
}

#[test]
fn creation_signed_bundle_atomic_across_fault_restart_retry_and_delivery() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        let op = bundle(ctx);
        let before = w.store.snapshot().unwrap();
        let sent = w
            .invoke(req(ctx, &who, &op, "submit"), None, None, now(), None)
            .unwrap();
        let approve = approval(&sent["structuredContent"]);
        let mut review = approve.clone();
        review.inputs["action"] = json!("review");
        let terms = w
            .invoke(req(ctx, &who, &review, "review"), None, None, now(), None)
            .unwrap();
        let diff = &terms["structuredContent"]["effectiveDifference"];
        assert_eq!(
            diff["defaults"].as_array().map(Vec::len),
            Some(1),
            "{terms}"
        );
        assert_eq!(diff["openings"][0]["expires"], END);
        let reference = &diff["interfaces"][0]["commitment"];
        assert!(reference.is_string());
        let id = json!({"invitationId":reference});
        assert!(w.private_evidence(&who, &id, now()).is_err());
        let request = || req(ctx, &who, &approve, "apply");
        assert_eq!(
            w.invoke(request(), None, None, now(), None).unwrap()["structuredContent"]["diagnostics"]
                [0]["ruleId"],
            "CNF-001"
        );
        let issue = sign_act(&mut w, ctx, &who, &approve, "apply");
        let pending = w.store.snapshot().unwrap();
        assert_eq!(before.objects, pending.objects);
        assert!(
            before.trust.active().unwrap().invitations
                == pending.trust.active().unwrap().invitations
        );
        w.store.fault.replace(Some(WriteFault::Write));
        assert!(
            w.invoke(request(), proof(&issue), None, now(), None)
                .is_err()
        );
        assert_eq!(pending, w.store.snapshot().unwrap());
        assert!(w.private_evidence(&who, &id, now()).is_err());
        let committed = w
            .invoke(request(), proof(&issue), None, now(), None)
            .unwrap();
        let r = &committed["structuredContent"];
        assert_eq!(r["state"], "applied", "{committed}");
        assert_eq!(r["invitations"][0]["reference"], *reference);
        assert_eq!(r["grants"].as_array().unwrap().len(), 2);
        let code = w.private_evidence(&who, &id, now()).unwrap()["invitation"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(!committed.to_string().contains(&code));
        assert!(w.private_evidence(&who, &id, now()).is_err());
        lab.reopen();
        let mut w = lab.writer();
        // The original authorized invocation must still recover its receipt
        // if a held revision changes after the objects have been published.
        w.update(|s| {
            let entry = &s.pending_actions[r["proposalId"].as_str().unwrap()];
            let steward = s.objects.iter_mut().find(|o| o["id"] == ROOT).unwrap();
            assert_eq!(entry["references"][ROOT], steward["revision"]);
            steward["revision"] = json!("after-apply");
            Ok(())
        })
        .unwrap();
        assert_eq!(
            w.invoke(request(), None, None, now(), None).unwrap()["structuredContent"],
            *r
        );
        assert!(w.private_evidence(&who, &id, now()).is_err());
        let s = w.store.snapshot().unwrap();
        let entry = &s.pending_actions[r["proposalId"].as_str().unwrap()];
        let result = &entry["action"]["answer"];
        assert_eq!(result["client"], who.client());
        let a = s.trust.active().unwrap();
        let applied = &a.approvals[result["approvalId"].as_str().unwrap()];
        assert_eq!(applied.grants.len(), 2);
        assert_eq!(applied.signer, key_id(&w, "first"));
        assert_eq!(
            s.objects.iter().filter(|o| o["name"] == "dispatch").count(),
            1
        );
        assert!(
            s.objects
                .iter()
                .any(|o| o["name"] == "meter" && o["open"] == true && o["expires"] == END)
        );
        let purge = operation("purge.v1", json!({"before":"2030-01-01T00:00:01Z"}));
        let authorization = sign_act(&mut w, ctx, &who, &purge, "purge");
        assert_eq!(authorization["challenge"]["requiredKeyClass"], "hardware");
        let purged = w
            .invoke(
                req(ctx, &who, &purge, "purge"),
                proof(&authorization),
                None,
                now() + Duration::seconds(2),
                None,
            )
            .unwrap();
        assert_eq!(purged["isError"], false, "{purged}");
        lab.reopen();
        let remaining = lab.state();
        assert!(
            !remaining
                .records
                .iter()
                .any(|row| row["data"]["proposalId"] == r["proposalId"])
        );
        assert_eq!(
            &remaining.pending_actions[r["proposalId"].as_str().unwrap()],
            entry
        );
        assert_eq!(
            remaining.trust.active().unwrap().approvals[result["approvalId"].as_str().unwrap()]
                .grants,
            applied.grants
        );
        lab.absent(&[code]);
    })
}

#[test]
fn creation_direct_root_register_refuses_mixed_documents_in_both_orders() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        let before = w.store.snapshot().unwrap();
        let mut docs = vec![pool(ctx), bundle(ctx).inputs["documents"][4].clone()];
        for key in ["before", "after"] {
            let op = operation("register.v1", json!({"documents":docs}));
            let r = w
                .invoke(req(ctx, &who, &op, key), None, None, now(), None)
                .unwrap();
            assert_eq!(
                r["structuredContent"]["diagnostics"][0]["ruleId"], "PRP-001",
                "{r}"
            );
            assert_eq!(before.objects, w.store.snapshot().unwrap().objects);
            docs.reverse();
        }
    })
}

#[test]
fn creation_racing_signers_rejection_or_withdrawal_leave_one_cause() {
    for action in ["approve", "reject", "withdraw"] {
        on_store(|lab, ctx| {
            let mut w = lab.writer();
            found(&mut w, ctx);
            let who = authenticated(&mut w, "primary").unwrap();
            let op = operation(
                "propose-creation.v1",
                json!({"action":"propose","documents":[pool(ctx)]}),
            );
            let sent = w
                .invoke(req(ctx, &who, &op, "submit"), None, None, now(), None)
                .unwrap();
            let approve = approval(&sent["structuredContent"]);
            let first = sign_act(&mut w, ctx, &who, &approve, "first");
            let mut other = approve.clone();
            other.inputs["action"] = json!(action);
            let second = match action {
                "approve" => {
                    enroll(&mut w, &who, "second", false);
                    let key = key_id(&w, "second");
                    let issue = w.ask(req(ctx, &who, &other, "other"), now()).unwrap();
                    w.answer(ctx, &who, answer(&issue, &key, "second", "approve"), now())
                        .unwrap();
                    Some(issue)
                }
                "withdraw" => {
                    other.operation = "propose-creation.v1".into();
                    None
                }
                _ => {
                    let missing = w
                        .invoke(req(ctx, &who, &other, "missing"), None, None, now(), None)
                        .unwrap();
                    assert_eq!(missing["isError"], true);
                    other.inputs["reason"] = json!("No longer needed");
                    None
                }
            };
            let attempts = lab.race(|n, w| {
                if n == 0 {
                    w.invoke(
                        req(ctx, &who, &approve, "first"),
                        proof(&first),
                        None,
                        now(),
                        None,
                    )
                } else {
                    w.invoke(
                        req(ctx, &who, &other, "other"),
                        second.as_ref().and_then(proof),
                        None,
                        now(),
                        None,
                    )
                }
            });
            assert_eq!(
                attempts
                    .iter()
                    .filter(|r| r.as_ref().is_ok_and(|v| v["isError"] == false))
                    .count(),
                1,
                "{action}"
            );
            lab.reopen();
            let state = lab.state();
            let result = &state.pending_actions[approve.inputs["proposalId"].as_str().unwrap()]["action"]
                ["answer"];
            assert_eq!(
                state.objects.iter().filter(|o| o["name"] == "lab").count(),
                usize::from(result["value"] == "applied")
            );
            if result["value"] == "rejected" {
                assert_eq!(result["reason"], "No longer needed");
            }
            assert!(matches!(
                result["value"].as_str(),
                Some("applied" | "rejected" | "void")
            ));
        });
    }
}

#[test]
fn creation_uncertain_commit_recovers_receipt_without_material() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        let op = bundle(ctx);
        let sent = w
            .invoke(req(ctx, &who, &op, "submit"), None, None, now(), None)
            .unwrap();
        let approve = approval(&sent["structuredContent"]);
        let issue = sign_act(&mut w, ctx, &who, &approve, "apply");
        let request = || req(ctx, &who, &approve, "apply");
        w.store.fault.replace(Some(WriteFault::DirectorySync));
        assert!(
            w.invoke(request(), proof(&issue), None, now(), None)
                .is_err()
        );
        lab.reopen();
        let mut w = lab.writer();
        let reply = w.invoke(request(), None, None, now(), None).unwrap();
        let r = &reply["structuredContent"];
        assert_eq!(r["state"], "applied");
        let reference = &r["invitations"][0]["reference"];
        assert!(reference.is_string());
        assert!(
            w.private_evidence(&who, &json!({"invitationId":reference}), now())
                .is_err()
        );
        assert_eq!(
            lab.state()
                .objects
                .iter()
                .filter(|o| o["name"] == "dispatch")
                .count(),
            1
        );
    });
}

fn delegated_proposal(
    w: &mut Writer<'_>,
    ctx: &Context,
    root: &Principal,
    other_kinds: &str,
) -> (Principal, Operation) {
    let key = key_id(w, "first");
    viewer_path(w, "reviewer", "reviewer-management");
    let who = invitations::delegated(w, root, &key, "reviewer", "phone");
    let token = w
        .invite(
            "reviewer",
            Purpose::EnrollConfirmer,
            now(),
            now() + Duration::minutes(3),
        )
        .unwrap();
    let contact = serde_json::from_value(json!({
        "invitation":token, "purpose":"enroll-confirmer", "subject":"reviewer", "kind":"device-p256"
    }))
    .unwrap();
    let challenge = w.redeem(PEER, contact, now()).unwrap();
    let joined = w
        .prove(PEER, possession(&challenge, "delegate", false), now())
        .unwrap();
    let join = joined["join"].as_str().unwrap();
    w.compare(root, join, fingerprint("delegate"), now())
        .unwrap();
    let management = || Management {
        who: root,
        subject: "reviewer",
        grant: MANAGEMENT,
    };
    let change = Change::Enroll {
        join,
        name: "delegate",
        public_key: &point("delegate"),
        owner: Some(who.client()),
    };
    let confirmation = decision_for(w, management(), &key, &change).unwrap();
    w.change(
        management(),
        change,
        Some(super::approval(root, &key, &confirmation)),
        now(),
    )
    .unwrap();
    let mut op = bundle(ctx);
    op.inputs["sponsor"] = json!({"kind":"Pool","name":"core"});
    let sent = w
        .invoke(req(ctx, root, &op, "submit"), None, None, now(), None)
        .unwrap();
    let mut approve = approval(&sent["structuredContent"]);
    approve.route = "decision".into();
    let operation = format!("{}#approve-creation.v1", ctx.core_package);
    w.update(|s| {
        for (id, route, actor, source, condition) in [
            (
                "a",
                "decision",
                "reviewer",
                "core",
                Some("args.kind == 'Pool'"),
            ),
            (
                "b",
                "other",
                other_kinds,
                "core",
                Some("args.kind != 'Pool'"),
            ),
            ("c", "gate", "reviewer", "access", None),
            ("d", "placement", "reviewer", "machine-a", None),
        ] {
            let mut p = s
                .objects
                .iter()
                .find(|p| p["consumer"] == ROOT && p["local_name"] == source)
                .unwrap()
                .clone();
            p["id"] = json!(id);
            p["name"] = json!(route);
            p["local_name"] = json!(route);
            p["consumer"] = json!({"kind":"Interface","id":actor});
            if let Some(when) = condition {
                p["operations"] = json!([operation]);
                p["operationLimits"] = json!({operation.clone():{"when":when}});
            }
            if id == "c" {
                p["expires"] = json!(END);
            }
            s.objects.push(p);
            s.allocated_ids.insert(id.into());
        }
        Ok(())
    })
    .unwrap();
    (who, approve)
}

#[test]
fn creation_racing_root_and_delegated_reviewer_publish_only_the_winners_bundle() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let root = authenticated(&mut w, "primary").unwrap();
        let (reviewer, delegated) = delegated_proposal(&mut w, ctx, &root, "reviewer");
        let direct = operation("approve-creation.v1", delegated.inputs.clone());
        let requests = [
            (&root, &direct, "root-apply", "first"),
            (&reviewer, &delegated, "delegated-apply", "delegate"),
        ];
        let request = |n: usize| {
            let (who, op, key, _) = requests[n];
            req(ctx, who, op, key)
        };
        let issues = [0, 1].map(|n| sign_as(&mut w, request(n), requests[n].3));
        let results = lab.race(|n, w| {
            w.invoke(request(n), proof(&issues[n]), None, now(), None)
                .unwrap()
        });
        let winner = usize::from(results[0]["isError"] == true);
        let loser = 1 - winner;
        let receipt = &results[winner]["structuredContent"];
        assert_eq!(results[winner]["isError"], false);
        assert_eq!(results[loser]["isError"], true);
        assert_eq!(receipt["state"], "applied");
        assert_eq!(receipt["proposalId"], direct.inputs["proposalId"]);
        assert_eq!(receipt["invitations"].as_array().unwrap().len(), 1);
        assert_eq!(
            results[loser]["structuredContent"]["diagnostics"][0]["ruleId"],
            "PRP-007"
        );
        let id = json!({"invitationId":receipt["invitations"][0]["reference"]});
        let mut w = lab.writer();
        assert!(w.private_evidence(requests[loser].0, &id, now()).is_err());
        assert!(w.private_evidence(requests[winner].0, &id, now()).is_ok());
        assert!(w.private_evidence(requests[winner].0, &id, now()).is_err());
        lab.reopen();
        let s = lab.state();
        let proposal = receipt["proposalId"].as_str().unwrap();
        let answer = &s.pending_actions[proposal]["action"]["answer"];
        let (who, _, _, signer) = requests[winner];
        assert_eq!(answer["actor"], who.interface());
        assert_eq!(answer["client"], who.client());
        let approval = proof(&issues[winner]).unwrap().challenge;
        assert_eq!(answer["approvalId"], approval);
        let a = s.trust.active().unwrap();
        assert_eq!(a.keys[&a.approvals[approval].signer].name, signer);
        assert_eq!(a.approvals[approval].grants.len(), 2);
        assert!(
            !a.approvals
                .contains_key(proof(&issues[loser]).unwrap().challenge)
        );
        assert_eq!(
            s.records
                .iter()
                .filter(|r| r["data"]["answer"]["id"] == proposal)
                .count(),
            1
        );
        for name in ["dispatch", "lab", "meter"] {
            assert_eq!(s.objects.iter().filter(|o| o["name"] == name).count(), 1);
        }
    });
}

#[test]
fn creation_delegation_requires_every_kind_placement_and_expiry_ceiling() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let root = authenticated(&mut w, "primary").unwrap();
        viewer_path(&mut w, "partial", "partial-management");
        let (who, approve) = delegated_proposal(&mut w, ctx, &root, "partial");
        let mut review = approve.clone();
        review.inputs["action"] = json!("review");
        let check = |w: &mut Writer<'_>, key: &str| {
            w.invoke(req(ctx, &who, &review, key), None, None, now(), None)
                .unwrap()
        };
        let denied = check(&mut w, "split");
        assert_eq!(
            denied["structuredContent"]["diagnostics"][0]["ruleId"], "PRP-004",
            "{denied}"
        );
        let mut hidden = review.clone();
        hidden.inputs["proposalId"] = json!("absent");
        let missing = w
            .invoke(req(ctx, &who, &hidden, "hidden"), None, None, now(), None)
            .unwrap();
        assert_eq!(denied["structuredContent"], missing["structuredContent"]);
        w.update(|s| {
            s.objects.iter_mut().find(|p| p["id"] == "b").unwrap()["consumer"]["id"] =
                json!("reviewer");
            s.objects.iter_mut().find(|p| p["id"] == "d").unwrap()["expires"] =
                json!(timestamp(now()));
            Ok(())
        })
        .unwrap();
        let denied = check(&mut w, "placement");
        assert_eq!(
            denied["structuredContent"]["diagnostics"][0]["ruleId"],
            "PRP-004"
        );
        w.update(|s| {
            s.objects.iter_mut().find(|p| p["id"] == "d").unwrap()["expires"] = json!(END);
            s.objects.iter_mut().find(|p| p["id"] == "c").unwrap()["expires"] =
                json!("2030-01-01T23:59:59Z");
            Ok(())
        })
        .unwrap();
        let ceiling = check(&mut w, "beyond");
        assert_eq!(
            ceiling["structuredContent"]["diagnostics"][0]["ruleId"], "ACC-061",
            "{ceiling}"
        );
        w.update(|s| {
            s.objects.iter_mut().find(|p| p["id"] == "c").unwrap()["expires"] = json!(END);
            Ok(())
        })
        .unwrap();
        let exact = check(&mut w, "equal");
        assert_eq!(exact["isError"], false, "{exact}");
        let request = || req(ctx, &who, &approve, "apply");
        let issue = sign_as(&mut w, request(), "delegate");
        let result = w
            .invoke(request(), proof(&issue), None, now(), None)
            .unwrap();
        assert_eq!(result["structuredContent"]["state"], "applied", "{result}");
        let item = &result["structuredContent"]["invitations"][0];
        let id = json!({"invitationId":item["reference"]});
        assert!(w.private_evidence(&root, &id, now()).is_err());
        assert!(w.private_evidence(&who, &id, now()).unwrap()["invitation"].is_string());
        let state = lab.state();
        let entry = &state.pending_actions[approve.inputs["proposalId"].as_str().unwrap()];
        assert_eq!(entry["proposer"], ROOT);
        assert_eq!(entry["action"]["answer"]["actor"], "reviewer");
        assert!(
            state
                .records
                .iter()
                .any(|r| r["data"]["action"] == "registered" && r["data"]["caller"] == "reviewer")
        );
    });
}

#[test]
fn creation_private_predecessor_and_typed_value_need_two_separate_approvals() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let root = authenticated(&mut w, "primary").unwrap();
        let mut predecessor = Value::Null;
        for (submit, apply, value) in [
            ("first", "publish", json!(47)),
            ("second", "replace", json!("47")),
        ] {
            let mut op = operation(
                "propose-creation.v1",
                json!({"action":"propose","documents":[{"apiVersion":API,
                "kind":"Resource","metadata":{"name":"setting"},"from":format!("{}#value",ctx.core_package),
                "owner":"core","arguments":{"value":value}}]}),
            );
            if predecessor.is_string() {
                op.inputs["replaceValue"] = predecessor.clone();
            }
            let issued = sign_act(&mut w, ctx, &root, &op, submit);
            let mut wrong = op.clone();
            wrong.inputs["documents"][0]["arguments"]["value"] = json!(false);
            let bad = w.invoke(
                req(ctx, &root, &wrong, submit),
                proof(&issued),
                None,
                now(),
                None,
            );
            assert!(bad.is_err() || bad.unwrap()["isError"] == true);
            let before = w.store.snapshot().unwrap();
            let sent = w
                .invoke(
                    req(ctx, &root, &op, submit),
                    proof(&issued),
                    None,
                    now(),
                    None,
                )
                .unwrap();
            let approve = approval(&sent["structuredContent"]);
            let id = approve.inputs["proposalId"].as_str().unwrap();
            let pending = w.store.snapshot().unwrap();
            assert_eq!(before.objects, pending.objects);
            assert!(pending.pending_actions[id]["submission"].is_null());
            assert!(pending.trust.active().unwrap().protected.contains_key(id));
            let issue = sign_act(&mut w, ctx, &root, &approve, apply);
            let request = || req(ctx, &root, &approve, apply);
            w.store.fault.replace(Some(WriteFault::Write));
            assert!(
                w.invoke(request(), proof(&issue), None, now(), None)
                    .is_err()
            );
            assert_eq!(before.objects, w.store.snapshot().unwrap().objects);
            let reply = w
                .invoke(request(), proof(&issue), None, now(), None)
                .unwrap();
            assert_eq!(reply["structuredContent"]["state"], "applied", "{reply}");
            let state = w.store.snapshot().unwrap();
            assert!(!state.trust.active().unwrap().protected.contains_key(id));
            let mut live = state.objects.iter().filter(|o| o["name"] == "setting");
            let current = live.next().unwrap();
            assert_eq!(current["config"]["value"], value);
            assert_ne!(current["id"], predecessor);
            assert!(live.next().is_none());
            predecessor = current["id"].clone();
        }
    })
}

#[test]
fn creation_rechecks_pins_routes_and_each_signed_term_at_use() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        let op = bundle(ctx);
        let sent = w
            .invoke(req(ctx, &who, &op, "submit"), None, None, now(), None)
            .unwrap();
        let approve = approval(&sent["structuredContent"]);
        let issue = sign_act(&mut w, ctx, &who, &approve, "apply");
        let request = || req(ctx, &who, &approve, "apply");
        let id = approve.inputs["proposalId"].as_str().unwrap();
        let original = w.store.snapshot().unwrap();
        for (pointer, replacement) in [
            ("/interfaces/0/lifetime", json!("fleet-scoped")),
            ("/interfaces/0/commitment", json!("different")),
            (
                "/interfaces/0/invitation/expiry",
                json!("2030-01-02T00:00:01Z"),
            ),
            ("/openings/0/expires", json!("2030-01-01T23:59:59Z")),
            ("/defaults/0", json!("local-999")),
            ("/action/expiry", json!("2030-01-03T00:00:00Z")),
            ("/submission/documents/0/machine", json!("other")),
            ("/references/id-5", json!("other")),
            ("/revision", json!("other")),
        ] {
            w.update(|s| {
                *s = (*original).clone();
                *s.pending_actions
                    .get_mut(id)
                    .unwrap()
                    .pointer_mut(pointer)
                    .unwrap() = replacement;
                Ok(())
            })
            .unwrap();
            let r = w.invoke(request(), proof(&issue), None, now(), None);
            assert!(r.is_err() || r.unwrap()["isError"] == true, "{pointer}");
            let state = w.store.snapshot().unwrap();
            assert_eq!(state.objects, original.objects);
            assert!(state.pending_actions[id]["action"].get("answer").is_none());
        }
        w.update(|s| {
            *s = (*original).clone();
            s.objects
                .iter_mut()
                .find(|p| p["local_name"] == "access")
                .unwrap()["open"] = json!(false);
            Ok(())
        })
        .unwrap();
        let r = w.invoke(request(), proof(&issue), None, now(), None);
        assert!(r.is_err() || r.unwrap()["isError"] == true);
        w.update(|s| {
            *s = (*original).clone();
            Ok(())
        })
        .unwrap();
        let r = w
            .invoke(request(), proof(&issue), None, now(), None)
            .unwrap();
        assert_eq!(r["structuredContent"]["state"], "applied");
    })
}

#[test]
fn creation_review_rechecks_current_routes_and_inspection_shows_only_delay() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        viewer_path(&mut w, "reader", "reader-path");
        let first = key_id(&w, "first");
        let reader = invitations::delegated(&mut w, &who, &first, "reader", "reader-client");
        let op = operation(
            "propose-creation.v1",
            json!({"action":"propose","documents":[pool(ctx)]}),
        );
        let sent = w
            .invoke(req(ctx, &who, &op, "submit"), None, None, now(), None)
            .unwrap();
        let approve = approval(&sent["structuredContent"]);
        let id = &approve.inputs["proposalId"];
        let input = json!({"action":id});
        let (view, guard) = w.read(ctx, &who, "/client/inbox", &input, now()).unwrap();
        assert_eq!(view["review"]["proposedTerms"]["proposalId"], *id);
        assert_eq!(
            view["answers"][0]["allowedAnswers"],
            json!(["approve", "reject"])
        );
        assert!(
            w.read(ctx, &reader, "/client/inbox", &input, now())
                .is_err()
        );
        // Removing just the original operation while leaving approval open
        // must also invalidate the review.
        let mut changed = (*w.store.snapshot().unwrap()).clone();
        let path = changed
            .objects
            .iter_mut()
            .find(|p| p["id"] == MANAGEMENT)
            .unwrap();
        let operations = path["operations"].as_array_mut().unwrap();
        let count = operations.len();
        operations.retain(|op| op != &format!("{}#propose-creation.v1", ctx.core_package));
        assert_eq!(operations.len() + 1, count);
        assert!(guard.check(&changed, ctx, &who, now()).is_err());
        let original = w.store.snapshot().unwrap();
        w.update(|state| {
            *state = changed;
            Ok(())
        })
        .unwrap();
        assert!(w.read(ctx, &who, "/client/inbox", &input, now()).is_err());
        w.update(|state| {
            *state = (*original).clone();
            Ok(())
        })
        .unwrap();
        let list = operation("list.v1", json!({}));
        let result = w
            .invoke(req(ctx, &reader, &list, "list"), None, None, now(), None)
            .unwrap();
        assert!(result["structuredContent"].get("pending").is_none());
        // The subject is the management Resource. Its owner controls inspection.
        w.update(|s| {
            let mut inspection = s
                .objects
                .iter()
                .find(|o| o["local_name"] == "core")
                .unwrap()
                .clone();
            inspection["consumer"] = json!({"kind":"Interface","id":"reader"});
            inspection["id"] = json!("reader-inspect");
            inspection["name"] = json!("reader-inspect");
            inspection["operations"] = json!([format!("{}#inspect.v1", ctx.core_package)]);
            s.objects.push(inspection);
            s.allocated_ids.insert("reader-inspect".into());
            Ok(())
        })
        .unwrap();
        let result = w
            .invoke(req(ctx, &reader, &list, "visible"), None, None, now(), None)
            .unwrap();
        let status = &result["structuredContent"]["pending"][0];
        assert_eq!(status["id"], *id, "{result}");
        assert_eq!(status["state"], "pending");
        assert_eq!(status.as_object().unwrap().len(), 5);
        for k in ["review", "answer", "evidence", "documents"] {
            assert!(status.get(k).is_none());
        }
        w.update(|s| {
            s.objects
                .iter_mut()
                .find(|p| p["id"] == MANAGEMENT)
                .unwrap()["open"] = json!(false);
            Ok(())
        })
        .unwrap();
        assert!(
            guard
                .check(&w.store.snapshot().unwrap(), ctx, &who, now())
                .is_err()
        );
    });
}

#[test]
fn creation_deadline_excludes_equality_and_expiry_names_no_actor() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        let op = operation(
            "propose-creation.v1",
            json!({"action":"propose","documents":[pool(ctx)]}),
        );
        let sent = w
            .invoke(req(ctx, &who, &op, "submit"), None, None, now(), None)
            .unwrap();
        let approve = approval(&sent["structuredContent"]);
        let request = || req(ctx, &who, &approve, "apply");
        let end = now() + Duration::days(7);
        let at = end - Duration::seconds(1);
        let issue = w.ask(request(), at).unwrap();
        assert_eq!(
            instant(issue["challenge"]["expires"].as_str().unwrap()).unwrap(),
            end
        );
        let answer = answer(&issue, &key_id(&w, "first"), "first", "approve");
        w.answer(ctx, &who, answer, at).unwrap();
        let outcome = w.invoke(request(), proof(&issue), None, end, None);
        assert!(outcome.is_err() || outcome.unwrap()["isError"] == true);
        let mut status = op.clone();
        status.inputs = approve.inputs.clone();
        status.inputs["action"] = json!("status");
        let reply = w
            .invoke(req(ctx, &who, &status, "status"), None, None, end, None)
            .unwrap();
        assert_eq!(reply["structuredContent"]["state"], "expired");
        lab.reopen();
        let state = lab.state();
        let e = &state.pending_actions[approve.inputs["proposalId"].as_str().unwrap()];
        assert_eq!(
            e["action"]["answer"],
            json!({"at":e["action"]["expiry"],"value":"expired"})
        );
        let mut answers = state.records.iter().filter(|r| {
            r["type"] == "pending-action-answered"
                && r["data"]["answer"]["id"] == approve.inputs["proposalId"]
        });
        let record = answers.next().unwrap();
        assert!(answers.next().is_none());
        assert_eq!(
            record["data"]["pendingAction"],
            json!([approve.inputs["proposalId"]])
        );
        assert_eq!(record["data"]["answer"], e["action"]);
        assert_eq!(record["data"]["answer"]["expiry"], timestamp(end));
        for field in ["caller", "client", "invocation", "approvalId", "keyId"] {
            assert!(record["data"].get(field).is_none(), "{field}");
        }
        assert!(!state.objects.iter().any(|o| o["name"] == "lab"));
    });
}

#[test]
fn creation_expiry_reaches_proposing_agents_fleet_after_purge() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let root = authenticated(&mut w, "primary").unwrap();
        // ACC-033 row 0. The core Pool sponsors the proposal. Only the
        // proposing Agent connects this action to the Fleet.
        w.update(|s| {
            let target = s.core_pools().next().unwrap()["id"].clone();
            for object in [
                json!({"kind":"Fleet","name":"team","id":"team","state":"ready"}),
                json!({"kind":"Agent","name":"worker","id":"worker","state":"ready","owner":"team"}),
                json!({"kind":"Conduit","name":"ask","local_name":"ask","id":"ask","state":"ready",
                    "open":true,"consumer":"worker","target":target,"protocol":"mcp",
                    "operations":[format!("{}#propose-creation.v1",ctx.core_package)]}),
            ] {
                s.allocated_ids.insert(object["id"].as_str().unwrap().into());
                s.objects.push(object);
            }
            Ok(())
        })
        .unwrap();
        let commit = |w: &mut Writer<'_>, input: Input, at| {
            w.update_with_store(None, |trial, times, _| {
                let next =
                    conduit_controller::step_owned(std::mem::take(&mut trial.state), input, ctx)?;
                dispatch::stage(trial, times, next, at);
                Ok(trial.reply.clone())
            })
            .unwrap()
        };
        let mut invoke = crate::server::tool_input(
            json!({"kind":"object","id":"worker"}),
            "ask.propose-creation.v1",
            json!({"action":"propose","documents":[pool(ctx)]}),
            Value::Null,
            Value::Null,
        );
        invoke["evidence"] = crate::evidence("invoke", &timestamp(now()), 256).unwrap();
        let sent = commit(&mut w, serde_json::from_value(invoke).unwrap(), now());
        assert_eq!(sent["isError"], false, "{sent}");
        let id = sent["structuredContent"]["proposalId"].as_str().unwrap();
        let deadline = now() + Duration::days(7);
        let before = w.store.snapshot().unwrap();
        let action = &before.pending_actions[id]["action"];
        assert_eq!(action["subject"].as_array().unwrap().len(), 1);
        assert_eq!(action["subject"][0]["kind"], "Pool");
        assert_eq!(action["expiry"], timestamp(deadline));
        let added = before
            .journal
            .iter()
            .find(|e| e.scope == "team" && e.kind == "pending-added" && e.change["action"] == id)
            .unwrap();

        let purge = operation(
            "purge.v1",
            json!({"before":timestamp(now() + Duration::seconds(1))}),
        );
        let authorization = sign_act(&mut w, ctx, &root, &purge, "purge");
        assert_eq!(authorization["challenge"]["requiredKeyClass"], "hardware");
        let purged = w
            .invoke(
                req(ctx, &root, &purge, "purge"),
                proof(&authorization),
                None,
                now() + Duration::seconds(2),
                None,
            )
            .unwrap();
        assert_eq!(purged["isError"], false, "{purged}");
        lab.reopen();
        let trimmed = lab.state();
        assert_eq!(trimmed.pending_actions[id]["action"], *action);
        assert!(trimmed.journals["team"].floor > added.position);
        assert!(!trimmed.journal.iter().any(|e| e.change["action"] == id));

        for _ in 0..2 {
            let recover = Input::Recover {
                evidence: dispatch::evidence(deadline).unwrap(),
            };
            commit(&mut lab.writer(), recover, deadline);
            lab.reopen();
        }
        let state = lab.state();
        let expired = &state.pending_actions[id]["action"];
        assert_eq!(
            expired["answer"],
            json!({"value":"expired","at":timestamp(deadline)})
        );
        let mut answers = state
            .records
            .iter()
            .filter(|r| r["type"] == "pending-action-answered" && r["data"]["answer"]["id"] == id);
        assert_eq!(
            answers.next().unwrap()["data"],
            json!({"answer":expired,"pendingAction":[id]})
        );
        assert!(answers.next().is_none());
        let scopes: Vec<_> = state
            .journal
            .iter()
            .filter(|e| e.kind == "pending-answered" && e.change["action"] == id)
            .map(|e| e.scope.as_str())
            .collect();
        assert_eq!(scopes, ["team"]);
    });
}

#[test]
fn creation_fleet_scoped_peer_invitation_excludes_ordinary_devices() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let root = authenticated(&mut w, "primary").unwrap();
        let fleet = operation(
            "register.v1",
            json!({"documents":[{"apiVersion":API,"kind":"Fleet","metadata":{"name":"team"},"from":format!("{}#fleet",ctx.core_package)}]}),
        );
        let registered = w
            .invoke(req(ctx, &root, &fleet, "fleet"), None, None, now(), None)
            .unwrap();
        assert_eq!(registered["isError"], false, "{registered}");
        let docs = &bundle(ctx).inputs["documents"];
        let op = operation(
            "propose-creation.v1",
            json!({"action":"propose","sponsor":{"kind":"Fleet","name":"team"},
            "documents":[docs[4],docs[5]],"interfaces":[{"document":1,"steward":"root","lifetime":"fleet-scoped",
                "invitation":{"purpose":"client","peer":"peer-alpha","expiry":END}}]}),
        );
        let sent = w
            .invoke(req(ctx, &root, &op, "submit"), None, None, now(), None)
            .unwrap();
        let approve = approval(&sent["structuredContent"]);
        let issue = sign_act(&mut w, ctx, &root, &approve, "apply");
        let reply = w
            .invoke(
                req(ctx, &root, &approve, "apply"),
                proof(&issue),
                None,
                now(),
                None,
            )
            .unwrap();
        let item = &reply["structuredContent"]["invitations"][0];
        let state = w.store.snapshot().unwrap();
        let object = state
            .objects
            .iter()
            .find(|o| o["id"] == item["interface"])
            .unwrap();
        assert_eq!(object["lifetime"], "fleet-scoped");
        assert_eq!(object["peer"], "peer-alpha");
        assert_eq!(
            object["fleet"],
            state.objects.iter().find(|o| o["name"] == "team").unwrap()["id"]
        );
        let id = json!({"invitationId":item["reference"]});
        let secret = w.private_evidence(&root, &id, now()).unwrap();
        let contact=serde_json::from_value(json!({"subject":item["interface"],"purpose":"enroll-client","kind":"device-p256","invitation":secret["invitation"]})).unwrap();
        assert!(
            w.redeem(PEER, contact, now())
                .unwrap_err()
                .starts_with("CLT-010")
        );
        assert_eq!(lab.state().trust.active().unwrap().clients.len(), 1);
    })
}
