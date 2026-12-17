//! A consumer's credential (SEC-010): which read is authorized before a start,
//! through the public controller boundary, each state reloaded through the
//! selected store (SQLite, or the file store with CONDUITD_TEST_STORE=file).
use super::{fixtures, repository};
use conduit_controller::{Context, State, Transition, step};
use serde_json::{Value, json};

const API: &str = "github.com/shrav-k/conduit/v0";
const CORE: &str = "github.com/shrav-k/conduit/core";
// A synthetic marker that no record, reply or state may hold.
const MARKER: &str = "credential-marker-17a";

fn context(enforcer: bool) -> Context {
    let mut c = crate::boundary::context(&repository()).unwrap();
    c.credential_enforcer = enforcer;
    c
}

fn with_evidence(n: usize, mut input: Value) -> Value {
    input["evidence"] = json!({"time":format!("2026-12-10T11:{:02}:00Z", n % 60),
    "ids":(0..250).map(|i|format!("00000000-0000-4000-a017-{n:06}{i:06}")).collect::<Vec<_>>(),
    "revisions":(0..60).map(|i|format!("c{n}-{i}")).collect::<Vec<_>>(),
    "suffixes":(0..60).map(|i|format!("{n:02}{i:03}")).collect::<Vec<_>>()});
    input
}

fn go(c: &Context, s: &State, n: usize, input: Value) -> Transition {
    step(
        s,
        serde_json::from_value(with_evidence(n, input)).unwrap(),
        c,
    )
    .unwrap_or_else(|e| panic!("step {n}: {e}"))
}

/// Every committed state goes through the selected store and back.
fn reload(s: &State) -> State {
    let dir = super::temporary();
    let open = || crate::store_checks::open_store(dir.path()).unwrap();
    open()
        .write(&crate::Stored {
            state: s.clone(),
            ..Default::default()
        })
        .unwrap();
    let recovered = open().read().unwrap().state;
    assert_eq!(recovered.invocations, s.invocations);
    assert_eq!(recovered.objects, s.objects);
    recovered
}

fn req(tool: &str, args: Value) -> Value {
    json!({"kind":"invoke","request":{"identity":{"kind":"object","id":root()},"tool":tool,"arguments":args}})
}

fn root() -> Value {
    json!("00000000-0000-4000-8000-000000000005")
}

fn doc(kind: &str, name: &str, body: Value) -> Value {
    let mut d = json!({"apiVersion":API,"kind":kind,"metadata":{"name":name}});
    for (k, v) in body.as_object().unwrap() {
        d[k] = v.clone();
    }
    d
}

fn conduit(name: &str, from: &str, consumer: &str, target: &str) -> Value {
    doc(
        "Conduit",
        name,
        json!({"from":from,"consumer":{"kind":"Resource","name":consumer},
            "target":{"kind":"Resource","name":target}}),
    )
}

fn repository_doc(name: &str, url: &str, credential: Value) -> [Value; 2] {
    [
        doc(
            "Resource",
            &format!("{name}-t"),
            json!({"spec":{"type":"#repository.v1",
                "config":{"repository":url,"credential":credential}}}),
        ),
        doc(
            "Resource",
            name,
            json!({"from":format!("{name}-t"),"owner":"demo"}),
        ),
    ]
}

fn worker_doc(name: &str) -> Value {
    doc(
        "Resource",
        name,
        json!({"from":"worker-t","owner":"demo","machine":"local"}),
    )
}

/// The secret-reads fixture (store `fixture-secret`, Pool `demo`), plus a git
/// repository Type whose `/credential` place `secret-reference.v1` governs, as
/// V-23g's repository Type declares it, and a worker Resource that runs.
fn project(extra: Vec<Value>) -> Value {
    let spec = conduit_loader::Specification::read(&repository().join("spec")).unwrap();
    let mut project = crate::boundary::project(
        &fixtures::cases().join("conventions/secret-reads/project"),
        &spec,
    )
    .unwrap();
    project.manifest.as_mut().unwrap()["implementations"]["worker-exec"] =
        json!({"implements":["#probe.v1"],"command":["/fixture/worker"]});
    project.documents.extend([
        doc(
            "Type",
            "repository.v1",
            json!({"spec":{"family":"Resource","machine":"none","offers":[],"requires":[],
                "protocols":{"git":{}},"schema":{"type":"object","required":["repository"],
                "additionalProperties":false,"properties":{"repository":{"type":"string"},
                "credential":{"anyOf":[{"$ref":format!("{CORE}#secret-reference.v1")},
                {"type":"null"}]}}}}}),
        ),
        doc(
            "Type",
            "worker.v1",
            json!({"spec":{"family":"Resource",
                "machine":{"kinds":["computer"],"platforms":["darwin/arm64","linux/amd64","linux/arm64"]},
                "schema":{"type":"object"},"protocols":{"mcp":{}},"offers":["#probe-capability.v1"],
                "implementation":{"#probe.v1":"#worker-exec"}}}),
        ),
        doc(
            "Resource",
            "worker-t",
            json!({"spec":{"type":"#worker.v1"}}),
        ),
        doc(
            "Conduit",
            "read-repository",
            json!({"spec":{"protocol":"git","operations":["fetch"]}}),
        ),
    ]);
    project.documents.extend(extra);
    json!({"manifest":project.manifest,"documents":project.documents})
}

/// The standard scene: worker -> checkout (git) -> source, whose credential is
/// `fixture-secret`; source -> source-credential (get-secret.v1) -> fixture-secret.
fn standard() -> Vec<Value> {
    let mut docs = vec![worker_doc("worker")];
    docs.extend(repository_doc(
        "source",
        "https://code.example.org/team/source.git",
        json!({"kind":"Resource","name":"fixture-secret"}),
    ));
    docs.push(conduit("checkout", "read-repository", "worker", "source"));
    docs.push(conduit(
        "source-credential",
        "secret-read",
        "source",
        "fixture-secret",
    ));
    docs
}

fn register(c: &Context, extra: Vec<Value>, open: &[&str]) -> State {
    let case: Value = serde_json::from_slice(
        &std::fs::read(
            repository().join("conformance/conventions/machines/registered-not-ready/case.yaml"),
        )
        .unwrap(),
    )
    .unwrap();
    let s = step(
        &State::default(),
        serde_json::from_value(case["steps"][0]["input"].clone()).unwrap(),
        c,
    )
    .unwrap()
    .state;
    let t = go(c, &s, 1, req("management.register.v1", project(extra)));
    assert_eq!(t.reply["isError"], false, "{}", t.reply);
    // SEC-005: the store has no Instance; its setup makes it ready.
    let t = go(
        c,
        &t.state,
        2,
        req(
            "demo.set-up.v1",
            json!({"object":{"kind":"Resource","name":"fixture-secret"}}),
        ),
    );
    assert_eq!(t.reply["isError"], false, "{}", t.reply);
    assert!(t.external_intents.is_empty());
    let mut s = reload(&t.state);
    for (n, name) in open.iter().enumerate() {
        let t = go(c, &s, 3 + n, req("access.open.v1", json!({"conduit":name})));
        assert_eq!(t.reply["isError"], false, "open {name}: {}", t.reply);
        s = reload(&t.state);
    }
    s
}

// Top-level objects only: the fixture's consumer also declares a nested
// Conduit named `source`.
fn id(s: &State, name: &str) -> Value {
    s.objects
        .iter()
        .find(|o| o["name"] == name && o.get("spec").is_none() && o.get("nested").is_none())
        .unwrap_or_else(|| panic!("no object {name}"))["id"]
        .clone()
}

fn set_up(c: &Context, s: &State, n: usize, worker: &str) -> Transition {
    go(
        c,
        s,
        n,
        req(
            "demo.set-up.v1",
            json!({"object":{"kind":"Resource","name":worker}}),
        ),
    )
}

fn reads(t: &Transition) -> Vec<&Value> {
    t.state
        .invocations
        .iter()
        .filter(|v| v["secret_read"].is_object())
        .collect()
}

fn records<'a>(t: &'a Transition, kind: &str, read: &Value) -> Vec<&'a Value> {
    t.records
        .iter()
        .filter(|r| r["type"] == kind && r["data"]["invocation"] == *read)
        .collect()
}

fn no_marker(t: &Transition) {
    let all = serde_json::to_string(&(&t.reply, &t.records, &t.external_intents)).unwrap()
        + &serde_json::to_string(&t.state.invocations).unwrap();
    assert!(!all.contains(MARKER), "a synthetic marker escaped");
}

