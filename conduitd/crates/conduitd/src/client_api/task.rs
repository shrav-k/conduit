//! IFC-072, IFC-073 and IFC-080. Task IDs and correlations select an
//! invocation. They never establish who is entitled to read or change it.
use super::*;
use conduit_controller::{
    Context, Input, access,
    confirmation::{self, Effect, Requirement, Resolved},
};

const INVALID: &str = "IFC-072: expected a closed task request";
const HIDDEN: &str =
    "IFC-016: Continue from an active client of the initiating Interface. No other Interface can.";
const REQUIRED: &str = "CNF-001: obtain fresh proof to cancel this task";

fn nonempty(value: &Value) -> bool {
    value.as_str().is_some_and(|s| !s.is_empty())
}

pub(super) fn locate<'s>(
    state: &'s State,
    ctx: &Context,
    who: &Principal,
    now: Time,
    matches: impl Fn(&Value) -> bool,
    read: bool,
) -> Result<(usize, &'s Value)> {
    who.recheck(state)?;
    // HTTP admission turns new requests away during OPS-037. An attached
    // wait still checks its grant and receives the committed terminal result.
    let mut candidates = state.invocations.iter().enumerate().filter(|(_, v)| {
        v["caller"] == who.interface() && v["sender"] == who.interface() && matches(v)
    });
    let (index, v) = candidates.next().ok_or(HIDDEN)?;
    if candidates.next().is_some() {
        return Err(HIDDEN.into());
    }
    let grant = access::continuation(state, ctx, who.interface(), v, read)?;
    if !access::unexpired(grant, &timestamp(now)) {
        return Err("ACC-001: original grant expired".into());
    }
    Ok((index, grant))
}

fn result(v: &Value) -> Result<Value> {
    if !matches!(
        v["state"].as_str(),
        Some("succeeded" | "failed" | "unknown")
    ) {
        return Err("REC-007: no committed outcome".into());
    }
    let mut out = json!({"outcome":v["state"]});
    if v["state"] == "succeeded"
        && v["private_exchange"] != true
        && !v["filters"].as_array().is_some_and(|a| !a.is_empty())
    {
        if v["plain"] == true && v["retained"]["content"].is_array() {
            out["content"] = v["retained"]["content"].clone();
        }
        // A plain MCP implementation can also declare structured outputs.
        // IFC-080 treats the two result members independently.
        if v["contract"]["spec"].get("outputSchema").is_some()
            && v["retained"]["outputs"].is_object()
        {
            out["outputs"] = v["retained"]["outputs"].clone();
        }
    }
    Ok(out)
}

pub(super) fn permitted_result(
    state: &State,
    ctx: &Context,
    who: &Principal,
    grant: &Value,
    v: &Value,
    now: Time,
) -> Result<Value> {
    let mut out = result(v)?;
    // ACC-033 (18), IFC-078. The original Agent grant alone cannot
    // establish current visibility of the journal's Fleet.
    if v["operation"] == "example.org/conduit/agent#history.v1" {
        return Ok(json!({"outcome":v["state"]}));
    }
    let Some(operation) = v["operation"]
        .as_str()
        .and_then(|s| s.strip_prefix(&ctx.core_package))
        .and_then(|s| s.strip_prefix('#'))
    else {
        return Ok(out);
    };
    if !out["outputs"].is_object() {
        return Ok(out);
    }
    let mut saved = out
        .as_object_mut()
        .ok_or(HIDDEN)?
        .remove("outputs")
        .ok_or(HIDDEN)?;
    match operation {
        "get-secret.v1" | "set-secret.v1" | "history.v1" => {
            return Ok(json!({"outcome":v["state"]}));
        }
        "list-clients.v1" | "list-confirmers.v1" | "renew-codes.v1" => {
            let m = Management {
                who,
                subject: v["subject"].as_str().ok_or(HIDDEN)?,
                grant: grant["id"].as_str().ok_or(HIDDEN)?,
            };
            m.check(state, operation)?;
            if let Some(map) = saved.as_object_mut() {
                map.retain(|k, _| match operation {
                    "list-clients.v1" => k == "clients",
                    "list-confirmers.v1" => {
                        k == "confirmers"
                            || k == "reviews"
                                && state
                                    .trust
                                    .active()
                                    .is_ok_and(|a| a.root == who.interface())
                    }
                    _ => k == "generation",
                });
            }
            out["outputs"] = saved;
        }
        "inspect.v1" | "list.v1" => {
            if let Some(fields) =
                conduit_controller::records::retained_view(state, ctx, v, &timestamp(now), saved)?
            {
                out["outputs"] = fields;
            }
        }
        "sign-in.v1" => {
            if saved["modelAccount"].is_string() {
                out["outputs"] = json!({"modelAccount":saved["modelAccount"]});
            }
        }
        _ => out["outputs"] = saved,
    }
    Ok(out)
}

