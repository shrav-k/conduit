//! Authorization, attribution and request IDs for secret reads. No material
//! enters State. Starting with own secrets requires a private delivery channel.
use crate::{
    Allocation, Context, Result, Transition, access, decision, lifecycle, requests, schemas,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub(crate) fn prepare_run(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
) -> Result<()> {
    let subject = &t.state.invocations[i]["object"];
    if let Some(diagnostic) = crate::instances::unsettled_stop(&t.state, subject) {
        return lifecycle::provider_part_unavailable(t, a, c, i, diagnostic);
    }
    if crate::instances::latest(&t.state, subject).is_some_and(|r| r.live()) {
        return lifecycle::provider_part_unavailable(
            t,
            a,
            c,
            i,
            json!({"level":"error","ruleId":"INST-001","message":{"text":"The previous unit was not confirmed gone. No new Instance was started."}}),
        );
    }

    if !crate::placement::start(t, a, c, i)? {
        return Ok(());
    }
    let v = &t.state.invocations[i];
    let object = access::object(&t.state, &v["object"]).ok_or("run subject missing")?;
    if let Some(diagnostic) = directory_rejection(&t.state, object, v) {
        return refuse_directory_run(t, a, c, i, diagnostic);
    }
    if let Some(machine) = access::object_by_id(&t.state, &object["machine"])
        && let Err((rule, why)) = crate::machines::execution_provider(&t.state, machine, c)
    {
        return lifecycle::provider_part_unavailable(
            t,
            a,
            c,
            i,
            json!({"level":"error","ruleId":rule,"message":{"text":why}}),
        );
    }
    let (inputs, bindings) = lifecycle::run_inputs(object, v, c)?;
    match run_selection(&t.state, object, &v["setup"]["item"]) {
        RunSelection::Supported => {}
        RunSelection::Refused(message) => return lifecycle::run_failed(t, a, c, i, message),
    };
    let resources: BTreeSet<_> = bindings
        .as_object()
        .unwrap()
        .values()
        .flat_map(|m| m.as_object().unwrap().values().filter_map(Value::as_str))
        .collect();
    if resources.is_empty() {
        return emit_run(t, a, c, i, inputs);
    }
    let v = &mut t.state.invocations[i];
    if v.get("retirement").is_some() {
        v["retirement"]["phase"] = json!("read-secrets");
    } else if v.get("provider_restart").is_none() {
        v["setup"]["run_phase"] = json!("read-secrets");
    }
    t.state.invocations[i]["secret_reads"] = json!({"targets":resources,"reads":{}});
    advance(t, a, c, i)
}

enum RunSelection {
    Supported,
    Refused(String),
}

fn run_selection(state: &crate::State, object: &Value, selected: &Value) -> RunSelection {
    if let Some(machine) = access::object(state, &object["machine"])
        && machine["first_start"] != true
    {
        let item = selected["selection"].as_str().unwrap_or("implementation");
        if crate::selected_relative_program(object, selected)
            && state.selected_package_item(object, selected).is_none()
        {
            return RunSelection::Refused(format!(
                "item {item} is a relative program outside an installed package on Machine {}. Only the controller's Machine starts it (INST-001).",
                machine["name"]
            ));
        }
    }
    RunSelection::Supported
}

pub(crate) fn store(object: &Value, c: &Context) -> bool {
    object["kind"] == "Resource"
        && ["get-secret.v1", "set-secret.v1"].iter().all(|op| {
            object["resolved_implementations"]
                .get(c.qualified(op))
                .is_some()
        })
}

pub(crate) fn is_own_runner_provider(object: &Value, c: &Context) -> bool {
    ["start-instance.v1", "list-machines.v1", "fetch-package.v1"]
        .into_iter()
        .any(|operation| {
            object["resolved_implementations"]
                .get(c.qualified(operation))
                .is_some()
        })
}

fn emit_run(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    inputs: Value,
) -> Result<()> {
    if crate::placement::stale(t, a, c, i)? {
        return Ok(());
    }
    let v = t.state.invocations[i].clone();
    let object = access::object(&t.state, &v["object"]).ok_or("run subject missing")?;
    if let Some(diagnostic) = directory_rejection(&t.state, object, &v) {
        return refuse_directory_run(t, a, c, i, diagnostic);
    }
    if crate::machines::unready(&t.state, object).is_some()
        || crate::instances::latest(&t.state, &v["object"]).is_some_and(|r| r.blocks_start())
    {
        return unavailable(t, a, c, i);
    }
    let native = access::object_by_id(&t.state, &object["machine"])
        .is_some_and(|m| m["first_start"] == true);
    let provider = is_own_runner_provider(object, c);
    let stored = &mut t.state.invocations[i];
    stored.as_object_mut().unwrap().remove("secret_reads");
    if v.get("provider_restart").is_some() {
        stored["provider_restart"]["phase"] = json!("run");
    } else if v.get("retirement").is_some() {
        stored["retirement"]["phase"] = json!("run");
    } else {
        stored["setup"]["run_phase"] = json!("run");
        if provider {
            // Keep the run ledger keys written by 218 readable after upgrading.
            stored["secret_provider_run"] = json!("asked");
        }
        if native {
            launch_pending(&mut t.state, i);
        }
    }
    lifecycle::emit(t, a, c, i, "start-instance.v1", inputs, None)
}

fn directory_rejection(state: &crate::State, object: &Value, invocation: &Value) -> Option<Value> {
    // LIF-043, LIF-046: a retirement's own hook run is checked against that retirement.
    let retirement = invocation
        .get("retirement")
        .and_then(|_| invocation["id"].as_str());
    crate::login_resource::run_diagnostic(state, object, retirement)
}

fn refuse_directory_run(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    diagnostic: Value,
) -> Result<()> {
    let invocation = &mut t.state.invocations[i];
    invocation.as_object_mut().unwrap().remove("secret_reads");
    t.decisions.push(decision(
        "refuse-login-directory-run",
        &["INST-009", "INST-001"],
        &[],
        json!({"object":invocation["object"]}),
        vec![],
    ));
    lifecycle::provider_part_unavailable(t, a, c, i, diagnostic)
}

fn unavailable(t: &mut Transition, a: &mut Allocation<'_>, c: &Context, i: usize) -> Result<()> {
    let v = &mut t.state.invocations[i];
    v.as_object_mut().unwrap().remove("secret_reads");
    if v.get("provider_restart").is_some() {
        return restart_ended(t, a, c, i, "unavailable");
    }
    if v.get("retirement").is_some() {
        return crate::retirement::run_unavailable(t, a, c, i);
    }
    lifecycle::run_unavailable(t, a, c, i)
}

fn advance(t: &mut Transition, a: &mut Allocation<'_>, c: &Context, i: usize) -> Result<()> {
    if crate::placement::stale(t, a, c, i)? {
        return Ok(());
    }
    let v = t.state.invocations[i].clone();
    let owner = access::object(&t.state, &v["object"]);
    if v["state"] != "in-progress" || v["cancelled"] == true {
        return Ok(());
    }
    if owner.is_none_or(|o| o["state"] == "retired" && v.get("retirement").is_none()) {
        return unavailable(t, a, c, i);
    }
    if v.get("provider_restart").is_some()
        && v["provider_restart"]["sweep"] != true
        && !t
            .state
            .invocations
            .iter()
            .any(|waiter| awaiting_restart(waiter, &v["id"]))
    {
        return unavailable(t, a, c, i);
    }
    let Some(target) = v["secret_reads"]["targets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|target| {
            v["secret_reads"]["reads"]
                .get(target.as_str().unwrap())
                .is_none()
        })
    else {
        // The test receiver can exercise reads but cannot launch a workload.
        return unavailable(t, a, c, i);
    };
    let id = a.next(&mut t.state)?;
    // SEC-011 attributes a reread to the original setup. secret_read.run
    // still links the active attempt for completion and cancellation.
    let serving = v["provider_restart"].get("setup").unwrap_or(&v["id"]);
    let op = c.qualified("get-secret.v1");
    t.state.invocations.push(json!({
        "id":id, "attempt":1, "state":"in-progress", "operation":op, "sender":v["object"],
        "caller":v["caller"], "serving":serving, "target":target, "arguments":{},
        "secret_read":{"run":v["id"],"phase":"deciding"}
    }));
    let read = t.state.invocations.len() - 1;
    t.state.invocations[i]["secret_reads"]["reads"][target.as_str().unwrap()] = json!(id);
    decide(t, a, c, read)
}

