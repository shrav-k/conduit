//! Map only the case vocabulary to the controller. Access stays with the controller.
use super::*;

pub(super) fn field<T: serde::de::DeserializeOwned>(
    input: &Value,
    name: &'static str,
) -> Checked<T> {
    serde_json::from_value(input[name].clone())
        .map_err(|e| sanitize(&format!("/{name}"), Fault::Json(e.classify())))
}

pub(super) fn run(step: &Step<'_>) -> Execution<(Value, State)> {
    if step.kind == "confirmation-plan" {
        use conduit_controller::confirmation::{self, Requirement};
        let input = step.input;
        let operation = &input["operation"];
        let mut volume = None;
        let mut plan = match (input["exchange"].as_str(), operation.as_str()) {
            (Some(exchange), _) => {
                Requirement::secret(step.context, exchange)
                    .map_err(controller)?
                    .1
            }
            (_, Some("retire.v1")) => {
                let (required, terms) =
                    confirmation::retirement(step.state, &input["subject"], step.context)
                        .map_err(controller)?;
                volume = terms.get("temporaryVolume").cloned();
                required
            }
            (_, Some("open.v1")) => {
                Requirement::opening(step.context, &input["subject"], true).map_err(controller)?
            }
            (_, Some(name)) => Requirement::controller(step.context, name).map_err(controller)?,
            _ => Requirement::declared(operation).map_err(controller)?,
        };
        for part in input["parts"].as_array().into_iter().flatten() {
            plan.include(Requirement::declared(part).map_err(controller)?);
        }
        let mut reply = json!({"signed":plan.signed(),"destroysData":plan.destroys_data(),"requiredKeyClass":plan.required_class()});
        if let Some(temporary) = volume {
            reply["temporaryVolume"] = temporary;
        }
        return Ok((
            json!({"reply":reply,"records":[],"external_intents":[]}),
            step.state.clone(),
        ));
    }
    let mut typed = adapt(step.input)?;
    let mut state = observed(step)?;
    let mut handoff = None;
    if let Input::Complete {
        evidence,
        invocation,
        attempt,
        ..
    } = &mut typed
        && state.invocations.iter().any(|v| {
            v["id"] == *invocation
                && v["state"] == "in-progress"
                && v["attempt"] == *attempt
                && v.get("erasure").is_some()
                && v.get("adapterHandoff").is_none()
        })
    {
        let claim = conduit_controller::RecordFault::delivery(
            evidence.clone(),
            invocation.clone(),
            *attempt,
            conduit_controller::Delivery::Handed,
        )
        .step(state, step.context)
        .map_err(controller)?;
        handoff = Some((claim.records, claim.feed));
        state = claim.state;
        evidence.ids.retain(|id| !state.allocated_ids.contains(id));
    }
    let mut t = if let Some(source) = step.input.get("packageSource") {
        from_provider(step, state, typed, source)?
    } else {
        conduit_controller::step_owned(state, typed, step.context).map_err(controller)?
    };
    if let Some((records, feed)) = handoff {
        t.records.splice(..0, records);
        t.feed.prepend(feed);
    }
    Ok((
        serde_json::to_value(&t).map_err(|e| sanitize("/result", Fault::Json(e.classify())))?,
        t.state,
    ))
}

// The case supplies one attributed reply. The controller must independently
// reach a ready claimant before the adapter can give it that evidence.
fn from_provider(
    step: &Step<'_>,
    state: State,
    mut input: Input,
    source: &Value,
) -> Execution<conduit_controller::Transition> {
    use conduit_controller::{
        source::{Delivery, Exchange, Route},
        step_with_source,
    };
    let mut decision = Exchange::Decide(None);
    let first =
        step_with_source(state, input.clone(), step.context, &mut decision).map_err(controller)?;
    let Exchange::Decide(Some(plan)) = decision else {
        return Err(Failure::Product(problem(
            "PRV-017",
            "/packageSource",
            "expected a package source decision",
        )));
    };
    if !matches!(plan.route(),Route::Provider{call, launch:Some(_),..} if call["provider"] == source["provider"])
    {
        return Err(Failure::Product(problem(
            "PRV-017",
            "/packageSource/provider",
            "the selected ready provider differs from the evidence",
        )));
    }
    let delivery = match source["outcome"].as_str() {
        Some("succeeded") => Delivery::Bytes(
            step.file_bytes(source["file"].as_str().ok_or("missing archive alias")?)?
                .1,
        ),
        Some("failed") => Delivery::Failed,
        Some("unknown") => Delivery::Unknown,
        _ => return Err("missing provider outcome".into()),
    };
    if let Input::Invoke { evidence, .. } = &mut input {
        evidence
            .ids
            .retain(|id| !first.state.allocated_ids.contains(id));
    }
    let mut end = step_with_source(
        first.state,
        input,
        step.context,
        &mut Exchange::Resume(plan, delivery, None),
    )
    .map_err(controller)?;
    end.records.splice(..0, first.records);
    end.decisions.splice(..0, first.decisions);
    end.feed.prepend(first.feed);
    Ok(end)
}