pub(super) fn lookup(
    state: &State,
    ctx: &Context,
    who: &Principal,
    input: &Value,
    now: Time,
) -> Result<Value> {
    let bad = "IFC-080: expected a correlation or target and idempotency key";
    let n = input.as_object().ok_or(bad)?.len();
    let by_correlation = n == 1 && nonempty(&input["correlation"]);
    if !(by_correlation
        || n == 2 && nonempty(&input["target"]) && nonempty(&input["idempotencyKey"]))
    {
        return Err(bad.into());
    }
    let (i, grant) = locate(
        state,
        ctx,
        who,
        now,
        |v| {
            if by_correlation {
                v["correlation"] == input["correlation"]
            } else {
                v["target"] == input["target"] && v["key"] == input["idempotencyKey"]
            }
        },
        true,
    )?;
    let v = &state.invocations[i];
    let mut out = json!({"invocation":v["id"],"attempt":v["attempt"],"authority":{
        "interface":v["sender"],"conduit":v["conduit"],"target":v["target"],"operation":v["operation"]}});
    if let Some(id) = v["client_task"].get("id") {
        out["taskId"] = id.clone()
    }
    if v["state"] != "in-progress" {
        out["result"] = permitted_result(state, ctx, who, grant, v, now)?
    }
    Ok(out)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Request {
    task_id: String,
    action: String,
    #[serde(default)]
    takeover: bool,
    request_state: Option<String>,
    #[serde(rename = "response")]
    _response: Option<Value>,
}

impl Request {
    fn parse(input: &Value) -> Result<Self> {
        let req: Self = serde_json::from_value(input.clone()).map_err(|_| INVALID)?;
        if req.task_id.is_empty()
            || !matches!(
                req.action.as_str(),
                "get" | "wait" | "listen" | "detach" | "cancel" | "input"
            )
            || (req.action == "input"
                && (req.request_state.as_deref().is_none_or(str::is_empty)
                    || input.get("response").is_none()))
            || (req.action != "input"
                && (input.get("requestState").is_some() || input.get("response").is_some()))
            || input.get("takeover").is_some() && (req.action != "get" || !req.takeover)
        {
            return Err(INVALID.into());
        }
        Ok(req)
    }
    fn find<'s>(
        &self,
        state: &'s State,
        ctx: &Context,
        who: &Principal,
        now: Time,
    ) -> Result<(usize, &'s Value)> {
        let read = !matches!(self.action.as_str(), "cancel" | "input");
        let result = locate(
            state,
            ctx,
            who,
            now,
            |v| v["client_task"]["id"] == self.task_id,
            read,
        );
        // A pre-handoff refusal rolls back the invocation. The request end
        // still identifies its task and original authority. Disclose only
        // the static repair, under the same current grant as a live task.
        if read
            && matches!(&result, Err(e) if e == HIDDEN)
            && who.interface() == state.trust.active()?.root
            && let Some(record) = state.records.iter().rev().find(|r| {
                r["type"] == "request-ended"
                    && r["data"]["taskId"] == self.task_id
                    && r["data"]["operation"] == format!("{}#purge.v1", ctx.core_package)
                    && r["data"]["reason"] == "unavailable"
            })
        {
            let mut route = record["data"].clone();
            route["sender"] = route["consumer"].clone();
            let rule = route["ruleId"].as_str().unwrap_or_default();
            if let Some(repair) = conduit_controller::cleanup::repair(rule)
                && access::continuation(state, ctx, who.interface(), &route, true)
                    .is_ok_and(|grant| access::unexpired(grant, &timestamp(now)))
            {
                return Err(format!("{rule}: {repair}"));
            }
        }
        result
    }
}

