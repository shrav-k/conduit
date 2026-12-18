//! Diagnostic parity with the previously pinned validator (jsonschema 0.61.0): the first
//! failure, the first failure beside a pending input, and every error in order, for one
//! fixture of each keyword and of each message or order the provider changed since. The
//! expected lines are main's output before the upgrade, byte for byte.
use super::*;
use crate::grants::CORE;

fn fixtures() -> Vec<(&'static str, Value, Value)> {
    let row = json!({"type":"object","properties":{"name":{"type":"string"},
        "count":{"type":"integer","minimum":0}},"required":["name"],"additionalProperties":false});
    vec![
        ("F1 minimum and required", row.clone(), json!({"count":-1})),
        (
            "F2 minimum, extra and required",
            row.clone(),
            json!({"count":-1,"extra":1,"another":2}),
        ),
        (
            "F3 required through a reference",
            json!({"$defs":{"row":row.clone()},"$ref":"#/$defs/row"}),
            json!({"count":-1}),
        ),
        (
            "F4 extras and required",
            row.clone(),
            json!({"extra":false,"another":true}),
        ),
        ("F5 two types", json!({"type":["string","null"]}), json!(1)),
        (
            "F6 oneOf two valid",
            json!({"oneOf":[{"type":"integer"},{"minimum":0}]}),
            json!(1),
        ),
        (
            "F7 oneOf none valid",
            json!({"oneOf":[{"type":"string"},{"type":"boolean"}]}),
            json!(1),
        ),
        (
            "F8 anyOf none valid",
            json!({"anyOf":[{"type":"string"},{"type":"boolean"}]}),
            json!(1),
        ),
        (
            "F9 minContains",
            json!({"contains":{"type":"integer"},"minContains":2}),
            json!([1, "a"]),
        ),
        (
            "F9b maxContains",
            json!({"contains":{"type":"integer"},"maxContains":1}),
            json!([1, 2]),
        ),
        (
            "F10 propertyNames pattern",
            json!({"propertyNames":{"pattern":"^a"}}),
            json!({"b":1,"c":2}),
        ),
        (
            "F10b propertyNames false",
            json!({"propertyNames":false}),
            json!({"b":1}),
        ),
        (
            "F10c propertyNames maxLength",
            json!({"propertyNames":{"maxLength":1}}),
            json!({"bb":1}),
        ),
        (
            "F11 bare additionalProperties false",
            json!({"additionalProperties":false}),
            json!({"a":1,"b":2}),
        ),
        ("F12 empty enum", json!({"enum":[]}), json!(1)),
        ("F13 not", json!({"not":{"type":"integer"}}), json!(1)),
        (
            "F13b not through a reference",
            json!({"$defs":{"i":{"type":"integer"}},"not":{"$ref":"#/$defs/i"}}),
            json!(1),
        ),
        ("F14 const", json!({"const":"a"}), json!("b")),
        (
            "F15 date-time",
            json!({"format":"date-time"}),
            json!("yesterday"),
        ),
        ("F15b uuid", json!({"format":"uuid"}), json!("x")),
        (
            "F15c duration",
            json!({"format":"duration"}),
            json!("1 day"),
        ),
        ("F16 pattern", json!({"pattern":"^a+$"}), json!("b")),
        (
            "F17 uniqueItems",
            json!({"uniqueItems":true}),
            json!([1, 1.0]),
        ),
        (
            "F18 dependentRequired",
            json!({"dependentRequired":{"a":["b"]}}),
            json!({"a":1}),
        ),
        (
            "F19 required beside allOf properties",
            json!({"allOf":[{"properties":{"n":{"type":"integer"}}}],"required":["m"]}),
            json!({"n":"x"}),
        ),
        (
            "F19b required in allOf beside properties",
            json!({"properties":{"n":{"type":"integer"}},"allOf":[{"required":["m"]}]}),
            json!({"n":"x"}),
        ),
        (
            "F20 if then",
            json!({"if":{"type":"integer"},"then":{"minimum":5},"else":{"type":"string"}}),
            json!(1),
        ),
        (
            "F20b if else",
            json!({"if":{"type":"integer"},"then":{"minimum":5},"else":{"type":"string"}}),
            json!(true),
        ),
        (
            "F21 reference to an alternative",
            json!({"properties":{"label":{"$ref":"#/anyOf/0/properties/label"}},"anyOf":[{"properties":{"label":{"pattern":"^a"}}},true]}),
            json!({"label":"b"}),
        ),
        (
            "F22 patternProperties",
            json!({"patternProperties":{"^a":{"type":"integer"},"b$":{"type":"string"}}}),
            json!({"ab":"x"}),
        ),
        (
            "F22b patternProperties escaped",
            json!({"patternProperties":{"^a/~":{"type":"integer"}}}),
            json!({"a/~":false}),
        ),
        (
            "F23 items false",
            json!({"prefixItems":[{"type":"integer"}],"items":false}),
            json!([1, 2]),
        ),
        (
            "F23b items",
            json!({"items":{"type":"integer"}}),
            json!([1, "a", 2]),
        ),
        (
            "F24 nested two faults",
            json!({"type":"object","properties":{"a":row.clone()},"required":["b"]}),
            json!({"a":{"count":-1}}),
        ),
        ("F25 minLength", json!({"minLength":3}), json!("ab")),
        ("F26 multipleOf", json!({"multipleOf":0.5}), json!(0.3)),
        (
            "F27 maxProperties",
            json!({"maxProperties":1}),
            json!({"a":1,"b":2}),
        ),
        (
            "F28 dependentSchemas",
            json!({"dependentSchemas":{"a":{"required":["b"]}}}),
            json!({"a":1}),
        ),
        (
            "F29 contains none",
            json!({"contains":{"const":2}}),
            json!([1]),
        ),
        (
            "F30 exclusiveMaximum",
            json!({"exclusiveMaximum":1}),
            json!(1),
        ),
        ("F31 false schema", json!(false), json!(1)),
        ("F32 type integer", json!({"type":"integer"}), json!(1.5)),
        (
            "F33 anyOf shared",
            json!({"$defs":{"s":{"type":"string"}},"anyOf":[{"$ref":"#/$defs/s"},{"$ref":"#/$defs/s"}]}),
            json!(1),
        ),
        (
            "F34 oneOf objects",
            json!({"oneOf":[{"properties":{"a":{"type":"string"}},"required":["a"]},{"properties":{"b":{"type":"string"}},"required":["b"]}]}),
            json!({"a":1}),
        ),
        (
            "F35 additionalProperties schema",
            json!({"properties":{"a":true},"additionalProperties":{"type":"string"}}),
            json!({"a":1,"b":2}),
        ),
        ("F36 maxItems", json!({"maxItems":1}), json!([1, 2])),
        (
            "F37 nested minLength",
            json!({"properties":{"k":{"properties":{"v":{"type":"string","minLength":4}}}}}),
            json!({"k":{"v":"abc"}}),
        ),
        ("F38 enum", json!({"enum":["a","b"]}), json!("c")),
        (
            "F39 not allOf",
            json!({"not":{"allOf":[{"type":"integer"},{"minimum":0}]}}),
            json!(1),
        ),
        (
            "F40 ref sibling",
            json!({"$defs":{"p":{"minimum":5}},"$ref":"#/$defs/p","type":"integer"}),
            json!(1.5),
        ),
    ]
}

