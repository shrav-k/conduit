//! Explicit retirement/removal plans. Shutdown work is reported by the boundary.
use crate::{
    Allocation, Context, Result, State, Transition, access, decision, explain,
    instances::{self, Event, Operation, StopReply},
    lifecycle, pending, requests,
};
use serde_json::{Value, json};

pub(crate) fn temporary_home(o: &Value) -> bool {
    o.get("spec").is_none()
        && matches!(
            o["kind"].as_str(),
            Some("Agent" | "Interface" | "Hook" | "Machine")
        )
}

pub(crate) fn data(s: &State, o: &Value) -> Option<crate::ResourceData> {
    if o["kind"] != "Resource" || o.get("spec").is_some() {
        return None;
    }
    // A missing path after restart cannot undo committed ownership.
    if o["status"]["removalBlocker"] == "resource-data"
        || o["_resource_home"] == "present"
        || !o["volume"].is_null()
        || instances::holds_home(s, &o["id"])
    {
        return Some(crate::ResourceData::Retained);
    }
    s.resource_data.get(o["id"].as_str()?).copied()
}

impl crate::ResourceData {
    pub(crate) fn reason(self) -> &'static str {
        match self {
            Self::Retained => "resource-data",
            Self::Unknown => "unknown",
        }
    }

    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::Retained => "Resource data remains. Have root use purge.v1 before unregistering.",
            Self::Unknown => {
                "Resource home ownership is uncertain. Verify storage before unregistering."
            }
        }
    }
}

pub(crate) fn preflight(
    s: &State,
    o: &Value,
    unregister: bool,
) -> Option<(&'static str, &'static str)> {
    if unregister && data(s, o) == Some(crate::ResourceData::Retained) {
        return Some(("refused", "LIF-035"));
    }
    if o.get("spec").is_some() {
        return None;
    }
    if o["kind"] == "Resource"
        && o["id"]
            .as_str()
            .is_some_and(|id| !crate::instances::live_for_provider(s, id).is_empty())
    {
        return Some(("conflict", "PRV-013"));
    }
    if s.objects.iter().any(|x| {
        x["id"] != o["id"]
            && (access::id(&x["machine"]) == &o["id"] || access::id(&x["host"]) == &o["id"])
    }) {
        return Some(("conflict", "MCH-006"));
    }
    if unregister && o["state"] != "retired" {
        return Some(("conflict", "LIF-017"));
    }
    if (o["kind"] == "Pool" || o["kind"] == "Fleet")
        && !unregister
        && s.objects.iter().any(|x| {
            (x["kind"] == "Resource" || x["kind"] == "Agent")
                && access::id(&x["owner"]) == &o["id"]
                && x["shutdown"] != "confirmed"
        })
    {
        return Some(("conflict", "LIF-020"));
    }
    if !unregister
        && s.objects
            .iter()
            .any(|x| crate::login_resource::id(x) == Some(&o["id"]))
    {
        return Some(("conflict", "LGN-011"));
    }
    // CNF-012: never terminate an active request or retire an Interface
    // with clients without proof. An idle server alone is not ongoing work.
    let interface_with_clients =
        o["kind"] == "Interface" && o["_clients"].as_array().is_some_and(|v| !v.is_empty());
    #[cfg(feature = "test-hooks")]
    let interface_with_clients = interface_with_clients
        && (unregister
            || !s
                .test_confirmed_interface_retirement
                .as_ref()
                .is_some_and(|id| o["id"] == *id));
    if interface_with_clients
        || matches!(o["kind"].as_str(), Some("Agent" | "Resource"))
            && s.invocations.iter().any(|v| {
                v["state"] == "in-progress"
                    && (access::id(&v["target"]) == &o["id"]
                        || access::id(&v["sender"]) == &o["id"])
                    && v.get("hook").is_none()
                    && !(v["object"] == o["id"] && v.get("retirement").is_some())
            })
    {
        return Some(("unavailable", "CNF-012"));
    }
    None
}
pub(crate) fn blocking_diagnostic(s: &State, route: &Value, rule: &str) -> Option<String> {
    let reference = route["arguments"].get("object")?;
    let object = access::object(s, reference)?;
    if rule == "PRV-013" {
        let ids = crate::instances::live_for_provider(s, object["id"].as_str()?)
            .into_iter()
            .map(|k| k.instance)
            .collect::<Vec<_>>();
        return Some(format!(
            "Live Instances {} still use this Machine provider (PRV-013). Stop them before replacing or retiring it.",
            ids.join(", ")
        ));
    }
    let field = match rule {
        "LIF-020" => "owner",
        "MCH-006" => "machine",
        "LGN-011" => "login_resource",
        _ => return None,
    };
    let blockers: Vec<_> = s
        .objects
        .iter()
        .filter(|x| {
            x["id"] != object["id"]
                && (access::id(&x[field]) == &object["id"]
                    || rule == "MCH-006" && access::id(&x["host"]) == &object["id"]
                    || rule == "LGN-011" && crate::login_resource::id(x) == Some(&object["id"]))
                && (rule != "LIF-020" || x["shutdown"] != "confirmed")
        })
        .map(|x| {
            format!(
                "{}/{} ({})",
                x["kind"].as_str().unwrap_or(""),
                x["name"].as_str().unwrap_or(""),
                x["id"].as_str().unwrap_or("")
            )
        })
        .collect();
    Some(format!(
        "The request is blocked by {}.",
        blockers.join(", ")
    ))
}
fn run(o: &Value) -> Option<Value> {
    o["resolved_implementations"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.values())
        .find(|x| x["item"].get("command").is_some() || x["item"].get("package").is_some())
        .cloned()
}
fn event(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    id: &Value,
    action: &str,
    extra: Value,
) -> Result<()> {
    let v = &t.state.invocations[i];
    let mut data = json!({"target":id,"invocation":v["id"],"caller":v["caller"],"consumer":v["sender"],"conduit":v["conduit"],"operation":v["operation"],"action":action});
    data.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    requests::record(t, a, c, "object-change", data)
}
pub(crate) fn closing_conduits<'a>(
    state: &'a State,
    id: &'a Value,
    consumer: bool,
) -> impl Iterator<Item = &'a Value> {
    state.objects.iter().filter(move |p| {
        p["kind"] == "Conduit"
            && p.get("spec").is_none()
            && (access::id(&p["target"]) == id || consumer && access::id(&p["consumer"]) == id)
    })
}

