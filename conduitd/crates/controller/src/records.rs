//! Record reads, retention and explicit repair. No I/O or automatic effects.
use crate::{
    Allocation, Context, Result, State, Transition, access, decision, packages, pending,
    registration, requests,
};
use serde_json::{Value, json};

/// REC-001. Client-only transitions have no implementation request. Give
/// their closed public facts the same allocation and order as all other events.
pub fn client_event(
    state: &mut State,
    batch: &mut crate::feed::Batch,
    evidence: &crate::Evidence,
    event: &str,
    mut data: Value,
    program_check: &str,
) -> Result<()> {
    let a = state.trust.active()?;
    let source = a.record_source.clone();
    if let Some(id) = data["client"].as_str() {
        let client = a
            .clients
            .get(id)
            .ok_or("REC-007: unknown client in audit record")?;
        data["client"] = json!({"id":id,"name":client.name});
        crate::confirmation::local_peer(&mut data, program_check);
    }
    if let Some(interface) = data.get("interface").cloned() {
        data["caller"] = interface.clone();
        data["consumer"] = interface;
    }
    data.as_object_mut()
        .ok_or("REC-007: expected client record fields")?
        .retain(|_, v| !v.is_null());
    Allocation {
        evidence,
        cursor: 0,
    }
    .record_from(state, batch, &source, event, data)?;
    Ok(())
}

pub(crate) fn handles(op: &str, c: &Context) -> bool {
    [
        "store-size.v1",
        "inspect.v1",
        "list.v1",
        "purge.v1",
        "admit-client.v1",
        "remove-client.v1",
        "replace.v1",
        "register.v1",
        "answer.v1",
    ]
    .iter()
    .any(|n| op == c.qualified(n))
}

fn template<'a>(s: &'a State, args: &Value) -> Option<&'a Value> {
    s.objects.iter().find(|o| {
        o.get("spec").is_some()
            && o["kind"] == args["template"]["kind"]
            && o["name"] == args["template"]["metadata"]["name"]
    })
}

use crate::explain::Rejection as PreflightRejection;

