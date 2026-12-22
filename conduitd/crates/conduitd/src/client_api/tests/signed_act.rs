use super::*;
use conduit_controller::confirmation::{Effect, Requirement};

pub(super) fn operation(name: &str, inputs: Value) -> Operation {
    Operation {
        operation: name.into(),
        route: "management".into(),
        inputs,
    }
}
fn request<'a>(ctx: &'a Context, who: &'a Principal, op: &'a Operation) -> Confirmation<'a> {
    Confirmation {
        context: ctx,
        who,
        operation: op,
        key: Some("once"),
    }
}
pub(super) fn answer(issue: &Value, key: &str, label: &str, choice: &str) -> Value {
    let mut fields = issue["challenge"].clone();
    for k in ["prompt", "destroysData", "requiredKeyClass"] {
        fields.as_object_mut().unwrap().remove(k);
    }
    fields["decision"] = json!(choice);
    fields["client"] = fields["requester"].clone();
    fields["keyId"] = json!(key);
    signature(&mut fields, label, "answer-v1");
    fields
}
pub(super) fn signature(fields: &mut Value, label: &str, purpose: &str) {
    fields.as_object_mut().unwrap().remove("signature");
    fields["signature"] = json!(sign(label, &canonical(&json!([purpose, fields])).unwrap()));
}
pub(super) fn proof(issue: &Value) -> Option<Proof<'_>> {
    Some(Proof {
        challenge: issue["challenge"]["challengeId"].as_str().unwrap(),
        token: issue["requestToken"].as_str().unwrap(),
    })
}

#[test]
fn one_decision_one_effect_one_invocation_after_reply_loss() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        let other = admit(&mut w, &who, "other");
        let sibling = authenticated(&mut w, "other").unwrap();
        enroll(&mut w, &who, "software", false);
        let op = operation(
            "remove-client.v1",
            json!({"interface":"root","name":"other","clientId":other}),
        );
        let req = || request(ctx, &who, &op);
        let before = w.store.snapshot().unwrap();
        assert!(
            w.execute(req(), None, None, now())
                .err()
                .unwrap()
                .starts_with("CNF-001")
        );
        assert_eq!(before, w.store.snapshot().unwrap());
        let issue = w.ask(req(), now()).unwrap();
        assert_eq!(issue["challenge"]["requiredKeyClass"], "any");
        assert_eq!(issue["challenge"]["destroysData"], false);
        assert!(w.ask(request(ctx, &sibling, &op), now()).is_err());
        let key = key_id(&w, "software");
        let good = answer(&issue, &key, "software", "approve");
        for field in good.as_object().unwrap().keys() {
            let mut changed = good.clone();
            changed[field] = json!("substitution");
            assert!(w.answer(ctx, &who, changed, now()).is_err(), "{field}");
        }
        for domain in ["act-v1", "request-v1", "console-v1", "enroll-v1"] {
            let mut bad = good.clone();
            signature(&mut bad, "software", domain);
            assert!(w.answer(ctx, &who, bad, now()).is_err());
        }
        assert!(w.answer(ctx, &sibling, good.clone(), now()).is_err());
        assert!(w.execute(req(), proof(&issue), None, now()).is_err());
        let decisions = lab.race(|_, w| w.answer(ctx, &who, good.clone(), now()));
        assert_eq!(decisions.iter().filter(|r| r.is_ok()).count(), 1);
        let mut changed = op.clone();
        changed.inputs["clientId"] = json!(who.client());
        assert!(
            lab.writer()
                .execute(request(ctx, &who, &changed), proof(&issue), None, now())
                .is_err()
        );
        assert!(
            lab.writer()
                .execute(request(ctx, &sibling, &op), proof(&issue), None, now())
                .is_err()
        );
        let mut wrong = proof(&issue).unwrap();
        wrong.token = "wrong";
        assert!(
            lab.writer()
                .execute(req(), Some(wrong), None, now())
                .is_err()
        );
        let executions = lab.race(|_, w| {
            w.execute(req(), proof(&issue), Some("saved"), now())
                .unwrap()
        });
        assert_eq!(executions[0].invocation, executions[1].invocation);
        assert_eq!(executions[0].output["client"]["id"], other);
        lab.reopen();
        let prior = lab.writer().execute(req(), None, None, now()).unwrap();
        assert_eq!(prior.invocation, executions[0].invocation);
        assert!(
            lab.writer()
                .execute(request(ctx, &who, &changed), None, None, now())
                .err()
                .unwrap()
                .starts_with("OPS-010")
        );
        let s = lab.state();
        assert_eq!(s.invocations.len(), 1);
        assert_eq!(s.invocations[0]["correlation"], "saved");
        let a = s.trust.active().unwrap();
        let id = proof(&issue).unwrap().challenge;
        assert!(a.clients[&other].removed);
        assert_eq!(a.approvals[id].revision, issue["challenge"]["actHash"]);
        assert_eq!(a.approvals[id].signer, key);
        assert_eq!(
            a.notices
                .iter()
                .filter(|n| n["invocation"] == prior.invocation)
                .count(),
            1
        );
        lab.absent(
            &[
                &good["signature"],
                &issue["challenge"]["nonce"],
                &issue["requestToken"],
                &issue["challenge"]["promptRef"],
            ]
            .map(|v| v.as_str().unwrap().to_owned()),
        );
    })
}

#[test]
fn renewed_codes_are_private_across_both_commit_faults() {
    for landed in [false, true] {
        on_store(|lab, ctx| {
            let mut w = lab.writer();
            found(&mut w, ctx);
            let who = authenticated(&mut w, "primary").unwrap();
            let op = operation("renew-codes.v1", json!({}));
            let req = || request(ctx, &who, &op);
            let issue = w.ask(req(), now()).unwrap();
            let a = answer(&issue, &key_id(&w, "first"), "first", "approve");
            w.answer(ctx, &who, a, now()).unwrap();
            w.store.fault.replace(Some(if landed {
                WriteFault::DirectorySync
            } else {
                WriteFault::Write
            }));
            assert!(w.execute(req(), proof(&issue), None, now()).is_err());
            lab.reopen();
            assert_eq!(lab.state().invocations.len(), usize::from(landed));
            let mut w = lab.writer();
            let retry = w.execute(req(), proof(&issue), None, now());
            if landed {
                let result = retry.unwrap();
                assert!(result.codes.is_none() && result.output.get("codes").is_none());
                assert!(w.ask(req(), now()).is_err());
            } else {
                assert!(retry.is_err());
                let fresh = w.ask(req(), now()).unwrap();
                let a = answer(&fresh, &key_id(&w, "first"), "first", "approve");
                w.answer(ctx, &who, a, now()).unwrap();
                let result = w.execute(req(), proof(&fresh), None, now()).unwrap();
                let codes = receive(&mut w, result.codes.unwrap());
                assert!(w.execute(req(), None, None, now()).unwrap().codes.is_none());
                lab.absent(&codes);
            }
            assert_eq!(lab.state().invocations.len(), 1);
        })
    }
}

