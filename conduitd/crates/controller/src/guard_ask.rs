//! LGN-006: one controller-owned ask per login, shared by its waiting requests.
use crate::{
    Allocation, Context, Evidence, Result, State, Transition, access, decision, guard, inventory,
    limits, login_resource, registration, requests, schemas,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// DL2: stored only while the ask is in progress; the invocation owns its caller and cause.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ask {
    pub invocation: String,
    pub started_at: String,
    waiters: Vec<Waiter>,
    #[serde(default)]
    pub levers_changed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    end_cause: Option<String>,
}

/// LGN-006's fixed period after an ask ends without a report.
/// Kept separately so guard_asks contains only asks still in progress.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NoReport {
    invocation: Option<String>,
    cause: String,
    ended_at: String,
}

impl NoReport {
    fn until(&self) -> Option<String> {
        let (ended, _) = limits::instant(&self.ended_at)?;
        let until = ended
            .checked_add_signed(chrono::Duration::seconds(60))?
            .with_timezone(&chrono::Utc);
        let fraction = self
            .ended_at
            .split_once('.')
            .and_then(|(_, suffix)| suffix.split(|ch: char| !ch.is_ascii_digit()).next())
            .unwrap_or_default();
        let fraction = if fraction.is_empty() {
            String::new()
        } else {
            format!(".{fraction}")
        };
        Some(format!("{}{fraction}Z", until.format("%Y-%m-%dT%H:%M:%S")))
    }

    pub(crate) fn status(&self, visible: bool) -> Value {
        json!({"invocation":if visible { self.invocation.as_deref() } else { None },
            "cause":self.cause,"until":self.until()})
    }
}

pub(crate) fn no_report<'a>(state: &'a State, login: &str, time: &str) -> Option<&'a NoReport> {
    state.guard_no_reports.get(login).filter(|period| {
        period
            .until()
            .as_deref()
            .and_then(limits::instant)
            .zip(limits::instant(time))
            .is_some_and(|(until, now)| now < until)
    })
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Waiter {
    invocation: String,
    attempt: u64,
}

