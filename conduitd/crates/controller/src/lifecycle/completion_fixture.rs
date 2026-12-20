// Test-only runner -> controller completion, shared by both test
// crates. Keep the safe K record even when its observation is inapplicable.
use serde_json::Value;

#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Completion {
    pub record: Value,
    pub observation: Option<Value>,
    pub extension_rejected: bool,
}

impl Completion {
    pub fn from_role(record: Value, observation: Option<Value>) -> Result<Self, &'static str> {
        let d = &record["data"];
        let rejected = match d.get("extensionRevision") {
            None => false,
            Some(rev) if rev == "v0" && d["outcome"] == "failed" => true,
            _ => return Err("invalid extension rejection"),
        };
        if record["type"] != "provider-call"
            || !record["subject"].is_string()
            || !matches!(
                d["operation"]
                    .as_str()
                    .and_then(|s| s.rsplit_once('#'))
                    .map(|(_, name)| name),
                Some("start-instance.v1" | "inspect-instance.v1" | "stop-instance.v1")
            )
        {
            return Err("missing provider call identity");
        }
        if let Some(o) = &observation
            && (o["instance"] != d["instance"]
                || d["outcome"] == "failed"
                || d["outcome"] == "unavailable")
        {
            return Err("inapplicable observation");
        }
        Ok(Self {
            record,
            observation,
            extension_rejected: rejected,
        })
    }
}