/// `schema` under the property `v` of an object, its local references moved with it.
fn nest(schema: &Value) -> Value {
    fn moved(v: &mut Value) {
        match v {
            Value::Object(m) => {
                if let Some(Value::String(r)) = m.get_mut("$ref") {
                    if r == "#" {
                        *r = "#/properties/v".into();
                    } else if let Some(rest) = r.strip_prefix("#/") {
                        *r = format!("#/properties/v/{rest}");
                    }
                }
                m.values_mut().for_each(moved);
            }
            Value::Array(a) => a.iter_mut().for_each(moved),
            _ => {}
        }
    }
    let mut inner = schema.clone();
    moved(&mut inner);
    json!({"type":"object","properties":{"v":inner}})
}

fn clean(s: &str) -> String {
    s.replace(['\t', '\n'], " ")
}

#[test]
fn diagnostics_match_the_previous_validator_byte_for_byte() {
    let env = Environment {
        scopes: BTreeMap::new(),
    };
    let pending = Holes(BTreeMap::from([(
        "/zz".into(),
        Hole {
            input: "late".into(),
            presence: Presence::Always,
            domain: Domain::Any,
        },
    )]));
    let shown = |found: Result<Option<SchemaFailure>>, none: &str| match found {
        Ok(Some(f)) => format!(
            "{}\t{}\t{}",
            f.instance_pointer,
            f.keyword,
            clean(&f.to_string())
        ),
        Ok(None) => none.into(),
        Err(e) => format!("error\t{}", clean(&e)),
    };
    let mut lines = vec![];
    for (name, schema, value) in fixtures() {
        let first = shown(env.failure_at("core", &schema, "", &value, CORE), "valid");
        lines.push(format!("first\t{name}\t{first}"));
        let beside = json!({"zz":null,"v":value});
        let partial = env.decided_failure("core", &nest(&schema), "", &beside, CORE, &pending);
        lines.push(format!("partial\t{name}\t{}", shown(partial, "none")));
        let validator = standalone_validator(&schema, &value).unwrap();
        for e in validator.iter_errors(&value).unwrap() {
            lines.push(format!(
                "all\t{name}\t{}\t{}\t{}",
                e.instance_path().as_str(),
                e.schema_path().as_str(),
                clean(&e.to_string())
            ));
        }
    }
    let expected: Vec<&str> = include_str!("../tests/fixtures/schema-diagnostics.tsv")
        .lines()
        .map(|l| l.strip_suffix("\t$").unwrap_or(l))
        .collect();
    assert_eq!(lines.len(), expected.len());
    for (line, want) in lines.iter().zip(expected) {
        assert_eq!(line, want);
    }
}

