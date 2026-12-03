//! CLT-001/CLT-003: clients belong to their Interface, and disappear with it.
use crate::{Allocation, Context, Result, State, Transition, access, decision};
use serde_json::{Value, json};

pub(crate) fn handles(op: &Value, c: &Context) -> bool {
    *op == c.qualified("admit-client.v1") || *op == c.qualified("remove-client.v1")
}

pub(crate) fn preflight(
    state: &State,
    route: &Value,
    c: &Context,
) -> Option<crate::explain::Rejection> {
    if !handles(&route["operation"], c) {
        return None;
    }
    let admitting = route["operation"] == c.qualified("admit-client.v1");
    let rule = if admitting { "CLT-001" } else { "CLT-003" };
    let args = &route["arguments"];
    let interface = access::fixed_object(state, &args["interface"], "Interface");
    let reason = match interface {
        None => Some("invalid"),
        Some(o)
            if o["kind"] != "Interface"
                || o.get("spec").is_some()
                || admitting && o["state"] == "retired" =>
        {
            Some("invalid")
        }
        Some(o) => {
            let exists = o["_clients"]
                .as_array()
                .is_some_and(|clients| clients.iter().any(|client| client["name"] == args["name"]));
            if admitting && exists {
                Some("conflict")
            } else if !admitting && !exists {
                Some("invalid")
            } else {
                None
            }
        }
    };
    reason.map(|reason| crate::explain::Rejection::new(reason, rule))
}

pub(crate) fn execute(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
) -> Result<Value> {
    let invocation = t.state.invocations[i].clone();
    let args = &invocation["arguments"];
    let interface = access::fixed_object(&t.state, &args["interface"], "Interface")
        .ok_or("client Interface absent after preflight")?
        .clone();
    let admitting = invocation["operation"] == c.qualified("admit-client.v1");
    let mut clients = interface["_clients"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let client = if admitting {
        let client = json!({"id":a.next(&mut t.state)?, "name":args["name"]});
        clients.push(client.clone());
        client
    } else {
        let index = clients
            .iter()
            .position(|client| client["name"] == args["name"])
            .ok_or("client absent after preflight")?;
        clients.remove(index)
    };
    let object = t
        .state
        .objects
        .iter_mut()
        .find(|o| o["id"] == interface["id"])
        .ok_or("client Interface disappeared")?;
    object["_clients"] = json!(clients);
    let client = json!({"id":client["id"],"name":client["name"],"interface":{"kind":"Interface","name":interface["name"],"id":interface["id"]}});
    let mut outputs = json!({"client":client});
    if admitting {
        outputs["file"] = json!(format!(
            "clients/{}.jwt",
            client["id"].as_str().ok_or("client ID absent")?
        ));
    }
    t.decisions.push(decision(
        if admitting {
            "admit-client"
        } else {
            "remove-client"
        },
        &[if admitting { "CLT-001" } else { "CLT-003" }, "REC-002"],
        &["DL13"],
        json!({"client":client}),
        vec![],
    ));
    Ok(outputs)
}

/// CLT-001: the shell reports failure before committing the proposed admission.
/// Keep the dispatch and its allocated IDs, but publish neither client nor outputs.
pub fn file_failed(t: &mut Transition, c: &Context) -> Result<()> {
    let client = t
        .decisions
        .iter()
        .find(|d| d.action == "admit-client")
        .ok_or("client file failure without an admission")?
        .facts["client"]
        .clone();
    let interface = t
        .state
        .objects
        .iter_mut()
        .find(|o| o["id"] == client["interface"]["id"])
        .ok_or("client file failure without its Interface")?;
    interface["_clients"]
        .as_array_mut()
        .ok_or("client state absent")?
        .retain(|held| held["id"] != client["id"]);
    let invocation = t
        .state
        .invocations
        .iter_mut()
        .find(|v| {
            v["operation"] == c.qualified("admit-client.v1")
                && v["retained"]["outputs"]["client"]["id"] == client["id"]
        })
        .ok_or("client file failure without its invocation")?;
    let id = invocation["id"].clone();
    let diagnostic = crate::explain::outcome_diagnostic(
        invocation,
        "failed",
        "CLT-001",
        "The client's private token file could not be made; no client was admitted.",
    )?;
    invocation["state"] = json!("failed");
    invocation["ended"]["outcome"] = json!("failed");
    invocation["cause"] = json!([diagnostic.clone()]);
    invocation.as_object_mut().unwrap().remove("retained");
    t.reply = crate::requests::envelope(
        c,
        Some("failed"),
        None,
        Some(&id),
        Some(&[diagnostic]),
        None,
        json!([]),
        None,
    );
    for reply in &mut t.request_replies {
        if reply.invocation == id.as_str().ok_or("invocation ID absent")? {
            reply.reply = t.reply.clone();
        }
    }
    for record in t.records.iter_mut().chain(t.state.records.iter_mut()) {
        if record["data"]["invocation"] == id {
            if record["data"].get("outcome").is_some() {
                record["data"]["outcome"] = json!("failed");
            }
            record["data"].as_object_mut().unwrap().remove("outputs");
        }
    }
    for decision in &mut t.decisions {
        if decision.action == "admit-client" {
            decision.action = "client-file-failed".into();
        }
        if decision.facts["invocation"] == id && decision.facts.get("outcome").is_some() {
            decision.facts["outcome"] = json!("failed");
        }
    }
    Ok(())
}