fn close_ends(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    id: &Value,
    consumer: bool,
) -> Result<()> {
    let paths: Vec<_> = closing_conduits(&t.state, id, consumer).cloned().collect();
    for p in paths {
        let v = t.state.invocations[i].clone();
        let cause = t
            .state
            .tombstones
            .values()
            .find(|x| x["object"]["id"] == *id)
            .map(|x| json!({"tombstone":x["id"]}))
            .or_else(|| {
                access::object(&t.state, id)?
                    .get("retirement_tombstone")
                    .map(|stone| json!({"tombstone":stone}))
            })
            .unwrap_or_else(|| json!({"invocation":v["id"]}));
        crate::inventory::make(t, c, &p, &v, &a.evidence.time, cause)?;
        if let Some(o) = t
            .state
            .objects
            .iter_mut()
            .find(|o| o["id"] == *access::id(&p["consumer"]))
        {
            o["status"]["closedConduits"][p["id"].as_str().unwrap()] = {
                let mut lost = json!({"name":p["name"]});
                crate::grants::describe(&p, &mut lost);
                lost
            };
        }
        event(
            t,
            a,
            c,
            i,
            &p["id"],
            "closed",
            json!({"state":"retired","shutdown":"confirmed"}),
        )?;
        t.state.objects.retain(|o| o["id"] != p["id"]);
        event(t, a, c, i, &p["id"], "removed", json!({}))?;
    }
    Ok(())
}
// LIF-024/028/035: confirmation closes consumer grants even when removal must wait.
pub(crate) fn confirm(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    id: &Value,
) -> Result<()> {
    let confirmed = t.state.invocations[i]["operation"] != c.qualified("unregister.v1");
    let blocker = access::object_by_id(&t.state, id).and_then(|o| data(&t.state, o));
    access::keep_bound_targets(&mut t.state, c);
    close_ends(t, a, c, i, id, true)?;
    if let Some(blocker) = blocker {
        let object = t.state.objects.iter_mut().find(|o| o["id"] == *id).unwrap();
        object["shutdown"] = json!("confirmed");
        let reason = blocker.reason();
        object["status"]["removalBlocker"] = json!(reason);
        return event(
            t,
            a,
            c,
            i,
            id,
            "shutdown-confirmed",
            json!({"shutdown":"confirmed","removalBlocker":reason}),
        );
    }
    // Only positive evidence of a removed instance with a temporary home
    // authorizes cleanup. The invocation outlives record purge and restart.
    if access::object_by_id(&t.state, id).is_some_and(temporary_home) {
        t.state.invocations[i]["removed_temporary_home"] = id.clone();
    }
    // Capture the Fleet while the immutable object reference still resolves.
    let extra = if confirmed {
        json!({"shutdown":"confirmed"})
    } else {
        json!({})
    };
    event(t, a, c, i, id, "removed", extra)?;
    t.state.objects.retain(|o| o["id"] != *id);
    if let Some(id) = id.as_str() {
        t.state.machine_reports.remove(id);
    }
    Ok(())
}
pub(crate) fn execute(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    o: &Value,
) -> Result<()> {
    let unregister = t.state.invocations[i]["operation"] == c.qualified("unregister.v1");
    t.decisions.push(decision(
        if unregister {
            "unregister-object"
        } else {
            "retire-object"
        },
        if unregister {
            &[
                "LIF-012", "LIF-017", "LIF-019", "LIF-036", "REV-002", "CON-008",
            ]
        } else {
            &[
                "LIF-005", "LIF-024", "LIF-025", "LIF-026", "LIF-035", "LIF-043", "LIF-046",
                "INST-002", "CON-008",
            ]
        },
        &[],
        json!({}),
        vec![o["id"].as_str().unwrap().into()],
    ));
    instances::retired(t, &o["id"]);
    t.state.invocations[i]["retirement"] =
        json!({"phase":"begin","unregister":unregister,"parts":[]});
    if unregister {
        // This is a fresh request, possibly for a unit from a prior boot.
        t.state.invocations[i]["retirement"]["stopEpoch"] = json!(t.state.epoch()?);
        return stop(t, a, c, i, o);
    }
    if o["shutdown"] == "confirmed" {
        return settle(t, a, c, i, o);
    }
    let v = t.state.invocations[i].clone();
    // LIF-040: retrying shutdown is not another retirement, even after a lift.
    let tombstone = if o["state"] != "retired" {
        crate::inventory::make(t, c, o, &v, &a.evidence.time, json!({"invocation":v["id"]}))?
    } else {
        None
    };
    let lost = instances::lost(&t.state, o);
    let shutdown = if lost { "unknown" } else { "pending" };
    t.state.invocations[i]["retirement_of"] = o["id"].clone();
    let retired = pending::answer_before_change(
        &mut t.state,
        &mut t.feed,
        o,
        &a.evidence.time,
        "retired",
        &v,
        c,
    );
    let voided = pending::void_sign_in(&mut t.state, &mut t.feed, o, &a.evidence.time, &v);
    let notices = if o["kind"] == "Resource" && o["state"] != "retired" {
        pending::raise_notices(&mut t.state, &mut t.feed, o, &v, &a.evidence.time, a, c)?
    } else {
        vec![]
    };
    let retained = data(&t.state, o) == Some(crate::ResourceData::Retained);
    let object = t
        .state
        .objects
        .iter_mut()
        .find(|x| x["id"] == o["id"])
        .unwrap();
    if retained {
        object["status"]["removalBlocker"] = json!("resource-data");
    }
    object["state"] = json!("retired");
    object["shutdown"] = json!(shutdown);
    if object.get("retirement").is_none() {
        object["retirement"] = v["id"].clone();
    }
    // LIF-040: late consumer closures keep the cause even if the parent stone was lifted.
    if let Some(tombstone) = tombstone {
        object["retirement_tombstone"] = tombstone;
    }
    let mut extra = json!({"state":"retired","shutdown":shutdown});
    let mut pending_ids: Vec<_> = retired
        .iter()
        .chain(&voided)
        .map(|action| action["id"].clone())
        .collect();
    pending_ids.extend(notices.iter().map(|id| json!(id)));
    if !pending_ids.is_empty() {
        extra["pendingAction"] = json!(pending_ids);
    }
    if !notices.is_empty() {
        t.state.invocations[i]
            .as_object_mut()
            .unwrap()
            .entry("notices")
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .unwrap()
            .extend(notices.iter().map(|id| json!(id)));
        t.decisions.push(decision(
            "raise-notice",
            &["PND-001", "PND-007", "PND-012"],
            &["DL19"],
            json!({"actions":notices,"resource":o["id"]}),
            vec![],
        ));
    }
    event(t, a, c, i, &o["id"], "retired", extra)?;
    if let Some(action) = retired {
        pending::record_answer(t, a, c, &action)?;
        t.decisions.push(decision(
            "answer-setup-retired",
            &["PND-003", "PND-006", "PND-012"],
            &["DL19"],
            json!({"action":action["id"]}),
            vec![],
        ));
    }
    if let Some(action) = voided {
        pending::record_answer(t, a, c, &action)?;
        t.decisions.push(decision(
            "answer-sign-in-void",
            &["PND-003", "LGN-003", "PND-012"],
            &["DL19"],
            json!({"action":action["id"]}),
            vec![],
        ));
    }
    close_ends(t, a, c, i, &o["id"], lost)?;
    let ever_setup = t
        .state
        .invocations
        .iter()
        .any(|v| v["operation"] == c.qualified("set-up.v1") && v["object"] == o["id"]);
    if !ever_setup {
        return settle(t, a, c, i, o);
    }
    if o["resolved_implementations"]
        .get(c.qualified("retire-hook.v1"))
        .is_some()
    {
        // LIF-046: only prepare an implementation for a new hook attempt.
        // Reuse the retained outcome through the same path as hook dispatch.
        if !requests::hook_needs_dispatch(&t.state, o, &c.qualified("retire-hook.v1")) {
            return hook(t, a, c, i, o);
        }
        if lost {
            add(t, i, "hook", "unavailable");
            return stop(t, a, c, i, o);
        }
        let implementation = &o["resolved_implementations"][c.qualified("retire-hook.v1")];
        if implementation["item"].get("command").is_some()
            || implementation["item"].get("package").is_some()
        {
            t.state.invocations[i]["setup"] = json!({"item":implementation});
            t.state.invocations[i]["retirement"]["phase"] = json!("inspect-instance");
            return lifecycle::begin_start(t, a, c, i);
        }
        return hook(t, a, c, i, o);
    }
    stop(t, a, c, i, o)
}
fn hook(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    o: &Value,
) -> Result<()> {
    t.state.invocations[i]["retirement"]["phase"] = json!("hook");
    requests::hook(
        t,
        a,
        c,
        i,
        o,
        &o["resolved_implementations"][c.qualified("retire-hook.v1")],
        "retire-hook.v1",
    )
}
fn add(t: &mut Transition, i: usize, name: &str, outcome: &str) {
    let plan = &mut t.state.invocations[i]["retirement"];
    let mut part = json!({"name":name,"outcome":outcome,"effect":outcome != "unavailable"});
    // LIF-036: the same invocation can try several final stops. Keep the
    // identity on each part, including stops withheld before dispatch.
    if name == "stop" && plan["unregister"] == true {
        part["instance"] = plan["lastStop"].clone();
    }
    plan["parts"].as_array_mut().unwrap().push(part);
}
fn stop(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    o: &Value,
) -> Result<()> {
    let unregister = t.state.invocations[i]["retirement"]["unregister"] == true;
    loop {
        let v = &t.state.invocations[i];
        let row = if unregister {
            instances::last_stop_target(&t.state, &o["id"], &v["retirement"]["lastStop"])
        } else {
            instances::latest(&t.state, &o["id"]).filter(|r| r.needs_stop())
        };
        let Some(row) = row else {
            if !unregister && run(o).is_some() {
                add(t, i, "stop", "succeeded");
            }
            break;
        };
        let key = row.key.clone();
        let decision = instances::dispatch(
            &t.state,
            &key,
            Operation::Stop,
            v["id"].as_str().unwrap_or_default(),
            None,
            unregister,
        );
        let v = &mut t.state.invocations[i];
        if unregister {
            v["retirement"]["lastStop"] = json!(key.instance);
        }
        v["instance"] = json!(key.instance);
        v["retirement"]["phase"] = json!("stop");
        instances::stopping(t, a, c, &key)?;
        if let Err(block) = decision {
            let (rule, text) = block.reason();
            let outcome = instances::stop_reply(t, a, c, &key, StopReply::Unavailable)?;
            add(t, i, "stop", outcome);
            let parts = t.state.invocations[i]["retirement"]["parts"]
                .as_array_mut()
                .unwrap();
            let part = parts.last_mut().unwrap();
            part["instance"] = json!(key.instance);
            part["diagnostics"] = json!([{"ruleId":rule,"level":"error","message":{"text":text}}]);
            if unregister {
                continue;
            }
            break;
        }
        return lifecycle::emit(t, a, c, i, "stop-instance.v1", json!({}), None);
    }
    settle(t, a, c, i, o)
}

