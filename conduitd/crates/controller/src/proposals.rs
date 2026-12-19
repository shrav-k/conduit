//! PRP-001 through PRP-009. Resolve without reserving, then check every
//! effect as one Interface in the same transition that spends its proof.
use crate::{
    Allocation, Context, Evidence, Request, Result, State, Transition, access,
    authority::ProtectedItem, decision, explain::Rejection, inventory, packages, pending,
    registration, requests,
};
use chrono::DateTime;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
#[path = "proposal_tests.rs"]
mod tests;

pub(super) const PROPOSE: &str = "propose-creation.v1";
pub(super) const APPROVE: &str = "approve-creation.v1";

pub(super) fn handles(op: &Value, c: &Context) -> bool {
    op == &c.qualified(PROPOSE) || op == &c.qualified(APPROVE)
}

fn sponsor_kind(o: &Value) -> bool {
    matches!(o["kind"].as_str(), Some("Fleet" | "Pool"))
        && o.get("spec").is_none()
        && o["state"] != "retired"
}

/// ACC-033 row 0. The route is public. Do not look at an action or its
/// members until the caller and this route have been checked.
pub(super) fn permits_route(
    actor: &Value,
    target: &Value,
    root: &Value,
    management: &Value,
    args: &Value,
) -> bool {
    if target["id"] == management["id"] {
        return actor["id"] == root["id"] && target["state"] != "retired";
    }
    sponsor_kind(target)
        && (actor["kind"] != "Agent"
            || target["kind"] != "Fleet"
            || access::id(&actor["owner"]) == &target["id"])
        && args
            .get("sponsor")
            .is_none_or(|s| s["kind"] == target["kind"] && s["name"] == target["name"])
}

fn creation<'a>(state: &'a State, id: &Value) -> Option<&'a Value> {
    state
        .pending_actions
        .get(id.as_str()?)
        .filter(|entry| entry["action"]["kind"] == "creation" && entry["action"]["id"] == *id)
}

/// The route is an identity, not a reusable local tool name. Check ownership
/// before staleness so a guessed ID cannot disclose the action's state.
pub(super) fn may_edit(state: &State, args: &Value, actor: &Value, path: &Value) -> bool {
    !matches!(
        args["action"].as_str(),
        Some("edit" | "withdraw" | "status")
    ) || !args["proposalId"].is_string()
        || creation(state, &args["proposalId"]).is_some_and(|entry| {
            entry["proposer"] == actor["id"]
                && entry["route"] == path["id"]
                && entry["target"] == path["target"]
        })
}

fn failure(reason: &'static str, rule: &str, text: &str) -> Rejection {
    let mut rejection = Rejection::new(reason, rule);
    rejection.diagnostics = Some(json!([{
        "ruleId":rule, "level":"error",
        "message":{"text": format!("Creation proposal reports {reason} under {rule}. {text} Nothing changed.")}
    }]));
    rejection
}

fn future(end: &Value, now: &str) -> bool {
    matches!((end.as_str().and_then(|s| DateTime::parse_from_rfc3339(s).ok()),
              DateTime::parse_from_rfc3339(now)), (Some(end), Ok(now)) if end > now)
}

/// Each authored document with `from` produces one top-level object in
/// document order. Exclude templates, nested objects and generated defaults
/// to recover that same sequence and its original zero-based positions.
fn member_indices(documents: &[Value], members: &[Value]) -> BTreeMap<usize, usize> {
    let mut authored: Vec<_> = documents
        .iter()
        .enumerate()
        .filter(|(_, doc)| doc.get("from").is_some())
        .collect();
    authored.sort_by_key(|(_, d)| registration::document_order(d));
    let resolved = members.iter().enumerate().filter(|(_, o)| {
        o.get("spec").is_none()
            && o.get("nested").is_none()
            && o["provenance"]["cause"] != "default"
    });
    authored
        .into_iter()
        .zip(resolved)
        .map(|((i, _), (j, _))| (i, j))
        .collect()
}

struct Terms {
    interfaces: Vec<Value>,
    openings: Vec<Value>,
}

fn validate_terms(
    state: &State,
    args: &Value,
    sponsor: &Value,
    members: &[Value],
    now: &str,
) -> std::result::Result<Terms, Rejection> {
    if !members.iter().any(|m| {
        m.get("spec").is_none()
            && matches!(m["kind"].as_str(), Some("Pool" | "Resource" | "Interface"))
    }) {
        return Err(failure(
            "invalid",
            "PRP-002",
            "The submission makes no Pool, Resource or Interface.",
        ));
    }
    let index = member_indices(args["documents"].as_array().unwrap(), members);
    let named = |term: &Value| {
        let position = usize::try_from(term["document"].as_u64()?).ok()?;
        members.get(*index.get(&position)?)
    };
    let mut covered = BTreeSet::new();
    let mut interfaces = Vec::new();
    for term in args["interfaces"].as_array().into_iter().flatten() {
        let local = named(term)
            .filter(|o| o["kind"] == "Interface")
            .and_then(|o| o["id"].as_str())
            .filter(|id| covered.insert(*id));
        let steward = state.objects.iter().find(|o| {
            o["kind"] == "Interface"
                && o.get("spec").is_none()
                && o["state"] != "retired"
                && o["name"] == term["steward"]
        });
        let invalid = || {
            failure(
                "invalid",
                "PRP-006",
                "Name each Interface once with a live steward, a future invitation expiry and a Fleet sponsor for a fleet-scoped lifetime.",
            )
        };
        let local = local.ok_or_else(invalid)?;
        let steward = steward.ok_or_else(invalid)?;
        if (term["lifetime"] == "fleet-scoped" && sponsor["kind"] != "Fleet")
            || !future(&term["invitation"]["expiry"], now)
        {
            return Err(invalid());
        }
        interfaces.push(json!({"local":local,"steward":steward["id"],
            "lifetime":term["lifetime"],"invitation":term["invitation"]}));
    }
    if members.iter().any(|o| {
        o["kind"] == "Interface"
            && o.get("spec").is_none()
            && o["id"].as_str().is_none_or(|id| !covered.contains(id))
    }) {
        return Err(failure(
            "invalid",
            "PRP-006",
            "Each new Interface needs a steward, lifetime and invitation.",
        ));
    }
    let mut seen = BTreeSet::new();
    let mut openings = Vec::new();
    for term in args["openings"].as_array().into_iter().flatten() {
        let grant = named(term).and_then(|o| match term.get("nested") {
            Some(name) => members
                .iter()
                .find(|m| m["nested"]["parent"] == o["id"] && m["nested"]["name"] == *name),
            None => Some(o),
        });
        let Some(path) = grant.filter(|o| {
            o["kind"] == "Conduit"
                && o["open"] == false
                && o["id"].as_str().is_some_and(|id| seen.insert(id))
        }) else {
            return Err(failure(
                "invalid",
                "PRP-003",
                "Each opening must name a distinct declared Conduit in the submission.",
            ));
        };
        let mut opening = json!({"local":path["id"]});
        if let Some(end) = term.get("expires") {
            if !future(end, now) {
                return Err(failure(
                    "invalid",
                    "ACC-061",
                    "A new grant must end in the future.",
                ));
            }
            opening["expires"] = end.clone();
        }
        openings.push(opening);
    }
    Ok(Terms {
        interfaces,
        openings,
    })
}

