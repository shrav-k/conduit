//! One Resource, one held storage generation. No path or provider is selected
//! from client input. A receipt is evidence only for the exact committed call.
use crate::{
    Allocation, Context, Result, State, Transition, access, explain, instances, lifecycle,
    machines, requests,
};
use serde_json::{Value, json};

pub const UNKNOWN_ERASURE: &str = "Resource erasure is unknown (OPS-012). Repeat the matching keyed purge with fresh approval or reconcile the original invocation.";
pub const SUPERSEDED_ERASURE: &str = "A later signed purge superseded this invocation (OPS-012). Check the later purge before requesting another.";
pub const UNPROVED_ERASURE: &str = "Reconciliation left the Resource data claim in place (LIF-035). Use a fresh signed purge with a new key to obtain provider proof.";
pub const PARTIAL_ERASURE: &str = "Resource erasure stopped (LIF-035). An attempt may have changed directory permissions or stopped after removing some data. Check ownership and release all mounts before a fresh signed purge.";
pub const PRIOR_ERASURE: &str = "Resource erasure was refused before removal (LIF-035), but an earlier provider receipt confirms that a prior attempt erased this storage generation. Check what now occupies the storage and reconcile the earlier invocation before a fresh signed purge.";
pub const OWNER_ACCESS_ERASURE: &str = "Resource erasure stopped (LIF-035). The Machine could not restore owner access to a directory without owner read permission: that needs fchmodat2 (Linux 6.6 or later) or a mounted /proc. Upgrade the kernel, allow fchmodat2 or mount /proc before a fresh signed purge.";

/// The one closed `erasureCause` a native or guest provider may report on a
/// failed erasure. A missing or unrecognized code is not a cause.
pub const OWNER_ACCESS_UNAVAILABLE: &str = "owner-access-unavailable";

pub fn conflict(rule: &str, message: &str) -> Option<&'static str> {
    match (rule, message) {
        ("OPS-012", UNKNOWN_ERASURE) => Some(UNKNOWN_ERASURE),
        ("OPS-012", SUPERSEDED_ERASURE) => Some(SUPERSEDED_ERASURE),
        ("LIF-035", UNPROVED_ERASURE) => Some(UNPROVED_ERASURE),
        _ => None,
    }
}

const VERIFY_STORAGE: &str =
    "Verify the original storage, provider and runtime, stop all units and release every mount.";

/// Only these static repairs may cross the provider boundary. A private
/// session error, provider message or filesystem path must never reach a client.
pub fn repair(rule: &str) -> Option<&'static str> {
    Some(match rule {
        "IFC-037" => "Verify implementation-interface v0 and resourceErasure v1 at discovery.",
        "IFC-055" => "Check the original provider program and its private connection.",
        "MCH-019" => "Check the guest admission, host and selected Machine provider command.",
        "MCH-026" => "Verify the original admitted runtime on the acting connection.",
        "MCH-036" => "Check the current Machine role and controller epoch before retrying.",
        "PRV-013" => "Verify the original provider and its held revision.",
        "OPS-012" => SUPERSEDED_ERASURE,
        "LIF-035" => VERIFY_STORAGE,
        "IFC-057" => "Remove reserved names and private inputs from the provider launch binding.",
        "CTR-017" => "Restore the original provider Type before retrying.",
        "REC-007" => "Restore recording and verify the committed request before retrying.",
        _ => return None,
    })
}

pub(crate) fn unverified() -> explain::Rejection {
    let mut rejection = explain::Rejection::new("unavailable", "LIF-035");
    rejection.diagnostics = Some(json!([{"ruleId":"LIF-035","level":"error","message":{
        "text":format!("purge.v1 reports unavailable under LIF-035. {VERIFY_STORAGE}")}}]));
    rejection
}

