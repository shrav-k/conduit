use super::*;
use crate::grants::CORE;

// Include values that a fixed sample cannot guess, in particular constants
// outside the grammar fixtures and filled required properties.
pub(crate) fn witnesses(schema: &Value) -> Vec<Value> {
    fn add(v: &Value, out: &mut Vec<Value>) {
        match v {
            Value::Object(m) => {
                for key in ["const", "default"] {
                    if let Some(x) = m.get(key) {
                        out.push(x.clone());
                    }
                }
                for key in ["enum", "examples"] {
                    if let Some(a) = v[key].as_array() {
                        out.extend(a.iter().cloned());
                    }
                }
                if let Some(required) = v["required"].as_array() {
                    let mut minimal = json!({});
                    for name in required.iter().filter_map(Value::as_str) {
                        let sub = &v["properties"][name];
                        minimal[name] = sub
                            .get("default")
                            .or_else(|| sub.get("const"))
                            .cloned()
                            .unwrap_or_else(|| match sub["type"].as_str() {
                                Some("array") => json!([]),
                                Some("object") => json!({}),
                                Some("string") => json!(""),
                                Some("integer" | "number") => json!(0),
                                Some("boolean") => json!(false),
                                _ => Value::Null,
                            });
                    }
                    out.push(minimal);
                }
                for val in m.values() {
                    add(val, out);
                }
            }
            Value::Array(a) => {
                for val in a {
                    add(val, out);
                }
            }
            _ => {}
        }
    }
    let mut out=json!([null,false,true,0,1,-1,2.5,"","x","true","false","1s","1d","Pool","core",
        format!("{CORE}#inspect.v1"),format!("{CORE}#list.v1"),"fetch","push","read","write",
        format!("{CORE}#get-secret.v1"),[],["x"],{},{"when":"true"},{"calls":1,"per":"1s"},
        {"rate":{"calls":1,"per":"1s"}},{"kind":"Pool","name":"core"},{"kind":"Interface","name":"root"},"abcde"]).as_array().unwrap().clone();
    add(schema, &mut out);
    let mut seen = BTreeSet::new();
    out.retain(|v| seen.insert(v.to_string()));
    out
}

