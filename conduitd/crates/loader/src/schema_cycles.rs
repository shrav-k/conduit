//! References and in-place applicators must make progress before returning
//! to the same schema. Check the graph without recursing down reference chains.
use crate::schemas::{LIST_OF_SCHEMAS, MAP_OF_SCHEMAS, ONE_SCHEMA};
use serde_json::Value;
use std::collections::BTreeSet;

pub const CYCLE_REPAIR: &str = "A schema reference cycle checks the same value again. Remove the cycle or move the recursive reference under a property or array item.";

/// Decode percent escapes before interpreting a local JSON Pointer.
pub fn decode_fragment(s: &str) -> Result<String, String> {
    let mut out = Vec::new();
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        out.push(if b == b'%' {
            let a = bytes.next().ok_or("incomplete URI escape")?;
            let b = bytes.next().ok_or("incomplete URI escape")?;
            u8::from_str_radix(std::str::from_utf8(&[a, b]).map_err(|e| e.to_string())?, 16)
                .map_err(|e| e.to_string())?
        } else {
            b
        });
    }
    String::from_utf8(out).map_err(|e| e.to_string())
}

/// Return a reference leading into a cycle in this authored resource.
/// The loader can check local fragments alone. Admission also resolves
/// named references against the exact scopes supplied with the project.
pub fn schema_cycle<'a>(
    scope: &'a str,
    root: &'a Value,
    resolve: impl Fn(&str, &str) -> Option<(&'a str, &'a Value)>,
) -> Option<String> {
    // Start a separate search at every reference, even in an unused $defs
    // entry or below a property. Data such as examples is never a schema.
    let mut sites = vec![(String::new(), root)];
    let mut finished = BTreeSet::new();
    while let Some((path, node)) = sites.pop() {
        crate::work::step();
        if !node.is_object() {
            continue;
        }
        for k in MAP_OF_SCHEMAS {
            if let Some(children) = node[k].as_object() {
                for (name, child) in children {
                    let token = name.replace('~', "~0").replace('/', "~1");
                    sites.push((format!("{path}/{k}/{token}"), child));
                }
            }
        }
        for k in LIST_OF_SCHEMAS {
            if let Some(children) = node[k].as_array() {
                for (i, child) in children.iter().enumerate() {
                    sites.push((format!("{path}/{k}/{i}"), child));
                }
            }
        }
        for k in ONE_SCHEMA {
            if let Some(child) = node.get(k) {
                sites.push((format!("{path}/{k}"), child));
            }
        }
        if node.get("$ref").is_none() {
            continue;
        }

        // Only edges that apply a schema to the same instance belong here.
        // Each borrowed schema has a stable identity within its resource.
        let mut active = BTreeSet::new();
        let mut stack = vec![(scope, root, node, false)];
        while let Some((scope, resource, schema, leaving)) = stack.pop() {
            crate::work::step();
            let id = std::ptr::from_ref(schema);
            if leaving {
                active.remove(&id);
                finished.insert(id);
                continue;
            }
            if finished.contains(&id) {
                continue;
            }
            if !active.insert(id) {
                return Some(format!("{path}/$ref"));
            }
            stack.push((scope, resource, schema, true));
            for k in ["not", "if", "then", "else"] {
                if let Some(child) = schema.get(k) {
                    stack.push((scope, resource, child, false));
                }
            }
            for k in ["allOf", "anyOf", "oneOf"] {
                if let Some(children) = schema[k].as_array() {
                    stack.extend(children.iter().map(|s| (scope, resource, s, false)));
                }
            }
            if let Some(children) = schema["dependentSchemas"].as_object() {
                stack.extend(children.values().map(|s| (scope, resource, s, false)));
            }
            if let Some(reference) = schema["$ref"].as_str() {
                if reference == "#" || reference.starts_with("#/") {
                    // Dangling pointers and unresolved contracts keep SCH-015.
                    if let Ok(p) = decode_fragment(&reference[1..])
                        && let Some(target) = resource.pointer(&p)
                    {
                        stack.push((scope, resource, target, false));
                    }
                } else if let Some((other, target)) = resolve(scope, reference) {
                    stack.push((other, target, target, false));
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn local(root: &Value) -> Option<String> {
        schema_cycle("", root, |_, _| None)
    }

    #[test]
    fn schema_cycles_follow_only_in_place_applicators() {
        let back = json!({"$ref":"#"});
        for key in ["not", "if", "then", "else"] {
            assert!(local(&json!({key:&back})).is_some(), "{key}");
        }
        for key in ["allOf", "oneOf", "anyOf"] {
            assert!(local(&json!({key:[&back]})).is_some(), "{key}");
        }
        assert!(local(&json!({"dependentSchemas":{"n":back}})).is_some());
        for key in ["properties", "patternProperties"] {
            assert!(local(&json!({key:{"n":back}})).is_none(), "{key}");
        }
        for key in ["contains", "items", "additionalProperties", "propertyNames"] {
            assert!(local(&json!({key:back})).is_none(), "{key}");
        }
        assert!(local(&json!({"prefixItems":[back]})).is_none());
        assert!(local(&json!({"const":back,"examples":[back],"default":back})).is_none());
        assert_eq!(
            local(&json!({"$defs":{"a/b":{"$ref":"#/%24defs/a~1b"}}})),
            Some("/$defs/a~1b/$ref".into())
        );
        assert_eq!(
            local(&json!({"items":{"$ref":"#/items"}})),
            Some("/items/$ref".into())
        );
    }

    #[test]
    fn schema_cycle_search_handles_long_chains_without_recursing() {
        let mut root = json!({"$defs":{"n0":true},"$ref":"#/$defs/n10000"});
        for n in 1..=10000 {
            root["$defs"][format!("n{n}")] = json!({"$ref":format!("#/$defs/n{}",n-1)});
        }
        assert!(local(&root).is_none());
        root["$defs"]["n0"] = json!({"$ref":"#"});
        assert!(local(&root).is_some());
    }

    #[test]
    fn schema_cycle_location_in_submitted_and_archived_files() {
        use crate::{Specification, diagnostic_result, read_archive_files, read_submitted_files};
        let spec = Specification::read(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../spec"),
        )
        .unwrap();
        let schema = json!({"apiVersion":spec.names().api_version,"kind":"Schema",
            "metadata":{"name":"loop.v1"},"spec":{"$defs":{"unused":{"not":{"$ref":"#/$defs/unused"}}}}});
        let files = [("contract.json".into(), serde_json::to_vec(&schema).unwrap())];
        for diagnostics in [
            read_submitted_files(&files, &spec).unwrap_err(),
            read_archive_files(&files, &spec).unwrap_err(),
        ] {
            let d = diagnostic_result(&diagnostics.0[0]);
            assert_eq!(d["ruleId"], "SUB-005", "{d}");
            assert_eq!(
                d["locations"][0]["logicalLocations"][0]["fullyQualifiedName"],
                "/spec/$defs/unused/not/$ref",
                "{d}"
            );
            assert!(
                d["message"]["text"]
                    .as_str()
                    .unwrap()
                    .contains("Remove the cycle")
            );
        }
    }
}