/// A seeded generator of closed and open objects, nested and shared through references, with
/// lone and several `required` names, `dependentRequired`, `minProperties`, pattern properties
/// and `allOf`, and of values with missing, unexpected and failing members at every depth.
struct Shapes(u64);

impl Shapes {
    fn pick(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
    fn names(&mut self, from: &[&str]) -> Vec<String> {
        from.iter()
            .filter(|_| self.pick(2) == 0)
            .map(|n| (*n).to_owned())
            .collect()
    }
    fn schema(&mut self, depth: usize) -> Value {
        let mut schema = Map::new();
        if self.pick(4) > 0 {
            schema.insert("type".into(), json!("object"));
        }
        let mut properties = Map::new();
        for name in self.names(&["a", "b", "c", "d"]) {
            let leaf = match self.pick(if depth == 0 { 4 } else { 7 }) {
                0 => json!({"type":"integer"}),
                1 => json!({"type":"string","minLength":2}),
                2 => json!({"const":1}),
                3 => json!({"$ref":"#/$defs/shared"}),
                _ => self.schema(depth - 1),
            };
            properties.insert(name, leaf);
        }
        if !properties.is_empty() || self.pick(3) == 0 {
            schema.insert("properties".into(), Value::Object(properties));
        }
        match self.pick(5) {
            0 | 1 => {
                let one = ["a", "b", "e"][self.pick(3)];
                schema.insert("required".into(), json!([one]));
            }
            2 => {
                schema.insert("required".into(), json!(self.names(&["a", "b", "c", "e"])));
            }
            _ => {}
        }
        match self.pick(5) {
            0 => {}
            1 => {
                schema.insert("additionalProperties".into(), json!({"type":"integer"}));
            }
            _ => {
                schema.insert("additionalProperties".into(), json!(false));
            }
        }
        if self.pick(6) == 0 {
            schema.insert("dependentRequired".into(), json!({"a":["b"]}));
        }
        if self.pick(8) == 0 {
            schema.insert("minProperties".into(), json!(2));
        }
        if self.pick(6) == 0 {
            schema.insert("patternProperties".into(), json!({"^z":{"type":"integer"}}));
        }
        if self.pick(5) == 0 {
            schema.insert(
                "allOf".into(),
                json!([{"$ref":"#/$defs/shared"},{"properties":{"a":{"maximum":5}}}]),
            );
        }
        Value::Object(schema)
    }
    fn value(&mut self, depth: usize) -> Value {
        let mut value = Map::new();
        for name in self.names(&["a", "b", "c", "d", "e", "z", "zz"]) {
            let member = match self.pick(if depth == 0 { 5 } else { 7 }) {
                0 => json!(1),
                1 => json!(9),
                2 => json!("s"),
                3 => json!("long"),
                4 => json!(null),
                _ => self.value(depth - 1),
            };
            value.insert(name, member);
        }
        Value::Object(value)
    }
}

/// The levels of a shared `allOf` under `y`, each applying the level below twice, down to an
/// object that the value's member `y` fails.
fn shared_all_of(levels: usize, bottom: Value) -> Value {
    let mut schema = json!({"type":"object","$defs":{"a0":bottom},
        "properties":{"y":{"$ref":format!("#/$defs/a{levels}")}}});
    for i in 1..=levels {
        let edge = json!({"$ref":format!("#/$defs/a{}",i-1)});
        schema["$defs"][format!("a{i}")] = json!({"allOf":[edge,edge]});
    }
    schema
}

/// `first` checks again only the object whose report the previous pin ordered differently, and
/// only that object's own properties, so it never asks the provider for its whole stream. On
/// every generated schema and value, prepared and standalone, it reports the first error of the
/// whole ordered stream: the same location, keyword and message.
#[test]
fn the_first_error_is_the_first_of_the_ordered_stream_without_the_stream() {
    let env = Environment {
        scopes: BTreeMap::new(),
    };
    let shown = |pointer: String, e: &diagnostics::Error<'_>| {
        format!("{pointer}\t{}\t{}", e.schema_path(), clean(&e.to_string()))
    };
    let compare = |what: &str, validator: &Compiled, value: &Value| -> bool {
        let first = validator.first(value).unwrap();
        let stream = validator.iter_errors(value).unwrap().next();
        match (&first, &stream) {
            (None, None) => false,
            (Some(f), Some(s)) => {
                assert_eq!(
                    shown(f.instance_pointer(), f),
                    shown(s.instance_path().as_str().to_owned(), s),
                    "{what}"
                );
                true
            }
            _ => panic!(
                "{what}: first {} and the stream {}",
                first.is_some(),
                stream.is_some()
            ),
        }
    };
    let mut shapes = Shapes(0x5eed_14f1_2026_1217);
    let runs = if cfg!(debug_assertions) { 400 } else { 3_000 };
    let mut failing = 0;
    for run in 0..runs {
        let mut schema = shapes.schema(3);
        // The shared schema applies itself only below a property: never a cycle (SUB-005).
        let mut shared = shapes.schema(1);
        shared.as_object_mut().unwrap().remove("allOf");
        schema["$defs"] = json!({"shared":shared});
        let value = shapes.value(3);
        let what = format!("run {run}: {schema} against {value}");
        let prepared = env
            .prepare("core", &schema, CORE, &[("", &value)])
            .unwrap()
            .validator(&schema, "")
            .unwrap();
        failing += usize::from(compare(&what, &prepared, &value));
        let standalone = standalone_validator(&schema, &value).unwrap();
        compare(&what, &standalone, &value);
    }
    // Most values fail, so the moved errors are well exercised.
    assert!(failing > runs / 2, "{failing} of {runs} failed");
    // Shared levels, small enough for the whole stream.
    for bottom in [
        json!({"additionalProperties":false}),
        json!({"properties":{"a":true},"additionalProperties":false}),
        json!({"properties":{"a":true},"required":["a"],"additionalProperties":false}),
        json!({"properties":{"a":{"properties":{"b":{"type":"integer"}},
            "required":["b"],"additionalProperties":false}},"required":["c"],
            "additionalProperties":false}),
    ] {
        for y in [
            json!({"z":1}),
            json!({}),
            json!({"a":{"b":"s","x":1}}),
            json!({"a":{}}),
        ] {
            for levels in 1..=6 {
                let schema = shared_all_of(levels, bottom.clone());
                let value = json!({"y":y});
                let what = format!("{levels} levels to {bottom} against {value}");
                let prepared = env
                    .prepare("core", &schema, CORE, &[("", &value)])
                    .unwrap()
                    .validator(&schema, "")
                    .unwrap();
                compare(&what, &prepared, &value);
            }
        }
    }
}

