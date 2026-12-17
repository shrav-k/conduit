//! Placement through the public controller boundary, with scripted runner reports.
use super::{context, repository};
use conduit_controller::{Context, State, Transition, step};
use serde_json::{Value, json};
use std::fs;
fn data(file: &str) -> Value {
    serde_json::from_slice(&fs::read(repository().join("conduitd").join(file)).unwrap()).unwrap()
}
fn with_evidence(n: usize, mut inp: Value) -> Value {
    inp["evidence"] = json!({"time":format!("2026-12-10T10:{n:02}:00Z"),
    "ids":(0..250).map(|i|format!("00000000-0000-4000-a015-{n:06}{i:06}")).collect::<Vec<_>>(),
    "revisions":(0..60).map(|i|format!("r{n}-{i}")).collect::<Vec<_>>(),
    "suffixes":(0..60).map(|i|format!("{n:02}{i:03}")).collect::<Vec<_>>()});
    inp
}
fn go(c: &Context, s: &State, n: usize, inp: Value) -> Transition {
    step(s, serde_json::from_value(with_evidence(n, inp)).unwrap(), c)
        .unwrap_or_else(|e| panic!("step {n}: {e}"))
}
fn req(actor: &Value, tool: &str, args: Value) -> Value {
    json!({"kind":"invoke","request":{"identity":{"kind":"object","id":actor},"tool":tool,"arguments":args}})
}
fn root() -> Value {
    json!("00000000-0000-4000-8000-000000000005")
}
fn first_input() -> Value {
    data("../conformance/conventions/machines/registered-not-ready/case.yaml")["steps"][0]["input"]
        .clone()
}
fn first() -> (Context, State) {
    let c = context();
    let input = first_input();
    let s = step(
        &State::default(),
        serde_json::from_value(input).unwrap(),
        &c,
    )
    .unwrap()
    .state;
    (c, s)
}
pub(super) fn provider_project() -> Value {
    let spec = conduit_loader::Specification::read(&repository().join("spec")).unwrap();
    let mut project = crate::boundary::project(
        &super::fixtures::cases().join("conventions/secret-reads/project"),
        &spec,
    )
    .unwrap();
    // SEC-005 stores have no Instance. Exercise launch and recovery with
    // a separate native provider in the same Pool as the read fixture.
    let base = "crates/conduitd/tests/fixtures/cases/conventions/setup/review-relative-provider";
    let manifest = data(&format!("{base}/manifest.json"));
    let docs = data(&format!("{base}/documents.json"));
    project.manifest.as_mut().unwrap()["implementations"]["provider-server"] =
        manifest["implementations"]["provider-server"].clone();
    let mut provider = docs[5].clone();
    provider["metadata"]["name"] = json!("fixture-provider");
    provider["owner"] = json!("demo");
    let mut template = docs[4].clone();
    template["metadata"]["name"] = json!("fixture-provider-t");
    provider["from"] = json!("fixture-provider-t");
    project
        .documents
        .extend([docs[3].clone(), template, provider]);
    json!({"manifest":project.manifest,"documents":project.documents})
}
fn fixture() -> (Context, State, Value) {
    let (c, s) = first();
    let t = go(
        &c,
        &s,
        1,
        req(&root(), "management.register.v1", provider_project()),
    );
    assert_eq!(t.reply["isError"], false, "{}", t.reply);
    let worker = t
        .state
        .objects
        .iter()
        .find(|o| o["name"] == "fixture-provider")
        .unwrap()["id"]
        .clone();
    let store = go(&c, &t.state, 0, store_setup());
    assert_eq!(store.reply["isError"], false, "{}", store.reply);
    assert!(store.external_intents.is_empty());
    (c, store.state, worker)
}
fn store_setup() -> Value {
    req(
        &root(),
        "demo.set-up.v1",
        json!({"object":{"kind":"Resource","name":"fixture-secret"}}),
    )
}
fn report(id: &Value, r: Value) -> Value {
    json!({"kind":"setup-report","invocation":id,"report":r})
}
fn stopped(id: &Value) -> Value {
    report(id, json!({"kind":"inspect-run","state":"stopped"}))
}
fn setup(who: &Value, key: &str) -> Value {
    let mut req = req(
        who,
        "demo.set-up.v1",
        json!({"object":{"kind":"Resource","name":"fixture-provider"}}),
    );
    req["key"] = json!(key);
    req
}
fn run(c: &Context, s: &State, n: usize, who: &Value, key: &str, outcome: &str) -> (State, Value) {
    let inspect = go(c, s, n, setup(who, key));
    assert_eq!(
        inspect.external_intents.len(),
        1,
        "inspect {n}: {}",
        inspect.reply
    );
    let id = &inspect.external_intents[0]["invocation"];
    let launch = go(c, &inspect.state, n + 1, stopped(id));
    assert_eq!(
        launch.external_intents.len(),
        1,
        "run {n}: {}",
        launch.reply
    );
    let t = go(
        c,
        &launch.state,
        n + 2,
        report(id, json!({"kind":"run","outcome":outcome})),
    );
    assert_eq!(
        t.state.invocations.iter().find(|v| v["id"] == *id).unwrap()["state"],
        outcome,
        "finish {n}: {}",
        t.reply
    );
    (t.state, id.clone())
}
fn reload(s: &State) -> State {
    let dir = super::temporary();
    let open = || crate::store_checks::open_store(dir.path()).unwrap();
    open()
        .write(&super::Stored {
            state: s.clone(),
            ..Default::default()
        })
        .unwrap();
    let recovered = open().read().unwrap().state;
    assert_eq!(recovered.invocations, s.invocations);
    recovered
}