#[test]
fn decision_uses_installed_marks_and_checks_grant_ceiling() {
    let mut ctx = console::tests::context();
    let mut parent = Requirement::controller(&ctx, "renew-codes.v1").unwrap();
    assert!(!parent.signed());
    let remove = |has_clients, ends_work| Effect::Retirement {
        ends_work,
        has_clients,
    };
    assert!(!parent.with(remove(false, false)).unwrap().signed());
    assert!(parent.with(remove(false, true)).unwrap().signed());
    let clients = parent.with(remove(true, false)).unwrap();
    assert!(clients.signed() && !clients.hardware() && !clients.destroys_data());
    assert!(parent.with(Effect::SecretReplacement).unwrap().hardware());
    for (root, sensitive, expires, expected) in [
        (false, false, Some(now()), Some(false)),
        (false, true, Some(now()), Some(true)),
        (false, false, Some(now() + Duration::nanoseconds(1)), None),
        (false, false, None, None),
        (true, false, None, Some(true)),
        (true, false, Some(now() + Duration::days(1)), Some(false)),
    ] {
        assert_eq!(
            parent
                .with(Effect::Grant {
                    root,
                    sensitive,
                    expires,
                    ceiling: Some(now())
                })
                .ok()
                .map(Requirement::signed),
            expected
        );
    }
    parent.include(Requirement::controller(&ctx, "purge.v1").unwrap());
    assert!(parent.hardware() && parent.destroys_data());
    ctx.core_environment
        .scopes
        .get_mut("core")
        .unwrap()
        .contracts
        .get_mut("purge.v1")
        .unwrap()["spec"]["destroysData"] = json!(false);
    assert!(
        !Requirement::controller(&ctx, "purge.v1")
            .unwrap()
            .hardware()
    );
}

#[test]
fn denial_expiry_and_unsigned_members_do_not_advance_an_act() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        let key = key_id(&w, "first");
        let op = operation("renew-codes.v1", json!({}));
        let req = || request(ctx, &who, &op);
        let issue = w.ask(req(), now()).unwrap();
        let denied = answer(&issue, &key, "first", "deny");
        let initial = w.store.snapshot().unwrap();
        let mut extra = denied.clone();
        extra["pick"] = json!("123");
        assert!(w.answer(ctx, &who, extra, now()).is_err());
        for k in [
            "challengeId",
            "actHash",
            "requester",
            "expires",
            "nonce",
            "promptRef",
            "client",
            "keyId",
        ] {
            let mut changed = denied.clone();
            changed[k] = json!("different");
            signature(&mut changed, "first", "answer-v1");
            assert!(w.answer(ctx, &who, changed, now()).is_err(), "{k}");
        }
        assert_eq!(w.store.snapshot().unwrap(), initial);
        assert_eq!(
            w.answer(ctx, &who, denied, now()).unwrap(),
            json!({"acknowledged":true})
        );
        assert!(
            w.answer(ctx, &who, answer(&issue, &key, "first", "approve"), now())
                .is_err()
        );
        assert!(w.execute(req(), proof(&issue), None, now()).is_err());
        let issue = w.ask(req(), now()).unwrap();
        let end = now() + Duration::seconds(60);
        assert!(
            w.answer(ctx, &who, answer(&issue, &key, "first", "approve"), end)
                .is_err()
        );
        let next = w.ask(req(), end).unwrap();
        w.answer(ctx, &who, answer(&next, &key, "first", "approve"), end)
            .unwrap();
        assert!(
            w.execute(req(), proof(&next), None, end + Duration::seconds(60))
                .is_err()
        );
        assert!(lab.state().invocations.is_empty());
    })
}

#[test]
fn lost_authority_or_a_changed_revision_blocks_decision_and_spend() {
    for at_spend in [false, true] {
        on_store(|lab, ctx| {
            let mut w = lab.writer();
            found(&mut w, ctx);
            let who = authenticated(&mut w, "primary").unwrap();
            let op = operation("renew-codes.v1", json!({}));
            let key = key_id(&w, "first");
            let req = || request(ctx, &who, &op);
            let issue = w.ask(req(), now()).unwrap();
            let decision = answer(&issue, &key, "first", "approve");
            if at_spend {
                w.answer(ctx, &who, decision.clone(), now()).unwrap();
            }
            let original = w.store.snapshot().unwrap();
            let original_plan = op.plan(&original, ctx, &who, now()).unwrap();
            let target = original_plan.target["id"].as_str().unwrap();
            for (id, k, v) in [
                (MANAGEMENT, "revision", json!("later")),
                (MANAGEMENT, "open", json!(false)),
                (MANAGEMENT, "expires", json!(timestamp(now()))),
                (MANAGEMENT, "filters", json!(["narrower"])),
                (target, "revision", json!("new")),
                (ROOT, "revision", json!("new")),
            ] {
                w.update(|s| {
                    s.objects.iter_mut().find(|o| o["id"] == id).unwrap()[k] = v;
                    Ok(())
                })
                .unwrap();
                let changed = w.store.snapshot().unwrap();
                if at_spend {
                    assert!(
                        w.execute(req(), proof(&issue), None, now()).is_err(),
                        "{id} {k}"
                    );
                } else {
                    assert!(
                        w.answer(ctx, &who, decision.clone(), now()).is_err(),
                        "{id} {k}"
                    );
                }
                assert_eq!(changed, w.store.snapshot().unwrap());
                w.update(|s| {
                    s.objects = original.objects.clone();
                    Ok(())
                })
                .unwrap();
            }
            let mut changed = ctx.clone();
            changed
                .core_environment
                .scopes
                .get_mut("core")
                .unwrap()
                .contracts
                .get_mut("renew-codes.v1")
                .unwrap()["spec"]["destroysData"] = json!(true);
            if at_spend {
                assert!(
                    w.execute(request(&changed, &who, &op), proof(&issue), None, now())
                        .is_err()
                );
            } else {
                assert!(w.answer(&changed, &who, decision, now()).is_err());
            }
            assert_eq!(original, lab.state());
        })
    }
}

