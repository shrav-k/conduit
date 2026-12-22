//! Ordered setup parts and Conduit lifecycle. All runner work is an intent; reports are
//! explicit inputs. Pending plans live with their invocation and survive serialization.
use crate::instances::{self, Cause, Event, Observation, Operation, Phase, StopReply};
use crate::{
    Allocation, Context, Evidence, Result, State, Transition, access, decision, explain, pending,
    requests, sign_in,
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Report {
    LeaseExpired {
        #[serde(default)]
        provider: Option<String>,
        #[serde(default, rename = "notStarted")]
        not_started: bool,
        #[serde(default, rename = "extensionRejected")]
        extension_rejected: bool,
    },
    EpochRefused,
    PlacementLost {
        placement: Value,
        cause: Option<instances::LaunchBlock>,
    },
    StartInstance {
        instance: Option<String>,
        object: String,
        machine: String,
        outcome: String,
        #[serde(rename = "providerId")]
        provider_id: Option<String>,
        url: Option<String>,
    },
    InspectInstance {
        instance: String,
        object: String,
        machine: String,
        state: String,
        #[serde(rename = "providerId")]
        provider_id: Option<String>,
    },
    StopInstance {
        instance: String,
        object: String,
        machine: String,
        outcome: String,
    },
    ProviderReply {
        record: Value,
        observation: Option<Value>,
        bridge: Option<String>,
    },
    #[serde(skip_deserializing)]
    InspectRun {
        state: String,
    },
    #[serde(skip_deserializing)]
    Run {
        outcome: String,
        #[serde(default)]
        url: Option<String>,
        #[serde(default)]
        operation: Option<String>,
        #[serde(default, rename = "extensionRejected")]
        extension_rejected: bool,
    },
    #[serde(skip_deserializing)]
    Stop {
        outcome: String,
        #[serde(default, rename = "extensionRejected")]
        extension_rejected: bool,
    },
    ProviderCallReady {
        operation: String,
        #[serde(default)]
        placement: Value,
    },
    ProviderDiscoveryUnavailable {
        operation: String,
    },
    ProviderCallUnavailable {
        operation: String,
    },
    ProviderRunRefused {
        operation: String,
        message: String,
    },
}
pub(crate) fn handles(op: &str, c: &Context) -> bool {
    [
        "retire.v1",
        "unregister.v1",
        "set-up.v1",
        "open.v1",
        "close.v1",
        "lift.v1",
    ]
    .iter()
    .any(|n| op == c.qualified(n))
}
fn named<'a>(s: &'a State, route: &Value, c: &Context) -> Option<&'a Value> {
    if route["operation"] == c.qualified("lift.v1") {
        return access::object(s, &route["target"]);
    }
    let key = if route["operation"] == c.qualified("open.v1")
        || route["operation"] == c.qualified("close.v1")
    {
        "conduit"
    } else {
        "object"
    };
    let value = &route["arguments"][key];
    // A bare conduit name has a fixed family.
    if key == "conduit" && value.is_string() {
        s.objects
            .iter()
            .find(|o| o["kind"] == "Conduit" && o["name"] == *value)
    } else {
        access::object(s, value)
    }
}
pub(crate) fn machine_unready(state: &State, object: &Value) -> Option<String> {
    crate::machines::unready(state, object)
}

pub(crate) fn preflight(
    s: &State,
    route: &Value,
    c: &Context,
) -> Result<Option<(&'static str, &'static str)>> {
    let op = route["operation"].as_str().unwrap_or("");
    if !handles(op, c) {
        return Ok(None);
    }
    if op == c.qualified("lift.v1") {
        return Ok(
            if route["arguments"]["id"]
                .as_str()
                .is_some_and(|id| s.tombstones.contains_key(id))
            {
                None
            } else {
                Some(("invalid", "OPS-029"))
            },
        );
    }
    let o = named(s, route, c).ok_or("authorized lifecycle route has no object")?;
    let setup = op == c.qualified("set-up.v1");
    let retire = op == c.qualified("retire.v1");
    let open = op == c.qualified("open.v1");
    let close = op == c.qualified("close.v1");
    if (setup || retire) && (o.get("spec").is_some() || o["kind"] == "Conduit") {
        return Ok(Some(("invalid", "LIF-032")));
    }
    if setup && o["kind"] == "Machine" {
        return Ok(Some(("invalid", "MCH-023")));
    }
    if (open || close) && (o["kind"] != "Conduit" || o.get("spec").is_some()) {
        return Ok(Some(("invalid", "OPS-029")));
    }
    if route["arguments"]
        .get("expectedId")
        .is_some_and(|id| *id != o["id"])
    {
        return Ok(Some(("conflict", "LIF-037")));
    }
    if setup && o["state"] == "retired" {
        return Ok(Some(("conflict", "LIF-015")));
    }
    if open
        && o["open"] != true
        && !crate::inventory::controller_made(o, c)
        && crate::inventory::matching(s, o).is_some()
    {
        return Ok(Some(("conflict", "LIF-041")));
    }
    if open
        && o["open"] != true
        && ["consumer", "target"]
            .iter()
            .any(|k| access::object(s, &o[k]).is_some_and(|v| v["state"] == "retired"))
    {
        return Ok(Some(("conflict", "CON-031")));
    }
    if retire || op == c.qualified("unregister.v1") {
        if let Some(reason) = crate::retirement::preflight(s, o, !retire) {
            return Ok(Some(reason));
        }
        if !retire && o["revision"] != route["arguments"]["revision"] {
            return Ok(Some(("conflict", "REV-002")));
        }
    }
    if busy(s, &o["id"], None) {
        return Ok(Some(("conflict", "REV-014")));
    }
    // Uncertainty is ordinary unavailability, after expected ID, revision and exclusion.
    if op == c.qualified("unregister.v1") && crate::retirement::data(s, o).is_some() {
        return Ok(Some(("unavailable", "LIF-035")));
    }
    if retire
        && machine_unready(s, o).is_some()
        && !access::object_by_id(s, &o["machine"]).is_some_and(|m| m["state"] == "retired")
    {
        return Ok(Some(("unavailable", "MCH-011")));
    }
    if setup && machine_unready(s, o).is_some() {
        return Ok(Some(("unavailable", "MCH-009")));
    }
    Ok(None)
}
// REV-014 includes the controller's own work. A restart owns the subject
// from inspection through its last report, including any intervening reads.
pub(crate) fn busy(s: &State, object: &Value, except: Option<&Value>) -> bool {
    s.invocations.iter().any(|v| {
        v["state"] == "in-progress"
            && except.is_none_or(|id| v["id"] != *id)
            && (v["object"] == *object
                && (v["management"] == true || v.get("provider_restart").is_some())
                || v["target"] == *object && v["contract"]["spec"].get("changes").is_some())
    })
}
fn cite(t: &mut Transition, action: &str, rules: &[&str], object: &Value) {
    t.decisions.push(decision(
        action,
        rules,
        &[],
        json!({}),
        object.as_str().map(str::to_owned).into_iter().collect(),
    ));
}
fn change(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    subject: &Value,
    action: &str,
    extra: Value,
) -> Result<()> {
    let v = &t.state.invocations[i];
    let mut data = json!({"target":subject,"invocation":v["id"],"caller":v["caller"],"consumer":v["sender"],"conduit":v["conduit"],"operation":v["operation"],"action":action});
    data.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    requests::record(t, a, c, "object-change", data)
}
pub(crate) fn execute(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    approved_open: Option<&Value>,
) -> Result<()> {
    let v = t.state.invocations[i].clone();
    let route = json!({"operation":v["operation"],"arguments":v["arguments"]});
    if v["operation"] == c.qualified("lift.v1") {
        let path = access::object(&t.state, &v["conduit"])
            .ok_or("lift authority absent")?
            .clone();
        let stone = t
            .state
            .tombstones
            .get(v["arguments"]["id"].as_str().ok_or("lift id absent")?)
            .ok_or("lift tombstone absent")?
            .clone();
        t.state.invocations[i]["management"] = json!(true);
        t.state.invocations[i]["lifted_tombstone"] = stone;
        let outputs = crate::inventory::lift(t, &path, &v["caller"], &v["arguments"]["id"], c);
        return requests::finish(t, a, c, i, "succeeded", outputs, json!([]), None);
    }
    let o = named(&t.state, &route, c)
        .ok_or("lifecycle object missing")?
        .clone();
    t.state.invocations[i]["object"] = o["id"].clone();
    t.state.invocations[i]["management"] = json!(true);
    let op = v["operation"].as_str().unwrap();
    if op == c.qualified("retire.v1") || op == c.qualified("unregister.v1") {
        return crate::retirement::execute(t, a, c, i, &o);
    }
    if op == c.qualified("open.v1") {
        if o["open"] != true {
            // CNF-006: record the grant against the setup approval only
            // when the declared opening actually takes effect.
            if v.get("setup_parent").is_some()
                && let Some(id) = v["approvalId"].as_str()
            {
                let approval = t
                    .state
                    .trust
                    .active_mut()?
                    .approvals
                    .get_mut(id)
                    .ok_or("CNF-001: missing approval for the setup opening")?;
                approval.grants.insert(
                    o["id"].as_str().ok_or("CON-004: missing grant ID")?.into(),
                    a.evidence.time.clone(),
                );
            }
            let provenance = match v.get("opening_provenance") {
                Some(p) => p.clone(),
                None => crate::inventory::provenance(&t.state, &v, c)?,
            };
            let object = t
                .state
                .objects
                .iter_mut()
                .find(|v| v["id"] == o["id"])
                .unwrap();
            object["provenance"] = provenance;
            object["open"] = json!(true);
            object["state"] = json!("ready");
            change(t, a, c, i, &o["id"], "opened", json!({"state":"ready"}))?;
        }
        cite(
            t,
            "open-conduit",
            &[
                "ACC-006", "ACC-044", "LIF-041", "CON-023", "LIF-003", "REV-004",
            ],
            &o["id"],
        );
        return requests::finish(t, a, c, i, "succeeded", json!({}), json!([]), None);
    }
    if op == c.qualified("close.v1") {
        let stone = crate::inventory::make(
            t,
            c,
            &o,
            &v,
            &a.evidence.time,
            json!({"invocation":v["id"]}),
        )?;
        if let Some(id) = stone {
            t.state.invocations[i]["access_subject"] =
                t.state.tombstones[id.as_str().unwrap()].clone();
        }
        if let Some(consumer) = t
            .state
            .objects
            .iter_mut()
            .find(|v| v["id"] == *access::id(&o["consumer"]))
        {
            consumer["status"]["closedConduits"][o["id"].as_str().unwrap()] = {
                let mut lost = json!({"name":o["name"]});
                crate::grants::describe(&o, &mut lost);
                lost
            };
        }
        change(
            t,
            a,
            c,
            i,
            &o["id"],
            "closed",
            json!({"state":"retired","shutdown":"confirmed"}),
        )?;
        t.state.objects.retain(|v| v["id"] != o["id"]);
        change(t, a, c, i, &o["id"], "removed", json!({}))?;
        cite(
            t,
            "close-remove-conduit",
            &[
                "CON-008", "CON-011", "CON-014", "LIF-024", "LIF-035", "LIF-019", "ACC-034",
                "IFC-013", "REV-004",
            ],
            &o["id"],
        );
        return requests::finish(t, a, c, i, "succeeded", json!({}), json!([]), None);
    }
    t.state.invocations[i]["setup"] = json!({"phase":"declarations","parts":[],"cursor":0});
    cite(
        t,
        "begin-setup",
        &["LIF-042", "LIF-044", "IMP-002", "REV-004"],
        &o["id"],
    );
    advance_with_open(t, a, c, i, approved_open)
}
fn part(
    t: &mut Transition,
    i: usize,
    name: &str,
    outcome: &str,
    effect: bool,
    optional: bool,
    invocation: Value,
) {
    t.state.invocations[i]["setup"]["parts"].as_array_mut().unwrap().push(json!({"name":name,"outcome":outcome,"effect":effect,"optional":optional,"invocation":invocation}));
}
pub(crate) fn report_sign_in_undone(
    t: &mut Transition,
    object_id: &Value,
    outcome: &str,
    hook: &Value,
    time: &str,
    polling: bool,
) -> Result<()> {
    let object = t
        .state
        .objects
        .iter_mut()
        .find(|o| o["id"] == *object_id)
        .ok_or("sign-out object disappeared")?;
    sign_in::set_sign_in_undone_false(object, outcome, hook, time, polling);
    t.decisions.push(decision(
        "report-sign-in-undone",
        &["LGN-005"],
        &[],
        json!({"object":object_id,"hook":hook}),
        vec![],
    ));
    Ok(())
}

fn setup_outputs(state: &State, object: &Value) -> Value {
    fn children<'a>(state: &'a State, parent: &'a Value) -> impl Iterator<Item = &'a Value> {
        state.objects.iter().filter(move |child| {
            child["nested"]["parent"] == *parent
                && child["nested"]["slot"] == "conduits"
                && child["state"] != "retired"
        })
    }

    fn item(child: &Value) -> Value {
        json!({
            "kind": child["kind"],
            "name": child["name"],
            "id": child["id"],
            "nested": {
                "object": child["nested"]["parent"],
                "name": child["nested"]["name"],
            },
            "state": child["state"],
            "revision": child["revision"],
        })
    }

    let objects: Vec<_> = children(state, object).map(item).collect();
    json!({"objects": objects})
}

