//! Self-contained schema copies; no build-time access to the repository.
use serde_json::Value;
use std::sync::LazyLock;
pub static COPIES: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schemas.json")).unwrap());
pub const OPERATIONS: [&str; 4] = [
    "start-instance.v1",
    "inspect-instance.v1",
    "stop-instance.v1",
    "list-machines.v1",
];
pub fn schema(operation: &str, kind: &str) -> Option<Value> {
    let mut schema = COPIES["operations"][operation].get(kind)?.clone();
    schema["$defs"] = COPIES["definitions"].clone();
    Some(schema)
}
pub fn valid(operation: &str, kind: &str, value: &Value) -> bool {
    schema(operation, kind).is_some_and(|s| {
        jsonschema::options()
            .with_draft(jsonschema::Draft::Draft202012)
            .should_validate_formats(true)
            .build(&s)
            .expect("copied schema")
            .is_valid(value)
    })
}
pub fn identity_file_names() -> Vec<&'static str> {
    COPIES["operations"]["start-instance.v1"]["inputSchema"]["properties"]["identity"]["properties"]
        ["workload"]["properties"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect()
}
