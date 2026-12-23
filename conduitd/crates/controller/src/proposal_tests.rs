use super::*;
use crate::{
    Input, RecordFault,
    login_resource_tests::{context, start},
    step,
};

const NOW: &str = "2026-12-01T12:00:00Z";
const END: &str = "2026-12-08T12:00:00Z";
const TOOL: &str = "management.propose-creation.v1";
const API: &str = "github.com/shrav-k/conduit/v0";

fn pool(c: &Context) -> Value {
    json!({"action":"propose","documents":[{"apiVersion":API,"kind":"Pool",
        "metadata":{"name":"lab"},"from":c.qualified("pool")}]})
}

fn input(s: &State, actor: &Value, tool: &str, args: Value, now: &str, key: Option<&str>) -> Input {
    let n = s.allocated_ids.len();
    serde_json::from_value(json!({
        "kind":"invoke","key":key,
        "request":{"identity":{"kind":"object","id":actor},"tool":tool,"arguments":args},
        "evidence":{"time":now,
        "ids":(1..64).map(|i|format!("00000000-0000-4000-a013-{n:06}{i:06}")).collect::<Vec<_>>(),
        "revisions":(0..20).map(|i|format!("r{n}-{i}")).collect::<Vec<_>>(),
        "suffixes":["lab01","lab02","lab03","lab04"]}
    }))
    .unwrap()
}

fn send(s: &State, c: &Context, args: Value, now: &str, key: Option<&str>) -> Transition {
    let root = &access::management(s, "root", c).unwrap()["id"];
    let t = step(s, input(s, root, TOOL, args, now, key), c).unwrap();
    assert_eq!(t.state.objects, s.objects);
    assert_eq!(t.state.tombstones, s.tombstones);
    assert_eq!(t.state.machine_reports, s.machine_reports);
    assert!(t.external_intents.is_empty());
    assert!(
        t.records
            .iter()
            .all(|r| r["type"] != "object-change" && r["data"].get("placement").is_none())
    );
    t
}

fn reason(t: &Transition, expected: &str, rule: &str) {
    assert_eq!(
        t.reply["_meta"]["io.github.shrav-k.conduit/reason"], expected,
        "{}",
        t.reply
    );
    assert_eq!(
        t.reply["structuredContent"]["diagnostics"][0]["ruleId"], rule,
        "{}",
        t.reply
    );
    assert!(t.external_intents.is_empty());
}

fn receipt(t: &Transition) -> &Value {
    assert_eq!(t.reply["isError"], false, "{}", t.reply);
    &t.reply["structuredContent"]
}

fn identify(action: &str, t: &Transition) -> Value {
    let o = receipt(t);
    json!({"action":action,"proposalId":o["proposalId"],"revision":o["revision"]})
}

#[test]
fn reversible_draft_does_not_register_or_reserve_and_replays_after_reload() {
    let c = context();
    let s = start(&c);
    let sent = send(&s, &c, pool(&c), NOW, Some("request-1"));
    let r = receipt(&sent);
    assert_eq!(r["state"], "pending");
    assert_eq!(r["expiry"], END);
    let id = r["proposalId"].as_str().unwrap();
    let entry = &sent.state.pending_actions[id];
    assert_eq!(entry["action"]["id"], id);
    assert_eq!(entry["action"]["subject"][0]["name"], "management");
    assert_eq!(entry["submission"], pool(&c));
    assert_eq!(entry["defaults"].as_array().unwrap().len(), 1);
    assert_eq!(entry["members"][1]["target"], entry["members"][0]["id"]);
    assert_eq!(entry["defaults"][0], entry["members"][1]["id"]);
    assert!(
        sent.state
            .allocated_ids
            .iter()
            .all(|id| !id.starts_with("local-"))
    );
    assert!(
        sent.records
            .iter()
            .any(|r| r["type"] == "invocation-ended" && r["data"]["pendingAction"][0] == id)
    );
    let restored: State =
        serde_json::from_slice(&serde_json::to_vec(&sent.state).unwrap()).unwrap();
    let replay = send(&restored, &c, pool(&c), NOW, Some("request-1"));
    assert_eq!(receipt(&replay), r);
    assert_eq!(replay.state.pending_actions, restored.pending_actions);
    let duplicate = send(&restored, &c, pool(&c), NOW, None);
    assert_ne!(receipt(&duplicate)["proposalId"], id);
    assert_eq!(duplicate.state.pending_actions.len(), 2);
    let mut changed = pool(&c);
    changed["documents"][0]["metadata"]["name"] = json!("changed");
    let conflict = send(&restored, &c, changed, NOW, Some("request-1"));
    reason(&conflict, "conflict", "OPS-010");
    assert_eq!(conflict.state.pending_actions, restored.pending_actions);
}

