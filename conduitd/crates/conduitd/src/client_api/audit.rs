//! Public client events join the controller record sequence in the writer
//! transaction that made the decision. Never serialize a request or proof.
use super::*;
use conduit_controller::{Context, Evidence, records};

pub(super) fn event(
    s: &mut State,
    batch: &mut Batch,
    now: Time,
    kind: &str,
    data: Value,
) -> Result<()> {
    event_with(s, batch, now, kind, data, &mut Draws::Live)
}

fn event_with(
    s: &mut State,
    batch: &mut Batch,
    now: Time,
    kind: &str,
    data: Value,
    draws: &mut Draws,
) -> Result<()> {
    let evidence = Evidence {
        time: timestamp(now),
        ids: vec![draws.id()?],
        revisions: vec![],
        suffixes: vec![],
        state_bytes: None,
    };
    records::client_event(s, batch, &evidence, kind, data, draws.program_check())
        .map_err(|_| "REC-007: could not record client event".into())
}

/// Notices are also used by trust review. Project only public fields, including
/// the actual answering client separately from the original requester.
pub(super) fn notices(s: &mut State, batch: &mut Batch, start: usize) -> Result<()> {
    notices_with(s, batch, start, &mut Draws::Live, Utc::now)
}

pub(super) fn notices_with(
    s: &mut State,
    batch: &mut Batch,
    start: usize,
    draws: &mut Draws,
    fallback: impl Fn() -> Time,
) -> Result<()> {
    let Ok(a) = s.trust.active() else {
        return Ok(());
    };
    let end = a.notices.len();
    for i in start..end {
        let n = &s.trust.active()?.notices[i];
        let rule = n["rule"].as_str();
        let kind = match rule {
            Some("CNF-017") if n.get("phase").is_some() => "confirmation",
            Some("CNF-002" | "CNF-007" | "CNF-008") => "console",
            Some("CLT-010") => "client-join",
            Some("PND-017") if n["outcome"] == "succeeded" || n["actionRead"] == true => {
                "evidence-read"
            }
            Some("REC-008" | "IFC-079") if n["decision"] == "allow" => {
                if rule == Some("REC-008") {
                    "export"
                } else {
                    "inbox-read"
                }
            }
            // Dispatch, task requests, and denials have their own records.
            _ => continue,
        };
        let mut data = json!({"ruleId":rule,"outcome":"succeeded","conduit":n["grant"]});
        for key in [
            "interface",
            "client",
            "subject",
            "requester",
            "target",
            "operation",
            "approvalId",
            "decision",
            "phase",
            "revision",
            "exchange",
            "action",
            "transaction",
            "class",
            "keyId",
            "step",
            "generation",
            "channel",
            "delivery",
        ] {
            if let Some(v) = n.get(key) {
                data[key] = v.clone();
            }
        }
        if let Some(id) = n.get("pendingAction") {
            data["pendingAction"] = json!([id]);
        }
        if kind == "evidence-read" && n["outcome"] == "refused" {
            data.as_object_mut().unwrap().remove("outcome");
            data["reason"] = json!("refused");
        }
        if kind == "client-join" || kind == "console" {
            data["admittedClient"] = data["client"].take();
            data["identityStatus"] = json!("not-established");
        }
        if let Some(facts) = n["approvalRecord"].as_object() {
            data.as_object_mut().unwrap().extend(facts.clone());
            // The answer was made by the signing client on its own Interface.
            data["interface"] = n["interface"].clone();
        }
        let now = n["time"]
            .as_str()
            .and_then(|v| v.parse().ok())
            .unwrap_or_else(&fallback);
        event_with(s, batch, now, kind, data, draws)?;
    }
    Ok(())
}

