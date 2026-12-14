//! DL5. Only this case adapter translates portable provider inputs.
use super::*;
use conduit_controller::machines;

pub(super) fn run(step: &Step<'_>) -> Result<(Value, State)> {
    let input = step.input;
    let evidence = serde_json::from_value(input["evidence"].clone()).map_err(|e| e.to_string())?;
    let t = if step.kind == "machine-observe" {
        machines::request_machine_observation(
            step.state,
            input["machine"].as_str().ok_or("missing Machine ID")?,
            &evidence,
        )
    } else {
        let ticket =
            serde_json::from_value(input["observation"].clone()).map_err(|e| e.to_string())?;
        let facts: Vec<machines::Fact> =
            serde_json::from_value(input["facts"].clone()).map_err(|e| e.to_string())?;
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
        serde_json::to_value(&t).map_err(|e| e.to_string())?,
        t.state,
    ))
}