#[test]
fn edit_and_withdraw_are_exclusive_and_failed_replacement_keeps_original() {
    let c = context();
    let first = send(&start(&c), &c, pool(&c), NOW, None);
    let mut edit = identify("edit", &first);
    edit["documents"] = pool(&c)["documents"].take();
    let mut invalid = edit.clone();
    invalid["documents"][0]["from"] = json!("absent");
    let failed = send(&first.state, &c, invalid, NOW, None);
    assert_eq!(failed.reply["isError"], true);
    assert_eq!(failed.state.pending_actions, first.state.pending_actions);
    let mut stale = edit.clone();
    stale["revision"] = json!("wrong");
    reason(
        &send(&first.state, &c, stale, NOW, None),
        "conflict",
        "PRP-007",
    );
    let withdraw = identify("withdraw", &first);
    let edited = send(&first.state, &c, edit.clone(), NOW, None);
    assert_ne!(
        receipt(&first)["proposalId"],
        receipt(&edited)["proposalId"]
    );
    let old = receipt(&first)["proposalId"].as_str().unwrap();
    assert_eq!(
        edited.state.pending_actions[old]["action"]["answer"]["value"],
        "void"
    );
    assert_eq!(edited.state.pending_actions.len(), 2);
    reason(
        &send(&edited.state, &c, withdraw.clone(), NOW, None),
        "conflict",
        "PRP-007",
    );
    let withdrawn = send(
        &first.state,
        &c,
        withdraw.clone(),
        "2026-12-08T11:59:59.999Z",
        Some("withdraw"),
    );
    assert_eq!(receipt(&withdrawn)["state"], "void");
    let repeat = send(&withdrawn.state, &c, withdraw, NOW, Some("withdraw"));
    assert_eq!(receipt(&repeat), receipt(&withdrawn));
    reason(
        &send(&withdrawn.state, &c, edit.clone(), NOW, None),
        "conflict",
        "PRP-007",
    );
    let expired = send(&first.state, &c, edit, END, None);
    reason(&expired, "conflict", "PRP-007");
    let answer = &expired.state.pending_actions[old]["action"]["answer"];
    assert_eq!(*answer, json!({"value":"expired","at":END}));
}

#[test]
fn recovery_records_each_overdue_creation_once_without_an_invocation() {
    let c = context();
    let first = send(&start(&c), &c, pool(&c), NOW, None);
    let second = send(&first.state, &c, pool(&c), NOW, None);
    let later = "2026-12-09T00:00:00Z";
    let recover = Input::Recover {
        evidence: Evidence {
            time: later.into(),
            ids: vec![],
            suffixes: vec![],
            revisions: vec![],
            state_bytes: None,
        },
    };
    let restored = step(&second.state, recover.clone(), &c).unwrap();
    assert_eq!(restored.records.len(), 2);
    assert_ne!(restored.records[0]["id"], restored.records[1]["id"]);
    for proposal in [&first, &second] {
        let id = receipt(proposal)["proposalId"].as_str().unwrap();
        let action = &restored.state.pending_actions[id]["action"];
        assert_eq!(action["answer"], json!({"value":"expired","at":END}));
        let record = restored
            .records
            .iter()
            .find(|r| r["data"]["answer"]["id"] == id)
            .unwrap();
        assert_eq!(record["type"], "pending-action-answered");
        assert_eq!(record["time"], later);
        assert_eq!(record["subject"], action["subject"][0]["id"]);
        assert_eq!(
            record["data"],
            json!({"answer":action,"pendingAction":[id]})
        );
        assert!(restored.state.records.contains(record));
    }
    assert!(restored.external_intents.is_empty());
    let repeated = step(&restored.state, recover, &c).unwrap();
    assert!(repeated.records.is_empty());
    assert_eq!(
        repeated.state.pending_actions,
        restored.state.pending_actions
    );
}

