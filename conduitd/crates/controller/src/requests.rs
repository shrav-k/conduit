//! Invocation state is durable core state, separate from records. Intents are only plans:
//! the embedding shell persists the transition before carrying out any call (DL2).
use crate::{
    Allocation, Context, Evidence, Result, State, Transition, access, decision, explain, packages,
    pending, schemas, sign_in, source,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::borrow::Cow;
use std::collections::BTreeSet;

/// Its `Debug` form gives only the kind and safe status: a result can carry a private
/// value or an implementation's reflected text.
#[derive(Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Completion {
    Result {
        result: Value,
    },
    // Shell-only signature classification of a secret completion, never durable.
    ClientToken {
        result: Value,
    },
    ProtocolError {
        code: i64,
        #[serde(default)]
        data: Value,
    },
    LeaseExpired {
        #[serde(default)]
        sent: bool,
    },
    EpochRefused,
    InstanceRefused {
        cause: crate::instances::LaunchBlock,
    },
    ErasureRefused {
        rule: String,
    },
    NotSent,
    NoReceiver,
    Missing,
}

impl std::fmt::Debug for Completion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Result { result } => f
                .debug_struct("Result")
                .field("isError", &result.get("isError").and_then(Value::as_bool))
                .finish_non_exhaustive(),
            Self::ClientToken { .. } => f.debug_struct("ClientToken").finish_non_exhaustive(),
            Self::ProtocolError { code, .. } => f
                .debug_struct("ProtocolError")
                .field("code", code)
                .finish_non_exhaustive(),
            Self::LeaseExpired { sent } => {
                f.debug_struct("LeaseExpired").field("sent", sent).finish()
            }
            Self::InstanceRefused { cause } => {
                f.debug_tuple("InstanceRefused").field(cause).finish()
            }
            Self::ErasureRefused { .. } => f.write_str("ErasureRefused"),
            Self::NotSent => f.write_str("NotSent"),
            Self::EpochRefused => f.write_str("EpochRefused"),
            Self::NoReceiver => f.write_str("NoReceiver"),
            Self::Missing => f.write_str("Missing"),
        }
    }
}

// Use the MCP union for every block. Serde also reads a tagged block or a struct from a
// positional array, null as an absent optional member and a one-key object as an enum
// value, so check those wire shapes directly. tests/provider_calls/blocks.rs generates
// the malformed shapes from the MCP schema's members, for both readers.
fn valid_block(block: &Value) -> bool {
    if !block.is_object() {
        return false;
    }

    if !block.get("_meta").is_none_or(Value::is_object)
        || !block.get("annotations").is_none_or(|a| {
            a.is_object()
                && a.get("audience").is_none_or(|roles| {
                    roles
                        .as_array()
                        .is_some_and(|roles| roles.iter().all(Value::is_string))
                })
                && a.get("lastModified").is_none_or(Value::is_string)
                && a.get("priority")
                    .is_none_or(|p| p.as_f64().is_some_and(|p| (0.0..=1.0).contains(&p)))
        })
    {
        return false;
    }
    match block["type"].as_str() {
        Some("resource") => {
            let resource = &block["resource"];
            resource.is_object()
                && resource.get("_meta").is_none_or(Value::is_object)
                && resource.get("mimeType").is_none_or(Value::is_string)
                && resource.get("text").is_none_or(Value::is_string)
                && resource.get("blob").is_none_or(Value::is_string)
        }
        Some("resource_link") => {
            ["title", "description", "mimeType", "size", "icons"]
                .iter()
                .all(|field| !block.get(field).is_some_and(Value::is_null))
                && block["icons"].as_array().is_none_or(|icons| {
                    icons.iter().all(|icon| {
                        icon.is_object()
                            && ["mimeType", "sizes"]
                                .iter()
                                .all(|field| !icon.get(field).is_some_and(Value::is_null))
                            && icon.get("theme").is_none_or(Value::is_string)
                    })
                })
        }
        Some("text" | "image" | "audio") => true,
        _ => false,
    }
}

/// IFC-009. Check the original wire shapes before the SDK can supply defaults.
/// Structured output is already checked as an object. Pass a stand-in to the
/// SDK for its arbitrary JSON field, keeping the original in its wiping owner.
pub struct ToolResult<'a> {
    pub is_error: Option<bool>,
    pub structured_content: Option<&'a Value>,
}

pub fn tool_result(result: &Value) -> Option<ToolResult<'_>> {
    let fields = result.as_object()?;
    if !result["content"].as_array()?.iter().all(valid_block)
        || !response_ends_call(result)
        || !result.get("isError").is_none_or(Value::is_boolean)
        || !result.get("structuredContent").is_none_or(Value::is_object)
        || !result.get("_meta").is_none_or(Value::is_object)
    {
        return None;
    }
    let fields = fields.iter().map(|(name, value)| {
        (
            name.as_str(),
            if name == "structuredContent" {
                &Value::Null
            } else {
                value
            },
        )
    });
    let reader = serde::de::value::MapDeserializer::<_, serde_json::Error>::new(fields);
    let typed = rmcp::model::CallToolResult::deserialize(reader).ok()?;
    Some(ToolResult {
        is_error: typed.is_error,
        structured_content: result.get("structuredContent"),
    })
}

/// OPS-008. Every transport looks up the same invocation, including requests
/// from another active client of the original Interface.
pub fn invocation_index(
    state: &State,
    sender: &Value,
    caller: &Value,
    target: &Value,
    key: &str,
) -> Option<usize> {
    state.invocations.iter().position(|i| {
        i["key"] == key
            && i["sender"] == *sender
            && i["caller"] == *caller
            && i["target"] == *target
    })
}

fn mark(c: &Context, key: &str) -> String {
    format!("{}{key}", c.meta_prefix)
}
pub(crate) fn read_only(spec: &Value) -> bool {
    spec.get("effect").is_none()
        && !crate::revisions::is_control(spec)
        && spec["startsModelWork"] != true
}

fn response_ends_call(result: &Value) -> bool {
    result
        .get("resultType")
        .is_none_or(|kind| kind == "complete")
}

fn earlier_attempt_may_have_succeeded(previous: &Value) -> bool {
    previous["state"] == "succeeded" || previous["unanswered_or_succeeded"] == true
}

fn awaiting_implementation(v: &Value) -> bool {
    v["implementation"]["source"]
        .as_str()
        .is_some_and(|source| source != "controller")
        && v["discovery"] != "pending"
}

// Required extensions are nested under the protocol's `extensions` capability map.
// An unidentified error does not establish that nothing was performed, even for an aware server.
fn capability_error(data: &Value, c: &Context) -> Option<bool> {
    let caps = data["requiredCapabilities"].as_object()?;
    if caps.is_empty() || !caps.values().all(Value::is_object) {
        return None;
    }
    let extensions = caps.get("extensions").and_then(Value::as_object);
    if let Some(extensions) = extensions
        && (!extensions.values().all(Value::is_object) || extensions.is_empty() && caps.len() == 1)
    {
        return None;
    }
    Some(extensions.is_some_and(|ext| ext.contains_key(&mark(c, "implementation-interface"))))
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn envelope(
    c: &Context,
    outcome: Option<&str>,
    reason: Option<&str>,
    invocation: Option<&Value>,
    cause: Option<&[Value]>,
    outputs: Option<Value>,
    content: Value,
    restriction: Option<&Value>,
) -> Value {
    let status = outcome.or(reason).expect("ending has one status");
    let error = outcome != Some("succeeded");
    let mut meta = json!({});
    meta[mark(
        c,
        if outcome.is_some() {
            "outcome"
        } else {
            "reason"
        },
    )] = json!(status);
    if let Some(id) = invocation {
        meta[mark(c, "invocation")] = id.clone();
    }
    if let Some(r) = restriction {
        meta[mark(c, "restriction")] = r.clone();
    }
    let mut blocks = vec![];
    if error {
        blocks.push(json!({"type":"text"}));
    }
    blocks.extend(content.as_array().into_iter().flatten().cloned());
    let mut reply = json!({"_meta":meta,"isError":error,"content":blocks});
    if let Some(cause) = cause {
        reply["structuredContent"] = json!({"diagnostics":cause});
    } else if !error && let Some(outputs) = outputs {
        reply["structuredContent"] = outputs;
    }
    reply
}

pub(crate) fn ended_reply(c: &Context, old: &Value, contract: &Value, outcome: &str) -> Value {
    let cause = match outcome {
        "failed" | "unknown" => old["cause"].as_array().map(Vec::as_slice),
        _ => None,
    };
    let mut reply = envelope(
        c,
        Some(outcome),
        None,
        Some(&old["id"]),
        cause,
        contract["spec"]
            .get("outputSchema")
            .map(|_| old["retained"].get("outputs").cloned().unwrap_or(json!({}))),
        old["retained"].get("content").cloned().unwrap_or(json!([])),
        None,
    );
    guard_reply(c, old, &mut reply);
    reply
}

// LGN-010: only the dispatch record makes the prepared warning caller-visible.
// Both members are absent from every un-warned entry (DL2).
fn guard_reply(c: &Context, v: &Value, reply: &mut Value) {
    if v["guard_warning_dispatched"] == true
        && let Some(warning) = v.get("guard_warning")
    {
        reply["_meta"][mark(c, "guard")] = warning.clone();
    }
}

/// A dispatch has one delivery reservation, including when the only
/// reserved items are guard permission and the opening measurement.
pub fn dispatch_reserved(v: &Value) -> bool {
    v.get("erasure").is_some()
        || v.get("debit").is_some()
        || v.get("singleUse").is_some()
        || v.get("margin_start").is_some()
}

fn record_dispatch(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    mut data: Value,
) -> Result<bool> {
    let v = &t.state.invocations[i];
    if v.get("assignmentRevision").is_some()
        || (v["contract"]["spec"]["startsModelWork"] == true
            && crate::assignment::worker(&t.state, &v["target"]))
    {
        if v["discovery"] == "read" && v.get("login_request_record").is_some() {
            let call = v.clone();
            let mut route = recorded_route(&call);
            route["tool"] = call["assignmentTool"].clone();
            route["dispatched"] = json!(false);
            if hold_before_dispatch(
                t,
                a,
                c,
                &call["held_target"],
                &call["contract"],
                &mut route,
                call["login_request_record"]
                    .as_str()
                    .ok_or("waiting request has no access record")?,
            )? {
                end_waiting(t, i)?;
                return Ok(false);
            }
        }
        match crate::assignment::debit(&mut t.state, i, &a.evidence.time, c)? {
            Ok(debit) => {
                t.decisions.push(decision("debit-assignment",&["CON-039","CON-040","CON-041","REC-001"],&[],
                    json!({"conduit":t.state.invocations[i]["conduit"],"invocation":data["invocation"],"attempt":data["attempt"]}),vec![]));
                data["debit"] = debit.clone();
                t.state.invocations[i]["debit"] = debit;
            }
            Err((reason, rule)) => {
                let v = &t.state.invocations[i];
                let mut route = recorded_route(v);
                route["tool"] = v["assignmentTool"].clone();
                route["dispatched"] = json!(false);
                reject(t, a, c, &route, reason, rule, None, None)?;
                end_waiting(t, i)?;
                return Ok(false);
            }
        }
    }
    let warning = t.state.invocations[i].get("guard_warning").cloned();
    if let Some(warning) = &warning {
        data["guardWarning"] = warning.clone();
    }
    record(t, a, c, "invocation-dispatched", data)?;
    crate::guard::spend(&mut t.state, i, &a.evidence.time);
    if t.state.invocations[i]["contract"]["spec"]["startsModelWork"] == true {
        t.state.invocations[i]["model_dispatched"] = json!(true);
    }
    if warning.is_some() {
        t.state.invocations[i]["guard_warning_dispatched"] = json!(true);
    }
    Ok(true)
}

// Record content follows the held Type, rather than the retention of the repeat
// index. Redaction is schema-directed: arbitrary input member names are not secrets.
struct RecordInputs<'a> {
    env: &'a schemas::Environment,
    state: &'a crate::State,
    c: &'a Context,
    excluded: Vec<Value>,
    referenced: Vec<Value>,
}
impl RecordInputs<'_> {
    fn redact(
        &mut self,
        scope: &str,
        root: &Value,
        original: &Value,
        result: &mut Value,
    ) -> Result<()> {
        let references = self.env.references(
            scope,
            root,
            original,
            &self.c.core_package,
            schemas::Purpose::Record,
            |_| false,
        )?;
        for entry in references {
            let reference_kind = entry.name;
            let value = entry.value;
            let at = entry.at.as_str();
            let kind = match reference_kind {
                "agent-reference.v1" => Some("Agent"),
                "interface-reference.v1" => Some("Interface"),
                "resource-reference.v1" | "secret-reference.v1" => Some("Resource"),
                "pool-reference.v1" => Some("Pool"),
                "fleet-reference.v1" => Some("Fleet"),
                "machine-reference.v1" => Some("Machine"),
                "conduit-reference.v1" => Some("Conduit"),
                _ => None,
            };
            let reference = match (kind, value.as_str()) {
                (Some(kind), Some(name)) => json!({"kind":kind,"name":name}),
                _ => value.clone(),
            };
            if let Some(object) = access::object(self.state, &reference)
                && !self.referenced.contains(&object["id"])
            {
                self.referenced.push(object["id"].clone());
            }

            if reference_kind == "secret-reference.v1" {
                let Some(current) = result.pointer_mut(at) else {
                    continue;
                };
                // Only a resolved Resource reference may reach a record (SEC-004).
                if value["kind"] == "Resource"
                    && value["id"].is_string()
                    && value.as_object().is_some_and(|m| m.len() == 2)
                    && access::object(self.state, value).is_some_and(|o| o["kind"] == "Resource")
                {
                    *current = json!({"kind":"Resource","id":value["id"]});
                } else {
                    *current = Value::Null;
                    self.excluded.push(json!({"path":at,"ruleId":"SEC-004","message":"Secret reference did not resolve; its value was omitted."}));
                    // Preserve array indices. A rejected map member is left out.
                    if let Some((parent, key)) = at.rsplit_once('/')
                        && let Some(map) = result.pointer_mut(parent).and_then(Value::as_object_mut)
                    {
                        map.remove(&key.replace("~1", "/").replace("~0", "~"));
                    }
                }
            }
        }
        Ok(())
    }
}
/// CTR-004 / REC-002: the held Type's input/output policy, including lift.v1.
/// None means the Type could not be read; compaction must keep that held copy.
/// Borrow the selected contract instead of decoding the entire schema environment
/// for every ended entry on every open (DL2, DL10).
pub fn held_record_content(target: &Value, operation: &str, c: &Context) -> Option<[bool; 2]> {
    let reference = target["type"].as_str()?;
    let (address, name) = reference.split_once('#')?;
    let scopes = target["schema_environment"]["scopes"].as_object()?;
    let own_key = target["contract_scope"].as_str()?;
    let own = scopes.get(own_key)?;
    let own_address = own["address"].as_str()?;
    let selected = if address.is_empty() || address == own_address {
        own_key
    } else if address == c.core_package {
        scopes
            .iter()
            .find(|(_, scope)| scope["address"] == address)?
            .0
    } else {
        own["manifest"][address].as_str()?
    };
    let scope = scopes.get(selected)?;
    if (!address.is_empty() && scope["address"] != address)
        || (selected != own_key
            && scope.get("exports").is_some_and(|exports| {
                !exports.is_null()
                    && exports
                        .as_array()
                        .is_none_or(|names| !names.iter().any(|export| export == name))
            }))
    {
        return None;
    }
    let ty = scope["contracts"].get(name)?;
    if ty["kind"] != "Type" || !ty["spec"].is_object() {
        return None;
    }
    Some(record_content_flags(ty, operation, c))
}

fn record_content_flags(ty: &Value, operation: &str, c: &Context) -> [bool; 2] {
    [
        ty["spec"]["records"]["inputs"] == true || operation == c.qualified("lift.v1"),
        ty["spec"]["records"]["outputs"] == true,
    ]
}

/// DL2, DEC-149: an ended entry is neither in-progress nor unknown; reconciliation
/// moves an unknown entry to succeeded. Drop implementation and, unless later
/// records may keep content or the held Type cannot be read, held_target.
/// Keep contract for REV-009/REV-010 inspection, and the index, retained results,
/// cause and control fields for OPS-008/OPS-009/OPS-034 repeats and attribution.
/// Call only after the transition's last record for this entry.
pub(crate) fn compact_ended_invocation(v: &mut Value, c: &Context) {
    if matches!(v["state"].as_str(), Some("in-progress" | "unknown")) {
        return;
    }
    let keep_target = v.get("held_target").is_some_and(|target| {
        v["operation"]
            .as_str()
            .and_then(|op| held_record_content(target, op, c))
            .is_none_or(|keeps| keeps.into_iter().any(|keep| keep))
    });
    if let Some(fields) = v.as_object_mut() {
        fields.remove("implementation");
        if !keep_target {
            fields.remove("held_target");
        }
    }
}

