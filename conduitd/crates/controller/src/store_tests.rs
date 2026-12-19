//! FST-008 through the normal registration, publication and request boundaries.
use super::*;
use crate::login_resource_tests::{context, start, subject};
const API: &str = "github.com/shrav-k/conduit/v0";
const METER: &str = "meter.store-size.v1";
const INSPECT: &str = "core.inspect.v1";
const AT: u64 = 1 << 30;

fn read(
    s: &State,
    c: &Context,
    actor: &Value,
    tool: &str,
    args: Value,
    key: Option<&str>,
    bytes: Option<u64>,
) -> Result<Transition> {
    let n = s.allocated_ids.len();
    let input = json!({"kind":"invoke","key":key,"request":{"identity":{"kind":"object","id":actor},"tool":tool,"arguments":args},
        "evidence":{"time":"2026-12-01T12:00:00Z","stateBytes":bytes,
        "ids":(1..100).map(|j|format!("00000000-0000-4000-a013-{n:06}{j:06}")).collect::<Vec<_>>(),
        "revisions":(0..20).map(|j|format!("r{n}-{j}")).collect::<Vec<_>>(),"suffixes":["zz001","zz002","zz003","zz004"]}});
    step(s, serde_json::from_value(input).unwrap(), c)
}
fn call(s: &State, c: &Context, tool: &str, args: Value) -> Transition {
    read(s, c, &s.objects[4]["id"], tool, args, None, None).unwrap()
}
fn ok(t: Transition) -> State {
    assert_eq!(t.reply["isError"], false, "{}", t.reply);
    assert!(t.external_intents.is_empty());
    t.state
}
fn register(s: &State, c: &Context, docs: Value) -> Transition {
    call(
        s,
        c,
        "management.register.v1",
        json!({"manifest":{"apiVersion":API,"address":"example.org/meter"},"documents":docs}),
    )
}
fn grant(c: &Context, consumer: Value, target: &str) -> Value {
    json!([{"apiVersion":API,"kind":"Conduit","metadata":{"name":"measure"},"spec":{"protocol":"mcp","operations":[c.qualified("store-size.v1")]}},
        {"apiVersion":API,"kind":"Conduit","metadata":{"name":"meter"},"from":"measure","target":{"kind":"Resource","name":target},"consumer":consumer}])
}
fn root() -> Value {
    json!({"kind":"Interface","name":"root"})
}
fn args() -> Value {
    json!({"object":{"kind":"Resource","name":"store"}})
}
fn denied(s: &State, t: Transition, reason: &str, rule: &str) {
    assert_eq!(t.state.objects, s.objects);
    assert!(t.external_intents.is_empty());
    assert_eq!(
        t.reply["_meta"]["io.github.shrav-k.conduit/reason"], reason,
        "{}",
        t.reply
    );
    assert_eq!(
        t.reply["structuredContent"]["diagnostics"][0]["ruleId"], rule,
        "{}",
        t.reply
    );
    assert!(!t.reply.to_string().contains("stateBytes"));
    assert!(
        t.records
            .iter()
            .all(|r| r["type"] != "invocation-dispatched")
    );
}
fn open(s: &State, c: &Context) -> State {
    let opened = ok(call(s, c, "access.open.v1", json!({"conduit":"meter"})));
    assert_eq!(access::tool_list_changes(s, &opened, c).unwrap().len(), 1);
    opened
}