// These operations declare no outputs. The result text is retained and
// replayed with the invocation, including after a namesake is registered.
pub(crate) fn confirmation(state: &State, id: &Value) -> Value {
    let mut message = String::from("Shutdown confirmed (LIF-035).");
    if let Some(blocker) = access::object_by_id(state, id).and_then(|o| data(state, o)) {
        message.push(' ');
        message.push_str(blocker.message());
    }
    json!([{"type":"text","text":message}])
}

fn settle(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    o: &Value,
) -> Result<()> {
    let v = t.state.invocations[i].clone();
    let parts = v["retirement"]["parts"].as_array().unwrap();
    let lost = instances::lost(&t.state, o);
    // Removal is not retirement: OPS-037's retirement settlement exception does
    // not make an interrupted unregister succeed or remove its object.
    let outcome = if crate::stop::cutting(&t.state) && v["retirement"]["unregister"] == true {
        "unknown"
    } else if v["retirement"]["unregister"] == true
        || parts.iter().all(|p| p["outcome"] == "succeeded")
    {
        "succeeded"
    } else if v["retirement"]["run_effect_observed"] == true
        || parts.iter().any(|p| {
            p["effect"] == true && (p["outcome"] == "succeeded" || p["outcome"] == "unknown")
        })
    {
        "unknown"
    } else {
        "failed"
    };
    // Recheck the committed ID after a stop. A newly observed home defeats removal.
    let observed = data(&t.state, o);
    let blocked = v["retirement"]["unregister"] == true && observed.is_some();
    let outcome = if blocked { "failed" } else { outcome };
    // A home can first appear during the wait, even if the stop fails.
    if outcome != "succeeded"
        && observed == Some(crate::ResourceData::Retained)
        && let Some(object) = t.state.objects.iter_mut().find(|x| x["id"] == o["id"])
    {
        object["status"]["removalBlocker"] = json!("resource-data");
    }
    if blocked {
        event(
            t,
            a,
            c,
            i,
            &o["id"],
            "removal-blocked",
            json!({"ruleId":"LIF-035"}),
        )?;
    } else if outcome == "succeeded" {
        if o["shutdown"] != "confirmed" || v["retirement"]["unregister"] == true {
            confirm(t, a, c, i, &o["id"])?;
        }
    } else if let Some(object) = t.state.objects.iter_mut().find(|x| x["id"] == o["id"]) {
        object["shutdown"] = json!(if outcome == "unknown" || lost {
            "unknown"
        } else {
            "pending"
        });
    }
    event(
        t,
        a,
        c,
        i,
        &o["id"],
        "retirement-ended",
        json!({"outcome":outcome,"parts":parts}),
    )?;
    t.state.invocations[i]["retirement"]["phase"] = json!("ended");
    let cause = if blocked {
        let reason = if observed == Some(crate::ResourceData::Retained) {
            "refused"
        } else {
            "unavailable"
        };
        Some(vec![explain::outcome_diagnostic(
            &v,
            outcome,
            "LIF-035",
            explain::cause(reason, "LIF-035")?,
        )?])
    } else {
        explain::settle_cause(&v, outcome, parts)?
    };
    let content = if outcome == "succeeded" && v["retirement"]["unregister"] != true {
        confirmation(&t.state, &o["id"])
    } else {
        json!([])
    };
    requests::finish(t, a, c, i, outcome, json!({}), content, cause)
}
fn after_stop(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    o: &Value,
) -> Result<()> {
    let v = &t.state.invocations[i];
    if v["retirement"]["unregister"] == true && !crate::stop::cutting(&t.state) {
        return stop(t, a, c, i, o);
    }
    settle(t, a, c, i, o)
}

pub(crate) fn hook_ended(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    outcome: &str,
) -> Result<()> {
    add(t, i, "hook", outcome);
    let o = access::object(&t.state, &t.state.invocations[i]["object"])
        .ok_or("retirement object disappeared")?
        .clone();
    stop(t, a, c, i, &o)
}
pub(crate) fn report(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    report: lifecycle::Report,
) -> Result<()> {
    let v = t.state.invocations[i].clone();
    let o = access::object(&t.state, &v["object"])
        .ok_or("retirement object disappeared")?
        .clone();
    let phase = v["retirement"]["phase"].as_str().unwrap();
    let (operation, outcome) = match &report {
        lifecycle::Report::InspectRun { .. } => (c.qualified("inspect-instance.v1"), "succeeded"),
        lifecycle::Report::Run { outcome, .. } => {
            let operation = lifecycle::reported_run_operation(&v, c);
            if v["provider_call"]["operation"] == operation {
                t.state.invocations[i]
                    .as_object_mut()
                    .unwrap()
                    .remove("provider_call");
            }
            (operation, outcome.as_str())
        }
        lifecycle::Report::Stop { outcome, .. } => {
            (c.qualified("stop-instance.v1"), outcome.as_str())
        }
        _ => unreachable!("provider discovery is handled before retirement parts"),
    };
    if !["succeeded", "failed", "unknown"].contains(&outcome) {
        return Err("invalid retirement part outcome".into());
    }
    let mut details = json!({"partOperation":operation,"outcome":outcome});
    if phase == "stop" && v["retirement"]["unregister"] == true {
        details["instance"] = v["instance"].clone();
    }
    event(t, a, c, i, &o["id"], "retirement-part-reported", details)?;
    match report {
        lifecycle::Report::InspectRun { state } if phase == "inspect-instance" => {
            if state == "running" {
                return hook(t, a, c, i, &o);
            }
            if state == "stopped" && v["cancelled"] != true {
                return crate::secrets::prepare_run(t, a, c, i);
            }
            if state != "unknown" && state != "stopped" && state != "starting" {
                return Err("invalid run state".into());
            }
            add(t, i, "hook", "unavailable");
        }
        lifecycle::Report::Run { outcome, .. } if phase == "run" => {
            add(t, i, "hook-run", &outcome);
            if outcome == "succeeded" && v["cancelled"] != true {
                return hook(t, a, c, i, &o);
            }
            add(t, i, "hook", "unavailable");
        }
        lifecycle::Report::Stop { outcome, .. } if phase == "stop" => {
            add(t, i, "stop", &outcome);
            return after_stop(t, a, c, i, &o);
        }
        _ if v["cancelled"] == true => return Ok(()),
        _ => return Err("report does not match retirement part".into()),
    }
    stop(t, a, c, i, &o)
}

