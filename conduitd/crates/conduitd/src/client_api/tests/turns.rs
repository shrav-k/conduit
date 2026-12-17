use super::*;

fn offer(w: &mut Writer<'_>, ctx: &Context, who: &Principal, signed: bool) -> Value {
    let id = signed_act::start_task(w, ctx, who);
    // A controlled producer supplies one retry. No sign-in implementation runs.
    w.update(|s| {
        let op = format!("{}#sign-in.v1", ctx.core_package);
        let v = s.invocations.iter_mut().find(|v| v["id"] == id).unwrap();
        let core = json!(ctx.core_environment.scopes["core"]);
        v["held_target"]["schema_environment"]["scopes"]["core"] = core.clone();
        s.objects.iter_mut().find(|o| o["id"] == "worker").unwrap()["schema_environment"]["scopes"]
            ["core"] = core;
        v["contract"] = ctx.core_environment.scopes["core"].contracts["sign-in.v1"].clone();
        v["plain"] = json!(false);
        v["operation"] = json!(op);
        v["sign_in"] = json!({"phase":"retry-pending"});
        v["sign_in_wait"] = json!({"attempt":1});
        v["client_task"]["signedInput"] = json!(signed);
        s.objects.iter_mut().find(|o| o["id"] == "work").unwrap()["operations"] = json!([op]);
        Ok(())
    })
    .unwrap();
    let r = conduit_controller::InputRequired {
        invocation: id.as_str().unwrap().into(),
        attempt: 1,
        request: json!({"method":"elicitation/create","params":{"mode":"url","message":"Continue in the browser.","url":"https://example.invalid/device"}}),
        meta: json!({format!("{}signInLogin",ctx.meta_prefix):{"return":"device","name":"device","acceptsReturn":false}}),
        expires: timestamp(now() + Duration::seconds(45)),
    };
    let state = w.store.snapshot().unwrap();
    w.store.turns.observe(&state, &[r]);
    id
}

fn get(w: &mut Writer<'_>, ctx: &Context, who: &Principal, id: &Value, takeover: bool) -> Value {
    let mut body = json!({"taskId":id,"action":"get"});
    if takeover {
        body["takeover"] = json!(true);
    }
    let r = w.task(ctx, who, body, None, now(), None).unwrap();
    assert_eq!(r.body["state"], "input");
    assert_eq!(r.login.unwrap()["name"], "device");
    assert_eq!(r.body["input"]["url"], "https://example.invalid/device");
    json!({"taskId":id,"action":"input","requestState":r.body["requestState"],"response":{"action":"decline"}})
}

#[test]
fn sibling_state_is_fresh_single_use_and_generation_bound() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        admit(&mut w, &who, "other");
        let other = authenticated(&mut w, "other").unwrap();
        let id = offer(&mut w, ctx, &who, false);
        for action in ["listen", "wait"] {
            let view = w
                .task(
                    ctx,
                    &who,
                    json!({"taskId":id,"action":action}),
                    None,
                    now(),
                    None,
                )
                .unwrap();
            assert_eq!(view.body["state"], "input");
            assert!(view.body.get("requestState").is_none() && view.body.get("input").is_none());
        }
        let old = get(&mut w, ctx, &who, &id, false);
        let retry = |w: &mut Writer<'_>, actor: &Principal, input: &Value, time: Time| {
            let mut intents = vec![];
            let result = w.task(ctx, actor, input.clone(), None, time, Some(&mut intents));
            assert!(intents.is_empty());
            result.map(|v| v.body)
        };
        assert!(
            retry(&mut w, &other, &old, now())
                .unwrap_err()
                .starts_with("IFC-073")
        );
        assert!(
            retry(&mut w, &who, &old, now() + Duration::seconds(45))
                .unwrap_err()
                .starts_with("OPS-032")
        );
        let mut bad = get(&mut w, ctx, &other, &id, false);
        bad["response"]["action"] = json!("invalid");
        assert!(
            retry(&mut w, &other, &bad, now())
                .unwrap_err()
                .starts_with("IFC-073")
        );
        bad["response"]["action"] = json!("decline");
        assert!(
            retry(&mut w, &other, &bad, now())
                .unwrap_err()
                .starts_with("OPS-032")
        );
        let next = get(&mut w, ctx, &other, &id, true);
        assert_ne!(old["requestState"], next["requestState"]);
        assert!(
            retry(&mut w, &who, &old, now())
                .unwrap_err()
                .starts_with("OPS-032")
        );
        let again = get(&mut w, ctx, &other, &id, false);
        let inputs = [next, again];
        let results = lab.race(|n, w| retry(w, &other, &inputs[n], now()));
        assert_eq!(
            results.iter().filter(|r| r.is_ok()).count(),
            1,
            "{results:?}"
        );
        assert!(
            results
                .iter()
                .any(|r| r.as_ref().is_err_and(|e| e.starts_with("OPS-032")))
        );
        lab.reopen();
        assert!(
            retry(&mut lab.writer(), &other, &inputs[0], now())
                .unwrap_err()
                .starts_with("OPS-032")
        );
        lab.absent(
            &[old, bad, inputs[0].clone(), inputs[1].clone()]
                .map(|v| v["requestState"].as_str().unwrap().to_owned()),
        );
    })
}

