use super::*;

// Keep the same objects, subjects and grants. Give the same operations
// to a real Instance separately, leaving root's credentials on HTTP.
#[cfg(any(target_os = "macos", target_os = "linux"))]
async fn agent_call(
    before: &State,
    output_times: BTreeMap<String, String>,
    op: &Operation,
    http: &Value,
    after: &State,
) {
    let (_dir, shell, _, _) = socket::serving_fixture().await;
    let agent = uuid::Uuid::new_v4().to_string();
    {
        let mut held = shell.writer.lock().unwrap();
        Writer::new(&mut held, Publisher::Shell(&shell))
            .update_with_times(|s, times| {
                *s = before.clone();
                *times = output_times;
                // Reuse the path in the copy. Adding another grant here would
                // add an extra closure to each container retirement.
                let path = s
                    .objects
                    .iter_mut()
                    .find(|p| {
                        p["kind"] == "Conduit"
                            && p["consumer"].get("id").unwrap_or(&p["consumer"]) == ROOT
                            && p["open"] == true
                            && p["local_name"] == op.route
                    })
                    .unwrap();
                path["consumer"] = json!({"kind":"Agent","id":agent});
                path["operations"] =
                    json!([format!("{}#{}", shell.context.core_package, op.operation)]);
                s.objects
                    .push(json!({"kind":"Agent","state":"ready","id":agent,"name":"sample"}));
                s.allocated_ids.insert(agent.clone());
                Ok(())
            })
            .unwrap();
    }
    let (client, stop, task) = mcp_agent(&shell, &agent).await;
    let name = format!("{}.{}", op.route, op.operation);
    let prior = shell.state().unwrap();
    let call = serde_json::from_value(json!({"name":name,"arguments":op.inputs})).unwrap();
    let mcp = client
        .call_tool(call)
        .await
        .unwrap_or_else(|e| panic!("{name}: {e:?}"));
    assert_eq!(
        mcp.is_error,
        Some(false),
        "{name}: {:?}",
        mcp.meta
            .as_ref()
            .and_then(|m| m.get("diagnostics"))
            .map(|v| &v[0]["ruleId"])
    );
    let output = mcp.structured_content.unwrap_or_else(|| json!({}));
    let fields = |v: &Value| {
        v.as_object()
            .map(|o| o.keys().cloned().collect::<BTreeSet<_>>())
    };
    assert_eq!(fields(&output), fields(http), "{name}");
    let result = shell.state().unwrap();
    let delta = |s: &State, end: &State| {
        let records = end.records[s.records.len()..]
            .iter()
            .map(|r| {
                json!([
                    r["type"],
                    r["data"]["operation"],
                    r["data"]["reason"],
                    r["data"]["ruleId"],
                    r["data"]["charge"],
                    r["data"]["outcome"]
                ])
            })
            .collect::<Vec<_>>();
        (
            records,
            end.invocations.len() - s.invocations.len(),
            end.objects.len() as isize - s.objects.len() as isize,
        )
    };
    assert_eq!(delta(&prior, &result), delta(before, after), "{name}");
    client.cancel().await.unwrap();
    stop.cancel();
    task.abort();
}