#[test]
fn software_cannot_approve_either_hardware_case_and_revocation_voids_an_answer() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        enroll(&mut w, &who, "software", false);
        let software = key_id(&w, "software");
        let first = key_id(&w, "first");
        let mut declared = ctx.clone();
        declared
            .core_environment
            .scopes
            .get_mut("core")
            .unwrap()
            .contracts
            .get_mut("renew-codes.v1")
            .unwrap()["spec"]["destroysData"] = json!(true);
        let renew = operation("renew-codes.v1", json!({}));
        let revoke = operation(
            "revoke-confirmer.v1",
            json!({"interface":"root","keyId":first,"reason":"loss"}),
        );
        for (context, op, destroys) in [(&declared, &renew, true), (ctx, &revoke, false)] {
            let issue = w.ask(request(context, &who, op), now()).unwrap();
            assert_eq!(issue["challenge"]["destroysData"], destroys);
            assert_eq!(issue["challenge"]["requiredKeyClass"], "hardware");
            let decision = answer(&issue, &software, "software", "approve");
            assert!(w.answer(context, &who, decision, now()).is_err());
            let denied = answer(&issue, &first, "first", "deny");
            if destroys {
                w.answer(context, &who, denied, now()).unwrap();
            } else {
                assert!(w.answer(context, &who, denied, now()).is_err());
            }
        }
        let later = now() + Duration::seconds(61);
        let issue = w.ask(request(ctx, &who, &renew), later).unwrap();
        w.answer(
            ctx,
            &who,
            answer(&issue, &software, "software", "approve"),
            later,
        )
        .unwrap();
        let revoke = operation(
            "revoke-confirmer.v1",
            json!({"interface":"root","keyId":software,"reason":"loss"}),
        );
        let revocation = || Confirmation {
            key: None,
            ..request(ctx, &who, &revoke)
        };
        let second = w.ask(revocation(), later).unwrap();
        w.answer(
            ctx,
            &who,
            answer(&second, &first, "first", "approve"),
            later,
        )
        .unwrap();
        w.execute(revocation(), proof(&second), None, later)
            .unwrap();
        assert!(
            w.execute(request(ctx, &who, &renew), proof(&issue), None, later)
                .is_err()
        );
        assert_eq!(lab.state().invocations.len(), 1);
    })
}
#[test]
fn malformed_frames_cannot_gain_an_actor_or_an_invocation() {
    use axum::http::Request as Frame;
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let original = w.store.snapshot().unwrap();
        let mut conn = Connection::admitted(PEER, &original).unwrap();
        let request =
            || Frame::post("/client/challenge").header("content-type", "application/json");
        for (builder, body) in [
            (request(), r#"{"inputs":{"a":1,"a":2}}"#),
            (request(), r#"{"inputs":{"a":9007199254740993}}"#),
            (request(), r#"[{}]"#),
            (
                request()
                    .header("conduit-client", "ImEi")
                    .header("Conduit-Client", "ImIi"),
                "{}",
            ),
            (request().header("conduit-client", "ImEi,ImIi"), "{}"),
            (request().header("conduit-client", "ImEiIA"), "{}"),
            (request().header("conduit-caller", "ImEi"), "{}"),
            (request().header("conduit-correlation", "ImEi"), "{}"),
            (request().header("conduit-challenge-id", "ImEi"), "{}"),
            (request().header("conduit-request-token", "ImEi"), "{}"),
            (
                Frame::post("/operations/renew-codes.v1").header("content-type", "text/plain"),
                "{}",
            ),
            (Frame::post("/client/answer?proof=x"), "{}"),
        ] {
            let (parts, _) = builder.body(()).unwrap().into_parts();
            let result = w
                .http(ctx, &mut conn, &parts, body.as_bytes(), now())
                .unwrap();
            assert_eq!(result.status(), 400);
            let h = result.headers();
            assert_eq!(h["content-type"], "application/problem+json");
            assert_eq!(h["conduit-reason"], "invalid");
            assert!(
                !h.contains_key("conduit-outcome")
                    && !h.contains_key("conduit-invocation")
                    && !h.contains_key("conduit-interface")
            );
        }
        let mut only = Connection::first_contact(PEER, &original).unwrap();
        let (parts, _) = request().body(()).unwrap().into_parts();
        assert!(w.http(ctx, &mut only, &parts, b"", now()).is_err());
        assert_eq!(original, lab.state());
    })
}

#[tokio::test]
async fn first_contact_http_spends_one_invitation_and_returns_only_a_pending_reference() {
    use axum::http::Request as Frame;
    let ctx = console::tests::context();
    let mut lab = Lab::new(crate::store_checks::selected().0);
    let mut w = lab.writer();
    found(&mut w, &ctx);
    let invite = w
        .invite(
            ROOT,
            Purpose::EnrollClient,
            now(),
            now() + Duration::seconds(60),
        )
        .unwrap();
    let (parts, _) = Frame::post("/client/join")
        .header("content-type", "application/json")
        .body(())
        .unwrap()
        .into_parts();
    let device = Peer { program: [75; 20] };
    let send = |w: &mut Writer<'_>, body: &Value| {
        let mut conn = Connection::first_contact(device, &w.store.snapshot().unwrap()).unwrap();
        w.http(&ctx, &mut conn, &parts, &canonical(body).unwrap(), now())
            .unwrap()
    };
    let input =
        json!({"invitation":invite,"kind":"device-p256","purpose":"enroll-client","subject":ROOT});
    let res = send(&mut w, &input);
    assert_eq!(res.status(), 200);
    assert!(!res.headers().contains_key("conduit-interface"));
    let challenge: Value = serde_json::from_slice(
        &axum::body::to_bytes(res.into_body(), http::LIMIT)
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(challenge["clientId"].is_string());
    assert_eq!(send(&mut w, &input).status(), 403);
    let proof = json!(possession(&challenge, "app", false));
    let response = send(&mut w, &proof);
    assert_eq!(response.status(), 200);
    let accepted: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), http::LIMIT)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(accepted.as_object().unwrap().len(), 1);
    assert!(accepted["join"].is_string());
    assert_eq!(send(&mut w, &proof).status(), 403);
    assert!(Connection::admitted(device, &lab.state()).is_err());
    assert_eq!(lab.state().trust.active().unwrap().clients.len(), 1);
}