#[test]
fn status_threshold_replay_and_identity() {
    let c = context();
    let s = start(&c);
    let s = open(&ok(register(&s, &c, grant(&c, root(), "store"))), &c);
    let root = &s.objects[4]["id"];
    for (tool, args) in [(INSPECT, args()), (METER, json!({}))] {
        let sample =
            |s: &State, key: Option<&str>, b| read(s, &c, root, tool, args.clone(), key, b);
        assert!(sample(&s, None, None).err().unwrap().contains("FST-008"));
        let mut state = s.clone();
        for n in AT - 1..=AT + 1 {
            let t = sample(&state, Some(&n.to_string()), Some(n)).unwrap();
            let mut expected = json!({"stateBytes":n,"warningAtBytes":AT,"warning":n>=AT});
            if n >= AT {
                expected["message"] = json!(
                    "Stored state reached the review threshold. Check growth and available disk space. Work continues (D-36)."
                )
            }
            let out = &t.reply["structuredContent"];
            assert_eq!(
                if tool == METER {
                    out
                } else {
                    &out["status"]["store"]
                },
                &expected,
                "{}",
                t.reply
            );
            assert!(t.request_replies.iter().any(|r| r.reply == t.reply));
            assert!(
                t.decisions
                    .iter()
                    .any(|d| d.promises.iter().any(|p| p == "FST-008"))
            );
            assert!(!json!(t.records).to_string().contains("stateBytes"));
            let repeat = sample(&t.state, Some(&n.to_string()), Some(1)).unwrap();
            assert_eq!(repeat.reply["structuredContent"], *out);
            assert_eq!(
                repeat.reply["structuredContent"],
                t.request_replies[0].reply["structuredContent"]
            );
            assert!(repeat.decisions.iter().any(|d| d.action == "answer-repeat"));
            state = ok(t);
        }
        for duplicate in [true, false] {
            let mut forged = state.clone();
            if duplicate {
                forged.objects.push(forged.objects[9].clone())
            } else {
                forged.objects[9]["first_start"] = json!(false)
            }
            if tool == INSPECT {
                // OPS-023 checks conflicts before an unavailable target.
                let mut stale = args.clone();
                stale["expectedId"] = root.clone();
                denied(
                    &forged,
                    call(&forged, &c, INSPECT, stale),
                    "conflict",
                    "LIF-048",
                );
            }
            denied(
                &forged,
                sample(&forged, Some(&AT.to_string()), Some(0)).unwrap(),
                "unavailable",
                "FST-001",
            );
        }
    }
    let closed = ok(call(&s, &c, "access.close.v1", json!({"conduit":"meter"})));
    assert_eq!(access::tool_list_changes(&s, &closed, &c).unwrap().len(), 1);
    assert!(!records::handles("example.org/foreign#store-size.v1", &c));
}

#[test]
fn project_type_cannot_substitute_for_the_store() {
    let c = context();
    let s = start(&c);
    let mut docs = json!([
        {"apiVersion":API,"kind":"Type","metadata":{"name":"store.v1"},"spec":{"family":"Resource","machine":"none","protocols":{"mcp":{}},"offers":[c.qualified("store-status.v1")],"requires":[c.qualified("store-size.v1")],"schema":{"type":"object"}}},
        {"apiVersion":API,"kind":"Resource","metadata":{"name":"copy-t"},"spec":{"type":"#store.v1","config":{}}},
        {"apiVersion":API,"kind":"Resource","metadata":{"name":"copy"},"from":"copy-t","owner":"core"}]);
    docs.as_array_mut()
        .unwrap()
        .extend(grant(&c, root(), "copy").as_array().unwrap().clone());
    let s = ok(register(&s, &c, docs));
    let s = ok(call(
        &s,
        &c,
        "core.set-up.v1",
        json!({"object":{"kind":"Resource","name":"copy"}}),
    ));
    let s = open(&s, &c);
    denied(
        &s,
        read(
            &s,
            &c,
            &s.objects[4]["id"],
            METER,
            json!({}),
            None,
            Some(444),
        )
        .unwrap(),
        "unavailable",
        "FST-001",
    );
    let t = call(
        &s,
        &c,
        INSPECT,
        json!({"object":{"kind":"Resource","name":"copy"}}),
    );
    assert!(
        t.reply["structuredContent"]["status"]
            .get("store")
            .is_none()
    );
    ok(t);
}