/// Only this transition can replace an action. No path from this value to
/// registration exists. Application needs the separate confirmed operation.
pub(super) struct Change {
    previous: Option<String>,
    replacement: Option<Value>,
    status: Option<Value>,
}

pub(super) fn prepare(
    state: &State,
    route: &Value,
    evidence: &Evidence,
    values: &mut Vec<Value>,
    c: &Context,
) -> Result<std::result::Result<Change, Rejection>> {
    let args = &route["arguments"];
    let previous = args["proposalId"].as_str().map(str::to_owned);
    let current = creation(state, &args["proposalId"]);
    let stale = previous.is_some()
        && current.is_none_or(|entry| {
            entry["revision"] != args["revision"]
                || entry["action"].get("answer").is_some()
                || !pending::is_raised_at(&entry["action"], &evidence.time)
        });
    let conflict = || {
        failure(
            "conflict",
            "PRP-007",
            "This revision is no longer pending. Refresh the proposal.",
        )
    };
    if access::object_by_id(state, &route["conduit"])
        .is_none_or(|p| !access::unexpired(p, &evidence.time))
    {
        return Ok(Err(Rejection::new("refused", "ACC-001")));
    }
    if args["action"] == "status" {
        let Some(entry) = current.filter(|e| e["revision"] == args["revision"]) else {
            return Ok(Err(conflict()));
        };
        let answer = &entry["action"]["answer"];
        let mut status = json!({"proposalId":args["proposalId"],"revision":entry["revision"],"expiry":entry["action"]["expiry"],
            "state":answer["value"].as_str().unwrap_or("pending")});
        if let Some(reason) = answer.get("reason") {
            status["reason"] = reason.clone();
        }
        return Ok(Ok(Change {
            previous: None,
            replacement: None,
            status: Some(status),
        }));
    }
    if args["action"] == "withdraw" {
        return Ok(if stale {
            Err(conflict())
        } else {
            Ok(Change {
                previous,
                replacement: None,
                status: None,
            })
        });
    }
    let target = access::object_by_id(state, &route["target"]).ok_or("proposal target absent")?;
    let sponsor = match args.get("sponsor") {
        Some(reference) => {
            let Some(sponsor) = access::object(state, reference).filter(|o| sponsor_kind(o)) else {
                return Ok(Err(failure(
                    "invalid",
                    "PRP-002",
                    "Name a live sponsoring Pool or Fleet.",
                )));
            };
            sponsor
        }
        None => target,
    };
    let project = packages::Project {
        documents: args["documents"]
            .as_array()
            .ok_or("proposal documents absent")?
            .clone(),
        manifest: args.get("manifest").cloned(),
        directory: None,
    };
    let protected = || {
        failure(
            "unavailable",
            "PRP-003",
            "The protected value preview is unavailable. Keep the prior value.",
        )
    };
    let private = registration::protected_inputs(state, &project, c);
    if (private || args.get("replaceValue").is_some())
        && !state.trust.active().is_ok_and(|a| {
            route["consumer"] == a.root
                && route["caller"] == a.root
                && route["client"]["id"].is_string()
        })
    {
        return Ok(Err(protected()));
    }
    let mut base;
    let prior = if let Some(id) = args.get("replaceValue") {
        let Some(o) = predecessor(state, id, c) else {
            return Ok(Err(changed()));
        };
        Some(inventory::object(o))
    } else {
        None
    };
    let state = if let Some(old) = &prior {
        base = state.clone();
        base.objects.retain(|o| o["id"] != old["id"]);
        &base
    } else {
        state
    };
    let request = Request {
        sender: route["consumer"]
            .as_str()
            .ok_or("proposal sender absent")?
            .into(),
        caller: route["caller"]
            .as_str()
            .ok_or("proposal caller absent")?
            .into(),
        conduit: route["conduit"]
            .as_str()
            .ok_or("proposal route absent")?
            .into(),
        target: target["id"]
            .as_str()
            .ok_or("proposal target ID absent")?
            .into(),
        operation: c.qualified(PROPOSE),
    };
    // Local references have no allocation in the installation. Use the
    // canonical traversal for both generated and authored objects.
    let local = Evidence {
        ids: (0..evidence.ids.len())
            .map(|i| format!("local-{i}"))
            .collect(),
        ..evidence.clone()
    };
    let digest = packages::project_digest(&project)?;
    let mut members = match registration::preview(state, project, &local, &request, c)? {
        Ok(members) => members,
        Err(rejection) if access::management(state, "root", c)?["id"] != route["consumer"] => {
            // Registration diagnostics can name other objects or quote held inputs.
            return Ok(Err(failure(
                rejection.reason,
                &rejection.rule,
                "The submission cannot be resolved. Check the documents and their references.",
            )));
        }
        Err(rejection) => return Ok(Err(rejection)),
    };
    let has_private = members
        .iter()
        .any(|o| o["type"] == c.qualified("value.v1") || o.get("_value_sources").is_some());
    if private || has_private || prior.is_some() {
        if !private
            || !has_private
            || prior.as_ref().is_some_and(|p| {
                !members
                    .iter()
                    .any(|m| m["type"] == c.qualified("value.v1") && m["name"] == p["name"])
            })
        {
            return Ok(Err(protected()));
        }
        // A filled input also has an exact private preview, even when
        // its source was registered in an earlier creation (OBJ-010).
        for member in &members {
            if let Some(sources) = member["_value_sources"].as_object() {
                for (pointer, source) in sources {
                    let Some(held) = access::object_by_id(state, source) else {
                        return Ok(Err(protected()));
                    };
                    values.push(
                        json!({"effect":"fill-value","source":inventory::object(held),
                        "revision":held["revision"],"value":held["config"]["value"],
                        "member":member["id"],"destination":pointer}),
                    );
                }
            }
        }
        let mut trial = state.clone();
        trial.objects.extend_from_slice(&members);
        for m in members
            .iter()
            .filter(|m| m["type"] == c.qualified("value.v1"))
        {
            let mut part = crate::confirmation::value_part(state, &trial, m)?;
            if let Some(p) = &prior {
                part["predecessor"] = p.clone();
            }
            values.push(part);
        }
    }
    let Terms {
        interfaces: mut invitations,
        openings,
    } = match validate_terms(state, args, sponsor, &members, &evidence.time) {
        Ok(terms) => terms,
        Err(rejection) => return Ok(Err(rejection)),
    };
    if stale {
        return Ok(Err(conflict()));
    }
    for binding in &mut invitations {
        let Some(authority) = state.trust.active().ok() else {
            return Ok(Err(failure(
                "unavailable",
                "PRP-006",
                "Invitation issuance requires a founded controller.",
            )));
        };
        binding["installation"] = json!(authority.controller);
    }
    let mut references: BTreeSet<String> = invitations
        .iter()
        .filter_map(|v| v["steward"].as_str().map(str::to_owned))
        .collect();
    if members.iter().any(has_configuration) {
        let all: Vec<_> = state.objects.iter().chain(&members).cloned().collect();
        for member in members.iter().filter(|o| has_configuration(o)) {
            references.extend(registration::object_references(member, &all, c)?);
        }
    }
    let mut defaults = Vec::new();
    for member in &mut members {
        if member["provenance"]["cause"] == "default" {
            defaults.push(member["id"].clone());
        }
        for name in [
            "owner", "consumer", "target", "machine", "host", "from", "runtime",
        ] {
            if let Some(id) = member.get(name).map(access::id).and_then(Value::as_str) {
                references.insert(id.to_owned());
            }
        }
        // Hold the exact selected package and template context without
        // retaining a copy of the full installation catalog for each object.
        hold_resolution(member)?;
    }
    references.extend([request.conduit, request.sender, request.target]);
    references.insert(sponsor["id"].as_str().ok_or("sponsor ID absent")?.into());
    let pins: BTreeMap<_, _> = state
        .objects
        .iter()
        .filter(|o| o["id"].as_str().is_some_and(|s| references.contains(s)))
        .map(|o| (o["id"].as_str().unwrap(), &o["revision"]))
        .collect();
    let expiry = pending::week_after(&evidence.time).ok_or("proposal expiry out of range")?;
    let revision = evidence
        .revisions
        .first()
        .filter(|r| !r.is_empty())
        .ok_or("exhausted proposal revisions")?;
    let entry = json!({
        "action":{"kind":"creation","subject":[inventory::object(sponsor)],"evidence":[], "expiry":expiry},
        "revision":revision,"proposer":route["consumer"],"route":route["conduit"],"target":route["target"],
        "private":private,"predecessor":prior,"submission":args,"projectDigest":digest,"members":members,"references":pins,
        "defaults":defaults,"openings":openings,"interfaces":invitations,
        "resolvedAt":evidence.time, "suffixes":evidence.suffixes,
        "revisions":evidence.revisions.iter().take(members.len()).collect::<Vec<_>>()
    });
    Ok(Ok(Change {
        previous,
        replacement: Some(entry),
        status: None,
    }))
}