fn launch_grants<'a>(
    state: &'a crate::State,
    v: &'a Value,
    c: &'a Context,
) -> impl Iterator<Item = &'a Value> {
    let op = v["operation"].as_str().unwrap_or("");
    state.objects.iter().filter(move |path| {
        access::open(path)
            && access::id(&path["consumer"]) == &v["sender"]
            && access::id(&path["target"]) == &v["target"]
            && path.get("protocol").is_none()
            && op == c.qualified("get-secret.v1")
            && crate::grants::listed_in(path, &c.core_package)
                .is_ok_and(|ops| ops.len() == 1 && ops[0].name == op)
            && access::object(state, &v["sender"]).is_some_and(|o| o["kind"] == "Resource")
    })
}

fn launch_filters(path: &Value, c: &Context) -> Vec<Value> {
    path["requirements"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.values())
        .filter(|r| {
            r["requirement"]
                .as_str()
                .is_some_and(|q| !q.starts_with(&format!("{}#", c.core_package)))
        })
        .cloned()
        .collect()
}

pub(crate) fn current_grant(state: &crate::State, v: &Value, c: &Context) -> bool {
    let mut grants = launch_grants(state, v, c);
    let Some(path) = grants.next() else {
        return false;
    };
    grants.next().is_none()
        && path["id"] == v["conduit"]
        && v["filters"] == json!(launch_filters(path, c))
        && state.invocations.iter().any(|run| {
            run["id"] == v["secret_read"]["run"]
                && run["state"] == "in-progress"
                && run["cancelled"] != true
                && run["object"] == v["sender"]
                && run["caller"] == v["caller"]
                && run["provider_restart"].get("setup").unwrap_or(&run["id"]) == &v["serving"]
        })
}

type Refusal = (&'static str, &'static str);

fn authorize_read(
    t: &Transition,
    c: &Context,
    v: &Value,
    run: usize,
) -> (Option<Value>, Option<Refusal>) {
    let op = v["operation"].as_str().unwrap();
    let target = access::object(&t.state, &v["target"]);
    let (first, multiple) = {
        let mut paths = launch_grants(&t.state, v, c);
        (paths.next(), paths.next().is_some())
    };
    let path = first.filter(|_| !multiple);
    let retiring = t.state.invocations[run].get("retirement").is_some();
    let consumer = access::object(&t.state, &v["sender"]);
    let implementation = target
        .and_then(|o| o["resolved_implementations"].get(op))
        .cloned();
    let rejection = if consumer.is_none_or(|o| o["state"] == "retired" && !retiring) {
        Some(("refused", "ACC-039"))
    } else if first.is_none() {
        Some(("refused", "ACC-001"))
    } else if multiple {
        Some(("refused", "SEC-010"))
    } else if target.is_none_or(|o| o["state"] != "ready")
        || implementation.as_ref().is_none()
        || target.is_some_and(|o| {
            !store(o, c)
                || lifecycle::machine_unready(&t.state, o).is_some()
                || (o.get("machine").is_some()
                    && !t.state.objects.iter().any(|m| {
                        m["first_start"] == true
                            && m["kind"] == "Machine"
                            && crate::machines::placed_on(o, m)
                    }))
        })
    {
        Some(("unavailable", "CON-024"))
    } else {
        None
    };
    (path.cloned(), rejection)
}

// Decide every route without opening a reader, discovery session or restart.
// A denied route takes precedence over the lack of a delivery channel.
fn withhold_delivery(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    run: usize,
    first: usize,
    first_refusal: Option<Refusal>,
) -> Result<()> {
    let parent = t.state.invocations[run].clone();
    let subject = access::object(&t.state, &parent["object"]).ok_or("SEC-010: missing consumer")?;
    let name = crate::login_resource::label(subject);
    let (_, bindings) = lifecycle::run_inputs(subject, &parent, c)?;
    let mut routes = Vec::new();
    let mut decisive = None;
    let initial = t.state.invocations[first].clone();
    for (n, target) in parent["secret_reads"]["targets"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let (index, refusal) = if n == 0 {
            (first, first_refusal)
        } else {
            let id = a.next(&mut t.state)?;
            let mut v = initial.clone();
            v["id"] = json!(id);
            v["target"] = target.clone();
            v["state"] = json!("in-progress");
            v.as_object_mut().unwrap().remove("conduit");
            let (path, rejection) = authorize_read(t, c, &v, run);
            if let Some(path) = path {
                v["conduit"] = path["id"].clone();
            }
            let index = t.state.invocations.len();
            t.state.invocations.push(v);
            (index, rejection)
        };
        let v = &t.state.invocations[index];
        let route = access::object_by_id(&t.state, &v["conduit"])
            .map(crate::login_resource::label)
            .unwrap_or_else(|| "no unique Conduit".into());
        let resource = access::object_by_id(&t.state, target)
            .map(crate::login_resource::label)
            .unwrap_or_else(|| "missing Resource".into());
        for kind in ["environment", "packageArguments"] {
            for (key, value) in bindings[kind].as_object().into_iter().flatten() {
                if value == target {
                    routes.push(format!("{kind}.{key} through {route} to {resource}"));
                }
            }
        }
        if let Some((reason, rule)) = refusal
            && (decisive.is_none() || reason == "refused")
        {
            decisive = Some(rule);
        }
        record_decision(t, a, c, index, refusal)?;
        let (reason, rule) = refusal.unwrap_or(("unavailable", "SEC-025"));
        let read = &mut t.state.invocations[index];
        read["state"] = json!(reason);
        let data =
            json!({"invocation":read["id"],"reason":reason,"ruleId":rule,"dispatched":false});
        requests::record(t, a, c, "request-ended", data)?;
        requests::compact_ended_invocation(&mut t.state.invocations[index], c);
    }
    t.state.invocations[run]
        .as_object_mut()
        .unwrap()
        .remove("secret_reads");
    let rule = decisive.unwrap_or("SEC-025");
    let why = if decisive.is_some() {
        "Access to a required secret Resource was denied or unavailable."
    } else {
        "There is no private launch receiver."
    };
    lifecycle::provider_part_unavailable(
        t,
        a,
        c,
        run,
        json!({"level":"error","ruleId":rule,
        "message":{"text":format!("{rule}: {name} cannot start. {why} {}. No read or start was dispatched (LIF-044).",routes.join(", "))}}),
    )
}