fn restart(c: &Context, s: &State, w: &Value) -> Transition {
    let recovered = go(c, &reload(s), 20, json!({"kind":"recover"}));
    sweep_stopped(c, &recovered.state, w, 21)
}
fn sweep_stopped(c: &Context, s: &State, w: &Value, n: usize) -> Transition {
    let sweep = go(c, s, n, json!({"kind":"restart-resource","object":w}));
    if sweep.external_intents.is_empty() {
        return sweep;
    }
    assert_eq!(sweep.external_intents.len(), 1);
    let inspect = &sweep.external_intents[0];
    assert!(
        inspect["operation"]
            .as_str()
            .unwrap()
            .ends_with("#inspect-run.v1")
    );
    go(c, &sweep.state, n + 1, stopped(&inspect["invocation"]))
}
fn placement(t: &Transition) -> &Value {
    &t.records
        .iter()
        .find(|r| r["type"] == "access-decision" && r["data"].get("placement").is_some())
        .unwrap_or_else(|| panic!("no decision {}", t.reply))["data"]
}
#[test]
fn tier_one_setup_preserves_the_supplied_reference() {
    let (c, s, w) = fixture();
    let (s, y) = authored(&c, &s);
    let t = go(
        &c,
        &s,
        5,
        req(
            &root(),
            "access.close.v1",
            json!({"conduit":"sender-local"}),
        ),
    );
    assert_eq!(t.reply["isError"], false);
    let s = t.state;
    let input = setup(&y, "test");
    let named = &input["request"]["arguments"]["object"];
    let inspect = go(&c, &s, 6, input.clone());
    assert_eq!(inspect.external_intents.len(), 1, "{}", inspect.reply);
    let t = go(
        &c,
        &inspect.state,
        7,
        stopped(&inspect.external_intents[0]["invocation"]),
    );
    assert_eq!(placement(&t)["ruleId"], "CON-036");
    let d = t.reply["structuredContent"]["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["ruleId"] == "CON-036")
        .unwrap();
    let r = &d["properties"]["refusal"];
    assert_eq!(r["tier"], 1);
    assert_eq!(placement(&t)["refusalTier"], r["tier"]);
    assert_eq!(d["properties"]["machine"], "local");
    assert!(
        d["message"]["text"]
            .as_str()
            .unwrap()
            .contains("listing github.com/shrav-k/conduit/core#set-up.v1")
    );
    assert!(
        !r["named"].to_string().contains(w.as_str().unwrap())
            && r["named"]["objects"].as_array().unwrap().contains(named),
        "supplied {named}, tier 1 {r}"
    );
}
fn completed(v: &Value, result: Value) -> Value {
    json!({"kind":"complete","invocation":v,"attempt":1,"completion":{"kind":"result","result":result}})
}
fn disclose(c: &Context, v: &Value) -> Value {
    completed(
        v,
        json!({"capabilities":{"extensions":{format!("{}implementation-interface",c.meta_prefix):{"revision":"v0"}}}}),
    )
}
fn discover_read(c: &Context, s: &State, n: usize) -> Transition {
    let mut input = setup(&root(), "consumer");
    input["request"]["arguments"]["object"]["name"] = json!("consumer");
    let t = go(c, s, n, input);
    assert_eq!(t.external_intents.len(), 1, "{}", t.reply);
    go(
        c,
        &t.state,
        n + 1,
        stopped(&t.external_intents[0]["invocation"]),
    )
}
// Preserve the outstanding read waiter's placement checks separately from
// SEC-005 store discovery. Only the runnable provider has a restart ledger.
fn consumer_setup(c: &Context, s: &State, n: usize) -> Transition {
    let mut t = discover_read(c, s, n);
    assert_eq!(t.external_intents.len(), 1, "{}", t.reply);
    let discovery = t.external_intents.pop().unwrap();
    assert_eq!(discovery["call"]["method"], "server/discover");
    let provider = s
        .objects
        .iter()
        .find(|o| o["name"] == "fixture-provider")
        .unwrap();
    let mut evidence: conduit_controller::Evidence =
        serde_json::from_value(with_evidence(n + 1, json!({}))["evidence"].clone()).unwrap();
    evidence
        .ids
        .retain(|id| !t.state.allocated_ids.contains(id));
    if !t
        .test_read_waiter(&evidence, c, &discovery["invocation"], &provider["id"])
        .unwrap()
    {
        t.external_intents.push(discovery);
    }
    t
}

fn assert_stopped_read(t: &Transition, read: &Value, rule: &str, remedy: &str) {
    assert!(
        t.external_intents.is_empty(),
        "{rule} dispatched another operation"
    );
    let ended: Vec<_> = t
        .records
        .iter()
        .filter(|r| r["type"] == "request-ended" && r["data"]["invocation"] == *read)
        .collect();
    assert_eq!(ended.len(), 1, "{rule}");
    assert_eq!(ended[0]["data"]["ruleId"], rule);
    let state = reload(&t.state);
    let v = state.invocations.iter().find(|v| v["id"] == *read).unwrap();
    let parent = state
        .invocations
        .iter()
        .find(|p| p["id"] == v["secret_read"]["run"])
        .unwrap();
    assert_ne!(parent["state"], "in-progress", "{rule}");
    assert!(parent.get("secret_reads").is_none(), "{rule}");
    assert!(t.reply.to_string().contains(remedy), "{rule}: {}", t.reply);
}

#[test]
fn secret_read_rechecks_placement_before_grants_after_discovery() {
    let (c, s, _) = fixture();
    let t = discover_read(&c, &s, 2);
    let read = &t.external_intents[0]["invocation"];
    let grant = &t
        .state
        .invocations
        .iter()
        .find(|v| v["id"] == *read)
        .unwrap()["conduit"];
    for stale in [true, false] {
        let mut s = reload(&t.state);
        s.objects
            .retain(|o| o["id"] != *grant && !(stale && o["local_name"] == "local"));
        let end = go(&c, &s, 4, disclose(&c, read));
        let reason = if stale { "INST-007" } else { "ACC-001" };
        assert_stopped_read(
            &end,
            read,
            reason,
            if stale { "CON-036" } else { "unavailable" },
        );
        assert!(!end.reply.to_string().contains("lease expired"));
    }
}

#[test]
fn secret_read_reports_restart_refusals_and_placement_remedies() {
    let (c, s, _) = fixture();
    let (s, _) = run(&c, &s, 2, &root(), "provider", "succeeded");
    let recovered = go(&c, &s, 5, json!({"kind":"recover"}));
    let t = consumer_setup(&c, &recovered.state, 6);
    let restart = &t.external_intents[0]["invocation"];
    let read = &t
        .state
        .invocations
        .iter()
        .find(|v| v["secret_read"]["restart"] == *restart)
        .unwrap()["id"];
    for (kind, rule, remedy) in [
        ("lease-expired", "ACC-001", "lease expired"),
        ("epoch-refused", "MCH-036", "instruction epoch"),
    ] {
        let end = go(
            &c,
            &reload(&t.state),
            8,
            report(restart, json!({"kind":kind})),
        );
        assert_stopped_read(&end, read, rule, remedy);
    }
    for rule in ["CON-036", "ACC-014", "ACC-039", "ACC-019", "ACC-034"] {
        // A failed earlier attempt retains only its placement diagnostic for waiters.
        let mut failed = t.state.clone();
        let attempt = failed
            .invocations
            .iter_mut()
            .find(|v| v["id"] == *restart)
            .unwrap();
        attempt["diagnostic"] = json!({"ruleId":rule});
        let end = go(
            &c,
            &reload(&failed),
            8,
            report(restart, json!({"kind":"run","outcome":"failed"})),
        );
        assert_stopped_read(
            &end,
            read,
            rule,
            "explicit provider setup with Machine permission",
        );
    }
}

#[test]
fn secret_read_reports_private_delivery_and_explicit_role_refusal_without_restart() {
    let (c, s, _) = fixture();
    let store = &s
        .objects
        .iter()
        .find(|o| o["name"] == "fixture-secret")
        .unwrap()["id"];
    let sweep = go(&c, &s, 2, json!({"kind":"restart-resource","object":store}));
    assert_eq!(sweep.reply["skipped"], true);
    assert!(sweep.external_intents.is_empty());
    let t = discover_read(&c, &s, 3);
    let read = &t.external_intents[0]["invocation"];
    let dispatch = go(&c, &t.state, 5, disclose(&c, read));
    for (completion, rule, remedy) in [
        (
            json!({"kind":"no-receiver"}),
            "SEC-025",
            "no private launch receiver",
        ),
        (
            json!({"kind":"client-token","result":{"value":"withheld-marker"}}),
            "CLT-002",
            "a client credential cannot be delivered",
        ),
        (json!({"kind":"lease-expired"}), "ACC-001", "lease expired"),
    ] {
        let input =
            json!({"kind":"complete","invocation":read,"attempt":1,"completion":completion});
        let end = go(&c, &reload(&dispatch.state), 6, input);
        assert_stopped_read(&end, read, rule, remedy);
        if rule != "ACC-001" {
            assert!(end.reply.to_string().contains("TEST_VALUE"));
        }
        assert!(
            !serde_json::to_string(&end)
                .unwrap()
                .contains("withheld-marker")
        );
    }
}

#[test]
fn rec002_reread_names_the_setup() {
    let (c, s, _) = fixture();
    let (s, _) = run(&c, &s, 2, &root(), "provider", "succeeded");
    let t = discover_read(&c, &s, 5);
    let k = placement(&t)["setup"].clone();
    let w = placement(&t)["object"].clone();
    let read = &t.external_intents[0]["invocation"];
    let d = go(&c, &t.state, 7, disclose(&c, read));
    assert_eq!(d.external_intents[0]["call"]["method"], "tools/call");
    let v = go(
        &c,
        &d.state,
        8,
        completed(
            read,
            json!({"content":[],"structuredContent":{"value":"synthetic"},"_meta":{format!("{}outcome",c.meta_prefix):"succeeded"}}),
        ),
    );
    assert_eq!(v.external_intents[0]["invocation"], k);
    let r = go(
        &c,
        &v.state,
        9,
        report(&k, json!({"kind":"run","outcome":"succeeded"})),
    );
    assert_eq!(r.reply["isError"], false);
    let sweep = go(
        &c,
        &r.state,
        10,
        json!({"kind":"restart-resource","object":w}),
    );
    let j = &sweep.external_intents[0]["invocation"];
    let b = go(&c, &sweep.state, 11, stopped(j));
    let p = placement(&b);
    assert_eq!(p["setup"], k);
    assert!(p.get("serving").is_none());
    let rr = go(
        &c,
        &b.state,
        12,
        disclose(&c, &b.external_intents[0]["invocation"]),
    );
    let access = &rr
        .records
        .iter()
        .find(|r| {
            r["type"] == "access-decision"
                && r["data"]["operation"] == "github.com/shrav-k/conduit/core#get-secret.v1"
        })
        .unwrap()["data"];
    assert_eq!(access["consumer"], w);
    assert_eq!(
        access["serving"], k,
        "REC-002: read for setup {k} points at restart {j}"
    );
}
#[test]
fn login_pool_must_precede_placement() {
    let (c, s) = first();
    let dir = "crates/controller/tests/fixtures/cases/conventions/requests/login-resource-lapse";
    let manifest = data(&format!("{dir}/conduit.json"));
    let mut docs = data(&format!("{dir}/documents.json"));
    let register = |docs: &Value| {
        req(
            &root(),
            "management.register.v1",
            json!({"manifest":manifest,"documents":docs}),
        )
    };
    let t = go(&c, &s, 1, register(&docs));
    assert_eq!(t.reply["isError"], false, "{}", t.reply);
    let mut s = t.state;
    let pool = s
        .objects
        .iter()
        .find(|o| o["kind"] == "Pool" && o["name"] == "logins")
        .unwrap()["id"]
        .clone();
    s.objects
        .iter_mut()
        .find(|o| o["kind"] == "Conduit" && o["consumer"] == root() && o["target"] == pool)
        .unwrap()["operations"]
        .as_array_mut()
        .unwrap()
        .retain(|op| op != "github.com/shrav-k/conduit/core#register.v1");
    let d = docs.as_array_mut().unwrap();
    d.retain(conduit_controller::packages::contract);
    d.push(json!({"apiVersion":"github.com/shrav-k/conduit/v0","kind":"Agent","metadata":{"name":"candidate"},"from":"worker","machine":"local","owner":"workers"}));
    let control = go(&c, &s, 2, register(&docs));
    assert_eq!(
        control.reply["structuredContent"]["diagnostics"][0]["ruleId"], "ACC-033",
        "{}",
        control.reply
    );
    assert!(control.reply.to_string().contains("logins"));
    let grant = s
        .objects
        .iter()
        .find(|p| p["local_name"] == "local")
        .unwrap();
    let closed = go(
        &c,
        &s,
        3,
        req(&root(), "access.close.v1", json!({"conduit":grant["name"]})),
    );
    assert_eq!(closed.reply["isError"], false);
    let t = go(&c, &closed.state, 4, register(&docs));
    let bound = go(
        &c,
        &closed.state,
        4,
        json!({"kind":"register-project","snapshots":[],"builtin":c.builtin,"project":{"manifest":manifest,"documents":docs,"directory":null},
        "request":{"caller":root(),"sender":root(),"operation":"github.com/shrav-k/conduit/core#register.v1","conduit":"00000000-0000-4000-8000-000000000006","target":"00000000-0000-4000-8000-000000000003"}}),
    );
    for reply in [&t.reply, &bound.reply] {
        assert!(reply.to_string().contains("logins"), "{reply}");
    }
    let count = |t: &Transition| {
        t.records
            .iter()
            .filter(|r| r["type"] == "access-decision" && r["data"]["placement"].is_string())
            .count()
    };
    assert_eq!(
        json!([
            t.reply["structuredContent"]["diagnostics"][0]["ruleId"],
            count(&t),
            bound.reply["diagnostics"][0]["ruleId"],
            count(&bound)
        ]),
        json!(["ACC-033", 0, "ACC-033", 0]),
        "rule and placements, tool then project"
    );
}
#[test]
fn partial_placement_is_not_restart_evidence() {
    let (c, s, w) = fixture();
    let (s, k) = run(&c, &s, 2, &root(), "one", "succeeded");
    let t = restart(&c, &s, &w);
    assert_eq!(t.external_intents.len(), 1);
    let mut violations = vec![];
    for field in [
        "conduit",
        "conduitRevision",
        "target",
        "operation",
        "invocation",
        "setup",
        "placement",
    ] {
        let mut corrupt = s.clone();
        let p = &mut corrupt
            .invocations
            .iter_mut()
            .find(|v| v["id"] == k)
            .unwrap()["placement"];
        assert!(p.as_object_mut().unwrap().remove(field).is_some());
        let denied = restart(&c, &corrupt, &w);
        assert!(placement(&denied).get("setup").is_none());
        assert_eq!(
            denied.reply["diagnostics"][0]["properties"]["machine"],
            "local"
        );
        assert!(denied.reply.to_string().contains("explicit setup"));
        if !denied.external_intents.is_empty() || placement(&denied)["ruleId"] != "CON-036" {
            violations.push(field)
        }
    }
    assert!(
        violations.is_empty(),
        "restart permitted with these individual fields missing: {violations:?}"
    )
}
#[test]
fn keyed_placement_keeps_the_supplied_key() {
    let (c, s, _) = fixture();
    let inspect = go(&c, &s, 2, setup(&root(), "kept"));
    let id = &inspect.external_intents[0]["invocation"];
    let launch = go(&c, &inspect.state, 3, stopped(id));
    let p = placement(&launch);
    assert_eq!(p["invocation"], *id);
    assert!(
        inspect
            .records
            .iter()
            .any(|r| r["data"]["idempotencyKey"] == "kept" && r["data"]["invocation"] == *id)
    );
    assert_eq!(
        p["idempotencyKey"], "kept",
        "REC-002, access decision in the keyed invocation"
    );
}
#[test]
fn root_denial_identifies_authorizing_target_and_existing_paths() {
    let (c, mut s, w) = fixture();
    let grant = s
        .objects
        .iter_mut()
        .find(|g| g["local_name"] == "local")
        .unwrap();
    let machine = grant["target"].clone();
    grant["operations"] = json!([
        "github.com/shrav-k/conduit/core#inspect.v1",
        "github.com/shrav-k/conduit/core#list.v1"
    ]);
    let inspect = go(&c, &s, 2, setup(&root(), "test"));
    let denied = go(
        &c,
        &inspect.state,
        7,
        stopped(&inspect.external_intents[0]["invocation"]),
    );
    let d = denied.reply["structuredContent"]["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["ruleId"] == "CON-036")
        .unwrap();
    let r = &d["properties"]["refusal"];
    assert_eq!(r["tier"], 2);
    assert_eq!(r["exists"], true);
    assert_eq!(placement(&denied)["refusalTier"], r["tier"]);
    assert!(placement(&denied).get("conduits").is_none());
    assert_eq!(placement(&denied)["target"], machine);
    assert_eq!(placement(&denied)["object"], w);
    assert!(
        r["target"]["id"] == machine
            && r["conduits"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["as"] == "local"),
        "root cannot see its open inspect/list grant in {r}"
    );
}
#[test]
fn fresh_bounded_close_of_deleted_default_is_refused() {
    let (c, mut s) = first();
    let g = s
        .objects
        .iter()
        .find(|p| p["local_name"] == "local")
        .unwrap()
        .clone();
    s.objects
        .iter_mut()
        .find(|p| p["local_name"] == "access")
        .unwrap()["requirements"] = json!({"limit":{"requirement":"github.com/shrav-k/conduit/core#bound.v1","arguments":{"targets":[g["target"]],"operations":g["operations"]}}});
    let mut close = req(
        &root(),
        "access.close.v1",
        json!({"conduit":{"kind":"Conduit","name":g["name"]}}),
    );
    close["key"] = json!("first");
    let t = go(&c, &s, 1, close.clone());
    assert_eq!(t.reply["isError"], false, "{}", t.reply);
    let repeat = go(&c, &t.state, 2, close.clone());
    assert_eq!(repeat.reply["isError"], false, "{}", repeat.reply);
    close["key"] = json!("fresh");
    let denied = go(&c, &repeat.state, 3, close);
    assert_eq!(
        denied.reply["_meta"]["io.github.shrav-k.conduit/restriction"]["arguments"]["operations"],
        g["operations"]
    );
    assert_eq!(
        denied.reply["structuredContent"]["diagnostics"][0]["ruleId"], "ACC-029",
        "missing target cannot be covered by the bound: {}",
        denied.reply["_meta"]
    );
}
#[test]
fn incomplete_ledger_only_consumes_one_attempt_across_sweep_and_waiter() {
    let (c, s, w) = fixture();
    let (mut s, k) = run(&c, &s, 2, &root(), "provider", "succeeded");
    let v = s.invocations.iter_mut().find(|v| v["id"] == k).unwrap();
    v.as_object_mut().unwrap().remove("placement");
    v["setup"].as_object_mut().unwrap().remove("parts");
    let r = go(&c, &s, 5, json!({"kind":"recover"}));
    let sweep = go(
        &c,
        &r.state,
        6,
        json!({"kind":"restart-resource","object":w}),
    );
    assert_eq!(placement(&sweep)["ruleId"], "CON-036");
    assert!(sweep.external_intents.is_empty());
    let wait = consumer_setup(&c, &reload(&sweep.state), 7);
    assert!(wait.external_intents.is_empty());
    assert!(wait.reply.to_string().contains("CON-036"), "{}", wait.reply);
    let decisions: Vec<_> = wait
        .state
        .records
        .iter()
        .filter(|r| {
            r["type"] == "access-decision"
                && r["data"]["object"] == w
                && r["data"]["placement"].is_string()
                && r["data"]["ruleId"] == "CON-036"
        })
        .collect();
    assert_eq!(
        decisions.len(),
        1,
        "a marker with no proof must not fund two automatic attempts"
    );
}
#[test]
fn newer_unknown_start_must_not_borrow_old_proof() {
    let (c, s, w) = fixture();
    let (s, y) = authored(&c, &s);
    let (s, k) = run(&c, &s, 5, &root(), "one", "succeeded");
    let (s, unknown) = run(&c, &s, 8, &y, "uncertain", "unknown");
    let t = go(
        &c,
        &s,
        11,
        req(
            &root(),
            "access.close.v1",
            json!({"conduit":"sender-local"}),
        ),
    );
    assert_eq!(t.reply["isError"], false);
    let s = t.state;
    let t = restart(&c, &s, &w);
    assert!(
        t.external_intents.is_empty() && placement(&t)["ruleId"] == "CON-036",
        "unknown attempt {unknown} after successful {k}: {} starts, selected setup {}",
        t.external_intents.len(),
        placement(&t)["setup"]
    );
}
#[test]
fn marker_only_is_not_two_restarts() {
    let (c, s, w) = fixture();
    let inspect = go(&c, &s, 2, setup(&root(), "already-running"));
    let seen = go(
        &c,
        &inspect.state,
        3,
        report(
            &inspect.external_intents[0]["invocation"],
            json!({"kind":"inspect-run","state":"running"}),
        ),
    );
    assert_eq!(seen.reply["isError"], false);
    let (s, _) = run(&c, &seen.state, 4, &root(), "uncertain", "unknown");
    let r = go(&c, &s, 7, json!({"kind":"recover"}));
    let sweep = go(
        &c,
        &r.state,
        8,
        json!({"kind":"restart-resource","object":w}),
    );
    assert_eq!(placement(&sweep)["ruleId"], "CON-036");
    assert!(sweep.external_intents.is_empty());
    let wait = consumer_setup(&c, &reload(&sweep.state), 9);
    assert!(wait.external_intents.is_empty());
    assert!(wait.reply.to_string().contains("CON-036"), "{}", wait.reply);
    let decisions: Vec<_> = wait
        .state
        .records
        .iter()
        .filter(|r| {
            r["type"] == "access-decision"
                && r["data"]["object"] == w
                && r["data"]["placement"].is_string()
                && r["data"]["ruleId"] == "CON-036"
        })
        .collect();
    assert_eq!(
        decisions.len(),
        1,
        "a marker with no proof must not fund two automatic attempts"
    );
}
fn viewer_project() -> Value {
    let api = "github.com/shrav-k/conduit/v0";
    let docs = data("../conformance/conventions/machines/placed-objects/placed-documents.json");
    json!({"manifest":{"apiVersion":api,"address":"example.org/test/placement"},"documents":[
        docs[6],docs[7],
        {"apiVersion":api,"kind":"Conduit","metadata":{"name":"allow-setup"},"spec":{"protocol":"mcp","operations":["github.com/shrav-k/conduit/core#set-up.v1"]}},
        {"apiVersion":api,"kind":"Conduit","metadata":{"name":"sender-local"},"from":"#allow-setup","consumer":{"kind":"Interface","name":"viewer"},"target":{"kind":"Machine","name":"local"},"as":"local"},
        {"apiVersion":api,"kind":"Conduit","metadata":{"name":"sender-demo"},"from":"#allow-setup","consumer":{"kind":"Interface","name":"viewer"},"target":{"kind":"Pool","name":"demo"},"as":"demo"}
    ]})
}
fn authored(c: &Context, s: &State) -> (State, Value) {
    let t = go(
        c,
        s,
        2,
        req(&root(), "management.register.v1", viewer_project()),
    );
    assert_eq!(t.reply["isError"], false, "{}", t.reply);
    let mut s = t.state;
    let y = s.objects.iter().find(|o| o["name"] == "viewer").unwrap()["id"].clone();
    for (n, grant) in [(3, "sender-local"), (4, "sender-demo")] {
        let t = go(
            c,
            &s,
            n,
            req(&root(), "access.open.v1", json!({"conduit":grant})),
        );
        assert_eq!(t.reply["isError"], false, "{}", t.reply);
        s = t.state;
    }
    (s, y)
}
#[test]
fn actual_close_after_keyed_retry() {
    let (c, s, w) = fixture();
    let (s, y) = authored(&c, &s);
    let (s, k) = run(&c, &s, 5, &y, "retry", "failed");
    let (s, x) = run(&c, &s, 8, &root(), "other", "succeeded");
    let (s, k2) = run(&c, &s, 11, &y, "retry", "succeeded");
    assert_eq!(k, k2);
    assert_ne!(k, x);
    let t = go(
        &c,
        &s,
        14,
        req(
            &root(),
            "access.close.v1",
            json!({"conduit":"sender-local"}),
        ),
    );
    assert_eq!(t.reply["isError"], false, "{}", t.reply);
    assert!(!t.state.objects.iter().any(|p| p["name"] == "sender-local"));
    let t = restart(&c, &t.state, &w);
    let p = placement(&t);
    assert!(
        t.external_intents.is_empty()
            && p["consumer"] == y
            && p["setup"] == k
            && p["ruleId"] == "CON-036",
        "after real close: latest successful setup {k}, older {x}, starts {}, decision {p}",
        t.external_intents.len()
    );
}

#[test]
fn later_failed_setup_is_not_new_proof() {
    let (c, s, w) = fixture();
    let (s, y) = authored(&c, &s);
    let (s, k) = run(&c, &s, 5, &root(), "one", "succeeded");
    let (s, _) = run(&c, &s, 8, &y, "failed", "failed");
    let t = restart(&c, &s, &w);
    assert_eq!(placement(&t)["setup"], k);
    assert_eq!(t.external_intents.len(), 1);
}

#[test]
fn placement_own_runner_checks_again_after_identity_before_spawn() {
    use super::{
        Arc, BTreeMap, Execution, Executor, MissingExecutor, RunIdentity, Shell, local_machine,
    };
    use crate::runner::Runner;
    struct CloseBeforeSpawn<'a> {
        shell: &'a Shell,
        runner: Runner,
        close: Value,
    }
    impl Executor for CloseBeforeSpawn<'_> {
        fn builtin_runner(
            &self,
            intent: &Value,
            identity: Option<&RunIdentity>,
        ) -> super::Result<Execution> {
            if intent["operation"].as_str().unwrap().ends_with("#run.v1") {
                assert!(identity.is_some());
                let reply = self.shell.submit(self.close.clone(), &MissingExecutor)?;
                assert_eq!(reply["isError"], false, "{reply}");
            }
            self.runner.builtin_runner(intent, identity)
        }
    }
    let dir = super::temporary();
    let shell = Arc::new(super::open(&dir.path().join("store")));
    shell
        .submit(
            json!({"kind":"first-start","machine":local_machine(BTreeMap::new()).unwrap()}),
            &MissingExecutor,
        )
        .unwrap();
    let root = json!(super::actor(&shell, "root"));
    let reply = shell
        .submit(
            req(&root, "management.register.v1", provider_project()),
            &MissingExecutor,
        )
        .unwrap();
    assert_eq!(reply["isError"], false, "{reply}");
    let state = shell.state().unwrap();
    let grant = state
        .objects
        .iter()
        .find(|p| p["local_name"] == "local")
        .unwrap();
    let executor = CloseBeforeSpawn {
        shell: &shell,
        // Any spawn past the guard would fail distinctly from CON-036.
        runner: Runner::for_test(&shell, dir.path().join("absent-guard")).unwrap(),
        close: req(&root, "access.close.v1", json!({"conduit":grant["name"]})),
    };
    let reply = shell.submit(setup(&root, "own-runner"), &executor).unwrap();
    assert!(reply.to_string().contains("CON-036"), "{reply}");
    assert_eq!(executor.runner.running_count(), 0);
    let state = shell.state().unwrap();
    assert!(!state.objects.iter().any(|p| p["id"] == grant["id"]));
    let decision = state
        .records
        .iter()
        .find(|r| {
            r["type"] == "access-decision"
                && r["data"]["placement"].is_string()
                && r["data"]["idempotencyKey"] == "own-runner"
        })
        .unwrap();
    assert_eq!(decision["data"]["permitted"], true);
    assert!(state.records.iter().any(|r| r["type"] == "request-ended"
        && r["data"]["placement"] == decision["id"]
        && r["data"]["dispatched"] == false
        && r["data"]["ruleId"] == "CON-036"));
}

