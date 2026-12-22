use super::*;

const CORE: &str = "github.com/shrav-k/conduit/core";
const META: &str = "io.github.shrav-k.conduit/";

fn yaml(bytes: &[u8]) -> Vec<Value> {
    conduit_loader::read_bytes(conduit_loader::Syntax::Yaml, bytes)
        .unwrap()
        .iter()
        .map(|document| document.to_json())
        .collect()
}

pub(super) fn context() -> Context {
    macro_rules! documents {
        ($($file:literal),+ $(,)?) => {
            [$(include_bytes!(concat!("../../../../spec/", $file)).as_slice()),+]
                .into_iter().flat_map(yaml).collect::<Vec<_>>()
        };
    }
    let documents = documents![
        "core/capabilities.yaml",
        "core/operations.yaml",
        "core/references.yaml",
        "core/requirements.yaml",
        "core/results.yaml",
        "core/templates.yaml",
        "core/types.yaml",
        "schemas/contracts.yaml",
        "schemas/document.yaml",
        "schemas/envelope.yaml",
        "schemas/objects.yaml",
        "schemas/manifest.yaml",
        "schemas/schema.yaml",
        "schemas/sectioned.yaml",
        "schemas/templates.yaml",
        "schemas/values.yaml"
    ];
    let named = |doc: &Value| {
        (
            doc["metadata"]["name"].as_str().unwrap().into(),
            doc.clone(),
        )
    };
    let scope = schemas::Scope {
        address: CORE.into(),
        version: None,
        manifest: BTreeMap::new(),
        contracts: documents
            .iter()
            .filter(|doc| packages::contract(doc))
            .map(named)
            .collect(),
        exports: None,
    };
    Context {
        builtin: Some(packages::Project {
            manifest: yaml(include_bytes!("../../../../spec/core/conduit.yaml")).pop(),
            documents: documents.clone(),
            directory: None,
        }),
        core_package: CORE.into(),
        meta_prefix: META.into(),
        templates: documents
            .iter()
            .filter(|doc| !packages::contract(doc))
            .map(named)
            .collect(),
        own_launch_receiver: false,
        credential_enforcer: false,
        record_source: "urn:conduit:first-build".into(),
        core_environment: schemas::Environment {
            scopes: BTreeMap::from([("core".into(), scope)]),
        },
    }
}

fn from_json(source: &str) -> Value {
    serde_json::from_str(source).unwrap()
}

fn evidence(number: u32) -> Evidence {
    Evidence {
        state_bytes: None,
        time: "2026-11-21T13:00:00Z".into(),
        ids: (1..65)
            .map(|n| format!("00000000-0000-4000-8000-{:012}", 1000 * number + n))
            .collect(),
        revisions: (0..32).map(|n| format!("rev-{number}-{n}")).collect(),
        suffixes: (0..16).map(|n| format!("{number:03}{n:02}")).collect(),
    }
}

pub(super) fn project(manifest: &str, documents: &str) -> packages::Project {
    packages::Project {
        manifest: Some(from_json(manifest)),
        documents: serde_json::from_str(documents).unwrap(),
        directory: None,
    }
}

macro_rules! fixture {
    ($case:literal, $prefix:literal) => {
        project(
            include_str!(concat!(
                "../../../../conformance/",
                $case,
                "/",
                $prefix,
                "conduit.json"
            )),
            include_str!(concat!(
                "../../../../conformance/",
                $case,
                "/",
                $prefix,
                "documents.json"
            )),
        )
    };
}

macro_rules! retired_fixture {
    ($case:literal, $prefix:literal) => {
        project(
            include_str!(concat!(
                "../tests/fixtures/cases/",
                $case,
                "/",
                $prefix,
                "conduit.json"
            )),
            include_str!(concat!(
                "../tests/fixtures/cases/",
                $case,
                "/",
                $prefix,
                "documents.json"
            )),
        )
    };
}

fn registration_request(c: &Context) -> Request {
    Request {
        sender: "00000000-0000-4000-8000-000000000005".into(),
        caller: "00000000-0000-4000-8000-000000000005".into(),
        conduit: "00000000-0000-4000-8000-000000000006".into(),
        target: "00000000-0000-4000-8000-000000000003".into(),
        operation: c.qualified("register.v1"),
    }
}

pub(super) fn start(c: &Context) -> State {
    let case = from_json(include_str!(
        "../tests/fixtures/cases/conventions/requests/login-resource-lapse/case.yaml"
    ));
    let input = serde_json::from_value(case["steps"][0]["input"].clone()).unwrap();
    step(&State::default(), input, c).unwrap().state
}

fn register(state: &State, project: packages::Project, serial: u32, c: &Context) -> Transition {
    step(
        state,
        Input::RegisterProject {
            snapshots: vec![],
            builtin: c.builtin.clone().unwrap(),
            project,
            evidence: evidence(serial),
            request: registration_request(c),
        },
        c,
    )
    .unwrap()
}

fn assert_fields(actual: &Value, expected: &Value, step: usize) {
    match expected {
        Value::Object(fields) if !fields.is_empty() => {
            for (name, value) in fields {
                assert_fields(&actual[name], value, step);
            }
        }
        Value::Array(values) => {
            let actual = actual.as_array().expect("expected an array in reply");
            assert_eq!(
                actual.len(),
                values.len(),
                "reply array length at step {step}"
            );
            for (actual, value) in actual.iter().zip(values) {
                assert_fields(actual, value, step);
            }
        }
        _ => assert_eq!(actual, expected, "reply field at step {step}"),
    }
}

fn substitute(value: &mut Value, captures: &BTreeMap<String, Value>) {
    match value {
        Value::String(name) if name.starts_with('$') => *value = captures[&name[1..]].clone(),
        Value::Object(fields) => fields.values_mut().for_each(|v| substitute(v, captures)),
        Value::Array(items) => items.iter_mut().for_each(|v| substitute(v, captures)),
        _ => {}
    }
}

// The held request fixtures predate controller-issued IDs. Keep their step
// numbers for callers. First setup has no incumbent to inspect. Each completion
// must name the same ID as the outstanding invocation.
pub(super) fn instance_step(state: &State, input: &mut Value) -> bool {
    // These retired scripts also predate mandatory MCP content. Translate
    // only their terminal replies with an explicit success/error flag.
    if input["kind"] == "complete" && input["completion"]["kind"] == "result" {
        let result = &mut input["completion"]["result"];
        if result["isError"].is_boolean()
            && result.get("resultType").is_none_or(|tag| tag == "complete")
            && result.get("content").is_none()
        {
            result["content"] = json!([]);
        }
    }
    if input["kind"] != "setup-report" {
        return true;
    }
    let kind = match input["report"]["kind"].as_str() {
        Some("inspect-instance") => {
            assert_eq!(input["report"]["state"], "stopped");
            return false;
        }
        Some("start-instance") => "start-instance",
        Some("stop-instance") => "stop-instance",
        _ => return true,
    };
    let v = state
        .invocations
        .iter()
        .find(|v| v["id"] == input["invocation"])
        .unwrap();
    let r = crate::instances::latest(state, &v["object"]).unwrap();
    assert_eq!(v["instance"], r.key.instance);
    let report = &mut input["report"];
    report["kind"] = json!(kind);
    report["instance"] = json!(r.key.instance);
    report["object"] = json!(r.key.object);
    report["machine"] = json!(r.key.machine);
    true
}