pub(super) fn execute(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    change: Change,
) -> Result<()> {
    if let Some(status) = change.status {
        return requests::finish(t, a, c, i, "succeeded", status, json!([]), None);
    }
    let invocation = &t.state.invocations[i].clone();
    let mut output = Value::Null;
    let mut voided = None;
    if let Some(id) = &change.previous {
        let entry = t
            .state
            .pending_actions
            .get_mut(id)
            .ok_or("proposal disappeared before change")?;
        if entry["action"].get("answer").is_some()
            || !pending::is_raised_at(&entry["action"], &a.evidence.time)
            || entry["revision"] != invocation["arguments"]["revision"]
        {
            return Err("proposal changed after preflight".into());
        }
        entry["action"]["answer"] =
            pending::invocation_answer("void", invocation, &a.evidence.time);
        let action = entry["action"].clone();
        if entry["private"] == true {
            t.state.trust.active_mut()?.protected.remove(id);
        }
        output = json!({"proposalId":id,"revision":entry["revision"],"expiry":entry["action"]["expiry"],"state":"void"});
        crate::feed::pending(&t.state, &mut t.feed, &action, &invocation["sender"], true);
        voided = Some(action);
    }
    if let Some(mut entry) = change.replacement {
        entry["raisedBy"] = invocation["id"].clone();
        // A purge can trim pending-added before expiry. Keep the original
        // Fleet ID with the proposal, outside the public action.
        if let Some(fleet) = pending::agent_fleet(&t.state, &entry["proposer"]) {
            entry["proposerFleet"] = json!(fleet);
        }
        if let Some(client) = invocation.get("client") {
            entry["client"] = client.clone();
        }
        let id = a.next(&mut t.state)?;
        entry["action"]["id"] = json!(id);
        for term in entry["interfaces"].as_array_mut().unwrap() {
            term["commitment"] = json!(packages::document_digest(
                &json!({"proposal":id,"term":term})
            )?);
        }
        output = json!({"proposalId":id,"revision":entry["revision"],"expiry":entry["action"]["expiry"],"state":"pending"});
        if entry["private"] == true {
            let proof = invocation["approvalId"]
                .as_str()
                .ok_or("ACC-057: missing private value confirmation")?;
            entry["valueApproval"] = json!(proof);
            let item = ProtectedItem::Creation {
                submission: entry["submission"].take(),
                members: entry["members"].take(),
            };
            t.state
                .trust
                .active_mut()?
                .protected
                .insert(id.clone(), vec![item]);
            t.state.invocations[i]["arguments"] =
                json!({"action":invocation["arguments"]["action"]});
        }
        crate::feed::pending(
            &t.state,
            &mut t.feed,
            &entry["action"],
            &entry["proposer"],
            false,
        );
        t.state.pending_actions.insert(id, entry);
    }
    if let Some(action) = voided {
        pending::record_answer(t, a, c, &action)?;
    }
    t.decisions.push(decision(
        "record-creation-proposal",
        &["PRP-002", "PRP-003", "PRP-007", "PND-001", "PND-012"],
        &["DL19"],
        json!({"state":output["state"]}),
        vec![
            output["proposalId"]
                .as_str()
                .ok_or("missing proposal ID")?
                .to_owned(),
        ],
    ));
    requests::finish(t, a, c, i, "succeeded", output, json!([]), None)
}