// Model a second Resource using the same provider as a runtime. The two
// waiter invocations themselves are always created by ordinary requests.
fn add_runtime_subject(s: &mut State, w: &Value) {
    let mut subject = s
        .objects
        .iter()
        .find(|o| o["name"] == "consumer")
        .unwrap()
        .clone();
    subject["id"] = json!("00000000-0000-4000-a015-000000000091");
    subject["name"] = json!("using-runtime");
    subject["runtime"] = w.clone();
    s.objects.push(subject);
}

fn call_waiter(c: &Context, s: &State, n: usize) -> Transition {
    let mut request = setup(&root(), "runtime");
    request["request"]["arguments"]["object"]["name"] = json!("using-runtime");
    go(c, s, n, request)
}

#[test]
fn denied_sweep_consumes_one_restart_for_real_call_and_read_after_reload() {
    let (c, s, w) = fixture();
    let (s, y) = authored(&c, &s);
    let (mut s, setup) = run(&c, &s, 5, &y, "provider", "succeeded");
    add_runtime_subject(&mut s, &w);
    let closed = go(
        &c,
        &s,
        8,
        req(
            &root(),
            "access.close.v1",
            json!({"conduit":"sender-local"}),
        ),
    );
    assert_eq!(closed.reply["isError"], false);
    let sweep = restart(&c, &closed.state, &w);
    assert_eq!(placement(&sweep)["setup"], setup);
    assert_eq!(placement(&sweep)["ruleId"], "CON-036");
    assert!(sweep.external_intents.is_empty());
    for call_first in [false, true] {
        let mut s = reload(&sweep.state);
        for (n, call) in [(23, call_first), (25, !call_first)] {
            let t = if call {
                call_waiter(&c, &s, n)
            } else {
                consumer_setup(&c, &s, n)
            };
            assert!(t.external_intents.is_empty());
            assert!(t.reply.to_string().contains("CON-036"), "{}", t.reply);
            assert!(!t.reply.to_string().contains("sender-local"));
            assert_eq!(
                t.state
                    .records
                    .iter()
                    .filter(|r| r["type"] == "access-decision"
                        && r["data"]["object"] == w
                        && r["data"]["placement"].is_string()
                        && r["data"]["permitted"] == false)
                    .count(),
                1
            );
            s = reload(&t.state);
        }
    }
}