fn run_part(t: &Transition) -> Value {
    let reply = t.reply.to_string();
    let setup = t
        .state
        .invocations
        .iter()
        .rev()
        .find(|v| v["setup"]["parts"].is_array())
        .unwrap_or_else(|| panic!("no setup: {reply}"));
    setup["setup"]["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "run")
        .unwrap_or_else(|| panic!("no run part: {reply}"))
        .clone()
}

// S4 and SEC-010: production registers no enforcer. The read is decided and
// recorded, never dispatched; the run part is unavailable and names the rule,
// the consumer, the git Conduit and the repository. No store call, no start.
#[test]
fn a_credential_without_an_enforcer_is_decided_and_never_dispatched() {
    let c = context(false);
    let s = register(&c, standard(), &["checkout", "source-credential"]);
    let t = set_up(&c, &s, 10, "worker");
    assert!(t.external_intents.is_empty(), "{:?}", t.external_intents);
    let read = reads(&t);
    assert_eq!(read.len(), 1, "{}", t.reply);
    let read = read[0];
    assert_eq!(read["sender"], id(&s, "source"));
    assert_eq!(read["target"], id(&s, "fixture-secret"));
    assert_eq!(read["caller"], root());
    assert_eq!(read["conduit"], id(&s, "source-credential"));
    assert_eq!(read["state"], "unavailable");
    let setup = t
        .state
        .invocations
        .iter()
        .find(|v| v["id"] == read["secret_read"]["run"])
        .unwrap();
    assert_eq!(read["serving"], setup["id"]);
    assert_eq!(setup["object"], id(&s, "worker"));
    let decision = records(&t, "access-decision", &read["id"]);
    assert_eq!(decision.len(), 1);
    assert_eq!(decision[0]["data"]["permitted"], true);
    assert_eq!(decision[0]["data"]["dispatched"], false);
    let ended = records(&t, "request-ended", &read["id"]);
    assert_eq!(ended.len(), 1);
    assert_eq!(ended[0]["data"]["reason"], "unavailable");
    assert_eq!(ended[0]["data"]["ruleId"], "SEC-010");
    assert_eq!(ended[0]["data"]["dispatched"], false);
    assert!(records(&t, "invocation-dispatched", &read["id"]).is_empty());
    let part = run_part(&t);
    assert_eq!(part["outcome"], "unavailable");
    let diagnostic = &part["diagnostics"][0];
    assert_eq!(diagnostic["ruleId"], "SEC-010", "{part}");
    let text = diagnostic["message"]["text"].as_str().unwrap();
    for name in [
        "worker",
        "checkout",
        "source",
        "source-credential",
        "fixture-secret",
    ] {
        assert!(text.contains(name), "{name} missing from {text}");
    }
    assert!(text.contains("LIF-044"), "{text}");
    let state = reload(&t.state);
    assert!(
        state
            .invocations
            .iter()
            .all(|v| v.get("secret_reads").is_none())
    );
    no_marker(&t);
}

// An uncredentialed route stays usable: no read, and the start goes ahead.
#[test]
fn a_null_credential_reads_nothing_and_starts() {
    let c = context(false);
    let mut docs = vec![worker_doc("worker")];
    docs.extend(repository_doc(
        "source",
        "https://code.example.org/team/source.git",
        Value::Null,
    ));
    docs.push(conduit("checkout", "read-repository", "worker", "source"));
    let s = register(&c, docs, &["checkout"]);
    let t = set_up(&c, &s, 10, "worker");
    assert!(reads(&t).is_empty(), "{}", t.reply);
    assert_eq!(t.external_intents.len(), 1, "{}", t.reply);
    assert_eq!(
        t.external_intents[0]["operation"],
        format!("{CORE}#start-instance.v1")
    );
    reload(&t.state);
}

// A credential is the consumer's only while its git Conduit is open. A closed
// or never-opened git Conduit plans no read.
#[test]
fn only_an_open_git_conduit_plans_a_read() {
    let c = context(false);
    let s = register(&c, standard(), &["source-credential"]);
    let t = set_up(&c, &s, 10, "worker");
    assert!(reads(&t).is_empty(), "{}", t.reply);
    assert_eq!(t.external_intents.len(), 1, "{}", t.reply);
}

// SEC-010 / ACC-001: the read is decided through the referring Resource's own
// Conduit. With none open the read is refused under ACC-001, and the refusal
// takes precedence over the missing enforcer. With two open, SEC-010 refuses.
#[test]
fn the_read_path_is_the_referring_resource_s_one_open_conduit() {
    let c = context(false);
    let s = register(&c, standard(), &["checkout"]);
    let t = set_up(&c, &s, 10, "worker");
    assert!(t.external_intents.is_empty());
    let read = reads(&t)[0];
    let ended = records(&t, "request-ended", &read["id"]);
    assert_eq!(ended[0]["data"]["reason"], "refused");
    assert_eq!(ended[0]["data"]["ruleId"], "ACC-001");
    assert_eq!(run_part(&t)["diagnostics"][0]["ruleId"], "ACC-001");
    no_marker(&t);

    let mut docs = standard();
    docs.push(conduit(
        "second-credential",
        "secret-read",
        "source",
        "fixture-secret",
    ));
    let s = register(
        &c,
        docs,
        &["checkout", "source-credential", "second-credential"],
    );
    let t = set_up(&c, &s, 10, "worker");
    assert!(t.external_intents.is_empty());
    let read = reads(&t)[0];
    let ended = records(&t, "request-ended", &read["id"]);
    assert_eq!(ended[0]["data"]["reason"], "refused");
    assert_eq!(ended[0]["data"]["ruleId"], "SEC-010");
    assert_eq!(run_part(&t)["diagnostics"][0]["ruleId"], "SEC-010");
}

// The worker's own Conduit to the secret Resource never authorizes the
// repository's read: the sender is the referring Resource.
#[test]
fn the_consumer_s_own_secret_conduit_is_not_the_read_path() {
    let c = context(false);
    let mut docs = standard();
    docs.push(conduit(
        "worker-secret",
        "secret-read",
        "worker",
        "fixture-secret",
    ));
    let s = register(&c, docs, &["checkout", "worker-secret"]);
    let t = set_up(&c, &s, 10, "worker");
    let read = reads(&t)[0];
    assert_eq!(read["sender"], id(&s, "source"));
    assert!(read.get("conduit").is_none());
    let ended = records(&t, "request-ended", &read["id"]);
    assert_eq!(ended[0]["data"]["ruleId"], "ACC-001");
}

// §3.3.3: one read per referring Resource. Two repositories naming the same
// entry get two reads with distinct senders; two git Conduits to one
// repository share its one read, and the part names both Conduits.
#[test]
fn reads_are_keyed_by_the_referring_resource() {
    let c = context(false);
    let mut docs = standard();
    docs.extend(repository_doc(
        "mirror",
        "https://code.example.org/team/mirror.git",
        json!({"kind":"Resource","name":"fixture-secret"}),
    ));
    docs.push(conduit(
        "checkout-mirror",
        "read-repository",
        "worker",
        "mirror",
    ));
    docs.push(conduit(
        "checkout-again",
        "read-repository",
        "worker",
        "source",
    ));
    docs.push(conduit(
        "mirror-credential",
        "secret-read",
        "mirror",
        "fixture-secret",
    ));
    let s = register(
        &c,
        docs,
        &[
            "checkout",
            "checkout-again",
            "checkout-mirror",
            "source-credential",
            "mirror-credential",
        ],
    );
    let t = set_up(&c, &s, 10, "worker");
    assert!(t.external_intents.is_empty());
    let all = reads(&t);
    assert_eq!(all.len(), 2, "{}", t.reply);
    let senders: std::collections::BTreeSet<_> =
        all.iter().map(|v| v["sender"].as_str().unwrap()).collect();
    let expected: std::collections::BTreeSet<_> = [id(&s, "source"), id(&s, "mirror")]
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        senders,
        expected.iter().map(String::as_str).collect(),
        "never collapsed onto one read"
    );
    for read in &all {
        assert_eq!(read["target"], id(&s, "fixture-secret"));
        assert_eq!(records(&t, "access-decision", &read["id"]).len(), 1);
        let destinations = read["secret_read"]["credential"]["destinations"]
            .as_array()
            .unwrap()
            .len();
        assert_eq!(
            destinations,
            if read["sender"] == id(&s, "source") {
                2
            } else {
                1
            }
        );
    }
    let text = run_part(&t)["diagnostics"][0]["message"]["text"]
        .as_str()
        .unwrap()
        .to_owned();
    for name in ["checkout", "checkout-again", "checkout-mirror", "mirror"] {
        assert!(text.contains(name), "{name} missing from {text}");
    }
}

// Two consumers of one repository never borrow each other's authorization:
// each start makes its own read, attributed to its own setup (SEC-011).
#[test]
fn two_consumers_read_separately_for_their_own_setups() {
    let c = context(true);
    let mut docs = standard();
    docs.push(worker_doc("second"));
    docs.push(conduit(
        "checkout-second",
        "read-repository",
        "second",
        "source",
    ));
    let s = register(
        &c,
        docs,
        &["checkout", "checkout-second", "source-credential"],
    );
    let first = set_up(&c, &s, 10, "worker");
    let second = set_up(&c, &reload(&first.state), 20, "second");
    let all = reads(&second);
    assert_eq!(all.len(), 2, "{}", second.reply);
    let setups: Vec<_> = all.iter().map(|v| v["serving"].clone()).collect();
    assert_ne!(setups[0], setups[1]);
    for read in all {
        let setup = second
            .state
            .invocations
            .iter()
            .find(|v| v["id"] == read["serving"])
            .unwrap();
        assert_eq!(
            read["secret_read"]["credential"]["consumer"],
            setup["object"]
        );
        assert_eq!(read["sender"], id(&s, "source"));
    }
}

// With an enforcer (test context only), the one authorized read is dispatched
// by the referring Resource, to the store's discovery first, with no inputs.
#[test]
fn an_enforcer_lets_the_one_authorized_read_be_dispatched() {
    let c = context(true);
    let s = register(&c, standard(), &["checkout", "source-credential"]);
    let t = set_up(&c, &s, 10, "worker");
    assert_eq!(t.external_intents.len(), 1, "{}", t.reply);
    let intent = &t.external_intents[0];
    assert_eq!(intent["target"], id(&s, "fixture-secret"));
    let read = reads(&t)[0];
    assert_eq!(intent["invocation"], read["id"]);
    assert_eq!(read["sender"], id(&s, "source"));
    assert_eq!(read["arguments"], json!({}));
    assert_eq!(read["secret_read"]["phase"], "discover");
    let decision = records(&t, "access-decision", &read["id"]);
    assert!(decision.is_empty() || decision[0]["data"]["permitted"] == true);
    reload(&t.state);
}

// §3.3.4: a path that changes after the plan is never used. Closing the
// consumer's git Conduit while the read waits on discovery leaves the read
// unavailable under SEC-010 and nothing dispatched.
#[test]
fn a_changed_route_ends_the_read_before_dispatch() {
    let c = context(true);
    let s = register(&c, standard(), &["checkout", "source-credential"]);
    let t = set_up(&c, &s, 10, "worker");
    let read = t.external_intents[0]["invocation"].clone();
    let closed = go(
        &c,
        &reload(&t.state),
        11,
        req("access.close.v1", json!({"conduit":"checkout"})),
    );
    let discovered = go(
        &c,
        &reload(&closed.state),
        12,
        json!({"kind":"complete","invocation":read,"attempt":1,"completion":{"kind":"result",
            "result":{"capabilities":{"extensions":{format!("{}implementation-interface",c.meta_prefix):{"revision":"v0"}}}}}}),
    );
    assert!(
        discovered.external_intents.is_empty(),
        "{:?}",
        discovered.external_intents
    );
    let ended = records(&discovered, "request-ended", &read);
    assert_eq!(ended.len(), 1, "{}", discovered.reply);
    assert_eq!(ended[0]["data"]["ruleId"], "SEC-010");
    assert!(records(&discovered, "invocation-dispatched", &read).is_empty());
    reload(&discovered.state);
}

// V-23g's gateway serves Agents: an Agent consumer's git Conduit plans the
// same read by the repository, attributed to the Agent's setup, and without
// an enforcer it is decided and never dispatched.
#[test]
fn an_agent_consumer_s_credential_is_read_by_the_repository() {
    let c = context(false);
    let mut docs = standard();
    docs.extend([
        doc(
            "Type",
            "agent-worker.v1",
            json!({"spec":{"family":"Agent",
                "machine":{"kinds":["computer"],"platforms":["darwin/arm64","linux/amd64","linux/arm64"]},
                "schema":{"type":"object"},"offers":["#probe-capability.v1"],
                "implementation":{"#probe.v1":"#worker-exec"}}}),
        ),
        doc("Agent", "agent-worker-t", json!({"spec":{"type":"#agent-worker.v1"}})),
        doc("Fleet", "crew", json!({"from":format!("{CORE}#fleet")})),
        doc(
            "Agent",
            "agent-worker",
            json!({"from":"agent-worker-t","owner":"crew","machine":"local"}),
        ),
        doc(
            "Conduit",
            "agent-checkout",
            json!({"from":"read-repository","consumer":{"kind":"Agent","name":"agent-worker"},
                "target":{"kind":"Resource","name":"source"}}),
        ),
    ]);
    let s = register(&c, docs, &["agent-checkout", "source-credential"]);
    let t = go(
        &c,
        &s,
        10,
        req(
            "crew.set-up.v1",
            json!({"object":{"kind":"Agent","name":"agent-worker"}}),
        ),
    );
    assert!(t.external_intents.is_empty(), "{:?}", t.external_intents);
    let read = reads(&t);
    assert_eq!(read.len(), 1, "{}", t.reply);
    assert_eq!(read[0]["sender"], id(&s, "source"));
    assert_eq!(
        read[0]["secret_read"]["credential"]["consumer"],
        id(&s, "agent-worker")
    );
    let ended = records(&t, "request-ended", &read[0]["id"]);
    assert_eq!(ended[0]["data"]["ruleId"], "SEC-010");
    let text = run_part(&t)["diagnostics"][0]["message"]["text"]
        .as_str()
        .unwrap()
        .to_owned();
    for name in ["agent-worker", "agent-checkout", "source"] {
        assert!(text.contains(name), "{name} missing from {text}");
    }
    reload(&t.state);
}

