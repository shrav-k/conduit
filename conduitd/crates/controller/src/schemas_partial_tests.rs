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

#[test]
fn partial_cycle_does_not_delegate_an_untouched_sibling() {
    let env = Environment {
        scopes: BTreeMap::new(),
    };
    let holes = Holes(BTreeMap::from([(
        "/x".into(),
        Hole {
            input: "late".into(),
            presence: Presence::Always,
            domain: Domain::Any,
        },
    )]));
    let a = json!({"$ref":"#/$defs/a"});
    let b = json!({"$ref":"#/$defs/b"});
    let schema = json!({"$defs":{
        "a":{"anyOf":vec![&b;64],"oneOf":[a,b],"not":b,"if":a,"then":b,"else":a,
             "properties":{"x":a},"additionalProperties":b,"allOf":[b,a]},
        "b":{"allOf":vec![&a;64],"anyOf":[b,a],"properties":{"x":b},
             "dependentSchemas":{"x":a},"patternProperties":{"^x":a}}},
        "$ref":"#/$defs/a"});
    let value = json!({"x":null,"y":{"x":null}});
    assert_eq!(
        env.decision("core", &schema, "", &value, CORE, &holes)
            .unwrap(),
        partial::Decision::Unknown
    );
    assert!(
        env.decided_failure("core", &schema, "", &value, CORE, &holes)
            .unwrap()
            .is_none()
    );
    assert!(
        env.valid("core", &schema, &value, CORE)
            .unwrap_err()
            .contains("SUB-005")
    );
    let legal = json!({"properties":{"y":{"properties":{"x":false}}}});
    assert_eq!(
        env.decided_failure("core", &legal, "", &value, CORE, &holes)
            .unwrap()
            .unwrap()
            .instance_pointer,
        "/y/x"
    );
}

/// `mutual-wide`: two definitions that apply each other at one instance location through
/// every combinator, `width` times over.
fn mutual_wide(width: usize) -> Value {
    let a = json!({"$ref":"#/$defs/a"});
    let b = json!({"$ref":"#/$defs/b"});
    json!({"$defs":{
        "a":{"anyOf":vec![&b;width],"oneOf":[a,b],"not":b,"if":a,"then":b,"else":a,
             "properties":{"x":a},"additionalProperties":b,"allOf":[b,a]},
        "b":{"allOf":vec![&a;width],"anyOf":[b,a],"properties":{"x":b},
             "dependentSchemas":{"x":a},"patternProperties":{"^x":a}}},
        "$ref":"#/$defs/a"})
}

/// The direct partial path, which admission does not guard: a same-location cycle has no
/// defined verdict, so the check is Unknown and nothing is prepared or handed to the
/// validator, at every width, with or without an untouched sibling, with a pending or an
/// optional input, and beside an unrelated default. Main decided the hole-only value at
/// width 2, and gave the untouched sibling `y` to the validator: 1.8 s at width 8 and more
/// than 60 s at 64. The same check on a legal child recursion still decides its failure.
#[test]
fn mutual_wide_cycles_are_unknown_on_the_direct_partial_path() {
    let env = Environment {
        scopes: BTreeMap::new(),
    };
    let hole = |presence| {
        Holes(BTreeMap::from([(
            "/x".into(),
            Hole {
                input: "late".into(),
                presence,
                domain: Domain::Any,
            },
        )]))
    };
    for width in [2, 4, 8, 16, 32, 64] {
        let mut defaulted = mutual_wide(width);
        defaulted["properties"] = json!({"z":{"default":1}});
        for schema in [mutual_wide(width), defaulted] {
            for value in [json!({"x":null}), json!({"x":null,"y":{"x":null}})] {
                for (presence, named) in [(Presence::Always, "always"), (Presence::Maybe, "maybe")]
                {
                    let holes = hole(presence);
                    let what = format!("width {width}, {value}, {named}");
                    let (prepared, decision) = count_preparations(|| {
                        env.decision("core", &schema, "", &value, CORE, &holes)
                            .unwrap()
                    });
                    assert_eq!(decision, partial::Decision::Unknown, "{what}");
                    assert_eq!(prepared, 0, "{what}: nothing is handed to the validator");
                    let (prepared, failure) = count_preparations(|| {
                        env.decided_failure("core", &schema, "", &value, CORE, &holes)
                            .unwrap()
                    });
                    assert!(failure.is_none(), "{what}");
                    assert_eq!(prepared, 0, "{what}");
                }
                // Without a hole the direct path refuses the cycle, naming its rule.
                for error in [
                    env.decided_failure("core", &schema, "", &value, CORE, &Holes::default())
                        .err(),
                    env.valid("core", &schema, &value, CORE).err(),
                ] {
                    assert!(
                        error.is_some_and(|e| e.contains("SUB-005")),
                        "width {width}, {value}"
                    );
                }
            }
        }
    }
    // A child recursion is legal: the untouched sibling's failure is decided.
    let legal = json!({"type":"object","properties":{"x":{"$ref":"#"},
        "y":{"properties":{"x":{"type":"string"}}}}});
    for presence in [Presence::Always, Presence::Maybe] {
        let failure = env
            .decided_failure(
                "core",
                &legal,
                "",
                &json!({"x":null,"y":{"x":null}}),
                CORE,
                &hole(presence),
            )
            .unwrap()
            .unwrap();
        assert_eq!(failure.instance_pointer, "/y/x");
        assert_eq!(failure.keyword, "/properties/y/properties/x/type");
    }
}