pub(super) fn identity(
    state: &mut State,
    batch: &mut Batch,
    who: &Principal,
    v: &Value,
    now: Time,
    repeat: bool,
    draws: &mut Draws,
) -> Result<()> {
    let mut data = json!({"interface":who.interface(),"client":who.client(),"conduit":v["conduit"],
        "operation":v["operation"],"subject":v["subject"],"target":v["target"],"invocation":v["id"],
        "attempt":v["attempt"],"idempotencyKey":v["key"],"decision":"allow","dispatched":!repeat,
        "requester":v["client"]["id"],"approvalMode":"one-click"});
    conduit_controller::confirmation::attach_record(&mut data, v);
    let mut access = data.clone();
    access["permitted"] = json!(true);
    event_with(state, batch, now, "access-decision", access, draws)?;
    if !repeat {
        event_with(
            state,
            batch,
            now,
            "invocation-dispatched",
            data.clone(),
            draws,
        )?;
        if let Some(change) = state
            .trust
            .active()?
            .notices
            .last()
            .filter(|n| n["invocation"] == v["id"])
        {
            let mut effect = data.clone();
            for key in [
                "idBound",
                "removed",
                "clients",
                "revoked",
                "generation",
                "enrollment",
            ] {
                if let Some(value) = change.get(key) {
                    effect[key] = value.clone();
                }
            }
            event_with(state, batch, now, "object-change", effect, draws)?;
        }
        data["outcome"] = v["state"].clone();
        if let Some(client) = v.pointer("/retained/outputs/client") {
            data["outputs"] = json!({"client":client});
        }
        event_with(state, batch, now, "invocation-ended", data.clone(), draws)?;
    }
    data["outcome"] = v["state"].clone();
    event_with(state, batch, now, "request-ended", data, draws)
}

pub(super) fn continuation(
    s: &mut State,
    batch: &mut Batch,
    who: &Principal,
    index: usize,
    action: &str,
    approval: Option<&Value>,
    now: Time,
) -> Result<()> {
    let v = &s.invocations[index];
    let mut data = json!({"interface":who.interface(),"client":who.client(),"action":action,
        "conduit":v["conduit"],"target":v["target"],"operation":v["operation"],
        "invocation":v["id"],"attempt":v["attempt"],"outcome":"succeeded","decision":"allow"});
    if let Some(facts) = approval.and_then(Value::as_object) {
        data.as_object_mut().unwrap().extend(facts.clone());
    }
    // The approval names the signer. The task keeps its originator.
    data["requester"] = v["client"].get("id").unwrap_or(&v["client"]).clone();
    event(s, batch, now, "task-continuation", data)
}

pub(super) struct Denial<'a> {
    pub actor: Option<&'a Principal>,
    pub path: &'a str,
    pub route: Option<&'a str>,
    pub reason: &'a str,
    pub rule: &'a Value,
    pub key: Option<&'a str>,
}
impl Denial<'_> {
    pub fn record(
        &self,
        state: &mut State,
        batch: &mut Batch,
        ctx: &Context,
        now: Time,
    ) -> Result<()> {
        let mut data =
            json!({"decision":"deny","reason":self.reason,"ruleId":self.rule,"dispatched":false});
        if self.reason == "refused" {
            data["refusalTier"] = json!(1);
        }
        if let Some(who) = self.actor {
            data["interface"] = json!(who.interface());
            data["client"] = json!(who.client());
            data["idempotencyKey"] = json!(self.key);
            if let Some(name) = self.path.strip_prefix("/operations/") {
                if let Some(grant) = state.objects.iter().find(|o| {
                    o["kind"] == "Conduit"
                        && o["open"] == true
                        && o["consumer"].get("id").unwrap_or(&o["consumer"]) == who.interface()
                        && o["local_name"].as_str() == self.route
                }) {
                    data["conduit"] = grant["id"].clone();
                    data["target"] = grant["target"]
                        .get("id")
                        .unwrap_or(&grant["target"])
                        .clone();
                    if ctx.core_environment.scopes["core"]
                        .contracts
                        .contains_key(name)
                    {
                        data["operation"] = json!(format!("{}#{name}", ctx.core_package));
                    }
                }
            } else if let Some(exchange) = self.path.strip_prefix("/client/")
                && matches!(
                    exchange,
                    "challenge"
                        | "answer"
                        | "inbox"
                        | "task"
                        | "lookup"
                        | "export"
                        | "secret-read"
                        | "secret-write"
                        | "evidence"
                        | "stream"
                        | "history"
                )
            {
                data["exchange"] = json!(exchange);
            }
        } else {
            data["identityStatus"] = json!("not-established");
        }
        event(state, batch, now, "access-decision", data.clone())?;
        event(state, batch, now, "request-ended", data)
    }
}