fn settle(t: &mut Transition, a: &mut Allocation<'_>, c: &Context, i: usize) -> Result<()> {
    let v = t.state.invocations[i].clone();
    let parts = v["setup"]["parts"].as_array().unwrap();
    let all = parts.iter().all(|p| {
        p["optional"] == true
            || p["outcome"] == "succeeded"
            || (p["name"] == "account" && v["setup"]["accountCounted"].is_string())
    });
    let effect = v["setup"]["run_effect_observed"] == true
        || parts.iter().any(|p| {
            p["effect"] == true && (p["outcome"] == "succeeded" || p["outcome"] == "unknown")
        });
    let outcome = if all {
        "succeeded"
    } else if effect {
        "unknown"
    } else {
        "failed"
    };
    if let Some(object) = t.state.objects.iter_mut().find(|o| o["id"] == v["object"]) {
        if all && object["state"] != "retired" {
            object["state"] = json!("ready");
        }
        object["status"]["setup"] = json!({"invocation":v["id"],"outcome":outcome,"parts":parts});
    }
    t.state.invocations[i]["setup"]["phase"] = json!("ended");
    change(
        t,
        a,
        c,
        i,
        &v["object"],
        "setup-ended",
        json!({"outcome":outcome}),
    )?;
    cite(
        t,
        "settle-setup-parts",
        &[
            "OPS-022", "CON-004", "LIF-003", "LIF-004", "LIF-006", "LIF-027", "REV-004",
        ],
        &v["object"],
    );
    let mut cause = explain::settle_cause(&v, outcome, parts)?;
    // A refused restart is a run-part failure. Preserve OPS-022 and
    // surface the refusal composed for this setup's own disclosure tier.
    for part in parts.iter().filter(|p| p["name"] == "run") {
        let diagnostic = &part["diagnostics"][0];
        if matches!(
            diagnostic["ruleId"].as_str(),
            Some(
                "ACC-001"
                    | "CON-036"
                    | "ACC-039"
                    | "ACC-014"
                    | "ACC-019"
                    | "ACC-034"
                    | "REV-014"
                    | "MCH-011"
                    | "INST-003"
            )
        ) || (v.get("placement").is_some() && diagnostic["ruleId"].is_string())
        {
            cause.get_or_insert_with(Vec::new).push(diagnostic.clone());
        }
    }
    if let Some(sign_out) = v["setup"]["signOut"].as_str() {
        cause.get_or_insert_with(Vec::new).push(explain::outcome_diagnostic(
            &v,
            outcome,
            "LGN-005",
            &format!("The sign-out hook ended {sign_out} after the account check found an account other than the expected one, so sign-in-undone is false and requests to the object other than the parts of sign-in.v1, of a setup and of its retirement report unavailable until an account check finds the expected account or none."),
        )?);
    }
    let outputs = if all {
        setup_outputs(&t.state, &v["object"])
    } else {
        json!({})
    };
    requests::finish(t, a, c, i, outcome, outputs, json!([]), cause)
}
fn request_for(
    state: &State,
    parent: &Value,
    target: &Value,
    operation: &str,
    arguments: Value,
    c: &Context,
) -> Result<Option<(access::AccessRequest, access::Verdict)>> {
    // ACC-033: all candidate evaluations share one call-local view.
    let view = access::PublicationView::new(state, c);
    let mut refused = None;
    let mut paths = view.paths(&parent["sender"]).collect::<Result<Vec<_>>>()?;
    paths.sort_by_key(|p| p["id"].as_str());
    for p in paths {
        if p["target"] != *target {
            continue;
        }
        if !crate::grants::includes(p, operation) {
            continue;
        }
        let local = operation.rsplit_once('#').unwrap().1;
        let request = access::AccessRequest {
            identity: access::Identity::Object {
                id: parent["sender"].as_str().unwrap().into(),
                // ACC-033 and IFC-022 apply to every part. Carry the admission
                // through setup and let access recheck it on the current state.
                client: serde_json::from_value(parent["client"].clone())
                    .map_err(|_| "invalid setup client")?,
            },
            tool: format!("{}.{local}", p["local_name"].as_str().unwrap()),
            arguments: arguments.clone(),
            serving: if parent.get("setup_parent").is_some() {
                parent["authorization_serving"].as_str()
            } else {
                parent["serving"].as_str()
            }
            .map(str::to_owned),
            readable: true,
            authority_readable: true,
            client_capabilities: None,
            sign_in_login: None,
            sign_in_return: None,
        };
        let verdict = access::evaluate(state, &view, &request, c, true)?;
        if verdict.reason.is_none() {
            return Ok(Some((request, verdict)));
        }
        refused = Some((request, verdict));
    }
    Ok(refused)
}

/// Resolve the same ACC-005 request as the declaration will make. Leave an
/// absent, closed or inaccessible grant to the ordinary CON-004 part.
pub(crate) fn login_opening(
    state: &State,
    c: &Context,
    route: &Value,
    now: &str,
) -> Result<Option<Value>> {
    let Some(agent) = access::object(state, &route["arguments"]["object"]) else {
        return Ok(None);
    };
    let Some(link) = agent.get("login_link") else {
        return Ok(None);
    };
    let Some(child) = access::object_by_id(state, &link["conduit"]) else {
        return Ok(None);
    };
    if child["state"] != "registered"
        || child["nested"]["parent"] != agent["id"]
        || child["nested"]["name"] != link["name"]
        || child["revision"] != link["revision"]
        || crate::login_resource::placement_diagnostic(state, agent).is_some()
    {
        return Ok(None);
    }
    let target = state
        .objects
        .iter()
        .find(|o| o["from"] == c.qualified("access"))
        .ok_or("access absent")?;
    let parent =
        json!({"sender":route["consumer"],"client":route["client"],"serving":route["serving"]});
    let Some((request, verdict)) = request_for(
        state,
        &parent,
        &target["id"],
        &c.qualified("open.v1"),
        json!({"conduit":child["name"]}),
        c,
    )?
    else {
        return Ok(None);
    };
    let mut opening = verdict.route;
    if verdict.reason.is_some()
        || opening["operation"] != c.qualified("open.v1")
        || access::object_by_id(state, &opening["conduit"])
            .is_none_or(|p| !access::unexpired(p, now))
        || preflight(state, &opening, c)?.is_some()
    {
        return Ok(None);
    }
    request.identity.record_client(state, &mut opening);
    Ok(Some(opening))
}
fn declarations(o: &Value) -> Vec<(String, Value)> {
    let mut parts: Vec<_> = o["conduits"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, declaration)| (name.clone(), declaration.clone()))
        .collect();
    parts.sort_by(|a, b| a.0.cmp(&b.0));
    parts
}
fn refuse_directory(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    o: &Value,
    diagnostic: Value,
) -> Result<()> {
    part(t, i, "run", "failed", true, false, Value::Null);
    let parts = t.state.invocations[i]["setup"]["parts"]
        .as_array_mut()
        .unwrap();
    parts.last_mut().unwrap()["diagnostics"] = json!([diagnostic]);
    cite(
        t,
        "refuse-login-directory-run",
        &["INST-009", "INST-001"],
        &o["id"],
    );
    settle(t, a, c, i)
}

fn advance(t: &mut Transition, a: &mut Allocation<'_>, c: &Context, i: usize) -> Result<()> {
    advance_with_open(t, a, c, i, None)
}

