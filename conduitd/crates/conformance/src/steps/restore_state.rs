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
        let evidence = if input.get("evidence").is_some() {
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
        let t = conduit_controller::step(&next, Input::Recover { evidence }, context)
            .map_err(controller)?;
        next = t.state.clone();
        serde_json::to_value(t).map_err(|e| sanitize("/result", Fault::Json(e.classify())))?
    };
    Ok((actual, next))
}