#[test]
fn shared_alternatives_keep_the_first_error_and_ignore_discarded_branches() {
    let env = Environment {
        scopes: BTreeMap::new(),
    };
    let holes = Holes(BTreeMap::from([(
        "/x".into(),
        Hole {
            input: "late".into(),
            presence: Presence::Always,
            domain: Domain::Any,
        },
    )]));
    let value = json!({"x":null,"y":1});
    for (key, bottom) in [
        ("anyOf", json!(false)),
        ("anyOf", json!({"type":"string"})),
        ("oneOf", json!(false)),
        ("allOf", json!(false)),
    ] {
        let mut s = json!({"properties":{"y":{"$ref":"#/$defs/d32"}},"$defs":{"d0":bottom}});
        for i in 1..=32 {
            let branch = json!({"$ref":format!("#/$defs/d{}",i-1)});
            s["$defs"][format!("d{i}")] = json!({(key):[branch,branch]});
        }
        let expected = if key == "allOf" {
            "/$defs/d0".into()
        } else {
            format!("/$defs/d32/{key}")
        };
        for pending in [&Holes::default(), &holes] {
            let f = env
                .decided_failure("core", &s, "", &value, CORE, pending)
                .unwrap()
                .unwrap();
            assert_eq!(f.instance_pointer, "/y");
            assert_eq!(f.keyword, expected);
        }
        s["$defs"]["d0"] = json!(true);
        assert_eq!(env.valid("core", &s, &value, CORE).unwrap(), key != "oneOf");
    }
}

