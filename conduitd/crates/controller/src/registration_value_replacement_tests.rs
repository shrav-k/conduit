use super::*;

const RESOLVED: &str =
    include_str!("../tests/fixtures/cases/language/registration/values-resolved/case.yaml");

fn fixture(change: impl FnOnce(&mut Vec<Value>, &Context)) -> (State, Context) {
    let c = crate::login_resource_tests::context();
    let case: Value = serde_json::from_str(RESOLVED).unwrap();
    let started = crate::step(
        &State::default(),
        serde_json::from_value(case["steps"][0]["input"].clone()).unwrap(),
        &c,
    )
    .unwrap();
    let mut input = case["steps"][1]["input"].clone();
    change(
        input["request"]["arguments"]["documents"]
            .as_array_mut()
            .unwrap(),
        &c,
    );
    input["evidence"]["ids"] = json!(
        (1..100)
            .map(|i| format!("00000000-0000-4000-a297-000000{i:06}"))
            .collect::<Vec<_>>()
    );
    input["evidence"]["revisions"] = json!(vec!["initial-revision"; 40]);
    let registered =
        crate::step(&started.state, serde_json::from_value(input).unwrap(), &c).unwrap();
    assert_eq!(
        registered.reply["isError"], false,
        "{}",
        registered.reply["structuredContent"]["diagnostics"]
    );
    (registered.state, c)
}

fn object<'a>(state: &'a State, name: &str) -> &'a Value {
    state.objects.iter().find(|o| o["name"] == name).unwrap()
}

fn call(state: &State, c: &Context, serial: usize, tool: &str, args: Value) -> Transition {
    crate::step(state, invocation(serial, tool, args), c).unwrap()
}

fn invocation(serial: usize, tool: &str, args: Value) -> crate::Input {
    serde_json::from_value(json!({
        "kind":"invoke",
        "request":{
            "identity":{"kind":"object","id":"00000000-0000-4000-8000-000000000005"},
            "tool":tool,"arguments":args
        },
        "evidence":{
            "time":"2026-11-23T12:00:00Z",
            "ids":(1..100).map(|i| format!("00000000-0000-4000-b297-{serial:06}{i:06}")).collect::<Vec<_>>(),
            "revisions":vec!["replacement-revision";40],
            "suffixes":(0..10).map(|i| format!("{serial:03}{i:02}")).collect::<Vec<_>>()
        }
    }))
    .unwrap()
}

fn channel<'a>(state: &'a State, holder: &str) -> &'a Value {
    let id = &object(state, holder)["id"];
    state
        .objects
        .iter()
        .find(|o| o["nested"]["parent"] == *id && o["nested"]["name"] == "channel")
        .unwrap()
}

fn normalized(object: &Value) -> Value {
    fn visit(value: &mut Value, id: &Value, name: &Value) {
        if value == id {
            *value = json!("generated-id");
        } else if value == name {
            *value = json!("generated-name");
        } else {
            match value {
                Value::Object(map) => map.values_mut().for_each(|v| visit(v, id, name)),
                Value::Array(items) => items.iter_mut().for_each(|v| visit(v, id, name)),
                _ => {}
            }
        }
    }
    let mut result = object.clone();
    visit(&mut result, &object["id"], &object["name"]);
    result
}

fn assert_refusal(before: &State, t: &Transition, rule: &str) {
    assert_rejection(before, t, "invalid", rule);
}

fn assert_rejection(before: &State, t: &Transition, reason: &str, rule: &str) {
    assert_eq!(t.reply["isError"], true);
    assert_eq!(t.reply["_meta"]["io.github.shrav-k.conduit/reason"], reason);
    let diagnostics = t.reply["structuredContent"]["diagnostics"]
        .as_array()
        .unwrap();
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0]["ruleId"], rule);
    assert!(before.objects == t.state.objects, "object state changed");
    assert!(
        before.installed_packages == t.state.installed_packages,
        "installed packages changed"
    );
    assert!(
        before.tombstones == t.state.tombstones,
        "tombstones changed"
    );
    assert_eq!(before.invocations, t.state.invocations, "no dispatch");
    assert!(t.external_intents.is_empty());
    for scalar in [
        "synthetic-installation-label",
        "/example/install-value-directory",
    ] {
        assert!(!t.reply.to_string().contains(scalar));
        assert!(!serde_json::to_string(&t.records).unwrap().contains(scalar));
    }
}