pub(crate) fn run_failed(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    diagnostic: Value,
) -> Result<()> {
    add(t, i, "hook-run", "failed");
    let part = t.state.invocations[i]["retirement"]["parts"]
        .as_array_mut()
        .unwrap()
        .last_mut()
        .unwrap();
    part["effect"] = json!(false);
    part["diagnostics"] = json!([diagnostic]);
    run_unavailable(t, a, c, i)
}
pub(crate) fn provider_unavailable(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    diagnostic: Value,
) -> Result<()> {
    let v = &t.state.invocations[i];
    let o = access::object(&t.state, &v["object"])
        .ok_or("retirement object disappeared")?
        .clone();
    let run_effect = v["retirement"]["run_effect_observed"] == true;
    let unavailable = |t: &mut Transition, name: &str| {
        add(t, i, name, "unavailable");
        let part = t.state.invocations[i]["retirement"]["parts"]
            .as_array_mut()
            .unwrap()
            .last_mut()
            .unwrap();
        if name == "hook-run" && run_effect {
            part["effect"] = json!(true);
        }
        part["diagnostics"] = json!([diagnostic]);
    };
    match v["retirement"]["phase"].as_str() {
        Some("stop") => {
            unavailable(t, "stop");
            after_stop(t, a, c, i, &o)
        }
        Some("inspect-instance" | "read-secrets") => {
            unavailable(t, "hook");
            stop(t, a, c, i, &o)
        }
        Some("run") => {
            unavailable(t, "hook-run");
            add(t, i, "hook", "unavailable");
            stop(t, a, c, i, &o)
        }
        _ => Err("provider discovery does not match outstanding retirement part".into()),
    }
}
pub(crate) fn run_unavailable(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
) -> Result<()> {
    add(t, i, "hook", "unavailable");
    let o = access::object(&t.state, &t.state.invocations[i]["object"])
        .ok_or("retirement object disappeared")?
        .clone();
    stop(t, a, c, i, &o)
}
pub(crate) fn cancel(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
) -> Result<()> {
    if t.state.invocations[i]["cancelled"] == true && !crate::stop::cutting(&t.state) {
        t.reply = json!({"pending":true,"invocation":t.state.invocations[i]["id"]});
        return Ok(());
    }
    t.state.invocations[i]["cancelled"] = json!(true);
    add(t, i, "cancelled", "unknown");
    let v = t.state.invocations[i].clone();
    if v["retirement"]["phase"] != "stop" {
        t.external_intents
            .push(json!({"kind":"cancel-setup-parts","invocation":v["id"],"subject":v["object"]}));
    }
    let children: Vec<_> = t
        .state
        .invocations
        .iter()
        .enumerate()
        .filter(|(_, x)| x["setup_parent"] == v["id"] && x["state"] == "in-progress")
        .map(|(i, _)| i)
        .collect();
    for child in children {
        t.external_intents.push(json!({"kind":"cancel","invocation":t.state.invocations[child]["id"],"attempt":t.state.invocations[child]["attempt"]}));
        let cause = explain::outcome_cause(&t.state.invocations[child], "unknown", "OPS-027")?;
        requests::finish(
            t,
            a,
            c,
            child,
            "unknown",
            json!({}),
            json!([]),
            Some(vec![cause]),
        )?;
    }
    if v["retirement"]["phase"] == "stop" {
        if crate::stop::cutting(&t.state) {
            return cut_stop(t, a, c, i);
        }
        t.reply = json!({"pending":true,"invocation":v["id"]});
        return Ok(());
    }
    let o = access::object(&t.state, &v["object"])
        .ok_or("retirement object disappeared")?
        .clone();
    stop(t, a, c, i, &o)?;
    if crate::stop::cutting(&t.state) && t.state.invocations[i]["state"] == "in-progress" {
        cut_stop(t, a, c, i)?;
    }
    Ok(())
}

fn lost_reply(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
) -> Result<&'static str> {
    let v = &t.state.invocations[i];
    let Some(row) =
        instances::by_id(&t.state, &v["instance"]).filter(|r| r.key.object == v["object"])
    else {
        return Ok("unknown");
    };
    let key = row.key.clone();
    instances::stop_reply(t, a, c, &key, StopReply::Lost)
}

pub(crate) fn interrupted(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
) -> Result<bool> {
    let v = &t.state.invocations[i];
    if v["retirement"]["phase"] != "stop" {
        return Ok(false);
    }
    let object = access::object_by_id(&t.state, &v["object"]).cloned();
    let unregister = v["retirement"]["unregister"] == true;
    let outcome = lost_reply(t, a, c, i)?;
    if unregister {
        // A crash before the remaining last stops cannot authorize removal.
        return Ok(false);
    }
    if let Some(o) = object
        && outcome == "succeeded"
    {
        add(t, i, "stop", outcome);
        settle(t, a, c, i, &o)?;
        return Ok(true);
    }
    Ok(false)
}

