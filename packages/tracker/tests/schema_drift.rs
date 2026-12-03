use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, path::Path};

fn documents(path: &Path) -> Vec<Value> {
    serde_yaml::Deserializer::from_str(&std::fs::read_to_string(path).unwrap())
        .map(|d| Value::deserialize(d).unwrap())
        .collect()
}

fn contracts() -> BTreeMap<String, Value> {
    documents(&Path::new(env!("CARGO_MANIFEST_DIR")).join("contracts.yaml"))
        .into_iter()
        .map(|d| (d["metadata"]["name"].as_str().unwrap().to_owned(), d))
        .collect()
}

fn compile(schema: &Value) -> jsonschema::Validator {
    jsonschema::options()
        .with_draft(jsonschema::Draft::Draft202012)
        .should_validate_formats(true)
        .build(schema)
        .unwrap()
}

// Adapted from provider-local-machine/tests/schema_drift.rs: resolve Conduit's
// schema-contract references into local Draft 2020-12 definitions, without fetches.
fn convert(
    value: &Value,
    owner: Option<&str>,
    core: &str,
    source: &BTreeMap<String, Value>,
    defs: &mut Map<String, Value>,
) -> Value {
    match value {
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|v| convert(v, owner, core, source, defs))
                .collect(),
        ),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, value)| {
                    if key == "$ref"
                        && let Some(reference) = value.as_str()
                    {
                        if let Some(name) = reference.strip_prefix(&format!("{core}#")) {
                            if !defs.contains_key(name) {
                                defs.insert(name.into(), json!({}));
                                let converted = convert(
                                    source
                                        .get(name)
                                        .unwrap_or_else(|| panic!("missing schema {name}")),
                                    Some(name),
                                    core,
                                    source,
                                    defs,
                                );
                                defs.insert(name.into(), converted);
                            }
                            return (key.clone(), json!(format!("#/$defs/{name}")));
                        }
                        if let (Some(owner), Some(local)) = (owner, reference.strip_prefix('#')) {
                            return (key.clone(), json!(format!("#/$defs/{owner}{local}")));
                        }
                    }
                    (key.clone(), convert(value, owner, core, source, defs))
                })
                .collect(),
        ),
        _ => value.clone(),
    }
}

#[test]
fn package_documents_validate_against_spec_including_schema_profile() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let spec = root.join("../../spec");
    if !spec.exists() {
        eprintln!("SKIPPED manifest/document schema validation: spec/ absent");
        return;
    }
    let assigned: Value =
        serde_yaml::from_str(&std::fs::read_to_string(spec.join("names.yaml")).unwrap()).unwrap();
    let core = assigned["corePackage"].as_str().unwrap();
    let mut source = BTreeMap::new();
    for directory in ["schemas", "core"] {
        for entry in std::fs::read_dir(spec.join(directory)).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "yaml") {
                for doc in documents(&path) {
                    if doc["kind"] == "Schema" {
                        source.insert(
                            doc["metadata"]["name"].as_str().unwrap().to_owned(),
                            doc["spec"].clone(),
                        );
                    }
                }
            }
        }
    }
    for (file, name) in [
        ("conduit.yaml", "manifest.v1"),
        ("contracts.yaml", "document.v1"),
    ] {
        let mut defs = Map::new();
        let mut schema = convert(
            &json!({"$ref": format!("{core}#{name}")}),
            None,
            core,
            &source,
            &mut defs,
        );
        schema["$defs"] = Value::Object(defs);
        let validator = compile(&schema);
        for document in documents(&root.join(file)) {
            let errors: Vec<_> = validator
                .iter_errors(&document)
                .map(|e| e.to_string())
                .collect();
            assert!(errors.is_empty(), "{file}: {errors:?}");
        }
    }
}