#[test]
fn both_waiters_share_one_provider_restart_across_its_own_delayed_read() {
    let (c, s, w) = fixture();
    let (s, k) = run(&c, &s, 2, &root(), "provider", "succeeded");
    let mut s = go(&c, &s, 5, json!({"kind":"recover"})).state;
    add_runtime_subject(&mut s, &w);
    // Give the runtime a dependency on a second store. Clone the binding and grant.
    let mut backend = s
        .objects
        .iter()
        .find(|o| o["name"] == "fixture-secret")
        .unwrap()
        .clone();
    let store = backend["id"].clone();
    backend["id"] = json!("00000000-0000-4000-a015-000000000092");
    backend["name"] = json!("backend");
    let consumer = &s.objects.iter().find(|o| o["name"] == "consumer").unwrap()["id"];
    let mut path = s
        .objects
        .iter()
        .find(|o| {
            o["consumer"].get("id").unwrap_or(&o["consumer"]) == consumer
                && o["target"].get("id").unwrap_or(&o["target"]) == &store
        })
        .unwrap()
        .clone();
    path["id"] = json!("00000000-0000-4000-a015-000000000093");
    path["name"] = json!("backend-read");
    path["open"] = json!(true);
    path["state"] = json!("ready");
    path["consumer"] = w.clone();
    path["target"] = backend["id"].clone();
    s.objects.iter_mut().find(|o| o["id"] == w).unwrap()["config"] =
        json!({"source":{"kind":"Resource","id":backend["id"]}});
    s.objects.extend([backend, path]);
    s.invocations.iter_mut().find(|v| v["id"] == k).unwrap()["setup"]["item"]["item"]["environment"] =
        json!({"TEST_VALUE":"/source"});
    for call_first in [true, false] {
        let waiter = |s, n, call| {
            if call {
                call_waiter(&c, s, n)
            } else {
                consumer_setup(&c, s, n)
            }
        };
        let first = waiter(&s, 6, call_first);
        assert_eq!(first.external_intents.len(), 1, "{}", first.reply);
        let read = &first.external_intents[0]["invocation"];
        let d = go(&c, &first.state, 8, disclose(&c, read));
        assert_eq!(d.external_intents[0]["call"]["method"], "tools/call");
        let second = waiter(&d.state, 9, !call_first);
        assert!(second.external_intents.is_empty(), "{}", second.reply);
        let restarts: Vec<_> = second
            .state
            .invocations
            .iter()
            .filter(|v| v["provider_restart"]["spent"] == true)
            .collect();
        assert_eq!(restarts.len(), 1);
        let restart = &restarts[0]["id"];
        assert!(
            second
                .state
                .invocations
                .iter()
                .any(|v| &v["secret_read"]["restart"] == restart)
        );
        assert!(
            second
                .state
                .invocations
                .iter()
                .any(|v| &v["provider_wait"]["restart"] == restart)
        );
        blocked_setup(&c, &second.state, 11, &root());
        // Simulate a superseded source during the read, with the grant intact.
        let mut stale = second.state.clone();
        stale
            .invocations
            .iter_mut()
            .find(|v| v["id"] == k)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove("lastLaunch");
        let lost = go(
            &c,
            &stale,
            12,
            completed(
                read,
                json!({"content":[],"structuredContent":{"value":"synthetic"},"_meta":{format!("{}outcome",c.meta_prefix):"succeeded"}}),
            ),
        );
        assert!(lost.external_intents.is_empty());
        assert_eq!(
            lost.request_replies
                .iter()
                .filter(|r| r.reply.to_string().contains("CON-036"))
                .count(),
            2
        );
        assert!(lost.records.iter().any(|r| r["type"] == "request-ended"
            && r["data"]["placement"] == restarts[0]["placement"]["placement"]
            && r["data"]["dispatched"] == false));
        let grant = &second
            .state
            .objects
            .iter()
            .find(|o| o["local_name"] == "local")
            .unwrap()["name"];
        let closed = go(
            &c,
            &second.state,
            11,
            req(&root(), "access.close.v1", json!({"conduit":grant})),
        );
        assert_eq!(closed.reply["isError"], false);
        let end = go(
            &c,
            &closed.state,
            12,
            completed(
                read,
                json!({"content":[],"structuredContent":{"value":"synthetic"},"_meta":{format!("{}outcome",c.meta_prefix):"succeeded"}}),
            ),
        );
        assert!(end.external_intents.is_empty());
        assert_eq!(
            end.request_replies
                .iter()
                .filter(|r| r.reply.to_string().contains("CON-036"))
                .count(),
            2
        );
        assert!(end.records.iter().any(|r| r["type"] == "request-ended"
            && r["data"]["placement"] == restarts[0]["placement"]["placement"]
            && r["data"]["dispatched"] == false));
        assert!(
            !end.records
                .iter()
                .any(|r| r.to_string().contains("synthetic"))
        );
    }
}
fn close_viewer(c: &Context, s: &State, n: usize) -> State {
    let t = go(
        c,
        s,
        n,
        req(
            &root(),
            "access.close.v1",
            json!({"conduit":"sender-local"}),
        ),
    );
    assert_eq!(t.reply["isError"], false);
    assert!(!t.state.objects.iter().any(|o| o["name"] == "sender-local"));
    t.state
}
fn check_recovery(t: &Transition, earlier: &Value, later: &Value) {
    let p = placement(t);
    assert!(
        t.external_intents.is_empty() && p["ruleId"] == "CON-036" && p["setup"] != *earlier,
        "earlier {earlier}, later {later}, recovery issued {} intents, decision {p}",
        t.external_intents.len()
    );
    assert_eq!(
        t.records
            .iter()
            .filter(|r| r["type"] == "access-decision" && r["data"].get("placement").is_some())
            .count(),
        1
    );
}