/// Return true when this prepared request waits or is held, before dispatch.
pub(crate) fn wait(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    route: &Value,
) -> Result<bool> {
    let v = t.state.invocations[i].clone();
    if v["contract"]["spec"]["startsModelWork"] != true || v["held_target"]["kind"] != "Agent" {
        return Ok(false);
    }
    let Some(login) = login_resource::resource(&t.state, &v["held_target"]).cloned() else {
        requests::spending_hold(t, a, c, i, "the Agent has no checked login")?;
        return Ok(true);
    };
    let ty = inventory::object_type(&login, c)?;
    let Some(place) = ty["spec"]["guard"]["levers"].as_str() else {
        requests::spending_hold(t, a, c, i, "the login Type has no usage guard")?;
        return Ok(true);
    };
    let login_id = login["id"].as_str().ok_or("login has no ID")?;
    let verdict = guard::decision(
        &t.state,
        login_id,
        Some(&v["held_target"]),
        &a.evidence.time,
        c,
    );
    let (retry, reset) = (verdict.retry, verdict.reset);
    if verdict.crossed
        && !retry
        && let Some(check) = verdict.failure
    {
        requests::spending_hold(t, a, c, i, &check)?;
        return Ok(true);
    }
    if no_report(&t.state, login_id, &a.evidence.time).is_some()
        || (!retry
            && !t.state.guard_asks.contains_key(login_id)
            && guard::current(&t.state, login_id, &a.evidence.time).is_some())
    {
        t.state.invocations[i]["guard_tool"] = route["tool"].clone();
        if defer_to_selection(t, i, login_id) {
            return Ok(true);
        }
        let dispatch = decide_report(t, a, c, i, login_id, None)?;
        if dispatch && v["plain"] == true {
            t.state.invocations[i]
                .as_object_mut()
                .unwrap()
                .remove("guard_tool");
        }
        return Ok(!dispatch);
    }
    t.state.invocations[i]
        .as_object_mut()
        .unwrap()
        .remove("discovery");
    t.state.guard_no_reports.remove(login_id);
    let ask = if let Some(ask) = t.state.guard_asks.get(login_id) {
        ask.invocation.clone()
    } else {
        let target = registration::publication_object(&login, c)?;
        let op = c.qualified("guard-hook.v1");
        let (_, _, contract) = schemas::operation(&target, &op, &c.core_package)?;
        let implementation = target["resolved_implementations"][&op].clone();
        let item = &implementation["item"];
        let plain = item["plain"] == true && !requests::keyed_hook(item, &op);
        let id = a.next(&mut t.state)?;
        let mut arguments = json!({
            "levers":login["config"].pointer(place),
            "limits":limits::status(&t.state, &login, &a.evidence.time, c),
            "previous":guard::newest(&t.state, login_id)
        });
        if let Some(rows) = guard::margin_input(&t.state, login_id, &arguments["levers"]) {
            arguments["roleMargins"] = rows;
            if let Some(event) = reset {
                arguments["crossing"] = event;
            }
        }
        // This is neither a request nor a part. In particular no sender, serving,
        // Conduit, key or inherited filter can grant this invocation authority.
        let mut ask = json!({"id":id,"hook":true,"caller":v["caller"],"causedBy":v["id"],
            "target":login["id"],"operation":op,"arguments":arguments,"filters":[],
            "state":"in-progress","plain":plain,"contract":contract,"held_target":target,
            "implementation":implementation,"needs_result":false,"attempt":1,
            "config":login["config"],"revision":login["revision"]});
        if ask["arguments"].get("roleMargins").is_some() {
            ask["guard_sequence"] = json!(guard::issue(
                &mut t.state,
                login_id,
                ask["id"].as_str().unwrap(),
                &a.evidence.time
            ));
        }
        if !plain {
            ask["discovery"] = json!("pending");
        }
        t.state.invocations.push(ask.clone());
        if plain {
            requests::record_hook_dispatch(t, a, c, &ask)?;
            // A login's Type states signIn, so IFC-045 permits URL elicitation.
            t.external_intents
                .push(requests::dispatch_intent(&ask, true, c));
        } else {
            t.external_intents.push(requests::discovery_intent(&ask, c));
        }
        t.state.guard_asks.insert(
            login_id.into(),
            Ask {
                invocation: id.clone(),
                started_at: a.evidence.time.clone(),
                waiters: vec![],
                levers_changed: false,
                end_cause: None,
            },
        );
        t.decisions.push(decision(
            "start-guard-ask",
            &["LGN-006", "LGN-010"],
            &["DL2", "DL10"],
            json!({"login":login_id,"invocation":id,"causedBy":v["id"]}),
            vec![],
        ));
        id
    };
    t.state
        .guard_asks
        .get_mut(login_id)
        .unwrap()
        .waiters
        .push(Waiter {
            invocation: v["id"].as_str().ok_or("waiting request has no ID")?.into(),
            attempt: v["attempt"]
                .as_u64()
                .ok_or("waiting request has no attempt")?,
        });
    t.decisions.push(decision(
        "guard-wait",
        &["LGN-006"],
        &[],
        json!({"invocation":v["id"],"ask":ask,"login":login_id}),
        vec![],
    ));
    t.state.invocations[i]["guard_wait"] = json!(ask);
    t.state.invocations[i]["guard_tool"] = route["tool"].clone();
    t.reply = json!({"pending":true,"invocation":v["id"],"attempt":v["attempt"],"hook":ask});
    Ok(true)
}

// Keep the ask's order on the one candidate awaiting discovery or delivery. Other
// waiters, including new arrivals, cannot compete by answering first.
fn defer_to_selection(t: &mut Transition, i: usize, login: &str) -> bool {
    let Some(kept) = t.state.guard_reports.get(login) else {
        return false;
    };
    let v = &t.state.invocations[i];
    let waiter = json!({"invocation":v["id"],"attempt":v["attempt"]});
    let Some(head) =
        t.state.invocations.iter_mut().find(|v| {
            v["state"] == "in-progress" && v["guard_selection"]["report"] == kept.invocation
        })
    else {
        return false;
    };
    head["guard_selection"]["waiters"]
        .as_array_mut()
        .unwrap()
        .push(waiter);
    let v = &mut t.state.invocations[i];
    v["guard_wait"] = json!(kept.invocation);
    // These calls are also waiting on discovery for OPS-037. Only the
    // candidate has a discovery intent. guard_wait fences completions here.
    v["discovery"] = json!("pending");
    t.reply = json!({"pending":true,"invocation":v["id"],"attempt":v["attempt"]});
    true
}