#[test]
fn exports_are_unique_local_contracts_and_capabilities_resolve() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let manifest = documents(&root.join("conduit.yaml")).remove(0);
    let docs = documents(&root.join("contracts.yaml"));
    let by_name = contracts();
    assert_eq!(docs.len(), by_name.len(), "duplicate contract name");
    let exports = manifest["exports"].as_array().unwrap();
    let mut seen = std::collections::BTreeSet::new();
    for export in exports {
        let name = export.as_str().unwrap();
        assert!(seen.insert(name), "duplicate export {name}");
        assert!(by_name.contains_key(name), "export has no document: {name}");
    }
    assert_eq!(exports.len(), docs.len());
    assert!(manifest.get("implementations").is_none());
    for (name, expected) in [
        (
            "issue-reading.v1",
            vec!["#read-issue.v1", "#list-issues.v1"],
        ),
        (
            "issue-working.v1",
            vec![
                "#read-issue.v1",
                "#list-issues.v1",
                "#comment-issue.v1",
                "#set-issue-state.v1",
            ],
        ),
        (
            "issue-coordinating.v1",
            vec![
                "#read-issue.v1",
                "#list-issues.v1",
                "#update-issue.v1",
                "#create-issue.v1",
                "#comment-issue.v1",
                "#set-issue-state.v1",
                "#close-issue.v1",
            ],
        ),
        (
            "issue-answering.v1",
            vec!["#read-issue.v1", "#answer-issue.v1"],
        ),
    ] {
        assert_eq!(by_name[name]["kind"], "Capability");
        assert_eq!(by_name[name]["spec"]["operations"], json!(expected));
        for operation in expected {
            assert_eq!(by_name[&operation[1..]]["kind"], "Operation");
        }
    }
}

#[test]
fn every_operation_schema_and_requirement_input_compiles() {
    let docs = contracts();
    for doc in docs.values() {
        match doc["kind"].as_str().unwrap() {
            "Operation" => {
                for field in ["inputSchema", "outputSchema"] {
                    compile(&doc["spec"][field]);
                }
            }
            "Requirement" => {
                for input in doc["spec"]["inputs"].as_object().unwrap().values() {
                    compile(&input["schema"]);
                }
            }
            "Capability" | "Conduit" => (),
            other => panic!("unexpected contract kind {other}"),
        }
    }
}

#[test]
fn work_takes_the_issue_scope_as_required_inputs() {
    let docs = contracts();
    let work = &docs["work"]["spec"];
    let inputs = work["inputs"].as_object().expect("work declares inputs");
    assert_eq!(inputs.len(), 2);
    for name in ["issues", "deadline"] {
        let input = &inputs[name];
        assert!(input.get("default").is_none());
        assert!(input.get("optional").is_none());
        assert_eq!(
            input["schema"],
            docs["issue-scope.v1"]["spec"]["inputs"][name]["schema"]
        );
        assert_eq!(
            input["to"],
            json!([format!("/requirements/scope/arguments/{name}")])
        );
    }
    assert_eq!(
        work["requirements"],
        json!({"scope": {"requirement": "#issue-scope.v1"}})
    );
    for name in ["read", "coordinate", "answer"] {
        let spec = &docs[name]["spec"];
        assert!(spec.get("inputs").is_none());
        assert!(spec.get("requirements").is_none());
    }
}