// §3.3.4-5: the runner's last check before it sends a store instruction
// matches the read to the consumer's start and rechecks the credential's
// route. Closing the consumer's git Conduit after the commit stops the send.
#[test]
fn the_last_check_before_sending_rechecks_the_route() {
    let c = context(true);
    let s = register(&c, standard(), &["checkout", "source-credential"]);
    let t = set_up(&c, &s, 10, "worker");
    let intent = t.external_intents[0].clone();
    let state = reload(&t.state);
    assert!(conduit_controller::requests::store_instruction(
        &state, &intent, &c
    ));
    let closed = go(
        &c,
        &state,
        11,
        req("access.close.v1", json!({"conduit":"checkout"})),
    );
    assert!(closed.external_intents.is_empty());
    assert!(!conduit_controller::requests::store_instruction(
        &reload(&closed.state),
        &intent,
        &c
    ));
}

fn registration(extra: Vec<Value>, implementations: Value) -> Value {
    let c = context(false);
    let case: Value = serde_json::from_slice(
        &std::fs::read(
            repository().join("conformance/conventions/machines/registered-not-ready/case.yaml"),
        )
        .unwrap(),
    )
    .unwrap();
    let s = step(
        &State::default(),
        serde_json::from_value(case["steps"][0]["input"].clone()).unwrap(),
        &c,
    )
    .unwrap()
    .state;
    let mut project = project(extra);
    for (name, item) in implementations.as_object().unwrap() {
        project["manifest"]["implementations"][name] = item.clone();
    }
    let t = go(&c, &s, 1, req("management.register.v1", project));
    let rendered = t.reply.to_string();
    assert!(!rendered.contains(MARKER), "a synthetic marker escaped");
    t.reply
}

fn rules(reply: &Value) -> Vec<String> {
    let mut found = vec![];
    let mut stack = vec![reply];
    while let Some(v) = stack.pop() {
        if let Some(rule) = v.get("ruleId").and_then(Value::as_str) {
            found.push(rule.to_owned());
        }
        match v {
            Value::Array(items) => stack.extend(items),
            Value::Object(map) => stack.extend(map.values()),
            _ => {}
        }
    }
    found
}

// SEC-002: a secret reference must name a Resource whose Type offers the core
// package's secret.v1. A repository Resource, and a Resource whose Type offers
// a project Capability that happens to be spelled secret.v1, are rejected,
// naming the place, the Resource and the expected capability.
#[test]
fn a_secret_reference_names_only_a_secret_resource() {
    let mut docs = standard();
    docs.extend(repository_doc(
        "misdirected",
        "https://code.example.org/team/misdirected.git",
        json!({"kind":"Resource","name":"worker"}),
    ));
    let reply = registration(docs, json!({}));
    assert_eq!(reply["isError"], true, "{reply}");
    assert!(rules(&reply).contains(&"SEC-002".to_owned()), "{reply}");
    let text = reply.to_string();
    assert!(text.contains("/credential"), "{text}");
    assert!(text.contains(&format!("{CORE}#secret.v1")), "{text}");
    assert!(text.contains("worker"), "{text}");

    let mut docs = standard();
    docs.extend([
        doc(
            "Capability",
            "secret.v1",
            json!({"spec":{"operations":["#probe.v1"]}}),
        ),
        doc(
            "Type",
            "lookalike.v1",
            json!({"spec":{"family":"Resource",
                "machine":{"kinds":["computer"],"platforms":["darwin/arm64","linux/amd64","linux/arm64"]},
                "schema":{"type":"object"},"protocols":{"mcp":{}},"offers":["#secret.v1"],
                "implementation":{"#probe.v1":"#worker-exec"}}}),
        ),
        doc("Resource", "lookalike-t", json!({"spec":{"type":"#lookalike.v1"}})),
        doc(
            "Resource",
            "lookalike",
            json!({"from":"lookalike-t","owner":"demo","machine":"local"}),
        ),
    ]);
    docs.extend(repository_doc(
        "fooled",
        "https://code.example.org/team/fooled.git",
        json!({"kind":"Resource","name":"lookalike"}),
    ));
    let reply = registration(docs, json!({}));
    assert_eq!(reply["isError"], true, "{reply}");
    assert!(rules(&reply).contains(&"SEC-002".to_owned()), "{reply}");
    assert!(reply.to_string().contains("lookalike"), "{reply}");

    // The same reference to the real store is accepted.
    let reply = registration(standard(), json!({}));
    assert_eq!(reply["isError"], false, "{reply}");
}

// SEC-021: a package input marked isSecret is never bound to a place that
// secret-reference.v1 does not govern, on the Type's default selection and on
// a template's own selection, whether or not the item would run. MAN-017 is
// checked apart.
#[test]
fn a_marked_secret_input_binds_only_a_governed_place() {
    let packaged = |pointer: &str| {
        json!({"packaged":{"implements":["#probe.v1"],
            "package":{"registryType":"npm","identifier":"example-server","version":"1.0.0",
                "fileSha256":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                "transport":{"type":"stdio"},
                "environmentVariables":[{"name":"SERVICE_TOKEN","isSecret":true}]},
            "environment":{"SERVICE_TOKEN":pointer}}})
    };
    let type_doc = doc(
        "Type",
        "packaged.v1",
        json!({"spec":{"family":"Resource",
            "machine":{"kinds":["computer"],"platforms":["darwin/arm64","linux/amd64","linux/arm64"]},
            "protocols":{"mcp":{}},"offers":["#probe-capability.v1"],
            "implementation":{"#probe.v1":"#packaged"},
            "schema":{"type":"object","properties":{
                "token":{"$ref":format!("{CORE}#secret-reference.v1")},
                "directory":{"type":"string"}},
                "required":["token","directory"],"additionalProperties":false}}}),
    );
    let template = doc(
        "Resource",
        "packaged-t",
        json!({"spec":{"type":"#packaged.v1",
            "config":{"token":{"kind":"Resource","name":"fixture-secret"},"directory":"/fixture"}}}),
    );
    for (pointer, rejected) in [("/directory", true), ("/token", false)] {
        let reply = registration(vec![type_doc.clone(), template.clone()], packaged(pointer));
        let found = rules(&reply).contains(&"SEC-021".to_owned());
        assert_eq!(found, rejected, "{pointer}: {reply}");
        if rejected {
            assert_eq!(reply["isError"], true);
            let text = reply.to_string();
            assert!(
                text.contains("SERVICE_TOKEN") && text.contains("/directory"),
                "{text}"
            );
        }
    }
    // A template's own selection of the same item is checked too.
    let mut chooser_type = type_doc.clone();
    chooser_type["metadata"]["name"] = json!("chooser.v1");
    chooser_type["spec"]["implementation"] = json!({"#probe.v1":"#worker-exec"});
    let mut chooser = template.clone();
    chooser["metadata"]["name"] = json!("chooser-t");
    chooser["spec"]["type"] = json!("#chooser.v1");
    chooser["spec"]["implementation"] = json!({"#probe.v1":"#packaged"});
    let reply = registration(vec![chooser_type, chooser], packaged("/directory"));
    assert!(rules(&reply).contains(&"SEC-021".to_owned()), "{reply}");
}

// §3.2.6: only a place that secret-reference.v1 governs is a credential. A
// git target whose Type leaves `credential` ungoverned plans no read, and the
// start goes ahead uncredentialed; nothing is inferred from the member's name.
#[test]
fn an_ungoverned_credential_member_is_not_a_credential() {
    let c = context(false);
    let docs = vec![
        worker_doc("worker"),
        doc(
            "Type",
            "loose.v1",
            json!({"spec":{"family":"Resource","machine":"none","offers":[],"requires":[],
                "protocols":{"git":{}},"schema":{"type":"object"}}}),
        ),
        doc(
            "Resource",
            "loose-t",
            json!({"spec":{"type":"#loose.v1","config":{
                "repository":"https://code.example.org/team/loose.git",
                "credential":{"kind":"Resource","name":"fixture-secret"}}}}),
        ),
        doc(
            "Resource",
            "loose",
            json!({"from":"loose-t","owner":"demo"}),
        ),
        conduit("checkout", "read-repository", "worker", "loose"),
        conduit("loose-credential", "secret-read", "loose", "fixture-secret"),
    ];
    let s = register(&c, docs, &["checkout", "loose-credential"]);
    let t = set_up(&c, &s, 10, "worker");
    assert!(reads(&t).is_empty(), "{}", t.reply);
    assert_eq!(t.external_intents.len(), 1, "{}", t.reply);
    assert_eq!(
        t.external_intents[0]["operation"],
        format!("{CORE}#start-instance.v1")
    );
}

// ---------------------------------------------------------------------------
// Through the shell: the read, its custody and the receiver registry (S4).

use crate::{Execution, Executor, MissingExecutor, RunIdentity, Shell, custody};
use std::cell::RefCell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};

thread_local! {
    // The test enforcer. The shell's commit hands a credential over on the
    // thread that committed it, which here is the test's own thread.
    static TAKEN: RefCell<Vec<custody::Credential>> = const { RefCell::new(Vec::new()) };
}

fn capture(credential: custody::Credential) {
    TAKEN.with(|taken| taken.borrow_mut().push(credential));
}

fn taken() -> Vec<custody::Credential> {
    TAKEN.with(|taken| std::mem::take(&mut *taken.borrow_mut()))
}

// A JWT-shaped value naming a client that this controller did not sign.
static FOREIGN_TOKEN: LazyLock<String> = LazyLock::new(|| {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};

    let header = B64.encode(br#"{"alg":"ES256","typ":"JWT","kid":"store"}"#);
    let payload =
        B64.encode(br#"{"sub":"spiffe://example.org/conduit/object/x","client_id":"app"}"#);
    let signature = B64.encode(b"not-a-signature-of-this-controller");
    format!("{header}.{payload}.{signature}")
});

enum Reply {
    Value(String),
    Raw(Value),
    Defer,
}

struct StoreServer<'a> {
    shell: &'a Shell,
    reply: Reply,
    discoveries: AtomicUsize,
    reads: Mutex<Vec<Value>>,
    starts: Mutex<Vec<Value>>,
    on_discovery: Option<fn(&Shell)>,
    on_read: Option<fn(&Shell)>,
}

impl<'a> StoreServer<'a> {
    fn new(shell: &'a Shell, reply: Reply) -> Self {
        Self {
            shell,
            reply,
            discoveries: AtomicUsize::new(0),
            reads: Mutex::new(vec![]),
            starts: Mutex::new(vec![]),
            on_discovery: None,
            on_read: None,
        }
    }

    fn calls(&self) -> usize {
        self.discoveries.load(Ordering::SeqCst) + self.reads.lock().unwrap().len()
    }
}