// IMP-013 has no paid exception in this build. The package owns the
// percentages. The controller checks the verdict and the reported paid state.
//
// These are LGN-006 checks on any guarded login's kept report, outside the
// included-first rule (owner, 2026-12-16), which `guard::judge` decides alone
// for the measured profile. They can only add holds. On a measured login the
// report and reset checks repeat `included::decide`. The running-warning rule
// is the separate one-running-turn-after-warning rule for a login.
fn spending_failure(
    state: &State,
    login: &str,
    report: &Value,
    time: &str,
) -> Option<&'static str> {
    if report["allow"] != true {
        return None;
    }
    if report["reason"] == "cannot-tell" {
        return Some("the guard could not confirm included usage");
    }
    let paid = &report["paidUsage"];
    if paid["inUse"] == true {
        return Some("paid usage is in use");
    }
    if limits::reset_since_ask(state, login, time) {
        return Some("a usage window observed by the guard has reset");
    }
    for reset in [&paid["resetsAt"], &report["window"]["resetsAt"]] {
        if !reset.is_null()
            && reset
                .as_str()
                .and_then(limits::instant)
                .zip(limits::instant(time))
                .is_none_or(|(reset, now)| reset <= now)
        {
            return Some("the reported reset time has passed or cannot be checked");
        }
    }
    // Until account attestation is available, overlapping logins cannot
    // be proved independent. Count work already dispatched, never waiters.
    let warning = report["reason"] == "warning" && report["singleUse"] == true;
    if state.invocations.iter().any(|v| {
        v["state"] == "in-progress"
            && v["contract"]["spec"]["startsModelWork"] == true
            && v.get("guard_wait").is_none()
            && v["discovery"] != "pending"
            && v["guard_invocation"].is_string()
            && (warning || v["guard_warning"]["properties"]["guard"]["report"]["singleUse"] == true)
    }) {
        return Some("a usage warning requires the running turn to finish first");
    }
    None
}

const LOGIN_MISMATCH: &str = "The usage guard checked a different login Resource from the Agent's declared login Conduit (LGN-013). The turn was not dispatched. Check the binding and request a fresh guard check.";

pub(crate) fn hold_after_discovery(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
) -> Result<bool> {
    let v = t.state.invocations[i].clone();
    if v["hook"] == true
        || v["contract"]["spec"]["startsModelWork"] != true
        || v["held_target"]["kind"] != "Agent"
    {
        return Ok(false);
    }
    let mut route = requests::recorded_route(&v);
    route["tool"] = v["guard_tool"].clone();
    route["dispatched"] = json!(false);
    if requests::hold_before_dispatch(
        t,
        a,
        c,
        &v["held_target"],
        &v["contract"],
        &mut route,
        v["login_request_record"]
            .as_str()
            .ok_or("guarded discovery lacks an access record")?,
    )? {
        requests::end_waiting(t, i)?;
        return Ok(true);
    }
    // Assigned calls recheck the live grant, client and worker in debit.
    let assigned = v.get("assignmentRevision").is_some();
    if !assigned && let Some(condition) = dispatch_condition(&t.state, &v, c) {
        requests::reject_waiting(
            t,
            a,
            c,
            i,
            &format!(
                "{condition} The call was not dispatched, started no model work and is not queued. Send a fresh request to retry."
            ),
        )?;
        return Ok(true);
    }
    let login = login_resource::id(&v["held_target"])
        .and_then(Value::as_str)
        .ok_or("guarded discovery lacks a login")?;
    if let Some(selection) = v.get("guard_selection")
        && selection["login"] != login
    {
        requests::reject_waiting(t, a, c, i, LOGIN_MISMATCH)?;
        return Ok(true);
    }
    let time = &a.evidence.time;
    let verdict = guard::decision(
        &t.state,
        login,
        Some(&t.state.invocations[i]["held_target"]),
        time,
        c,
    );
    if verdict.crossed
        && let Some(check) = &verdict.failure
    {
        requests::spending_hold(t, a, c, i, check)?;
        return Ok(true);
    }
    let permitted = guard::current(&t.state, login, time)
        .filter(|_| v["guard_invocation"] == t.state.guard_reports[login].invocation);
    if permitted.is_some()
        && let Some(check) = verdict.failure
    {
        requests::spending_hold(t, a, c, i, &check)?;
        return Ok(true);
    }
    if assigned && permitted.is_none() {
        // The common assignment check reports LGN-006 for a lost selection.
        return Ok(false);
    }
    let reason = match permitted {
        Some(report) => spending_failure(&t.state, login, report, time),
        None => Some("the guard permission ended during discovery"),
    };
    if let Some(check) = reason {
        requests::spending_hold(t, a, c, i, check)?;
        return Ok(true);
    }
    t.state.invocations[i]
        .as_object_mut()
        .unwrap()
        .remove("guard_tool");
    Ok(false)
}

