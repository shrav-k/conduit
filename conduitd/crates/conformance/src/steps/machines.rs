//! DL5. Only this case adapter translates portable provider inputs.
use super::*;
use conduit_controller::machines;

pub(super) fn run(step: &Step<'_>) -> Checked<(Value, State)> {
    let input = step.input;
    let evidence = core::field(input, "evidence")?;
    let t = if step.kind == "machine-observe" {
        machines::request_machine_observation(
            step.state,
            input["machine"].as_str().ok_or("missing Machine ID")?,
            &evidence,
        )
    } else {
        let ticket = core::field(input, "observation")?;
        let facts: Vec<machines::Fact> = core::field(input, "facts")?;
        machines::machine_report(
            step.state,
            &ticket,
            input["provider"].as_str().ok_or("missing provider ID")?,
            &facts,
            &evidence,
            step.context,
        )
    };
    Ok((
        serde_json::to_value(&t).map_err(|e| sanitize("/result", Fault::Json(e.classify())))?,
        t.state,
    ))
}