#[test]
fn cancel_in_flight_cannot_restore_previous_sender() {
    let (c, s, w) = fixture();
    let (s, y) = authored(&c, &s);
    let (s, k) = run(&c, &s, 5, &root(), "earlier", "succeeded");
    let inspect = go(&c, &s, 8, setup(&y, "later"));
    let id = &inspect.external_intents[0]["invocation"];
    let launch = go(&c, &inspect.state, 9, stopped(id));
    assert_eq!(placement(&launch)["consumer"], y);
    assert_eq!(
        launch.external_intents[0]["operation"],
        format!("{}#run.v1", c.core_package)
    );
    let t = go(
        &c,
        &launch.state,
        10,
        json!({"kind":"cancel","invocation":id}),
    );
    assert_eq!(
        t.state.invocations.iter().find(|v| v["id"] == *id).unwrap()["state"],
        "unknown"
    );
    let s = close_viewer(&c, &t.state, 11);
    check_recovery(&restart(&c, &s, &w), &k, id);
}

// Use the provider fixture's manifest with a Resource under demo, so the daemon can sweep it.
fn runtime_fixture() -> (Context, State, Value, Value) {
    let (c, s, _) = fixture();
    let (s, y) = authored(&c, &s);
    let base = "crates/conduitd/tests/fixtures/cases/conventions/setup/review-relative-provider";
    let mut manifest = data(&format!("{base}/manifest.json"));
    manifest["implementations"]["relative"]["command"] = json!(["/fixture/program"]);
    let mut docs = data(&format!("{base}/documents.json"));
    docs[0]["spec"]["family"] = json!("Resource");
    docs[0]["spec"]["protocols"] = json!({"mcp":{}});
    docs[1]["kind"] = json!("Resource");
    docs[2]["kind"] = json!("Resource");
    docs[2]["owner"] = json!("demo");
    docs.as_array_mut().unwrap().pop();
    let t = go(
        &c,
        &s,
        5,
        req(
            &root(),
            "management.register.v1",
            json!({"manifest":manifest,"documents":docs}),
        ),
    );
    assert_eq!(t.reply["isError"], false, "{}", t.reply);
    let w = t.state.objects.iter().find(|o| o["name"] == "a").unwrap()["id"].clone();
    let inspect = go(
        &c,
        &t.state,
        6,
        req(
            &root(),
            "core.set-up.v1",
            json!({"object":{"kind":"Resource","name":"provider"}}),
        ),
    );
    assert_eq!(inspect.external_intents.len(), 1, "{}", inspect.reply);
    let setup = &inspect.external_intents[0]["invocation"];
    let run = go(&c, &inspect.state, 7, stopped(setup));
    assert_eq!(run.external_intents.len(), 1, "{}", run.reply);
    let t = go(
        &c,
        &run.state,
        8,
        report(setup, json!({"kind":"run","outcome":"succeeded"})),
    );
    assert_eq!(t.reply["isError"], false, "{}", t.reply);
    (c, t.state, w, y)
}
fn made(c: &Context, t: &Transition, n: usize) -> State {
    let intent = &t.external_intents[0];
    assert_eq!(intent["kind"], "provider-call");
    let r = go(
        c,
        &t.state,
        n,
        report(
            &intent["invocation"],
            json!({"kind":"provider-call-ready","operation":intent["operation"],"placement":intent["placement"]}),
        ),
    );
    assert_eq!(r.reply["accepted"], true, "{}", r.reply);
    r.state
}
fn runtime_launch(c: &Context, s: &State, n: usize, actor: &Value, key: &str) -> (State, Value) {
    let mut request = setup(actor, key);
    request["request"]["arguments"]["object"]["name"] = json!("a");
    let (launch, id) = runtime_queue(c, s, n, request);
    (made(c, &launch, n + 3), id)
}
fn runtime_queue(c: &Context, s: &State, n: usize, request: Value) -> (Transition, Value) {
    let actor = request["request"]["identity"]["id"].clone();
    let inspect = go(c, s, n, request);
    assert_eq!(inspect.external_intents.len(), 1, "{}", inspect.reply);
    let id = &inspect.external_intents[0]["invocation"];
    let launch = go(c, &made(c, &inspect, n + 1), n + 2, stopped(id));
    assert_eq!(placement(&launch)["consumer"], actor);
    assert_eq!(
        launch.external_intents[0]["operation"],
        format!("{}#run.v1", c.core_package)
    );
    (launch, id.clone())
}
fn bridge(kind: &str) {
    let (c, s, w, y) = runtime_fixture();
    let (s, k) = runtime_launch(&c, &s, 9, &root(), "earlier");
    let t = go(
        &c,
        &s,
        13,
        report(
            &k,
            json!({"kind":"run","outcome":"succeeded","url":"https://provider.test/mcp"}),
        ),
    );
    assert_eq!(t.reply["isError"], false, "{}", t.reply);
    let (s, later) = runtime_launch(&c, &t.state, 14, &y, "later");
    let t = go(
        &c,
        &s,
        18,
        report(
            &later,
            json!({"kind":kind,"operation":format!("{}#run.v1", c.core_package)}),
        ),
    );
    let v = t
        .state
        .invocations
        .iter()
        .find(|v| v["id"] == later)
        .unwrap();
    assert_eq!(v["setup"]["run_effect_observed"], true);
    assert_eq!(v["state"], "unknown");
    let s = close_viewer(&c, &t.state, 19);
    let recovered = go(&c, &reload(&s), 20, json!({"kind":"recover"}));
    let sweep = go(
        &c,
        &recovered.state,
        21,
        json!({"kind":"restart-resource","object":w}),
    );
    if sweep.external_intents.is_empty() {
        return check_recovery(&sweep, &k, &later);
    }
    let sweep = if sweep.external_intents[0]["kind"] == "builtin-runner" {
        let intent = &sweep.external_intents[0];
        assert_ne!(intent["subject"], w);
        assert_eq!(intent["operation"], format!("{}#run.v1", c.core_package));
        go(
            &c,
            &sweep.state,
            22,
            report(
                &intent["invocation"],
                json!({"kind":"run","outcome":"succeeded"}),
            ),
        )
    } else {
        sweep
    };
    assert_eq!(sweep.external_intents[0]["subject"], w);
    let t = go(
        &c,
        &made(&c, &sweep, 23),
        24,
        stopped(&sweep.external_intents[0]["invocation"]),
    );
    check_recovery(&t, &k, &later);
}
#[test]
fn run_then_bridge_uninitialized() {
    bridge("provider-bridge-uninitialized");
}
#[test]
fn run_then_endpoint_unproved() {
    bridge("provider-run-unproved");
}

fn blocked_setup(c: &Context, s: &State, n: usize, who: &Value) {
    let t = go(c, s, n, setup(who, "later"));
    assert!(t.external_intents.is_empty(), "{}", t.reply);
    assert!(t.reply.to_string().contains("conflict"), "{}", t.reply);
    assert_eq!(
        t.reply["structuredContent"]["diagnostics"][0]["ruleId"],
        "REV-014"
    );
}

// The competing request must wait for the inspection to settle. Even after it
// wins a new setup, an old observation cannot request a second run.
#[test]
fn later_launch_supersedes_pending_sweep() {
    let (c, s, w) = fixture();
    let (s, y) = authored(&c, &s);
    let (s, _) = run(&c, &s, 5, &root(), "earlier", "succeeded");
    let r = go(&c, &reload(&s), 8, json!({"kind":"recover"}));
    let sweep = go(
        &c,
        &r.state,
        9,
        json!({"kind":"restart-resource","object":w}),
    );
    assert_eq!(
        sweep.external_intents[0]["operation"],
        format!("{}#inspect-run.v1", c.core_package)
    );
    let sweep_id = &sweep.external_intents[0]["invocation"];
    blocked_setup(&c, &sweep.state, 10, &y);
    let end = go(
        &c,
        &sweep.state,
        11,
        json!({"kind":"cancel","invocation":sweep_id}),
    );
    assert_eq!(end.reply["outcome"], "unknown");
    let (s, _) = run(&c, &end.state, 12, &y, "later", "succeeded");
    let s = close_viewer(&c, &s, 15);
    let late = go(&c, &s, 16, stopped(sweep_id));
    assert_eq!(late.reply["ignored"], true);
    assert!(late.external_intents.is_empty());
}

#[test]
fn queued_sweep_run_loses_currency_on_new_success() {
    let (c, s, w) = fixture();
    let (s, y) = authored(&c, &s);
    let (s, k) = run(&c, &s, 5, &root(), "earlier", "succeeded");
    let launch = restart(&c, &s, &w);
    let intent = &launch.external_intents[0];
    let current = |s: &State| {
        conduit_controller::placement::current(s, &intent["invocation"], &w, &intent["placement"])
    };
    assert!(current(&launch.state));
    assert_eq!(placement(&launch)["setup"], k);
    blocked_setup(&c, &launch.state, 23, &y);
    let end = go(
        &c,
        &launch.state,
        24,
        json!({"kind":"cancel","invocation":intent["invocation"]}),
    );
    let (s, later) = run(&c, &end.state, 25, &y, "later", "succeeded");
    let s = close_viewer(&c, &s, 28);
    assert!(
        !current(&s),
        "queued sweep for {k} remained current after {later}"
    );
    let late = go(
        &c,
        &s,
        29,
        report(
            &intent["invocation"],
            json!({"kind":"run","outcome":"succeeded"}),
        ),
    );
    assert_eq!(late.reply["ignored"], true);
    assert!(late.external_intents.is_empty());
    let r = go(&c, &reload(&late.state), 30, json!({"kind":"recover"}));
    let sweep = go(
        &c,
        &r.state,
        31,
        json!({"kind":"restart-resource","object":w}),
    );
    let denied = go(
        &c,
        &sweep.state,
        32,
        stopped(&sweep.external_intents[0]["invocation"]),
    );
    assert_eq!(placement(&denied)["setup"], later);
    check_recovery(&denied, &k, &later);
}

#[test]
fn cancel_inspection_without_launch_keeps_previous_sender() {
    let (c, s, w) = fixture();
    let (s, y) = authored(&c, &s);
    let (s, k) = run(&c, &s, 5, &root(), "earlier", "succeeded");
    let inspect = go(&c, &s, 8, setup(&y, "later"));
    let id = &inspect.external_intents[0]["invocation"];
    let t = go(
        &c,
        &inspect.state,
        9,
        json!({"kind":"cancel","invocation":id}),
    );
    let s = close_viewer(&c, &t.state, 10);
    let t = restart(&c, &s, &w);
    assert_eq!(placement(&t)["setup"], k);
    assert_eq!(t.external_intents.len(), 1);
}