// Internal subject. No operation route accepts an empty route or an
// unversioned operation. These fields never appear on the task wire.
pub(super) fn cancellation(input: Value) -> Result<Operation> {
    if !matches!(Request::parse(&input)?.action.as_str(), "cancel" | "input") {
        return Err(INVALID.into());
    }
    Ok(Operation {
        operation: "task".into(),
        route: String::new(),
        inputs: input,
    })
}
pub(super) fn check_input(
    store: &Store,
    ctx: &Context,
    who: &Principal,
    op: &Operation,
    now: Time,
) -> Result<()> {
    if op.route.is_empty() && op.operation == "task" && op.inputs["action"] == "input" {
        let req = Request::parse(&op.inputs)?;
        let state = store.snapshot()?;
        let (i, _) = req.find(&state, ctx, who, now)?;
        store
            .turns
            .check(&state, who, &state.invocations[i], now, &op.inputs)?;
    }
    Ok(())
}

pub(super) fn resolve(state: &State, request: &Confirmation<'_>, now: Time) -> Result<Resolved> {
    let op = request.operation;
    let req = Request::parse(&op.inputs)?;
    if request.key.is_some() || !matches!(req.action.as_str(), "cancel" | "input") {
        return Err(INVALID.into());
    }
    let (i, grant) = req.find(state, request.context, request.who, now)?;
    let v = &state.invocations[i];
    if v["state"] != "in-progress" {
        return Err("OPS-032: the invocation has already ended".into());
    }
    if v["client_task"]["generation"] != 0 && v["client_task"]["owner"] != request.who.client() {
        return Err("CNF-001: take over before requesting fresh proof".into());
    }
    let input = req.action == "input";
    if input && !requires_signature(v) {
        return Err("CNF-001: this input needs no signature".into());
    }
    let a = state.trust.active()?;
    let effect = if input {
        "Supply input to the running invocation."
    } else {
        "Request cancellation of the running invocation."
    };
    let mut inputs = op.inputs.clone();
    if input {
        inputs["requestState"] = json!(digest(req.request_state.as_deref().ok_or(INVALID)?));
        let reply = &inputs["response"];
        if reply.as_object().is_none_or(|m| m.len() != 1)
            || !matches!(
                reply["action"].as_str(),
                Some("accept" | "decline" | "cancel")
            )
        {
            return Err(INVALID.into());
        }
    }
    let terms = json!({"installation":a.controller,"interface":v["sender"],"client":request.who.client(),
        "caller":v["caller"],"exchange":"task","operation":v["operation"],"inputs":inputs,
        "targets":[{"id":v["target"],"revision":v["revision"]}],
        "conduits":[{"id":grant["id"],"revision":grant["revision"],"terms":grant}],
        "constraints":{"invocation":v["id"],"attempt":v["attempt"],"generation":v["client_task"]["generation"]},
        "parts":[],"effects":[effect],
        "destroysData":false,"requiredKeyClass":"any"});
    Ok(Resolved {
        terms,
        requirement: Requirement::default().with(Effect::Signed)?,
    })
}

pub(super) struct View {
    pub correction: Option<Value>,
    pub stopped: bool,
    pub partial_erasure: bool,
    pub invocation: String,
    pub pending: bool,
    pub body: Value,
    pub login: Option<Value>,
}