fn decide(t: &mut Transition, a: &mut Allocation<'_>, c: &Context, i: usize) -> Result<()> {
    let v = t.state.invocations[i].clone();
    let run = find(t, &v["secret_read"]["run"])?;
    // Discovery or restarting the reader may have outlived this placement.
    if crate::placement::stale(t, a, c, run)? {
        return end(t, a, c, i, "unavailable", Some("INST-007"), None);
    }
    let (path, rejection) = authorize_read(t, c, &v, run);
    if let Some(p) = &path {
        t.state.invocations[i]["conduit"] = p["id"].clone();
    } else {
        t.state.invocations[i]
            .as_object_mut()
            .unwrap()
            .remove("conduit");
    }
    if !c.own_launch_receiver {
        return withhold_delivery(t, a, c, run, i, rejection);
    }
    if let Some((reason, rule)) = rejection {
        record_decision(t, a, c, i, Some((reason, rule)))?;
        return end(t, a, c, i, reason, Some(rule), None);
    }
    let op = v["operation"].as_str().unwrap();
    let implementation = access::object(&t.state, &v["target"])
        .and_then(|o| o["resolved_implementations"].get(op))
        .cloned();

    let path = path.unwrap();
    let filters = launch_filters(&path, c);
    let object = access::object(&t.state, &v["target"]).unwrap().clone();
    let held = crate::registration::publication_object(&object, c)?;
    let (_, _, contract) = schemas::operation(&held, op, &c.core_package)?;
    let implementation = implementation.unwrap();
    let read = &mut t.state.invocations[i];
    read["filters"] = json!(filters);
    read["plain"] = json!(implementation["item"]["plain"] == true);
    read["implementation"] = implementation;
    read["config"] = object["config"].clone();
    read["revision"] = object["revision"].clone();
    read["held_target"] = held;
    read["contract"] = contract;
    if read["plain"] == true || v["secret_read"]["phase"] == "discovered" {
        read["secret_read"]["phase"] = json!("dispatched");
        record_decision(t, a, c, i, None)?;
        requests::record(
            t,
            a,
            c,
            "invocation-dispatched",
            json!({"invocation":v["id"],"attempt":1}),
        )?;
        t.external_intents
            .push(requests::dispatch_intent(&t.state.invocations[i], false, c));
    } else {
        read["secret_read"]["phase"] = json!("discover");
        t.external_intents.push(requests::discovery_intent(read, c));
    }
    t.reply = json!({"pending":true,"invocation":t.state.invocations[run]["id"]});
    Ok(())
}

fn record_decision(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    refusal: Option<(&str, &str)>,
) -> Result<()> {
    let mut data = json!({"invocation":t.state.invocations[i]["id"],"permitted":refusal.is_none()});
    if !c.own_launch_receiver {
        data["dispatched"] = json!(false);
    }
    if let Some((reason, rule)) = refusal {
        data["dispatched"] = json!(false);
        data["reason"] = json!(reason);
        data["ruleId"] = json!(rule);
        if reason == "refused" {
            data["refusalTier"] = json!(refusal_tier(t, c, i)?);
        }
    }
    requests::record(t, a, c, "access-decision", data.clone())?;
    t.decisions.push(decision(
        "decide-secret-read",
        &["SEC-010", "SEC-011", "REC-001"],
        &[],
        data,
        vec![],
    ));
    Ok(())
}

fn refusal_tier(t: &Transition, c: &Context, i: usize) -> Result<u8> {
    crate::explain::tier(&t.state, &read_route(&t.state.invocations[i]), c)
}

fn read_route(read: &Value) -> Value {
    json!({"consumer":read["caller"],"readingConsumer":read["sender"],
        "target":read["target"],"conduit":read["conduit"],"operation":read["operation"]})
}

fn refused_result(
    state: &crate::State,
    c: &Context,
    read: &Value,
    rule: &str,
    restriction: Option<&Value>,
) -> Result<Value> {
    let diagnostic = crate::explain::diagnostic(state, &read_route(read), c, "refused", rule)?;
    let message = diagnostic["message"]["text"].clone();
    let mut result = requests::envelope(
        c,
        None,
        Some("refused"),
        Some(&read["id"]),
        Some(&[diagnostic]),
        None,
        json!([]),
        restriction,
    );
    result["content"][0]["text"] = message;
    Ok(result)
}

fn find(t: &Transition, id: &Value) -> Result<usize> {
    t.state
        .invocations
        .iter()
        .position(|v| v["id"] == *id)
        .ok_or("secret read invocation missing".into())
}

pub(crate) fn complete(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    attempt: u64,
    completion: requests::Completion,
) -> Result<()> {
    let v = t.state.invocations[i].clone();
    if v["state"] != "in-progress" || v["attempt"] != attempt {
        t.reply = json!({"ignored":true});
        return Ok(());
    }
    if matches!(
        completion,
        requests::Completion::LeaseExpired { .. } | requests::Completion::EpochRefused
    ) {
        t.state.invocations[i]["secret_read"]["role_refused"] = json!(true);
        let cause = if matches!(completion, requests::Completion::EpochRefused) {
            "MCH-036"
        } else {
            "ACC-001"
        };
        record_decision(t, a, c, i, Some(("refused", "ACC-001")))?;
        return end(t, a, c, i, "refused", Some(cause), None);
    }
    if matches!(completion, requests::Completion::NoReceiver) {
        record_decision(t, a, c, i, Some(("unavailable", "SEC-025")))?;
        return end(t, a, c, i, "unavailable", Some("SEC-025"), None);
    }
    if v["secret_read"]["phase"] == "discover" {
        let extension = format!("{}implementation-interface", c.meta_prefix);
        if let requests::Completion::Result { result } = completion
            && result["capabilities"]["extensions"][&extension]["revision"] == "v0"
        {
            t.state.invocations[i]["secret_read"]["phase"] = json!("discovered");
            return decide(t, a, c, i);
        }
        t.state.invocations[i]["extensionRevision"] = json!("v0");
        t.state.invocations[i]["requiredCapabilities"] =
            json!({"extensions":{extension:{"revision":"v0"}}});
        record_decision(t, a, c, i, Some(("unavailable", "IFC-037")))?;
        return end(t, a, c, i, "unavailable", Some("IFC-037"), None);
    }
    if v["secret_read"]["phase"] != "dispatched" {
        t.reply = json!({"ignored":true});
        return Ok(());
    }
    if matches!(completion, requests::Completion::ClientToken { .. }) {
        return end(t, a, c, i, "failed", Some("CLT-002"), None);
    }
    let mut outcome = "unknown";
    if let requests::Completion::Result { result } = completion {
        // IFC-009: no outcome or filter reason counts before the typed decode.
        let typed = requests::tool_result(&result);
        let meta = &result["_meta"];
        let stated = meta.get(format!("{}outcome", c.meta_prefix));
        let reason = meta.get(format!("{}reason", c.meta_prefix));
        if typed.is_some()
            && (result["isError"] != true || result.get("structuredContent").is_none())
        {
            if v["plain"] == true {
                outcome = if result["isError"] == true {
                    "failed"
                } else {
                    "succeeded"
                };
            } else if stated.is_none()
                && result["isError"] == true
                && let Some(reason @ ("refused" | "unavailable")) = reason.and_then(Value::as_str)
                && let Some(restriction) = meta.get(format!("{}restriction", c.meta_prefix))
                && v["filters"]
                    .as_array()
                    .is_some_and(|f| f.contains(restriction))
            {
                let rule = if reason == "refused" {
                    "ACC-008"
                } else {
                    "ACC-014"
                };
                t.validated_reason = Some((reason.into(), restriction.clone()));
                return end(t, a, c, i, reason, Some(rule), Some(restriction));
            } else if reason.is_none()
                && meta.get(format!("{}restriction", c.meta_prefix)).is_none()
            {
                outcome = match (stated.and_then(Value::as_str), result["isError"] == true) {
                    (Some("succeeded"), false) => "succeeded",
                    (Some("failed"), true) => "failed",
                    _ => "unknown",
                };
            }
        }
        if outcome == "succeeded" {
            let operation = v["operation"].as_str().unwrap();
            let (env, scope, _) =
                schemas::operation(&v["held_target"], operation, &c.core_package)?;
            let outputs = &result["structuredContent"];
            if !outputs["value"].is_string()
                || !env.valid(
                    &scope,
                    &v["contract"]["spec"]["outputSchema"],
                    outputs,
                    &c.core_package,
                )?
            {
                outcome = "unknown";
            }
        }
    } else if let requests::Completion::ProtocolError { code, data } = completion {
        if v["plain"] == true {
            outcome = "failed";
        } else if code == -32021
            && data["requiredCapabilities"]["extensions"]
                [format!("{}implementation-interface", c.meta_prefix)]["revision"]
                .is_string()
        {
            t.state.invocations[i]["extensionRevision"] = json!("v0");
            outcome = "failed";
        }
    }
    end(t, a, c, i, outcome, None, None)
}