#[test]
fn input_challenge_never_echoes_state_and_cannot_outlive_takeover() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        admit(&mut w, &who, "other");
        let other = authenticated(&mut w, "other").unwrap();
        let id = offer(&mut w, ctx, &who, true);
        let old = get(&mut w, ctx, &who, &id, false);
        let ask = |w: &mut Writer<'_>, who: &Principal, input: &Value| {
            let op = task::cancellation(input.clone()).unwrap();
            w.ask(
                Confirmation {
                    context: ctx,
                    who,
                    operation: &op,
                    key: None,
                },
                now(),
            )
        };
        assert!(ask(&mut w, &other, &old).is_err());
        let first = ask(&mut w, &who, &old).unwrap();
        assert!(
            !first
                .to_string()
                .contains(old["requestState"].as_str().unwrap())
        );
        let next = get(&mut w, ctx, &other, &id, true);
        let key = key_id(&w, "first");
        assert!(
            w.answer(
                ctx,
                &who,
                signed_act::answer(&first, &key, "first", "approve"),
                now()
            )
            .is_err()
        );
        let fresh = ask(&mut w, &other, &next).unwrap();
        w.answer(
            ctx,
            &other,
            signed_act::answer(&fresh, &key, "first", "approve"),
            now(),
        )
        .unwrap();
        let mut out = vec![];
        w.task(
            ctx,
            &other,
            next.clone(),
            signed_act::proof(&fresh),
            now(),
            Some(&mut out),
        )
        .unwrap();
        assert!(out.is_empty());
        lab.absent(&[old, next].map(|v| v["requestState"].as_str().unwrap().to_owned()));
    })
}

fn settle(w: &mut Writer<'_>, ctx: &Context, input: Input) -> Result<Vec<Intent>> {
    let mut intents = vec![];
    w.update_with_store(Some(&mut intents), |t, times, _| {
        let transition = conduit_controller::step_owned(std::mem::take(&mut t.state), input, ctx)?;
        dispatch::stage(t, times, transition, now());
        Ok(())
    })?;
    let state = w.store.snapshot()?;
    w.store.turns.observe(&state, &[]);
    Ok(intents)
}

#[test]
fn recovery_reconciles_possible_dispatch_before_sibling_rejoin() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        admit(&mut w, &who, "other");
        let id = signed_act::start_task(&mut w, ctx, &who);
        for action in ["detach", "wait", "listen", "wait"] {
            let v = w
                .task(
                    ctx,
                    &who,
                    json!({"taskId":id,"action":action}),
                    None,
                    now(),
                    None,
                )
                .unwrap();
            assert!(v.pending);
            assert_eq!(v.body["taskId"], id);
        }
        lab.reopen();
        let mut w = lab.writer();
        assert!(
            settle(
                &mut w,
                ctx,
                Input::Recover {
                    evidence: dispatch::evidence(now()).unwrap()
                }
            )
            .unwrap()
            .is_empty()
        );
        let other = authenticated(&mut w, "other").unwrap();
        let v = w
            .task(
                ctx,
                &other,
                json!({"taskId":id,"action":"get"}),
                None,
                now(),
                None,
            )
            .unwrap();
        assert_eq!(v.body["state"], "ended");
        assert_eq!(v.body["result"]["outcome"], "unknown");
        let state = lab.state();
        assert_eq!(state.invocations.len(), 1);
        assert_eq!(state.invocations[0]["attempt"], 1);
    })
}