/// Native ownership is the local Machine serving its own storage. Revision
/// changes require current approval but do not create a new home. Guest
/// storage still requires the entire provider and runtime binding.
pub fn same_storage(previous: &Value, current: &Value) -> bool {
    previous == current
        || previous["native"] == true
            && current["native"] == true
            && ["resourceId", "storage", "machine", "provider"]
                .iter()
                .all(|&field| {
                    current[field].as_str().is_some_and(|s| !s.is_empty())
                        && previous[field] == current[field]
                })
}

pub(crate) fn binding(s: &State, c: &Context, o: &Value, except: Option<&Value>) -> Option<Value> {
    let id = &o["id"];
    let observed = s.resource_storage.get(id.as_str()?)?;
    // An invalid login binding cannot establish that the home is unused.
    // Check the same LGN-013 invariant as store open, including at handoff.
    crate::login_resource::validate_store(s).ok()?;
    if o["kind"] != "Resource"
        || o.get("spec").is_some()
        || o["state"] != "retired"
        || o["shutdown"] != "confirmed"
        || !o["volume"].is_null()
        || lifecycle::busy(s, id, except)
        || s.invocations
            .iter()
            .any(|v| v["state"] == "in-progress" && v["target"] == *id)
        || s.objects
            .iter()
            .any(|x| crate::login_resource::id(x) == Some(id) && x["state"] != "retired")
    {
        return None;
    }
    let machine = match o.get("machine") {
        Some(m) => access::object_by_id(s, m.get("id").unwrap_or(m))?,
        None => s.objects.iter().find(|m| {
            m["kind"] == "Machine" && m["first_start"] == true && m.get("spec").is_none()
        })?,
    };
    if machine["kind"] != "Machine" || machine.get("spec").is_some() {
        return None;
    }
    let provider = machines::execution_provider(s, machine, c).ok()?;
    let local = machine["first_start"] == true;
    let row = instances::storage_owner(s, id, &machine["id"], &provider, local)?;
    let (storage, instance, runtime, revision) = if local {
        let generation = o["_resource_generation"].as_str()?;
        if !o["runtime"].is_null()
            || o["_resource_home"] != "present"
            || observed != generation && observed != "absent"
        {
            return None;
        }
        (
            json!(generation),
            Value::Null,
            Value::Null,
            machine["revision"].clone(),
        )
    } else {
        let r = row?;
        if observed != "absent" || !o["_resource_home"].is_null() {
            return None;
        }
        (
            json!(r.key.instance),
            json!(r.key.instance),
            json!(r.key.runtime),
            r.bound_provider(s)?["revision"].clone(),
        )
    };
    let binding = json!({"resourceId":id,"revision":o["revision"],"machine":machine["id"],
        "provider":provider,"providerRevision":revision,"runtimeIdentity":runtime,
        "instance":instance,"storage":storage,"native":local});
    // A missing path alone proves nothing. Only an outstanding generation
    // with a committed attempt can be checked against the provider ledger.
    // Reconciliation ends the uncertainty but supplies no purge tombstone.
    if local
        && observed == "absent"
        && !s.invocations.iter().any(|v| {
            same_storage(&v["erasure"], &binding)
                && (Some(&v["id"]) == except
                    || v["state"] == "unknown"
                    || v["state"] == "succeeded" && v.get("purgeTombstone").is_none())
        })
    {
        return None;
    }
    Some(binding)
}

fn current(s: &State, c: &Context, v: &Value) -> bool {
    let Some(o) = access::object_by_id(s, &v["object"]) else {
        return false;
    };
    s.epoch().ok() == v["erasureEpoch"].as_u64()
        && binding(s, c, o, Some(&v["id"])).as_ref() == Some(&v["erasure"])
}

pub(crate) fn begin(t: &mut Transition, i: usize) -> Result<()> {
    let v = &t.state.invocations[i];
    let b = v
        .get("erasure")
        .ok_or("CNF-001: missing signed storage identity")?;
    t.external_intents
        .push(json!({"kind":"resource-erasure","invocation":v["id"],
        "attempt":v["attempt"],"caller":v["caller"],"binding":b}));
    t.reply = json!({"pending":true,"invocation":v["id"],"attempt":v["attempt"]});
    Ok(())
}