fn document<'a>(docs: &'a mut [Value], kind: &str, name: &str) -> &'a mut Value {
    let mut found = docs
        .iter_mut()
        .filter(|d| d["kind"] == kind && d["metadata"]["name"] == name);
    let doc = found.next().unwrap();
    assert!(found.next().is_none());
    doc
}

fn worker(state: &State, name: &str) -> Value {
    let mut case: Value = serde_json::from_str(RESOLVED).unwrap();
    let docs = case["steps"][1]["input"]["request"]["arguments"]["documents"]
        .as_array_mut()
        .unwrap();
    let mut worker = document(docs, "Resource", "worker").clone();
    worker["metadata"]["name"] = json!(name);
    assert_eq!(
        object(state, "worker")["owner"]["id"],
        object(state, "team")["id"]
    );
    worker
}

#[test]
fn unregister_orders_retention_after_authority_and_before_invalidity() {
    let (mut state, c) = fixture(|_, _| {});
    let id = object(&state, "worker")["id"].as_str().unwrap().to_owned();
    state
        .resource_data
        .insert(id.clone(), crate::ResourceData::Retained);
    let args = json!({"object":{"kind":"Resource","name":"worker"}});
    let t = call(&state, &c, 2, "management.unregister.v1", args.clone());
    assert_rejection(&state, &t, "refused", "LIF-035");
    crate::explain::tests::assert_cause(
        &t.reply,
        "LIF-035",
        "Have root erase Resource data with purge.v1",
    );

    // ACC-030 forbids a bound on management itself. The Interface has
    // list-only management and cannot widen its authority through access.
    let management = object(&state, "management")["id"].clone();
    let access = object(&state, "access")["id"].clone();
    let actor = "reader";
    let open = c.qualified("open.v1");
    let reconcile = c.qualified("reconcile.v1");
    let unregister = c.qualified("unregister.v1");
    state.objects.extend([
        json!({"kind":"Interface","id":actor,"name":actor,"state":"ready"}),
        json!({"kind":"Conduit","id":"reader-management","name":"reader-management","local_name":"management",
            "consumer":actor,"target":management,"state":"ready","open":true,"protocol":"mcp","operations":[c.qualified("list.v1")]}),
        json!({"kind":"Conduit","id":"reader-access","name":"reader-access","local_name":"access",
            "consumer":actor,"target":access,"state":"ready","open":true,"protocol":"mcp","operations":[open,reconcile],
            "requirements":{"limit":{"requirement":c.qualified("bound.v1"),"arguments":{"targets":[],"pools":[],"operations":[]}}}}),
        json!({"kind":"Conduit","id":"wider","name":"wider","local_name":"wider",
            "consumer":actor,"target":access,"state":"registered","open":false,"protocol":"mcp","operations":[open],
            "requirements":{"limit":{"requirement":c.qualified("bound.v1"),"arguments":{"targets":[management],"pools":[],"operations":[unregister]}}}}),
    ]);
    let attempt = "00000000-0000-4000-8000-000000002001";
    state.invocations.push(
        json!({"id":attempt,"sender":actor,"operation":open,"management":true,
        "target":access,"object":"wider","arguments":{"conduit":"wider"},"state":"unknown"}),
    );
    for (sender, tool, arguments, rule) in [
        (
            id.as_str(),
            "management.unregister.v1",
            args.clone(),
            "IFC-021",
        ),
        (actor, "management.unregister.v1", args, "ACC-001"),
        (
            actor,
            "access.open.v1",
            json!({"conduit":"wider"}),
            "ACC-030",
        ),
        (
            actor,
            "access.reconcile.v1",
            json!({"invocation":attempt,"occurred":true,"checked":"observed"}),
            "ACC-055",
        ),
    ] {
        let denied = |state: &State| {
            let mut input = invocation(3, tool, arguments.clone());
            if let crate::Input::Invoke { request, .. } = &mut input {
                request.identity = crate::access::Identity::Object {
                    id: sender.into(),
                    client: None,
                };
            }
            let t = crate::step(state, input, &c).unwrap();
            // An unlisted tool is a protocol error. A listed operation
            // returns the refusal in its tool result.
            let (meta, diagnostics) = if rule == "ACC-001" {
                let error = &t.reply["error"];
                assert_eq!(error["code"], -32602);
                (&error["data"], &error["data"]["diagnostics"])
            } else {
                assert_eq!(t.reply["isError"], true, "{rule}");
                (
                    &t.reply["_meta"],
                    &t.reply["structuredContent"]["diagnostics"],
                )
            };
            assert_eq!(meta[format!("{}reason", c.meta_prefix)], "refused");
            assert_eq!(diagnostics.as_array().unwrap().len(), 1);
            assert_eq!(diagnostics[0]["ruleId"], rule);
            assert!(t.external_intents.is_empty());
            assert!(t.state.objects == state.objects);
            assert!(t.state.invocations == state.invocations);
            assert_eq!(t.state.tombstones, state.tombstones);
            assert!(!t.reply.to_string().contains("LIF-035"));
            assert!(!t.reply.to_string().contains("purge"));
            t.reply
        };
        let mut empty = state.clone();
        empty.resource_data.clear();
        assert_eq!(denied(&state), denied(&empty), "{rule}");
    }
}