#[test]
fn every_resolved_member_contributes_to_the_signed_act() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        let op = operation("renew-codes.v1", json!({}));
        let req = || request(ctx, &who, &op);
        let issue = w.ask(req(), now()).unwrap();
        let key = key_id(&w, "first");
        let initial = w.store.snapshot().unwrap();
        let plan = op.plan(&initial, ctx, &who, now()).unwrap();
        let (_, act) = plan.resolve(&initial, Some("once"), now()).unwrap();
        let hash = |terms: &Value| digest(canonical(&json!(["act-v1", terms])).unwrap());
        assert_eq!(hash(&act), issue["challenge"]["actHash"]);
        for member in [
            "installation",
            "caller",
            "client",
            "interface",
            "operation",
            "inputs",
            "conduits",
            "targets",
            "constraints",
            "effects",
            "idempotencyKey",
            "destroysData",
            "requiredKeyClass",
        ] {
            assert!(act.get(member).is_some(), "{member}");
            let mut altered = act.clone();
            altered[member] = Value::Null;
            let mut fields = answer(&issue, &key, "first", "approve");
            fields["actHash"] = json!(hash(&altered));
            signature(&mut fields, "first", "answer-v1");
            assert!(w.answer(ctx, &who, fields, now()).is_err(), "{member}");
        }
        assert_eq!(initial, w.store.snapshot().unwrap());
        let decision = answer(&issue, &key, "first", "approve");
        w.answer(ctx, &who, decision, now()).unwrap();
        let mut other_key = req();
        other_key.key = Some("different");
        assert!(w.execute(other_key, proof(&issue), None, now()).is_err());
        let result = w.execute(req(), proof(&issue), None, now()).unwrap();
        let memory = w.store.take().unwrap();
        assert_eq!(memory.output_times[&result.invocation], timestamp(now()));
        w.store.remember(memory);
        w.update(|s| {
            s.invocations[0].as_object_mut().unwrap().remove("retained");
            Ok(())
        })
        .unwrap();
        assert!(
            w.execute(req(), None, None, now())
                .err()
                .unwrap()
                .starts_with("OPS-034")
        );
        assert_eq!(lab.state().invocations.len(), 1);
    })
}

#[test]
fn client_retirement_preserves_the_home_and_refuses_unregister_before_review() {
    on_store(|lab, ctx| {
        let id = uuid::Uuid::new_v4().to_string();
        let home = lab.directory.path().join("objects").join(&id);
        let mut w = lab.writer();
        found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        w.update(|state| {
            let pool = state
                .objects
                .iter()
                .find(|o| o["kind"] == "Pool" && o["name"] == "core")
                .unwrap()["id"]
                .clone();
            state.allocated_ids.insert(id.clone());
            state.objects.push(
                json!({"kind":"Resource","id":id,"name":"kept","owner":{"kind":"Pool","id":pool},
                "state":"registered","revision":"current"}),
            );
            Ok(())
        })
        .unwrap();
        crate::store::private_directory(&home).unwrap();
        let object = json!({"kind":"Resource","name":"kept"});
        let mut retire = operation("retire.v1", json!({"object":object}));
        retire.route = "core".into();
        let reply = w
            .invoke(request(ctx, &who, &retire), None, None, now(), None)
            .unwrap();
        assert_eq!(
            dispatch::meta(&reply, ctx, "outcome"),
            "succeeded",
            "{reply}"
        );
        lab.reopen();
        let state = lab.state();
        let kept = state.objects.iter().find(|o| o["id"] == id).unwrap();
        assert_eq!(kept["state"], "retired");
        assert_eq!(kept["shutdown"], "confirmed");
        assert_eq!(kept["status"]["removalBlocker"], "resource-data");
        let mut w = lab.writer();
        let who = authenticated(&mut w, "primary").unwrap();
        let unregister = operation(
            "unregister.v1",
            json!({"object":object,"revision":"current"}),
        );
        let req = || request(ctx, &who, &unregister);
        assert!(w.ask(req(), now()).unwrap_err().starts_with("LIF-035"));
        let reply = w.invoke(req(), None, None, now(), None).unwrap();
        assert_eq!(dispatch::meta(&reply, ctx, "reason"), "refused");
        let diagnostic = &reply["structuredContent"]["diagnostics"][0];
        assert_eq!(diagnostic["ruleId"], "LIF-035");
        assert!(
            diagnostic["message"]["text"]
                .as_str()
                .unwrap()
                .contains("purge.v1")
        );
        for (args, reason, rule) in [
            (
                json!({"resourceId":"missing","revision":"current"}),
                "invalid",
                "OPS-029",
            ),
            (
                json!({"resourceId":id,"revision":"old"}),
                "conflict",
                "REV-002",
            ),
            (
                json!({"resourceId":id,"revision":"current"}),
                "refused",
                "CNF-001",
            ),
        ] {
            let purge = operation("purge.v1", args);
            let reply = w
                .invoke(request(ctx, &who, &purge), None, None, now(), None)
                .unwrap();
            assert_eq!(dispatch::meta(&reply, ctx, "reason"), reason, "{reply}");
            assert_eq!(reply["structuredContent"]["diagnostics"][0]["ruleId"], rule);
        }
        let after = lab.state();
        assert_eq!(after.invocations, state.invocations);
        assert_eq!(after.objects, state.objects);
        assert_eq!(after.record_gaps, state.record_gaps);
        assert!(home.is_dir());
        let purge = operation("purge.v1", json!({"resourceId":id,"revision":"current"}));
        let issue = lab.writer().ask(request(ctx, &who, &purge), now());
        assert_eq!(lab.state().invocations, state.invocations);
        assert_eq!(
            lab.state().trust.active().unwrap().approvals.len(),
            state.trust.active().unwrap().approvals.len()
        );
        let issue = issue.unwrap();
        assert_eq!(issue["challenge"]["requiredKeyClass"], "hardware");
        assert_eq!(issue["challenge"]["destroysData"], true);
        assert!(
            issue["challenge"]["prompt"]
                .as_str()
                .unwrap()
                .contains(&format!("Resource {id} at revision current on Machine "))
        );
        for term in [
            "storage",
            "machine",
            "providerRevision",
            "runtimeIdentity",
            "Permanently erase",
        ] {
            assert!(
                issue["challenge"]["prompt"]
                    .as_str()
                    .unwrap()
                    .contains(term),
                "{term}"
            );
        }
        let mut w = lab.writer();
        let decision = answer(&issue, &key_id(&w, "first"), "first", "approve");
        let displaced = home.with_extension("held");
        std::fs::rename(&home, &displaced).unwrap();
        std::os::unix::fs::symlink(&displaced, &home).unwrap();
        let req = || request(ctx, &who, &purge);
        assert!(w.ask(req(), now()).unwrap_err().starts_with("LIF-035"));
        assert!(w.answer(ctx, &who, decision.clone(), now()).is_err());
        std::fs::remove_file(&home).unwrap();
        std::fs::rename(&displaced, &home).unwrap();
        w.answer(ctx, &who, decision, now()).unwrap();
        std::fs::rename(&home, &displaced).unwrap();
        crate::store::private_directory(&home).unwrap();
        let rejected = w.invoke(req(), proof(&issue), None, now(), None).unwrap();
        assert_eq!(
            rejected["structuredContent"]["diagnostics"][0]["ruleId"],
            "LIF-035"
        );
        assert!(home.is_dir() && displaced.is_dir());
        let after = lab.state();
        assert_eq!(after.invocations, state.invocations);
        assert_eq!(
            after.trust.active().unwrap().approvals.len(),
            state.trust.active().unwrap().approvals.len()
        );

        std::fs::remove_dir(&home).unwrap();
        std::fs::rename(&displaced, &home).unwrap();
        let results = lab.race(|_, w| {
            let mut intents = vec![];
            let r = w.invoke(req(), proof(&issue), None, now(), Some(&mut intents));
            for intent in &mut intents {
                w.reservations
                    .await_scripted_completion(intent.permit.take().unwrap());
            }
            (r, intents.len())
        });
        assert_eq!(results.iter().map(|r| r.1).sum::<usize>(), 1);
        assert_eq!(
            results
                .iter()
                .filter(|(r, _)| r.as_ref().is_ok_and(|r| r["pending"] == true))
                .count(),
            1
        );
        let committed = lab.state();
        assert_eq!(
            committed.trust.active().unwrap().approvals.len(),
            state.trust.active().unwrap().approvals.len() + 1
        );
        let v = committed.invocations.last().unwrap();
        let invocation = v["id"].as_str().unwrap();
        let mut w = lab.writer();
        for (key, rule) in [
            (None, "REV-014"),
            (Some("other"), "REV-014"),
            (Some("once"), "OPS-032"),
        ] {
            let mut competing = req();
            competing.key = key;
            let reply = w.invoke(competing, None, None, now(), None).unwrap();
            assert_eq!(dispatch::meta(&reply, ctx, "reason"), "conflict");
            assert_eq!(reply["structuredContent"]["diagnostics"][0]["ruleId"], rule);
            assert_eq!(
                dispatch::meta(&reply, ctx, "invocation"),
                &if rule == "OPS-032" {
                    json!(invocation)
                } else {
                    Value::Null
                }
            );
        }
        w.update_with_store(None, |trial, _, store| {
            check_erasure_delivery(ctx, store, &trial.state, invocation, &id);
            *trial = conduit_controller::step(
                &trial.state,
                Input::Complete {
                    evidence: dispatch::evidence(now())?,
                    invocation: invocation.into(),
                    attempt: 1,
                    completion: conduit_controller::requests::Completion::NotSent,
                },
                ctx,
            )?;
            assert_eq!(dispatch::meta(&trial.reply, ctx, "reason"), "unavailable");
            Ok(())
        })
        .unwrap();
        assert!(w.reservations.is_empty() && home.is_dir());
        lab.reopen();
        assert!(
            !lab.state()
                .invocations
                .iter()
                .any(|v| v["id"] == invocation)
        );
    });
}