#[test]
fn only_the_agent_has_the_read() {
    let c = context();
    let s = start(&c);
    let s = ok(register(
        &s,
        &c,
        json!([
            {"apiVersion":API,"kind":"Type","metadata":{"name":"worker.v1"},"spec":{"family":"Agent","machine":{"kinds":["computer"],"platforms":["darwin/arm64","linux/amd64","linux/arm64"]},"schema":{"type":"object"},"offers":[],"requires":[]}},
            {"apiVersion":API,"kind":"Agent","metadata":{"name":"worker-t"},"spec":{"type":"#worker.v1","config":{}}},
            {"apiVersion":API,"kind":"Fleet","metadata":{"name":"workers"},"from":c.qualified("fleet")},
            {"apiVersion":API,"kind":"Agent","metadata":{"name":"worker"},"from":"worker-t","owner":"workers","machine":"local"}
        ]),
    ));
    let agent = json!({"kind":"Agent","name":"worker"});
    // Inspect is a valid MCP operation the store does not offer. A secret
    // read is invalid over MCP even before checking the target.
    for (op, literal, supplied) in [
        ("inspect.v1", "CON-021", "CON-021"),
        ("get-secret.v1", "CON-017", "TPL-123"),
    ] {
        let mut bad = grant(&c, agent.clone(), "store");
        bad[0]["spec"]["operations"] = json!([c.qualified(op)]);
        denied(&s, register(&s, &c, bad.clone()), "invalid", literal);
        bad[0]["spec"].as_object_mut().unwrap().remove("operations");
        bad[0]["spec"]["inputs"] = json!({"ops":{"schema":{"type":"array","items":{"type":"string"}},"to":["/operations"]}});
        bad[1]["arguments"] = json!({"ops":[c.qualified(op)]});
        denied(&s, register(&s, &c, bad), "invalid", supplied);
    }
    denied(
        &s,
        register(&s, &c, grant(&c, agent.clone(), "access")),
        "invalid",
        "CON-021",
    );
    let s = open(&ok(register(&s, &c, grant(&c, agent, "store"))), &c);
    let worker = &subject(&s, "Agent", "worker")["id"];
    assert_eq!(
        s.objects
            .iter()
            .filter(|o| access::id(&o["consumer"]) == worker && access::open(o))
            .count(),
        1
    );
    let t = read(&s, &c, worker, METER, json!({}), None, Some(123)).unwrap();
    assert_eq!(
        t.reply["structuredContent"],
        json!({"stateBytes":123,"warningAtBytes":AT,"warning":false}),
        "{}",
        t.reply
    );
    for (id, tool) in [(worker, INSPECT), (&s.objects[4]["id"], METER)] {
        let t = read(&s, &c, id, tool, json!({"extra":true}), None, None).unwrap();
        assert_eq!(
            t.reply["error"]["data"]["diagnostics"][0]["ruleId"], "ACC-001",
            "{}",
            t.reply
        );
    }
    let t = read(
        &s,
        &c,
        &s.objects[4]["id"],
        INSPECT,
        args(),
        None,
        Some(345),
    )
    .unwrap();
    assert_eq!(
        t.reply["structuredContent"]["status"]["store"]["stateBytes"],
        345
    );
}

#[test]
fn protected_store_obeys_pool_scope_and_kind() {
    let c = context();
    let s = start(&c);
    let pool = json!({"apiVersion":API,"kind":"Pool","metadata":{"name":"store"},"from":c.qualified("pool")});
    let other = json!({"apiVersion":API,"kind":"Resource","metadata":{"name":"alias"},"from":c.qualified("store"),"owner":"core"});
    let docs = json!([pool, other]);
    let t = register(&s, &c, docs.clone());
    let diagnostic = &t.reply["structuredContent"]["diagnostics"][0];
    assert!(diagnostic.to_string().contains(&c.qualified("store")));
    assert!(diagnostic.to_string().contains("/documents/1/from"));
    denied(&s, t, "invalid", "FST-006");
    let mut limited = s.clone();
    limited.objects[7]["open"] = json!(false);
    denied(&limited, register(&limited, &c, docs), "refused", "ACC-033");
    denied(
        &s,
        call(&s, &c, "management.inspect.v1", args()),
        "refused",
        "ACC-033",
    );
    limited.objects[7]["open"] = json!(true);
    limited.objects[7]["operations"] = json!([c.qualified("list.v1")]);
    for tool in ["management.list.v1", "core.list.v1"] {
        let list = call(&limited, &c, tool, json!({}));
        assert!(
            list.reply["structuredContent"]["objects"]
                .as_array()
                .unwrap()
                .iter()
                .all(|o| o["id"] != s.objects[9]["id"])
        );
    }
    let template = json!({"apiVersion":API,"kind":"Resource","metadata":{"name":"store"},"spec":{"type":c.qualified("management.v1"),"config":{}}});
    denied(
        &s,
        register(&s, &c, json!([template])),
        "conflict",
        "OBJ-002",
    );
    let mut named = template;
    named["metadata"]["name"] = json!("ordinary");
    let object = json!({"apiVersion":API,"kind":"Resource","metadata":{"name":"store"},"from":"ordinary","owner":"core"});
    denied(
        &s,
        register(&s, &c, json!([named, object])),
        "conflict",
        "OBJ-002",
    );
    let s = ok(register(&s, &c, json!([pool])));
    assert_eq!(subject(&s, "Resource", "store")["id"], s.objects[9]["id"]);
    denied(
        &s,
        call(&s, &c, "store.inspect.v1", args()),
        "refused",
        "ACC-033",
    );
    denied(
        &s,
        call(
            &s,
            &c,
            "management.retire.v1",
            json!({"object":{"kind":"Pool","name":"core"}}),
        ),
        "refused",
        "LIF-034",
    );
}