// Run the installed controller path with real input resolution and an
// independent MCP-shaped invocation of the same operation at the same cut.
pub(super) async fn ready_call(
    lab: &mut Lab,
    ctx: &Context,
    route: &str,
    name: &str,
    inputs: Value,
    status: u16,
) -> Value {
    let who = authenticated(&mut lab.writer(), "primary").unwrap();
    let op = Operation {
        operation: name.into(),
        route: route.into(),
        inputs: inputs.clone(),
    };
    let req = Confirmation {
        context: ctx,
        who: &who,
        operation: &op,
        key: None,
    };
    let issue = lab.writer().ask(req, now()).ok();
    if let Some(issue) = &issue {
        let key = key_id(&lab.writer(), "first");
        post(
            lab,
            ctx,
            "/client/answer",
            signed_act::answer(issue, &key, "first", "approve"),
            None,
            200,
        )
        .await;
    }
    let before = lab.state();
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let output_times = lab.writer().store.read().unwrap().output_times;
    let mut conn = Connection::admitted(PEER, &before).unwrap();
    let (parts, body) = signed_frame(
        &before,
        &mut conn,
        &format!("/operations/{name}"),
        &inputs,
        Some(route),
        issue.as_ref().and_then(signed_act::proof),
    );
    let mut mapped = crate::server::tool_input(
        json!({"kind":"object","id":ROOT,"client":{"id":who.client(),"name":"primary"}}),
        &format!("{route}.{name}"),
        inputs,
        Value::Null,
        Value::Null,
    );
    let mut evidence = crate::evidence("invoke", &timestamp(now()), 256).unwrap();
    if let Some(bytes) = lab.writer().store.committed_bytes() {
        evidence["stateBytes"] = json!(bytes);
    }
    mapped["evidence"] = evidence;
    let common = conduit_controller::step_owned(
        (*before).clone(),
        serde_json::from_value(mapped).unwrap(),
        ctx,
    )
    .unwrap_or_else(|e| panic!("{name}: {e}"));
    let mut sent = vec![];
    let response = lab
        .writer()
        .http_with(ctx, &mut conn, &parts, &body, now(), Some(&mut sent))
        .unwrap();
    let (parts, body) = response.into_parts();
    let data: Value =
        serde_json::from_slice(&body::to_bytes(body, http::LIMIT).await.unwrap()).unwrap();
    assert_eq!(
        parts.status, status,
        "{route}.{name} {}",
        data["diagnostic"]["ruleId"]
    );
    let after = lab.state();
    // Purge may remove records at the start or in the middle of the cut.
    let prior = before
        .records
        .iter()
        .map(|r| (r["source"].as_str(), r["id"].as_str()))
        .collect::<BTreeSet<_>>();
    let first_new = |s: &State| {
        s.records
            .iter()
            .take_while(|r| prior.contains(&(r["source"].as_str(), r["id"].as_str())))
            .count()
    };
    let rows = &after.records[first_new(&after)..];
    let mapped_rows = &common.state.records[first_new(&common.state)..];
    let totals = |rows: &[Value]| {
        rows.iter()
            .filter(|r| r["data"]["operation"] == format!("{}#{name}", ctx.core_package))
            .map(|r| {
                json!([
                    r["type"],
                    r["data"]["charge"],
                    r["data"]["reason"],
                    r["data"]["outcome"]
                ])
            })
            .collect::<Vec<_>>()
    };
    if issue.is_some() {
        // A client signature does not authorize a mapped call.
        assert_eq!(
            dispatch::meta(&common.reply, ctx, "reason"),
            "refused",
            "{name}"
        );
        assert!(common.external_intents.is_empty());
        assert_eq!(before.invocations, common.state.invocations);
    } else {
        assert_eq!(totals(rows), totals(mapped_rows), "{name}");
        assert_eq!(sent.len(), common.external_intents.len(), "{name}");
    }
    let dispatched = rows
        .iter()
        .filter(|r| {
            r["type"] == "invocation-dispatched"
                && r["data"]["operation"] == format!("{}#{name}", ctx.core_package)
        })
        .count();
    assert_eq!(dispatched, usize::from(status < 300), "{name}");
    assert!(
        rows.iter().all(|r| r["data"].get("charge").is_none()),
        "{name}"
    );
    assert!(sent.is_empty(), "{name}");
    if status == 200 {
        assert_eq!(parts.headers["conduit-outcome"], "succeeded", "{name}");
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    if status == 200 && issue.is_none() && !matches!(name, "answer.v1" | "reconcile.v1") {
        agent_call(&before, output_times, &op, &data, &after).await;
    }
    data
}

#[tokio::test]
async fn ready_registration_replacement_setup_retirement_and_lift() {
    let (mut lab, ctx, _) = verifier_lab();
    let api = "github.com/shrav-k/conduit/v0";
    let template = json!({"apiVersion":api,"kind":"Pool","metadata":{"name":"sample-t"},"spec":{"type":format!("{}#pool.v1",ctx.core_package)}});
    let pool = json!({"kind":"Pool","name":"sample-pool"});
    let args = json!({"documents":[template,{"apiVersion":api,"kind":"Pool","metadata":{"name":"sample-pool"},"from":"#sample-t"}]});
    ready_call(&mut lab, &ctx, "management", "register.v1", args, 200).await;
    let revision = lab
        .state()
        .objects
        .iter()
        .find(|o| o["name"] == "sample-t")
        .unwrap()["revision"]
        .clone();
    let replaced = ready_call(
        &mut lab,
        &ctx,
        "management",
        "replace.v1",
        json!({"template":template,"revision":revision}),
        200,
    )
    .await;
    assert_eq!(replaced["revision"], revision);
    let args = json!({"object":pool});
    ready_call(&mut lab, &ctx, "management", "set-up.v1", args.clone(), 200).await;
    let inspection = ready_call(
        &mut lab,
        &ctx,
        "management",
        "inspect.v1",
        args.clone(),
        200,
    )
    .await;
    assert_eq!(inspection["status"]["state"], "ready");
    ready_call(&mut lab, &ctx, "management", "retire.v1", args.clone(), 200).await;
    let listed = ready_call(&mut lab, &ctx, "management", "list.v1", json!({}), 200).await;
    let stone = listed["tombstones"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["object"]["id"] == inspection["id"])
        .unwrap();
    ready_call(
        &mut lab,
        &ctx,
        "management",
        "unregister.v1",
        json!({"object":{"kind":"Pool","name":"sample-t"},"revision":revision}),
        200,
    )
    .await;
    ready_call(
        &mut lab,
        &ctx,
        "access",
        "lift.v1",
        json!({"id":stone["id"]}),
        200,
    )
    .await;
    assert!(
        !lab.state()
            .tombstones
            .contains_key(stone["id"].as_str().unwrap())
    );
}

#[tokio::test]
async fn ready_management_reads_answer_purge_and_unavailable_archive() {
    let (mut lab, ctx, _) = verifier_lab();
    lab.writer()
        .update(|s| {
            let target = s
                .objects
                .iter()
                .find(|o| o["kind"] == "Resource" && o["name"] == "store")
                .unwrap();
            let mut p = s
                .objects
                .iter()
                .find(|o| o["id"] == MANAGEMENT)
                .unwrap()
                .clone();
            p["id"] = json!("store-read");
            p["name"] = json!("store-read");
            p["local_name"] = json!("store");
            p["operations"] = json!([format!("{}#store-size.v1", ctx.core_package)]);
            p["target"] = target["id"].clone();
            s.allocated_ids.insert("store-read".into());
            s.objects.push(p);
            Ok(())
        })
        .unwrap();
    let result = ready_call(&mut lab, &ctx, "store", "store-size.v1", json!({}), 200).await;
    assert!(result["stateBytes"].is_number());
    lab.writer().update(|s|{
        s.pending_actions.insert("attention".into(),json!({"action":{"id":"attention","kind":"notice","subject":[{"kind":"Interface","id":ROOT,"name":"root"}],
            "expiry":timestamp(now()+Duration::minutes(1)),"evidence":[]}}));Ok(())
    }).unwrap();
    ready_call(
        &mut lab,
        &ctx,
        "management",
        "answer.v1",
        json!({"action":"attention","answer":"acknowledged"}),
        200,
    )
    .await;
    assert_eq!(
        lab.state().pending_actions["attention"]["action"]["answer"]["value"],
        "acknowledged"
    );
    ready_call(
        &mut lab,
        &ctx,
        "management",
        "purge.v1",
        json!({"before":"2020-01-01T00:00:00Z"}),
        200,
    )
    .await;
    let mut archive = matrix_input("install.v1", &Value::Null);
    let missing = lab.directory.path().join("unavailable.tar.gz");
    archive["fetch"] = json!(url::Url::from_file_path(missing).unwrap().as_str());
    let result = ready_call(&mut lab, &ctx, "management", "install.v1", archive, 503).await;
    assert_eq!(result["type"], "/problems/unavailable");
}

#[tokio::test]
async fn ready_grant_open_close_and_reconcile() {
    let (mut lab, ctx, _) = verifier_lab();
    lab.writer()
        .update(|s| {
            let mut p = s
                .objects
                .iter()
                .find(|o| o["id"] == MANAGEMENT)
                .unwrap()
                .clone();
            // ACC-024 and ACC-054 reserve root's own paths to root.
            s.objects
                .push(json!({"id":"reader","name":"reader","kind":"Interface","state":"ready"}));
            s.allocated_ids.insert("reader".into());
            p["consumer"] = json!({"kind":"Interface","id":"reader"});
            p["id"] = json!("report");
            p["name"] = json!("report");
            p["local_name"] = json!("report");
            p["operations"] = json!([format!("{}#list.v1", ctx.core_package)]);
            p["open"] = json!(false);
            p["state"] = json!("registered");
            s.allocated_ids.insert("report".into());
            s.objects.push(p);
            Ok(())
        })
        .unwrap();
    ready_call(
        &mut lab,
        &ctx,
        "access",
        "open.v1",
        json!({"conduit":"report"}),
        200,
    )
    .await;
    assert!(
        lab.state()
            .objects
            .iter()
            .any(|o| o["id"] == "report" && o["open"] == true)
    );
    ready_call(
        &mut lab,
        &ctx,
        "access",
        "close.v1",
        json!({"conduit":"report"}),
        200,
    )
    .await;
    assert!(
        !lab.state()
            .objects
            .iter()
            .any(|o| o["id"] == "report" && o["open"] == true)
    );
    let invocation = lab
        .writer()
        .update(|s| {
            let v = s.invocations.last_mut().unwrap();
            v["state"] = json!("unknown");
            Ok(v["id"].clone())
        })
        .unwrap();
    ready_call(
        &mut lab,
        &ctx,
        "management",
        "reconcile.v1",
        json!({"invocation":invocation,"occurred":true,"checked":"verified closed"}),
        200,
    )
    .await;
    assert_eq!(
        lab.state()
            .invocations
            .iter()
            .find(|v| v["id"] == invocation)
            .unwrap()["state"],
        "succeeded"
    );
}

#[tokio::test]
async fn ready_nested_replacement_and_container_retirements() {
    let (mut lab, ctx, _) = verifier_lab();
    let api = "github.com/shrav-k/conduit/v0";
    let args = json!({"documents":[
        {"apiVersion":api,"kind":"Conduit","metadata":{"name":"channel-t"},"spec":{"protocol":"mcp","operations":[]}},
        {"apiVersion":api,"kind":"Interface","metadata":{"name":"console-t"},"spec":{"type":format!("{}#interface.v1",ctx.core_package),"conduits":{"channel":{"from":"#channel-t","target":{"kind":"Resource","name":"access"}}}}},
        {"apiVersion":api,"kind":"Interface","metadata":{"name":"console"},"from":"#console-t"}
    ]});
    ready_call(&mut lab, &ctx, "management", "register.v1", args, 200).await;
    lab.writer()
        .update(|s| {
            let n = s.objects.len();
            s.objects.retain(|o| o["nested"]["name"] != "channel");
            assert_eq!(n, s.objects.len() + 1);
            Ok(())
        })
        .unwrap();
    ready_call(
        &mut lab,
        &ctx,
        "management",
        "register-replacement.v1",
        json!({"object":{"kind":"Interface","name":"console"},"nested":"channel"}),
        200,
    )
    .await;
    assert!(
        lab.state()
            .objects
            .iter()
            .any(|o| o["nested"]["name"] == "channel")
    );
    for (kind, name) in [
        ("Pool", "retire-with-resources.v1"),
        ("Fleet", "retire-with-agents.v1"),
    ] {
        let route = kind.to_lowercase();
        let object = format!("empty-{route}");
        let args = json!({"documents":[{"apiVersion":api,"kind":kind,"metadata":{"name":object},"from":format!("{}#{route}",ctx.core_package)}]});
        ready_call(&mut lab, &ctx, "management", "register.v1", args, 200).await;
        ready_call(
            &mut lab,
            &ctx,
            "management",
            "set-up.v1",
            json!({"object":{"kind":kind,"name":object}}),
            200,
        )
        .await;
        lab.writer()
            .update(|s| {
                let target = s
                    .objects
                    .iter()
                    .find(|o| o["name"] == object && o["kind"] == kind)
                    .unwrap();
                let mut grant = s
                    .objects
                    .iter()
                    .find(|o| o["id"] == MANAGEMENT)
                    .unwrap()
                    .clone();
                grant["id"] = json!(route);
                grant["name"] = json!(route);
                grant["local_name"] = json!(route);
                grant["target"] = target["id"].clone();
                grant["operations"] = json!([format!("{}#{name}", ctx.core_package)]);
                s.allocated_ids.insert(route.clone());
                s.objects.push(grant);
                Ok(())
            })
            .unwrap();
        ready_call(&mut lab, &ctx, &route, name, json!({}), 200).await;
        assert!(
            lab.state()
                .tombstones
                .values()
                .any(|stone| stone["object"]["name"] == object && stone["object"]["kind"] == kind)
        );
        assert!(
            !lab.state()
                .objects
                .iter()
                .any(|o| o["name"] == object && o["kind"] == kind)
        );
    }
}

#[tokio::test]
async fn ready_sign_in_dispatches_one_synthetic_check_and_inbox_rechecks_the_key() {
    let (mut lab, ctx, who) = verifier_lab();
    // Stop at the collected intent. There is no program or external login.
    let mut environment = ctx.core_environment.clone();
    let contracts = &mut environment.scopes.get_mut("core").unwrap().contracts;
    let ty = contracts.get_mut("value.v1").unwrap();
    ty["spec"]["signIn"] = json!({"modelAccount":"/user"});
    let indexes = json!({"core":contracts});
    let hook = format!("{}#model-account-hook.v1", ctx.core_package);
    lab.writer().update(|s|{
        let owner=s.objects.iter().find(|o|o["kind"]=="Pool" && o["name"]=="core").unwrap()["id"].clone();
        s.objects.push(json!({"id":"held","name":"held","kind":"Resource","owner":owner,
            "type":format!("{}#value.v1",ctx.core_package),"revision":"one","state":"ready",
            "held":{"environment":environment,"indexes":indexes,"contexts":{},"scope":"core"},
            "config":{"user":"sample"},"resolved_implementations":{(hook.clone()):{"source":"project","item":{"command":["synthetic"],"plain":true}}}}));
        s.allocated_ids.insert("held".into());
        s.pending_actions.insert("check".into(),json!({"action":{"id":"check","kind":"sign-in",
            "subject":[{"kind":"Resource","id":"held","name":"held"}],"expiry":timestamp(now()+Duration::minutes(1)),
            "evidence":[{"kind":"code","value":"protected-marker"}]}}));
        Ok(())
    }).unwrap();
    let (detail, guard) = lab
        .writer()
        .read(
            &ctx,
            &who,
            "/client/inbox",
            &json!({"action":"check"}),
            now(),
        )
        .unwrap();
    assert_eq!(detail["state"], "pending");
    assert_eq!(detail["answers"][0]["operation"], "sign-in.v1");
    assert_eq!(detail["answers"][0]["allowedAnswers"], json!([]));
    assert!(!detail.to_string().contains("protected-marker"));
    let mut changed = (*lab.state()).clone();
    changed.trust.active_mut().unwrap().keys.clear();
    assert!(guard.check(&changed, &ctx, &who, now()).is_err());
    let current = conduit_controller::records::inbox(
        &changed,
        &ctx,
        &dispatch::identity(&changed, &who).unwrap(),
        &timestamp(now()),
        Some("check"),
    )
    .unwrap();
    assert_eq!(current["state"], "awaiting-enrollment");
    let args = json!({"object":{"kind":"Resource","name":"held"}});
    let issue = post(
        &mut lab,
        &ctx,
        "/client/challenge",
        json!({"route":"core","operation":"sign-in.v1","inputs":args}),
        None,
        200,
    )
    .await;
    let key = key_id(&lab.writer(), "first");
    post(
        &mut lab,
        &ctx,
        "/client/answer",
        signed_act::answer(&issue, &key, "first", "approve"),
        None,
        200,
    )
    .await;
    let before = lab.state();
    let mut conn = Connection::admitted(PEER, &before).unwrap();
    let (parts, body) = signed_frame(
        &before,
        &mut conn,
        "/operations/sign-in.v1",
        &args,
        Some("core"),
        signed_act::proof(&issue),
    );
    let mut sent = vec![];
    let response = lab
        .writer()
        .http_with(&ctx, &mut conn, &parts, &body, now(), Some(&mut sent))
        .unwrap();
    assert_eq!(response.status(), 202);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["target"], "held");
    assert_eq!(sent[0]["call"]["params"]["name"], "model-account-hook.v1");
    let state = lab.state();
    assert_eq!(state.invocations.len(), before.invocations.len() + 2);
    assert!(
        state.records[before.records.len()..]
            .iter()
            .all(|r| r["data"].get("charge").is_none())
    );
}