fn end(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    status: &str,
    rule: Option<&str>,
    restriction: Option<&Value>,
) -> Result<()> {
    // Only record the diagnostic's rule and tier. The result belongs to the controller;
    // the enclosing request receives its own ending for the unavailable part.
    let refusal = if status == "refused" {
        // The access refusal stays ACC-001. Keep the role's epoch cause
        // for the enclosing setup's remedy, as for a refused restart.
        let rule = match rule.ok_or("refused read has no rule")? {
            "MCH-036" => "ACC-001",
            rule => rule,
        };
        Some(refused_result(
            &t.state,
            c,
            &t.state.invocations[i],
            rule,
            restriction,
        )?)
    } else {
        None
    };
    let v = &mut t.state.invocations[i];
    v["state"] = json!(status);
    let mut data = json!({"invocation":v["id"]});
    if let Some(revision) = v.get("extensionRevision") {
        data["extensionRevision"] = revision.clone();
    }
    let run = v["secret_read"]["run"].clone();
    let restart = v["secret_read"].get("restart").is_some();
    let role_refused = v["secret_read"]["role_refused"] == true;
    if let Some(rule) = rule {
        data[if status == "failed" {
            "outcome"
        } else {
            "reason"
        }] = json!(status);
        data["ruleId"] = json!(rule);
        if let Some(refusal) = refusal {
            let diagnostic = &refusal["structuredContent"]["diagnostics"][0];
            data["ruleId"] = diagnostic["ruleId"].clone();
            data["refusalTier"] = diagnostic["properties"]["refusal"]["tier"].clone();
        }
        if let Some(restriction) = restriction {
            data["restriction"] = restriction.clone();
        }
    } else {
        data["outcome"] = json!(status);
    }
    if v["secret_read"]["phase"] == "dispatched" && (rule.is_none() || status == "failed") {
        requests::record(t, a, c, "invocation-ended", data.clone())?;
    }
    requests::record(t, a, c, "request-ended", data)?;
    requests::compact_ended_invocation(&mut t.state.invocations[i], c);
    let i = find(t, &run)?;
    if t.state.invocations[i]["state"] != "in-progress" {
        return Ok(());
    }
    if status == "succeeded" {
        return advance(t, a, c, i);
    }
    let run = &t.state.invocations[i];
    let diagnostic = match rule {
        Some("ACC-001" | "MCH-036") if restart && run["operation"].is_string() => {
            requests::role_diagnostic(t, c, run, rule == Some("MCH-036"))?
        }
        Some(id) if restart && placement_rule(id).is_some() => json!({"ruleId":id,"level":"error",
            "message":{"text":format!("The Resource setup this read waited for was refused under {id}. Request explicit setup of that Resource with Machine permission.")}}),
        Some("CON-024") => json!({"ruleId":"CON-024","level":"error",
            "message":{"text":"The secret store is unavailable. Select a ready native secret Resource for this setup."}}),
        #[cfg(any(test, feature = "test-hooks"))]
        Some("REV-014") => json!({"ruleId":"REV-014","level":"error",
            "message":{"text":"The Resource is already being set up or changed. Wait for that work to end before requesting setup again."}}),
        Some("SEC-025" | "CLT-002") => {
            let owner = access::object(&t.state, &run["object"]).ok_or("missing launch subject")?;
            let (_, bindings) = lifecycle::run_inputs(owner, run, c)?;
            let names: Vec<_> = bindings
                .as_object()
                .unwrap()
                .values()
                .flat_map(|map| map.as_object().unwrap().keys())
                .cloned()
                .collect();
            let remedy = if rule == Some("SEC-025") {
                "no private launch receiver is available. Remove the binding or use a provider with a private receiver"
            } else {
                "a client credential cannot be delivered. Remove it and use an external Interface"
            };
            json!({"ruleId":rule,"level":"error","message":{"text":format!(
                "Cannot start {} with {} through get-secret.v1. {remedy}",owner["name"],names.join(", "))}})
        }
        Some("ACC-001" | "MCH-036") if role_refused && run["operation"].is_string() => {
            requests::role_diagnostic(t, c, run, rule == Some("MCH-036"))?
        }
        _ => return unavailable(t, a, c, i),
    };
    t.state.invocations[i]
        .as_object_mut()
        .unwrap()
        .remove("secret_reads");
    lifecycle::provider_part_unavailable(t, a, c, i, diagnostic)
}

pub(crate) fn record_fault(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    answer: Option<&(String, Value)>,
    unsent_after_rename: bool,
) -> Result<()> {
    let v = t.state.invocations[i].clone();
    if unsent_after_rename && v["secret_read"]["phase"] == "dispatched" {
        let diagnostic =
            crate::explain::dispatch_record_read_back(&c.qualified("get-secret.v1"), "SEC-016");
        t.state.invocations[i]["cause"] = json!([diagnostic]);
        let previous_replies = t.request_replies.len();
        end(t, a, c, i, "unavailable", Some("SEC-016"), None)?;
        for reply in &mut t.request_replies[previous_replies..] {
            if let Some(diagnostics) =
                reply.reply["structuredContent"]["diagnostics"].as_array_mut()
            {
                diagnostics.push(diagnostic.clone());
            }
        }
        return Ok(());
    }
    if let Some((reason, restriction)) = answer {
        let rule = if reason == "refused" {
            "ACC-008"
        } else {
            "ACC-014"
        };
        requests::record(
            t,
            a,
            c,
            "invocation-ended",
            json!({
                "invocation":v["id"],"reason":reason,"ruleId":rule,"restriction":restriction
            }),
        )?;
        return end(t, a, c, i, reason, Some(rule), Some(restriction));
    }
    let proposed = t
        .records
        .iter()
        .any(|r| r["type"] == "invocation-dispatched" && r["data"]["invocation"] == v["id"]);
    if v["secret_read"]["phase"] == "dispatched" && !proposed {
        let cause = crate::explain::outcome_cause(&v, "unknown", "REC-007")?;
        t.state.invocations[i]["cause"] = json!([cause]);
        return end(t, a, c, i, "unknown", None, None);
    }
    unrecorded_read(t, a, c, i, "SEC-016")
}