impl Executor for StoreServer<'_> {
    fn dispatch(&self, intent: &Value) -> crate::Result<Execution> {
        if let Some(discovery) = super::scripted_discovery(intent) {
            self.discoveries.fetch_add(1, Ordering::SeqCst);
            if let Some(hook) = self.on_discovery {
                hook(self.shell);
            }
            return Ok(discovery);
        }
        assert_eq!(intent["call"]["params"]["name"], "get-secret.v1");
        self.reads.lock().unwrap().push(intent.clone());
        if let Some(hook) = self.on_read {
            hook(self.shell);
        }
        let outcome = format!("{}outcome", self.shell.context.meta_prefix);
        Ok(match &self.reply {
            Reply::Value(value) => Execution::Complete(json!({"kind":"result","result":{
                "content":[],"isError":false,"structuredContent":{"value":value},
                "_meta":{outcome:"succeeded"}}})),
            Reply::Raw(result) => Execution::Complete(json!({"kind":"result","result":result})),
            Reply::Defer => Execution::Deferred,
        })
    }

    fn builtin_runner(&self, intent: &Value, _: Option<&RunIdentity>) -> crate::Result<Execution> {
        assert!(
            intent["operation"]
                .as_str()
                .unwrap()
                .ends_with("#start-instance.v1"),
            "{intent}"
        );
        self.starts.lock().unwrap().push(intent.clone());
        Ok(Execution::SetupReport(
            json!({"kind":"start-instance","outcome":"succeeded",
            "instance":intent["inputs"]["instance"],"machine":intent["inputs"]["machine"],
            "object":intent["inputs"]["object"]}),
        ))
    }
}

struct Scene {
    // Kept for the scene's life; the store is under it.
    temp: tempfile::TempDir,
    shell: Shell,
    root: String,
}

impl Scene {
    fn new(enforcer: bool, docs: Vec<Value>, open: &[&str]) -> Self {
        let temp = super::temporary();
        let mut c = crate::boundary::context(&repository()).unwrap();
        // Only the consumer's enforcer: the worker has no secret of its own.
        c.own_launch_receiver = false;
        let mut shell = Shell::open(temp.path(), c, crate::Config::default()).unwrap();
        if enforcer {
            shell.credential_receiver(capture);
        }
        taken();
        shell
            .submit(
                json!({"kind":"first-start","machine":crate::local_machine(Default::default()).unwrap()}),
                &MissingExecutor,
            )
            .unwrap();
        let root = super::actor(&shell, "root");
        let scene = Self { temp, shell, root };
        let reply = scene.invoke("management.register.v1", project(docs), &MissingExecutor);
        assert_eq!(reply["isError"], false, "{reply}");
        let reply = scene.invoke(
            "demo.set-up.v1",
            json!({"object":{"kind":"Resource","name":"fixture-secret"}}),
            &MissingExecutor,
        );
        assert_eq!(reply["isError"], false, "{reply}");
        for name in open {
            let reply = scene.invoke("access.open.v1", json!({"conduit":name}), &MissingExecutor);
            assert_eq!(reply["isError"], false, "open {name}: {reply}");
        }
        scene
    }

    fn invoke(&self, tool: &str, arguments: Value, executor: &dyn Executor) -> Value {
        self.shell
            .submit(
                json!({"kind":"invoke","request":{"identity":{"kind":"object","id":self.root},
                    "tool":tool,"arguments":arguments}}),
                executor,
            )
            .unwrap()
    }

    fn set_up(&self, name: &str, executor: &dyn Executor) -> Value {
        self.invoke(
            "demo.set-up.v1",
            json!({"object":{"kind":"Resource","name":name}}),
            executor,
        )
    }

    fn id(&self, name: &str) -> Value {
        id(&self.shell.state().unwrap(), name)
    }

    fn credential_read(&self) -> Value {
        let state = self.shell.state().unwrap();
        let reads: Vec<_> = state
            .invocations
            .iter()
            .filter(|v| v["secret_read"]["credential"].is_object())
            .collect();
        assert_eq!(reads.len(), 1, "one credential read");
        reads[0].clone()
    }

    fn records(&self) -> Vec<Value> {
        let exported = self
            .shell
            .submit(json!({"kind":"export-records"}), &MissingExecutor)
            .unwrap();
        exported["records"].as_array().unwrap().clone()
    }

    fn read_records(&self, kind: &str, read: &Value) -> Vec<Value> {
        self.records()
            .into_iter()
            .filter(|r| r["type"] == kind && r["data"]["invocation"] == read["id"])
            .collect()
    }

    /// SEC-018: the marker is in no reply, record, state or store file.
    fn no_marker(&self, marker: &str, replies: &[&Value]) {
        let mut bytes = serde_json::to_vec(&self.records()).unwrap();
        bytes.extend(serde_json::to_vec(&*self.shell.state().unwrap()).unwrap());
        for reply in replies {
            bytes.extend(serde_json::to_vec(reply).unwrap());
        }
        let found = |bytes: &[u8]| bytes.windows(marker.len()).any(|w| w == marker.as_bytes());
        assert!(!found(&bytes), "a synthetic marker escaped");
        let mut stack = vec![self.temp.path().to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    assert!(
                        !found(&std::fs::read(&path).unwrap()),
                        "a file holds the marker"
                    );
                }
            }
        }
    }

    // The worker's start was blocked: nothing reached the enforcer, nothing is
    // staged, no start went out, and the reply names the rule and the route.
    fn blocked(&self, server: &StoreServer<'_>, reply: &Value, rule: &str) {
        assert!(taken().is_empty(), "a credential reached the enforcer");
        assert_eq!(self.shell.staged_credentials(), 0);
        assert!(server.starts.lock().unwrap().is_empty(), "a start went out");
        assert_eq!(reply["isError"], true, "{reply}");
        let text = reply.to_string();
        assert!(text.contains(rule), "{rule} missing from {text}");
        for name in ["worker", "source", "checkout"] {
            assert!(text.contains(name), "{name} missing from {text}");
        }
    }
}

// S4 and §3.3.5-7: with an enforcer registered, the referring Resource reads
// its credential with no arguments; the decision and dispatch are recorded
// before the read is sent, naming caller, serving setup, sender, Conduit and
// target with no value; the value is staged and, when the start goes out,
// moves bound to that start's Instance to the one enforcer, nowhere else.
#[test]
fn a_credential_moves_into_custody_bound_to_its_start() {
    let scene = Scene::new(true, standard(), &["checkout", "source-credential"]);
    let server = StoreServer::new(&scene.shell, Reply::Value(MARKER.into()));
    let reply = scene.set_up("worker", &server);
    assert_eq!(reply["isError"], false, "{reply}");
    assert_eq!(server.discoveries.load(Ordering::SeqCst), 1);
    let reads = server.reads.lock().unwrap().clone();
    assert_eq!(reads.len(), 1);
    assert!(
        reads[0]["call"]["params"]["arguments"]
            .as_object()
            .is_none_or(|a| a.is_empty()),
        "{}",
        reads[0]
    );
    let starts = server.starts.lock().unwrap().clone();
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0]["subject"], scene.id("worker"));
    let read = scene.credential_read();
    let setup = read["serving"].clone();
    // SEC-015: decision, dispatch and end, in that order, with the read's facts.
    let records = scene.records();
    let position = |kind: &str| {
        records
            .iter()
            .position(|r| r["type"] == kind && r["data"]["invocation"] == read["id"])
            .unwrap_or_else(|| panic!("no {kind}"))
    };
    assert!(position("access-decision") < position("invocation-dispatched"));
    assert!(position("invocation-dispatched") < position("request-ended"));
    for kind in ["access-decision", "invocation-dispatched", "request-ended"] {
        let data = &records[position(kind)]["data"];
        assert_eq!(data["consumer"], scene.id("source"), "{kind}: {data}");
        assert_eq!(data["caller"], scene.root.as_str(), "{kind}: {data}");
        assert_eq!(data["serving"], setup, "{kind}: {data}");
        assert_eq!(data["target"], scene.id("fixture-secret"), "{kind}: {data}");
        assert_eq!(
            data["conduit"],
            scene.id("source-credential"),
            "{kind}: {data}"
        );
    }
    assert_eq!(
        records[position("access-decision")]["data"]["permitted"],
        true
    );
    // Sent, so not marked withheld, although no launch receiver exists.
    assert!(
        records[position("access-decision")]["data"]
            .get("dispatched")
            .is_none()
    );
    assert_eq!(
        records[position("request-ended")]["data"]["outcome"],
        "succeeded"
    );
    // Custody: one credential, bound to the start, provenance kept apart.
    assert_eq!(scene.shell.staged_credentials(), 0);
    let mut held = taken();
    assert_eq!(held.len(), 1);
    let mut credential = held.pop().unwrap();
    let binding = credential.binding().clone();
    assert_eq!(binding.consumer, scene.id("worker"));
    assert_eq!(binding.attempt, setup);
    assert_eq!(binding.referrer, scene.id("source"));
    assert_eq!(
        binding.repository,
        "https://code.example.org/team/source.git"
    );
    assert_eq!(binding.destinations.len(), 1);
    assert_eq!(binding.destinations[0].conduit, scene.id("checkout"));
    assert_eq!(binding.destinations[0].operations, ["fetch"]);
    let key = &starts[0]["instanceKey"];
    let start = binding.start.clone().expect("bound to the emitted start");
    assert_eq!(start.instance, key["instance"]);
    assert_eq!(start.machine, key["machine"]);
    assert_eq!(start.epoch, key["epoch"].as_u64().unwrap());
    let provenance = credential.provenance();
    assert_eq!(provenance.read, read["id"]);
    assert_eq!(provenance.secret, scene.id("fixture-secret"));
    assert_eq!(provenance.caller, scene.root);
    assert_eq!(provenance.parent, setup);
    // §3.4.2: redacted, and no capability until the same Instance is running.
    let debug = format!("{credential:?}");
    assert!(
        debug.contains("[redacted]") && !debug.contains(MARKER),
        "{debug}"
    );
    let same = |bytes: &[u8]| bytes == MARKER.as_bytes();
    assert_eq!(
        credential.lend(&start.instance, 1, same).unwrap_err(),
        custody::Refusal::Pending
    );
    let mut other = start.clone();
    other.instance = "00000000-0000-4000-8000-0000000000ff".into();
    assert_eq!(
        credential.activate(&other, 1).unwrap_err(),
        custody::Refusal::Mismatch
    );
    credential.activate(&start, 7).unwrap();
    assert_eq!(
        credential.activate(&start, 8).unwrap_err(),
        custody::Refusal::Mismatch
    );
    assert_eq!(
        credential.lend(&start.instance, 8, same).unwrap_err(),
        custody::Refusal::Mismatch
    );
    assert_eq!(
        credential.lend(&other.instance, 7, same).unwrap_err(),
        custody::Refusal::Mismatch
    );
    assert!(credential.lend(&start.instance, 7, same).unwrap());
    credential.invalidate();
    assert_eq!(
        credential.lend(&start.instance, 7, same).unwrap_err(),
        custody::Refusal::Invalidated
    );
    drop(credential);
    scene.no_marker(MARKER, &[&reply]);
}

// S4: production registers no enforcer. If the controller decided as if one
// existed, the shell's own registry still stops the read, discovery included:
// SEC-010 unavailable, no store call, no start.
#[test]
fn the_shell_sends_no_credential_read_without_its_enforcer() {
    let mut scene = Scene::new(true, standard(), &["checkout", "source-credential"]);
    scene.shell.unregister_credential_receiver();
    assert!(scene.shell.context.credential_enforcer);
    let server = StoreServer::new(&scene.shell, Reply::Value(MARKER.into()));
    let reply = scene.set_up("worker", &server);
    assert_eq!(server.calls(), 0, "a store call went out");
    scene.blocked(&server, &reply, "SEC-010");
    let read = scene.credential_read();
    let ended = scene.read_records("request-ended", &read);
    assert_eq!(ended.len(), 1);
    assert_eq!(ended[0]["data"]["reason"], "unavailable");
    assert_eq!(ended[0]["data"]["ruleId"], "SEC-010");
    scene.no_marker(MARKER, &[&reply]);
}