pub(super) fn expire(t: &mut Transition, now: &str, c: &Context) -> Result<()> {
    let Ok(time) = DateTime::parse_from_rfc3339(now) else {
        return Ok(());
    };
    let mut expired = Vec::new();
    for entry in t.state.pending_actions.values_mut() {
        let action = &mut entry["action"];
        if action["kind"] == "creation"
            && action.get("answer").is_none()
            && let Some(deadline) = action["expiry"].as_str()
            && DateTime::parse_from_rfc3339(deadline).is_ok_and(|end| time >= end)
        {
            action["answer"] = pending::expired_answer(action);
            if let (Ok(a), Some(id)) = (t.state.trust.active_mut(), action["id"].as_str()) {
                a.protected.remove(id);
            }
            let action = action.clone();
            let scope = entry.get("proposerFleet").unwrap_or(&entry["proposer"]);
            expired.push((action, scope.clone()));
        }
    }
    if expired.is_empty() {
        return Ok(());
    }
    // Recovery may have no request IDs and any number of expired proposals.
    // Record the observation now, keeping the actual deadline in the answer.
    let evidence = Evidence {
        time: now.into(),
        ids: expired
            .iter()
            .map(|(action, _)| inventory::derived_id("creation-expiry", &action["id"]))
            .collect(),
        revisions: vec![],
        suffixes: vec![],
        state_bytes: None,
    };
    let mut allocation = Allocation {
        evidence: &evidence,
        cursor: 0,
    };
    for (action, scope) in expired {
        crate::feed::pending(&t.state, &mut t.feed, &action, &scope, true);
        pending::record_answer(t, &mut allocation, c, &action)?;
    }
    Ok(())
}

// Catalogs and compiled implementation tables can include the complete
// schema of every offered operation. Bind their canonical digests in the
// review, alongside the visible authored terms, effective inputs and versions.
fn hold_resolution(member: &mut Value) -> Result<()> {
    for (field, digest) in [
        ("held", "heldDigest"),
        ("resolved_implementations", "implementationsDigest"),
    ] {
        if let Some(doc) = member.as_object_mut().unwrap().remove(field) {
            member[digest] = json!(packages::document_digest(&doc)?);
        }
    }
    Ok(())
}

fn has_configuration(member: &Value) -> bool {
    member.get("spec").is_none() && matches!(member["kind"].as_str(), Some("Resource" | "Agent"))
}

pub(super) fn requires_approval(o: &Value) -> bool {
    o.get("spec").is_none() && matches!(o["kind"].as_str(), Some("Interface" | "Pool" | "Resource"))
}

fn limits<'a>(path: &'a Value, op: &str) -> Option<&'a Value> {
    path["operationLimits"]
        .get(op)
        .or_else(|| path["operations"].get(op))
}

pub(super) fn kind_only(path: &Value, op: &str) -> bool {
    limits(path, op)
        .is_some_and(|l| l.as_object().is_some_and(|m| m.len() == 1) && l["when"].is_string())
}

fn permits_kind(path: &Value, op: &str, kind: &Value) -> bool {
    if crate::grants::restriction(path, op).is_none() {
        return true;
    }
    if !kind_only(path, op) {
        return false;
    }
    let mut env = cel::Env::stdlib();
    env.set_options(cel::RuntimeOptions::default().with_max_iterations(1000));
    let mut vars = cel::Context::default();
    if vars.add_variable("args", json!({"kind":kind})).is_err() {
        return false;
    }
    env.compile(limits(path, op).unwrap()["when"].as_str().unwrap())
        .is_ok_and(|p| p.execute(&vars) == Ok(cel::Value::Bool(true)))
}

fn candidates<'a>(
    s: &'a State,
    actor: &'a Value,
    target: &'a Value,
    op: &'a str,
    at: &'a str,
) -> impl Iterator<Item = &'a Value> {
    s.objects.iter().filter(move |p| {
        access::open(p)
            && access::id(&p["consumer"]) == actor
            && access::id(&p["target"]) == target
            && access::unexpired(p, at)
            && crate::grants::includes(p, op)
    })
}

fn hidden() -> Rejection {
    Rejection::new("refused", "PRP-004")
}