fn view(
    state: &State,
    ctx: &Context,
    who: &Principal,
    v: &Value,
    detach: bool,
    now: Time,
) -> Result<View> {
    let pending = v["state"] == "in-progress";
    let mut body = json!({"taskId":v["client_task"]["id"]});
    if !detach {
        if pending {
            body["state"] = json!("pending")
        } else {
            body["state"] = json!("ended");
            let grant = access::continuation(state, ctx, who.interface(), v, true)?;
            body["result"] = permitted_result(state, ctx, who, grant, v, now)?;
        }
    }
    Ok(View {
        correction: None,
        partial_erasure: v["partialEffect"] == true && v.get("erasure").is_some(),
        stopped: v
            .pointer("/cause/0/ruleId")
            .is_some_and(|id| id == "OPS-037"),
        invocation: v["id"].as_str().ok_or(HIDDEN)?.into(),
        pending: pending || detach,
        login: None,
        body,
    })
}

impl Writer<'_> {
    pub(super) fn poll_task(
        &self,
        ctx: &Context,
        who: &Principal,
        input: &Value,
        now: Time,
    ) -> Result<View> {
        let req = Request::parse(input)?;
        if !matches!(req.action.as_str(), "wait" | "listen") || req.takeover {
            return Err(INVALID.into());
        }
        let state = self.store.snapshot()?;
        let (i, _) = req.find(&state, ctx, who, now)?;
        let v = &state.invocations[i];
        let mut result = view(&state, ctx, who, v, false, now)?;
        if result.pending && self.store.turns.prompt(v, now).is_some() {
            result.body["state"] = json!("input");
        }
        Ok(result)
    }

    pub(super) fn task(
        &mut self,
        ctx: &Context,
        who: &Principal,
        input: Value,
        proof: Option<Proof<'_>>,
        now: Time,
        receiver: Option<&mut Vec<Intent>>,
    ) -> Result<View> {
        let req = Request::parse(&input)?;
        let cancel = req.action == "cancel";
        if !cancel && req.action != "input" && proof.is_some() {
            return Err(INVALID.into());
        }
        let snapshot = self.store.snapshot()?;
        let (i, _) = req.find(&snapshot, ctx, who, now)?;
        let v = &snapshot.invocations[i];
        if req.action == "input" {
            if v["state"] != "in-progress" {
                return Err("OPS-032: this task has ended".into());
            }
            drop(snapshot);
            return self.respond(ctx, who, input, proof, now, receiver);
        }
        if v["state"] != "in-progress" || !req.takeover && !cancel {
            let mut result = view(&snapshot, ctx, who, v, req.action == "detach", now)?;
            if req.action == "get" {
                self.store
                    .turns
                    .present(&snapshot, ctx, who, v, now, &mut result)?;
            } else if matches!(req.action.as_str(), "wait" | "listen")
                && self.store.turns.prompt(v, now).is_some()
            {
                result.body["state"] = json!("input");
            }
            drop(snapshot);
            self.update_with_feed(|s, batch| {
                audit::continuation(s, batch, who, i, &req.action, None, now)
            })?;
            return Ok(result);
        }
        drop(snapshot);
        let pending = self.store.confirmations.for_task(&req.task_id);
        let mut result = if req.takeover {
            self.update_with_feed(|state, batch| {
                let (i, _) = req.find(state, ctx, who, now)?;
                let task = &mut state.invocations[i]["client_task"];
                let generation = task["generation"]
                    .as_u64()
                    .and_then(|n| n.checked_add(1))
                    .ok_or(HIDDEN)?;
                task["generation"] = json!(generation);
                task["owner"] = json!(who.client());
                let a = state.trust.active_mut()?;
                for id in &pending {
                    a.unfinished.remove(id);
                }
                a.notices.push(
                    json!({"rule":"IFC-072","interface":who.interface(),"client":who.client(),
                    "taskId":req.task_id,"time":timestamp(now),"generation":generation}),
                );
                audit::continuation(state, batch, who, i, "takeover", None, now)?;
                view(state, ctx, who, &state.invocations[i], false, now)
            })?
        } else {
            let operation = cancellation(input)?;
            let request = Confirmation {
                context: ctx,
                who,
                operation: &operation,
                key: None,
            };
            let issued = self
                .store
                .confirmations
                .proof(&request, proof.as_ref())
                .ok_or(REQUIRED)?;
            let out = receiver.ok_or("IFC-064: cancellation needs the implementation channel")?;
            self.update_with_store(Some(out), |trial, times, store| {
                let state = &mut trial.state;
                let (i, _) = req.find(state, ctx, who, now)?;
                let plan = resolve(state, &request, now)?;
                let proof = issued.at_dispatch(state, who, &plan, now)?;
                let id = state.invocations[i]["id"].clone();
                let attempt = state.invocations[i]["attempt"].clone();
                let stamp = confirmation::spend(state, &plan, proof, &id, &timestamp(now))?;
                state.invocations[i]["client_task"]["cancellation"] = stamp["approvalId"].clone();
                audit::continuation(state, &mut trial.feed, who, i, "cancel", Some(&stamp), now)?;
                let a = state.trust.active_mut()?;
                for id in &pending {
                    a.unfinished.remove(id);
                }
                store.observe_resource_data(state);
                let t = conduit_controller::step_owned(
                    std::mem::take(state),
                    Input::Cancel {
                        evidence: dispatch::evidence(now)?,
                        invocation: id.as_str().ok_or(HIDDEN)?.into(),
                        confirmation: None,
                    },
                    ctx,
                )?;
                dispatch::stage(trial, times, t, now);
                // CON-041: cancellation before handoff can retract this
                // attempt entirely. Return its actual correction, never a
                // restored previous attempt or a lookup error that rolls back
                // the cancellation and its approval.
                if let Some(ended) = trial.request_replies.iter().find(|r| {
                    r.invocation == id
                        && r.attempt == attempt
                        && dispatch::meta(&r.reply, ctx, "reason").is_string()
                }) {
                    return Ok(View {
                        correction: Some(ended.reply.clone()),
                        stopped: false,
                        partial_erasure: false,
                        invocation: ended.invocation.clone(),
                        pending: false,
                        body: Value::Null,
                        login: None,
                    });
                }
                let state = &trial.state;
                let v = state
                    .invocations
                    .iter()
                    .find(|v| v["id"] == id)
                    .ok_or(HIDDEN)?;
                view(state, ctx, who, v, false, now)
            })?
        };
        for id in pending {
            self.store.confirmations.forget(&id);
        }
        let current = self.store.snapshot()?;
        if req.takeover {
            let (i, _) = req.find(&current, ctx, who, now)?;
            self.store.turns.present(
                &current,
                ctx,
                who,
                &current.invocations[i],
                now,
                &mut result,
            )?;
        } else {
            self.store.turns.observe(&current, &[]);
        }
        Ok(result)
    }
}