#[test]
fn requirement_arguments_require_scope_and_offset_deadline() {
    let docs = contracts();
    let inputs = docs["issue-scope.v1"]["spec"]["inputs"]
        .as_object()
        .unwrap();
    assert_eq!(inputs.len(), 2);
    let mut properties = Map::new();
    let mut required = Vec::new();
    for (name, input) in inputs {
        properties.insert(name.clone(), input["schema"].clone());
        assert!(input.get("default").is_none());
        assert!(input.get("optional").is_none());
        required.push(name.clone());
    }
    let validator = compile(&json!({
        "type": "object", "properties": properties, "required": required,
        "additionalProperties": false
    }));
    for deadline in ["2030-01-02T03:04:05Z", "2030-01-02T08:34:05+05:30"] {
        assert!(validator.is_valid(&json!({"issues": ["SYN-123"], "deadline": deadline})));
    }
    let valid = json!({"issues": ["SYN-123"], "deadline": "2030-01-02T03:04:05Z"});
    for issues in [json!([]), json!(["SYN-123", "SYN-123"])] {
        let mut invalid = valid.clone();
        invalid["issues"] = issues;
        assert!(!validator.is_valid(&invalid));
    }
    for issue in [
        "-SYN-123",
        "SYN_123",
        "",
        " SYN-123",
        "SYN-123\n",
        "SYN/123",
    ] {
        let mut invalid = valid.clone();
        invalid["issues"] = json!([issue]);
        assert!(!validator.is_valid(&invalid), "accepted {issue:?}");
    }
    for deadline in ["2030-01-02", "2030-01-02T03:04:05", "2030-13-02T03:04:05Z"] {
        let mut invalid = valid.clone();
        invalid["deadline"] = json!(deadline);
        assert!(!validator.is_valid(&invalid), "accepted {deadline}");
    }
    for field in ["issues", "deadline"] {
        let mut invalid = valid.clone();
        invalid.as_object_mut().unwrap().remove(field);
        assert!(!validator.is_valid(&invalid));
    }
}

#[test]
fn operation_arguments_outputs_and_repeat_contracts() {
    let docs = contracts();
    let identifier = &docs["issue-scope.v1"]["spec"]["inputs"]["issues"]["schema"]["items"];
    let issue = json!({"identifier": "SYN-123", "title": "Synthetic issue",
        "description": null, "state": "Todo", "closed": false, "updatedAt": "2030-01-02T03:04:05Z"});
    let read = &docs["read-issue.v1"]["spec"];
    let list = &docs["list-issues.v1"]["spec"];
    let update = &docs["update-issue.v1"]["spec"];
    for operation in [read, list, update] {
        assert_ne!(operation["startsModelWork"], true);
        assert!(operation.get("deduplicates").is_none());
        assert_eq!(operation["openWorldHint"], true);
        let output = if operation == list {
            &operation["outputSchema"]["properties"]["issues"]["items"]
        } else {
            &operation["outputSchema"]["properties"]["issue"]
        };
        assert_eq!(&output["properties"]["identifier"], identifier);
        let validator = compile(output);
        let mut issue = issue.clone();
        if operation == read {
            issue["answer"] = Value::Null;
            issue["comments"] = json!([]);
        }
        assert!(validator.is_valid(&issue));
        for field in ["relations", "parent", "subIssues"] {
            let mut invalid = issue.clone();
            invalid[field] = json!([]);
            assert!(!validator.is_valid(&invalid));
        }
        for field in [
            "identifier",
            "title",
            "description",
            "state",
            "closed",
            "updatedAt",
        ] {
            let mut invalid = issue.clone();
            invalid.as_object_mut().unwrap().remove(field);
            assert!(!validator.is_valid(&invalid));
        }
        if operation != list {
            assert_eq!(&operation["inputSchema"]["properties"]["issue"], identifier);
            assert!(compile(&operation["outputSchema"]).is_valid(&json!({"issue": issue})));
        }
    }
    for operation in [read, list] {
        assert!(operation.get("effect").is_none());
        assert_eq!(operation["idempotentHint"], true);
    }
    assert!(update["effect"].as_str().is_some_and(|s| !s.is_empty()));
    assert_eq!(update["idempotentHint"], false);
    assert_eq!(update["outputSchema"]["required"], json!(["issue"]));
    assert!(compile(&read["inputSchema"]).is_valid(&json!({"issue": "SYN-123"})));
    assert!(!compile(&read["inputSchema"]).is_valid(&json!({"issue": "-syn-123"})));
    let list_input = compile(&list["inputSchema"]);
    assert!(list_input.is_valid(&json!({"limit": 2})));
    for invalid in [
        json!({}),
        json!({"limit": 0}),
        json!({"limit": 1, "cursor": "x"}),
    ] {
        assert!(!list_input.is_valid(&invalid));
    }
    let list_output = compile(&list["outputSchema"]);
    assert!(list_output.is_valid(&json!({"issues": []})));
    assert!(list_output.is_valid(&json!({"issues": [issue]})));
    for extra in ["count", "cursor"] {
        let mut invalid = json!({"issues": []});
        invalid[extra] = json!(0);
        assert!(!list_output.is_valid(&invalid));
    }
    let update_input = compile(&update["inputSchema"]);
    for valid in [
        json!({"issue": "SYN-123", "title": ""}),
        json!({"issue": "SYN-123", "description": null}),
        json!({"issue": "SYN-123", "title": "Edit", "description": "SYN-456 is text"}),
    ] {
        assert!(update_input.is_valid(&valid));
    }
    for invalid in [
        json!({"issue": "SYN-123"}),
        json!({"issue": "SYN-123", "title": "Edit", "team": "OTHER"}),
        json!({"issue": "SYN-123", "title": "Edit", "parent": "SYN-456"}),
    ] {
        assert!(!update_input.is_valid(&invalid));
    }
}