pub(crate) fn unrecorded_read(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    rule: &str,
) -> Result<()> {
    let id = t.state.invocations[i]["id"].clone();
    requests::discard_proposed_dispatch(t, &id);
    record_decision(t, a, c, i, Some(("unavailable", rule)))?;
    end(t, a, c, i, "unavailable", Some(rule), None)
}

fn awaiting_restart(waiter: &Value, restart: &Value) -> bool {
    waiter["state"] == "in-progress"
        && waiter["cancelled"] != true
        && (waiter["secret_read"]["restart"] == *restart
            || waiter["provider_wait"]["restart"] == *restart)
}

fn wait_for_restart(waiter: &mut Value, restart: &Value, call: Option<&Value>) {
    if let Some(call) = call {
        waiter["provider_wait"] = json!({"restart":restart,"intent":call});
    } else {
        waiter["secret_read"]["restart"] = restart.clone();
    }
}

pub(crate) fn provider_setup_has_ambiguous_end(
    state: &crate::State,
    c: &Context,
    provider: &Value,
) -> bool {
    if access::object(state, provider)
        .is_none_or(|object| object["state"] == "retired" || !is_own_runner_provider(object, c))
    {
        return false;
    }
    if let Some(i) = history(state, provider).source {
        return state.invocations[i].get("secret_provider_run").is_none();
    }
    // Before runtime providers had a ledger, shutdown could report that a
    // process group was absent without observing when or why its run ended.
    state
        .invocations
        .iter()
        .rev()
        .filter(|setup| setup["object"] == *provider)
        .find(|setup| {
            setup.get("secret_provider_run").is_some()
                || setup["setup"]["parts"].as_array().is_some_and(|parts| {
                    parts
                        .iter()
                        .any(|part| part["name"] == "run" && part["outcome"] == "succeeded")
                })
        })
        .is_some_and(|setup| setup.get("secret_provider_run").is_none())
}

// Waiters may see the decisive rule, never the provider placer's
// arguments, grants or inspection results.
fn placement_rule(rule: &str) -> Option<&'static str> {
    [
        "CON-036", "ACC-014", "ACC-039", "ACC-019", "ACC-034", "SEC-025", "INST-001", "INST-004",
        "MCH-011", "MCH-036",
    ]
    .into_iter()
    .find(|r| *r == rule)
}

fn fail_waiter(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    waiter: usize,
    restart: usize,
    call: bool,
    fallback: &str,
) -> Result<()> {
    let v = &t.state.invocations[restart];
    let refusal = v["diagnostic"]["ruleId"].as_str().and_then(placement_rule);
    if call {
        return lifecycle::provider_restart_failed(t, a, c, waiter, refusal);
    }
    t.state.invocations[waiter]["secret_read"]["restart"] = v["id"].clone();
    let rule = refusal.unwrap_or(fallback);
    record_decision(t, a, c, waiter, Some(("unavailable", rule)))?;
    end(t, a, c, waiter, "unavailable", Some(rule), None)
}

#[cfg(test)]
pub(crate) fn restart_if_needed(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    waiter: usize,
    call: Option<&Value>,
) -> Result<bool> {
    let provider = call
        .map_or(
            &t.state.invocations[waiter]["target"],
            |intent| &intent["provider"],
        )
        .clone();
    restart_for(t, a, c, waiter, call, &provider)
}

// SEC-005 stores have no Instance. Let placement tests exercise an outstanding
// read waiting on a runnable provider without starting a store on a new read.
#[cfg(feature = "test-hooks")]
impl Transition {
    pub fn test_read_waiter(
        &mut self,
        evidence: &crate::Evidence,
        c: &Context,
        read: &Value,
        provider: &Value,
    ) -> Result<bool> {
        let waiter = find(self, read)?;
        let mut a = Allocation {
            evidence,
            cursor: 0,
        };
        restart_for(self, &mut a, c, waiter, None, provider)
    }
}

#[cfg(any(test, feature = "test-hooks"))]
fn restart_for(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    waiter: usize,
    call: Option<&Value>,
    provider: &Value,
) -> Result<bool> {
    if access::object(&t.state, provider).is_none_or(|object| object["state"] == "retired") {
        return Ok(false);
    }
    let history = history(&t.state, provider);
    if let Some(i) = history.attempt
        && !crate::instances::queued(&t.state, provider)
    {
        match t.state.invocations[i]["state"].as_str() {
            Some("succeeded") => return Ok(false),
            Some("in-progress") => {}
            _ => {
                fail_waiter(t, a, c, waiter, i, call.is_some(), "INST-007")?;
                return Ok(true);
            }
        }
        // A provider whose own run depends on itself cannot be made available.
        if call.is_none() {
            let mut run = t.state.invocations[waiter]["secret_read"]["run"].clone();
            loop {
                let parent = &t.state.invocations[find(t, &run)?];
                if parent["id"] == t.state.invocations[i]["id"] {
                    record_decision(t, a, c, waiter, Some(("unavailable", "INST-007")))?;
                    end(t, a, c, waiter, "unavailable", Some("INST-007"), None)?;
                    return Ok(true);
                }
                let Some(read) = parent["provider_restart"]["first_read"].as_str() else {
                    break;
                };
                run = t.state.invocations[find(t, &json!(read))?]["secret_read"]["run"].clone();
            }
        }
        let restart = t.state.invocations[i]["id"].clone();
        wait_for_restart(&mut t.state.invocations[waiter], &restart, call);
        return Ok(true);
    }
    if lifecycle::busy(&t.state, provider, None) {
        if call.is_some() {
            lifecycle::provider_restart_failed(t, a, c, waiter, Some("REV-014"))?;
        } else {
            record_decision(t, a, c, waiter, Some(("unavailable", "REV-014")))?;
            end(t, a, c, waiter, "unavailable", Some("REV-014"), None)?;
        }
        return Ok(true);
    }
    // Only an unspent authorization committed by boot permits a start.
    // A marker on an old invocation is never sufficient.
    if crate::instances::take(t, provider).is_none() {
        return Ok(false);
    }
    restart(t, a, c, provider, history.source, Some((waiter, call)))?;
    Ok(true)
}

// Suspend the old proof in the same commit that lets a launch escape
// (native intent or provider claim). Cancellation, loss of the result,
// or even removal of the new invocation must leave recovery fail-closed.
// Only a definite non-start for this exact placement can undo the hold.
pub(crate) fn launch_pending(state: &mut crate::State, i: usize) {
    let v = &state.invocations[i];
    if v["setup"]["run_phase"] == "run"
        && let Some(source) = history(state, &v["object"]).source
    {
        state.invocations[source]["lastLaunch"]["supersededBy"] =
            v["placement"]["placement"].clone();
    }
}

pub(crate) fn launch_failed(state: &mut crate::State, i: usize) {
    let v = &state.invocations[i];
    if v["setup"]["run_phase"] != "run" || !v["placement"]["placement"].is_string() {
        return;
    }
    let subject = v["object"].clone();
    let placement = v["placement"]["placement"].clone();
    for old in &mut state.invocations {
        if old["object"] == subject && old["lastLaunch"]["supersededBy"] == placement {
            old["lastLaunch"]["supersededBy"] = Value::Null;
        }
    }
    if state.invocations[i].get("secret_provider_run").is_some() {
        state.invocations[i]["secret_provider_run"] = json!("ended");
    }
}