#[test]
fn partial_schema_completions() {
    let env = Environment {
        scopes: BTreeMap::from([(
            "core".into(),
            Scope {
                address: CORE.into(),
                version: None,
                manifest: BTreeMap::new(),
                exports: None,
                contracts: BTreeMap::from([(
                    "sample.v1".into(),
                    json!({"kind":"Schema","spec":{"$defs":{"n":{"required":["missing"]}},"$ref":"#/$defs/n"}}),
                )]),
            },
        )]),
    };
    // A cycle repeats the same schema and instance. A shared graph
    // finishes in linear time even if every branch fails.
    let holes = Holes(BTreeMap::from([(
        "/x".into(),
        Hole {
            input: "late".into(),
            presence: Presence::Always,
            domain: Domain::Any,
        },
    )]));
    let cycle = json!({"$defs":{"a":{"anyOf":[{"$ref":"#/$defs/a"},{"$ref":"#/$defs/a"}]}},"$ref":"#/$defs/a"});
    assert_eq!(
        partial::bounded_decision(&env, &cycle, &holes, 8),
        partial::Decision::Unknown
    );
    let mut shared = json!({"$defs":{"a0":false},"$ref":"#/$defs/a30"});
    for i in 1..=30 {
        let edge = json!({"$ref":format!("#/$defs/a{}",i-1)});
        shared["$defs"][format!("a{i}")] = json!({"anyOf":[edge,edge]});
    }
    assert!(matches!(
        partial::bounded_decision(&env, &shared, &holes, 4 * 30 + 2),
        partial::Decision::Fail(..)
    ));
    for (schema, expected) in [
        (json!({"anyOf":[true,false]}), partial::Decision::Pass),
        (
            json!({"allOf":[false,true]}),
            partial::Decision::Fail("".into(), "/allOf".into()),
        ),
    ] {
        assert_eq!(
            partial::bounded_decision(&env, &schema, &holes, 2),
            expected
        );
    }
    let mut corpus = vec![];
    for (schema, keyword) in [
        (json!({"type":"array"}), "type"),
        (
            json!({"anyOf":[{"required":["z"]},{"type":"array"}]}),
            "anyOf",
        ),
        (
            json!({"allOf":[{"type":"object"},{"required":["z"]}]}),
            "allOf",
        ),
        (
            json!({"oneOf":[{"required":["x"]},{"type":"object"}]}),
            "oneOf",
        ),
        (
            json!({"oneOf":[{"required":["z"]},{"type":"string"}]}),
            "oneOf",
        ),
        (json!({"not":{"required":["x"]}}), "not"),
        (
            json!({"if":{"required":["x"]},"then":{"required":["z"]}}),
            "required",
        ),
        (
            json!({"if":{"properties":{"x":{"const":null}}},"then":{"required":["z"]}}),
            "",
        ),
        (
            json!({"if":{"properties":{"x":{"const":null}}},"then":false,"else":false}),
            "if",
        ),
        (json!({"const":{"x":"zzz"}}), ""),
        (json!({"const":{"y":1}}), "const"),
        (json!({"enum":[{"x":"zzz"},{}]}), ""),
        (json!({"enum":[{},[]]}), "enum"),
        (
            json!({"properties":{"x":{"maximum":1,"exclusiveMinimum":-1}}}),
            "",
        ),
        (
            json!({"properties":{"x":{"type":"string","maxLength":10,"format":"date-time","examples":["2026-01-01T00:00:00Z"]}}}),
            "",
        ),
        (
            json!({"properties":{"x":{"type":"object","properties":{"id":{"type":"integer","default":1}},"required":["id"]}}}),
            "",
        ),
        (json!({"maxProperties":0}), "maxProperties"),
        (json!({"minProperties":2}), "minProperties"),
        (json!({"propertyNames":{"const":"y"}}), "propertyNames"),
        (
            json!({"additionalProperties":false}),
            "additionalProperties",
        ),
        (
            json!({"dependentRequired":{"x":["z"]}}),
            "dependentRequired",
        ),
        (
            json!({"dependentSchemas":{"x":{"required":["z"]}}}),
            "required",
        ),
        (
            json!({"$ref":"#/$defs/n","$defs":{"n":{"required":["z"]}}}),
            "required",
        ),
        (json!({"$ref":format!("{CORE}#sample.v1")}), "required"),
        (
            json!({"patternProperties":{"^x":{"type":"string","minLength":5,"pattern":"^abc","examples":["abcde"]}}}),
            "",
        ),
        (
            json!({"properties":{"x":{"type":"integer","minimum":0,"exclusiveMaximum":2,"default":1}}}),
            "",
        ),
        (
            json!({"properties":{"x":{"type":"object","properties":{"a":{"default":"ok"}},"required":["a"]}}}),
            "",
        ),
    ] {
        corpus.push((schema, json!({"x":null}), vec!["/x"], keyword));
    }
    for (schema, keyword) in [
        (json!({"maxItems":1}), "maxItems"),
        (json!({"minItems":4}), "minItems"),
        (json!({"uniqueItems":true}), "uniqueItems"),
        (
            json!({"contains":{"type":"string"},"minContains":2}),
            "contains",
        ),
        (
            json!({"contains":{"type":"number"},"maxContains":1}),
            "contains",
        ),
        (
            json!({"prefixItems":[true,true,{"const":"unusual"}],"items":false}),
            "",
        ),
        (json!({"contains":{"type":"number"}}), ""),
    ] {
        corpus.push((schema, json!([1, 1.0, null]), vec!["/2"], keyword));
    }
    corpus.push((
        json!({"properties":{"arr":{"items":{"anyOf":[{"type":"string"},{"required":["kind"]}]}}}}),
        json!({"arr":[{"name":null}],"other":null}),
        vec!["/arr/0/name", "/other"],
        "anyOf",
    ));
    for schema in [json!(false), json!({"not":{}}), json!({"not":true})] {
        corpus.push((schema, json!(null), vec![""], "reject"));
    }
    let mut errors = vec![];
    for (schema, value, paths, keyword) in corpus {
        let holes = Holes(
            paths
                .iter()
                .map(|p| {
                    (
                        p.to_string(),
                        Hole {
                            input: if *p == "/other" { "sibling" } else { "late" }.into(),
                            presence: Presence::Always,
                            domain: Domain::Any,
                        },
                    )
                })
                .collect(),
        );
        let result = env
            .decided_failure("core", &schema, "", &value, CORE, &holes)
            .unwrap();
        let fail = result.is_some();
        let pass = env
            .decision("core", &schema, "", &value, CORE, &holes)
            .unwrap()
            == partial::Decision::Pass;
        if fail == keyword.is_empty()
            || (fail && keyword != "reject" && !result.as_ref().unwrap().keyword.ends_with(keyword))
        {
            errors.push(format!(
                "{schema}: expected {keyword}, got {:?}",
                result.as_ref().map(|e| &e.keyword)
            ));
        }
        if let Some(f) = result {
            if paths.len() == 2 {
                assert!(
                    f.message.contains("late") && !f.message.contains("sibling"),
                    "{}",
                    f.message
                );
            }
            assert_eq!(
                f.instance_pointer,
                if paths.len() == 2 { "/arr/0" } else { "" },
                "{schema}"
            );
        }
        let mut completions = vec![value.clone()];
        for path in &paths {
            let mut next = vec![];
            let ws = if paths.len() == 1 {
                witnesses(&schema)
            } else {
                vec![json!(null), json!(1), json!("1s"), json!({})]
            };
            for v in completions {
                for w in &ws {
                    let mut made = v.clone();
                    *made.pointer_mut(path).unwrap() = w.clone();
                    next.push(made);
                }
            }
            completions = next;
        }
        for v in completions {
            let made = env.fill("core", &schema, &v, false, CORE).unwrap();
            let concrete = env.failure_at("core", &schema, "", &made, CORE).unwrap();
            let no_holes = env
                .decided_failure("core", &schema, "", &made, CORE, &Holes::default())
                .unwrap();
            let where_failed = |e: SchemaFailure| (e.instance_pointer, e.keyword);
            if fail && concrete.is_none() || pass && concrete.is_some() {
                errors.push(format!("{schema}: contrary completion {made}"));
            }
            assert_eq!(concrete.map(where_failed), no_holes.map(where_failed));
        }
    }
    for (schema, expected) in [
        (json!({"required":["x"]}), partial::Decision::Unknown),
        (json!({"minProperties":1}), partial::Decision::Unknown),
        (json!({"const":{"x":7}}), partial::Decision::Unknown),
        (json!({"enum":[{"x":false}]}), partial::Decision::Unknown),
        (
            json!({"not":{"properties":{"x":false}}}),
            partial::Decision::Unknown,
        ),
        (
            json!({"if":{"required":["x"]},"else":false}),
            partial::Decision::Unknown,
        ),
        (
            json!({"dependentRequired":{"x":["y"]}}),
            partial::Decision::Unknown,
        ),
        (
            json!({"additionalProperties":false}),
            partial::Decision::Unknown,
        ),
        (
            json!({"minProperties":2}),
            partial::Decision::Fail("".into(), "/minProperties".into()),
        ),
        (json!({"maxProperties":0}), partial::Decision::Unknown),
        (
            json!({"propertyNames":{"const":"y"}}),
            partial::Decision::Unknown,
        ),
        (
            json!({"dependentSchemas":{"x":false}}),
            partial::Decision::Unknown,
        ),
    ] {
        let holes = Holes(BTreeMap::from([(
            "/x".into(),
            Hole {
                input: "late".into(),
                presence: Presence::Maybe,
                domain: Domain::Any,
            },
        )]));
        let d = env
            .decision("core", &schema, "", &json!({"x":null}), CORE, &holes)
            .unwrap();
        assert_eq!(d, expected);
        // Registration leaves an optional destination out of the literal.
        let absent = env
            .decision("core", &schema, "", &json!({}), CORE, &holes)
            .unwrap();
        assert_eq!(absent, expected, "{schema}");
        for v in
            std::iter::once(json!({})).chain(witnesses(&schema).into_iter().map(|x| json!({"x":x})))
        {
            let valid = env.valid("core", &schema, &v, CORE).unwrap();
            assert!(d == partial::Decision::Unknown || valid == (d == partial::Decision::Pass));
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[test]
fn partial_optional_members_in_nested_objects_and_equality() {
    use partial::Decision::{Fail, Unknown};
    let env = Environment {
        scopes: BTreeMap::new(),
    };
    let decide = |schema: Value, value: &Value, path: &str| {
        let holes = Holes(BTreeMap::from([(
            path.into(),
            Hole {
                input: "late".into(),
                presence: Presence::Maybe,
                domain: Domain::Scalar,
            },
        )]));
        env.decision("core", &schema, "", value, CORE, &holes)
            .unwrap()
    };
    let value = json!({"rows":[{"fixed":1}]});
    let path = "/rows/0/a~1b~0c";
    for schema in [
        json!({"minProperties":2,"maxProperties":2}),
        json!({"dependentRequired":{"fixed":["a/b~c"]}}),
        json!({"patternProperties":{"^a/":false}}),
        json!({"const":{"fixed":1,"a/b~c":true}}),
    ] {
        assert_eq!(
            decide(
                json!({"properties":{"rows":{"items":schema}}}),
                &value,
                path
            ),
            Unknown
        );
    }
    for schema in [
        json!({"minProperties":3}),
        json!({"required":["other"]}),
        json!({"const":{"fixed":2}}),
        json!({"const":{"fixed":1,"a/b~c":[]}}),
    ] {
        assert!(matches!(
            decide(
                json!({"properties":{"rows":{"items":schema}}}),
                &value,
                path
            ),
            Fail(..)
        ));
    }
    assert_eq!(value, json!({"rows":[{"fixed":1}]}));
    for (pair, hole) in [(json!([{},{"x":1}]), "/0/x"), (json!([{"x":1},{}]), "/1/x")] {
        assert_eq!(decide(json!({"uniqueItems":true}), &pair, hole), Unknown);
    }
}
