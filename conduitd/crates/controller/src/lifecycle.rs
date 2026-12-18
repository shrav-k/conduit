//! Ordered setup parts and Conduit lifecycle. All runner work is an intent; reports are
//! explicit inputs. Pending plans live with their invocation and survive serialization.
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
    },
    InspectRun {
        state: String,
    },
    ProviderInspectionEnded {
        outcome: String,
        #[serde(default, rename = "extensionRejected")]
        extension_rejected: bool,
    },
    Run {
        outcome: String,
        #[serde(default)]
        url: Option<String>,
        #[serde(default)]
        operation: Option<String>,
        #[serde(default, rename = "extensionRejected")]
        extension_rejected: bool,
    },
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
    ProviderRunUnproved {
        operation: String,
    },
    ProviderBridgeUninitialized {
        operation: String,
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
        "register-replacement.v1",
    ]
    .iter()
    .any(|n| op == c.qualified(n))
        || crate::cascade::handles(op, c)
}
fn named<'a>(s: &'a State, route: &Value, c: &Context) -> Option<&'a Value> {
    if crate::cascade::handles(route["operation"].as_str().unwrap_or(""), c) {
        return access::object(s, &route["target"]);
    }
    if route["operation"] == c.qualified("lift.v1") {
        return access::object(s, &route["target"]);
    }
    let key = if route["operation"] == c.qualified("unregister.v1") {
        "object"
    } else if route["operation"] == c.qualified("open.v1")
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
    if !handles(op, c) && op != c.qualified("retire.v1") {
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
    if op == c.qualified("register-replacement.v1") {
        let n = route["arguments"]["nested"].as_str().unwrap_or("");
        if o["kind"] == "Pool"
            || o["first_start"] == true
            || o.get("spec").is_some()
            || o["conduits"].get(n).is_none()
        {
            return Ok(Some(("invalid", "LIF-009")));
        }
        if s.objects.iter().any(|v| {
            v["nested"]["parent"] == o["id"]
                && v["nested"]["slot"] == "conduits"
                && v["nested"]["name"] == n
                && v["state"] != "retired"
        }) {
            return Ok(Some(("conflict", "LIF-029")));
        }
    }
    if retire || op == c.qualified("unregister.v1") {
        if let Some(reason) = crate::retirement::preflight(s, o, !retire) {
            return Ok(Some(reason));
        }
        if !retire && o["revision"] != route["arguments"]["revision"] {
            return Ok(Some(("conflict", "REV-002")));
        }
    }
    if busy(s, &o["id"], route.get("cascade_parent")) {
        return Ok(Some(("conflict", "REV-014")));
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
) -> Result<()> {
    if crate::cascade::handles(
        t.state.invocations[i]["operation"].as_str().unwrap_or(""),
        c,
    ) {
        return crate::cascade::begin(t, a, c, i);
    }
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
    if op == c.qualified("register-replacement.v1") {
        let outputs = crate::registration::replacement(t, a, c, &o, &v["arguments"]["nested"])?;
        if let Some(rule) = outputs["rule"].as_str() {
            // Validation precedes dispatch in the public wrapper (see replacement preflight).
            return Err(format!("replacement was not validated: {rule}"));
        }
        change(
            t,
            a,
            c,
            i,
            &outputs["object"]["id"],
            "registered",
            json!({"state":"registered"}),
        )?;
        cite(
            t,
            "register-nested-replacement",
            &[
                "LIF-008", "LIF-009", "TPL-102", "TPL-120", "OBJ-003", "ACC-033",
            ],
            &outputs["object"]["id"],
        );
        return requests::finish(t, a, c, i, "succeeded", outputs, json!([]), None);
    }
    t.state.invocations[i]["setup"] = json!({"phase":"declarations","parts":[],"cursor":0});
    cite(
        t,
        "begin-setup",
        &["LIF-042", "LIF-044", "IMP-002", "REV-004"],
        &o["id"],
    );
    advance(t, a, c, i)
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
            Some("ACC-001" | "CON-036" | "ACC-039" | "ACC-014" | "ACC-019" | "ACC-034" | "REV-014")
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
    t: &Transition,
    parent: &Value,
    target: &Value,
    operation: &str,
    arguments: Value,
    c: &Context,
) -> Result<Option<access::AccessRequest>> {
    // ACC-033: all candidate evaluations share one call-local view.
    let view = access::PublicationView::new(&t.state, c);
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
        if access::evaluate(&t.state, &view, &request, c, true)?
            .reason
            .is_none()
        {
            return Ok(Some(request));
        }
        refused = Some(request);
    }
    Ok(refused)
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
fn advance(t: &mut Transition, a: &mut Allocation<'_>, c: &Context, i: usize) -> Result<()> {
    let v = t.state.invocations[i].clone();
    let o = access::object(&t.state, &v["object"])
        .ok_or("setup object disappeared")?
        .clone();
    if v["cancelled"] == true {
        return settle(t, a, c, i);
    }
    if o["state"] == "retired" {
        // LIF-044: retirement prohibits new work, but cannot discard a dispatched
        // part's eventual effect. In particular a channel cannot settle a run.
        if v["setup"]["phase"] == "entry"
            || v["setup"]["phase"] == "hook-pending"
            || v["setup"]["phase"] == "account-pending"
            || v["setup"]["phase"] == "undo-pending"
            || v["setup"]["run_phase"]
                .as_str()
                .is_some_and(|p| p != "ended")
            || v["setup"]["channels"]
                .as_object()
                .into_iter()
                .flat_map(|m| m.values())
                .any(|p| p == "pending")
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
                    if let Some(request) = request_for(t, &v, &target, &op, args.clone(), c)? {
                        requests::invoke_part(t, a, &request, None, c, Some(&v))?;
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
        if let Some(diagnostic) = crate::login_resource::run_diagnostic(&t.state, &o) {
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
            return settle(t, a, c, i);
        }
        if let Some(run) = run
            && !crate::secrets::store(&o, c)
        {
            t.state.invocations[i]["setup"]["item"] = run;
            t.state.invocations[i]["setup"]["run_phase"] = json!("inspect-run");
            let runtime_unavailable = o
                .get("runtime")
                .is_some_and(|r| access::object(&t.state, r).is_none_or(|v| v["state"] != "ready"));
            if runtime_unavailable {
                part(t, i, "run", "unavailable", true, false, Value::Null);
                t.state.invocations[i]["setup"]["run_phase"] = json!("ended");
            } else {
                emit(t, a, c, i, "inspect-run.v1", json!({}), None)?;
                if t.state.invocations[i]["state"] != "in-progress" {
                    return Ok(());
                }
            }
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
    let machine =
        access::object_by_id(&t.state, &o["machine"]).ok_or("run Machine missing (MCH-021)")?;
    let machine = crate::machines::legacy(&t.state, machine)?;
    let mut inputs = json!({"object":o["id"],"machine":machine});
    inputs
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let runtime = o.get("runtime").and_then(|r| access::object(&t.state, r));
    let mut intent = json!({"epoch":t.state.epoch()?,"kind":if runtime.is_some(){"provider-call"}else{"builtin-runner"},"operation":c.qualified(operation),"invocation":v["id"],"caller":v["caller"],"subject":o["id"],"inputs":inputs});
    if c.is_run_operation(intent["operation"].as_str().unwrap()) {
        // A keyed retry may retain the invocation ID. Bind the queued work
        // to this decision, including the last handoff in the machine role.
        intent["placement"] = v["placement"]["placement"].clone();
    }
    if operation == "run.v1" && crate::secrets::is_own_runner_provider(&o, c) {
        intent["observeProviderExit"] = json!(true);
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
        facts["invocation"] = v["id"].clone();
        t.state.invocations[i]["provider_call"] = facts;
    }
    let provider_call = intent["kind"] == "provider-call";
    if !provider_call || !crate::secrets::restart_if_needed(t, a, c, i, Some(&intent))? {
        t.external_intents.push(intent);
    }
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
    let mut environment_bindings = item["environment"].clone();
    let mut login_directories = serde_json::Map::new();
    if let Some(id) = crate::login_resource::id(o)
        && let Some(entries) = environment_bindings.as_object_mut()
    {
        entries.retain(|name, pointer| {
            if *pointer == o["login_resource_place"] {
                login_directories.insert(name.clone(), id.clone());
                false
            } else {
                true
            }
        });
    }
    let environment = bindings(
        &o["config"],
        &environment_bindings,
        &mut secrets["environment"],
    )?;
    let arguments = bindings(
        &o["config"],
        &item["packageArguments"],
        &mut secrets["packageArguments"],
    )?;
    let run_schema = &c
        .core_environment
        .scopes
        .values()
        .flat_map(|s| s.contracts.values())
        .find(|d| d["kind"] == "Operation" && d["metadata"]["name"] == "run.v1")
        .ok_or("missing run contract")?["spec"]["inputSchema"]["properties"]["identity"];
    let identity = json!({"materializeFor":v["object"],"environmentNames":run_schema["properties"]["environment"]["required"],"fileNames":run_schema["properties"]["files"]["required"]});
    let mut inputs = json!({"item":item,"environment":environment,"packageArguments":arguments,"identity":identity});
    if !login_directories.is_empty() {
        inputs["loginDirectories"] = Value::Object(login_directories);
    }
    Ok((inputs, secrets))
}
enum ProviderRefusal {
    Discovery,
    NotReached,
    Restart(Option<&'static str>),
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
    if facts["operation"] != operation || facts["made"] == true || v["cancelled"] == true {
        t.reply = json!({"ignored":true});
        return Ok(());
    }
    let subject = v["object"].clone();
    let provider = facts["target"]
        .as_str()
        .ok_or("provider call has no target")?;
    let (rule, message) = match failure {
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
    let message = if operation == c.qualified("run.v2") {
        format!("run.v2: {message}")
    } else {
        message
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
        .map_or_else(|| c.qualified("run.v1"), str::to_owned)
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
    let v = t.state.invocations[i].clone();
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
    if let Report::PlacementLost { placement } = &report {
        if v["placement"]["placement"] != *placement
            || v["placement"]["permitted"] != true
            || v["provider_call"]["made"] == true
            || v["cancelled"] == true
        {
            t.reply = json!({"ignored":true});
            return Ok(());
        }
        crate::secrets::launch_failed(&mut t.state, i);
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
        }
        | Report::ProviderInspectionEnded {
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
        return requests::role_refusal(t, &mut a, c, i, matches!(report, Report::EpochRefused));
    }
    if let Report::ProviderCallReady {
        operation,
        placement,
    } = &report
    {
        let mut facts = v["provider_call"].clone();
        if facts["operation"] != *operation || facts["made"] == true || v["cancelled"] == true {
            t.reply = json!({"ignored":true});
            return Ok(());
        }
        if c.is_run_operation(operation)
            && !crate::placement::current(&t.state, &v["id"], &v["object"], placement)
        {
            // No call was made. The runner settles the part with its normal
            // executor, so retirement cleanup still has somewhere to go.
            t.reply = json!({"accepted":false,"placementLost":true});
            return Ok(());
        }
        facts["phase"] = json!("made");
        requests::record(t, &mut a, c, "provider-call", facts)?;
        t.state.invocations[i]["provider_call"]["made"] = json!(true);
        if c.is_run_operation(operation) {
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
        if operation != c.qualified("run.v2")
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
    if run_operation == c.qualified("run.v2")
        && let Report::Run {
            outcome, url: None, ..
        } = &mut report
        && outcome == "succeeded"
    {
        *outcome = "unknown".into();
    }
    let bridge_failure = match &report {
        Report::ProviderRunUnproved { operation } => Some((
            operation,
            "IFC-060",
            "no TLS connection proved the certificate issued for the Instance under IFC-060 and IFC-017.",
        )),
        Report::ProviderBridgeUninitialized { operation } => Some((
            operation,
            "IFC-017",
            "the bridge's MCP session could not be initialized.",
        )),
        _ => None,
    };
    if let Some((operation, _, _)) = bridge_failure
        && (v["provider_call"]["operation"] != *operation
            || v["provider_call"]["made"] != true
            || v["cancelled"] == true)
    {
        t.reply = json!({"ignored":true});
        return Ok(());
    }
    // Failed and uncertain calls supply no state. Neither authorizes a start.
    if let Report::ProviderInspectionEnded { outcome, .. } = &report {
        if !matches!(outcome.as_str(), "failed" | "unknown") {
            return Err(
                "An inspection without a state must have failed or be unknown (IFC-055).".into(),
            );
        }
        if v["provider_call"]["operation"] != c.qualified("inspect-run.v1")
            || v["provider_call"]["made"] != true
        {
            t.reply = json!({"ignored":true});
            return Ok(());
        }
        let facts = t.state.invocations[i]
            .as_object_mut()
            .unwrap()
            .remove("provider_call")
            .unwrap();
        end_provider_call(t, &mut a, c, facts, outcome, json!({}), extension_rejected)?;
        let object = t
            .state
            .objects
            .iter_mut()
            .find(|o| o["id"] == v["object"])
            .ok_or("run subject missing")?;
        observe_run(object, "unknown", &evidence.time)?;
        let (rule, message) = if extension_rejected {
            (
                "IFC-008",
                "Provider rejected implementation-interface v0 (IFC-008). Install a compatible provider.",
            )
        } else if outcome == "unknown" {
            (
                "IFC-009",
                "Provider inspection outcome unknown (IFC-009). Inspect again before starting.",
            )
        } else {
            (
                "IFC-055",
                "Provider inspection failed (IFC-055). Check the provider and inspect again before starting.",
            )
        };
        return provider_part_unavailable(
            t,
            &mut a,
            c,
            i,
            json!({
                "ruleId":rule, "level":"error", "message":{"text":message}
            }),
        );
    }
    let provider_outcome = match &report {
        Report::InspectRun { state } => Some((
            c.qualified("inspect-run.v1"),
            "succeeded",
            json!({"state":state}),
        )),
        Report::Run { outcome, url, .. } => {
            let outputs = match (outcome.as_str(), url) {
                ("succeeded", Some(url)) => json!({"url":url}),
                _ => json!({}),
            };
            Some((run_operation.clone(), outcome.as_str(), outputs))
        }
        Report::Stop { outcome, .. } => Some((c.qualified("stop.v1"), outcome.as_str(), json!({}))),
        Report::ProviderRunUnproved { operation }
        | Report::ProviderBridgeUninitialized { operation } => {
            if *operation == c.qualified("inspect-run.v1") {
                Some((operation.clone(), "succeeded", json!({"state":"running"})))
            } else if c.is_run_operation(operation) {
                Some((operation.clone(), "succeeded", json!({})))
            } else {
                return Err(
                    "a provider bridge report requires run.v1, run.v2 or inspect-run.v1".into(),
                );
            }
        }
        _ => None,
    };
    if let Some((operation, outcome, outputs)) = provider_outcome
        && v["provider_call"]["operation"] == operation
    {
        let facts = v["provider_call"].clone();
        // The retirement handler uses the pending operation in its part report.
        if v.get("retirement").is_none() || !matches!(report, Report::Run { .. }) {
            t.state.invocations[i]
                .as_object_mut()
                .unwrap()
                .remove("provider_call");
        }
        end_provider_call(t, &mut a, c, facts, outcome, outputs, extension_rejected)?;
    }
    if let Some((operation, rule, message)) = bridge_failure {
        let object = t
            .state
            .objects
            .iter_mut()
            .find(|o| o["id"] == v["object"])
            .ok_or("run subject missing")?;
        observe_run(object, "running", &evidence.time)?;
        // The run succeeded even though the controller cannot use its endpoint.
        // OPS-022 still counts that effect when settling the enclosing change.
        if c.is_run_operation(operation) {
            let part = if v.get("retirement").is_some() {
                "retirement"
            } else {
                "setup"
            };
            t.state.invocations[i][part]["run_effect_observed"] = json!(true);
        }
        if v.get("retirement").is_none() {
            change(
                t,
                &mut a,
                c,
                i,
                &v["object"],
                "setup-part-reported",
                json!({"partOperation":operation,"outcome":"unavailable","runState":"running","ruleId":rule}),
            )?;
        }
        if rule == "IFC-060" {
            cite(
                t,
                "refuse-unproved-provider-run",
                &["IFC-060", "IFC-017", "PRV-009"],
                &v["object"],
            );
        } else {
            cite(
                t,
                "report-uninitialized-provider-bridge",
                &["IFC-017", "PRV-009"],
                &v["object"],
            );
        }
        let subject = v["object"].as_str().unwrap();
        let text = format!(
            "The runtime provider reported a running process for object {subject}, but {message}"
        );
        let text = if *operation == c.qualified("run.v2") {
            format!("run.v2: {text}")
        } else {
            text
        };
        let diagnostic = json!({"ruleId":rule,"level":"error","message":{"text":text}});
        return provider_part_unavailable(t, &mut a, c, i, diagnostic);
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
            json!({"operation":c.qualified("inspect-run.v1"),"runState":state})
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
        &["REC-001", "REC-002", "REC-003", "PRV-009"],
        &v["object"],
    );
    match report {
        Report::InspectRun { state } if phase == "inspect-run" => {
            if !["running", "stopped", "unknown"].contains(&state.as_str()) {
                return Err("invalid run state".into());
            }
            let o = t
                .state
                .objects
                .iter_mut()
                .find(|o| o["id"] == v["object"])
                .ok_or("run subject missing")?;
            observe_run(o, &state, &evidence.time)?;
            cite(
                t,
                "observe-run",
                &["INST-001", "PRV-009", "LIF-011", "OBS-002", "OBS-003"],
                &v["object"],
            );
            if state == "stopped"
                && v["cancelled"] != true
                && access::object(&t.state, &v["object"]).unwrap()["state"] != "retired"
            {
                return crate::secrets::prepare_run(t, &mut a, c, i);
            }
            if state == "running" {
                t.state.invocations[i]["setup"]["reusedRun"] = json!(true);
            }
            part(
                t,
                i,
                "run",
                if state == "running" {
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
        Report::Run { outcome, url, .. } if phase == "run" => {
            if !["succeeded", "failed", "unknown"].contains(&outcome.as_str()) {
                return Err("invalid run outcome".into());
            }
            let runtime = access::object(&t.state, &v["object"])
                .unwrap()
                .get("runtime")
                .is_some();
            let outcome = if outcome == "succeeded" && runtime && url.is_none() {
                "unknown"
            } else {
                outcome.as_str()
            };
            if outcome != "failed" {
                let object = t
                    .state
                    .objects
                    .iter_mut()
                    .find(|o| o["id"] == v["object"])
                    .ok_or("run subject missing")?;
                observe_run(
                    object,
                    if outcome == "succeeded" {
                        "running"
                    } else {
                        "unknown"
                    },
                    &evidence.time,
                )?;
            }
            crate::secrets::launch_reported(&mut t.state, i, outcome);
            part(t, i, "run", outcome, true, false, Value::Null);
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
pub(crate) fn machine_run_unavailable(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    message: String,
) -> Result<()> {
    let subject = t.state.invocations[i]["object"].clone();
    cite(t, "unavailable-machine-run", &["MCH-020"], &subject);
    let diagnostic = json!({"ruleId":"MCH-020","level":"error","message":{"text":message}});
    finish_run_part(t, a, c, i, "unavailable", Some(diagnostic))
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

pub(crate) fn cancel(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
) -> Result<()> {
    crate::secrets::cancel(t, a, c, i)?;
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

// PRV-009. Registration establishes the transition time, never a heartbeat.
// The private Machine provider has no Instance or run condition of its own.
pub(crate) fn initial_run_condition(o: &mut Value, c: &Context, time: &str) -> Result<()> {
    if o.get("machine").is_some()
        && matches!(o["kind"].as_str(), Some("Agent" | "Resource"))
        && let Some(items) = o["resolved_implementations"].as_object()
        && !items.contains_key(&c.qualified("start-instance.v1"))
        && !items.contains_key(&c.qualified("get-secret.v1"))
        && items
            .values()
            .any(|x| x["item"].get("command").is_some() || x["item"].get("package").is_some())
    {
        observe_run(o, "unknown", time)?;
    }
    Ok(())
}

// Keep ended observations internally; CLI inspection can describe their history
// separately without extending the specification's current-condition schema.
pub(crate) fn observe_run(object: &mut Value, state: &str, time: &str) -> Result<()> {
    let status = match state {
        "running" => "true",
        "stopped" => "false",
        _ => "unknown",
    };
    let source = object
        .get("runtime")
        .map(|r| format!("urn:uuid:{}", access::id(r).as_str().unwrap()))
        .unwrap_or_else(|| "urn:conduit:builtin-runner".into());
    if !object["status"]["conditions"].is_array() {
        object["status"]["conditions"] = json!([]);
    }
    let previous = object["status"]["conditions"]
        .as_array()
        .unwrap()
        .iter()
        .position(|p| p["type"] == "running");
    let old = previous
        .map(|p| object["status"]["conditions"][p].clone())
        .unwrap_or(Value::Null);
    let changed = old["status"] != status;
    if changed && !old.is_null() {
        if !object["past_conditions"].is_array() {
            object["past_conditions"] = json!([]);
        }
        object["past_conditions"]
            .as_array_mut()
            .unwrap()
            .push(json!({"condition":old,"endedAt":time}));
    }
    let transition = if changed {
        json!(time)
    } else {
        old["lastTransitionTime"].clone()
    };
    let mut condition = json!({"type":"running","status":status,"reason":match state {"running"=>"run-running","stopped"=>"run-stopped",_=>"run-unknown"},"message":format!("The run is {state}."),"lastTransitionTime":transition,"source":source});
    if state != "unknown" {
        condition["lastHeartbeatTime"] = json!(time);
    } else if let Some(time) = old.get("lastHeartbeatTime") {
        condition["lastHeartbeatTime"] = time.clone();
    }
    let conditions = object["status"]["conditions"].as_array_mut().unwrap();
    if let Some(p) = previous {
        conditions[p] = condition;
    } else {
        conditions.push(condition);
    }
    Ok(())
}

#[cfg(test)]
mod observation_tests {
    use super::*;
    #[test]
    fn ended_run_condition_is_past_and_running_is_current() {
        let mut object = json!({"status":{},"state":"ready"});
        observe_run(&mut object, "stopped", "2026-11-10T00:00:00Z").unwrap();
        observe_run(&mut object, "running", "2026-11-10T00:00:01Z").unwrap();
        assert_eq!(object["status"]["conditions"][0]["reason"], "run-running");
        assert_eq!(
            object["past_conditions"][0]["condition"]["reason"],
            "run-stopped"
        );
        assert_eq!(
            object["past_conditions"][0]["endedAt"],
            "2026-11-10T00:00:01Z"
        );
        observe_run(&mut object, "running", "2026-11-10T00:00:02Z").unwrap();
        assert_eq!(
            object["status"]["conditions"][0]["lastTransitionTime"],
            "2026-11-10T00:00:01Z"
        );
        assert_eq!(object["past_conditions"].as_array().unwrap().len(), 1);
        observe_run(&mut object, "unknown", "2026-11-10T00:00:03Z").unwrap();
        assert_eq!(object["status"]["conditions"][0]["status"], "unknown");
        assert_eq!(
            object["status"]["conditions"][0]["lastHeartbeatTime"],
            "2026-11-10T00:00:02Z"
        );
        assert_eq!(object["state"], "ready");
    }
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
            Some("run") => "run.v1",
            Some("stop") => "stop.v1",
            _ => "inspect-run.v1",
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
            serde_json::from_value(value).unwrap(),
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
    fn inspection_without_state_cannot_succeed() {
        assert!(provider_report(json!({"kind":"provider-inspection-ended","outcome":"unknown","extensionRejected":true})).is_err_and(|e|e.contains("IFC-008")));
        assert!(
            provider_report(json!({"kind":"provider-inspection-ended","outcome":"succeeded"}))
                .is_err()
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