/// Closed provider input. Invocation and caller travel in implementation metadata.
pub fn input(b: &Value) -> Value {
    json!({"resourceId":b["resourceId"],"revision":b["revision"],"machine":b["machine"],
        "runtimeIdentity":b["runtimeIdentity"],"instance":b["instance"],"storage":b["storage"]})
}

pub fn receipt(b: &Value, invocation: &Value) -> Value {
    let mut value = input(b);
    value["invocation"] = invocation.clone();
    value["erased"] = json!(true);
    value
}

pub fn matches_receipt(b: &Value, invocation: &Value, proof: &Value) -> bool {
    let mut expected = receipt(b, invocation);
    if proof.get("verifiedAbsence").is_some() {
        expected["verifiedAbsence"] = json!(true);
    }
    proof == &expected
}

/// A receipt the provider holds from an earlier invocation for the same
/// storage generation. The Resource revision may have changed since.
fn earlier_receipt(b: &Value, proof: &Value) -> Option<String> {
    let invocation = proof["invocation"].as_str().filter(|s| !s.is_empty())?;
    proof["revision"].as_str().filter(|s| !s.is_empty())?;
    let mut binding = b.clone();
    binding["revision"] = proof["revision"].clone();
    matches_receipt(&binding, &json!(invocation), proof).then(|| invocation.to_owned())
}

pub(crate) fn provider_record(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    outcome: Option<&str>,
) -> Result<()> {
    let v = &t.state.invocations[i];
    let Some(b) = v.get("erasure") else {
        return Ok(());
    };
    let mut data = json!({"subject":v["object"],"target":b["provider"],"machine":b["machine"],
        "operation":c.qualified("erase-resource.v1"),"caller":v["caller"],
        "invocation":v["id"],"attempt":v["attempt"],"phase":"start"});
    if let Some(outcome) = outcome {
        if v["adapterHandoff"].is_null() {
            return Ok(());
        }
        data["phase"] = json!("end");
        data["outcome"] = json!(outcome);
        if let Some(partial) = v.get("partialEffect") {
            data["partialEffect"] = partial.clone();
        }
        if v["ownerAccessRestored"] == true {
            data["ownerAccessRestored"] = json!(true);
        }
        for field in ["erasureCause", "priorErasureInvocation"] {
            if let Some(value) = v.get(field) {
                data[field] = value.clone();
            }
        }
        if v["purgeTombstone"]["verifiedAbsence"] == true {
            data["verifiedAbsence"] = json!(true);
        }
    } else if !current(&t.state, c, v) || requests::handed(v) {
        return Err(
            "LIF-035: verify the original storage, provider and absence before erasure".into(),
        );
    } else {
        // The new signed handoff takes precedence even if its reply is
        // subsequently lost. Never send a displaced key back to the provider.
        let binding = b.clone();
        for previous in &mut t.state.invocations {
            if same_storage(&previous["erasure"], &binding)
                && previous["state"] != "in-progress"
                && previous.get("purgeTombstone").is_none()
            {
                previous["erasureSuperseded"] = json!(true);
            }
        }
    }
    t.records
        .push(a.record(&mut t.state, &mut t.feed, c, "provider-call", data)?);
    Ok(())
}

pub(crate) fn tombstone(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    action: &str,
    mut data: Value,
) -> Result<()> {
    let v = &t.state.invocations[i];
    data.as_object_mut().unwrap().extend(
        json!({"action":action,"target":v["target"],
        "actor":v["caller"],"keyClass":v["approvalRecord"]["keyClass"],
        "effect":v["approvalRecord"]["effect"],"time":a.evidence.time,
        "invocation":v["id"],"attempt":v["attempt"]})
        .as_object()
        .unwrap()
        .clone(),
    );
    let mut stone = data.clone();
    stone.as_object_mut().unwrap().remove("purged");
    t.state.invocations[i]["purgeTombstone"] = stone;
    requests::record(t, a, c, "object-change", data)
}