#[tokio::test]
async fn default_steward_appears_only_to_root_and_self() {
    let (mut lab, ctx, root) = verifier_lab();
    let key = key_id(&lab.writer(), "first");
    let mut w = lab.writer();
    for (subject, label) in [("viewer", "reader"), ("another", "outsider")] {
        viewer_path(&mut w, subject, &format!("{subject}-management"));
        w.update(|s| {
            let mut o = s.objects.iter().find(|o| o["id"] == ROOT).unwrap().clone();
            o["id"] = json!(subject);
            o["name"] = json!(subject);
            o["from"] = json!(format!("{}#interface", ctx.core_package));
            *s.objects.iter_mut().find(|o| o["id"] == subject).unwrap() = o;
            Ok(())
        })
        .unwrap();
        invitations::delegated(&mut w, &root, &key, subject, label);
    }
    for (label, subject, visible) in [
        ("primary", "root", false),
        ("reader", "viewer", true),
        ("outsider", "viewer", false),
    ] {
        let state = lab.state();
        let mut conn = Connection::admitted(PEER, &state).unwrap();
        let (parts, body) = signed_as(
            &state,
            &mut conn,
            "/operations/inspect.v1",
            &json!({"object":{"kind":"Interface","name":subject}}),
            Some("management"),
            None,
            label,
        );
        let reply = lab
            .writer()
            .http(&ctx, &mut conn, &parts, &body, now())
            .unwrap();
        let status = reply.status();
        let out: Value = serde_json::from_slice(
            &body::to_bytes(reply.into_body(), http::LIMIT)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(status, 200, "{label} {}", out["diagnostic"]["ruleId"]);
        assert_eq!(
            out["status"].get("steward").and_then(Value::as_str),
            visible.then_some(ROOT)
        );
        if label == "outsider" {
            assert!(out["status"].get("clients").is_none());
        }
    }
    assert!(
        lab.state()
            .objects
            .iter()
            .all(|o| o["status"].get("steward").is_none())
    );
}