#[test]
fn installed_purge_checks_at_dispatch_and_spends_once() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        enroll(&mut w, &who, "software", false);
        let op = operation("purge.v1", json!({"before":"2020-01-01T00:00:00Z"}));
        let req = || request(ctx, &who, &op);
        let missing = w.invoke(req(), None, None, now(), None).unwrap();
        assert_eq!(
            dispatch::meta(&missing, ctx, "reason"),
            "refused",
            "{missing}"
        );
        assert_eq!(
            missing["structuredContent"]["diagnostics"][0]["ruleId"], "CNF-001",
            "{missing}"
        );
        let issue = w.ask(req(), now()).unwrap();
        assert_eq!(issue["challenge"]["requiredKeyClass"], "hardware");
        let weak = answer(&issue, &key_id(&w, "software"), "software", "approve");
        assert!(w.answer(ctx, &who, weak, now()).is_err());
        let good = answer(&issue, &key_id(&w, "first"), "first", "approve");
        w.answer(ctx, &who, good, now()).unwrap();
        let changed = operation("purge.v1", json!({"before":"2021-01-01T00:00:00Z"}));
        let denied = w
            .invoke(
                request(ctx, &who, &changed),
                proof(&issue),
                None,
                now(),
                None,
            )
            .unwrap();
        assert_eq!(dispatch::meta(&denied, ctx, "reason"), "refused");
        let mut seeded = vec![];
        w.update(|state| {
            for (year, action) in [
                (2019, "removed"),
                (2020, "boundary"),
                (2021, "later"),
                (2019, "records-purged"),
                (2019, "resource-purged"),
            ] {
                let mut r = state.records[0].clone();
                r["id"] = json!(uuid::Uuid::new_v4().to_string());
                r["time"] = json!(format!("{year}-01-01T00:00:00Z"));
                r["type"] = json!("object-change");
                r["data"] = json!({"action":action});
                seeded.push(r.clone());
                state.records.push(r);
            }
            Ok(())
        })
        .unwrap();
        let before = lab.state();
        let ok = lab
            .writer()
            .invoke(req(), proof(&issue), Some("original"), now(), None)
            .unwrap();
        assert_eq!(dispatch::meta(&ok, ctx, "outcome"), "succeeded", "{ok}");
        lab.reopen();
        let replay = lab
            .writer()
            .invoke(req(), None, Some("later"), now(), None)
            .unwrap();
        let state = lab.state();
        assert!(!state.records.contains(&seeded[0]));
        for kept in &seeded[1..] {
            assert!(state.records.contains(kept), "{}", kept["data"]["action"]);
        }
        assert_eq!(
            state.record_gaps.last().unwrap()["records"][0]["id"],
            seeded[0]["id"]
        );
        let v = state.invocations.last().unwrap();
        assert_eq!(v["approvalId"], issue["challenge"]["challengeId"]);
        assert_eq!(v["correlation"], "original");
        assert_eq!(dispatch::meta(&replay, ctx, "invocation"), &v["id"]);
        assert_eq!(state.invocations.len(), before.invocations.len() + 1);
        assert_eq!(
            state.trust.active().unwrap().approvals.len(),
            before.trust.active().unwrap().approvals.len() + 1
        );
    });
}

// Stand in for a slow implementation. Hold its single intent at the test
// boundary while a different authenticated client follows the invocation.
pub(super) fn start_task(w: &mut Writer<'_>, ctx: &Context, who: &Principal) -> Value {
    w.update(|state|{
        let op="example.org/jobs#start.v1";
        let schema=json!({"scopes":{"jobs":{"address":"example.org/jobs","manifest":{},"contracts":{
            "start.v1":{"kind":"Operation","metadata":{"name":"start.v1"},"spec":{"inputSchema":{"type":"object"},"deduplicates":true}},
            "jobs.v1":{"kind":"Capability","spec":{"operations":[op]}},
            "worker.v1":{"kind":"Type","spec":{"controls":[],"offers":["#jobs.v1"]}}
        }}}});
        state.objects.push(json!({"id":"worker","kind":"Resource","name":"worker","from":"example.org/jobs#worker",
            "state":"ready","revision":1,"type":"example.org/jobs#worker.v1","config":{},
            "schema_environment":schema,"contract_scope":"jobs",
            "resolved_implementations":{(op):{"source":"project","item":{"command":["test"],"plain":true}}}}));
        state.objects.push(json!({"kind":"Conduit","id":"work","name":"work","local_name":"jobs","protocol":"mcp",
            "consumer":who.interface(),"target":"worker","open":true,"state":"ready","operations":[op]}));
        Ok(())
    }).unwrap();
    let op = Operation {
        route: "jobs".into(),
        operation: "start.v1".into(),
        inputs: json!({}),
    };
    let mut intents = vec![];
    let r = w
        .invoke(
            request(ctx, who, &op),
            None,
            Some("lost"),
            now(),
            Some(&mut intents),
        )
        .unwrap();
    assert_eq!(r["pending"], true, "{r}");
    assert_eq!(intents.len(), 1);
    assert_eq!(intents[0]["invocation"], r["invocation"]);
    r["invocation"].clone()
}