fn identity(actor: &Value, client: &Value) -> Option<access::Identity> {
    Some(access::Identity::Object {
        id: actor.as_str()?.into(),
        client: if client.is_object() {
            Some(serde_json::from_value(client.clone()).ok()?)
        } else {
            None
        },
    })
}

fn query(identity: access::Identity, p: &Value, op: &str, args: Value) -> access::AccessRequest {
    access::AccessRequest {
        identity,
        tool: format!("{}.{op}", p["local_name"].as_str().unwrap_or_default()),
        arguments: args,
        serving: None,
        readable: true,
        authority_readable: true,
        client_capabilities: None,
        sign_in_login: None,
        sign_in_return: None,
    }
}

/// Select one complete access grant. Never combine a bound from one path
/// with an expiry from another. The trial supplies endpoints, never authority.
fn opening(
    s: &State,
    trial: &State,
    c: &Context,
    route: &Value,
    path: &Value,
    term: &Value,
    at: &str,
) -> std::result::Result<Value, Rejection> {
    let target = &access::management(s, "access", c).map_err(|_| hidden())?["id"];
    let actor = &route["consumer"];
    let who = identity(actor, &route["client"]).ok_or_else(hidden)?;
    let op = c.qualified("open.v1");
    let mut routes = candidates(s, actor, target, &op, at).collect::<Vec<_>>();
    routes.sort_by_key(|p| p["id"].as_str());
    let view = access::PublicationView::new(trial, c);
    let mut ceiling = false;
    for p in routes {
        let req = query(
            who.clone(),
            p,
            "open.v1",
            json!({"conduit":{"kind":"Conduit","name":path["name"]}}),
        );
        let Ok(v) = access::evaluate(trial, &view, &req, c, true) else {
            continue;
        };
        if v.reason.is_some() || v.route["conduit"] != p["id"] {
            continue;
        }
        if crate::lifecycle::preflight(trial, &v.route, c)
            .map_err(|_| hidden())?
            .is_some()
        {
            return Err(hidden());
        }
        let root = s.trust.active().is_ok_and(|a| *actor == a.root);
        let parse = |v: &Value| {
            v.as_str()
                .and_then(|x| DateTime::parse_from_rfc3339(x).ok())
                .map(|x| x.to_utc())
        };
        if crate::confirmation::Requirement::default()
            .with(crate::confirmation::Effect::Grant {
                root,
                sensitive: true,
                expires: parse(&term["expires"]),
                ceiling: parse(&p["expires"]),
            })
            .is_err()
        {
            ceiling = true;
            continue;
        }
        return Ok(p.clone());
    }
    Err(if ceiling {
        Rejection::new("refused", "ACC-061")
    } else {
        hidden()
    })
}

pub(super) struct Decision {
    request: Request,
    pub(super) terms: Value,
    review: Value,
    opening_routes: BTreeMap<String, Value>,
    entry: Value,
}

fn project(entry: &Value) -> packages::Project {
    let args = &entry["submission"];
    packages::Project {
        documents: args["documents"].as_array().unwrap().clone(),
        manifest: args.get("manifest").cloned(),
        directory: None,
    }
}

fn draws(entry: &Value, ids: Vec<String>, time: &str) -> Result<Evidence> {
    Ok(Evidence {
        time: time.into(),
        ids,
        state_bytes: None,
        suffixes: serde_json::from_value(entry["suffixes"].clone())
            .map_err(|_| "PRP-003: missing generated names")?,
        revisions: serde_json::from_value(entry["revisions"].clone())
            .map_err(|_| "PRP-003: missing member revisions")?,
    })
}

fn predecessor<'a>(s: &'a State, id: &Value, c: &Context) -> Option<&'a Value> {
    access::object_by_id(s, id).filter(|o| {
        o["kind"] == "Resource"
            && o["type"] == c.qualified("value.v1")
            && o["state"] != "retired"
            && crate::retirement::data(s, o).is_none()
            && crate::retirement::preflight(s, o, false).is_none()
            && crate::retirement::closing_conduits(s, id, true)
                .next()
                .is_none()
            && !s
                .invocations
                .iter()
                .any(|v| v["state"] == "in-progress" && v["object"] == *id)
    })
}

fn changed() -> Rejection {
    failure(
        "conflict",
        "PRP-003",
        "The resolved effects have changed. Submit a fresh proposal.",
    )
}

fn grant_terms(path: &Value) -> Value {
    let mut v = path.clone();
    if let Some(m) = v.as_object_mut() {
        m.remove("held");
    }
    v
}