// Preparation and dispatch reject the same malformed messages as harness errors.
pub(crate) fn validate(v: &Value) -> Checked<()> {
    shape::check(v)?;
    if matches!(
        v["kind"].as_str(),
        Some(
            "invoke"
                | "list-tools"
                | "instance-home"
                | "setup-report"
                | "complete"
                | "respond"
                | "cancel"
                | "stop"
                | "export-records"
                | "request"
                | "first-start"
                | "expire-outputs"
        )
    ) {
        adapt(v)?;
    }
    Ok(())
}

pub(super) fn adapt(v: &Value) -> Checked<Input> {
    let kind = v["kind"].as_str().ok_or("missing input kind")?;
    Ok(match kind {
        "first-start" => Input::FirstStart {
            evidence: field(v, "evidence")?,
            epoch: 1,
            machine: field(v, "machine")?,
            trust_domain: field(v, "trustDomain")?,
        },
        "invoke" => Input::Invoke {
            evidence: field(v, "evidence")?,
            request: field(v, "request")?,
            key: field(v, "key")?,
            archive: field(v, "archive")?,
        },
        "request" => Input::Request {
            evidence: field(v, "evidence")?,
            request: field(v, "request")?,
            object: field(v, "object")?,
        },
        "list-tools" => Input::ListTools {
            identity: field(v, "identity")?,
        },
        "export-records" => Input::ExportRecords {
            unreadable: v
                .get("unreadable")
                .map(|_| field(v, "unreadable"))
                .transpose()?
                .unwrap_or_default(),
        },
        "instance-home" => Input::InstanceHome {
            key: field(v, "key")?,
        },
        "setup-report" => Input::SetupReport {
            evidence: field(v, "evidence")?,
            invocation: field(v, "invocation")?,
            report: field(v, "report")?,
        },
        "complete" => Input::Complete {
            evidence: field(v, "evidence")?,
            invocation: field(v, "invocation")?,
            attempt: field(v, "attempt")?,
            completion: field(v, "completion")?,
        },
        "respond" => Input::Respond {
            evidence: field(v, "evidence")?,
            invocation: field(v, "invocation")?,
            attempt: field(v, "attempt")?,
            identity: field(v, "identity")?,
            responses: v["responses"].clone(),
            meta: v["meta"].clone(),
        },
        "cancel" => Input::Cancel {
            evidence: field(v, "evidence")?,
            invocation: field(v, "invocation")?,
            confirmation: field(v, "confirmation")?,
        },
        "stop" => Input::Stop {
            evidence: field(v, "evidence")?,
            means: field(v, "means")?,
            grace_ended: v["graceEnded"] == true,
        },
        "expire-outputs" => Input::ExpireOutputs {
            invocation: field(v, "invocation")?,
        },
        _ => return Err("unsupported input; choose a documented client or provider input".into()),
    })
}

// Model the store's one-transition directory observation. This is never a
// request argument and cannot supply a receipt or a confirmation.
pub(super) fn observed(step: &Step<'_>) -> Checked<State> {
    let mut state = step.state.clone();
    if let Some(home) = step.input.get("home") {
        let id: String = field(home, "resourceId")?;
        let generation: String = field(home, "generation")?;
        let o = state
            .objects
            .iter_mut()
            .find(|o| o["kind"] == "Resource" && o["id"] == id && o.get("spec").is_none())
            .ok_or("missing observed Resource")?;
        if generation != "absent" {
            o["_resource_home"] = json!("present");
            if o.get("_resource_generation").is_none() {
                o["_resource_generation"] = json!(generation)
            }
            state
                .resource_data
                .insert(id.clone(), conduit_controller::ResourceData::Retained);
        }
        state.resource_storage.insert(id, generation);
    }
    Ok(state)
}