/// A wider generator than `Shapes`: arrays, property names that need escaping, and the object
/// keywords that the provider checks between `required` and an object's members, or after them.
struct Wide(u64);

impl Wide {
    fn pick(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
    const NAMES: [&'static str; 6] = ["a", "b/c", "~t", "% x", "zz", "é"];
    fn names(&mut self) -> Vec<String> {
        Self::NAMES
            .iter()
            .filter(|_| self.pick(2) == 0)
            .map(|n| (*n).to_owned())
            .collect()
    }
    fn schema(&mut self, depth: usize) -> Value {
        let mut schema = Map::new();
        if self.pick(3) > 0 {
            schema.insert("type".into(), json!("object"));
        }
        let mut properties = Map::new();
        for name in self.names() {
            let leaf = match self.pick(if depth == 0 { 5 } else { 8 }) {
                0 => json!({"type":"integer"}),
                1 => json!({"type":"string","minLength":2}),
                2 => json!({"const":1}),
                3 => json!({"$ref":"#/$defs/shared"}),
                4 => json!({"type":"array","items":{"type":"integer"}}),
                5 => json!({"type":"array","items":self.schema(depth - 1)}),
                _ => self.schema(depth - 1),
            };
            properties.insert(name, leaf);
        }
        if !properties.is_empty() || self.pick(3) == 0 {
            schema.insert("properties".into(), Value::Object(properties));
        }
        match self.pick(4) {
            0 | 1 => {
                let one = Self::NAMES[self.pick(Self::NAMES.len())];
                schema.insert("required".into(), json!([one]));
            }
            2 => {
                schema.insert("required".into(), json!(self.names()));
            }
            _ => {}
        }
        if self.pick(4) > 0 {
            schema.insert("additionalProperties".into(), json!(false));
        }
        let extras = [
            ("dependentRequired", json!({"a":["zz"]})),
            ("minProperties", json!(3)),
            ("maxProperties", json!(1)),
            ("propertyNames", json!({"maxLength":2})),
            ("dependentSchemas", json!({"a":{"required":["~t"]}})),
            ("not", json!({"required":["é"]})),
            ("if", json!({"required":["zz"]})),
            (
                "patternProperties",
                json!({"^z":{"type":"integer"},"^%":{"type":"string"}}),
            ),
            (
                "allOf",
                json!([{"$ref":"#/$defs/shared"},{"properties":{"a":{"maximum":5}}}]),
            ),
            (
                "anyOf",
                json!([{"required":["a"]},{"$ref":"#/$defs/shared"}]),
            ),
            ("unevaluatedProperties", json!({"type":"integer"})),
        ];
        for (key, value) in extras {
            if self.pick(7) == 0 {
                schema.insert(key.into(), value);
                if key == "if" {
                    schema.insert("then".into(), json!({"required":["b/c"]}));
                }
            }
        }
        Value::Object(schema)
    }
    fn value(&mut self, depth: usize) -> Value {
        let mut value = Map::new();
        for name in self.names() {
            let member = match self.pick(if depth == 0 { 6 } else { 9 }) {
                0 => json!(1),
                1 => json!(9),
                2 => json!("s"),
                3 => json!("long"),
                4 => json!(null),
                5 => json!([1, "s"]),
                6 => json!([self.value(depth - 1)]),
                _ => self.value(depth - 1),
            };
            value.insert(name, member);
        }
        Value::Object(value)
    }
}

/// The re-check's wider differential, kept: on 15,000 generated schemas and values, prepared and
/// standalone, `first` reports the first error of the whole ordered stream, with no internal
/// error.
#[test]
fn the_first_error_is_the_first_of_the_ordered_stream_on_a_wider_generator() {
    let env = Environment {
        scopes: BTreeMap::new(),
    };
    let shown = |pointer: String, e: &diagnostics::Error<'_>| {
        format!("{pointer}\t{}\t{}", e.schema_path(), clean(&e.to_string()))
    };
    let compare = |what: &str, validator: &Compiled, value: &Value| -> bool {
        let first = validator.first(value).unwrap();
        let stream = validator.iter_errors(value).unwrap().next();
        match (&first, &stream) {
            (None, None) => false,
            (Some(f), Some(s)) => {
                assert_eq!(
                    shown(f.instance_pointer(), f),
                    shown(s.instance_path().as_str().to_owned(), s),
                    "{what}"
                );
                true
            }
            _ => panic!("{what}: first and the stream disagree on failing"),
        }
    };
    let mut failing = 0;
    for seed in [
        1u64,
        0x9e37_79b9_7f4a_7c15,
        0xdead_beef_cafe_f00d,
        0x1234_5678_9abc_def1,
        42,
    ] {
        let mut shapes = Wide(seed);
        for run in 0..3_000 {
            let mut schema = shapes.schema(3);
            let mut shared = shapes.schema(1);
            for k in ["allOf", "anyOf"] {
                shared.as_object_mut().unwrap().remove(k);
            }
            schema["$defs"] = json!({"shared":shared});
            let value = shapes.value(3);
            let what = format!("seed {seed} run {run}: {schema} against {value}");
            let prepared = env.prepare("core", &schema, CORE, &[("", &value)]).unwrap();
            let validator = prepared.validator(&schema, "").unwrap();
            failing += usize::from(compare(&format!("prepared {what}"), &validator, &value));
            let standalone = standalone_validator(&schema, &value).unwrap();
            compare(&format!("standalone {what}"), &standalone, &value);
        }
    }
    assert!(failing > 10_000, "{failing} failing values");
}

/// `count` links of references that hold nothing else, under `y`, ending in `end`.
fn pure_chain(count: usize, end: Value) -> Value {
    let mut schema = json!({"type":"object","$defs":{"a0":end},
        "properties":{"y":{"$ref":format!("#/$defs/a{count}")}}});
    for i in 1..=count {
        schema["$defs"][format!("a{i}")] = json!({"$ref":format!("#/$defs/a{}", i - 1)});
    }
    schema
}

/// DL10's nesting limit, checked before the provider descends: every way of asking a validator
/// about a value is refused under SUB-011, naming the limit, past 2,048 positions one inside
/// another, and answered at the limit. A chain of references that hold nothing else is followed
/// to its end once, so 10,000 links count one position; a cycle of them keeps its references.
#[test]
fn schema_nesting_is_bounded_before_the_provider_descends() {
    let env = Environment {
        scopes: BTreeMap::new(),
    };
    // Links that each hold more than a reference, so none is skipped.
    let links = |count: usize| {
        let mut schema = json!({"type":"object","$defs":{"a0":{"type":"string"}},
            "properties":{"y":{"$ref":format!("#/$defs/a{count}")}}});
        for i in 1..=count {
            schema["$defs"][format!("a{i}")] =
                json!({"$ref":format!("#/$defs/a{}", i - 1),"type":["string","integer"]});
        }
        schema
    };
    // The integer passes every link but fails at the last type assertion.
    let value = json!({"y":5});
    // The links, `a0`, `y`, the whole schema and the reference that enters it count one
    // each.
    for (count, within) in [(2_044, true), (2_045, false)] {
        let schema = links(count);
        let ((standalone, validator), work) = crate::work::counted(|| {
            let standalone = standalone_validator(&schema, &value).unwrap();
            let prepared = env.prepare("core", &schema, CORE, &[("", &value)]).unwrap();
            (standalone, prepared.validator(&schema, "").unwrap())
        });
        assert_eq!(work.compiles, if within { 2 } else { 0 });
        for v in [&standalone, &validator] {
            if within {
                assert!(!v.is_valid(&value).unwrap());
                for error in [
                    v.first(&value).unwrap().unwrap(),
                    v.iter_errors(&value).unwrap().next().unwrap(),
                ] {
                    assert_eq!(error.schema_path(), "/$defs/a0/type");
                    assert_eq!(error.instance_pointer(), "/y");
                }
            }
            let answers = [
                v.is_valid(&value).map(|_| ()),
                v.first(&value).map(|_| ()),
                v.iter_errors(&value).map(|_| ()),
            ];
            for answer in answers {
                if within {
                    assert_eq!(answer, Ok(()), "{count} links");
                } else {
                    let refusal = answer.unwrap_err();
                    for words in ["SUB-011", "2048", "DL10"] {
                        assert!(refusal.contains(words), "{count} links: {refusal}");
                    }
                }
            }
        }
    }
    // 10,000 links that hold nothing else, valid and not.
    let schema = pure_chain(10_000, json!({"type":"string"}));
    for (value, valid) in [(json!({"y":"s"}), true), (json!({"y":5}), false)] {
        let standalone = standalone_validator(&schema, &value).unwrap();
        assert_eq!(standalone.is_valid(&value), Ok(valid));
        let prepared = env.prepare("core", &schema, CORE, &[("", &value)]).unwrap();
        let validator = prepared.validator(&schema, "").unwrap();
        assert_eq!(validator.is_valid(&value), Ok(valid));
        let first = validator.first(&value).unwrap();
        assert_eq!(first.is_none(), valid);
        if let Some(error) = first {
            // The keyword is where the chain ends, as before.
            assert_eq!(error.schema_path(), "/$defs/a0/type");
            assert_eq!(error.instance_pointer(), "/y");
        }
    }
    // A cycle of references that hold nothing else keeps them: SUB-005 refuses it.
    let cycle = json!({"$defs":{"a":{"$ref":"#/$defs/b"},"b":{"$ref":"#/$defs/a"}},
        "properties":{"y":{"$ref":"#/$defs/a"}}});
    let refusal = standalone_validator(&cycle, &json!({"y":1})).err().unwrap();
    assert!(refusal.starts_with("SUB-005"), "{refusal}");
}

/// At each level a conditional needs the next level's truth. Using the same
/// recursive schema keeps its compile count fixed. With distinct positions,
/// compilation and validation must both grow linearly. The document loader
/// separately caps authored values at 128, so exercise the compiled graph directly.
#[test]
fn depth_sweep_counts_work_at_ten_one_hundred_and_one_thousand_levels() {
    let env = Environment {
        scopes: BTreeMap::new(),
    };
    for recursive in [false, true] {
        let mut previous = None;
        for n in [10, 100, 1_000] {
            let mut schema = json!({"$defs":{},"$ref":"#/$defs/v0"});
            let mut value = json!({});
            for k in 0..n {
                let mut inner = Map::new();
                inner.insert("c".into(), value);
                value = Value::Object(inner);
                if !recursive || k == 0 {
                    let next = if recursive { 0 } else { k + 1 };
                    schema["$defs"][format!("v{k}")] = json!({"type":"object",
                        "properties":{"c":{"$ref":format!("#/$defs/v{next}")}},
                        "if":{"required":["c"]},"then":{"minProperties":1}});
                }
            }
            if !recursive {
                schema["$defs"][format!("v{n}")] = json!({"type":"object"});
            }
            let (result, work) = crate::work::counted(|| {
                let compiled = env
                    .expansion("core", &schema, &value, CORE, Some(Purpose::Resolve))
                    .unwrap();
                compiled.truth(&schema, &value).unwrap()
            });
            assert!(result);
            assert_eq!(work.compiles, if recursive { 3 } else { 3 * n + 1 });
            if let Some(last) = previous {
                for ((name, x), (_, y)) in crate::work::Work::named(&last)
                    .into_iter()
                    .zip(work.named())
                {
                    assert!(
                        y <= 12 * x.max(1),
                        "{n} levels: {name} grew from {x} to {y}"
                    );
                }
            }
            previous = Some(work);
        }
    }
}

#[test]
fn one_build_serves_only_reached_positions_and_settles_the_first_error() {
    let env = Environment {
        scopes: BTreeMap::new(),
    };
    let value = json!({"a":1,"z":false});
    let mut schema = json!({"type":"object","properties":{"z":{"type":"integer"}},
        "additionalProperties":false,"$defs":{}});
    for n in [0, 100] {
        for i in 0..n {
            schema["$defs"][format!("unused{i}")] =
                json!({"properties":{"a":true},"additionalProperties":false});
        }
        if n > 0 {
            schema["properties"]["absent"] = json!({"$ref":"#/$defs/links0"});
            for i in 0..n {
                schema["$defs"][format!("links{i}")] =
                    json!({"type":"integer","$ref":format!("#/$defs/links{}",i+1)});
            }
            schema["$defs"][format!("links{n}")] = json!(true);
        }
        let (failure, work) = crate::work::counted(|| {
            env.failure_at("core", &schema, "", &value, CORE)
                .unwrap()
                .unwrap()
        });
        assert_eq!(failure.instance_pointer, "/z");
        assert_eq!(work.compiles, 1);
        assert!(work.compiled < 30, "unreached positions compiled: {work:?}");
    }
}

#[test]
fn compiled_branch_truth_matches_the_provider() {
    let env = Environment {
        scopes: BTreeMap::new(),
    };
    let mut cases = fixtures();
    cases.push((
        "exactly one matching item",
        json!({"contains":{"type":"integer"},"minContains":1,"maxContains":1}),
        json!(["s", 1]),
    ));
    cases.push((
        "different names",
        json!({"propertyNames":{"pattern":"^a"}}),
        json!({"a":1,"b":2}),
    ));
    for (what, schema, value) in cases {
        let expanded = env
            .expansion("core", &schema, &value, CORE, Some(Purpose::Resolve))
            .unwrap();
        let expected = env.valid("core", &schema, &value, CORE).unwrap();
        assert_eq!(expanded.truth(&schema, &value).unwrap(), expected, "{what}");
    }
}

#[test]
fn a_shared_suffix_counts_at_its_deepest_use() {
    // The first arm enters at depth 3 and fits. The other encounters the
    // same suffix one level deeper after its height has been cached.
    let link = json!({"$ref":"#/$defs/a2044"});
    let mut schema = json!({"$defs":{"a0":{"type":"string"}},
        "allOf":[link,{"allOf":[link]}]});
    for i in 1..=2_044 {
        schema["$defs"][format!("a{i}")] =
            json!({"$ref":format!("#/$defs/a{}", i - 1),"type":"string"});
    }
    let value = json!("s");
    let (answer, work) = crate::work::counted(|| {
        standalone_validator(&schema, &value)
            .unwrap()
            .is_valid(&value)
    });
    assert!(answer.unwrap_err().starts_with("SUB-011"));
    assert_eq!(work.compiles, 0);
}

#[test]
fn defaults_at_one_position_keep_their_own_depth_verdict() {
    let env = Environment {
        scopes: BTreeMap::new(),
    };
    let mut schema = json!({"properties":{"c":{"$ref":"#/$defs/n2045"}},"$defs":{"n0":true}});
    for i in 1..=2_045 {
        schema["$defs"][format!("n{i}")] =
            json!({"$ref":format!("#/$defs/n{}",i-1),"type":"integer"});
    }
    let shallow = json!({});
    let deep = json!({"c":5});
    let checks = env
        .compile_defaults(
            CORE,
            &[
                ("core", &schema, "", &deep),
                ("core", &schema, "", &shallow),
            ],
            formats::Patterns::default(),
        )
        .unwrap();
    assert!(
        checks[0]
            .is_valid(&deep)
            .unwrap_err()
            .starts_with("SUB-011")
    );
    assert_eq!(checks[1].is_valid(&shallow), Ok(true));
}

#[test]
fn a_record_cannot_choose_a_branch_without_the_terminal_contract() {
    let env = Environment {
        scopes: BTreeMap::from([(
            "core".into(),
            Scope {
                address: CORE.into(),
                version: None,
                manifest: BTreeMap::new(),
                exports: None,
                contracts: BTreeMap::new(),
            },
        )]),
    };
    let terminal = json!({"$ref":format!("{CORE}#secret-reference.v1")});
    let value = json!({"x":"synthetic"});
    let direct = json!({"properties":{"x":terminal}});
    let found = env
        .references("core", &direct, &value, CORE, Purpose::Record, |_| false)
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].at, "/x");
    let conditional = json!({"properties":{"x":{"anyOf":[terminal,false]}}});
    let fault = env
        .references("core", &conditional, &value, CORE, Purpose::Record, |_| {
            false
        })
        .err()
        .unwrap();
    assert!(fault.starts_with("SCH-015"), "{fault}");
    assert!(
        env.valid("core", &direct, &value, CORE)
            .unwrap_err()
            .starts_with("SCH-015")
    );
}