/// Resolve again with the proposal's local draws. The only time-dependent
/// initial status is set at publication. Nothing in this trial is committed.
pub(super) fn decide(
    s: &State,
    route: &Value,
    at: &str,
    c: &Context,
) -> std::result::Result<Decision, Rejection> {
    let args = &route["arguments"];
    let entry = creation(s, &args["proposalId"]).ok_or_else(hidden)?;
    let action = &entry["action"];
    let sponsor = &action["subject"][0];
    let a = s.trust.active().map_err(|_| hidden())?;
    let actor = &route["consumer"];
    let management = access::management(s, "management", c).map_err(|_| hidden())?;
    let root = *actor == a.root;
    if *actor != route["caller"]
        || (!root && route["target"] == management["id"])
        || (route["target"] != sponsor["id"] && !(root && route["target"] == management["id"]))
        || !identity(actor, &route["client"]).is_some_and(|i| i.is_current(s))
        || access::object_by_id(s, &sponsor["id"]).is_none_or(|o| o["state"] == "retired")
    {
        return Err(hidden());
    }
    let approval = c.qualified(APPROVE);
    let decision = access::object_by_id(s, &route["conduit"]).ok_or_else(hidden)?;
    if !access::open(decision)
        || !access::unexpired(decision, at)
        || !crate::grants::includes(decision, &approval)
        || access::id(&decision["consumer"]) != actor
        || access::id(&decision["target"]) != &route["target"]
        || (crate::grants::restriction(decision, &approval).is_some()
            && !kind_only(decision, &approval))
    {
        return Err(hidden());
    }
    let original = access::object_by_id(s, &entry["route"]).ok_or_else(hidden)?;
    let proposer = access::object_by_id(s, &entry["proposer"]).ok_or_else(hidden)?;
    let who = identity(&entry["proposer"], &entry["client"]).ok_or_else(hidden)?;
    let target = access::object_by_id(s, &entry["target"]).ok_or_else(hidden)?;
    if !who.is_current(s)
        || proposer["state"] == "retired"
        || !access::open(original)
        || !access::unexpired(original, at)
        || !crate::grants::includes(original, &c.qualified(PROPOSE))
        || access::id(&original["consumer"]) != &entry["proposer"]
        || access::id(&original["target"]) != &entry["target"]
        || crate::grants::restriction(original, &c.qualified(PROPOSE)).is_some()
        || !permits_route(
            proposer,
            target,
            access::management(s, "root", c).map_err(|_| hidden())?,
            management,
            &entry["submission"],
        )
    {
        return Err(hidden());
    }
    let register = c.qualified("register.v1");
    let leg = |target: &Value| {
        candidates(s, actor, target, &register, at)
            .filter(|p| crate::grants::restriction(p, &register).is_none())
            .min_by_key(|p| p["id"].as_str())
            .cloned()
            .ok_or_else(hidden)
    };
    let registrar = leg(&management["id"])?;
    let mut paths = BTreeMap::new();
    let mut bind = |p: &Value| {
        paths.insert(p["id"].as_str().unwrap().to_owned(), grant_terms(p));
    };
    for p in [original, decision, &registrar] {
        bind(p)
    }
    let mut materialized = entry.clone();
    if entry["private"] == true {
        let proof = entry["valueApproval"].as_str().ok_or_else(hidden)?;
        if !root
            || a.approvals.get(proof).is_none_or(|p| {
                p.paused
                    || a.keys
                        .get(&p.signer)
                        .is_none_or(|k| a.key_status(k) != "active")
            })
        {
            return Err(hidden());
        }
        if action.get("answer").is_some() {
            return Err(failure(
                "conflict",
                "PRP-007",
                "This proposal already ended.",
            ));
        }
        let Some(
            [
                ProtectedItem::Creation {
                    submission,
                    members,
                },
            ],
        ) = a
            .protected
            .get(action["id"].as_str().unwrap())
            .map(Vec::as_slice)
        else {
            return Err(hidden());
        };
        materialized["submission"] = submission.clone();
        materialized["members"] = members.clone();
    }
    let entry = &materialized;
    let members = entry["members"].as_array().ok_or_else(hidden)?;
    let mut difference = vec![];
    for m in members {
        let mut item = json!({"local":m["id"],"name":m["name"],"kind":m["kind"],"template":m.get("spec").is_some(),"resolved":m});
        if requires_approval(m) {
            let mut routes =
                candidates(s, actor, &route["target"], &approval, at).collect::<Vec<_>>();
            routes.sort_by_key(|p| p["id"].as_str());
            let selected = routes
                .into_iter()
                .find(|p| permits_kind(p, &approval, &m["kind"]))
                .ok_or_else(hidden)?;
            item["approvalRoute"] = selected["id"].clone();
            bind(selected);
        }
        if let Some(login) = crate::login_resource::id(m).and_then(|id| access::object_by_id(s, id))
        {
            bind(&leg(access::id(&login["owner"]))?);
        }
        for field in ["owner", "machine"] {
            if let Some(o) = m.get(field).and_then(|v| access::object_by_id(s, v)) {
                if o["state"] == "retired" {
                    return Err(hidden());
                }
                bind(&leg(&o["id"])?);
            }
        }
        difference.push(item);
    }
    for interface in entry["interfaces"].as_array().ok_or_else(hidden)? {
        if (!root && interface["steward"] != a.root)
            || !crate::authority::live_interface(
                s,
                interface["steward"].as_str().ok_or_else(hidden)?,
            )
        {
            return Err(hidden());
        }
    }
    let request = Request {
        sender: a
            .clients
            .get(route["client"]["id"].as_str().ok_or_else(hidden)?)
            .ok_or_else(hidden)?
            .interface
            .clone(),
        caller: actor.as_str().ok_or_else(hidden)?.into(),
        conduit: registrar["id"].as_str().ok_or_else(hidden)?.into(),
        target: management["id"].as_str().ok_or_else(hidden)?.into(),
        operation: register.clone(),
    };
    // After current access checks, a terminal action can only replay its
    // original receipt. Pins constrain a new decision (PRP-003, PRP-007).
    if action.get("answer").is_some()
        || !pending::is_raised_at(action, at)
        || args["revision"] != entry["revision"]
    {
        return Err(failure(
            "conflict",
            "PRP-007",
            "This revision is no longer pending. Refresh the proposal.",
        ));
    }
    let mut references = vec![];
    for (id, revision) in entry["references"].as_object().ok_or_else(hidden)? {
        if access::object_by_id(s, &json!(id))
            .is_none_or(|o| o["revision"] != *revision || o["state"] == "retired")
        {
            return Err(changed());
        }
        references.push(json!({"id":id,"revision":revision}));
    }
    if entry["interfaces"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| !future(&i["invitation"]["expiry"], at))
    {
        return Err(failure(
            "conflict",
            "PRP-006",
            "An invitation expired. Request a new invitation.",
        ));
    }
    let mut trial = Transition::empty(s.clone());
    if let Some(id) = entry["predecessor"].get("id") {
        let old = predecessor(s, id, c).ok_or_else(changed)?;
        if old["name"] != entry["predecessor"]["name"] {
            return Err(changed());
        }
        for (target, name) in [
            (access::id(&old["owner"]), "retire.v1"),
            (
                &access::management(s, "access", c).map_err(|_| hidden())?["id"],
                "lift.v1",
            ),
        ] {
            let op = c.qualified(name);
            bind(
                candidates(s, actor, target, &op, at)
                    .filter(|p| {
                        crate::grants::restriction(p, &op).is_none()
                            && access::bound(p, c).is_none()
                    })
                    .min_by_key(|p| p["id"].as_str())
                    .ok_or_else(hidden)?,
            );
        }
        trial.state.objects.retain(|o| o["id"] != *id);
    }
    let first = trial.state.objects.len();
    let local = draws(
        entry,
        (0..(members.len() * 6 + 16))
            .map(|i| format!("local-{i}"))
            .collect(),
        entry["resolvedAt"].as_str().ok_or_else(changed)?,
    )
    .map_err(|_| changed())?;
    if let Some(r) = registration::approved(&mut trial, project(entry), &local, &request, c)
        .map_err(|_| changed())?
    {
        return Err(if r.reason == "refused" {
            hidden()
        } else {
            changed()
        });
    }
    let made = &trial.state.objects[first..];
    if made.len() != members.len() {
        return Err(changed());
    }
    for (current, held) in made.iter().zip(members) {
        let mut actual = current.clone();
        hold_resolution(&mut actual).map_err(|_| changed())?;
        if actual != *held {
            return Err(changed());
        }
    }
    let mut opening_routes = BTreeMap::new();
    for term in entry["openings"].as_array().ok_or_else(hidden)? {
        let path = made
            .iter()
            .find(|p| p["id"] == term["local"])
            .ok_or_else(changed)?;
        let selected = opening(s, &trial.state, c, route, path, term, at)?;
        if term.get("expires").is_some_and(|end| !future(end, at)) {
            return Err(failure(
                "invalid",
                "ACC-061",
                "A requested opening has expired.",
            ));
        }
        bind(&selected);
        opening_routes.insert(
            term["local"].as_str().unwrap().into(),
            selected["id"].clone(),
        );
    }
    let mut proposed = json!({"proposalId":action["id"],"revision":entry["revision"],"proposer":inventory::object(proposer),
        "sponsor":sponsor,"expiry":action["expiry"],"cause":entry["raisedBy"],"route":entry["route"],"documents":entry["submission"]["documents"]});
    if let Some(m) = entry["submission"].get("manifest") {
        proposed["manifest"] = m.clone();
    }
    if entry["private"] == true {
        // A private challenge alone displays the typed inputs. Even a
        // currently eligible reader sees only references in an inbox.
        for doc in proposed["documents"].as_array_mut().unwrap() {
            for field in ["arguments", "spec", "values"] {
                doc.as_object_mut().unwrap().remove(field);
            }
        }
        proposed.as_object_mut().unwrap().remove("manifest");
        for item in &mut difference {
            item["resolved"] = json!({"protected":true});
        }
    }
    let review = json!({"proposedTerms":proposed,"effectiveDifference":{"members":difference,"references":references,
        "defaults":entry["defaults"],"openings":entry["openings"],"interfaces":entry["interfaces"]}});
    let terms = json!({"review":review,"projectDigest":entry["projectDigest"],"proposerClient":entry["client"],
        "registration":registrar["id"],"openingRoutes":opening_routes,"routes":paths,"decisionRoute":route["conduit"]});
    let mut terms = terms;
    if entry["private"] == true {
        terms["protectedPreview"] = json!({"valueApproval":entry["valueApproval"],"documents":entry["submission"],"predecessor":entry["predecessor"],"members":members});
    }
    Ok(Decision {
        request,
        terms,
        review,
        opening_routes,
        entry: materialized,
    })
}

