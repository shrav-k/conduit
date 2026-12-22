use runtime_provider_kit::{names, schemas};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, path::Path};

fn documents(path: &Path) -> Vec<Value> {
    serde_yaml::Deserializer::from_str(&std::fs::read_to_string(path).unwrap())
        .map(|d| Value::deserialize(d).unwrap())
        .collect()
}
fn convert(
    value: &Value,
    owner: Option<&str>,
    source: &BTreeMap<String, Value>,
    defs: &mut Map<String, Value>,
) -> Value {
    match value {
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|v| convert(v, owner, source, defs))
                .collect(),
        ),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, value)| {
                    if key == "$ref" {
                        let reference = value.as_str().unwrap();
                        if let Some(name) =
                            reference.strip_prefix(&format!("{}#", names::CORE_PACKAGE))
                        {
                            if !defs.contains_key(name) {
                                defs.insert(name.into(), json!({}));
                                let converted = convert(&source[name], Some(name), source, defs);
                                defs.insert(name.into(), converted);
                            }
                            return (key.clone(), json!(format!("#/$defs/{name}")));
                        }
                        if let (Some(owner), Some(local)) = (owner, reference.strip_prefix('#')) {
                            return (key.clone(), json!(format!("#/$defs/{owner}{local}")));
                        }
                    }
                    (key.clone(), convert(value, owner, source, defs))
                })
                .collect(),
        ),
        _ => value.clone(),
    }
}
#[test]
fn all_copies_match_spec_and_every_reference_is_local() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec");
    if !root.exists() {
        // The library also builds/tests as an independently copied crate. Repository CI runs
        // this assertion with spec present; standalone consumers have nothing to compare.
        return;
    }
    let mut source = BTreeMap::new();
    for entry in std::fs::read_dir(root.join("schemas")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "yaml") {
            for doc in documents(&path) {
                if doc["kind"] == "Schema" {
                    source.insert(
                        doc["metadata"]["name"].as_str().unwrap().into(),
                        doc["spec"].clone(),
                    );
                }
            }
        }
    }
    let capability = documents(&root.join("core/capabilities.yaml"))
        .into_iter()
        .find(|d| d["metadata"]["name"] == "machine-provider.v1")
        .unwrap();
    let required: std::collections::BTreeSet<_> = capability["spec"]["operations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| {
            v.as_str()
                .unwrap()
                .strip_prefix(&format!("{}#", names::CORE_PACKAGE))
                .unwrap()
        })
        .collect();
    assert_eq!(required, schemas::OPERATIONS.into_iter().collect());
    let mut required = required;
    required.insert("erase-resource.v1");
    let mut operations = Map::new();
    for doc in documents(&root.join("core/operations.yaml")) {
        if let Some(name) = doc["metadata"]["name"]
            .as_str()
            .filter(|n| required.contains(n))
        {
            let schemas = doc["spec"]
                .as_object()
                .unwrap()
                .iter()
                .filter(|(k, _)| {
                    matches!(k.as_str(), "inputSchema" | "outputSchema" | "destroysData")
                })
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            operations.insert(name.into(), Value::Object(schemas));
        }
    }
    assert!(
        operations.contains_key("erase-resource.v1"),
        "missing core erasure contract"
    );
    let mut defs = Map::new();
    let operations = convert(&Value::Object(operations), None, &source, &mut defs);
    let expected = json!({"operations":operations,"definitions":defs});
    assert!(
        expected == *schemas::COPIES,
        "schema copies drifted from spec"
    );
    for name in required {
        for kind in ["inputSchema", "outputSchema"] {
            {
                let schema = schemas::schema(name, kind).expect("each operation has both schemas");
                assert!(
                    jsonschema::options()
                        .with_draft(jsonschema::Draft::Draft202012)
                        .build(&schema)
                        .is_ok()
                );
            }
        }
    }
    let assigned: Value =
        serde_yaml::from_str(&std::fs::read_to_string(root.join("names.yaml")).unwrap()).unwrap();
    for (key, value) in [
        ("corePackage", names::CORE_PACKAGE),
        ("metaPrefix", names::META_PREFIX),
        ("controllerUrlVariable", names::CONTROLLER_URL_VARIABLE),
        ("identityDirVariable", names::IDENTITY_DIR_VARIABLE),
        ("homeDirVariable", names::STATE_DIR_VARIABLE),
    ] {
        assert!(assigned[key] == value, "assigned name drifted");
    }
    let files = schemas::identity_file_names();
    for key in [
        "x509BundleFile",
        "jwtBundleFile",
        "controllerIdFile",
        "tokenFile",
    ] {
        assert!(files.contains(&assigned[key].as_str().unwrap()));
    }
    assert_eq!(files.len(), 4);
    let input = schemas::schema("start-instance.v1", "inputSchema").unwrap();
    let gate = &input["properties"]["identity"]["properties"]["gate"]["properties"];
    for name in ["certificateFile", "keyFile"] {
        let file = assigned[name].as_str().unwrap();
        assert!(gate.get(file).is_some() && !files.contains(&file));
    }
    assert!(gate.get("token").is_none());
}

#[test]
fn erasure_is_exported_without_a_client_implementation() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec");
    if !root.exists() {
        return;
    }
    let core = &documents(&root.join("core/conduit.yaml"))[0];
    assert!(
        core["exports"]
            .as_array()
            .unwrap()
            .contains(&json!("erase-resource.v1"))
    );
    assert!(
        !core["implementations"]
            .to_string()
            .contains("erase-resource.v1")
    );
}
