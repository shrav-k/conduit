//! CON-036. A placement is one controller decision within the parent change.
//! Its access record ID identifies the attempt through preparation and handoff.
use crate::{Allocation, Context, Result, State, Transition, access, explain, grants};
use serde_json::{Value, json};

type Failure = (&'static str, &'static str);

#[derive(Clone)]
pub(crate) struct Check {
    pub data: Value,
    pub failure: Option<Failure>,
}

fn select<'a, E>(
    state: &'a State,
    sender: &Value,
    machine: &Value,
    operation: &str,
    mut enforce: impl FnMut(&Value, &str) -> Option<E>,
) -> Option<(&'a Value, Option<E>)> {
    let mut candidates: Vec<_> = state
        .objects
        .iter()
        .filter(|p| {
            access::open(p)
                && access::id(&p["consumer"]) == sender
                && access::id(&p["target"]) == machine
                && grants::includes(p, operation)
        })
        .collect();
    candidates.sort_by_key(|p| p["id"].as_str());
    let mut first = None;
    for path in candidates {
        let Some(reason) = enforce(path, operation) else {
            return Some((path, None));
        };
        first.get_or_insert((path, Some(reason)));
    }
    first
}

pub(crate) fn check(
    state: &State,
    sender: &Value,
    caller: &Value,
    object: &Value,
    machine: &Value,
    operation: &str,
) -> Check {
    let (grant, failure) = if access::object(state, sender).is_some_and(|s| s["state"] == "retired")
    {
        (None, Some(("refused", "ACC-039")))
    } else {
        match select(state, sender, machine, operation, grants::restriction) {
            Some((path, reason)) => (Some(path), reason),
            None => (None, Some(("refused", "CON-036"))),
        }
    };
    let mut data = json!({"consumer":sender,"caller":caller,"object":object,
        "target":machine,"operation":operation});
    if let Some(path) = grant {
        data["conduit"] = path["id"].clone();
        data["conduitRevision"] = path["revision"].clone();
        if failure.is_some() {
            data["restriction"] = grants::restriction_names(path, operation);
        }
    }
    Check { data, failure }
}

pub(crate) fn record(
    state: &mut State,
    batch: &mut crate::feed::Batch,
    records: &mut Vec<Value>,
    a: &mut Allocation<'_>,
    c: &Context,
    check: Check,
) -> Result<Value> {
    let mut data = check.data;
    data["placement"] = json!(
        a.evidence
            .ids
            .get(a.cursor)
            .ok_or("REC-007: no placement record ID")?
    );
    data["permitted"] = json!(check.failure.is_none());
    if let Some((reason, rule)) = check.failure {
        data["dispatched"] = json!(false);
        data["reason"] = json!(reason);
        data["ruleId"] = json!(rule);
        if reason == "refused" {
            data["refusalTier"] = json!(explain::tier(state, &data, c)?);
        }
    }
    data.as_object_mut().unwrap().retain(|_, v| !v.is_null());
    records.push(a.record(state, batch, c, "access-decision", data.clone())?);
    if check.failure.is_some() {
        records.push(a.record(state, batch, c, "request-ended", data.clone())?);
    }
    Ok(data)
}

pub(crate) fn missing(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    route: &Value,
) -> Result<()> {
    if let Some(machine) = route
        .get("deniedMachine")
        .and_then(|name| access::fixed_object(&t.state, name, "Machine"))
    {
        let check = Check {
            data: json!({"consumer":route["consumer"],"caller":route["caller"],"target":machine["id"],"operation":route["operation"]}),
            failure: Some(("refused", "CON-036")),
        };
        refusal(t, a, c, route, check)?;
    }
    Ok(())
}

/// A rejected registration never allocates the submitted object. Correlate
/// the attempt by its authored position instead of retaining a trial ID.
pub(crate) fn refusal(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    route: &Value,
    mut check: Check,
) -> Result<()> {
    let d = &mut check.data;
    d.as_object_mut().unwrap().remove("object");
    if let Some(index) = route["arguments"]["documents"].as_array().and_then(|docs| {
        docs.iter().position(|o| {
            access::fixed_object(&t.state, &o["machine"], "Machine")
                .is_some_and(|m| m["id"] == d["target"])
        })
    }) {
        d["document"] = json!(index);
    }
    for field in ["client", "serving", "idempotencyKey"] {
        if let Some(value) = route.get(field) {
            d[field] = value.clone();
        }
    }
    record(&mut t.state, &mut t.feed, &mut t.records, a, c, check)?;
    Ok(())
}

fn chain_failure(state: &State, v: &Value) -> Option<Failure> {
    let id = v.get("serving").filter(|s| s.is_string())?;
    let Some(parent) = state.invocations.iter().find(|p| p["id"] == *id) else {
        return Some(("refused", "ACC-019"));
    };
    access::serving_failure(state, parent)
        .unwrap_or(Some("ACC-019"))
        .map(|rule| ("refused", rule))
}