pub(super) fn complete(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    plan: Decision,
) -> Result<()> {
    let v = t.state.invocations[i].clone();
    let args = &v["arguments"];
    let id = args["proposalId"]
        .as_str()
        .ok_or("PRP-007: missing proposal")?;
    let entry = plan.entry;
    let mut output = json!({"proposalId":id,"revision":entry["revision"]});
    if args["action"] == "review" {
        output["state"] = json!("pending");
        output["proposedTerms"] = plan.review["proposedTerms"].clone();
        output["effectiveDifference"] = plan.review["effectiveDifference"].clone();
        return requests::finish(t, a, c, i, "succeeded", output, json!([]), None);
    }
    let now = &a.evidence.time;
    let mut answer = if args["action"] == "reject" {
        let mut answer = pending::invocation_answer("rejected", &v, now);
        answer["reason"] = args["reason"].clone();
        answer
    } else {
        let proof = v["approvalId"]
            .as_str()
            .ok_or("CNF-001: missing creation proof")?;
        if let Some(old) = entry["predecessor"].get("id") {
            let previous = predecessor(&t.state, old, c)
                .ok_or("PRP-003: predecessor changed")?
                .clone();
            let stone = inventory::make(t, c, &previous, &v, now, json!({"invocation":v["id"]}))?
                .ok_or("PRP-005: value tombstone absent")?;
            requests::record(
                t,
                a,
                c,
                "object-change",
                json!({"target":old,"action":"retired","invocation":v["id"],"proposalId":id,"approvalId":proof}),
            )?;
            crate::retirement::confirm(t, a, c, i, old)?;
            t.state.tombstones.remove(stone.as_str().unwrap());
        }
        let evidence = draws(&entry, a.evidence.ids[a.cursor..].to_vec(), now)?;
        let first = t.state.objects.len();
        let start = t.records.len();
        if registration::approved(t, project(&entry), &evidence, &plan.request, c)?.is_some() {
            return Err("PRP-005: registration changed before commit".into());
        }
        while a
            .evidence
            .ids
            .get(a.cursor)
            .is_some_and(|id| t.state.allocated_ids.contains(id))
        {
            a.cursor += 1
        }
        let members = entry["members"].as_array().unwrap();
        if t.state.objects.len() != first + members.len() {
            return Err("PRP-005: inconsistent creation membership".into());
        }
        let mut ids = BTreeMap::new();
        let mut grants = vec![];
        let mut invitations = vec![];
        for (held, made) in members.iter().zip(&mut t.state.objects[first..]) {
            if ["kind", "name", "revision"]
                .iter()
                .any(|k| held[k] != made[k])
            {
                return Err("PRP-005: inconsistent local reference".into());
            }
            let local = held["id"].as_str().unwrap();
            ids.insert(local, made["id"].clone());
            if let Some(term) = entry["interfaces"]
                .as_array()
                .unwrap()
                .iter()
                .find(|m| m["local"] == local)
            {
                made["steward"] = term["steward"].clone();
                made["lifetime"] = term["lifetime"].clone();
                if term["lifetime"] == "fleet-scoped" {
                    made["fleet"] = entry["action"]["subject"][0]["id"].clone();
                }
                if let Some(peer) = term["invitation"].get("peer") {
                    made["peer"] = peer.clone();
                }
                invitations.push(json!({"interface":made["id"],"reference":term["commitment"],"expiry":term["invitation"]["expiry"]}));
            }
            if let Some(p) = plan.opening_routes.get(local) {
                made["open"] = json!(true);
                made["state"] = json!("ready");
                made["provenance"] = json!({"actor":v["caller"],"sentBy":v["sender"],"invocation":v["id"],"openedThrough":[p]});
                if let Some(end) = entry["openings"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|o| o["local"] == local)
                    .and_then(|o| o.get("expires"))
                {
                    made["expires"] = end.clone();
                }
            }
            if access::open(made) {
                let mut line = json!({"id":made["id"],"state":"ready"});
                if let Some(end) = made.get("expires") {
                    line["expires"] = end.clone();
                }
                grants.push(line);
            }
        }
        for record in &mut t.records[start..] {
            let data = &mut record["data"];
            data["invocation"] = v["id"].clone();
            data["client"] = v["client"].clone();
            data["proposalId"] = json!(id);
            data["proposalRevision"] = entry["revision"].clone();
            crate::confirmation::attach_record(data, &v);
        }
        let offset = t.state.records.len() - (t.records.len() - start);
        t.state.records[offset..].clone_from_slice(&t.records[start..]);
        for (local, path) in &plan.opening_routes {
            requests::record(
                t,
                a,
                c,
                "object-change",
                json!({"target":ids[local.as_str()],"caller":v["caller"],
                "consumer":v["sender"],"client":v["client"],"conduit":path,"operation":c.qualified("open.v1"),
                "action":"opened","state":"ready","invocation":v["id"],"proposalId":id,"approvalId":proof}),
            )?;
        }
        let approval = t
            .state
            .trust
            .active_mut()?
            .approvals
            .get_mut(proof)
            .ok_or("CNF-001: unspent creation proof")?;
        for line in &grants {
            approval
                .grants
                .insert(line["id"].as_str().unwrap().into(), now.clone());
        }
        output["objects"] = t.reply["objects"].take();
        output["grants"] = json!(grants);
        output["invitations"] = json!(invitations);
        let mut answer = pending::invocation_answer("applied", &v, now);
        answer["approvalId"] = json!(proof);
        let saved = t.state.pending_actions.get_mut(id).unwrap();
        saved["published"] = json!(ids);
        saved["grants"] = output["grants"].clone();
        saved["invitations"] = output["invitations"].clone();
        saved["openingRoutes"] = json!(plan.opening_routes);
        answer
    };
    if entry["private"] == true {
        t.state.trust.active_mut()?.protected.remove(id);
    }
    output["state"] = answer["value"].clone();
    answer["client"] = v["client"]["id"].clone();
    answer["route"] = v["conduit"].clone();
    answer["revision"] = entry["revision"].clone();
    let action = &mut t.state.pending_actions.get_mut(id).unwrap()["action"];
    action["answer"] = answer;
    let decided = action.clone();
    crate::feed::pending(&t.state, &mut t.feed, &decided, &entry["proposer"], true);
    pending::record_answer(t, a, c, &decided)?;
    t.decisions.push(decision(
        "decide-creation",
        &[
            "PRP-004", "PRP-005", "PRP-006", "PRP-007", "PRP-009", "PND-020",
        ],
        &[],
        json!({"state":output["state"]}),
        vec![id.into()],
    ));
    requests::finish(t, a, c, i, "succeeded", output, json!([]), None)
}

