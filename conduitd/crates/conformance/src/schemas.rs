//! E05's independent authored/published verdict comparison and schema admission boundary.
use super::*;
use conduit_controller::schemas::{Environment, Scope};

pub(super) fn environment(
    repository: &Path,
    fixture: &Value,
    spec: &Specification,
) -> Checked<Environment> {
    let mut env: Environment = serde_json::from_value(fixture["environment"].clone())
        .map_err(|e| sanitize("/environment", Fault::Json(e.classify())))?;
    let mut contracts = BTreeMap::new();
    for directory in ["spec/schemas", "spec/core"] {
        for entry in std::fs::read_dir(repository.join(directory))
            .map_err(|e| sanitize("/contracts", Fault::Io(e.kind())))?
        {
            let path = entry
                .map_err(|e| sanitize("/contracts", Fault::Io(e.kind())))?
                .path();
            if path.extension().is_none_or(|e| e != "yaml")
                || path.file_name().is_some_and(|n| n == "conduit.yaml")
            {
                continue;
            }
            for document in read_file(&path).map_err(|_| sanitize("/contracts", Fault::Document))? {
                let value = document.root.to_json();
                if ["Schema", "Operation", "Type", "Capability", "Requirement"]
                    .iter()
                    .any(|k| value["kind"] == *k)
                {
                    contracts.insert(
                        value["metadata"]["name"]
                            .as_str()
                            .ok_or("missing contract name")?
                            .into(),
                        value,
                    );
                }
            }
        }
    }
    env.scopes.insert(
        "core".into(),
        Scope {
            address: spec.names().core_package.clone(),
            version: None,
            manifest: BTreeMap::new(),
            contracts,
            exports: None,
        },
    );
    for scope in env.scopes.values() {
        for value in scope.contracts.values() {
            let bytes = serde_json::to_vec(value)
                .map_err(|e| sanitize("/schema", Fault::Json(e.classify())))?;
            let docs = read_bytes(Syntax::Json, &bytes)
                .map_err(|_| sanitize("/documents", Fault::Document))?;
            let document = conduit_loader::Document {
                root: docs[0].clone(),
                file: "snapshot.json".into(),
                index: 1,
            };
            spec.check(&document, conduit_loader::Role::Document)
                .map_err(|_| sanitize("/documents", Fault::Schema))?;
        }
    }
    Ok(env)
}

#[cfg(test)]
#[path = "schema_fixtures.rs"]
mod fixtures;

// Check only documents, contracts and tools returned by the case. The original
// scope of a published operation comes from resolution, never from stored objects.
pub(super) fn samples(
    kind: &str,
    context: &Context,
    resolution: Option<&Value>,
    actual: &Value,
    assertions: &Value,
) -> Checked<()> {
    let groups = assertions.as_array().ok_or_else(|| {
        problem(
            "schema-samples",
            "/schema_samples",
            "supply sample assertions as an array",
        )
    })?;
    let reply = &actual["reply"];
    for (i, group) in groups.iter().enumerate() {
        let at = format!("/schema_samples/{i}");
        let missing = || {
            problem(
                "schema-samples",
                &at,
                "expected schema source was not returned",
            )
        };
        match kind {
            "read" => {
                let validator =
                    conduit_loader::compile(&json!({"type":"string","format":group["format"]}))
                        .map_err(|_| missing())?;
                let valid = actual["documents"]
                    .as_array()
                    .ok_or_else(missing)?
                    .iter()
                    .map(|doc| validator.is_valid(doc))
                    .collect::<Vec<_>>();
                if group["valid"] != json!(valid) {
                    return Err(problem(
                        "SCH-004",
                        &format!("{at}/valid"),
                        "format verdicts differ from the expected sequence",
                    ));
                }
            }
            "resolve-project" => {
                let env: Environment =
                    serde_json::from_value(reply["environment"].clone()).map_err(|_| missing())?;
                let contract = env
                    .scopes
                    .get("project")
                    .and_then(|s| s.contracts.get(group["contract"].as_str()?))
                    .filter(|doc| doc["kind"] == "Schema")
                    .ok_or_else(missing)?;
                values(
                    &env,
                    "project",
                    &contract["spec"],
                    group,
                    &at,
                    &context.core_package,
                )?;
            }
            "install-archive" => {
                let schema = reply["package"]["project"]["documents"]
                    .as_array()
                    .ok_or_else(missing)?
                    .iter()
                    .find(|doc| doc["kind"] == "Type" && doc["metadata"]["name"] == group["type"])
                    .and_then(|doc| doc.pointer("/spec/schema"))
                    .ok_or_else(missing)?;
                values(
                    &context.core_environment,
                    "core",
                    schema,
                    group,
                    &at,
                    &context.core_package,
                )?;
            }
            "list-tools" => {
                let tool = reply["tools"]
                    .as_array()
                    .ok_or_else(missing)?
                    .iter()
                    .find(|tool| tool["name"] == group["tool"])
                    .ok_or_else(missing)?;
                let resolved;
                let (env, scope) = if let Some(scope) = group["scope"].as_str() {
                    resolved = serde_json::from_value(resolution.ok_or_else(missing)?.clone())
                        .map_err(|_| missing())?;
                    (&resolved, scope)
                } else {
                    (&context.core_environment, "core")
                };
                let op = operation(env, scope, group).ok_or_else(missing)?;
                publication(env, scope, op, tool, group, &at, &context.core_package)?;
            }
            _ => return Err(missing()),
        }
    }
    Ok(())
}