#[test]
fn interrupted_run_cannot_lend_older_authority_to_a_call_or_read() {
    let (c, s, w) = fixture();
    let (s, y) = authored(&c, &s);
    let (mut s, _) = run(&c, &s, 5, &root(), "earlier", "succeeded");
    add_runtime_subject(&mut s, &w);
    let inspect = go(&c, &s, 8, setup(&y, "later"));
    let id = &inspect.external_intents[0]["invocation"];
    let launch = go(&c, &inspect.state, 9, stopped(id));
    let cancelled = go(
        &c,
        &launch.state,
        10,
        json!({"kind":"cancel","invocation":id}),
    );
    let s = close_viewer(&c, &cancelled.state, 11);
    let r = go(&c, &reload(&s), 12, json!({"kind":"recover"}));
    for call_first in [true, false] {
        let mut s = r.state.clone();
        for (n, call) in [(13, call_first), (15, !call_first)] {
            let t = if call {
                call_waiter(&c, &s, n)
            } else {
                consumer_setup(&c, &s, n)
            };
            assert!(t.external_intents.is_empty(), "{}", t.reply);
            assert!(t.reply.to_string().contains("CON-036"), "{}", t.reply);
            s = t.state;
        }
        assert_eq!(
            s.invocations
                .iter()
                .filter(|v| v["object"] == w
                    && v["provider_restart"]["spent"] == true
                    && v["placement"]["ruleId"] == "CON-036")
                .count(),
            1
        );
    }
}

#[test]
fn loss_of_lease_during_a_run_cannot_restore_previous_sender() {
    let (c, s, w) = fixture();
    let (s, y) = authored(&c, &s);
    let (s, k) = run(&c, &s, 5, &root(), "earlier", "succeeded");
    let inspect = go(&c, &s, 8, setup(&y, "later"));
    let id = &inspect.external_intents[0]["invocation"];
    let launch = go(&c, &inspect.state, 9, stopped(id));
    let lost = go(
        &c,
        &launch.state,
        10,
        report(id, json!({"kind":"lease-expired"})),
    );
    assert!(!lost.state.invocations.iter().any(|v| v["id"] == *id));
    check_recovery(&restart(&c, &lost.state, &w), &k, id);
    // Older stores retained only the earlier link after this refusal.
    // The absence of a later invocation cannot establish a definite failure.
    let mut legacy = lost.state;
    let proof = &mut legacy
        .invocations
        .iter_mut()
        .find(|v| v["id"] == k)
        .unwrap()["lastLaunch"];
    assert_eq!(
        proof.as_object_mut().unwrap().remove("supersededBy"),
        Some(placement(&launch)["placement"].clone())
    );
    check_recovery(&restart(&c, &legacy, &w), &k, id);
}

#[test]
fn unrecorded_run_result_cannot_restore_previous_sender() {
    let (c, s, w) = fixture();
    let (s, y) = authored(&c, &s);
    let (s, k) = run(&c, &s, 5, &root(), "earlier", "succeeded");
    let inspect = go(&c, &s, 8, setup(&y, "later"));
    let id = &inspect.external_intents[0]["invocation"];
    let launch = go(&c, &inspect.state, 9, stopped(id));
    let lost = lose_run_result(&c, launch.state, id);
    check_recovery(&restart(&c, &lost, &w), &k, id);
}

fn lose_run_result(c: &Context, state: State, id: &Value) -> State {
    let input = with_evidence(10, report(id, json!({"kind":"run","outcome":"succeeded"})));
    let trial = step(&state, serde_json::from_value(input.clone()).unwrap(), c).unwrap();
    let fault = conduit_controller::RecordFault::from_trial(
        serde_json::from_value(input).unwrap(),
        &trial,
        false,
    )
    .unwrap();
    let lost = fault.step(state, c).unwrap();
    assert!(lost.reply.to_string().contains("REC-007"), "{}", lost.reply);
    lost.state
}

#[test]
fn explicit_setup_already_in_progress_blocks_recovery_in_either_waiter_order() {
    let (c, s, w) = fixture();
    let (s, y) = authored(&c, &s);
    let (mut s, _) = run(&c, &s, 5, &root(), "earlier", "succeeded");
    add_runtime_subject(&mut s, &w);
    let recovered = go(&c, &s, 8, json!({"kind":"recover"}));
    let inspect = go(&c, &recovered.state, 9, setup(&y, "later"));
    let id = &inspect.external_intents[0]["invocation"];
    let launch = go(&c, &inspect.state, 10, stopped(id));
    for phase in [&inspect, &launch] {
        let sweep = go(
            &c,
            &phase.state,
            11,
            json!({"kind":"restart-resource","object":w}),
        );
        assert!(sweep.external_intents.is_empty(), "{}", sweep.reply);
        assert_eq!(sweep.reply["skipped"], true);
        for call_first in [true, false] {
            let mut s = sweep.state.clone();
            for (n, call) in [(12, call_first), (14, !call_first)] {
                let t = if call {
                    call_waiter(&c, &s, n)
                } else {
                    consumer_setup(&c, &s, n)
                };
                assert!(t.external_intents.is_empty(), "{}", t.reply);
                assert!(
                    t.records.iter().any(|r| r["data"]["ruleId"] == "REV-014"),
                    "{}",
                    t.reply
                );
                if !call {
                    let read = &t
                        .state
                        .invocations
                        .iter()
                        .find(|v| v.get("secret_read").is_some())
                        .unwrap()["id"];
                    assert_stopped_read(&t, read, "REV-014", "already being set up or changed");
                }
                assert!(
                    !t.state
                        .invocations
                        .iter()
                        .any(|v| v["object"] == w && v.get("provider_restart").is_some())
                );
                s = t.state;
            }
        }
    }
}

#[test]
fn only_a_definite_non_start_releases_the_previous_proof() {
    let (c, s, w) = fixture();
    let (s, y) = authored(&c, &s);
    let (s, k) = run(&c, &s, 5, &root(), "earlier", "succeeded");
    let inspect = go(&c, &s, 8, setup(&y, "later"));
    let id = &inspect.external_intents[0]["invocation"];
    let launch = go(&c, &inspect.state, 9, stopped(id));
    for result in [
        json!({"kind":"placement-lost","placement":placement(&launch)["placement"]}),
        json!({"kind":"epoch-refused"}),
        json!({"kind":"lease-expired","notStarted":true}),
    ] {
        let end = go(&c, &launch.state, 10, report(id, result));
        let t = restart(&c, &end.state, &w);
        assert_eq!(placement(&t)["setup"], k);
        assert_eq!(t.external_intents.len(), 1);
    }
    // A *different* failed placement cannot lift the earlier uncertainty.
    let unknown = go(
        &c,
        &launch.state,
        10,
        json!({"kind":"cancel","invocation":id}),
    );
    let (s, _) = run(&c, &unknown.state, 11, &root(), "failed", "failed");
    check_recovery(&restart(&c, &s, &w), &k, id);
    let (s, next) = run(&c, &s, 14, &y, "explicit", "succeeded");
    let t = restart(&c, &s, &w);
    assert_eq!(placement(&t)["setup"], next);
    assert_eq!(placement(&t)["consumer"], y);
    assert_eq!(t.external_intents.len(), 1);
}

#[test]
fn provider_claim_separates_unsent_from_uncertain_runs() {
    let (c, s, w, y) = runtime_fixture();
    let (s, k) = runtime_launch(&c, &s, 9, &root(), "earlier");
    let t = go(
        &c,
        &s,
        13,
        report(
            &k,
            json!({"kind":"run","outcome":"succeeded","url":"https://provider.test/mcp"}),
        ),
    );
    let mut request = setup(&y, "later");
    request["request"]["arguments"]["object"]["name"] = json!("a");
    let (queued, later) = runtime_queue(&c, &t.state, 14, request);
    let id = &later;
    let sent = made(&c, &queued, 17);
    for (state, result, keep) in [
        (
            &queued.state,
            json!({"kind":"cancel","invocation":id}),
            true,
        ),
        (&sent, json!({"kind":"cancel","invocation":id}), false),
        (
            &sent,
            report(id, json!({"kind":"lease-expired","provider":"failed"})),
            true,
        ),
        (
            &sent,
            report(id, json!({"kind":"lease-expired","provider":"succeeded"})),
            false,
        ),
        (
            &sent,
            report(id, json!({"kind":"lease-expired","provider":"unknown"})),
            false,
        ),
    ] {
        let t = go(&c, state, 18, result);
        let r = go(&c, &reload(&t.state), 19, json!({"kind":"recover"}));
        let sweep = go(
            &c,
            &r.state,
            20,
            json!({"kind":"restart-resource","object":w}),
        );
        if keep {
            assert!(
                sweep
                    .decisions
                    .iter()
                    .any(|d| d.action == "restart-resource" && d.facts["setup"] == k)
            );
            assert_eq!(sweep.external_intents.len(), 1);
        } else {
            check_recovery(&sweep, &k, id);
        }
    }
}

#[test]
fn pending_restart_requires_the_same_launch_even_with_an_unchanged_grant() {
    let (c, s, w) = fixture();
    let (s, k) = run(&c, &s, 2, &root(), "original", "succeeded");
    let r = go(&c, &s, 5, json!({"kind":"recover"}));
    let sweep = go(
        &c,
        &r.state,
        6,
        json!({"kind":"restart-resource","object":w}),
    );
    let id = &sweep.external_intents[0]["invocation"];
    let launch = go(&c, &sweep.state, 7, stopped(id));
    let p = &placement(&launch)["placement"];
    assert!(conduit_controller::placement::current(
        &launch.state,
        id,
        &w,
        p
    ));
    // Simulate retry slot reuse. The new proof agrees with itself, but the
    // pending inspection and run still identify the previous placement.
    let replace = |mut s: State| {
        let v = s.invocations.iter_mut().find(|v| v["id"] == k).unwrap();
        v["placement"]["placement"] = json!("another-placement");
        v["lastLaunch"]["placement"] = json!("another-placement");
        s
    };
    let denied = go(&c, &replace(sweep.state.clone()), 8, stopped(id));
    assert!(denied.external_intents.is_empty());
    assert_eq!(placement(&denied)["ruleId"], "CON-036");
    let stale = replace(launch.state.clone());
    assert!(!conduit_controller::placement::current(&stale, id, &w, p));
    let late = go(
        &c,
        &stale,
        9,
        report(id, json!({"kind":"run","outcome":"succeeded"})),
    );
    assert!(late.external_intents.is_empty());
    assert_eq!(late.reply["outcome"], "unavailable");
    assert_eq!(late.reply["diagnostics"][0]["ruleId"], "CON-036");
    let original = late
        .state
        .invocations
        .iter()
        .find(|v| v["id"] == k)
        .unwrap();
    assert_eq!(original["secret_provider_run"], "restart-needed");
    assert!(original.get("secret_provider_launch").is_none());
}