// A successful or uncertain report supersedes all prior attempts. Keyed
// retries can reuse an invocation slot, so ordering the slots is insufficient.
pub(crate) fn launch_reported(state: &mut crate::State, i: usize, outcome: &str) {
    if outcome == "failed" {
        return launch_failed(state, i);
    }
    let subject = state.invocations[i]["object"].clone();
    for v in &mut state.invocations {
        if v["object"] == subject {
            v.as_object_mut().unwrap().remove("lastLaunch");
            if let Some(r) = v.get_mut("provider_restart").and_then(Value::as_object_mut) {
                r.remove("spent");
            }
        }
    }
    let v = &mut state.invocations[i];
    let p = &v["placement"];
    v["lastLaunch"] = json!({"placement":p["placement"],"conduit":p["conduit"],
        "revision":p["conduitRevision"],"supersededBy":null});
    if outcome == "succeeded" && v["placement"]["permitted"] == true {
        v["placement"]["started"] = json!(true);
    }
}

struct History {
    source: Option<usize>,
    attempt: Option<usize>,
}

// The sweep, calls and reads share one attempt per subject, including
// a refusal for which no setup can safely be named.
fn history(state: &crate::State, subject: &Value) -> History {
    let links = state
        .invocations
        .iter()
        .enumerate()
        .filter(|(_, v)| v["object"] == *subject);
    let mut sources = links.clone().filter(|(_, v)| v.get("lastLaunch").is_some());
    let source = sources
        .next()
        // Explicit null proves no later launch is outstanding. Older links
        // without this field could survive an interrupted launch, including
        // a lease refusal that removed the newer invocation altogether.
        .filter(|(_, v)| {
            v["lastLaunch"]
                .get("supersededBy")
                .is_some_and(Value::is_null)
        })
        .map(|(i, _)| i)
        .filter(|_| sources.next().is_none());
    let attempt = links
        .rev()
        .find(|(_, v)| v["provider_restart"]["spent"] == true)
        .map(|(i, _)| i);
    History { source, attempt }
}

fn attributable(state: &crate::State, s: &Value, operation: &str) -> bool {
    let p = &s["placement"];
    let link = &s["lastLaunch"];
    let Some(subject) = access::object_by_id(state, &s["object"]) else {
        return false;
    };
    s["operation"] == operation
        && s.get("provider_restart").is_none()
        && s.get("retirement").is_none()
        && s["setup"]["reusedRun"] != true
        && s["sender"].is_string()
        && s["caller"].is_string()
        && s["setup"]["parts"].as_array().is_some_and(|parts| {
            parts
                .iter()
                .any(|p| p["name"] == "run" && p["outcome"] == "succeeded")
        })
        && p["started"] == true
        && p["permitted"] == true
        && [
            "placement",
            "conduit",
            "conduitRevision",
            "target",
            "invocation",
            "setup",
        ]
        .iter()
        .all(|key| p[*key].as_str().is_some_and(|v| !v.is_empty()))
        && p["placement"] == link["placement"]
        && p["conduit"] == link["conduit"]
        && p["conduitRevision"] == link["revision"]
        && p["operation"] == s["operation"]
        && p["invocation"] == s["id"]
        && p["setup"] == s["id"]
        && p["consumer"] == s["sender"]
        && p["caller"] == s["caller"]
        && p["object"] == s["object"]
        && &p["target"] == access::id(&subject["machine"])
        && access::object_by_id(state, &p["target"]).is_some_and(|m| m["kind"] == "Machine")
}

// The grant can still be open after the launch it authorized has been
// superseded. Bind recovery to the specific launch as well as its setup.
pub(crate) fn restart_source(state: &crate::State, v: &Value, operation: &str) -> Option<usize> {
    let restart = v.get("provider_restart")?;
    let history = history(state, &v["object"]);
    let source = history.source?;
    let setup = &state.invocations[source];
    (state.invocations[history.attempt?]["id"] == v["id"]
        && restart["setup"] == setup["id"]
        && restart["sourcePlacement"] == setup["placement"]["placement"]
        && v["sender"] == setup["sender"]
        && v["caller"] == setup["caller"]
        && attributable(state, setup, operation))
    .then_some(source)
}

pub(crate) fn recover_resource(
    t: &mut Transition,
    evidence: &crate::Evidence,
    c: &Context,
    subject: &Value,
) -> Result<()> {
    resume(
        t,
        &mut Allocation {
            evidence,
            cursor: 0,
        },
        c,
        subject,
    )
}

pub(crate) fn resume(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    subject: &Value,
) -> Result<()> {
    if crate::stop::cutting(&t.state) {
        return Err("INST-007: no restart during shutdown".into());
    }
    if crate::instances::take(t, subject).is_none()
        || access::object_by_id(&t.state, subject).is_some_and(|o| store(o, c))
        || lifecycle::busy(&t.state, subject, None)
    {
        t.reply = json!({"skipped":true});
        return Ok(());
    };
    restart(t, a, c, subject, history(&t.state, subject).source, None)
}

fn restart(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    subject: &Value,
    source: Option<usize>,
    waiter: Option<(usize, Option<&Value>)>,
) -> Result<()> {
    let setup = source
        .map(|i| t.state.invocations[i].clone())
        .unwrap_or(Value::Null);
    let id = a.next(&mut t.state)?;
    let proven = attributable(&t.state, &setup, &c.qualified("set-up.v1"));
    let mut restart = json!({"phase":"prepare","spent":true});
    if proven {
        restart["setup"] = setup["id"].clone();
        restart["sourcePlacement"] = setup["placement"]["placement"].clone();
    }
    if let Some((i, call)) = waiter {
        if call.is_none() {
            restart["first_read"] = t.state.invocations[i]["id"].clone();
        }
        wait_for_restart(&mut t.state.invocations[i], &json!(id), call);
    } else {
        restart["sweep"] = json!(true);
    }
    let mut v = json!({"id":id,"attempt":1,"state":"in-progress","object":subject,
        "setup":{"item":setup["setup"]["item"]},"provider_restart":restart});
    if proven {
        for key in ["sender", "caller", "client"] {
            if let Some(value) = setup.get(key) {
                v[key] = value.clone();
            }
        }
    }
    t.decisions.push(decision(
        match waiter {
            Some((_, Some(_))) => "restart-provider-for-call",
            Some((_, None)) => "restart-secret-provider-for-read",
            None => "restart-resource",
        },
        &["INST-007", "OBS-004"],
        &[],
        json!({"provider":subject,"setup":v["provider_restart"]["setup"],"invocation":id}),
        vec![],
    ));
    let i = t.state.invocations.len();
    t.state.invocations.push(v);
    if proven
        && crate::machines::unready(&t.state, access::object_by_id(&t.state, subject).unwrap())
            .is_some()
    {
        return settle_restart(t, a, c, i, "unavailable", "MCH-011");
    }
    prepare_run(t, a, c, i)?;
    if waiter.is_none() && t.state.invocations[i]["state"] == "in-progress" {
        t.reply = json!({"pending":true,"invocation":id});
    }
    Ok(())
}

pub(crate) fn restart_ended(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    outcome: &str,
) -> Result<()> {
    settle_restart(t, a, c, i, outcome, "INST-007")
}