#[test]
fn sibling_rejoins_and_replaces_signed_cancellation_without_dispatching_again() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        admit(&mut w, &who, "other");
        let other = authenticated(&mut w, "other").unwrap();
        let id = start_task(&mut w, ctx, &who);
        let get = json!({"taskId":id,"action":"get"});
        let cancel = json!({"taskId":id,"action":"cancel"});
        let op = task::cancellation(cancel.clone()).unwrap();
        let approve = |w: &mut Writer<'_>, actor: &Principal| {
            let challenge = w
                .ask(
                    Confirmation {
                        context: ctx,
                        who: actor,
                        operation: &op,
                        key: None,
                    },
                    now(),
                )
                .unwrap();
            let a = answer(&challenge, &key_id(w, "first"), "first", "approve");
            w.answer(ctx, actor, a, now()).unwrap();
            challenge
        };
        let old = approve(&mut w, &who);
        let prior = lab.state();
        let mut w = lab.writer();
        for body in [
            json!({"correlation":"lost"}),
            json!({"target":"worker","idempotencyKey":"once"}),
        ] {
            let v = task::lookup(&prior, ctx, &other, &body, now()).unwrap();
            assert_eq!(v["taskId"], id);
            assert_eq!(v["attempt"], 1);
            assert!(v.get("result").is_none());
        }
        assert_eq!(
            w.task(ctx, &other, get.clone(), None, now(), None)
                .unwrap()
                .body["state"],
            "pending"
        );
        // V-18f §3.1.1–2 journals the one durable get record even without a
        // Fleet. This task read is outside the feed-read exception (§3.4.5).
        let mut observed = (*lab.state()).clone();
        let record = observed.records.pop().unwrap();
        assert_eq!(record["type"], "task-continuation");
        assert_eq!(record["data"]["action"], "get");
        assert_eq!(record["data"]["client"]["id"], other.client());
        assert!(
            observed
                .allocated_ids
                .remove(record["id"].as_str().unwrap())
        );
        let expected = crate::tests::expect_controller_event(
            &prior,
            &observed,
            "record",
            json!({"record":record["id"],"source":record["source"],"time":record["time"]}),
        );
        assert_eq!(expected, observed);
        let mut w = lab.writer();
        let takeover = json!({"taskId":id,"action":"get","takeover":true});
        w.task(ctx, &other, takeover, None, now(), None).unwrap();
        let mut intents = vec![];
        assert!(
            w.task(
                ctx,
                &who,
                cancel.clone(),
                proof(&old),
                now(),
                Some(&mut intents)
            )
            .is_err()
        );
        assert!(intents.is_empty());
        assert!(
            !lab.state()
                .trust
                .active()
                .unwrap()
                .unfinished
                .contains_key(old["challenge"]["challengeId"].as_str().unwrap())
        );
        assert!(
            lab.writer()
                .ask(
                    Confirmation {
                        context: ctx,
                        who: &who,
                        operation: &op,
                        key: None
                    },
                    now()
                )
                .is_err()
        );
        let fresh = approve(&mut lab.writer(), &other);
        let end = lab
            .writer()
            .task(
                ctx,
                &other,
                cancel,
                proof(&fresh),
                now(),
                Some(&mut intents),
            )
            .unwrap();
        assert_eq!(intents.len(), 1);
        assert_eq!(intents[0]["kind"], "cancel");
        assert_eq!(end.body["result"]["outcome"], "unknown");
        lab.reopen();
        let state = lab.state();
        assert_eq!(state.invocations.len(), 1);
        let cancel = state
            .records
            .iter()
            .find(|r| r["type"] == "task-continuation" && r["data"]["action"] == "cancel")
            .unwrap();
        assert_eq!(cancel["data"]["requester"], who.client());
        assert_eq!(cancel["data"]["client"]["id"], other.client());
        assert_eq!(state.invocations[0]["client_task"]["generation"], 1);
        assert_eq!(state.invocations[0]["client_task"]["owner"], other.client());
        assert_eq!(state.invocations[0]["client"]["id"], who.client());
        assert_eq!(
            lab.writer()
                .task(ctx, &who, get, None, now(), None)
                .unwrap()
                .body,
            end.body
        );
    });
}

#[test]
fn lookup_hides_foreign_and_ambiguous_and_checks_original_grant() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        let id = start_task(&mut w, ctx, &who);
        let saved = json!({"correlation":"lost"});
        let mut s = (*lab.state()).clone();
        let lookup = |s: &State, v: &Value| task::lookup(s, ctx, &who, v, now());
        let hidden = lookup(&s, &json!({"correlation":"absent"})).unwrap_err();
        assert!(hidden.starts_with("IFC-016"));
        for v in [
            json!({}),
            json!({"target":"worker"}),
            json!({"correlation":""}),
            json!({"correlation":"lost","taskId":id}),
        ] {
            assert!(lookup(&s, &v).unwrap_err().starts_with("IFC-080"));
        }
        s.invocations[0]["sender"] = json!("other");
        assert_eq!(lookup(&s, &saved).unwrap_err(), hidden);
        s.invocations[0]["sender"] = json!(ROOT);
        s.invocations.push(s.invocations[0].clone());
        assert_eq!(lookup(&s, &saved).unwrap_err(), hidden);
        s.invocations.pop();
        let p = s.objects.iter_mut().find(|o| o["id"] == "work").unwrap();
        let mut replacement = p.clone();
        p["open"] = json!(false);
        replacement["id"] = json!("different");
        s.objects.push(replacement);
        assert!(lookup(&s, &saved).unwrap_err().starts_with("ACC-001"));
    })
}

