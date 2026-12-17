use super::*;
use crate::login_resource_tests::{complete, context, invoke, project, run_case, subject};

const CASE: &str =
    include_str!("../tests/fixtures/cases/conventions/requests/turn-exclusion-refused/case.yaml");
const META: &str = "io.github.shrav-k.conduit/";
const PROJECT: &str = "example.org/conformance/turn-exclusion";

fn exclusion_project() -> packages::Project {
    project(
        include_str!(
            "../tests/fixtures/cases/conventions/requests/turn-exclusion-refused/conduit.json"
        ),
        include_str!(
            "../tests/fixtures/cases/conventions/requests/turn-exclusion-refused/documents.json"
        ),
    )
}

struct Fixture {
    state: State,
    c: Context,
    serial: u32,
}
impl Fixture {
    fn new(mut p: packages::Project) -> Self {
        let guardian = crate::guard_tests::guarded();
        p.manifest.as_mut().unwrap()["implementations"]["resource"] =
            guardian.manifest.unwrap()["implementations"]["resource"].clone();
        for doc in &mut p.documents {
            let is_agent = doc["metadata"]["name"] == "copy-agent.v1";
            let Some(spec) = doc.get_mut("spec") else {
                continue;
            };
            if is_agent {
                spec["schema"]["properties"]["login"] =
                    json!({"$ref":"github.com/shrav-k/conduit/core#resource-reference.v1"});
                spec["schema"]["required"] = json!(["copy", "login"]);
                spec["login"] = json!({"place":"/login"});
                spec["guard"] = json!({"loginTypes":["#login-holder.v1"]});
            } else if spec["type"] == "#copy-agent.v1" {
                spec["config"]["login"] = json!("login");
            }
        }
        p.documents
            .extend(guardian.documents.into_iter().filter(|d| {
                matches!(
                    d["metadata"]["name"].as_str(),
                    Some(
                        "login-pool"
                            | "logins"
                            | "login-holder.v1"
                            | "login-holder"
                            | "login"
                            | "set-guard.v1"
                    )
                )
            }));
        let (mut state, c, _) = run_case(CASE, p, 27);
        crate::login_resource_tests::included(&mut state, "2026-11-21T13:00:00Z");
        Self {
            state,
            c,
            serial: 500,
        }
    }
    fn id(&self, kind: &str, name: &str) -> Value {
        subject(&self.state, kind, name)["id"].clone()
    }
    fn next(&mut self) -> u32 {
        self.serial += 1;
        self.serial
    }
    fn evidence(&mut self) -> Evidence {
        let n = self.next();
        Evidence {
            state_bytes: None,
            time: "2026-11-25T10:00:10Z".into(),
            ids: (1..65)
                .map(|i| format!("00000000-0000-4000-b422-{n:06}{i:06}"))
                .collect(),
            revisions: (0..32).map(|i| format!("exclusion-{n}-{i}")).collect(),
            suffixes: (0..16).map(|i| format!("{n:03}{i:02}")).collect(),
        }
    }
    fn send(
        &mut self,
        actor: &Value,
        tool: &str,
        arguments: Value,
        key: Option<&str>,
    ) -> Transition {
        if key.is_some() {
            crate::login_resource_tests::included(&mut self.state, "2026-11-25T10:00:00Z");
        }
        let t = if let Some(key) = key {
            let evidence = self.evidence();
            step(&self.state, Input::Invoke {
                evidence, key: Some(key.into()), archive: None,
                request: serde_json::from_value(json!({"identity":{"kind":"object","id":actor},"tool":tool,"arguments":arguments})).unwrap(),
            }, &self.c).unwrap()
        } else {
            let n = self.next();
            crate::login_resource_tests::included(&mut self.state, "2026-11-21T13:00:00Z");
            invoke(&self.state, &self.c, n, actor, tool, arguments)
        };
        self.state = t.state.clone();
        t
    }
    fn root(&mut self, tool: &str) -> Transition {
        let root = self.id("Interface", "root");
        self.send(&root, tool, json!({}), None)
    }
    fn answer(&mut self, id: &Value, result: Value) -> Transition {
        let attempt = self
            .state
            .invocations
            .iter()
            .find(|v| v["id"] == *id)
            .unwrap()["attempt"]
            .as_u64()
            .unwrap();
        let t = if attempt == 1 {
            let n = self.next();
            complete(&self.state, &self.c, n, id, result)
        } else {
            let evidence = self.evidence();
            step(
                &self.state,
                Input::Complete {
                    evidence,
                    invocation: id.as_str().unwrap().into(),
                    attempt,
                    completion: requests::Completion::Result { result },
                },
                &self.c,
            )
            .unwrap()
        };
        self.state = t.state.clone();
        t
    }
    fn dispatched(&mut self, t: Transition) -> Value {
        assert_eq!(t.reply["pending"], true, "{}", t.reply);
        assert_eq!(t.external_intents.len(), 1);
        assert_eq!(t.external_intents[0]["call"]["method"], "server/discover");
        let id = t.reply["invocation"].clone();
        let t = self.answer(
            &id,
            json!({"capabilities":{"extensions":{
                "io.github.shrav-k.conduit/implementation-interface":{"revision":"v0"}
            }}}),
        );
        assert_eq!(t.reply["pending"], true);
        assert_eq!(t.external_intents.len(), 1);
        assert_eq!(t.external_intents[0]["call"]["method"], "tools/call");
        id
    }
    fn start(&mut self, tool: &str) -> Value {
        let t = self.root(tool);
        self.dispatched(t)
    }
    fn end(&mut self, id: &Value, outcome: &str) {
        let t = self.answer(
            id,
            json!({"isError":outcome != "succeeded","_meta":{format!("{META}outcome"):outcome}}),
        );
        assert_eq!(t.reply["_meta"][format!("{META}outcome")], outcome);
        assert!(t.external_intents.is_empty());
    }
    fn held(&self, t: &Transition, before: &[Value], held: &str, running: Value) -> String {
        assert!(
            t.external_intents.is_empty(),
            "PND-018 dispatched a held request: {}",
            t.reply
        );
        assert_eq!(t.state.invocations, before);
        assert_eq!(t.reply["isError"], true);
        assert_eq!(t.reply["_meta"][format!("{META}reason")], "unavailable");
        assert!(t.reply["_meta"].get(format!("{META}outcome")).is_none());
        assert!(
            t.reply["_meta"]
                .get(format!("{META}pendingAction"))
                .is_none()
        );
        let ds = t.reply["structuredContent"]["diagnostics"]
            .as_array()
            .unwrap();
        assert_eq!(ds.len(), 1);
        assert_eq!(ds[0]["ruleId"], "PND-018");
        assert_eq!(ds[0]["level"], "error");
        let exclusion = &ds[0]["properties"]["exclusion"];
        assert_eq!(exclusion, &json!({"held":held,"running":running}));
        assert_eq!(
            self.c
                .core_environment
                .first_core_failure(&self.c.core_package, "turn-exclusion.v1", exclusion)
                .unwrap(),
            None
        );
        assert!(t.records.iter().any(|r| r["type"] == "request-ended"
            && r["data"]["ruleId"] == "PND-018"
            && r["data"]["reason"] == "unavailable"));
        assert!(t.records.iter().any(|r| r["type"] == "access-decision"));
        ds[0]["message"]["text"].as_str().unwrap().into()
    }
    fn running(&self, id: &Value, operation: &str, kind: &str, name: &str) -> Value {
        json!({"invocation":id,"operation":format!("{PROJECT}#{operation}"),"target":{"kind":kind,"name":name,"id":self.id(kind,name)}})
    }
}

