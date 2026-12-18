//! PND-018: decide exclusion from the current objects and invocations, without waiting.
use crate::{Context, Result, State, access, registration};
use serde_json::{Value, json};

pub(crate) fn works_on(state: &State, agent: &Value, target: &Value, c: &Context) -> Result<bool> {
    if agent["kind"] != "Agent" || agent.get("spec").is_some() {
        return Ok(false);
    }
    if agent["id"] == target["id"] || crate::login_resource::id(agent) == Some(&target["id"]) {
        return Ok(true);
    }
    if state.objects.iter().any(|conduit| {
        access::open(conduit)
            && conduit.get("spec").is_none()
            && access::object(state, &conduit["consumer"])
                .is_some_and(|consumer| consumer["id"] == agent["id"])
            && access::object(state, &conduit["target"])
                .is_some_and(|object| object["id"] == target["id"])
    }) {
        return Ok(true);
    }
    let references = registration::config_references(agent, &state.objects, c)?;
    Ok(target["id"]
        .as_str()
        .is_some_and(|id| references.contains(id)))
}

// Keep active attempts in dispatch order using the existing invocation vector. A
// retry reuses its ID and slot; moving that entry loses neither its contents nor its
// identity, and needs no new state or retained record history. Discovery may finish
// out of order, so the actual call's dispatch moves the entry again.
pub(crate) fn dispatched(state: &mut State, i: usize) {
    let spec = &state.invocations[i]["contract"]["spec"];
    if spec["excludesTurns"] == true || spec["startsModelWork"] == true {
        let invocation = state.invocations.remove(i);
        state.invocations.push(invocation);
    }
}

pub(crate) struct Hold {
    pub(crate) diagnostic: Value,
    pub(crate) invocations: Vec<Value>,
}

fn label(target: &Value) -> String {
    format!(
        "{} {} ({})",
        target["kind"].as_str().unwrap_or("Object"),
        target["name"].as_str().unwrap_or_default(),
        target["id"].as_str().unwrap_or_default()
    )
}

pub(crate) fn check(
    state: &State,
    target: &Value,
    contract: &Value,
    operation: &str,
    caller: &Value,
    serving: &Value,
    c: &Context,
) -> Result<Option<Hold>> {
    let held = if contract["spec"]["excludesTurns"] == true {
        "operation"
    } else if contract["spec"]["startsModelWork"] == true && target["kind"] == "Agent" {
        "turn"
    } else {
        return Ok(None);
    };
    let mut running = vec![];
    let mut names = vec![];
    let mut invocations = vec![];
    let mut serves_holder = false;
    let mut hidden_holder = false;
    for invocation in &state.invocations {
        if invocation["state"] != "in-progress" {
            continue;
        }
        let held_target = &invocation["held_target"];
        // Configuration can change after dispatch. A held snapshot supplies identity,
        // but the current object supplies its current references where it still exists.
        let object = access::object_by_id(state, &held_target["id"]).unwrap_or(held_target);
        let excludes = if held == "operation" {
            invocation["contract"]["spec"]["startsModelWork"] == true
                && held_target["kind"] == "Agent"
                && works_on(state, object, target, c)?
        } else {
            invocation["contract"]["spec"]["excludesTurns"] == true
                && works_on(state, target, object, c)?
        };
        if !excludes {
            continue;
        }
        invocations.push(invocation["id"].clone());
        serves_holder |= held == "operation" && invocation["id"] == *serving;
        if access::may_inspect(state, caller, object, c)? {
            running.push(json!({
                "invocation":invocation["id"],
                "operation":invocation["operation"],
                "target":{"kind":object["kind"],"name":object["name"],"id":object["id"]}
            }));
            names.push(format!(
                "{} on {}, invocation {}",
                invocation["operation"].as_str().unwrap_or_default(),
                label(object),
                invocation["id"].as_str().unwrap_or_default()
            ));
        } else {
            hidden_holder = true;
            running.push(json!({"invocation":null,"operation":null,"target":null}));
            names.push(if held == "operation" {
                "a turn of an Agent that works on the target".into()
            } else {
                "an operation that excludes turns on an object this Agent works on".into()
            });
        }
    }
    if running.is_empty() {
        return Ok(None);
    }
    let count = running.len();
    let subject = format!(
        "{operation} on {} reports unavailable under PND-018",
        label(target)
    );
    let blockers = names.join("; ");
    let mut text = if held == "operation" {
        let (turns, agents, wait) = if count == 1 {
            ("turn is", "an Agent that works", "that turn")
        } else {
            ("turns are", "Agents that work", "those turns")
        };
        let next = if serves_holder {
            "A holding turn is the turn this request serves. The request cannot be dispatched within that turn; sending it again within that turn does not release this hold.".into()
        } else {
            format!("Wait for {wait} to end, then send the request again: it is decided afresh.")
        };
        format!(
            "{subject}: {count} {turns} in progress on {agents} on this object: {blockers}. The operation was not dispatched and nothing of it is queued; the controller stops no turn for it. {next}"
        )
    } else {
        let (calls, wait) = if count == 1 {
            ("invocation is", "that invocation ends")
        } else {
            ("invocations are", "those invocations end")
        };
        format!(
            "{subject}: {count} {calls} in progress excluding turns on objects this Agent works on: {blockers}. The turn was not dispatched, started no model work and is not queued. Once {wait}, send the request again: it is decided afresh."
        )
    };
    text.push_str(
        " Each holding invocation ends at the latest when the time DL10 allows a call has passed.",
    );
    if hidden_holder {
        text.push_str(" For a holder you may not inspect, you can learn whether it has ended only by sending the request again.");
    }
    Ok(Some(Hold {
        diagnostic: json!({"ruleId":"PND-018","level":"error","message":{"text":text},
            "properties":{"exclusion":{"held":held,"running":running}}}),
        invocations,
    }))
}