#[test]
fn opening_an_indefinite_grant_records_its_signer_and_both_endpoints() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        enroll(&mut w, &who, "software", false);
        w.update(|s| {
            let mut p = s
                .objects
                .iter()
                .find(|o| o["id"] == MANAGEMENT)
                .unwrap()
                .clone();
            p["id"] = json!("report");
            p["name"] = json!("report");
            p["local_name"] = json!("report");
            p["operations"] = json!([format!("{}#list.v1", ctx.core_package)]);
            p["open"] = json!(false);
            p["state"] = json!("registered");
            s.objects.push(p);
            Ok(())
        })
        .unwrap();
        let op = Operation {
            route: "access".into(),
            operation: "open.v1".into(),
            inputs: json!({"conduit":"report"}),
        };
        let req = || request(ctx, &who, &op);
        let refused = w.invoke(req(), None, None, now(), None).unwrap();
        assert_eq!(
            refused["structuredContent"]["diagnostics"][0]["ruleId"], "CNF-001",
            "{refused}"
        );
        let issue = w.ask(req(), now()).unwrap();
        let key = key_id(&w, "software");
        w.answer(
            ctx,
            &who,
            answer(&issue, &key, "software", "approve"),
            now(),
        )
        .unwrap();
        w.update(|s| {
            s.objects.iter_mut().find(|o| o["id"] == ROOT).unwrap()["revision"] = json!("changed");
            Ok(())
        })
        .unwrap();
        let denied = w.invoke(req(), proof(&issue), None, now(), None).unwrap();
        assert_eq!(dispatch::meta(&denied, ctx, "reason"), "refused");
        let next = now() + Duration::seconds(60);
        let issue = w.ask(req(), next).unwrap();
        w.answer(ctx, &who, answer(&issue, &key, "software", "approve"), next)
            .unwrap();
        let ok = w.invoke(req(), proof(&issue), None, next, None).unwrap();
        assert_eq!(dispatch::meta(&ok, ctx, "outcome"), "succeeded", "{ok}");
        let state = lab.state();
        let a = state.trust.active().unwrap();
        let approval = &a.approvals[issue["challenge"]["challengeId"].as_str().unwrap()];
        assert_eq!(approval.signer, key);
        assert_eq!(approval.grants["report"], timestamp(next));
        assert!(
            state
                .objects
                .iter()
                .any(|o| o["id"] == "report" && o["open"] == true)
        );
    })
}