pub(crate) fn settle_restart(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    outcome: &str,
    rule: &str,
) -> Result<()> {
    // A late result must never write the run marker on a superseded
    // setup or release calls and reads on the strength of that setup.
    let source = restart_source(&t.state, &t.state.invocations[i], &c.qualified("set-up.v1"));
    let v = &mut t.state.invocations[i];
    let outcome = if source.is_none() && outcome == "succeeded" {
        v["diagnostic"] = json!({"ruleId":"CON-036","level":"error",
            "message":{"text":"The restart no longer belongs to the last proven setup. Request explicit setup before using the Resource."}});
        "unavailable"
    } else {
        outcome
    };
    v["state"] = json!(outcome);
    let id = v["id"].clone();
    let phase = v["provider_restart"]["phase"].clone();
    let subject = v["object"].clone();
    let sweep = v["provider_restart"]["sweep"] == true;
    let diagnostic = v["diagnostic"].clone();
    let instance = v["instance"].clone();
    if outcome == "succeeded"
        && let Some(row) = crate::instances::by_id(&t.state, &instance)
        && row.invocation == id
    {
        let key = row.key.clone();
        crate::instances::append(t, &key, crate::instances::Event::RestartSucceeded)?;
    }
    if let Some(setup) = source
        && phase == "run"
        && t.state.invocations[setup]
            .get("secret_provider_run")
            .is_some()
    {
        t.state.invocations[setup]["secret_provider_run"] = json!(if outcome == "succeeded" {
            "asked"
        } else {
            "ended"
        });
        t.state.invocations[setup]["secret_provider_launch"] = id.clone();
    }
    if let Some(setup) = source
        && outcome != "succeeded"
        && t.state.invocations[setup]["secret_provider_run"] == "restart-needed"
    {
        t.state.invocations[setup]["secret_provider_run"] = json!("ended");
    }
    let waiting: Vec<_> = t
        .state
        .invocations
        .iter()
        .enumerate()
        .filter(|(_, waiter)| awaiting_restart(waiter, &id))
        .map(|(i, _)| i)
        .collect();
    for waiter in waiting {
        if !awaiting_restart(&t.state.invocations[waiter], &id) {
            continue;
        }
        if let Some(call) = t.state.invocations[waiter]
            .as_object_mut()
            .unwrap()
            .remove("provider_wait")
        {
            if outcome == "succeeded"
                && access::object(&t.state, &subject).is_some_and(|o| o["state"] != "retired")
            {
                if !call["intent"]["operation"]
                    .as_str()
                    .is_some_and(|op| c.is_run_operation(op))
                    || !crate::placement::stale(t, a, c, waiter)?
                {
                    t.external_intents.push(call["intent"].clone());
                }
            } else {
                fail_waiter(t, a, c, waiter, i, true, rule)?;
            }
            continue;
        }
        let parent = find(t, &t.state.invocations[waiter]["secret_read"]["run"])?;
        if t.state.invocations[parent]["state"] != "in-progress" || outcome != "succeeded" {
            fail_waiter(t, a, c, waiter, i, false, rule)?;
        } else {
            decide(t, a, c, waiter)?;
        }
    }
    if sweep {
        t.reply = json!({"outcome":outcome,"diagnostics":if diagnostic.is_null(){json!([])}else{json!([diagnostic])}});
        t.request_replies.push(crate::RequestReply {
            invocation: id.as_str().unwrap().into(),
            attempt: 1,
            reply: t.reply.clone(),
        });
    }
    requests::compact_ended_invocation(&mut t.state.invocations[i], c);
    Ok(())
}

pub(crate) fn lifecycle_report(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    report: &lifecycle::Report,
) -> Result<bool> {
    if t.state.invocations[i].get("provider_restart").is_some() {
        if let lifecycle::Report::InspectRun { state } = report
            && t.state.invocations[i]["provider_restart"]["phase"] == "inspect-instance"
        {
            if state == "stopped" {
                t.state.invocations[i]["provider_restart"]["phase"] = json!("prepare");
                prepare_run(t, a, c, i)?;
            } else {
                restart_ended(
                    t,
                    a,
                    c,
                    i,
                    if state == "running" {
                        "succeeded"
                    } else {
                        "unavailable"
                    },
                )?;
            }
            return Ok(true);
        }
        if t.state.invocations[i]["provider_restart"]["phase"] != "run" {
            return Err("INST-007: no run report is pending for this restart".into());
        }
        let lifecycle::Report::Run { outcome, .. } = report else {
            return Err("invalid secret provider restart report".into());
        };
        if !["succeeded", "failed", "unknown"].contains(&outcome.as_str()) {
            return Err("invalid secret provider restart outcome".into());
        }
        restart_ended(t, a, c, i, outcome)?;
        return Ok(true);
    }
    Ok(false)
}

pub(crate) fn recover(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
) -> Result<bool> {
    let v = &t.state.invocations[i];
    if v["state"] == "in-progress"
        && v["setup"]["run_phase"] == "run"
        && v.get("provider_restart").is_none()
        && v.get("retirement").is_none()
    {
        if v.get("provider_call").is_none() || v["provider_call"]["made"] == true {
            launch_reported(&mut t.state, i, "unknown");
        }
    } else if v["state"] == "succeeded" && v["provider_restart"]["spent"] == true {
        t.state.invocations[i]["provider_restart"]
            .as_object_mut()
            .unwrap()
            .remove("spent");
    }
    let v = &mut t.state.invocations[i];
    v.as_object_mut().unwrap().remove("secret_reads");
    v.as_object_mut().unwrap().remove("provider_wait");
    if v["secret_provider_run"] == "asked" {
        v["secret_provider_run"] = json!("restart-needed");
    }
    if v["state"] != "in-progress" {
        return Ok(false);
    }
    if v.get("provider_restart").is_some() {
        v["state"] = json!("unknown");
        return Ok(true);
    }
    if v.get("secret_read").is_some() {
        if matches!(
            v["secret_read"]["phase"].as_str(),
            Some("deciding" | "discover")
        ) {
            v["state"] = json!("unavailable");
            let data = json!({"invocation":v["id"],"reason":"unavailable","ruleId":"SEC-016"});
            record_decision(t, a, c, i, Some(("unavailable", "SEC-016")))?;
            requests::record(t, a, c, "request-ended", data)?;
            return Ok(true);
        }
        v["state"] = json!("unknown");
        let data = json!({"invocation":v["id"],"outcome":"unknown"});
        if v["secret_read"]["phase"] == "dispatched" {
            requests::record(t, a, c, "invocation-ended", data.clone())?;
        }
        requests::record(t, a, c, "request-ended", data)?;
        return Ok(true);
    }
    Ok(false)
}

