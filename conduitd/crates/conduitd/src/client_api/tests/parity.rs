//! Root-only calls meet at Input::Invoke. Construct that input with the
//! MCP handler's mapper without admitting an Interface to the MCP listener.
use super::*;
use axum::{body, http::Request as Frame};

fn frame(
    state: &State,
    conn: &mut Connection,
    name: &str,
    args: &Value,
    route: &str,
) -> (axum::http::request::Parts, Vec<u8>) {
    signed_frame(
        state,
        conn,
        &format!("/operations/{name}"),
        args,
        Some(route),
        None,
    )
}

fn signed_frame(
    state: &State,
    conn: &mut Connection,
    path: &str,
    args: &Value,
    route: Option<&str>,
    proof: Option<Proof<'_>>,
) -> (axum::http::request::Parts, Vec<u8>) {
    signed_as(state, conn, path, args, route, proof, "primary")
}

fn signed_as(
    state: &State,
    conn: &mut Connection,
    path: &str,
    args: &Value,
    route: Option<&str>,
    proof: Option<Proof<'_>>,
    label: &str,
) -> (axum::http::request::Parts, Vec<u8>) {
    let a = state.trust.active().unwrap();
    let nonce = conn.challenge(state, now()).unwrap();
    let (client, admission) = a.clients.iter().find(|(_, c)| c.name == label).unwrap();
    let body = canonical(args).unwrap();
    let mut fields = BTreeMap::from([
        ("conduit-client", B64.encode(canonical(client).unwrap())),
        (
            "conduit-interface",
            B64.encode(canonical(&admission.interface).unwrap()),
        ),
    ]);
    if path == "/operations/sign-in.v1"
        || path == "/client/challenge" && args["operation"] == "sign-in.v1"
    {
        fields.insert(
            "conduit-client-capabilities",
            B64.encode(canonical(&json!({"elicitation":{"url":{}}})).unwrap()),
        );
    }
    if let Some(name) = route {
        fields.insert("conduit-route", B64.encode(canonical(&name).unwrap()));
    }
    if let Some(p) = proof {
        fields.insert(
            "conduit-challenge-id",
            B64.encode(canonical(&p.challenge).unwrap()),
        );
        fields.insert(
            "conduit-request-token",
            B64.encode(canonical(&p.token).unwrap()),
        );
    }
    let mut envelope = json!({"controller":a.controller,"client":client,"interface":admission.interface,
        "nonce":nonce.split('"').nth(3).unwrap(),"expires":nonce.split('"').nth(5).unwrap()});
    let mut data = envelope.clone();
    data["path"] = json!(path);
    data["method"] = json!("POST");
    data["bodyHash"] = json!(digest(&body));
    data["headers"] = json!(fields);
    envelope["signature"] = json!(sign(
        label,
        &canonical(&json!(["request-v1", data])).unwrap()
    ));
    let auth = format!("Conduit {}", B64.encode(canonical(&envelope).unwrap()));
    let mut builder = Frame::post(path)
        .header("authorization", auth)
        .header("content-type", "application/json");
    for (k, v) in fields {
        builder = builder.header(k, v)
    }
    builder.body(body).unwrap().into_parts()
}