fn diagnostic(
    state: &State,
    c: &Context,
    data: &Value,
    rule: &str,
    reason: &str,
    why: &str,
) -> Result<Value> {
    let mut route = data.clone();
    let machine = access::object_by_id(state, &data["target"])
        .map(|o| &o["name"])
        .unwrap_or(&data["target"]);
    route["deniedMachine"] = machine.clone();
    route["arguments"] = json!({"machine":machine});
    // The resolved object is evidence, not a name supplied by the sender.
    let parent = data.get("setup").unwrap_or(&data["invocation"]);
    if let Some(reference) = state
        .invocations
        .iter()
        .find(|v| &v["id"] == parent)
        .and_then(|v| v["arguments"].get("object"))
    {
        route["arguments"]["object"] = reference.clone();
    }
    let mut diagnostic = explain::diagnostic(state, &route, c, reason, rule)?;
    if !why.is_empty() {
        diagnostic["message"]["text"] = json!(format!(
            "{rule} on Machine {machine}. {why} No start was sent."
        ));
    }
    Ok(diagnostic)
}

fn fail(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    diagnostic: Value,
    reason: &str,
) -> Result<()> {
    let v = &mut t.state.invocations[i];
    v.as_object_mut().unwrap().remove("secret_reads");
    v.as_object_mut().unwrap().remove("provider_call");
    if v.get("provider_restart").is_some() {
        v["diagnostic"] = diagnostic;
        crate::secrets::restart_ended(t, a, c, i, reason)
    } else if reason == "refused" {
        if v.get("retirement").is_some() {
            crate::retirement::run_failed(t, a, c, i, diagnostic)
        } else {
            crate::lifecycle::finish_run_part(t, a, c, i, "failed", Some(diagnostic))
        }
    } else {
        crate::lifecycle::provider_part_unavailable(t, a, c, i, diagnostic)
    }
}

/// Only prepare_run enters here, after observation says a start is necessary.
pub(crate) fn start(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
) -> Result<bool> {
    let v = &t.state.invocations[i];
    if v.get("placement").is_some() || v["state"] != "in-progress" || v["cancelled"] == true {
        return Ok(false);
    }
    let subject = access::object_by_id(&t.state, &v["object"]).ok_or("missing start subject")?;
    let machine = access::id(&subject["machine"]);
    let operation = c.qualified("set-up.v1");
    let missing = v.get("provider_restart").is_some()
        && crate::secrets::restart_source(&t.state, v, &operation).is_none();
    let mut check = check(
        &t.state,
        &v["sender"],
        &v["caller"],
        &v["object"],
        machine,
        &operation,
    );
    if missing || !v["sender"].is_string() || !v["caller"].is_string() {
        check.failure = Some(("refused", "CON-036"));
    } else if let Some(failure) = chain_failure(&t.state, v) {
        check.failure = Some(failure);
    }
    let d = &mut check.data;
    d["invocation"] = v["id"].clone();
    if !missing && let Some(setup) = v["provider_restart"].get("setup") {
        d["setup"] = setup.clone();
    } else if v.get("provider_restart").is_none() && v.get("retirement").is_none() {
        d["setup"] = v["id"].clone();
    }
    for field in ["client", "serving"] {
        if let Some(value) = v.get(field) {
            d[field] = value.clone();
        }
    }
    if let Some(key) = v.get("key") {
        d["idempotencyKey"] = key.clone();
    }
    let failure = check.failure;
    let data = record(&mut t.state, &mut t.feed, &mut t.records, a, c, check)?;
    t.state.invocations[i]["placement"] = data.clone();
    if let Some((reason, rule)) = failure {
        let why = if missing {
            "The last launch has no complete proof of its setup, sender and caller. Request an explicit setup."
        } else {
            ""
        };
        fail(
            t,
            a,
            c,
            i,
            diagnostic(&t.state, c, &data, rule, reason, why)?,
            reason,
        )?;
        return Ok(false);
    }
    Ok(true)
}

/// Currency only. No alternate route, second evaluation, or retry.
pub fn current(state: &State, invocation: &Value, subject: &Value, placement: &Value) -> bool {
    let Some(v) = state.invocations.iter().find(|v| v["id"] == *invocation) else {
        return false;
    };
    let d = &v["placement"];
    v["state"] == "in-progress"
        && v["cancelled"] != true
        && v["object"] == *subject
        && d["object"] == *subject
        && d["invocation"] == *invocation
        && d["placement"].is_string()
        && d["placement"] == *placement
        && d["permitted"] == true
        && d["conduit"].is_string()
        && d["conduitRevision"].is_string()
        && d["consumer"] == v["sender"]
        && d["caller"] == v["caller"]
        && (v.get("provider_restart").is_none()
            || (d["setup"] == v["provider_restart"]["setup"]
                && d["operation"]
                    .as_str()
                    .is_some_and(|op| crate::secrets::restart_source(state, v, op).is_some())))
        && access::object_by_id(state, &d["target"])
            .is_some_and(|m| m["kind"] == "Machine" && m["state"] != "retired")
        && access::object_by_id(state, subject).is_some_and(|o| {
            access::id(&o["machine"]) == &d["target"]
                && (o["state"] != "retired" || v.get("retirement").is_some())
        })
        && access::object_by_id(state, &d["consumer"]).is_some_and(|o| o["state"] != "retired")
        && chain_failure(state, v).is_none()
        && state.objects.iter().any(|p| {
            access::open(p)
                && p["id"] == d["conduit"]
                && p["revision"] == d["conduitRevision"]
                && access::id(&p["consumer"]) == &d["consumer"]
                && access::id(&p["target"]) == &d["target"]
                && d["operation"]
                    .as_str()
                    .is_some_and(|op| grants::includes(p, op))
        })
}