// Each route gets the same recovered snapshot, so an earlier denial cannot
// consume the attempt and mask a later route's use of the wrong sender.
#[derive(Clone, Copy, Debug)]
enum Authority<'a> {
    Permit(&'a Value, &'a Value),
    Revoked(&'a Value, &'a Value),
    Unproven,
    NoRestart,
}

// Each row creates its own state or borrows an immutable snapshot. Let the
// test harness print the original panic, then summarize all failing rows.
fn check_rows<T>(
    rows: impl IntoIterator<Item = T>,
    name: impl Fn(&T) -> String,
    check: impl Fn(T),
) {
    let mut failures = vec![];
    for row in rows {
        let label = name(&row);
        eprintln!("{label} on {:?}", crate::store_checks::kind());
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| check(row))).is_err() {
            failures.push(label);
        }
    }
    assert!(failures.is_empty(), "failed rows: {}", failures.join(", "));
}

fn check_authority(c: &Context, s: &State, subject: &Value, expected: Authority<'_>) {
    check_rows(
        ["read", "call", "sweep"],
        |route| format!("{route}, {expected:?}"),
        |route| {
            let t = match route {
                "read" => consumer_setup(c, s, 31),
                "call" => {
                    let mut dependent = s.clone();
                    add_runtime_subject(&mut dependent, subject);
                    call_waiter(c, &dependent, 31)
                }
                "sweep" => sweep_stopped(c, s, subject, 31),
                _ => unreachable!(),
            };
            check_restart(&t, subject, expected, route);
        },
    );
}

fn check_restart(t: &Transition, subject: &Value, expected: Authority<'_>, route: &str) {
    let decisions: Vec<_> = t
        .records
        .iter()
        .filter(|r| {
            r["type"] == "access-decision"
                && r["data"]["object"] == *subject
                && r["data"]["placement"].is_string()
        })
        .map(|r| &r["data"])
        .collect();
    let runs = t
        .external_intents
        .iter()
        .filter(|i| {
            i["subject"] == *subject && i["operation"].as_str().unwrap().ends_with("#run.v1")
        })
        .count();
    let label = format!("{route}, {expected:?}");
    assert_eq!(
        runs,
        usize::from(matches!(expected, Authority::Permit(..))),
        "{label}"
    );
    if matches!(expected, Authority::NoRestart) {
        assert!(decisions.is_empty(), "{label}");
        return;
    }
    assert_eq!(decisions.len(), 1, "{label}");
    let d = decisions[0];
    assert_eq!(t.external_intents.len(), runs, "{label}");
    assert_eq!(d["permitted"], runs == 1, "{label}");
    if runs == 0 {
        assert_eq!(d["ruleId"], "CON-036", "{label}");
        assert_eq!(d["dispatched"], false, "{label}");
    } else {
        assert_eq!(
            t.external_intents[0]["placement"], d["placement"],
            "{label}"
        );
    }
    match expected {
        Authority::Permit(sender, setup) | Authority::Revoked(sender, setup) => {
            assert_eq!(&d["consumer"], sender, "{label}");
            assert_eq!(&d["caller"], sender, "{label}");
            assert_eq!(&d["setup"], setup, "{label}");
        }
        Authority::Unproven => {
            assert!(
                d.get("consumer").is_none() && d.get("setup").is_none(),
                "{label}"
            );
        }
        Authority::NoRestart => unreachable!(),
    }
}

// A sweep can restart a runtime-hosted Resource directly. Waiters normally
// request a restart only for a provider tracked by the built-in runner. Exercise
// them against the same persisted launches by marking availability only, without
// choosing a source, rewriting any proof, or changing the Machine grants.
fn runtime_routes(c: &Context, s: &State, subject: &Value, expected: Authority<'_>) {
    let snapshot = reload(s);
    check_rows(
        ["sweep", "call", "read"],
        |route| format!("{route}, {expected:?}"),
        |route| {
            let mut state = snapshot.clone();
            if route != "sweep" {
                for setup in state
                    .invocations
                    .iter_mut()
                    .filter(|v| v["object"] == *subject)
                {
                    setup["secret_provider_run"] = json!("asked");
                }
            }
            if route == "read" {
                // Model the original native provider for the pending read.
                let reader = state
                    .objects
                    .iter_mut()
                    .find(|o| o["id"] == *subject)
                    .unwrap();
                assert!(reader.as_object_mut().unwrap().remove("runtime").is_some());
            }
            let recovered = go(c, &state, 30, json!({"kind":"recover"}));
            // Bring back the underlying runtime independently. Its own placement
            // must never count as a decision or run for the subject.
            let provider = &state
                .objects
                .iter()
                .find(|o| o["name"] == "provider")
                .unwrap()["id"];
            let run = sweep_stopped(c, &recovered.state, provider, 31);
            let intent = &run.external_intents[0];
            assert_eq!(intent["subject"], *provider);
            assert_eq!(intent["kind"], "builtin-runner");
            let mut live = go(
                c,
                &run.state,
                33,
                report(
                    &intent["invocation"],
                    json!({"kind":"run","outcome":"succeeded"}),
                ),
            )
            .state;
            let (t, action) = match route {
                "sweep" => (
                    go(
                        c,
                        &live,
                        34,
                        json!({"kind":"restart-resource","object":subject}),
                    ),
                    "restart-resource",
                ),
                "call" => {
                    add_runtime_subject(&mut live, subject);
                    (call_waiter(c, &live, 34), "restart-provider-for-call")
                }
                "read" => (
                    consumer_setup(c, &live, 34),
                    "restart-secret-provider-for-read",
                ),
                _ => unreachable!(),
            };
            assert!(
                t.decisions
                    .iter()
                    .any(|d| d.action == action && d.facts["provider"] == *subject),
                "missing {action}: {}",
                t.reply
            );
            let t = if route == "sweep" && !t.external_intents.is_empty() {
                let inspect = &t.external_intents[0];
                assert_eq!(inspect["subject"], *subject);
                assert_eq!(
                    inspect["operation"],
                    format!("{}#inspect-run.v1", c.core_package)
                );
                go(c, &made(c, &t, 35), 36, stopped(&inspect["invocation"]))
            } else {
                t
            };
            check_restart(&t, subject, expected, route);
            if matches!(expected, Authority::Permit(..)) {
                if route == "read" {
                    assert_eq!(t.external_intents[0]["kind"], "builtin-runner");
                } else {
                    made(c, &t, 37);
                }
            }
        },
    );
}

#[test]
fn runtime_sender_authority() {
    use Authority::*;
    let (c, mut s, a, viewer) = runtime_fixture();
    // Use the runtime of Resource a for the provider shared by all three routes.
    let runtime = s.objects.iter().find(|o| o["id"] == a).unwrap()["runtime"].clone();
    let resource = s
        .objects
        .iter_mut()
        .find(|o| o["name"] == "fixture-provider")
        .unwrap();
    resource["runtime"] = runtime;
    let subject = resource["id"].clone();
    let root = root();
    let (first_launch, first) = runtime_queue(&c, &s, 9, setup(&root, "earlier"));
    let success = json!({"kind":"run","outcome":"succeeded","url":"https://provider.test/mcp"});
    let started = go(
        &c,
        &made(&c, &first_launch, 12),
        13,
        report(&first, success.clone()),
    );
    assert_eq!(started.reply["isError"], false, "{}", started.reply);
    let (queued, next) = runtime_queue(&c, &started.state, 14, setup(&viewer, "later"));
    let sent = made(&c, &queued, 17);
    let hold = |s: &State| {
        s.invocations.iter().find(|v| v["id"] == first).unwrap()["lastLaunch"]["supersededBy"]
            .clone()
    };
    assert!(hold(&queued.state).is_null());
    assert_eq!(hold(&sent), placement(&queued)["placement"]);
    let prior = Permit(&root, &first);
    let cancel = json!({"kind":"cancel","invocation":next});
    let run = |outcome: &str| report(&next, json!({"kind":"run","outcome":outcome}));
    let lapse = |outcome: &str| report(&next, json!({"kind":"lease-expired","provider":outcome}));
    let bridge = |kind: &str| {
        report(
            &next,
            json!({"kind":kind,"operation":format!("{}#run.v1",c.core_package)}),
        )
    };
    let protocol_error = |required| {
        run(crate::runner::test_run_outcome(
            json!({"kind":"protocol-error","code":-32021,"data":{"requiredCapabilities":required}}),
        ))
    };
    let rows = [
        ("cancel before claim", &queued.state, cancel.clone(), prior),
        ("cancel after claim", &sent, cancel, Unproven),
        ("claimed run failed", &sent, run("failed"), prior),
        (
            "performed nothing",
            &sent,
            protocol_error(json!({"sampling":{}})),
            prior,
        ),
        (
            "malformed -32021",
            &sent,
            protocol_error(json!({})),
            Unproven,
        ),
        ("expired, failed", &sent, lapse("failed"), prior),
        ("expired, succeeded", &sent, lapse("succeeded"), Unproven),
        ("expired, unknown", &sent, lapse("unknown"), Unproven),
        ("claimed run unknown", &sent, run("unknown"), Unproven),
        (
            "endpoint unproved",
            &sent,
            bridge("provider-run-unproved"),
            Unproven,
        ),
        (
            "bridge uninitialized",
            &sent,
            bridge("provider-bridge-uninitialized"),
            Unproven,
        ),
        (
            "claimed run succeeded",
            &sent,
            report(&next, success.clone()),
            Permit(&viewer, &next),
        ),
        (
            "success revoked",
            &sent,
            report(&next, success),
            Revoked(&viewer, &next),
        ),
    ];
    check_rows(
        rows,
        |row| row.0.to_owned(),
        |(_, state, input, expected)| {
            let mut result = go(&c, state, 18, input).state;
            if matches!(expected, Revoked(..)) {
                result = close_viewer(&c, &result, 19);
            }
            runtime_routes(&c, &result, &subject, expected);
        },
    );
}