pub(super) fn run_case(
    source: &str,
    project: packages::Project,
    count: usize,
) -> (State, Context, BTreeMap<String, Value>) {
    replay(source, project, count, false)
}

// These older vectors exercise lapse, limits and stop after dispatch. Give
// them a fresh, positive observation without changing the vector's records.
pub(super) fn included_case(
    source: &str,
    project: packages::Project,
    count: usize,
) -> (State, Context, BTreeMap<String, Value>) {
    replay(source, project, count, true)
}

pub(super) fn included(state: &mut State, time: &str) {
    let id = subject(state, "Resource", "login")["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut report = crate::guard_tests::report_one();
    report["observedAt"] = json!(time);
    state.guard_reports.insert(id,serde_json::from_value(json!({
        "report":report,"invocation":"00000000-0000-4000-a317-000000000001","keptAt":time,"ended":null
    })).unwrap());
}

fn replay(
    source: &str,
    project: packages::Project,
    count: usize,
    permitted: bool,
) -> (State, Context, BTreeMap<String, Value>) {
    let c = context();
    let case = from_json(source);
    let mut state = State::default();
    let mut captures = BTreeMap::new();
    for (index, item) in case["steps"]
        .as_array()
        .unwrap()
        .iter()
        .take(count)
        .enumerate()
    {
        let mut input = item["input"].clone();
        substitute(&mut input, &captures);
        if !instance_step(&state, &mut input) {
            continue;
        }
        let input = if input["kind"] == "register-project" {
            Input::RegisterProject {
                snapshots: vec![],
                builtin: c.builtin.clone().unwrap(),
                project: project.clone(),
                evidence: serde_json::from_value(input["evidence"].clone()).unwrap(),
                request: registration_request(&c),
            }
        } else {
            serde_json::from_value(input).unwrap()
        };
        let mut t = step(&state, input, &c).unwrap();
        if permitted && index >= 1 {
            // The notice can advance the fixture clock by ten days.
            included(
                &mut t.state,
                item["input"]["evidence"]["time"].as_str().unwrap(),
            );
        }
        let mut expected = item["expect"]["reply"].clone();
        substitute(&mut expected, &captures);
        assert_fields(&t.reply, &expected, index + 1);
        if item["expect"]["external_intents"] == json!([]) {
            assert!(
                t.external_intents.is_empty(),
                "dispatch at step {}",
                index + 1
            );
        }
        for (name, pointer) in item["capture"].as_object().into_iter().flatten() {
            let reply_pointer = pointer.as_str().unwrap().strip_prefix("/reply").unwrap();
            captures.insert(
                name.clone(),
                t.reply
                    .pointer(reply_pointer)
                    .expect("unavailable reply capture")
                    .clone(),
            );
        }
        state = t.state;
    }
    (state, c, captures)
}

pub(super) fn subject<'a>(state: &'a State, kind: &str, name: &str) -> &'a Value {
    access::object(state, &json!({"kind":kind,"name":name})).unwrap()
}

pub(super) fn invoke(
    state: &State,
    c: &Context,
    serial: u32,
    actor: &Value,
    tool: &str,
    arguments: Value,
) -> Transition {
    step(
        state,
        Input::Invoke {
            evidence: evidence(serial),
            key: None,
            archive: None,
            request: serde_json::from_value(
                json!({"identity":{"kind":"object","id":actor},"tool":tool,
            "arguments":arguments,"clientCapabilities":{"elicitation":{"url":{}}}}),
            )
            .unwrap(),
        },
        c,
    )
    .unwrap()
}

pub(super) fn complete(
    state: &State,
    c: &Context,
    serial: u32,
    invocation: &Value,
    result: Value,
) -> Transition {
    step(
        state,
        Input::Complete {
            evidence: evidence(serial),
            invocation: invocation.as_str().unwrap().into(),
            attempt: 1,
            completion: requests::Completion::Result { result },
        },
        c,
    )
    .unwrap()
}

fn first_diagnostic(reply: &Value) -> &Value {
    &reply["structuredContent"]["diagnostics"][0]
}

#[test]
fn login_resource_type_rules() {
    let c = context();
    let cases = [
        (
            fixture!("language/contracts/login-resource-misplaced", "optional-"),
            false,
        ),
        (
            fixture!("language/contracts/login-resource-misplaced", "string-"),
            false,
        ),
        (
            fixture!("language/contracts/login-resource-misplaced", "control-"),
            false,
        ),
        (
            fixture!("language/contracts/login-resource-misplaced", "valid-"),
            true,
        ),
    ];
    for (project, accepted) in cases {
        let t = step(
            &State::default(),
            Input::ResolveProject {
                snapshots: vec![],
                builtin: c.builtin.clone().unwrap(),
                project,
            },
            &c,
        )
        .unwrap();
        assert_eq!(t.reply["accepted"], accepted, "login-place Type validation");
        if !accepted {
            assert_eq!(t.reply["diagnostics"][0]["ruleId"], "LGN-001");
        }
    }
    let base = register(
        &start(&c),
        retired_fixture!("language/registration/login-place", ""),
        40,
        &c,
    );
    assert_eq!(base.reply["accepted"], true, "declared login Conduit");
    for (index, project) in [
        retired_fixture!("language/registration/login-place", "no-sign-in-"),
        retired_fixture!("language/registration/login-place", "null-"),
    ]
    .into_iter()
    .enumerate()
    {
        let t = register(&base.state, project, 41 + index as u32, &c);
        assert_eq!(t.reply["diagnostics"][0]["ruleId"], "LGN-013");
    }
}

#[test]
fn login_resource_pool_authority_refuses_registration_without_the_grant() {
    let c = context();
    let project = retired_fixture!("conventions/requests/login-resource-lapse", "");
    let base = register(&start(&c), project.clone(), 50, &c);
    assert_eq!(
        base.reply["accepted"], true,
        "register the login and its Pool"
    );
    let mut state = base.state.clone();
    let pool =
        access::object(&state, &json!({"kind":"Pool","name":"logins"})).unwrap()["id"].clone();
    let actor = registration_request(&c).sender;
    let authority = state
        .objects
        .iter_mut()
        .find(|object| {
            object["kind"] == "Conduit" && object["target"] == pool && object["consumer"] == actor
        })
        .unwrap();
    authority["operations"]
        .as_array_mut()
        .unwrap()
        .retain(|operation| operation != &c.qualified("register.v1"));

    let mut candidate = project;
    candidate.documents.retain(packages::contract);
    candidate.documents.push(json!({
        "apiVersion":"github.com/shrav-k/conduit/v0","kind":"Agent",
        "metadata":{"name":"candidate"},"from":"worker","machine":"local","owner":"workers"
    }));
    let refused = register(&state, candidate.clone(), 51, &c);
    assert_eq!(
        refused.reply["reason"], "refused",
        "the login Pool must authorize registration"
    );
    assert_eq!(refused.reply["diagnostics"][0]["ruleId"], "ACC-033");
    assert!(
        refused.reply["diagnostics"][0]["message"]["text"]
            .as_str()
            .unwrap()
            .contains("logins")
    );
    assert_eq!(
        refused.state.objects, state.objects,
        "the refusal registers nothing"
    );
    let retired = |mut state: State| {
        state
            .objects
            .iter_mut()
            .find(|o| o["kind"] == "Resource" && o["name"] == "login")
            .unwrap()["state"] = json!("retired");
        state
    };
    let hidden = register(&retired(state), candidate.clone(), 52, &c);
    assert_eq!(hidden.reply["diagnostics"], refused.reply["diagnostics"]);
    let visible = register(&retired(base.state.clone()), candidate.clone(), 53, &c);
    let fault = &visible.reply["diagnostics"][0];
    assert_eq!(fault["ruleId"], "LGN-013", "{}", fault["message"]["text"]);
    assert!(
        fault["message"]["text"]
            .as_str()
            .unwrap()
            .contains("Resource/login")
    );
    assert_eq!(
        register(&base.state, candidate, 51, &c).reply["accepted"],
        true
    );
}