/// PND-002 and IFC-079. Recompute eligibility, including the effect rights,
/// before counting an item or exposing its authorized review.
pub(super) fn inbox(
    s: &State,
    c: &Context,
    holder: &Value,
    action: &Value,
    at: &str,
) -> Option<Value> {
    if action.get("answer").is_some() || !pending::is_raised_at(action, at) {
        return None;
    }
    let entry = creation(s, &action["id"])?;
    let a = s.trust.active().ok()?;
    let (client, record) = a
        .clients
        .iter()
        .find(|(_, r)| r.interface == holder["id"] && a.client_status(r) == "active")?;
    let mut answers = vec![];
    let mut review = None;
    for p in s.objects.iter().filter(|p| {
        access::open(p)
            && access::id(&p["consumer"]) == &holder["id"]
            && crate::grants::includes(p, &c.qualified(APPROVE))
    }) {
        let route = json!({"consumer":holder["id"],"caller":holder["id"],"client":{"id":client,"name":record.name},
            "target":access::id(&p["target"]),"conduit":p["id"],
            "arguments":{"proposalId":action["id"],"revision":entry["revision"],"action":"review"}});
        if let Ok(plan) = decide(s, &route, at, c) {
            review.get_or_insert(plan.review);
            answers.push(json!({"operation":APPROVE,"route":p["local_name"],"allowedAnswers":["approve","reject"]}));
        }
    }
    let phase = if a
        .keys
        .values()
        .any(|k| k.interface == holder["id"] && a.key_status(k) == "active")
    {
        "pending"
    } else {
        "awaiting-enrollment"
    };
    Some(
        json!({"id":action["id"],"kind":"creation","expiry":action["expiry"],"state":phase,"answers":answers,"review":review?}),
    )
}