#[test]
fn racing_completion_and_signed_cancellation_publish_one_end() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        let id = signed_act::start_task(&mut w, ctx, &who);
        let cancel = json!({"taskId":id,"action":"cancel"});
        let op = task::cancellation(cancel.clone()).unwrap();
        let challenge = w
            .ask(
                Confirmation {
                    context: ctx,
                    who: &who,
                    operation: &op,
                    key: None,
                },
                now(),
            )
            .unwrap();
        let reply = signed_act::answer(&challenge, &key_id(&w, "first"), "first", "approve");
        w.answer(ctx, &who, reply, now()).unwrap();
        let results = lab.race(|n, w| {
            if n == 0 {
                let mut intents = vec![];
                w.task(
                    ctx,
                    &who,
                    cancel.clone(),
                    signed_act::proof(&challenge),
                    now(),
                    Some(&mut intents),
                )?;
                Ok(intents)
            } else {
                settle(
                    w,
                    ctx,
                    Input::Complete {
                        evidence: dispatch::evidence(now())?,
                        invocation: id.as_str().unwrap().into(),
                        attempt: 1,
                        completion: conduit_controller::requests::Completion::Result {
                            result: json!({"content":[],"structuredContent":{}}),
                        },
                    },
                )
            }
        });
        let sent = results[0].as_ref().unwrap();
        assert!(sent.len() <= 1 && sent.iter().all(|d| d["kind"] == "cancel"));
        let state = lab.state();
        assert_eq!(state.invocations.len(), 1);
        assert_eq!(state.invocations[0]["attempt"], 1);
        assert_eq!(
            state.invocations[0]["state"],
            if sent.is_empty() {
                "succeeded"
            } else {
                "unknown"
            }
        );
        assert_eq!(
            state
                .records
                .iter()
                .filter(|r| r["type"] == "invocation-ended"
                    && r["data"]["invocation"] == id
                    && r["data"]["outcome"].is_string())
                .count(),
            1
        );
        let get = json!({"taskId":id,"action":"get"});
        let view = lab
            .writer()
            .task(ctx, &who, get.clone(), None, now(), None)
            .unwrap();
        assert_eq!(view.body["state"], "ended");
        lab.reopen();
        assert_eq!(
            lab.writer()
                .task(ctx, &who, get, None, now(), None)
                .unwrap()
                .body,
            view.body
        );
    })
}

#[test]
fn queued_input_cannot_cross_a_takeover_or_expire_while_blocked() {
    on_store(|lab, ctx| {
        let mut w = lab.writer();
        found(&mut w, ctx);
        let who = authenticated(&mut w, "primary").unwrap();
        admit(&mut w, &who, "other");
        let sibling = authenticated(&mut w, "other").unwrap();
        let id = offer(&mut w, ctx, &who, false);
        let initial = w.store.snapshot().unwrap();
        let v = initial.invocations.iter().find(|v| v["id"] == id).unwrap();
        let release = http::Release {
            read: None,
            who: who.clone(),
            task_id: Some(id.as_str().unwrap().into()),
            revision: Some(w.store.turns.revision(v, now())),
            waiting: None,
            grant: None,
        };
        release.check(&initial, &w.store.turns, ctx, now()).unwrap();
        assert!(
            release
                .check(&initial, &w.store.turns, ctx, now() + Duration::seconds(45))
                .is_err()
        );
        let _fresh = get(&mut w, ctx, &sibling, &id, true);
        let current = w.store.snapshot().unwrap();
        assert!(
            release
                .check(&current, &w.store.turns, ctx, now())
                .unwrap_err()
                .starts_with("IFC-073")
        );
    })
}
