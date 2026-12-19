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
    let t = conduit_controller::step(step.state, typed, step.context).map_err(controller)?;
    Ok((
        serde_json::to_value(&t).map_err(|e| sanitize("/result", Fault::Json(e.classify())))?,
        t.state,
    ))
}

// Preparation and dispatch reject the same malformed messages as harness errors.
pub(crate) fn validate(v: &Value) -> Checked<()> {
    shape::check(v)?;
    if matches!(
        v["kind"].as_str(),
        Some(
            "invoke"
                | "list-tools"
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