// §3.3.9 and CLT-002 (242): a client credential is never staged, whatever
// the sender's kind, and ends the read failed. A repository credential that
// merely looks like a token is a credential like any other.
#[test]
fn a_client_credential_is_never_staged_whatever_the_sender() {
    for agent_sender in [false, true] {
        let scene = Scene::new(true, standard(), &["checkout", "source-credential"]);
        let token = scene
            .shell
            .authority
            .admitted_client_token(&scene.root, "app", &scene.shell.config.controller_url)
            .unwrap();
        assert!(scene.shell.authority.is_client_token(&token));
        let mut server = StoreServer::new(&scene.shell, Reply::Value(token.clone()));
        if agent_sender {
            // SEC-009 keeps an Agent from holding a read grant, so change only
            // the sender's family in this test store once the read is out.
            server.on_read = Some(|shell| {
                let writer = shell.writer.lock().unwrap();
                let mut stored = writer.store.read().unwrap();
                let sender = stored
                    .state
                    .objects
                    .iter_mut()
                    .find(|o| o["name"] == "source" && o.get("spec").is_none())
                    .unwrap();
                sender["kind"] = json!("Agent");
                writer.store.write(&stored).unwrap();
            });
        }
        let reply = scene.set_up("worker", &server);
        assert_eq!(server.reads.lock().unwrap().len(), 1);
        scene.blocked(&server, &reply, "CLT-002");
        let read = scene.credential_read();
        let ended = scene.read_records("request-ended", &read);
        assert_eq!(ended[0]["data"]["outcome"], "failed", "{agent_sender}");
        assert_eq!(ended[0]["data"]["ruleId"], "CLT-002");
        let signature = token.rsplit('.').next().unwrap();
        scene.no_marker(&token, &[&reply]);
        scene.no_marker(signature, &[&reply]);
    }
    let scene = Scene::new(true, standard(), &["checkout", "source-credential"]);
    let server = StoreServer::new(&scene.shell, Reply::Value(FOREIGN_TOKEN.clone()));
    let reply = scene.set_up("worker", &server);
    assert_eq!(reply["isError"], false, "{reply}");
    let held = taken();
    assert_eq!(held.len(), 1);
    let start = held[0].binding().start.clone().unwrap();
    let mut credential = held.into_iter().next().unwrap();
    credential.activate(&start, 1).unwrap();
    assert!(
        credential
            .lend(&start.instance, 1, |b| b == FOREIGN_TOKEN.as_bytes())
            .unwrap()
    );
}

// §3.3.8 and §3.3.5: a read that fails, or whose reply is malformed, gives no
// string value, or a value custody cannot hold, blocks the start; nothing is
// staged or handed over, and the part names SEC-010 and the route.
#[test]
fn a_read_without_a_usable_value_blocks_the_start() {
    let prefix = crate::boundary::context(&repository()).unwrap().meta_prefix;
    let outcome = format!("{prefix}outcome");
    let cases = [
        (
            Reply::Raw(json!({"content":[{"type":"text","text":"no such entry"}],
                "isError":true,"_meta":{outcome.clone():"failed"}})),
            "failed",
        ),
        (
            Reply::Raw(json!({"content":"not a list","structuredContent":{"value":MARKER}})),
            "unknown",
        ),
        (
            Reply::Raw(json!({"content":[],"isError":false,"structuredContent":{},
                "_meta":{outcome.clone():"succeeded"}})),
            "unknown",
        ),
        (Reply::Value("x".repeat(custody::MAX_BYTES + 1)), "unknown"),
        (Reply::Value(String::new()), "unknown"),
    ];
    for (reply, expected) in cases {
        let scene = Scene::new(true, standard(), &["checkout", "source-credential"]);
        let server = StoreServer::new(&scene.shell, reply);
        let setup = scene.set_up("worker", &server);
        assert_eq!(server.reads.lock().unwrap().len(), 1);
        scene.blocked(&server, &setup, "SEC-010");
        let read = scene.credential_read();
        let ended = scene.read_records("request-ended", &read);
        assert_eq!(ended[0]["data"]["outcome"], expected, "{setup}");
        assert!(
            setup.to_string().contains(&format!("ended {expected}")),
            "{setup}"
        );
        scene.no_marker(MARKER, &[&setup]);
    }
}

// SEC-016: a decision or dispatch that cannot be recorded sends nothing and
// reports unavailable at once; the start is blocked.
#[test]
fn a_credential_read_that_cannot_be_recorded_is_not_sent() {
    let scene = Scene::new(true, standard(), &["checkout", "source-credential"]);
    let mut server = StoreServer::new(&scene.shell, Reply::Value(MARKER.into()));
    server.on_discovery =
        Some(|shell| super::fail_writes(shell, crate::store::WriteFault::Write, 1));
    let reply = scene.set_up("worker", &server);
    assert!(server.reads.lock().unwrap().is_empty(), "the read was sent");
    scene.blocked(&server, &reply, "SEC-016");
    let read = scene.credential_read();
    assert!(
        scene
            .read_records("invocation-dispatched", &read)
            .is_empty()
    );
    let ended = scene.read_records("request-ended", &read);
    assert_eq!(ended.last().unwrap()["data"]["ruleId"], "SEC-016");
}

// §3.3.9 and §3.3.4: a stale completion deposits nothing; a route that
// changes while the read is out blocks the start although the read itself
// succeeded; a cancelled start destroys what was read for it.
#[test]
fn stale_changed_and_cancelled_starts_hold_no_credential() {
    // Stale attempt, then the route changes before the real completion.
    let scene = Scene::new(true, standard(), &["checkout", "source-credential"]);
    let server = StoreServer::new(&scene.shell, Reply::Defer);
    let ticket = scene
        .shell
        .begin(
            json!({"kind":"invoke","request":{"identity":{"kind":"object","id":scene.root},
                "tool":"demo.set-up.v1","arguments":{"object":{"kind":"Resource","name":"worker"}}}}),
            &server,
        )
        .unwrap();
    assert_eq!(server.reads.lock().unwrap().len(), 1);
    let read = scene.credential_read();
    let id = read["id"].as_str().unwrap();
    let value = |v: &str| {
        json!({"kind":"result","result":{"content":[],"isError":false,
            "structuredContent":{"value":v},
            "_meta":{format!("{}outcome",scene.shell.context.meta_prefix):"succeeded"}}})
    };
    scene.shell.complete(id, 2, value(MARKER), &server).unwrap();
    assert_eq!(scene.shell.staged_credentials(), 0);
    let reply = scene.invoke(
        "access.close.v1",
        json!({"conduit":"checkout"}),
        &MissingExecutor,
    );
    assert_eq!(reply["isError"], false, "{reply}");
    scene.shell.complete(id, 1, value(MARKER), &server).unwrap();
    let ended = scene.read_records("request-ended", &read);
    assert_eq!(ended[0]["data"]["outcome"], "succeeded");
    let reply = ticket.wait().unwrap();
    scene.blocked(&server, &reply, "SEC-010");
    assert!(
        reply
            .to_string()
            .contains("changed while its credential was read"),
        "{reply}"
    );
    scene.no_marker(MARKER, &[&reply]);

    // Cancelled while the read is out: the late value is destroyed.
    let scene = Scene::new(true, standard(), &["checkout", "source-credential"]);
    let server = StoreServer::new(&scene.shell, Reply::Defer);
    let ticket = scene
        .shell
        .begin(
            json!({"kind":"invoke","request":{"identity":{"kind":"object","id":scene.root},
                "tool":"demo.set-up.v1","arguments":{"object":{"kind":"Resource","name":"worker"}}}}),
            &server,
        )
        .unwrap();
    let read = scene.credential_read();
    let setup = read["secret_read"]["run"].clone();
    scene
        .shell
        .submit(json!({"kind":"cancel","invocation":setup}), &server)
        .unwrap();
    scene
        .shell
        .complete(read["id"].as_str().unwrap(), 1, value(MARKER), &server)
        .unwrap();
    drop(ticket);
    assert!(taken().is_empty());
    assert_eq!(scene.shell.staged_credentials(), 0);
    assert!(server.starts.lock().unwrap().is_empty());
    scene.no_marker(MARKER, &[]);
}

// §3.4.3: with two repositories, the first credential read waits staged,
// with no capability, until the second ends; when the second fails, the
// first is destroyed and nothing reaches the enforcer.
#[test]
fn a_later_failed_read_destroys_the_staged_credential() {
    let mut docs = standard();
    docs.extend(repository_doc(
        "mirror",
        "https://code.example.org/team/mirror.git",
        json!({"kind":"Resource","name":"fixture-secret"}),
    ));
    docs.push(conduit(
        "checkout-mirror",
        "read-repository",
        "worker",
        "mirror",
    ));
    docs.push(conduit(
        "mirror-credential",
        "secret-read",
        "mirror",
        "fixture-secret",
    ));
    let scene = Scene::new(
        true,
        docs,
        &[
            "checkout",
            "checkout-mirror",
            "source-credential",
            "mirror-credential",
        ],
    );
    let server = StoreServer::new(&scene.shell, Reply::Defer);
    let ticket = scene
        .shell
        .begin(
            json!({"kind":"invoke","request":{"identity":{"kind":"object","id":scene.root},
                "tool":"demo.set-up.v1","arguments":{"object":{"kind":"Resource","name":"worker"}}}}),
            &server,
        )
        .unwrap();
    let outcome = format!("{}outcome", scene.shell.context.meta_prefix);
    let first = server.reads.lock().unwrap()[0]["invocation"].clone();
    scene
        .shell
        .complete(
            first.as_str().unwrap(),
            1,
            json!({"kind":"result","result":{"content":[],"isError":false,
                "structuredContent":{"value":MARKER},"_meta":{outcome.clone():"succeeded"}}}),
            &server,
        )
        .unwrap();
    assert_eq!(
        scene.shell.staged_credentials(),
        1,
        "staged, not handed over"
    );
    assert!(taken().is_empty());
    let reads = server.reads.lock().unwrap().clone();
    assert_eq!(reads.len(), 2);
    scene
        .shell
        .complete(
            reads[1]["invocation"].as_str().unwrap(),
            1,
            json!({"kind":"result","result":{"content":[{"type":"text","text":"no such entry"}],
                "isError":true,"_meta":{outcome:"failed"}}}),
            &server,
        )
        .unwrap();
    let reply = ticket.wait().unwrap();
    scene.blocked(&server, &reply, "SEC-010");
    scene.no_marker(MARKER, &[&reply]);
}

