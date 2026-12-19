use super::*;

pub(super) fn run(step: &Step<'_>) -> Checked<(Value, State)> {
    let input = step.input;
    let state = step.state;
    let context = step.context;
    let mut next: State;
    let actual = {
        // A boundary snapshot after restart, optionally observing records already
        // purged by the records service. This does not implement purge.v1.
        let bytes = serde_json::to_vec(state)
            .map_err(|e| sanitize("/state", Fault::Storage(e.classify())))?;
        next = serde_json::from_slice(&bytes)
            .map_err(|e| sanitize("/state", Fault::Storage(e.classify())))?;
        if input["records_purged"] == true {
            next.record_gaps.push(json!({"cause":"purged-observation","records":next.records.iter().map(|r| json!({"source":r["source"],"id":r["id"]})).collect::<Vec<_>>()}));
            next.records.clear();
        }
        let mut evidence = if input.get("evidence").is_some() {
            core::field(input, "evidence")?
        } else if next.invocations.iter().any(|v| v["state"] == "in-progress") {
            return Err("interrupted recovery requires supplied record evidence".into());
        } else {
            conduit_controller::Evidence {
                time: "2026-11-09T00:00:00Z".into(),
                ids: vec![],
                revisions: vec![],
                suffixes: vec![],
                state_bytes: None,
            }
        };
        // Repeat the serving commits, allocating from the step's evidence in
        // order. No start may escape before all the old ends are durable.
        let mut t = conduit_controller::step(
            &next,
            Input::Recover {
                evidence: evidence.clone(),
            },
            context,
        )
        .map_err(controller)?;
        let mut restart = None;
        loop {
            evidence
                .ids
                .retain(|id| !t.state.allocated_ids.contains(id));
            let operation = match restart.take() {
                None => Input::ControllerBoot {
                    evidence: evidence.clone(),
                },
                Some(object) => Input::RestartResource {
                    object,
                    evidence: evidence.clone(),
                },
            };
            let boot = matches!(operation, Input::ControllerBoot { .. });
            let phase =
                conduit_controller::step(&t.state, operation, context).map_err(controller)?;
            if boot && !phase.external_intents.is_empty() {
                return Err("Controller boot dispatched work before restart authorization".into());
            }
            t.state = phase.state;
            t.decisions.extend(phase.decisions);
            t.records.extend(phase.records);
            t.external_intents.extend(phase.external_intents);
            t.request_replies.extend(phase.request_replies);
            t.input_required.extend(phase.input_required);
            if boot {
                t.reply = phase.reply;
            }
            restart = conduit_controller::instances::pending(&t.state)
                .into_iter()
                .next();
            if restart.is_none() {
                break;
            }
        }
        next = t.state.clone();
        serde_json::to_value(t).map_err(|e| sanitize("/result", Fault::Json(e.classify())))?
    };
    Ok((actual, next))
}