#[test]
fn login_resource_run_binding() {
    let c = context();
    let base = register(
        &start(&c),
        retired_fixture!("conventions/requests/login-resource-lapse", ""),
        60,
        &c,
    );
    assert_eq!(
        base.reply["accepted"], true,
        "register the shared login project"
    );
    let resource = access::object(&base.state, &json!({"kind":"Resource","name":"login"})).unwrap();
    let agent = access::object(&base.state, &json!({"kind":"Agent","name":"a"})).unwrap();
    let invocation = json!({"object":agent["id"],"setup":{"item":{"item":{"environment":{}}}}});
    let (inputs, secrets) = lifecycle::run_inputs(agent, &invocation, &c).unwrap();
    assert_eq!(
        inputs["loginMount"]["resource"], resource["id"],
        "login is a directory binding"
    );
    assert!(
        secrets["environment"]
            .get("AGENT_LOGIN_DIRECTORY")
            .is_none()
    );
    let actor = &subject(&base.state, "Interface", "root")["id"];
    {
        let mode = "different-machine";
        let condition = "the Agent and the Resource have different placements";
        let (id, field, value) = (
            &resource["id"],
            "machine",
            json!({"kind":"Machine","id":"other-machine"}),
        );
        let mut state = base.state.clone();
        state.objects.iter_mut().find(|o| &o["id"] == id).unwrap()[field] = value;
        let setup = invoke(
            &state,
            &c,
            160,
            actor,
            "workers.set-up.v1",
            json!({"object":{"kind":"Agent","name":"a"}}),
        );
        assert!(
            setup.external_intents.is_empty(),
            "{mode} must fail before reaching a runner"
        );
        assert_eq!(setup.reply["_meta"][format!("{META}outcome")], "failed");
        assert!(
            setup.reply["structuredContent"]["diagnostics"]
                .to_string()
                .contains("INST-009")
        );
        assert!(
            setup.reply["structuredContent"]["diagnostics"]
                .to_string()
                .contains("Resource/login")
        );
        assert!(
            setup.reply["structuredContent"]["diagnostics"]
                .to_string()
                .contains(condition)
        );
    }
}

#[test]
fn login_resource_lapse_and_hold() {
    let (mut state, c, _) = included_case(
        include_str!("../tests/fixtures/cases/conventions/requests/login-resource-lapse/case.yaml"),
        crate::guard_tests::discovered_guarded(),
        usize::MAX,
    );
    let root = subject(&state, "Interface", "root")["id"].clone();
    let resource = subject(&state, "Resource", "login")["id"].clone();
    let agents: Vec<_> = ["a", "b"]
        .iter()
        .map(|name| subject(&state, "Agent", name)["id"].clone())
        .collect();
    assert!(!state.invocations.iter().any(|v| {
        agents.contains(&v["target"])
            && [
                "model-account-hook.v1",
                "sign-in-hook.v1",
                "sign-out-hook.v1",
            ]
            .iter()
            .any(|op| v["operation"] == c.qualified(op))
    }));
    state
        .objects
        .iter_mut()
        .find(|o| o["id"] == resource)
        .unwrap()["status"]["conditions"] = json!([{"type":"sign-in-undone","status":"false","reason":"sign-out-failed","message":"The scripted sign-out failed.","lastTransitionTime":"2026-11-21T13:00:00Z","source":"urn:conduit:first-build"}]);
    for tool in ["call-a.turn.v1", "call-b.turn.v1"] {
        let held = invoke(&state, &c, 161, &root, tool, json!({}));
        assert_eq!(first_diagnostic(&held.reply)["ruleId"], "LGN-005");
        assert!(
            first_diagnostic(&held.reply)["message"]["text"]
                .as_str()
                .unwrap()
                .contains("Resource/login")
        );
        assert!(held.external_intents.is_empty());
    }
    let sign_in = invoke(
        &state,
        &c,
        162,
        &root,
        "logins.sign-in.v1",
        json!({"object":{"kind":"Resource","name":"login"}}),
    );
    let hook = sign_in.reply["hook"].clone();
    let discovered = complete(
        &sign_in.state,
        &c,
        163,
        &hook,
        json!({"capabilities":{"extensions":{format!("{META}implementation-interface"):{"revision":"v0"}}}}),
    );
    let checked = complete(
        &discovered.state,
        &c,
        164,
        &hook,
        json!({"content":[],"isError":false,"_meta":{format!("{META}outcome"):"succeeded"},"structuredContent":{"modelAccount":"example-account"}}),
    );
    assert_eq!(
        checked.reply["_meta"][format!("{META}outcome")],
        "succeeded"
    );
    assert!(!sign_in::request_is_held_for_sign_in_undone(
        &checked.state,
        &resource
    ));
    for tool in ["call-a.turn.v1", "call-b.turn.v1"] {
        assert_eq!(
            invoke(&checked.state, &c, 165, &root, tool, json!({})).reply["pending"],
            true
        );
    }
}

#[test]
fn login_resource_plain_url_lapse() {
    let (state, _, captures) = included_case(
        include_str!(
            "../tests/fixtures/cases/conventions/requests/login-resource-one-at-a-time/case.yaml"
        ),
        crate::guard_tests::guarded(),
        12,
    );
    let ending = state
        .records
        .iter()
        .find(|r| r["type"] == "invocation-ended" && r["data"]["invocation"] == captures["callA"])
        .unwrap();
    assert_eq!(
        ending["data"]["pendingAction"],
        json!([captures["action"], captures["notice"]])
    );
    assert!(state.sign_in_holds.is_empty());
}