fn values(
    env: &Environment,
    scope: &str,
    schema: &Value,
    group: &Value,
    at: &str,
    core: &str,
) -> Checked<()> {
    for (i, sample) in group["samples"]
        .as_array()
        .ok_or("missing schema samples")?
        .iter()
        .enumerate()
    {
        let field = format!("{at}/samples/{i}");
        let invalid = |_| sanitize(&field, Fault::Schema);
        let value = &sample["value"];
        let filled = if sample["mode"] == "output" {
            value.clone()
        } else {
            env.fill(
                scope,
                schema,
                value,
                sample["mode"] == "operation-inputs",
                core,
            )
            .map_err(invalid)?
        };
        if sample
            .get("filled")
            .is_some_and(|expected| expected != &filled)
        {
            return Err(problem(
                "SCH-009",
                &format!("{field}/filled"),
                "filled value differs from the expected value",
            ));
        }
        if sample["valid"] != env.valid(scope, schema, &filled, core).map_err(invalid)? {
            return Err(problem(
                "schema-samples",
                &format!("{field}/valid"),
                "returned schema gives a different verdict",
            ));
        }
    }
    Ok(())
}

pub(super) fn operation<'a>(env: &'a Environment, scope: &str, group: &Value) -> Option<&'a Value> {
    let (address, name) = group["operation"].as_str()?.split_once('#')?;
    let scope = env.scopes.get(scope).filter(|s| s.address == address)?;
    let doc = scope
        .contracts
        .get(name)
        .filter(|c| c["kind"] == "Operation")?;
    doc.get("spec")
}

pub(super) fn tool_samples<'a>(
    operation: &Value,
    group: &'a Value,
    key: &str,
    field: &str,
) -> Checked<&'a [Value]> {
    let samples = group[key]
        .as_array()
        .ok_or_else(|| problem("schema-samples", field, "supply an array of tool samples"))?;
    let required = key == "inputSchema" || operation.get(key).is_some();
    match (required, samples.is_empty()) {
        (true, true) => Err(problem(
            "schema-samples",
            field,
            "supply at least one sample for this required tool schema",
        )),
        (false, false) => Err(problem(
            "schema-samples",
            field,
            "the operation declares no outputs, so supply an empty array",
        )),
        _ => Ok(samples),
    }
}

fn publication(
    env: &Environment,
    scope: &str,
    operation: &Value,
    tool: &Value,
    group: &Value,
    at: &str,
    core: &str,
) -> Checked<()> {
    for key in ["inputSchema", "outputSchema"] {
        let field = format!("{at}/{key}");
        let samples = tool_samples(operation, group, key, &field)?;
        if samples.is_empty() {
            if tool.get(key).is_some() {
                return Err(problem(
                    "IFC-033",
                    &field,
                    "the tool publishes outputSchema but the operation declares no outputs",
                ));
            }
            continue;
        }
        let published = tool
            .get(key)
            .ok_or_else(|| problem("IFC-033", &field, "tool schema missing"))?;
        if let Some(expected) = group["copy_count"].as_u64() {
            let count = published["$defs"]
                .as_object()
                .map_or(0, |defs| defs.keys().filter(|k| k.contains('#')).count());
            if count as u64 != expected {
                return Err(problem(
                    "IFC-033",
                    &format!("{at}/copy_count"),
                    "contract copy count differs from the expectation",
                ));
            }
        }
        let mut schema = operation
            .get(key)
            .cloned()
            .unwrap_or_else(|| json!({"type":"object"}));
        if key == "inputSchema" && operation.get("changes").is_some() {
            schema["required"] = json!(["revision"]);
        }
        for (i, sample) in samples.iter().enumerate() {
            let path = format!("{field}/{i}");
            let invalid = |_| sanitize(&path, Fault::Schema);
            let value = &sample["value"];
            let mut authored = env.valid(scope, &schema, value, core).map_err(invalid)?;
            if key == "inputSchema"
                && let Some(controls) = group["narrowings"].as_object()
            {
                for (name, narrowing) in controls {
                    if let Some(arg) = value.get(name) {
                        authored &= env
                            .valid("project", narrowing, arg, core)
                            .map_err(invalid)?;
                    }
                }
            }
            let standalone =
                conduit_controller::schemas::standalone_valid(published, value).map_err(invalid)?;
            if authored != standalone || sample["valid"] != authored {
                return Err(problem(
                    "IFC-033",
                    &path,
                    "authored, published and expected verdicts must agree",
                ));
            }
        }
    }
    Ok(())
}

/// Scan the bare ID lines independently of the runner's YAML traversal.
#[cfg(test)]
pub(super) fn scanned_promises(spec: &Path) -> BTreeSet<String> {
    fn visit(directory: &Path, ids: &mut BTreeSet<String>) {
        for entry in std::fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                visit(&path, ids);
            } else if let Ok(text) = std::fs::read_to_string(&path) {
                for id in text.lines().filter_map(|line| line.strip_prefix("- id: ")) {
                    if id.contains('-') {
                        assert!(
                            ids.insert(id.to_owned()),
                            "duplicate definition {id} in {}",
                            path.display()
                        );
                    }
                }
            }
        }
    }
    let mut ids = BTreeSet::new();
    visit(spec, &mut ids);
    ids
}