#[test]
fn expected_id_checks_resolved_subjects_before_dispatch() {
    let c = context();
    let pool = json!({"apiVersion":API,"kind":"Pool","metadata":{"name":"lab"},"from":c.qualified("pool")});
    let mut docs = grant(&c, root(), "store");
    docs.as_array_mut().unwrap().push(pool);
    let s = ok(register(&start(&c), &c, docs));
    let lab = subject(&s, "Pool", "lab");
    let meter = subject(&s, "Conduit", "meter");
    let opened = open(&s, &c);
    let template = subject(&s, "Conduit", "measure");
    let stale = &s.objects[4]["id"];
    let object = json!({"object":{"kind":"Pool","name":"lab"}});
    let conduit = json!({"conduit":"meter"});
    let unregister =
        json!({"object":{"kind":"Conduit","name":"measure"},"revision":template["revision"]});
    for (state, tool, input, target) in [
        (&s, "management.set-up.v1", &object, lab),
        (&s, "management.retire.v1", &object, lab),
        (&s, "management.inspect.v1", &object, lab),
        (&s, "management.unregister.v1", &unregister, template),
        (&s, "access.open.v1", &conduit, meter),
        (&opened, "access.close.v1", &conduit, meter),
    ] {
        let pinned = |id: &Value| {
            let mut args = input.clone();
            args["expectedId"] = id.clone();
            call(state, &c, tool, args)
        };
        let t = pinned(stale);
        let diagnostic = &t.reply["structuredContent"]["diagnostics"][0];
        assert_eq!(
            diagnostic["properties"],
            json!({"expectedId":stale,"actualId":target["id"]}),
            "{tool}: {}",
            t.reply
        );
        assert!(
            t.decisions
                .iter()
                .any(|d| d.action == "end-with-reason"
                    && d.promises.iter().any(|id| id == "LIF-048"))
        );
        assert_eq!(t.state.invocations, state.invocations);
        assert_eq!(t.state.tombstones, state.tombstones);
        denied(state, t, "conflict", "LIF-048");
        let ordinary = call(state, &c, tool, input.clone());
        let matched = pinned(&target["id"]);
        assert_eq!(
            ordinary.reply["isError"], false,
            "{tool}: {}",
            ordinary.reply
        );
        assert_eq!(matched.reply, ordinary.reply, "{tool}");
        assert_eq!(matched.state.objects, ordinary.state.objects);
    }
    let mut wrong = unregister.clone();
    wrong.as_object_mut().unwrap().remove("revision");
    wrong["expectedId"] = stale.clone();
    denied(
        &s,
        call(&s, &c, "management.set-up.v1", wrong),
        "invalid",
        "LIF-032",
    );
    let mut unauthorized = args();
    unauthorized["expectedId"] = lab["id"].clone();
    let refusal = call(&s, &c, "management.inspect.v1", unauthorized);
    assert!(
        !refusal
            .reply
            .to_string()
            .contains(s.objects[9]["id"].as_str().unwrap())
    );
    assert!(!refusal.reply.to_string().contains("actualId"));
    denied(&s, refusal, "refused", "ACC-033");
}

#[test]
fn expected_id_rejects_the_previous_holder_of_a_name() {
    let c = context();
    let docs = grant(&c, root(), "store");
    let s = ok(register(&start(&c), &c, docs.clone()));
    let old = &subject(&s, "Conduit", "meter")["id"];
    let closed = ok(call(
        &open(&s, &c),
        &c,
        "access.close.v1",
        json!({"conduit":"meter"}),
    ));
    assert_eq!(closed.tombstones.len(), 1);
    let id = closed.tombstones.keys().next().unwrap();
    let lifted = ok(call(&closed, &c, "access.lift.v1", json!({"id":id})));
    let again = ok(register(&lifted, &c, json!([docs[1]])));
    let new = &subject(&again, "Conduit", "meter")["id"];
    assert_ne!(old, new);
    let conflict = call(
        &again,
        &c,
        "access.open.v1",
        json!({"conduit":"meter","expectedId":old}),
    );
    assert_eq!(
        conflict.reply["structuredContent"]["diagnostics"][0]["properties"],
        json!({"expectedId":old,"actualId":new})
    );
    denied(&again, conflict, "conflict", "LIF-048");
}