/// LGN-006: decide only here, after the other holds and dispatch conditions.
/// `spent` belongs to this ask's settlement, never to a later arriving call.
fn decide_report(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    login: &str,
    spent: Option<&Value>,
) -> Result<bool> {
    let time = &a.evidence.time;
    let verdict = guard::decision(
        &t.state,
        login,
        Some(&t.state.invocations[i]["held_target"]),
        time,
        c,
    );
    if verdict.crossed
        && let Some(check) = &verdict.failure
    {
        requests::spending_hold(t, a, c, i, check)?;
        return Ok(false);
    }
    // The period decides first, even if a newer report was kept meanwhile.
    let period = no_report(&t.state, login, time)
        .filter(|_| spent.is_none())
        .cloned();
    let report = if period.is_none() && spent.is_none() {
        guard::current(&t.state, login, time).cloned()
    } else {
        None
    };
    if let Some(report) = &report {
        if let Some(check) = verdict.failure {
            requests::spending_hold(t, a, c, i, &check)?;
            return Ok(false);
        }
        if report["allow"] == true {
            if let Some(check) = spending_failure(&t.state, login, report, time) {
                requests::spending_hold(t, a, c, i, check)?;
                return Ok(false);
            }
            t.state.invocations[i]["guard_invocation"] =
                json!(t.state.guard_reports[login].invocation);
            if report["reason"] == "warning" {
                let v = &t.state.invocations[i];
                let login_object =
                    access::object_by_id(&t.state, &json!(login)).ok_or("warned login absent")?;
                let status = guard::status(&t.state, login_object, &v["caller"], time, c)
                    .ok_or("warned login has no guard status")?;
                let form = hold_form(
                    &t.state,
                    c,
                    login_object,
                    &v["caller"],
                    Some(report),
                    &status["invocation"],
                    HoldCause::Dispatched,
                )?;
                let text = crate::explain::guard_warning(
                    v["guard_tool"].as_str().ok_or("warned call has no tool")?,
                    &form,
                );
                t.state.invocations[i]["guard_warning"] = json!({
                    "level":"warning","ruleId":"LGN-006","message":{"text":text},
                    "properties":{"guard":form}
                });
            }
            let measured = guard::profile(
                &access::object_by_id(&t.state, &json!(login)).unwrap()["config"]["guard"],
            );
            let v = &mut t.state.invocations[i];
            if report["singleUse"] == true
                && (v.get("assignmentRevision").is_some() || v["plain"] != true || measured)
            {
                let kept = &t.state.guard_reports[login];
                v["guard_selection"] = json!({
                    "login": login, "report": kept.invocation, "keptAt": kept.kept_at, "waiters": []
                });
            }
            return Ok(true);
        }
    } else if period.is_none() && spent.is_none() {
        requests::spending_hold(t, a, c, i, "there is no current guard permission")?;
        return Ok(false);
    }
    let v = t.state.invocations[i].clone();
    let login_object = access::object_by_id(&t.state, &json!(login)).ok_or("held login absent")?;
    let status = guard::status(&t.state, login_object, &v["caller"], time, c)
        .ok_or("held login has no guard status")?;
    let ask = spent
        .as_ref()
        .and_then(|v| v["guard_selection"].get("report"))
        .cloned()
        .or_else(|| period.as_ref().map(|p| json!(p.invocation)))
        .unwrap_or_else(|| status["invocation"].clone());
    let cause = if let Some(period) = period.as_ref() {
        HoldCause::NoReport { period }
    } else if let Some(allowed) = spent {
        HoldCause::AfterCall {
            allowed,
            ended_at: allowed["guard_selection"]["keptAt"]
                .as_str()
                .unwrap_or_else(|| &t.state.guard_reports[login].kept_at),
        }
    } else {
        HoldCause::Report {
            valid_until: &status["validUntil"],
        }
    };
    let form = hold_form(
        &t.state,
        c,
        login_object,
        &v["caller"],
        report.as_ref(),
        &ask,
        cause,
    )?;
    let message = crate::explain::guard_hold(
        v["guard_tool"].as_str().ok_or("held call has no tool")?,
        &form,
    );
    requests::reject_guard(t, a, c, i, &message, form)?;
    t.decisions.push(decision(
        "hold-login-guard",
        &["LGN-006", "LGN-010", "OPS-023", "IFC-025"],
        &[],
        json!({"object":login,"invocation":v["id"]}),
        vec![],
    ));
    Ok(false)
}