#[test]
fn works_on_reads_the_agent_its_conduits_and_its_references() {
    let mut f = Fixture::new(exclusion_project());
    let a = subject(&f.state, "Agent", "a").clone();
    let b = subject(&f.state, "Agent", "b").clone();
    let c = subject(&f.state, "Agent", "c").clone();
    let copy = subject(&f.state, "Resource", "copy").clone();
    let other = subject(&f.state, "Resource", "other").clone();
    let root = subject(&f.state, "Interface", "root").clone();
    for (agent, target, expected) in [
        (&a, &copy, true),
        (&a, &a, true),
        (&a, &other, false),
        (&b, &other, true),
        (&b, &b, true),
        (&b, &copy, false),
        (&c, &copy, true),
        (&c, &c, true),
        (&root, &root, false),
        (&root, &copy, false),
        (&copy, &copy, false),
    ] {
        assert_eq!(
            crate::exclusion::works_on(&f.state, agent, target, &f.c).unwrap(),
            expected
        );
    }
    let closed = f.send(
        &root["id"],
        "access.close.v1",
        json!({"conduit":"c-peeks"}),
        None,
    );
    assert_eq!(closed.reply["isError"], false);
    assert!(!crate::exclusion::works_on(&f.state, &c, &copy, &f.c).unwrap());
    // A configuration reference survives the end of a separate access relationship.
    let mut p = exclusion_project();
    for d in &mut p.documents {
        if d["metadata"]["name"] == "c-template" {
            d["spec"]["config"]["copy"] = json!("copy");
        }
    }
    let mut configured = Fixture::new(p);
    let root_id = configured.id("Interface", "root");
    let closed = configured.send(
        &root_id,
        "access.close.v1",
        json!({"conduit":"c-peeks"}),
        None,
    );
    assert_eq!(closed.reply["isError"], false);
    assert!(
        crate::exclusion::works_on(
            &configured.state,
            subject(&configured.state, "Agent", "c"),
            subject(&configured.state, "Resource", "copy"),
            &configured.c,
        )
        .unwrap()
    );
    let mut expected = BTreeSet::from([
        copy["id"].as_str().unwrap().to_owned(),
        f.id("Resource", "login").as_str().unwrap().to_owned(),
    ]);
    for k in ["machine", "runtime"] {
        if let Some(id) = access::id(&a[k]).as_str() {
            expected.insert(id.into());
        }
    }
    assert_eq!(
        registration::object_references(&a, &f.state.objects, &f.c).unwrap(),
        expected
    );
    let machine = access::object_by_id(&f.state, &a["machine"]).unwrap();
    assert!(!crate::exclusion::works_on(&f.state, &a, machine, &f.c).unwrap());
    let mut with_runtime = a.clone();
    with_runtime["runtime"] = json!({"kind":"Resource","id":other["id"]});
    expected.insert(other["id"].as_str().unwrap().into());
    assert_eq!(
        registration::object_references(&with_runtime, &f.state.objects, &f.c).unwrap(),
        expected
    );
    assert!(!crate::exclusion::works_on(&f.state, &with_runtime, &other, &f.c).unwrap());
    let mut p = exclusion_project();
    for d in &mut p.documents {
        if d["metadata"]["name"] == "copy-agent.v1" {
            d["spec"]["schema"]["properties"]["note"] = json!({"type":"object"});
        }
        if d["metadata"]["name"] == "a-template" {
            d["spec"]["config"] = json!({"copy":null,"note":{"kind":"Resource","id":copy["id"]}});
        }
    }
    let f = Fixture::new(p);
    assert!(
        !crate::exclusion::works_on(
            &f.state,
            subject(&f.state, "Agent", "a"),
            subject(&f.state, "Resource", "copy"),
            &f.c
        )
        .unwrap()
    );
}