#[test]
fn provider_errors_keep_the_authored_order_and_local_targets() {
    let env = Environment {
        scopes: BTreeMap::new(),
    };
    let row = json!({"properties":{"name":{"type":"string"},"count":{"minimum":0}},
                   "additionalProperties":false,"required":["name"]});
    let schema = json!({"$defs":{"row":row},"$ref":"#/$defs/row"});
    let value = json!({"count":-1,"extra":false,"another":true});
    let prepared = env.adapted("core", &schema, &value, CORE).unwrap();
    let validator = prepared.validator(&schema, "").unwrap();
    let errors = validator
        .iter_errors(&value)
        .unwrap()
        .map(|e| {
            (
                e.instance_path().to_string(),
                e.schema_path().to_string(),
                e.to_string(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        errors,
        [
            (
                "/count".into(),
                "/$defs/row/properties/count/minimum".into(),
                "-1 is less than the minimum of 0".into()
            ),
            (
                "".into(),
                "/$defs/row/additionalProperties".into(),
                "Additional properties are not allowed ('another', 'extra' were unexpected)".into()
            ),
            (
                "".into(),
                "/$defs/row/required".into(),
                "\"name\" is a required property".into()
            ),
        ]
    );
    let grouped = env
        .failure_at("core", &schema, "", &json!({"name":"ok","x":1,"y":2}), CORE)
        .unwrap()
        .unwrap();
    assert!(grouped.to_string().contains("'x', 'y' were unexpected"));
    let bare = env
        .failure_at(
            "core",
            &json!({"additionalProperties":false}),
            "",
            &json!({"a":1,"b":2}),
            CORE,
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        bare.to_string(),
        "False schema does not allow 1; failing schema keyword /additionalProperties"
    );
    let schema = json!({"properties":{"label":{"$ref":"#/anyOf/0/properties/label"}},
        "anyOf":[{"properties":{"label":{"pattern":"^a"}}},true]});
    let f = env
        .failure_at("core", &schema, "", &json!({"label":"b"}), CORE)
        .unwrap()
        .unwrap();
    assert_eq!(f.keyword, "/anyOf/0/properties/label/pattern");
    let row = json!({"patternProperties":{"^a/~":{"type":"integer"}}});
    let schema = json!({"$defs":{"row":row}});
    let f = env
        .decided_failure(
            "core",
            &schema,
            "/$defs/row",
            &json!({"a/~":false,"x":null}),
            CORE,
            &Holes(BTreeMap::from([(
                "/x".into(),
                Hole {
                    input: "x".into(),
                    presence: Presence::Maybe,
                    domain: Domain::Any,
                },
            )])),
        )
        .unwrap()
        .unwrap();
    assert_eq!(f.instance_pointer, "/a~1~0");
}

#[test]
fn default_validation_shares_one_registry_across_inputs() {
    let env = Environment {
        scopes: BTreeMap::from([(
            "core".into(),
            Scope {
                address: CORE.into(),
                version: None,
                manifest: BTreeMap::new(),
                exports: None,
                contracts: BTreeMap::from([(
                    "qualified-reference.v1".into(),
                    json!({"kind":"Schema","spec":false}),
                )]),
            },
        )]),
    };
    let mut document = json!({"kind":"Conduit","spec":{"inputs":{}}});
    for (name, ty) in [("left", "integer"), ("right", "boolean")] {
        let mut schema = json!({"properties":{},"$defs":{"value":{"type":ty}}});
        for i in 0..500 {
            schema["properties"][format!("k{i:03}")] = json!({"$ref":"#/$defs/value","default":if name=="left" {json!(i)} else {json!(true)}});
        }
        schema["properties"]["k499"]["default"] = json!("invalid");
        document["spec"]["inputs"][name] = json!({"schema":schema});
    }
    let (diagnostics, work) =
        crate::work::counted(|| env.check_document("core", &document, CORE).unwrap());
    assert_eq!(work.preparations, 1);
    assert_eq!(diagnostics.len(), 2);
    for (i, name) in ["left", "right"].into_iter().enumerate() {
        assert_eq!(diagnostics[i]["ruleId"], "SCH-019");
        assert_eq!(
            diagnostics[i]["locations"][0]["logicalLocations"][0]["fullyQualifiedName"],
            format!("/spec/inputs/{name}/schema/properties/k499/default")
        );
    }
}

#[test]
fn fill_reuses_only_unchanged_subtrees() {
    let env = Environment {
        scopes: BTreeMap::new(),
    };
    let mut value = json!({});
    let mut schema =
        json!({"$defs":{"n0":{"properties":{"v":{"default":3}}}},"$ref":"#/$defs/n32"});
    for i in 1..=32 {
        let child = json!({"$ref":format!("#/$defs/n{}",i-1)});
        schema["$defs"][format!("n{i}")] =
            json!({"properties":{"a":child},"patternProperties":{"^a$":child}});
        value = json!({"a":value});
    }
    let result = env.fill("core", &schema, &value, false, CORE).unwrap();
    assert_eq!(
        result.pointer(&format!("{}/v", "/a".repeat(32))).unwrap(),
        3
    );
    let s = json!({"$defs":{"shared":{"properties":{"x":{"properties":{"v":{"default":1}}}}}},
        "properties":{"a":{"$ref":"#/$defs/shared"}},
        "patternProperties":{"^a":{"properties":{"x":{"default":{}}}},"a$":{"$ref":"#/$defs/shared"}}});
    assert_eq!(
        env.fill("core", &s, &json!({"a":{}}), false, CORE).unwrap(),
        json!({"a":{"x":{"v":1}}})
    );
}

/// A literal beside a pending input is decided by the same linear matcher, as a `pattern` and
/// as a `patternProperties` name. The crate reads no clock: the conformance crate times these
/// shapes through registration and installation, with and without a pending input.
#[test]
fn a_decided_pattern_failure_beside_a_pending_input() {
    let env = Environment {
        scopes: BTreeMap::new(),
    };
    let holes = Holes(BTreeMap::from([(
        "/late".into(),
        Hole {
            input: "late".into(),
            presence: Presence::Always,
            domain: Domain::Any,
        },
    )]));
    let nested = format!("{}!", "a".repeat(28));
    for (schema, value, failure) in [
        (
            json!({"properties":{"x":{"pattern":"^(a+)+$"}}}),
            json!({"x": nested, "late": null}),
            Some("/x"),
        ),
        (
            json!({"properties":{"x":{"pattern":"a*a*b"}}}),
            json!({"x": "a".repeat(100_000), "late": null}),
            Some("/x"),
        ),
        (
            json!({"patternProperties":{"^(a+)+$":false}}),
            json!({(nested.clone()): 1, "late": null}),
            None,
        ),
    ] {
        let found = env
            .decided_failure("core", &schema, "", &value, CORE, &holes)
            .unwrap();
        assert_eq!(
            found.map(|f| f.instance_pointer),
            failure.map(str::to_owned),
            "{schema}"
        );
    }
}

#[test]
fn recursive_defaults_stop_at_the_authored_site() {
    let env = Environment {
        scopes: BTreeMap::from([(
            "core".into(),
            Scope {
                address: CORE.into(),
                version: None,
                manifest: BTreeMap::new(),
                exports: None,
                contracts: BTreeMap::from([(
                    "qualified-reference.v1".into(),
                    json!({"kind":"Schema","spec":false}),
                )]),
            },
        )]),
    };
    let document = json!({"kind":"Conduit","spec":{"inputs":{"ops":{
        "schema":{"type":"object","properties":{"c":{"$ref":"#","default":{}}}},
        "default":{}
    }}}});
    let diagnostics = env.check_document("core", &document, CORE).unwrap();
    assert_eq!(diagnostics.len(), 2, "{diagnostics:?}");
    for (d, site) in diagnostics
        .iter()
        .zip(["/schema/properties/c/default", "/default"])
    {
        assert_eq!(d["ruleId"], "SUB-011", "{d}");
        assert_eq!(
            d["locations"][0]["logicalLocations"][0]["fullyQualifiedName"],
            format!("/spec/inputs/ops{site}")
        );
    }
}