#[tokio::test]
async fn http_and_mcp_mapper_agree_on_read_confirmation_and_denial() {
    let mut lab = Lab::new(crate::store_checks::selected().0);
    let ctx = console::tests::context();
    found(&mut lab.writer(), &ctx);
    for (route, name, args, status) in [
        ("management", "list.v1", json!({}), 200),
        (
            "management",
            "purge.v1",
            json!({"before":"2020-01-01T00:00:00Z"}),
            403,
        ),
        ("missing", "list.v1", json!({}), 403),
        ("management", "purge.v1", json!({}), 400),
    ] {
        let before = lab.state();
        let mut conn = Connection::admitted(PEER, &before).unwrap();
        let (parts, body) = frame(&before, &mut conn, name, &args, route);
        let (id, _) = before
            .trust
            .active()
            .unwrap()
            .clients
            .iter()
            .find(|(_, c)| c.name == "primary")
            .unwrap();
        let actor = json!({"kind":"object","id":ROOT,"client":{"id":id,"name":"primary"}});
        let mut mcp = crate::server::tool_input(
            actor,
            &format!("{route}.{name}"),
            args,
            Value::Null,
            Value::Null,
        );
        mcp["evidence"] = crate::evidence("invoke", &timestamp(now()), 256).unwrap();
        let t = conduit_controller::step_owned(
            (*before).clone(),
            serde_json::from_value(mcp).unwrap(),
            &ctx,
        )
        .unwrap();
        let response = lab
            .writer()
            .http(&ctx, &mut conn, &parts, &body, now())
            .unwrap();
        let (parts, body) = response.into_parts();
        let v: Value =
            serde_json::from_slice(&body::to_bytes(body, http::LIMIT).await.unwrap()).unwrap();
        assert_eq!(parts.status, status, "{name} {route} {}", v["diagnostic"]);
        let (tag, other) = if status == 200 {
            ("outcome", "reason")
        } else {
            ("reason", "outcome")
        };
        assert_eq!(
            parts.headers[format!("conduit-{tag}")].to_str().unwrap(),
            dispatch::meta(&t.reply, &ctx, tag).as_str().unwrap()
        );
        assert!(!parts.headers.contains_key(format!("conduit-{other}")));
        if status == 200 {
            assert_eq!(v, t.reply["structuredContent"]);
        } else {
            let diagnostic = t
                .reply
                .pointer("/structuredContent/diagnostics/0")
                .or_else(|| t.reply.pointer("/error/data/diagnostics/0"))
                .unwrap();
            assert_eq!(&v["diagnostic"], diagnostic);
            assert_eq!(v["detail"], diagnostic["message"]["text"]);
        }
        let after = lab.state();
        let trace = |s: &State| {
            s.records[before.records.len()..]
                .iter()
                .map(|r| {
                    let d = &r["data"];
                    json!([
                        r["type"],
                        d["ruleId"],
                        d["caller"],
                        d["consumer"],
                        d["client"],
                        d["operation"],
                        d["conduit"],
                        d["reason"],
                        d["outcome"]
                    ])
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(trace(&after), trace(&t.state));
        assert_eq!(after.objects, t.state.objects);
        assert_eq!(after.invocations.len(), t.state.invocations.len());
        assert_eq!(
            after.invocations.len() - before.invocations.len(),
            usize::from(status == 200)
        );
        assert!(t.external_intents.is_empty());
    }
}

pub(super) async fn post(
    lab: &mut Lab,
    ctx: &Context,
    path: &str,
    args: Value,
    proof: Option<Proof<'_>>,
    expected: u16,
) -> Value {
    let state = lab.state();
    let mut conn = Connection::admitted(PEER, &state).unwrap();
    let route = path.starts_with("/operations/").then_some("management");
    let (parts, bytes) = signed_frame(&state, &mut conn, path, &args, route, proof);
    let response = lab
        .writer()
        .http(ctx, &mut conn, &parts, &bytes, now())
        .unwrap();
    let (parts, body) = response.into_parts();
    let value: Value =
        serde_json::from_slice(&body::to_bytes(body, http::LIMIT).await.unwrap()).unwrap();
    assert_eq!(
        parts.status, expected,
        "{path} {}",
        value["diagnostic"]["ruleId"]
    );
    value
}

#[tokio::test]
async fn invitation_uses_private_http_and_rejects_tool_calls() {
    use signed_act::{answer, proof};
    let mut lab = Lab::new(crate::store_checks::selected().0);
    let ctx = console::tests::context();
    found(&mut lab.writer(), &ctx);
    let key = key_id(&lab.writer(), "first");
    let args = json!({"interface":"root"});
    let op = "/operations/invite-client.v1";
    let unsigned = post(&mut lab, &ctx, op, args.clone(), None, 403).await;
    assert_eq!(unsigned["diagnostic"]["ruleId"], "CNF-001");
    let issue = post(
        &mut lab,
        &ctx,
        "/client/challenge",
        json!({"route":"management","operation":"invite-client.v1","inputs":args}),
        None,
        200,
    )
    .await;
    post(
        &mut lab,
        &ctx,
        "/client/answer",
        answer(&issue, &key, "first", "approve"),
        None,
        200,
    )
    .await;
    let receipt = post(&mut lab, &ctx, op, args.clone(), proof(&issue), 200).await;
    assert_eq!(receipt.as_object().unwrap().len(), 3);
    let id = json!({"invitationId":receipt["invitationId"]});
    let read = post(&mut lab, &ctx, "/client/evidence", id.clone(), None, 200).await;
    let code = read["invitation"].as_str().unwrap();
    assert_eq!(read.as_object().unwrap().len(), 1);
    let repeated = post(&mut lab, &ctx, "/client/evidence", id, None, 403).await;
    let guessed = post(
        &mut lab,
        &ctx,
        "/client/evidence",
        json!({"invitationId":"unknown"}),
        None,
        403,
    )
    .await;
    assert_eq!(repeated, guessed);
    assert_eq!(repeated["diagnostic"]["ruleId"], "PND-017");
    assert!(!repeated.to_string().contains(code));
    let before = lab.state();
    let mut mcp = crate::server::tool_input(
        json!({"kind":"object","id":ROOT,"client":{"id":issue["challenge"]["requester"],"name":"primary"}}),
        "management.invite-client.v1",
        args,
        Value::Null,
        Value::Null,
    );
    mcp["evidence"] = crate::evidence("invoke", &timestamp(now()), 256).unwrap();
    let t = conduit_controller::step_owned(
        (*before).clone(),
        serde_json::from_value(mcp).unwrap(),
        &ctx,
    )
    .unwrap();
    assert_eq!(dispatch::meta(&t.reply, &ctx, "reason"), "refused");
    assert_eq!(t.state.invocations, before.invocations);
    assert!(t.state.trust == before.trust);
    assert!(!t.reply.to_string().contains(code));
    lab.absent(&[code.to_owned()]);
}

#[tokio::test]
async fn reserved_and_steward_routes_name_the_unavailable_operation_without_a_challenge() {
    let mut lab = Lab::new(crate::store_checks::selected().0);
    let ctx = console::tests::context();
    found(&mut lab.writer(), &ctx);
    for (op, args) in [
        (
            "change-steward.v1",
            json!({"interface":"root","oldSteward":"root","newSteward":"viewer"}),
        ),
        (
            "resume-approval.v1",
            json!({"approvalId":"pending","revision":"first"}),
        ),
        (
            "transfer-root.v1",
            json!({"predecessorClients":[],"predecessorKeys":["current"],
             "successorClientJoins":["client"],"successorKeyJoins":["key"],"generation":"next"}),
        ),
    ] {
        for (path, body) in [
            (format!("/operations/{op}"), args.clone()),
            (
                "/client/challenge".into(),
                json!({"route":"management","operation":op,"inputs":args}),
            ),
        ] {
            let refusal = post(&mut lab, &ctx, &path, body, None, 503).await;
            assert_eq!(refusal["diagnostic"]["ruleId"], "IFC-064");
            assert!(refusal["detail"].as_str().unwrap().contains(op));
            if path.starts_with("/operations/") {
                let proof = Proof {
                    challenge: "unknown",
                    token: "unknown",
                };
                let with = post(&mut lab, &ctx, &path, args.clone(), Some(proof), 503).await;
                assert_eq!(with, refusal);
            }
        }
    }
    assert!(lab.state().trust.active().unwrap().unfinished.is_empty());
    assert!(lab.state().invocations.is_empty());
}

fn matrix_input(name: &str, client: &Value) -> Value {
    match name {
        "admit-client.v1" => {
            json!({"interface":"root","name":"third","deviceKind":"device-p256","publicKey":point("third"),"join":"absent"})
        }
        "enroll-confirmer.v1" => {
            json!({"interface":"root","name":"third","kind":"device-p256","publicKey":point("third"),"join":"absent"})
        }
        "remove-client.v1" => json!({"interface":"root","name":"primary","clientId":client}),
        "freeze-client.v1" | "unfreeze-client.v1" => json!({"interface":"root","clientId":client}),
        "list-clients.v1" | "list-confirmers.v1" | "freeze-interface.v1" | "invite-client.v1" => {
            json!({"interface":"root"})
        }
        "revoke-confirmer.v1" => json!({"interface":"root","keyId":"first","reason":"loss"}),
        "admit-machine.v1" | "refuse-machine.v1" => {
            json!({"action":"pending"})
        }
        "change-steward.v1" => {
            json!({"interface":"root","oldSteward":"root","newSteward":"viewer"})
        }
        "resume-approval.v1" => json!({"approvalId":"pending","revision":"first"}),
        "transfer-root.v1" => {
            json!({"predecessorClients":[],"predecessorKeys":["current"],"successorClientJoins":["client"],"successorKeyJoins":["key"],"generation":"next"})
        }
        "inspect.v1" | "retire.v1" | "set-up.v1" | "sign-in.v1" => {
            json!({"object":{"kind":"Interface","name":"root"}})
        }
        "purge.v1" => json!({"before":"2020-01-01T00:00:00Z"}),
        "install.v1" => {
            json!({"address":"example.org/sample","version":"0.1.0","digest":format!("sha256:{}","a".repeat(64))})
        }
        "propose-creation.v1" => json!({"action":"propose","documents":[]}),
        "approve-creation.v1" => {
            json!({"action":"approve","proposalId":"absent","revision":"first"})
        }
        "register.v1" => json!({"documents":[]}),
        "replace.v1" => json!({"template":{},"revision":"first"}),
        "unregister.v1" => json!({"object":{"kind":"Resource","name":"absent"},"revision":"first"}),
        "open.v1" | "close.v1" => json!({"conduit":"missing"}),
        "declare-lost.v1" => json!({"machine":"missing"}),
        "lift.v1" => json!({"id":"missing"}),
        "reconcile.v1" => json!({"invocation":"absent","occurred":false,"checked":"missing"}),
        "request-access.v1" => json!({"operation":"list.v1"}),
        "withdraw-access-request.v1" => json!({"action":"absent"}),
        "answer.v1" => json!({"action":"absent","answer":"dismissed"}),
        "list.v1" | "renew-codes.v1" | "store-size.v1" => json!({}),
        _ => panic!("no HTTP exercise for {name}"),
    }
}

#[tokio::test]
async fn every_published_operation_reaches_the_common_decision_or_excludes_mcp() {
    let ctx = console::tests::context();
    let controller =
        &ctx.builtin.as_ref().unwrap().manifest.as_ref().unwrap()["implementations"]["controller"];
    let mut checked = BTreeSet::new();
    for export in controller["implements"].as_array().unwrap() {
        let name = export
            .as_str()
            .unwrap()
            .strip_prefix(&format!("{}#", ctx.core_package))
            .unwrap();
        assert!(checked.insert(name));
        let mut lab = Lab::new(crate::store_checks::selected().0);
        found(&mut lab.writer(), &ctx);
        let who = authenticated(&mut lab.writer(), "primary").unwrap();
        let args = matrix_input(name, &json!(who.client()));
        let op = Operation {
            operation: name.into(),
            route: "management".into(),
            inputs: args.clone(),
        };
        let grant = match name {
            "lift.v1"
            | "reconcile.v1"
            | "open.v1"
            | "close.v1"
            | "withdraw-access-request.v1"
            | "request-access.v1" => "access",
            "store-size.v1" => "store",
            _ => "management",
        };
        for route in ["missing", grant] {
            let before = lab.state();
            let mut conn = Connection::admitted(PEER, &before).unwrap();
            let (parts, body) = frame(&before, &mut conn, name, &args, route);
            let mut mcp = crate::server::tool_input(
                json!({"kind":"object","id":ROOT,"client":{"id":who.client(),"name":"primary"}}),
                &format!("{route}.{name}"),
                args.clone(),
                Value::Null,
                Value::Null,
            );
            let mut ev = crate::evidence("invoke", &timestamp(now()), 256).unwrap();
            if let Some(bytes) = lab.writer().store.committed_bytes() {
                ev["stateBytes"] = json!(bytes);
            }
            mcp["evidence"] = ev;
            let t = conduit_controller::step_owned(
                (*before).clone(),
                serde_json::from_value(mcp).unwrap(),
                &ctx,
            )
            .unwrap();
            assert!(t.external_intents.is_empty(), "{name}");
            let mut intents = vec![];
            let response = lab
                .writer()
                .http_with(&ctx, &mut conn, &parts, &body, now(), Some(&mut intents))
                .unwrap();
            let (parts, body) = response.into_parts();
            let v: Value =
                serde_json::from_slice(&body::to_bytes(body, http::LIMIT).await.unwrap()).unwrap();
            let after = lab.state();
            assert!(
                parts.headers.contains_key("conduit-interface"),
                "{route}.{name}: {} {}",
                parts.status,
                v["diagnostic"]["ruleId"]
            );
            assert_eq!(parts.headers["cache-control"], "no-store");
            assert_eq!(
                parts.headers["conduit-interface"],
                B64.encode(canonical(&ROOT).unwrap())
            );
            assert!(intents.is_empty(), "{name}");
            if route == "missing" {
                assert_eq!(parts.status, 403, "{name} {}", v["diagnostic"]["ruleId"]);
                assert_eq!(before.objects, after.objects);
                assert_eq!(before.invocations, after.invocations);
            }
            if op.identity() {
                // These have no MCP endpoint. Even the mapped request with
                // an otherwise authorized actor must never run that effect.
                assert_eq!(t.state.invocations, before.invocations, "{name}");
                assert_eq!(t.state.objects, before.objects, "{name}");
                assert!(t.state.trust == before.trust, "{name}");
                assert!(
                    dispatch::meta(&t.reply, &ctx, "reason").is_string(),
                    "{name}"
                );
                if route == grant && matches!(name, "list-clients.v1" | "list-confirmers.v1") {
                    assert_eq!(parts.status, 200, "{name}");
                    let schema = &ctx.core_environment.scopes["core"].contracts[name]["spec"]["outputSchema"];
                    assert!(
                        ctx.core_environment
                            .valid("core", schema, &v, &ctx.core_package)
                            .unwrap()
                    );
                }
                continue;
            }
            // Independent ID allocations, aligned by kind and commit order.
            let align = |value: &Value| {
                let mut actual = value.to_string();
                for (left, right) in after
                    .records
                    .iter()
                    .skip(before.records.len())
                    .zip(t.state.records.iter().skip(before.records.len()))
                    .chain(
                        after
                            .invocations
                            .iter()
                            .skip(before.invocations.len())
                            .zip(t.state.invocations.iter().skip(before.invocations.len())),
                    )
                {
                    assert!(left["id"].is_string() && right["id"].is_string());
                    actual = actual.replace(&left["id"].to_string(), &right["id"].to_string());
                }
                serde_json::from_str::<Value>(&actual).unwrap()
            };
            let reason = dispatch::meta(&t.reply, &ctx, "reason");
            if reason.is_string() {
                assert_eq!(
                    parts.headers["conduit-reason"],
                    reason.as_str().unwrap(),
                    "{route}.{name}"
                );
                let expected = t
                    .reply
                    .pointer("/structuredContent/diagnostics/0")
                    .or_else(|| t.reply.pointer("/error/data/diagnostics/0"))
                    .unwrap();
                assert_eq!(v["diagnostic"], *expected, "{name}");
            } else {
                assert_eq!(
                    parts.headers["conduit-outcome"],
                    dispatch::meta(&t.reply, &ctx, "outcome").as_str().unwrap(),
                    "{route}.{name}"
                );
                assert_eq!(align(&v), t.reply["structuredContent"], "{name}");
            }
            let records = |s: &State| {
                s.records[before.records.len()..]
                    .iter()
                    .map(|r| {
                        let d = &r["data"];
                        json!([
                            r["type"],
                            d["ruleId"],
                            d["operation"],
                            d["client"],
                            d["caller"],
                            d["consumer"],
                            d["conduit"],
                            d["reason"],
                            d["outcome"],
                            d["charge"]
                        ])
                    })
                    .collect::<Vec<_>>()
            };
            assert_eq!(records(&t.state), records(&after), "{route}.{name}");
            assert_eq!(after.invocations.len(), t.state.invocations.len(), "{name}");
            assert_eq!(
                align(&json!(after.objects)),
                json!(t.state.objects),
                "{name}"
            );
        }
    }
    assert_eq!(
        checked.len(),
        crate::server::EXECUTABLE_CONTROLLER_OPERATIONS.len()
            + crate::server::UNFINISHED_CONTROLLER_OPERATIONS.len()
    );
}

#[tokio::test]
async fn private_views_never_echo_evidence_and_recheck_the_reader() {
    let mut lab = Lab::new(crate::store_checks::selected().0);
    let ctx = console::tests::context();
    found(&mut lab.writer(), &ctx);
    let who = authenticated(&mut lab.writer(), "primary").unwrap();
    let inbox = post(&mut lab, &ctx, "/client/inbox", json!({}), None, 200).await;
    assert_eq!(inbox, json!({"actions":[]}));
    let denied = post(
        &mut lab,
        &ctx,
        "/client/inbox",
        json!({"action":"absent"}),
        None,
        403,
    )
    .await;
    assert_eq!(denied["diagnostic"]["ruleId"], "PND-009");
    for route in ["/client/history", "/client/stream"] {
        let outcome = post(&mut lab, &ctx, route, json!({}), None, 400).await;
        assert_eq!(outcome["diagnostic"]["ruleId"], "IFC-074");
    }
    lab.writer().update(|s|{
        for i in 0..130{
            s.records.push(json!({"id":format!("event-{i}"),"type":"object-change","subject":ROOT,
                "data":{"target":ROOT,"question":"private-marker","answer":{"evidence":[{"value":"private-marker"}]}}}));
        }
        Ok(())
    }).unwrap();
    let scope = json!({"scope":"full"});
    let mut page = post(&mut lab, &ctx, "/client/export", scope.clone(), None, 200).await;
    assert_eq!(page["complete"], false);
    assert!(!page.to_string().contains("private-marker"));
    assert_eq!(page["records"].as_array().unwrap().len(), 128);
    let next = page["next"].take();
    post(
        &mut lab,
        &ctx,
        "/client/export",
        json!({"scope":"filtered","after":next}),
        None,
        400,
    )
    .await;
    lab.writer()
        .update(|s| {
            s.records
                .push(json!({"id":"later","type":"object-change","subject":ROOT,"data":{}}));
            Ok(())
        })
        .unwrap();
    let last = post(
        &mut lab,
        &ctx,
        "/client/export",
        json!({"scope":"full","after":next}),
        None,
        200,
    )
    .await;
    assert_eq!(last["complete"], true);
    assert!(last.get("next").is_none());
    assert_eq!(
        last["records"].as_array().unwrap().last().unwrap()["id"],
        "event-129"
    );
    assert!(!last.to_string().contains("private-marker"));
    lab.writer().update(|s|{
        s.records.retain(|v|v["id"]=="event-129");
        for i in 0..260 {
            s.records.push(json!({"id":format!("hidden-{i}"),"type":"object-change","subject":"removed-object","data":{}}));
        }
        Ok(())
    }).unwrap();
    let (filtered, guard) = lab
        .writer()
        .read(
            &ctx,
            &who,
            "/client/export",
            &json!({"scope":"filtered"}),
            now(),
        )
        .unwrap();
    assert!(!filtered.to_string().contains("private-marker"));
    assert!(filtered.get("next").is_none());
    assert!(!filtered.to_string().contains("removed-object"));
    assert!(
        filtered["records"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["id"] == "event-129")
    );
    guard.check(&lab.state(), &ctx, &who, now()).unwrap();
    lab.writer()
        .update(|s| s.trust.active_mut()?.cut_client(who.client(), false))
        .unwrap();
    assert!(guard.check(&lab.state(), &ctx, &who, now()).is_err());
}

fn secret_fixture(w: &mut Writer<'_>, ctx: &Context) {
    w.update(|s|{
        let imp=json!({"source":"project","item":{"plain":true,"command":["synthetic"]}});
        let read=format!("{}#get-secret.v1",ctx.core_package);
        let write=format!("{}#set-secret.v1",ctx.core_package);
        s.objects.push(json!({"id":"vault","kind":"Resource","state":"ready","name":"sample-secret","type":"example.org/sample#store.v1",
            "revision":"one","machine":"local","config":{"locator":"sample"},"resolved_implementations":{(read):imp,(write):imp}}));
        Ok(())
    }).unwrap();
}

#[tokio::test]
async fn private_delivery_is_single_use_and_never_reaches_retained_output() {
    use signed_act::{answer, proof};
    let mut lab = Lab::new(crate::store_checks::selected().0);
    let ctx = console::tests::context();
    found(&mut lab.writer(), &ctx);
    secret_fixture(&mut lab.writer(), &ctx);
    let key = key_id(&lab.writer(), "first");
    let marker = "private-synthetic-marker-405";
    let mut calls = 0;
    for (exchange, lost) in [
        ("secret-read", false),
        ("secret-read", false),
        ("secret-write", false),
        ("secret-write", true),
    ] {
        let write = exchange == "secret-write";
        let path = format!("/client/{exchange}");
        let mut args = json!({"secretRef":{"kind":"Resource","name":"sample-secret"}});
        if write {
            args["value"] = json!(marker)
        }
        let mut ask = args.clone();
        ask["exchange"] = json!(exchange);
        let challenge = post(&mut lab, &ctx, "/client/challenge", ask, None, 200).await;
        assert!(!challenge.to_string().contains(marker));
        assert_eq!(challenge["challenge"]["destroysData"], write);
        assert_eq!(
            challenge["challenge"]["requiredKeyClass"],
            if write { "hardware" } else { "any" }
        );
        post(
            &mut lab,
            &ctx,
            "/client/answer",
            answer(&challenge, &key, "first", "approve"),
            None,
            200,
        )
        .await;
        let state = lab.state();
        let mut conn = Connection::admitted(PEER, &state).unwrap();
        if write {
            let mut changed = args.clone();
            changed["value"] = json!("substituted");
            let (parts, body) =
                signed_frame(&state, &mut conn, &path, &changed, None, proof(&challenge));
            let reply = lab
                .writer()
                .http_with(&ctx, &mut conn, &parts, &body, now(), Some(&mut vec![]))
                .unwrap();
            assert_eq!(reply.status(), 403);
            assert!(reply.extensions().get::<private::Once>().is_none());
        }
        let (parts, body) = signed_frame(&state, &mut conn, &path, &args, None, proof(&challenge));
        let mut intents = vec![];
        let reply = lab
            .writer()
            .http_with(&ctx, &mut conn, &parts, &body, now(), Some(&mut intents))
            .unwrap();
        assert!(intents.is_empty());
        let once = reply.extensions().get::<private::Once>().unwrap();
        let mut job = once.take().unwrap();
        assert!(once.take().is_err());
        let intent = job
            .committed(&lab.writer().store, &ctx, std::sync::Weak::new())
            .unwrap()
            .intent(&ctx)
            .unwrap();
        assert!(
            job.committed(&lab.writer().store, &ctx, std::sync::Weak::new())
                .is_err()
        );
        assert_eq!(intent["target"], "vault");
        assert_eq!(
            intent["call"]["params"]["name"],
            if write {
                "set-secret.v1"
            } else {
                "get-secret.v1"
            }
        );
        if write {
            assert_eq!(intent["call"]["params"]["arguments"]["value"], marker)
        }
        calls += 1;
        if lost {
            drop(job);
            lab.reopen();
            let mut w = lab.writer();
            w.update_with_store(None, |trial, _, _| {
                let t = conduit_controller::step_owned(
                    std::mem::take(&mut trial.state),
                    Input::Recover {
                        evidence: dispatch::evidence(now())?,
                    },
                    &ctx,
                )?;
                assert!(t.external_intents.is_empty());
                *trial = t;
                Ok(())
            })
            .unwrap();
            assert_eq!(lab.state().invocations.last().unwrap()["state"], "unknown");
        } else {
            let output = if write {
                json!({})
            } else {
                json!({"value":marker})
            };
            let completion = crate::runner::plain_answer(
                json!({"kind":"result","result":{"structuredContent":output,"content":[]}}),
                write,
            );
            let delivery = job.delivery().unwrap();
            let who = authenticated(&mut lab.writer(), "primary").unwrap();
            let value = job
                .finish(
                    &mut lab.writer(),
                    &ctx,
                    completion,
                    vec!["instance-a".into()],
                    now(),
                )
                .unwrap();
            delivery.check(&lab.state(), &ctx, &who, now()).unwrap();
            let mut changed = (*lab.state()).clone();
            let v = changed.invocations.last().unwrap();
            let stamp = v["approvalId"].as_str().unwrap().to_owned();
            changed
                .trust
                .active_mut()
                .unwrap()
                .approvals
                .get_mut(&stamp)
                .unwrap()
                .paused = true;
            assert!(delivery.check(&changed, &ctx, &who, now()).is_err());
            let res = value
                .response(conn.challenge(&lab.state(), now()).unwrap(), None)
                .unwrap();
            assert_eq!(res.status(), 200);
            let value: Value = serde_json::from_slice(
                &body::to_bytes(res.into_body(), http::LIMIT).await.unwrap(),
            )
            .unwrap();
            if write {
                assert!(value["message"].as_str().unwrap().contains("no undo"));
                assert_eq!(value["instances"], json!(["instance-a"]));
                assert!(!value.to_string().contains(marker));
            } else {
                assert_eq!(value, output)
            }
        }
        let state = lab.state();
        let mut conn = Connection::admitted(PEER, &state).unwrap();
        let (parts, body) = signed_frame(&state, &mut conn, &path, &args, None, proof(&challenge));
        let replay = lab
            .writer()
            .http_with(&ctx, &mut conn, &parts, &body, now(), Some(&mut intents))
            .unwrap();
        assert_eq!(replay.status(), 403);
        assert!(replay.extensions().get::<private::Once>().is_none());
        assert_eq!(lab.state().invocations.len(), calls);
        assert!(intents.is_empty());
        lab.absent(&[marker.to_owned(), digest(marker)]);
    }
    assert_eq!(calls, 4);
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(super) async fn mcp_agent(
    shell: &Arc<crate::Shell>,
    agent: &str,
) -> (
    rmcp::service::RunningService<rmcp::RoleClient, ()>,
    tokio_util::sync::CancellationToken,
    tokio::task::JoinHandle<std::io::Result<()>>,
) {
    use crate::server::{ServingExecutor, listener_router};
    use rmcp::{
        ClientServiceExt,
        model::ProtocolVersion,
        service::ClientLifecycleMode,
        transport::{
            StreamableHttpClientTransport,
            streamable_http_client::StreamableHttpClientTransportConfig,
        },
    };
    use tokio_util::sync::CancellationToken;
    crate::install_crypto_provider();
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", socket.local_addr().unwrap());
    let stop = CancellationToken::new();
    let executor = Arc::new(ServingExecutor::new(Arc::new(crate::MissingExecutor)));
    let router = listener_router(shell.clone(), executor, stop.clone(), Arc::default());
    let task = tokio::spawn(async move { axum::serve(socket, router).await });
    let address = &shell.config.controller_url;
    let token = shell.authority.token(agent, address).unwrap();
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    for path in ["/records", "/client/evidence", "/operations/list.v1"] {
        let reply = http
            .get(url.replace("/mcp", path))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(reply.status().as_u16(), 404);
    }
    let client = ()
        .serve_with_lifecycle(
            StreamableHttpClientTransport::with_client(
                http,
                StreamableHttpClientTransportConfig::with_uri(url).auth_header(token),
            ),
            ClientLifecycleMode::Discover {
                preferred_versions: vec![ProtocolVersion::V_2026_07_28],
            },
        )
        .await
        .unwrap();
    (client, stop, task)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn instance_mcp_listener_excludes_clients_and_records_missing_routes() {
    use rmcp::ServiceError;
    let (_dir, shell, ids, _) = socket::serving_fixture().await;
    let ctx = &shell.context;
    let agent = uuid::Uuid::new_v4().to_string();
    {
        let mut locked = shell.writer.lock().unwrap();
        let mut w = Writer::new(&mut locked, Publisher::Shell(&shell));
        w.update(|s| {
            s.objects
                .push(json!({"kind":"Agent","state":"ready","id":agent,"name":"sample"}));
            s.allocated_ids.insert(agent.clone());
            Ok(())
        })
        .unwrap();
    }
    let (client, stop, task) = mcp_agent(&shell, &agent).await;
    assert!(client.list_tools(None).await.unwrap().tools.is_empty());
    let before = shell.state().unwrap();
    let mut lab = Lab::new(crate::store_checks::selected().0);
    let mut w = lab.writer();
    found(&mut w, ctx);
    let root = authenticated(&mut w, "primary").unwrap();
    let key = key_id(&w, "first");
    viewer_path(&mut w, "observer", "observer-management");
    let _observer = invitations::delegated(&mut w, &root, &key, "observer", "limited");
    // Match the Agent's inspection rights. Root's inspection would make
    // these tier-two disclosures instead.
    w.update(|s| {
        let grant = s
            .objects
            .iter_mut()
            .find(|o| o["id"] == "observer-management")
            .unwrap();
        grant["open"] = json!(false);
        Ok(())
    })
    .unwrap();
    let controller =
        &ctx.builtin.as_ref().unwrap().manifest.as_ref().unwrap()["implementations"]["controller"];
    for export in controller["implements"].as_array().unwrap() {
        let name = export.as_str().unwrap().split_once('#').unwrap().1;
        let args = matrix_input(name, &ids["client"]);
        let call =
            serde_json::from_value(json!({"name":format!("missing.{name}"),"arguments":args}))
                .unwrap();
        let error = match client.call_tool(call).await {
            Err(ServiceError::McpError(err)) => err,
            _ => panic!("MCP accepted an ungranted operation or failed without a refusal: {name}"),
        };
        let data = error.data.unwrap();
        let state = lab.state();
        let mut conn = Connection::admitted(PEER, &state).unwrap();
        let (parts, body) = signed_as(
            &state,
            &mut conn,
            &format!("/operations/{name}"),
            &args,
            Some("missing"),
            None,
            "limited",
        );
        let reply = lab
            .writer()
            .http_with(ctx, &mut conn, &parts, &body, now(), Some(&mut vec![]))
            .unwrap();
        assert_eq!(reply.status(), 403, "{name}");
        let value: Value = serde_json::from_slice(
            &body::to_bytes(reply.into_body(), http::LIMIT)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            data[format!("{}reason", ctx.meta_prefix)],
            "refused",
            "{name}"
        );
        let diagnostic = &data["diagnostics"][0];
        let record = shell.state().unwrap().records.last().unwrap().clone();
        assert_eq!(record["data"]["reason"], "refused", "{name}");
        assert_eq!(record["data"]["ruleId"], diagnostic["ruleId"], "{name}");
        if !(Operation {
            operation: name.into(),
            route: "missing".into(),
            inputs: args,
        })
        .identity()
        {
            assert_eq!(
                diagnostic["ruleId"], value["diagnostic"]["ruleId"],
                "{name}"
            );
            assert_eq!(
                diagnostic["properties"]["refusal"]["tier"],
                value["diagnostic"]["properties"]["refusal"]["tier"],
                "{name}"
            );
        }
    }
    let after = shell.state().unwrap();
    assert_eq!(before.objects, after.objects);
    assert_eq!(before.invocations, after.invocations);
    assert!(before.trust == after.trust);

    // A common legal read through a real, live Conduit. No client gets
    // an MCP credential. Both readers have exactly the listed operation.
    let grant = |w: &mut Writer<'_>, id: &str| {
        w.update(|s| {
            let mut path = s
                .objects
                .iter()
                .find(|o| o["id"] == MANAGEMENT)
                .unwrap()
                .clone();
            path["id"] = json!("catalog");
            path["name"] = json!("catalog");
            path["local_name"] = json!("catalog");
            path["consumer"] = json!({"id":id,"kind":if id==agent {"Agent"}else{"Interface"}});
            path["operations"] = json!([format!("{}#list.v1", ctx.core_package)]);
            s.objects.push(path);
            s.allocated_ids.insert("catalog".into());
            Ok(())
        })
        .unwrap();
    };
    {
        let mut held = shell.writer.lock().unwrap();
        grant(
            &mut Writer::new(&mut held, Publisher::Shell(&shell)),
            &agent,
        );
    }
    grant(&mut lab.writer(), "observer");
    let list = client.list_tools(None).await.unwrap();
    assert_eq!(list.tools.len(), 1);
    assert_eq!(list.tools[0].name, "catalog.list.v1");
    let call = serde_json::from_value(json!({"name":"catalog.list.v1","arguments":{}})).unwrap();
    let mcp = client.call_tool(call).await.unwrap();
    assert_eq!(mcp.is_error, Some(false));
    let state = lab.state();
    let mut conn = Connection::admitted(PEER, &state).unwrap();
    let (parts, body) = signed_as(
        &state,
        &mut conn,
        "/operations/list.v1",
        &json!({}),
        Some("catalog"),
        None,
        "limited",
    );
    let reply = lab
        .writer()
        .http_with(ctx, &mut conn, &parts, &body, now(), Some(&mut vec![]))
        .unwrap();
    assert_eq!(reply.status(), 200);
    let output: Value = serde_json::from_slice(
        &body::to_bytes(reply.into_body(), http::LIMIT)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(mcp.structured_content.unwrap(), output);
    let ends = |s: &State| {
        s.records
            .iter()
            .rev()
            .take(2)
            .map(|r| json!([r["type"], r["data"]["operation"], r["data"]["outcome"]]))
            .collect::<Vec<_>>()
    };
    assert_eq!(ends(&shell.state().unwrap()), ends(&lab.state()));
    // Now add a real route that names every client operation. Exclusion
    // must survive a live grant, both in discovery and in calls by name.
    let mut management = vec![];
    for export in controller["implements"].as_array().unwrap() {
        let name = export.as_str().unwrap().split_once('#').unwrap().1;
        let op = signed_act::operation(name, matrix_input(name, &ids["client"]));
        if op.identity() {
            management.push(op);
        }
    }
    {
        let mut held = shell.writer.lock().unwrap();
        Writer::new(&mut held, Publisher::Shell(&shell))
            .update(|s| {
                let grant = s.objects.iter_mut().find(|o| o["id"] == "catalog").unwrap();
                for op in &management {
                    grant["operations"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!(format!("{}#{}", ctx.core_package, op.operation)));
                }
                Ok(())
            })
            .unwrap();
    }
    let allowed = client.list_tools(None).await.unwrap().tools;
    assert_eq!(allowed.len(), 1);
    assert_eq!(allowed[0].name, "catalog.list.v1");
    let before = shell.state().unwrap();
    for op in management {
        let name = format!("catalog.{}", op.operation);
        let call = serde_json::from_value(json!({"name":name,"arguments":op.inputs})).unwrap();
        let Err(ServiceError::McpError(err)) = client.call_tool(call).await else {
            panic!("MCP accepted {name}")
        };
        assert_eq!(
            err.data.unwrap()[format!("{}reason", ctx.meta_prefix)],
            "refused",
            "{name}"
        );
    }
    let after = shell.state().unwrap();
    assert!(before.trust == after.trust);
    assert_eq!(before.objects, after.objects);
    assert_eq!(before.invocations, after.invocations);
    client.cancel().await.unwrap();
    stop.cancel();
    task.abort();
}

fn verifier_lab() -> (Lab, Context, Principal) {
    let mut lab = Lab::new(crate::store_checks::selected().0);
    let ctx = console::tests::context();
    found(&mut lab.writer(), &ctx);
    let root = authenticated(&mut lab.writer(), "primary").unwrap();
    (lab, ctx, root)
}

#[tokio::test]
async fn verifier_duplicate_admission_name() {
    let (mut lab, ctx, who) = verifier_lab();
    let join = pending(
        &mut lab.writer(),
        &who,
        "other-device",
        Purpose::EnrollClient,
        false,
    );
    let inputs = json!({"interface":"root","name":"primary","deviceKind":"device-p256","publicKey":point("other-device"),"join":join});
    let before = lab.state();
    let problem = post(
        &mut lab,
        &ctx,
        "/client/challenge",
        json!({"route":"management","operation":"admit-client.v1","inputs":inputs}),
        None,
        409,
    )
    .await;
    let direct = post(
        &mut lab,
        &ctx,
        "/operations/admit-client.v1",
        inputs,
        None,
        409,
    )
    .await;
    for value in [problem, direct] {
        assert_eq!(value["type"], "/problems/conflict");
        assert_eq!(value["diagnostic"]["ruleId"], "CLT-001");
    }
    assert_eq!(before.invocations, lab.state().invocations);
    assert_eq!(
        before.trust.active().unwrap().pending.len(),
        lab.state().trust.active().unwrap().pending.len()
    );
}

#[tokio::test]
async fn verifier_unknown_freeze_subject() {
    let (mut lab, ctx, _) = verifier_lab();
    let args = json!({"interface":"root","clientId":"absent"});
    let direct = post(
        &mut lab,
        &ctx,
        "/operations/freeze-client.v1",
        args.clone(),
        None,
        400,
    )
    .await;
    let problem = post(
        &mut lab,
        &ctx,
        "/client/challenge",
        json!({"route":"management","operation":"freeze-client.v1","inputs":args}),
        None,
        400,
    )
    .await;
    for value in [problem, direct] {
        assert_eq!(value["type"], "/problems/invalid");
        assert_eq!(value["diagnostic"]["ruleId"], "CLT-004");
    }
    assert!(lab.state().invocations.is_empty());
}

#[tokio::test]
async fn verifier_last_root_repair() {
    let (mut lab, ctx, who) = verifier_lab();
    let result = post(
        &mut lab,
        &ctx,
        "/operations/remove-client.v1",
        json!({"interface":"root","name":"primary","clientId":who.client()}),
        None,
        409,
    )
    .await;
    let message = result.to_string().to_lowercase();
    assert!(
        message.contains("admit") && message.contains("freeze"),
        "missing two CLT-003 alternatives"
    );
}

#[tokio::test]
async fn verifier_frozen_client_repair() {
    let (mut lab, ctx, who) = verifier_lab();
    post(
        &mut lab,
        &ctx,
        "/operations/freeze-client.v1",
        json!({"interface":"root","clientId":who.client()}),
        None,
        200,
    )
    .await;
    let result = post(
        &mut lab,
        &ctx,
        "/operations/list-clients.v1",
        json!({"interface":"root"}),
        None,
        401,
    )
    .await;
    assert_eq!(result["diagnostic"]["ruleId"], "CLT-004");
    let message = result.to_string().to_lowercase();
    assert!(
        message.contains("active client") && message.contains("root"),
        "missing eligible thaw actors"
    );
}

#[tokio::test]
async fn verifier_invitation_refusal_record() {
    let (mut lab, ctx, _) = verifier_lab();
    let before = lab.state();
    let result = post(
        &mut lab,
        &ctx,
        "/operations/invite-client.v1",
        json!({"interface":"root"}),
        None,
        403,
    )
    .await;
    assert_eq!(result["diagnostic"]["ruleId"], "CNF-001");
    lab.reopen();
    let after = lab.state();
    assert_eq!(before.invocations.len(), after.invocations.len());
    let events = &after.records[before.records.len()..];
    assert_eq!(events.len(), 2);
    for r in events {
        assert_eq!(r["data"]["dispatched"], false);
        assert_eq!(r["data"]["ruleId"], "CNF-001");
        assert_eq!(r["data"]["refusalTier"], 1);
    }
    let delta = after.records.len() - before.records.len()
        + after.trust.active().unwrap().notices.len()
        - before.trust.active().unwrap().notices.len();
    assert!(delta > 0, "new records plus notices = {delta}");
}

// Check the published export, independently of the recorder's implementation.
// The example has an idempotency key and removal receipt that these acts lack.
fn probe_signed_act_record_members_match_the_published_vector(
    data: &Value,
    issue: &Value,
    key: &str,
) {
    let exchanges = vector("exchanges.json");
    let sample = &exchanges
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["path"] == "/client/export" && e["request"]["scope"] == "full")
        .unwrap()["result"]["records"][0]["data"];
    for (field, expected) in sample.as_object().unwrap() {
        if !matches!(field.as_str(), "outputs" | "idempotencyKey") {
            assert_eq!(
                std::mem::discriminant(&data[field]),
                std::mem::discriminant(expected),
                "{field}"
            );
        }
    }
    for field in [
        "approvalMode",
        "decision",
        "keyKind",
        "keyStatus",
        "channel",
        "attempt",
        "outcome",
    ] {
        assert_eq!(data[field], sample[field], "{field}");
    }
    #[cfg(target_os = "linux")]
    assert_eq!(
        data["peerCheck"],
        json!({"owner":true,"program":"synthetic"})
    );
    #[cfg(target_os = "macos")]
    assert_eq!(data["peerCheck"], sample["peerCheck"]);
    assert_eq!(data["keyId"], key);
    assert_eq!(data["keyClass"], "hardware-claimed");
    assert_eq!(data["approver"], ROOT);
    assert_eq!(data["interface"], ROOT);
    assert_eq!(data["requester"], issue["challenge"]["requester"]);
    assert_eq!(data["client"]["id"], data["requester"]);
    assert_eq!(data["approvalId"], issue["challenge"]["challengeId"]);
    let terms: Value = serde_json::from_str(
        issue["challenge"]["prompt"]
            .as_str()
            .unwrap()
            .split_once("Resolved terms ")
            .unwrap()
            .1,
    )
    .unwrap();
    for item in terms["targets"]
        .as_array()
        .unwrap()
        .iter()
        .chain(terms["conduits"].as_array().unwrap())
    {
        let id = item["id"].as_str().unwrap();
        assert_eq!(data["revisions"][id], item["revision"]);
    }
    assert!(!data["subjectIds"].as_array().unwrap().is_empty());
    assert_eq!(data["effect"], terms["effects"][0]);
    for absent in [
        "signer",
        "mode",
        "nonce",
        "signature",
        "requestToken",
        "proof",
        "value",
    ] {
        assert!(data.get(absent).is_none(), "{absent}");
    }
}

#[tokio::test]
async fn probe_common_path_signed_act_records_its_signer() {
    let (mut lab, ctx, _) = verifier_lab();
    let key = key_id(&lab.writer(), "first");
    let marker = "synthetic-private-setting-392";
    let args = json!({"action":"propose","documents":[{"apiVersion":"github.com/shrav-k/conduit/v0","kind":"Resource",
        "metadata":{"name":"sample-setting"},"from":format!("{}#value",ctx.core_package),
        "owner":"core","arguments":{"value":marker}}]});
    let issue = post(
        &mut lab,
        &ctx,
        "/client/challenge",
        json!({"route":"management","operation":"propose-creation.v1","inputs":args}),
        None,
        200,
    )
    .await;
    post(
        &mut lab,
        &ctx,
        "/client/answer",
        signed_act::answer(&issue, &key, "first", "approve"),
        None,
        200,
    )
    .await;
    let sent = post(
        &mut lab,
        &ctx,
        "/operations/propose-creation.v1",
        args,
        signed_act::proof(&issue),
        200,
    )
    .await;
    let issue = publish_value(&mut lab, &ctx, &sent, &key).await;
    let id = lab.state().invocations.last().unwrap()["id"].clone();
    lab.reopen();
    let export = post(
        &mut lab,
        &ctx,
        "/client/export",
        json!({"scope":"full"}),
        None,
        200,
    )
    .await;
    let events: Vec<_> = export["records"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["data"]["invocation"] == id)
        .collect();
    assert_eq!(
        events
            .iter()
            .map(|r| r["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "access-decision",
            "invocation-dispatched",
            "object-change",
            "pending-action-answered",
            "invocation-ended",
            "request-ended"
        ]
    );
    for event in &events {
        assert_eq!(
            event["data"]["approvalId"],
            issue["challenge"]["challengeId"]
        );
        assert_eq!(event["data"]["keyId"], key);
    }
    probe_signed_act_record_members_match_the_published_vector(&events[4]["data"], &issue, &key);
    for private in [
        marker,
        issue["requestToken"].as_str().unwrap(),
        issue["challenge"]["nonce"].as_str().unwrap(),
    ] {
        assert!(
            !export.to_string().contains(private),
            "private data escaped into export"
        );
    }
}

#[tokio::test]
async fn verifier_export_completed_issuance() {
    let (mut lab, ctx, _) = verifier_lab();
    let key = key_id(&lab.writer(), "first");
    let args = json!({"interface":"root"});
    let issue = post(
        &mut lab,
        &ctx,
        "/client/challenge",
        json!({"route":"management","operation":"invite-client.v1","inputs":args}),
        None,
        200,
    )
    .await;
    post(
        &mut lab,
        &ctx,
        "/client/answer",
        signed_act::answer(&issue, &key, "first", "approve"),
        None,
        200,
    )
    .await;
    post(
        &mut lab,
        &ctx,
        "/operations/invite-client.v1",
        args,
        signed_act::proof(&issue),
        200,
    )
    .await;
    let id = lab.state().invocations.last().unwrap()["id"].clone();
    lab.reopen();
    let export = post(
        &mut lab,
        &ctx,
        "/client/export",
        json!({"scope":"full"}),
        None,
        200,
    )
    .await;
    assert_eq!(export["complete"], true);
    let events = export["records"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["data"]["invocation"] == id)
        .collect::<Vec<_>>();
    assert_eq!(
        events
            .iter()
            .map(|r| r["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "access-decision",
            "invocation-dispatched",
            "object-change",
            "invocation-ended",
            "request-ended"
        ]
    );
    probe_signed_act_record_members_match_the_published_vector(&events[3]["data"], &issue, &key);
    assert!(events.iter().all(|r| r["data"]["keyId"] == key
        && r["data"]["approvalId"] == issue["challenge"]["challengeId"]));
    assert_eq!(lab.state().records.last().unwrap()["type"], "export");
    assert!(
        !export
            .to_string()
            .contains(issue["requestToken"].as_str().unwrap())
    );
    assert!(
        export["records"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["data"]["invocation"] == id || r["invocation"] == id),
        "completed issuance missing in full export"
    );
}

#[tokio::test]
async fn verifier_task_read_record() {
    let (mut lab, ctx, who) = verifier_lab();
    let id = signed_act::start_task(&mut lab.writer(), &ctx, &who);
    let before = lab.state();
    post(
        &mut lab,
        &ctx,
        "/client/task",
        json!({"taskId":id,"action":"get"}),
        None,
        202,
    )
    .await;
    let poll = json!({"taskId":id,"action":"wait"});
    for _ in 0..2 {
        lab.writer().poll_task(&ctx, &who, &poll, now()).unwrap();
    }
    lab.reopen();
    let after = lab.state();
    assert_eq!(after.records.len(), before.records.len() + 1);
    assert_eq!(after.records.last().unwrap()["data"]["action"], "get");
    let delta = after.records.len() - before.records.len()
        + after.trust.active().unwrap().notices.len()
        - before.trust.active().unwrap().notices.len();
    assert!(delta > 0, "new records plus notices = {delta}");
}

#[tokio::test]
async fn verifier_lookup_retained_list() {
    let (mut lab, ctx, who) = verifier_lab();
    let op = signed_act::operation("list-clients.v1", json!({"interface":"root"}));
    let execution = lab
        .writer()
        .execute(
            Confirmation {
                context: &ctx,
                who: &who,
                operation: &op,
                key: None,
            },
            None,
            Some("saved"),
            now(),
        )
        .unwrap();
    let looked = post(
        &mut lab,
        &ctx,
        "/client/lookup",
        json!({"correlation":"saved"}),
        None,
        200,
    )
    .await;
    assert_eq!(looked["invocation"], execution.invocation);
    assert_eq!(looked["result"]["outcome"], "succeeded");
    assert!(
        looked["result"]["outputs"] == execution.output,
        "missing retained public list"
    );
}

#[tokio::test]
async fn verifier_nonroot_steward() {
    let (mut lab, ctx, _) = verifier_lab();
    viewer_path(&mut lab.writer(), "viewer", "viewer-management");
    lab.writer()
        .update(|s| {
            let mut obj = s.objects.iter().find(|o| o["id"] == ROOT).unwrap().clone();
            obj["id"] = json!("viewer");
            obj["name"] = json!("viewer");
            *s.objects.iter_mut().find(|o| o["id"] == "viewer").unwrap() = obj;
            Ok(())
        })
        .unwrap();
    let result = post(
        &mut lab,
        &ctx,
        "/operations/inspect.v1",
        json!({"object":{"kind":"Interface","name":"viewer"}}),
        None,
        200,
    )
    .await;
    assert_eq!(result["id"], "viewer");
    assert!(result["status"]["clients"].is_array());
    assert_eq!(result["status"]["steward"], ROOT);
}

#[tokio::test]
async fn verifier_private_value_confirmation() {
    let (mut lab, ctx, _) = verifier_lab();
    let doc = json!({"apiVersion":"github.com/shrav-k/conduit/v0","kind":"Resource","metadata":{"name":"private-setting"},
        "from":format!("{}#value",ctx.core_package),"owner":"core","arguments":{"value":"example"}});
    let inputs = json!({"action":"propose","documents":[doc]});
    let body = json!({"operation":"propose-creation.v1","route":"management","inputs":inputs});
    let issue = post(&mut lab, &ctx, "/client/challenge", body, None, 200).await;
    assert!(
        issue["challenge"]["prompt"]
            .as_str()
            .unwrap()
            .contains("\"value\":\"example\"")
    );
}

#[tokio::test]
async fn private_value_approval_binds_typed_terms_and_saves_only_the_reviewed_document() {
    let (mut lab, ctx, _) = verifier_lab();
    let key = key_id(&lab.writer(), "first");
    let mut args = json!({"action":"propose","documents":[{"apiVersion":"github.com/shrav-k/conduit/v0","kind":"Resource",
        "metadata":{"name":"sample-setting"},"from":format!("{}#value",ctx.core_package),
        "owner":"core","arguments":{"value":47}}]});
    for decision in ["deny", "approve"] {
        let issue = post(
            &mut lab,
            &ctx,
            "/client/challenge",
            json!({"operation":"propose-creation.v1","route":"management","inputs":args}),
            None,
            200,
        )
        .await;
        let words = issue["challenge"]["prompt"]
            .as_str()
            .unwrap()
            .split_once("Resolved terms ")
            .unwrap()
            .1;
        let act: Value = serde_json::from_str(words).unwrap();
        assert_eq!(act["parts"][0]["value"], 47);
        assert_eq!(act["parts"][0]["name"], "sample-setting");
        assert_eq!(act["parts"][0]["owner"]["name"], "core");
        post(
            &mut lab,
            &ctx,
            "/client/answer",
            signed_act::answer(&issue, &key, "first", decision),
            None,
            200,
        )
        .await;
        let mut changed = args.clone();
        if decision == "approve" {
            changed["documents"][0]["arguments"]["value"] = json!("47");
        }
        post(
            &mut lab,
            &ctx,
            "/operations/propose-creation.v1",
            changed,
            signed_act::proof(&issue),
            403,
        )
        .await;
        assert!(
            !lab.state()
                .objects
                .iter()
                .any(|o| o["name"] == "sample-setting")
        );
        if decision == "approve" {
            let sent = post(
                &mut lab,
                &ctx,
                "/operations/propose-creation.v1",
                args.clone(),
                signed_act::proof(&issue),
                200,
            )
            .await;
            assert!(
                !lab.state()
                    .objects
                    .iter()
                    .any(|o| o["name"] == "sample-setting")
            );
            publish_value(&mut lab, &ctx, &sent, &key).await;
        }
    }
    lab.reopen();
    let saved = lab.state();
    let mut matches = saved
        .objects
        .iter()
        .filter(|o| o["name"] == "sample-setting");
    assert_eq!(matches.next().unwrap()["config"]["value"], 47);
    assert!(matches.next().is_none());
    args.as_object_mut().unwrap().remove("action");
    args["documents"][0] = json!({"apiVersion":"github.com/shrav-k/conduit/v0","kind":"Pool","metadata":{"name":"example-pool"},"spec":{"type":format!("{}#pool.v1",ctx.core_package)}});
    post(&mut lab, &ctx, "/operations/register.v1", args, None, 200).await;
}

#[tokio::test]
async fn inbox_review_is_closed_and_queued_reads_recheck_answering_rights() {
    let (mut lab, ctx, who) = verifier_lab();
    lab.writer().update(|s|{
        s.pending_actions.insert("attention".into(),json!({"action":{"id":"attention","kind":"notice",
            "subject":[{"kind":"Interface","id":ROOT,"name":"root"}],"expiry":timestamp(now()+Duration::minutes(1)),
            "review":{"question":"Check the change","evidence":"protected-marker","url":"protected-marker"},
            "evidence":[{"kind":"code","value":"protected-marker"}]}}));
        Ok(())
    }).unwrap();
    let input = json!({"action":"attention"});
    let (detail, guard) = lab
        .writer()
        .read(&ctx, &who, "/client/inbox", &input, now())
        .unwrap();
    assert_eq!(detail["review"], json!({"question":"Check the change"}));
    assert_eq!(detail["state"], "pending");
    assert_eq!(
        detail["answers"][0]["allowedAnswers"],
        json!(["acknowledged"])
    );
    assert!(!detail.to_string().contains("protected-marker"));
    assert!(
        guard
            .check(&lab.state(), &ctx, &who, now() + Duration::minutes(1))
            .is_err()
    );
    lab.writer()
        .update(|s| {
            s.objects
                .iter_mut()
                .find(|o| o["id"] == MANAGEMENT)
                .unwrap()["open"] = json!(false);
            Ok(())
        })
        .unwrap();
    assert!(guard.check(&lab.state(), &ctx, &who, now()).is_err());
    let refused = post(&mut lab, &ctx, "/client/inbox", input, None, 403).await;
    assert_eq!(refused["diagnostic"]["ruleId"], "PND-009");
}

#[tokio::test]
async fn every_live_client_operation_commits_one_effect_on_a_ready_subject() {
    for name in crate::server::EXECUTABLE_CONTROLLER_OPERATIONS {
        let mut op = signed_act::operation(name, json!({"interface":"root"}));
        if !op.identity() {
            continue;
        }
        let (mut lab, ctx, who) = verifier_lab();
        let mut w = lab.writer();
        let first = key_id(&w, "first");
        match name {
            "admit-client.v1" | "enroll-confirmer.v1" => {
                let client = name == "admit-client.v1";
                let purpose = if client {
                    Purpose::EnrollClient
                } else {
                    Purpose::EnrollConfirmer
                };
                let join = pending(&mut w, &who, "added", purpose, !client);
                op.inputs["name"] = json!("added");
                op.inputs[if client { "deviceKind" } else { "kind" }] = json!("device-p256");
                op.inputs["publicKey"] = json!(point("added"));
                op.inputs["join"] = json!(join);
            }
            "remove-client.v1" | "unfreeze-client.v1" | "freeze-client.v1" => {
                let other = admit(&mut w, &who, "other");
                if name == "remove-client.v1" {
                    op.inputs["name"] = json!("other");
                }
                if name == "unfreeze-client.v1" {
                    signed(&mut w, &who, &first, Change::Freeze(&other)).unwrap();
                }
                op.inputs["clientId"] = json!(other);
            }
            "revoke-confirmer.v1" => {
                enroll(&mut w, &who, "spare", true);
                op.inputs["keyId"] = json!(key_id(&w, "spare"));
                op.inputs["reason"] = json!("routine");
            }
            "renew-codes.v1" => op.inputs = json!({}),
            "freeze-interface.v1"
            | "invite-client.v1"
            | "list-clients.v1"
            | "list-confirmers.v1" => (),
            _ => panic!("missing ready subject for {name}"),
        }
        let signed = !matches!(
            name,
            "freeze-interface.v1" | "list-clients.v1" | "list-confirmers.v1"
        );
        let issue = if signed {
            let issue = post(
                &mut lab,
                &ctx,
                "/client/challenge",
                json!({"route":"management","operation":name,"inputs":op.inputs}),
                None,
                200,
            )
            .await;
            post(
                &mut lab,
                &ctx,
                "/client/answer",
                signed_act::answer(&issue, &first, "first", "approve"),
                None,
                200,
            )
            .await;
            Some(issue)
        } else {
            None
        };
        let before = lab.state();
        let mut conn = Connection::admitted(PEER, &before).unwrap();
        let (parts, body) = signed_frame(
            &before,
            &mut conn,
            &format!("/operations/{name}"),
            &op.inputs,
            Some("management"),
            issue.as_ref().and_then(signed_act::proof),
        );
        let mut intents = vec![];
        let response = lab
            .writer()
            .http_with(&ctx, &mut conn, &parts, &body, now(), Some(&mut intents))
            .unwrap();
        assert_eq!(response.status(), 200, "{name}");
        assert_eq!(response.headers()["conduit-outcome"], "succeeded", "{name}");
        assert!(intents.is_empty());
        lab.reopen();
        let after = lab.state();
        assert_eq!(
            after.invocations.len(),
            before.invocations.len() + 1,
            "{name}"
        );
        let v = after.invocations.last().unwrap();
        let records = &after.records[before.records.len()..];
        for phase in ["invocation-dispatched", "invocation-ended", "request-ended"] {
            assert_eq!(
                records
                    .iter()
                    .filter(|r| r["type"] == phase && r["data"]["invocation"] == v["id"])
                    .count(),
                1,
                "{name}"
            );
        }
        assert!(records.iter().all(|r| r["data"].get("charge").is_none()));
        assert_eq!(v["approvalId"].is_string(), signed, "{name}");
        let a = after.trust.active().unwrap();
        let out = &v["retained"]["outputs"];
        match name {
            "admit-client.v1" => assert_eq!(
                a.clients[out["client"]["id"].as_str().unwrap()].name,
                "added"
            ),
            "enroll-confirmer.v1" => assert_eq!(
                a.keys[out["confirmer"]["id"].as_str().unwrap()].name,
                "added"
            ),
            "remove-client.v1" => {
                assert!(a.clients[op.inputs["clientId"].as_str().unwrap()].removed)
            }
            "freeze-client.v1" | "unfreeze-client.v1" => assert_eq!(
                a.clients[op.inputs["clientId"].as_str().unwrap()].frozen,
                name == "freeze-client.v1"
            ),
            "freeze-interface.v1" => assert!(a.clients[who.client()].frozen),
            "revoke-confirmer.v1" => assert!(
                a.keys[op.inputs["keyId"].as_str().unwrap()]
                    .revoked
                    .is_some()
            ),
            "renew-codes.v1" => {
                assert!(out["generation"].is_string() && out.get("codes").is_none())
            }
            "invite-client.v1" => assert_eq!(a.invitations.len(), 1),
            "list-clients.v1" => assert_eq!(out["clients"], json!(a.clients(ROOT))),
            "list-confirmers.v1" => assert_eq!(out["confirmers"], json!(a.confirmers(ROOT))),
            _ => unreachable!(),
        }
    }
}

#[tokio::test]
async fn a_paused_client_sees_only_root_can_review_and_resume() {
    let (mut lab, ctx, who) = verifier_lab();
    lab.writer()
        .update(|s| {
            let a = s.trust.active_mut()?;
            let admission = &a.clients[who.client()].admission;
            a.approvals.get_mut(admission).unwrap().paused = true;
            Ok(())
        })
        .unwrap();
    let reply = post(
        &mut lab,
        &ctx,
        "/operations/list-clients.v1",
        json!({"interface":"root"}),
        None,
        401,
    )
    .await;
    assert_eq!(reply["diagnostic"]["ruleId"], "CNF-006");
    let text = reply["detail"].as_str().unwrap();
    assert!(
        text.contains("Only root")
            && text.contains("review")
            && text.contains("resume-approval.v1")
    );
}

#[tokio::test]
async fn lookup_rechecks_visibility_and_original_grant_before_release() {
    let (mut lab, ctx, who) = verifier_lab();
    let mut w = lab.writer();
    let op = signed_act::operation("list-confirmers.v1", json!({"interface":"root"}));
    let execution = w
        .execute(
            Confirmation {
                context: &ctx,
                who: &who,
                operation: &op,
                key: None,
            },
            None,
            Some("read"),
            now(),
        )
        .unwrap();
    let input = json!({"correlation":"read"});
    let mut state = (*lab.state()).clone();
    let found = task::lookup(&state, &ctx, &who, &input, now()).unwrap();
    assert_eq!(found["result"]["outputs"], execution.output);
    let guard = reads::Read::lookup(input.clone(), &found).unwrap();
    state
        .objects
        .iter_mut()
        .find(|o| o["id"] == MANAGEMENT)
        .unwrap()["open"] = json!(false);
    assert!(guard.check(&state, &ctx, &who, now()).is_err());
    assert!(task::lookup(&state, &ctx, &who, &input, now()).is_err());

    viewer_path(&mut lab.writer(), "viewer", "viewer-management");
    let mut state = (*lab.state()).clone();
    let v = state.invocations.last_mut().unwrap();
    v["operation"] = json!(format!("{}#list.v1", ctx.core_package));
    v["retained"]["outputs"] =
        json!({"objects":[{"id":"viewer"},{"id":ROOT}],"packages":[],"tombstones":[]});
    let found = task::lookup(&state, &ctx, &who, &input, now()).unwrap();
    assert_eq!(
        found["result"]["outputs"]["objects"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let guard = reads::Read::lookup(input.clone(), &found).unwrap();
    state.objects.retain(|o| o["id"] != "viewer");
    assert!(guard.check(&state, &ctx, &who, now()).is_err());
    let next = task::lookup(&state, &ctx, &who, &input, now()).unwrap();
    assert_eq!(next["result"]["outputs"]["objects"], json!([{"id":ROOT}]));
}

mod ready;

#[test]
fn lookup_needs_fleet_visibility_for_agent_history() {
    let (lab, ctx, who) = verifier_lab();
    let state = lab.state();
    let grant = state
        .objects
        .iter()
        .find(|o| o["id"] == MANAGEMENT)
        .unwrap();
    let mut entry = json!({"state":"succeeded","plain":true,"contract":{"spec":{"outputSchema":{}}},
        "operation":"example.org/conduit/agent#history.v1",
        "retained":{"outputs":{"turns":[]},"content":[{"type":"text","text":"private turn"}]}});
    let read = |v: &Value| task::permitted_result(&state, &ctx, &who, grant, v, now()).unwrap();
    assert_eq!(read(&entry), json!({"outcome":"succeeded"}));
    entry["operation"] = json!("example.org/another#history.v1");
    assert_eq!(read(&entry)["outputs"], entry["retained"]["outputs"]);
    assert_eq!(read(&entry)["content"], entry["retained"]["content"]);
}

// Re-check 2 probe. A delivery the controller never sent cannot report that
// the store confirmed failure (D-06, the deciding rule names what happened).
#[tokio::test]
async fn probe_unsent_private_delivery_names_its_own_rule() {
    use signed_act::{answer, proof};
    let mut lab = Lab::new(crate::store_checks::selected().0);
    let ctx = console::tests::context();
    found(&mut lab.writer(), &ctx);
    secret_fixture(&mut lab.writer(), &ctx);
    let key = key_id(&lab.writer(), "first");
    use crate::runner::PrivateAnswer::*;
    for (unsent, expected, outcome) in [
        (Unavailable, "CON-024", "failed"),
        (Stale, "CNF-001", "failed"),
        (Stopped, "OPS-037", "failed"),
        (
            ExtensionRejected {
                extension_revision: "v0",
            },
            "IFC-008",
            "failed",
        ),
        (Failed, "SEC-006", "failed"),
        (Unknown, "OPS-027", "unknown"),
        (ClientCredential, "CLT-002", "failed"),
    ] {
        let args = json!({"secretRef":{"kind":"Resource","name":"sample-secret"}});
        let mut ask = args.clone();
        ask["exchange"] = json!("secret-read");
        let challenge = post(&mut lab, &ctx, "/client/challenge", ask, None, 200).await;
        post(
            &mut lab,
            &ctx,
            "/client/answer",
            answer(&challenge, &key, "first", "approve"),
            None,
            200,
        )
        .await;
        let state = lab.state();
        let mut conn = Connection::admitted(PEER, &state).unwrap();
        let (parts, body) = signed_frame(
            &state,
            &mut conn,
            "/client/secret-read",
            &args,
            None,
            proof(&challenge),
        );
        let reply = lab
            .writer()
            .http_with(&ctx, &mut conn, &parts, &body, now(), Some(&mut vec![]))
            .unwrap();
        let once = reply.extensions().get::<private::Once>().unwrap();
        let mut job = once.take().unwrap();
        if matches!(unsent, Stale) {
            // Even a matching invocation cannot spend another attempt's intent.
            lab.writer()
                .update(|s| {
                    s.invocations.last_mut().unwrap()["attempt"] = json!(2);
                    Ok(())
                })
                .unwrap();
            assert!(
                job.committed(&lab.writer().store, &ctx, std::sync::Weak::new())
                    .is_err()
            );
        }
        let value = job
            .finish(&mut lab.writer(), &ctx, unsent, vec![], now())
            .unwrap();
        let res = value
            .response(conn.challenge(&lab.state(), now()).unwrap(), None)
            .unwrap();
        assert_eq!(res.status(), 502);
        let problem: Value =
            serde_json::from_slice(&body::to_bytes(res.into_body(), http::LIMIT).await.unwrap())
                .unwrap();
        let rule = problem["diagnostic"]["ruleId"].as_str().unwrap().to_owned();
        let detail = problem["detail"].as_str().unwrap().to_owned();
        assert_eq!(rule, expected);
        assert_eq!(detail.contains("store confirmed"), expected == "SEC-006");
        assert_eq!(
            detail.contains("not sent, no effect"),
            matches!(expected, "CON-024" | "CNF-001" | "OPS-037" | "IFC-008")
        );
        lab.reopen();
        let state = lab.state();
        let id = &state.invocations.last().unwrap()["id"];
        for kind in ["invocation-ended", "request-ended"] {
            let records = state
                .records
                .iter()
                .filter(|r| r["type"] == kind && r["data"]["invocation"] == *id)
                .collect::<Vec<_>>();
            assert_eq!(records.len(), 1);
            assert_eq!(records[0]["data"]["ruleId"], expected);
            assert_eq!(records[0]["data"]["outcome"], outcome);
        }
    }
}

mod feed;

async fn publish_value(lab: &mut Lab, ctx: &Context, sent: &Value, key: &str) -> Value {
    let inputs =
        json!({"action":"approve","proposalId":sent["proposalId"],"revision":sent["revision"]});
    let issue = post(
        lab,
        ctx,
        "/client/challenge",
        json!({"operation":"approve-creation.v1","route":"management","inputs":inputs}),
        None,
        200,
    )
    .await;
    post(
        lab,
        ctx,
        "/client/answer",
        signed_act::answer(&issue, key, "first", "approve"),
        None,
        200,
    )
    .await;
    let response = post(
        lab,
        ctx,
        "/operations/approve-creation.v1",
        inputs,
        signed_act::proof(&issue),
        200,
    )
    .await;
    assert_eq!(response["state"], "applied");
    issue
}