// OPS-037 waits for no stop report. Keep its unknown effect and use OPS-022's
// ordinary settlement.
fn cut_stop(t: &mut Transition, a: &mut Allocation<'_>, c: &Context, i: usize) -> Result<()> {
    let o = access::object(&t.state, &t.state.invocations[i]["object"])
        .ok_or("retirement object disappeared")?
        .clone();
    let waiting_stop = crate::stop::take_waiting_stop(t, i, c);
    // IFC-055 / REC-001: the required stop is dispatched with this cut, even
    // though its enclosing retirement is settled before the executor sends it.
    // Keep its unknown end here: OPS-013 ignores both readiness and later results.
    let mut facts = t.state.invocations[i]["provider_call"].clone();
    if facts["operation"] == c.qualified("stop-instance.v1") {
        let made = facts.as_object_mut().unwrap().remove("made") == Some(json!(true));
        if !made {
            let v = &t.state.invocations[i];
            let key = match instances::provider_claim(
                &t.state,
                v,
                Operation::Stop,
                waiting_stop.as_ref(),
            ) {
                Ok(key) => key,
                Err(block) => {
                    let operation = c.qualified("stop-instance.v1");
                    t.external_intents.retain(|intent| {
                        intent["invocation"] != v["id"] || intent["operation"] != operation
                    });
                    return lifecycle::denied_claim(t, a, c, i, &operation, block);
                }
            };
            instances::append(
                t,
                &key,
                Event::Claim {
                    operation: Operation::Stop,
                },
            )?;
            crate::stop::send_waiting_stop(t, waiting_stop);
            facts["phase"] = json!("made");
            requests::record(t, a, c, "provider-call", facts.clone())?;
        }
        t.state.invocations[i]["provider_call"]["made"] = json!(true);
        facts.as_object_mut().unwrap().remove("inputs");
        facts["phase"] = json!("ended");
        facts["outcome"] = json!("unknown");
        facts["outputs"] = json!({});
        facts["ruleId"] = json!("OPS-037");
        requests::record(t, a, c, "provider-call", facts)?;
    }
    let outcome = lost_reply(t, a, c, i)?;
    add(t, i, "stop", outcome);
    settle(t, a, c, i, &o)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::explain::tests::assert_cause;
    use crate::{Evidence, schemas::Environment};
    use std::collections::BTreeMap;

    pub(crate) fn fixture(lost: bool, prior_hook: Option<&str>) -> (Transition, Context, Evidence) {
        let (mut t, c, evidence) = before_start(lost, prior_hook);
        instances::running(&mut t.state, &c, "subject");
        (t, c, evidence)
    }

    fn before_start(lost: bool, prior_hook: Option<&str>) -> (Transition, Context, Evidence) {
        let c = Context {
            builtin: None,
            core_package: "test.core".into(),
            meta_prefix: "test/".into(),
            templates: BTreeMap::new(),
            own_launch_receiver: false,
            credential_enforcer: false,
            record_source: "urn:test:retirement".into(),
            core_environment: Environment {
                scopes: BTreeMap::new(),
            },
        };
        let object = json!({"id":"subject","kind":"Agent","name":"test","state":"retired","machine":"machine","resolved_implementations":{c.qualified("retire-hook.v1"):{"item":{"command":["/test/program"]}}}});
        let mut invocations = vec![
            json!({"id":"setup","operation":c.qualified("set-up.v1"),"object":"subject","state":"failed"}),
            json!({"id":"parent","attempt":1,"object":"subject","state":"in-progress","sender":"root","caller":"root","target":"management","operation":c.qualified("retire.v1"),"contract":{"spec":{"effect":"retire"}}}),
        ];
        if let Some(outcome) = prior_hook {
            invocations.push(json!({"id":"hook","hook":true,"attempt":1,"target":"subject","state":outcome,"operation":c.qualified("retire-hook.v1"),"setup_parent":"old-parent"}));
        }
        let t = Transition {
            state: State {
                objects: vec![
                    object,
                    json!({"id":"machine","name":"machine","first_start":true,"kind":"Machine","state":if lost {"retired"} else {"ready"},"status":{"hostname":"fixture.example","labels":{"kubernetes.io/hostname":"fixture.example","kubernetes.io/os":"linux","kubernetes.io/arch":"arm64"}}}),
                ],
                invocations,
                ..State::default()
            },
            decisions: vec![],
            records: vec![],
            external_intents: vec![],
            reply: Value::Null,
            request_replies: vec![],
            input_required: vec![],
            feed: Default::default(),
            validated_reason: None,
        };
        let evidence = Evidence {
            state_bytes: None,
            time: "2026-11-10T12:00:00Z".into(),
            ids: (0..100).map(|n| format!("record-{n}")).collect(),
            revisions: vec![],
            suffixes: vec![],
        };
        (t, c, evidence)
    }

    fn assert_only_stop(t: &Transition, c: &Context) {
        assert_eq!(t.external_intents.len(), 1, "{:?}", t.external_intents);
        assert_eq!(
            t.external_intents[0]["operation"],
            c.qualified("stop-instance.v1")
        );
    }

    #[test]
    fn repeating_confirmed_retirement_dispatches_nothing() {
        let (mut t, c, e) = fixture(false, None);
        let o = &mut t.state.objects[0];
        o["kind"] = json!("Resource");
        o["shutdown"] = json!("confirmed");
        o["_resource_home"] = json!("present");
        o["retirement"] = json!("original");
        let object = o.clone();
        execute(
            &mut t,
            &mut Allocation {
                evidence: &e,
                cursor: 0,
            },
            &c,
            1,
            &object,
        )
        .unwrap();
        assert!(t.external_intents.is_empty());
        assert_eq!(t.state.objects[0], object);
        assert_eq!(t.state.invocations[1]["state"], "succeeded");
    }

    #[test]
    fn a_home_detected_during_unregister_stop_prevents_removal() {
        let (mut t, c, mut e) = fixture(false, None);
        t.state.objects[0]["kind"] = json!("Resource");
        t.state.objects[0]["shutdown"] = json!("unknown");
        t.state.invocations[1]["operation"] = json!(c.qualified("unregister.v1"));
        let object = t.state.objects[0].clone();
        let mut a = Allocation {
            evidence: &e,
            cursor: 0,
        };
        execute(&mut t, &mut a, &c, 1, &object).unwrap();
        assert_only_stop(&t, &c);
        let used = a.cursor;
        e.ids.drain(..used);
        t.state
            .resource_data
            .insert("subject".into(), crate::ResourceData::Retained);
        let key = &crate::instances::latest(&t.state, &object["id"])
            .unwrap()
            .key;
        let stop = lifecycle::Report::StopInstance {
            instance: key.instance.clone(),
            object: key.object.clone(),
            machine: key.machine.clone(),
            outcome: "succeeded".into(),
        };
        lifecycle::report(&mut t, &e, "parent", stop, &c).unwrap();
        assert_eq!(t.state.invocations[1]["state"], "failed");
        assert_eq!(t.state.objects[0]["shutdown"], "unknown");
        assert_eq!(
            t.state.objects[0]["status"]["removalBlocker"],
            "resource-data"
        );
        assert!(
            data(&t.state, &t.state.objects[0])
                .unwrap()
                .message()
                .contains("purge.v1")
        );
    }

    #[test]
    fn stop_reply_and_role_end_settle_once_in_either_order() {
        use crate::instances::{self, Cause, Observation};
        for (first, cause, want) in [
            (true, Cause::Exited, "exited"),
            (false, Cause::Exited, "retired"),
            (true, Cause::LeaseEnded, "lease-ended"),
        ] {
            let (mut t, c, mut e) = fixture(false, None);
            let mut a = Allocation {
                evidence: &e,
                cursor: 0,
            };
            let object = t.state.objects[0].clone();
            let key = instances::latest(&t.state, &object["id"])
                .unwrap()
                .key
                .clone();
            t.state.invocations[1]["retirement"] =
                json!({"phase":"stop","unregister":false,"parts":[]});
            stop(&mut t, &mut a, &c, 1, &object).unwrap();
            assert_only_stop(&t, &c);
            if first {
                instances::observe(&mut t, &mut a, &c, &key, Observation::end(cause)).unwrap();
            }
            let used = a.cursor;
            e.ids.drain(..used);
            lifecycle::report(
                &mut t,
                &e,
                "parent",
                lifecycle::Report::StopInstance {
                    instance: key.instance.clone(),
                    object: key.object.clone(),
                    machine: key.machine.clone(),
                    outcome: "succeeded".into(),
                },
                &c,
            )
            .unwrap();
            if !first {
                let mut a = Allocation {
                    evidence: &e,
                    cursor: t.records.len(),
                };
                instances::observe(&mut t, &mut a, &c, &key, Observation::end(cause)).unwrap();
            }
            assert_eq!(t.state.invocations[1]["state"], "succeeded");
            let ends: Vec<_> = t
                .records
                .iter()
                .filter(|r| {
                    r["data"]["instance"] == key.instance && r["data"]["endCause"].is_string()
                })
                .collect();
            assert_eq!(ends.len(), 1);
            assert_eq!(ends[0]["data"]["endCause"], want);
        }
    }

    #[test]
    fn confirmation_closes_both_ends_without_erasing_an_instance_home_or_settling_debt() {
        use crate::instances::{Cause, Observation};
        let (mut t, c, evidence) = before_start(false, None);
        let id = json!("subject");
        t.state.objects[0]["kind"] = json!("Resource");
        let key = instances::starting(&mut t.state, &c, "subject");
        instances::retain_home(&mut t.state, &key).unwrap();
        let mut a = Allocation {
            evidence: &evidence,
            cursor: 0,
        };
        instances::stop_reply(&mut t, &mut a, &c, &key, StopReply::Owed).unwrap();
        instances::observe(
            &mut t,
            &mut a,
            &c,
            &key,
            Observation::end(Cause::StartFailed),
        )
        .unwrap();
        for (name, consumer, target) in [
            ("incoming", "machine", "subject"),
            ("outgoing", "subject", "machine"),
        ] {
            t.state
                .objects
                .push(json!({"id":name,"name":name,"kind":"Conduit",
                "consumer":consumer,"target":target,"open":true,"protocol":"mcp","operations":[]}));
        }
        t.state
            .resource_data
            .insert("subject".into(), crate::ResourceData::Unknown);
        confirm(&mut t, &mut a, &c, 1, &id).unwrap();

        let resource = access::object_by_id(&t.state, &id).unwrap();
        assert_eq!(resource["state"], "retired");
        assert_eq!(resource["shutdown"], "confirmed");
        assert_eq!(resource["status"]["removalBlocker"], "resource-data");
        assert!(instances::holds_home(&t.state, &id));
        let row = instances::latest(&t.state, &id).unwrap();
        assert_eq!(row.end.as_ref().unwrap().end_cause, Cause::StartFailed);
        assert!(row.owed);
        let (confirmed, earlier) = t.records.split_last().unwrap();
        assert_eq!(confirmed["data"]["action"], "shutdown-confirmed");
        assert_eq!(confirmed["data"]["removalBlocker"], "resource-data");
        for path in ["incoming", "outgoing"] {
            assert!(access::object_by_id(&t.state, &json!(path)).is_none());
            assert!(
                earlier
                    .iter()
                    .any(|r| r["data"]["target"] == path && r["data"]["action"] == "closed")
            );
        }
    }

    #[test]
    fn committed_home_survives_a_missing_observation_during_shutdown() {
        let (mut t, c, evidence) = fixture(false, None);
        t.state.objects[0]["kind"] = json!("Resource");
        t.state
            .resource_data
            .insert("subject".into(), crate::ResourceData::Retained);
        let object = t.state.objects[0].clone();
        let mut a = Allocation {
            evidence: &evidence,
            cursor: 0,
        };
        execute(&mut t, &mut a, &c, 1, &object).unwrap();
        t.state.resource_data.clear();
        confirm(&mut t, &mut a, &c, 1, &json!("subject")).unwrap();
        assert_eq!(
            t.state.objects[0]["status"]["removalBlocker"],
            "resource-data"
        );
    }

    #[test]
    fn confirmed_shutdown_has_no_second_hook_or_stop() {
        let (mut t, c, evidence) = fixture(false, None);
        t.state.objects[0]["kind"] = json!("Resource");
        t.state.objects[0]["shutdown"] = json!("confirmed");
        t.state.objects[0]["status"]["removalBlocker"] = json!("resource-data");
        let object = t.state.objects[0].clone();
        execute(
            &mut t,
            &mut Allocation {
                evidence: &evidence,
                cursor: 0,
            },
            &c,
            1,
            &object,
        )
        .unwrap();
        assert!(t.external_intents.is_empty());
        assert_eq!(t.state.objects[0], object);
        assert_eq!(t.state.invocations[1]["state"], "succeeded");
    }

    #[test]
    fn cleanup_requires_removal_of_an_object_with_a_temporary_home() {
        for (kind, temporary) in [
            ("Agent", true),
            ("Interface", true),
            ("Hook", true),
            ("Machine", true),
            ("Resource", false),
            ("Pool", false),
            ("Fleet", false),
            ("Conduit", false),
        ] {
            for template in [false, true] {
                let (mut t, c, evidence) = fixture(false, None);
                t.state.objects[0]["kind"] = json!(kind);
                if template {
                    t.state.objects[0]["spec"] = json!({});
                }
                confirm(
                    &mut t,
                    &mut Allocation {
                        evidence: &evidence,
                        cursor: 0,
                    },
                    &c,
                    1,
                    &json!("subject"),
                )
                .unwrap();
                assert_eq!(
                    t.state.invocations[1]["removed_temporary_home"] == "subject",
                    temporary && !template,
                    "{kind}, template={template}"
                );
            }
        }
    }

    #[test]
    fn resource_shutdown_never_implies_erasure() {
        use crate::ResourceData::{Retained, Unknown};
        for (observed, expected) in [
            (None, None),
            (Some(Retained), Some("resource-data")),
            (Some(Unknown), Some("unknown")),
        ] {
            let (mut t, c, evidence) = fixture(false, None);
            t.state.objects[0]["kind"] = json!("Resource");
            if let Some(data) = observed {
                t.state.resource_data.insert("subject".into(), data);
            }
            confirm(
                &mut t,
                &mut Allocation {
                    evidence: &evidence,
                    cursor: 0,
                },
                &c,
                1,
                &json!("subject"),
            )
            .unwrap();
            let resource = access::object_by_id(&t.state, &json!("subject"));
            assert_eq!(
                resource.map(|o| &o["status"]["removalBlocker"]),
                expected.map(|e| json!(e)).as_ref()
            );
            if let Some(resource) = resource {
                assert_eq!(resource["shutdown"], "confirmed");
                assert_eq!(
                    data(&State::default(), resource),
                    observed.filter(|d| *d == Retained)
                );
                let route = json!({"operation":c.qualified("unregister.v1"),"arguments":{"object":{"kind":"Resource","name":"test"}}});
                assert_eq!(
                    lifecycle::preflight(&t.state, &route, &c).unwrap(),
                    Some((
                        if observed == Some(Retained) {
                            "refused"
                        } else {
                            "unavailable"
                        },
                        "LIF-035"
                    ))
                );
            }
        }
    }

    #[test]
    fn unregister_cannot_succeed_if_a_home_appeared_while_stopping() {
        use crate::ResourceData::{Retained, Unknown};
        for (observation, message) in [
            (Retained, "purge.v1"),
            (
                Unknown,
                "cannot check storage at a provider or on another Machine",
            ),
        ] {
            let (mut t, c, evidence) = fixture(false, None);
            t.state.objects[0]["kind"] = json!("Resource");
            t.state.resource_data.insert("subject".into(), observation);
            t.state.invocations[1]["operation"] = json!(c.qualified("unregister.v1"));
            t.state.invocations[1]["retirement"] =
                json!({"phase":"stop","parts":[],"unregister":true});
            let object = t.state.objects[0].clone();
            settle(
                &mut t,
                &mut Allocation {
                    evidence: &evidence,
                    cursor: 0,
                },
                &c,
                1,
                &object,
            )
            .unwrap();
            assert_eq!(t.state.invocations[1]["state"], "failed");
            assert_eq!(t.state.objects[0]["id"], "subject");
            let diagnostic = &t.state.invocations[1]["cause"][0];
            assert_eq!(diagnostic["ruleId"], "LIF-035");
            let text = diagnostic["message"]["text"].as_str().unwrap();
            assert!(text.contains(message), "{text}");
            assert_eq!(text.contains("purge.v1"), observation == Retained);
            t.state.resource_data.clear();
            assert_eq!(
                data(&t.state, &t.state.objects[0]),
                (observation == Retained).then_some(Retained)
            );
        }
    }

    #[test]
    fn retirement_names_its_notices() {
        let (mut t, c, evidence) = fixture(false, None);
        let resource = json!({"id":"x","kind":"Resource","name":"x","owner":"p","state":"ready"});
        t.state.objects = vec![
            resource.clone(),
            json!({"id":"root","kind":"Interface","from":c.qualified("root")}),
            json!({"id":"u","kind":"Interface"}),
            json!({"id":"p","kind":"Pool","name":"p"}),
            json!({"id":"f","kind":"Fleet","name":"f"}),
            json!({"id":"agent","kind":"Agent","name":"agent","owner":"f"}),
            json!({"id":"path","kind":"Conduit","name":"path","consumer":"agent","target":"x","open":true,"protocol":"mcp","operations":[]}),
        ];
        let retirement = json!({"id":"retire","attempt":1,"object":"x",
                "state":"in-progress","sender":"u","caller":"u","target":"p",
                "operation":c.qualified("retire.v1"),"contract":{"spec":{"effect":"retire"}}});
        t.state.invocations = vec![retirement];
        let mut a = Allocation {
            evidence: &evidence,
            cursor: 0,
        };
        execute(&mut t, &mut a, &c, 0, &resource).unwrap();
        let ids = json!(["record-0"]);
        let record = t
            .records
            .iter()
            .find(|r| r["type"] == "object-change" && r["data"]["action"] == "retired")
            .unwrap();
        assert_eq!(record["data"]["pendingAction"], ids);
        assert_eq!(t.state.invocations[0]["notices"], ids);
        let raised = t
            .decisions
            .iter()
            .find(|d| d.action == "raise-notice")
            .unwrap();
        assert_eq!(raised.facts, json!({"actions":ids,"resource":"x"}));
    }

    #[test]
    fn retire_hook_lapse_leaves_no_unanswered_action() {
        let (mut t, c, evidence) = fixture(false, None);
        let (_, mut contracts) = crate::explain::tests::fixture();
        let scope = contracts.core_environment.scopes.get_mut("core").unwrap();
        scope.contracts.get_mut("type.v1").unwrap()["spec"]["signIn"] =
            json!({"modelAccount":"/account"});
        scope.contracts.insert(
            "retire-hook.v1".into(),
            json!({"kind":"Operation","metadata":{"name":"retire-hook.v1"},"spec":{}}),
        );
        let ty = scope.contracts["type.v1"].clone();
        let subject = &mut t.state.objects[0];
        subject["type"] = json!(c.qualified("type.v1"));
        subject["config"] = json!({"account":"primary-account"});
        subject["held"] = json!({
            "environment":contracts.core_environment, "scope":"core",
            "indexes":{"core":{"type.v1":ty}}, "contexts":{}
        });
        let subject = subject.clone();
        t.state.invocations[1]["retirement"] =
            json!({"phase":"begin","unregister":false,"parts":[]});
        let mut a = Allocation {
            evidence: &evidence,
            cursor: 0,
        };
        hook(&mut t, &mut a, &c, 1, &subject).unwrap();
        let id = t.state.invocations[2]["id"].as_str().unwrap().to_owned();
        let mut completion_evidence = evidence.clone();
        completion_evidence.ids = (0..20).map(|n| format!("completion-{n}")).collect();

        requests::complete(
            &mut t,
            &completion_evidence,
            &id,
            1,
            requests::advertised_extension(&c),
            &c,
        )
        .unwrap();
        completion_evidence
            .ids
            .retain(|id| !t.state.allocated_ids.contains(id));
        requests::complete(
            &mut t,
            &completion_evidence,
            &id,
            1,
            requests::Completion::Result {
                result: json!({
                    "content":[],"isError":true,"_meta":{"test/outcome":"failed"},
                    "structuredContent":{"diagnostics":[{"ruleId":"LGN-003","level":"error"}]}
                }),
            },
            &c,
        )
        .unwrap();
        let reply = &t.request_replies[0].reply;
        assert_eq!(reply["_meta"]["test/outcome"], "failed");
        assert_cause(reply, "LGN-003", "after the object retired");
        assert!(t.state.pending_actions.is_empty());
        assert_eq!(
            t.state.invocations[1]["retirement"]["parts"][0]["outcome"],
            "failed"
        );
    }

    #[test]
    fn retirement_answers_an_unanswered_sign_in_action_void() {
        let (mut t, c, evidence) = fixture(false, None);
        let time = evidence.time.clone();
        t.state.pending_actions.insert(
            "action-id".into(),
            json!({
                "action":{"id":"action-id","kind":"sign-in","subject":[{"kind":"Agent","name":"test","id":"subject"}],
                    "evidence":[],"expiry":"2026-11-17T12:00:00Z"},
                "dispatched":null,"raisedBy":"call-id"
            }),
        );
        let mut a = Allocation {
            evidence: &evidence,
            cursor: 0,
        };
        let object = t.state.objects[0].clone();
        execute(&mut t, &mut a, &c, 1, &object).unwrap();

        assert_eq!(
            t.state.pending_actions["action-id"]["action"]["answer"],
            json!({"value":"void","actor":"root","invocation":"parent","at":time})
        );
        assert_eq!(t.state.pending_actions["action-id"]["raisedBy"], "call-id");
        let retired = t
            .records
            .iter()
            .position(|r| r["type"] == "object-change" && r["data"]["action"] == "retired")
            .unwrap();
        assert_eq!(
            t.records[retired]["data"]["pendingAction"],
            json!(["action-id"])
        );
        let answered = &t.records[retired + 1];
        assert_eq!(answered["type"], "pending-action-answered");
        assert_eq!(answered["data"]["pendingAction"], json!(["action-id"]));
        assert_eq!(answered["data"]["answer"]["answer"]["value"], "void");
        assert_eq!(answered["data"]["invocation"], "parent");
        assert!(t.decisions.iter().any(|d| d.action == "answer-sign-in-void"
            && d.promises == ["PND-003", "LGN-003", "PND-012"]
            && d.facts == json!({"action":"action-id"})));
    }

    #[test]
    fn cancellation_during_stop_settles_under_ops022_on_later_report() {
        let (mut t, c, _) = fixture(false, None);
        t.state.invocations[1]["retirement"] = json!({"phase":"stop","parts":[]});
        let pending = crate::step(
            &t.state,
            crate::Input::Cancel {
                evidence: explain::tests::evidence(),
                invocation: "parent".into(),
                confirmation: None,
            },
            &c,
        )
        .unwrap();
        assert_eq!(pending.reply["pending"], true);
        assert!(pending.request_replies.is_empty());
        assert!(pending.external_intents.is_empty());
        let again = crate::step(
            &pending.state,
            crate::Input::Cancel {
                evidence: explain::tests::evidence(),
                invocation: "parent".into(),
                confirmation: None,
            },
            &c,
        )
        .unwrap();
        assert!(again.external_intents.is_empty());
        assert_eq!(again.state.invocations, pending.state.invocations);
        let ended = crate::step(
            &pending.state,
            crate::Input::SetupReport {
                evidence: explain::tests::evidence(),
                invocation: "parent".into(),
                report: lifecycle::Report::Stop {
                    extension_rejected: false,
                    outcome: "succeeded".into(),
                },
            },
            &c,
        )
        .unwrap();
        assert_cause(
            &ended.reply,
            "OPS-022",
            "The invocation was cancelled. Required part cancelled ended unknown.",
        );
    }

    #[test]
    fn cancelling_retirement_ends_hook_under_ops027() {
        let (mut t, c, _) = fixture(false, None);
        t.state.invocations[1]["retirement"] = json!({"phase":"hook","parts":[]});
        t.state.invocations.push(json!({
            "id":"hook","state":"in-progress","setup_parent":"parent","attempt":1,
            "sender":"root","caller":"root","target":"subject","operation":c.qualified("retire-hook.v1")
        }));
        let ended = crate::step(
            &t.state,
            crate::Input::Cancel {
                evidence: explain::tests::evidence(),
                invocation: "parent".into(),
                confirmation: None,
            },
            &c,
        )
        .unwrap();
        let hook = &ended.request_replies[0].reply;
        assert_eq!(hook["_meta"]["test/outcome"], "unknown");
        assert_cause(hook, "OPS-027", "The invocation was cancelled");
    }

    #[test]
    fn further_retirement_reuses_unknown_hook_after_successful_stop() {
        let (mut t, c, evidence) = fixture(false, Some("unknown"));
        let mut a = Allocation {
            evidence: &evidence,
            cursor: 0,
        };
        // Complete the first retirement's hook and stop, retaining its unknown hook.
        t.state.invocations[1]["retirement"] =
            json!({"phase":"hook","unregister":false,"parts":[]});
        hook_ended(&mut t, &mut a, &c, 1, "unknown").unwrap();
        assert_only_stop(&t, &c);
        report(
            &mut t,
            &mut a,
            &c,
            1,
            lifecycle::Report::Stop {
                extension_rejected: false,
                outcome: "succeeded".into(),
            },
        )
        .unwrap();
        assert_eq!(t.state.invocations[1]["state"], "unknown");
        assert_eq!(t.state.objects[0]["shutdown"], "unknown");
        t.state.objects[0]["retirement"] = json!("parent");
        let mut next = t.state.invocations[1].clone();
        next["id"] = json!("next-parent");
        next["state"] = json!("in-progress");
        t.state.invocations.push(next);
        t.external_intents.clear();
        let object = t.state.objects[0].clone();
        execute(&mut t, &mut a, &c, 3, &object).unwrap();
        assert_only_stop(&t, &c);
        assert_eq!(t.state.objects[0]["retirement"], "parent");
        assert_eq!(t.state.invocations[2]["attempt"], 1);
        assert_eq!(
            t.state.invocations[3]["retirement"]["parts"][0]["outcome"],
            "unknown"
        );
        report(
            &mut t,
            &mut a,
            &c,
            3,
            lifecycle::Report::Stop {
                extension_rejected: false,
                outcome: "succeeded".into(),
            },
        )
        .unwrap();
        assert_eq!(t.state.invocations[3]["state"], "unknown");
        assert_eq!(t.state.objects[0]["shutdown"], "unknown");
    }

    #[test]
    fn verify_lost_closure() {
        let (mut t, c, evidence) = fixture(true, None);
        t.state.objects.push(json!({"id":"outbound","kind":"Conduit","name":"outbound",
            "consumer":"subject","target":"machine","open":true,"state":"ready","protocol":"mcp","operations":[]}));
        let object = t.state.objects[0].clone();
        execute(
            &mut t,
            &mut Allocation {
                evidence: &evidence,
                cursor: 0,
            },
            &c,
            1,
            &object,
        )
        .unwrap();
        assert_only_stop(&t, &c);
        assert_eq!(t.state.objects[0]["shutdown"], "unknown");
        assert!(access::object_by_id(&t.state, &json!("outbound")).is_none());
        assert!(
            t.records
                .iter()
                .any(|r| r["data"]["target"] == "outbound" && r["data"]["action"] == "closed")
        );
    }

    #[test]
    fn lost_machine_shutdown_stays_unknown_when_stop_fails() {
        let (mut t, c, evidence) = fixture(true, None);
        let mut a = Allocation {
            evidence: &evidence,
            cursor: 0,
        };
        let object = t.state.objects[0].clone();
        execute(&mut t, &mut a, &c, 1, &object).unwrap();
        assert_eq!(t.state.objects[0]["shutdown"], "unknown");
        assert_only_stop(&t, &c);
        report(
            &mut t,
            &mut a,
            &c,
            1,
            lifecycle::Report::Stop {
                extension_rejected: false,
                outcome: "failed".into(),
            },
        )
        .unwrap();
        assert_eq!(t.state.invocations[1]["state"], "failed");
        assert_eq!(t.state.objects[0]["shutdown"], "unknown");
    }

    #[test]
    fn lost_machine_keeps_unfinished_hook_unavailable_but_reuses_successful_hook() {
        for prior_hook in [None, Some("failed"), Some("succeeded")] {
            let (mut t, c, evidence) = fixture(true, prior_hook);
            let mut a = Allocation {
                evidence: &evidence,
                cursor: 0,
            };
            let object = t.state.objects[0].clone();
            execute(&mut t, &mut a, &c, 1, &object).unwrap();
            assert_only_stop(&t, &c);
            assert_eq!(
                t.state.invocations[1]["retirement"]["parts"][0]["outcome"],
                if prior_hook == Some("succeeded") {
                    "succeeded"
                } else {
                    "unavailable"
                }
            );
            report(
                &mut t,
                &mut a,
                &c,
                1,
                lifecycle::Report::Stop {
                    extension_rejected: false,
                    outcome: "succeeded".into(),
                },
            )
            .unwrap();
            if prior_hook == Some("succeeded") {
                assert_eq!(t.state.invocations[1]["state"], "succeeded");
                assert!(t.state.objects.iter().all(|o| o["id"] != "subject"));
            } else {
                assert_eq!(t.state.invocations[1]["state"], "unknown");
                assert_eq!(t.state.objects[0]["state"], "retired");
                assert_eq!(t.state.objects[0]["shutdown"], "unknown");
            }
        }
    }

    #[test]
    fn cancelling_retirement_settles_hook_and_still_requests_stop() {
        let c = Context {
            builtin: None,
            core_package: "test.core".into(),
            meta_prefix: "test/".into(),
            templates: BTreeMap::new(),
            own_launch_receiver: false,
            credential_enforcer: false,
            record_source: "urn:test:retirement".into(),
            core_environment: Environment {
                scopes: BTreeMap::new(),
            },
        };
        let object = json!({"id":"subject","kind":"Agent","name":"test","state":"retired","machine":"machine","resolved_implementations":{"run":{"item":{"command":["test"]}}}});
        let state = State {
            objects: vec![
                object,
                json!({"id":"machine","kind":"Machine","name":"machine","first_start":true,"state":"ready","status":{"hostname":"fixture.example","labels":{"kubernetes.io/hostname":"fixture.example","kubernetes.io/os":"linux","kubernetes.io/arch":"arm64"}}}),
            ],
            invocations: vec![
                json!({"id":"parent","attempt":1,"object":"subject","state":"in-progress","sender":"root","caller":"root","target":"management","operation":c.qualified("retire.v1"),"contract":{"spec":{"effect":"retire"}},"retirement":{"phase":"hook","parts":[]}}),
                json!({"id":"hook","attempt":1,"state":"in-progress","sender":"root","caller":"root","target":"subject","operation":c.qualified("retire-hook.v1"),"contract":{"spec":{"effect":"hook"}},"setup_parent":"parent"}),
            ],
            ..State::default()
        };
        let mut t = Transition {
            state,
            decisions: vec![],
            records: vec![],
            external_intents: vec![],
            reply: Value::Null,
            request_replies: vec![],
            input_required: vec![],
            feed: Default::default(),
            validated_reason: None,
        };
        let evidence = Evidence {
            state_bytes: None,
            time: "2026-11-10T12:00:00Z".into(),
            ids: (0..100).map(|n| format!("record-{n}")).collect(),
            revisions: vec![],
            suffixes: vec![],
        };
        let mut a = Allocation {
            evidence: &evidence,
            cursor: 0,
        };
        crate::instances::running(&mut t.state, &c, "subject");
        cancel(&mut t, &mut a, &c, 0).unwrap();
        assert_eq!(t.state.invocations[1]["state"], "unknown");
        assert_eq!(t.state.invocations[0]["retirement"]["phase"], "stop");
        assert!(
            t.external_intents
                .iter()
                .any(|i| i["operation"] == c.qualified("stop-instance.v1"))
        );
        report(
            &mut t,
            &mut a,
            &c,
            0,
            lifecycle::Report::Stop {
                extension_rejected: false,
                outcome: "succeeded".into(),
            },
        )
        .unwrap();
        assert_eq!(t.state.invocations[0]["state"], "unknown");
    }
}
#[test]
fn verify_cut_lost_stop() {
    let (mut t, c, evidence) = tests::fixture(true, None);
    let mut a = Allocation {
        evidence: &evidence,
        cursor: 0,
    };
    let subject = t.state.objects[0].clone();
    let k = crate::instances::latest(&t.state, &subject["id"])
        .unwrap()
        .key
        .clone();
    crate::instances::observe(
        &mut t,
        &mut a,
        &c,
        &k,
        crate::instances::Observation::Gone {
            evidence: crate::instances::Loss::MachineLost,
        },
    )
    .unwrap();
    execute(&mut t, &mut a, &c, 1, &subject).unwrap();
    assert_eq!(t.state.objects[0]["shutdown"], "unknown");
    assert_eq!(
        t.state.invocations[1]["retirement"]["parts"][0]["outcome"],
        "unavailable"
    );
    assert_eq!(
        t.external_intents.len(),
        1,
        "MCH-012 still requires the stop, got parts {}",
        t.state.invocations[1]["retirement"]["parts"]
    );
    assert_eq!(t.external_intents[0]["inputs"]["instance"], k.instance);
}