pub(crate) enum HoldCause<'a> {
    Dispatched,
    NoReport {
        period: &'a NoReport,
    },
    Report {
        valid_until: &'a Value,
    },
    AfterCall {
        allowed: &'a Value,
        ended_at: &'a str,
    },
}

/// LGN-010 / LGN-006: one form for a held call or a dispatched warning.
pub(crate) fn hold_form(
    state: &State,
    c: &Context,
    login: &Value,
    caller: &Value,
    report: Option<&Value>,
    ask: &Value,
    cause: HoldCause<'_>,
) -> Result<Value> {
    let levers = guard::control(login, c)?.ok_or("guard control absent")?;
    let mut form = json!({"login":inventory::object(login),"dispatched":false,"report":report,
        "reportInvocation":if access::may_inspect(state,caller,login,c).unwrap_or(false) {ask.clone()} else {Value::Null},
        "noReport":null,"singleUse":null,"lifts":null,"retryAt":null,
        "levers":levers});
    match cause {
        HoldCause::Dispatched => form["dispatched"] = json!(true),
        HoldCause::NoReport { period } => {
            form["report"] = Value::Null;
            form["noReport"] = json!(period.cause);
            form["lifts"] = json!("at-time");
            form["retryAt"] = json!(period.until());
        }
        HoldCause::Report { valid_until } => {
            form["lifts"] = form["report"]["lifts"].clone();
            if form["lifts"] != "lever-change" {
                form["retryAt"] = valid_until.clone();
            }
        }
        HoldCause::AfterCall { allowed, ended_at } => {
            form["report"] = Value::Null;
            form["lifts"] = json!("after-call");
            form["retryAt"] = json!(
                NoReport {
                    invocation: None,
                    cause: String::new(),
                    ended_at: ended_at.into()
                }
                .until()
            );
            if access::object_by_id(state, &allowed["target"])
                .is_some_and(|agent| access::may_inspect(state, caller, agent, c).unwrap_or(false))
            {
                form["singleUse"] = allowed["id"].clone();
            }
        }
    }
    Ok(form)
}

/// Called after completion has kept the report. Synthetic entries used by order
/// 317 are not in guard_asks and have no effect on waiting requests.
pub(crate) fn settle(t: &mut Transition, evidence: &Evidence, c: &Context) -> Result<()> {
    // complete_call has its own allocator. Continue after its consumed prefix.
    let cursor = evidence
        .ids
        .iter()
        .take_while(|id| t.state.allocated_ids.contains(*id))
        .count();
    let mut a = Allocation { evidence, cursor };
    settle_ended(t, &mut a, c, false)
}

/// REC-007 settles only after its child endings and dispatch suppression are done,
/// with that transition's allocator. A selected dispatch still fails closed.
pub(crate) fn settle_record_fault(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
) -> Result<()> {
    settle_ended(t, a, c, true)
}