// Branch from one real, committed dispatch. Each completion sees the same
// original permit, provider identity and generation. No branch edits the home.
fn check_erasure_delivery(ctx: &Context, store: &Store, state: &State, invocation: &str, id: &str) {
    use conduit_controller::{Delivery, RecordFault, requests::Completion};
    let claim = RecordFault::delivery(
        dispatch::evidence(now()).unwrap(),
        invocation.into(),
        1,
        Delivery::Handed,
    );
    let mut observed = state.clone();
    store.observe_resource_data(&mut observed);
    for field in [
        "revision",
        "shutdown",
        "state",
        "volume",
        "_resource_generation",
    ] {
        let mut changed = observed.clone();
        changed.objects.iter_mut().find(|o| o["id"] == id).unwrap()[field] = json!("changed");
        assert!(claim.step(changed, ctx).is_err(), "{field}");
    }
    let mut mounted = observed.clone();
    mounted.objects.push(json!({"kind":"Agent","login_resource_place":"/login","config":{"login":{"id":id}},"state":"ready"}));
    assert!(claim.step(mounted, ctx).is_err());
    let mut busy = observed.clone();
    busy.invocations
        .push(json!({"state":"in-progress","object":id,"management":true,"id":"competing"}));
    assert!(claim.step(busy, ctx).is_err());
    let mut stale = observed.clone();
    stale.invocations.last_mut().unwrap()["erasureEpoch"] = json!(0);
    assert!(claim.step(stale, ctx).is_err());
    let unclaimed = conduit_controller::step(
        &observed,
        Input::Recover {
            evidence: dispatch::evidence(now()).unwrap(),
        },
        ctx,
    )
    .unwrap();
    assert!(unclaimed.external_intents.is_empty());
    assert!(
        !unclaimed
            .state
            .invocations
            .iter()
            .any(|v| v["id"] == invocation)
    );
    let unsupported = conduit_controller::step(
        &observed,
        Input::Complete {
            evidence: dispatch::evidence(now()).unwrap(),
            invocation: invocation.into(),
            attempt: 1,
            completion: Completion::NoReceiver,
        },
        ctx,
    )
    .unwrap();
    assert_eq!(
        dispatch::meta(&unsupported.reply, ctx, "reason"),
        "unavailable"
    );
    assert_eq!(
        unsupported.reply["structuredContent"]["diagnostics"][0]["ruleId"],
        "IFC-037"
    );
    assert!(
        !unsupported
            .records
            .iter()
            .any(|r| r["data"]["phase"] == "start")
    );
    let handed = claim.step(observed, ctx).unwrap().state;
    assert!(claim.step(handed.clone(), ctx).is_err());
    let complete = |s: &State, attempt, result: Value| {
        conduit_controller::step(
            s,
            Input::Complete {
                evidence: dispatch::evidence(now()).unwrap(),
                invocation: invocation.into(),
                attempt,
                completion: Completion::Result { result },
            },
            ctx,
        )
        .unwrap()
    };
    let v = handed.invocations.last().unwrap();
    let receipt = conduit_controller::cleanup::receipt(&v["erasure"], &v["id"]);
    let result = json!({"_meta":{format!("{}outcome",ctx.meta_prefix):"succeeded"},"content":[],"structuredContent":receipt});
    assert_eq!(complete(&handed, 2, result.clone()).reply["ignored"], true);
    assert_eq!(
        complete(&handed, 1, result.clone())
            .state
            .invocations
            .last()
            .unwrap()["state"],
        "unknown"
    );
    let failed = json!({"content":[],"isError":true,"_meta":{format!("{}outcome",ctx.meta_prefix):"failed"}});
    assert_eq!(
        complete(&handed, 1, failed.clone())
            .state
            .invocations
            .last()
            .unwrap()["state"],
        "failed"
    );
    let mut superseded = failed.clone();
    superseded["_meta"][format!("{}erasureRule", ctx.meta_prefix)] = json!("OPS-012");
    let refused = complete(&handed, 1, superseded);
    assert_eq!(dispatch::meta(&refused.reply, ctx, "reason"), "conflict");
    let displaced = refused.state.invocations.last().unwrap();
    assert_eq!(displaced["id"], invocation);
    assert_eq!(displaced["erasureSuperseded"], true);
    assert_eq!(displaced["adapterHandoff"], "active");
    assert_ne!(displaced["state"], "in-progress");
    assert!(refused.records.iter().any(|r| r["type"] == "request-ended"
        && r["data"]["reason"] == "conflict"
        && r["data"]["dispatched"] == true));
    assert_eq!(
        refused.reply["structuredContent"]["diagnostics"][0]["ruleId"],
        "OPS-012"
    );
    assert!(refused.records.iter().any(|r| r["type"] == "provider-call"
        && r["data"]["ruleId"] == "OPS-012"
        && r["data"]["reason"] == "conflict"
        && r["data"]["phase"] == "end"));
    assert_eq!(displaced["state"], "unknown");
    // A receipt the provider already holds from an earlier invocation is an
    // effect: the failure names it, and never reads as no effect.
    let mut earlier = receipt.clone();
    earlier["invocation"] = json!("earlier-invocation");
    for (field, value, recorded, message) in [
        (
            "priorErasureReceipt",
            earlier.clone(),
            ("priorErasureInvocation", json!("earlier-invocation")),
            "receipt confirms",
        ),
        (
            "erasureCause",
            json!("owner-access-unavailable"),
            ("erasureCause", json!("owner-access-unavailable")),
            "fchmodat2",
        ),
    ] {
        let mut stopped = failed.clone();
        stopped["_meta"][format!("{}partialEffect", ctx.meta_prefix)] = json!(true);
        stopped["_meta"][format!("{}{field}", ctx.meta_prefix)] = value;
        let refused = complete(&handed, 1, stopped);
        let ended = refused.state.invocations.last().unwrap();
        assert_eq!(ended["state"], "failed");
        assert_eq!(ended["partialEffect"], true);
        assert!(ended.get("purgeTombstone").is_none());
        assert_eq!(ended["cause"][0]["ruleId"], "LIF-035");
        assert!(
            ended["cause"][0]["message"]["text"]
                .as_str()
                .unwrap()
                .contains(message)
        );
        assert!(refused.records.iter().any(|r| r["type"] == "provider-call"
            && r["data"]["phase"] == "end"
            && r["data"][recorded.0] == recorded.1));
        assert!(!refused.records.iter().any(
            |r| r["type"] == "provider-call" && r["data"].get("priorErasureReceipt").is_some()
        ));
    }
    // Without the effect flag, or for other storage, an earlier receipt is
    // malformed and leaves the outcome unknown.
    let mut foreign = earlier.clone();
    foreign["storage"] = json!("another-generation");
    for (partial, proof) in [(json!(false), earlier.clone()), (json!(true), foreign)] {
        let mut stopped = failed.clone();
        stopped["_meta"][format!("{}partialEffect", ctx.meta_prefix)] = partial;
        stopped["_meta"][format!("{}priorErasureReceipt", ctx.meta_prefix)] = proof;
        let ended = complete(&handed, 1, stopped);
        let ended = ended.state.invocations.last().unwrap();
        assert_eq!(ended["state"], "unknown");
        assert!(ended.get("priorErasureInvocation").is_none());
    }
    // Only the closed cause code is recorded.
    let mut unrecognized = failed.clone();
    unrecognized["_meta"][format!("{}erasureCause", ctx.meta_prefix)] = json!("kernel-text");
    let ignored = complete(&handed, 1, unrecognized);
    let ended = ignored.state.invocations.last().unwrap();
    assert_eq!(ended["state"], "failed");
    assert!(ended.get("erasureCause").is_none());
    assert_eq!(ended["cause"][0]["ruleId"], "OPS-003");
    let mut retry = handed.clone();
    retry.invocations.last_mut().unwrap()["previous"] = json!({"state":"unknown"});
    // A superseded repeat keeps the earlier attempt's outcome.
    let mut stale = failed.clone();
    stale["_meta"][format!("{}erasureRule", ctx.meta_prefix)] = json!("OPS-012");
    let repeated = complete(&retry, 1, stale);
    assert_eq!(dispatch::meta(&repeated.reply, ctx, "reason"), "conflict");
    let kept = repeated.state.invocations.last().unwrap();
    assert_eq!(kept["state"], "unknown");
    assert_eq!(kept["erasureSuperseded"], true);
    assert!(kept.get("previous").is_none());
    assert_eq!(
        complete(&retry, 1, failed)
            .state
            .invocations
            .last()
            .unwrap()["state"],
        "unknown"
    );
    let mut missing = handed.clone();
    missing.resource_storage.insert(id.into(), "absent".into());
    let mut stale = missing.clone();
    stale.invocations.last_mut().unwrap()["erasureEpoch"] = json!(0);
    assert_eq!(
        complete(&stale, 1, result.clone())
            .state
            .invocations
            .last()
            .unwrap()["state"],
        "unknown"
    );
    let success = complete(&missing, 1, result.clone());
    assert_eq!(
        success.state.invocations.last().unwrap()["state"],
        "succeeded"
    );
    let fault = RecordFault::from_trial(
        Input::Complete {
            evidence: dispatch::evidence(now()).unwrap(),
            invocation: invocation.into(),
            attempt: 1,
            completion: Completion::Result {
                result: result.clone(),
            },
        },
        &success,
        false,
    )
    .unwrap()
    .step(missing.clone(), ctx)
    .unwrap();
    let unresolved = fault.state.invocations.last().unwrap();
    assert_eq!(unresolved["state"], "unknown");
    assert!(unresolved.get("purgeTombstone").is_none());
    assert_eq!(
        fault
            .records
            .iter()
            .filter(|r| r["type"] == "provider-call" && r["data"]["phase"] == "end")
            .count(),
        1
    );
    assert!(fault.external_intents.is_empty());
    for field in [
        "resourceId",
        "revision",
        "storage",
        "invocation",
        "machine",
        "erased",
        "extra",
    ] {
        let mut wrong = result.clone();
        wrong["structuredContent"][field] = json!("different");
        let unknown = complete(&missing, 1, wrong);
        assert_eq!(
            unknown.state.invocations.last().unwrap()["state"],
            "unknown",
            "{field}"
        );
        assert!(
            unknown
                .state
                .objects
                .iter()
                .any(|o| o["id"] == id && o["status"]["removalBlocker"] == "resource-data")
        );
        let late = complete(&unknown.state, 1, result.clone());
        assert_eq!(late.reply["ignored"], true);
        assert!(
            late.decisions
                .iter()
                .any(|d| d.action == "ignore-late-completion")
        );
        assert!(late.external_intents.is_empty() && late.records.is_empty());
    }
    let crashed = conduit_controller::step(
        &handed,
        Input::Recover {
            evidence: dispatch::evidence(now()).unwrap(),
        },
        ctx,
    )
    .unwrap();
    assert_eq!(
        crashed.state.invocations.last().unwrap()["state"],
        "unknown"
    );
    assert!(crashed.external_intents.is_empty());
    assert_eq!(
        crashed
            .records
            .iter()
            .filter(|r| r["type"] == "provider-call" && r["data"]["phase"] == "end")
            .count(),
        1
    );
}