#[test]
fn excluding_operation_held_while_a_turn_runs() {
    let mut f = Fixture::new(exclusion_project());
    let a = f.start("call-a.turn.v1");
    let before = f.state.invocations.clone();
    let t = f.root("seal-copy.seal.v1");
    let text = f.held(
        &t,
        &before,
        "operation",
        json!([f.running(&a, "turn.v1", "Agent", "a")]),
    );
    for word in [
        "seal.v1",
        "Resource copy",
        "turn.v1",
        "Agent a",
        "not dispatched",
        "queued",
        "stops no turn",
        "again",
        "afresh",
        a.as_str().unwrap(),
        "1 turn is in progress on an Agent that works on this object",
        "Wait for that turn to end",
        "Each holding invocation ends at the latest when the time DL10 allows a call has passed",
    ] {
        assert!(text.contains(word), "missing {word}: {text}");
    }
    let peek = f.start("seal-copy.peek.v1");
    f.end(&peek, "succeeded");
    let _b = f.start("call-b.turn.v1");
    f.end(&a, "succeeded");
    f.start("seal-copy.seal.v1");
}

#[test]
fn turn_held_while_an_excluding_operation_runs() {
    let mut f = Fixture::new(exclusion_project());
    let seal = f.start("seal-copy.seal.v1");
    for tool in ["call-a.turn.v1", "call-c.turn.v1", "call-a.turn.v1"] {
        let before = f.state.invocations.clone();
        let t = f.root(tool);
        let text = f.held(
            &t,
            &before,
            "turn",
            json!([f.running(&seal, "seal.v1", "Resource", "copy")]),
        );
        for word in [
            "not dispatched",
            "started no model work",
            "queued",
            "again",
            "Once that invocation ends",
            "DL10",
        ] {
            assert!(text.contains(word), "{text}");
        }
    }
    f.start("call-b.turn.v1");
    let seal2 = f.start("seal-copy.seal.v1");
    let before = f.state.invocations.clone();
    let t = f.root("call-a.turn.v1");
    f.held(
        &t,
        &before,
        "turn",
        json!([
            f.running(&seal, "seal.v1", "Resource", "copy"),
            f.running(&seal2, "seal.v1", "Resource", "copy")
        ]),
    );
    f.end(&seal, "succeeded");
    f.end(&seal2, "succeeded");
    let root = f.id("Interface", "root");
    let t = f.send(&root, "call-a.turn.v1", json!({}), Some("repeat-turn"));
    let a = f.dispatched(t);
    f.end(&a, "failed");
    let seal = f.start("seal-copy.seal.v1");
    let before = f.state.invocations.clone();
    let t = f.send(&root, "call-a.turn.v1", json!({}), Some("repeat-turn"));
    f.held(
        &t,
        &before,
        "turn",
        json!([f.running(&seal, "seal.v1", "Resource", "copy")]),
    );
    assert_eq!(
        f.state.invocations.iter().find(|v| v["id"] == a).unwrap()["state"],
        "failed"
    );
    f.end(&seal, "succeeded");
    let t = f.send(&root, "call-a.turn.v1", json!({}), Some("repeat-turn"));
    assert_eq!(t.reply["attempt"], 2);
    assert_eq!(f.dispatched(t), a);
}