fn settle_ended(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    record_fault: bool,
) -> Result<()> {
    let ended: Vec<_> = t
        .state
        .guard_asks
        .iter()
        .filter(|(_, ask)| {
            !t.state
                .invocations
                .iter()
                .any(|v| v["id"] == ask.invocation && v["state"] == "in-progress")
        })
        .map(|(login, _)| login.clone())
        .collect();
    let reply = t.reply.clone();
    for login in ended {
        let ask = t.state.guard_asks.remove(&login).unwrap();
        let kept = guard::kept_by(&t.state, &login, &ask.invocation);
        if record_fault || !kept {
            let invocation = t
                .state
                .invocations
                .iter()
                .find(|v| v["id"] == ask.invocation);
            let cause = ask.end_cause.as_deref().unwrap_or_else(|| {
                if invocation.is_none_or(|v| v["discovery"] == "pending") {
                    "not-dispatched"
                } else if invocation.is_some_and(|v| v["state"] == "failed") {
                    "failed"
                } else {
                    "unknown"
                }
            });
            t.state.guard_no_reports.insert(
                login.clone(),
                NoReport {
                    invocation: (cause != "not-dispatched").then(|| ask.invocation.clone()),
                    cause: cause.into(),
                    ended_at: a.evidence.time.clone(),
                },
            );
        }
        release_waiters(
            t,
            a,
            c,
            &login,
            &ask.invocation,
            ask.waiters,
            if record_fault {
                Release::Fault
            } else if kept && ask.levers_changed {
                Release::Refresh
            } else {
                Release::Ready(None)
            },
        )?;
    }
    t.reply = reply;
    Ok(())
}

enum Release<'a> {
    Fault,
    Refresh,
    Ready(Option<&'a Value>),
}

// Discovery cannot spend a report. Only a committed dispatch settles the
// remaining waiters after-call. A failed check passes the use down the list.
pub(crate) fn discovered(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    v: &Value,
    fault: bool,
) -> Result<()> {
    let Some(selection) = v.get("guard_selection") else {
        return Ok(());
    };
    let login = selection["login"].as_str().ok_or("missing guard login")?;
    let report = selection["report"].as_str().ok_or("missing guard report")?;
    // A charge transfers the selection to delivery. It is still provisional.
    if let Some(call) = t
        .state
        .invocations
        .iter_mut()
        .find(|call| call["id"] == v["id"] && call["attempt"] == v["attempt"])
    {
        if call["singleUse"]["report"] == report {
            return Ok(());
        }
        call.as_object_mut().unwrap().remove("guard_selection");
    }
    let release = if fault {
        Release::Fault
    } else if v.get("debit").is_some() {
        // A role refusal of the selected worker suppresses its dependent holds.
        Release::Fault
    } else if !guard::kept_by(&t.state, login, report)
        || guard::current(&t.state, login, &a.evidence.time).is_none()
    {
        Release::Refresh
    } else {
        Release::Ready(None)
    };
    let waiters = serde_json::from_value(selection["waiters"].clone())
        .map_err(|_| "invalid guard waiters")?;
    let reply = t.reply.clone();
    release_waiters(t, a, c, login, report, waiters, release)?;
    t.reply = reply;
    Ok(())
}

/// Only the owner of the dispatch reservation can release an after-call hold.
/// Use the original report even if a later ask has already replaced it.
pub(crate) fn confirm_sent(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
) -> Result<()> {
    let v = t.state.invocations[i].clone();
    let Some(selection) = v.get("guard_selection") else {
        return Ok(());
    };
    let login = selection["login"].as_str().ok_or("missing guard login")?;
    let report = selection["report"].as_str().ok_or("missing guard report")?;
    let waiters = serde_json::from_value(selection["waiters"].clone())
        .map_err(|_| "invalid guard waiters")?;
    t.state.invocations[i]
        .as_object_mut()
        .unwrap()
        .remove("guard_selection");
    release_waiters(t, a, c, login, report, waiters, Release::Ready(Some(&v)))
}