#[test]
fn sender_authority_after_controller_restart() {
    let (c, s, w) = fixture();
    let (s, viewer) = authored(&c, &s);
    let root = root();
    let (s, first) = run(&c, &s, 5, &root, "first", "succeeded");
    let inspect = go(&c, &s, 8, setup(&viewer, "next"));
    let next = &inspect.external_intents[0]["invocation"];
    let launch = go(&c, &inspect.state, 9, stopped(next));
    let finish = |result| go(&c, &launch.state, 10, report(next, result)).state;
    let success = finish(json!({"kind":"run","outcome":"succeeded"}));
    let unknown = finish(json!({"kind":"run","outcome":"unknown"}));
    let (failed, _) = run(&c, &unknown, 11, &root, "failed", "failed");
    let (fresh, latest) = run(&c, &failed, 14, &viewer, "fresh", "succeeded");
    let crash = |launch| {
        go(
            &c,
            &success,
            11,
            json!({"kind":"builtin-secret-provider-exited","object":w,"launch":launch,"cause":"exited"}),
        )
        .state
    };
    use Authority::*;
    let prior = Permit(&root, &first);
    let current = Permit(&viewer, next);
    let reuse = go(
        &c,
        &inspect.state,
        9,
        report(next, json!({"kind":"inspect-run","state":"running"})),
    );
    // A new controller can restart a successfully recovered Resource again.
    // An interrupted or unsuccessful recovery leaves the attempt spent.
    let retry = restart(&c, &success, &w);
    let recovery = &retry.external_intents[0]["invocation"];
    let settle = |outcome| {
        go(
            &c,
            &retry.state,
            23,
            report(recovery, json!({"kind":"run","outcome":outcome})),
        )
        .state
    };
    let rows = [
        ("controller restart", s, prior),
        ("crash during inspection", inspect.state, prior),
        ("existing run observed", reuse.state, prior),
        (
            "crash with launch outstanding",
            launch.state.clone(),
            Unproven,
        ),
        (
            "placement veto",
            finish(json!({"kind":"placement-lost","placement":placement(&launch)["placement"]})),
            prior,
        ),
        (
            "epoch refused",
            finish(json!({"kind":"epoch-refused"})),
            prior,
        ),
        (
            "lapse before spawn",
            finish(json!({"kind":"lease-expired","notStarted":true})),
            prior,
        ),
        (
            "lapse with possible effect",
            finish(json!({"kind":"lease-expired"})),
            Unproven,
        ),
        (
            "definite failure",
            finish(json!({"kind":"run","outcome":"failed"})),
            prior,
        ),
        (
            "cancel after emission",
            go(
                &c,
                &launch.state,
                10,
                json!({"kind":"cancel","invocation":next}),
            )
            .state,
            Unproven,
        ),
        ("uncertain launch", unknown, Unproven),
        (
            "lost result",
            lose_run_result(&c, launch.state.clone(), next),
            Unproven,
        ),
        ("failed after uncertainty", failed, Unproven),
        (
            "fresh setup after uncertainty",
            fresh,
            Permit(&viewer, &latest),
        ),
        ("superseding launch", success.clone(), current),
        (
            "superseding launch revoked",
            close_viewer(&c, &success, 12),
            Revoked(&viewer, next),
        ),
        ("earlier process crash", crash(&first), current),
        ("current process crash", crash(next), NoRestart),
        ("crash during recovery", retry.state.clone(), NoRestart),
        ("failed recovery", settle("failed"), NoRestart),
        ("uncertain recovery", settle("unknown"), NoRestart),
        ("successful recovery", settle("succeeded"), current),
    ];
    check_rows(
        rows,
        |row| row.0.to_owned(),
        |(_, state, expected)| {
            let recovered = go(&c, &reload(&state), 30, json!({"kind":"recover"}));
            check_authority(&c, &recovered.state, &w, expected);
        },
    );
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Initialization {
    MissingGuard,
    GuardExecFailure,
    PrivateTransfer,
    Exit,
    Lapse,
}

// Supply only the synthetic peer's log path at the same boundary where the
// shell delivers bound values. The runner selects its real launch mode.
struct NativePeer {
    runner: crate::runner::Runner,
    log: std::path::PathBuf,
    private: bool,
}
impl crate::Executor for NativePeer {
    fn builtin_runner(
        &self,
        intent: &Value,
        identity: Option<&crate::RunIdentity>,
    ) -> crate::Result<crate::Execution> {
        let mut intent = intent.clone();
        if intent["operation"].as_str().unwrap().ends_with("#run.v1") {
            let mut inputs = &mut intent["inputs"];
            if self.private {
                inputs = &mut inputs["secrets"];
            }
            inputs["environment"] = json!({"TEST_GENERIC_LOG":self.log});
        }
        self.runner.builtin_runner(&intent, identity)
    }
}

fn native_authority(private: bool) {
    use Initialization::*;
    let exe = std::env::current_exe().unwrap();
    let mut project = provider_project();
    project["manifest"]["implementations"]["provider-server"]["command"] = json!([
        exe,
        "--exact",
        "runner::provider::generic_provider_tests::scripted_generic_provider",
        "--ignored",
        "--nocapture"
    ]);
    let root = root();
    let rows = [MissingGuard, GuardExecFailure, Exit, Lapse]
        .into_iter()
        .chain(private.then_some(PrivateTransfer));
    let check = |row| {
        let dir = super::temporary();
        let mut project = project.clone();
        if row == GuardExecFailure {
            project["manifest"]["implementations"]["provider-server"]["command"] =
                json!([dir.path().join("absent-program")]);
        }
        let path = dir.path().join("store");
        let shell = std::sync::Arc::new(super::open(&path));
        let input = first_input();
        shell
            .evidence
            .lock()
            .unwrap()
            .push_back(input["evidence"].clone());
        // Keep the fixture's object IDs. Each new shell supplies its own trust domain.
        shell
            .submit(
                json!({"kind":"first-start","machine":input["machine"]}),
                &crate::MissingExecutor,
            )
            .unwrap();
        for request in [
            req(&root, "management.register.v1", project.clone()),
            store_setup(),
            req(&root, "management.register.v1", viewer_project()),
            req(&root, "access.open.v1", json!({"conduit":"sender-local"})),
            req(&root, "access.open.v1", json!({"conduit":"sender-demo"})),
        ] {
            let reply = shell.submit(request, &crate::MissingExecutor).unwrap();
            assert_eq!(reply["isError"], false, "{reply}");
        }
        let viewer = json!(super::actor(&shell, "viewer"));
        let w = json!(super::actor(&shell, "fixture-provider"));
        let scripted = super::Scripted {
            replies: std::sync::Mutex::new(
                [
                    stopped(&Value::Null),
                    report(&Value::Null, json!({"kind":"run","outcome":"succeeded"})),
                ]
                .into(),
            ),
            directory: path.clone(),
            dispatched: Default::default(),
        };
        let reply = shell.submit(setup(&root, "first"), &scripted).unwrap();
        assert_eq!(reply["isError"], false, "{reply}");
        let first = shell
            .state()
            .unwrap()
            .invocations
            .iter()
            .find(|v| v["object"] == w && v["placement"]["started"] == true)
            .unwrap()["id"]
            .clone();
        let expected = match row {
            MissingGuard | GuardExecFailure => Authority::Permit(&root, &first),
            PrivateTransfer | Exit | Lapse => Authority::Unproven,
        };
        let guard = if row == MissingGuard {
            dir.path().join("absent")
        } else {
            exe.parent().unwrap().parent().unwrap().join("conduit")
        };
        let peer = NativePeer {
            runner: crate::runner::Runner::for_test(&shell, guard).unwrap(),
            log: dir.path().join("wire"),
            private,
        };
        if row == PrivateTransfer {
            peer.runner.interrupt_private_transfer();
        }
        fs::write(
            peer.log
                .with_extension(if row == Lapse { "hold" } else { "exit" }),
            "",
        )
        .unwrap();
        let initialized = || {
            fs::read(&peer.log)
                .ok()
                .and_then(|line| serde_json::from_slice::<Value>(&line).ok())
                .is_some_and(|request| request["method"] == "initialize")
        };
        let ticket = shell.begin(setup(&viewer, "native"), &peer).unwrap();
        if row == Lapse {
            crate::wait_support::until(
                "peer received initialize",
                std::time::Duration::from_secs(20),
                std::time::Duration::from_millis(10),
                initialized,
            );
            let state = shell.state().unwrap();
            let prior = state.invocations.iter().find(|v| v["id"] == first).unwrap();
            assert!(prior["lastLaunch"]["supersededBy"].is_string());
            assert!(!peer.runner.test_renewal(300, 1, false));
        }
        let reply = ticket.wait().unwrap();
        assert_eq!(
            initialized(),
            matches!(row, Exit | Lapse),
            "{:?}",
            peer.runner.diagnostics()
        );
        assert_eq!(peer.runner.running_count(), 0);
        if row == Lapse {
            assert_eq!(
                reply["error"]["data"]["diagnostics"][0]["ruleId"],
                "ACC-001"
            );
        } else {
            let diagnostic = match row {
                Exit => "MCP initialize failed",
                GuardExecFailure => "program did not start",
                PrivateTransfer => "private run launch failed",
                MissingGuard => "guard spawn failed",
                Lapse => unreachable!(),
            };
            assert!(
                peer.runner
                    .diagnostics()
                    .iter()
                    .any(|s| s.contains(diagnostic)),
                "{row:?} reply outcome {:?}, diagnostics {:?}",
                reply["_meta"][format!("{}outcome", shell.context.meta_prefix)],
                peer.runner.diagnostics()
            );
        }
        peer.runner.shutdown();
        drop(peer);
        let closed = shell
            .submit(
                req(&root, "access.close.v1", json!({"conduit":"sender-local"})),
                &crate::MissingExecutor,
            )
            .unwrap();
        assert_eq!(closed["isError"], false);
        drop(shell);
        let reopened = super::open(&path);
        let c = &reopened.context;
        let recovered = reopened.state().unwrap();
        check_authority(c, &recovered, &w, expected);
        if matches!(expected, Authority::Unproven) {
            // The same root grant can authorize a fresh setup. All routes
            // must name this setup even though the earlier sender was root.
            let (repaired, new) = run(c, &recovered, 25, &root, "repair", "succeeded");
            assert_ne!(first, new);
            let again = go(c, &reload(&repaired), 30, json!({"kind":"recover"}));
            check_authority(c, &again.state, &w, Authority::Permit(&root, &new));
        }
        if row != Lapse {
            assert_eq!(
                reply["_meta"][format!("{}outcome", c.meta_prefix)],
                if matches!(expected, Authority::Unproven) {
                    "unknown"
                } else {
                    "failed"
                }
            );
        }
    };
    check_rows(rows, |row| format!("{row:?} private={private}"), check);
}

#[test]
fn standard_native_sender_authority() {
    native_authority(false);
}
#[test]
fn private_native_sender_authority() {
    native_authority(true);
}