// ---------------------------------------------------------------------------
// Autoref selects the fallback only when the probed trait is absent.
mod verify_probe {
    use std::marker::PhantomData;
    pub struct Probe<T>(pub PhantomData<T>);
    pub trait IsClone {
        fn clone_impl(&self) -> bool {
            true
        }
    }
    impl<T: Clone> IsClone for Probe<T> {}
    pub trait NotClone {
        fn clone_impl(&self) -> bool {
            false
        }
    }
    impl<T> NotClone for &Probe<T> {}
    pub trait IsSer {
        fn ser_impl(&self) -> bool {
            true
        }
    }
    impl<T: serde::Serialize> IsSer for Probe<T> {}
    pub trait NotSer {
        fn ser_impl(&self) -> bool {
            false
        }
    }
    impl<T> NotSer for &Probe<T> {}
    pub trait IsDisplay {
        fn display_impl(&self) -> bool {
            true
        }
    }
    impl<T: std::fmt::Display> IsDisplay for Probe<T> {}
    pub trait NotDisplay {
        fn display_impl(&self) -> bool {
            false
        }
    }
    impl<T> NotDisplay for &Probe<T> {}
}

#[test]
fn verify_custody_types_cannot_be_cloned_serialized_or_displayed() {
    use std::marker::PhantomData;
    #[allow(unused_imports)]
    use verify_probe::{IsClone, IsDisplay, IsSer, NotClone, NotDisplay, NotSer, Probe};
    // Control: the probe detects Clone, Serialize and Display where they exist.
    assert!(Probe::<String>(PhantomData).clone_impl());
    assert!(Probe::<String>(PhantomData).ser_impl());
    assert!(Probe::<String>(PhantomData).display_impl());
    assert!(!(&Probe::<custody::Credential>(PhantomData)).clone_impl());
    assert!(!(&Probe::<custody::Credential>(PhantomData)).ser_impl());
    assert!(!(&Probe::<custody::Credential>(PhantomData)).display_impl());
    assert!(!(&Probe::<custody::Staged>(PhantomData)).clone_impl());
    assert!(!(&Probe::<custody::Staged>(PhantomData)).ser_impl());
    assert!(!(&Probe::<zeroize::Zeroizing<Vec<u8>>>(PhantomData)).ser_impl());
}

#[test]
fn verify_bound_is_bytes_not_chars_and_exact() {
    let ok = custody::Credential::bytes(zeroize::Zeroizing::new("a".repeat(custody::MAX_BYTES)));
    assert_eq!(ok.unwrap().len(), custody::MAX_BYTES);
    assert!(
        custody::Credential::bytes(zeroize::Zeroizing::new("a".repeat(custody::MAX_BYTES + 1)))
            .is_none()
    );
    // 4,097 two-byte characters: under the bound in chars, over it in bytes.
    let wide = "\u{e9}".repeat(custody::MAX_BYTES / 2 + 1);
    assert!(wide.chars().count() < custody::MAX_BYTES && wide.len() > custody::MAX_BYTES);
    assert!(custody::Credential::bytes(zeroize::Zeroizing::new(wide)).is_none());
    assert!(custody::Credential::bytes(zeroize::Zeroizing::new(String::new())).is_none());
}

// Exactly the bound through the shell is held and lent intact; one wide byte over is not.
#[test]
fn verify_exact_bound_through_the_shell() {
    let exact = "k".repeat(custody::MAX_BYTES);
    let scene = Scene::new(true, standard(), &["checkout", "source-credential"]);
    let server = StoreServer::new(&scene.shell, Reply::Value(exact.clone()));
    let reply = scene.set_up("worker", &server);
    assert_eq!(reply["isError"], false, "{reply}");
    let mut held = taken();
    assert_eq!(held.len(), 1);
    let mut credential = held.pop().unwrap();
    let start = credential.binding().start.clone().unwrap();
    credential.activate(&start, 3).unwrap();
    assert!(
        credential
            .lend(&start.instance, 3, |b| b == exact.as_bytes())
            .unwrap()
    );
    scene.no_marker(&exact, &[&reply]);

    let wide = "\u{e9}".repeat(custody::MAX_BYTES / 2 + 1);
    let scene = Scene::new(true, standard(), &["checkout", "source-credential"]);
    let server = StoreServer::new(&scene.shell, Reply::Value(wide.clone()));
    let reply = scene.set_up("worker", &server);
    scene.blocked(&server, &reply, "SEC-010");
    scene.no_marker(&wide, &[&reply]);
}

// activate and lend refuse every other Machine, epoch, Instance and generation,
// a repeated activation and anything after invalidation.
#[test]
fn verify_activation_and_lending_refuse_every_other_start() {
    let scene = Scene::new(true, standard(), &["checkout", "source-credential"]);
    let server = StoreServer::new(&scene.shell, Reply::Value(MARKER.into()));
    let reply = scene.set_up("worker", &server);
    assert_eq!(reply["isError"], false, "{reply}");
    let mut credential = taken().pop().unwrap();
    let start = credential.binding().start.clone().unwrap();
    let ok = |b: &[u8]| b == MARKER.as_bytes();
    let mut other_machine = start.clone();
    other_machine.machine = "00000000-0000-4000-8000-0000000000aa".into();
    let mut other_epoch = start.clone();
    other_epoch.epoch += 1;
    assert_eq!(
        credential.activate(&other_machine, 1).unwrap_err(),
        custody::Refusal::Mismatch
    );
    assert_eq!(
        credential.activate(&other_epoch, 1).unwrap_err(),
        custody::Refusal::Mismatch
    );
    assert_eq!(
        credential.lend(&start.instance, 1, ok).unwrap_err(),
        custody::Refusal::Pending
    );
    credential.activate(&start, 1).unwrap();
    assert_eq!(
        credential.activate(&start, 1).unwrap_err(),
        custody::Refusal::Mismatch
    );
    assert_eq!(
        credential.lend(&start.instance, 2, ok).unwrap_err(),
        custody::Refusal::Mismatch
    );
    assert!(credential.lend(&start.instance, 1, ok).unwrap());
    // A panic inside the lent closure leaves custody intact and usable only as bound.
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        credential.lend(&start.instance, 1, |_| panic!("enforcer panicked"))
    }));
    assert!(caught.is_err());
    assert!(credential.lend(&start.instance, 1, ok).unwrap());
    credential.invalidate();
    assert_eq!(
        credential.lend(&start.instance, 1, ok).unwrap_err(),
        custody::Refusal::Invalidated
    );
    assert_eq!(
        credential.activate(&start, 1).unwrap_err(),
        custody::Refusal::Invalidated
    );
    assert!(format!("{credential:?}").contains("[redacted]"));
}

// Two consumers of one repository: each credential is bound to its own start
// and cannot be activated or lent for the other's Instance.
#[test]
fn verify_two_consumers_get_separate_bindings_through_the_shell() {
    let mut docs = standard();
    docs.push(worker_doc("second"));
    docs.push(conduit(
        "checkout-second",
        "read-repository",
        "second",
        "source",
    ));
    let scene = Scene::new(
        true,
        docs,
        &["checkout", "checkout-second", "source-credential"],
    );
    let server = StoreServer::new(&scene.shell, Reply::Value(MARKER.into()));
    let first = scene.set_up("worker", &server);
    assert_eq!(first["isError"], false, "{first}");
    let second = scene.set_up("second", &server);
    assert_eq!(second["isError"], false, "{second}");
    assert_eq!(server.reads.lock().unwrap().len(), 2, "one read per start");
    let mut held = taken();
    assert_eq!(held.len(), 2);
    let mut b = held.pop().unwrap();
    let mut a = held.pop().unwrap();
    assert_eq!(a.binding().consumer, scene.id("worker"));
    assert_eq!(b.binding().consumer, scene.id("second"));
    assert_ne!(a.binding().attempt, b.binding().attempt);
    assert_eq!(a.binding().destinations[0].conduit, scene.id("checkout"));
    assert_eq!(
        b.binding().destinations[0].conduit,
        scene.id("checkout-second")
    );
    let sa = a.binding().start.clone().unwrap();
    let sb = b.binding().start.clone().unwrap();
    assert_ne!(sa.instance, sb.instance);
    assert_eq!(a.activate(&sb, 1).unwrap_err(), custody::Refusal::Mismatch);
    a.activate(&sa, 1).unwrap();
    b.activate(&sb, 1).unwrap();
    let ok = |x: &[u8]| x == MARKER.as_bytes();
    assert_eq!(
        a.lend(&sb.instance, 1, ok).unwrap_err(),
        custody::Refusal::Mismatch
    );
    assert_eq!(
        b.lend(&sa.instance, 1, ok).unwrap_err(),
        custody::Refusal::Mismatch
    );
    scene.no_marker(MARKER, &[&first, &second]);
}

// A store reply that reflects the value anywhere but structuredContent.value,
// or that puts a non-string there, leaks nothing and blocks the start.
#[test]
fn verify_reflected_or_malformed_payloads_never_escape() {
    let prefix = crate::boundary::context(&repository()).unwrap().meta_prefix;
    let outcome = format!("{prefix}outcome");
    let cases = [
        json!({"content":[{"type":"text","text":MARKER}],"isError":true,
            "_meta":{outcome.clone():"failed","echo":MARKER}}),
        json!({"content":[],"isError":false,"structuredContent":{"value":{"nested":MARKER}},
            "_meta":{outcome.clone():"succeeded"}}),
        json!({"content":[],"isError":false,"structuredContent":{"value":[MARKER]},
            "_meta":{outcome.clone():"succeeded"}}),
        json!({"content":[{"type":"text","text":MARKER}],"isError":false,
            "structuredContent":{"value":"ok-value","extra":MARKER},
            "_meta":{outcome.clone():"succeeded","echo":MARKER}}),
        json!({"content":[{"type":"text","text":MARKER}],"isError":false,
            "structuredContent":{"value":MARKER},"_meta":{outcome.clone():"failed"}}),
    ];
    for (n, result) in cases.into_iter().enumerate() {
        let scene = Scene::new(true, standard(), &["checkout", "source-credential"]);
        let server = StoreServer::new(&scene.shell, Reply::Raw(result));
        let reply = scene.set_up("worker", &server);
        assert_eq!(server.reads.lock().unwrap().len(), 1, "case {n}");
        assert!(server.starts.lock().unwrap().is_empty(), "case {n}");
        assert!(taken().is_empty(), "case {n}");
        assert_eq!(scene.shell.staged_credentials(), 0, "case {n}");
        scene.no_marker(MARKER, &[&reply]);
    }
}