fn release_waiters(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    login: &str,
    report: &str,
    waiters: Vec<Waiter>,
    release: Release<'_>,
) -> Result<()> {
    let mut spent = match release {
        Release::Ready(allowed) => allowed.cloned(),
        _ => None,
    };
    for waiter in waiters {
        let Some(i) = t.state.invocations.iter().position(|v| {
            v["id"] == waiter.invocation
                && v["attempt"] == waiter.attempt
                && v["state"] == "in-progress"
                && v["guard_wait"] == report
        }) else {
            continue;
        };
        if matches!(release, Release::Fault) {
            // REC-007 precedes all holds: no guard record can be kept here.
            // The original access decision stands, without a second one.
            requests::record_fault_unavailable(t, a, c, i, requests::UnsentDispatch::DecisionKept)?;
            continue;
        }
        // The ask (or a single-use selection) and the waiting Agent hold
        // independent identities. Never consult another login's evidence.
        if login_resource::id(&t.state.invocations[i]["held_target"]).and_then(Value::as_str)
            != Some(login)
        {
            requests::reject_waiting(t, a, c, i, LOGIN_MISMATCH)?;
            continue;
        }
        if let Some(allowed) = &spent {
            if guard::kept_by(&t.state, login, report)
                && let Some(check) = guard::margin_failure(
                    &t.state,
                    login,
                    &t.state.invocations[i]["held_target"],
                    &a.evidence.time,
                    c,
                )
            {
                requests::spending_hold(t, a, c, i, &check)?;
            } else {
                decide_report(t, a, c, i, login, Some(allowed))?;
            }
            continue;
        }
        if requests::refuse_revoked_client(t, a, c, i)? {
            continue;
        }
        let v = t.state.invocations[i].clone();
        let mut route = json!({"target":v["target"],"caller":v["caller"],"consumer":v["sender"],
                "conduit":v["conduit"],"operation":v["operation"],"serving":v["serving"],
                "invocation":v["id"],"attempt":v["attempt"],"idempotencyKey":v["key"],
                "tool":v["guard_tool"],"dispatched":false});
        if requests::hold_before_dispatch(
            t,
            a,
            c,
            &v["held_target"],
            &v["contract"],
            &mut route,
            v["login_request_record"]
                .as_str()
                .ok_or("waiting request has no access record")?,
        )? {
            requests::end_waiting(t, i)?;
            continue;
        }
        if matches!(release, Release::Refresh) {
            if !wait(t, a, c, i, &route)? {
                requests::dispatch_waiting(t, a, c, i)?;
            }
            continue;
        }
        if defer_to_selection(t, i, login) {
            continue;
        }
        if let Some(condition) = dispatch_condition(&t.state, &v, c) {
            let message = format!(
                "{condition} The call was not dispatched, started no model work and is not queued; a call sent again is decided afresh."
            );
            requests::reject_waiting(t, a, c, i, &message)?;
            continue;
        }
        if decide_report(t, a, c, i, login, None)? {
            let single = guard::current(&t.state, login, &a.evidence.time)
                .is_some_and(|r| r["singleUse"] == true);
            requests::dispatch_waiting(t, a, c, i)?;
            if single
                && v["plain"] == true
                && v.get("assignmentRevision").is_none()
                && !t
                    .state
                    .invocations
                    .iter()
                    .any(|call| call["id"] == v["id"] && call.get("guard_selection").is_some())
            {
                spent = Some(v);
            }
        }
    }
    Ok(())
}