pub(crate) fn cancel(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
) -> Result<()> {
    // At the grace cut retirement owns the unsent stop. It takes the wait
    // and checks the original reservation once.
    let cutting = crate::stop::cutting(&t.state);
    let owner = &mut t.state.invocations[i];
    owner.as_object_mut().unwrap().remove("secret_reads");
    if !cutting || owner["retirement"]["phase"] != "stop" {
        owner.as_object_mut().unwrap().remove("provider_wait");
    }
    let run = owner["id"].clone();
    let epoch = t.state.epoch()?;
    let mut cancelled = Vec::new();
    for v in &mut t.state.invocations {
        if v["state"] != "in-progress" || v["secret_read"]["run"] != run {
            continue;
        }
        v["state"] = json!("unknown");
        let dispatched = v["secret_read"]["phase"] == "dispatched";
        if dispatched || v["secret_read"]["phase"] == "discover" {
            t.external_intents.push(
                json!({"epoch":epoch,"kind":"cancel","invocation":v["id"],"attempt":v["attempt"]}),
            );
        }
        cancelled.push((v["id"].clone(), dispatched));
    }
    for (id, dispatched) in cancelled {
        let data = json!({"invocation":id,"outcome":"unknown"});
        if dispatched {
            requests::record(t, a, c, "invocation-ended", data.clone())?;
        }
        requests::record(t, a, c, "request-ended", data)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MARKER: &str = "private-marker";

    fn withheld(item: &impl std::fmt::Debug) {
        assert!(
            !format!("{item:?}").contains(MARKER),
            "a Debug form kept a private payload"
        );
    }

    #[test]
    fn debug_forms_withhold_secret_values_and_reflected_text() {
        let evidence = json!({"time":"2026-01-01T00:00:00Z","ids":[]});
        for completion in [
            json!({"kind":"result","result":{"content":[],"isError":false,
                "structuredContent":{"value":MARKER},"_meta":{"test/outcome":"succeeded"}}}),
            json!({"kind":"result","result":{"content":[{"type":"text","text":MARKER}],
                "isError":true,"_meta":{"test/outcome":"failed"}}}),
            json!({"kind":"client-token","result":{"value":MARKER}}),
            json!({"kind":"protocol-error","code":-32021,"data":{"echo":MARKER}}),
        ] {
            withheld(&serde_json::from_value::<requests::Completion>(completion.clone()).unwrap());
            let input = json!({"kind":"complete","evidence":evidence,"invocation":"read",
                "attempt":1,"completion":completion});
            withheld(&serde_json::from_value::<crate::Input>(input).unwrap());
        }
        // No actor may call the set operation, so this request is always refused (SEC-026).
        let request = json!({"identity":{"kind":"none"},"tool":"management.set-secret.v1",
            "arguments":{"value":MARKER},"clientCapabilities":{"echo":MARKER},
            "signInLogin":{"echo":MARKER},"signInReturn":{"echo":MARKER}});
        withheld(&serde_json::from_value::<access::AccessRequest>(request.clone()).unwrap());
        for kind in ["invoke", "access"] {
            let input = json!({"kind":kind,"evidence":evidence,"request":request});
            withheld(&serde_json::from_value::<crate::Input>(input).unwrap());
        }
    }

    #[test]
    fn secret_endings_match_the_attempt_and_drop_reflections() {
        use crate::explain::tests::{evidence, fixture, transition};
        let (mut state, c) = fixture();
        let filter = json!({"requirement":"example.org/test#only.v1"});
        state.invocations = vec![
            json!({"id":"setup","state":"failed"}),
            json!({"id":"read","caller":"root","sender":"agent","target":"management",
            "operation":c.qualified("get-secret.v1"),"state":"in-progress","attempt":1,
            "filters":[filter],"secret_read":{"phase":"dispatched","run":"setup"}}),
        ];
        let meta = format!("{}implementation-interface", c.meta_prefix);
        let failed = json!({"content":[{"type":"text","text":"reflection"}],"isError":true,"_meta":{"test/outcome":"failed"}});
        let nothing = json!({"content":[],"isError":true,"_meta":{"test/reason":"unavailable","test/restriction":filter}});
        let mut conflict = nothing.clone();
        conflict["_meta"]["test/outcome"] = json!("failed");
        // The pinned SDK rejects this block, so neither an outcome nor a reason counts.
        let malformed = |mut result: Value| {
            result["content"] = json!([{"type":"text","text":"ack","annotations":{"audience":17}}]);
            requests::Completion::Result { result }
        };
        for (completion, status) in [
            (malformed(failed.clone()), "unknown"),
            (malformed(nothing.clone()), "unknown"),
            (requests::Completion::Result { result: failed }, "failed"),
            (requests::Completion::Missing, "unknown"),
            (requests::Completion::Result { result: conflict }, "unknown"),
            (
                requests::Completion::Result { result: nothing },
                "unavailable",
            ),
            (
                requests::Completion::ProtocolError {
                    code: -32021,
                    data: json!({"requiredCapabilities":{"extensions":{meta:{"revision":"v1"}}}}),
                },
                "failed",
            ),
        ] {
            let mut t = transition(state.clone());
            let proof = evidence();
            let mut a = Allocation {
                evidence: &proof,
                cursor: 0,
            };
            complete(&mut t, &mut a, &c, 1, 2, completion.clone()).unwrap();
            assert!(t.records.is_empty());
            complete(&mut t, &mut a, &c, 1, 1, completion.clone()).unwrap();
            assert_eq!(t.state.invocations[1]["state"], status);
            assert_eq!(t.validated_reason.is_some(), status == "unavailable");
            assert!(t.external_intents.is_empty());
            if matches!(completion, requests::Completion::ProtocolError { .. }) {
                assert_eq!(t.records.last().unwrap()["data"]["extensionRevision"], "v0");
            }
            if status == "unavailable" {
                let mut fault = transition(state.clone());
                record_fault(
                    &mut fault,
                    &mut a,
                    &c,
                    1,
                    t.validated_reason.as_ref(),
                    false,
                )
                .unwrap();
                assert_eq!(fault.records.last().unwrap()["data"]["restriction"], filter);
            }
            let records = t.records.clone();
            complete(&mut t, &mut a, &c, 1, 1, completion).unwrap();
            assert_eq!(t.records, records);
            assert!(
                !serde_json::to_string(&t.state)
                    .unwrap()
                    .contains("reflection")
            );
        }
    }

    #[test]
    fn ambiguous_read_has_an_internal_refusal_diagnostic() {
        let (mut state, c) = crate::explain::tests::fixture();
        let operation = c.qualified("get-secret.v1");
        state
            .objects
            .push(json!({"kind":"Conduit","id":"second","name":"second",
            "consumer":"agent","target":"management","local_name":"second",
            "state":"ready","open":true,"protocol":"mcp","operations":[operation]}));
        let read = json!({"id":"read", "caller":"root", "sender":"agent",
            "target":"management", "operation":operation});
        let result = refused_result(&state, &c, &read, "SEC-010", None).unwrap();
        assert_eq!(result["_meta"]["test/reason"], "refused");
        assert_eq!(result["isError"], true);
        let diagnostics = result["structuredContent"]["diagnostics"]
            .as_array()
            .unwrap();
        assert_eq!(diagnostics.len(), 1);
        let diagnostic = &diagnostics[0];
        let refusal = &diagnostic["properties"]["refusal"];
        assert_eq!(diagnostic["ruleId"], "SEC-010");
        assert_eq!(refusal["tier"], 2);
        assert_eq!(refusal["operation"], operation);
        assert_eq!(refusal["exists"], true);
        assert_eq!(refusal["conduits"].as_array().unwrap().len(), 2);
        assert_eq!(
            refusal["cause"],
            "The controller reads a secret only through exactly one open Conduit of the object's own that lists it; more than one is open (SEC-007)."
        );
        assert_eq!(result["content"][0]["text"], diagnostic["message"]["text"]);
    }
}

#[cfg(test)]
mod machine_runner_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn guest_refuses_relative_program_outside_an_installed_package() {
        let mut state = crate::State::default();
        state.objects.push(json!({"id":"remote","kind":"Machine","name":"lab","state":"ready","platform":"darwin/arm64"}));
        let object = json!({"machine":{"kind":"Machine","id":"remote"}});
        for (program, relative) in [("./bin/task", true), ("/bin/task", false), ("task", false)] {
            let mut object = object.clone();
            object["held"]["contexts"]["project"]["relative_programs"] =
                if relative { json!(["task"]) } else { json!([]) };
            let selected =
                json!({"selection":"#task","scope":"project","item":{"command":[program]}});
            match run_selection(&state, &object, &selected) {
                RunSelection::Refused(message) if relative => {
                    assert!(message.contains("INST-001") && message.contains("task"))
                }
                RunSelection::Supported if !relative => {}
                _ => panic!("wrong Machine runner outcome for {program}"),
            }
        }
    }
}