pub(crate) fn record_content(t: &Transition, c: &Context, data: &mut Value) -> Result<()> {
    let invocation = t
        .state
        .invocations
        .iter()
        .find(|v| v["id"] == data["invocation"])
        .filter(|_| data["identityStatus"] != "not-established");
    if let Some(v) = invocation {
        // SEC-011/015: a fresh restart read cites the earlier setup without
        // resuming its serving chain. This also applies to failed reads.
        if let Some(setup) = v["secret_read"].get("setup") {
            data["setup"] = setup.clone();
        }
        for (dest, source) in [
            ("idempotencyKey", "key"),
            ("target", "target"),
            ("caller", "caller"),
            ("client", "client"),
            ("consumer", "sender"),
            ("conduit", "conduit"),
            ("operation", "operation"),
            ("serving", "serving"),
            ("causedBy", "causedBy"),
            ("object", "object"),
            ("requiredCapabilities", "requiredCapabilities"),
            ("extensionRevision", "extensionRevision"),
        ] {
            if (if dest == "client" {
                data.get(dest).is_none()
            } else {
                data.get(dest).is_none_or(Value::is_null)
            }) && let Some(value) = v.get(source)
            {
                data[dest] = value.clone();
            }
        }
    }
    let mut arguments = data
        .as_object_mut()
        .unwrap()
        .remove("arguments")
        .filter(|v| !v.is_null())
        .or_else(|| invocation.map(|v| v["arguments"].clone()));
    if let Some(v) = invocation
        && v["operation"]
            .as_str()
            .is_some_and(|op| crate::admission::handles(op, c))
    {
        data["pendingAction"] = json!([v["arguments"]["action"]]);
        arguments = None;
    }
    if data["operation"] == c.qualified("install.v1") {
        // A dispatch record is written before it appears in this transition's records.
        // An ending record for a retained repeat has an outcome or reason but no dispatch here.
        let is_dispatch =
            data["attempt"].is_number() && data["outcome"].is_null() && data["reason"].is_null();
        let dispatched_here = t.records.iter().any(|record| {
            record["type"] == "invocation-dispatched"
                && record["data"]["invocation"] == data["invocation"]
        });
        if invocation.is_some()
            && (is_dispatch || dispatched_here)
            && let Some(inputs) = arguments
                .as_ref()
                .and_then(crate::client_ids::confirmation_inputs)
        {
            data["inputs"] = inputs;
        }
        arguments = None;
    }
    let outputs = data
        .as_object_mut()
        .unwrap()
        .remove("outputs")
        .filter(|v| !v.is_null())
        .or_else(|| {
            (data["outcome"] == "succeeded")
                .then(|| {
                    invocation
                        .and_then(|v| v.get("retained"))
                        .and_then(|v| v.get("outputs"))
                        .cloned()
                })
                .flatten()
        });
    // REC-002/CLT-002: client calls keep no inputs and only the client output.
    if crate::clients::handles(&data["operation"], c) {
        if let Some(client) = outputs.as_ref().and_then(|outputs| outputs.get("client")) {
            data["outputs"] = json!({"client":client});
        }
        return Ok(());
    }
    let target = if let Some(v) = invocation {
        v["held_target"].clone()
    } else if let Some(o) = access::object(&t.state, &data["target"]) {
        crate::registration::publication_object(o, c)?
    } else {
        return Ok(());
    };
    let Some(ty) = target["type"].as_str() else {
        return Ok(());
    };
    let Some(op) = data["operation"].as_str().map(str::to_owned) else {
        return Ok(());
    };
    let keeps = match held_record_content(&target, &op, c) {
        Some(keeps) => keeps,
        None => {
            // The conservative compaction check does not reject records. Preserve
            // the old resolver's error, or apply the old content rule to its result.
            let (_, _, ty) = schemas::operation(&target, ty, &c.core_package)?;
            record_content_flags(&ty, &op, c)
        }
    };
    let (env, scope, contract) = match schemas::operation(&target, &op, &c.core_package) {
        Ok(found) => found,
        // IFC-033 omits a tool with no held contract. Keep the attempted
        // operation in the refusal record, with no schema-derived content.
        Err(e)
            if invocation.is_none()
                && data["ruleId"] == "ACC-001"
                && e.starts_with("SCH-015: unresolved") =>
        {
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    for (value, setting, schema_key, keep) in [
        (arguments, "inputs", "inputSchema", keeps[0]),
        (outputs, "outputs", "outputSchema", keeps[1]),
    ] {
        if !keep {
            continue;
        }
        if op == c.qualified("set-secret.v1") || op == c.qualified("get-secret.v1") {
            continue;
        }
        if let Some(mut value) = value {
            if op == c.qualified("guard-hook.v1")
                && let Some(fields) = value.as_object_mut()
            {
                // Positions and pairs are private to the login and this ask.
                fields.remove("roleMargins");
                fields.remove("crossing");
            }
            // Implementation selections, contract digests, pending inspection evidence and
            // unknown settings stay in the reply and its retained repeats.
            if setting == "outputs" && op == c.qualified("inspect.v1") {
                if let Some(outputs) = value.as_object_mut() {
                    outputs.remove("implementations");
                }
                if let Some(packages) = value.get_mut("packages").and_then(Value::as_array_mut) {
                    for package in packages.iter_mut().filter_map(Value::as_object_mut) {
                        package.remove("documents");
                    }
                }
                if let Some(status) = value.get_mut("status").and_then(Value::as_object_mut) {
                    status.remove("pending");
                    status.remove("settings");
                }
                // Keep answer evidence in its standalone record, even when the Type
                // keeps the rest of the inspection output.
                if let Some(records) = value.get_mut("records").and_then(Value::as_array_mut) {
                    records.retain(|r| r["type"] != "pending-action-answered");
                }
            }
            if setting == "outputs"
                && op == c.qualified("list.v1")
                && let Some(outputs) = value.as_object_mut()
            {
                outputs.remove("pending");
            }
            if c.is_run_operation(&op) && setting == "inputs" {
                let inputs = value.as_object_mut().ok_or("invalid run inputs")?;
                inputs.remove("secrets");
                inputs.remove("identity");
                if let Some(archive) = inputs.get_mut("archive").and_then(Value::as_object_mut) {
                    archive.retain(|key, _| key == "digest");
                }
            }
            if let Some(schema) = contract["spec"].get(schema_key) {
                let mut redactor = RecordInputs {
                    env: &env,
                    state: &t.state,
                    c,
                    excluded: vec![],
                    referenced: vec![],
                };
                let original = value.clone();
                redactor.redact(&scope, schema, &original, &mut value)?;
                if !redactor.excluded.is_empty() {
                    data[format!("{setting}Excluded")] = json!(redactor.excluded);
                }
            }
            data[setting] = value;
        }
    }
    Ok(())
}

fn referenced_objects(
    state: &crate::State,
    target: &Value,
    op: &str,
    arguments: &Value,
    c: &Context,
) -> Result<Vec<Value>> {
    let (env, scope, contract) = schemas::operation(target, op, &c.core_package)?;
    let mut walk = RecordInputs {
        env: &env,
        state,
        c,
        excluded: vec![],
        referenced: vec![],
    };
    if let Some(schema) = contract["spec"].get("inputSchema") {
        walk.redact(&scope, schema, arguments, &mut arguments.clone())?;
    }
    Ok(walk.referenced)
}

/// Internal to the unpublished controller and machine-role workspace.
/// No embedding input or wire operation accepts these events.
#[doc(hidden)]
pub mod git {
    use serde::{Deserialize, Serialize};

    #[derive(Serialize, Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub struct Facts {
        pub invocation: String,
        pub git_operation: Operation,
        pub consumer: String,
        pub conduit: String,
        pub local_name: String,
        pub instance: String,
        pub machine: String,
        pub epoch: u64,
        pub generation: u64,
        pub grant_revision: String,
        pub target: String,
        pub target_revision: String,
    }

    #[derive(Serialize, Deserialize)]
    #[serde(rename_all = "lowercase")]
    pub enum Operation {
        Fetch,
        Push,
        Unknown,
    }

    #[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
    #[serde(rename_all = "lowercase")]
    pub enum Restriction {
        When,
        Rate,
        Requirements,
    }

    #[derive(Serialize, Deserialize)]
    pub enum Event {
        Decision(Option<Failure>),
        Dispatch,
        End {
            failure: Option<Failure>,
            sent: bool,
        },
    }

    #[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
    pub enum Failure {
        Expired,
        Apply,
        Transport,
        Reply,
        Unreadable,
        Unknown,
        Denied,
        Push,
        Invalid,
        Encoding,
        AmbiguousPath,
        Restricted(Vec<Restriction>),
        Missing,
        Stale,
        Stopping,
        Record,
    }

    impl Failure {
        pub fn diagnostic(&self) -> (&'static str, &'static str, &'static str) {
            match self {
                Self::Expired => (
                    "refused",
                    "ACC-001",
                    "The machine role's lease expired, which ended this Instance's git route (MCH-033). Start the Instance again.",
                ),
                Self::Apply => (
                    "unavailable",
                    "SEC-010",
                    "The git credential enforcer could not authorize this request.",
                ),
                Self::Transport => (
                    "unavailable",
                    "PROTO-002",
                    "The git gateway could not complete the verified HTTPS exchange.",
                ),
                Self::Reply => (
                    "failed",
                    "PROTO-002",
                    "The repository did not return the required smart HTTP response.",
                ),
                Self::Unreadable => (
                    "invalid",
                    "OPS-023",
                    "The git request target is unreadable or ambiguous.",
                ),
                Self::Unknown => (
                    "unavailable",
                    "ACC-037",
                    "Current access could not be established.",
                ),
                Self::Stopping => ("unavailable", "OPS-037", "The controller is stopping."),
                Self::Record => (
                    "unavailable",
                    "REC-007",
                    "The git request record could not be kept.",
                ),
                Self::Denied => (
                    "refused",
                    "ACC-001",
                    "No open Conduit lists this operation for the requested repository.",
                ),
                Self::Stale => (
                    "refused",
                    "IFC-022",
                    "The request does not identify a live Instance.",
                ),
                Self::Push => (
                    "refused",
                    "PROTO-013",
                    "The gateway cannot verify every ref update under refs/heads/. Push is disabled.",
                ),
                Self::Invalid => (
                    "invalid",
                    "OPS-023",
                    "Use the smart HTTP method and media type for this request.",
                ),
                Self::Encoding => (
                    "invalid",
                    "OPS-023",
                    "Only an upload-pack POST may use Content-Encoding, with one gzip value.",
                ),
                Self::AmbiguousPath => (
                    "conflict",
                    "PROTO-002",
                    "This Instance already has a live git route for the repository path.",
                ),
                Self::Restricted(_) => (
                    "unavailable",
                    "ACC-014",
                    "The enforcer cannot evaluate the git operation's restrictions.",
                ),
                Self::Missing => (
                    "unavailable",
                    "SEC-010",
                    "The git credential enforcer has no active delivery for this Instance.",
                ),
            }
        }
    }
}

/// Internal serving-role adapter. Each transition has one durable boundary.
#[doc(hidden)]
pub fn git_record(
    state: State,
    evidence: &Evidence,
    c: &Context,
    event: git::Event,
    facts: git::Facts,
) -> Result<Transition> {
    use git::{Event, Failure};
    if facts.invocation.is_empty()
        || facts.instance.is_empty()
        || facts.conduit.is_empty()
        || facts.consumer.is_empty()
        || facts.target.is_empty()
        || facts.machine.is_empty()
        || facts.local_name.is_empty()
        || facts.grant_revision.is_empty()
        || facts.target_revision.is_empty()
    {
        return Err("Missing git request attribution (REC-002).".into());
    }
    // Shutdown recovery may have settled this request while the role was
    // waiting to dispatch it or to record its own end.
    if state.records.iter().rev().any(|r| {
        r["type"] == "request-ended" && r["data"]["invocation"] == facts.invocation.as_str()
    }) {
        return Err(
            "The git request has already ended. Nothing more is recorded or sent (REC-001).".into(),
        );
    }
    let mut data = json!(facts);
    data["caller"] = json!(facts.consumer);
    let (kind, failure) = match event {
        Event::Decision(failure) => {
            data["permitted"] = json!(failure.is_none());
            ("access-decision", failure)
        }
        Event::Dispatch => {
            data["attempt"] = json!(1);
            ("invocation-dispatched", None)
        }
        Event::End { failure, sent } => {
            if sent {
                data["outcome"] = json!(match &failure {
                    None => "succeeded",
                    Some(Failure::Reply) => "failed",
                    _ => "unknown",
                });
            } else if failure.is_none() {
                return Err("An unsent git request needs an end reason (REC-001).".into());
            }
            ("request-ended", failure)
        }
    };
    if let Some(error) = failure {
        let (reason, rule, cause) = error.diagnostic();
        data["ruleId"] = json!(rule);
        data["cause"] = json!(cause);
        if data.get("outcome").is_none() {
            data["reason"] = json!(reason);
            if reason == "refused" {
                data["refusalTier"] = json!(1);
            }
        }
        match error {
            Failure::Restricted(names) => data["restriction"] = json!(names),
            Failure::Unreadable => data["unreadable"] = json!(true),
            _ => {}
        }
    }
    let mut t = Transition::empty(state);
    let mut a = Allocation {
        evidence,
        cursor: 0,
    };
    record(&mut t, &mut a, c, kind, data)?;
    Ok(t)
}

pub(crate) fn git_record_failed(data: &mut Value) {
    if let Some(fields) = data.as_object_mut() {
        fields.remove("permitted");
        fields.remove("refusalTier");
        fields.remove("restriction");
    }
    let (reason, rule, cause) = git::Failure::Record.diagnostic();
    data["ruleId"] = json!(rule);
    data["cause"] = json!(cause);
    if data.get("outcome").is_some() {
        data["outcome"] = json!("unknown");
    } else {
        data["reason"] = json!(reason);
    }
}

pub(crate) fn record(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    event: &str,
    mut data: Value,
) -> Result<()> {
    // Request boundaries opt in only when the request is taken and its authority
    // can be established (OPS-023, ACC-037). Never retain this internal marker.
    let resolve_operation = data
        .as_object_mut()
        .and_then(|fields| fields.remove("_resolveOperation"))
        .is_some_and(|value| value == true);
    if crate::stop::cutting(&t.state)
        && matches!(event, "invocation-ended" | "request-ended")
        && data.get("invocation").is_some()
    {
        data["ruleId"] = json!("OPS-037");
    }
    // IFC-055 / REC-002: the enclosing invocation supplies correlation only.
    // A provider call has its own target and inputs, and no request route.
    if event == "provider-call" {
        crate::lifecycle::guest_record(&t.state, &mut data);
        let enclosing = data.as_object_mut().unwrap().remove("invocation");
        record_content(t, c, &mut data)?;
        if let Some(id) = enclosing {
            data["invocation"] = id;
        }
        for field in [
            "consumer",
            "conduit",
            "serving",
            "idempotencyKey",
            "filters",
        ] {
            data.as_object_mut().unwrap().remove(field);
        }
    } else if event != "pending-action-answered" {
        // The answer event carries its own defined data. Enrich other request records.
        record_content(t, c, &mut data)?;
    }
    if event == "invocation-ended"
        && let Some(v) = t
            .state
            .invocations
            .iter()
            .find(|v| v["id"] == data["invocation"])
        && v["model_dispatched"] == true
        && v["held_target"]["kind"] == "Agent"
    {
        let agent = &v["held_target"];
        data["fleet"] = access::id(&agent["owner"]).clone();
        if let Some(login) = crate::login_resource::id(agent) {
            data["loginResource"] = login.clone();
        }
    }
    // REC-002 attribution follows the boundary's examination condition, not the
    // reported reason. Enrich after retention so this changes no kept inputs.
    if matches!(event, "access-decision" | "request-ended")
        && resolve_operation
        && data.get("invocation").is_none_or(Value::is_null)
        && data.get("operation").is_none_or(Value::is_null)
        && let Some(tool) = data["tool"].as_str()
        && let Some(operation) =
            crate::explain::tool_operation(&t.state, &data["consumer"], tool, c)
    {
        data["operation"] = json!(operation);
    }
    if let Some(fields) = data.as_object_mut() {
        // These route facts explain refusals; they are not record members.
        fields.remove("guardControl");
        fields.remove("deniedMachine");
        fields.remove("rootLoginNotice");
        fields.retain(|_, v| !v.is_null());
    }
    t.records
        .push(a.record(&mut t.state, &mut t.feed, c, event, data)?);
    Ok(())
}
#[allow(clippy::too_many_arguments)]
fn end(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    route: &Value,
    outcome: Option<&str>,
    reason: Option<&str>,
    id: Option<&Value>,
) -> Result<()> {
    let mut data = if route.is_object() {
        route.clone()
    } else {
        json!({})
    };
    // Inputs and outputs are not unconditionally recorded (REC-002, SEC-004).
    data.as_object_mut().unwrap().remove("filters");
    if let Some(s) = outcome {
        data["outcome"] = json!(s);
    }
    if let Some(s) = reason {
        data["reason"] = json!(s);
    }
    if let Some(id) = id {
        data["invocation"] = id.clone();
    }
    record(t, a, c, "request-ended", data)
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn reject(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    route: &Value,
    reason: &str,
    rule: &str,
    id: Option<&Value>,
    restriction: Option<&Value>,
) -> Result<()> {
    reject_diagnostics(t, a, c, route, reason, rule, id, restriction, None)
}

fn rejection_route(route: &Value) -> Cow<'_, Value> {
    if route.get("operation").is_some() {
        return Cow::Borrowed(route);
    }
    let mut explanation = route.clone();
    explanation["operation"] = route["tool"].clone();
    Cow::Owned(explanation)
}

fn reject_preflight(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    route: &Value,
    rejection: crate::explain::Rejection,
) -> Result<()> {
    if let Some(check) = rejection.placement {
        crate::placement::refusal(t, a, c, route, *check)?;
    }
    reject_diagnostics(
        t,
        a,
        c,
        route,
        rejection.reason,
        &rejection.rule,
        None,
        None,
        rejection.diagnostics,
    )
}

#[allow(clippy::too_many_arguments)]
fn reject_diagnostics(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    route: &Value,
    reason: &str,
    rule: &str,
    id: Option<&Value>,
    restriction: Option<&Value>,
    diagnostics: Option<Value>,
) -> Result<()> {
    t.reply = envelope(
        c,
        None,
        Some(reason),
        id,
        None,
        None,
        json!([]),
        restriction,
    );
    let subject = route["tool"]
        .as_str()
        .or_else(|| route["operation"].as_str())
        .ok_or("rejection lacks subject")?;
    let specific = match rule {
        "OPS-037" => Some(format!("{subject} reports unavailable under OPS-037 because the controller is stopping. The request may be made again once the controller has started again.")),
        "PKG-024" if t.records.iter().any(|r| r["type"] == "provider-call" && r["data"]["ruleId"] == "PRV-017") =>
            Some(format!("{subject} reports unavailable under PKG-024. The provider reply no longer matches the authorized request and package (PRV-017). Check the provider and submit a new install request.")),
        "PKG-023" => Some("Installation is invalid under PKG-023. Supply an absolute URI without user information using file, https or a scheme claimed by a package-source provider.".into()),
        "LIF-048" => {
            let args = &route["arguments"];
            let reference = args
                .get("object")
                .or_else(|| args.get("object"))
                .unwrap_or(&args["conduit"]);
            let conduit = reference
                .as_str()
                .map(|name| json!({"kind":"Conduit","name":name}));
            access::object(&t.state, conduit.as_ref().unwrap_or(reference)).map(|o| {
                format!(
                    "expected ID {}, resolved ID {}",
                    args["expectedId"], o["id"]
                )
            })
        }
        _ => None,
    };
    let explanation = rejection_route(route);
    let diagnostic = if let Some(diagnostics) = &diagnostics {
        diagnostics
            .as_array()
            .and_then(|ds| ds.first())
            .cloned()
            .ok_or("specific rejection diagnostics are empty")?
    } else if let Some(message) = specific {
        json!({"ruleId":rule,"level":"error","message":{"text":message}})
    } else {
        crate::explain::diagnostic(&t.state, &explanation, c, reason, rule)?
    };
    t.reply["structuredContent"] =
        json!({"diagnostics":diagnostics.unwrap_or_else(|| json!([diagnostic]))});
    if rule == "OPS-029"
        && let Some(named) = named_reference(&route["operation"], &route["arguments"], c)
    {
        t.reply["structuredContent"]["diagnostics"][0]["message"]["text"] = json!(format!(
            "{named} does not exist. A closed Conduit and a removed object no longer exist."
        ));
    }
    if rule == "ACC-001" || rule == "TPL-013" {
        let diagnostics = t.reply["structuredContent"]["diagnostics"].clone();
        let message = diagnostics[0]["message"]["text"]
            .as_str()
            .ok_or("diagnostic has no message")?;
        t.reply = json!({"error":{"code":-32602,"message":format!("No tool named {subject} is presented to this object. {message}"),"data":{mark(c,"reason"):reason,"diagnostics":diagnostics}}});
    }
    if rule == "IFC-049" {
        t.reply = json!({"error":{
            "code":-32021,"message":"Missing required client capability",
            "data":{
                "requiredCapabilities":{"elicitation":{"url":{}}},
                mark(c,"reason"):reason,
                "diagnostics":t.reply["structuredContent"]["diagnostics"]
            }
        }});
    }
    if rule == "LIF-048" {
        let args = &route["arguments"];
        let reference = args
            .get("object")
            .or_else(|| args.get("object"))
            .unwrap_or(&args["conduit"]);
        let conduit = reference
            .as_str()
            .map(|name| json!({"kind":"Conduit","name":name}));
        if let Some(o) = access::object(&t.state, conduit.as_ref().unwrap_or(reference)) {
            t.reply["structuredContent"]["diagnostics"] = json!([{"ruleId":rule,"level":"error","message":{"text":format!("expected ID {}, resolved ID {}", args["expectedId"],o["id"])},"properties":{"expectedId":args["expectedId"],"actualId":o["id"]}}]);
        }
    }
    t.decisions.push(decision(
        "end-with-reason",
        &[rule, "OPS-005", "OPS-023", "IFC-025"],
        &[],
        json!({"reason":reason}),
        vec![],
    ));
    let mut ending = route.clone();
    ending["ruleId"] = json!(rule);
    if reason == "refused" {
        ending["refusalTier"] = json!(crate::explain::tier(&t.state, &explanation, c)?);
    }
    end(t, a, c, &ending, None, Some(reason), id)
}

pub(crate) fn respond(
    t: &mut Transition,
    evidence: &Evidence,
    invocation: &str,
    attempt: u64,
    identity: &access::Identity,
    responses: &Value,
    c: &Context,
) -> Result<()> {
    let mut a = Allocation {
        evidence,
        cursor: 0,
    };
    let consumer = access::established(&t.state, identity)
        .ok()
        .map(|o| &o["id"]);
    let operation = c.qualified("sign-in.v1");
    if let Some(i) = t.state.invocations.iter().position(|v| {
        v["id"] == invocation
            && v["state"] == "in-progress"
            && v["operation"] == operation
            && v["attempt"] == attempt
            && crate::sign_in::waiting_for_retry(v, attempt)
            && consumer == Some(&v["sender"])
    }) {
        return crate::sign_in::retried(t, &mut a, c, i, responses);
    }
    let route = json!({"consumer":consumer,"ruleId":"IFC-049"});
    let message = format!(
        "invocation {invocation} is not a sign-in.v1 waiting at attempt {attempt} for a retry from this Interface, so the retry was not passed on"
    );
    t.decisions.push(decision(
        "refuse-input-response",
        &["IFC-049"],
        &[],
        json!({"invocation":invocation,"attempt":attempt}),
        vec![],
    ));
    t.reply = json!({
        "error": {
            "code": -32602,
            "message": message,
            "data": {
                mark(c, "reason"): "invalid",
                "diagnostics": [{"ruleId":"IFC-049","level":"error","message":{"text":message}}]
            }
        }
    });
    end(
        t,
        &mut a,
        c,
        &route,
        None,
        Some("invalid"),
        Some(&json!(invocation)),
    )
}

fn named_reference(operation: &Value, arguments: &Value, c: &Context) -> Option<String> {
    let operation = operation.as_str()?;
    let core_op = operation.strip_prefix(&format!("{}#", c.core_package))?;
    let (key, fixed_kind) = match core_op {
        "inspect.v1" | "unregister.v1" => ("object", "Object"),
        "replace.v1" => ("template", "Object"),
        "set-up.v1" | "retire.v1" => ("object", "Object"),
        "sign-in.v1" => ("object", "Object"),
        "open.v1" | "close.v1" => ("conduit", "Conduit"),
        "declare-lost.v1" => ("machine", "Machine"),
        "reconcile.v1" => ("invocation", "Invocation"),
        _ => return None,
    };
    let reference = &arguments[key];
    let kind = reference["kind"].as_str().unwrap_or(fixed_kind);
    let name = reference
        .as_str()
        .or_else(|| reference["name"].as_str())
        .or_else(|| reference["metadata"]["name"].as_str())
        .or_else(|| reference["id"].as_str())?;
    Some(format!("{kind}/{name}"))
}
/// The call for a request's or a hook's dispatch. IFC-045: it declares URL elicitation only toward
/// an object whose Type states signIn, whatever its account holds.
fn intent(v: &Value, state: &State, c: &Context) -> Result<Value> {
    let url_elicitation = match access::object_by_id(state, &v["target"]) {
        Some(object) => !matches!(
            sign_in::expected_account(object, c)?,
            sign_in::ExpectedAccount::NoSignIn
        ),
        None => false,
    };
    Ok(dispatch_intent(v, url_elicitation, c))
}

const CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";

/// Reconstruct the exact store instruction from the committed attempt. No
/// caller-supplied metadata can convert a generic dispatch into a store call.
pub fn store_instruction(state: &State, intent: &Value, c: &Context) -> bool {
    let Some(v) = state.invocations.iter().find(|v| {
        v["id"] == intent["invocation"]
            && v["attempt"] == intent["attempt"]
            && v["state"] == "in-progress"
            && v["cancelled"] != true
    }) else {
        return false;
    };
    let Some(object) = access::object(state, &v["target"]) else {
        return false;
    };
    let Some(op) = v["operation"].as_str() else {
        return false;
    };
    if !crate::secrets::store(object, c)
        || object["resolved_implementations"][op] != v["implementation"]
        || object["config"] != v["config"]
        || object["revision"] != v["revision"]
    {
        return false;
    }
    let discover = if v["hook"] == true
        && [c.qualified("setup-hook.v1"), c.qualified("retire-hook.v1")].contains(&op.to_owned())
    {
        v["discovery"] == "pending"
    } else {
        if op != c.qualified("get-secret.v1")
            || object["state"] != "ready"
            || v["arguments"] != json!({})
            || !v["conduit"].is_string()
            || !v["caller"].is_string()
        {
            return false;
        }
        if !crate::secrets::current_grant(state, v, c) {
            return false;
        }
        match v["secret_read"]["phase"].as_str() {
            Some("discover") => true,
            Some("dispatched") => false,
            _ => return false,
        }
    };
    let mut expected = if discover {
        discovery_intent(v, c)
    } else {
        dispatch_intent(v, false, c)
    };
    expected["epoch"] = intent["epoch"].clone();
    expected == *intent
}

pub(crate) fn discovery_intent(v: &Value, c: &Context) -> Value {
    let extension = mark(c, "implementation-interface");
    json!({"kind":"dispatch","invocation":v["id"],"attempt":v["attempt"],
    "target":v["target"],"implementation":v["implementation"],
    "call":{"method":"server/discover","params":{"_meta":{
        "io.modelcontextprotocol/protocolVersion":"2026-07-28",
        CAPABILITIES:{"extensions":{extension:{"revision":"v0"}}}
    }}}})
}

#[cfg(test)]
pub(crate) fn advertised_extension(c: &Context) -> Completion {
    let extension = mark(c, "implementation-interface");
    Completion::Result {
        result: json!({"capabilities":{"extensions":{extension:{"revision":"v0"}}}}),
    }
}

/// Private effects use the same record allocator and source ordering.
pub fn private_event(
    state: &mut State,
    batch: &mut crate::feed::Batch,
    ctx: &Context,
    evidence: &Evidence,
    invocation: &Value,
    event: &str,
) -> Result<()> {
    let mut a = Allocation {
        evidence,
        cursor: 0,
    };
    let mut data = json!({"invocation":invocation["id"],"operation":invocation["operation"],
        "caller":invocation["caller"],"client":invocation["client"],"target":invocation["target"],
        "attempt":invocation["attempt"]});
    crate::confirmation::attach_record(&mut data, invocation);
    if event == "invocation-dispatched" {
        data["dispatched"] = json!(true);
        a.record(state, batch, ctx, "access-decision", data.clone())?;
    }
    if event == "invocation-ended" {
        if let Some(rule) = invocation.get("ruleId") {
            data["ruleId"] = rule.clone();
        }
        data["outcome"] = invocation["state"].clone();
    }
    a.record(state, batch, ctx, event, data.clone())?;
    if event == "invocation-ended" {
        a.record(state, batch, ctx, "request-ended", data)?;
    }
    Ok(())
}

/// The caller passes a committed private dispatch. Its arguments are
/// intentionally empty on disk, including for replacement.
pub fn private_intent(v: &Value, c: &Context) -> Result<Value> {
    if v["private_exchange"] != true
        || v["state"] != "in-progress"
        || !["get-secret.v1", "set-secret.v1"]
            .iter()
            .any(|op| v["operation"] == c.qualified(op))
    {
        return Err("SEC-007: no authorized private dispatch".into());
    }
    let mut intent = dispatch_intent(v, false, c);
    if let Some(meta) = intent["call"]["params"]["_meta"].as_object_mut() {
        meta.remove(&mark(c, "conduit"));
    }
    Ok(intent)
}

pub(crate) fn dispatch_intent(v: &Value, url_elicitation: bool, c: &Context) -> Value {
    let implementation = &v["implementation"];
    let item = &implementation["item"];
    let operation = v["operation"].as_str().unwrap_or("");
    let local = operation
        .rsplit_once('#')
        .map(|(_, n)| n)
        .unwrap_or(operation);
    let tool = if v["plain"] == true || item["plain"] == true {
        item["tools"]
            .get(operation)
            .or_else(|| item["tools"].get(format!("#{local}")))
            .cloned()
            .unwrap_or(json!(local))
    } else {
        json!(local)
    };
    let mut call = json!({"method":"tools/call","params":{"name":tool,"arguments":v["arguments"]}});
    if v["plain"] != true {
        let mut meta = json!({});
        for (key, value) in [
            ("object", &v["target"]),
            ("operation", &v["operation"]),
            ("invocation", &v["id"]),
            ("caller", &v["caller"]),
            ("filters", &v["filters"]),
            ("config", &v["config"]),
            ("revision", &v["revision"]),
        ] {
            meta[mark(c, key)] = value.clone();
        }
        if v["hook"] != true && v["conduit"].is_string() {
            meta[mark(c, "conduit")] = v["conduit"].clone();
        }
        if !v["key"].is_null() {
            meta[mark(c, "idempotencyKey")] = v["key"].clone();
        }
        if v["sign_in_login"].is_string() {
            meta[mark(c, "signInLogin")] = json!({"name":v["sign_in_login"]});
        }
        meta[CAPABILITIES]["extensions"][mark(c, "implementation-interface")] =
            json!({"revision":"v0"});
        call["params"]["_meta"] = meta;
    }
    // IFC-045: URL elicitation is declared only toward an object whose Type states signIn.
    if url_elicitation {
        call["params"]["_meta"][CAPABILITIES]["elicitation"] = json!({"url": {}});
    }
    // The sign-in hook can return input_required on a legacy session only if its call names
    // the baseline revision. Its Type's URL capability above supplies the other required key.
    if v["hook"] == true && operation == c.qualified("sign-in-hook.v1") {
        call["params"]["_meta"]["io.modelcontextprotocol/protocolVersion"] = json!("2026-07-28");
    }
    json!({"kind":"dispatch","invocation":v["id"],"attempt":v["attempt"],"target":v["target"],"implementation":implementation,"call":call})
}

/// The retry of a part whose implementation answered with its own InputRequiredResult
/// (MCP 2026-07-28): the part's first call as the core wrote it, unchanged but for
/// `params.requestState`, that implementation's state, echoed exactly, and
/// `params.inputResponses`, keyed as its input requests were. The runner sends it as written.
/// The core keeps that state with the part and never relays, records or shows it.
/// IFC-049: the requestState the shell relays to an Interface is another value.
#[allow(dead_code)] // Order 048a-7 calls it.
pub(crate) fn retry_intent(
    first: &Value,
    request_state: &str,
    responses: &serde_json::Map<String, Value>,
) -> Value {
    let mut retry = first.clone();
    retry["call"]["params"]["requestState"] = json!(request_state);
    retry["call"]["params"]["inputResponses"] = Value::Object(responses.clone());
    retry
}

pub(crate) fn invoke(
    t: &mut Transition,
    evidence: &Evidence,
    request: &access::AccessRequest,
    key: Option<String>,
    c: &Context,
) -> Result<()> {
    let mut a = Allocation {
        evidence,
        cursor: 0,
    };
    invoke_inner(
        t,
        &mut a,
        request,
        key,
        c,
        None,
        None,
        None,
        &mut source::Exchange::Offline,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn invoke_archive(
    t: &mut Transition,
    evidence: &Evidence,
    request: &access::AccessRequest,
    key: Option<String>,
    archive: Option<crate::archives::ArchiveInput>,
    c: &Context,
    review: Option<crate::confirmation::Review<'_>>,
    exchange: &mut source::Exchange,
) -> Result<()> {
    let mut a = Allocation {
        evidence,
        cursor: 0,
    };
    let archive = source::end(t, &mut a, c, exchange)?.or(archive);
    invoke_inner(t, &mut a, request, key, c, None, archive, review, exchange)?;
    source::link_end(t, exchange);
    Ok(())
}

pub(crate) fn invoke_part(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    request: &access::AccessRequest,
    c: &Context,
    parent: &Value,
    approved_open: Option<&Value>,
) -> Result<()> {
    invoke_inner(
        t,
        a,
        request,
        None,
        c,
        Some((parent, approved_open)),
        None,
        None,
        &mut source::Exchange::Offline,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn hold_before_dispatch(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    target: &Value,
    contract: &Value,
    route: &mut Value,
    access_record_id: &str,
) -> Result<bool> {
    let operation = route["operation"]
        .as_str()
        .ok_or("request has no operation")?
        .to_owned();
    let op = operation.as_str();
    if contract["spec"]["startsModelWork"] == true
        && let Some(hold) =
            crate::login_resource::hold_work(t, a, c, target, route, access_record_id)?
    {
        if !hold.actions.is_empty() {
            route["pendingAction"] = json!(hold.actions);
        }
        reject_diagnostics(
            t,
            a,
            c,
            route,
            "unavailable",
            hold.rule,
            None,
            None,
            Some(json!([{"ruleId":hold.rule,"level":"error","message":{"text":hold.message}}])),
        )?;
        if let Some(ids) = route.get("pendingAction") {
            t.reply["_meta"][mark(c, "pendingAction")] = ids.clone();
        }
        return Ok(true);
    }
    // Grant loss while waiting still belongs to LGN-006, even if the
    // arriving report would also trigger a spending hold.
    if contract["spec"]["startsModelWork"] == true
        && access::object_by_id(&t.state, &route["conduit"])
            .is_some_and(|p| access::open(p) && p.get("assignment").is_some())
        && crate::assignment::spending_hold(&t.state, target, &a.evidence.time, c)?
    {
        reject(t, a, c, route, "unavailable", "IMP-013", None, None)?;
        return Ok(true);
    }
    let held_for_sign_in = sign_in::request_is_held(&t.state, target, contract);
    let held_for_undo = sign_in::request_is_held_for_sign_in_undone(&t.state, &target["id"]);
    if held_for_sign_in || held_for_undo {
        let tool = route["tool"]
            .as_str()
            .ok_or("held request has no tool")?
            .to_owned();
        let mut diagnostics = Vec::new();
        if held_for_sign_in {
            let mut facts = json!({"object":target["id"]});
            if let sign_in::ExpectedAccount::Set { pointer, account } =
                sign_in::expected_account(target, c)?
            {
                if let Some(action) = pending::raise_sign_in(
                    &mut t.state,
                    &mut t.feed,
                    target,
                    account,
                    &pointer,
                    pending::SignInRequest::Held {
                        access_record_id,
                        operation: op,
                    },
                    a,
                )? {
                    t.decisions.push(decision(
                        "raise-sign-in-action",
                        &["PND-001", "LGN-003", "PND-012"],
                        &["DL19"],
                        json!({"action":action["id"], "object":target["id"]}),
                        vec![],
                    ));
                }
                if let Some(action) =
                    pending::unanswered_sign_in(&t.state, target, &a.evidence.time)
                {
                    facts["action"] = action["id"].clone();
                    route["pendingAction"] = json!([action["id"]]);
                }
            }
            t.decisions.push(decision(
                "hold-for-sign-in",
                &["LGN-003", "IFC-025", "OPS-023"],
                &[],
                facts,
                vec![],
            ));
            diagnostics.push(json!({
            "ruleId": "LGN-003",
            "level": "error",
            "message": {"text": format!(
                "{tool} reports unavailable under LGN-003: the object awaits sign-in to its expected account, so the request was not dispatched; send it again once sign-in.v1 has signed the object in."
            )}
        }));
        }
        if held_for_undo {
            t.decisions.push(decision(
                "hold-for-sign-in-undone",
                &["LGN-005", "OPS-023"],
                &[],
                json!({"object":target["id"]}),
                vec![],
            ));
            diagnostics.push(json!({
                "ruleId":"LGN-005","level":"error","message":{"text":format!(
                    "{tool} reports unavailable under LGN-005: sign-in-undone is false for the object, since an account check found an account other than the expected one that may still be signed in. The request was not dispatched. Send it again once an account check within sign-in.v1 or setup finds the expected account or none."
                )}
            }));
        }
        reject_diagnostics(
            t,
            a,
            c,
            route,
            "unavailable",
            if held_for_sign_in {
                "LGN-003"
            } else {
                "LGN-005"
            },
            None,
            None,
            Some(json!(diagnostics)),
        )?;
        if let Some(ids) = route.get("pendingAction") {
            t.reply["_meta"][mark(c, "pendingAction")] = ids.clone();
        }
        return Ok(true);
    }
    Ok(false)
}

// Run admission once, without dispatching or publishing. DL6: the trial
// borrows existing archives and owns only a newly admitted package.
fn install_trial(
    state: &State,
    args: &Value,
    archive: Option<crate::archives::ArchiveInput>,
    c: &Context,
) -> Result<(Transition, Option<crate::explain::Rejection>)> {
    let input = archive.unwrap_or(crate::archives::ArchiveInput {
        name: "install.v1".into(),
        address: args["address"].as_str().unwrap().into(),
        version: args["version"].as_str().unwrap().into(),
        digest: args["digest"].as_str().unwrap().into(),
        directory: None,
        completion: crate::archives::FetchCompletion::Unavailable,
    });
    if input.address != args["address"]
        || input.version != args["version"]
        || input.digest != args["digest"]
    {
        return Err("installation evidence does not match the request".into());
    }
    let mut trial = Transition::empty(State {
        objects: state.objects.clone(),
        ..State::default()
    });
    let mut rejection = crate::archives::install(
        &mut trial,
        input,
        crate::archives::InstallSource::Trial {
            state,
            confirmed: args["confirmClientIds"]
                .as_array()
                .map_or(&[], Vec::as_slice),
        },
        c.builtin.clone().ok_or("missing built-in project")?,
        c,
    )?;
    // Generic archive reasons must name the invoking tool. Specific
    // archive and loader faults retain their original diagnostics.
    if let Some(r) = &mut rejection
        && !matches!(r.rule.as_str(), "PKG-024" | "PKG-025" | "PKG-029")
    {
        r.diagnostics = Some(trial.reply["diagnostics"].clone());
    }
    Ok((trial, rejection))
}

#[allow(clippy::too_many_arguments)]
fn invoke_inner(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    request: &access::AccessRequest,
    key: Option<String>,
    c: &Context,
    part: Option<(&Value, Option<&Value>)>,
    archive: Option<crate::archives::ArchiveInput>,
    review: Option<crate::confirmation::Review<'_>>,
    exchange: &mut source::Exchange,
) -> Result<()> {
    let parent = part.map(|(parent, _)| parent);
    if !request.readable && key.as_ref().is_some_and(String::is_empty) {
        return Err("empty idempotency key at boundary".into());
    }
    if !request.readable && access::established(&t.state, &request.identity).is_err() {
        t.reply = envelope(c, None, Some("invalid"), None, None, None, json!([]), None);
        t.reply["structuredContent"] = json!({"diagnostics":[crate::explain::diagnostic(&t.state, &crate::explain::access_route(&t.state, request, c), c, "invalid", "IFC-036")?]});
        t.decisions.push(decision(
            "unreadable-unidentified-request",
            &["IFC-036", "REC-001", "OPS-023"],
            &[],
            json!({}),
            vec![],
        ));
        return Ok(());
    }
    if parent.is_none() && !crate::stop::takes(&t.state, request, key.as_deref(), c) {
        let route = crate::stop::request_route(&t.state, request, key.as_deref());
        return crate::stop::reject(t, a, c, route);
    }
    if key.as_ref().is_some_and(String::is_empty) {
        return Err("empty idempotency key at boundary".into());
    }
    let mut v = access::evaluate_keyed(
        &t.state,
        &access::PublicationView::new(&t.state, c),
        request,
        c,
        true,
        key.as_deref(),
    )?;
    if v.reason.is_none()
        && matches!(t.state.trust, crate::authority::Trust::Active(_))
        && let Some(path) = access::object_by_id(&t.state, &v.route["conduit"])
        && !access::unexpired(path, &a.evidence.time)
    {
        v.reason = Some("refused");
        v.rules = vec!["ACC-001"];
        v.route = Value::Null;
    }
    let install_route = v.route["operation"] == c.qualified("install.v1")
        || v.rules.contains(&"SCH-001")
            && request.tool.ends_with(".install.v1")
            && crate::explain::access_route(&t.state, request, c)["operation"]
                == c.qualified("install.v1");
    let invalid_fetch = install_route
        && request
            .arguments
            .get("fetch")
            .is_some_and(|f| source::scheme(f).is_none());
    // ACC-014 is ordinary unavailability. Record the restriction now, but
    // decide an install's invalidity and conflicts first (OPS-023). The
    // availability check below still precedes every fetch and dispatch.
    let restricted_install = v.reason == Some("unavailable")
        && v.rules.contains(&"ACC-014")
        && v.route["operation"] == c.qualified("install.v1");
    let mut route = v.route;
    let explanation = if v.reason == Some("refused") {
        crate::explain::access_route(&t.state, request, c)
    } else {
        // ACC-037: an unavailable access state must reveal no named-object facts.
        json!({"consumer":access::established(&t.state, &request.identity).ok().map(|o| &o["id"]),"tool":request.tool,"operation":request.tool,"arguments":request.arguments})
    };
    if !route.is_object() {
        route = json!({});
    }
    for key in ["consumer", "conduit", "operation", "arguments"] {
        if route.get(key).is_none()
            && !explanation[key].is_null()
            && (key != "operation"
                || explanation[key]
                    .as_str()
                    .is_some_and(|op| op != request.tool))
        {
            route[key] = explanation[key].clone();
        }
    }
    route["tool"] = json!(request.tool);
    // The OPS-037 rejection returned above without opting in. An unreadable request
    // can report invalid even when ACC-037's examination prohibition still applies.
    if route.get("operation").is_none_or(Value::is_null) {
        route["_resolveOperation"] = json!(request.authority_readable);
    }
    // OPS-029 follows authorization. Preserve the caller's spelling for its diagnostic
    // even when access evaluation has no resolved object from which to build a route.
    if v.rules.contains(&"OPS-029") {
        if !route.is_object() {
            route = json!({});
        }
        route["arguments"] = request.arguments.clone();
    }
    if let Some(parent) = parent
        && route.is_object()
    {
        route["caller"] = parent["caller"].clone();
        route["serving"] = parent["id"].clone();
    }
    // A readable rejection still has the caller's inputs when the selected Type
    // retains them. Accepted inputs already contain normalized defaults.
    if route.get("arguments").is_none()
        && route.get("target").is_some()
        && request.arguments.is_object()
    {
        route["arguments"] = request.arguments.clone();
    }
    if parent.is_none()
        && let Some(serving) = &request.serving
    {
        route["serving"] = json!(serving);
    }
    // ACC-037 forbids a repeat or grant lookup before access is established.
    // A restricted install still needs the repeat index for OPS-023.
    let existing = if v.reason.is_none() || restricted_install {
        key.as_ref().and_then(|key| {
            invocation_index(
                &t.state,
                &route["consumer"],
                &route["caller"],
                &route["target"],
                key,
            )
        })
    } else {
        None
    };
    let assignment = if v.reason.is_none() {
        let path = access::object_by_id(&t.state, &route["conduit"]);
        let assignment = path
            .filter(|p| p.get("assignment").is_some())
            .map(|p| p["revision"].clone());
        if let Some(old) = existing.map(|i| &t.state.invocations[i])
            && (assignment.is_some() || old.get("assignmentRevision").is_some())
            && (old["conduit"] != route["conduit"]
                || old.get("assignmentRevision") != assignment.as_ref())
        {
            v.reason = Some("refused");
            v.rules = vec!["ACC-001"];
        }
        if existing.is_none()
            && assignment.is_some()
            && let Err((reason, rule)) =
                crate::assignment::capacity(&t.state, &route["conduit"], &a.evidence.time)
        {
            v.reason = Some(reason);
            v.rules = vec![rule];
        }
        if route["operation"] == c.qualified("open.v1")
            && let Some(grant) =
                access::fixed_object(&t.state, &route["arguments"]["conduit"], "Conduit")
            && let Some((reason, rule)) =
                crate::assignment::opening(&t.state, grant, path, &a.evidence.time)
        {
            v.reason = Some(reason);
            v.rules = vec![rule];
        }
        assignment
    } else {
        None
    };
    // Access and its immediate ending must use the same schema diagnostic.
    let access_rule = || match v.rules[0] {
        "SCH-001" => source::schema_rule(invalid_fetch),
        rule => rule,
    };
    let mut access_data = route.clone();
    if !access_data.is_object() {
        access_data = json!({});
    }
    access_data.as_object_mut().unwrap().remove("filters");
    access_data["tool"] = json!(request.tool);
    access_data["permitted"] = json!(v.reason.is_none());
    if let Some(reason) = v.reason {
        access_data["reason"] = json!(reason);
        access_data["ruleId"] = json!(access_rule());
        access_data["dispatched"] = json!(false);
    }
    if access_data.get("caller").is_none()
        && let Ok(sender) = access::established(&t.state, &request.identity)
    {
        access_data["consumer"] = sender["id"].clone();
        if request.serving.is_none() {
            access_data["caller"] = sender["id"].clone();
        } else if let Some(parent) = request.serving.as_ref().and_then(|s| {
            t.state
                .invocations
                .iter()
                .find(|v| v["id"] == *s && v["target"] == sender["id"])
        }) {
            access_data["caller"] = parent["caller"].clone();
        }
    }
    request.identity.record_client(&t.state, &mut access_data);
    if access_data.get("caller").is_none() {
        access_data["identityStatus"] = json!(if matches!(
            request.identity,
            access::Identity::Unreadable
        ) {
            "unreadable"
        } else {
            "not-established"
        });
    }
    if let Some(key) = &key {
        access_data["idempotencyKey"] = json!(key);
    }
    // An undispatched ending has no invocation to enrich it: carry its identity
    // and supplied key directly from this request (REC-002).
    if !route.is_object() {
        route = json!({});
    }
    for field in [
        "caller",
        "client",
        "consumer",
        "identityStatus",
        "idempotencyKey",
    ] {
        if let Some(value) = access_data.get(field) {
            route[field] = value.clone();
        }
    }
    if v.reason == Some("refused") {
        access_data["refusalTier"] =
            json!(crate::explain::tier(&t.state, &rejection_route(&route), c)?);
    }
    record(t, a, c, "access-decision", access_data)?;
    let access_record_id = t
        .records
        .last()
        .and_then(|record| record["id"].as_str())
        .ok_or("access record has no ID")?
        .to_owned();
    let mut access_rules = v.rules.clone();
    access_rules.extend(["REC-001", "REC-002", "SEC-004"]);
    t.decisions.push(decision(
        "request-access",
        &access_rules,
        &[],
        json!({"permitted":v.reason.is_none()}),
        vec![],
    ));
    if let Some(reason) = v.reason
        && !restricted_install
    {
        crate::placement::missing(t, a, c, &route)?;
        let rule = access_rule();
        if rule == "SUB-005" {
            let mut diagnostics: Vec<_> = access::sectioned_wire_items(&request.arguments)
                .map(|index| json!({
                    "ruleId": rule, "level": "error",
                    "message": {"text": format!("documents[{index}]: the register.v1 wire accepts framed documents only")},
                    "locations": [{"logicalLocations": [{"fullyQualifiedName": format!("/documents/{index}")}]}],
                }))
                .collect();
            if !v.independent_schema_failures.is_empty() {
                let generic = crate::explain::diagnostic(
                    &t.state,
                    &rejection_route(&route),
                    c,
                    reason,
                    "OPS-033",
                )?;
                for pointer in &v.independent_schema_failures {
                    let mut diagnostic = generic.clone();
                    diagnostic["locations"] =
                        json!([{"logicalLocations":[{"fullyQualifiedName":pointer}]}]);
                    diagnostics.push(diagnostic);
                }
            }
            return reject_diagnostics(
                t,
                a,
                c,
                &route,
                reason,
                rule,
                None,
                None,
                Some(json!(diagnostics)),
            );
        }
        if let Some(location) = v.registration_location {
            let mut diagnostic =
                crate::explain::diagnostic(&t.state, &rejection_route(&route), c, reason, rule)?;
            if rule == "FST-006"
                && let Some(template) = request.arguments.pointer(&location).and_then(Value::as_str)
            {
                diagnostic["message"]["text"] = json!(format!(
                    "Registration is invalid under FST-006. Only first start makes objects from {template}; remove this document or make the object from another template."
                ));
            }
            diagnostic["locations"] =
                json!([{"logicalLocations":[{"fullyQualifiedName":location}]}]);
            return reject_diagnostics(
                t,
                a,
                c,
                &route,
                reason,
                rule,
                None,
                None,
                Some(json!([diagnostic])),
            );
        }
        return reject(t, a, c, &route, reason, rule, None, v.restriction.as_ref());
    }
    if request.sign_in_return.is_some() && route["operation"] != c.qualified("sign-in.v1") {
        let target = access::object(&t.state, &route["target"]).ok_or("missing target")?;
        let kind = target["kind"].as_str().ok_or("target has no kind")?;
        let name = target["name"].as_str().ok_or("target has no name")?;
        let tool = route["tool"].as_str().ok_or("route has no tool")?;
        let key = mark(c, "signInReturn");
        let text = format!(
            "{tool} reports invalid under PND-013 for {kind}/{name}: {key} is a return only on a retry of sign-in.v1 whose requestState IFC-049 accepts, so this request carries none; its value was not read, kept or passed on."
        );
        t.decisions.push(decision(
            "refuse-sign-in-return",
            &["PND-013", "PND-014", "OPS-023"],
            &[],
            json!({}),
            vec![],
        ));
        return reject_diagnostics(
            t,
            a,
            c,
            &route,
            "invalid",
            "PND-013",
            None,
            None,
            Some(json!([{"ruleId":"PND-013","level":"error","message":{"text":text}}])),
        );
    }
    let target = crate::registration::publication_object(
        access::object(&t.state, &route["target"]).ok_or("missing target")?,
        c,
    )?;
    let operation = route["operation"]
        .as_str()
        .ok_or("missing operation")?
        .to_owned();
    let op = operation.as_str();
    let (_, _, contract) = schemas::operation(&target, op, &c.core_package)?;
    // LIF-031 and IFC-049 apply to each sign-in request, including keyed repeats.
    if op == c.qualified("sign-in.v1")
        && (route["arguments"]["object"].get("id").is_some()
            || !sign_in::declares_url_elicitation(request))
        && let Some(rejection) = sign_in::preflight(&t.state, &route, request, &a.evidence.time, c)?
    {
        return reject_preflight(t, a, c, &route, rejection);
    }
    // LGN-002 / OPS-023: a forbidden lever pair is invalid before a keyed conflict.
    if let Some(text) = crate::registration::guard_control_pair(
        &target,
        &contract,
        &request.arguments,
        &route["arguments"],
        c,
    )? {
        return reject_diagnostics(
            t,
            a,
            c,
            &route,
            "invalid",
            "LGN-002",
            None,
            None,
            Some(json!([{"ruleId":"LGN-002","level":"error","message":{"text":text}}])),
        );
    }
    // OPS-023: an unsupported answer is invalid even if the key conflicts.
    // Defer PND-003 conflict so a matching repeat can return its retained outcome.
    let answer = op == c.qualified("answer.v1");
    let mut values = Vec::new();
    let answer_conflict = if answer {
        match crate::records::preflight(&t.state, &route, c, a, &mut values)? {
            Some(rejection) if rejection.reason == "invalid" => {
                return reject_preflight(t, a, c, &route, rejection);
            }
            rejection => rejection,
        }
    } else {
        None
    };
    // ACC-055 and ACC-056 have already been checked. All invalid
    // reconciliation inputs precede even a conflicting key (OPS-023).
    let reconcile = if op == c.qualified("reconcile.v1") {
        let args = &route["arguments"];
        if args["occurred"] == false
            || args["checked"]
                .as_str()
                .is_some_and(|s| s.trim().is_empty())
        {
            return reject(t, a, c, &route, "invalid", "OPS-014", None, None);
        }
        let Some(i) = t
            .state
            .invocations
            .iter()
            .position(|v| v["id"] == args["invocation"])
        else {
            return reject(t, a, c, &route, "invalid", "OPS-029", None, None);
        };
        Some(i)
    } else {
        None
    };
    let digest = packages::bytes_digest(
        &serde_json_canonicalizer::to_vec(&json!({"operation":op,"arguments":route["arguments"]}))
            .map_err(|e| e.to_string())?,
    );
    let previous = existing.map(|i| t.state.invocations[i].clone());
    let filtered = route["filters"].as_array().is_some_and(|f| !f.is_empty());
    let redispatch = previous.as_ref().is_some_and(|old| {
        old["state"] == "failed"
            || old["state"] == "unknown"
                && assignment.is_none()
                && old["plain"] != true
                && contract["spec"]["deduplicates"] == true
            || old["state"] == "succeeded" && filtered && read_only(&contract["spec"])
    });
    let changed_key = previous.as_ref().is_some_and(|old| old["digest"] != digest);
    let repeat_conflict = previous.as_ref().and_then(|old| {
        if changed_key {
            Some("OPS-010")
        } else if old["state"] == "in-progress" {
            Some("OPS-032")
        } else if old["state"] == "succeeded"
            && !redispatch
            && old["needs_result"] == true
            && (filtered || old.get("retained").is_none())
        {
            Some("OPS-034")
        } else {
            None
        }
    });
    let mut installation = None;
    let mut needs_archive = None;
    // An exact retained repeat has no new catalog trial. On a new attempt,
    // collect source, archive, key and availability findings before choosing.
    // No phase can authorize I/O merely by reporting missing bytes.
    let availability = |state: &State| {
        access::evaluate_keyed(
            state,
            &access::PublicationView::new(state, c),
            request,
            c,
            false,
            key.as_deref(),
        )
    };
    let mut install_availability = None;
    if op == c.qualified("install.v1") {
        use explain::Rejection;
        let available = availability(&t.state)?;
        let mut candidates = Vec::new();
        if let Some(reason) = available.reason {
            candidates.push(Rejection::new(reason, available.rules[0]));
        }
        install_availability = Some(available);
        if invalid_fetch {
            candidates.push(Rejection::new("invalid", "PKG-023"));
        }
        if let Some(rule) = repeat_conflict {
            candidates.push(Rejection::new("conflict", rule));
        }
        let mut trial_decisions = Vec::new();
        let mut selected = Ok(None);
        if previous.is_none() || changed_key || redispatch {
            let mut evidence = archive;
            if let source::Exchange::Reviewed(preview) = exchange {
                if !source::installed(&t.state, &route["arguments"]) {
                    evidence = preview.evidence(&t.state, request, key.as_deref(), &route, c)?;
                }
            } else if !matches!(exchange, source::Exchange::Resume(..))
                && !source::installed(&t.state, &route["arguments"])
            {
                // A reply never selects a new route. Supplied evidence needs
                // a direct source. Otherwise defer claim errors until fetch.
                selected = source::select(&t.state, &route["arguments"], &route["caller"], c);
                match &selected {
                    Ok(None) => {
                        candidates.push(Rejection::new("invalid", "PKG-023"));
                        evidence = None;
                    }
                    Ok(Some(source::Route::Provider { .. })) if evidence.is_some() => {
                        return Err(
                            "A claimed scheme requires attributed provider evidence (PRV-017)."
                                .into(),
                        );
                    }
                    Err(error) if evidence.is_some() => return Err(error.clone()),
                    _ => {}
                }
            }
            let (trial, rejection) = install_trial(&t.state, &route["arguments"], evidence, c)?;
            if let Some(r) = rejection {
                trial_decisions = trial.decisions;
                candidates.push(r);
            } else {
                installation = Some(trial);
            }
        }
        if let Some(r) = source::choose(candidates) {
            match r.rule.as_str() {
                // Use the ordinary repeat and availability paths below.
                // They also handle invocation links and restriction details.
                "OPS-010" | "OPS-032" | "OPS-034" => {}
                "PKG-024" => needs_archive = Some((trial_decisions, selected)),
                "PKG-023" => return reject_preflight(t, a, c, &route, r),
                _ if r.reason == "unavailable" => {}
                _ => {
                    t.decisions.extend(trial_decisions);
                    return reject_preflight(t, a, c, &route, r);
                }
            }
        }
    }
    if let Some(old) = &previous {
        let id = &old["id"];
        if !changed_key {
            link_access(t, id, None);
        }
        if let Some(rule) = repeat_conflict {
            // OPS-023: a different request cannot reuse this key. An invalid
            // Resource selector takes precedence. Never resolve a kept repeat.
            if changed_key
                && op == c.qualified("purge.v1")
                && route["arguments"].get("resourceId").is_some()
                && let Some(rejection) =
                    crate::records::preflight(&t.state, &route, c, a, &mut values)?
                && rejection.reason == "invalid"
            {
                return reject_preflight(t, a, c, &route, rejection);
            }
            if rule == "OPS-032" && old.get("guard_wait").is_some() {
                return reject_diagnostics(
                    t,
                    a,
                    c,
                    &route,
                    "conflict",
                    "LGN-006",
                    Some(id),
                    None,
                    Some(
                        json!([{"ruleId":"LGN-006","level":"error","message":{"text":
                        "The earlier call with this key waits for its login's guard report; nothing was dispatched for this request, and the earlier call's reply gives its result."}}]),
                    ),
                );
            }
            return reject(
                t,
                a,
                c,
                &route,
                "conflict",
                rule,
                if rule == "OPS-010" { None } else { Some(id) },
                None,
            );
        }
    }
    // Decide only after authority, selector and repeat identity. No
    // challenge or new invocation can bypass an unresolved erasure.
    if op == c.qualified("purge.v1")
        && let Some(subject) = route["arguments"].get("resourceId")
    {
        let conflict = if previous
            .as_ref()
            .is_some_and(|old| old["erasureSuperseded"] == true)
        {
            Some(("OPS-012", crate::cleanup::SUPERSEDED_ERASURE))
        } else if (previous.is_none() || redispatch)
            && t.state.invocations.iter().any(|v| {
                v["state"] == "unknown"
                    && v.get("erasure").is_some()
                    && v["object"] == *subject
                    && previous.as_ref().is_none_or(|old| old["id"] != v["id"])
            })
        {
            Some(("OPS-012", crate::cleanup::UNKNOWN_ERASURE))
        } else if let Some(old) = &previous
            && old["state"] == "succeeded"
            && old.get("erasure").is_some()
            && old.get("purgeTombstone").is_none()
            && access::object_by_id(&t.state, subject)
                .is_some_and(|o| crate::retirement::data(&t.state, o).is_some())
        {
            Some(("LIF-035", crate::cleanup::UNPROVED_ERASURE))
        } else {
            None
        };
        if let Some((rule, text)) = conflict {
            return reject_diagnostics(
                t,
                a,
                c,
                &route,
                "conflict",
                rule,
                previous.as_ref().map(|v| &v["id"]),
                None,
                Some(json!([{
                    "ruleId":rule,"level":"error","message":{"text":text}
                }])),
            );
        }
    }
    if (previous.is_none() || redispatch)
        && let Some((reason, rule)) = crate::lifecycle::preflight(&t.state, &route, c)?
    {
        reject(t, a, c, &route, reason, rule, None, None)?;
        if rule == "LIF-041"
            && let Some(o) =
                access::fixed_object(&t.state, &route["arguments"]["conduit"], "Conduit")
            && let Some(stone) = crate::inventory::matching(&t.state, o)
        {
            t.reply["structuredContent"]["diagnostics"] = json!([crate::inventory::diagnostic(
                &t.state,
                &route["caller"],
                stone,
                c
            )]);
        }
        if let Some(message) = crate::retirement::blocking_diagnostic(&t.state, &route, rule) {
            let text = &mut t.reply["structuredContent"]["diagnostics"][0]["message"]["text"];
            *text = if rule == "MCH-006" {
                json!(format!(
                    "{} {message} Remove or unregister the placed objects and retire or unregister the guests first.",
                    text.as_str().unwrap_or_default()
                ))
            } else {
                json!(message)
            };
        }
        return Ok(());
    }
    if previous.is_none() || redispatch {
        let rejection = if answer {
            answer_conflict
        } else {
            crate::records::preflight(&t.state, &route, c, a, &mut values)?
        };
        if let Some(rejection) = rejection {
            return reject_preflight(t, a, c, &route, rejection);
        }
    }
    // records::preflight already applies REV-014 to in-progress management
    // work on this subject. Only a retry must match a previous binding.
    if redispatch
        && op == c.qualified("purge.v1")
        && let Some(id) = route["arguments"].get("resourceId")
        && let Some(old) = &previous
        && access::object_by_id(&t.state, id)
            .and_then(|o| crate::cleanup::binding(&t.state, c, o, None))
            .is_none_or(|binding| !crate::cleanup::same_storage(&old["erasure"], &binding))
    {
        return reject(t, a, c, &route, "unavailable", "LIF-035", None, None);
    }
    if (previous.is_none() || redispatch)
        && let Some(rejection) = sign_in::preflight(&t.state, &route, request, &a.evidence.time, c)?
    {
        return reject_preflight(t, a, c, &route, rejection);
    }
    // OPS-023: after authority/schema, decide reconciliation's invalid/conflict
    // before ordinary unavailability. A kept repeat performs no new reconciliation.
    let reconciled = if let Some(i) = reconcile.filter(|_| previous.is_none() || redispatch) {
        if t.state.invocations[i]["state"] != "unknown" {
            return reject(t, a, c, &route, "conflict", "OPS-030", None, None);
        }
        let old = &t.state.invocations[i];
        if ["set-up.v1", "retire.v1", "open.v1", "close.v1"]
            .iter()
            .any(|op| old["operation"] == c.qualified(op))
            && crate::lifecycle::busy(&t.state, old.get("object").unwrap_or(&old["target"]), None)
        {
            return reject(t, a, c, &route, "conflict", "REV-014", None, None);
        }
        Some(i)
    } else {
        None
    };
    // OPS-023 puts ordinary unavailability after conflicts, including the repeat index.
    let store_read = match crate::records::store_read(&t.state, &route, c) {
        Ok(read) => read,
        Err(rejection) => return reject_preflight(t, a, c, &route, rejection),
    };
    let available = match install_availability {
        Some(available) => available,
        None => availability(&t.state)?,
    };
    if let Some(reason) = available.reason {
        return reject(
            t,
            a,
            c,
            &route,
            reason,
            available.rules[0],
            None,
            available.restriction.as_ref(),
        );
    }
    if let Some(old) = &previous
        && !redispatch
    {
        let outcome = old["state"].as_str().ok_or("invalid invocation state")?;
        t.reply = ended_reply(c, old, &contract, outcome);
        if old["sign_in_wait"]["meta"].is_object() {
            t.reply["_meta"][mark(c, "signInLogin")] = old["sign_in_wait"]["meta"].clone();
        }
        t.decisions.push(decision(
            "answer-repeat",
            &[
                "OPS-008", "OPS-009", "OPS-012", "OPS-013", "OPS-018", "IFC-025", "ACC-036",
            ],
            &["DL10"],
            json!({"invocation":old["id"]}),
            vec![],
        ));
        return end(t, a, c, &route, Some(outcome), None, Some(&old["id"]));
    }
    // CNF-010: a store without active trust cannot verify hardware approval.
    // A retained reply above performs no new erasure.
    if op == c.qualified("purge.v1") && !matches!(t.state.trust, crate::authority::Trust::Active(_))
    {
        return reject(t, a, c, &route, "unavailable", "CNF-010", None, None);
    }
    if redispatch
        && assignment.is_some()
        && let Err((reason, rule)) =
            crate::assignment::capacity(&t.state, &route["conduit"], &a.evidence.time)
    {
        return reject(t, a, c, &route, reason, rule, None, None);
    }
    // Bind the signature and the reply to the same unpublished, digest-checked trial.
    let destructive = if let Some(trial) = &installation {
        let args = &route["arguments"];
        let package = trial
            .state
            .installed_packages
            .iter()
            .chain(&t.state.installed_packages)
            .map(|p| &p.package)
            .chain(&t.state.preinstalled_snapshots)
            .find(|p| {
                p.address == args["address"]
                    && p.digest == args["digest"]
                    && packages::version_equal(
                        &p.version,
                        args["version"].as_str().unwrap_or_default(),
                    )
            })
            .ok_or("CTR-002: installed package has no snapshot")?;
        packages::destructive_operations(&package.project)
    } else {
        Vec::new()
    };
    // A retained completion consumes nothing. Every new dispatch, including
    // an onward call or retry, uses the current installed contract here.
    use crate::confirmation::Resolution;
    let mut approved_part = None;
    let guest = crate::admission::handles(op, c);
    if guest && (!matches!(t.state.trust, crate::authority::Trust::Active(_)) || parent.is_some()) {
        return reject(t, a, c, &route, "refused", "CNF-001", None, None);
    }
    if matches!(t.state.trust, crate::authority::Trust::Active(_))
        && (op == c.qualified("admit-client.v1") || op == c.qualified("remove-client.v1"))
    {
        return reject(t, a, c, &route, "refused", "CNF-001", None, None);
    }
    let mut admission = None;
    let signed = if needs_archive.is_some() {
        // No installation dispatch yet. Resume with verified bytes before review.
        None
    } else {
        match crate::confirmation::resolve(
            &t.state,
            c,
            &route,
            &contract,
            key.as_deref(),
            &values,
            &a.evidence.time,
        )? {
            Resolution::Rejected(rejection) => return reject_preflight(t, a, c, &route, rejection),
            Resolution::Unsigned if guest => {
                return reject(t, a, c, &route, "refused", "CNF-001", None, None);
            }
            Resolution::Unsigned => None,
            Resolution::Signed(mut plan) => {
                if installation.is_some() {
                    plan.terms["constraints"]["destructiveOperations"] = json!(destructive);
                }
                if let Some((setup, Some(approved))) = part
                    && op == c.qualified("open.v1")
                    && approved == &plan.terms
                {
                    // The parent spent the one approval in this transition. The
                    // normal access checks and the freshly resolved terms must agree.
                    approved_part = Some(setup);
                    None
                } else {
                    let proof = match review {
                        Some(r) if parent.is_none() => (r.verify)(&t.state, &plan)?,
                        _ => None,
                    };
                    let Some(proof) =
                        proof.filter(|p| crate::confirmation::eligible(&t.state, &plan, p))
                    else {
                        return reject(t, a, c, &route, "refused", "CNF-001", None, None);
                    };
                    if guest {
                        match crate::admission::authorize(
                            &mut t.state,
                            &route,
                            &proof,
                            &a.evidence.time,
                            c,
                        ) {
                            Ok(approved) => admission = Some(approved),
                            Err(r) => {
                                return reject_diagnostics(
                                    t,
                                    a,
                                    c,
                                    &route,
                                    r.reason,
                                    r.rule,
                                    None,
                                    None,
                                    Some(
                                        json!([{"level":"error","ruleId":r.rule,"message":{"text":r.message}}]),
                                    ),
                                );
                            }
                        }
                    }
                    Some((plan, proof))
                }
            }
        }
    };
    if hold_before_dispatch(t, a, c, &target, &contract, &mut route, &access_record_id)? {
        return Ok(());
    }
    if let Some(hold) = crate::exclusion::check(
        &t.state,
        &target,
        &contract,
        op,
        &route["caller"],
        &route["serving"],
        c,
    )? {
        t.decisions.push(decision(
            "hold-for-turn-exclusion",
            &["PND-018", "OPS-023", "IFC-025"],
            &[],
            json!({"invocations":hold.invocations}),
            vec![],
        ));
        return reject_diagnostics(
            t,
            a,
            c,
            &route,
            "unavailable",
            "PND-018",
            None,
            None,
            Some(json!([hold.diagnostic])),
        );
    }

    if let Some((decisions, selected)) = needs_archive {
        if let Some(selected) = selected?
            && let source::Exchange::Decide(plan) = exchange
        {
            *plan = Some(source::begin(t, a, c, request, key, selected)?);
            return Ok(());
        }
        t.decisions.extend(decisions);
        return reject(t, a, c, &route, "unavailable", "PKG-024", None, None);
    }
    let id = match &previous {
        Some(p) => p["id"].clone(),
        None => json!(a.next(&mut t.state)?),
    };
    // These controller operations are offered through the management
    // capabilities even when the target Type has no implementation slot.
    // ACC-033 has already checked the operation, caller and target.
    let mut implementation = target["resolved_implementations"][op].clone();
    if implementation.is_null() && (guest || answer || op == c.qualified("sign-in.v1")) {
        implementation = json!({"source":"controller"});
    }
    if implementation.is_null() {
        return Err("missing selected implementation".into());
    }
    if implementation["source"] == "controller"
        && reconcile.is_none()
        && !guest
        && !crate::lifecycle::handles(op, c)
        && !crate::records::handles(op, c)
        && op != c.qualified("install.v1")
        && op != c.qualified("sign-in.v1")
    {
        return Err("controller operation belongs to its lifecycle or records transition".into());
    }
    let plain = implementation["item"]["plain"] == true;
    let attempt = previous
        .as_ref()
        .and_then(|v| v["attempt"].as_u64())
        .unwrap_or(0)
        .checked_add(1)
        .ok_or("OPS-024: attempt count exhausted")?;
    let mut invocation = json!({"id":id,"key":key,"sender":route["consumer"],"caller":route["caller"],"target":route["target"],"conduit":route["conduit"],"operation":op,"arguments":route["arguments"],"digest":digest,"filters":route["filters"],"state":"in-progress","plain":plain,"contract":contract,"held_target":target,"implementation":implementation,"needs_result":plain || contract["spec"].get("outputSchema").is_some(),"attempt":attempt,"wire_retried":false,"config":target["config"],"revision":target["revision"]});
    if let Some(revision) = assignment {
        invocation["assignmentRevision"] = revision;
        invocation["assignmentTool"] = json!(request.tool);
    }
    let mut approved_open = None;
    if let Some((plan, proof)) = signed {
        if op == c.qualified("purge.v1")
            && let Some(subject) = route["arguments"].get("resourceId")
        {
            invocation["object"] = subject.clone();
            invocation["management"] = json!(true);
            invocation["erasure"] = plan.terms["parts"][0].clone();
            invocation["erasureEpoch"] = json!(t.state.epoch()?);
        }
        let record = crate::confirmation::spend(&mut t.state, &plan, proof, &id, &a.evidence.time)?;
        invocation["approvalId"] = record["approvalId"].clone();
        invocation["approvalRecord"] = record;
        if op == c.qualified("set-up.v1") {
            approved_open = plan.terms["parts"].get(0).cloned();
        }
    } else if let Some(setup) = approved_part {
        invocation["approvalId"] = setup["approvalId"].clone();
        invocation["approvalRecord"] = setup["approvalRecord"].clone();
    }
    if installation.is_some() {
        // The keyed digest binds the entire input. No replay needs the source URL.
        invocation["arguments"]
            .as_object_mut()
            .unwrap()
            .remove("fetch");
    }
    if let Some(client) = route.get("client").filter(|client| !client.is_null()) {
        invocation["client"] = client.clone();
    }
    if let Some(changes) = contract["spec"]["changes"].as_object() {
        invocation["control_sent"] = json!(false);
        invocation["control_inputs"] = json!(
            changes
                .keys()
                .filter(|name| request.arguments.get(*name).is_some())
                .collect::<Vec<_>>()
        );
    }
    if op == c.qualified("sign-in.v1")
        && let Some(login) = request
            .sign_in_login
            .as_ref()
            .and_then(|v| v["name"].as_str())
    {
        invocation["asked_login"] = json!(login);
    }
    // Keep only the caller's spelling in outcome diagnostics.
    let tool = &request.tool;
    let subject =
        if let Some(reference) = named_reference(&route["operation"], &request.arguments, c) {
            format!("{reference} via tool {tool}")
        } else {
            format!("tool {tool}")
        };
    invocation["named_subject"] = json!(subject);
    if contract["spec"]["startsModelWork"] == true && crate::login_resource::id(&target).is_some() {
        invocation["login_request_record"] = json!(access_record_id);
        if let Some(path) = access::object_by_id(&t.state, &route["conduit"]) {
            invocation["grant_revision"] = path["revision"].clone();
        }
    }
    if ["open.v1", "close.v1"]
        .iter()
        .any(|name| *op == c.qualified(name))
        && let Some(subject) =
            access::fixed_object(&t.state, &route["arguments"]["conduit"], "Conduit")
    {
        let mut held = json!({"object":{"kind":"Conduit"},"target":crate::inventory::endpoint(&t.state,&subject["target"])});
        crate::grants::describe(subject, &mut held);
        if let Some(b) = access::bound(subject, c) {
            held["bound"] = b.clone();
        }
        invocation["access_subject"] = held;
    }
    let related = referenced_objects(&t.state, &target, op, &route["arguments"], c)?;
    if !related.is_empty() {
        invocation["input_objects"] = json!(related);
    }
    if let Some(serving) = &request.serving {
        invocation["serving"] = json!(serving);
    }
    if let Some(parent) = parent {
        invocation["sender"] = parent["sender"].clone();
        invocation["setup_parent"] = parent["id"].clone();
        if let Some(serving) = &request.serving {
            // A part belongs to its setup, while its access travels as the sender's request.
            invocation["authorization_serving"] = json!(serving);
        }
        invocation["serving"] = parent["id"].clone();
        invocation["caller"] = parent["caller"].clone();
        invocation["filters"] = parent["filters"].clone();
    }
    if op == c.qualified("open.v1") {
        invocation["opening_provenance"] = crate::inventory::provenance(&t.state, &invocation, c)?;
    }
    if let Some(old) = previous {
        if let Some(notices) = old.get("notices") {
            invocation["notices"] = notices.clone();
        }
        if let Some(order) = old.get("control_dispatched") {
            // Until discovery completes, the earlier attempt is the latest dispatch.
            invocation["control_dispatched"] = order.clone();
        }
        invocation["previous"] = old;
    }
    let retried = if op == c.qualified("set-up.v1") {
        let last = t
            .state
            .invocations
            .iter()
            .filter_map(|v| v["dispatched"].as_u64())
            .max()
            .unwrap_or(0);
        let dispatched = last
            .checked_add(1)
            .ok_or("setup dispatch order exhausted")?;
        invocation["dispatched"] = json!(dispatched);
        // The object lifecycle sets up, at a redispatch too: a reused name names the replacement.
        access::object(&t.state, &route["arguments"]["object"])
            .cloned()
            .and_then(|subject| {
                pending::answer_before_change(
                    &mut t.state,
                    &mut t.feed,
                    &subject,
                    &a.evidence.time,
                    "retried",
                    &invocation,
                    c,
                )
            })
    } else {
        None
    };
    let i = if let Some(i) = existing {
        t.state.invocations[i] = invocation.clone();
        i
    } else {
        t.state.invocations.push(invocation.clone());
        t.state.invocations.len() - 1
    };
    let discover = !plain
        && !guest
        && reconciled.is_none()
        && installation.is_none()
        && !crate::records::handles(op, c)
        && !crate::lifecycle::handles(op, c)
        && op != c.qualified("sign-in.v1");
    link_access(t, &id, discover.then_some(&invocation["attempt"]));
    if crate::guard_ask::wait(t, a, c, i, &route)? {
        // A delayed dispatch correlates with this one permitted decision by attempt,
        // including a plain call, whose ordinary dispatch is in the same transition.
        link_access(t, &id, Some(&invocation["attempt"]));
        return Ok(());
    }
    let mut data = json!({"target":route["target"],"caller":route["caller"],"consumer":route["consumer"],"conduit":route["conduit"],"operation":op,"invocation":id,"attempt":invocation["attempt"]});
    if let Some(action) = &retried {
        data["pendingAction"] = json!([action["id"]]);
    }
    if !discover {
        order_control_dispatch(&mut t.state, i)?;
        if !record_dispatch(t, a, c, i, data)? {
            return Ok(());
        }
    }
    if let Some(action) = retried {
        pending::record_answer(t, a, c, &action)?;
        t.decisions.push(decision(
            "answer-setup-retried",
            &["PND-003", "PND-006", "PND-012"],
            &["DL19"],
            json!({"action":action["id"]}),
            vec![],
        ));
    }
    t.decisions.push(decision(
        if discover {
            "prepare-invocation-discovery"
        } else {
            "dispatch-invocation"
        },
        &[
            "OPS-008", "OPS-010", "OPS-011", "OPS-012", "OPS-024", "OPS-025", "OPS-026", "OPS-018",
            "IMP-007", "IFC-001", "IFC-007", "REC-002",
        ],
        &["DL2"],
        json!({"invocation":id}),
        vec![],
    ));
    if let Some(approved) = admission {
        crate::admission::finish(t, a, c, &invocation, approved)?;
        t.decisions.push(decision(
            "answer-guest-admission",
            &[
                "MCH-018", "MCH-022", "MCH-026", "PND-003", "PND-012", "CNF-001", "REC-007",
            ],
            &[],
            json!({"action":route["arguments"]["action"]}),
            vec![],
        ));
        finish(t, a, c, i, "succeeded", json!({}), json!([]), None)?;
    } else if let Some(reconciled) = reconciled {
        let args = &route["arguments"];
        t.state.invocations[reconciled]["state"] = json!("succeeded");
        let previous_end = t.state.invocations[reconciled].as_object_mut().unwrap();
        previous_end.remove("retained");
        if let Some(cause) = previous_end.remove("cause")
            && previous_end["operation"] == c.qualified("set-up.v1")
        {
            // Older setups have only the reply's cause. Preserve it for action evidence.
            previous_end.entry("setup_cause").or_insert(cause);
        }
        record(
            t,
            a,
            c,
            "invocation-ended",
            json!({"target":t.state.invocations[reconciled]["target"],"attempt":t.state.invocations[reconciled]["attempt"],"invocation":args["invocation"],"outcome":"succeeded","actor":route["consumer"],"checked":args["checked"],"reconciled":true}),
        )?;
        let mut rules = vec!["OPS-014", "OPS-030", "ACC-033"];
        if crate::revisions::is_control(&t.state.invocations[reconciled]["contract"]["spec"]) {
            t.state.invocations[reconciled]["reconciled_control"] = json!(true);
            rules.push("REV-010");
        }
        t.decisions.push(decision(
            "reconcile-checked-effect",
            &rules,
            &[],
            json!({"checked":args["checked"]}),
            vec![],
        ));
        // LIF-028: the original outcome is the entire change for an open
        // or a setup. Never install the proposed grant or its provenance.
        let original = &t.state.invocations[reconciled];
        let mut content = json!([]);
        if original["operation"] == c.qualified("retire.v1")
            || original["operation"] == c.qualified("close.v1")
        {
            let object = original["object"].clone();
            if let Some(row) = crate::instances::by_id(&t.state, &original["instance"])
                .filter(|r| r.key.object == object)
            {
                let key = row.key.clone();
                crate::instances::append(t, &key, crate::instances::Event::Reconciled)?;
            }
            if access::object_by_id(&t.state, &object).is_some() {
                crate::retirement::confirm(t, a, c, i, &object)?;
                content = crate::retirement::confirmation(&t.state, &object);
            }
        }
        compact_ended_invocation(&mut t.state.invocations[reconciled], c);
        finish(t, a, c, i, "succeeded", json!({}), content, None)?;
    } else if let Some(trial) = installation {
        if let Some(inputs) = crate::client_ids::confirmation_inputs(&route["arguments"])
            && let Some(access) = t.records.iter_mut().rev().find(|record| {
                record["type"] == "access-decision" && record["data"]["invocation"] == id
            })
        {
            access["data"]["inputs"] = inputs;
            if let Some(stored) = t
                .state
                .records
                .iter_mut()
                .find(|record| record["id"] == access["id"])
            {
                *stored = access.clone();
            }
        }
        t.state
            .installed_packages
            .extend(trial.state.installed_packages);
        let args = &route["arguments"];
        let package = t
            .state
            .installed_packages
            .iter()
            .map(|p| &p.package)
            .chain(&t.state.preinstalled_snapshots)
            .find(|p| {
                p.address == args["address"]
                    && packages::version_equal(&p.version, args["version"].as_str().unwrap_or(""))
                    && p.digest == args["digest"]
            })
            .ok_or("Installed package missing at the requested version and digest (CTR-002)")?;
        let mut installed = json!({
            "diagnostics":trial.reply["diagnostics"],
            "destructiveOperations": destructive
        });
        let logins: Vec<_> = package
            .project
            .documents
            .iter()
            .filter(|doc| doc["kind"] == "Type")
            .filter_map(|doc| {
                let name = doc["metadata"]["name"].as_str()?;
                let logins = doc["spec"]["signIn"].get("logins")?;
                Some(json!({"type":format!("{}#{name}",package.address),"logins":logins}))
            })
            .collect();
        if !logins.is_empty() {
            installed["logins"] = Value::Array(logins);
        }
        t.decisions.extend(trial.decisions);
        if trial.reply["changed"] != false {
            record(
                t,
                a,
                c,
                "object-change",
                json!({"action":"package-installed","target":route["target"],"invocation":id,"address":route["arguments"]["address"],"version":route["arguments"]["version"],"digest":route["arguments"]["digest"]}),
            )?;
        }
        finish(t, a, c, i, "succeeded", installed, json!([]), None)?;
    } else if crate::records::handles(op, c) {
        crate::records::execute(t, a, c, i, store_read)?;
    } else if crate::lifecycle::handles(op, c) {
        crate::lifecycle::execute(t, a, c, i, approved_open.as_ref())?;
    } else if op == c.qualified("sign-in.v1") {
        crate::sign_in::begin(t, a, c, i)?;
    } else {
        let call = if discover {
            t.state.invocations[i]["discovery"] = json!("pending");
            discovery_intent(&invocation, c)
        } else {
            intent(&invocation, &t.state, c)?
        };
        t.external_intents.push(call);
        t.reply = json!({"pending":true,"invocation":id,"attempt":invocation["attempt"]});
        crate::exclusion::dispatched(&mut t.state, i);
    }
    Ok(())
}

/// IFC-022/CLT-003: a permitted request waiting on a prerequisite has not
/// dispatched yet. The guard must still hold when that prerequisite ends.
pub(crate) fn refuse_revoked_client(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
) -> Result<bool> {
    let v = t.state.invocations[i].clone();
    let Some(client) = v.get("client").filter(|client| !client.is_null()) else {
        return Ok(false);
    };
    let identity = access::Identity::Object {
        id: v["sender"]
            .as_str()
            .ok_or("client invocation has no sender")?
            .into(),
        client: Some(
            serde_json::from_value(client.clone()).map_err(|_| "invalid invocation client")?,
        ),
    };
    if identity.is_current(&t.state) {
        return Ok(false);
    }
    // A waiting request has no current client. A dispatch correction must
    // still attribute the original debit, even after client removal.
    let mut route = json!({"invocation":v["id"],"attempt":v["attempt"],
        "operation":v["operation"],"identityStatus":"not-established","dispatched":false});
    if dispatch_reserved(&v) {
        route = recorded_route(&v);
        route["identityStatus"] = json!("not-established");
        route["dispatched"] = json!(false);
        crate::assignment::unsent(&mut t.state, &v, &mut route)?;
    }
    reject(t, a, c, &route, "refused", "IFC-022", None, None)?;
    fault_reply(t, &v)?;
    if let Some(restored) = restore_or_remove_invocation(&mut t.state, i, &v) {
        compact_ended_invocation(&mut t.state.invocations[restored], c);
    }
    Ok(true)
}

/// LGN-006: the same prepared invocation, after its wait and dispatch check.
pub(crate) fn dispatch_waiting(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
) -> Result<()> {
    if refuse_revoked_client(t, a, c, i)? {
        return Ok(());
    }
    let v = &mut t.state.invocations[i];
    v.as_object_mut().unwrap().remove("guard_wait");
    v.as_object_mut().unwrap().remove("discovery");
    if v["plain"] == true {
        v.as_object_mut().unwrap().remove("guard_tool");
    }
    if v["plain"] != true {
        v["discovery"] = json!("pending");
    }
    let v = v.clone();
    if v["plain"] == true {
        order_control_dispatch(&mut t.state, i)?;
        if !record_dispatch(t, a, c, i, recorded_route(&v))? {
            return Ok(());
        }
        t.external_intents.push(intent(&v, &t.state, c)?);
    } else {
        t.external_intents.push(discovery_intent(&v, c));
    }
    Ok(())
}

pub(crate) fn reject_waiting(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    message: &str,
) -> Result<()> {
    let v = t.state.invocations[i].clone();
    let mut route = recorded_route(&v);
    route["dispatched"] = json!(false);
    reject_diagnostics(
        t,
        a,
        c,
        &route,
        "unavailable",
        "LGN-006",
        Some(&v["id"]),
        None,
        Some(json!([{"ruleId":"LGN-006","level":"error","message":{"text":message}}])),
    )?;
    end_waiting(t, i)
}

/// IMP-013 excludes a request before selection. There is no LGN-006 guard
/// diagnostic on this path, even when the login returned an allowing report.
pub(crate) fn spending_hold(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    check: &str,
) -> Result<()> {
    let v = t.state.invocations[i].clone();
    let mut route = recorded_route(&v);
    route["dispatched"] = json!(false);
    // D-06: a crossing that names no usage window has no reset to observe,
    // so no check can end it (IMP-013).
    let remedy = match crate::login_resource::id(&v["held_target"])
        .and_then(Value::as_str)
        .and_then(|login| crate::guard::crossing(&t.state, login))
    {
        Some(crossing)
            if crossing["windows"]
                .as_array()
                .is_some_and(|w| w.iter().any(|w| w["id"].is_null())) =>
        {
            "The crossing names no usage window, so no reported reset can end this hold."
        }
        Some(_) => "Further starts are held until the client confirms a later reset epoch.",
        None => "Retry after a fresh guard check can confirm included usage.",
    };
    let message = format!(
        "Model work is unavailable under IMP-013 because {check}. The controller did not dispatch or queue the call. {remedy}"
    );
    reject_diagnostics(
        t,
        a,
        c,
        &route,
        "unavailable",
        "IMP-013",
        Some(&v["id"]),
        None,
        Some(json!([{"ruleId":"IMP-013","level":"error","message":{"text":message}}])),
    )?;
    if v.get("guard_wait").is_some() || v["discovery"] == "pending" {
        fault_reply(t, &v)?;
    }
    restore_or_remove_invocation(&mut t.state, i, &v);
    Ok(())
}

/// End a LGN-006 hold with the same identity whether it arrived now or waited.
pub(crate) fn reject_guard(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    message: &str,
    form: Value,
) -> Result<()> {
    let v = t.state.invocations[i].clone();
    let mut route = recorded_route(&v);
    route["dispatched"] = json!(false);
    reject_diagnostics(
        t,
        a,
        c,
        &route,
        "unavailable",
        "LGN-006",
        Some(&v["id"]),
        None,
        Some(
            json!([{"ruleId":"LGN-006","level":"error","message":{"text":message},"properties":{"guard":form}}]),
        ),
    )?;
    if v.get("guard_wait").is_some() {
        fault_reply(t, &v)?;
    }
    let fields = t.state.invocations[i].as_object_mut().unwrap();
    fields.remove("guard_tool");
    fields.remove("guard_wait");
    restore_or_remove_invocation(&mut t.state, i, &v);
    Ok(())
}

pub(crate) fn role_diagnostic(
    t: &Transition,
    c: &Context,
    v: &Value,
    epoch: bool,
) -> Result<Value> {
    let mut route = recorded_route(v);
    route["dispatched"] = json!(false);
    let mut diagnostic = explain::diagnostic(&t.state, &route, c, "refused", "ACC-001")?;
    let remedy = if epoch {
        " The machine role rejected the instruction epoch (MCH-036). Restore the current store and its private epoch evidence before retrying."
    } else {
        " The machine role’s lease expired; requests resume when the controller renews it."
    };
    for part in ["/properties/refusal/cause", "/message/text"] {
        if let Some(Value::String(text)) = diagnostic.pointer_mut(part) {
            text.push_str(remedy);
        }
    }
    Ok(diagnostic)
}

// ACC-001/ACC-056. The original decision predates the role's final
// deadline check. Settle the same ticket, including a waiting child.
pub(crate) fn role_refusal(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    epoch: bool,
) -> Result<()> {
    let v = t.state.invocations[i].clone();
    if !refuse_revoked_client(t, a, c, i)? {
        let mut route = recorded_route(&v);
        route["dispatched"] = json!(false);
        crate::assignment::unsent(&mut t.state, &v, &mut route)?;
        let diagnostic = role_diagnostic(t, c, &v, epoch)?;
        reject_diagnostics(
            t,
            a,
            c,
            &route,
            "refused",
            "ACC-001",
            Some(&v["id"]),
            None,
            Some(json!([diagnostic])),
        )?;
        end_waiting(t, i)?;
    }
    crate::lifecycle::child_answered(t, a, c, &v, "refused")
}

pub(crate) fn end_waiting(t: &mut Transition, i: usize) -> Result<()> {
    let v = t.state.invocations[i].clone();
    fault_reply(t, &v)?;
    restore_or_remove_invocation(&mut t.state, i, &v);
    Ok(())
}

fn order_control_dispatch(state: &mut State, i: usize) -> Result<()> {
    if crate::revisions::is_control(&state.invocations[i]["contract"]["spec"]) {
        let order = state
            .invocations
            .iter()
            .filter_map(|v| v["control_dispatched"].as_u64())
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or("control dispatch order exhausted")?;
        state.invocations[i]["control_dispatched"] = json!(order);
        state.invocations[i]["control_sent"] = json!(true);
    }
    Ok(())
}

pub(crate) fn control_attempt_dispatched(invocation: &Value) -> bool {
    invocation["control_sent"].as_bool().unwrap_or_else(|| {
        invocation["discovery"] != "pending" || invocation["control_dispatched"].is_number()
    })
}

pub(crate) fn control_input_supplied(invocation: &Value, input: &str) -> bool {
    invocation["control_inputs"].as_array().map_or_else(
        || invocation["arguments"].get(input).is_some(),
        |inputs| inputs.iter().any(|name| name == input),
    )
}

fn link_access(t: &mut Transition, id: &Value, attempt: Option<&Value>) {
    if let Some(r) = t
        .records
        .iter_mut()
        .rev()
        .find(|r| r["type"] == "access-decision")
    {
        r["data"]["invocation"] = id.clone();
        if let Some(v) = t.state.invocations.iter().rev().find(|v| v["id"] == *id) {
            crate::confirmation::attach_record(&mut r["data"], v);
        }
        if let Some(attempt) = attempt {
            r["data"]["attempt"] = attempt.clone();
        }
        if let Some(stored) = t.state.records.iter_mut().find(|s| s["id"] == r["id"]) {
            *stored = r.clone();
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn finish(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    outcome: &str,
    outputs: Value,
    content: Value,
    cause: Option<Vec<Value>>,
) -> Result<()> {
    let cause = if crate::stop::cutting(&t.state) {
        Some(vec![explain::outcome_cause(
            &t.state.invocations[i],
            outcome,
            "OPS-037",
        )?])
    } else {
        cause
    };
    crate::cleanup::provider_record(t, a, c, i, Some(outcome))?;
    let v = &mut t.state.invocations[i];
    v["state"] = json!(outcome);
    let cause = cause.filter(|_| outcome != "succeeded");
    if v.get("ended").is_none() {
        v["ended"] = json!({"time":a.evidence.time,"outcome":outcome});
        if matches!(outcome, "failed" | "unknown")
            && v["operation"] == c.qualified("set-up.v1")
            && let Some(cause) = &cause
        {
            v["setup_cause"] = json!(cause);
        }
    }
    if let Some(previous) = v.as_object_mut().unwrap().remove("previous") {
        if earlier_attempt_may_have_succeeded(&previous) {
            v["unanswered_or_succeeded"] = json!(true);
        }
        if let Some(changes) = v["contract"]["spec"]["changes"].as_object() {
            let mut uncertainty = previous["control_uncertainty"]
                .as_object()
                .cloned()
                .unwrap_or_default();
            if previous["state"] == "unknown" && control_attempt_dispatched(&previous) {
                for input in changes
                    .keys()
                    .filter(|input| control_input_supplied(&previous, input))
                {
                    uncertainty.insert(input.clone(), previous["control_dispatched"].clone());
                }
            }
            // A failed or unsent attempt leaves the earlier setting effect in place.
            // A retry of a control has its first attempt's supplied inputs.
            if control_attempt_dispatched(v) && outcome != "failed" {
                uncertainty.retain(|input, _| !control_input_supplied(v, input));
            }
            if !uncertainty.is_empty() {
                v["control_uncertainty"] = Value::Object(uncertainty);
            }
        }
    }
    v.as_object_mut().unwrap().remove("margin_start");
    v.as_object_mut().unwrap().remove("hook_input");
    if let Some(w) = v.get_mut("sign_in_wait").and_then(Value::as_object_mut) {
        w.remove("url");
    }
    if let Some(cause) = &cause {
        v["cause"] = json!(cause);
    } else {
        v.as_object_mut().unwrap().remove("cause");
    }
    if outcome == "succeeded" {
        v["retained"] = json!({"outputs":outputs,"content":content});
    } else {
        v.as_object_mut().unwrap().remove("retained");
    }
    let v = v.clone();
    crate::guard::control_succeeded(&mut t.state, &v, &a.evidence.time, c);
    t.reply = envelope(
        c,
        Some(outcome),
        None,
        Some(&v["id"]),
        cause.as_deref(),
        v["contract"]["spec"]
            .get("outputSchema")
            .map(|_| outputs.clone()),
        content,
        None,
    );
    guard_reply(c, &v, &mut t.reply);
    let raised_sign_in = v["setup"]
        .get("raised")
        .or_else(|| v["sign_in"].get("raised"));
    let mut pending_actions = v["notices"].as_array().cloned().unwrap_or_default();
    pending_actions.extend(raised_sign_in.cloned());
    if !pending_actions.is_empty() {
        t.reply["_meta"][mark(c, "pendingAction")] = json!(pending_actions);
    }
    if v["sign_in_wait"]["meta"].is_object() {
        t.reply["_meta"][mark(c, "signInLogin")] = v["sign_in_wait"]["meta"].clone();
    }
    t.request_replies.push(crate::RequestReply {
        invocation: v["id"].as_str().ok_or("invocation has no ID")?.into(),
        attempt: v["attempt"].as_u64().ok_or("invocation has no attempt")?,
        reply: t.reply.clone(),
    });
    t.decisions.push(decision(
        "end-invocation",
        &[
            "OPS-001", "OPS-002", "OPS-003", "OPS-004", "OPS-007", "IFC-010", "IFC-009", "IFC-025",
            "OPS-013", "REC-002", "SEC-004",
        ],
        &["DL10"],
        json!({"invocation":v["id"],"outcome":outcome}),
        vec![],
    ));
    record(
        t,
        a,
        c,
        "invocation-ended",
        json!({"target":v["target"],"caller":v["caller"],"consumer":v["sender"],"conduit":v["conduit"],"operation":v["operation"],"invocation":v["id"],"attempt":v["attempt"],"outcome":outcome,"outputs":if outcome == "succeeded" { outputs.clone() } else { Value::Null },"pendingAction":raised_sign_in.map(|id| [id])}),
    )?;
    end(
        t,
        a,
        c,
        &json!({"target":v["target"],"caller":v["caller"],"consumer":v["sender"],"conduit":v["conduit"],"operation":v["operation"],"serving":v["serving"]}),
        Some(outcome),
        None,
        Some(&v["id"]),
    )?;
    compact_ended_invocation(&mut t.state.invocations[i], c);
    Ok(())
}
pub(crate) fn complete(
    t: &mut Transition,
    evidence: &Evidence,
    id: &str,
    attempt: u64,
    mut completion: Completion,
    c: &Context,
) -> Result<()> {
    let i = t
        .state
        .invocations
        .iter()
        .position(|v| v["id"] == id)
        .ok_or("completion names no invocation")?;
    let v = t.state.invocations[i].clone();
    if v["secret_read"].is_object() {
        if matches!(completion, Completion::LeaseExpired { sent: true }) {
            // A dispatched secret read ends unknown through its own completion path.
            completion = Completion::Missing;
        }
        let mut a = Allocation {
            evidence,
            cursor: 0,
        };
        return crate::secrets::complete(t, &mut a, c, i, attempt, completion);
    }
    let no_send = matches!(
        completion,
        Completion::NotSent
            | Completion::InstanceRefused { .. }
            | Completion::EpochRefused
            | Completion::LeaseExpired { sent: false }
    );
    if no_send
        && v["attempt"] == attempt
        && v["state"] == "unknown"
        && v["adapterHandoff"] == "uncertain"
        && v["dispatchConfirmed"] != true
    {
        // A definite machine refusal can arrive after an interrupt. Correct
        // the original debit once. The outcome stays unknown (OPS-013).
        let mut a = Allocation {
            evidence,
            cursor: 0,
        };
        let mut route = recorded_route(&v);
        crate::assignment::unsent(&mut t.state, &v, &mut route)?;
        t.state.invocations[i]["adapterHandoff"] = json!("unsent");
        route["outcome"] = json!("unknown");
        route["ruleId"] = json!("CON-041");
        record(t, &mut a, c, "request-ended", route)?;
        t.decisions.push(decision(
            "correct-unsent-dispatch",
            &["CON-041", "OPS-013"],
            &[],
            json!({"invocation":id,"attempt":attempt}),
            vec![],
        ));
        t.reply = json!({"corrected":true});
        return Ok(());
    }
    if v["attempt"] != attempt
        || v["state"] != "in-progress"
        || v.get("guard_wait").is_some()
        || no_send && v["dispatchConfirmed"] == true
    {
        // Late or duplicate completions never change a settled or cancelled outcome.
        t.decisions.push(decision(
            "ignore-late-completion",
            &["OPS-013", "OPS-018", "IMP-007"],
            &[],
            json!({"invocation":id}),
            vec![],
        ));
        t.reply = json!({"ignored":true});
        return Ok(());
    }
    if v.get("erasure").is_some() {
        let mut a = Allocation {
            evidence,
            cursor: 0,
        };
        if handed(&v) {
            return crate::cleanup::complete(t, &mut a, c, i, completion);
        }
        let rule = match &completion {
            Completion::NoReceiver => "IFC-037",
            Completion::ErasureRefused { rule } => rule,
            Completion::EpochRefused => "MCH-036",
            _ => "",
        };
        if let Some(repair) = crate::cleanup::repair(rule) {
            return crate::cleanup::refused(t, &mut a, c, i, rule, repair);
        }
        if !matches!(completion, Completion::NotSent) {
            t.reply = json!({"ignored":true});
            return Ok(());
        }
    }
    if let Completion::InstanceRefused { cause } = completion {
        let mut a = Allocation {
            evidence,
            cursor: 0,
        };
        return record_fault_unavailable(t, &mut a, c, i, UnsentDispatch::Instance(cause));
    }
    if matches!(completion, Completion::NotSent) {
        if dispatch_reserved(&v)
            || v.get("guard_selection").is_some()
            || t.state.guard_asks.values().any(|ask| ask.invocation == id)
        {
            let mut a = Allocation {
                evidence,
                cursor: 0,
            };
            record_fault_unavailable(t, &mut a, c, i, UnsentDispatch::NotSent)?;
            return crate::guard_ask::settle(t, evidence, c);
        }
        // Unbounded calls retain their existing missing-result behavior.
        completion = Completion::Missing;
    }
    if matches!(
        completion,
        Completion::LeaseExpired { sent: false } | Completion::EpochRefused
    ) {
        let mut a = Allocation {
            evidence,
            cursor: 0,
        };
        role_refusal(
            t,
            &mut a,
            c,
            i,
            matches!(completion, Completion::EpochRefused),
        )?;
        crate::guard_ask::discovered(t, &mut a, c, &v, false)?;
        return crate::guard_ask::settle(t, evidence, c);
    }
    let first_record = t.records.len();
    let (usage, limits, guard) = if v["discovery"] == "pending" {
        (None, None, None)
    } else {
        (
            crate::usage::take(&mut completion, c),
            crate::limits::Report::take(&mut completion, &v["held_target"], c),
            crate::guard::Report::take(&completion, &v, c),
        )
    };
    let asked = guard
        .as_ref()
        .map(|_| v["held_target"]["id"].as_str().unwrap().to_owned());
    let measured = v.get("margin_start").map(|_| v.clone());
    complete_call(t, evidence, c, i, v, completion)?;
    if let Some(usage) = usage {
        crate::usage::record_end(t, c, first_record, id, usage);
    }
    if let Some(guard) = guard {
        guard.record_end(t, first_record, id);
    }
    if let Some(limits) = limits {
        limits.record_end(t, c, first_record, id);
    }
    if let Some(login) = asked {
        crate::guard::observe_report(&mut t.state, &login, id);
    }
    if let Some(turn) = measured
        && let Some(end) = t.records[first_record..]
            .iter()
            .find(|r| r["type"] == "invocation-ended" && r["data"]["invocation"] == id)
    {
        crate::guard::close(&mut t.state, &turn, end);
    }
    crate::guard_ask::settle(t, evidence, c)
}

fn complete_call(
    t: &mut Transition,
    evidence: &Evidence,
    c: &Context,
    i: usize,
    v: Value,
    completion: Completion,
) -> Result<()> {
    let id = v["id"].as_str().ok_or("invocation has no ID")?;
    let attempt = v["attempt"].as_u64().ok_or("invocation has no attempt")?;
    let mut a = Allocation {
        evidence,
        cursor: 0,
    };
    if handed(&v) {
        // Commit a synchronous answer and its guard decision together. A
        // malformed response cannot lose the owner before validation.
        if matches!(
            completion,
            Completion::Missing | Completion::LeaseExpired { sent: true }
        ) {
            return uncertain_handoff(t, &mut a, c, i);
        }
        t.state.invocations[i]["dispatchConfirmed"] = json!(true);
        crate::guard_ask::confirm_sent(t, &mut a, c, i)?;
    }
    let discovering = v["discovery"] == "pending";
    let readonly = read_only(&v["contract"]["spec"]);
    let repairing = matches!(completion, Completion::ProtocolError { code: -32020, .. })
        && v["wire_retried"] != true
        && readonly;
    let late_poll = sign_in::poll_answered_after_wait(&t.state, &v, &evidence.time);
    if late_poll && (discovering || repairing) {
        let detail = if discovering {
            "Discovery answered after the sign-in wait ended (DL18), so the account check was not dispatched."
        } else {
            "The parameter error arrived after the sign-in wait ended (DL18), so the account check was not resent."
        };
        let cause = explain::outcome_diagnostic(&v, "unknown", "LGN-004", detail)?;
        finish(
            t,
            &mut a,
            c,
            i,
            "unknown",
            json!({}),
            json!([]),
            Some(vec![cause]),
        )?;
        return crate::lifecycle::child_ended(t, &mut a, c, i);
    }
    if discovering {
        complete_discovery(t, &mut a, c, i, &v, completion)?;
        return crate::guard_ask::discovered(t, &mut a, c, &v, false);
    }
    let plain = v["plain"] == true;
    let sign_in_part = sign_in::is_part(&t.state, &v, c);
    let sign_in_hook = sign_in_part && v["operation"] == c.qualified("sign-in-hook.v1");
    let mut content = json!([]);
    let mut outputs = json!({});
    let mut outcome = "unknown";
    let mut rule = Some(if plain { "IFC-010" } else { "OPS-007" });
    let mut lapse = None;
    // A lease lapse fences the reply, not the dispatch. Keep dispatched
    // reads and writes unanswered, including the key of a keyed attempt.
    let expired_after_dispatch = matches!(completion, Completion::LeaseExpired { sent: true });
    let answered = match &completion {
        Completion::Missing | Completion::LeaseExpired { sent: true } | Completion::NoReceiver => {
            false
        }
        Completion::Result { result } => response_ends_call(result),
        _ => true,
    };
    match completion {
        Completion::ProtocolError { code: -32020, .. } if repairing => {
            // The first, read-only call was answered. Its confirmation
            // cannot authorize (or mask refusal of) the repair send.
            t.state.invocations[i]
                .as_object_mut()
                .unwrap()
                .remove("dispatchConfirmed");
            t.state.invocations[i]["wire_retried"] = json!(true);
            let mut call = intent(&v, &t.state, c)?;
            call["kind"] = json!("refresh-tools-and-call");
            t.external_intents.push(call);
            t.decisions.push(decision(
                "repair-parameter-headers-once",
                &["IFC-046", "IMP-007"],
                &[],
                json!({"invocation":id}),
                vec![],
            ));
            t.reply = json!({"pending":true,"invocation":id,"attempt":attempt});
            return Ok(());
        }
        Completion::ProtocolError { code: -32021, data }
            if !plain && capability_error(&data, c).is_some() =>
        {
            // IFC-045 has a call declare Conduit's extension, and URL elicitation only toward a Type
            // that states signIn. Both IFC-008 and IFC-047 promise that nothing was performed.
            let extension = capability_error(&data, c).unwrap();
            t.state.invocations[i]["requiredCapabilities"] = data["requiredCapabilities"].clone();
            if extension {
                t.state.invocations[i]["extensionRevision"] = json!("v0");
            }
            let deciding_rule = if extension { "IFC-008" } else { "IFC-047" };
            t.decisions.push(decision(
                "capability-error-performed-nothing",
                &["OPS-007", deciding_rule],
                &[],
                data,
                vec![],
            ));
            outcome = "failed";
            rule = Some(deciding_rule);
        }
        Completion::ProtocolError { code: -32020, .. }
            if v["wire_retried"] != true && !readonly =>
        {
            rule = Some("IFC-046");
        }
        Completion::ProtocolError { .. } if plain => {
            if readonly {
                outcome = "failed";
                rule = None;
            }
        }
        Completion::Result { result }
            if sign_in_hook && result["resultType"] == "input_required" =>
        {
            return crate::sign_in::hook_input(t, &mut a, c, i, &result);
        }
        Completion::Result { result } if sign_in::url_elicitation(&result) => {
            if sign_in_part {
                sign_in::finish_part_input(
                    t,
                    &mut a,
                    c,
                    i,
                    "The implementation asked for URL input from a part of sign-in.v1 other than sign-in-hook.v1, so nothing was relayed and no sign-in action was raised.",
                )?;
                return crate::lifecycle::child_ended(t, &mut a, c, i);
            }
            lapse = Some(sign_in::Trigger::UrlElicitation);
        }
        Completion::Result { result } | Completion::ClientToken { result }
            if tool_result(&result).is_some() =>
        {
            if plain {
                content = result["content"].clone();
                outcome = if result["isError"] == true {
                    if readonly { "failed" } else { "unknown" }
                } else {
                    "succeeded"
                };
                if outcome != "unknown" {
                    rule = None;
                }
            } else {
                let meta = &result["_meta"];
                let stated_value = meta.get(mark(c, "outcome"));
                let reason_value = meta.get(mark(c, "reason"));
                let stated = stated_value.and_then(Value::as_str);
                let reason = reason_value.and_then(Value::as_str);
                if stated_value.is_none()
                    && let Some(reason @ ("refused" | "unavailable")) = reason
                    && result["isError"] == true
                    && let Some(restriction) = meta.get(mark(c, "restriction"))
                    && v["filters"]
                        .as_array()
                        .is_some_and(|f| f.contains(restriction))
                {
                    t.validated_reason = Some((reason.into(), restriction.clone()));
                    let restored = restore_or_remove_invocation(&mut t.state, i, &v);
                    reject(
                        t,
                        &mut a,
                        c,
                        &json!({"target":v["target"],"caller":v["caller"],"consumer":v["sender"],"conduit":v["conduit"],"operation":v["operation"],"arguments":v["arguments"]}),
                        reason,
                        "IFC-026",
                        None,
                        Some(restriction),
                    )?;
                    if let Some(i) = restored {
                        compact_ended_invocation(&mut t.state.invocations[i], c);
                    }
                    guard_reply(c, &v, &mut t.reply);
                    t.request_replies.push(crate::RequestReply {
                        invocation: id.into(),
                        attempt,
                        reply: t.reply.clone(),
                    });
                    return crate::lifecycle::child_answered(t, &mut a, c, &v, reason);
                }
                if reason_value.is_none()
                    && let Some(stated) = stated
                    && ["succeeded", "failed", "unknown"].contains(&stated)
                    && (result["isError"] == true) == (stated != "succeeded")
                {
                    outcome = match stated {
                        "succeeded" => "succeeded",
                        "failed" => "failed",
                        _ => "unknown",
                    };
                    rule = None;
                }
                if rule.is_none()
                    && matches!(outcome, "failed" | "unknown")
                    && sign_in::lapse_diagnostic(&result)
                    && !late_poll
                {
                    lapse = Some(sign_in::Trigger::LapsedLogin);
                }
            }
            if outcome == "succeeded" {
                outputs = result
                    .get("structuredContent")
                    .cloned()
                    .unwrap_or(json!({}));
                if let Some(schema) = v["contract"]["spec"].get("outputSchema") {
                    let (env, scope, _) = schemas::operation(
                        &v["held_target"],
                        v["operation"].as_str().unwrap(),
                        &c.core_package,
                    )?;
                    if !env.valid(&scope, schema, &outputs, &c.core_package)? {
                        outcome = "unknown";
                        rule = Some("OPS-007");
                        outputs = json!({});
                    }
                } else {
                    outputs = json!({});
                }
            }
        }
        _ => {}
    }
    if outcome == "failed" && earlier_attempt_may_have_succeeded(&v["previous"]) {
        // OPS-012 / OPS-024: a later failure does not rule out an earlier effect.
        outcome = "unknown";
        rule = Some(if v["previous"]["state"] == "succeeded" {
            "OPS-024"
        } else {
            "OPS-012"
        });
    }
    if !answered {
        t.state.invocations[i]["unanswered_or_succeeded"] = json!(true);
    }
    if let Some(trigger) = lapse {
        finish_login_lapse(t, &mut a, c, i, &v, outcome, trigger)?;
    } else {
        if outcome != "succeeded" {
            outputs = json!({});
        }
        let cause = if expired_after_dispatch {
            Some(vec![explain::outcome_diagnostic(
                &v,
                "unknown",
                "MCH-033",
                "The machine role’s lease expired after dispatch, so the role could not confirm the outcome.",
            )?])
        } else {
            rule.map(|rule| explain::outcome_cause(&v, outcome, rule).map(|d| vec![d]))
                .transpose()?
        };
        finish(t, &mut a, c, i, outcome, outputs, content, cause)?;
    }
    crate::lifecycle::child_ended(t, &mut a, c, i)
}

pub(crate) fn recorded_route(v: &Value) -> Value {
    let mut route = json!({"target":v["target"],"caller":v["caller"],"consumer":v["sender"],
        "conduit":v["conduit"],"operation":v["operation"],"serving":v["serving"],
        "invocation":v["id"],"attempt":v["attempt"],"idempotencyKey":v["key"],"causedBy":v["causedBy"]});
    if let Some(client) = v.get("client") {
        route["client"] = client.clone();
    }
    route
}

pub(crate) fn handed(v: &Value) -> bool {
    v["state"] == "in-progress" && v["adapterHandoff"] == "active"
}

// The adapter can already have sent the call. Stop, cancellation and
// transport errors supply no evidence either way (OPS-007).
pub(crate) fn uncertain_handoff(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
) -> Result<()> {
    let v = &mut t.state.invocations[i];
    if !handed(v) {
        return Err("OPS-007: no outstanding adapter handoff".into());
    }
    v["adapterHandoff"] = json!("uncertain");
    v["unanswered_or_succeeded"] = json!(true);
    let cause = explain::outcome_cause(v, "unknown", "OPS-007")?;
    crate::guard_ask::confirm_sent(t, a, c, i)?;
    finish(
        t,
        a,
        c,
        i,
        "unknown",
        json!({}),
        json!([]),
        Some(vec![cause]),
    )
}

pub(crate) fn finish_record_fault(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
) -> Result<()> {
    let cause = explain::outcome_cause(&t.state.invocations[i], "unknown", "REC-007")?;
    if awaiting_implementation(&t.state.invocations[i]) {
        t.state.invocations[i]["unanswered_or_succeeded"] = json!(true);
    }
    finish(
        t,
        a,
        c,
        i,
        "unknown",
        json!({}),
        json!([]),
        Some(vec![cause]),
    )
}

pub(crate) fn record_fault_reason(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    reason: &str,
    restriction: &Value,
) -> Result<()> {
    let v = t.state.invocations[i].clone();
    let mut route = recorded_route(&v);
    let mut ended = route.clone();
    ended["reason"] = json!(reason);
    ended["ruleId"] = json!("IFC-026");
    ended["restriction"] = restriction.clone();
    if reason == "refused" {
        ended["refusalTier"] = json!(explain::tier(&t.state, &route, c)?);
    }
    record(t, a, c, "invocation-ended", ended)?;
    let restored = restore_or_remove_invocation(&mut t.state, i, &v);
    route["arguments"] = v["arguments"].clone();
    reject(t, a, c, &route, reason, "IFC-026", None, Some(restriction))?;
    if let Some(i) = restored {
        compact_ended_invocation(&mut t.state.invocations[i], c);
    }
    guard_reply(c, &v, &mut t.reply);
    fault_reply(t, &v)?;
    crate::lifecycle::child_answered(t, a, c, &v, reason)
}

pub(crate) fn discard_proposed_dispatch(t: &mut Transition, id: &Value) {
    let proposed: BTreeSet<_> = t
        .records
        .iter()
        .filter(|r| {
            r["data"]["invocation"] == *id
                && matches!(
                    r["type"].as_str(),
                    Some("access-decision" | "invocation-dispatched")
                )
        })
        .filter_map(|r| r["id"].as_str().map(str::to_owned))
        .collect();
    let kept = |r: &Value| !r["id"].as_str().is_some_and(|id| proposed.contains(id));
    t.records.retain(kept);
    t.state.records.retain(kept);
}

pub(crate) enum UnsentDispatch {
    Proposed,
    DecisionKept,
    ErasureProvider(Value),
    ReadBack,
    NotSent,
    Delivery(&'static str),
    Instance(crate::instances::LaunchBlock),
    Stopping,
}

fn reject_unsent(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    stage: UnsentDispatch,
) -> Result<Value> {
    let v = t.state.invocations[i].clone();
    let mut route = recorded_route(&v);
    if v.get("guard_wait").is_some() || dispatch_reserved(&v) {
        route["dispatched"] = json!(false);
    }
    crate::assignment::unsent(&mut t.state, &v, &mut route)?;
    if matches!(stage, UnsentDispatch::Proposed) {
        discard_proposed_dispatch(t, &v["id"]);
        let mut data = route.clone();
        data["permitted"] = json!(false);
        data["dispatched"] = json!(false);
        data["reason"] = json!("unavailable");
        data["ruleId"] = json!("REC-007");
        record(t, a, c, "access-decision", data)?;
    }
    let restored = restore_or_remove_invocation(&mut t.state, i, &v);
    if matches!(
        stage,
        UnsentDispatch::ReadBack
            | UnsentDispatch::ErasureProvider(_)
            | UnsentDispatch::NotSent
            | UnsentDispatch::Delivery(_)
            | UnsentDispatch::Instance(_)
    ) {
        let operation = v["operation"]
            .as_str()
            .ok_or("invocation has no operation")?;
        let diagnostic = if let UnsentDispatch::Instance(block) = stage {
            let (rule, reason) = block.reason();
            json!({"ruleId":rule,"level":"error","message":{"text":format!(
                "{operation} was not sent ({rule}). {reason} Inspect the Instance before retrying.")}})
        } else if let UnsentDispatch::Delivery(cause) = stage {
            json!({"ruleId":"REC-007","level":"error","message":{"text":format!(
                "{operation} is unavailable under REC-007. {cause} No call was sent. Retry after the controller is ready.")}})
        } else if let UnsentDispatch::ErasureProvider(diagnostic) = stage {
            if v["client_task"]["id"] == v["id"] {
                route["taskId"] = v["id"].clone();
            }
            diagnostic
        } else if matches!(stage, UnsentDispatch::NotSent) {
            json!({"ruleId":"REC-007","level":"error","message":{"text":format!(
                "{operation} is unavailable under REC-007. The machine role could not send the recorded call to the worker. Check the worker's run before retrying.")}})
        } else {
            explain::dispatch_record_read_back(operation, "REC-007")
        };
        reject_diagnostics(
            t,
            a,
            c,
            &route,
            "unavailable",
            diagnostic["ruleId"].as_str().unwrap_or("REC-007"),
            None,
            None,
            Some(json!([diagnostic])),
        )?;
    } else {
        let rule = if matches!(stage, UnsentDispatch::Stopping) {
            "OPS-037"
        } else {
            "REC-007"
        };
        reject(t, a, c, &route, "unavailable", rule, None, None)?;
    }
    if let Some(i) = restored {
        compact_ended_invocation(&mut t.state.invocations[i], c);
    }
    Ok(v)
}

/// A Machine provider refused a handed erasure as superseded (OPS-012).
/// The call reached the provider, so the attempt stays dispatched and keeps
/// its handoff. The refusal claims neither an effect nor its absence, so the
/// earlier outcome stands: the previous attempt's state, or unknown when no
/// earlier answer was recorded. Later repeats meet the mark before dispatch.
pub(crate) fn superseded_handoff(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    diagnostic: Value,
) -> Result<()> {
    let v = t.state.invocations[i].clone();
    let mut route = recorded_route(&v);
    route["dispatched"] = json!(true);
    let fields = t.state.invocations[i]
        .as_object_mut()
        .ok_or("invocation is not an object")?;
    let previous = fields.remove("previous");
    let earlier = previous
        .as_ref()
        .map(|p| &p["state"])
        .filter(|s| s.is_string() && *s != "in-progress");
    fields.insert(
        "state".into(),
        earlier.cloned().unwrap_or_else(|| json!("unknown")),
    );
    fields.insert("erasureSuperseded".into(), json!(true));
    if let Some(previous) = &previous {
        for name in ["cause", "unanswered_or_succeeded", "ended"] {
            if let Some(value) = previous.get(name) {
                fields.insert(name.into(), value.clone());
            }
        }
    }
    if !fields.contains_key("ended") {
        fields.insert(
            "ended".into(),
            json!({"time":a.evidence.time,"outcome":fields["state"]}),
        );
    }
    reject_diagnostics(
        t,
        a,
        c,
        &route,
        "conflict",
        "OPS-012",
        Some(&v["id"]),
        None,
        Some(json!([diagnostic])),
    )?;
    fault_reply(t, &v)
}

pub(crate) fn stop_unsent(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
) -> Result<()> {
    let v = reject_unsent(t, a, c, i, UnsentDispatch::Stopping)?;
    fault_reply(t, &v)
}

pub(crate) fn record_fault_unavailable(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    stage: UnsentDispatch,
) -> Result<()> {
    let v = reject_unsent(t, a, c, i, stage)?;
    crate::guard_ask::discovered(t, a, c, &v, true)?;
    fault_reply(t, &v)?;
    crate::lifecycle::child_answered(t, a, c, &v, "unavailable")
}

fn fault_reply(t: &mut Transition, invocation: &Value) -> Result<()> {
    t.request_replies.push(crate::RequestReply {
        invocation: invocation["id"]
            .as_str()
            .ok_or("invocation has no ID")?
            .into(),
        attempt: invocation["attempt"]
            .as_u64()
            .ok_or("invocation has no attempt")?,
        reply: t.reply.clone(),
    });
    Ok(())
}

fn restore_or_remove_invocation(state: &mut State, i: usize, v: &Value) -> Option<usize> {
    if let Some(previous) = v.get("previous") {
        let invocation = &mut state.invocations[i];
        for name in [
            "guard_tool",
            "guard_wait",
            "grant_revision",
            "guard_invocation",
        ] {
            invocation.as_object_mut().unwrap().remove(name);
        }
        invocation["state"] = previous["state"].clone();
        if let Some(retained) = previous.get("retained") {
            invocation["retained"] = retained.clone();
        }
        let fields = invocation.as_object_mut().unwrap();
        if let Some(history) = previous.get("unanswered_or_succeeded") {
            fields.insert("unanswered_or_succeeded".into(), history.clone());
        }
        if let Some(cause) = previous.get("cause") {
            fields.insert("cause".into(), cause.clone());
        } else {
            fields.remove("cause");
        }
        if crate::revisions::is_control(&previous["contract"]["spec"]) {
            fields.insert(
                "control_sent".into(),
                json!(control_attempt_dispatched(previous)),
            );
            for name in [
                "control_dispatched",
                "control_inputs",
                "control_uncertainty",
            ] {
                if let Some(value) = previous.get(name) {
                    fields.insert(name.into(), value.clone());
                } else {
                    fields.remove(name);
                }
            }
        }
        for name in ["guard_warning", "guard_warning_dispatched"] {
            if let Some(value) = previous.get(name) {
                fields.insert(name.into(), value.clone());
            } else {
                fields.remove(name);
            }
        }
        fields.remove("margin_start");
        fields.remove("debit");
        fields.remove("singleUse");
        fields.remove("dispatchConfirmed");
        fields.remove("adapterHandoff");
        fields.remove("guard_selection");
        fields.remove("guard_wait");
        fields.remove("guard_tool");
        fields.remove("previous");
        Some(i)
    } else {
        state.invocations.remove(i);
        None
    }
}

fn complete_discovery(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    v: &Value,
    completion: Completion,
) -> Result<()> {
    if refuse_revoked_client(t, a, c, i)? {
        return crate::lifecycle::child_answered(t, a, c, v, "refused");
    }
    let extension = mark(c, "implementation-interface");
    let has_extension = matches!(completion, Completion::Result { result }
        if result["capabilities"]["extensions"][&extension]["revision"] == "v0");
    let retired = sign_in::is_part(&t.state, v, c)
        && access::object_by_id(&t.state, &v["target"]).is_none_or(|o| o["state"] == "retired");
    if has_extension
        && t.state
            .invocations
            .iter()
            .any(|p| p["id"] == v["setup_parent"] && p["state"] != "in-progress")
    {
        let cause = explain::outcome_cause(v, "unknown", "OPS-027")?;
        t.decisions.push(decision(
            "drop-hook-of-ended-parent",
            &["OPS-027", "IFC-037"],
            &[],
            json!({"invocation":v["id"]}),
            vec![],
        ));
        return finish(
            t,
            a,
            c,
            i,
            "unknown",
            json!({}),
            json!([]),
            Some(vec![cause]),
        );
    }
    // Closing a grant while discovery is in flight must not release a
    // queued call. No invocation-dispatched record has been made yet.
    let lost_login = has_extension
        && v["contract"]["spec"]["startsModelWork"] == true
        && crate::login_resource::run_diagnostic(&t.state, &v["held_target"], None).is_some();
    if has_extension && !retired && !lost_login {
        if crate::guard_ask::hold_after_discovery(t, a, c, i)? {
            return Ok(());
        }
        t.state.invocations[i]["discovery"] = json!("read");
        if v["hook"] == true {
            record_hook_dispatch(t, a, c, v)?;
        } else {
            order_control_dispatch(&mut t.state, i)?;
            if !record_dispatch(
                t,
                a,
                c,
                i,
                json!({"invocation":v["id"],"attempt":v["attempt"]}),
            )? {
                return Ok(());
            }
        }
        t.decisions.push(decision(
            "read-implementation-discovery",
            &["IFC-037", "PKG-020"],
            &[],
            json!({"invocation":v["id"]}),
            vec![],
        ));
        t.external_intents
            .push(intent(&t.state.invocations[i], &t.state, c)?);
        t.reply = json!({"pending":true,"invocation":v["id"],"attempt":v["attempt"]});
        crate::exclusion::dispatched(&mut t.state, i);
        return Ok(());
    }

    let operation = v["operation"].as_str().ok_or("hook has no operation")?;
    let mut route = json!({
        "target":v["target"],"caller":v["caller"],"consumer":v["sender"],
        "conduit":v["conduit"],"operation":operation,"arguments":v["arguments"],
        "serving":v["serving"],"idempotencyKey":v["key"]
    });
    // This attempt may be removed or replaced by its predecessor below.
    // Keep its attribution in the rejection route, never recover the predecessor's.
    route["client"] = v["client"].clone();
    if let Some(cause) = v.get("causedBy") {
        route["causedBy"] = cause.clone();
    }
    let cause = if lost_login {
        t.decisions.push(decision(
            "withhold-turn-after-login-close",
            &["LGN-013"],
            &[],
            json!({"invocation":v["id"]}),
            vec![],
        ));
        "the Agent's login grant changed during discovery. Check the declared Conduit and request the turn again.".into()
    } else if retired {
        t.decisions.push(decision(
            "withhold-sign-in-hook-for-retirement",
            &["IFC-037", "LIF-015", "LIF-005"],
            &[],
            json!({"invocation":v["id"],"object":v["target"]}),
            vec![],
        ));
        "the object was retired under LIF-005 or is gone, so LIF-015 does not permit this part of sign-in.v1 to be dispatched and the call was not sent.".into()
    } else {
        t.decisions.push(decision(
            if v["hook"] == true {
                "hook-without-extension"
            } else {
                "request-without-extension"
            },
            &["IFC-037", "PKG-020"],
            &[],
            json!({"invocation":v["id"],"extension":extension,"revision":"v0"}),
            vec![],
        ));
        route["missingExtension"] = json!(extension);
        route["extensionRevision"] = json!("v0");
        if v["hook"] == true && v["implementation"]["item"]["plain"] == true {
            format!(
                "the implementation's result of server/discover does not list Conduit's extension {extension} at revision v0, so this hook, which its item lists under keyed, was not sent; the item's other calls are sent as before."
            )
        } else {
            format!(
                "the implementation's result of server/discover does not list Conduit's extension {extension} at revision v0, so the call was not sent."
            )
        }
    };
    let rejection = sign_in::rejection(
        "unavailable",
        if lost_login { "LGN-013" } else { "IFC-037" },
        operation,
        &v["held_target"],
        &cause,
    );
    let restored = restore_or_remove_invocation(&mut t.state, i, v);
    reject_diagnostics(
        t,
        a,
        c,
        &route,
        rejection.reason,
        &rejection.rule,
        None,
        None,
        rejection.diagnostics,
    )?;
    if let Some(i) = restored {
        compact_ended_invocation(&mut t.state.invocations[i], c);
    }
    t.request_replies.push(crate::RequestReply {
        invocation: v["id"].as_str().ok_or("hook has no ID")?.into(),
        attempt: v["attempt"].as_u64().ok_or("hook has no attempt")?,
        reply: t.reply.clone(),
    });
    crate::lifecycle::child_answered(t, a, c, v, "unavailable")
}

fn finish_login_lapse(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    v: &Value,
    outcome: &str,
    trigger: sign_in::Trigger,
) -> Result<()> {
    let object = access::object_by_id(&t.state, &v["target"])
        .cloned()
        .unwrap_or(Value::Null);
    if let Some(resource) = crate::login_resource::resource(&t.state, &object).cloned() {
        let (text, actions) =
            crate::login_resource::report_lapse(t, a, c, &object, &resource, v, &trigger)?;
        let cause = explain::outcome_diagnostic(v, outcome, trigger.rule(), &text)?;
        if !actions.is_empty() {
            t.state.invocations[i]["notices"] = json!(actions);
        }
        finish(t, a, c, i, outcome, json!({}), json!([]), Some(vec![cause]))?;
        if !actions.is_empty() {
            let ended = t
                .records
                .iter_mut()
                .rev()
                .find(|r| r["type"] == "invocation-ended" && r["data"]["invocation"] == v["id"])
                .ok_or("login lapse invocation has no ending record")?;
            ended["data"]["pendingAction"] = json!(actions);
            let stored = t
                .state
                .records
                .iter_mut()
                .rev()
                .find(|r| r["id"] == ended["id"])
                .ok_or("login lapse ending record absent from state")?;
            *stored = ended.clone();
        }
        return Ok(());
    }
    let expected = sign_in::expected_account(&object, c)?;
    let cause = explain::outcome_diagnostic(
        v,
        outcome,
        trigger.rule(),
        trigger.cause(&expected, object["state"] == "retired"),
    )?;
    finish(t, a, c, i, outcome, json!({}), json!([]), Some(vec![cause]))?;
    if let sign_in::ExpectedAccount::Set { pointer, account } = expected
        && let Some(action) = pending::raise_sign_in(
            &mut t.state,
            &mut t.feed,
            &object,
            account,
            &pointer,
            pending::SignInRequest::Invocation {
                invocation: v,
                trigger: trigger.label(),
            },
            a,
        )?
    {
        let ended = t
            .records
            .iter_mut()
            .rev()
            .find(|r| r["type"] == "invocation-ended" && r["data"]["invocation"] == v["id"])
            .ok_or("sign-in lapse invocation has no ending record")?;
        ended["data"]["pendingAction"] = json!([action["id"]]);
        let stored = t
            .state
            .records
            .iter_mut()
            .rev()
            .find(|r| r["id"] == ended["id"])
            .ok_or("sign-in lapse invocation ending record absent from state")?;
        *stored = ended.clone();
        let mut rules = vec!["PND-001", "LGN-003", "PND-012"];
        if matches!(trigger, sign_in::Trigger::UrlElicitation) {
            rules.push("IFC-016");
        }
        t.decisions.push(decision(
            "raise-sign-in-action",
            &rules,
            &["DL19"],
            json!({"action":action["id"], "object":object["id"]}),
            vec![],
        ));
    }
    Ok(())
}

pub(crate) fn cancel(
    t: &mut Transition,
    evidence: &Evidence,
    id: &str,
    confirmation: Option<Value>,
    c: &Context,
) -> Result<()> {
    let i = t
        .state
        .invocations
        .iter()
        .position(|v| v["id"] == id && v["state"] == "in-progress")
        .ok_or("cancellation names no running invocation")?;
    cancel_with_allocation(
        t,
        &mut Allocation {
            evidence,
            cursor: 0,
        },
        i,
        confirmation,
        c,
    )
}

pub(crate) fn cancel_with_allocation(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    i: usize,
    confirmation: Option<Value>,
    c: &Context,
) -> Result<()> {
    let id = t.state.invocations[i]["id"]
        .as_str()
        .ok_or("invocation lacks ID")?
        .to_owned();
    let in_adapter = handed(&t.state.invocations[i]);
    if !in_adapter
        && dispatch_reserved(&t.state.invocations[i])
        && t.state.invocations[i]["dispatchConfirmed"] != true
    {
        return record_fault_unavailable(
            t,
            a,
            c,
            i,
            UnsentDispatch::Delivery(
                "The request was cancelled before the writer acquired the call.",
            ),
        );
    }
    if !in_adapter && t.state.invocations[i].get("guard_selection").is_some() {
        let v = t.state.invocations[i].clone();
        reject_waiting(
            t,
            a,
            c,
            i,
            "The call was cancelled during discovery before dispatch.",
        )?;
        return crate::guard_ask::discovered(t, a, c, &v, crate::stop::cutting(&t.state));
    }
    if t.state.invocations[i].get("guard_wait").is_some() {
        reject_waiting(
            t,
            a,
            c,
            i,
            "The call was cancelled while it waited for its login's guard report, so it was not dispatched and started no model work.",
        )?;
        for records in [&mut t.records, &mut t.state.records] {
            if let Some(record) = records
                .iter_mut()
                .rev()
                .find(|r| r["type"] == "request-ended" && r["data"]["invocation"] == id)
            {
                record["data"]["cancelledWhileWaiting"] = json!(true);
            }
        }
        t.decisions.push(decision(
            "cancel-guard-wait",
            &["LGN-006", "OPS-027"],
            &[],
            json!({"invocation":id}),
            vec![],
        ));
        return Ok(());
    }
    if t.state.invocations[i].get("setup").is_some()
        || t.state.invocations[i].get("retirement").is_some()
    {
        return crate::lifecycle::cancel(t, a, c, i);
    }
    t.external_intents
        .push(json!({"kind":"cancel","invocation":id,"attempt":t.state.invocations[i]["attempt"]}));
    t.decisions.push(decision(
        "forward-cancellation",
        &["OPS-027"],
        &[],
        json!({"invocation":id}),
        vec![],
    ));
    if in_adapter {
        return uncertain_handoff(t, a, c, i);
    }
    let confirmation = confirmation.as_ref().filter(|r| tool_result(r).is_some());
    let failed = t.state.invocations[i]["plain"] != true
        && confirmation.is_some_and(|r| {
            r["isError"] == true
                && r["_meta"][mark(c, "outcome")] == "failed"
                && r["_meta"].get(mark(c, "reason")).is_none()
        });
    if confirmation.is_none() && awaiting_implementation(&t.state.invocations[i]) {
        t.state.invocations[i]["unanswered_or_succeeded"] = json!(true);
    }
    let cause = if failed {
        None
    } else {
        Some(vec![explain::outcome_cause(
            &t.state.invocations[i],
            "unknown",
            "OPS-027",
        )?])
    };
    let sign_in = t.state.invocations[i]["operation"] == c.qualified("sign-in.v1");
    if sign_in {
        sign_in::cancel_parts(t, a, c, i)?;
    }
    finish(
        t,
        a,
        c,
        i,
        if failed { "failed" } else { "unknown" },
        json!({}),
        json!([]),
        cause,
    )?;
    let invocation = &t.state.invocations[i];
    if sign_in {
        if invocation["sign_in"]["phase"] == "undo-pending" {
            let object = invocation["object"].clone();
            let id = invocation["id"].clone();
            let hook = invocation["sign_in"]["undo"]["hook"].clone();
            sign_in::undo_ended(t, &object, &id, &hook, "unknown", &a.evidence.time)?;
            t.state.invocations[i]["sign_in"]
                .as_object_mut()
                .unwrap()
                .remove("undo");
        }
        t.state.invocations[i]["sign_in"]["phase"] = json!("ended");
    } else if invocation["operation"] == c.qualified("sign-out-hook.v1")
        && let Some(parent) = invocation.get("setup_parent")
        && t.state.invocations.iter().any(|v| {
            v["id"] == *parent
                && v["operation"] == c.qualified("sign-in.v1")
                && v["state"] == "in-progress"
                && v["sign_in"]["phase"] == "undo-pending"
                && v["sign_in"]["undo"]["hook"] == invocation["id"]
        })
    {
        let reply = std::mem::take(&mut t.reply);
        crate::lifecycle::child_ended(t, a, c, i)?;
        t.reply = reply;
    }
    if crate::stop::cutting(&t.state) {
        // OPS-037's cut ends every invocation in progress with its one allocator and
        // dispatches nothing; the recovery at the next start settles the asks it ends.
        return Ok(());
    }
    crate::guard_ask::settle(t, a.evidence, c)
}
pub(crate) fn expire(t: &mut Transition, id: &str) -> Result<()> {
    let v = t
        .state
        .invocations
        .iter_mut()
        .find(|v| v["id"] == id)
        .ok_or("expiry names no invocation")?;
    // Pending repeats can hold retained results in previous snapshots. Expiry is
    // about outputs, never the invocation state or the snapshot that holds them.
    let mut snapshot = Some(v);
    while let Some(v) = snapshot {
        let object = v.as_object_mut().ok_or("invalid invocation")?;
        object.remove("retained");
        snapshot = object.get_mut("previous");
    }
    t.decisions.push(decision(
        "expire-kept-result",
        &["OPS-009", "OPS-034"],
        &["DL10"],
        json!({"invocation":id}),
        vec![],
    ));
    t.reply = json!({"expired":true});
    Ok(())
}

/// Recover interrupted requests without reissuing them. Discovery-pending
/// requests have not been sent. The outcome of a recorded dispatch is unknown.
pub(crate) fn recover(t: &mut Transition, evidence: &Evidence, c: &Context) -> Result<()> {
    t.state.stop = None;
    let mut a = Allocation {
        evidence,
        cursor: 0,
    };
    source::recover(t, &mut a, c)?;
    // The serving role has no surviving transport on restart. Recover from
    // the last durable boundary for each request without repeating a fetch.
    let mut pending = std::collections::BTreeMap::new();
    let mut ended = BTreeSet::new();
    for r in &t.state.records {
        let data = &r["data"];
        if data.get("gitOperation").is_none() {
            continue;
        }
        let Some(id) = data["invocation"].as_str() else {
            continue;
        };
        match r["type"].as_str() {
            Some("request-ended") => {
                ended.insert(id);
                pending.remove(id);
            }
            Some("invocation-dispatched" | "access-decision") if !ended.contains(id) => {
                pending.insert(
                    id.to_owned(),
                    (r["type"] == "invocation-dispatched", data.clone()),
                );
            }
            _ => {}
        }
    }
    for (dispatched, mut data) in pending.into_values() {
        if dispatched {
            data["outcome"] = json!("unknown");
            data["ruleId"] = json!("IMP-007");
            data["cause"] =
                json!("The controller stopped or restarted before the git reply was recorded.");
        } else {
            git_record_failed(&mut data);
            data["cause"] =
                json!("The controller stopped or restarted before the git request was sent.");
        }
        record(t, &mut a, c, "request-ended", data)?;
    }
    // End every undispatched waiter before any ask it depended on.
    while let Some(i) = t
        .state
        .invocations
        .iter()
        .position(|v| v["state"] == "in-progress" && v.get("guard_wait").is_some())
    {
        reject_unsent(t, &mut a, c, i, UnsentDispatch::DecisionKept)?;
    }
    let mut next = 0;
    while next < t.state.invocations.len() {
        let i = next;
        next += 1;
        if t.state.invocations[i]["private_exchange"] == true
            && t.state.invocations[i]["state"] == "in-progress"
        {
            let v = &mut t.state.invocations[i];
            v["state"] = json!("unknown");
            let data = json!({"invocation":v["id"],"target":v["target"],"operation":v["operation"],"client":v["client"],"caller":v["caller"],"ruleId":"IMP-007","outcome":"unknown"});
            t.records
                .push(a.record(&mut t.state, &mut t.feed, c, "invocation-ended", data)?);
            continue;
        }
        if crate::secrets::recover(t, &mut a, c, i)? {
            continue;
        }
        if t.state.invocations[i]["state"] == "in-progress" {
            let v = &t.state.invocations[i];
            if (v.get("erasure").is_some() && !handed(v))
                || v.get("guard_wait").is_some()
                || (v["discovery"] == "pending" && v["hook"] != true)
            {
                let removed = v.get("previous").is_none();
                reject_unsent(t, &mut a, c, i, UnsentDispatch::DecisionKept)?;
                if removed {
                    next -= 1;
                }
                continue;
            }
            if crate::retirement::interrupted(t, &mut a, c, i)? {
                continue;
            }
            if awaiting_implementation(&t.state.invocations[i]) {
                t.state.invocations[i]["unanswered_or_succeeded"] = json!(true);
            }
            if let Some(id) = t.state.invocations[i].get("retirement_of")
                && let Some(o) = t.state.objects.iter_mut().find(|o| o["id"] == *id)
            {
                o["shutdown"] = json!("unknown");
            }
            let cause = explain::outcome_cause(&t.state.invocations[i], "unknown", "IMP-007")?;
            finish(
                t,
                &mut a,
                c,
                i,
                "unknown",
                json!({}),
                json!([]),
                Some(vec![cause]),
            )?;
            let v = &t.state.invocations[i];
            if v["hook"] == true
                && v["operation"] == c.qualified("sign-out-hook.v1")
                && let Some(parent) = v.get("setup_parent")
                && let Some(parent) = t.state.invocations.iter().find(|s| s["id"] == *parent)
            {
                if parent["operation"] == c.qualified("sign-in.v1")
                    && parent["sign_in"]["phase"] == "undo-pending"
                    && parent["sign_in"]["undo"]["hook"] == v["id"]
                {
                    let (object, id, hook) = (
                        parent["object"].clone(),
                        parent["id"].clone(),
                        v["id"].clone(),
                    );
                    sign_in::undo_ended(t, &object, &id, &hook, "unknown", &evidence.time)?;
                } else if parent["setup"]["phase"] == "undo-pending" {
                    let (object, hook) = (parent["object"].clone(), v["id"].clone());
                    crate::lifecycle::report_sign_in_undone(
                        t,
                        &object,
                        "unknown",
                        &hook,
                        &evidence.time,
                        false,
                    )?;
                }
            }
        }
    }
    crate::guard_ask::recovered(t, &mut a, c)?;
    for invocation in &mut t.state.invocations {
        compact_ended_invocation(invocation, c);
    }
    t.decisions.push(decision(
        "recover-interrupted-invocations",
        &["IMP-007", "OPS-013", "OPS-018"],
        &["DL2", "DL10"],
        json!({}),
        vec![],
    ));
    t.reply = json!({"restored":true});
    Ok(())
}

/// A hook is an invocation with a stable per-object key and no Conduit. It is
/// authorized by its setup, and retains the caller and filters of that invocation.
pub(crate) fn setup_hook(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    parent: usize,
    object: &Value,
    implementation: &Value,
) -> Result<()> {
    hook(t, a, c, parent, object, implementation, "setup-hook.v1")
}

fn previous_hook(s: &crate::State, object: &Value, operation: &str) -> Option<usize> {
    s.invocations.iter().position(|v| {
        v["hook"] == true && v["target"] == object["id"] && v["operation"] == operation
    })
}

pub(crate) fn hook_needs_dispatch(s: &crate::State, object: &Value, operation: &str) -> bool {
    previous_hook(s, object, operation).is_none_or(|i| s.invocations[i]["state"] == "failed")
}

pub(crate) fn hook(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    parent: usize,
    object: &Value,
    implementation: &Value,
    name: &str,
) -> Result<()> {
    let p = t.state.invocations[parent].clone();
    let op = c.qualified(name);
    let previous = previous_hook(&t.state, object, &op);
    if let Some(i) = previous
        && t.state.invocations[i]["state"] != "failed"
    {
        let old = t.state.invocations[i].clone();
        t.state.invocations[parent]["setup"]["phase"] = json!("hook-pending");
        t.state.invocations[i]["setup_parent"] = p["id"].clone();
        t.decisions.push(decision(
            "keep-hook-outcome",
            &["OPS-021", "OPS-028"],
            &[],
            json!({"hook":old["id"]}),
            vec![],
        ));
        return crate::lifecycle::child_ended(t, a, c, i);
    }
    t.state.invocations[parent]["setup"]["phase"] = json!("hook-pending");
    let id = dispatch_hook(
        t,
        a,
        c,
        parent,
        object,
        (op, implementation),
        HookKey::Stable(previous),
        None,
    )?;
    t.decisions.push(decision(
        "dispatch-setup-hook",
        &[
            "LIF-044", "LIF-045", "OPS-021", "OPS-028", "ACC-018", "IMP-002",
        ],
        &[],
        json!({"hook":id}),
        vec![],
    ));
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn setup_sign_in_hook(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    parent: usize,
    object: &Value,
    name: &str,
    promises: &[&str],
    login: Option<&str>,
) -> Result<bool> {
    let op = c.qualified(name);
    let Some(implementation) = object["resolved_implementations"].get(&op) else {
        return Ok(false);
    };
    let id = dispatch_hook(
        t,
        a,
        c,
        parent,
        object,
        (op, implementation),
        HookKey::Fresh,
        login,
    )?;
    let decision_name = match name {
        "model-account-hook.v1" => "dispatch-account-check",
        "sign-in-hook.v1" => "dispatch-sign-in-hook",
        _ => "dispatch-sign-out",
    };
    t.decisions.push(decision(
        decision_name,
        promises,
        &[],
        json!({"hook":id}),
        vec![],
    ));
    Ok(true)
}

enum HookKey {
    Stable(Option<usize>),
    Fresh,
}

pub(crate) fn keyed_hook(item: &Value, operation: &str) -> bool {
    item["plain"] == true
        && item["keyed"]
            .as_array()
            .is_some_and(|hooks| hooks.iter().any(|hook| hook.as_str() == Some(operation)))
}

#[allow(clippy::too_many_arguments)]
fn dispatch_hook(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    parent: usize,
    object: &Value,
    (op, implementation): (String, &Value),
    key: HookKey,
    login: Option<&str>,
) -> Result<Value> {
    let p = t.state.invocations[parent].clone();
    let (key, previous) = match key {
        HookKey::Stable(previous) => (
            json!(format!("{}:{op}", object["id"].as_str().unwrap())),
            previous,
        ),
        HookKey::Fresh => (Value::Null, None),
    };
    let target = crate::registration::publication_object(object, c)?;
    let (_, _, contract) = schemas::operation(&target, &op, &c.core_package)?;
    let id = if let Some(i) = previous {
        t.state.invocations[i]["id"].clone()
    } else {
        json!(a.next(&mut t.state)?)
    };
    let attempt = previous
        .and_then(|i| t.state.invocations[i]["attempt"].as_u64())
        .unwrap_or(0)
        + 1;
    let item = &implementation["item"];
    let keyed = keyed_hook(item, &op);
    let mut v = json!({"id":id,"key":key,"hook":true,"setup_parent":p["id"],"serving":p["id"],"sender":p["sender"],"caller":p["caller"],"target":object["id"],"operation":op,"arguments":{},"filters":p["filters"],"state":"in-progress","plain":item["plain"] == true && !keyed,"contract":contract,"held_target":target,"implementation":implementation,"needs_result":false,"attempt":attempt,"config":object["config"],"revision":object["revision"]});
    if let Some(login) = login {
        v["sign_in_login"] = json!(login);
    }
    if let Some(id) = p.get("retirement_of") {
        v["retirement_of"] = id.clone();
    }
    if v["plain"] != true {
        v["discovery"] = json!("pending");
        if let Some(i) = previous {
            v["previous"] = t.state.invocations[i].clone();
        }
    }
    if let Some(i) = previous {
        t.state.invocations[i] = v.clone();
    } else {
        t.state.invocations.push(v.clone());
    }
    if v["plain"] != true {
        t.external_intents.push(discovery_intent(&v, c));
    } else {
        record_hook_dispatch(t, a, c, &v)?;
        t.external_intents.push(intent(&v, &t.state, c)?);
    }
    t.reply = json!({"pending":true,"invocation":p["id"],"hook":id});
    Ok(id)
}

pub(crate) fn record_hook_dispatch(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    v: &Value,
) -> Result<()> {
    record(
        t,
        a,
        c,
        "invocation-dispatched",
        json!({"target":v["target"],"invocation":v["id"],"caller":v["caller"],"consumer":v["sender"],"serving":v["serving"],"operation":v["operation"],"attempt":v["attempt"]}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Input,
        access::{AccessRequest, Identity},
        explain::tests::{assert_cause, evidence, fixture, transition},
        step,
    };
    use std::collections::BTreeMap;

    #[test]
    fn keyed_hooks_read_plain_per_call() {
        const CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
        let (t, c) = call_fixture(false, json!({}));
        let setup = c.qualified("setup-hook.v1");
        let sign_out = c.qualified("sign-out-hook.v1");
        let extension = mark(&c, "implementation-interface");
        let item = json!({
            "plain":true,
            "tools":{&setup:"setup_hook",&sign_out:"sign_out_hook"},
            "keyed":[setup]
        });
        assert!(keyed_hook(&item, &setup));
        assert!(!keyed_hook(&item, &sign_out));
        assert!(!keyed_hook(&json!({"keyed":[setup]}), &setup));
        assert!(!keyed_hook(&json!({"plain":true}), &setup));

        let key = format!("s1:{setup}");
        let mut v = t.state.invocations[0].clone();
        v["hook"] = json!(true);
        v["operation"] = json!(setup);
        v["key"] = json!(key);
        v["target"] = json!("s1");
        v["implementation"] = json!({"item":item});
        let call = dispatch_intent(&v, false, &c);
        let params = &call["call"]["params"];
        let meta = &params["_meta"];
        assert_eq!(params["name"], "setup_hook");
        assert_eq!(meta[mark(&c, "operation")], setup);
        assert_eq!(meta[mark(&c, "idempotencyKey")], key);
        assert_eq!(meta.get(mark(&c, "conduit")), None);
        assert_eq!(
            meta[CAPABILITIES],
            json!({"extensions":{&extension:{"revision":"v0"}}})
        );
        assert_eq!(
            dispatch_intent(&v, true, &c)["call"]["params"]["_meta"][CAPABILITIES],
            json!({"extensions":{&extension:{"revision":"v0"}},"elicitation":{"url":{}}})
        );

        let mut plain = v.clone();
        plain["operation"] = json!(sign_out);
        plain["plain"] = json!(true);
        plain["key"] = Value::Null;
        let call = dispatch_intent(&plain, false, &c);
        assert_eq!(call["call"]["params"]["name"], "sign_out_hook");
        assert_eq!(call["call"]["params"].get("_meta"), None);

        v["implementation"] = json!({"item":{"command":["x"]}});
        let call = dispatch_intent(&v, false, &c);
        assert_eq!(call["call"]["params"]["name"], "setup-hook.v1");
        let meta = &call["call"]["params"]["_meta"];
        assert_eq!(meta[mark(&c, "operation")], setup);
        // IFC-037 applies to every call with Conduit's keys.
        assert_eq!(
            meta[CAPABILITIES],
            json!({"extensions":{extension:{"revision":"v0"}}})
        );
    }

    #[test]
    fn intent_declares_url_elicitation_only_toward_sign_in_types() {
        const CAP: &str = "io.modelcontextprotocol/clientCapabilities";
        let (_, c) = fixture();
        let v = json!({
            "id": "v1",
            "attempt": 1,
            "target": "s1",
            "operation": "example.org/p#ping.v1",
            "arguments": {"x": 1},
            "implementation": {"item": {}},
            "caller": "r",
            "conduit": "k",
            "filters": [],
            "config": {},
            "revision": "1",
            "key": null
        });
        let without_url = dispatch_intent(&v, false, &c);
        let meta = without_url["call"]["params"]["_meta"].as_object().unwrap();
        let extension = json!({mark(&c, "implementation-interface"):{"revision":"v0"}});
        assert_eq!(meta.len(), 9);
        assert_eq!(meta[CAP], json!({"extensions":extension}));

        let first = dispatch_intent(&v, true, &c);
        let mut with_url = first.clone();
        let meta = with_url["call"]["params"]["_meta"].as_object_mut().unwrap();
        assert_eq!(meta.len(), 9);
        assert_eq!(
            meta[CAP],
            json!({"extensions":extension,"elicitation":{"url":{}}})
        );
        meta.get_mut(CAP)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove("elicitation");
        assert_eq!(with_url, without_url);

        let mut p = v.clone();
        p["plain"] = json!(true);
        p["implementation"] = json!({"item":{"tools":{"example.org/p#ping.v1":"ping_tool"}}});
        assert_eq!(
            dispatch_intent(&p, false, &c)["call"]["params"],
            json!({"name":"ping_tool","arguments":{"x":1}})
        );
        assert_eq!(
            dispatch_intent(&p, true, &c)["call"]["params"],
            json!({
                "name": "ping_tool",
                "arguments": {"x": 1},
                "_meta": {CAP: {"elicitation": {"url": {}}}}
            })
        );

        for object in [
            json!({"id":"s1","kind":"Agent","name":"signed"}),
            json!({"id":"s1","kind":"Agent","name":"signed","spec":{"type":"x"},"held":{}}),
            json!({"id":"other","kind":"Agent"}),
        ] {
            let state = State {
                objects: vec![object],
                ..State::default()
            };
            assert_eq!(intent(&v, &state, &c).unwrap(), without_url);
        }

        let responses = json!({"sign-in":{"action":"accept"}});
        let mut retry = retry_intent(&first, "impl-state-1", responses.as_object().unwrap());
        let params = retry["call"]["params"].as_object_mut().unwrap();
        assert_eq!(params.remove("requestState"), Some(json!("impl-state-1")));
        assert_eq!(params.remove("inputResponses"), Some(responses));
        assert_eq!(retry, first);
    }

    #[test]
    fn sign_in_hook_uses_baseline_revision_on_dispatch_and_resend() {
        const VERSION: &str = "io.modelcontextprotocol/protocolVersion";
        const CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
        let (mut state, c) = fixture();
        let mut environment = c.core_environment.clone();
        let contracts = &mut environment.scopes.get_mut("core").unwrap().contracts;
        contracts.get_mut("type.v1").unwrap()["spec"]["signIn"] =
            json!({"modelAccount":"/account"});
        let indexes = json!({"core":contracts});
        let target = state
            .objects
            .iter_mut()
            .find(|o| o["id"] == "agent")
            .unwrap();
        target["held"] =
            json!({"environment":environment,"indexes":indexes,"contexts":{},"scope":"core"});

        let sign_in = c.qualified("sign-in-hook.v1");
        let account = c.qualified("model-account-hook.v1");
        let mut hook = json!({
            "id":"hook","attempt":1,"state":"in-progress","hook":true,"plain":true,
            "operation":sign_in,"target":"agent","arguments":{},
            "contract":{"spec":{"effect":"Begin the object client login."}},
            "implementation":{"item":{"plain":true,"tools":{&sign_in:"sign_in_hook",&account:"account_hook"}}}
        });
        let mut check = hook.clone();
        check["operation"] = json!(account);
        let check = intent(&check, &state, &c).unwrap();
        let params = &check["call"]["params"];
        assert_eq!(params["name"], "account_hook");
        assert_eq!(params["_meta"].get(VERSION), None);
        assert_eq!(
            params["_meta"][CAPABILITIES],
            json!({"elicitation":{"url":{}}})
        );

        let plain = intent(&hook, &state, &c).unwrap();
        let params = &plain["call"]["params"];
        assert_eq!(params["name"], "sign_in_hook");
        assert_eq!(params["_meta"][VERSION], "2026-07-28");
        assert_eq!(
            params["_meta"][CAPABILITIES],
            json!({"elicitation":{"url":{}}})
        );

        hook["plain"] = json!(false);
        hook["implementation"]["item"]["keyed"] = json!([sign_in]);
        let keyed = intent(&hook, &state, &c).unwrap();
        let meta = &keyed["call"]["params"]["_meta"];
        assert_eq!(meta[VERSION], "2026-07-28");
        assert_eq!(
            meta[CAPABILITIES],
            json!({"elicitation":{"url":{}},"extensions":{mark(&c, "implementation-interface"):{"revision":"v0"}}})
        );

        // The keyed sign-in hook's call sent after its server/discover answer lists the extension.
        let mut discovering = state.clone();
        let mut pending = hook.clone();
        pending["discovery"] = json!("pending");
        discovering.invocations.push(pending);
        let discovered = complete_step(
            &transition(discovering),
            &c,
            Completion::Result {
                result: json!({"capabilities":{"extensions":{mark(&c, "implementation-interface"):{"revision":"v0"}}}}),
            },
        );
        let sent = &discovered.external_intents.last().unwrap()["call"];
        assert_eq!(sent["method"], "tools/call");
        assert_eq!(sent["params"]["_meta"][VERSION], "2026-07-28");
        assert_eq!(*sent, keyed["call"]);

        // Exercise the shared resend builder with a read-only fixture. The real hook's
        // effect precludes a resend for this protocol error under IFC-046.
        hook["contract"]["spec"] = json!({});
        state.invocations.push(hook);
        let resent = answer(&transition(state), &c, rpc(-32020, Value::Null));
        assert_eq!(resent.external_intents[0]["kind"], "refresh-tools-and-call");
        assert_eq!(resent.external_intents[0]["call"], keyed["call"]);
    }

    #[test]
    fn respond_without_a_waiting_sign_in_is_refused_and_recorded() {
        let (state, c) = fixture();
        let ids: Vec<_> = (1..50)
            .map(|n| format!("00000000-0000-4000-8046-a0000000{n:04}"))
            .collect();
        let input: Input = serde_json::from_value(json!({
            "kind": "respond",
            "evidence": {"time":"2026-11-09T13:00:00Z","ids":ids},
            "invocation": "absent-invocation",
            "attempt": 1,
            "identity": {"kind":"object","id":"root"},
            "responses": {"url":{"action":"accept"}},
            "meta": {}
        }))
        .unwrap();
        let t = step(&state, input, &c).unwrap();
        assert_eq!(t.reply["error"]["code"], -32602);
        let message = "invocation absent-invocation is not a sign-in.v1 waiting at attempt 1 for a retry from this Interface, so the retry was not passed on";
        assert_eq!(t.reply["error"]["message"], message);
        let data = &t.reply["error"]["data"];
        assert_eq!(data[mark(&c, "reason")], "invalid");
        let diagnostics = data["diagnostics"].as_array().unwrap();
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0]["ruleId"], "IFC-049");
        assert_eq!(diagnostics[0]["message"]["text"], message);
        assert_eq!(t.records.len(), 1);
        assert_eq!(t.records[0]["type"], "request-ended");
        assert_eq!(t.records[0]["data"]["reason"], "invalid");
        assert_eq!(t.records[0]["data"]["ruleId"], "IFC-049");
        assert_eq!(t.records[0]["data"]["invocation"], "absent-invocation");
        assert!(t.input_required.is_empty());
        assert!(t.external_intents.is_empty());
        assert_eq!(t.state.invocations, state.invocations);
        assert_eq!(t.decisions.len(), 1);
        assert_eq!(t.decisions[0].action, "refuse-input-response");
    }

    fn call_fixture(plain: bool, spec: Value) -> (Transition, Context) {
        let (mut state, c, _) = repeat_fixture(false);
        state.invocations.push(json!({
            "id":"invocation-id","plain":plain,"contract":{"spec":spec},"state":"in-progress",
            "attempt":1,"operation":c.qualified("reserved.v1"),"target":"management",
            "held_target":state.objects[3],"sender":"root","caller":"root"
        }));
        (transition(state), c)
    }

    #[test]
    fn sign_in_hook_call_carries_asked_login() {
        let (t, c) = call_fixture(false, json!({}));
        let mut v = t.state.invocations[0].clone();
        let operation = c.qualified("sign-in-hook.v1");
        let key = mark(&c, "signInLogin");
        v["operation"] = json!(operation);
        v["implementation"] = json!({"item":{"command":["x"]}});
        v["sign_in_login"] = json!("device");
        let params = |v: &Value| dispatch_intent(v, false, &c)["call"]["params"].clone();
        assert_eq!(params(&v)["_meta"][&key], json!({"name":"device"}));
        v.as_object_mut().unwrap().remove("sign_in_login");
        assert!(params(&v)["_meta"].get(&key).is_none());

        v["implementation"] = json!({"item":{
            "plain":true,"tools":{&operation:"sign_in_hook"},"keyed":[operation]
        }});
        v["sign_in_login"] = json!("device");
        let keyed = params(&v);
        assert_eq!(keyed["name"], "sign_in_hook");
        assert_eq!(keyed["_meta"][&key], json!({"name":"device"}));

        v["implementation"]["item"]
            .as_object_mut()
            .unwrap()
            .remove("keyed");
        v["plain"] = json!(true);
        let plain = params(&v);
        assert_eq!(plain["name"], "sign_in_hook");
        assert!(plain.get("_meta").is_none());
    }

    fn unused_evidence(state: &State) -> Evidence {
        let mut next = evidence();
        next.ids.retain(|id| !state.allocated_ids.contains(id));
        next
    }

    fn interrupted_setup() -> (Transition, Context) {
        let (mut state, c) = fixture();
        let inspect = c.qualified("inspect.v1");
        let reconcile = c.qualified("reconcile.v1");
        let pool = &mut state.objects[5];
        let contracts = &mut pool["schema_environment"]["scopes"]["core"]["contracts"];
        contracts["type.v1"]["spec"]["records"]["outputs"] = json!(true);
        contracts["type.v1"]["spec"]["offers"] = json!(["#capability.v1"]);
        contracts["capability.v1"] =
            json!({"kind":"Capability","spec":{"operations":[inspect,reconcile]}});
        contracts["inspect.v1"] = json!({"kind":"Operation","metadata":{"name":"inspect.v1"},
            "spec":{"inputSchema":{"type":"object"},"outputSchema":{"type":"object"}}});
        for operation in [&inspect, &reconcile] {
            pool["resolved_implementations"][operation] = json!({"source":"controller"});
        }
        let held_pool = pool.clone();
        state
            .objects
            .push(json!({"id":"o1","kind":"Resource","name":"shared",
            "owner":"owners","state":"registered"}));
        for caller in ["root", "agent"] {
            state
                .objects
                .push(json!({"id":format!("{caller}-owners"),"kind":"Conduit",
                "local_name":"owners","consumer":caller,"target":"owners","state":"ready",
                "open":true,"protocol":"mcp","operations":[inspect,reconcile]}));
        }
        state
            .invocations
            .push(json!({"id":"s1","operation":c.qualified("set-up.v1"),
            "state":"in-progress","object":"o1","target":"owners","held_target":held_pool,
            "caller":"root","sender":"root","attempt":1}));
        let mut evidence = evidence();
        evidence.time = "2026-11-09T12:30:00Z".into();
        let recovered = step(&state, Input::Recover { evidence }, &c).unwrap();
        (recovered, c)
    }

    fn inspect_setup(
        state: &State,
        c: &Context,
        caller: &str,
        time: &str,
        key: Option<&str>,
    ) -> Transition {
        let mut evidence = unused_evidence(state);
        evidence.time = time.into();
        step(
            state,
            Input::Invoke {
                evidence,
                request: AccessRequest {
                    identity: Identity::Object {
                        id: caller.into(),
                        client: None,
                    },
                    tool: "owners.inspect.v1".into(),
                    arguments: json!({"object":{"kind":"Resource","name":"shared"}}),
                    serving: None,
                    readable: true,
                    authority_readable: true,
                    client_capabilities: None,
                    sign_in_login: None,
                    sign_in_return: None,
                },
                key: key.map(str::to_owned),
                archive: None,
            },
            c,
        )
        .unwrap()
    }

    #[test]
    fn missing_erasure_binding_is_a_structured_refusal() {
        let (mut s, ctx) = settings_fixture();
        s.trust = serde_json::from_value(json!({"active":{
            "record_source":"local","controller":"test","root":"root","fence":1,
            "clients":{},"keys":{},"approvals":{},"evidence":{},"invitations":{},"pending":{},
            "codes":{"generation":"test","verifiers":[],"delivery":"unconfirmed"},
            "attempts":0,"unfinished":{},"notices":[]
        }}))
        .unwrap();
        let contract = json!({"kind":"Operation","spec":{"destroysData":true}});
        for id in ["o1", "missing"] {
            let route = json!({"operation":ctx.qualified("purge.v1"),"target":"o1","conduit":"o1",
                "arguments":{"resourceId":id,"revision":"initial-revision"}});
            let result = crate::confirmation::resolve(
                &s,
                &ctx,
                &route,
                &contract,
                None,
                &[],
                &evidence().time,
            );
            let Ok(crate::confirmation::Resolution::Rejected(rejection)) = result else {
                panic!("resolution must return a structured refusal");
            };
            assert_eq!(
                (rejection.reason, rejection.rule.as_str()),
                if id == "o1" {
                    ("unavailable", "LIF-035")
                } else {
                    ("invalid", "OPS-029")
                }
            );
        }
    }

    fn settings_fixture() -> (State, Context) {
        let (mut t, c) = interrupted_setup();
        t.state.invocations.clear();
        let resource = t
            .state
            .objects
            .iter_mut()
            .find(|o| o["id"] == "o1")
            .unwrap();
        resource["config"] = json!({"limit":10,"label":"original"});
        resource["revision"] = json!("initial-revision");
        (t.state, c)
    }

    fn complete_control(
        mut state: State,
        c: &Context,
        id: &str,
        changes: Value,
        arguments: Value,
        completion: Completion,
    ) -> State {
        let resource = access::object_by_id(&state, &json!("o1")).unwrap();
        state.invocations.push(json!({
            "id":id,"attempt":1,"operation":c.qualified("configure.v1"),
            "target":"o1","held_target":resource,"caller":"root","sender":"root",
            "plain":false,"state":"in-progress","arguments":arguments,
            "contract":{"spec":{"changes":changes}}
        }));
        step(
            &state,
            Input::Complete {
                evidence: unused_evidence(&state),
                invocation: id.into(),
                attempt: 1,
                completion,
            },
            c,
        )
        .unwrap()
        .state
    }

    fn inspect_settings(state: &State, c: &Context) -> Value {
        let inspected = inspect_setup(state, c, "root", &evidence().time, None);
        assert_eq!(inspected.reply["isError"], false);
        inspected.reply["structuredContent"].clone()
    }

    fn unknown_setting(c: &Context, invocation: &str) -> Value {
        json!({"state":"unknown","control":c.qualified("configure.v1"),"invocation":invocation})
    }

    fn control_request_fixture() -> (State, Context, AccessRequest) {
        let (mut state, c) = settings_fixture();
        let operation = c.qualified("configure.v1");
        let resource = state.objects.iter_mut().find(|o| o["id"] == "o1").unwrap();
        let mut environment = json!(c.core_environment);
        let contracts = &mut environment["scopes"]["core"]["contracts"];
        // This target offers only the control capability used in this fixture.
        contracts.as_object_mut().unwrap().remove("test.v1");
        contracts["type.v1"]["spec"]["controls"] = json!([operation]);
        contracts["type.v1"]["spec"]["offers"] = json!(["#capability.v1"]);
        contracts["capability.v1"] = json!({"kind":"Capability","spec":{"operations":[operation]}});
        contracts["configure.v1"] = json!({
            "kind":"Operation","metadata":{"name":"configure.v1"},"spec":{
                "deduplicates":true,"changes":{"limit":"/limit","label":"/label"},
                "inputSchema":{"type":"object","properties":{
                    "revision":{"type":"string"},"limit":{"type":"integer"},
                    "label":{"type":"string","default":"default label"}
                },"required":["revision"]}
            }
        });
        resource["schema_environment"] = environment;
        resource["type"] = json!(c.qualified("type.v1"));
        resource["contract_scope"] = json!("core");
        resource["type_controls"] = json!([operation]);
        resource["state"] = json!("ready");
        resource["resolved_implementations"][&operation] =
            json!({"source":"project","item":{"command":["test"]}});
        state.objects.push(json!({
            "id":"root-settings","kind":"Conduit","name":"root-settings","local_name":"settings",
            "consumer":"root","target":"o1","state":"ready","open":true,
            "protocol":"mcp","operations":[operation]
        }));
        let request = AccessRequest {
            identity: Identity::Object {
                id: "root".into(),
                client: None,
            },
            tool: "settings.configure.v1".into(),
            arguments: json!({"revision":"initial-revision","limit":20}),
            serving: None,
            readable: true,
            authority_readable: true,
            client_capabilities: None,
            sign_in_login: None,
            sign_in_return: None,
        };
        (state, c, request)
    }

    fn invoke_control(
        state: &State,
        c: &Context,
        request: &AccessRequest,
        key: &str,
    ) -> Transition {
        let result = step(
            state,
            Input::Invoke {
                evidence: unused_evidence(state),
                request: request.clone(),
                key: Some(key.into()),
                archive: None,
            },
            c,
        )
        .unwrap();
        assert_eq!(result.reply["pending"], true, "{}", result.reply);
        result
    }

    fn control_completion(t: &Transition, completion: Completion) -> Input {
        Input::Complete {
            evidence: unused_evidence(&t.state),
            invocation: t.reply["invocation"].as_str().unwrap().into(),
            attempt: t.reply["attempt"].as_u64().unwrap(),
            completion,
        }
    }

    fn answer_control(t: &Transition, c: &Context, outcome: &str) -> Transition {
        let ready = step(&t.state, control_completion(t, advertised_extension(c)), c).unwrap();
        assert_eq!(ready.reply["pending"], true);
        let answer = Completion::Result {
            result: json!({"content":[],"_meta":{mark(c, "outcome"):outcome},"isError":outcome!="succeeded"}),
        };
        let ended = step(&ready.state, control_completion(&ready, answer), c).unwrap();
        assert_eq!(ended.reply["_meta"][mark(c, "outcome")], outcome);
        ended
    }

    fn held_copy_without_fields(mut v: Value) -> Value {
        v.as_object_mut().unwrap().remove("held_target");
        v.as_object_mut().unwrap().remove("implementation");
        v
    }

    // Captured on main e13f4c9a without order 311: canonical hashes cover every key/value.
    // Includes order 272's supplied-only control inputs and order 275's core environment.
    fn held_copy_baseline(label: &str, value: &Value, expected: &str) {
        let digest = packages::bytes_digest(&serde_json_canonicalizer::to_vec(value).unwrap());
        assert_eq!(digest, expected, "baseline {label}");
    }

    fn held_copy_reconcile(state: &State, c: &Context, id: &Value) -> Transition {
        let (_, _, mut request) = control_request_fixture();
        request.tool = "owners.reconcile.v1".into();
        request.arguments = json!({"invocation":id,"occurred":true,"checked":"observed"});
        let result = step(
            state,
            Input::Invoke {
                evidence: unused_evidence(state),
                request,
                key: None,
                archive: None,
            },
            c,
        )
        .unwrap();
        assert_eq!(result.reply["isError"], false);
        result
    }

    #[test]
    fn reconciling_an_open_neither_opens_nor_installs_provenance() {
        let (mut t, c) = interrupted_setup();
        let v = &mut t.state.invocations[0];
        v["operation"] = json!(c.qualified("open.v1"));
        v["management"] = json!(true);
        v["opening_provenance"] = json!({"test":true});
        let o = t
            .state
            .objects
            .iter_mut()
            .find(|o| o["id"] == "o1")
            .unwrap();
        o["kind"] = json!("Conduit");
        o["consumer"] = json!("agent");
        o["target"] = json!("owners");
        o["open"] = json!(false);
        let original = o.clone();
        let reconciled = held_copy_reconcile(&t.state, &c, &json!("s1"));
        assert_eq!(
            access::object_by_id(&reconciled.state, &json!("o1")),
            Some(&original)
        );
        assert_eq!(reconciled.state.invocations[0]["state"], "succeeded");
    }

    #[test]
    fn held_copy_record_fallback_preserves_legacy_content() {
        // REC-002, CTR-004: a conservative compaction check must not reject a
        // record that the existing schema resolver and content rule accepted.
        for (label, ty, operation, inputs, outputs) in [
            (
                "null spec",
                json!({"kind":"Type","spec":null}),
                "read.v1",
                false,
                false,
            ),
            (
                "array spec",
                json!({"kind":"Type","spec":[]}),
                "read.v1",
                false,
                false,
            ),
            (
                "other kind",
                json!({"kind":"Schema","spec":{}}),
                "read.v1",
                false,
                false,
            ),
            (
                "legacy flags",
                json!({"kind":"Schema","spec":{"records":{"inputs":true,"outputs":true}}}),
                "read.v1",
                true,
                true,
            ),
            (
                "lift without spec",
                json!({"kind":"Type"}),
                "lift.v1",
                true,
                false,
            ),
        ] {
            let (mut t, c) =
                recording_fixture(operation, json!({"type":"object"}), json!({"value":7}));
            let v = &mut t.state.invocations[0];
            v["state"] = json!("succeeded");
            v["implementation"] = json!({"source":"controller"});
            v["held_target"]["schema_environment"]["scopes"]["core"]["contracts"]["recording.v1"] =
                ty;
            let target = v["held_target"].clone();
            let op = c.qualified(operation);
            assert!(schemas::operation(&target, "#recording.v1", &c.core_package).is_ok());
            assert_eq!(held_record_content(&target, &op, &c), None);
            compact_ended_invocation(v, &c);
            assert_eq!(v["held_target"], target);
            assert!(v.get("implementation").is_none());
            let evidence = evidence();
            let mut allocation = Allocation {
                evidence: &evidence,
                cursor: 0,
            };
            let result = record(
                &mut t,
                &mut allocation,
                &c,
                "invocation-ended",
                json!({"invocation":"invocation-id","outcome":"succeeded","outputs":{"answer":42}}),
            );
            assert!(
                result.is_ok(),
                "legacy record fallback failed for {label}: {result:?}"
            );
            assert_eq!(t.records.len(), 1);
            let data = &t.records[0]["data"];
            assert_eq!(
                data.get("inputs"),
                inputs.then(|| json!({"value":7})).as_ref(),
                "{label}"
            );
            assert_eq!(
                data.get("outputs"),
                outputs.then(|| json!({"answer":42})).as_ref(),
                "{label}"
            );
            assert_eq!(t.state.records, t.records);
        }
    }

    #[test]
    fn held_copy_dropped_at_each_end() {
        // OPS-008, OPS-009, OPS-014, DL2: only the two disposable fields change.
        let mut ended_entries = vec![];
        for outcome in ["succeeded", "failed", "unknown"] {
            let (state, c, request) = control_request_fixture();
            let pending = invoke_control(&state, &c, &request, "key");
            let ended = answer_control(&pending, &c, outcome);
            let v = &ended.state.invocations[0];
            let expected = match outcome {
                "succeeded" => {
                    "sha256:b84ffc114e23b7cdc24925084b6e8b4f8c4a9fc81be3b028461cbc8141b30094"
                }
                "failed" => {
                    "sha256:78f0e13bcbc11b8e361cb353d58a6de770a2c08f7437092296a813f7427d5e9c"
                }
                // Only the unknown invocation still holds the core contracts.
                // Its baseline excludes the deleted replacement operation.
                _ => "sha256:2402bf3e41775ed7a1b54e0d719691ce1d05d589c8e3c877aa840bd7a6f81e98",
            };
            held_copy_baseline(
                outcome,
                &if outcome == "unknown" {
                    // Pin the Type's newly explicit offer separately, keeping the
                    // original hash over every previously held field.
                    let mut original = v.clone();
                    let spec = &mut original["held_target"]["schema_environment"]["scopes"]["core"]
                        ["contracts"]["type.v1"]["spec"];
                    assert_eq!(
                        spec.as_object_mut().unwrap().remove("offers"),
                        Some(json!(["#capability.v1"]))
                    );
                    original
                } else {
                    held_copy_without_fields(v.clone())
                },
                expected,
            );
            if outcome == "unknown" {
                assert_eq!(
                    v["held_target"],
                    pending.state.invocations[0]["held_target"]
                );
                assert_eq!(
                    v["implementation"],
                    pending.state.invocations[0]["implementation"]
                );
                let reconciled = held_copy_reconcile(&ended.state, &c, &v["id"]);
                ended_entries.push(reconciled.state.invocations[0].clone());
            } else {
                ended_entries.push(v.clone());
            }
        }
        for v in ended_entries {
            assert!(
                v.get("implementation").is_none(),
                "ended implementation remains"
            );
            assert!(v.get("held_target").is_none(), "ended held_target remains");
        }
    }

    #[test]
    fn held_copy_end_record_unchanged() {
        // REC-002, CTR-004: capture all ending records, including their IDs and times.
        let mut entries = vec![];
        for keeps in [true, false] {
            let (mut state, c, request) = control_request_fixture();
            let target = state.objects.iter_mut().find(|o| o["id"] == "o1").unwrap();
            target["schema_environment"]["scopes"]["core"]["contracts"]["type.v1"]["spec"]["records"] =
                json!({"inputs":keeps,"outputs":keeps});
            let pending = invoke_control(&state, &c, &request, "key");
            let ended = answer_control(&pending, &c, "succeeded");
            // Verify the new field separately and keep both pre-epoch hashes.
            let mut original = ended.records.clone();
            for record in &mut original {
                assert_eq!(
                    record.as_object_mut().unwrap().remove("epoch"),
                    Some(json!(1))
                );
            }
            held_copy_baseline(
                if keeps {
                    "records-kept"
                } else {
                    "records-omitted"
                },
                &json!(original),
                if keeps {
                    "sha256:17e30171d1092481b17237d760f3bd4ea5f1ccc7eceaaa53991248d67f89c591"
                } else {
                    "sha256:99f4731185f01883e4879972c781874b26dce5666004b21ab1719022ba094937"
                },
            );
            let repeated = invoke_repeat(&ended.state, &c, &request);
            assert!(repeated.external_intents.is_empty());
            let record = repeated
                .records
                .iter()
                .find(|r| r["type"] == "request-ended")
                .unwrap();
            assert_eq!(record["data"].get("inputs").is_some(), keeps);
            if keeps {
                assert_eq!(
                    record["data"]["inputs"],
                    ended.state.invocations[0]["arguments"]
                );
            } else {
                assert!(ended.records.iter().all(
                    |r| r["data"].get("inputs").is_none() && r["data"].get("outputs").is_none()
                ));
            }
            entries.push((keeps, ended.state.invocations[0].clone()));
        }
        for (keeps, v) in entries {
            assert!(
                v.get("implementation").is_none(),
                "recording entry implementation remains"
            );
            assert_eq!(v.get("held_target").is_some(), keeps);
        }
    }

    #[test]
    fn held_copy_repeat_after_the_end_answers_as_before() {
        // OPS-008, OPS-009, OPS-034: repeats cannot compact legacy state as a side effect.
        let (mut state, c, request) = repeat_fixture(false);
        state.objects[3]["schema_environment"]["scopes"]["core"]["contracts"]["reserved.v1"]["spec"]
            ["outputSchema"] = json!({"type":"object"});
        let pending = invoke_repeat(&state, &c, &request);
        let ended = answer(
            &pending,
            &c,
            Completion::Result {
                result: json!({"content":[],"_meta":{mark(&c,"outcome"):"succeeded"},"structuredContent":{"answer":42}}),
            },
        );
        for expired in [false, true] {
            let current = if expired {
                step(
                    &ended.state,
                    Input::ExpireOutputs {
                        invocation: ended.state.invocations[0]["id"].as_str().unwrap().into(),
                    },
                    &c,
                )
                .unwrap()
                .state
            } else {
                ended.state.clone()
            };
            let mut legacy = current.clone();
            for field in ["held_target", "implementation"] {
                legacy.invocations[0][field] = pending.state.invocations[0][field].clone();
            }
            let repeated = invoke_repeat(&current, &c, &request);
            let old_repeat = invoke_repeat(&legacy, &c, &request);
            assert_eq!(repeated.reply, old_repeat.reply);
            assert_eq!(repeated.records, old_repeat.records);
            assert_eq!(
                json!(repeated.request_replies),
                json!(old_repeat.request_replies)
            );
            assert_eq!(repeated.state.invocations, current.invocations);
            assert_eq!(old_repeat.state.invocations, legacy.invocations);
            assert!(repeated.external_intents.is_empty());
            assert_eq!(
                repeated.reply["_meta"][mark(&c, "invocation")],
                current.invocations[0]["id"]
            );
            if expired {
                assert_eq!(repeated.reply["_meta"][mark(&c, "reason")], "conflict");
            } else {
                assert_eq!(repeated.reply["structuredContent"], json!({"answer":42}));
            }
        }
        assert!(
            ended.state.invocations[0].get("held_target").is_none(),
            "repeat entry held_target remains"
        );
    }

    #[test]
    fn held_copy_inspection_reads_ended_controls() {
        // REV-007, REV-009, REV-010: reconciliation does not settle unknown settings.
        let (state, c, mut request) = control_request_fixture();
        let pending = invoke_control(&state, &c, &request, "first");
        let unknown = answer_control(&pending, &c, "unknown");
        let id = &unknown.state.invocations[0]["id"];
        let before = inspect_settings(&unknown.state, &c)["status"]["settings"].clone();
        assert_eq!(before["/limit"], unknown_setting(&c, id.as_str().unwrap()));
        let reconciled = held_copy_reconcile(&unknown.state, &c, id);
        assert_eq!(
            inspect_settings(&reconciled.state, &c)["status"]["settings"],
            before
        );
        assert_eq!(
            reconciled.state.invocations[0]["contract"],
            unknown.state.invocations[0]["contract"]
        );
        request.arguments["revision"] = inspect_settings(&reconciled.state, &c)["revision"].clone();
        let later = invoke_control(&reconciled.state, &c, &request, "later");
        let succeeded = answer_control(&later, &c, "succeeded");
        assert!(
            inspect_settings(&succeeded.state, &c)["status"]["settings"]
                .get("/limit")
                .is_none()
        );
        for v in succeeded
            .state
            .invocations
            .iter()
            .filter(|v| v["operation"] == c.qualified("configure.v1"))
        {
            assert!(
                v.get("implementation").is_none(),
                "inspected control implementation remains"
            );
            assert!(v.get("held_target").is_none());
        }
    }

    #[test]
    fn held_copy_restored_after_a_refused_redispatch() {
        // OPS-024, REV-009, REC-007: an unsent redispatch restores the failed control.
        let (state, c, request) = control_request_fixture();
        let pending = invoke_control(&state, &c, &request, "key");
        let failed = answer_control(&pending, &c, "failed");
        let before = inspect_settings(&failed.state, &c)["status"]["settings"].clone();
        let retry = invoke_control(&failed.state, &c, &request, "key");
        assert_eq!(
            retry.state.invocations[0]["previous"],
            failed.state.invocations[0]
        );
        assert_eq!(retry.state.invocations[0]["discovery"], "pending");
        let restored = step(
            &retry.state,
            Input::Recover {
                evidence: unused_evidence(&retry.state),
            },
            &c,
        )
        .unwrap();
        let v = &restored.state.invocations[0];
        assert_eq!(v["state"], "failed");
        assert_eq!(v["contract"], failed.state.invocations[0]["contract"]);
        assert_eq!(
            inspect_settings(&restored.state, &c)["status"]["settings"],
            before
        );
        assert!(
            v.get("implementation").is_none(),
            "restored implementation remains"
        );
        assert!(v.get("held_target").is_none());
    }

    #[test]
    fn held_copy_recover_compacts_earlier_entries() {
        // DL2, DL10, IMP-007: migration is idempotent and leaves uncertain work held.
        let (mut state, c, request) = control_request_fixture();
        state.objects.iter_mut().find(|o| o["id"] == "o1").unwrap()["schema_environment"]["scopes"]
            ["core"]["contracts"]["configure.v1"]["spec"]["outputSchema"] =
            json!({"type":"object"});
        let pending = invoke_control(&state, &c, &request, "key");
        let ended = answer_control(&pending, &c, "succeeded");
        let mut legacy = ended.state.clone();
        for field in ["held_target", "implementation"] {
            legacy.invocations[0][field] = pending.state.invocations[0][field].clone();
        }
        let original = legacy.invocations[0].clone();
        for (id, outcome) in [
            ("failed", "failed"),
            ("reconciled", "succeeded"),
            ("recording", "succeeded"),
            ("missing-type", "failed"),
            ("unknown", "unknown"),
            ("interrupted", "in-progress"),
        ] {
            let mut v = original.clone();
            v["id"] = json!(id);
            v["state"] = json!(outcome);
            v["key"] = json!(id);
            if id == "reconciled" {
                v["reconciled_control"] = json!(true);
            }
            if id == "recording" {
                let name = v["held_target"]["type"]
                    .as_str()
                    .unwrap()
                    .split_once('#')
                    .unwrap()
                    .1
                    .to_owned();
                v["held_target"]["schema_environment"]["scopes"]["core"]["contracts"][name]["spec"]
                    ["records"] = json!({"inputs":true});
            }
            if id == "missing-type" {
                v["held_target"]["type"] = json!(c.qualified("absent.v1"));
            }
            if id == "interrupted" {
                v["contract"]["spec"]
                    .as_object_mut()
                    .unwrap()
                    .remove("changes");
                v["operation"] = json!(c.qualified("reserved.v1"));
            }
            legacy.invocations.push(v);
        }
        let before = inspect_settings(&legacy, &c)["status"]["settings"].clone();
        let recovered = step(
            &legacy,
            Input::Recover {
                evidence: unused_evidence(&legacy),
            },
            &c,
        )
        .unwrap();
        assert_eq!(recovered.reply, json!({"restored":true}));
        let again = step(
            &recovered.state,
            Input::Recover {
                evidence: unused_evidence(&recovered.state),
            },
            &c,
        )
        .unwrap();
        assert_eq!(again.state.invocations, recovered.state.invocations);
        assert_eq!(
            inspect_settings(&recovered.state, &c)["status"]["settings"],
            before
        );
        let repeated = invoke_repeat(&recovered.state, &c, &request);
        assert_eq!(
            repeated.reply,
            invoke_repeat(&ended.state, &c, &request).reply
        );
        assert_eq!(repeated.reply["isError"], false);
        assert_eq!(repeated.reply["structuredContent"], json!({}));
        assert!(repeated.external_intents.is_empty());
        for (i, v) in recovered.state.invocations.iter().enumerate() {
            if i < 3 {
                assert_eq!(
                    *v,
                    held_copy_without_fields(legacy.invocations[i].clone()),
                    "legacy ended entry {i}"
                );
            } else if i < 5 {
                let mut expected = legacy.invocations[i].clone();
                expected.as_object_mut().unwrap().remove("implementation");
                assert_eq!(*v, expected);
            } else if i == 5 {
                assert_eq!(*v, legacy.invocations[i]);
            } else {
                assert_eq!(v["state"], "unknown");
                assert_eq!(v["held_target"], legacy.invocations[i]["held_target"]);
                assert_eq!(v["implementation"], legacy.invocations[i]["implementation"]);
            }
        }
    }

    #[test]
    fn failed_control_retry_preserves_the_earlier_unknown_setting() {
        let (state, c, request) = control_request_fixture();
        let first = invoke_control(&state, &c, &request, "repeated");
        let invocation = first.reply["invocation"].as_str().unwrap();
        let unknown = answer_control(&first, &c, "unknown");
        let retry = invoke_control(&unknown.state, &c, &request, "repeated");
        assert_eq!(retry.reply["invocation"], invocation);
        assert_eq!(retry.reply["attempt"], 2);
        let failed = answer_control(&retry, &c, "failed");
        assert_eq!(
            inspect_settings(&failed.state, &c)["status"]["settings"]["/limit"],
            unknown_setting(&c, invocation)
        );
    }

    #[test]
    fn cancelled_control_discovery_leaves_no_unknown_setting() {
        let (state, c, request) = control_request_fixture();
        let pending = invoke_control(&state, &c, &request, "cancelled");
        assert_eq!(
            pending.external_intents[0]["call"]["method"],
            "server/discover"
        );
        let cancelled = step(
            &pending.state,
            Input::Cancel {
                evidence: unused_evidence(&pending.state),
                invocation: pending.reply["invocation"].as_str().unwrap().into(),
                confirmation: None,
            },
            &c,
        )
        .unwrap();
        assert_eq!(cancelled.reply["_meta"][mark(&c, "outcome")], "unknown");
        assert!(
            inspect_settings(&cancelled.state, &c)["status"]
                .get("settings")
                .is_none()
        );
    }

    #[test]
    fn control_retry_readback_preserves_its_earlier_dispatch_position() {
        let (state, c, request) = control_request_fixture();
        let first = invoke_control(&state, &c, &request, "repeated");
        let unknown = answer_control(&first, &c, "unknown");
        let later = invoke_control(&unknown.state, &c, &request, "settled");
        let settled = answer_control(&later, &c, "succeeded");
        assert!(
            inspect_settings(&settled.state, &c)["status"]
                .get("settings")
                .is_none()
        );

        let retry = invoke_control(&settled.state, &c, &request, "repeated");
        let input = control_completion(&retry, advertised_extension(&c));
        let trial = step(&retry.state, input.clone(), &c).unwrap();
        assert_eq!(trial.external_intents[0]["call"]["method"], "tools/call");
        let fault = crate::RecordFault::from_trial(input, &trial, true).unwrap();
        let readback = fault.step(trial.state, &c).unwrap();
        assert_eq!(readback.reply["_meta"][mark(&c, "reason")], "unavailable");
        assert!(
            inspect_settings(&readback.state, &c)["status"]
                .get("settings")
                .is_none()
        );
    }

    #[test]
    fn defaulted_control_arguments_do_not_mark_or_clear_omitted_settings() {
        let (state, c, request) = control_request_fixture();
        let first = invoke_control(&state, &c, &request, "omitted");
        let first_id = first.reply["invocation"].as_str().unwrap();
        let unknown = answer_control(&first, &c, "unknown");
        let first_inspection = inspect_settings(&unknown.state, &c);

        let mut with_label = request.clone();
        with_label.arguments = json!({"revision":"initial-revision","label":"submitted label"});
        let explicit = invoke_control(&unknown.state, &c, &with_label, "explicit");
        let explicit_id = explicit.reply["invocation"].as_str().unwrap();
        let unknown = answer_control(&explicit, &c, "unknown");
        let later = invoke_control(&unknown.state, &c, &request, "settled");
        let settled = answer_control(&later, &c, "succeeded");
        assert_eq!(
            first_inspection["status"]["settings"],
            json!({"/limit":unknown_setting(&c, first_id)})
        );
        assert_eq!(
            inspect_settings(&settled.state, &c)["status"]["settings"],
            json!({"/label":unknown_setting(&c, explicit_id)})
        );
    }

    #[test]
    fn control_dispatch_sends_only_supplied_inputs() {
        let (mut state, c, mut request) = control_request_fixture();
        let assert_dispatch = |state: &State, request: &AccessRequest, expected: Value| {
            let initiated = invoke_control(state, &c, request, "dispatched-control");
            let invocation = initiated
                .state
                .invocations
                .iter()
                .find(|v| v["id"] == initiated.reply["invocation"])
                .unwrap();
            assert_eq!(
                invocation["arguments"], expected,
                "stored control arguments"
            );

            let dispatched = step(
                &initiated.state,
                control_completion(&initiated, advertised_extension(&c)),
                &c,
            )
            .unwrap();
            assert_eq!(dispatched.external_intents.len(), 1);
            let call = &dispatched.external_intents[0]["call"];
            assert_eq!(call["method"], "tools/call");
            assert_eq!(
                call["params"]["arguments"], expected,
                "sent control arguments"
            );
        };
        assert_dispatch(
            &state,
            &request,
            json!({"revision":"initial-revision","limit":20}),
        );

        let resource = state.objects.iter_mut().find(|o| o["id"] == "o1").unwrap();
        let spec = &mut resource["schema_environment"]["scopes"]["core"]["contracts"]["configure.v1"]
            ["spec"];
        spec["changes"]["options"] = json!("/options");
        spec["inputSchema"]["properties"]["options"] =
            json!({"type":"object","properties":{"depth":{"type":"integer","default":1}}});
        request.arguments["options"] = json!({});
        assert_dispatch(
            &state,
            &request,
            json!({"revision":"initial-revision","limit":20,"options":{"depth":1}}),
        );
    }

    #[test]
    fn control_repeat_writing_out_a_default_conflicts() {
        let (state, c, request) = control_request_fixture();
        let mut first_request = request.clone();
        first_request.arguments["label"] = json!("default label");
        let first = invoke_control(&state, &c, &first_request, "repeated");
        let invocation = first.reply["invocation"].as_str().unwrap();
        let unknown = answer_control(&first, &c, "unknown");

        let retry = step(
            &unknown.state,
            Input::Invoke {
                evidence: unused_evidence(&unknown.state),
                request,
                key: Some("repeated".into()),
                archive: None,
            },
            &c,
        )
        .unwrap();
        assert_eq!(
            retry.reply["_meta"][mark(&c, "reason")],
            "conflict",
            "omitting a previously supplied input changes the repeat"
        );
        assert_eq!(
            retry.reply["structuredContent"]["diagnostics"][0]["ruleId"],
            "OPS-010"
        );
        assert!(retry.external_intents.is_empty());
        assert!(retry.state.invocations == unknown.state.invocations);
        assert_eq!(
            inspect_settings(&retry.state, &c)["status"]["settings"],
            json!({"/limit":unknown_setting(&c, invocation),"/label":unknown_setting(&c, invocation)})
        );
    }

    #[test]
    fn inspection_settings_stay_out_of_records_and_in_replies() {
        let (state, c) = settings_fixture();
        let state = complete_control(
            state,
            &c,
            "first-control",
            json!({"limit":"/limit"}),
            json!({"limit":20}),
            Completion::Missing,
        );
        let time = &evidence().time;
        let original = inspect_setup(&state, &c, "root", time, Some("inspect-once"));
        let repeated = inspect_setup(&original.state, &c, "root", time, Some("inspect-once"));
        let outputs = &original.reply["structuredContent"];
        assert_eq!(
            outputs["status"]["settings"],
            json!({"/limit":unknown_setting(&c, "first-control")})
        );
        assert_eq!(repeated.reply["structuredContent"], *outputs);
        for (records, event) in [
            (&original.state.records, "invocation-ended"),
            (&original.state.records, "request-ended"),
            (&repeated.records, "request-ended"),
        ] {
            let invocation = &original.reply["_meta"][mark(&c, "invocation")];
            let output = &records
                .iter()
                .find(|r| r["type"] == event && r["data"]["invocation"] == *invocation)
                .unwrap()["data"]["outputs"];
            assert_eq!(
                output["id"], "o1",
                "the Pool Type records inspection outputs"
            );
            assert!(
                output["status"].get("settings").is_none(),
                "{event} records settings"
            );
        }
    }

    #[test]
    fn unknown_settings_inspected_after_reconciliation() {
        let (state, c) = settings_fixture();
        let state = complete_control(
            state,
            &c,
            "first-control",
            json!({"limit":"/limit","label":"/label"}),
            json!({"revision":"initial-revision","limit":20}),
            Completion::Missing,
        );
        let inspected = inspect_settings(&state, &c);
        let settings = json!({"/limit":unknown_setting(&c, "first-control")});
        let config = json!({"limit":10,"label":"original"});
        assert_eq!(inspected["status"]["settings"], settings);
        assert_eq!(
            inspected["status"]["unreconciled"],
            json!(["first-control"])
        );
        assert_eq!(inspected["declared"]["config"], config);
        assert_eq!(inspected["revision"], "initial-revision");

        let reconciled = step(
            &state,
            Input::Invoke {
                evidence: unused_evidence(&state),
                request: AccessRequest {
                    identity: Identity::Object { id: "root".into(), client: None },
                    tool: "owners.reconcile.v1".into(),
                    arguments: json!({"invocation":"first-control","occurred":true,"checked":"observed"}),
                    serving: None,
                    readable: true,
                    authority_readable: true,
                    client_capabilities: None,
                    sign_in_login: None,
                    sign_in_return: None,
                },
                key: None,
                archive: None,
            },
            &c,
        ).unwrap();
        assert_eq!(reconciled.reply["isError"], false, "{}", reconciled.reply);
        let inspected = inspect_settings(&reconciled.state, &c);
        assert_eq!(inspected["status"]["settings"], settings);
        assert_eq!(inspected["status"]["unreconciled"], json!([]));
        assert_eq!(inspected["declared"]["config"], config);
        assert_eq!(inspected["revision"], "initial-revision");
    }

    #[test]
    fn later_control_settles_unknown_setting() {
        let (mut state, c) = settings_fixture();
        let succeeded = || Completion::Result {
            result: json!({"content":[],"_meta":{mark(&c, "outcome"):"succeeded"}}),
        };
        let failed = Completion::Result {
            result: json!({"content":[],"_meta":{mark(&c, "outcome"):"failed"},"isError":true}),
        };
        for (id, completion, unknown) in [
            ("first", Completion::Missing, Some("first")),
            ("failed", failed, Some("first")),
            ("later", Completion::Missing, Some("later")),
            ("succeeded", succeeded(), None),
        ] {
            state = complete_control(
                state,
                &c,
                id,
                json!({"limit":"/limit"}),
                json!({"limit":20}),
                completion,
            );
            let inspected = inspect_settings(&state, &c);
            assert_eq!(
                inspected["status"].get("settings"),
                unknown
                    .map(|id| json!({"/limit":unknown_setting(&c, id)}))
                    .as_ref(),
                "inspection after {id}"
            );
        }
        let mut retry_state = state.clone();
        let retried = retry_state
            .invocations
            .iter_mut()
            .find(|v| v["id"] == "first")
            .unwrap();
        retried["previous"] = retried.clone();
        retried["state"] = json!("in-progress");
        // Redispatch moves the same invocation after the later success.
        retried["control_dispatched"] = json!(1);
        assert_eq!(
            inspect_settings(&retry_state, &c)["status"]["settings"],
            json!({"/limit":unknown_setting(&c, "first")})
        );

        let all = json!({"all":""});
        let config = json!({"all":{"limit":20,"label":"new"}});
        state = complete_control(
            state,
            &c,
            "unknown-root",
            all.clone(),
            config.clone(),
            Completion::Missing,
        );
        state = complete_control(
            state,
            &c,
            "success-at-child",
            json!({"limit":"/limit"}),
            json!({"limit":20}),
            succeeded(),
        );
        assert_eq!(
            inspect_settings(&state, &c)["status"]["settings"],
            json!({"":unknown_setting(&c, "unknown-root")})
        );
        state = complete_control(
            state,
            &c,
            "unknown-child",
            json!({"limit":"/limit"}),
            json!({"limit":20}),
            Completion::Missing,
        );
        assert_eq!(
            inspect_settings(&state, &c)["status"]["settings"]["/limit"],
            unknown_setting(&c, "unknown-child")
        );
        state = complete_control(state, &c, "success-at-root", all, config, succeeded());
        assert!(
            inspect_settings(&state, &c)["status"]
                .get("settings")
                .is_none()
        );
    }

    #[test]
    fn setup_action_is_private_to_root_inspection_and_its_retained_reply() {
        let (setup, c) = interrupted_setup();
        let before = "2026-11-16T12:29:59Z";
        let expiry = "2026-11-16T12:30:00Z";
        let root = inspect_setup(&setup.state, &c, "root", before, Some("key"));
        assert_eq!(root.reply["isError"], false, "{}", root.reply);
        let mut recorded_outputs = root.reply["structuredContent"].clone();
        assert_eq!(recorded_outputs["status"]["pending"][0]["id"], "s1");
        recorded_outputs["status"]
            .as_object_mut()
            .unwrap()
            .remove("pending");

        let agent = inspect_setup(&root.state, &c, "agent", before, None);
        assert_eq!(agent.reply["isError"], false, "{}", agent.reply);
        let outputs = &agent.reply["structuredContent"];
        assert!(outputs["status"].get("pending").is_none());
        let inspection = &root.reply["_meta"][mark(&c, "invocation")];
        for event in ["invocation-ended", "request-ended"] {
            let record = outputs["records"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["type"] == event && r["data"]["invocation"] == *inspection)
                .unwrap();
            assert_eq!(record["data"]["outputs"], recorded_outputs);
        }

        let repeated = inspect_setup(&agent.state, &c, "root", expiry, Some("key"));
        assert_eq!(
            repeated.reply["structuredContent"],
            root.reply["structuredContent"]
        );
        let unanswered = mark(&c, "unanswered");
        assert_eq!(root.reply["_meta"][&unanswered], 1);
        assert!(repeated.reply["_meta"].get(&unanswered).is_none());
        let repeated_record = repeated
            .records
            .iter()
            .find(|r| r["type"] == "request-ended");
        assert_eq!(
            repeated_record.unwrap()["data"]["outputs"],
            recorded_outputs
        );
        assert!(repeated.request_replies.is_empty());
        let fresh = inspect_setup(&repeated.state, &c, "root", expiry, None);
        assert_eq!(fresh.reply["isError"], false, "{}", fresh.reply);
        assert!(
            fresh.reply["structuredContent"]["status"]
                .get("pending")
                .is_none()
        );
    }

    #[test]
    fn inspection_implementations_stay_out_of_shared_records_and_in_replies() {
        let (mut setup, c) = interrupted_setup();
        let subject = setup
            .state
            .objects
            .iter_mut()
            .find(|o| o["id"] == "o1")
            .unwrap();
        let package = json!({"address":"example.org/demo","version":"0.1.0"});
        let item = json!({"implements":["#read.v1"],"command":["example","public argument"]});
        subject["type"] = json!(c.qualified("type.v1"));
        subject["held"] = json!({
            "scope":"core",
            "environment":c.core_environment,
            "indexes":{"core":c.core_environment.scopes["core"].contracts},
            "contexts":{"project":package},
        });
        subject["packages"] = json!([package]);
        subject["resolved_implementations"]["example.org/demo#read.v1"] = json!({
            "selection":"example.org/demo#reader","scope":"project","item":item,
        });

        let time = "2026-11-16T12:29:59Z";
        let original = inspect_setup(&setup.state, &c, "root", time, Some("inspect-once"));
        assert_eq!(original.reply["isError"], false);
        let outputs = &original.reply["structuredContent"];
        assert_eq!(
            outputs["implementations"]["example.org/demo#read.v1"]["item"],
            item
        );
        let repeated = inspect_setup(&original.state, &c, "root", time, Some("inspect-once"));
        assert_eq!(repeated.reply["structuredContent"], *outputs);
        for (records, event) in [
            (&original.records, "invocation-ended"),
            (&original.records, "request-ended"),
            (&repeated.records, "request-ended"),
        ] {
            let output = &records.iter().find(|r| r["type"] == event).unwrap()["data"]["outputs"];
            assert_eq!(
                output["id"], "o1",
                "the Pool Type records inspection outputs"
            );
            assert!(
                output.get("implementations").is_none(),
                "{event} must omit the reply's implementation selections"
            );
        }
    }

    #[test]
    fn inspection_documents_stay_out_of_shared_records_and_in_replies() {
        let (mut setup, c) = interrupted_setup();
        let subject_index = setup
            .state
            .objects
            .iter()
            .position(|o| o["id"] == "o1")
            .unwrap();
        let subject = &mut setup.state.objects[subject_index];
        let package =
            json!({"address":"example.org/demo","digest":format!("sha256:{}", "1".repeat(64))});
        let document =
            json!({"kind":"Schema","metadata":{"name":"note.v1"},"spec":{"type":"string"}});
        subject["type"] = json!(c.qualified("type.v1"));
        subject["held"] = json!({
            "scope":"core",
            "environment":c.core_environment,
            "indexes":{"core":c.core_environment.scopes["core"].contracts,"project":{"note.v1":document}},
            "contexts":{"project":package},
        });
        subject["packages"] = json!([package]);

        let time = "2026-11-16T12:29:59Z";
        let original = inspect_setup(&setup.state, &c, "root", time, Some("inspect-once"));
        assert_eq!(original.reply["isError"], false);
        let outputs = &original.reply["structuredContent"];
        assert_eq!(
            outputs["packages"][0]["documents"],
            json!([{
                "kind": "Schema",
                "name": "note.v1",
                "digest": crate::packages::document_digest(&document).unwrap(),
            }])
        );
        let repeated = inspect_setup(&original.state, &c, "root", time, Some("inspect-once"));
        assert_eq!(repeated.reply["structuredContent"], *outputs);
        for (records, event) in [
            (&original.records, "invocation-ended"),
            (&original.records, "request-ended"),
            (&repeated.records, "request-ended"),
        ] {
            let output = &records.iter().find(|r| r["type"] == event).unwrap()["data"]["outputs"];
            assert_eq!(
                output["id"], "o1",
                "the Pool Type records inspection outputs"
            );
            assert_eq!(
                output["packages"],
                json!([package]),
                "{event} must omit contract document digests"
            );
        }

        setup.state.objects[subject_index]["held"]["indexes"]
            .as_object_mut()
            .unwrap()
            .remove("project");
        let without_index = inspect_setup(&setup.state, &c, "root", time, None);
        assert_eq!(without_index.reply["isError"], false);
        assert_eq!(
            without_index.reply["structuredContent"]["packages"],
            json!([package])
        );
    }

    #[test]
    fn setup_action_preserves_first_ending_diagnostics_after_reconciliation() {
        let (setup, c) = interrupted_setup();
        let original = &setup.request_replies[0].reply["structuredContent"]["diagnostics"];
        assert_eq!(original[0]["ruleId"], "IMP-007");
        for legacy in [false, true] {
            let mut state = setup.state.clone();
            if legacy {
                let invocation = state.invocations[0].as_object_mut().unwrap();
                invocation.remove("ended");
                invocation.remove("setup_cause");
            }
            let reconciled = step(
                &state,
                Input::Invoke {
                    evidence: unused_evidence(&state),
                    request: AccessRequest {
                        identity: Identity::Object {
                            id: "root".into(),
                            client: None,
                        },
                        tool: "owners.reconcile.v1".into(),
                        arguments: json!({"invocation":"s1","occurred":true,"checked":"observed"}),
                        serving: None,
                        readable: true,
                        authority_readable: true,
                        client_capabilities: None,
                        sign_in_login: None,
                        sign_in_return: None,
                    },
                    key: None,
                    archive: None,
                },
                &c,
            )
            .unwrap();
            assert_eq!(reconciled.reply["isError"], false, "{}", reconciled.reply);
            let invocation = &reconciled.state.invocations[0];
            assert_eq!(invocation["state"], "succeeded");
            assert!(invocation.get("cause").is_none());
            let inspected = inspect_setup(&reconciled.state, &c, "root", &evidence().time, None);
            let action = &inspected.reply["structuredContent"]["status"]["pending"][0];
            assert_eq!(action["id"], "s1");
            assert_eq!(action["evidence"][1]["value"], "unknown");
            assert_eq!(action["evidence"][2]["value"], *original);
            assert_eq!(action["expiry"], "2026-11-16T12:30:00Z");
        }
    }

    fn answer(t: &Transition, c: &Context, completion: Completion) -> Transition {
        if t.state.invocations[0]["discovery"] == "pending" {
            let ready = complete_step(t, c, advertised_extension(c));
            return complete_step(&ready, c, completion);
        }
        complete_step(t, c, completion)
    }

    fn complete_step(t: &Transition, c: &Context, completion: Completion) -> Transition {
        let invocation = &t.state.invocations[0];
        step(
            &t.state,
            Input::Complete {
                evidence: unused_evidence(&t.state),
                invocation: invocation["id"].as_str().unwrap().into(),
                attempt: invocation["attempt"].as_u64().unwrap(),
                completion,
            },
            c,
        )
        .unwrap()
    }

    fn assert_ending(t: &Transition, c: &Context, outcome: &str, rule: Option<&str>) {
        let reply = &t.request_replies.last().unwrap().reply;
        assert_eq!(reply["_meta"][mark(c, "outcome")], outcome);
        if let Some(rule) = rule {
            let invocation = &t.state.invocations[0];
            let operation = invocation["operation"].as_str().unwrap();
            assert_cause(reply, rule, &format!(" ended {outcome} under {rule}: "));
            assert_eq!(
                reply["structuredContent"]["diagnostics"],
                invocation["cause"]
            );
            let message = reply["structuredContent"]["diagnostics"][0]["message"]["text"]
                .as_str()
                .unwrap();
            assert!(message.starts_with(operation), "{message}");
            assert_eq!(reply["content"][0]["text"], format!("{outcome}: {message}"));
        } else {
            assert!(reply.get("structuredContent").is_none(), "{reply}");
            assert!(t.state.invocations[0].get("cause").is_none());
            assert_eq!(reply["content"][0]["text"], outcome);
        }
    }

    fn rpc(code: i64, data: Value) -> Completion {
        Completion::ProtocolError { code, data }
    }

    fn plain_unknown(completion: Completion, spec: Value) {
        let (t, c) = call_fixture(true, spec);
        assert_ending(&answer(&t, &c, completion), &c, "unknown", Some("IFC-010"));
    }

    #[test]
    fn plain_effectful_protocol_error_names_ifc010() {
        plain_unknown(rpc(-32602, Value::Null), json!({"effect":"write"}));
    }

    #[test]
    fn plain_effectful_error_result_names_ifc010() {
        plain_unknown(
            Completion::Result {
                result: json!({"content":[],"isError":true}),
            },
            json!({"effect":"write"}),
        );
    }

    #[test]
    fn plain_file_write_outcome_names_the_tool_and_omits_the_arguments() {
        let (mut state, c, mut request) = repeat_fixture(false);
        let operation = "example.org/files#file.write.v1";
        let target = &mut state.objects[3];
        target["schema_environment"]["scopes"]["files"] = json!({
            "address":"example.org/files","manifest":{},"contracts":{
                "file.write.v1":{"kind":"Operation","metadata":{"name":"file.write.v1"},"spec":{
                    "effect":"Writes content at path",
                    "inputSchema":{"type":"object","properties":{
                        "path":{"type":"string"},"content":{"type":"string"}
                    },"required":["path","content"]}
                }},
                "directory.v1":{"kind":"Capability","spec":{"operations":[operation]}}
            }
        });
        target["contract_scope"] = json!("files");
        target["type"] = json!("example.org/files#directory-type.v1");
        target["schema_environment"]["scopes"]["files"]["contracts"]["directory-type.v1"] =
            json!({"kind":"Type","spec":{"offers":["#directory.v1"]}});
        target["schema_environment"]["scopes"]["files"]["manifest"][&c.core_package] =
            json!("core");
        target["resolved_implementations"][operation] =
            json!({"source":"project","item":{"command":["fixture"],"plain":true}});
        let path = state
            .objects
            .iter_mut()
            .find(|o| o["id"] == "root-management")
            .unwrap();
        path["local_name"] = json!("project");
        path["protocol"] = json!("mcp");
        path["operations"] = json!([operation]);
        request.tool = "project.file.write.v1".into();
        request.arguments = json!({"path":"./hello.txt","content":"caller-supplied file body"});

        let pending = invoke_repeat(&state, &c, &request);
        assert_eq!(pending.reply["pending"], true, "{}", pending.reply);
        let ended = answer(
            &pending,
            &c,
            Completion::Result {
                result: json!({"content":[],"isError":true}),
            },
        );
        assert_ending(&ended, &c, "unknown", Some("IFC-010"));
        assert_cause(
            &ended.reply,
            "IFC-010",
            "example.org/files#file.write.v1 for tool project.file.write.v1 ended unknown",
        );
        let reply = ended.reply.to_string();
        assert!(!reply.contains("caller-supplied file body"));
        assert!(!reply.contains("hello.txt"));
    }

    #[test]
    fn plain_input_required_names_ifc010() {
        plain_unknown(
            Completion::Result {
                result: json!({"resultType":"input_required"}),
            },
            json!({}),
        );
    }

    #[test]
    fn plain_unrecognized_result_type_names_ifc010() {
        plain_unknown(
            Completion::Result {
                result: json!({"resultType":"unrecognized"}),
            },
            json!({}),
        );
    }

    #[test]
    fn plain_missing_result_names_ifc010() {
        plain_unknown(Completion::Missing, json!({}));
    }

    #[test]
    fn a_wire_object_still_needs_typed_content() {
        assert!(tool_result(&json!({"content":[{"type":"text","text":12}]})).is_none());
        assert!(tool_result(&json!({"content":[{"type":"text","text":"ok"}]})).is_some());
    }

    #[test]
    fn malformed_annotations_leave_the_write_unknown_without_retry() {
        let (t, c) = call_fixture(false, json!({"effect":"write"}));
        for annotations in [
            json!({"priority":null}),
            json!({"priority":2}),
            json!({"audience":null}),
            json!({"lastModified":null}),
        ] {
            let result = json!({"_meta":{"test/outcome":"succeeded"},"content":[{"type":"text","text":"ok","annotations":annotations}]});
            let end = answer(&t, &c, Completion::Result { result });
            assert_ending(&end, &c, "unknown", Some("OPS-007"));
            assert!(end.external_intents.is_empty());
        }
    }

    #[test]
    fn aware_missing_and_malformed_results_name_ops007() {
        let (t, c) = call_fixture(
            false,
            json!({"outputSchema":{"type":"object","required":["value"]}}),
        );
        for completion in [
            Completion::Missing,
            rpc(-32602, Value::Null),
            Completion::Result { result: json!({}) },
            Completion::Result {
                result: json!({"content":[],"_meta":{"test/outcome":"failed","test/reason":"unavailable"},"isError":true}),
            },
            Completion::Result {
                result: json!({"content":[],"_meta":{"test/outcome":"failed"},"isError":false}),
            },
            Completion::Result {
                result: json!({"content":[],"_meta":{"test/outcome":"succeeded"},"structuredContent":{}}),
            },
        ] {
            assert_ending(&answer(&t, &c, completion), &c, "unknown", Some("OPS-007"));
        }
    }

    #[test]
    fn aware_capability_errors_name_their_deciding_promise() {
        let (t, c) = call_fixture(false, json!({}));
        for (required, rule) in [
            (
                json!({"extensions":{"test/implementation-interface":{}}}),
                "IFC-008",
            ),
            (json!({"sampling":{}}), "IFC-047"),
        ] {
            let ended = answer(
                &t,
                &c,
                rpc(-32021, json!({"requiredCapabilities":required})),
            );
            assert_ending(&ended, &c, "failed", Some(rule));
        }
    }

    #[test]
    fn unsafe_parameter_header_errors_name_ifc046() {
        for spec in [
            json!({"effect":"write"}),
            json!({"changes":{}}),
            json!({"startsModelWork":true}),
        ] {
            for plain in [true, false] {
                let (t, c) = call_fixture(plain, spec.clone());
                assert_ending(
                    &answer(&t, &c, rpc(-32020, Value::Null)),
                    &c,
                    "unknown",
                    Some("IFC-046"),
                );
            }
        }
    }

    #[test]
    fn plain_read_failures_have_no_diagnostic() {
        let (t, c) = call_fixture(true, json!({}));
        for completion in [
            rpc(-32602, Value::Null),
            rpc(-32021, json!({"requiredCapabilities":{"sampling":{}}})),
            Completion::Result {
                result: json!({"content":[],"isError":true}),
            },
        ] {
            assert_ending(&answer(&t, &c, completion), &c, "failed", None);
        }
    }

    #[test]
    fn second_parameter_header_error_on_a_plain_read_has_no_diagnostic() {
        let (t, c) = call_fixture(true, json!({}));
        let resent = answer(&t, &c, rpc(-32020, Value::Null));
        assert_eq!(resent.external_intents[0]["kind"], "refresh-tools-and-call");
        assert_ending(
            &answer(&resent, &c, rpc(-32020, Value::Null)),
            &c,
            "failed",
            None,
        );
    }

    #[test]
    fn aware_stated_failure_has_no_diagnostic() {
        let (t, c) = call_fixture(false, json!({}));
        let ended = answer(
            &t,
            &c,
            Completion::Result {
                result: json!({"content":[],"_meta":{"test/outcome":"failed"},"isError":true}),
            },
        );
        assert_ending(&ended, &c, "failed", None);
    }

    #[test]
    fn aware_nonterminal_result_does_not_take_the_lapse_path() {
        let (t, c) = call_fixture(false, json!({}));
        let task = json!({"content":[],"resultType":"task","task":{"taskId":"t"},
            "_meta":{"test/outcome":"failed"},"isError":true});
        let mut keyed = task.clone();
        keyed["structuredContent"] = json!({"diagnostics":[{"ruleId":"LGN-003","level":"error"}]});
        let [plain, lapse] =
            [task, keyed].map(|result| answer(&t, &c, Completion::Result { result }));
        for ended in [&plain, &lapse] {
            assert_ending(ended, &c, "unknown", Some("OPS-007"));
            assert!(ended.state.pending_actions.is_empty());
            assert!(
                !serde_json::to_string(&ended.records)
                    .unwrap()
                    .contains("LGN-003")
            );
        }
        assert_eq!(
            plain.request_replies.last().unwrap().reply,
            lapse.request_replies.last().unwrap().reply
        );
        assert_eq!(plain.state.invocations[0], lapse.state.invocations[0]);
    }

    #[test]
    fn only_unconfirmed_cancellation_names_ops027() {
        let (t, c) = call_fixture(false, json!({}));
        for (confirmation, outcome, rule) in [
            (None, "unknown", Some("OPS-027")),
            (
                Some(json!({"content":[],"_meta":{"test/outcome":"failed"},"isError":true})),
                "failed",
                None,
            ),
        ] {
            let ended = step(
                &t.state,
                Input::Cancel {
                    evidence: evidence(),
                    invocation: "invocation-id".into(),
                    confirmation,
                },
                &c,
            )
            .unwrap();
            assert_ending(&ended, &c, outcome, rule);
        }
    }

    #[test]
    fn interrupted_invocation_names_imp007_even_if_cancelled() {
        let (mut t, c) = call_fixture(false, json!({}));
        for cancelled in [false, true] {
            t.state.invocations[0]["cancelled"] = json!(cancelled);
            let ended = step(
                &t.state,
                Input::Recover {
                    evidence: evidence(),
                },
                &c,
            )
            .unwrap();
            assert_ending(&ended, &c, "unknown", Some("IMP-007"));
        }
    }

    fn repeat_fixture(filtered: bool) -> (State, Context, AccessRequest) {
        let (mut state, c) = fixture();
        let operation = c.qualified("reserved.v1");
        let target = &mut state.objects[3];
        target["schema_environment"]["scopes"]["core"]["contracts"]["capability.v1"] =
            json!({"kind":"Capability","spec":{"operations":[operation]}});
        target["resolved_implementations"][&operation] =
            json!({"source":"project","item":{"command":["test"]}});
        let path = state
            .objects
            .iter_mut()
            .find(|o| o["id"] == "root-management")
            .unwrap();
        path["protocol"] = json!("mcp");
        if filtered {
            path["requirements"] =
                json!({"limit":{"requirement":"example.org/filter#limit.v1","arguments":{}}});
        }
        let request = AccessRequest {
            identity: Identity::Object {
                id: "root".into(),
                client: None,
            },
            tool: "management.reserved.v1".into(),
            arguments: json!({}),
            serving: None,
            readable: true,
            authority_readable: true,
            client_capabilities: None,
            sign_in_login: None,
            sign_in_return: None,
        };
        (state, c, request)
    }

    fn invoke_repeat(state: &State, c: &Context, request: &AccessRequest) -> Transition {
        step(
            state,
            Input::Invoke {
                evidence: unused_evidence(state),
                request: request.clone(),
                key: Some("key".into()),
                archive: None,
            },
            c,
        )
        .unwrap()
    }

    fn client_discovery_fixture() -> (State, Context, AccessRequest) {
        let (mut state, c, mut request) = repeat_fixture(false);
        let client = access::Client {
            id: "app-client".into(),
            name: "app".into(),
        };
        state
            .objects
            .iter_mut()
            .find(|o| o["id"] == "root")
            .unwrap()["_clients"] = json!([client]);
        request.identity = Identity::Object {
            id: "root".into(),
            client: Some(client),
        };
        (state, c, request)
    }

    #[test]
    fn removed_client_cannot_dispatch_after_discovery() {
        for remove_interface in [false, true] {
            let (state, c, request) = client_discovery_fixture();
            let mut pending = invoke_repeat(&state, &c, &request);
            assert_eq!(
                pending.external_intents[0]["call"]["method"],
                "server/discover"
            );
            if remove_interface {
                pending.state.objects.retain(|o| o["id"] != "root");
            } else {
                pending
                    .state
                    .objects
                    .iter_mut()
                    .find(|o| o["id"] == "root")
                    .unwrap()["_clients"] = json!([]);
            }
            let refused = complete_step(&pending, &c, advertised_extension(&c));
            assert_eq!(refused.external_intents.len(), 0);
            let end = refused
                .records
                .iter()
                .find(|r| r["type"] == "request-ended")
                .unwrap();
            assert_eq!(end["data"]["reason"], "refused");
            assert_eq!(end["data"]["ruleId"], "IFC-022");
            assert!(end["data"].get("caller").is_none());
            assert!(end["data"].get("client").is_none());
            assert_eq!(refused.request_replies.len(), 1);
        }
        // Once actually dispatched, removal does not cancel completion (CLT-003).
        let (state, c, request) = client_discovery_fixture();
        let pending = invoke_repeat(&state, &c, &request);
        let mut sent = complete_step(&pending, &c, advertised_extension(&c));
        assert_eq!(sent.external_intents.len(), 1);
        sent.state
            .objects
            .iter_mut()
            .find(|o| o["id"] == "root")
            .unwrap()["_clients"] = json!([]);
        let ended = complete_step(&sent, &c, Completion::Missing);
        assert!(
            ended
                .records
                .iter()
                .any(|r| r["type"] == "invocation-ended")
        );
    }

    #[test]
    fn failed_discovery_records_the_current_attempt_client() {
        for client_now in [true, false] {
            for retry in [false, true] {
                let (state, c, mut request) = client_discovery_fixture();
                let expected = if client_now {
                    Some(json!({"id":"app-client","name":"app"}))
                } else {
                    None
                };
                if !client_now {
                    request.identity = Identity::Object {
                        id: "root".into(),
                        client: None,
                    };
                }
                let prior = if retry {
                    let mut previous_request = request.clone();
                    previous_request.identity = if client_now {
                        Identity::Object {
                            id: "root".into(),
                            client: None,
                        }
                    } else {
                        Identity::Object {
                            id: "root".into(),
                            client: Some(access::Client {
                                id: "app-client".into(),
                                name: "app".into(),
                            }),
                        }
                    };
                    let pending = invoke_repeat(&state, &c, &previous_request);
                    answer(
                        &pending,
                        &c,
                        Completion::Result {
                            result: json!({"content":[],"_meta":{"test/outcome":"failed"},"isError":true}),
                        },
                    )
                    .state
                } else {
                    state
                };
                let pending = invoke_repeat(&prior, &c, &request);
                assert_eq!(
                    pending.external_intents[0]["call"]["method"],
                    "server/discover"
                );
                let refused = complete_step(
                    &pending,
                    &c,
                    Completion::Result {
                        result: json!({"capabilities":{}}),
                    },
                );
                let end = refused
                    .records
                    .iter()
                    .find(|r| r["type"] == "request-ended")
                    .unwrap();
                assert_eq!(end["data"]["caller"], "root");
                assert_eq!(end["data"].get("client"), expected.as_ref());
                assert_eq!(end["data"]["ruleId"], "IFC-037");
            }
        }
    }

    #[test]
    fn non_plain_request_withholds_dispatch_when_discovery_lacks_extension() {
        let (state, c, request) = repeat_fixture(false);
        let pending = invoke_repeat(&state, &c, &request);
        assert_eq!(pending.external_intents.len(), 1);
        assert_eq!(
            pending.external_intents[0]["call"]["method"],
            "server/discover"
        );
        assert!(
            !pending
                .records
                .iter()
                .any(|record| record["type"] == "invocation-dispatched")
        );

        let refused = complete_step(
            &pending,
            &c,
            Completion::Result {
                result: json!({"capabilities":{"tools":{}}}),
            },
        );
        assert!(refused.external_intents.is_empty());
        assert_eq!(refused.reply["_meta"][mark(&c, "reason")], "unavailable");
        assert!(refused.records.iter().any(|record| {
            record["type"] == "request-ended"
                && record["data"]["missingExtension"] == mark(&c, "implementation-interface")
                && record["data"]["extensionRevision"] == "v0"
                && record["data"]["idempotencyKey"] == "key"
        }));
        assert!(
            !refused
                .records
                .iter()
                .any(|record| record["type"] == "invocation-dispatched")
        );
    }

    #[test]
    fn sign_in_return_not_taken_is_kept_nowhere() {
        let (state, c, request) = repeat_fixture(false);
        let pending = invoke_repeat(&state, &c, &request);
        assert_eq!(pending.reply["pending"], true);
        let value = "http://127.0.0.1:49152/callback?code=not-a-code&state=not-a-state";
        let mut input = json!({
            "identity":{"kind":"object","id":"root"},
            "tool":"management.reserved.v1",
            "arguments":{},
            "signInReturn":{"value":value,"via":"paste"}
        });
        let repeat = serde_json::from_value::<AccessRequest>(input.clone()).unwrap();
        let invalid = invoke_repeat(&pending.state, &c, &repeat);
        assert_eq!(invalid.reply["_meta"][mark(&c, "reason")], "invalid");
        let diagnostics = invalid.reply["structuredContent"]["diagnostics"]
            .as_array()
            .unwrap();
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0]["ruleId"], "PND-013");
        let message = diagnostics[0]["message"]["text"].as_str().unwrap();
        assert!(message.contains(&mark(&c, "signInReturn")));
        let target =
            access::object(&pending.state, &pending.state.invocations[0]["target"]).unwrap();
        let kind = target["kind"].as_str().unwrap();
        let name = target["name"].as_str().unwrap();
        assert!(message.contains(&format!(" under PND-013 for {kind}/{name}: ")));
        assert!(invalid.external_intents.is_empty());
        assert_eq!(
            invalid.state.invocations.len(),
            pending.state.invocations.len()
        );
        assert_eq!(
            invalid
                .decisions
                .iter()
                .filter(|d| d.action == "refuse-sign-in-return")
                .count(),
            1
        );

        input["tool"] = json!("nope.list.v1");
        let unpresented = serde_json::from_value::<AccessRequest>(input.clone()).unwrap();
        let refused = invoke_repeat(&pending.state, &c, &unpresented);
        assert_eq!(
            refused.reply["error"]["data"][mark(&c, "reason")],
            "refused"
        );
        for (transition, request) in [(&invalid, &repeat), (&refused, &unpresented)] {
            for rendered in [
                serde_json::to_string(transition).unwrap(),
                format!("{transition:?}"),
                format!("{request:?}"),
            ] {
                for withheld in [value, "not-a-code", "not-a-state"] {
                    assert!(!rendered.contains(withheld));
                }
            }
        }

        input["signInReturn"] = Value::Null;
        let null_return = serde_json::from_value::<AccessRequest>(input).unwrap();
        assert!(null_return.sign_in_return.is_none());
    }

    #[test]
    fn unknown_repeat_replays_controller_cause_and_keeps_stated_or_legacy_unknown_bare() {
        let (state, c, request) = repeat_fixture(false);
        let pending = invoke_repeat(&state, &c, &request);
        assert_eq!(pending.reply["pending"], true, "{}", pending.reply);
        let controller = answer(&pending, &c, Completion::Missing);
        let stated = answer(
            &pending,
            &c,
            Completion::Result {
                result: json!({"content":[],"_meta":{"test/outcome":"unknown"},"isError":true}),
            },
        );
        for ended in [&controller, &stated] {
            let repeated = invoke_repeat(&ended.state, &c, &request);
            assert_eq!(repeated.reply, ended.reply);
            assert!(repeated.external_intents.is_empty());
        }
        assert_ending(&controller, &c, "unknown", Some("OPS-007"));
        assert_cause(
            &controller.reply,
            "OPS-007",
            "test.core#reserved.v1 for tool management.reserved.v1 ended unknown",
        );
        assert_ending(&stated, &c, "unknown", None);
        let mut legacy = controller.state;
        legacy.invocations[0]
            .as_object_mut()
            .unwrap()
            .remove("cause");
        assert_eq!(invoke_repeat(&legacy, &c, &request).reply, stated.reply);
    }

    #[test]
    fn succeeded_repeat_keeps_sign_in_login() {
        let (state, c, request) = repeat_fixture(false);
        let pending = invoke_repeat(&state, &c, &request);
        let mut ended = answer(
            &pending,
            &c,
            Completion::Result {
                result: json!({"content":[],"_meta":{"test/outcome":"succeeded"},"isError":false}),
            },
        );
        assert_eq!(ended.state.invocations[0]["state"], "succeeded");
        let key = mark(&c, "signInLogin");
        assert!(
            invoke_repeat(&ended.state, &c, &request).reply["_meta"]
                .get(&key)
                .is_none()
        );
        let meta = json!({"name":"browser","return":"redirect","machine":{"kind":"Machine","name":"local","id":"n1"},"acceptsReturn":true});
        ended.state.invocations[0]["sign_in_wait"] = json!({"login":"browser","meta":meta});
        let repeated = invoke_repeat(&ended.state, &c, &request);
        assert_eq!(repeated.reply["_meta"][&key], meta);
        assert!(repeated.external_intents.is_empty());
    }

    #[test]
    fn ops_012_failed_retries_keep_unanswered_attempts_distinct_from_explicit_unknown() {
        let (mut state, c, request) = repeat_fixture(false);
        let operation = c.qualified("reserved.v1");
        let published = &mut state.objects[3]["schema_environment"]["scopes"]["core"]["contracts"]
            ["reserved.v1"];
        published["spec"]["deduplicates"] = json!(true);
        assert_eq!(published["kind"], "Operation");
        let first = invoke_repeat(&state, &c, &request);
        let stated = |outcome: &str| Completion::Result {
            result: json!({"content":[],"_meta":{"test/outcome":outcome},"isError":true}),
        };
        for (completion, want) in [
            (Completion::Missing, "unknown"),
            (stated("unknown"), "failed"),
        ] {
            let ended = answer(&first, &c, completion);
            assert_eq!(ended.reply["_meta"]["test/outcome"], "unknown");
            let second = invoke_repeat(&ended.state, &c, &request);
            assert_eq!(second.reply["attempt"], 2);
            let answered = answer(&second, &c, stated("unknown"));
            let third = invoke_repeat(&answered.state, &c, &request);
            assert_eq!(third.reply["attempt"], 3);
            let failed = answer(&third, &c, stated("failed"));
            assert_eq!(failed.state.invocations[0]["operation"], operation);
            assert_eq!(failed.reply["_meta"]["test/outcome"], want);
            assert_eq!(failed.state.invocations[0]["state"], want);
        }
    }

    #[test]
    fn ops_024_failed_filtered_repeat_after_success_ends_unknown() {
        let (state, c, request) = repeat_fixture(true);
        let first = invoke_repeat(&state, &c, &request);
        let succeeded = answer(
            &first,
            &c,
            Completion::Result {
                result: json!({"content":[],"_meta":{"test/outcome":"succeeded"},"isError":false}),
            },
        );
        assert_eq!(succeeded.state.invocations[0]["state"], "succeeded");
        let repeat = invoke_repeat(&succeeded.state, &c, &request);
        assert_eq!(repeat.reply["attempt"], 2);
        let ended = answer(
            &repeat,
            &c,
            Completion::Result {
                result: json!({"content":[],"_meta":{"test/outcome":"failed"},"isError":true}),
            },
        );
        assert_eq!(ended.reply["_meta"]["test/outcome"], "unknown");
        assert_eq!(ended.state.invocations[0]["state"], "unknown");
        assert!(ended.state.invocations[0].get("retained").is_none());
        assert!(
            ended
                .records
                .iter()
                .any(|record| record["type"] == "invocation-ended"
                    && record["data"]["attempt"] == 2
                    && record["data"]["outcome"] == "unknown")
        );
        assert!(
            ended
                .state
                .records
                .iter()
                .any(|record| record["type"] == "invocation-ended"
                    && record["data"]["attempt"] == 1
                    && record["data"]["outcome"] == "succeeded")
        );
    }

    #[test]
    fn filtered_redispatch_restores_failed_outcome_diagnostic() {
        let (state, c, request) = repeat_fixture(true);
        let pending = invoke_repeat(&state, &c, &request);
        assert_eq!(pending.reply["pending"], true, "{}", pending.reply);
        let ended = answer(
            &pending,
            &c,
            rpc(-32021, json!({"requiredCapabilities":{"sampling":{}}})),
        );
        assert_ending(&ended, &c, "failed", Some("IFC-047"));
        let redispatched = invoke_repeat(&ended.state, &c, &request);
        assert_eq!(redispatched.reply["attempt"], 2, "{}", redispatched.reply);
        let restriction = redispatched.state.invocations[0]["filters"][0].clone();
        assert!(restriction.is_object());
        let filtered = answer(
            &redispatched,
            &c,
            Completion::Result {
                result: json!({"content":[],"_meta":{"test/reason":"unavailable","test/restriction":restriction},"isError":true}),
            },
        );
        assert_eq!(filtered.reply["_meta"]["test/reason"], "unavailable");
        let restored = &filtered.state.invocations[0];
        assert_eq!(restored["state"], "failed");
        assert_eq!(restored["cause"], ended.state.invocations[0]["cause"]);
        // Under OPS-024 a matching failed request dispatches again. Exercise the
        // stored reply path directly for the restored outcome.
        let mut reply = ended_reply(&c, restored, &restored["contract"], "failed");
        explain::first_text(&mut reply, &c);
        assert_eq!(reply, ended.reply);
    }

    #[test]
    fn first_filter_refusal_counts_actions_for_the_waiting_interface() {
        let (setup, _) = interrupted_setup();
        let (mut state, c, request) = repeat_fixture(true);
        let subject = setup
            .state
            .objects
            .iter()
            .find(|o| o["id"] == "o1")
            .unwrap();
        state.objects.push(subject.clone());
        let mut pending = invoke_repeat(&state, &c, &request);
        assert_eq!(pending.reply["pending"], true);
        let restriction = pending.state.invocations[0]["filters"][0].clone();
        assert!(restriction.is_object());
        pending
            .state
            .invocations
            .push(setup.state.invocations[0].clone());
        let result = Completion::Result {
            result: json!({"content":[],"_meta":{"test/reason":"refused","test/restriction":restriction},"isError":true}),
        };
        let refused = answer(&pending, &c, result.clone());
        assert_eq!(refused.state.invocations.len(), 1);
        assert_eq!(refused.state.invocations[0]["id"], "s1");
        assert_eq!(refused.reply["_meta"][mark(&c, "reason")], "refused");
        assert_eq!(refused.reply["_meta"][mark(&c, "unanswered")], 1);
        assert_eq!(refused.request_replies[0].reply, refused.reply);

        pending.state.invocations[0]["sender"] = json!("agent");
        let delegated = answer(&pending, &c, result);
        assert_eq!(delegated.reply["_meta"][mark(&c, "reason")], "refused");
        assert!(
            delegated.reply["_meta"]
                .get(mark(&c, "unanswered"))
                .is_none()
        );
        assert_eq!(delegated.request_replies[0].reply, delegated.reply);
    }

    fn late_completion_fixture() -> (Transition, Context, Evidence) {
        let (mut t, c) = recording_fixture("write.v1", json!({"type":"object"}), json!({}));
        t.state.invocations[0] = json!({
            "id":"invocation-id", "target":"resource-id", "state":"unknown", "attempt":2
        });
        let evidence = Evidence {
            state_bytes: None,
            time: "2026-11-11T12:00:00Z".into(),
            ids: vec![],
            revisions: vec![],
            suffixes: vec![],
        };
        (t, c, evidence)
    }

    #[test]
    fn late_answers_never_settle_unknown() {
        let (mut t, c, evidence) = late_completion_fixture();
        for attempt in [2, 1] {
            complete(
                &mut t,
                &evidence,
                "invocation-id",
                attempt,
                Completion::Result {
                    result: json!({"resultType":"complete","task":"ordinary data","content":[]}),
                },
                &c,
            )
            .unwrap();
            assert_eq!(t.reply, json!({"ignored":true}));
            assert_eq!(t.state.invocations[0]["state"], "unknown");
            assert!(t.records.is_empty());
            assert!(t.external_intents.is_empty());
        }
        assert!(
            t.decisions
                .iter()
                .filter(|d| d.action == "ignore-late-completion")
                .all(|d| d.promises.iter().any(|id| id == "OPS-013"))
        );
    }

    #[test]
    fn recovery_missing_and_unconfirmed_cancel_leave_controller_work_unknown() {
        for ending in ["recover", "missing", "cancel"] {
            let (mut t, c) = recording_fixture("write.v1", json!({"type":"object"}), json!({}));
            let v = &mut t.state.invocations[0];
            v["target"] = json!("resource-id");
            v["state"] = json!("in-progress");
            v["attempt"] = json!(1);
            v["plain"] = json!(false);
            v["contract"] = json!({"spec":{}});
            v["implementation"] = json!({"source":"controller"});
            let evidence = Evidence {
                state_bytes: None,
                time: "2026-11-11T12:00:00Z".into(),
                ids: vec![
                    "00000000-0000-4000-8000-000000000001".into(),
                    "00000000-0000-4000-8000-000000000002".into(),
                ],
                revisions: vec![],
                suffixes: vec![],
            };
            match ending {
                "recover" => recover(&mut t, &evidence, &c).unwrap(),
                "missing" => complete(
                    &mut t,
                    &evidence,
                    "invocation-id",
                    1,
                    Completion::Missing,
                    &c,
                )
                .unwrap(),
                _ => cancel(&mut t, &evidence, "invocation-id", None, &c).unwrap(),
            }
            assert_eq!(t.state.invocations[0]["state"], "unknown", "{ending}");
        }
    }

    #[test]
    fn parameter_repair_waits_for_completion_of_the_resent_call() {
        for answered in [false, true] {
            let (mut t, c) = recording_fixture("read.v1", json!({"type":"object"}), json!({}));
            let v = &mut t.state.invocations[0];
            v["target"] = json!("resource-id");
            v["state"] = json!("in-progress");
            v["attempt"] = json!(1);
            v["dispatchConfirmed"] = json!(true);
            v["plain"] = json!(true);
            v["contract"] = json!({"spec":{}});
            v["implementation"] = json!({"source":"project","item":{"command":"server"}});
            let evidence = Evidence {
                state_bytes: None,
                time: "2026-11-12T12:00:00Z".into(),
                ids: vec![
                    "00000000-0000-4000-8000-000000000001".into(),
                    "00000000-0000-4000-8000-000000000002".into(),
                ],
                revisions: vec![],
                suffixes: vec![],
            };
            complete(
                &mut t,
                &evidence,
                "invocation-id",
                1,
                Completion::ProtocolError {
                    code: -32020,
                    data: Value::Null,
                },
                &c,
            )
            .unwrap();
            assert_eq!(t.state.invocations[0]["state"], "in-progress");
            assert!(t.state.invocations[0].get("dispatchConfirmed").is_none());
            assert_eq!(t.external_intents[0]["kind"], "refresh-tools-and-call");
            t.external_intents.clear();
            let completion = if answered {
                Completion::ProtocolError {
                    code: -32602,
                    data: Value::Null,
                }
            } else {
                Completion::Missing
            };
            complete(&mut t, &evidence, "invocation-id", 1, completion, &c).unwrap();
            assert_eq!(
                t.state.invocations[0]["state"],
                if answered { "failed" } else { "unknown" }
            );
            assert!(t.external_intents.is_empty());
        }
    }

    fn recording_fixture(
        operation: &str,
        input_schema: Value,
        arguments: Value,
    ) -> (Transition, Context) {
        let core = "test.core";
        let scope = schemas::Scope {
            address: core.into(),
            version: None,
            manifest: BTreeMap::new(),
            exports: None,
            contracts: BTreeMap::from([
                (
                    "recording.v1".into(),
                    json!({"kind":"Type","spec":{"records":{"inputs":true,"outputs":true}}}),
                ),
                (
                    operation.into(),
                    json!({"kind":"Operation","spec":{"inputSchema":input_schema}}),
                ),
                (
                    "secret-alias.v1".into(),
                    json!({"kind":"Schema","spec":{"$ref":format!("{core}#secret-reference.v1")}}),
                ),
            ]),
        };
        let env = schemas::Environment {
            scopes: BTreeMap::from([("core".into(), scope)]),
        };
        let c = Context {
            builtin: None,
            core_package: core.into(),
            meta_prefix: "test/".into(),
            templates: BTreeMap::new(),
            own_launch_receiver: false,
            credential_enforcer: false,
            record_source: "urn:test".into(),
            core_environment: env.clone(),
        };
        let target =
            json!({"type":"#recording.v1","contract_scope":"core","schema_environment":env});
        let mut state = crate::State::default();
        state
            .objects
            .push(json!({"id":"resource-id","kind":"Resource"}));
        state.invocations.push(json!({"id":"invocation-id","key":"key","operation":format!("{core}#{operation}"),"held_target":target,"arguments":arguments}));
        (
            Transition {
                state,
                decisions: vec![],
                records: vec![],
                external_intents: vec![],
                reply: Value::Null,
                request_replies: vec![],
                input_required: vec![],
                feed: Default::default(),
                validated_reason: None,
            },
            c,
        )
    }

    #[test]
    fn records_exclude_run_secrets_and_identity_but_retain_ordinary_inputs() {
        let (t, c) = recording_fixture(
            "start-instance.v1",
            json!({"type":"object"}),
            json!({"secrets":{"token":"synthetic-secret"},"identity":{"proof":"synthetic-proof"},"object":"object-id"}),
        );
        let mut data = json!({"invocation":"invocation-id"});
        record_content(&t, &c, &mut data).unwrap();
        assert_eq!(data["inputs"], json!({"object":"object-id"}));
        assert!(!data.to_string().contains("synthetic-"));
    }

    #[test]
    fn records_omit_secret_read_outputs_whatever_the_type_retains() {
        for operation in ["get-secret.v1", "set-secret.v1"] {
            let (t, c) = recording_fixture(
                operation,
                json!({"type":"object"}),
                json!({"value":"synthetic-secret"}),
            );
            let mut data =
                json!({"invocation":"invocation-id","outputs":{"value":"synthetic-secret"}});
            record_content(&t, &c, &mut data).unwrap();
            assert!(data.get("inputs").is_none());
            assert!(data.get("outputs").is_none());
            assert!(!data.to_string().contains("synthetic-secret"));
        }
    }

    #[test]
    fn record_secret_references_follow_aliases_and_keep_only_resolved_values() {
        let (t, c) = recording_fixture(
            "read.v1",
            json!({"type":"object","properties":{
                "credential":{"$ref":"#secret-alias.v1"},
                "known":{"$ref":"#secret-alias.v1"},
                "ordinary":{"type":"string"}
            }}),
            json!({"credential":{"kind":"Resource","name":"synthetic-name"},
            "known":{"kind":"Resource","id":"resource-id"},"ordinary":"keep"}),
        );
        let mut data = json!({"invocation":"invocation-id"});
        record_content(&t, &c, &mut data).unwrap();
        assert_eq!(
            data["inputs"],
            json!({"known":{"kind":"Resource","id":"resource-id"},"ordinary":"keep"})
        );
        assert_eq!(data["inputsExcluded"][0]["path"], "/credential");
        assert_eq!(data["inputsExcluded"][0]["ruleId"], "SEC-004");
        assert!(!data.to_string().contains("synthetic-name"));
    }
    #[test]
    fn sch_015_record_branches_keep_the_original_local_reference_scope() {
        let (mut t, mut c) = recording_fixture(
            "read.v1",
            json!({
                "properties":{"credential":{"$ref":"#/$defs/branch%20value"}},
                "$defs":{"branch value":{"anyOf":[
                    {"type":"integer"},
                    {"$ref":"#secret-alias.v1"}
                ]}}
            }),
            json!({"credential":{"kind":"Resource","name":"unresolved"}}),
        );
        c.core_environment
            .scopes
            .get_mut("core")
            .unwrap()
            .contracts
            .insert(
                "secret-reference.v1".into(),
                json!({"kind":"Schema","spec":{"type":"object"}}),
            );
        t.state.invocations[0]["held_target"]["schema_environment"] = json!(c.core_environment);
        let mut data = json!({"invocation":"invocation-id"});
        record_content(&t, &c, &mut data).unwrap();
        assert_eq!(data["inputs"], json!({}));
        assert_eq!(data["inputsExcluded"][0]["path"], "/credential");
        assert_eq!(data["inputsExcluded"][0]["ruleId"], "SEC-004");
    }

    #[test]
    fn required_capabilities_distinguish_extension_and_unidentified_errors() {
        let (_, c) = recording_fixture("read.v1", json!({"type":"object"}), json!({}));
        assert_eq!(
            capability_error(
                &json!({"requiredCapabilities":{"extensions":{
                    "test/implementation-interface":{"revision":"v0"}
                }}}),
                &c
            ),
            Some(true)
        );
        assert_eq!(
            capability_error(&json!({"requiredCapabilities":{"sampling":{}}}), &c),
            Some(false)
        );
        for data in [
            json!({}),
            json!({"requiredCapabilities":null}),
            json!({"requiredCapabilities":{}}),
            json!({"requiredCapabilities":{"extensions":{}}}),
            json!({"requiredCapabilities":{"sampling":null}}),
            json!({"requiredCapabilities":{"extensions":{"other":null}}}),
        ] {
            assert_eq!(capability_error(&data, &c), None);
        }
    }
}