/// Read the original IDs, never reselect a tool by name. Each chain link must
/// still list that link's operation. This checks dispatch, making no access decision.
fn dispatch_condition(state: &State, waiting: &Value, c: &Context) -> Option<String> {
    let during = "while the call waited for its login's guard report";
    let mut cursor = waiting;
    let mut seen = BTreeSet::new();
    loop {
        if !seen.insert(cursor["id"].clone().to_string()) {
            return Some(format!(
                "The invocation chain was cyclic and could not be checked {during}."
            ));
        }
        if cursor["hook"] != true {
            let Some(path) = access::object_by_id(state, &cursor["conduit"]) else {
                if let Some(stone) = state
                    .tombstones
                    .values()
                    .find(|stone| stone["object"]["id"] == cursor["conduit"])
                {
                    let object = &stone["object"];
                    let label = if access::may_inspect(state, &waiting["caller"], object, c)
                        .unwrap_or(false)
                    {
                        login_resource::label(object)
                    } else {
                        "A Conduit in the dispatch chain".into()
                    };
                    return Some(format!("{label} was closed {during}."));
                }
                return Some(format!(
                    "A Conduit in the dispatch chain could not be found {during}."
                ));
            };
            let label = if access::may_inspect(state, &waiting["caller"], path, c).unwrap_or(false)
            {
                login_resource::label(path)
            } else {
                "A Conduit in the dispatch chain".into()
            };
            if path["kind"] != "Conduit" || !path["open"].is_boolean() || !path["state"].is_string()
            {
                return Some(format!(
                    "{label}'s open state could not be checked {during}."
                ));
            }
            if cursor
                .get("grant_revision")
                .is_some_and(|revision| *revision != path["revision"])
            {
                return Some(format!("{label} changed revision {during}."));
            }
            if !access::open(path) {
                return Some(format!("{label} was closed {during}."));
            }
            let Some(operations) = path["operations"]
                .as_array()
                .filter(|ops| ops.iter().all(Value::is_string))
            else {
                return Some(format!(
                    "{label}'s operations could not be checked {during}."
                ));
            };
            if !operations.contains(&cursor["operation"]) {
                return Some(format!("{label} no longer listed the operation {during}."));
            }
            let Some(consumer) = access::object_by_id(state, &path["consumer"]) else {
                return Some(format!("{label}'s consumer could not be checked {during}."));
            };
            if !consumer["state"].is_string() {
                return Some(format!(
                    "{label}'s consumer's state could not be checked {during}."
                ));
            }
            if consumer["state"] == "retired" {
                return Some(format!("{label} had a retired consumer {during}."));
            }
        }
        let serving = cursor.get("serving").filter(|id| !id.is_null())?;
        let Some(parent) = state.invocations.iter().find(|v| v["id"] == *serving) else {
            return Some(format!(
                "The invocation served could not be found {during}."
            ));
        };
        if parent["state"] != "in-progress" || parent.get("guard_wait").is_some() {
            let label = if access::object_by_id(state, &parent["target"]).is_some_and(|target| {
                access::may_inspect(state, &waiting["caller"], target, c).unwrap_or(false)
            }) {
                format!("Invocation {}", parent["id"].as_str().unwrap_or_default())
            } else {
                "The invocation served".into()
            };
            let cause = if !parent["state"].is_string() {
                "had a state that could not be checked"
            } else if parent["state"] != "in-progress" {
                "was no longer in progress"
            } else {
                "was still waiting and had not been dispatched"
            };
            return Some(format!("{label} {cause} {during}."));
        }
        cursor = parent;
    }
}

/// Recovery has already ended every waiter; settle the asks without dispatching.
pub(crate) fn recovered(t: &mut Transition, a: &mut Allocation<'_>, c: &Context) -> Result<()> {
    guard::invalidate_permissions(&mut t.state, &a.evidence.time, c);
    for ask in t.state.guard_asks.values_mut() {
        ask.end_cause = Some("unknown".into());
    }
    settle_ended(t, a, c, false)
}

pub(crate) fn deadline(
    t: &mut Transition,
    evidence: &Evidence,
    invocation: &str,
    attempt: u64,
    c: &Context,
) -> Result<()> {
    let login = t
        .state
        .guard_asks
        .iter()
        .find(|(_, ask)| ask.invocation == invocation)
        .map(|(login, _)| login.clone());
    let index = t.state.invocations.iter().position(|v| {
        v["id"] == invocation && v["attempt"] == attempt && v["state"] == "in-progress"
    });
    let ended = login.is_some() && index.is_some();
    if let (Some(login), Some(i)) = (login, index) {
        t.state.guard_asks.get_mut(&login).unwrap().end_cause = Some("deadline".into());
        let mut a = Allocation {
            evidence,
            cursor: 0,
        };
        t.external_intents
            .push(json!({"kind":"cancel","invocation":invocation,"attempt":attempt}));
        let elapsed = limits::instant(&evidence.time)
            .zip(limits::instant(&t.state.guard_asks[&login].started_at))
            .map(|((end, _), (start, _))| {
                format!(
                    " ({} seconds after it started)",
                    (end - start).num_milliseconds() as f64 / 1000.0
                )
            })
            .unwrap_or_default();
        let cause = crate::explain::outcome_diagnostic(
            &t.state.invocations[i],
            "unknown",
            "LGN-006",
            &format!(
                "The login's guard ask gave no report before its DL21 deadline{elapsed} and ended unknown."
            ),
        )?;
        requests::finish(
            t,
            &mut a,
            c,
            i,
            "unknown",
            json!({}),
            json!([]),
            Some(vec![cause]),
        )?;
        settle_ended(t, &mut a, c, false)?;
    }
    t.reply = json!({"askEnded":ended});
    t.decisions.push(decision(
        "guard-ask-deadline",
        &["LGN-006"],
        &["DL21"],
        json!({"invocation":invocation,"attempt":attempt,"ended":ended}),
        vec![],
    ));
    Ok(())
}
