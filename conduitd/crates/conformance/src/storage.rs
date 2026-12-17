//! D19 measures the original serialized state. Only these scalar metrics
//! and case-local invocation positions can enter the public sample.
use super::*;
use serde::Serialize;

#[derive(Serialize)]
struct Sample<'a> {
    step: usize,
    input: &'a str,
    records_bytes: i64,
    record_gap_bytes: i64,
    invocation_index_bytes: i64,
    records_growth: i64,
    invocation_index_growth: i64,
    invocations: Vec<Invocation>,
}

#[derive(Serialize)]
struct Invocation {
    ordinal: usize,
    keyed: bool,
    state: &'static str,
    bytes: i64,
}

fn bytes<T: Serialize>(items: &T, pointer: &'static str) -> Checked<i64> {
    serde_json::to_vec(items)
        .map(|v| v.len() as i64)
        .map_err(|e| sanitize(pointer, Fault::Storage(e.classify())))
}

// input is the checked case-schema tag, never a field from the result.
pub(super) fn sample(step: usize, input: &str, before: &State, next: &State) -> Checked<Value> {
    let records_bytes = bytes(&next.records, "/records")?;
    let invocation_index_bytes = bytes(&next.invocations, "/invocations")?;
    let mut invocations = Vec::with_capacity(next.invocations.len());
    for (position, entry) in next.invocations.iter().enumerate() {
        // A snapshot can contain arbitrary strings.
        let state = match entry["state"].as_str() {
            Some("in-progress") => "in-progress",
            Some("succeeded") => "succeeded",
            Some("failed") => "failed",
            _ => "unknown",
        };
        invocations.push(Invocation {
            ordinal: position + 1,
            keyed: entry["key"].is_string(),
            state,
            bytes: bytes(entry, "/invocations")?,
        });
    }
    serde_json::to_value(Sample {
        step,
        input,
        records_bytes,
        record_gap_bytes: bytes(&next.record_gaps, "/record_gaps")?,
        invocation_index_bytes,
        records_growth: records_bytes - bytes(&before.records, "/records")?,
        invocation_index_growth: invocation_index_bytes
            - bytes(&before.invocations, "/invocations")?,
        invocations,
    })
    .map_err(|e| sanitize("/storage", Fault::Storage(e.classify())))
}
