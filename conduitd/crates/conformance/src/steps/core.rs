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
    let typed = adapt(step.input)?;
    let t = if let Some(source) = step.input.get("packageSource") {
        from_provider(step, typed, source)?
    } else {
        conduit_controller::step(step.state, typed, step.context).map_err(controller)?
    };
    Ok((
        serde_json::to_value(&t).map_err(|e| sanitize("/result", Fault::Json(e.classify())))?,
        t.state,
    ))
}

// The case supplies one attributed reply. The controller must independently
// reach a ready claimant before the adapter can give it that evidence.
fn from_provider(
    step: &Step<'_>,
    mut input: Input,
    source: &Value,
) -> Execution<conduit_controller::Transition> {
    use conduit_controller::{
        source::{Delivery, Exchange, Route},
        step_with_source,
    };
    let mut decision = Exchange::Decide(None);
    let first = step_with_source(
        step.state.clone(),
        input.clone(),
        step.context,
        &mut decision,
    )
    .map_err(controller)?;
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