// The signed operation has already authorized polling. A decline ends
// the wait only. A separate action requiring proof must say so in the
// controller's resolved terms, never in a client-supplied flag.
fn requires_signature(v: &Value) -> bool {
    v["client_task"]["signedInput"] == true
}

impl Writer<'_> {
    fn respond(
        &mut self,
        ctx: &Context,
        who: &Principal,
        input: Value,
        proof: Option<Proof<'_>>,
        now: Time,
        receiver: Option<&mut Vec<Intent>>,
    ) -> Result<View> {
        let req = Request::parse(&input)?;
        let operation = cancellation(input)?;
        let request = Confirmation {
            context: ctx,
            who,
            operation: &operation,
            key: None,
        };
        let current = self.store.snapshot()?;
        let (i, _) = req.find(&current, ctx, who, now)?;
        let v = &current.invocations[i];
        let approved = if requires_signature(v) {
            let issued = self
                .store
                .confirmations
                .proof(&request, proof.as_ref())
                .ok_or("CNF-001: obtain fresh confirmation for this input")?;
            let plan = resolve(&current, &request, now)?;
            let verified = issued.at_dispatch(&current, who, &plan, now)?;
            Some((plan, verified))
        } else {
            if proof.is_some() {
                return Err(INVALID.into());
            }
            None
        };
        let responses = self
            .store
            .turns
            .consume(&current, ctx, who, v, now, &operation.inputs)?;
        let invocation = v["id"].as_str().ok_or(HIDDEN)?.to_owned();
        let attempt = v["attempt"].as_u64().ok_or(HIDDEN)?;
        let identity = dispatch::identity(&current, who)?;
        let out = receiver.ok_or("IFC-064: input needs the implementation channel")?;
        drop(current);
        let pending = self.store.confirmations.for_task(&req.task_id);
        let (result, offers) = self.update_with_store(Some(out), |trial, times, store| {
            let state = &mut trial.state;
            let (i, _) = req.find(state, ctx, who, now)?;
            let id = json!(invocation);
            let approval = if let Some((plan, verified)) = approved {
                let facts = confirmation::spend(state, &plan, verified, &id, &timestamp(now))?;
                state.invocations[i]["client_task"]["inputApproval"] = facts["approvalId"].clone();
                Some(facts)
            } else {
                None
            };
            audit::continuation(
                state,
                &mut trial.feed,
                who,
                i,
                "input",
                approval.as_ref(),
                now,
            )?;
            store.observe_resource_data(state);
            let mut t = conduit_controller::step_owned(
                std::mem::take(state),
                Input::Respond {
                    evidence: dispatch::evidence(now)?,
                    invocation: invocation.clone(),
                    attempt,
                    identity,
                    responses,
                    meta: Value::Null,
                },
                ctx,
            )?;
            if t.reply.get("error").is_some() {
                return Err(INVALID.into());
            }
            let a = t.state.trust.active_mut()?;
            for id in &pending {
                a.unfinished.remove(id);
            }
            a.notices.push(
                json!({"rule":"IFC-073","client":who.client(),"interface":who.interface(),
                "invocation":invocation,"attempt":attempt,"time":timestamp(now)}),
            );
            let offers = std::mem::take(&mut t.input_required);
            dispatch::stage(trial, times, t, now);
            let state = &trial.state;
            let v = state
                .invocations
                .iter()
                .find(|v| v["id"] == id)
                .ok_or(HIDDEN)?;
            Ok((view(state, ctx, who, v, false, now)?, offers))
        })?;
        self.store.turns.finish(&invocation);
        let state = self.store.snapshot()?;
        self.store.turns.observe(&state, &offers);
        for id in pending {
            self.store.confirmations.forget(&id);
        }
        Ok(result)
    }
}

#[test]
fn plain_tasks_preserve_declared_outputs_alongside_content_until_expiry() {
    let mut invocation = json!({
        "state":"succeeded", "plain":true, "operation":"example.org/sample#turn.v1",
        "contract":{"spec":{"outputSchema":{"type":"object"}}},
        "retained":{"content":[{"type":"text","text":"done"}],"outputs":{"text":"done"}}
    });
    let result_with_both = result(&invocation).unwrap();
    for key in ["content", "outputs"] {
        assert_eq!(result_with_both[key], invocation["retained"][key]);
    }
    invocation["filters"] = json!([{"requirement":"example.org/sample#scope"}]);
    assert_eq!(result(&invocation).unwrap(), json!({"outcome":"succeeded"}));
    invocation["filters"] = json!([]);
    invocation.as_object_mut().unwrap().remove("retained");
    assert_eq!(result(&invocation).unwrap(), json!({"outcome":"succeeded"}));
}