// A guest can identify a superseded invocation only after receiving
// the call. Record that reply without exposing the provider's prose.
// A handed call reached the provider, so a superseded one is a conflict
// (OPS-012) that keeps its dispatch, not an unsent dispatch.
pub(crate) fn refused(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    rule: &str,
    repair: &str,
) -> Result<()> {
    let v = &t.state.invocations[i];
    let b = &v["erasure"];
    let mut event = json!({"subject":v["object"],"target":b["provider"],"machine":b["machine"],
        "operation":c.qualified("erase-resource.v1"),"caller":v["caller"],"ruleId":rule,
        "invocation":v["id"],"attempt":v["attempt"],"outcome":"unavailable"});
    if rule == "OPS-012" && requests::handed(v) {
        let fields = event
            .as_object_mut()
            .ok_or("provider record is not an object")?;
        fields.remove("outcome");
        fields.insert("phase".into(), json!("end"));
        fields.insert("reason".into(), json!("conflict"));
        t.records
            .push(a.record(&mut t.state, &mut t.feed, c, "provider-call", event)?);
        return requests::superseded_handoff(
            t,
            a,
            c,
            i,
            json!({"ruleId":rule,"level":"error","message":{"text":repair}}),
        );
    }
    let text = if requests::handed(v) {
        event["phase"] = json!("end");
        repair.to_owned()
    } else {
        format!("Resource erasure was not sent ({rule}). {repair}")
    };
    t.records
        .push(a.record(&mut t.state, &mut t.feed, c, "provider-call", event)?);
    requests::record_fault_unavailable(
        t,
        a,
        c,
        i,
        requests::UnsentDispatch::ErasureProvider(
            json!({"ruleId":rule,"level":"error","message":{"text":text}}),
        ),
    )
}