#[test]
fn check_own_fleet_and_original_proposer_and_route() {
    let c = context();
    let mut s = start(&c);
    let root = access::management(&s, "root", &c).unwrap()["id"].clone();
    for id in ["coordinator", "other"] {
        s.objects.push(
            json!({"id":id,"kind":"Agent","owner":"fleet","name":id,"state":"ready","config":{}}),
        );
    }
    for id in ["fleet", "outsiders"] {
        s.objects.push(json!({"id":id,"kind":"Fleet","type":c.qualified("fleet.v1"),"name":id,"state":"ready","config":{}}));
    }
    for (id, actor, target, local) in [
        ("a", "coordinator", "fleet", "home"),
        ("b", "other", "fleet", "home"),
        ("c", "coordinator", "outsiders", "away"),
        ("d", "coordinator", "fleet", "alternate"),
        ("e", "coordinator", "fleet", "review"),
    ] {
        s.objects.push(json!({"id":id,"kind":"Conduit","name":id,"local_name":local,"consumer":actor,"target":target,
            "state":"ready","open":true,"protocol":"mcp","operations":[c.qualified(if id=="e"{APPROVE}else{PROPOSE})]}));
    }
    let submit = |s: &State, actor: &str, local: &str, args: Value| {
        step(
            s,
            input(
                s,
                &json!(actor),
                &format!("{local}.{PROPOSE}"),
                args,
                NOW,
                None,
            ),
            &c,
        )
        .unwrap()
    };
    reason(
        &submit(&s, "coordinator", "away", pool(&c)),
        "refused",
        "ACC-033",
    );
    let sent = submit(&s, "coordinator", "home", pool(&c));
    let id = receipt(&sent)["proposalId"].as_str().unwrap();
    assert_eq!(
        sent.state.pending_actions[id]["action"]["subject"][0]["id"],
        "fleet"
    );
    let withdraw = identify("withdraw", &sent);
    for (actor, local) in [
        ("other", "home"),
        ("coordinator", "alternate"),
        (root.as_str().unwrap(), "management"),
    ] {
        let outsider = submit(&sent.state, actor, local, withdraw.clone());
        reason(&outsider, "refused", "PRP-002");
        assert_eq!(outsider.state.pending_actions, sent.state.pending_actions);
    }
    let denied = step(
        &sent.state,
        input(
            &sent.state,
            &json!("coordinator"),
            "review.approve-creation.v1",
            identify("approve", &sent),
            NOW,
            None,
        ),
        &c,
    )
    .unwrap();
    reason(&denied, "refused", "PRP-004");
}