fn observer_project() -> packages::Project {
    let mut p = exclusion_project();
    let api = context().builtin.unwrap().manifest.unwrap()["apiVersion"].clone();
    for d in &mut p.documents {
        if d["metadata"]["name"] == "b-template" {
            d["spec"]["config"]["copy"] = json!("copy");
        }
    }
    p.documents.extend([
        json!({"apiVersion":api,"kind":"Interface","metadata":{"name":"observer-template"},"spec":{"type":"github.com/shrav-k/conduit/core#interface.v1"}}),
        json!({"apiVersion":api,"kind":"Interface","metadata":{"name":"observer"},"from":"observer-template"}),
        json!({"apiVersion":api,"kind":"Conduit","metadata":{"name":"observer-seal"},"from":"copy-access","consumer":{"kind":"Interface","name":"observer"},"target":{"kind":"Resource","name":"copy"}}),
        json!({"apiVersion":api,"kind":"Conduit","metadata":{"name":"observer-turn"},"from":"turns","consumer":{"kind":"Interface","name":"observer"},"target":{"kind":"Agent","name":"b"}}),
    ]);
    p
}

#[test]
fn exclusion_names_only_what_the_caller_may_inspect() {
    let mut f = Fixture::new(observer_project());
    let root = f.id("Interface", "root");
    let t = f.send(
        &root,
        "management.set-up.v1",
        json!({"object":{"kind":"Interface","name":"observer"}}),
        None,
    );
    assert_eq!(t.reply["isError"], false);
    for name in ["observer-seal", "observer-turn"] {
        let t = f.send(&root, "access.open.v1", json!({"conduit":name}), None);
        assert_eq!(t.reply["isError"], false);
    }
    let observer = f.id("Interface", "observer");
    let a = f.start("call-a.turn.v1");
    let before = f.state.invocations.clone();
    let t = f.send(&observer, "observer-seal.seal.v1", json!({}), None);
    let text = f.held(
        &t,
        &before,
        "operation",
        json!([{"invocation":null,"operation":null,"target":null}]),
    );
    for private in [
        a.as_str().unwrap(),
        f.id("Agent", "a").as_str().unwrap(),
        "Agent a",
        "turn.v1",
    ] {
        assert!(!text.contains(private), "{text}");
    }
    assert!(text.contains("only by sending the request again"));
    assert!(text.contains("DL10"));
    assert!(text.contains("1 turn"));
    assert!(text.contains("works on"));
    let t = f.root("seal-copy.seal.v1");
    f.held(
        &t,
        &before,
        "operation",
        json!([f.running(&a, "turn.v1", "Agent", "a")]),
    );
    f.end(&a, "succeeded");
    let seal = f.start("seal-copy.seal.v1");
    let before = f.state.invocations.clone();
    let t = f.send(&observer, "observer-turn.turn.v1", json!({}), None);
    let text = f.held(
        &t,
        &before,
        "turn",
        json!([{"invocation":null,"operation":null,"target":null}]),
    );
    for private in [
        seal.as_str().unwrap(),
        f.id("Resource", "copy").as_str().unwrap(),
        "Resource copy",
        "seal.v1",
    ] {
        assert!(!text.contains(private), "{text}");
    }
    assert!(text.contains("an operation that excludes turns on an object this Agent works on"));
    assert!(text.contains("only by sending the request again"));
    assert!(text.contains("DL10"));
    let t = f.root("call-b.turn.v1");
    f.held(
        &t,
        &before,
        "turn",
        json!([f.running(&seal, "seal.v1", "Resource", "copy")]),
    );
}