pub(crate) fn complete(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    completion: requests::Completion,
) -> Result<()> {
    let v = &t.state.invocations[i];
    let mut outcome = "unknown";
    let mut partial = None;
    let mut verified_absence = false;
    let mut owner_access_restored = false;
    let mut erasure_cause = None;
    let mut prior_receipt = None;
    if requests::handed(v)
        && current(&t.state, c, v)
        && let requests::Completion::Result { result } = completion
        && let Some(read) = requests::tool_result(&result)
        && ["reason", "restriction"].iter().all(|k| {
            result["_meta"]
                .get(format!("{}{k}", c.meta_prefix))
                .is_none()
        })
    {
        owner_access_restored = v["erasure"]["native"] == true
            && result["_meta"][format!("{}ownerAccessRestored", c.meta_prefix)] == true;
        let stated = &result["_meta"][format!("{}outcome", c.meta_prefix)];
        let absent = t
            .state
            .resource_storage
            .get(v["object"].as_str().unwrap_or_default())
            .is_some_and(|pin| pin == "absent");
        let flag = result["_meta"].get(format!("{}partialEffect", c.meta_prefix));
        let earlier = result["_meta"].get(format!("{}priorErasureReceipt", c.meta_prefix));
        // Only the closed code is recorded; an unrecognized one is ignored.
        let cause = result["_meta"].get(format!("{}erasureCause", c.meta_prefix));
        if stated == "succeeded"
            && absent
            && flag.is_none()
            && earlier.is_none()
            && cause.is_none()
            && read.is_error != Some(true)
            && let Some(proof) = read.structured_content
            && matches_receipt(&v["erasure"], &v["id"], proof)
        {
            outcome = "succeeded";
            verified_absence = proof["verifiedAbsence"] == true;
        } else if stated == "failed"
            && read.is_error == Some(true)
            && read.structured_content.is_none()
            && flag.is_none_or(Value::is_boolean)
        {
            if flag.is_none()
                && earlier.is_none()
                && cause.is_none()
                && result["_meta"][format!("{}erasureRule", c.meta_prefix)] == "OPS-012"
            {
                return refused(t, a, c, i, "OPS-012", SUPERSEDED_ERASURE);
            }
            // An earlier receipt is an effect, so it requires the flag. A
            // receipt for other storage, or without the flag, is malformed
            // and leaves the outcome unknown.
            let prior = earlier.map(|proof| {
                earlier_receipt(&v["erasure"], proof).filter(|_| flag == Some(&json!(true)))
            });
            if !matches!(prior, Some(None)) {
                prior_receipt = prior.flatten();
                erasure_cause = cause
                    .filter(|code| *code == OWNER_ACCESS_UNAVAILABLE)
                    .map(|_| OWNER_ACCESS_UNAVAILABLE);
                partial = flag.and_then(Value::as_bool);
                // A refusal of this attempt alone cannot disprove an earlier
                // unanswered attempt (OPS-012).
                if v["previous"]["state"] != "unknown"
                    && v["previous"]["unanswered_or_succeeded"] != true
                {
                    outcome = "failed";
                }
            }
        }
    }
    let cause = if outcome == "succeeded" {
        let id = v["object"].clone();
        let mut data = json!({"subject":id,"resourceId":id,"revision":v["arguments"]["revision"]});
        if verified_absence {
            data["verifiedAbsence"] = json!(true);
        }
        let o = t.state.objects.iter_mut().find(|o| o["id"] == id).unwrap();
        for field in ["_resource_home", "_resource_generation", "volume"] {
            o.as_object_mut().unwrap().remove(field);
        }
        if let Some(status) = o["status"].as_object_mut() {
            status.remove("removal");
            status.remove("removalBlocker");
        }
        instances::discharge(&mut t.state, &id);
        t.state.resource_data.remove(id.as_str().unwrap());
        tombstone(t, a, c, i, "resource-purged", data)?;
        None
    } else {
        Some(vec![if outcome == "failed" && erasure_cause.is_some() {
            let text = if partial == Some(true) {
                format!(
                    "{OWNER_ACCESS_ERASURE} An attempt may have changed directory permissions or removed some data."
                )
            } else {
                OWNER_ACCESS_ERASURE.to_owned()
            };
            explain::outcome_diagnostic(v, outcome, "LIF-035", &text)?
        } else if outcome == "failed" && prior_receipt.is_some() {
            explain::outcome_diagnostic(v, outcome, "LIF-035", PRIOR_ERASURE)?
        } else if outcome == "failed" && partial == Some(true) {
            explain::outcome_diagnostic(v, outcome, "LIF-035", PARTIAL_ERASURE)?
        } else if outcome == "failed" {
            explain::outcome_diagnostic(
                v,
                outcome,
                "OPS-003",
                "The provider confirmed no effect. Check the storage and release all attachments before retrying.",
            )?
        } else {
            explain::outcome_diagnostic(
                v,
                outcome,
                "OPS-007",
                "No matching erasure receipt was established. Check the original provider ledger before repeating the same keyed request or reconciling.",
            )?
        }])
    };
    if owner_access_restored {
        t.state.invocations[i]["ownerAccessRestored"] = json!(true);
    }
    // Facts of this reply only: the provider-call end record carries them.
    let fields = t.state.invocations[i]
        .as_object_mut()
        .ok_or("invocation is not an object")?;
    for (field, value) in [
        ("erasureCause", erasure_cause.map(String::from)),
        ("priorErasureInvocation", prior_receipt),
    ] {
        match value {
            Some(value) => fields.insert(field.into(), json!(value)),
            None => fields.remove(field),
        };
    }
    if let Some(partial) = partial {
        t.state.invocations[i]["partialEffect"] = json!(partial);
    }
    requests::finish(t, a, c, i, outcome, json!({}), json!([]), cause)
}