#[test]
fn mixed_members_and_requested_opening_keep_their_own_local_ids() {
    let c = context();
    let s = start(&c);
    let mut a = pool(&c);
    let mut docs: Vec<Value> = serde_json::from_str(include_str!(
        "../../../../conformance/conventions/machines/placed-objects/placed-documents.json"
    ))
    .unwrap();
    let machine = &access::management(&s, "computer", &c).unwrap()["name"];
    docs[5]["owner"] = json!("lab");
    docs[5]["machine"] = machine.clone();
    a["manifest"] = json!({"apiVersion":API,"address":"example.org/lab"});
    a["documents"] = json!([
        docs[5],docs[0],docs[1],a["documents"][0],
        {"apiVersion":API,"kind":"Conduit","metadata":{"name":"measure"},"spec":{"protocol":"mcp","operations":[c.qualified("store-size.v1")]}},
        {"apiVersion":API,"kind":"Conduit","metadata":{"name":"meter"},"from":"measure","target":{"kind":"Resource","name":"store"},"consumer":{"kind":"Interface","name":"root"}}
    ]);
    a["openings"] = json!([{"document":5,"expires":END}]);
    let sent = send(&s, &c, a.clone(), NOW, None);
    let entry = &sent.state.pending_actions[receipt(&sent)["proposalId"].as_str().unwrap()];
    let grant = entry["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["name"] == "meter")
        .unwrap();
    assert_eq!(grant["open"], false);
    assert_eq!(
        entry["openings"],
        json!([{"local":grant["id"],"expires":END}])
    );
    assert!(
        entry["references"]
            .get(
                access::management(&s, "computer", &c).unwrap()["id"]
                    .as_str()
                    .unwrap()
            )
            .is_some()
    );
    let mut bad = a.clone();
    bad["openings"][0]["expires"] = json!(NOW);
    reason(&send(&s, &c, bad, NOW, None), "invalid", "ACC-061");
    for openings in [
        json!([{"document":4}]),
        json!([{"document":5},{"document":5,"expires":END}]),
    ] {
        a["openings"] = openings;
        reason(&send(&s, &c, a.clone(), NOW, None), "invalid", "PRP-003");
    }
}

#[test]
fn interface_needs_exact_terms_and_protected_inputs_are_never_stored() {
    let c = context();
    let s = start(&c);
    let mut a = json!({"action":"propose","documents":[
        {"apiVersion":API,"kind":"Interface","metadata":{"name":"draft"},"spec":{"type":c.qualified("interface.v1")}},
        {"apiVersion":API,"kind":"Interface","metadata":{"name":"viewer"},"from":"draft"}]});
    reason(&send(&s, &c, a.clone(), NOW, None), "invalid", "PRP-006");
    a["interfaces"] = json!([{"document":1,"lifetime":"fleet-scoped","steward":"root","invitation":{"purpose":"client","expiry":END}}]);
    reason(&send(&s, &c, a.clone(), NOW, None), "invalid", "PRP-006");
    a["interfaces"][0]["lifetime"] = json!("shared");
    let held = send(&s, &c, a.clone(), NOW, None);
    reason(&held, "unavailable", "PRP-006");
    assert!(held.state.pending_actions.is_empty());
    a["interfaces"][0]["invitation"]["code"] = json!("synthetic-only");
    let invalid = send(&s, &c, a, NOW, None);
    reason(&invalid, "invalid", "OPS-033");
    let private = json!({"action":"propose","documents":[
        {"apiVersion":API,"kind":"Resource","metadata":{"name":"sample-t"},"spec":{"type":c.qualified("value.v1"),"config":{"value":"synthetic-only"}}},
        {"apiVersion":API,"kind":"Resource","metadata":{"name":"sample"},"owner":"core","from":"sample-t"}
    ]});
    let held = send(&s, &c, private, NOW, None);
    reason(&held, "unavailable", "PRP-003");
    for t in [invalid, held] {
        assert!(t.state.pending_actions.is_empty());
        assert!(
            !serde_json::to_string(&t)
                .unwrap()
                .contains("synthetic-only")
        );
    }
}

#[test]
fn approval_contract_and_private_denials_are_disjoint() {
    let c = context();
    let sent = send(&start(&c), &c, pool(&c), NOW, None);
    let s = &sent.state;
    let root = &access::management(s, "root", &c).unwrap()["id"];
    let review = identify("review", &sent);
    let mut missing = review.clone();
    missing["proposalId"] = json!("not-present");
    let mut replies = Vec::new();
    for args in [review, missing] {
        let denied = step(
            s,
            input(s, root, "management.approve-creation.v1", args, NOW, None),
            &c,
        )
        .unwrap();
        reason(&denied, "refused", "PRP-004");
        assert_eq!(denied.state.pending_actions, s.pending_actions);
        replies.push(denied.reply);
    }
    assert_eq!(replies[0], replies[1]);
    let id = receipt(&sent)["proposalId"].clone();
    let bare = step(
        s,
        input(
            s,
            root,
            "management.answer.v1",
            json!({"action":id,"answer":"dismissed"}),
            NOW,
            None,
        ),
        &c,
    )
    .unwrap();
    reason(&bare, "refused", "PND-009");
    let scope = &c.core_environment.scopes["core"];
    let contract = &scope.contracts[APPROVE]["spec"];
    let valid = |args: &Value| {
        c.core_environment
            .valid("core", &contract["inputSchema"], args, &c.core_package)
            .unwrap()
    };
    for action in ["review", "approve", "reject"] {
        let mut args = identify(action, &sent);
        assert_eq!(valid(&args), action != "reject");
        args["reason"] = json!("not needed");
        assert_eq!(valid(&args), action == "reject");
        args["reason"] = json!(" \t\n\u{2003}");
        assert!(!valid(&args));
        args["kind"] = json!("Pool");
        args["reason"] = json!("not needed");
        assert!(!valid(&args));
    }
}

#[test]
fn record_fault_drops_a_proposed_edit() {
    let c = context();
    let first = send(&start(&c), &c, pool(&c), NOW, None);
    let mut edit = identify("edit", &first);
    edit["documents"] = pool(&c)["documents"].take();
    let s = &first.state;
    let root = &access::management(s, "root", &c).unwrap()["id"];
    let input = input(s, root, TOOL, edit, NOW, None);
    let trial = step(s, input.clone(), &c).unwrap();
    assert_eq!(trial.state.pending_actions.len(), 2);
    let failed = RecordFault::from_trial(input, &trial, false)
        .unwrap()
        .step(s.clone(), &c)
        .unwrap();
    reason(&failed, "unavailable", "REC-007");
    assert_eq!(failed.state.pending_actions, s.pending_actions);
    assert_eq!(failed.state.objects, s.objects);
}