#[test]
fn pool_default_and_setup_leave_owned_resources_alone() {
    let (state, c) = fixture(|_, _| {});
    let path = state
        .objects
        .iter()
        .find(|p| p["kind"] == "Conduit" && p["local_name"] == "team")
        .unwrap();
    let expected = [
        "register.v1",
        "inspect.v1",
        "list.v1",
        "set-up.v1",
        "retire.v1",
        "reconcile.v1",
        "sign-in.v1",
        "answer.v1",
    ]
    .map(|op| c.qualified(op));
    assert_eq!(path["operations"], json!(expected));
    assert_eq!(
        crate::access::id(&path["target"]),
        &object(&state, "team")["id"]
    );
    assert_eq!(path["open"], true);
    assert_eq!(object(&state, "worker")["state"], "registered");
    let setup = call(
        &state,
        &c,
        2,
        "management.set-up.v1",
        json!({"object":{"kind":"Pool","name":"team"}}),
    );
    assert_eq!(setup.reply["isError"], false);
    assert_eq!(object(&setup.state, "worker"), object(&state, "worker"));
    assert!(setup.external_intents.is_empty());
}

#[test]
fn value_registration_machine_constraint() {
    let (state, c) = fixture(|_, _| {});
    let mut doc = worker(&state, "misplaced");
    doc["machine"] = json!("other-machine");
    let machine = json!({"apiVersion":doc["apiVersion"],"kind":"Machine","metadata":{"name":"other-machine"},"from":c.qualified("computer"),"platform":"darwin/arm64"});
    let t = call(
        &state,
        &c,
        1,
        "management.register.v1",
        json!({"documents":[machine,doc]}),
    );
    assert_refusal(&state, &t, "OBJ-009");
    let diagnostic = &t.reply["structuredContent"]["diagnostics"][0];
    assert!(diagnostic["message"]["text"].as_str().unwrap().contains("the value Resource is tied to Machine local; the object is placed on Machine other-machine"),"{diagnostic}");
    assert_eq!(
        diagnostic["locations"],
        json!([
            {"logicalLocations":[{"fullyQualifiedName":"/objects/misplaced/values/home"}]},
            {"logicalLocations":[{"fullyQualifiedName":"/objects/misplaced/machine"}]}
        ])
    );
    let bad = json!({"apiVersion":doc["apiVersion"],"kind":"Resource","metadata":{"name":"bad-owner"},"from":c.qualified("value"),"owner":"team","arguments":{"value":"label"}});
    let t = call(
        &state,
        &c,
        2,
        "management.register.v1",
        json!({"documents":[bad]}),
    );
    assert_refusal(&state, &t, "OBJ-009");
    assert!(
        t.reply["structuredContent"]["diagnostics"][0]["message"]["text"]
            .as_str()
            .unwrap()
            .contains("must be owned by core")
    );
}