#[test]
fn roles_templates_writes_and_marker_are_portable() {
    let docs = contracts();
    for (name, cap) in [
        ("read", "issue-reading.v1"),
        ("work", "issue-working.v1"),
        ("coordinate", "issue-coordinating.v1"),
        ("answer", "issue-answering.v1"),
    ] {
        assert_eq!(docs[name]["kind"], "Conduit");
        assert_eq!(docs[name]["spec"]["capability"], format!("#{cap}"));
        assert_eq!(
            docs[name]["spec"]["operations"],
            docs[cap]["spec"]["operations"]
        );
    }
    assert!(
        !docs["issue-coordinating.v1"]["spec"]["operations"]
            .as_array()
            .unwrap()
            .contains(&json!("#answer-issue.v1"))
    );
    let mut writes = 0;
    for d in docs.values().filter(|d| d["kind"] == "Operation") {
        let s = &d["spec"];
        assert!(s.get("reservedToRoot").is_none());
        assert_ne!(s["startsModelWork"], true);
        assert_eq!(s["openWorldHint"], true);
        if s.get("effect").is_some() {
            writes += 1;
            assert_eq!(s["idempotentHint"], false);
        }
    }
    assert_eq!(writes, 6);
    let validator = compile(&docs["comment-issue.v1"]["spec"]["inputSchema"]);
    for body in [
        "",
        "Answer recorded through Conduit.",
        "Answer recorded through Conduit.\n\nSYN-answer",
    ] {
        assert!(!validator.is_valid(&json!({"issue":"SYN-1","body":body})));
    }
    assert!(validator.is_valid(&json!({"issue":"SYN-1","body":"SYN-comment"})));
    let id = compile(&docs["issue-scope.v1"]["spec"]["inputs"]["issues"]["schema"]["items"]);
    for value in ["1", "syn-1", "SYN-1", "a-", &"a".repeat(64)] {
        assert!(id.is_valid(&json!(value)));
    }
    for value in ["", "-1", "SYN-1\n", "SYN_1", &"a".repeat(65)] {
        assert!(!id.is_valid(&json!(value)));
    }
    let read = compile(&docs["read-issue.v1"]["spec"]["outputSchema"]);
    let mut value = json!({"issue":{"identifier":"SYN-1","title":"SYN-title","description":null,
        "state":"SYN-open","closed":false,"updatedAt":"2026-01-01T00:00:00Z","answer":null,"comments":[]}});
    assert!(read.is_valid(&value));
    value["issue"]["comments"] = json!(vec![
        json!({"body":"SYN-comment","createdAt":"2026-01-01T00:00:00Z","answer":false});
        51
    ]);
    assert!(!read.is_valid(&value));
}