// A cancel after one of two credentials is staged destroys it; a late value
// for the cancelled start reaches no one and nothing starts.
#[test]
fn verify_cancel_after_staging_destroys_custody() {
    let mut docs = standard();
    docs.extend(repository_doc(
        "mirror",
        "https://code.example.org/team/mirror.git",
        json!({"kind":"Resource","name":"fixture-secret"}),
    ));
    docs.push(conduit(
        "checkout-mirror",
        "read-repository",
        "worker",
        "mirror",
    ));
    docs.push(conduit(
        "mirror-credential",
        "secret-read",
        "mirror",
        "fixture-secret",
    ));
    let scene = Scene::new(
        true,
        docs,
        &[
            "checkout",
            "checkout-mirror",
            "source-credential",
            "mirror-credential",
        ],
    );
    let server = StoreServer::new(&scene.shell, Reply::Defer);
    let ticket = scene
        .shell
        .begin(
            json!({"kind":"invoke","request":{"identity":{"kind":"object","id":scene.root},
                "tool":"demo.set-up.v1","arguments":{"object":{"kind":"Resource","name":"worker"}}}}),
            &server,
        )
        .unwrap();
    let outcome = format!("{}outcome", scene.shell.context.meta_prefix);
    let ok = json!({"kind":"result","result":{"content":[],"isError":false,
        "structuredContent":{"value":MARKER},"_meta":{outcome.clone():"succeeded"}}});
    let first = server.reads.lock().unwrap()[0]["invocation"].clone();
    scene
        .shell
        .complete(first.as_str().unwrap(), 1, ok.clone(), &server)
        .unwrap();
    assert_eq!(scene.shell.staged_credentials(), 1);
    let setup = scene
        .shell
        .state()
        .unwrap()
        .invocations
        .iter()
        .find(|v| v["id"] == first)
        .unwrap()["secret_read"]["run"]
        .clone();
    scene
        .shell
        .submit(json!({"kind":"cancel","invocation":setup}), &server)
        .unwrap();
    assert_eq!(
        scene.shell.staged_credentials(),
        0,
        "cancel left custody staged"
    );
    let reads = server.reads.lock().unwrap().clone();
    if reads.len() > 1 {
        scene
            .shell
            .complete(reads[1]["invocation"].as_str().unwrap(), 1, ok, &server)
            .unwrap();
    }
    drop(ticket);
    assert!(taken().is_empty());
    assert_eq!(scene.shell.staged_credentials(), 0);
    assert!(server.starts.lock().unwrap().is_empty());
    scene.no_marker(MARKER, &[]);
}

// The repository changes (a new revision, or another secret Resource) while
// the read is out: the start is blocked and nothing is held.
#[test]
fn verify_referrer_change_while_reading_blocks_the_start() {
    for change in [0, 1] {
        let scene = Scene::new(true, standard(), &["checkout", "source-credential"]);
        let mut server = StoreServer::new(&scene.shell, Reply::Value(MARKER.into()));
        server.on_read = Some(if change == 0 {
            |shell: &Shell| {
                let writer = shell.writer.lock().unwrap();
                let mut stored = writer.store.read().unwrap();
                let source = stored
                    .state
                    .objects
                    .iter_mut()
                    .find(|o| o["name"] == "source" && o.get("spec").is_none())
                    .unwrap();
                source["revision"] = json!("changed-revision");
                writer.store.write(&stored).unwrap();
            }
        } else {
            |shell: &Shell| {
                let writer = shell.writer.lock().unwrap();
                let mut stored = writer.store.read().unwrap();
                let source = stored
                    .state
                    .objects
                    .iter_mut()
                    .find(|o| o["name"] == "source" && o.get("spec").is_none())
                    .unwrap();
                source["config"]["credential"]["id"] =
                    json!("00000000-0000-4000-8000-0000000000bb");
                writer.store.write(&stored).unwrap();
            }
        });
        let reply = scene.set_up("worker", &server);
        assert_eq!(server.reads.lock().unwrap().len(), 1);
        scene.blocked(&server, &reply, "SEC-010");
        scene.no_marker(MARKER, &[&reply]);
    }
}

// A receiver that panics while taking custody leaves nothing staged, even
// with a second credential for the same start still in hand.
#[test]
fn verify_a_panicking_receiver_leaves_nothing_staged() {
    fn boom(_: custody::Credential) {
        panic!("receiver panicked");
    }
    let mut docs = standard();
    docs.extend(repository_doc(
        "mirror",
        "https://code.example.org/team/mirror.git",
        json!({"kind":"Resource","name":"fixture-secret"}),
    ));
    docs.push(conduit(
        "checkout-mirror",
        "read-repository",
        "worker",
        "mirror",
    ));
    docs.push(conduit(
        "mirror-credential",
        "secret-read",
        "mirror",
        "fixture-secret",
    ));
    let mut scene = Scene::new(
        true,
        docs,
        &[
            "checkout",
            "checkout-mirror",
            "source-credential",
            "mirror-credential",
        ],
    );
    scene.shell.credential_receiver(boom);
    let server = StoreServer::new(&scene.shell, Reply::Value(MARKER.into()));
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        scene.set_up("worker", &server)
    }));
    assert!(caught.is_err(), "the receiver ran");
    let staged = match scene.shell.writer.lock() {
        Ok(w) => w.staged.len(),
        Err(poisoned) => poisoned.into_inner().staged.len(),
    };
    assert_eq!(staged, 0);
}

// A duplicated completion of the successful read deposits nothing more.
#[test]
fn verify_a_repeated_completion_deposits_once() {
    let scene = Scene::new(true, standard(), &["checkout", "source-credential"]);
    let server = StoreServer::new(&scene.shell, Reply::Defer);
    let ticket = scene
        .shell
        .begin(
            json!({"kind":"invoke","request":{"identity":{"kind":"object","id":scene.root},
                "tool":"demo.set-up.v1","arguments":{"object":{"kind":"Resource","name":"worker"}}}}),
            &server,
        )
        .unwrap();
    let id = server.reads.lock().unwrap()[0]["invocation"]
        .as_str()
        .unwrap()
        .to_owned();
    let outcome = format!("{}outcome", scene.shell.context.meta_prefix);
    let ok = json!({"kind":"result","result":{"content":[],"isError":false,
        "structuredContent":{"value":MARKER},"_meta":{outcome:"succeeded"}}});
    scene.shell.complete(&id, 1, ok.clone(), &server).unwrap();
    let _ = scene.shell.complete(&id, 1, ok, &server);
    let reply = ticket.wait().unwrap();
    assert_eq!(taken().len(), 1);
    assert_eq!(scene.shell.staged_credentials(), 0);
    scene.no_marker(MARKER, &[&reply]);
}

// SEC-011/015: the old setup identifies the restart even when the repository's
// grant has closed. No request on that setup's authority can be resumed.
#[test]
fn restart_with_a_closed_grant_records_the_original_setup_without_serving() {
    let scene = Scene::new(true, standard(), &["checkout", "source-credential"]);
    let first = StoreServer::new(&scene.shell, Reply::Value(MARKER.into()));
    let reply = scene.set_up("worker", &first);
    assert_eq!(reply["isError"], false, "{reply}");
    let original = scene.credential_read();
    assert_eq!(taken().len(), 1);
    let closed = scene.invoke(
        "access.close.v1",
        json!({"conduit":"source-credential"}),
        &MissingExecutor,
    );
    assert_eq!(closed["isError"], false, "{closed}");
    scene.shell.boot().unwrap();
    let second = StoreServer::new(&scene.shell, Reply::Value(MARKER.into()));
    let result = scene
        .shell
        .submit(
            json!({"kind":"restart-resource","object":scene.id("worker")}),
            &second,
        )
        .unwrap();
    assert_eq!(result["outcome"], "unavailable", "{result}");
    assert_eq!(second.calls(), 0);
    assert!(second.starts.lock().unwrap().is_empty());
    assert!(taken().is_empty());
    let records = scene.records();
    let refused = records
        .iter()
        .rev()
        .find(|r| {
            r["type"] == "request-ended"
                && r["data"]["operation"] == format!("{CORE}#get-secret.v1")
        })
        .unwrap();
    let data = &refused["data"];
    assert_eq!(data["ruleId"], "ACC-001");
    assert_eq!(data["reason"], "refused");
    assert_ne!(data["invocation"], original["id"]);
    assert_eq!(data["caller"], scene.root);
    assert_eq!(data["setup"], original["serving"]);
    assert!(data.get("serving").is_none());
}