#[test]
fn declared_conduit_keeps_the_resolved_value() {
    let (mut state, _) = fixture(|docs, c| {
        let api = document(docs, "Resource", "worker-t")["apiVersion"].clone();
        docs.extend([
            json!({"apiVersion":api,"kind":"Requirement","metadata":{"name":"marker.v1"},
                "spec":{"inputs":{"tag":{"schema":{"type":"string"}}}}}),
            json!({"apiVersion":api,"kind":"Conduit","metadata":{"name":"channel-t"},
                "spec":{"protocol":"mcp","operations":[],
                    "inputs":{"tag":{"schema":{"type":"string"},"to":["/requirements/marker/arguments/tag"]}},
                    "requirements":{"marker":{"requirement":"#marker.v1"}}}}),
            json!({"apiVersion":api,"kind":"Interface","metadata":{"name":"console-t"},
                "spec":{"type":c.qualified("interface.v1"),"conduits":{"channel":{
                    "from":"#channel-t","target":{"kind":"Resource","name":"access"},
                    "values":{"tag":{"kind":"Resource","name":"acct"}}}}}}),
            json!({"apiVersion":api,"kind":"Interface","metadata":{"name":"console"},"from":"#console-t"}),
        ]);
    });
    let source = object(&state, "acct")["id"].clone();
    state.objects.retain(|o| o["id"] != source);
    let new = channel(&state, "console");
    assert_eq!(
        new["requirements"]["marker"]["arguments"]["tag"],
        "synthetic-installation-label"
    );
    assert_eq!(
        new["_value_sources"]["/requirements/marker/arguments/tag"],
        json!({"kind":"Resource","id":source})
    );
    assert_ne!(new["open"], true);
}

#[test]
fn declared_conduits_distinguish_value_sources() {
    fn scenario(alternative: bool) -> (State, Context) {
        fixture(|docs, _| {
            forward(docs);
            let mut other = document(docs, "Resource", "acct").clone();
            other["metadata"]["name"] = json!("other-acct");
            docs.push(other);
            if alternative {
                document(docs, "Resource", "worker")["values"]["account"]["name"] =
                    json!("other-acct");
            }
        })
    }
    let (left, _) = scenario(false);
    let (right, _) = scenario(true);
    let mut a = normalized(channel(&left, "worker"));
    let b = normalized(channel(&right, "worker"));
    let (same, _) = scenario(false);
    assert_eq!(a, normalized(channel(&same, "worker")));
    assert_eq!(a["requirements"], b["requirements"]);
    assert_ne!(
        a["_value_sources"]["/requirements/tagged/arguments/tag"],
        b["_value_sources"]["/requirements/tagged/arguments/tag"]
    );
    a["_value_sources"]["/requirements/tagged/arguments/tag"] =
        b["_value_sources"]["/requirements/tagged/arguments/tag"].clone();
    assert_eq!(
        a["_value_sources"], b["_value_sources"],
        "only that source map entry differs"
    );
}