#[test]
fn login_resource_one_call_at_a_time() {
    let source = include_str!(
        "../tests/fixtures/cases/conventions/requests/login-resource-one-at-a-time/case.yaml"
    );
    let project = crate::guard_tests::guarded();
    included_case(source, project.clone(), usize::MAX);
    let (mut active, c, captures) = included_case(source, project.clone(), 13);
    let login = subject(&active, "Resource", "login")["id"]
        .as_str()
        .unwrap()
        .to_owned();
    active
        .sign_in_holds
        .insert(login, json!({"since":"2026-11-21T13:00:00Z"}));
    let root = &subject(&active, "Interface", "root")["id"];
    let held = invoke(&active, &c, 166, root, "call-a.turn.v1", json!({}));
    assert_eq!(
        held.reply["_meta"][format!("{META}pendingAction")],
        json!([captures["action"], captures["notice"]])
    );
    let text = first_diagnostic(&held.reply)["message"]["text"]
        .as_str()
        .unwrap();
    assert!(text.find("awaits sign-in").unwrap() < text.find("one at a time").unwrap());
    assert!(text.contains(&format!(
        "invocation {} of Agent/b",
        captures["runningB"].as_str().unwrap()
    )));

    let observer = subject(&active, "Interface", "observer")["id"].clone();
    let mut route = subject(&active, "Conduit", "call-a").clone();
    route["consumer"] = observer.clone();
    route["id"] = json!("00000000-0000-4000-8000-000000166999");
    active.objects.push(route);
    let held = invoke(&active, &c, 167, &observer, "call-a.turn.v1", json!({}));
    let text = first_diagnostic(&held.reply)["message"]["text"]
        .as_str()
        .unwrap();
    assert!(text.contains("a call of an Agent of it"));
    assert!(!text.contains(captures["runningB"].as_str().unwrap()));

    let (ready, c, _) = included_case(source, project, 10);
    let root = &subject(&ready, "Interface", "root")["id"];
    let request = invoke(&ready, &c, 168, root, "call-a.status.v1", json!({}));
    let lapse = complete(
        &request.state,
        &c,
        169,
        &request.reply["invocation"],
        json!({"resultType":"input_required","inputRequests":{"sign-in":{"method":"elicitation/create","params":{"mode":"url","message":"Scripted lapse","url":"https://example.invalid/help"}}}}),
    );
    assert_eq!(
        lapse.reply["_meta"][format!("{META}pendingAction")]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(
        !lapse
            .state
            .pending_actions
            .values()
            .any(|entry| entry["action"]["kind"] == "notice")
    );
}

#[test]
fn login_resource_retirement_conflict() {
    let source = include_str!(
        "../tests/fixtures/cases/conventions/fleets/e3b/login-resource-retire/case.yaml"
    );
    let project = retired_fixture!("conventions/fleets/e3b/login-resource-retire", "");
    run_case(source, project.clone(), usize::MAX);
    let (state, c, _) = run_case(source, project, 2);
    let root = &subject(&state, "Interface", "root")["id"];
    let refused = invoke(
        &state,
        &c,
        170,
        root,
        "logins.retire.v1",
        json!({"object":{"kind":"Resource","name":"login"}}),
    );
    let diag = first_diagnostic(&refused.reply);
    assert_eq!(diag["ruleId"], "LGN-011");
    assert!(
        diag["message"]["text"]
            .as_str()
            .unwrap()
            .contains("Agent/a")
    );
}

#[test]
fn login_resource_retirement_never_runs_with_an_ineligible_directory() {
    let c = context();
    let base = register(
        &start(&c),
        retired_fixture!("conventions/requests/login-resource-lapse", ""),
        60,
        &c,
    );
    let mut state = base.state;
    let root = subject(&state, "Interface", "root")["id"].clone();
    let resource = subject(&state, "Resource", "login")["id"].clone();
    let agent = subject(&state, "Agent", "a")["id"].clone();
    state
        .objects
        .iter_mut()
        .find(|o| o["id"] == resource)
        .unwrap()["machine"] = json!({"kind":"Machine","id":"other-machine"});
    let turn = c.qualified("retire-hook.v1");
    state.objects.iter_mut().find(|o| o["id"] == agent).unwrap()["resolved_implementations"]
        [turn] = json!({"item":{"command":["fixture-retire"],"environment":{}}});

    let subject = json!({"object":{"kind":"Agent","name":"a"}});
    let setup = invoke(&state, &c, 180, &root, "workers.set-up.v1", subject.clone());
    assert_eq!(setup.reply["_meta"][format!("{META}outcome")], "failed");
    assert!(
        setup.reply["structuredContent"]["diagnostics"]
            .to_string()
            .contains("INST-009")
    );
    let retire = invoke(&setup.state, &c, 181, &root, "workers.retire.v1", subject);
    assert!(
        retire.external_intents.is_empty(),
        "no login directory, launch or stop for an object with no issued ID"
    );
    assert!(crate::instances::latest(&retire.state, &agent).is_none());
}

#[test]
fn login_resource_lapse_evidence_obeys_agent_inspection_scope() {
    let (mut state, c, captures) = included_case(
        include_str!(
            "../tests/fixtures/cases/conventions/requests/login-resource-one-at-a-time/case.yaml"
        ),
        crate::guard_tests::guarded(),
        12,
    );
    let root = subject(&state, "Interface", "root")["id"].clone();
    let observer = subject(&state, "Interface", "observer")["id"].clone();
    let pool = subject(&state, "Pool", "logins")["id"].clone();
    let mut route = state
        .objects
        .iter()
        .find(|o| o["kind"] == "Conduit" && o["consumer"] == root && o["target"] == pool)
        .unwrap()
        .clone();
    route["id"] = json!("00000000-0000-4000-8000-000000180999");
    route["consumer"] = observer.clone();
    route["operations"] = json!([c.qualified("inspect.v1")]);
    state.objects.push(route);
    let login = subject(&state, "Resource", "login");
    let agent = subject(&state, "Agent", "a");
    assert!(access::may_inspect(&state, &observer, login, &c).unwrap());
    assert!(!access::may_inspect(&state, &observer, agent, &c).unwrap());
    let action = &state.pending_actions[captures["action"].as_str().unwrap()]["action"];
    let holder = access::object_by_id(&state, &observer).unwrap();
    let view = pending::raised_view(action, holder, &state, &evidence(180).time, &c)
        .unwrap()
        .unwrap();
    assert_eq!(view["subject"], action["subject"]);
    assert_eq!(
        view["evidence"],
        json!([action["evidence"][0]]),
        "Pool-only inspection must hide the Agent's lapse evidence"
    );
    let holder = access::object_by_id(&state, &root).unwrap();
    let root_view = pending::raised_view(action, holder, &state, &evidence(180).time, &c)
        .unwrap()
        .unwrap();
    assert_eq!(root_view["evidence"], action["evidence"]);
}

#[test]
fn login_resource_notice_cites_the_triggering_request_record() {
    let source = include_str!(
        "../tests/fixtures/cases/conventions/requests/login-resource-one-at-a-time/case.yaml"
    );
    let (mut state, c, captures) = included_case(source, crate::guard_tests::guarded(), 11);
    let request = state
        .records
        .iter()
        .find(|r| r["type"] == "access-decision" && r["data"]["invocation"] == captures["callA"])
        .unwrap()["id"]
        .clone();
    let mut finish = from_json(source)["steps"][11]["input"].clone();
    substitute(&mut finish, &captures);
    for purge in [false, true] {
        if purge {
            state.records.retain(|record| record["id"] != request);
        }
        let ended = step(&state, serde_json::from_value(finish.clone()).unwrap(), &c).unwrap();
        let notice = ended.reply["_meta"][format!("{META}pendingAction")][1]
            .as_str()
            .unwrap();
        let evidence = &ended.state.pending_actions[notice]["action"]["evidence"];
        assert_eq!(
            evidence[1]["value"], request,
            "the notice must cite the request's record ID"
        );
    }
}
#[test]
fn login_requires_the_named_grant_even_with_plausible_config() {
    let c = context();
    let state = start(&c);
    let mut p = retired_fixture!("conventions/requests/login-resource-lapse", "");
    let spec = |p: &mut packages::Project, name: &str, key: &str, value: Value| {
        p.documents
            .iter_mut()
            .find(|d| d["metadata"]["name"] == name)
            .unwrap()["spec"][key] = value;
    };
    spec(&mut p, "shared-agent.v1", "login", json!("model-login"));
    spec(
        &mut p,
        "worker",
        "config",
        json!({"login":"login","modelAccount":"example-account"}),
    );
    spec(
        &mut p,
        "shared-agent.v1",
        "schema",
        json!({"type":"object"}),
    );
    spec(
        &mut p,
        "worker",
        "conduits",
        json!({"other":{"from":"login-access","target":{"kind":"Resource","name":"login"}}}),
    );
    let t = register(&state, p, 48, &c);
    assert_eq!(t.reply["reason"], "invalid");
    assert_eq!(t.reply["diagnostics"][0]["ruleId"], "LGN-013");
    assert_eq!(state.objects, t.state.objects);
}

#[test]
fn login_rejects_case_folded_collision_atomically() {
    let c = context();
    let state = start(&c);
    let mut project = retired_fixture!("conventions/requests/login-resource-lapse", "");
    let other = project
        .documents
        .iter_mut()
        .find(|d| d["metadata"]["name"] == "gone")
        .unwrap();
    other["arguments"]["model"] = json!("EXAMPLE-ACCOUNT");
    let t = register(&state, project, 190, &c);
    assert_eq!(t.reply["reason"], "conflict", "{}", t.reply["diagnostics"]);
    let d = &t.reply["diagnostics"][0];
    assert_eq!(d["ruleId"], "LGN-013");
    let text = d["message"]["text"].as_str().unwrap();
    assert!(text.contains("Resource/login") && text.contains("Resource/gone"));
    assert!(!text.to_lowercase().contains("example-account"));
    assert_eq!(t.state.objects, state.objects);
}

#[test]
fn login_close_preserves_turn_attribution_and_the_other_grant() {
    let (state, c, _) = included_case(ONE_AT_A_TIME, crate::guard_tests::guarded(), 10);
    let root = &subject(&state, "Interface", "root")["id"];
    let a = subject(&state, "Agent", "a");
    let b = subject(&state, "Agent", "b");
    let home = subject(&state, "Resource", "login");
    let path = access::object_by_id(&state, &a["login_link"]["conduit"]).unwrap();
    let check = |s: &State, agent: &Value| {
        login_resource::mount(
            s,
            agent["id"].as_str().unwrap(),
            "instance",
            agent.get("login_link"),
            "setup",
        )
    };
    let first = check(&state, a).unwrap().unwrap();
    let second = check(&state, b).unwrap().unwrap();
    assert_eq!(first.resource, second.resource);
    assert_ne!(first.conduit, second.conduit);
    login_resource::validate_store(&state).unwrap();
    let mut corrupted = state.clone();
    corrupted
        .objects
        .iter_mut()
        .find(|o| o["id"] == a["id"])
        .unwrap()
        .as_object_mut()
        .unwrap()
        .remove("login_link");
    assert!(login_resource::validate_store(&corrupted).is_err());
    let inspected = invoke(
        &state,
        &c,
        191,
        root,
        "workers.inspect.v1",
        json!({"object":{"kind":"Agent","name":"a"}}),
    );
    assert_eq!(
        inspected.reply["structuredContent"]["status"]["login"]["agents"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let turn = invoke(&state, &c, 192, root, "call-a.turn.v1", json!({}));
    assert_eq!(turn.external_intents.len(), 1);
    assert_eq!(turn.external_intents[0]["target"], a["id"]);
    let closed = invoke(
        &turn.state,
        &c,
        193,
        root,
        "access.close.v1",
        json!({"conduit":path["name"]}),
    );
    assert_eq!(
        closed.reply["isError"], false,
        "{}",
        closed.reply["structuredContent"]["diagnostics"]
    );
    login_resource::validate_store(&closed.state).unwrap();
    assert!(check(&closed.state, a).is_err());
    assert_eq!(check(&closed.state, b).unwrap(), Some(second));
    let mut reused = closed.state.clone();
    let mut fake = path.clone();
    fake["id"] = json!("different-grant");
    reused.objects.push(fake);
    assert!(check(&reused, a).is_err());
    let tombstone = closed
        .state
        .tombstones
        .values()
        .find(|t| t["object"]["id"] == path["id"])
        .unwrap();
    let lifted = invoke(
        &closed.state,
        &c,
        199,
        root,
        "access.lift.v1",
        json!({"id":tombstone["id"]}),
    );
    assert_eq!(lifted.reply["isError"], false);
    assert!(check(&lifted.state, a).is_err());
    login_resource::validate_store(&lifted.state).unwrap();
    let late = complete(
        &lifted.state,
        &c,
        194,
        &turn.reply["invocation"],
        json!({"content":[]}),
    );
    let end = late
        .records
        .iter()
        .find(|r| {
            r["type"] == "invocation-ended" && r["data"]["invocation"] == turn.reply["invocation"]
        })
        .unwrap();
    assert_eq!(end["data"]["fleet"], access::id(&a["owner"]).clone());
    assert_eq!(end["data"]["loginResource"], home["id"]);
    let held = invoke(&late.state, &c, 195, root, "call-a.turn.v1", json!({}));
    assert_eq!(first_diagnostic(&held.reply)["ruleId"], "LGN-013");
    assert!(held.external_intents.is_empty());
    let live = invoke(&late.state, &c, 196, root, "call-b.turn.v1", json!({}));
    assert_eq!(live.reply["pending"], true);
    let blocked = invoke(
        &late.state,
        &c,
        197,
        root,
        "logins.retire.v1",
        json!({"object":{"kind":"Resource","name":"login"}}),
    );
    assert_eq!(first_diagnostic(&blocked.reply)["ruleId"], "LGN-011");
}

const ONE_AT_A_TIME: &str = include_str!(
    "../tests/fixtures/cases/conventions/requests/login-resource-one-at-a-time/case.yaml"
);

/// The one-at-a-time project with the core retire hook served by the plain Agent item.
pub(super) fn retiring_project() -> packages::Project {
    let mut project = retired_fixture!("conventions/requests/login-resource-one-at-a-time", "");
    let hook = format!("{CORE}#retire-hook.v1");
    let item = &mut project.manifest.as_mut().unwrap()["implementations"]["plain-agent"];
    item["implements"].as_array_mut().unwrap().push(json!(hook));
    item["tools"][&hook] = json!("retire");
    let agent_type = project
        .documents
        .iter_mut()
        .find(|d| d["kind"] == "Type" && d["metadata"]["name"] == "shared-agent.v1")
        .unwrap();
    agent_type["spec"]["requires"] = json!([hook]);
    agent_type["spec"]["implementation"][&hook] = json!("#plain-agent");
    project
}

fn part_report(
    state: &State,
    c: &Context,
    serial: u32,
    invocation: &Value,
    mut report: Value,
) -> Transition {
    let v = state
        .invocations
        .iter()
        .find(|v| v["id"] == *invocation)
        .unwrap();
    let row = crate::instances::latest(state, &v["object"]).unwrap();
    assert_eq!(v["instance"], row.key.instance);
    report["instance"] = json!(row.key.instance);
    report["object"] = json!(row.key.object);
    report["machine"] = json!(row.key.machine);
    step(
        state,
        Input::SetupReport {
            evidence: evidence(serial),
            invocation: invocation.as_str().unwrap().into(),
            report: serde_json::from_value(report).unwrap(),
        },
        c,
    )
    .unwrap()
}

fn intent<'a>(t: &'a Transition, c: &Context, operation: &str) -> Option<&'a Value> {
    t.external_intents
        .iter()
        .find(|intent| intent["operation"] == c.qualified(operation))
}

fn decided(t: &Transition, action: &str) -> bool {
    t.decisions.iter().any(|d| d.action == action)
}

/// LIF-043, LIF-046 and LGN-013: retirement marks the Agent retired before it asks
/// for the hook's run. That one run keeps the live grant's mount.
#[test]
fn login_resource_retire_hook_runs_with_the_live_grant() {
    let (state, c, _) = run_case(ONE_AT_A_TIME, retiring_project(), 10);
    let root = subject(&state, "Interface", "root")["id"].clone();
    let agent = subject(&state, "Agent", "a").clone();
    let id = agent["id"].as_str().unwrap();
    let link = agent["login_link"].clone();
    let open = |s: &State| access::object_by_id(s, &link["conduit"]).is_some_and(access::open);
    let target = json!({"object":{"kind":"Agent","name":"a"}});
    let retire = invoke(&state, &c, 190, &root, "workers.retire.v1", target.clone());
    let retirement = retire.reply["invocation"].clone();
    let retirement_id = retirement.as_str().unwrap();
    assert!(intent(&retire, &c, "inspect-instance.v1").is_some());
    assert!(
        open(&retire.state),
        "retirement keeps the Agent's own grant open"
    );

    let running = part_report(
        &retire.state,
        &c,
        191,
        &retirement,
        json!({"kind":"inspect-instance","state":"running"}),
    );
    assert!(decided(&running, "dispatch-setup-hook"));
    assert!(intent(&running, &c, "start-instance.v1").is_none());

    let stopped = part_report(
        &retire.state,
        &c,
        192,
        &retirement,
        json!({"kind":"inspect-instance","state":"gone"}),
    );
    assert!(!decided(&stopped, "refuse-login-directory-run"));
    assert!(intent(&stopped, &c, "stop-instance.v1").is_none());
    let run = intent(&stopped, &c, "start-instance.v1").expect("the retire hook needs its run");
    assert_eq!(run["inputs"]["loginMount"], link);
    let mount = |s: &State, invocation: &str| {
        login_resource::mount(
            s,
            id,
            run["inputs"]["instance"].as_str().unwrap(),
            Some(&link),
            invocation,
        )
    };
    let mounted = mount(&stopped.state, retirement_id).unwrap().unwrap();
    assert_eq!(mounted.conduit, link["conduit"]);
    assert_eq!(mounted.resource, link["resource"]);
    for other in ["setup", "00000000-0000-4000-8000-000000192999"] {
        assert!(
            mount(&stopped.state, other).is_err(),
            "{other} is not the retirement"
        );
    }
    let held = login_resource::run_diagnostic(&stopped.state, &agent, None).unwrap();
    assert_eq!(held["ruleId"], "INST-009");
    let setup = invoke(&stopped.state, &c, 193, &root, "workers.set-up.v1", target);
    assert!(
        intent(&setup, &c, "start-instance.v1").is_none(),
        "setup stays denied"
    );
    let turn = invoke(&stopped.state, &c, 193, &root, "call-a.turn.v1", json!({}));
    assert!(turn.external_intents.is_empty(), "model work stays denied");

    let ran = part_report(
        &stopped.state,
        &c,
        194,
        &retirement,
        json!({"kind":"start-instance","outcome":"succeeded"}),
    );
    assert!(decided(&ran, "dispatch-setup-hook"));
    let hook = ran
        .state
        .invocations
        .iter()
        .find(|v| v["operation"] == c.qualified("retire-hook.v1") && v["state"] == "in-progress")
        .unwrap()["id"]
        .clone();
    let mut ended = complete(
        &ran.state,
        &c,
        195,
        &hook,
        json!({"isError":false,"content":[]}),
    );
    if intent(&ended, &c, "stop-instance.v1").is_none() {
        ended = complete(
            &ended.state,
            &c,
            196,
            &hook,
            json!({"isError":false,"content":[]}),
        );
    }
    assert!(
        intent(&ended, &c, "stop-instance.v1").is_some(),
        "{:?}",
        ended.reply
    );
    let stopped = part_report(
        &ended.state,
        &c,
        197,
        &retirement,
        json!({"kind":"stop-instance","outcome":"succeeded"}),
    );
    let ended = stopped
        .records
        .iter()
        .find(|r| r["type"] == "object-change" && r["data"]["action"] == "retirement-ended")
        .expect("retirement settles");
    assert_eq!(ended["data"]["outcome"], "succeeded");
    let parts: Vec<_> = ended["data"]["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p["name"].as_str().unwrap(), p["outcome"].as_str().unwrap()))
        .collect();
    assert_eq!(
        parts,
        [
            ("hook-run", "succeeded"),
            ("hook", "succeeded"),
            ("stop", "succeeded")
        ]
    );
    assert!(
        access::object_by_id(&stopped.state, &agent["id"]).is_none(),
        "confirmed shutdown removes the Agent"
    );
    assert!(
        mount(&stopped.state, retirement_id).is_err(),
        "no run after shutdown"
    );
}

/// Read submitted files through the loader, as a client's project is. The
/// loader's interface comes from the built-in documents, as archives.rs builds it.
fn loaded(files: &[(&str, Value)]) -> packages::Project {
    read_through_loader(files).expect("the loader admits these files")
}

fn read_through_loader(files: &[(&str, Value)]) -> Option<packages::Project> {
    let c = context();
    let builtin = c.builtin.as_ref().unwrap();
    let bytes = serde_json::to_vec(&builtin.documents).unwrap();
    let documents: Vec<_> = conduit_loader::read_bytes(conduit_loader::Syntax::Json, &bytes)
        .unwrap()
        .into_iter()
        .enumerate()
        .map(|(i, root)| conduit_loader::Document {
            file: "builtin.json".into(),
            index: i + 1,
            root,
        })
        .collect();
    let names = conduit_loader::Names {
        core_package: c.core_package.clone(),
        api_version: builtin.documents[0]["apiVersion"].as_str().unwrap().into(),
    };
    let spec = conduit_loader::Specification::from_documents(names, &documents).unwrap();
    let bytes: Vec<_> = files
        .iter()
        .map(|(name, value)| ((*name).to_owned(), serde_json::to_vec(value).unwrap()))
        .collect();
    let project = conduit_loader::read_submitted_files(&bytes, &spec).ok()?;
    Some(packages::Project {
        manifest: project.manifest.map(|file| file.root.to_json()),
        documents: project
            .documents
            .iter()
            .map(|file| file.root.to_json())
            .collect(),
        directory: None,
    })
}

fn agent_login_files() -> (Value, Value, Value, Value, Value) {
    (
        from_json(include_str!(
            "../../../../conformance/language/contracts/agent-login/conduit.json"
        )),
        from_json(include_str!(
            "../../../../conformance/language/contracts/agent-login/types.json"
        )),
        from_json(include_str!(
            "../../../../conformance/language/contracts/agent-login/machines.json"
        )),
        from_json(include_str!(
            "../../../../conformance/language/contracts/agent-login/read-write.json"
        )),
        from_json(include_str!(
            "../../../../conformance/language/contracts/agent-login/read-only.json"
        )),
    )
}

fn resolve(project: packages::Project, c: &Context) -> Value {
    step(
        &State::default(),
        Input::ResolveProject {
            snapshots: vec![],
            builtin: c.builtin.clone().unwrap(),
            project,
        },
        c,
    )
    .unwrap()
    .reply
}

fn sectioned(machines: &Value, objects: &Value) -> packages::Project {
    let (manifest, types, _, _, _) = agent_login_files();
    loaded(&[
        ("conduit.json", manifest),
        ("types.json", types),
        ("machines.json", machines.clone()),
        ("objects.json", objects.clone()),
    ])
}

/// PROTO-003 and LGN-013: resolution compares the login edge's two resolved
/// Machines, like registration. A Machine outside the submission is deferred.
#[test]
fn login_resolution_rejects_a_split_placement() {
    let c = context();
    let (_, _, machines, read_write, _) = agent_login_files();
    let same = resolve(sectioned(&machines, &read_write), &c);
    assert_eq!(same["accepted"], true, "{same}");

    let mut two = machines.clone();
    two["machines"]["second-host"] = machines["machines"]["lab-host"].clone();
    let mut split = read_write.clone();
    split["resources"]["lab-login"]["machine"] = json!("second-host");
    let reply = resolve(sectioned(&two, &split), &c);
    assert_eq!(reply["accepted"], false, "{reply}");
    let diagnostics = reply["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.len(), 1, "{reply}");
    assert_eq!(diagnostics[0]["ruleId"], "PROTO-003");
    let text = diagnostics[0]["message"]["text"].as_str().unwrap();
    for name in ["coder--model-login", "lab-host", "second-host"] {
        assert!(text.contains(name), "{name} missing from {text}");
    }
    assert!(!text.contains("http"), "{text}");

    // The second Machine declared but unused changes nothing.
    assert_eq!(resolve(sectioned(&two, &read_write), &c)["accepted"], true);
    // A Machine this submission cannot see is registration's to place.
    let mut external = read_write.clone();
    external["resources"]["lab-login"]["machine"] = json!("elsewhere");
    let reply = resolve(sectioned(&machines, &external), &c);
    assert_eq!(reply["accepted"], true, "{reply}");
}

/// LGN-013 is decidable without the Agent's Machine, so an external Machine
/// does not hide it. Placement faults keep their priority.
#[test]
fn login_resolution_reports_lgn013_beside_an_external_machine() {
    let c = context();
    let (_, _, machines, read_write, read_only) = agent_login_files();
    let original = resolve(sectioned(&machines, &read_only), &c);
    assert_eq!(original["diagnostics"][0]["ruleId"], "LGN-013");
    for (objects, accepted) in [(&read_write, true), (&read_only, false)] {
        let mut objects = objects.clone();
        objects["agents"]["coder"]["machine"] = json!("elsewhere");
        let reply = resolve(sectioned(&machines, &objects), &c);
        assert_eq!(reply["accepted"], accepted, "{reply}");
        if !accepted {
            let diagnostics = reply["diagnostics"].as_array().unwrap();
            assert_eq!(diagnostics.len(), 1, "{reply}");
            assert_eq!(diagnostics[0]["ruleId"], "LGN-013");
            assert_eq!(
                diagnostics[0]["message"],
                original["diagnostics"][0]["message"]
            );
        }
    }
    // An actual placement fault still wins over the login fault.
    let mut wrong = read_only.clone();
    wrong["agents"]["coder"]
        .as_object_mut()
        .unwrap()
        .remove("machine");
    let reply = resolve(sectioned(&machines, &wrong), &c);
    assert_eq!(reply["accepted"], false, "{reply}");
    assert_ne!(reply["diagnostics"][0]["ruleId"], "LGN-013", "{reply}");
}

fn login_template_project(operations: Value, object: bool) -> (Value, Value) {
    let (manifest, types, _, _, _) = agent_login_files();
    let mut documents = types.as_array().unwrap().clone();
    documents.push(
        json!({"apiVersion":"github.com/shrav-k/conduit/v0","kind":"Agent",
        "metadata":{"name":"worker"},"spec":{"type":"#coder.v1","conduits":{"model-login":
        {"from":"login-access","target":{"kind":"Resource","name":"login"}}}}}),
    );
    documents.push(json!({"apiVersion":"github.com/shrav-k/conduit/v0","kind":"Conduit",
        "metadata":{"name":"login-access"},"spec":{"protocol":"filesystem","operations":operations}}));
    if object {
        documents.push(
            json!({"apiVersion":"github.com/shrav-k/conduit/v0","kind":"Agent",
            "metadata":{"name":"coder"},"from":"worker","machine":"local","owner":"workers"}),
        );
    }
    (manifest, json!(documents))
}

/// LGN-013 covers the template's own declaration, so resolution reports a
/// read-only login template once at that declaration, selected or not.
#[test]
fn login_resolution_checks_an_unselected_template() {
    let c = context();
    for loader in [false, true] {
        let project = |operations: Value, object: bool| {
            let (manifest, documents) = login_template_project(operations, object);
            if loader {
                loaded(&[("conduit.json", manifest), ("documents.json", documents)])
            } else {
                project(&manifest.to_string(), &documents.to_string())
            }
        };
        let valid = project(json!(["read", "write"]), false);
        assert_eq!(
            resolve(valid.clone(), &c)["accepted"],
            true,
            "loader {loader}"
        );
        assert_eq!(
            register(&start(&c), valid, 70, &c).reply["accepted"],
            true,
            "loader {loader}"
        );
        let read_only = project(json!(["read"]), false);
        let resolved = resolve(read_only.clone(), &c);
        let registered = register(&start(&c), read_only, 71, &c).reply;
        for reply in [&resolved, &registered] {
            assert_eq!(reply["accepted"], false, "loader {loader}: {reply}");
            let diagnostics = reply["diagnostics"].as_array().unwrap();
            assert_eq!(diagnostics.len(), 1, "loader {loader}: {reply}");
            assert_eq!(diagnostics[0]["ruleId"], "LGN-013");
        }
        assert_eq!(
            resolved["diagnostics"][0]["message"],
            registered["diagnostics"][0]["message"]
        );
        assert_eq!(
            resolved["diagnostics"][0]["locations"],
            registered["diagnostics"][0]["locations"]
        );
        let selected = resolve(project(json!(["read"]), true), &c);
        assert_eq!(
            selected["diagnostics"], resolved["diagnostics"],
            "once, at the template"
        );
    }
}

/// Forward the Agent's default to the Conduit. Without a default, only
/// the object that supplies the operations can settle LGN-013.
#[test]
fn login_resolution_forwards_template_inputs_to_the_conduit() {
    let c = context();
    for (default, accepted) in [
        (Some(json!(["read", "write"])), true),
        (Some(json!(["read"])), false),
        (None, true),
    ] {
        let (manifest, mut documents) = login_template_project(Value::Null, false);
        let templates = documents.as_array_mut().unwrap();
        let (conduit, rest) = templates.split_last_mut().unwrap();
        conduit["spec"] = json!({"protocol":"filesystem",
            "inputs":{"ops":{"schema":{}, "to":["/operations"]}}});
        let agent = rest.last_mut().unwrap();
        agent["spec"]["inputs"] = json!({"access":{"schema":{},
            "to":["/conduits/model-login/arguments/ops"]}});
        if let Some(operations) = default {
            agent["spec"]["inputs"]["access"]["default"] = operations;
        }
        let project = loaded(&[("conduit.json", manifest), ("documents.json", documents)]);
        let resolved = resolve(project.clone(), &c);
        let registered = register(&start(&c), project, 71, &c).reply;
        assert_eq!(resolved["accepted"], accepted, "{resolved}");
        assert_eq!(registered["accepted"], accepted, "{registered}");
        if !accepted {
            assert_eq!(resolved["diagnostics"].as_array().unwrap().len(), 1);
            assert_eq!(resolved["diagnostics"][0]["ruleId"], "LGN-013");
            assert_eq!(resolved["diagnostics"], registered["diagnostics"]);
        }
    }
}

/// LGN-013 and the crate's embedding rule: the loader rejects a Type `login`
/// that is not a local Conduit name. A caller that skips the loader gets an
/// error from resolution and from registration: no acceptance, no Conduit
/// reason and no panic.
#[test]
fn login_malformed_embedded_name_is_an_error() {
    let c = context();
    let (manifest, valid) = login_template_project(json!(["read", "write"]), true);
    assert_eq!(valid[0]["metadata"]["name"], "coder.v1");
    let direct = project(&manifest.to_string(), &valid.to_string());
    assert_eq!(resolve(direct, &c)["accepted"], true);
    // This start state has no login Resource to place an Agent against, so
    // the registration control submits the templates alone.
    let (_, templates) = login_template_project(json!(["read", "write"]), false);
    let templates = project(&manifest.to_string(), &templates.to_string());
    assert_eq!(
        register(&start(&c), templates, 72, &c).reply["accepted"],
        true
    );
    for malformed in [json!({"place": "/login"}), json!("Model Login"), json!(7)] {
        let mut documents = valid.clone();
        documents[0]["spec"]["login"] = malformed.clone();
        assert!(
            read_through_loader(&[
                ("conduit.json", manifest.clone()),
                ("documents.json", documents.clone()),
            ])
            .is_none(),
            "the loader admitted login {malformed}"
        );
        let direct = project(&manifest.to_string(), &documents.to_string());
        let resolved = step(
            &State::default(),
            Input::ResolveProject {
                snapshots: vec![],
                builtin: c.builtin.clone().unwrap(),
                project: direct.clone(),
            },
            &c,
        );
        let registered = step(
            &start(&c),
            Input::RegisterProject {
                snapshots: vec![],
                builtin: c.builtin.clone().unwrap(),
                project: direct,
                evidence: evidence(73),
                request: registration_request(&c),
            },
            &c,
        );
        for (route, result) in [("resolution", resolved), ("registration", registered)] {
            let Err(error) = result else {
                panic!("{route} took login {malformed} without an error");
            };
            assert!(
                error.contains("coder.v1") && error.contains("LGN-013"),
                "{route}: {error}"
            );
            assert!(!error.contains("/login"), "{route}: {error}");
        }
    }
}

/// LIF-044, CON-004 and LGN-013: after its grant closes, setup fails at the
/// login declaration by name. It makes no Conduit, mount or run.
#[test]
fn login_setup_after_close_reports_the_declaration() {
    let (state, c, _) = run_case(
        ONE_AT_A_TIME,
        retired_fixture!("conventions/requests/login-resource-one-at-a-time", ""),
        10,
    );
    let root = subject(&state, "Interface", "root")["id"].clone();
    let a = subject(&state, "Agent", "a").clone();
    let path = access::object_by_id(&state, &a["login_link"]["conduit"])
        .unwrap()
        .clone();
    let closed = invoke(
        &state,
        &c,
        200,
        &root,
        "access.close.v1",
        json!({"conduit":path["name"]}),
    );
    assert_eq!(closed.reply["isError"], false, "{}", closed.reply);
    assert!(access::object_by_id(&closed.state, &path["id"]).is_none());
    let conduits = |s: &State| -> Vec<Value> {
        s.objects
            .iter()
            .filter(|o| o["kind"] == "Conduit")
            .map(|o| o["id"].clone())
            .collect()
    };
    let setup = invoke(
        &closed.state,
        &c,
        201,
        &root,
        "workers.set-up.v1",
        json!({"object":{"kind":"Agent","name":"a"}}),
    );
    assert!(setup.external_intents.is_empty(), "no run or mount");
    assert_eq!(
        conduits(&setup.state),
        conduits(&closed.state),
        "no new Conduit"
    );
    assert!(!decided(&setup, "refuse-login-directory-run"));
    let outcome = &setup.reply["_meta"][format!("{META}outcome")];
    assert!(
        outcome.is_string() && outcome != "succeeded",
        "{}",
        setup.reply
    );
    let held = access::object_by_id(&setup.state, &a["id"]).unwrap();
    assert_eq!(
        held["login_link"], a["login_link"],
        "the binding is unchanged"
    );
    let parts = held["status"]["setup"]["parts"].as_array().unwrap();
    assert_eq!(parts.len(), 1, "{parts:?}");
    assert_eq!(parts[0]["name"], "model-login");
    assert_eq!(parts[0]["outcome"], "conflict");
    assert_eq!(parts[0]["diagnostics"][0]["ruleId"], "CON-004");
    // The other Agent's grant and setup are untouched.
    let other = invoke(
        &closed.state,
        &c,
        202,
        &root,
        "workers.set-up.v1",
        json!({"object":{"kind":"Agent","name":"b"}}),
    );
    assert_eq!(other.reply["pending"], true, "{}", other.reply);
}

#[test]
fn retirement_preserves_the_other_agents_shared_login() {
    // Only the setup prefix and a scripted model account observation.
    let mut case = from_json(include_str!(
        "../tests/fixtures/cases/conventions/requests/login-resource-lapse/case.yaml"
    ));
    case["steps"][14]["input"]["completion"]["result"]["structuredContent"]["modelAccount"] =
        json!("example-account");
    // The surviving Agent needs a current included-usage observation (IMP-013).
    let (state, c, _) = included_case(
        &case.to_string(),
        crate::guard_tests::discovered_guarded(),
        15,
    );
    let root = &subject(&state, "Interface", "root")["id"];
    let login = subject(&state, "Resource", "login");
    let agent = &subject(&state, "Agent", "a")["id"];
    let peer = &subject(&state, "Agent", "b")["id"];
    let retired = invoke(
        &state,
        &c,
        210,
        root,
        "workers.retire.v1",
        json!({"object":{"kind":"Agent","name":"a"}}),
    );
    assert_eq!(retired.external_intents.len(), 1);
    let stop = &retired.external_intents[0];
    assert_eq!(stop["operation"], c.qualified("stop-instance.v1"));
    assert_eq!(stop["subject"], *agent);
    let ended = step(
        &retired.state,
        Input::SetupReport {
            evidence: evidence(211),
            invocation: stop["invocation"].as_str().unwrap().into(),
            report: lifecycle::Report::StopInstance {
                instance: stop["inputs"]["instance"].as_str().unwrap().into(),
                object: agent.as_str().unwrap().into(),
                machine: stop["inputs"]["machine"].as_str().unwrap().into(),
                outcome: "succeeded".into(),
            },
        },
        &c,
    )
    .unwrap();
    assert_eq!(ended.reply["isError"], false);
    assert!(access::object_by_id(&ended.state, agent).is_none());
    assert_eq!(subject(&ended.state, "Resource", "login"), login);
    assert_eq!(
        instances::latest(&ended.state, peer),
        instances::latest(&state, peer)
    );
    assert!(
        ended
            .state
            .objects
            .iter()
            .all(|o| access::id(&o["consumer"]) != agent)
    );
    let call = invoke(&ended.state, &c, 212, root, "call-b.turn.v1", json!({}));
    assert_eq!(
        call.reply["pending"], true,
        "{}",
        call.reply["structuredContent"]["diagnostics"]
    );
    assert_eq!(call.external_intents[0]["target"], *peer);
}