// A signed opening belongs only to this synchronous setup dispatch. Neither
// saved invocations nor later reports carry permission to open another grant.
fn advance_with_open(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    approved_open: Option<&Value>,
) -> Result<()> {
    let v = t.state.invocations[i].clone();
    let o = access::object(&t.state, &v["object"])
        .ok_or("setup object disappeared")?
        .clone();
    if v["cancelled"] == true {
        return settle(t, a, c, i);
    }
    if o["state"] == "retired" {
        // LIF-044: retirement prohibits new work, but cannot discard a dispatched
        // part's eventual effect.
        if v["setup"]["phase"] == "entry"
            || v["setup"]["phase"] == "hook-pending"
            || v["setup"]["phase"] == "account-pending"
            || v["setup"]["phase"] == "undo-pending"
            || v["setup"]["run_phase"]
                .as_str()
                .is_some_and(|p| p != "ended")
        {
            t.reply = json!({"pending":true,"invocation":v["id"]});
            return Ok(());
        }
        let phase = v["setup"]["phase"].as_str().unwrap_or("");
        let hook = o["resolved_implementations"]
            .get(c.qualified("setup-hook.v1"))
            .is_some();
        let implementations = o["resolved_implementations"]
            .get(c.qualified("start-instance.v1"))
            .is_none()
            && o["resolved_implementations"]
                .as_object()
                .into_iter()
                .flat_map(|m| m.values())
                .any(|x| x["item"].get("command").is_some() || x["item"].get("package").is_some());
        let declarations_left = phase == "declarations"
            && declarations(&o)
                .iter()
                .skip(v["setup"]["cursor"].as_u64().unwrap_or(0) as usize)
                .any(|(_, d)| d["optional"] != true);
        let account_left = ["declarations", "implementations", "work", "account"].contains(&phase)
            && matches!(
                sign_in::expected_account(&o, c)?,
                sign_in::ExpectedAccount::Set { .. }
            );
        if declarations_left
            || (phase == "declarations" || phase == "implementations") && implementations
            || account_left
            || hook
                && ["declarations", "implementations", "work", "account", "hook"].contains(&phase)
        {
            part(
                t,
                i,
                "retired-before-part",
                "failed",
                false,
                false,
                Value::Null,
            );
        }
        cite(
            t,
            "stop-setup-after-retirement",
            &["LIF-044", "OPS-022", "LIF-006"],
            &o["id"],
        );
        return settle(t, a, c, i);
    }
    // Check placement and runtimes before opening a child can have an effect.
    // A closed grant is the declaration's own CON-004 part (LIF-044). Check
    // again with a live grant before any run, including setup after a close.
    if v["setup"]["phase"] == "declarations"
        && let Some(diagnostic) = crate::login_resource::placement_diagnostic(&t.state, &o)
    {
        return refuse_directory(t, a, c, i, &o, diagnostic);
    }
    if v["setup"]["phase"] == "declarations" {
        let declarations = declarations(&o);
        let cursor = v["setup"]["cursor"].as_u64().unwrap() as usize;
        for (n, (name, d)) in declarations.into_iter().enumerate().skip(cursor) {
            let child = t
                .state
                .objects
                .iter()
                .find(|ch| {
                    ch["nested"]["parent"] == o["id"]
                        && ch["nested"]["slot"] == "conduits"
                        && ch["nested"]["name"] == name
                        && ch["state"] != "retired"
                })
                .cloned();
            let optional = d["optional"] == true;
            t.state.invocations[i]["setup"]["cursor"] = json!(n + 1);
            let mut part_diagnostics = Value::Null;
            let mut outcome = "conflict".to_owned();
            let mut id = Value::Null;
            if let Some(child) = child {
                if child["state"] == "ready" {
                    outcome = "succeeded".into();
                } else {
                    let target = t
                        .state
                        .objects
                        .iter()
                        .find(|o| o["from"] == c.qualified("access"))
                        .ok_or("access absent")?["id"]
                        .clone();
                    let op = c.qualified("open.v1");
                    let args = json!({"conduit":child["name"]});
                    if let Some((request, _)) =
                        request_for(&t.state, &v, &target, &op, args.clone(), c)?
                    {
                        requests::invoke_part(t, a, &request, c, &v, approved_open)?;
                        id = t
                            .reply
                            .get("invocation")
                            .cloned()
                            .or_else(|| {
                                t.reply["_meta"]
                                    .get(format!("{}invocation", c.meta_prefix))
                                    .cloned()
                            })
                            .unwrap_or(Value::Null);
                        outcome = t.reply["_meta"]
                            .get(format!("{}outcome", c.meta_prefix))
                            .and_then(Value::as_str)
                            .or_else(|| {
                                t.reply["_meta"]
                                    .get(format!("{}reason", c.meta_prefix))
                                    .or_else(|| {
                                        t.reply["error"]["data"]
                                            .get(format!("{}reason", c.meta_prefix))
                                    })
                                    .and_then(Value::as_str)
                            })
                            .unwrap_or("refused")
                            .into();
                        part_diagnostics = t.reply["structuredContent"]
                            .get("diagnostics")
                            .or_else(|| t.reply["error"]["data"].get("diagnostics"))
                            .cloned()
                            .unwrap_or(Value::Null);
                        if t.reply["pending"] == true {
                            t.state.invocations[i]["setup"]["phase"] = json!("entry");
                            t.state.invocations[i]["setup"]["waiting"] =
                                json!({"id":id,"name":name,"optional":optional});
                            t.reply = json!({"pending":true,"invocation":v["id"]});
                            return Ok(());
                        }
                    } else {
                        outcome = "refused".into();
                        let route = json!({"consumer":v["sender"],"operation":op,"arguments":args});
                        let tier = crate::explain::tier(&t.state, &route, c)?;
                        part_diagnostics = json!([crate::explain::diagnostic(
                            &t.state, &route, c, "refused", "ACC-001"
                        )?]);
                        for event in ["access-decision", "request-ended"] {
                            requests::record(
                                t,
                                a,
                                c,
                                event,
                                json!({"target":target,"caller":v["caller"],"consumer":v["sender"],"operation":op,"serving":v["id"],"reason":"refused","ruleId":"ACC-001","refusalTier":tier,"dispatched":false}),
                            )?;
                        }
                    }
                }
            }
            part(t, i, &name, &outcome, true, optional, id);
            if let Some(last) = t.state.invocations[i]["setup"]["parts"]
                .as_array_mut()
                .and_then(|v| v.last_mut())
            {
                last["object"] = o["slots"]["conduits"][&name].clone();
                if part_diagnostics.is_array() {
                    last["diagnostics"] = part_diagnostics;
                } else if outcome == "conflict" {
                    last["diagnostics"] = json!([{"ruleId":"CON-004","level":"error","message":{"text":format!("The nested object {} is missing or retired.",o["slots"]["conduits"][&name]["id"])}}]);
                }
            }

            cite(
                t,
                "setup-declaration",
                &["CON-004", "ACC-005", "ACC-006", "LIF-008"],
                &o["id"],
            );
            if outcome != "succeeded" && !optional {
                return settle(t, a, c, i);
            }
        }
        t.state.invocations[i]["setup"]["phase"] = json!("implementations");
    }
    if t.state.invocations[i]["setup"]["phase"] == "implementations" {
        let items = o["resolved_implementations"]
            .as_object()
            .filter(|m| !m.contains_key(&c.qualified("start-instance.v1")));
        let run = items
            .into_iter()
            .flat_map(|m| m.values())
            .find(|x| x["item"].get("command").is_some() || x["item"].get("package").is_some())
            .cloned();
        t.state.invocations[i]["setup"]["phase"] = json!("work");
        t.state.invocations[i]["setup"]["run_phase"] = json!("ended");
        if let Some(diagnostic) = crate::login_resource::run_diagnostic(&t.state, &o, None) {
            return refuse_directory(t, a, c, i, &o, diagnostic);
        }
        if let Some(run) = run
            && !crate::secrets::store(&o, c)
        {
            t.state.invocations[i]["setup"]["item"] = run;
            t.state.invocations[i]["setup"]["run_phase"] = json!("inspect-instance");
            return begin_start(t, a, c, i);
        }
    }
    if t.state.invocations[i]["setup"]["phase"] == "work" {
        if t.state.invocations[i]["setup"]["run_phase"] != "ended" {
            t.reply = json!({"pending":true,"invocation":v["id"]});
            return Ok(());
        }
        if t.state.invocations[i]["setup"]["parts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["optional"] != true && p["outcome"] != "succeeded")
        {
            return settle(t, a, c, i);
        }
        t.state.invocations[i]["setup"]["phase"] = json!("account");
    }
    if t.state.invocations[i]["setup"]["phase"] == "account" {
        if matches!(
            sign_in::expected_account(&o, c)?,
            sign_in::ExpectedAccount::Set { .. }
        ) {
            return dispatch_sign_in_part(t, a, c, i, &o, true);
        }
        t.state.invocations[i]["setup"]["phase"] = json!("hook");
    }
    if t.state.invocations[i]["setup"]["phase"] == "hook" {
        let op = c.qualified("setup-hook.v1");
        if let Some(implementation) = o["resolved_implementations"].get(&op) {
            crate::requests::setup_hook(t, a, c, i, &o, implementation)?;
            return Ok(());
        }
        return settle(t, a, c, i);
    }
    Ok(())
}

fn dispatch_sign_in_part(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    object: &Value,
    account: bool,
) -> Result<()> {
    let (operation, phase, name, promises): (_, _, _, &[_]) = if account {
        (
            "model-account-hook.v1",
            "account-pending",
            "account",
            &["LIF-044", "LGN-005", "LGN-001", "ACC-018", "IMP-002"],
        )
    } else {
        (
            "sign-out-hook.v1",
            "undo-pending",
            "sign-out",
            &["LIF-044", "LGN-005", "ACC-018", "IMP-002"],
        )
    };
    if requests::setup_sign_in_hook(t, a, c, i, object, operation, promises, None)? {
        t.state.invocations[i]["setup"]["phase"] = json!(phase);
        return Ok(());
    }
    part(t, i, name, "failed", !account, false, Value::Null);
    settle(t, a, c, i)
}
pub(crate) fn begin_start(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
) -> Result<()> {
    let object = &t.state.invocations[i]["object"];
    if let Some(diagnostic) = instances::unsettled_stop(&t.state, object) {
        return provider_part_unavailable(t, a, c, i, diagnostic);
    }
    let Some(row) = instances::latest(&t.state, object).filter(|r| r.live()) else {
        return crate::secrets::prepare_run(t, a, c, i);
    };
    t.state.invocations[i]["instance"] = json!(row.key.instance);
    emit(t, a, c, i, "inspect-instance.v1", json!({}), None)
}

fn operation_kind(c: &Context, operation: &str) -> Operation {
    if c.is_run_operation(operation) {
        Operation::Start
    } else if operation == c.qualified("stop-instance.v1") {
        Operation::Stop
    } else {
        Operation::Inspect
    }
}

pub(crate) fn emit(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    operation: &str,
    extra: Value,
    secret_bindings: Option<Value>,
) -> Result<()> {
    let v = t.state.invocations[i].clone();
    let o = access::object(&t.state, &v["object"])
        .ok_or("run subject missing")?
        .clone();
    let key = if operation == "start-instance.v1" {
        let m = access::object_by_id(&t.state, &o["machine"]).ok_or("MCH-009: missing Machine")?;
        let provider =
            crate::machines::execution_provider(&t.state, m, c).map_err(|(_, why)| why)?;
        instances::reserve(t, a, c, i, &provider)?
    } else {
        instances::by_id(&t.state, &v["instance"])
            .filter(|r| r.key.object == v["object"])
            .ok_or("INST-008: operation has no matching Instance")?
            .key
            .clone()
    };
    let mut inputs = json!({"object":key.object,"machine":key.machine,"instance":key.instance});
    inputs
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let runtime = if key.provider == key.machine {
        None
    } else {
        let row = instances::by_id(&t.state, &json!(key.instance)).unwrap();
        let Some(provider) = row.bound_provider(&t.state) else {
            return provider_part_unavailable(
                t,
                a,
                c,
                i,
                json!({"ruleId":"INST-005","level":"error",
              "message":{"text":"The original provider revision or runtime is unavailable. Restore that provider before retrying."}}),
            );
        };
        Some(provider)
    };
    let mut intent = json!({"epoch":t.state.epoch()?,"kind":if runtime.is_some(){"provider-call"}else{"builtin-runner"},"operation":c.qualified(operation),"invocation":v["id"],"caller":v["caller"],"subject":o["id"],"inputs":inputs});
    intent["instanceKey"] = json!(key);
    if v["retirement"]["unregister"] == true {
        intent["lastStop"] = json!(true);
    }
    if c.is_run_operation(intent["operation"].as_str().unwrap()) {
        // A keyed retry may retain the invocation ID. Bind the queued work
        // to this decision, including the last handoff in the machine role.
        intent["placement"] = v["placement"]["placement"].clone();
    }
    if let Some(bindings) = secret_bindings {
        intent["secretBindings"] = bindings;
    }
    if let Some(runtime) = runtime {
        intent["provider"] = runtime["id"].clone();
        intent["config"] = runtime["config"].clone();
        intent["revision"] = runtime["revision"].clone();
        let mut arguments = intent["inputs"].as_object().unwrap().clone();
        // The controller's identity materialization stays in the runner.
        arguments.remove("identity");
        arguments.remove("secrets");
        let mut facts = json!({
            "target":runtime["id"],"subject":o["id"],"operation":c.qualified(operation),
            "caller":v["caller"],"arguments":arguments
        });
        requests::record_content(t, c, &mut facts)?;
        facts["machine"] = json!(key.machine);
        facts["instance"] = json!(key.instance);
        facts["attempt"] = json!(key.placement);
        facts["revision"] = runtime["revision"].clone();
        if v.get("provider_restart").is_none() {
            facts["invocation"] = v["id"].clone();
        } else {
            facts.as_object_mut().unwrap().remove("caller");
            intent.as_object_mut().unwrap().remove("caller");
        }
        t.state.invocations[i]["provider_call"] = facts;
    }
    if key.runtime.is_none() {
        instances::append(
            t,
            &key,
            Event::Claim {
                operation: operation_kind(c, intent["operation"].as_str().unwrap()),
            },
        )?;
    }
    t.external_intents.push(intent);
    if t.state.invocations[i]["state"] == "in-progress" {
        t.reply = json!({"pending":true,"invocation":v["id"]});
    }
    cite(
        t,
        "setup-runner-intent",
        &[
            "MCH-020", "IFC-055", "INST-001", "IFC-057", "LIF-044", "IMP-002",
        ],
        &o["id"],
    );
    Ok(())
}
/// Resolve only public scalar bindings. A private destination has no receiver here.
pub fn launch_bindings(
    config: &Value,
    places: &Value,
) -> Result<std::collections::BTreeMap<String, String>> {
    let mut secrets = json!({});
    let values = bindings(config, places, &mut secrets)?;
    if secrets != json!({}) {
        return Err(
            "No private receiver for a Resource secret (SEC-025). Remove that binding.".into(),
        );
    }
    serde_json::from_value(values).map_err(|_| "Invalid launch bindings (INST-001)".into())
}
fn bindings(config: &Value, bindings: &Value, secrets: &mut Value) -> Result<Value> {
    let mut values = json!({});
    for (name, pointer) in bindings.as_object().into_iter().flatten() {
        if let Some(value) = config
            .pointer(pointer.as_str().ok_or("non-pointer run binding")?)
            .filter(|v| !v.is_null())
        {
            values[name] = match value {
                Value::String(s) => json!(s),
                Value::Bool(_) | Value::Number(_) => json!(
                    String::from_utf8(
                        serde_json_canonicalizer::to_vec(value).map_err(|e| e.to_string())?
                    )
                    .map_err(|e| e.to_string())?
                ),
                Value::Object(reference)
                    if reference.len() == 2
                        && value["kind"] == "Resource"
                        && value["id"].is_string() =>
                {
                    // MAN-017 permits only scalar values and secret references at run pointers.
                    secrets[name] = value["id"].clone();
                    continue;
                }
                _ => return Err("non-scalar run binding".into()),
            };
        }
    }
    Ok(values)
}
pub(crate) fn run_inputs(o: &Value, v: &Value, c: &Context) -> Result<(Value, Value)> {
    let item = &v["setup"]["item"]["item"];
    let mut secrets = json!({"environment":{},"packageArguments":{}});
    let environment = bindings(
        &o["config"],
        &item["environment"],
        &mut secrets["environment"],
    )?;
    let arguments = bindings(
        &o["config"],
        &item["packageArguments"],
        &mut secrets["packageArguments"],
    )?;
    let identity = c.identity_descriptor(&v["object"])?;
    let mut inputs = json!({"item":item,"environment":environment,"packageArguments":arguments,"identity":identity});
    if let Some(link) = o.get("login_link") {
        inputs["loginMount"] = link.clone();
    }
    Ok((inputs, secrets))
}
enum ProviderRefusal {
    Discovery,
    NotReached,
    Restart(Option<&'static str>),
}

pub(crate) fn denied_claim(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    operation: &str,
    block: instances::LaunchBlock,
) -> Result<()> {
    t.state.invocations[i]["provider_call"]["denial"] = json!(block);
    withhold_provider_call(t, a, c, i, operation, ProviderRefusal::NotReached)
}

fn withhold_provider_call(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    operation: &str,
    failure: ProviderRefusal,
) -> Result<()> {
    let v = &t.state.invocations[i];
    let mut facts = v["provider_call"].clone();
    if facts["operation"] != operation
        || facts["made"] == true
        || (v["cancelled"] == true && operation != c.qualified("stop-instance.v1"))
    {
        t.reply = json!({"ignored":true});
        return Ok(());
    }
    let subject = v["object"].clone();
    let provider = v["provider_call"]["target"]
        .as_str()
        .ok_or("provider call has no target")?;
    let denied = facts
        .as_object_mut()
        .unwrap()
        .remove("denial")
        .map(serde_json::from_value::<instances::LaunchBlock>)
        .transpose()
        .map_err(|_| "INST-008: invalid dispatch refusal")?;
    let (rule, message) = match failure {
        _ if denied.is_some() => {
            let (rule, message) = denied.unwrap().reason();
            (rule, message.to_string())
        }
        ProviderRefusal::Discovery => {
            let extension = format!("{}implementation-interface", c.meta_prefix);
            let message = format!(
                "Provider {provider} did not advertise {extension} at v0, so the call for object {subject} was not sent."
            );
            facts["missingExtension"] = json!(extension);
            facts["extensionRevision"] = json!("v0");
            ("IFC-037", message)
        }
        ProviderRefusal::NotReached
            if crate::secrets::provider_setup_has_ambiguous_end(&t.state, c, &facts["target"]) =>
        {
            (
                "INST-007",
                format!(
                    "Provider {provider} needs explicit setup before a call for object {subject}. The stored history cannot establish that its run ended at controller shutdown."
                ),
            )
        }
        ProviderRefusal::NotReached => (
            "INST-007",
            format!(
                "The controller could not reach provider {provider} for object {subject}, so the call was not sent."
            ),
        ),
        ProviderRefusal::Restart(Some("REV-014")) => (
            "REV-014",
            "The provider is already being set up or changed. Wait for that work to end before requesting the call again.".into(),
        ),
        ProviderRefusal::Restart(Some(rule)) => (
            rule,
            format!(
                "The provider could not restart under {rule}. The call was not sent. Request an explicit provider setup with Machine permission."
            ),
        ),
        ProviderRefusal::Restart(None) => (
            "INST-007",
            format!(
                "The controller could not restart provider {provider} for object {subject}: a required secret read or the provider's run did not succeed. The call was not sent."
            ),
        ),
    };
    facts.as_object_mut().unwrap().remove("inputs");
    facts["phase"] = json!("ended");
    facts["reason"] = json!("unavailable");
    facts["ruleId"] = json!(rule);
    requests::record(t, a, c, "provider-call", facts)?;
    t.state.invocations[i]
        .as_object_mut()
        .unwrap()
        .remove("provider_call");
    cite(
        t,
        "withhold-unavailable-provider-call",
        &[rule, "IFC-055"],
        &subject,
    );
    if operation == c.qualified("stop-instance.v1")
        && let Some(row) = instances::by_id(&t.state, &t.state.invocations[i]["instance"])
    {
        let key = row.key.clone();
        let outcome = instances::stop_reply(t, a, c, &key, StopReply::Unavailable)?;
        if outcome == "succeeded" {
            return crate::retirement::report(
                t,
                a,
                c,
                i,
                Report::Stop {
                    outcome: outcome.into(),
                    extension_rejected: false,
                },
            );
        }
    }
    provider_part_unavailable(
        t,
        a,
        c,
        i,
        json!({"ruleId":rule,"level":"error","message":{"text":message}}),
    )
}

pub(crate) fn provider_restart_failed(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    rule: Option<&'static str>,
) -> Result<()> {
    let operation = t.state.invocations[i]["provider_call"]["operation"].clone();
    withhold_provider_call(
        t,
        a,
        c,
        i,
        operation.as_str().ok_or("provider call has no operation")?,
        ProviderRefusal::Restart(rule),
    )
}

pub(crate) fn provider_part_unavailable(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    diagnostic: Value,
) -> Result<()> {
    if t.state.invocations[i].get("provider_restart").is_some() {
        t.state.invocations[i]["diagnostic"] = diagnostic;
        crate::secrets::restart_ended(t, a, c, i, "unavailable")
    } else if t.state.invocations[i].get("retirement").is_some() {
        crate::retirement::provider_unavailable(t, a, c, i, diagnostic)
    } else {
        finish_run_part(t, a, c, i, "unavailable", Some(diagnostic))
    }
}

pub(crate) fn run_failed(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    message: String,
) -> Result<()> {
    let subject = t.state.invocations[i]["object"].clone();
    let diagnostic = json!({"ruleId":"INST-001","level":"error","message":{"text":message}});
    cite(t, "refuse-provider-run", &["INST-001"], &subject);
    if t.state.invocations[i].get("retirement").is_some() {
        crate::retirement::run_failed(t, a, c, i, diagnostic)
    } else {
        finish_run_part(t, a, c, i, "failed", Some(diagnostic))
    }
}

pub(crate) fn record_extension_rejection(
    t: &mut Transition,
    facts: &mut Value,
    outcome: Option<&str>,
    extension_rejected: bool,
) -> Result<()> {
    if extension_rejected {
        if outcome != Some("failed") {
            return Err("An extension rejection is a failed call (IFC-008).".into());
        }
        // This controller declared v0. A provider cannot supply the recorded revision.
        facts["extensionRevision"] = json!("v0");
        cite(
            t,
            "capability-error-performed-nothing",
            &["OPS-007", "IFC-008"],
            &facts["subject"],
        );
    }
    Ok(())
}

fn end_provider_call(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    mut facts: Value,
    outcome: &str,
    outputs: Value,
    extension_rejected: bool,
) -> Result<()> {
    record_extension_rejection(t, &mut facts, Some(outcome), extension_rejected)?;
    if facts.as_object_mut().unwrap().remove("made") == Some(json!(true)) {
        facts.as_object_mut().unwrap().remove("inputs");
        facts["phase"] = json!("ended");
        facts["outcome"] = json!(outcome);
        facts["outputs"] = outputs;
        requests::record(t, a, c, "provider-call", facts)?;
    }
    Ok(())
}

pub(crate) fn reported_run_operation(invocation: &Value, c: &Context) -> String {
    invocation["provider_call"]["operation"]
        .as_str()
        .filter(|operation| c.is_run_operation(operation))
        .map_or_else(|| c.qualified("start-instance.v1"), str::to_owned)
}

// The machine role maps the closed cause vocabulary to these local messages.
// No child-supplied text is eligible for a setup diagnostic.
pub const UNSUPPORTED_FORMS: [(&str, &str, &str); 3] = [
    (
        "command",
        "command",
        "Unsupported command (INST-003). Select a provider supporting commands on this Machine.",
    ),
    (
        "package",
        "package or transport",
        "Unsupported package or transport (INST-003). Select a compatible provider.",
    ),
    (
        "archive",
        "packaged program",
        "Unsupported packaged program (INST-003). Select a provider that accepts installed archives.",
    ),
];

fn unsupported(reason: &Value, key: &instances::Key) -> Option<Value> {
    let (_, form, _) = UNSUPPORTED_FORMS
        .iter()
        .find(|(_, _, text)| reason == *text)?;
    Some(
        json!({"level":"error","ruleId":"INST-003","message":{"text":format!(
        "Provider {} does not support this {form} (INST-003). Select a compatible provider.",key.provider)}}),
    )
}

// Project calls for signed guest reservations onto record.v1. The binding
// survives revocation, so a late receipt keeps the original attribution.
// An independent role receipt without an admission retains its own format.
pub(crate) fn guest_record(s: &State, data: &mut Value) {
    let Some(key) = data["instance"]
        .as_str()
        .and_then(|id| instances::recorded_key(s, id))
    else {
        return;
    };
    let Some(pin) = s
        .machine_reports
        .get(&key.machine)
        .and_then(|report| report.pin.as_ref())
    else {
        return;
    };
    if key.runtime.as_ref() != Some(&pin.runtime) || data["attempt"] != key.placement {
        return;
    }
    // The role's attempt token is the placement ID. REC-010 reserves
    // attempt for dispatch numbers. A local failure message is a diagnostic,
    // separate from an unavailable reason for a withheld call.
    let fields = data.as_object_mut().unwrap();
    fields.remove("attempt");
    fields.insert("placement".into(), json!(key.placement));
    if fields.contains_key("outcome")
        && let Some(detail) = fields.remove("reason")
    {
        let diagnostic = unsupported(&detail, key).unwrap_or_else(
            || json!({"level":"error","ruleId":"IFC-055","message":{"text":detail}}),
        );
        fields.insert("diagnostic".into(), diagnostic);
    }
}

// JSON Schema integers include 0.0 and numbers outside the host's word
// size. Normalize integral decimals in the exact range, retaining the
// original Number for large values (including unsigned integers).
fn reported_integer(value: &Value) -> Option<serde_json::Number> {
    let number = value.as_number()?;
    if number.is_f64()
        && let Some(n) = number.as_f64()
        && n.fract() == 0.0
        && n.abs() < (1_u64 << 53) as f64
    {
        return Some((n as i64).into());
    }
    Some(number.clone())
}

// IFC-055. The call record survives independently of the observation. Only
// the latter can move the Instance. The enclosing part can also fail later,
// for example when the proved gate cannot finish MCP initialization.
fn provider_completion(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    key: &instances::Key,
    reply: Report,
) -> Result<Option<Report>> {
    let Report::ProviderReply {
        record,
        observation,
        bridge,
    } = reply
    else {
        unreachable!()
    };
    let d = &record["data"];
    let mut facts = t.state.invocations[i]["provider_call"].clone();
    let operation = d["operation"]
        .as_str()
        .ok_or("IFC-055: call lacks an operation")?;
    if facts["made"] != true
        || facts["operation"] != operation
        || d["attempt"] != key.placement
        || d["instance"] != key.instance
        || d["machine"] != key.machine
        || d["provider"] != key.provider
        || record["subject"] != key.object
        || record["type"] != "provider-call"
    {
        cite(
            t,
            "ignore-stale-instance-report",
            &["INST-008", "IFC-055"],
            &json!(key.object),
        );
        t.reply = json!({"ignored":true});
        return Ok(None);
    }
    let outcome = d["outcome"]
        .as_str()
        .filter(|s| matches!(*s, "failed" | "unknown" | "succeeded" | "unavailable"))
        .ok_or("IFC-055: missing provider outcome")?;
    if let Some(reason) = d.get("reason") {
        facts["reason"] = reason.clone();
    }
    let rejected = d.get("extensionRevision").is_some();
    if rejected && (outcome != "failed" || d["extensionRevision"] != "v0") {
        return Err("IFC-008: only a failed call can reject extension revision v0".into());
    }
    if operation == c.qualified("inspect-instance.v1")
        && outcome == "succeeded"
        && d["stale"] != true
        && observation.as_ref().is_none_or(|o| !o["state"].is_string())
    {
        return Err("IFC-055: successful inspection requires a state".into());
    }
    let matches_revision = access::object_by_id(&t.state, &json!(key.provider))
        .is_some_and(|p| p["revision"] == facts["revision"]);
    let outputs = observation.unwrap_or_else(|| json!({}));
    end_provider_call(t, a, c, facts, outcome, outputs.clone(), rejected)?;
    t.state.invocations[i]
        .as_object_mut()
        .unwrap()
        .remove("provider_call");
    let current = matches_revision
        && instances::request_epoch(&t.state.invocations[i], key) == t.state.epoch()?
        && d["stale"] != true
        && key.runtime.as_deref() == crate::machines::admitted_runtime(&t.state, &key.machine);
    let state = outputs["state"].as_str();
    instances::append(
        t,
        key,
        Event::Receipt {
            operation: operation_kind(c, operation),
            outcome: outcome.into(),
        },
    )?;
    let applicable = current && outputs["instance"] == key.instance;
    let provider_id = outputs["providerId"].as_str().map(String::from);
    let (part, evidence) = if c.is_run_operation(operation) {
        let (part, observation) = match outcome {
            "succeeded" if applicable && state == Some("running") => {
                ("succeeded", Observation::Running { provider_id })
            }
            "failed" | "unavailable" if current => ("failed", Observation::end(Cause::StartFailed)),
            _ => ("unknown", Observation::Unknown),
        };
        (
            Report::Run {
                outcome: part.into(),
                url: outputs["url"].as_str().map(String::from),
                operation: Some(operation.into()),
                extension_rejected: rejected,
            },
            Some(observation),
        )
    } else if operation == c.qualified("inspect-instance.v1") {
        if !applicable || outcome != "succeeded" || state.is_none() {
            let rule = if rejected {
                "IFC-008"
            } else if !current {
                "MCH-036"
            } else {
                "IFC-055"
            };
            provider_part_unavailable(
                t,
                a,
                c,
                i,
                json!({"level":"error","ruleId":rule,"message":{"text":format!("Inspection supplied no current observation ({rule}). Check the Machine provider and inspect this Instance again.")}}),
            )?;
            return Ok(None);
        }
        let observation = match state.unwrap() {
            "unknown" => Observation::Unknown,
            "running" => Observation::Running { provider_id },
            "starting" => Observation::Starting,
            "stopped"
                if outputs["expired"] == true
                    || outputs["outOfMemory"] == true
                    || outputs.get("exitCode").is_some()
                    || outputs.get("signal").is_some() =>
            {
                let cause = if outputs["expired"] == true {
                    Cause::Expired
                } else if outputs["outOfMemory"] == true {
                    Cause::OutOfMemory
                } else {
                    Cause::Exited
                };
                let mut end = instances::End::new(cause);
                end.exit_code = reported_integer(&outputs["exitCode"]);
                end.signal = reported_integer(&outputs["signal"]);
                Observation::Ended { end }
            }
            "stopped" => Observation::Gone {
                evidence: instances::Loss::ProgramGone,
            },
            _ => return Err("INST-013: invalid inspection state".into()),
        };
        (
            Report::InspectRun {
                state: state.unwrap().into(),
            },
            Some(observation),
        )
    } else if operation == c.qualified("stop-instance.v1") {
        let reply = StopReply::provider(key, current, outcome, &outputs);
        let result = instances::stop_reply(t, a, c, key, reply)?;
        (
            Report::Stop {
                outcome: result.into(),
                extension_rejected: false,
            },
            None,
        )
    } else {
        return Err("IFC-055: unsupported Machine provider call".into());
    };
    if let Some(observation) = evidence {
        let observed_at = outputs["observedAt"].as_str();
        let result = instances::observe_at(t, a, c, key, observation, observed_at)?;
        if result == instances::ObservationResult::Final {
            return Ok(Some(from_history(
                part,
                instances::by_id(&t.state, &json!(key.instance)).unwrap(),
            )));
        }
    }
    if c.is_run_operation(operation)
        && current
        && outcome == "failed"
        && let Some(diagnostic) = unsupported(&d["reason"], key)
    {
        t.state.invocations[i]["diagnostic"] = diagnostic;
    }
    if let Some(rule) = bridge.filter(|_| applicable && state == Some("running")) {
        if c.is_run_operation(operation) && t.state.invocations[i].get("provider_restart").is_none()
        {
            crate::secrets::launch_reported(&mut t.state, i, "succeeded");
            let plan = if t.state.invocations[i].get("retirement").is_some() {
                "retirement"
            } else {
                "setup"
            };
            t.state.invocations[i][plan]["run_effect_observed"] = json!(true);
        }
        cite(
            t,
            "provider-bridge-unavailable",
            &["IFC-060", "IFC-017", "INST-016"],
            &json!(key.object),
        );
        let reason = if rule == "IFC-060" {
            "the gate did not prove this Instance"
        } else {
            "MCP initialization failed"
        };
        change(
            t,
            a,
            c,
            i,
            &json!(key.object),
            "setup-part-reported",
            json!({"partOperation":operation,"runState":"running","outcome":"unavailable","ruleId":rule}),
        )?;
        provider_part_unavailable(
            t,
            a,
            c,
            i,
            json!({"ruleId":rule,"level":"error","message":{"text":format!("The Instance is running but {reason} ({rule}). Check the bridge before reuse.")}}),
        )?;
        return Ok(None);
    }
    Ok(Some(part))
}

fn from_history(mut part: Report, row: &instances::Row) -> Report {
    match &mut part {
        Report::InspectRun { state } => *state = "stopped".into(),
        Report::Run { outcome, url, .. } => {
            *outcome = if row.ran {
                "succeeded"
            } else if row
                .end
                .as_ref()
                .is_some_and(|end| end.end_cause == Cause::StartFailed)
            {
                "failed"
            } else {
                "unknown"
            }
            .into();
            *url = None;
        }
        _ => {}
    }
    part
}

pub(crate) fn report(
    t: &mut Transition,
    evidence: &Evidence,
    id: &str,
    mut report: Report,
    c: &Context,
) -> Result<()> {
    let i = t
        .state
        .invocations
        .iter()
        .position(|v| v["id"] == id)
        .ok_or("report names no setup")?;
    let mut v = t.state.invocations[i].clone();
    if v["state"] != "in-progress" {
        t.reply = json!({"ignored":true});
        cite(
            t,
            "ignore-settled-setup-report",
            &["OPS-013", "IMP-007"],
            &v["object"],
        );
        return Ok(());
    }
    let mut a = Allocation {
        evidence,
        cursor: 0,
    };
    let key = instances::by_id(&t.state, &v["instance"])
        .filter(|r| r.key.object == v["object"])
        .map(|r| r.key.clone());
    if matches!(report, Report::ProviderReply { .. }) {
        let Some(k) = key.as_ref() else {
            t.reply = json!({"ignored":true});
            return Ok(());
        };
        let Some(part) = provider_completion(t, &mut a, c, i, k, report)? else {
            return Ok(());
        };
        report = part;
        v = t.state.invocations[i].clone();
    } else if let Some(k) = &key {
        // A late response for a prior attempt cannot advance this invocation.
        // The attempt's placement ID also survives keyed retries.
        let phase = v["retirement"]
            .get("phase")
            .or_else(|| v["provider_restart"].get("phase"))
            .unwrap_or(&v["setup"]["run_phase"]);
        let expected = match &report {
            Report::StartInstance { instance, .. } => {
                // An earlier reservation may reply late. An unrecognized ID
                // on the current attempt means its actual effect is unknown.
                phase == "run"
                    && !instance.as_ref().is_some_and(|id| {
                        *id != k.instance
                            && instances::by_id(&t.state, &json!(id))
                                .is_some_and(|r| r.key.object == k.object)
                    })
            }
            Report::InspectInstance { .. } => phase == "inspect-instance",
            Report::StopInstance { .. } => {
                phase == "stop" && instances::request_epoch(&v, k) == t.state.epoch()?
            }
            Report::PlacementLost { placement, .. } => phase == "run" && *placement == k.placement,
            _ => true,
        };
        if !expected {
            cite(
                t,
                "ignore-stale-instance-report",
                &["INST-008", "INST-013"],
                &v["object"],
            );
            t.reply = json!({"ignored":true});
            return Ok(());
        }
        let evidence;
        report = match report {
            Report::StartInstance {
                instance,
                object,
                machine,
                outcome,
                provider_id,
                url,
            } => {
                if !matches!(outcome.as_str(), "unknown" | "failed" | "succeeded") {
                    return Err("INST-008: unsupported start outcome".into());
                }
                if v["placement"]["placement"] != k.placement {
                    cite(
                        t,
                        "ignore-stale-instance-report",
                        &["INST-008", "INST-013"],
                        &v["object"],
                    );
                    t.reply = json!({"ignored":true});
                    return Ok(());
                }
                let outcome = if instance.as_deref() == Some(&k.instance)
                    && object == k.object
                    && machine == k.machine
                {
                    outcome
                } else {
                    cite(
                        t,
                        "conflicting-instance-start",
                        &["INST-008", "INST-004"],
                        &v["object"],
                    );
                    "unknown".into()
                };
                instances::append(
                    t,
                    k,
                    Event::Receipt {
                        operation: Operation::Start,
                        outcome: outcome.clone(),
                    },
                )?;
                evidence = Some(match outcome.as_str() {
                    "succeeded" => Observation::Running { provider_id },
                    "failed" => Observation::end(Cause::StartFailed),
                    _ => Observation::Unknown,
                });
                Report::Run {
                    outcome,
                    url,
                    operation: Some(c.qualified("start-instance.v1")),
                    extension_rejected: false,
                }
            }
            Report::InspectInstance {
                instance,
                object,
                machine,
                state,
                provider_id,
            } => {
                if instance != k.instance {
                    cite(
                        t,
                        "ignore-stale-instance-report",
                        &["INST-008", "INST-013"],
                        &v["object"],
                    );
                    t.reply = json!({"ignored":true});
                    return Ok(());
                }
                let state = if object == k.object && machine == k.machine {
                    state
                } else {
                    "unknown".into()
                };
                if !matches!(state.as_str(), "running" | "starting" | "gone" | "unknown") {
                    return Err("INST-013: invalid inspection state".into());
                }
                instances::append(
                    t,
                    k,
                    Event::Receipt {
                        operation: Operation::Inspect,
                        outcome: state.clone(),
                    },
                )?;
                evidence = Some(match state.as_str() {
                    "running" => Observation::Running { provider_id },
                    "starting" => Observation::Starting,
                    "gone" => Observation::Gone {
                        evidence: instances::Loss::ProgramGone,
                    },
                    _ => Observation::Unknown,
                });
                Report::InspectRun {
                    state: if state == "gone" {
                        "stopped".into()
                    } else {
                        state
                    },
                }
            }
            Report::StopInstance {
                instance,
                object,
                machine,
                outcome,
            } => {
                if (instance, object, machine)
                    != (k.instance.clone(), k.object.clone(), k.machine.clone())
                {
                    cite(
                        t,
                        "ignore-stale-instance-report",
                        &["INST-008", "INST-013"],
                        &v["object"],
                    );
                    t.reply = json!({"ignored":true});
                    return Ok(());
                }
                if !matches!(outcome.as_str(), "unknown" | "failed" | "succeeded") {
                    return Err("INST-008: unsupported stop outcome".into());
                }
                let reply = match outcome.as_str() {
                    "succeeded" => StopReply::Succeeded,
                    "failed" => StopReply::Failed,
                    _ => StopReply::Unknown,
                };
                let outcome = instances::stop_reply(t, &mut a, c, k, reply)?;
                evidence = None;
                Report::Stop {
                    outcome: outcome.into(),
                    extension_rejected: false,
                }
            }
            other => {
                evidence = match &other {
                    Report::EpochRefused
                    | Report::LeaseExpired {
                        not_started: true, ..
                    }
                    | Report::ProviderCallUnavailable { .. }
                    | Report::ProviderDiscoveryUnavailable { .. }
                    | Report::ProviderRunRefused { .. }
                        if phase == "run" =>
                    {
                        Some(Observation::end(Cause::StartFailed))
                    }
                    Report::LeaseExpired {
                        provider: Some(outcome),
                        ..
                    } if phase == "run"
                        && v["provider_call"]["made"] == true
                        && outcome == "failed" =>
                    {
                        Some(Observation::end(Cause::StartFailed))
                    }
                    Report::LeaseExpired { .. } if phase == "run" => Some(Observation::Unknown),
                    Report::PlacementLost { placement, .. } if *placement == k.placement => {
                        instances::by_id(&t.state, &v["instance"])
                            .is_some_and(|row| row.phase == Phase::Starting)
                            .then(|| Observation::end(Cause::StartFailed))
                    }
                    Report::Run { .. } | Report::InspectRun { .. } | Report::Stop { .. } => {
                        return Err(
                            "INST-008: provider report lacks the Instance, object and Machine IDs"
                                .into(),
                        );
                    }
                    _ => None,
                };
                other
            }
        };
        if let Some(observation) = evidence {
            use instances::ObservationResult::*;
            match instances::observe(t, &mut a, c, k, observation)? {
                Stale => {
                    cite(
                        t,
                        "ignore-stale-instance-report",
                        &["INST-008", "INST-013"],
                        &v["object"],
                    );
                    t.reply = json!({"ignored":true});
                    return Ok(());
                }
                Final => {
                    // Immutable history and a waiting invocation are independent.
                    let row = instances::by_id(&t.state, &v["instance"]).unwrap();
                    report = from_history(report, row);
                }
                Applied | Inapplicable => {}
            }
        }
    } else if matches!(
        report,
        Report::StartInstance { .. } | Report::InspectInstance { .. } | Report::StopInstance { .. }
    ) {
        cite(
            t,
            "ignore-stale-instance-report",
            &["INST-008", "INST-013"],
            &v["object"],
        );
        t.reply = json!({"ignored":true});
        return Ok(());
    }
    if let Report::PlacementLost { placement, cause } = &report {
        if v["placement"]["placement"] != *placement
            || v["placement"]["permitted"] != true
            || v["provider_call"]["made"] == true
            || v["cancelled"] == true
        {
            t.reply = json!({"ignored":true});
            return Ok(());
        }
        crate::secrets::launch_failed(&mut t.state, i);
        if let Some(block) = cause.filter(|b| *b != instances::LaunchBlock::Placement) {
            let (rule, text) = block.reason();
            return provider_part_unavailable(
                t,
                &mut a,
                c,
                i,
                json!({"ruleId":rule,"level":"error","message":{"text":text}}),
            );
        }
        return crate::placement::veto(t, &mut a, c, i);
    }
    let extension_rejected = match &report {
        Report::Run {
            extension_rejected, ..
        }
        | Report::Stop {
            extension_rejected, ..
        }
        | Report::LeaseExpired {
            extension_rejected, ..
        } => *extension_rejected,
        _ => false,
    };
    if matches!(report, Report::LeaseExpired { .. } | Report::EpochRefused) {
        if v.get("provider_restart").is_some() {
            let rule = if matches!(report, Report::EpochRefused) {
                "MCH-036"
            } else {
                "ACC-001"
            };
            return crate::secrets::settle_restart(t, &mut a, c, i, "unavailable", rule);
        }
        if v["provider_call"]["made"] == true {
            let outcome = match &report {
                Report::LeaseExpired {
                    provider: Some(s), ..
                } if matches!(s.as_str(), "succeeded" | "failed") => s.as_str(),
                _ => "unknown",
            };
            end_provider_call(
                t,
                &mut a,
                c,
                v["provider_call"].clone(),
                outcome,
                json!({}),
                extension_rejected,
            )?;
            if outcome == "failed" {
                crate::secrets::launch_failed(&mut t.state, i);
            }
        } else if matches!(
            report,
            Report::EpochRefused
                | Report::LeaseExpired {
                    not_started: true,
                    ..
                }
        ) {
            crate::secrets::launch_failed(&mut t.state, i);
        }
        if v.get("retirement").is_some() {
            if v["retirement"]["phase"] == "stop" {
                let key = key.as_ref().ok_or("INST-008: missing original stop key")?;
                let reply = if v["provider_call"]["made"] == true {
                    StopReply::Lost
                } else {
                    StopReply::Unavailable
                };
                let outcome = instances::stop_reply(t, &mut a, c, key, reply)?;
                if outcome != "unavailable" {
                    return crate::retirement::report(
                        t,
                        &mut a,
                        c,
                        i,
                        Report::Stop {
                            outcome: outcome.into(),
                            extension_rejected,
                        },
                    );
                }
            }
            let rule = if matches!(report, Report::EpochRefused) {
                "MCH-036"
            } else {
                "ACC-001"
            };
            return provider_part_unavailable(
                t,
                &mut a,
                c,
                i,
                json!({"ruleId":rule,"level":"error",
              "message":{"text":"The machine role could not accept the operation. Check its epoch and lease."}}),
            );
        }
        return requests::role_refusal(t, &mut a, c, i, matches!(report, Report::EpochRefused));
    }
    if let Report::ProviderCallReady {
        operation,
        placement,
    } = &report
    {
        let mut facts = v["provider_call"].clone();
        if facts["operation"] != *operation
            || facts["made"] == true
            || (v["cancelled"] == true && *operation != c.qualified("stop-instance.v1"))
        {
            t.reply = json!({"ignored":true});
            return Ok(());
        }
        let Some(k) = &key else {
            t.reply = json!({"accepted":false,"stale":true});
            return Ok(());
        };
        let op = operation_kind(c, operation);
        if facts.get("denial").is_some() || (op == Operation::Start && *placement != k.placement) {
            t.reply = json!({"accepted":false,"stale":true});
            return Ok(());
        }
        instances::connectivity(t);
        if let Err(block) = instances::provider_claim(&t.state, &v, op, None) {
            // Keep the deciding fact across the callback. Completion runs on
            // the original executor, which can carry a mandatory retire stop.
            t.state.invocations[i]["provider_call"]["denial"] = json!(block);
            t.reply = json!({"accepted":false,"stale":true,"ruleId":block.reason().0,
                "placementLost": block == instances::LaunchBlock::Placement});
            return Ok(());
        }
        instances::append(t, k, Event::Claim { operation: op })?;
        facts["phase"] = json!("made");
        requests::record(t, &mut a, c, "provider-call", facts)?;
        t.state.invocations[i]["provider_call"]["made"] = json!(true);
        if op == Operation::Start {
            // The claim can create a guest volume even when the reply is lost.
            instances::retain_home(&mut t.state, k)?;
            crate::secrets::launch_pending(&mut t.state, i);
        }
        t.reply = json!({"accepted":true});
        return Ok(());
    }
    if let Report::ProviderDiscoveryUnavailable { operation } = &report {
        return withhold_provider_call(t, &mut a, c, i, operation, ProviderRefusal::Discovery);
    }
    if let Report::ProviderCallUnavailable { operation } = &report {
        return withhold_provider_call(t, &mut a, c, i, operation, ProviderRefusal::NotReached);
    }
    if let Report::ProviderRunRefused { operation, message } = report {
        if operation != c.qualified("start-instance.v1")
            || v["provider_call"]["operation"] != operation
            || v["provider_call"]["made"] == true
            || v["cancelled"] == true
        {
            t.reply = json!({"ignored":true});
            return Ok(());
        }
        t.state.invocations[i]
            .as_object_mut()
            .unwrap()
            .remove("provider_call");
        return run_failed(t, &mut a, c, i, message);
    }
    // The pending call supplies the operation for the common run report, including
    // reports from existing executors that know only the report's outcome and URL.
    let run_operation = reported_run_operation(&v, c);
    if let Report::Run {
        operation: Some(operation),
        ..
    } = &report
        && *operation != run_operation
    {
        t.reply = json!({"ignored":true});
        return Ok(());
    }
    if extension_rejected
        && matches!(&report,Report::Run{outcome,..}|Report::Stop{outcome,..} if outcome!="failed")
    {
        return Err("IFC-008: an extension rejection requires a failed call".into());
    }
    if crate::secrets::lifecycle_report(t, &mut a, c, i, &report)? {
        return Ok(());
    }
    if v.get("retirement").is_some() {
        return crate::retirement::report(t, &mut a, c, i, report);
    }
    let phase = v["setup"]["run_phase"].as_str().unwrap_or("ended");
    let report_facts = match &report {
        Report::InspectRun { state } => {
            json!({"operation":c.qualified("inspect-instance.v1"),"runState":state})
        }
        Report::Run { outcome, .. } => json!({"operation":run_operation,"outcome":outcome}),
        Report::Stop { .. } => return Err("stop report for setup".into()),
        _ => unreachable!("provider discovery is handled before setup parts"),
    };
    let mut change_facts = report_facts;
    if let Some(op) = change_facts.as_object_mut().unwrap().remove("operation") {
        change_facts["partOperation"] = op;
    }
    change(
        t,
        &mut a,
        c,
        i,
        &v["object"],
        "setup-part-reported",
        change_facts,
    )?;
    cite(
        t,
        "record-setup-part-report",
        &["REC-001", "REC-002", "REC-003", "INST-016"],
        &v["object"],
    );
    match report {
        Report::InspectRun { state } if phase == "inspect-instance" => {
            if !["running", "starting", "stopped", "unknown"].contains(&state.as_str()) {
                return Err("invalid run state".into());
            }
            if state == "stopped"
                && v["cancelled"] != true
                && access::object(&t.state, &v["object"]).unwrap()["state"] != "retired"
            {
                return crate::secrets::prepare_run(t, &mut a, c, i);
            }
            if matches!(state.as_str(), "running" | "starting") {
                t.state.invocations[i]["setup"]["reusedRun"] = json!(true);
            }
            part(
                t,
                i,
                "run",
                if matches!(state.as_str(), "running" | "starting") {
                    "succeeded"
                } else {
                    "unavailable"
                },
                true,
                false,
                Value::Null,
            );
            t.state.invocations[i]["setup"]["run_phase"] = json!("ended");
        }
        Report::Run { outcome, .. } if phase == "run" => {
            if !["succeeded", "failed", "unknown"].contains(&outcome.as_str()) {
                return Err("invalid run outcome".into());
            }
            let outcome = outcome.as_str();
            crate::secrets::launch_reported(&mut t.state, i, outcome);
            part(t, i, "run", outcome, true, false, Value::Null);
            if outcome == "failed" && v["diagnostic"]["ruleId"] == "INST-003" {
                t.state.invocations[i]["setup"]["parts"]
                    .as_array_mut()
                    .unwrap()
                    .last_mut()
                    .unwrap()["diagnostics"] = json!([v["diagnostic"]]);
            }
            t.state.invocations[i]["setup"]["run_phase"] = json!("ended");
        }
        _ => return Err("report does not match outstanding setup part".into()),
    }
    advance(t, &mut a, c, i)?;
    if t.state.invocations[i]["state"] != "in-progress" {
        child_ended(t, &mut a, c, i)?;
    }
    Ok(())
}
pub(crate) fn run_unavailable(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
) -> Result<()> {
    finish_run_part(t, a, c, i, "unavailable", None)
}

pub(crate) fn finish_run_part(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    outcome: &str,
    diagnostic: Option<Value>,
) -> Result<()> {
    if t.state.invocations[i].get("provider_restart").is_some() {
        if let Some(diagnostic) = diagnostic {
            t.state.invocations[i]["diagnostic"] = diagnostic;
        }
        return crate::secrets::restart_ended(t, a, c, i, outcome);
    }
    let effect = t.state.invocations[i]["setup"]["run_effect_observed"] == true;
    part(t, i, "run", outcome, effect, false, Value::Null);
    if let Some(diagnostic) = diagnostic {
        t.state.invocations[i]["setup"]["parts"]
            .as_array_mut()
            .unwrap()
            .last_mut()
            .unwrap()["diagnostics"] = json!([diagnostic]);
    }
    t.state.invocations[i]["setup"]["run_phase"] = json!("ended");
    advance(t, a, c, i)?;
    if t.state.invocations[i]["state"] != "in-progress" {
        child_ended(t, a, c, i)?;
    }
    Ok(())
}

pub(crate) fn record_fault_end(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
) -> Result<()> {
    let v = t.state.invocations[i].clone();
    if v.get("provider_restart").is_some() {
        return crate::secrets::restart_ended(t, a, c, i, "unknown");
    }
    if v.get("setup").is_some() || v.get("retirement").is_some() {
        crate::secrets::cancel(t, a, c, i)?;
        interrupt_start(t, a, c, i)?;
        t.external_intents
            .push(json!({"epoch":t.state.epoch()?,"kind":"cancel-setup-parts","invocation":v["id"],"subject":v["object"]}));
        if v.get("setup").is_some() {
            t.state.invocations[i]["setup"]["phase"] = json!("ended");
            if let Some(object) = t.state.objects.iter_mut().find(|o| o["id"] == v["object"]) {
                object["status"]["setup"] =
                    json!({"invocation":v["id"],"outcome":"unknown","parts":v["setup"]["parts"]});
            }
        }
        if let Some(id) = v.get("retirement_of")
            && let Some(object) = t.state.objects.iter_mut().find(|o| o["id"] == *id)
        {
            object["shutdown"] = json!("unknown");
        }
    }
    if v.get("sign_in").is_some() {
        t.state.invocations[i]["sign_in"]["phase"] = json!("ended");
    }
    requests::finish_record_fault(t, a, c, i)?;
    let own_reply = t.reply.clone();
    let children: Vec<_> = t
        .state
        .invocations
        .iter()
        .enumerate()
        .filter(|(_, child)| child["setup_parent"] == v["id"] && child["state"] == "in-progress")
        .map(|(child, _)| child)
        .collect();
    for child in children {
        let entry = &t.state.invocations[child];
        t.external_intents
            .push(json!({"epoch":t.state.epoch()?,"kind":"cancel","invocation":entry["id"],"attempt":entry["attempt"]}));
        record_fault_end(t, a, c, child)?;
    }
    t.reply = own_reply;
    child_ended(t, a, c, i)
}

pub(crate) fn child_ended(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    child: usize,
) -> Result<()> {
    let v = t.state.invocations[child].clone();
    let outcome = v["state"].as_str().unwrap();
    child_answered(t, a, c, &v, outcome)
}
pub(crate) fn child_answered(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    v: &Value,
    outcome: &str,
) -> Result<()> {
    let Some(parent) = v.get("setup_parent") else {
        return Ok(());
    };
    let i = t
        .state
        .invocations
        .iter()
        .position(|v| v["id"] == *parent)
        .ok_or("missing setup parent")?;
    if t.state.invocations[i]["state"] != "in-progress" {
        return Ok(());
    }
    if t.state.invocations[i]["operation"] == c.qualified("sign-in.v1") {
        return crate::sign_in::part_answered(t, a, c, i, v, outcome);
    }
    if t.state.invocations[i].get("retirement").is_some() {
        if t.state.invocations[i]["retirement"]["phase"] == "hook" {
            return crate::retirement::hook_ended(t, a, c, i, outcome);
        }
        return Ok(());
    }
    let phase = t.state.invocations[i]["setup"]["phase"]
        .as_str()
        .unwrap_or("")
        .to_owned();
    if matches!(phase.as_str(), "account-pending" | "undo-pending") {
        sign_in_part_answered(t, a, c, i, v, outcome, phase == "account-pending")?;
        if t.state.invocations[i]["state"] != "in-progress" {
            child_ended(t, a, c, i)?;
        }
        return Ok(());
    }
    if phase != "hook-pending" && phase != "entry" {
        return Ok(());
    }
    let waiting = t.state.invocations[i]["setup"]["waiting"].clone();
    part(
        t,
        i,
        if phase == "entry" {
            waiting["name"].as_str().unwrap()
        } else {
            "hook"
        },
        outcome,
        v["contract"]["spec"].get("effect").is_some(),
        waiting["optional"] == true,
        v["id"].clone(),
    );
    if phase == "hook-pending" || outcome != "succeeded" && waiting["optional"] != true {
        settle(t, a, c, i)?;
    } else {
        t.state.invocations[i]["setup"]["phase"] = json!("declarations");
        advance(t, a, c, i)?;
    }
    if t.state.invocations[i]["state"] != "in-progress" {
        child_ended(t, a, c, i)?;
    }
    Ok(())
}

fn raise_setup_sign_in(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    i: usize,
    object: &Value,
    setup: &Value,
    (pointer, account): (&str, &str),
    trigger: &str,
) -> Result<()> {
    if let Some(action) = pending::raise_sign_in(
        &mut t.state,
        &mut t.feed,
        object,
        account,
        pointer,
        pending::SignInRequest::Setup {
            invocation: setup,
            trigger,
        },
        a,
    )? {
        t.state.invocations[i]["setup"]["raised"] = action["id"].clone();
        t.decisions.push(decision(
            "raise-sign-in-action",
            &["PND-001", "LGN-003", "LGN-005", "PND-012", "LIF-044"],
            &["DL19"],
            json!({"action":action["id"],"object":object["id"]}),
            vec![],
        ));
    }
    Ok(())
}

fn sign_in_part_answered(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    child: &Value,
    outcome: &str,
    account_check: bool,
) -> Result<()> {
    part(
        t,
        i,
        if account_check { "account" } else { "sign-out" },
        outcome,
        child["contract"]["spec"].get("effect").is_some(),
        false,
        child["id"].clone(),
    );
    let setup = t.state.invocations[i].clone();
    let object = access::object(&t.state, &setup["object"])
        .ok_or("setup object disappeared")?
        .clone();
    let retired = object["state"] == "retired";
    if account_check && matches!(outcome, "failed" | "unknown") && !retired {
        if let sign_in::ExpectedAccount::Set { pointer, account } =
            sign_in::expected_account(&object, c)?
        {
            raise_setup_sign_in(
                t,
                a,
                i,
                &object,
                &setup,
                (&pointer, account),
                &format!("setup-check-{outcome}"),
            )?;
        }
        t.state.invocations[i]["setup"]["accountCounted"] = json!(outcome);
    } else if outcome != "succeeded" {
        if !account_check {
            report_sign_in_undone(
                t,
                &object["id"],
                outcome,
                &child["id"],
                &a.evidence.time,
                false,
            )?;
            t.state.invocations[i]["setup"]["signOut"] = json!(outcome);
        }
        if !retired {
            return settle(t, a, c, i);
        }
    } else if account_check {
        let expected = sign_in::expected_account(&object, c)?;
        let found = child["retained"]["outputs"]["modelAccount"].as_str();
        let matches_expected = matches!(&expected, sign_in::ExpectedAccount::Set { account, .. }
            if found.is_some_and(|found| found.eq_ignore_ascii_case(account)));
        if retired
            && found.is_some()
            && !matches_expected
            && matches!(&expected, sign_in::ExpectedAccount::Set { .. })
        {
            // LIF-044 bars dispatch after retirement, but OPS-022 still counts this required undo.
            part(t, i, "sign-out", "failed", true, false, Value::Null);
        }
        if let sign_in::ExpectedAccount::Set { pointer, account } = &expected
            && !matches_expected
            && !retired
        {
            let trigger = if found.is_some() {
                "setup-other-account"
            } else {
                "setup-no-account"
            };
            raise_setup_sign_in(t, a, i, &object, &setup, (pointer, account), trigger)?;
            if found.is_some() {
                return dispatch_sign_in_part(t, a, c, i, &object, false);
            }
        }
        if (matches_expected
            || found.is_none()
                && (retired || matches!(expected, sign_in::ExpectedAccount::Set { .. })))
            && let Some(stored) = t.state.objects.iter_mut().find(|o| o["id"] == object["id"])
            && sign_in::clear_sign_in_undone(stored, &a.evidence.time, "setup")
        {
            t.decisions.push(decision(
                "clear-sign-in-undone",
                &["LGN-005", "LIF-044"],
                &[],
                json!({"object":object["id"]}),
                vec![],
            ));
        }
    }
    t.state.invocations[i]["setup"]["phase"] = json!("hook");
    advance(t, a, c, i)
}

fn interrupt_start(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
) -> Result<()> {
    let v = &t.state.invocations[i];
    if let Some(key) = instances::by_id(&t.state, &v["instance"])
        .filter(|r| r.phase == Phase::Starting && r.invocation == v["id"])
        .map(|r| r.key.clone())
    {
        let unsent = v.get("provider_call").is_some() && v["provider_call"]["made"] != true;
        if unsent {
            crate::secrets::launch_failed(&mut t.state, i);
        }
        instances::observe(
            t,
            a,
            c,
            &key,
            if unsent {
                Observation::end(Cause::StartFailed)
            } else {
                Observation::Unknown
            },
        )?;
    }
    Ok(())
}

pub(crate) fn cancel(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
) -> Result<()> {
    crate::secrets::cancel(t, a, c, i)?;
    interrupt_start(t, a, c, i)?;
    if t.state.invocations[i].get("provider_restart").is_some() {
        let v = &t.state.invocations[i];
        t.external_intents
            .push(json!({"epoch":t.state.epoch()?,"kind":"cancel-setup-parts",
            "invocation":v["id"],"subject":v["object"]}));
        t.state.invocations[i]["diagnostic"] = json!({"ruleId":"OPS-027","level":"error",
            "message":{"text":"The restart was cancelled before its outcome was known. It will not be retried automatically."}});
        return crate::secrets::restart_ended(t, a, c, i, "unknown");
    }
    if t.state.invocations[i].get("retirement").is_some() {
        return crate::retirement::cancel(t, a, c, i);
    }
    let v = t.state.invocations[i].clone();
    t.state.invocations[i]["cancelled"] = json!(true);
    let children: Vec<_> = t
        .state
        .invocations
        .iter()
        .enumerate()
        .filter(|(_, ch)| ch["setup_parent"] == v["id"] && ch["state"] == "in-progress")
        .map(|(i, _)| i)
        .collect();
    for child in children {
        if t.state.invocations[child].get("setup").is_some() {
            cancel(t, a, c, child)?;
            let child = t.state.invocations[child].clone();
            part(
                t,
                i,
                v["setup"]["waiting"]["name"].as_str().unwrap(),
                child["state"].as_str().unwrap(),
                child["contract"]["spec"].get("effect").is_some(),
                v["setup"]["waiting"]["optional"] == true,
                child["id"].clone(),
            );
        } else {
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
            part(
                t,
                i,
                "cancelled-hook",
                "unknown",
                v["setup"]["phase"] != "account-pending",
                false,
                t.state.invocations[child]["id"].clone(),
            );
            if v["setup"]["phase"] == "undo-pending" {
                let hook = t.state.invocations[child]["id"].clone();
                report_sign_in_undone(t, &v["object"], "unknown", &hook, &a.evidence.time, false)?;
                t.state.invocations[i]["setup"]["signOut"] = json!("unknown");
            }
        }
    }
    if v["setup"]["phase"] == "work" {
        t.external_intents
            .push(json!({"epoch":t.state.epoch()?,"kind":"cancel-setup-parts","invocation":v["id"],"subject":v["object"]}));
        part(
            t,
            i,
            "cancelled-work",
            "unknown",
            v["setup"]["run_phase"] == "run",
            false,
            Value::Null,
        );
    } else {
        part(t, i, "cancelled", "failed", false, false, Value::Null);
    }
    cite(
        t,
        "cancel-setup-parts",
        &["OPS-027", "LIF-044", "LIF-027"],
        &v["object"],
    );
    settle(t, a, c, i)
}

#[cfg(test)]
mod explanation_tests {
    use super::*;
    use crate::{
        Input,
        explain::tests::{assert_cause, evidence, fixture, transition},
        step,
    };
    use std::collections::BTreeMap;

    fn setup_fixture(phase: &str) -> (State, Context) {
        let (mut state, c) = fixture();
        state.invocations.push(json!({
            "id":"setup","state":"in-progress","target":"management","object":"owners",
            "caller":"root","sender":"root","operation":c.qualified("set-up.v1"),"attempt":1,
            "setup":{"phase":phase,"run_phase":"run","cursor":0,"parts":[]}
        }));
        (state, c)
    }

    fn provider_report(value: Value) -> Result<Transition> {
        let (mut state, c) = setup_fixture("work");
        let operation = match value["kind"].as_str() {
            Some("run") => "start-instance.v1",
            Some("stop") => "stop-instance.v1",
            _ => "inspect-instance.v1",
        };
        let mut environment = c.core_environment.clone();
        environment.scopes.get_mut("core").unwrap().contracts.insert(
            operation.into(),
            json!({"kind":"Operation","metadata":{"name":operation},"spec":{"outputSchema":{"type":"object"}}}),
        );
        state.objects[1]["schema_environment"] = json!(environment);
        state.invocations[0]["provider_call"] = json!({
            "made":true,"operation":c.qualified(operation),
            "target":"agent","subject":"owners","invocation":"setup"
        });
        let mut t = transition(state);
        report(
            &mut t,
            &evidence(),
            "setup",
            match value["kind"].as_str() {
                Some("run") => Report::Run {
                    outcome: value["outcome"].as_str().unwrap().into(),
                    url: None,
                    operation: Some(c.qualified(operation)),
                    extension_rejected: value["extensionRejected"] == true,
                },
                Some("stop") => Report::Stop {
                    outcome: value["outcome"].as_str().unwrap().into(),
                    extension_rejected: value["extensionRejected"] == true,
                },
                _ => serde_json::from_value(value).unwrap(),
            },
            &c,
        )?;
        Ok(t)
    }

    #[test]
    fn extension_rejection_requires_a_failed_call() {
        for outcome in ["succeeded", "unknown"] {
            for value in [
                json!({"kind":"lease-expired","provider":outcome,"extensionRejected":true}),
                json!({"kind":"run","outcome":outcome,"extensionRejected":true}),
                json!({"kind":"stop","outcome":outcome,"extensionRejected":true}),
            ] {
                assert!(provider_report(value).is_err_and(|e| e.contains("IFC-008")));
            }
            let (state, c) = setup_fixture("work");
            let input = Input::RoleProviderStop {
                instance: "id".into(),
                reason: None,
                outputs: None,
                evidence: evidence(),
                subject: "owners".into(),
                target: "agent".into(),
                outcome: Some(outcome.into()),
                extension_rejected: true,
            };
            assert!(step(&state, input, &c).is_err_and(|e| e.contains("IFC-008")));
        }
    }

    #[test]
    fn lease_expired_keeps_the_declared_extension_revision() {
        let t = provider_report(
            json!({"kind":"lease-expired","provider":"failed","notStarted":false,"extensionRejected":true}),
        )
        .unwrap();
        let call = t
            .records
            .iter()
            .find(|r| r["type"] == "provider-call")
            .unwrap();
        assert_eq!(call["data"]["phase"], "ended");
        assert_eq!(call["data"]["outcome"], "failed");
        assert_eq!(call["data"]["extensionRevision"], "v0");
        assert!(
            t.decisions
                .iter()
                .any(|d| d.promises == ["OPS-007", "IFC-008"])
        );
    }

    #[test]
    fn setup_result_names_the_sign_in_action_it_raised() {
        let (mut state, c) = setup_fixture("declarations");
        state.invocations[0]["object"] = json!("agent");
        let mut environment = c.core_environment.clone();
        let contracts = &mut environment.scopes.get_mut("core").unwrap().contracts;
        contracts.get_mut("type.v1").unwrap()["spec"]["signIn"] =
            json!({"modelAccount":"/account"});
        contracts.insert(
            "model-account-hook.v1".into(),
            json!({"kind":"Operation","metadata":{"name":"model-account-hook.v1"},
                "spec":{"outputSchema":{"type":"object","required":["modelAccount"],
                    "properties":{"modelAccount":{"type":["string","null"]}}}}}),
        );
        let indexes = json!({"core":contracts});
        let agent = &mut state.objects[1];
        agent["held"] =
            json!({"environment":environment,"indexes":indexes,"contexts":{},"scope":"core"});
        agent["config"] = json!({"account":"expected-account"});
        agent["resolved_implementations"][c.qualified("model-account-hook.v1")] =
            json!({"source":"project","item":{}});

        let mut pending = transition(state);
        let fresh = evidence();
        let mut allocation = Allocation {
            evidence: &fresh,
            cursor: 0,
        };
        advance(&mut pending, &mut allocation, &c, 0).unwrap();
        let hook = pending.reply["hook"].as_str().unwrap().to_owned();
        let complete = |state: &State, completion| {
            let mut fresh = evidence();
            fresh.ids.retain(|id| !state.allocated_ids.contains(id));
            step(
                state,
                Input::Complete {
                    evidence: fresh,
                    invocation: hook.clone(),
                    attempt: 1,
                    completion,
                },
                &c,
            )
            .unwrap()
        };
        let ready = complete(&pending.state, requests::advertised_extension(&c));
        for account in [json!("expected-account"), Value::Null] {
            let ended = complete(
                &ready.state,
                requests::Completion::Result {
                    result: json!({"isError":false,"content":[],"_meta":{"test/outcome":"succeeded"},
                        "structuredContent":{"modelAccount":account}}),
                },
            );
            assert_eq!(ended.reply["_meta"]["test/outcome"], "succeeded");
            let stored = ended
                .request_replies
                .iter()
                .find(|reply| reply.invocation == "setup")
                .unwrap();
            if account.is_null() {
                let record = ended
                    .records
                    .iter()
                    .find(|r| r["type"] == "invocation-ended" && r["data"]["invocation"] == "setup")
                    .unwrap();
                let action = &record["data"]["pendingAction"];
                let id = action[0].as_str().unwrap();
                assert_eq!(action, &json!([id]));
                assert!(ended.state.pending_actions.contains_key(id));
                assert_eq!(&ended.reply["_meta"]["test/pendingAction"], action);
                assert_eq!(&stored.reply["_meta"]["test/pendingAction"], action);
            } else {
                assert!(ended.state.pending_actions.is_empty());
                assert!(ended.reply["_meta"].get("test/pendingAction").is_none());
                assert!(stored.reply["_meta"].get("test/pendingAction").is_none());
            }
        }
    }

    fn cancel_setup(state: &State, c: &Context) -> Transition {
        step(
            state,
            Input::Cancel {
                evidence: evidence(),
                invocation: "setup".into(),
                confirmation: None,
            },
            c,
        )
        .unwrap()
    }

    #[test]
    fn setup_cancellation_names_ops022_in_work_and_before_work() {
        for (phase, part, outcome) in [
            ("work", "cancelled-work", "unknown"),
            ("declarations", "cancelled", "failed"),
        ] {
            let (state, c) = setup_fixture(phase);
            let ended = cancel_setup(&state, &c);
            assert_eq!(ended.reply["_meta"]["test/outcome"], outcome);
            assert_cause(
                &ended.reply,
                "OPS-022",
                &format!("The invocation was cancelled. Required part {part} ended {outcome}."),
            );
        }
    }

    #[test]
    fn setup_failure_names_first_required_part_without_cancellation() {
        let (mut state, c) = setup_fixture("work");
        let parts = &mut state.invocations[0]["setup"]["parts"];
        *parts = json!([
            {"name":"optional","outcome":"failed","optional":true},
            {"name":"required","outcome":"unavailable"},
            {"name":"later","outcome":"failed"}
        ]);
        let mut t = transition(state);
        let evidence = evidence();
        let mut a = Allocation {
            evidence: &evidence,
            cursor: 0,
        };
        settle(&mut t, &mut a, &c, 0).unwrap();
        assert_cause(
            &t.reply,
            "OPS-022",
            "Required part required ended unavailable.",
        );
        assert!(
            !t.reply["structuredContent"]
                .to_string()
                .contains("cancelled")
        );
    }

    #[test]
    fn setup_outcome_names_the_requested_reference_without_resolving_it() {
        let (mut state, c) = fixture();
        let operation = c.qualified("set-up.v1");
        let management = &mut state.objects[3];
        management["schema_environment"]["scopes"]["core"]["contracts"]["capability.v1"] =
            json!({"kind":"Capability","spec":{"operations":[operation]}});
        management["resolved_implementations"][&operation] =
            json!({"source":"controller","item":{}});
        let path = state
            .objects
            .iter_mut()
            .find(|o| o["id"] == "agent-management")
            .unwrap();
        path["protocol"] = json!("mcp");
        let holder = state
            .objects
            .iter_mut()
            .find(|o| o["id"] == "other")
            .unwrap();
        holder["name"] = json!("resolved-interface");
        holder["state"] = json!("registered");
        holder["conduits"] = json!({"missing":{}});
        state.objects[1]["config"]["holder"] = json!({"kind":"Interface","id":"other"});
        state.invocations.push(json!({
            "id":"serving-hook","state":"in-progress","target":"agent",
            "caller":"root","hook":true
        }));

        let ended = step(
            &state,
            Input::Invoke {
                evidence: evidence(),
                request: access::AccessRequest {
                    identity: access::Identity::Object {
                        id: "agent".into(),
                        client: None,
                    },
                    tool: "management.set-up.v1".into(),
                    arguments: json!({"object":state.objects[1]["config"]["holder"]}),
                    serving: Some("serving-hook".into()),
                    readable: true,
                    authority_readable: true,
                    client_capabilities: None,
                    sign_in_login: None,
                    sign_in_return: None,
                },
                key: None,
                archive: None,
            },
            &c,
        )
        .unwrap();
        assert_cause(
            &ended.reply,
            "OPS-022",
            "test.core#set-up.v1 for Interface/other via tool management.set-up.v1 ended failed under OPS-022: Required part missing ended conflict.",
        );
        assert!(!ended.reply.to_string().contains("resolved-interface"));
    }

    #[test]
    fn cancelling_setup_ends_hook_under_ops027() {
        let (mut state, c) = setup_fixture("hook-pending");
        state.invocations.push(json!({
            "id":"hook","state":"in-progress","setup_parent":"setup","attempt":1,
            "sender":"root","caller":"root","target":"owners","operation":c.qualified("set-up-hook.v1")
        }));
        let t = cancel_setup(&state, &c);
        let hook = &t
            .request_replies
            .iter()
            .find(|r| r.invocation == "hook")
            .unwrap()
            .reply;
        assert_eq!(hook["_meta"]["test/outcome"], "unknown");
        assert_cause(hook, "OPS-027", "The invocation was cancelled");
        assert_cause(
            &t.reply,
            "OPS-022",
            "The invocation was cancelled. Required part cancelled-hook ended unknown.",
        );
    }

    #[test]
    fn optional_declared_conduit_failure_keeps_the_other_parts() {
        let (mut state, c) = setup_fixture("declarations");
        state.invocations[0]["object"] = json!("other");
        let holder = state
            .objects
            .iter_mut()
            .find(|o| o["id"] == "other")
            .unwrap();
        holder["conduits"] =
            json!({"base":{},"missing":{"optional":true},"spare":{"optional":true}});
        holder["slots"]["conduits"] =
            json!({"base":{"id":"a"},"missing":{"id":"b"},"spare":{"id":"c"}});
        for (id, name, status) in [("a", "base", "ready"), ("c", "spare", "registered")] {
            state
                .objects
                .push(json!({"kind":"Conduit","id":id,"name":name,"state":status,
                "revision":"original","nested":{"parent":"other","slot":"conduits","name":name}}));
        }
        state.objects.retain(|o| o["id"] != "root-access");
        let mut t = transition(state);
        let evidence = evidence();
        let mut a = Allocation {
            evidence: &evidence,
            cursor: 0,
        };
        advance(&mut t, &mut a, &c, 0).unwrap();
        let parts = &t.state.invocations[0]["setup"]["parts"];
        assert_eq!(parts[0]["outcome"], "succeeded");
        assert_eq!(parts[1]["diagnostics"][0]["ruleId"], "CON-004");
        assert_eq!(parts[2]["name"], "spare");
        assert_eq!(parts[2]["outcome"], "refused");
        assert_eq!(
            *parts,
            access::object(&t.state, &json!("other")).unwrap()["status"]["setup"]["parts"]
        );
        assert_eq!(t.state.invocations[0]["state"], "succeeded");
        let objects = &t.state.invocations[0]["retained"]["outputs"]["objects"];
        assert_eq!(
            *objects,
            json!([
                {"kind":"Conduit","id":"a","name":"base","state":"ready","revision":"original","nested":{"object":"other","name":"base"}},
                {"kind":"Conduit","id":"c","name":"spare","state":"registered","revision":"original","nested":{"object":"other","name":"spare"}}
            ])
        );
        assert!(t.reply["structuredContent"].get("parts").is_none());
    }

    #[test]
    fn pending_declared_open_resumes_once_or_ends_unknown_on_restart() {
        let (mut state, c) = setup_fixture("entry");
        let holder = state
            .objects
            .iter_mut()
            .find(|o| o["id"] == "other")
            .unwrap();
        holder["conduits"] = json!({"channel":{}});
        holder["state"] = json!("registered");
        state.invocations[0]["object"] = json!("other");
        state.invocations[0]["setup"]["cursor"] = json!(1);
        state.invocations[0]["setup"]["waiting"] =
            json!({"id":"opening","name":"channel","optional":false});
        state.invocations.push(json!({"id":"opening","state":"in-progress","target":"access",
            "object":"channel-id","attempt":1,"setup_parent":"setup","caller":"root","sender":"root","operation":c.qualified("open.v1")}));
        state.objects.push(
            json!({"id":"channel-id","kind":"Conduit","name":"channel","revision":"first",
            "state":"registered","nested":{"parent":"other","slot":"conduits","name":"channel"}}),
        );
        let saved = serde_json::to_vec(&state).unwrap();
        let mut t = transition(serde_json::from_slice(&saved).unwrap());
        let proof = evidence();
        let mut allocation = Allocation {
            evidence: &proof,
            cursor: 0,
        };
        t.state.invocations[1]["state"] = json!("succeeded");
        t.state.objects.last_mut().unwrap()["state"] = json!("ready");
        child_ended(&mut t, &mut allocation, &c, 1).unwrap();
        child_ended(&mut t, &mut allocation, &c, 1).unwrap();
        let setup = &t.state.invocations[0];
        assert_eq!(setup["state"], "succeeded");
        assert_eq!(setup["setup"]["parts"].as_array().unwrap().len(), 1);
        assert_eq!(setup["setup"]["parts"][0]["name"], "channel");
        assert_eq!(t.state.invocations.len(), 2);
        assert!(t.external_intents.is_empty());
        let mut interrupted = transition(serde_json::from_slice(&saved).unwrap());
        for _ in 0..2 {
            crate::requests::recover(&mut interrupted, &proof, &c).unwrap();
            assert_eq!(interrupted.state.invocations.len(), 2);
            assert!(
                interrupted
                    .state
                    .invocations
                    .iter()
                    .all(|v| v["state"] == "unknown")
            );
            assert_eq!(
                access::object(&interrupted.state, &json!("channel-id")).unwrap()["state"],
                "registered"
            );
            assert!(interrupted.external_intents.is_empty());
        }
    }

    #[test]
    fn pool_setup_leaves_owned_resources_and_their_conduits_alone() {
        let (mut state, c) = setup_fixture("declarations");
        state.objects.extend([
            json!({
                "kind":"Resource","id":"base-resource","name":"base-resource",
                "state":"ready","revision":"base-revision",
                "owner":{"kind":"Pool","id":"owners"},
                "conduits":{"link":{}},
                "slots":{"conduits":{"link":{"kind":"Conduit","id":"base-link"}}},
            }),
            json!({
                "kind":"Conduit","id":"base-link","name":"base-link",
                "state":"ready","revision":"link-revision",
                "nested":{"parent":"base-resource","slot":"conduits","name":"link"},
            }),
            json!({
                "kind":"Resource","id":"spare-resource","name":"spare-resource",
                "state":"registered","revision":"spare-revision","owner":{"kind":"Pool","id":"owners"},
            }),
        ]);
        let mut t = transition(state);
        let evidence = evidence();
        let mut a = Allocation {
            evidence: &evidence,
            cursor: 0,
        };
        advance(&mut t, &mut a, &c, 0).unwrap();

        let setup = &t.state.invocations[0];
        assert_eq!(setup["state"], "succeeded");
        assert_eq!(setup["setup"]["parts"], json!([]));
        assert_eq!(setup["retained"]["outputs"]["objects"], json!([]));
        assert_eq!(
            access::object(&t.state, &json!("spare-resource")).unwrap()["state"],
            "registered"
        );
        assert!(t.external_intents.is_empty());
    }

    #[test]
    fn fresh_setup_uses_the_pools_held_contract() {
        use crate::packages::{Catalog, Project, contract};
        use conduit_loader::{Syntax, read_bytes};

        let yaml = |bytes: &[u8]| {
            read_bytes(Syntax::Yaml, bytes)
                .unwrap()
                .iter()
                .map(|doc| doc.to_json())
                .collect::<Vec<_>>()
        };
        macro_rules! documents {
            ($($file:literal),+ $(,)?) => {
                [$(include_bytes!(concat!("../../../../spec/", $file)).as_slice()),+]
                    .into_iter().flat_map(yaml).collect()
            };
        }
        let builtin = Project {
            manifest: yaml(include_bytes!("../../../../spec/core/conduit.yaml")).pop(),
            documents: documents![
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
                "schemas/values.yaml",
            ],
            directory: None,
        };
        let templates = builtin
            .documents
            .iter()
            .filter(|doc| !contract(doc))
            .map(|doc| {
                (
                    doc["metadata"]["name"].as_str().unwrap().into(),
                    doc.clone(),
                )
            })
            .collect();
        let names = yaml(include_bytes!("../../../../spec/names.yaml"))
            .pop()
            .unwrap();
        let (core_environment, _) = Catalog::diagnostic_context(&builtin, &[], &builtin);
        let current = Context {
            builtin: Some(builtin),
            core_package: names["corePackage"].as_str().unwrap().into(),
            meta_prefix: names["metaPrefix"].as_str().unwrap().into(),
            templates,
            own_launch_receiver: false,
            credential_enforcer: false,
            record_source: "urn:test".into(),
            core_environment,
        };
        let mut earlier = current.clone();
        let old_core = earlier.builtin.as_mut().unwrap();
        let old_version = "0.0.0";
        old_core.manifest.as_mut().unwrap()["version"] = json!(old_version);
        old_core
            .documents
            .iter_mut()
            .find(|doc| doc["metadata"]["name"] == "set-up.v1")
            .unwrap()["spec"]
            .as_object_mut()
            .unwrap()
            .remove("outputSchema")
            .unwrap();
        (earlier.core_environment, _) = Catalog::diagnostic_context(old_core, &[], old_core);

        let evidence_for = |serial, suffixes| crate::Evidence {
            state_bytes: None,
            time: evidence().time,
            ids: (1..40)
                .map(|i| format!("00000000-0000-4000-8000-{:012}", serial * 100 + i))
                .collect(),
            revisions: (0..10).map(|i| format!("r{serial}-{i}")).collect(),
            suffixes: (0..suffixes)
                .map(|i| format!("{serial:02}{i:03}"))
                .collect(),
        };
        let initial = step(
            &State::default(),
            Input::FirstStart {
                epoch: 1,
                evidence: evidence_for(0, 4),
                machine: crate::Machine {
                    name: None,
                    machine_type: None,
                    conduitd_version: None,
                    platform: None,
                    lease: None,
                    hostname: "workstation.example".into(),
                    labels: BTreeMap::from([
                        (
                            "kubernetes.io/hostname".into(),
                            "workstation.example".into(),
                        ),
                        ("kubernetes.io/os".into(), "linux".into()),
                        ("kubernetes.io/arch".into(), "arm64".into()),
                    ]),
                    state: "reachable".into(),
                },
                trust_domain: "setup-holds.example".into(),
            },
            &earlier,
        )
        .unwrap()
        .state;
        let first_start_id = |template: &str| {
            initial
                .objects
                .iter()
                .find(|object| object["from"] == current.qualified(template))
                .unwrap()["id"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let root = first_start_id("root");
        let register_pool = |state: &State, context: &Context, name: &str, serial| {
            let api = &names["apiVersion"];
            let project = Project {
                manifest: Some(json!({"apiVersion":api,"address":format!("example.org/{name}")})),
                documents: vec![
                    json!({"apiVersion":api,"kind":"Pool","metadata":{"name":format!("{name}-t")},
                           "spec":{"type":current.qualified("pool.v1")}}),
                    json!({"apiVersion":api,"kind":"Pool","metadata":{"name":name},
                           "from":format!("{name}-t")}),
                    json!({"apiVersion":api,"kind":"Type","metadata":{"name":"member.v1"},
                           "spec":{"family":"Resource","machine":"none"}}),
                    json!({"apiVersion":api,"kind":"Resource","metadata":{"name":format!("{name}-member-t")},
                           "spec":{"type":"#member.v1"}}),
                    json!({"apiVersion":api,"kind":"Resource","metadata":{"name":format!("{name}-member")},
                           "from":format!("{name}-member-t"),"owner":name}),
                ],
                directory: None,
            };
            let registered = step(
                state,
                Input::RegisterProject {
                    snapshots: vec![],
                    builtin: context.builtin.clone().unwrap(),
                    project,
                    evidence: evidence_for(serial, 6),
                    request: crate::Request {
                        sender: root.clone(),
                        caller: root.clone(),
                        target: first_start_id("management"),
                        conduit: first_start_id("root-management"),
                        operation: context.qualified("register.v1"),
                    },
                },
                context,
            )
            .unwrap();
            assert_eq!(registered.reply["accepted"], true, "registration of {name}");
            registered.state
        };
        let legacy = register_pool(&initial, &earlier, "legacy", 1);
        let state = register_pool(&legacy, &current, "current", 2);
        for (pool, serial) in [("legacy", 3), ("current", 4)] {
            let setup = step(
                &state,
                Input::Invoke {
                    evidence: evidence_for(serial, 0),
                    request: access::AccessRequest {
                        identity: access::Identity::Object { id: root.clone(), client: None },
                        tool: format!("{pool}.set-up.v1"),
                        arguments: json!({"object":{"kind":"Resource","name":format!("{pool}-member")}}),
                        serving: None,
                        readable: true,
                        authority_readable: true,
                        client_capabilities: None,
                        sign_in_login: None,
                        sign_in_return: None,
                    },
                    key: None,
                    archive: None,
                },
                &current,
            )
            .unwrap();
            assert_eq!(
                setup.reply["_meta"]["io.github.shrav-k.conduit/outcome"],
                "succeeded"
            );
            if pool == "legacy" {
                assert!(setup.reply.get("structuredContent").is_none());
            } else {
                assert_eq!(setup.reply["structuredContent"], json!({"objects":[]}));
            }
        }
    }

    fn refused_part(child_request: bool, sender: &str) -> Transition {
        let (mut state, mut c) = fixture();
        state.objects[0]["conduits"] = json!({"child":{}});
        state.objects[0]["slots"] = json!({"conduits":{"child":{"id":"child"}}});
        state.objects.push(json!({"kind":"Conduit","id":"child","name":"child","consumer":"root","target":"management","state":"registered","open":false,"protocol":"mcp","operations":[],"nested":{"parent":"root","slot":"conduits","name":"child"}}));
        if child_request {
            // A candidate request exists, but the target's operation contract cannot resolve.
            state.objects[4]["schema_environment"]["scopes"]["core"]["contracts"]
                .as_object_mut()
                .unwrap()
                .remove("open.v1");
            state.objects[4].as_object_mut().unwrap().remove("type");
        } else {
            let access_path = format!("{sender}-access");
            state.objects.retain(|o| o["id"] != access_path);
        }
        // Supply the subject invocation directly to exercise each setup-part branch.
        state.invocations.push(json!({"id":"setup","state":"in-progress","target":"management","object":"root","caller":"root","sender":sender,"conduit":format!("{sender}-management"),"operation":c.qualified("set-up.v1"),"arguments":{"object":"root"},"attempt":1,"contract":{"spec":{}},"setup":{"phase":"declarations","cursor":0,"parts":[]}}));
        c.templates.clear();
        let mut t = transition(state);
        let e = evidence();
        let mut a = Allocation {
            evidence: &e,
            cursor: 0,
        };
        advance(&mut t, &mut a, &c, 0).unwrap();
        crate::explain::first_text(&mut t.reply, &c);
        let part = &t.state.invocations[0]["setup"]["parts"][0];
        assert_eq!(part["outcome"], "refused");
        assert_eq!(part["diagnostics"][0]["ruleId"], "ACC-001");
        assert_eq!(t.state.objects[0]["status"]["setup"]["parts"][0], *part);
        assert_cause(&t.reply, "OPS-022", "Required part child ended refused.");
        assert!(
            t.reply["content"][0]["text"]
                .as_str()
                .unwrap()
                .starts_with("failed: ")
        );
        t
    }
    #[test]
    fn setup_part_without_request_has_operation_but_no_tool_and_records_rule() {
        let t = refused_part(false, "root");
        let r =
            &t.state.invocations[0]["setup"]["parts"][0]["diagnostics"][0]["properties"]["refusal"];
        assert_eq!(r["operation"], "test.core#open.v1");
        assert!(r["named"].get("tool").is_none());
        assert_eq!(r["tier"], 2);
        let records: Vec<_> = t
            .records
            .iter()
            .filter(|r| r["data"]["reason"] == "refused")
            .collect();
        assert_eq!(records.len(), 2);
        for r in records {
            assert_eq!(r["data"]["ruleId"], "ACC-001");
            assert_eq!(r["data"]["refusalTier"], 2);
        }
    }
    #[test]
    fn setup_part_without_request_uses_the_sender_for_disclosure() {
        let t = refused_part(false, "agent");
        let refusal =
            &t.state.invocations[0]["setup"]["parts"][0]["diagnostics"][0]["properties"]["refusal"];
        assert_eq!(refusal["tier"], 1);
        for key in ["target", "exists", "conduits"] {
            assert!(refusal.get(key).is_none());
        }
        for event in ["access-decision", "request-ended"] {
            let record = t.records.iter().find(|r| r["type"] == event).unwrap();
            assert_eq!(record["data"]["ruleId"], "ACC-001");
            assert_eq!(record["data"]["caller"], "root");
            assert_eq!(record["data"]["consumer"], "agent");
            assert_eq!(record["data"]["refusalTier"], refusal["tier"]);
        }
    }
    #[test]
    fn setup_part_copies_child_protocol_error_diagnostics_and_reason() {
        let t = refused_part(true, "root");
        let r =
            &t.state.invocations[0]["setup"]["parts"][0]["diagnostics"][0]["properties"]["refusal"];
        assert_eq!(r["named"]["tool"], "access.open.v1");
        assert_eq!(r["named"]["conduit"], "access");
    }
    #[test]
    fn setup_refuses_restricted_declared_open_before_dispatch() {
        let (mut state, c) = setup_fixture("declarations");
        state.invocations[0]["object"] = json!("other");
        let holder = state
            .objects
            .iter_mut()
            .find(|o| o["id"] == "other")
            .unwrap();
        holder["conduits"] = json!({"child":{}});
        holder["slots"] = json!({"conduits":{"child":{"id":"child"}}});
        state.objects.push(json!({"kind":"Conduit","id":"child","name":"child","consumer":"other","target":"management","state":"registered","open":false,"protocol":"mcp","operations":[],"nested":{"parent":"other","slot":"conduits","name":"child"}}));
        let path = state
            .objects
            .iter_mut()
            .find(|o| o["id"] == "root-access")
            .unwrap();
        path["operations"] = json!({(c.qualified("open.v1")):{"rate":{"calls":1,"per":"1s"}}});
        let mut t = transition(state);
        let e = evidence();
        let mut a = Allocation {
            evidence: &e,
            cursor: 0,
        };
        advance(&mut t, &mut a, &c, 0).unwrap();
        let part = &t.state.invocations[0]["setup"]["parts"][0];
        assert_eq!(part["diagnostics"][0]["ruleId"], "ACC-014", "{part}");
        assert_eq!(part["outcome"], "unavailable");
        assert!(t.external_intents.is_empty());
        assert_eq!(
            access::object(&t.state, &json!("child")).unwrap()["open"],
            false
        );
    }

    #[test]
    fn delayed_start_checks_placement_before_secret_read_or_run() {
        let (mut state, c) = setup_fixture("implementations");
        state
            .objects
            .iter_mut()
            .find(|o| o["id"] == "owners")
            .unwrap()["machine"] = json!("machine");
        state.objects.push(json!({"kind":"Conduit","id":"placement","name":"placement","consumer":"root","target":"machine","state":"ready","open":true,"protocol":"mcp","operations":{(c.qualified("set-up.v1")):{"when":"true"}}}));
        let mut t = transition(state);
        let e = evidence();
        let mut a = Allocation {
            evidence: &e,
            cursor: 0,
        };
        crate::secrets::prepare_run(&mut t, &mut a, &c, 0).unwrap();
        let part = &t.state.invocations[0]["setup"]["parts"][0];
        assert_eq!(part["diagnostics"][0]["ruleId"], "ACC-014", "{part}");
        assert_eq!(part["outcome"], "unavailable");
        assert!(t.external_intents.is_empty());
        assert_eq!(t.state.invocations.len(), 1);
        assert!(t.state.invocations[0].get("secret_reads").is_none());
    }
}

#[cfg(test)]
mod completion_fixture;
#[cfg(test)]
mod guest_tests;