#[test]
fn replacing_templates_keeps_declared_values() {
    fn substitute(value: &mut Value, captures: &BTreeMap<String, Value>) {
        match value {
            Value::String(text) => {
                if let Some(captured) = text.strip_prefix('$').and_then(|name| captures.get(name)) {
                    *value = captured.clone();
                }
            }
            Value::Object(map) => map.values_mut().for_each(|v| substitute(v, captures)),
            Value::Array(items) => items.iter_mut().for_each(|v| substitute(v, captures)),
            _ => {}
        }
    }
    let case: Value = serde_json::from_str(include_str!(
        "../tests/fixtures/cases/language/registration/replacement-checks/case.yaml"
    ))
    .unwrap();
    let c = crate::login_resource_tests::context();
    let mut state = State::default();
    let mut captures = BTreeMap::new();
    for (i, step) in case["steps"].as_array().unwrap().iter().enumerate() {
        let mut input = step["input"].clone();
        substitute(&mut input, &captures);
        let t = crate::step(&state, serde_json::from_value(input).unwrap(), &c).unwrap();
        if step["expect"]["reply"]["isError"] == false {
            assert_eq!(
                t.reply["isError"],
                false,
                "step {}: {}",
                i + 1,
                t.reply["structuredContent"]["diagnostics"]
            );
            if let Some(expected) = step["expect"]["reply"].get("structuredContent") {
                let mut expected = expected.clone();
                substitute(&mut expected, &captures);
                let actual = &t.reply["structuredContent"];
                assert_eq!(actual["values"], expected["values"]);
                assert_eq!(
                    actual["declared"]["conduits"]["worker"]["arguments"],
                    expected["declared"]["conduits"]["worker"]["arguments"]
                );
                assert_eq!(
                    actual["declared"]["requirements"]["fields"]["arguments"],
                    expected["declared"]["requirements"]["fields"]["arguments"]
                );
            }
        }
        if let Some(map) = step["capture"].as_object() {
            for (name, pointer) in map {
                let pointer = pointer.as_str().unwrap().strip_prefix("/reply").unwrap();
                captures.insert(name.clone(), t.reply.pointer(pointer).unwrap().clone());
            }
        }
        state = t.state;
    }
    assert!(state.tombstones.is_empty());
    assert!(
        !state
            .objects
            .iter()
            .any(|o| o["nested"]["name"] == "worker")
    );
}

#[test]
fn value_registration_type_schema() {
    let (state, c) = fixture(|_, _| {});
    let case: Value = serde_json::from_str(RESOLVED).unwrap();
    let args = &case["steps"][1]["input"]["request"]["arguments"];
    let mut docs = args["documents"].as_array().unwrap().clone();
    let mut ty = document(&mut docs, "Type", "worker.v1").clone();
    ty["spec"]["schema"]["properties"]["account"] = json!({"type":"integer"});
    let updated = call(
        &state,
        &c,
        7,
        "management.replace.v1",
        json!({
            "template":document(&mut docs,"Resource","worker-t"),"contracts":[ty],"manifest":args["manifest"],
            "revision":object(&state,"worker-t")["revision"]
        }),
    );
    assert_eq!(updated.reply["isError"], false);
    let t = call(
        &updated.state,
        &c,
        8,
        "management.register.v1",
        json!({"documents":[worker(&state,"changed")]}),
    );
    assert_refusal(&updated.state, &t, "TPL-114");
    let d = &t.reply["structuredContent"]["diagnostics"][0];
    assert!(
        d["message"]["text"]
            .as_str()
            .unwrap()
            .contains("the receiving Type schema failed (/properties/account/type)"),
        "{d}"
    );
    assert_eq!(
        d["locations"][1]["logicalLocations"][0]["fullyQualifiedName"],
        "/objects/worker-t/spec/config/account"
    );
}