pub(crate) fn preflight(
    s: &State,
    route: &Value,
    c: &Context,
    a: &Allocation<'_>,
    values: &mut Vec<Value>,
) -> Result<Option<PreflightRejection>> {
    if let Some(rejection) = crate::clients::preflight(s, route, c) {
        return Ok(Some(rejection));
    }
    let args = &route["arguments"];
    // The Resource form must never reach record removal. Resolve only the
    // authorized immutable ID, after the repeat decision (OPS-029, LIF-035).
    if route["operation"] == c.qualified("purge.v1")
        && let Some(id) = args.get("resourceId")
    {
        let Some(resource) = access::object_by_id(s, id) else {
            return Ok(Some(PreflightRejection::new("invalid", "OPS-029")));
        };
        let (reason, rule, why) =
            if resource["kind"] != "Resource" || resource.get("spec").is_some() {
                ("invalid", "LIF-035", "The ID must name a Resource object.")
            } else if resource["state"] != "retired" {
                (
                    "conflict",
                    "LIF-035",
                    "Retire the Resource before erasing its data.",
                )
            } else if resource["revision"] != args["revision"] {
                return Ok(Some(PreflightRejection::new("conflict", "REV-002")));
            } else if resource["shutdown"] != "confirmed" {
                (
                    "conflict",
                    "LIF-035",
                    "Confirm Resource shutdown before erasing its data.",
                )
            } else if !matches!(s.trust, crate::authority::Trust::Active(_)) {
                (
                    "unavailable",
                    "CNF-010",
                    crate::explain::cause("unavailable", "CNF-010")?,
                )
            } else {
                (
                    "unavailable",
                    "LIF-035",
                    "The provider cannot yet confirm Resource erasure. No data was erased.",
                )
            };
        let mut rejection = PreflightRejection::new(reason, rule);
        rejection.diagnostics = Some(json!([{"ruleId":rule,"level":"error",
            "message":{"text":format!("purge.v1 reports {reason} under {rule}: {why}")}}]));
        return Ok(Some(rejection));
    }
    if route["operation"] == c.qualified("answer.v1") {
        let time = &a.evidence.time;
        let id = args["action"].as_str().ok_or("answer action has no ID")?;
        let action = pending::action_named(s, id, Some(time), c)
            .ok_or("answer action absent after access")?;
        let tool = route["tool"].as_str().ok_or("answer route has no tool")?;
        let (reason, rule, text) = if !pending::accepts_answer(&action["kind"], &args["answer"]) {
            (
                "invalid",
                "PND-009",
                if action["kind"] == "notice" {
                    format!(
                        "{tool} reports invalid under PND-009: answer.v1 answers a notice only acknowledged."
                    )
                } else if action["kind"] == "admission" {
                    format!(
                        "{tool} reports invalid under PND-009. Use admit-machine.v1 or refuse-machine.v1 with signed confirmation for an admission."
                    )
                } else if action["kind"] == "sign-in" {
                    format!(
                        "{tool} reports invalid under PND-009: answer.v1 does not answer a sign-in action; sign-in.v1 answers it signed-in once the expected account is verified, and retirement answers it void."
                    )
                } else {
                    format!(
                        "{tool} reports invalid under PND-009: answer.v1 answers a setup action only dismissed; a further set-up.v1 answers it retried, and retire.v1 answers it retired."
                    )
                },
            )
        } else if let Some(value) = action["answer"]["value"].as_str() {
            (
                "conflict",
                "PND-003",
                format!(
                    "{tool} reports conflict under PND-003: action {id} is already answered {value}; an answered or expired action takes no further answer."
                ),
            )
        } else {
            return Ok(None);
        };
        let mut rejection = PreflightRejection::new(reason, rule);
        rejection.diagnostics =
            Some(json!([{"ruleId":rule,"level":"error","message":{"text":text}}]));
        return Ok(Some(rejection));
    }
    if route["operation"] == c.qualified("inspect.v1") {
        // OPS-033: the input takes one selector. Refuse both before resolving the Instance
        // or comparing expectedId, so an Instance selector never skips LIF-048 (OPS-023).
        if args.get("object").is_some() && args.get("instance").is_some() {
            let tool = route["tool"].as_str().ok_or("inspect route has no tool")?;
            let text = format!(
                "{tool} reports invalid under OPS-033: inspect.v1 takes either object or instance, not both, so no Instance was resolved and no ID was compared. Name the object alone, with expectedId to check its ID, or give the Instance ID or current label alone."
            );
            let mut rejection = PreflightRejection::new("invalid", "OPS-033");
            rejection.diagnostics =
                Some(json!([{"ruleId":"OPS-033","level":"error","message":{"text":text}}]));
            return Ok(Some(rejection));
        }
        if let Some(selector) = args.get("instance") {
            return Ok(crate::instances::inspect(s, &route["caller"], selector, c)?
                .err()
                .map(|reason| {
                    let mut rejection = PreflightRejection::new("invalid", "INST-012");
                    rejection.diagnostics = Some(json!([reason.diagnostic(selector)]));
                    rejection
                }));
        }
        let o = access::object(s, &args["object"])
            .ok_or("inspection object absent after validation")?;
        if args.get("expectedId").is_some_and(|id| *id != o["id"]) {
            return Ok(Some(PreflightRejection::new("conflict", "LIF-048")));
        }
    }
    if route["operation"] == c.qualified("replace.v1") {
        let Some(o) = template(s, args) else {
            return Ok(Some(PreflightRejection::new("invalid", "OPS-029")));
        };
        // Validate the new project before comparing revisions (OPS-023).
        let trial = replacement(s, args, c, a)?;
        let accepted = trial.reply["accepted"] == true;
        let unchanged = accepted
            && template(&trial.state, args).is_some_and(|new| {
                ["spec", "metadata", "packages"]
                    .into_iter()
                    .all(|field| new[field] == o[field])
            });
        if !unchanged && (accepted || trial.reply["reason"] == "conflict") {
            let installed = packages::catalog_entries(s, s.preinstalled_snapshots.clone());
            let conflicts = crate::client_ids::submission_diagnostics(
                s,
                &installed,
                args.get("manifest"),
                args["contracts"].as_array().into_iter().flatten(),
            );
            if !conflicts.is_empty() {
                let mut diagnostics = trial.reply["diagnostics"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                diagnostics.extend(conflicts);
                let mut rejection = PreflightRejection::new("conflict", "LGN-012");
                rejection.diagnostics = Some(json!(diagnostics));
                return Ok(Some(rejection));
            }
        }
        if !accepted {
            return Ok(Some(PreflightRejection::new("invalid", "SUB-009")));
        }
        if o["revision"] != args["revision"] {
            return Ok(Some(PreflightRejection::new("conflict", "REV-002")));
        }
    }
    if route["operation"] == c.qualified("register.v1") {
        let mut trial = Transition {
            state: s.clone(),
            decisions: vec![],
            records: vec![],
            external_intents: vec![],
            reply: Value::Null,
            request_replies: vec![],
            input_required: vec![],
            feed: Default::default(),
            validated_reason: None,
        };
        if let Some(mut rejection) = register_project(&mut trial, args, c, a, route)? {
            // Keep the chosen reason class and rule even when the diagnostics sort differently.
            rejection.diagnostics = Some(trial.reply["diagnostics"].clone());
            return Ok(Some(rejection));
        }
        // Only a materialized Resource sets a value. Resolve aliases, template
        // inputs, defaults and placement in the same trial used for dispatch.
        for o in trial.state.objects.iter().filter(|o| {
            o["kind"] == "Resource"
                && o.get("spec").is_none()
                && o["type"] == c.qualified("value.v1")
                && !s
                    .allocated_ids
                    .contains(o["id"].as_str().unwrap_or_default())
        }) {
            values.push(crate::confirmation::value_part(s, &trial.state, o)?);
        }
    }
    Ok(None)
}

fn replacement(s: &State, args: &Value, c: &Context, a: &Allocation<'_>) -> Result<Transition> {
    let old = template(s, args).ok_or("replacement template absent")?;
    let mut state = s.clone();
    state.objects.retain(|o| o["id"] != old["id"]);
    let mut docs = args["contracts"].as_array().cloned().unwrap_or_default();
    if docs.iter().any(|d| !packages::contract(d)) {
        return Err("replacement contracts were not validated by inputSchema".into());
    }
    docs.push(args["template"].clone());
    let builtin = c
        .builtin
        .clone()
        .ok_or("built-in project missing at boundary")?;
    let mut trial = Transition {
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
    let evidence = crate::Evidence {
        state_bytes: None,
        time: a.evidence.time.clone(),
        ids: a.evidence.ids[a.cursor..].to_vec(),
        revisions: a.evidence.revisions.clone(),
        suffixes: a.evidence.suffixes.clone(),
    };
    let request = crate::Request {
        sender: String::new(),
        caller: String::new(),
        conduit: String::new(),
        target: String::new(),
        operation: c.qualified("replace.v1"),
    };
    registration::prepare(
        &mut trial,
        packages::catalog_entries(s, s.preinstalled_snapshots.clone()),
        builtin,
        packages::Project {
            manifest: args.get("manifest").cloned(),
            documents: docs,
            directory: None,
        },
        &evidence,
        &request,
        c,
    )?;
    Ok(trial)
}

fn register_project(
    t: &mut Transition,
    args: &Value,
    c: &Context,
    a: &Allocation<'_>,
    route: &Value,
) -> Result<Option<PreflightRejection>> {
    let evidence = crate::Evidence {
        state_bytes: None,
        time: a.evidence.time.clone(),
        ids: a.evidence.ids[a.cursor..].to_vec(),
        revisions: a.evidence.revisions.clone(),
        suffixes: a.evidence.suffixes.clone(),
    };
    let request = crate::Request {
        sender: route["consumer"].as_str().unwrap_or("").into(),
        caller: route["caller"].as_str().unwrap_or("").into(),
        conduit: route["conduit"].as_str().unwrap_or("").into(),
        target: route["target"].as_str().unwrap_or("").into(),
        operation: c.qualified("register.v1"),
    };
    registration::prepare(
        t,
        packages::catalog_entries(&t.state, t.state.preinstalled_snapshots.clone()),
        c.builtin
            .clone()
            .ok_or("built-in project missing at boundary")?,
        packages::Project {
            manifest: args.get("manifest").cloned(),
            documents: args["documents"].as_array().cloned().unwrap_or_default(),
            directory: None,
        },
        &evidence,
        &request,
        c,
    )
}

/// Name references in resolved inputs by ID, never by the reusable spelling of a name.
fn names(value: &Value, id: &Value) -> bool {
    match value {
        Value::Object(m) => m.get("id") == Some(id) || m.values().any(|v| names(v, id)),
        Value::Array(a) => a.iter().any(|v| names(v, id)),
        _ => false,
    }
}
fn invocation_names(v: &Value, id: &Value) -> bool {
    v["target"] == *id
        || v["object"] == *id
        || names(&v["arguments"], id)
        || v["input_objects"]
            .as_array()
            .is_some_and(|ids| ids.contains(id))
}
pub(crate) fn record_names(r: &Value, id: &Value) -> bool {
    r["subject"] == *id
        || [
            "target",
            "object",
            "caller",
            "consumer",
            "conduit",
            "fleet",
            "loginResource",
        ]
        .iter()
        .any(|f| r["data"][f] == *id)
        || names(&r["data"]["inputs"], id)
        || r["type"] == "pending-action-answered"
            && r["data"]["answer"]["subject"]
                .as_array()
                .is_some_and(|subjects| subjects.iter().any(|subject| subject["id"] == *id))
}

/// IFC-079 is a closed projection. Never copy evidence, codes or a producer's
/// entire review into the public part of an inbox entry.
fn inbox_review(action: &Value) -> Value {
    let held = action.get("review").unwrap_or(action);
    let mut review = json!({});
    if let Some(question) = held
        .get("question")
        .or_else(|| held.get("message"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        review["question"] = json!(question);
    }
    match action["kind"].as_str() {
        Some("elicitation") if action["mode"] == "form" && held["requestedSchema"].is_object() => {
            review["requestedSchema"] = held["requestedSchema"].clone()
        }
        Some("elicitation")
            if action["mode"] == "url"
                && action["protected"] != true
                && held["url"]
                    .as_str()
                    .is_some_and(|s| url::Url::parse(s).is_ok()) =>
        {
            review["url"] = held["url"].clone()
        }
        Some("creation" | "proposal") => {
            for key in ["proposedTerms", "effectiveDifference"] {
                if held[key].is_object() {
                    review[key] = held[key].clone()
                }
            }
        }
        _ => (),
    }
    review
}

/// IFC-079. Use the same publication, operation and restrictions as an
/// attempted answer. No invocation is created by a read.
pub fn inbox(
    state: &State,
    ctx: &Context,
    identity: &access::Identity,
    at: &str,
    selected: Option<&str>,
) -> Result<Value> {
    let hidden = "PND-009: no current answering right for this action";
    let holder = access::established(state, identity).map_err(|_| hidden)?;
    if holder["kind"] != "Interface" {
        return Err(hidden.into());
    }
    let publication = access::PublicationView::new(state, ctx);
    let mut ids = vec![];
    for action in pending::held_actions(state, ctx) {
        let Some(id) = action["id"].as_str() else {
            continue;
        };
        if selected.is_some_and(|wanted| wanted != id)
            || action.get("answer").is_some()
            || !pending::is_raised_at(&action, at)
            || pending::action_named(state, id, Some(at), ctx)
                .is_none_or(|a| a.get("answer").is_some())
        {
            continue;
        }
        if action["kind"] == "creation" {
            if let Some(detail) = crate::proposals::inbox(state, ctx, holder, &action, at) {
                if selected.is_some() {
                    return Ok(detail);
                }
                ids.push(id.to_owned());
            }
            continue;
        }
        let Some(view) = pending::raised_view(&action, holder, state, at, ctx)? else {
            continue;
        };
        let answers = if crate::admission::machine_action(&action) {
            pending::machine_routes(&action, holder, state, at, ctx)?
        } else {
            let (op, allowed, args) = match action["kind"].as_str() {
                Some("setup" | "notice") => {
                    let choice = if action["kind"] == "setup" {
                        "dismissed"
                    } else {
                        "acknowledged"
                    };
                    (
                        "answer.v1",
                        json!([choice]),
                        json!({"action":id,"answer":choice}),
                    )
                }
                Some("sign-in") => {
                    let subject = &action["subject"][0];
                    (
                        "sign-in.v1",
                        json!([]),
                        json!({"object":{"kind":subject["kind"],"name":subject["name"]}}),
                    )
                }
                _ => continue,
            };
            let mut answers = vec![];
            for grant in state.objects.iter().filter(|o| {
                access::open(o)
                    && access::id(&o["consumer"]) == &holder["id"]
                    && access::unexpired(o, at)
            }) {
                let Some(local) = grant["local_name"].as_str() else {
                    continue;
                };
                let query = access::AccessRequest {
                    identity: identity.clone(),
                    tool: format!("{local}.{op}"),
                    arguments: args.clone(),
                    serving: None,
                    readable: true,
                    authority_readable: true,
                    client_capabilities: None,
                    sign_in_login: None,
                    sign_in_return: None,
                };
                let decision = access::evaluate(state, &publication, &query, ctx, false)?;
                if decision.reason.is_none()
                    && decision.route["conduit"] == grant["id"]
                    && decision.route["operation"] == ctx.qualified(op)
                {
                    answers.push(json!({"operation":op,"route":local,"allowedAnswers":allowed}));
                }
            }
            answers
        };
        if answers.is_empty() {
            continue;
        }
        if selected.is_some() {
            let phase = view
                .get("answerState")
                .cloned()
                .unwrap_or_else(|| json!("pending"));
            let review = inbox_review(&view);
            return Ok(
                json!({"id":id,"kind":view["kind"],"expiry":view["expiry"],"state":phase,
                "answers":answers,"review":review}),
            );
        }
        ids.push(id.to_owned());
    }
    if selected.is_some() {
        return Err(hidden.into());
    }
    Ok(json!({"actions":ids}))
}

/// Never let a general record projection substitute for a private read.
fn public_record(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            let machine_action = fields
                .get("kind")
                .is_some_and(|v| v == "admission" || v == "notice")
                && fields
                    .get("subject")
                    .is_some_and(|s| s[0]["kind"] == "Machine")
                && fields.contains_key("evidence");
            fields.retain(|k, _| {
                !matches!(
                    k.as_str(),
                    "evidence"
                        | "question"
                        | "prompt"
                        | "requestedSchema"
                        | "invitation"
                        | "invitationCode"
                        | "deviceCode"
                        | "fingerprint"
                        | "proof"
                        | "signature"
                        | "requestState"
                        | "requestToken"
                        | "responses"
                        | "elicitationResponse"
                        | "questionResponse"
                )
            });
            if matches!(
                fields.get("kind").and_then(Value::as_str),
                Some("question" | "elicitation")
            ) {
                fields.remove("value");
                fields.remove("response");
                fields.remove("answer");
            }
            if machine_action {
                fields.insert("evidence".into(), json!([]));
            }
            for v in fields.values_mut() {
                public_record(v);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(public_record),
        _ => (),
    }
}

fn projected_record(r: &Value, root: bool, visible: &std::collections::BTreeSet<String>) -> Value {
    let mut record = r.clone();
    public_record(&mut record);
    if !root {
        if record["subject"]
            .as_str()
            .is_some_and(|id| !visible.contains(id))
        {
            record.as_object_mut().unwrap().remove("subject");
        }
        if let Some(data) = record["data"].as_object_mut() {
            data.retain(|k, v| match k.as_str() {
                "consumer" | "target" | "object" | "caller" | "conduit" | "fleet"
                | "loginResource" => v.as_str().is_some_and(|id| visible.contains(id)),
                "reason" | "outcome" | "ruleId" | "time" | "operation" | "invocation"
                | "refusalTier" => true,
                _ => false,
            });
        }
    }
    record
}

pub(crate) fn visible_objects(
    state: &State,
    ctx: &Context,
    actor: &Value,
    at: &str,
) -> Result<std::collections::BTreeSet<String>> {
    let mut visible = std::collections::BTreeSet::new();
    for object in &state.objects {
        if let Some(id) = object["id"].as_str()
            && access::may_inspect_at(state, actor, object, ctx, at)?
        {
            visible.insert(id.to_owned());
        }
    }
    Ok(visible)
}

/// OPS-009. Restrict the saved result to the current view. No new objects,
/// records, or answers may enter the historical result.
pub fn retained_view(
    state: &State,
    ctx: &Context,
    v: &Value,
    at: &str,
    mut out: Value,
) -> Result<Option<Value>> {
    let actor = &v["caller"];
    let root = *actor == state.trust.active()?.root;
    if v["operation"] == ctx.qualified(crate::proposals::APPROVE)
        && v["arguments"]["action"] == "review"
    {
        let Some(entry) = out["proposalId"]
            .as_str()
            .and_then(|id| state.pending_actions.get(id))
        else {
            return Ok(None);
        };
        let Some(holder) = pending::own_interface(state, actor, &v["sender"]) else {
            return Ok(None);
        };
        if crate::proposals::inbox(state, ctx, holder, &entry["action"], at).is_none() {
            return Ok(None);
        }
    }
    let pending = pending::own_interface(state, actor, &v["sender"]);
    let visible = visible_objects(state, ctx, actor, at)?;
    let actions = if let Some(holder) = pending {
        pending::status_views(holder, state, at, ctx)?
    } else {
        vec![]
    };
    if v["operation"] == ctx.qualified("list.v1") {
        if let Some(items) = out["objects"].as_array_mut() {
            items.retain(|o| o["id"].as_str().is_some_and(|id| visible.contains(id)));
        }
        if let Some(packages) = out["packages"].as_array_mut()
            && !access::may_inspect_packages(state, actor, ctx)?
        {
            packages.clear();
        }
        if let Some(tombstones) = out["tombstones"].as_array_mut() {
            tombstones.retain(|stone| {
                state.tombstones.values().any(|s| s == stone)
                    && crate::inventory::visible(state, actor, stone, ctx)
            });
        }
    } else if v["operation"] == ctx.qualified("inspect.v1") {
        let Some(o) = access::object_by_id(state, &out["id"]) else {
            return Ok(None);
        };
        if !access::may_inspect_at(state, actor, o, ctx, at)? {
            return Ok(None);
        }
        if o["type"] == ctx.qualified("value.v1") {
            // Never replay the private setting or the input that supplied it.
            out.as_object_mut().unwrap().remove("declared");
        }
        if o["kind"] == "Interface"
            && !root
            && *actor != o["id"]
            && let Some(status) = out["status"].as_object_mut()
        {
            for field in ["clients", "confirmers", "steward"] {
                status.remove(field);
            }
        }
        if let Some(rows) = out["records"].as_array_mut() {
            rows.retain(|r| state.records.iter().any(|held| held["id"] == r["id"]));
            for row in rows {
                *row = projected_record(row, root, &visible);
            }
        }
    }
    for pointer in ["/pending", "/status/pending"] {
        if let Some(items) = out.pointer_mut(pointer).and_then(Value::as_array_mut) {
            items.retain(|item| actions.contains(item));
        }
    }
    public_record(&mut out);
    Ok(Some(out))
}

/// REC-008. Resolve the inspection subjects against the current graph even
/// for a page in an earlier cut. The cursor contains no read authority.
pub fn client_export(
    state: &State,
    ctx: &Context,
    identity: &access::Identity,
    full: bool,
    at: &str,
    cut: &[String],
    limit: usize,
) -> Result<(Value, Option<usize>)> {
    let holder = access::established(state, identity).map_err(|_| "REC-008: no active reader")?;
    let root = holder["id"] == state.trust.active()?.root;
    if holder["kind"] != "Interface" || full && !root {
        return Err("REC-008: Request a scoped export, or use an active root client.".into());
    }
    let visible = if full {
        Default::default()
    } else {
        visible_objects(state, ctx, &holder["id"], at)?
    };
    let mut records = vec![];
    let mut complete = true;
    let by_id = state
        .records
        .iter()
        .filter_map(|r| r["id"].as_str().map(|id| (id, r)))
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut next = None;
    for (offset, id) in cut.iter().enumerate() {
        let Some(&r) = by_id.get(id.as_str()) else {
            complete = false;
            continue;
        };
        if !full && !visible.iter().any(|id| record_names(r, &json!(id))) {
            continue;
        }
        // Never expose an empty page or cursor just because the source
        // has more records about someone else's objects.
        if records.len() == limit {
            next = Some(offset);
            break;
        }
        let record = projected_record(r, root, &visible);
        records.push(record);
    }
    let gaps = if full {
        state.record_gaps.clone()
    } else {
        vec![]
    };
    Ok((
        json!({"records":records,"gaps":gaps,"complete":complete && state.record_gaps.is_empty()}),
        next,
    ))
}

pub(crate) fn export(t: &mut Transition, unreadable: &[String]) -> Result<()> {
    if unreadable
        .iter()
        .any(|id| !t.state.records.iter().any(|r| r["id"] == *id))
    {
        return Err("unreadable range names no stored record".into());
    }
    let mut gaps = t.state.record_gaps.clone();
    for r in t
        .state
        .records
        .iter()
        .filter(|r| unreadable.iter().any(|id| r["id"] == *id))
    {
        gaps.push(json!({"source":r["source"],"ids":[r["id"]],"cause":"unreadable"}));
    }
    t.reply = json!({"records":t.state.records.iter().filter(|r| !unreadable.iter().any(|id| r["id"] == *id)).collect::<Vec<_>>(),"gaps":gaps,"complete":gaps.is_empty()});
    t.decisions.push(decision(
        "export-records",
        &["REC-002", "REC-003", "REC-005", "REC-006"],
        &["DL8"],
        json!({}),
        vec![],
    ));
    Ok(())
}

// Check the resolved subject after authorization, before even a retained reply.
// TPL-004 also lets project Types select a controller operation.
pub(crate) fn store_read(
    s: &State,
    route: &Value,
    c: &Context,
) -> std::result::Result<bool, PreflightRejection> {
    let subject = if route["operation"] == c.qualified("store-size.v1") {
        &route["target"]
    } else if route["operation"] == c.qualified("inspect.v1") {
        let Some(o) = access::object(s, &route["arguments"]["object"]) else {
            return Ok(false);
        };
        if o["from"] != c.qualified("store") && !(o["kind"] == "Resource" && o["name"] == "store") {
            return Ok(false);
        }
        &o["id"]
    } else {
        return Ok(false);
    };
    let unique = |kind: &str, name: &str, ty: &str| {
        let from = c.qualified(name);
        let mut candidates = s
            .objects
            .iter()
            .filter(|o| o["from"] == from || (o["kind"] == kind && o["name"] == name));
        let o = candidates.next()?;
        (candidates.next().is_none()
            && o["kind"] == kind
            && o["name"] == name
            && o["from"] == from
            && o["type"] == c.qualified(ty)
            && o["first_start"] == true
            && o["state"] == "ready"
            && o.get("spec").is_none()
            && o.get("held").is_none()
            && o["id"].is_string()
            && s.objects.iter().filter(|v| v["id"] == o["id"]).count() == 1)
            .then_some(o)
    };
    if let Some(store) = unique("Resource", "store", "store.v1")
        && let Some(pool) = unique("Pool", "core", "pool.v1")
        && store["id"] == *subject
        && store["owner"] == pool["id"]
    {
        return Ok(true);
    }
    let mut rejection = PreflightRejection::new("unavailable", "FST-001");
    rejection.diagnostics = Some(
        json!([{"ruleId":"FST-001","level":"error","message":{"text":"Store size is unavailable under FST-001. The target must be the unique first-start store owned by the core Pool. Call store-size.v1 through an open Conduit to Resource/store."}}]),
    );
    Err(rejection)
}

fn store_size(t: &mut Transition, a: &Allocation<'_>, id: &Value) -> Result<Value> {
    const WARNING_AT: u64 = 1 << 30;
    let bytes = a
        .evidence
        .state_bytes
        .ok_or("store read requires committed stateBytes (FST-008)")?;
    let warning = bytes >= WARNING_AT;
    let mut result = json!({"stateBytes":bytes,"warningAtBytes":WARNING_AT,"warning":warning});
    if warning {
        result["message"] = json!(
            "Stored state reached the review threshold. Check growth and available disk space. Work continues (D-36)."
        );
    }
    t.decisions.push(decision(
        "read-store-size",
        &["FST-001", "FST-005", "FST-008"],
        &["DL25"],
        json!({}),
        vec![id.as_str().unwrap().into()],
    ));
    Ok(result)
}

pub(crate) fn execute(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    store_read: bool,
) -> Result<()> {
    crate::machines::restore_history(&mut t.state);
    let v = t.state.invocations[i].clone();
    let args = &v["arguments"];
    let mut outputs;
    if v["operation"] == c.qualified("store-size.v1") {
        outputs = store_size(t, a, &v["target"])?;
    } else if crate::clients::handles(&v["operation"], c) {
        outputs = crate::clients::execute(t, a, c, i)?;
    } else if v["operation"] == c.qualified("answer.v1") {
        let time = &a.evidence.time;
        let id = args["action"].as_str().ok_or("answer action has no ID")?;
        let value = args["answer"]
            .as_str()
            .ok_or("answer value is not a string")?;
        let action = pending::action_named(&t.state, id, Some(time), c)
            .ok_or("answer action absent after preflight")?;
        let action = pending::store_answer(
            &mut t.state,
            &mut t.feed,
            action,
            pending::invocation_answer(value, &v, time),
        );
        requests::finish(t, a, c, i, "succeeded", json!({}), json!([]), None)?;
        let ended = t
            .records
            .iter_mut()
            .rev()
            .find(|r| r["type"] == "invocation-ended" && r["data"]["invocation"] == v["id"])
            .ok_or("answer invocation has no ending record")?;
        ended["data"]["pendingAction"] = json!([id]);
        let stored = t
            .state
            .records
            .iter_mut()
            .rev()
            .find(|r| r["id"] == ended["id"])
            .ok_or("answer invocation ending record absent from state")?;
        *stored = ended.clone();
        pending::record_answer(t, a, c, &action)?;
        t.decisions.push(decision(
            "answer-pending-action",
            &["PND-003", "PND-006", "PND-009", "PND-012"],
            &["DL19"],
            json!({"action":id,"answer":value}),
            vec![],
        ));
        return Ok(());
    } else if v["operation"] == c.qualified("register.v1") {
        let start = t.records.len();
        let route = json!({"consumer":v["sender"],"caller":v["caller"],"conduit":v["conduit"],"target":v["target"]});
        register_project(t, args, c, a, &route)?;
        if t.reply["accepted"] != true {
            return Err("registration changed between validation and dispatch".into());
        }
        packages::format_submission_notes(&mut t.reply["diagnostics"]);
        outputs = json!({"objects":t.reply["objects"],"diagnostics":t.reply["diagnostics"]});
        for r in &mut t.records[start..] {
            r["data"]["invocation"] = v["id"].clone();
            crate::confirmation::attach_record(&mut r["data"], &v);
            if r["data"].get("placement").is_some() {
                for (field, source) in [("serving", "serving"), ("idempotencyKey", "key")] {
                    if let Some(value) = v.get(source).filter(|v| !v.is_null()) {
                        r["data"][field] = value.clone();
                    }
                }
            }
            if let Some(client) = v.get("client") {
                r["data"]["client"] = client.clone();
            }
        }
        for r in &mut t.state.records {
            if let Some(new) = t.records[start..].iter().find(|n| n["id"] == r["id"]) {
                *r = new.clone();
            }
        }
        while a
            .evidence
            .ids
            .get(a.cursor)
            .is_some_and(|id| t.state.allocated_ids.contains(id))
        {
            a.cursor += 1;
        }
    } else if v["operation"] == c.qualified("list.v1") {
        // OPS-036/ACC-033: list reads stored fields only; package visibility uses State.
        let view = &t.state;
        let container = access::object(view, &v["target"]).ok_or("list container absent")?;
        let mut objects = vec![];
        for object in &view.objects {
            let candidate = match container["kind"].as_str() {
                Some("Pool") => {
                    object["kind"] == "Resource"
                        && object.get("spec").is_none()
                        && access::id(&object["owner"]) == &container["id"]
                }
                Some("Fleet") => {
                    object["kind"] == "Agent"
                        && object.get("spec").is_none()
                        && access::id(&object["owner"]) == &container["id"]
                }
                Some("Machine") => crate::machines::placed_on(object, container),
                _ => true,
            };
            if !candidate
                || args.get("kind").is_some_and(|k| object["kind"] != *k)
                // OPS-036 / IFC-020: the caller's inspection rights determine visibility.
                || !access::may_inspect(view, &v["caller"], object, c)?
            {
                continue;
            }
            // OPS-036 / LIF-012: contracts are neither templates nor lifecycle objects.
            let family = matches!(
                object["kind"].as_str(),
                Some("Interface" | "Agent" | "Resource" | "Pool" | "Fleet" | "Conduit" | "Machine")
            );
            let template = family && object.get("spec").is_some();
            let mut item = json!({"kind":object["kind"],"name":object["name"],"id":object["id"],"template":template});
            if family && !template {
                item["state"] = object["state"].clone();
                if matches!(object["kind"].as_str(), Some("Resource" | "Agent"))
                    && let Some(machine) = object.get("machine")
                {
                    item["machine"] = machine.clone();
                    if let Some(row) = crate::instances::latest(view, &object["id"]) {
                        item["instance"] = crate::instances::project(view, row);
                    }
                }
            }
            if object["kind"] == "Machine" && !template {
                crate::machines::project(view, object, c, None, &mut item)?;
                for key in ["type", "host", "platform", "lease", "exclusive"] {
                    if let Some(value) = object.get(key) {
                        item[key] = value.clone();
                    }
                }
            }
            objects.push(item);
        }
        let mut packages = vec![];
        if container["from"] == c.qualified("management")
            && access::may_inspect_packages(view, &v["caller"], c)?
        {
            for installed in &view.installed_packages {
                let snapshot = &installed.package;
                packages.push(json!({"address":snapshot.address,"version":snapshot.version,"digest":snapshot.digest}));
            }
        }
        let tombstones: Vec<_> = if container["from"] == c.qualified("management") {
            view.tombstones
                .values()
                .filter(|stone| {
                    args.get("kind")
                        .is_none_or(|kind| *kind == stone["object"]["kind"])
                        && crate::inventory::visible(view, &v["caller"], stone, c)
                })
                .cloned()
                .collect()
        } else {
            vec![]
        };
        outputs = json!({"objects":objects,"packages":packages,"tombstones":tombstones});
        t.decisions.push(decision(
            "list-inspectable-items",
            &["OPS-036", "ACC-033", "LIF-012", "LIF-040"],
            &[],
            json!({"kind":args.get("kind")}),
            vec![],
        ));
        if let Some(holder) = pending::own_interface(view, &v["caller"], &v["sender"]) {
            let actions = pending::status_views(holder, view, &a.evidence.time, c)?;
            if !actions.is_empty() {
                let ids: Vec<_> = actions.iter().map(|action| &action["id"]).collect();
                t.decisions.push(decision(
                    "list-pending-actions",
                    &["PND-001", "PND-002", "PND-003", "PND-004"],
                    &["DL19"],
                    json!({"actions":ids}),
                    vec![],
                ));
                outputs["pending"] = json!(actions);
            }
        }
    } else if v["operation"] == c.qualified("inspect.v1") && args.get("instance").is_some() {
        let row = crate::instances::inspect(&t.state, &v["caller"], &args["instance"], c)?
            .map_err(|_| "INST-012: Instance absent after validation")?;
        outputs = crate::instances::project(&t.state, row);
        t.state.invocations[i]["object"] = json!(row.key.object);
        t.decisions.push(decision(
            "inspect-instance",
            &["INST-012", "INST-013", "ACC-033"],
            &[],
            json!({"instance":outputs["id"]}),
            vec![],
        ));
    } else if v["operation"] == c.qualified("inspect.v1") {
        let o = access::object(&t.state, &args["object"])
            .ok_or("inspection object absent")?
            .clone();
        t.state.invocations[i]["object"] = o["id"].clone();
        let mut declared = o.clone();
        for field in [
            "_clients",
            "login_name",
            "login_link",
            "_resource_home",
            "held",
            "schema_environment",
            "contract_scope",
            "resolved_implementations",
            "state",
            "status",
            "past_conditions",
            "shutdown",
            "first_start",
            "id",
            "revision",
            "packages",
            "setup_result",
            "nested",
            "open",
            "retirement",
            "retirement_tombstone",
            "_value_sources",
            "_value_origins",
        ] {
            declared.as_object_mut().unwrap().remove(field);
        }
        for field in ["owner", "machine", "consumer", "target", "host"] {
            if let Some(reference) = declared.get_mut(field)
                && reference.is_string()
                && let Some(object) = access::object(&t.state, reference)
            {
                *reference = json!({"kind":object["kind"],"id":object["id"]});
            }
        }
        if o["kind"] == "Conduit" && o.get("spec").is_none() {
            declared.as_object_mut().unwrap().remove("operationLimits");
            crate::grants::describe(&o, &mut declared);
            if o["protocol"] == "http" {
                declared["reach"] = json!("whole hosts, TLS unread");
            }
        }
        if o["kind"] == "Conduit" && o["open"] == true {
            let target = access::object(&t.state, &o["target"]).ok_or("Conduit target absent")?;
            for r in declared["requirements"]
                .as_object_mut()
                .into_iter()
                .flat_map(|m| m.values_mut())
            {
                // First build accepts bound.v1 (controller) and selected implementation filters.
                let key = r["requirement"].as_str().unwrap_or("").to_owned();
                r["mode"] = json!("mediated");
                if key.starts_with(&format!("{}#", c.core_package)) {
                    r["implementation"] = json!(c.qualified("controller"));
                } else {
                    let target = registration::publication_object(target, c)?;
                    let mut implementations = serde_json::Map::new();
                    for op in crate::grants::mcp_operations(&o)? {
                        let selection = &target["resolved_implementations"][op]["selection"];
                        if !selection.is_string() {
                            return Err("filter implementation has no qualified reference".into());
                        }
                        implementations.insert(op.into(), selection.clone());
                    }
                    r["implementations"] = Value::Object(implementations);
                }
            }
        }
        let mut status = if o["kind"] == "Machine" && o.get("spec").is_none() {
            let mut view = json!({});
            crate::machines::project(&t.state, &o, c, Some(&v["caller"]), &mut view)?;
            view
        } else {
            o.get("status").cloned().unwrap_or(json!({}))
        };
        if let Some(bound) = crate::assignment::status(&t.state, &o, false) {
            status["assignment"] = bound;
        }
        if o["kind"] == "Resource" && o["state"] == "retired" {
            // Stored results and change records describe their own instant.
            // Inspect projects the latest observation, even if the blocker cleared.
            status.as_object_mut().unwrap().remove("removal");
            status.as_object_mut().unwrap().remove("removalBlocker");
            if let Some(blocker) = crate::retirement::data(&t.state, &o) {
                status["removalBlocker"] = json!(blocker.reason());
                status["removal"] = json!(blocker.message());
            }
        }
        if o["kind"] == "Interface" {
            if let crate::authority::Trust::Active(authority) = &t.state.trust {
                let subject = o["id"].as_str().ok_or("CLT-005: missing Interface ID")?;
                if v["caller"] == authority.root || v["caller"] == subject {
                    if subject != authority.root {
                        status["steward"] = json!(authority.root);
                    }
                    status["clients"] = json!(authority.clients(subject));
                    status["confirmers"] = json!(authority.confirmers(subject));
                }
            } else {
                status["clients"] = o.get("_clients").cloned().unwrap_or(json!([]));
            }
        }
        if store_read {
            status["store"] = store_size(t, a, &o["id"])?;
        }
        let home = if o["kind"] == "Resource" {
            Some(&o)
        } else {
            crate::login_resource::resource(&t.state, &o)
        };
        if let Some(home) = home
            && access::may_inspect(&t.state, &v["caller"], home, c)?
        {
            let mut agents = vec![];
            for worker in &t.state.objects {
                if crate::login_resource::id(worker) == Some(&home["id"])
                    && access::may_inspect(&t.state, &v["caller"], worker, c)?
                {
                    agents.push(json!({"id":worker["id"],"name":worker["name"]}));
                }
            }
            if !agents.is_empty() {
                status["login"] = json!({"resource":home["id"],"agents":agents,
                    "warning":"Each Agent with write access can overwrite the login for all Agents sharing it (LGN-013)."});
            }
        }
        if let Some(limits) = crate::limits::status(&t.state, &o, &a.evidence.time, c) {
            status["limits"] = limits;
        }
        if let Some(guard) = crate::guard::status(&t.state, &o, &v["caller"], &a.evidence.time, c) {
            status["guard"] = guard;
        }
        if let Some(state) = o.get("state") {
            status["state"] = state.clone();
        }
        if let Some(retirement) = o.get("retirement") {
            status["retirement"] = retirement.clone();
        }
        if let Some(shutdown) = o.get("shutdown") {
            status["shutdown"] = shutdown.clone();
        }
        if let Some(result) = o.get("setup_result") {
            status["setup"] = result.clone();
        }
        if let Some(row) = crate::instances::latest(&t.state, &o["id"]) {
            status["instance"] = crate::instances::project(&t.state, row);
        }
        status["conditions"] = status.get("conditions").cloned().unwrap_or(json!([]));
        status["unreconciled"] = json!(
            t.state
                .invocations
                .iter()
                .filter(|v| v["state"] == "unknown" && invocation_names(v, &o["id"]))
                .map(|v| &v["id"])
                .collect::<Vec<_>>()
        );
        if o.get("spec").is_none() {
            // REV-009 / REV-010: retained invocation state outlasts record purges.
            let mut effects = Vec::new();
            for invocation in t
                .state
                .invocations
                .iter()
                .filter(|v| v["target"] == o["id"])
            {
                let Some(changes) = invocation["contract"]["spec"]["changes"].as_object() else {
                    continue;
                };
                let running = invocation["state"] == "in-progress";
                let attempt = if running {
                    let Some(previous) = invocation.get("previous") else {
                        continue;
                    };
                    previous
                } else {
                    invocation
                };
                let succeeded = attempt["state"] == "succeeded";
                let unknown = attempt["state"] == "unknown"
                    || succeeded
                        && (attempt["reconciled_control"] == true
                            || attempt["ended"]["outcome"] == "unknown");
                let ended = (succeeded || unknown) && requests::control_attempt_dispatched(attempt);
                let retry_order = if running && requests::control_attempt_dispatched(invocation) {
                    invocation["control_dispatched"].as_u64()
                } else {
                    None
                };
                for (input, pointer) in changes {
                    let Some(pointer) = pointer.as_str() else {
                        continue;
                    };
                    let (order, unknown) =
                        if ended && requests::control_input_supplied(attempt, input) {
                            (&attempt["control_dispatched"], unknown)
                        } else if let Some(order) = attempt["control_uncertainty"].get(input) {
                            (order, true)
                        } else {
                            continue;
                        };
                    effects.push((
                        retry_order.or_else(|| order.as_u64()),
                        invocation,
                        pointer,
                        unknown,
                    ));
                }
            }
            // Older state without dispatch numbers keeps its stored invocation order.
            effects.sort_by_key(|(order, ..)| *order);
            let mut settings = serde_json::Map::new();
            for (_, invocation, pointer, unknown) in effects {
                if unknown {
                    settings.insert(pointer.into(), json!({
                        "state":"unknown","control":invocation["operation"],"invocation":invocation["id"]
                    }));
                } else {
                    // A descendant extends the pointer by at least one whole token.
                    settings.retain(|key, _| {
                        key.strip_prefix(pointer)
                            .is_none_or(|suffix| !suffix.is_empty() && !suffix.starts_with('/'))
                    });
                }
            }
            if !settings.is_empty() {
                status["settings"] = Value::Object(settings);
            }
        }
        if o.get("spec").is_none()
            && let Some(holder) = pending::own_interface(&t.state, &v["caller"], &v["sender"])
        {
            let actions: Vec<_> = pending::status_views(holder, &t.state, &a.evidence.time, c)?
                .into_iter()
                .filter(|action| {
                    action["subject"].as_array().is_some_and(|subjects| {
                        subjects.iter().any(|subject| subject["id"] == o["id"])
                    })
                })
                .collect();
            for action in &actions {
                let (name, promises): (&str, &[&str]) = if action["kind"] == "admission" {
                    ("show-admission", &["MCH-022", "PND-002", "PND-004"])
                } else if crate::admission::machine_action(action) {
                    ("show-machine-notice", &["MCH-028", "PND-002", "PND-004"])
                } else if action["kind"] == "creation" {
                    ("show-creation-status", &["PND-019", "PRP-009"])
                } else if action["kind"] == "notice" {
                    ("show-notice", &["PND-001", "PND-002", "PND-004", "PND-007"])
                } else if action["kind"] == "sign-in" {
                    (
                        "show-sign-in-action",
                        &["PND-001", "PND-002", "PND-004", "LGN-003"],
                    )
                } else {
                    (
                        "raise-setup-action",
                        &["PND-001", "PND-002", "PND-003", "PND-004", "PND-006"],
                    )
                };
                t.decisions.push(decision(
                    name,
                    promises,
                    &["DL19"],
                    json!({"action":action["id"]}),
                    vec![],
                ));
            }
            if !actions.is_empty() {
                status["pending"] = json!(actions);
            }
        }
        let holder = pending::own_interface(&t.state, &v["caller"], &v["sender"]);
        let active = t.state.trust.active().ok();
        let root = active.is_some_and(|a| v["caller"] == a.root);
        let visible = if active.is_some() && !root {
            visible_objects(&t.state, c, &v["caller"], &a.evidence.time)?
        } else {
            Default::default()
        };
        let records: Vec<_> = t
            .state
            .records
            .iter()
            .filter(|r| {
                record_names(r, &o["id"])
                    || t.state.invocations.iter().any(|v| {
                        invocation_names(v, &o["id"])
                            && (r["data"]["invocation"] == v["id"]
                                || r["data"]["serving"] == v["id"])
                    })
            })
            .map(|r| {
                let mut record = r.clone();
                if r["type"] == "pending-action-answered"
                    && r["data"]["answer"]["kind"] == "sign-in"
                {
                    record["data"]["answer"]["evidence"] =
                        pending::answer_evidence(&r["data"]["answer"], holder, &t.state, c)?;
                }
                if active.is_some() {
                    record = projected_record(&record, root, &visible);
                }
                Ok(record)
            })
            .collect::<Result<_>>()?;
        outputs = json!({"id":o["id"],"revision":o["revision"],"packages":o.get("packages").cloned().unwrap_or_else(|| json!([{ "address":c.core_package,"version":c.builtin.as_ref().and_then(|b| b.manifest.as_ref()).map(|m|m["version"].clone()).unwrap_or(Value::Null)}])),"declared":declared,"status":status,"records":records,"recordGaps":t.state.record_gaps,"recordsComplete":t.state.record_gaps.is_empty()});
        if o["kind"] == "Machine" {
            outputs["kind"] = o["kind"].clone();
            outputs["type"] = o["type"].clone();
            if let Some(scope) = o["held"]["scope"].as_str()
                && let Some(address) = o["held"]["environment"]["scopes"][scope]["address"].as_str()
                && address != c.core_package
                && let Some(ty) = o["type"].as_str().and_then(|ty| ty.strip_prefix(address))
            {
                outputs["type"] = json!(ty);
            }
        }
        registration::inspect_project_documents(&o, &mut outputs["packages"])?;
        if let Some(values) = o
            .get("_value_sources")
            .filter(|map| map.as_object().is_some_and(|map| !map.is_empty()))
        {
            outputs["values"] = values.clone();
        }
        if let Some(implementations) = registration::inspected_implementations(&o, &c.core_package)
        {
            outputs["implementations"] = implementations;
        }
        if o.get("spec").is_none() && o["kind"] != "Conduit" {
            outputs["inventory"] = crate::inventory::read(&t.state, &o, c)?;
        }
        if let Some(provenance) = o.get("provenance") {
            outputs["provenance"] = provenance.clone();
        }
        // LIF-012: templates have no lifecycle state. inspect.v1 permits status
        // to be absent, but requires state whenever it is present.
        if o.get("spec").is_some() {
            outputs.as_object_mut().unwrap().remove("status");
        }
        t.state.invocations[i]["object"] = o["id"].clone();
        t.decisions.push(decision(
            "inspect-object",
            &[
                "LIF-012", "LIF-013", "REC-002", "REC-005", "REC-006", "OBJ-009", "NAM-009",
                "CON-022", "ACC-044",
            ],
            &["DL8"],
            json!({}),
            vec![],
        ));
    } else if v["operation"] == c.qualified("purge.v1") {
        let before =
            chrono::DateTime::parse_from_rfc3339(args["before"].as_str().ok_or("before absent")?)
                .map_err(|e| e.to_string())?;
        let mut removed = vec![];
        for r in &t.state.records {
            let time = chrono::DateTime::parse_from_rfc3339(
                r["time"].as_str().ok_or("record time absent")?,
            )
            .map_err(|e| e.to_string())?;
            if time < before && r["data"]["action"] != "records-purged" {
                removed.push(json!({"id":r["id"],"source":r["source"]}));
            }
        }
        t.state.records.retain(|r| {
            !removed
                .iter()
                .any(|p| p["id"] == r["id"] && p["source"] == r["source"])
        });
        if !removed.is_empty() {
            crate::feed::purge(&mut t.state, &removed);
            t.state
                .record_gaps
                .push(json!({"cause":"purged","before":args["before"],"records":removed}));
        }
        requests::record(
            t,
            a,
            c,
            "object-change",
            json!({"target":v["target"],"invocation":v["id"],"action":"records-purged","before":args["before"],"purged":removed}),
        )?;
        outputs = json!({});
        t.decisions.push(decision(
            "purge-records-only",
            &["REC-003", "REC-004", "REC-006", "OPS-008", "ACC-032"],
            &["DL8"],
            json!({"purged":removed.len()}),
            vec![],
        ));
    } else {
        let old = template(&t.state, args)
            .ok_or("replacement template absent")?
            .clone();
        let mut trial = replacement(&t.state, args, c, a)?;
        let mut new = trial
            .state
            .objects
            .iter()
            .find(|o| o["kind"] == old["kind"] && o["name"] == old["name"])
            .ok_or("staged template absent")?
            .clone();
        new["id"] = old["id"].clone();
        new["revision"] = old["revision"].clone();
        let changed = new["spec"] != old["spec"]
            || new["metadata"] != old["metadata"]
            || new["packages"] != old["packages"];
        if changed {
            let revision = a
                .evidence
                .revisions
                .first()
                .ok_or("replacement needs new revision evidence")?;
            if *revision == old["revision"] {
                return Err("replacement revision did not advance".into());
            }
            new["revision"] = json!(revision);
            *t.state
                .objects
                .iter_mut()
                .find(|o| o["id"] == old["id"])
                .unwrap() = new.clone();
            requests::record(
                t,
                a,
                c,
                "object-change",
                json!({"target":old["id"],"invocation":v["id"],"action":"template-replaced","previousRevision":old["revision"],"revision":new["revision"]}),
            )?;
        }
        t.decisions.extend(trial.decisions);
        packages::format_submission_notes(&mut trial.reply["diagnostics"]);
        outputs = json!({"revision":new["revision"],"diagnostics":trial.reply["diagnostics"]});
        t.decisions.push(decision(
            "replace-one-template",
            &[
                "SUB-008", "SUB-009", "NAM-009", "NAM-022", "TPL-120", "REV-002", "REV-004",
            ],
            &[],
            json!({"changed":changed}),
            vec![],
        ));
    }
    requests::finish(t, a, c, i, "succeeded", outputs, json!([]), None)
}

/// The project boundary predates Invoke. Complete its request accounting without changing
/// the allocations of the registered objects. New occurrence IDs use remaining evidence.
pub(crate) fn registration_boundary(
    t: &mut Transition,
    evidence: &crate::Evidence,
    request: &crate::Request,
    arguments: Value,
    c: &Context,
) -> Result<()> {
    if t.reply["accepted"] != true {
        return Ok(());
    }
    let published = t.records.clone();
    let first = t.state.records.len() - published.len();
    t.state.records.truncate(first);
    crate::feed::withdraw(&mut t.feed, &published);
    t.records.clear();
    let cursor = evidence
        .ids
        .iter()
        .position(|id| !t.state.allocated_ids.contains(id))
        .ok_or("registration accounting needs five more IDs")?;
    let mut a = Allocation { evidence, cursor };
    let id = a.next(&mut t.state)?;
    let target = registration::publication_object(
        access::object(&t.state, &json!(request.target)).ok_or("registration target absent")?,
        c,
    )?;
    let (_, _, contract) = crate::schemas::operation(&target, &request.operation, &c.core_package)?;
    let outputs = json!({"objects":t.reply["objects"],"diagnostics":t.reply["diagnostics"]});
    let digest = packages::bytes_digest(
        &serde_json_canonicalizer::to_vec(
            &json!({"operation":request.operation,"arguments":arguments}),
        )
        .map_err(|e| e.to_string())?,
    );
    t.state.invocations.push(json!({"id":id,"boundary":"register-project","caller":request.caller,"sender":request.sender,"conduit":request.conduit,"target":request.target,"operation":request.operation,"arguments":arguments,"digest":digest,"state":"succeeded","attempt":1,"plain":false,"needs_result":true,"contract":contract,"held_target":target,"retained":{"outputs":outputs,"content":[]}}));
    let route = json!({"caller":request.caller,"consumer":request.sender,"conduit":request.conduit,"target":request.target,"operation":request.operation,"invocation":id});
    let mut access = route.clone();
    access["permitted"] = json!(true);
    requests::record(t, &mut a, c, "access-decision", access)?;
    requests::record(t, &mut a, c, "invocation-dispatched", route.clone())?;
    for mut r in published {
        r["data"]["invocation"] = json!(id);
        crate::feed::record(&t.state, &mut t.feed, &r);
        t.state.records.push(r.clone());
        t.records.push(r);
    }
    let mut ended = route;
    ended["outcome"] = json!("succeeded");
    requests::record(t, &mut a, c, "invocation-ended", ended.clone())?;
    requests::record(t, &mut a, c, "request-ended", ended)?;
    requests::compact_ended_invocation(t.state.invocations.last_mut().unwrap(), c);
    t.decisions.push(decision(
        "record-registration-request",
        &["REC-001", "REC-002", "REC-003", "OPS-008", "ACC-002"],
        &["DL2", "DL8"],
        json!({"invocation":id}),
        vec![],
    ));
    Ok(())
}

#[cfg(test)]
mod answer_tests {
    use super::*;
    use crate::{
        Evidence, Input,
        access::{AccessRequest, Identity},
        explain::tests::fixture,
    };

    const SETUP: &str = "00000000-0000-4000-8000-000000001000";
    const ENDED: &str = "2026-11-09T12:00:00Z";
    const NOW: &str = "2026-11-10T12:00:00Z";

    fn setup_fixture() -> (State, Context) {
        let (mut s, mut c) = fixture();
        let names = [
            "answer.v1",
            "inspect.v1",
            "purge.v1",
            "retire.v1",
            "set-up.v1",
        ];
        let operations: Vec<_> = names.iter().map(|name| c.qualified(name)).collect();
        let contracts = &mut c.core_environment.scopes.get_mut("core").unwrap().contracts;
        for name in names {
            let mut spec = json!({"inputSchema":{"type":"object"}});
            if name == "purge.v1" {
                spec["reservedToRoot"] = json!(true);
            }
            if name == "inspect.v1" {
                spec["outputSchema"] = json!({"type":"object"});
            }
            contracts.insert(
                name.into(),
                json!({"kind":"Operation","metadata":{"name":name},"spec":spec}),
            );
        }
        contracts.get_mut("type.v1").unwrap()["spec"]["requires"] = json!(operations);
        contracts.get_mut("type.v1").unwrap()["spec"]["offers"] = json!(["#capability.v1"]);
        contracts.insert(
            "capability.v1".into(),
            json!({"kind":"Capability","spec":{"operations":operations}}),
        );
        s.objects.retain(|o| o["id"] != "root-management");
        s.objects.extend([
            json!({"kind":"Fleet","name":"fleet","id":"fleet","state":"ready","type":c.qualified("type.v1"),"config":{}}),
            json!({"kind":"Conduit","name":"group","local_name":"group","id":"group","consumer":"root","target":"fleet","open":true,"state":"ready","protocol":"mcp","operations":operations}),
            json!({"kind":"Conduit","name":"own","local_name":"own","id":"own","consumer":"agent","target":"fleet","open":true,"state":"ready","protocol":"mcp","operations":[c.qualified("inspect.v1")]}),
            json!({"kind":"Conduit","name":"management","local_name":"management","id":"root-management","consumer":"root","target":"management","open":true,"state":"ready","protocol":"mcp","operations":operations}),
        ]);
        for o in &mut s.objects {
            o.as_object_mut().unwrap().remove("schema_environment");
            if o["id"] == "agent" {
                o["owner"] = json!("fleet");
            }
        }
        s.invocations.push(
            json!({"id":SETUP,"operation":c.qualified("set-up.v1"),"object":"agent",
            "state":"failed","dispatched":1,"ended":{"time":ENDED,"outcome":"failed"}}),
        );
        (s, c)
    }

    fn evidence(step: u32, time: &str) -> Evidence {
        Evidence {
            state_bytes: None,
            time: time.into(),
            ids: (0..20)
                .map(|i| format!("00000000-0000-4000-8000-{step:08}{i:04}"))
                .collect(),
            revisions: vec![],
            suffixes: vec![],
        }
    }

    fn invoke(
        state: &State,
        c: &Context,
        step: u32,
        time: &str,
        route: (&str, &str),
        args: Value,
        key: Option<&str>,
    ) -> Transition {
        crate::step(
            state,
            Input::Invoke {
                evidence: evidence(step, time),
                request: AccessRequest {
                    identity: Identity::Object {
                        id: route.0.into(),
                        client: None,
                    },
                    tool: route.1.into(),
                    arguments: args,
                    serving: None,
                    readable: true,
                    authority_readable: true,
                    client_capabilities: None,
                    sign_in_login: None,
                    sign_in_return: None,
                },
                key: key.map(str::to_owned),
                archive: None,
            },
            c,
        )
        .unwrap()
    }

    #[test]
    fn retirement_repeat_uses_the_original_fleet_and_requires_its_grant() {
        let (state, c) = setup_fixture();
        let retire = |s: &State, step| {
            invoke(
                s,
                &c,
                step,
                NOW,
                ("root", "group.retire.v1"),
                json!({"object":{"kind":"Agent","name":"agent"}}),
                Some("held"),
            )
        };
        let first = retire(&state, 1);
        assert_eq!(
            first.reply["_meta"]["test/outcome"], "succeeded",
            "{}",
            first.reply
        );
        let mut gap = first.state;
        assert!(access::object_by_id(&gap, &json!("agent")).is_none());
        for (next, owner) in [(false, "fleet"), (true, "another")] {
            if next {
                gap.objects
                    .push(json!({"id":"another","kind":"Fleet","name":"another","state":"ready"}));
                gap.objects.push(
                    json!({"id":"new","name":"agent","kind":"Agent","owner":owner,"state":"ready"}),
                );
            }
            let again = retire(&gap, 2);
            assert_eq!(again.reply, first.reply);
            assert_eq!(again.state.invocations, gap.invocations);
            assert!(again.external_intents.is_empty());
        }
        gap.objects.retain(|o| o["id"] != "group");
        let denied = retire(&gap, 3);
        assert_eq!(
            denied.reply["error"]["data"]["diagnostics"][0]["ruleId"], "ACC-001",
            "{}",
            denied.reply
        );
        assert!(denied.external_intents.is_empty());
    }

    #[test]
    fn purge_authority_precedes_invalid_selector_and_revision() {
        let (mut state, c) = setup_fixture();
        state.objects.push(json!({"kind":"Conduit","name":"denied","local_name":"denied","id":"denied","consumer":"agent",
            "target":"management","open":true,"state":"ready","protocol":"mcp","operations":[c.qualified("purge.v1")]}));
        let t = invoke(
            &state,
            &c,
            9,
            ENDED,
            ("agent", "denied.purge.v1"),
            json!({"resourceId":"absent","revision":"old"}),
            None,
        );
        assert_eq!(
            t.reply["_meta"][format!("{}reason", c.meta_prefix)],
            "refused",
            "{}",
            t.reply
        );
        assert_eq!(
            t.reply["structuredContent"]["diagnostics"][0]["ruleId"],
            "ACC-032"
        );
        assert!(t.external_intents.is_empty());
    }

    fn answer_record(records: &Value) -> &Value {
        records
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["type"] == "pending-action-answered")
            .unwrap()
    }

    #[test]
    fn register_and_replace_results_report_unused_packages() {
        let (mut state, mut c) = fixture();
        let operations = [c.qualified("register.v1"), c.qualified("replace.v1")];
        let contracts = &mut c.core_environment.scopes.get_mut("core").unwrap().contracts;
        for name in ["register.v1", "replace.v1"] {
            contracts.insert(
                name.into(),
                json!({"kind":"Operation","metadata":{"name":name},"spec":{
                    "inputSchema":{"type":"object"},"outputSchema":{"type":"object"},
                    "deduplicates":true
                }}),
            );
        }
        for name in ["machine-provider.v1", "package-source.v1"] {
            contracts.insert(
                name.into(),
                json!({"kind":"Capability","metadata":{"name":name},"spec":{"operations":[]}}),
            );
        }
        contracts.insert(
            "qualified-reference.v1".into(),
            json!({"kind":"Schema","metadata":{"name":"qualified-reference.v1"},
                "spec":{"type":"string"}}),
        );
        contracts.insert(
            "object-management.v1".into(),
            json!({"kind":"Capability","metadata":{"name":"object-management.v1"},
                "spec":{"operations":operations}}),
        );
        contracts.get_mut("type.v1").unwrap()["spec"]["offers"] = json!(["#object-management.v1"]);
        c.builtin = Some(packages::Project {
            manifest: Some(json!({"address":c.core_package,"version":"1.0.0",
                "exports":["qualified-reference.v1","register.v1","replace.v1"],
                "implementations":{"controller":{"implements":operations}}})),
            documents: contracts.values().cloned().collect(),
            directory: None,
        });
        for object in &mut state.objects {
            if object["id"] == "management" {
                object["schema_environment"] = json!(c.core_environment);
                for operation in &operations {
                    object["resolved_implementations"][operation] = json!({"source":"controller"});
                }
            } else if object["id"] == "root-management" {
                object["operations"] = json!(operations);
                object["protocol"] = json!("mcp");
            }
        }

        let types = "example.org/types";
        let schemas = "example.org/schemas";
        let mut manifest = json!({"address":"example.org/submission","packages":{}});
        for (address, name, document) in [
            (
                types,
                "type.v1",
                json!({"kind":"Type","metadata":{"name":"type.v1"},
                "spec":{"family":"Resource","machine":"none","schema":{"type":"object"}}}),
            ),
            (
                schemas,
                "config.v1",
                json!({"kind":"Schema","metadata":{"name":"config.v1"},
                "spec":{"type":"object"}}),
            ),
        ] {
            let project = packages::Project {
                manifest: Some(json!({"address":address,"version":"1.0.0","exports":[name]})),
                documents: vec![document],
                directory: None,
            };
            let digest = packages::project_digest(&project).unwrap();
            manifest["packages"][address] = json!({"version":"1.0.0","digest":digest});
            state.preinstalled_snapshots.push(packages::Snapshot {
                source: packages::SnapshotSource::PreinstalledSnapshot,
                address: address.into(),
                version: "1.0.0".into(),
                digest,
                project,
            });
        }
        let template = json!({"kind":"Resource","metadata":{"name":"shared"},
            "spec":{"type":format!("{types}#type.v1"),"config":{}}});
        let schema = json!({"kind":"Schema","metadata":{"name":"config.v1"},
            "spec":{"$ref":format!("{schemas}#config.v1")}});
        let note = json!([{"ruleId":"NAM-008","level":"note",
            "message":{"text":format!("Unused package {schemas}; submission accepted.")}}]);
        let invoke = |state: &State, step, tool: &str, arguments, key: &str| {
            let mut evidence = evidence(step, NOW);
            evidence.revisions = vec!["r1".into(), "r2".into()];
            crate::step(
                state,
                Input::Invoke {
                    evidence,
                    request: AccessRequest {
                        identity: Identity::Object {
                            id: "root".into(),
                            client: None,
                        },
                        tool: tool.into(),
                        arguments,
                        serving: None,
                        readable: true,
                        authority_readable: true,
                        client_capabilities: None,
                        sign_in_login: None,
                        sign_in_return: None,
                    },
                    key: Some(key.into()),
                    archive: None,
                },
                &c,
            )
            .unwrap_or_else(|error| panic!("{tool} at step {step}: {error}"))
        };
        let mut diagnostics = Vec::new();
        for use_both in [false, true] {
            let contracts = if use_both {
                vec![schema.clone()]
            } else {
                vec![]
            };
            let mut documents = contracts.clone();
            documents.push(template.clone());
            let args = json!({"manifest":manifest,"documents":documents});
            let registered = invoke(
                &state,
                1,
                "management.register.v1",
                args.clone(),
                "register",
            );
            assert_eq!(
                registered.reply["_meta"]["test/outcome"], "succeeded",
                "{}",
                registered.reply
            );
            let repeated = invoke(
                &registered.state,
                2,
                "management.register.v1",
                args,
                "register",
            );
            assert_eq!(
                repeated.reply["structuredContent"],
                registered.reply["structuredContent"]
            );
            let revision = &registered
                .state
                .objects
                .iter()
                .find(|o| o["name"] == "shared")
                .unwrap()["revision"];
            let args = json!({"manifest":manifest,"contracts":contracts,"template":template,"revision":revision});
            let replaced = invoke(
                &registered.state,
                3,
                "management.replace.v1",
                args.clone(),
                "replace",
            );
            assert_eq!(
                replaced.reply["_meta"]["test/outcome"], "succeeded",
                "{}",
                replaced.reply
            );
            let repeated = invoke(&replaced.state, 4, "management.replace.v1", args, "replace");
            assert_eq!(
                repeated.reply["structuredContent"],
                replaced.reply["structuredContent"]
            );
            diagnostics.push((
                registered.reply["structuredContent"]["diagnostics"].clone(),
                replaced.reply["structuredContent"]["diagnostics"].clone(),
            ));
        }
        assert_eq!(diagnostics, [(note.clone(), note), (json!([]), json!([]))]);
    }

    fn notice_fixture() -> (State, Context) {
        let (mut state, c) = setup_fixture();
        let operations = [c.qualified("inspect.v1"), c.qualified("retire.v1")];
        state.objects.extend([
            json!({"id":"shared","kind":"Resource","name":"shared","state":"ready","owner":"owners",
                "type":c.qualified("type.v1"),"config":{},"machine":"machine",
                "resolved_implementations":{"example.org/fixture#start-instance.v1":{"item":{"command":["test"]}}}}),
            json!({"id":"machine","kind":"Machine","first_start":true,"name":"machine","state":"ready","status":{"hostname":"fixture.example","labels":{"kubernetes.io/hostname":"fixture.example","kubernetes.io/os":"linux","kubernetes.io/arch":"arm64"}}}),
            json!({"id":"to-shared","kind":"Conduit","name":"to-shared","state":"ready",
                "open":true,"consumer":"agent","target":"shared","protocol":"mcp","operations":[]}),
            json!({"id":"other-pool","kind":"Conduit","name":"other-pool","local_name":"pool",
                "state":"ready","open":true,"consumer":"other","target":"owners",
                "protocol":"mcp","operations":operations}),
            json!({"id":"root-pool","kind":"Conduit","name":"root-pool","local_name":"pool",
                "state":"ready","open":true,"consumer":"root","target":"owners",
                "protocol":"mcp","operations":operations}),
        ]);
        state.invocations = vec![json!({
            "id":SETUP,"operation":c.qualified("set-up.v1"),"object":"shared","state":"succeeded"
        })];
        crate::instances::running(&mut state, &c, "shared");
        (state, c)
    }

    #[test]
    fn keyed_retirement_retries_keep_their_notices() {
        let tool = "pool.retire.v1";
        let arguments = json!({"object":{"kind":"Resource","name":"shared"}});
        let (state, c) = notice_fixture();
        let retire = |state, step| {
            invoke(
                state,
                &c,
                step,
                NOW,
                ("other", tool),
                arguments.clone(),
                Some("retirement-key"),
            )
        };
        let stop = |pending: &Transition, report_step: u32, outcome: &str| {
            assert_eq!(pending.reply["pending"], true, "{}", pending.reply);
            assert_eq!(pending.external_intents.len(), 1);
            assert_eq!(
                pending.external_intents[0]["operation"],
                c.qualified("stop-instance.v1")
            );
            crate::step(
                &pending.state,
                Input::SetupReport {
                    evidence: evidence(report_step, NOW),
                    invocation: pending.external_intents[0]["invocation"]
                        .as_str()
                        .unwrap()
                        .into(),
                    report: crate::lifecycle::Report::StopInstance {
                        instance: pending.external_intents[0]["inputs"]["instance"]
                            .as_str()
                            .unwrap()
                            .into(),
                        machine: "machine".into(),
                        object: "shared".into(),
                        outcome: outcome.into(),
                    },
                },
                &c,
            )
            .unwrap()
        };

        let first = retire(&state, 1);
        let failed = stop(&first, 2, "failed");
        assert_eq!(failed.reply["_meta"]["test/outcome"], "failed");
        let notice = failed.state.pending_actions.keys().next().unwrap();
        let notices = json!([notice]);
        assert_eq!(failed.reply["_meta"]["test/pendingAction"], notices);

        let retry = retire(&failed.state, 3);
        assert_eq!(retry.reply["invocation"], first.reply["invocation"]);
        let ended = stop(&retry, 4, "succeeded");
        assert_eq!(ended.reply["_meta"]["test/outcome"], "succeeded");
        assert_eq!(
            ended.reply["_meta"]["test/invocation"],
            first.reply["invocation"]
        );
        assert_eq!(ended.reply["_meta"]["test/pendingAction"], notices);
        assert_eq!(ended.state.pending_actions, failed.state.pending_actions);
        assert!(!retry.decisions.iter().any(|d| d.action == "raise-notice"));
    }

    #[test]
    fn inspection_returns_the_stored_notice_answer() {
        let (state, c) = notice_fixture();
        let retired = invoke(
            &state,
            &c,
            1,
            NOW,
            ("other", "pool.retire.v1"),
            json!({"object":{"kind":"Resource","name":"shared"}}),
            None,
        );
        assert_eq!(retired.reply["pending"], true, "{}", retired.reply);
        let notice = retired.state.pending_actions.keys().next().unwrap();
        let inspect = |state, step, caller| {
            invoke(
                state,
                &c,
                step,
                NOW,
                (caller, "pool.inspect.v1"),
                json!({"object":{"kind":"Resource","name":"shared"}}),
                None,
            )
        };
        let live = inspect(&retired.state, 2, "other");
        let pool_view = &live.reply["structuredContent"]["status"]["pending"][0];
        assert_eq!(
            pool_view["subject"],
            json!([{"kind":"Resource","name":"shared","id":"shared"}])
        );
        assert_eq!(pool_view["evidence"].as_array().unwrap().len(), 5);

        let answered = invoke(
            &live.state,
            &c,
            3,
            NOW,
            ("root", "group.answer.v1"),
            json!({"action":notice,"answer":"acknowledged"}),
            None,
        );
        assert_eq!(answered.reply["_meta"]["test/outcome"], "succeeded");
        let stored_records = json!(answered.state.records);
        let stored = answer_record(&stored_records);
        let full = &stored["data"]["answer"];
        assert_eq!(full["subject"][1]["id"], "to-shared");
        assert_eq!(full["evidence"][5]["value"]["consumer"], "agent");

        // LIF-013 and REC-005 return the records that name the object as stored; PND-004's
        // disclosure of this answer's evidence to a Pool-only Interface waits for a later order.
        let inspection = inspect(&answered.state, 4, "other");
        let inspected = answer_record(&inspection.reply["structuredContent"]["records"]);
        assert_eq!(inspected, stored);
        assert_eq!(answer_record(&json!(inspection.state.records)), stored);
        let root = inspect(&inspection.state, 5, "root");
        assert_eq!(
            answer_record(&root.reply["structuredContent"]["records"]),
            stored
        );
    }

    #[test]
    fn inspection_with_both_selectors_is_invalid_before_the_instance_or_its_id() {
        // This fixture's inspect.v1 accepts any object, so the controller alone decides.
        let (state, c) = notice_fixture();
        let inspect = |step, arguments| {
            invoke(
                &state,
                &c,
                step,
                NOW,
                ("root", "pool.inspect.v1"),
                arguments,
                None,
            )
        };
        let instance = inspect(1, json!({"instance":"shared@machine"}));
        assert_eq!(
            instance.reply["_meta"]["test/outcome"], "succeeded",
            "{}",
            instance.reply
        );
        let id = &instance.reply["structuredContent"]["id"];
        assert!(id.is_string(), "{}", instance.reply);
        let both = json!({"object":{"kind":"Resource","name":"shared"},"instance":id});
        let mut stale = both.clone();
        stale["expectedId"] = json!("prior-object");
        for (step, arguments) in [(2, both), (3, stale)] {
            let t = inspect(step, arguments);
            assert_eq!(t.reply["_meta"]["test/reason"], "invalid", "{}", t.reply);
            let diagnostic = &t.reply["structuredContent"]["diagnostics"][0];
            assert_eq!(diagnostic["ruleId"], "OPS-033", "{}", t.reply);
            assert!(diagnostic.get("properties").is_none(), "{}", t.reply);
            assert!(t.reply["structuredContent"].get("id").is_none());
            assert!(!t.decisions.iter().any(|d| d.action == "inspect-instance"));
            assert_eq!(t.state.invocations, state.invocations);
        }
    }

    #[test]
    fn answer_records_name_the_subject() {
        let (s, c) = setup_fixture();
        let dismiss = invoke(
            &s,
            &c,
            1,
            NOW,
            ("root", "group.answer.v1"),
            json!({"action":SETUP,"answer":"dismissed"}),
            None,
        );
        let inspect = |state, step, route| {
            invoke(
                state,
                &c,
                step,
                NOW,
                route,
                json!({"object":{"kind":"Agent","name":"agent"}}),
                None,
            )
        };
        let root = inspect(&dismiss.state, 2, ("root", "group.inspect.v1"));
        let answer = &answer_record(&root.reply["structuredContent"]["records"])["data"]["answer"];
        assert_eq!(answer["answer"]["value"], "dismissed");
        assert!(!answer["evidence"].as_array().unwrap().is_empty());

        let retry = invoke(
            &s,
            &c,
            3,
            NOW,
            ("root", "group.set-up.v1"),
            json!({"object":{"kind":"Agent","name":"agent"}}),
            None,
        );
        let agent = inspect(&retry.state, 4, ("agent", "own.inspect.v1"));
        let answer = &answer_record(&agent.reply["structuredContent"]["records"])["data"]["answer"];
        assert_eq!(answer["answer"]["value"], "retried");
        // Inspection returns the stored record whole; PND-004's withholding is a later order's.
        assert_eq!(
            answer_record(&agent.reply["structuredContent"]["records"]),
            answer_record(&json!(retry.state.records))
        );
    }

    #[test]
    fn inspection_withholds_sign_in_answer_evidence_from_agents() {
        let (mut s, c) = setup_fixture();
        let evidence = json!([{
            "kind":"fact","value":"primary-account","where":"config/account",
            "proves":"the account this object is configured for"
        }]);
        s.records.push(json!({
            "type":"pending-action-answered","subject":"agent",
            "data":{"answer":{"kind":"sign-in","subject":[{"id":"agent"}],
                "evidence":evidence,"answer":{"value":"void"}}}
        }));
        let mut scope = access::object_by_id(&s, &json!("group")).unwrap().clone();
        scope["id"] = json!("other-group");
        scope["consumer"] = json!("other");
        s.objects.push(scope);

        for (step, route, expected) in [
            (1, ("root", "group.inspect.v1"), evidence.clone()),
            (2, ("other", "group.inspect.v1"), evidence.clone()),
            (3, ("agent", "own.inspect.v1"), json!([])),
        ] {
            let inspected = invoke(
                &s,
                &c,
                step,
                NOW,
                route,
                json!({"object":{"kind":"Agent","name":"agent"}}),
                None,
            );
            let answer =
                &answer_record(&inspected.reply["structuredContent"]["records"])["data"]["answer"];
            assert_eq!(answer["answer"]["value"], "void");
            assert_eq!(answer["evidence"], expected);
            assert_eq!(
                inspected.state.records[0]["data"]["answer"]["evidence"],
                evidence
            );
        }
    }

    #[test]
    fn unsupported_keyed_answer_is_invalid_and_matching_repeat_succeeds() {
        let (s, c) = setup_fixture();
        let answer = |state, step, value| {
            invoke(
                state,
                &c,
                step,
                NOW,
                ("root", "group.answer.v1"),
                json!({"action":SETUP,"answer":value}),
                Some("answer-key"),
            )
        };
        let first = answer(&s, 1, "dismissed");
        let invalid = answer(&first.state, 2, "retried");
        assert_eq!(invalid.reply["_meta"]["test/reason"], "invalid");
        assert_eq!(
            invalid.reply["structuredContent"]["diagnostics"][0]["ruleId"],
            "PND-009"
        );
        let repeat = answer(&first.state, 3, "dismissed");
        assert_eq!(first.reply["_meta"]["test/outcome"], "succeeded");
        assert_eq!(repeat.reply, first.reply);
        assert!(
            repeat
                .records
                .iter()
                .all(|r| r["type"] != "pending-action-answered")
        );
    }
}