// The Runner completes store calls on its runtime, off the test thread.
#[test]
fn runner_keeps_read_filters_and_restart_attribution_and_stops_on_retirement() {
    use crate::runner::Runner;
    use std::{
        fs,
        io::Write,
        os::unix::fs::{DirBuilderExt, OpenOptionsExt},
        sync::Arc,
    };
    static RECEIVED: Mutex<Vec<custody::Credential>> = Mutex::new(Vec::new());
    const PACKAGE: &str = "example.org/conduit/secrets-file";
    let parent = super::temporary();
    let directory = parent.path().join("store");
    let secrets = parent.path().join("store-secrets");
    fs::DirBuilder::new().mode(0o700).create(&secrets).unwrap();
    let entry = secrets.join("marker");
    fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&entry)
        .unwrap()
        .write_all(MARKER.as_bytes())
        .unwrap();

    let open = || {
        let mut shell = Shell::open(&directory, context(false), crate::Config::default()).unwrap();
        shell.credential_receiver(|credential| RECEIVED.lock().unwrap().push(credential));
        Arc::new(shell)
    };
    let runner = |shell: &Arc<Shell>| {
        let guard = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("conduit");
        Runner::for_test(shell, guard).unwrap()
    };
    let shell = open();
    shell.submit(json!({"kind":"first-start","machine":crate::local_machine(Default::default()).unwrap()}), &MissingExecutor).unwrap();
    let root = super::actor(&shell, "root");
    let invoke = |tool: &str, arguments: Value| {
        json!({"kind":"invoke","request":{
        "identity":{"kind":"object","id":root},"tool":tool,"arguments":arguments}})
    };
    let object = |name: &str| json!({"object":{"kind":"Resource","name":name}});
    let (archive, digest) = super::secrets_tests::pack(&repository());
    crate::boundary::install_package(&shell, &repository(), &archive).unwrap();
    let mut p = project(standard());
    let manifest = &mut p["manifest"];
    manifest["packages"][PACKAGE] = json!({"version":"0.1.0","digest":format!("sha256:{digest}")});
    manifest["implementations"]
        .as_object_mut()
        .unwrap()
        .remove("store-exec");
    // This stdio fixture handles initialization. No worker tool should be called.
    let hook = format!("{CORE}#retire-hook.v1");
    manifest["implementations"]["worker-exec"] = json!({"implements":["#probe.v1",hook],
        "command":[std::env::current_exe().unwrap(),"--exact",
        "tests::secrets_tests::provider_closes_transport_on_read","--ignored","--nocapture"]});
    let docs = p["documents"].as_array_mut().unwrap();
    docs.retain(|d| d["metadata"]["name"] != "scripted-secret.v1");
    for d in docs {
        match d["metadata"]["name"].as_str() {
            Some("fixture-secret-t") => {
                d["spec"] =
                    json!({"type":format!("{PACKAGE}#file-secret.v1"),"config":{"entry":"marker"}})
            }
            Some("worker-t") => d["spec"]["implementation"] = json!({hook.clone():"#worker-exec"}),
            _ => {}
        }
    }
    super::secrets_tests::register(&shell, serde_json::from_value(p).unwrap(), &[MARKER]);
    let worker = id(&shell.state().unwrap(), "worker");
    let source = id(&shell.state().unwrap(), "source");
    let route = id(&shell.state().unwrap(), "source-credential");
    let first = runner(&shell);
    for input in [
        invoke("demo.set-up.v1", object("fixture-secret")),
        invoke("access.open.v1", json!({"conduit":"checkout"})),
        invoke("access.open.v1", json!({"conduit":"source-credential"})),
    ] {
        let reply = shell.submit(input, &first).unwrap();
        assert_eq!(reply["isError"], false, "{reply}");
    }

    // Neither the core Pool nor the file store advertises a project filter.
    // Inject separate requirements at their grants to exercise the actual
    // dispatch protocol. The file program declines any filter it receives.
    let filter = |shell: &Shell, on_read: bool| {
        let writer = shell.writer.lock().unwrap();
        let mut stored = writer.store.read().unwrap();
        let path = stored
            .state
            .objects
            .iter_mut()
            .find(|o| {
                if on_read {
                    o["id"] == route
                } else {
                    o["kind"] == "Conduit" && o["consumer"] == root && o["local_name"] == "demo"
                }
            })
            .unwrap();
        let requirement = json!({"requirement":"example.org/vectors/secret-reads#read-filter.v1",
            "arguments":{"label": if on_read {"read"} else {"setup"}}});
        path["requirements"]["limit"] = requirement.clone();
        writer.store.write(&stored).unwrap();
        requirement
    };
    let setup_filter = filter(&shell, false);
    let transitions = shell.trace_all();
    let reply = shell
        .submit(invoke("demo.set-up.v1", object("worker")), &first)
        .unwrap();
    assert_eq!(reply["isError"], false, "{reply}");
    let setup = &reply["_meta"][format!("{}invocation", shell.context.meta_prefix)];
    assert!(setup.is_string());
    *shell.trace.lock().unwrap() = None;
    assert!(transitions.lock().unwrap().iter().any(|t| {
        t.state
            .invocations
            .iter()
            .any(|v| v["id"] == *setup && v["filters"] == json!([setup_filter]))
    }));
    drop(transitions);
    let receive = |shell: &Shell, runner: &Runner, expected: &str| {
        let mut batch = std::mem::take(&mut *RECEIVED.lock().unwrap());
        assert_eq!(batch.len(), 1);
        let mut credential = batch.pop().unwrap();
        let start = credential.binding().start.clone().unwrap();
        assert_eq!(
            start.instance,
            runner
                .test_instance(worker.as_str().unwrap())
                .unwrap()
                .to_string()
        );
        assert_eq!(credential.binding().consumer, worker);
        assert_eq!(credential.binding().referrer, source);
        assert_eq!(credential.provenance().caller, root);
        assert_eq!(credential.provenance().parent, *setup);
        let state = shell.state().unwrap();
        let record = state
            .records
            .iter()
            .rev()
            .find(|r| {
                r["type"] == "request-ended"
                    && r["data"]["operation"] == format!("{CORE}#get-secret.v1")
            })
            .unwrap();
        let data = &record["data"];
        assert_eq!(data["outcome"], "succeeded");
        assert_eq!(data["invocation"], credential.provenance().read);
        assert_eq!(data["caller"], root);
        for r in state
            .records
            .iter()
            .filter(|r| r["data"]["invocation"] == data["invocation"])
        {
            assert_eq!(r["data"]["caller"], root);
            if credential.binding().attempt == *setup {
                assert_eq!(r["data"]["serving"], *setup);
                assert!(r["data"].get("setup").is_none());
            } else {
                assert_eq!(r["data"]["setup"], *setup);
                assert!(r["data"].get("serving").is_none());
            }
        }
        assert_eq!(data["consumer"], source);
        assert_eq!(data["conduit"], route);
        assert!(!serde_json::to_string(&*state).unwrap().contains(expected));
        assert_eq!(shell.staged_credentials(), 0);
        credential.activate(&start, 1).unwrap();
        assert!(
            credential
                .lend(&start.instance, 1, |v| v == expected.as_bytes())
                .unwrap()
        );
        credential.invalidate();
        (
            start.instance,
            data["invocation"].clone(),
            credential.binding().attempt.clone(),
        )
    };
    let (old, read, attempt) = receive(&shell, &first, MARKER);
    assert_eq!(attempt, *setup);
    // Lose the controller before the Runner can record a clean shutdown.
    drop(shell);
    drop(first);
    let fresh = "synthetic-restart-value";
    fs::write(&entry, fresh).unwrap();
    let shell = open();
    shell.boot().unwrap();
    let second = runner(&shell);
    let reply = shell
        .submit(json!({"kind":"restart-resource","object":worker}), &second)
        .unwrap();
    assert_eq!(reply["outcome"], "succeeded", "{reply}");
    let (new, reread, restart) = receive(&shell, &second, fresh);
    assert_ne!(new, old);
    assert_ne!(reread, read);
    assert_ne!(restart, attempt);

    // With no live Instance the retire hook needs a fresh start. Its read
    // carries only the read grant's filter. SEC-012 still runs the stop part.
    second.shutdown();
    drop(second);
    drop(shell);
    let shell = open();
    let third = runner(&shell);
    let read_filter = filter(&shell, true);
    let transitions = shell.trace_all();
    let since = shell.state().unwrap().records.len();
    let reply = shell
        .submit(invoke("demo.retire.v1", object("worker")), &third)
        .unwrap();
    assert_eq!(reply["isError"], true, "{reply}");
    let state = shell.state().unwrap();
    let records = &state.records[since..];
    let ended = records
        .iter()
        .find(|r| {
            r["type"] == "request-ended"
                && r["data"]["operation"] == format!("{CORE}#get-secret.v1")
        })
        .expect("retirement read");
    assert_eq!(ended["data"]["reason"], "unavailable");
    assert_eq!(ended["data"]["ruleId"], "ACC-014");
    assert_eq!(ended["data"]["restriction"], read_filter);
    *shell.trace.lock().unwrap() = None;
    assert!(transitions.lock().unwrap().iter().any(|t| {
        t.state.invocations.iter().any(|v| {
            v["id"] == ended["data"]["invocation"]
                && v["secret_read"]["phase"] == "dispatched"
                && v["filters"] == json!([read_filter])
        })
    }));
    drop(transitions);
    let settled = records
        .iter()
        .find(|r| r["data"]["action"] == "retirement-ended")
        .unwrap();
    assert_eq!(ended["data"]["serving"], settled["data"]["invocation"]);
    let parts = &settled["data"]["parts"];
    assert_eq!(parts[0]["name"], "hook");
    assert_eq!(parts[0]["outcome"], "unavailable");
    assert_eq!(parts[1]["name"], "stop");
    assert_eq!(parts[1]["outcome"], "succeeded");
    assert!(
        !records
            .iter()
            .any(|r| r["data"]["operation"] == hook || r["data"]["state"] == "starting")
    );
    assert_eq!(third.running_count(), 0);
    assert!(RECEIVED.lock().unwrap().is_empty());
    assert_eq!(shell.staged_credentials(), 0);
}

#[test]
fn the_first_refused_read_decides_even_when_a_later_rule_differs() {
    let mut docs = standard();
    docs.extend(repository_doc(
        "mirror",
        "https://code.example.org/team/mirror.git",
        json!({"kind":"Resource","name":"fixture-secret"}),
    ));
    docs.push(conduit(
        "checkout-mirror",
        "read-repository",
        "worker",
        "mirror",
    ));
    docs.push(conduit("other", "secret-read", "source", "fixture-secret"));
    let c = context(false);
    let state = register(
        &c,
        docs,
        &["checkout", "checkout-mirror", "source-credential", "other"],
    );
    let t = set_up(&c, &state, 11, "worker");
    let rules: Vec<_> = t
        .records
        .iter()
        .filter(|r| {
            r["type"] == "request-ended"
                && r["data"]["operation"] == format!("{CORE}#get-secret.v1")
        })
        .map(|r| &r["data"]["ruleId"])
        .collect();
    assert_eq!(rules.len(), 2);
    assert_ne!(rules[0], rules[1]);
    assert_eq!(run_part(&t)["diagnostics"][0]["ruleId"], *rules[0]);
    assert!(t.external_intents.is_empty());
}

#[test]
fn an_incomplete_repository_blocks_delivery_before_start() {
    let scene = Scene::new(true, standard(), &["checkout", "source-credential"]);
    let mut server = StoreServer::new(&scene.shell, Reply::Value(MARKER.into()));
    server.on_read = Some(|shell| {
        let writer = shell.writer.lock().unwrap();
        let mut stored = writer.store.read().unwrap();
        let source = stored
            .state
            .objects
            .iter_mut()
            .find(|o| o["name"] == "source" && o.get("spec").is_none())
            .unwrap();
        source["config"]["repository"] = json!("");
        writer.store.write(&stored).unwrap();
    });
    let reply = scene.set_up("worker", &server);
    scene.blocked(&server, &reply, "SEC-010");
    scene.no_marker(MARKER, &[&reply]);
}

#[test]
fn only_the_matching_core_read_can_release_a_value() {
    let success = json!({"type":"request-ended","data":{
        "operation":format!("{CORE}#get-secret.v1"),"invocation":"read","outcome":"succeeded"}});
    let accepts = |record| crate::Receivers::succeeded(&[record], "read", CORE);
    assert!(accepts(success.clone()));
    for (path, wrong) in [
        ("/type", "request-dispatched"),
        ("/data/operation", "example.org/other#get-secret.v1"),
        ("/data/invocation", "another"),
        ("/data/outcome", "unknown"),
    ] {
        let mut record = success.clone();
        *record.pointer_mut(path).unwrap() = json!(wrong);
        assert!(!accepts(record), "{path}");
    }
}

#[test]
fn only_the_exact_start_can_receive_the_batch() {
    let scene = Scene::new(true, standard(), &["checkout", "source-credential"]);
    let server = StoreServer::new(&scene.shell, Reply::Value(MARKER.into()));
    let reply = scene.set_up("worker", &server);
    assert_eq!(reply["isError"], false);
    let intent = server.starts.lock().unwrap()[0].clone();
    let state = scene.shell.state().unwrap();
    let read = scene.credential_read();
    drop(taken());
    for (field, value) in [
        ("operation", json!("example.org/foreign#start-instance.v1")),
        ("subject", scene.id("source")),
        ("instanceKey", Value::Null),
    ] {
        let mut staged = custody::Staged::default();
        staged.stage(
            custody::Credential::from_read(
                &state,
                read["id"].as_str().unwrap(),
                zeroize::Zeroizing::new(MARKER.to_owned()),
            )
            .unwrap(),
        );
        let mut wrong = intent.clone();
        wrong[field] = value;
        let result = staged.settle(
            &state,
            &scene.shell.context,
            std::iter::once(&wrong),
            Some(capture),
        );
        assert!(taken().is_empty(), "{field}");
        assert_eq!(staged.len(), 0);
        if field != "operation" {
            assert!(result.unwrap_err().contains("SEC-010"));
        }
    }
}

#[test]
fn malformed_annotations_make_even_a_client_value_unknown_without_retry() {
    for signed in [false, true] {
        let scene = Scene::new(true, standard(), &["checkout", "source-credential"]);
        let token = scene
            .shell
            .authority
            .admitted_client_token(&scene.root, "app", &scene.shell.config.controller_url)
            .unwrap();
        let value = if signed { token.as_str() } else { MARKER };
        let server = StoreServer::new(
            &scene.shell,
            Reply::Raw(json!({
                "content":[{"type":"text","text":"ack","annotations":{"audience":null}}],
                "isError":false,"structuredContent":{"value":value},
                "_meta":{format!("{}outcome",scene.shell.context.meta_prefix):"succeeded"}
            })),
        );
        let reply = scene.set_up("worker", &server);
        assert_eq!(server.reads.lock().unwrap().len(), 1);
        scene.blocked(&server, &reply, "SEC-010");
        assert_eq!(
            scene.read_records("request-ended", &scene.credential_read())[0]["data"]["outcome"],
            "unknown"
        );
        scene.no_marker(value, &[&reply]);
    }
}