fn forward(docs: &mut Vec<Value>) {
    let api = document(docs, "Resource", "worker-t")["apiVersion"].clone();
    let template = document(docs, "Resource", "worker-t");
    template["spec"]["inputs"]["account"]["to"] =
        json!(["/config/account", "/conduits/channel/arguments/tag"]);
    template["spec"]["conduits"] = json!({"channel":{
        "from":"#forwarded-t","target":{"kind":"Resource","name":"access"}
    }});
    docs.extend([
            json!({"apiVersion":api,"kind":"Requirement","metadata":{"name":"tagged.v1"},
                "spec":{"inputs":{"tag":{"schema":{"type":"string"}}}}}),
            json!({"apiVersion":api,"kind":"Conduit","metadata":{"name":"forwarded-t"},
                "spec":{"protocol":"mcp","operations":[],
                    "inputs":{"tag":{"schema":{"type":"string"},"to":["/requirements/tagged/arguments/tag"]}},
                    "requirements":{"tagged":{"requirement":"#tagged.v1"}}}}),
        ]);
}

#[test]
fn value_registration_forwarded_sources() {
    let (mut state, c) = fixture(|docs, _| forward(docs));
    let source = object(&state, "acct")["id"].clone();
    state
        .objects
        .retain(|o| o["name"] != "acct" && o["name"] != "home");
    let worker = object(&state, "worker");
    let held_at = "/conduits/channel/arguments/tag";
    assert_eq!(
        worker["_value_sources"][held_at],
        json!({"kind":"Resource","id":source})
    );
    assert_eq!(
        worker["_value_origins"][held_at]["place"],
        json!({"name":"worker","pointer":"/values/account"})
    );
    assert!(worker["conduits"]["channel"].get("values").is_none());
    let conduit = channel(&state, "worker");
    assert_eq!(
        conduit["_value_sources"]["/requirements/tagged/arguments/tag"],
        json!({"kind":"Resource","id":source})
    );
    let original = object(&state, "forwarded-t");
    let mut template = json!({
        "apiVersion":"github.com/shrav-k/conduit/v0","kind":"Conduit",
        "metadata":{"name":"forwarded-t"},"spec":original["spec"]
    });
    template["spec"]["inputs"]["tag"]["schema"] =
        json!({"$ref":c.qualified("resource-reference.v1")});
    let case: Value = serde_json::from_str(RESOLVED).unwrap();
    let updated = call(
        &state,
        &c,
        11,
        "management.replace.v1",
        json!({
            "template":template,
            "contracts":[{"apiVersion":"github.com/shrav-k/conduit/v0","kind":"Requirement",
                "metadata":{"name":"tagged.v1"},"spec":{"inputs":{"tag":{"schema":{"type":"string"}}}}}],
            "manifest":case["steps"][1]["input"]["request"]["arguments"]["manifest"],
            "revision":original["revision"]
        }),
    );
    assert_eq!(
        updated.reply["isError"], false,
        "{}",
        updated.reply["structuredContent"]["diagnostics"]
    );
    assert_eq!(object(&updated.state, "worker"), worker);
    assert_eq!(channel(&updated.state, "worker"), conduit);
    assert_ne!(
        object(&updated.state, "forwarded-t")["revision"],
        original["revision"]
    );
}

fn core_scope(c: &Context) -> &str {
    c.core_environment
        .scopes
        .iter()
        .find(|(_, scope)| scope.address == c.core_package)
        .unwrap()
        .0
}