#[test]
fn exclusion_ends_with_the_invocation() {
    for ending in ["failed", "unknown", "restart"] {
        let mut f = Fixture::new(exclusion_project());
        let a = f.start("call-a.turn.v1");
        let before = f.state.invocations.clone();
        let t = f.root("seal-copy.seal.v1");
        f.held(
            &t,
            &before,
            "operation",
            json!([f.running(&a, "turn.v1", "Agent", "a")]),
        );
        if ending == "restart" {
            f.state = serde_json::from_slice(&serde_json::to_vec(&f.state).unwrap()).unwrap();
            let evidence = f.evidence();
            let t = step(&f.state, Input::Recover { evidence }, &f.c).unwrap();
            assert!(t.external_intents.is_empty());
            f.state = t.state;
            assert_eq!(
                f.state.invocations.iter().find(|v| v["id"] == a).unwrap()["state"],
                "unknown"
            );
        } else {
            f.end(&a, ending);
        }
        let seal = f.start("seal-copy.seal.v1");
        f.state = serde_json::from_slice(&serde_json::to_vec(&f.state).unwrap()).unwrap();
        let before = f.state.invocations.clone();
        let t = f.root("call-a.turn.v1");
        f.held(
            &t,
            &before,
            "turn",
            json!([f.running(&seal, "seal.v1", "Resource", "copy")]),
        );
        f.end(&seal, "failed");
        f.start("call-a.turn.v1");
    }
}

#[test]
fn exclusion_lists_active_attempts_in_dispatch_order() {
    let mut f = Fixture::new(exclusion_project());
    let root = f.id("Interface", "root");
    let t = f.send(&root, "seal-copy.seal.v1", json!({}), Some("seal-a"));
    let a = f.dispatched(t);
    f.end(&a, "failed");
    let b = f.start("seal-copy.seal.v1");
    let t = f.send(&root, "seal-copy.seal.v1", json!({}), Some("seal-a"));
    assert_eq!(t.reply["attempt"], 2);
    assert_eq!(f.dispatched(t), a);
    let before = f.state.invocations.clone();
    let t = f.root("call-a.turn.v1");
    f.held(
        &t,
        &before,
        "turn",
        json!([
            f.running(&b, "seal.v1", "Resource", "copy"),
            f.running(&a, "seal.v1", "Resource", "copy")
        ]),
    );
}

#[test]
fn exclusion_orders_calls_when_discovery_finishes_out_of_order() {
    let mut f = Fixture::new(exclusion_project());
    let first = f.root("seal-copy.seal.v1");
    let second = f.root("seal-copy.seal.v1");
    let b = f.dispatched(second);
    let a = f.dispatched(first);
    f.state = serde_json::from_value(serde_json::to_value(&f.state).unwrap()).unwrap();
    let before = f.state.invocations.clone();
    let t = f.root("call-a.turn.v1");
    let text = f.held(
        &t,
        &before,
        "turn",
        json!([
            f.running(&b, "seal.v1", "Resource", "copy"),
            f.running(&a, "seal.v1", "Resource", "copy")
        ]),
    );
    assert!(text.contains("Once those invocations end"));
}

#[test]
fn exclusion_explains_a_request_held_by_the_turn_it_serves() {
    let mut p = exclusion_project();
    for d in &mut p.documents {
        if d["metadata"]["name"] == "c-peeks" {
            d["from"] = json!("copy-access");
        }
    }
    let mut f = Fixture::new(p);
    let turn = f.start("call-c.turn.v1");
    let actor = f.id("Agent", "c");
    let before = f.state.invocations.clone();
    let evidence = f.evidence();
    let t = step(
        &f.state,
        Input::Invoke {
            evidence,
            key: None,
            archive: None,
            request: serde_json::from_value(json!({
                "identity":{"kind":"object","id":actor},
                "tool":"c-peeks.seal.v1", "arguments":{}, "serving":turn
            }))
            .unwrap(),
        },
        &f.c,
    )
    .unwrap();
    let text = f.held(
        &t,
        &before,
        "operation",
        json!([f.running(&turn, "turn.v1", "Agent", "c")]),
    );
    assert!(text.contains("the turn this request serves"), "{text}");
    assert!(
        text.contains("cannot be dispatched within that turn"),
        "{text}"
    );
    assert!(!text.contains("Wait for"), "{text}");
    assert!(text.contains("DL10"));
}