pub(crate) fn veto(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
) -> Result<()> {
    let v = &t.state.invocations[i];
    if v["placement"]["permitted"] != true {
        // Pre-upgrade preparation has no evidence to resume.
        let mut check = Check {
            data: json!({"consumer":v["sender"],"caller":v["caller"],"invocation":v["id"],
                "operation":c.qualified("set-up.v1"),"object":v["object"]}),
            failure: Some(("refused", "CON-036")),
        };
        if let Some(key) = v.get("key") {
            check.data["idempotencyKey"] = key.clone();
        }
        if let Some(subject) = access::object_by_id(&t.state, &v["object"]) {
            check.data["target"] = access::id(&subject["machine"]).clone();
        }
        let data = record(&mut t.state, &mut t.feed, &mut t.records, a, c, check)?;
        let d = diagnostic(
            &t.state,
            c,
            &data,
            "CON-036",
            "refused",
            "There is no attributable placement. Request a new setup.",
        )?;
        return fail(t, a, c, i, d, "refused");
    }
    let mut data = v["placement"].clone();
    let rule = chain_failure(&t.state, v).map(|f| f.1).unwrap_or_else(|| {
        if access::object_by_id(&t.state, &v["sender"]).is_some_and(|o| o["state"] == "retired") {
            "ACC-039"
        } else {
            "CON-036"
        }
    });
    let diagnostic = diagnostic(
        &t.state,
        c,
        &data,
        rule,
        "refused",
        "The approved placement is no longer current. Request a new setup.",
    )?;
    data["reason"] = json!("refused");
    data["ruleId"] = json!(rule);
    data["refusalTier"] = json!(explain::tier(&t.state, &data, c)?);
    data["dispatched"] = json!(false);
    t.records
        .push(a.record(&mut t.state, &mut t.feed, c, "request-ended", data)?);
    fail(t, a, c, i, diagnostic, "refused")
}

pub(crate) fn stale(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
) -> Result<bool> {
    let v = &t.state.invocations[i];
    if current(
        &t.state,
        &v["id"],
        &v["object"],
        &v["placement"]["placement"],
    ) {
        return Ok(false);
    }
    if v["state"] == "in-progress" && v["cancelled"] != true {
        veto(t, a, c, i)?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placement_selects_one_whole_grant_and_keeps_the_first_failure() {
        for op in [
            "github.com/shrav-k/conduit/core#set-up.v1",
            "github.com/shrav-k/conduit/core#register.v1",
        ] {
            let path = |id: &str| {
                json!({"id":id,"kind":"Conduit","state":"ready","open":true,
            "consumer":"sender","target":"machine","protocol":"mcp","operations":{(op):{
                "when":"false","rate":{"calls":1,"per":"1m"}}}})
            };
            let mut state = State::default();
            state.objects.extend([path("b"), path("a")]);
            let sender = json!("sender");
            let target = json!("machine");
            for result in ["false", "error", "budget", "window"] {
                let expected = if result == "window" {
                    json!({"reason":"unavailable","ruleId":"PROTO-007","conduit":"a","operation":op,
                    "window":{"calls":1,"per":"1m"},"resetsAt":"2026-01-01T00:01:00Z"})
                } else {
                    json!({"reason":"refused","ruleId":"PROTO-006","conduit":"a","operation":op,
                    "clause":"false","cause":result})
                };
                for alternate in [true, false] {
                    let mut visited = Vec::new();
                    let (selected, reason) = select(&state, &sender, &target, op, |grant, name| {
                    visited.push(grant["id"].clone());
                    let limits = &grant["operations"][name];
                    if grant["id"] != "a" {
                        return (!alternate).then(||json!({"reason":"unavailable","ruleId":"ACC-014"}));
                    }
                    // Supplied by a test enforcer. No live CEL or rate counter here.
                    if result == "window" {
                        Some(json!({"reason":"unavailable","ruleId":"PROTO-007","conduit":grant["id"],
                            "operation":name,"window":limits["rate"],"resetsAt":"2026-01-01T00:01:00Z"}))
                    } else {
                        Some(json!({"reason":"refused","ruleId":"PROTO-006","conduit":grant["id"],
                            "operation":name,"clause":limits["when"],"cause":result}))
                    }
                }).unwrap();
                    assert_eq!(visited, [json!("a"), json!("b")]);
                    assert_eq!(selected["id"], if alternate { "b" } else { "a" });
                    assert_eq!(reason.as_ref(), (!alternate).then_some(&expected));
                }
            }
        }
    }
}