#[test]
fn references_in_closed_requests_and_open_arguments() {
    let (state, c) = fixture(|_, _| {});
    let api = &c.templates["pool"]["apiVersion"];
    let peer = json!({"kind":"Resource","name":"worker"});
    let held = json!({"kind":"Resource","id":object(&state,"worker")["id"]});
    let pool = json!({"kind":"Pool","name":"team"});
    let inspect = |reference: Value| {
        call(
            &state,
            &c,
            10,
            "management.inspect.v1",
            json!({"object":reference}),
        )
    };
    assert_eq!(inspect(pool.clone()).reply["isError"], false);
    assert_refusal(
        &state,
        &inspect(json!({"kind":"Pool","id":object(&state,"team")["id"]})),
        "LIF-031",
    );
    let schema = json!({"type":"object","properties":{
        "links":{"type":"array","items":{"$ref":c.qualified("resource-reference.v1")}},
        "data":{"type":"object"}
    }});
    let scope = core_scope(&c);
    for (links, expected) in [(json!([peer]), false), (json!([held]), true)] {
        let args = json!({"links":links,"data":held});
        assert_eq!(
            request_has_id(
                &c.core_environment,
                scope,
                &schema,
                &args,
                &args,
                &c.core_package
            )
            .unwrap(),
            expected
        );
    }
    let submit = |reference: Value, owner: Value| {
        let schema = json!({"$ref":c.qualified("resource-reference.v1")});
        call(
            &state,
            &c,
            11,
            "management.register.v1",
            json!({
                "manifest":{"apiVersion":api,"address":"example.org/test/ordinary"},
                "documents":[
                    {"apiVersion":api,"kind":"Type","metadata":{"name":"reader.v1"},"spec":{
                        "family":"Resource","machine":"none","schema":{"type":"object","properties":{"peer":schema,"entry":{"type":"string"}}}}},
                    {"apiVersion":api,"kind":"Resource","metadata":{"name":"reader-t"},"spec":{
                        "type":"#reader.v1","config":{"entry":"ordinary"},
                        "inputs":{"peer":{"schema":schema,"to":["/config/peer"]}}}},
                    {"apiVersion":api,"kind":"Resource","metadata":{"name":"reader"},"from":"#reader-t","owner":owner,"arguments":{"peer":reference}}
                ]
            }),
        )
    };
    for (reference, owner) in [(peer, json!("team")), (json!("worker"), pool)] {
        let result = submit(reference, owner);
        assert_eq!(
            result.reply["isError"], false,
            "{}",
            result.reply["structuredContent"]["diagnostics"]
        );
        let reader = object(&result.state, "reader");
        assert_eq!(reader["owner"]["id"], object(&state, "team")["id"]);
        assert_eq!(reader["config"], json!({"entry":"ordinary","peer":held}));
        assert!(reader.get("nested").is_none());
        assert_eq!(reader["state"], "registered");
        assert_eq!(result.state.objects.len(), state.objects.len() + 2);
        assert!(result.external_intents.is_empty());
    }
    for old in [
        json!({"entry":"worker"}),
        json!({"kind":"Pool","name":"team","entry":"worker"}),
    ] {
        assert!(crate::access::object(&state, &old).is_none());
        assert_refusal(&state, &inspect(old.clone()), "OPS-033");
        assert_refusal(&state, &submit(old, json!("team")), "TPL-105");
    }
    assert_refusal(&state, &submit(held, json!("team")), "OBJ-009");
}

#[test]
fn defaulted_references_are_not_caller_supplied() {
    let (state, c) = fixture(|_, _| {});
    let peer = json!({"kind":"Resource","id":object(&state,"worker")["id"]});
    let schema = json!({"type":"object","properties":{
        "rows":{"type":"array","items":{"type":"object","properties":{
            "peer":{"$ref":c.qualified("resource-reference.v1"),"default":peer},
            "data":{"type":"object"}
        }}}
    }});
    let supplied = json!({"rows":[{"data":peer}]});
    let env = &c.core_environment;
    let scope = core_scope(&c);
    let filled = env
        .fill(scope, &schema, &supplied, true, &c.core_package)
        .unwrap();
    assert_eq!(filled["rows"][0]["peer"], peer);
    for (original, expected) in [(&supplied, false), (&filled, true)] {
        assert_eq!(
            request_has_id(env, scope, &schema, original, &filled, &c.core_package).unwrap(),
            expected
        );
    }
}

#[test]
fn value_operations_pin_the_named_object() {
    let (state, c) = fixture(|_, _| {});
    let stale = &object(&state, "home")["id"];
    for (tool, kind, name) in [
        ("management.inspect.v1", "Pool", "core"),
        ("core.inspect.v1", "Resource", "acct"),
        ("core.set-up.v1", "Resource", "acct"),
        ("core.retire.v1", "Resource", "acct"),
    ] {
        let id = &object(&state, name)["id"];
        let resolved = call(&state, &c, 1, tool, json!({"object":{"kind":kind,"id":id}}));
        assert_refusal(&state, &resolved, "LIF-031");

        let pinned = |expected: &Value| {
            call(
                &state,
                &c,
                2,
                tool,
                json!({"object":{"kind":kind,"name":name},"expectedId":expected}),
            )
        };
        let success = pinned(id);
        assert_eq!(success.reply["isError"], false, "{tool}");
        if tool.ends_with(".inspect.v1") {
            assert_eq!(success.reply["structuredContent"]["id"], *id);
        }

        let conflict = pinned(stale);
        assert_eq!(conflict.reply["isError"], true, "{tool}");
        assert_eq!(
            conflict.reply["_meta"]["io.github.shrav-k.conduit/reason"],
            "conflict"
        );
        let diagnostic = &conflict.reply["structuredContent"]["diagnostics"][0];
        assert_eq!(
            diagnostic["properties"],
            json!({"expectedId":stale,"actualId":id})
        );
        assert!(conflict.records.iter().any(|r| r["type"] == "request-ended"
            && r["data"]["reason"] == "conflict"
            && r["data"]["ruleId"] == diagnostic["ruleId"]
            && r["data"].get("invocation").is_none()));
        assert!(state.objects == conflict.state.objects);
        assert!(state.tombstones == conflict.state.tombstones);
        assert_eq!(state.invocations, conflict.state.invocations);
        assert!(conflict.external_intents.is_empty());
    }
}

#[test]
fn own_and_onward_typed_inspection() {
    let (mut state, c) = fixture(|_, _| {});
    let root = &object(&state, "root")["id"];
    let core = object(&state, "core")["id"].clone();
    let serving = "00000000-0000-4000-8000-000000003000";
    state.invocations.push(json!({
        "id":serving,"state":"in-progress","target":root,"caller":root,"hook":true,
        "arguments":{"pool":{"kind":"Pool","id":core}}
    }));
    let args = json!({"object":state.invocations.last().unwrap()["arguments"]["pool"]});
    let own = call(&state, &c, 130, "management.inspect.v1", args.clone());
    assert_refusal(&state, &own, "LIF-031");
    assert!(
        !own.records
            .iter()
            .any(|r| r["type"] == "invocation-dispatched")
    );

    let mut input = invocation(131, "management.inspect.v1", args);
    let crate::Input::Invoke { request, .. } = &mut input else {
        unreachable!()
    };
    request.serving = Some(serving.into());
    let onward = crate::step(&state, input, &c).unwrap();
    assert_eq!(onward.reply["isError"], false);
    assert_eq!(onward.reply["structuredContent"]["id"], core);
    assert!(
        onward
            .records
            .iter()
            .any(|r| r["type"] == "invocation-dispatched")
    );
}

#[test]
fn missing_requirement_reports_the_contract_location() {
    let (state, c) = fixture(|_, _| {});
    let api = &c.templates["pool"]["apiVersion"];
    let submit = |requirements: Value| {
        call(
            &state,
            &c,
            12,
            "management.register.v1",
            json!({"documents":[
                {"apiVersion":api,"kind":"Conduit","metadata":{"name":"channel-t"},"spec":{
                    "protocol":"mcp","operations":[],"requirements":requirements}}
            ]}),
        )
    };
    assert_eq!(submit(json!({})).reply["isError"], false);
    let result = submit(json!({"near":{"requirement":c.qualified("shared-host.v1")}}));
    let diagnostic = &result.reply["structuredContent"]["diagnostics"][0];
    assert_eq!(
        diagnostic["locations"],
        json!([{"logicalLocations":[{"fullyQualifiedName":"/objects/channel-t"}]}])
    );
    assert_eq!(
        diagnostic["message"]["text"],
        format!(
            "submitted project: unresolved {}",
            c.qualified("shared-host.v1")
        )
    );
    assert_refusal(&state, &result, "NAM-028");
}
