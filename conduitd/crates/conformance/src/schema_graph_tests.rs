use super::*;
use conduit_controller::{
    archives::{ArchiveInput, FetchCompletion},
    packages::{Project, bytes_digest},
    step,
    work::{Work, counted},
};

fn mutual_wide() -> Value {
    mutual_wide_of(64)
}

/// Two definitions that apply each other at one instance location through every combinator,
/// `width` times over: a same-location cycle (SUB-005).
fn mutual_wide_of(width: usize) -> Value {
    let wide_a: Vec<Value> = (0..width).map(|_| json!({"$ref":"#/$defs/b"})).collect();
    let wide_b: Vec<Value> = (0..width).map(|_| json!({"$ref":"#/$defs/a"})).collect();
    json!({"$defs":{
        "a":{"anyOf":wide_a,"oneOf":[{"$ref":"#/$defs/a"},{"$ref":"#/$defs/b"}],"not":{"$ref":"#/$defs/b"},
             "if":{"$ref":"#/$defs/a"},"then":{"$ref":"#/$defs/b"},"else":{"$ref":"#/$defs/a"},
             "properties":{"x":{"$ref":"#/$defs/a"}},"additionalProperties":{"$ref":"#/$defs/b"},
             "allOf":[{"$ref":"#/$defs/b"},{"$ref":"#/$defs/a"}]},
        "b":{"allOf":wide_b,"anyOf":[{"$ref":"#/$defs/b"},{"$ref":"#/$defs/a"}],
             "properties":{"x":{"$ref":"#/$defs/b"}},"dependentSchemas":{"x":{"$ref":"#/$defs/a"}},
             "patternProperties":{"^x":{"$ref":"#/$defs/a"}}}},
        "$ref":"#/$defs/a"})
}

fn project_input(context: &Context, builtin: Project, documents: Vec<Value>) -> Input {
    let case = read_value(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../conformance/language/contracts/offer-versions/case.yaml"),
    )
    .unwrap();
    let mut step = case["steps"][1]["input"].clone();
    step["request"]["operation"] = json!(format!("{}#register.v1", context.core_package));
    Input::RegisterProject {
        project: Project {
            manifest: None,
            documents,
            directory: None,
        },
        evidence: serde_json::from_value(step["evidence"].clone()).unwrap(),
        request: serde_json::from_value(step["request"].clone()).unwrap(),
        builtin,
        snapshots: vec![],
    }
}

/// An archive of one package that exports each of `documents`, as installation receives it.
fn archive_input(builtin: Project, documents: Vec<Value>) -> Input {
    let api = builtin.documents[0]["apiVersion"].clone();
    let address = "example.org/test/grants";
    let exports: Vec<Value> = documents
        .iter()
        .map(|d| d["metadata"]["name"].clone())
        .collect();
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::fast(),
    ));
    for (path, value) in [
        (
            "conduit.json",
            json!({"apiVersion":api,"address":address,"version":"1.0.0","exports":exports}),
        ),
        ("templates.json", json!(documents)),
    ] {
        let bytes = serde_json::to_vec(&value).unwrap();
        let mut header = tar::Header::new_ustar();
        header.set_mode(0o644);
        header.set_size(bytes.len() as u64);
        tar.append_data(&mut header, path, bytes.as_slice())
            .unwrap();
    }
    let bytes = tar.into_inner().unwrap().finish().unwrap();
    Input::InstallArchive {
        archive: ArchiveInput {
            name: "probe".into(),
            address: address.into(),
            version: "1.0.0".into(),
            digest: bytes_digest(&bytes),
            directory: Some("file:///installed/probe/".into()),
            completion: FetchCompletion::Complete { bytes },
        },
        builtin,
        snapshots: vec![],
    }
}

fn check(schema: Value, install: bool, accepted: bool) {
    let (mut state, context) = started();
    let builtin = context.builtin.clone().unwrap();
    let api = &builtin.documents[0]["apiVersion"];
    let mut documents = vec![
        json!({"apiVersion":api,"kind":"Conduit","metadata":{"name":"read"},
            "spec":{"protocol":"mcp","inputs":{"ops":{"schema":schema,"to":["/operations"]}}}}),
        json!({"apiVersion":api,"kind":"Interface","metadata":{"name":"observer-t"},
            "spec":{"type":format!("{}#interface.v1",context.core_package),
            "conduits":{"read":{"from":if install {"#read"} else {"read"},
                "target":{"kind":"Pool","name":"core"},"arguments":{"ops":{"x":"y"}}}},
            "inputs":{"late":{"schema":{},"to":["/conduits/read/arguments/ops/x"]}}}}),
    ];
    if accepted {
        // Keep the valid recursion independent of the invalid operation
        // used to prove that profile checks precede grant resolution.
        documents.pop();
    }
    let input = if install {
        state = State::default();
        archive_input(builtin, documents)
    } else {
        project_input(&context, builtin, documents)
    };
    let objects = state.objects.clone();
    let result = step(&state, input, &context).unwrap();
    if accepted {
        assert_eq!(result.reply["accepted"], true, "{}", result.reply);
        return;
    }
    let d = &result.reply["diagnostics"][0];
    assert_eq!(result.reply["accepted"], false, "{}", result.reply);
    assert_eq!(d["ruleId"], "SUB-005", "{d}");
    assert!(
        d["message"]["text"].as_str().unwrap().contains("cycle"),
        "{d}"
    );
    assert!(
        d["locations"][0]["logicalLocations"][0]["fullyQualifiedName"]
            .as_str()
            .unwrap()
            .ends_with("/$ref"),
        "{d}"
    );
    assert_eq!(objects, result.state.objects);
    assert!(result.state.installed_packages.is_empty() && result.external_intents.is_empty());
}

#[test]
fn mutual_project_and_install() {
    for install in [false, true] {
        check(mutual_wide(), install, false);
        check(
            json!({"type":"object","properties":{"child":{"$ref":"#"}}}),
            install,
            true,
        );
    }
}

#[test]
fn named_schema_cycle_and_reference_back_through_a_child() {
    let (_, context) = started();
    let mut env = context.core_environment.clone();
    let core = &context.core_package;
    let other = json!({"kind":"Schema","spec":{"not":{"$ref":"#a.v1"}}});
    let mut first = json!({"kind":"Schema","spec":{"allOf":[{"$ref":"#b.v1"}]}});
    let insert = |env: &mut conduit_controller::schemas::Environment, doc: Value| {
        env.scopes
            .get_mut("core")
            .unwrap()
            .contracts
            .insert("a.v1".into(), doc);
    };
    env.scopes
        .get_mut("core")
        .unwrap()
        .contracts
        .insert("b.v1".into(), other);
    insert(&mut env, first.clone());
    let bad = env.check_document("core", &first, core).unwrap();
    assert_eq!(bad[0]["ruleId"], "SUB-005", "{bad:?}");
    assert!(
        env.check_profile("core", &first["spec"], core)
            .unwrap_err()
            .contains("cycle")
    );
    first["spec"] = json!({"properties":{"child":{"$ref":"#b.v1"}}});
    insert(&mut env, first.clone());
    assert!(env.check_document("core", &first, core).unwrap().is_empty());
}

#[test]
fn cycle_through_negation_and_conditionals_is_a_profile_fault() {
    let schema = json!({
        "$defs":{
            "n0":{"not":{"$ref":"#/$defs/n2"},"properties":{"p":{"$ref":"#/$defs/n1"}}},
            "n1":{"not":{"$ref":"#/$defs/n0"},"properties":{"p":{"$ref":"#/$defs/n2"},"q":{"$ref":"#/$defs/n0"}}},
            "n2":{"oneOf":[{"$ref":"#/$defs/n1"},{"$ref":"#/$defs/n3"},{"$ref":"#/$defs/n1"}]},
            "n3":{"allOf":[{"required":["p"]}],"else":{"required":["p"]},"if":{"$ref":"#/$defs/n1"},
                "properties":{"p":{"$ref":"#/$defs/n0"}},"then":false}
        },
        "$ref":"#/$defs/n0"
    });
    check(schema, false, false);
}

// Specialization expands each unused pattern against all the names below
// labels. Rebuilding that index for every literal sibling multiplies the
// cost, even though the missing input cannot affect the failure at p99.
#[test]
fn partial_registration_shares_the_pattern_registry() {
    let (state, context) = started();
    let builtin = context.builtin.as_ref().unwrap();
    let api = &builtin.documents[0]["apiVersion"];
    let mut schema = json!({"$defs":{}, "properties":{"labels":{"type":"object"}}});
    let mut ops = json!({"labels":{}});
    for i in 0..100 {
        schema["$defs"][format!("d{i}")] = json!({"patternProperties":{"^":true}});
        schema["properties"][format!("p{i}")] = json!({"type":"integer"});
        ops[format!("p{i}")] = json!(1);
    }
    for i in 0..1000 {
        ops["labels"][format!("l{i}")] = json!(1);
    }
    ops["p99"] = json!("bad");
    let measure = |late: bool| {
        let mut documents = vec![
            json!({"apiVersion":api,"kind":"Conduit","metadata":{"name":"read"},
                "spec":{"protocol":"mcp","inputs":{"ops":{"schema":schema,"to":["/operations"]}}}}),
            json!({"apiVersion":api,"kind":"Interface","metadata":{"name":"observer-t"},
                "spec":{"type":format!("{}#interface.v1",context.core_package),
                    "conduits":{"read":{"from":"read","target":{"kind":"Pool","name":"core"},
                        "arguments":{"ops":ops}}}}}),
        ];
        if late {
            documents[1]["spec"]["inputs"] =
                json!({"late":{"schema":{},"to":["/conduits/read/arguments/ops/late"]}});
        }
        let input = project_input(&context, builtin.clone(), documents);
        let (result, work) = counted(|| step(&state, input, &context).unwrap());
        let d = &result.reply["diagnostics"][0];
        assert_eq!(d["ruleId"], "TPL-105", "{d}");
        assert_eq!(
            d["locations"][0]["logicalLocations"][0]["fullyQualifiedName"],
            "/objects/observer-t/spec/conduits/read/arguments/ops/p99",
            "{d}"
        );
        assert_eq!(state.objects, result.state.objects);
        work
    };
    // A single build serves the concrete siblings, including the partial check.
    let literal = measure(false);
    let partial = measure(true);
    for ((name, l), (_, p)) in literal.named().into_iter().zip(partial.named()) {
        assert!(p <= 4 * l.max(1), "{name}: partial {partial:?}, literal {literal:?}");
    }
}

/// The longest chain the tests walk. The controller follows a chain of references that hold
/// nothing else to its end once, so the provider checks it in one step of its recursion; the
/// controller's own passes over the chain are slow in a debug build.
const LONG_CHAIN: usize = if cfg!(debug_assertions) { 1_000 } else { 10_000 };

fn chain(length: usize, end: Value) -> Value {
    let mut schema =
        json!({"$defs":{"a0":end},"properties":{"x":{"$ref":format!("#/$defs/a{length}")}}});
    for i in 1..=length {
        schema["$defs"][format!("a{i}")] = json!({"$ref":format!("#/$defs/a{}",i-1)});
    }
    schema
}

#[test]
fn flat_schema_chain_does_not_consume_value_depth() {
    let (_, c) = started();
    let env = &c.core_environment;
    let core = &c.core_package;
    let mut schema = chain(LONG_CHAIN, json!({"type":"string"}));
    let document = |schema: &Value| json!({"kind":"Schema","spec":schema});
    assert!(
        env.check_document("core", &document(&schema), core)
            .unwrap()
            .is_empty()
    );
    assert!(
        env.valid("core", &schema, &json!({"x":"ok"}), core)
            .unwrap()
    );
    assert!(!env.valid("core", &schema, &json!({"x":1}), core).unwrap());
    schema["$defs"]["a0"] = json!({"not":{"$ref":"#secret-reference.v1"}});
    let d = &env
        .check_document("core", &document(&schema), core)
        .unwrap()[0];
    assert_eq!(d["ruleId"], "SEC-001");
    assert_eq!(
        d["locations"][0]["logicalLocations"][0]["fullyQualifiedName"],
        "/spec/$defs/a0/not/$ref"
    );
}

#[test]
fn default_graph_keeps_distinct_use_sites_and_bounds_the_report() {
    let (_, c) = started();
    let mut schema = json!({"$defs":{
        "left":{"properties":{"v":{"default":1}}},
        "right":{"properties":{"v":{"default":2}}}},
        "properties":{}});
    for count in 1..=65 {
        schema["properties"][format!("p{count:02}")] = json!({
            "allOf":[{"$ref":"#/$defs/left"},{"$ref":"#/$defs/right"}]
        });
        if count < 64 {
            continue;
        }
        let diagnostics = c
            .core_environment
            .check_document(
                "core",
                &json!({"kind":"Schema","spec":schema}),
                &c.core_package,
            )
            .unwrap();
        assert_eq!(diagnostics.len(), 64);
        for (i, d) in diagnostics.iter().enumerate() {
            assert_eq!(d["ruleId"], "SCH-009");
            assert_eq!(
                d["locations"][0]["logicalLocations"][0]["fullyQualifiedName"],
                format!("/spec/properties/p{:02}/properties/v", i + 1)
            );
        }
        assert_eq!(
            diagnostics[63]["message"]["text"]
                .as_str()
                .unwrap()
                .contains("65"),
            count == 65
        );
    }
}

/// A schema, a value, and whether the value is valid, at each size.
type Checked = Vec<(usize, Value, Value, bool)>;

/// `^(a+)+$` on `letters` letters and a `!`: a backtracking matcher tries 2^letters ways.
fn nested_letters(letters: usize) -> String {
    format!("{}!", "a".repeat(letters))
}

/// Each shape at two sizes. The work of the schema check, and of the published schema's check,
/// grows at most linearly, the patterns read their text once, and a backtracking matcher could
/// not finish the larger patterns: `^(a+)+$` takes 2^64 steps on 64 letters and a `!`, and
/// `a*a*b` about 10^10 on 100,000 letters.
#[test]
fn recursive_patterns_and_discarded_alternatives_check_only_reached_values() {
    let (state, context) = started();
    let discarded = |levels: usize| {
        let mut chain = json!({"$defs":{"a0":{"type":"string"}},"$ref":format!("#/$defs/a{levels}")});
        for i in 1..=levels {
            let mut alternatives = vec![json!({"type":"null"}); 64];
            alternatives.push(json!({"$ref":format!("#/$defs/a{}",i-1)}));
            chain["$defs"][format!("a{i}")] = json!({"anyOf":alternatives});
        }
        chain
    };
    let keys = |n: usize| {
        let mut map = json!({});
        for i in 0..n {
            map[format!("k{i}")] = json!(0);
        }
        map
    };
    let shapes: Vec<(&str, Checked)> = vec![
        (
            "levels of 65 alternatives over a long string",
            [50, 100]
                .map(|n| (n, discarded(n), json!("s".repeat(1_000 * n)), true))
                .into(),
        ),
        (
            "recursive patternProperties",
            [1_000, 2_000]
                .map(|n| (n, json!({"patternProperties":{"^k":{"$ref":"#"}}}), keys(n), true))
                .into(),
        ),
        (
            "^(a+)+$ on letters and a !",
            [64, 128]
                .map(|n| (n, json!({"pattern":"^(a+)+$"}), json!(nested_letters(n)), false))
                .into(),
        ),
        (
            "a*a*b on letters",
            [100_000, 200_000]
                .map(|n| (n, json!({"pattern":"a*a*b"}), json!("a".repeat(n)), false))
                .into(),
        ),
        (
            "patternProperties ^(a+)+$ on a name of letters and a !",
            [64, 128]
                .map(|n| {
                    let value = json!({(nested_letters(n)):1});
                    (n, json!({"patternProperties":{"^(a+)+$":false}}), value, true)
                })
                .into(),
        ),
    ];
    for (what, sized) in shapes {
        let (mut checked, mut published) = (vec![], vec![]);
        for (size, schema, value, valid) in sized {
            let tool = context
                .core_environment
                .publish_schema("core", &schema, &context.core_package)
                .unwrap();
            let input = Input::EvaluateSchema {
                environment: context.core_environment.clone(),
                scope: "core".into(),
                schema,
                value: value.clone(),
                mode: "output".into(),
            };
            let (transition, work) = counted(|| step(&state, input, &context).unwrap());
            assert_eq!(transition.reply["valid"], valid, "{size} {what}");
            assert_eq!(transition.reply["value"], value, "{size} {what}");
            checked.push((size, work));
            growth(&format!("{what}, schema check"), &checked);
            // A published tool's arguments are checked by the standalone validator, and a
            // result's outputs by the same check as EvaluateSchema's output mode.
            let (verdict, work) =
                counted(|| conduit_controller::schemas::standalone_valid(&tool, &value).unwrap());
            assert_eq!(verdict, valid, "{size} {what}");
            published.push((size, work));
            growth(&format!("{what}, published schema check"), &published);
        }
        linear(&format!("{what}, schema check"), &checked);
        linear(&format!("{what}, published schema check"), &published);
    }
}

#[test]
fn shared_child_paths_without_defaults_do_not_expand_the_instance_tree() {
    let (_, c) = started();
    let mut schema = json!({"$defs":{"a0":true},"$ref":"#/$defs/a32"});
    for i in 1..=32 {
        let edge = json!({"$ref":format!("#/$defs/a{}",i-1)});
        schema["$defs"][format!("a{i}")] = json!({"properties":{"a":edge,"b":edge}});
    }
    let doc = json!({"kind":"Schema","spec":schema});
    assert!(
        c.core_environment
            .check_document("core", &doc, &c.core_package)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn shared_failure_reports_the_known_property_and_leaves_registration_atomic() {
    let (state, c) = started();
    let builtin = c.builtin.as_ref().unwrap();
    let api = &builtin.documents[0]["apiVersion"];
    let mut schema =
        json!({"$defs":{"a0":{"type":"string"}},"properties":{"y":{"$ref":"#/$defs/a32"}}});
    for i in 1..=32 {
        let edge = json!({"$ref":format!("#/$defs/a{}",i-1)});
        schema["$defs"][format!("a{i}")] = json!({"anyOf":[edge,edge]});
    }
    let child = json!({"apiVersion":api,"kind":"Conduit","metadata":{"name":"read"},
        "spec":{"protocol":"mcp","inputs":{"ops":{"schema":schema,"to":["/operations"]}}}});
    for late in [false, true] {
        let mut parent = json!({"apiVersion":api,"kind":"Interface","metadata":{"name":"observer-t"},
            "spec":{"type":format!("{}#interface.v1",c.core_package),
                    "conduits":{"read":{"from":"read","target":{"kind":"Pool","name":"core"},
                        "arguments":{"ops":{"x":null,"y":1}}}}}});
        if late {
            parent["spec"]["inputs"] =
                json!({"late":{"schema":{},"to":["/conduits/read/arguments/ops/x"]}});
        }
        let input = project_input(&c, builtin.clone(), vec![child.clone(), parent]);
        let t = step(&state, input, &c).unwrap();
        let d = &t.reply["diagnostics"][0];
        assert_eq!(d["ruleId"], "TPL-105");
        assert_eq!(
            d["locations"][0]["logicalLocations"][0]["fullyQualifiedName"],
            "/objects/observer-t/spec/conduits/read/arguments/ops/y"
        );
        assert_eq!(t.state.objects, state.objects);
        assert_eq!(t.state.installed_packages, state.installed_packages);
        assert!(t.external_intents.is_empty());
        assert!(!t.records.is_empty());
        let mut retry = project_input(&c, builtin.clone(), vec![child.clone()]);
        let Input::RegisterProject { evidence, .. } = &mut retry else {
            unreachable!()
        };
        evidence.ids = (0..100)
            .map(|n| format!("00000000-0000-4000-8046-a0000000{n:04}"))
            .collect();
        evidence.revisions = (0..100).map(|n| format!("next-{n}")).collect();
        let next = step(&t.state, retry, &c).unwrap();
        assert_eq!(next.reply["accepted"], true, "{}", next.reply);
    }
}

/// A Conduit template whose input `ops` has this schema, and an Interface that passes it
/// `ops`, with a pending input beside it when `late` is set. Registered as a project, or
/// installed as one package's templates.
fn submit_ops(
    schema: &Value,
    ops: Option<&Value>,
    late: bool,
    install: bool,
) -> (State, conduit_controller::Transition) {
    let (state, context) = started();
    let (state, input) = submission(&state, &context, schema, ops, late, install);
    let transition = step(&state, input, &context).unwrap();
    (state, transition)
}

/// `submit_ops`'s submission from a started controller, and the state it applies to.
fn submission(
    state: &State,
    context: &Context,
    schema: &Value,
    ops: Option<&Value>,
    late: bool,
    install: bool,
) -> (State, Input) {
    let builtin = context.builtin.clone().unwrap();
    let api = &builtin.documents[0]["apiVersion"];
    let mut documents = vec![
        json!({"apiVersion":api,"kind":"Conduit","metadata":{"name":"read"},
            "spec":{"protocol":"mcp","inputs":{"ops":{"schema":schema,"to":["/operations"]}}}}),
        // A legal sibling, refused with the rest of its submission (SUB-003).
        json!({"apiVersion":api,"kind":"Conduit","metadata":{"name":"other"},
            "spec":{"protocol":"mcp","inputs":{"ops":{"schema":{"type":"object"},"to":["/operations"]}}}}),
    ];
    if let Some(ops) = ops {
        let mut interface = json!({"apiVersion":api,"kind":"Interface","metadata":{"name":"observer-t"},
            "spec":{"type":format!("{}#interface.v1",context.core_package),
            "conduits":{"read":{"from":if install {"#read"} else {"read"},
                "target":{"kind":"Pool","name":"core"},"arguments":{"ops":ops}}}}});
        if late {
            interface["spec"]["inputs"] =
                json!({"late":{"schema":{},"to":["/conduits/read/arguments/ops/late"]}});
        }
        documents.push(interface);
    }
    if install {
        (State::default(), archive_input(builtin, documents))
    } else {
        (state.clone(), project_input(context, builtin, documents))
    }
}

fn located(d: &Value) -> &str {
    d["locations"][0]["logicalLocations"][0]["fullyQualifiedName"]
        .as_str()
        .unwrap_or_default()
}

/// DL10's pattern limit (owner, 2026-12-16): a pattern whose linear-time program is larger
/// than 10 MiB rejects its submission under SUB-011, and its package at installation, which
/// reports invalid under PKG-023 with that diagnostic. Nothing is kept or sent.
#[test]
fn a_pattern_over_the_program_limit_is_refused_at_registration_and_install() {
    for install in [false, true] {
        for (pattern, legal) in [
            ("^(a{1000}){1000}$", false),
            ("((a{100}){100}){100}", false),
            ("^[a-z]{0,1000}$", true),
            ("^a{100000}$", true),
        ] {
            for place in ["pattern", "patternProperties"] {
                let schema = if place == "pattern" {
                    json!({"type":"object","properties":{"x":{"type":"string","pattern":pattern}}})
                } else {
                    json!({"type":"object","patternProperties":{(pattern):{"type":"string"}}})
                };
                let (before, t) = submit_ops(&schema, None, false, install);
                let what = format!("{pattern} in {place}, install {install}");
                if legal {
                    assert_eq!(t.reply["accepted"], true, "{what}: {}", t.reply);
                    continue;
                }
                assert_eq!(t.reply["accepted"], false, "{what}: {}", t.reply);
                let d = &t.reply["diagnostics"][0];
                assert_eq!(d["ruleId"], "SUB-011", "{what}: {d}");
                let text = d["message"]["text"].as_str().unwrap();
                for words in ["10485760 bytes", "DL10", "repetition counts"] {
                    assert!(text.contains(words), "{what}: {text}");
                }
                assert!(!text.contains(pattern), "{what}: the long pattern is not echoed");
                let site = if place == "pattern" {
                    "/properties/x/pattern".to_string()
                } else {
                    format!("/patternProperties/{pattern}")
                };
                assert!(located(d).ends_with(&site), "{what}: {d}");
                if install {
                    assert_eq!(t.reply["reason"], "invalid", "{what}: {}", t.reply);
                    assert!(
                        t.decisions.iter().any(|d| d.action == "reject-archive"
                            && ["PKG-023", "SUB-011"]
                                .iter()
                                .all(|r| d.promises.iter().any(|p| p == r))),
                        "{what}: {:?}",
                        t.decisions
                    );
                }
                assert_eq!(t.state.objects, before.objects, "{what}");
                assert_eq!(t.state.installed_packages, before.installed_packages);
                assert!(t.external_intents.is_empty(), "{what}");
            }
        }
    }
}

/// Patterns that make a backtracking matcher take seconds to minutes on a few dozen
/// characters, through registration and installation, with a literal and with a pending input
/// beside it, each at two sizes in linear work. Main took 13.5 to 37.8 s at 28 letters; no
/// backtracking matcher finishes 64.
#[test]
fn backtracking_patterns_take_linear_time_through_registration_and_install() {
    let probe = Probe::new();
    let x = "/conduits/read/arguments/ops/x";
    probe.transitions(
        "^(a+)+$ on letters and a !",
        &[64, 128].map(|n| Sized {
            size: n,
            schema: json!({"properties":{"x":{"type":"string","pattern":"^(a+)+$"}}}),
            cases: vec![(Some(json!({"x": nested_letters(n)})), refused("TPL-105", x))],
        }),
    );
    probe.transitions(
        "a*a*b on letters",
        &[100_000, 200_000].map(|n| Sized {
            size: n,
            schema: json!({"properties":{"x":{"type":"string","pattern":"a*a*b"}}}),
            cases: vec![(Some(json!({"x": "a".repeat(n)})), refused("TPL-105", x))],
        }),
    );
    // The schema accepts the value; the next check refuses the fixture's operation names,
    // which are not qualified (TPL-123).
    probe.transitions(
        "patternProperties ^(a+)+$ on a name of letters and a !",
        &[64, 128].map(|n| Sized {
            size: n,
            schema: json!({"patternProperties":{"^(a+)+$":false}}),
            cases: vec![(Some(json!({(nested_letters(n)): 1})), passed())],
        }),
    );
}

/// Runs `f` on a new thread with a 2 MiB stack, the default for a Rust thread, so that a
/// recursion per reference hop would abort the process here whatever the harness's own stack.
fn on_small_stack(f: impl FnOnce() + Send + 'static) {
    let worker = std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(f)
        .unwrap();
    if let Err(panic) = worker.join() {
        std::panic::resume_unwind(panic);
    }
}

/// Each count of `measured`'s work grows at most in proportion to its input: from one
/// measurement to the next larger, by no more than the ratio of their sizes, with a quarter to
/// spare, and the environment is prepared no more often. Counts, never time, so a loaded
/// machine cannot fail the bound; a count that grows with the square of the size, or
/// exponentially with levels, does.
fn linear(what: &str, measured: &[(usize, Work)]) {
    assert!(measured.len() > 1, "{what}: a bound needs two sizes");
    for pair in measured.windows(2) {
        grew(what, pair[0], pair[1], false);
    }
}

/// `linear` on the last two sizes measured, after each size: a count that grows too fast
/// fails at the first size where it does, before a larger size runs.
fn growth(what: &str, measured: &[(usize, Work)]) {
    if let [.., before, last] = measured {
        grew(what, *before, *last, true);
    }
}

fn grew(what: &str, (small, a): (usize, Work), (large, b): (usize, Work), show: bool) {
    {
        if show {
            eprintln!("work: {what}: {a:?} at {small}, {b:?} at {large}");
        }
        // A check prepares its environment once, whatever the number of defaults,
        // alternatives, links or keys it checks.
        assert!(
            b.preparations <= a.preparations,
            "{what}: preparations grew from {} at size {small} to {} at size {large}",
            a.preparations,
            b.preparations
        );
        for ((name, x), (_, y)) in a.named().into_iter().zip(b.named()) {
            assert!(
                4 * y * small as u64 <= 5 * x.max(1) * large as u64,
                "{what}: {name} grew from {x} at size {small} to {y} at size {large}"
            );
        }
    }
}

/// The first diagnostic's rule and a part of its location, or None for an accepted submission.
type Outcome = Option<(&'static str, String)>;

/// A schema at one size, and the values it is registered and installed with.
struct Sized {
    size: usize,
    schema: Value,
    cases: Vec<(Option<Value>, Outcome)>,
}

/// A started controller shared by many submissions. The work counted is the transition's alone.
struct Probe {
    state: State,
    context: Context,
}

impl Probe {
    fn new() -> Self {
        let (state, context) = started();
        Self { state, context }
    }

    fn core(&self) -> &str {
        &self.context.core_package
    }

    fn counted(&self, state: &State, input: Input) -> (conduit_controller::Transition, Work) {
        counted(|| step(state, input, &self.context).unwrap())
    }

    /// `submit_ops` from this controller.
    fn submit(
        &self,
        schema: &Value,
        ops: Option<&Value>,
        late: bool,
        install: bool,
    ) -> (State, conduit_controller::Transition, Work) {
        let (state, input) = submission(&self.state, &self.context, schema, ops, late, install);
        let (transition, work) = self.counted(&state, input);
        (state, transition, work)
    }

    /// A Type of the Agent family whose configuration has `schema`, and an Agent template that
    /// sets `config`, registered as a project. This exercises reference expansion. Registration
    /// checks the nesting of the configuration but defers its Type verdict until instantiation.
    fn configured(&self, schema: &Value, config: &Value) -> (conduit_controller::Transition, Work) {
        let builtin = self.context.builtin.clone().unwrap();
        let api = builtin.documents[0]["apiVersion"].clone();
        let documents = vec![
            json!({"apiVersion":api,"kind":"Type","metadata":{"name":"probe.v1"},
                "spec":{"family":"Agent","machine":{"kinds":["computer"]},"offers":[],"requires":[],
                    "schema":schema}}),
            json!({"apiVersion":api,"kind":"Agent","metadata":{"name":"worker"},
                "spec":{"type":"#probe.v1","config":config}}),
        ];
        let mut input = project_input(&self.context, builtin, documents);
        if let Input::RegisterProject { project, .. } = &mut input {
            project.manifest = Some(json!({"apiVersion":api,"address":"example.org/test/configured"}));
        }
        self.counted(&self.state, input)
    }

    /// Register a login Resource Type alone. Admission walks its model account
    /// pointer through the configuration schema.
    fn logged_in(&self, schema: &Value, place: &str) -> (conduit_controller::Transition, Work) {
        let builtin = self.context.builtin.clone().unwrap();
        let api = builtin.documents[0]["apiVersion"].clone();
        let core = self.core();
        let documents = vec![json!({"apiVersion":api,"kind":"Type","metadata":{"name":"probe.v1"},
            "spec":{"family":"Resource","machine":{"kinds":["computer"]},"offers":[],
                "requires":[format!("{core}#sign-in-hook.v1"),format!("{core}#model-account-hook.v1"),
                    format!("{core}#sign-out-hook.v1")],
                "schema":schema,"signIn":{"modelAccount":place,"logins":[{"name":"device",
                    "return":"device","authorization":"https://example.org/device","clientId":"probe"}]}}})];
        let mut input = project_input(&self.context, builtin, documents);
        if let Input::RegisterProject { project, .. } = &mut input {
            project.manifest = Some(json!({"apiVersion":api,"address":"example.org/test/logged-in"}));
        }
        self.counted(&self.state, input)
    }

    /// CheckAuthored on one Schema document in the core scope.
    fn authored(&self, schema: &Value) -> (conduit_controller::Transition, Work) {
        let input = Input::CheckAuthored {
            environment: self.context.core_environment.clone(),
            scope: "core".into(),
            documents: vec![json!({"kind":"Schema","metadata":{"name":"probe.v1"},"spec":schema})],
        };
        self.counted(&self.state, input)
    }

    /// Admission, registration and installation of each size's values under its schema, with
    /// and without a pending input beside them. Each outcome names the first diagnostic's rule
    /// and a part of its location, or None for an accepted submission; a rejected one changes
    /// nothing. Each case's work grows at most linearly from one size to the next.
    fn transitions(&self, what: &str, sized: &[Sized]) {
        let cases = sized[0].cases.len();
        assert!(sized.iter().all(|s| s.cases.len() == cases), "{what}");
        for install in [false, true] {
            for case in 0..cases {
                for late in [false, true] {
                    if late && sized[0].cases[case].0.is_none() {
                        continue;
                    }
                    let mut measured = vec![];
                    let mut name = String::new();
                    for s in sized {
                        let (ops, outcome) = &s.cases[case];
                        name = format!("{what}, ops {}, install {install}, late {late}", match ops {
                            Some(ops) => abbreviated(ops, 60),
                            None => "absent".into(),
                        });
                        let (before, t, work) = self.submit(&s.schema, ops.as_ref(), late, install);
                        expect_outcome(&format!("{name}, size {}", s.size), &before, &t, outcome);
                        measured.push((s.size, work));
                        growth(&name, &measured);
                    }
                    linear(&name, &measured);
                }
            }
        }
    }
}

fn abbreviated(value: &Value, limit: usize) -> String {
    let text = value.to_string();
    if text.len() > limit {
        format!("{}... ({} bytes)", &text[..limit], text.len())
    } else {
        text
    }
}

fn expect_outcome(
    what: &str,
    before: &State,
    t: &conduit_controller::Transition,
    outcome: &Outcome,
) {
    let Some((rule, site)) = outcome else {
        assert_eq!(t.reply["accepted"], true, "{what}: {}", abbreviated(&t.reply, 600));
        return;
    };
    let d = &t.reply["diagnostics"][0];
    let shown = abbreviated(d, 600);
    assert_eq!(t.reply["accepted"], false, "{what}: {}", abbreviated(&t.reply, 600));
    assert_eq!(d["ruleId"], *rule, "{what}: {shown}");
    assert!(located(d).contains(site.as_str()), "{what}: {shown}");
    assert_eq!(t.state.objects, before.objects, "{what}");
    assert_eq!(t.state.installed_packages, before.installed_packages, "{what}");
    assert!(t.external_intents.is_empty(), "{what}");
}

/// The schema reaches a valid value; the next check refuses the fixture's operation names,
/// which are not qualified (TPL-123). Every schema step before it has passed.
fn passed() -> Outcome {
    Some(("TPL-123", "/conduits/read/arguments/ops/".into()))
}

/// A diagnostic under `rule` at `site`.
fn refused(rule: &'static str, site: &str) -> Outcome {
    Some((rule, site.into()))
}

/// A reference chain of any length is walked without a recursion per hop and without a hop
/// limit, so it completes on a 2 MiB stack at admission, registration and installation, with
/// and without a pending input, in work linear in its length (items 334 and 338; DL10). Main
/// took 0.41, 4.3 and 31 s to register 100, 200 and 400 links with a pending input, cubic in
/// the length, and aborted on its stack at 10,000 links on all three paths.
#[test]
fn reference_chains_take_linear_work_on_a_small_stack() {
    on_small_stack(|| {
        let probe = Probe::new();
        let core = probe.core().to_owned();
        let env = probe.context.core_environment.clone();
        let lengths: Vec<usize> = [100, 200, 400, 1_000, 10_000]
            .into_iter()
            .filter(|&n| n <= LONG_CHAIN)
            .collect();
        let invalid = refused("TPL-105", "/conduits/read/arguments/ops/x");
        for end in [
            json!({"type":"string"}),
            json!({"$ref":format!("{core}#name.v1")}),
        ] {
            let what = format!("links to {end}");
            let (mut direct, mut authored, mut sized) = (vec![], vec![], vec![]);
            for &length in &lengths {
                let schema = chain(length, end.clone());
                let ((), work) = counted(|| {
                    assert!(env.valid("core", &schema, &json!({"x":"ok"}), &core).unwrap());
                    assert!(!env.valid("core", &schema, &json!({"x":1}), &core).unwrap());
                });
                direct.push((length, work));
                growth(&format!("{what}, direct"), &direct);
                let (t, work) = probe.authored(&schema);
                assert_eq!(t.reply["accepted"], true, "{length} {what}: {}", t.reply);
                authored.push((length, work));
                growth(&format!("{what}, CheckAuthored"), &authored);
                sized.push(Sized {
                    size: length,
                    schema,
                    cases: vec![
                        (None, None),
                        (Some(json!({"x":"ok"})), passed()),
                        (Some(json!({"x":1})), invalid.clone()),
                    ],
                });
            }
            linear(&format!("{what}, direct"), &direct);
            linear(&format!("{what}, CheckAuthored"), &authored);
            probe.transitions(&what, &sized);
        }
        // SEC-001 at the far end of the chain, found without a recursion per hop.
        let what = "links to a negated secret";
        let (mut authored, mut sized) = (vec![], vec![]);
        for &length in &lengths {
            let schema = chain(
                length,
                json!({"not":{"$ref":format!("{core}#secret-reference.v1")}}),
            );
            let (t, work) = probe.authored(&schema);
            let d = &t.reply["diagnostics"][0];
            assert_eq!(d["ruleId"], "SEC-001", "{length} {what}: {d}");
            assert_eq!(located(d), "/spec/$defs/a0/not/$ref", "{length} {what}: {d}");
            authored.push((length, work));
            growth(&format!("{what}, CheckAuthored"), &authored);
            sized.push(Sized {
                size: length,
                schema,
                cases: vec![(None, refused("SEC-001", "/$defs/a0/not/$ref"))],
            });
        }
        linear(&format!("{what}, CheckAuthored"), &authored);
        probe.transitions(what, &sized);
    });
}

/// SCH-009 and SCH-019 on a chain with a defaulted property on every link (SCH-008 accepts a
/// `default` on a property only). Equal defaults count once, each default is checked once
/// against its own schema, and the places the chain's use sites share are stored once, so the
/// work is linear in the length. Main took 3.2 and 11.8 s to register 100 and 200 links. Each
/// link holds more than a reference, so a value under 10,000 of them would enter more schema
/// positions one inside another than DL10's limit of 2,048: admission and a submission without
/// a value still pass, and one with a value is refused under SUB-011 (invariant M).
#[test]
fn a_default_on_every_link_is_checked_in_linear_work() {
    on_small_stack(|| {
        let probe = Probe::new();
        let property = json!({"v":{"type":"string","default":"ok"}});
        let site = "/properties/y/default";
        let what = "links, a default on each";
        let (mut authored, mut refusing, mut sized, mut invalid) = (vec![], vec![], vec![], vec![]);
        for length in [100, 200, 1_000, 10_000].into_iter().filter(|&n| n <= LONG_CHAIN) {
            let mut schema = chain(length, json!({"type":"object","properties":property}));
            for i in 1..=length {
                schema["$defs"][format!("a{i}")]["properties"] = property.clone();
            }
            let (t, work) = probe.authored(&schema);
            assert_eq!(t.reply["accepted"], true, "{length} links: {}", t.reply);
            authored.push((length, work));
            growth(&format!("{what}, CheckAuthored"), &authored);
            if length > 1_000 {
                for install in [false, true] {
                    let (before, t, _) = probe.submit(&schema, None, false, install);
                    expect_outcome(&format!("{length} links, install {install}"), &before, &t, &None);
                    for late in [false, true] {
                        let what = format!("{length} links, a value, install {install}, late {late}");
                        let (before, t, _) =
                            probe.submit(&schema, Some(&json!({"x":{}})), late, install);
                        let refusal = refused("SUB-011", "/conduits/read/arguments/ops");
                        expect_outcome(&what, &before, &t, &refusal);
                    }
                }
            } else {
                sized.push(Sized {
                    size: length,
                    schema: schema.clone(),
                    cases: vec![(None, None), (Some(json!({"x":{}})), passed())],
                });
            }
            // A default that its schema refuses is reported at its own position.
            schema["properties"]["y"] = json!({"type":"integer","default":"no"});
            let (t, work) = probe.authored(&schema);
            let d = &t.reply["diagnostics"][0];
            assert_eq!(d["ruleId"], "SCH-019", "{length} links: {d}");
            assert_eq!(located(d), format!("/spec{site}"), "{length} links: {d}");
            refusing.push((length, work));
            growth(&format!("{what}, one invalid, CheckAuthored"), &refusing);
            if length <= 1_000 {
                invalid.push(Sized {
                    size: length,
                    schema,
                    cases: vec![(None, refused("SCH-019", site))],
                });
            }
        }
        linear(&format!("{what}, CheckAuthored"), &authored);
        linear(&format!("{what}, one invalid, CheckAuthored"), &refusing);
        probe.transitions(what, &sized);
        probe.transitions(&format!("{what}, one invalid"), &invalid);
    });
}

/// `levels` of objects whose properties `a` and `b` both refer to the next level: 2^levels
/// paths of property names reach `bottom`, through a graph of 2 × levels references.
fn bintree(levels: usize, bottom: Value) -> Value {
    let mut schema = json!({"$defs":{"a0":bottom},"$ref":format!("#/$defs/a{levels}")});
    for i in 1..=levels {
        let edge = json!({"$ref":format!("#/$defs/a{}",i-1)});
        schema["$defs"][format!("a{i}")] = json!({"type":"object","properties":{"a":edge,"b":edge}});
    }
    schema
}

/// Admission walks a shared acyclic graph once per schema node, not once per path of property
/// names, so its work is linear in the levels, and SCH-009 shows the first 64 conflicting paths
/// with their count. Main took 0.19, 5.8 and 23 s to admit 10, 14 and 16 levels, and more than
/// 60 s at 18.
#[test]
fn shared_property_graphs_are_admitted_once_per_node() {
    on_small_stack(|| {
        let probe = Probe::new();
        let core = probe.core().to_owned();
        let all = [10, 11, 14, 16, 18, 32];
        for bottom in [
            json!(true),
            json!({"$ref":format!("{core}#name.v1")}),
            json!({"type":"object","properties":{"v":{"type":"string","default":"ok"}}}),
        ] {
            let what = format!("levels to {bottom}");
            let (mut authored, mut sized) = (vec![], vec![]);
            for levels in all {
                let schema = bintree(levels, bottom.clone());
                let (t, work) = probe.authored(&schema);
                assert_eq!(t.reply["accepted"], true, "{levels} {what}: {}", t.reply);
                authored.push((levels, work));
                growth(&format!("{what}, CheckAuthored"), &authored);
                sized.push(Sized {
                    size: levels,
                    schema,
                    cases: vec![(None, None)],
                });
            }
            linear(&format!("{what}, CheckAuthored"), &authored);
            probe.transitions(&what, &sized);
        }
        // Conflicting defaults, through references under allOf, at the end of every one of the
        // 2^levels paths.
        let what = "levels to conflicting defaults";
        let (mut authored, mut sized) = (vec![], vec![]);
        for levels in all {
            let mut schema = bintree(
                levels,
                json!({"allOf":[{"$ref":"#/$defs/left"},{"$ref":"#/$defs/right"}]}),
            );
            schema["$defs"]["left"] = json!({"properties":{"v":{"default":1}}});
            schema["$defs"]["right"] = json!({"properties":{"v":{"default":2}}});
            let first = format!("{}/properties/v", "/properties/a".repeat(levels));
            let (t, work) = probe.authored(&schema);
            let shown = t.reply["diagnostics"].as_array().unwrap();
            assert_eq!(shown.len(), 64, "{levels} {what}: {}", t.reply);
            assert!(shown.iter().all(|d| d["ruleId"] == "SCH-009"), "{what}");
            assert_eq!(located(&shown[0]), format!("/spec{first}"), "{what}");
            // Paths from the root and from each of the levels' definitions, which are use
            // sites too: 2^levels, 2^levels and 2^levels - 1.
            let count = 3 * (1u64 << levels) - 1;
            let last = shown[63]["message"]["text"].as_str().unwrap();
            assert!(
                last.ends_with(&format!(
                    ": 1 and 2. Showing the first 64 of {count} conflicting paths. \
                     Resolve the differing defaults."
                )),
                "{what}: {last}"
            );
            authored.push((levels, work));
            growth(&format!("{what}, CheckAuthored"), &authored);
            sized.push(Sized {
                size: levels,
                schema,
                cases: vec![(None, refused("SCH-009", &first))],
            });
        }
        linear(&format!("{what}, CheckAuthored"), &authored);
        probe.transitions(what, &sized);
    });
}

/// OBJ-021 follows the alternatives a literal satisfies. The compiled graph
/// decides each schema once per value location, using its children's truths.
#[test]
fn reference_expansion_decides_each_branch_once() {
    on_small_stack(|| {
        let probe = Probe::new();
        let core = probe.core().to_owned();
        let reference = json!({"$ref":format!("{core}#pool-reference.v1")});
        // A template keeps the name it was given. The walk reaches it through every passing
        // alternative: an existing Pool is accepted, and an absent one is reported.
        let unresolved = |t: &conduit_controller::Transition| {
            t.reply["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|d| d["ruleId"] == "OBJ-008")
                .map(|d| d["message"]["text"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        let configured = |what: &str, sized: Vec<(usize, Value)>| {
            let mut measured = vec![];
            for (size, schema) in sized {
                let (t, _) = probe.configured(&schema, &json!({"peer":"nowhere"}));
                assert_eq!(
                    unresolved(&t),
                    ["worker: unresolved reference \"nowhere\""],
                    "{size} {what}: {}",
                    abbreviated(&t.reply, 600)
                );
                let (t, work) = probe.configured(&schema, &json!({"peer":"core"}));
                assert_eq!(t.reply["accepted"], true, "{size} {what}: {}", abbreviated(&t.reply, 600));
                assert!(unresolved(&t).is_empty(), "{size} {what}: {}", t.reply);
                measured.push((size, work));
                growth(what, &measured);
            }
            linear(what, &measured);
        };
        // Levels of shared alternatives that all pass, over a reference.
        let shared = |levels: usize| {
            let mut graph = json!({"type":"object","properties":{"peer":{"$ref":format!("#/$defs/a{levels}")}},
                "$defs":{"a0":reference}});
            for i in 1..=levels {
                let edge = json!({"$ref":format!("#/$defs/a{}",i-1)});
                graph["$defs"][format!("a{i}")] = json!({"anyOf":[edge,edge]});
            }
            graph
        };
        configured(
            "levels of passing shared alternatives",
            [20, 21, 40].map(|n| (n, shared(n))).into(),
        );
        // Levels of 64 discarded alternatives and one reference, over a reference. Main
        // compiled each level's whole suffix again.
        let discarded = |levels: usize, end: &Value| {
            let mut schema = json!({"type":"object",
                "properties":{"peer":{"$ref":format!("#/$defs/a{levels}")}},"$defs":{"a0":end}});
            for i in 1..=levels {
                let mut alternatives = vec![json!({"type":"null"}); 64];
                alternatives.push(json!({"$ref":format!("#/$defs/a{}",i-1)}));
                schema["$defs"][format!("a{i}")] = json!({"anyOf":alternatives});
            }
            schema
        };
        configured(
            "levels of 65 alternatives",
            [100, 200].map(|n| (n, discarded(n, &reference))).into(),
        );
        // A chain to a reference: no hop limit, and the name resolves.
        let lengths = [130, 260, 1_000, 10_000].into_iter().filter(|&n| n <= LONG_CHAIN);
        configured(
            "links to a reference",
            lengths
                .map(|length| {
                    let mut schema = chain(length, reference.clone());
                    schema["properties"] = json!({"peer":schema["properties"]["x"].take()});
                    (length, schema)
                })
                .collect(),
        );
        // A2's literal on a path that registers: the alternatives lead to no reference, so
        // none is decided. A named contract beside them makes the walk run.
        let op = format!("{core}#inspect.v1");
        let a2 = |levels: usize| {
            let mut schema = discarded(levels, &json!({"type":"string"}));
            let peer = schema["properties"]["peer"].take();
            schema["properties"] = json!({(&op):{"properties":{"when":peer}},
                "y":{"$ref":format!("{core}#name.v1")}});
            let ops = json!({(&op):{"when":format!("true{}", " ".repeat(200 * levels))}});
            (schema, ops)
        };
        for install in [false, true] {
            let what = format!("levels of 65 alternatives over a long literal, install {install}");
            let mut measured = vec![];
            for levels in [50, 100] {
                let (schema, ops) = a2(levels);
                let (_, t, work) = probe.submit(&schema, Some(&ops), false, install);
                assert_eq!(t.reply["accepted"], true, "{what}: {}", abbreviated(&t.reply, 600));
                measured.push((levels, work));
                growth(&what, &measured);
            }
            linear(&what, &measured);
        }
    });
}

/// One prepared registry serves every default of a submission, and a check prepares only the
/// contracts its schema reaches, with the names of the values it reaches, so the work is
/// linear in the defaults, the keys and the pattern objects. Main prepared the whole
/// environment per default and per check: 16.2 s to admit 1,000 defaults, 17.9 s to register
/// them, 26.2 s to register A2's 20 KB string, 4.8 s for a value of 100,000 keys, and minutes
/// for turn 7's pattern objects.
#[test]
fn preparation_follows_the_reached_schema_and_values() {
    on_small_stack(|| {
        let probe = Probe::new();
        let core = probe.core().to_owned();
        let env = probe.context.core_environment.clone();
        let defaults = |n: usize| {
            let mut schema = json!({"type":"object","properties":{}});
            for i in 0..n {
                schema["properties"][format!("p{i:04}")] = json!({"type":"string","default":"v"});
            }
            schema
        };
        let mut authored = vec![];
        for n in [500, 1_000] {
            let (t, work) = probe.authored(&defaults(n));
            assert_eq!(t.reply["accepted"], true, "{}", t.reply);
            authored.push((n, work));
            growth("defaults, CheckAuthored", &authored);
        }
        linear("defaults, CheckAuthored", &authored);
        probe.transitions(
            "defaults",
            &[500, 1_000].map(|n| Sized {
                size: n,
                schema: defaults(n),
                cases: vec![(None, None), (Some(json!({"p0000":"x"})), passed())],
            }),
        );
        probe.transitions(
            "defaults, the last invalid",
            &[500, 1_000].map(|n| {
                let mut schema = defaults(n);
                let last = format!("p{:04}", n - 1);
                schema["properties"][&last]["default"] = json!(1);
                Sized {
                    size: n,
                    schema,
                    cases: vec![(None, refused("SCH-019", &format!("/properties/{last}/default")))],
                }
            }),
        );

        let names = json!({"type":"object","propertyNames":{"pattern":"^k"},
            "additionalProperties":{"type":"integer"}});
        for last in [None, Some("last")] {
            let mut measured = vec![];
            for n in [50_000, 100_000] {
                let mut wide = json!({});
                for i in 0..n {
                    wide[format!("k{i}")] = json!(i);
                }
                if let Some(last) = last {
                    wide[format!("k{}", n - 1)] = json!(last);
                }
                let (valid, work) = counted(|| env.valid("core", &names, &wide, &core).unwrap());
                assert_eq!(valid, last.is_none());
                measured.push((n, work));
                growth(&format!("keys, the last invalid {}, direct", last.is_some()), &measured);
            }
            linear(&format!("keys, the last invalid {}, direct", last.is_some()), &measured);
        }

        // A2: levels of 64 discarded alternatives and one reference, with a long string.
        let discarded = |levels: usize| {
            let mut schema = json!({"$defs":{"a0":{"type":"string"}},
                "properties":{"x":{"$ref":format!("#/$defs/a{levels}")}}});
            for i in 1..=levels {
                let mut alternatives = vec![json!({"type":"null"}); 64];
                alternatives.push(json!({"$ref":format!("#/$defs/a{}",i-1)}));
                schema["$defs"][format!("a{i}")] = json!({"anyOf":alternatives});
            }
            schema
        };
        probe.transitions(
            "levels of 65 alternatives",
            &[50, 100].map(|levels| Sized {
                size: levels,
                schema: discarded(levels),
                cases: vec![
                    (Some(json!({"x":"s".repeat(200 * levels)})), passed()),
                    (
                        Some(json!({"x":20_000})),
                        refused("TPL-105", "/conduits/read/arguments/ops/x"),
                    ),
                ],
            }),
        );

        // Turn 7: objects whose pattern sees only its own keys, the last value invalid; the
        // size is the number of keys.
        let pattern_objects = |objects: usize, keys: usize| {
            let mut schema = json!({"type":"object","properties":{}});
            let mut ops = json!({});
            for i in 0..objects {
                schema["properties"][format!("p{i}")] = json!({"type":"object",
                    "patternProperties":{"^k":{"type":"integer"}}});
                for j in 0..keys {
                    ops[format!("p{i}")][format!("k{i}-{j}")] = json!(j);
                }
            }
            let last = format!("p{}/k{}-{}", objects - 1, objects - 1, keys - 1);
            *ops.pointer_mut(&format!("/{last}")).unwrap() = json!("bad");
            let site = format!("/conduits/read/arguments/ops/{last}");
            Sized {
                size: objects * keys,
                schema,
                cases: vec![(Some(ops), refused("TPL-105", &site))],
            }
        };
        probe.transitions(
            "pattern objects",
            &[(100, 10), (200, 10), (300, 10), (100, 40)].map(|(o, k)| pattern_objects(o, k)),
        );
        // Plain siblings beside one map of keys.
        let siblings = |n: usize| {
            let mut schema = json!({"type":"object","properties":{"labels":{"type":"object",
                "patternProperties":{"^l":{"type":"integer"}}}}});
            let mut ops = json!({"labels":{}});
            for i in 0..n {
                schema["properties"][format!("p{i}")] = json!({"type":"integer"});
                ops[format!("p{i}")] = json!(i);
            }
            for i in 0..(n * 40 / 3) {
                ops["labels"][format!("l{i}")] = json!(i);
            }
            let last = format!("l{}", n * 40 / 3 - 1);
            ops["labels"][&last] = json!("bad");
            Sized {
                size: n,
                schema,
                cases: vec![(
                    Some(ops),
                    refused("TPL-105", &format!("/conduits/read/arguments/ops/labels/{last}")),
                )],
            }
        };
        probe.transitions("siblings beside a map of keys", &[150, 300].map(siblings));
        // Unused pattern definitions, integer siblings and labels.
        let unused = |n: usize| {
            let mut schema = json!({"$defs":{}, "properties":{"labels":{"type":"object"}}});
            let mut ops = json!({"labels":{}});
            for i in 0..n {
                schema["$defs"][format!("d{i}")] = json!({"patternProperties":{"^":true}});
                schema["properties"][format!("p{i}")] = json!({"type":"integer"});
                ops[format!("p{i}")] = json!(1);
            }
            for i in 0..10 * n {
                ops["labels"][format!("l{i}")] = json!(1);
            }
            let last = format!("p{}", n - 1);
            ops[&last] = json!("bad");
            Sized {
                size: n,
                schema,
                cases: vec![(
                    Some(ops),
                    refused("TPL-105", &format!("/conduits/read/arguments/ops/{last}")),
                )],
            }
        };
        probe.transitions("unused patterns, siblings and labels", &[50, 100].map(unused));
    });
}

/// `levels` of `key` alternatives under the property `y`, each applying the level below twice,
/// down to `bottom`: 2^levels paths through 2 × levels references.
fn shared_alternatives(key: &str, levels: usize, bottom: Value) -> Value {
    let mut schema = json!({"type":"object","$defs":{"a0":bottom},
        "properties":{"y":{"$ref":format!("#/$defs/a{levels}")}}});
    for i in 1..=levels {
        let edge = json!({"$ref":format!("#/$defs/a{}",i-1)});
        schema["$defs"][format!("a{i}")] = json!({(key):[edge,edge]});
    }
    schema
}

/// An expression union under `y`: a number, or an operator object whose `args` are
/// expressions.
fn expression_union() -> Value {
    let operator = |op: &str| {
        json!({"type":"object","required":["op","args"],"additionalProperties":false,
            "properties":{"op":{"const":op},
                "args":{"type":"array","items":{"$ref":"#/$defs/expression"}}}})
    };
    json!({"type":"object","properties":{"y":{"$ref":"#/$defs/expression"}},
        "$defs":{"expression":{"oneOf":[{"type":"number"},operator("add"),operator("mul"),
            operator("neg")]}}})
}

/// An expression `depth` operators deep whose last argument is a string, which no branch takes.
fn wrong_leaf(depth: usize) -> Value {
    (0..depth).fold(json!("wrong"), |inner, _| json!({"op":"add","args":[1, inner]}))
}

/// A ladder under `y`: two definitions that each lead to both through the property `c`, and
/// each require a property no value here has.
fn ladder() -> Value {
    let step = |to: &str| json!({"properties":{"c":{"$ref":format!("#/$defs/{to}")}},"required":["zz"]});
    json!({"type":"object","properties":{"y":{"$ref":"#/$defs/n"}},"$defs":{
        "n":{"anyOf":[step("n"),step("m")]},"m":{"anyOf":[step("m"),step("n")]}}})
}

/// A value of `depth` nested objects under `c`.
fn nested(depth: usize) -> Value {
    (0..depth).fold(json!("y"), |inner, _| json!({"c": inner}))
}

/// Alternatives the validator discards are decided for their truth alone, so the work of a
/// failure under shared, recursive or nested alternatives is linear in their levels, directly
/// and through registration and installation, with and without a pending input beside the
/// failing value. Main collected every discarded branch's errors: directly, 3.1 s and 1.5 GB at
/// 20 levels of `anyOf`, a peak of 26 GB at 24, more than 60 s at 32, 2.1 s and 1.5 GB at 20
/// levels of `oneOf`, more than 2.5 GiB for a wrong leaf 12 operators deep and for a ladder 20
/// levels deep, and 8.6 s to give `mutual-wide` at width 16 a verdict.
#[test]
fn alternatives_take_bounded_work_on_every_shape() {
    on_small_stack(|| {
        let probe = Probe::new();
        let core = probe.core().to_owned();
        let env = probe.context.core_environment.clone();
        let at_y = refused("TPL-105", "/conduits/read/arguments/ops/y");
        // The direct check and the EvaluateSchema transition, each linear in the size.
        let direct = |what: &str, sized: &[(usize, Value, Value)]| {
            let (mut valid, mut evaluated) = (vec![], vec![]);
            for (size, schema, value) in sized {
                let (verdict, work) = counted(|| env.valid("core", schema, value, &core).unwrap());
                assert!(!verdict, "{size} {what}");
                valid.push((*size, work));
                growth(&format!("{what}, direct"), &valid);
                let input = Input::EvaluateSchema {
                    environment: env.clone(),
                    scope: "core".into(),
                    schema: schema.clone(),
                    value: value.clone(),
                    mode: "output".into(),
                };
                let (t, work) = probe.counted(&probe.state, input);
                assert_eq!(t.reply["valid"], false, "{size} {what}");
                evaluated.push((*size, work));
                growth(&format!("{what}, EvaluateSchema"), &evaluated);
            }
            linear(&format!("{what}, direct"), &valid);
            linear(&format!("{what}, EvaluateSchema"), &evaluated);
        };
        let value = json!({"x":null,"y":1});
        for (what, key, levels, bottom) in [
            ("levels of anyOf to false", "anyOf", vec![20, 21, 24, 32], json!(false)),
            ("levels of anyOf to a string", "anyOf", vec![16, 17, 32], json!({"type":"string"})),
            ("levels of oneOf to false", "oneOf", vec![20, 21, 40], json!(false)),
        ] {
            let sized: Vec<_> = levels
                .iter()
                .map(|&n| (n, shared_alternatives(key, n, bottom.clone()), value.clone()))
                .collect();
            direct(what, &sized);
            probe.transitions(
                what,
                &sized
                    .into_iter()
                    .map(|(size, schema, value)| Sized {
                        size,
                        schema,
                        cases: vec![(None, None), (Some(value), at_y.clone())],
                    })
                    .collect::<Vec<_>>(),
            );
        }
        let union = expression_union();
        direct(
            "a wrong leaf operators deep",
            &[12, 13, 16, 64].map(|depth| (depth, union.clone(), json!({"y":wrong_leaf(depth)}))),
        );
        // A document holds at most 128 levels of nesting (SUB-011): two per operator.
        probe.transitions(
            "a wrong leaf operators deep",
            &[8, 9, 16].map(|depth| Sized {
                size: depth,
                schema: union.clone(),
                cases: vec![(None, None), (Some(json!({"y":wrong_leaf(depth)})), at_y.clone())],
            }),
        );
        let ladders = [20, 21, 24, 40].map(|depth| (depth, ladder(), json!({"y":nested(depth)})));
        direct("a ladder levels deep", &ladders);
        probe.transitions(
            "a ladder levels deep",
            &ladders.map(|(depth, schema, value)| Sized {
                size: depth,
                schema,
                cases: vec![(None, None), (Some(value), at_y.clone())],
            }),
        );
        // A same-location cycle has no verdict: every path refuses it, naming the rule.
        let mut refusing = vec![];
        for width in [8, 16] {
            let mutual = mutual_wide_of(width);
            let (refused, work) = counted(|| env.valid("core", &mutual, &json!({"x":null}), &core));
            assert!(refused.unwrap_err().contains("SUB-005"));
            refusing.push((width, work));
            growth("mutual-wide, direct", &refusing);
        }
        linear("mutual-wide, direct", &refusing);
        probe.transitions(
            "mutual-wide",
            &[8, 16].map(|width| Sized {
                size: width,
                schema: mutual_wide_of(width),
                cases: vec![(Some(json!({"x":null})), refused("SUB-005", "/$ref"))],
            }),
        );
    });
}

/// `levels` of a shared `allOf` under `y`, each applying the level below twice, down to
/// `bottom`, and a second such chain whose levels each apply both chains, when `crossed`.
fn shared_all_of(levels: usize, bottom: &Value, crossed: bool) -> Value {
    let mut schema = json!({"type":"object","$defs":{"a0":bottom,"b0":bottom},
        "properties":{"y":{"$ref":format!("#/$defs/a{levels}")}}});
    schema["$defs"]["b0"]["properties"] = json!({"b":true});
    for i in 1..=levels {
        let a = json!({"$ref":format!("#/$defs/a{}",i-1)});
        let b = json!({"$ref":format!("#/$defs/b{}",i-1)});
        if crossed {
            schema["$defs"][format!("a{i}")] = json!({"allOf":[a,b]});
            schema["$defs"][format!("b{i}")] = json!({"allOf":[b,a]});
        } else {
            schema["$defs"][format!("a{i}")] = json!({"allOf":[a,a]});
        }
    }
    schema
}

/// The first error under a shared `allOf` that ends in an object the value fails through an
/// unexpected name or a lone `required` beside `additionalProperties: false`. The previous pin
/// reported such an object's failures in its own order, which the provider's whole stream of
/// errors gives only once per path: 2^levels copies. Only the failing object is checked again,
/// so the controller receives the same few errors at every depth, and its work is linear in the
/// levels, directly, at admission of a default, and through registration and installation with
/// and without a pending input. The stream took 1.9 s at 20 levels and 9.3 s at 22.
#[test]
fn a_shared_all_of_reports_its_first_failure_in_linear_work() {
    on_small_stack(|| {
        let probe = Probe::new();
        let env = probe.context.core_environment.clone();
        let core = probe.core().to_owned();
        let levels = [20, 40, 80];
        let at_y = refused("TPL-105", "/conduits/read/arguments/ops/y");
        for (bottom, y, crossed) in [
            (json!({"additionalProperties":false}), json!({"z":1}), false),
            (json!({"properties":{"a":true},"additionalProperties":false}), json!({"z":1}), false),
            (
                json!({"properties":{"a":true},"required":["a"],"additionalProperties":false}),
                json!({}),
                false,
            ),
            (json!({"properties":{"a":true},"additionalProperties":false}), json!({"z":1}), true),
        ] {
            let what = format!("levels of allOf to {bottom}, crossed {crossed}, y {y}");
            let value = json!({"x":null,"y":y});
            let (mut direct, mut defaults, mut sized) = (vec![], vec![], vec![]);
            for n in levels {
                let schema = shared_all_of(n, &bottom, crossed);
                let (valid, work) = counted(|| env.valid("core", &schema, &value, &core).unwrap());
                assert!(!valid, "{n} {what}");
                direct.push((n, work));
                growth(&format!("{what}, direct"), &direct);
                // SCH-019: a default the schema refuses, reported at its own position.
                let mut defaulted = schema.clone();
                defaulted["properties"]["y"]["default"] = y.clone();
                let (t, work) = probe.authored(&defaulted);
                let d = &t.reply["diagnostics"][0];
                assert_eq!(d["ruleId"], "SCH-019", "{n} {what}: {d}");
                assert!(work.errors <= 8, "{n} {what}: {} errors received", work.errors);
                defaults.push((n, work));
                growth(&format!("{what}, a default, CheckAuthored"), &defaults);
                sized.push(Sized {
                    size: n,
                    schema,
                    cases: vec![(None, None)],
                });
            }
            linear(&format!("{what}, direct"), &direct);
            linear(&format!("{what}, a default, CheckAuthored"), &defaults);
            for install in [false, true] {
                for late in [false, true] {
                    let mut measured = vec![];
                    for s in &sized {
                        let (before, t, work) =
                            probe.submit(&s.schema, Some(&value), late, install);
                        let name = format!("{} {what}, install {install}, late {late}", s.size);
                        expect_outcome(&name, &before, &t, &at_y);
                        // The first error and the failing object's own: never one per path.
                        assert!(work.errors <= 8, "{name}: {} errors received", work.errors);
                        measured.push((s.size, work));
                        growth(&format!("{what}, install {install}, late {late}"), &measured);
                    }
                    linear(&format!("{what}, install {install}, late {late}"), &measured);
                }
            }
            probe.transitions(&what, &sized);
        }
    });
}

/// `levels` closed objects nested through `c`, a chain of `links` references between each object
/// and the next, and `{"type":"string"}` at the bottom, which the value's 5 fails. With `extra`,
/// each object of the value also holds `a`, which sorts before `c` and is not declared: the
/// provider's first error is then that name at the top, while the previous pin's is the bottom's,
/// below a moved error at every level.
fn closed_levels(levels: usize, links: usize, extra: bool) -> (Value, Value) {
    let mut schema = json!({"type":"object","properties":{"y":{"$ref":"#/$defs/l0"}},"$defs":{}});
    for k in 0..levels {
        schema["$defs"][format!("l{k}")] = json!({"type":"object",
            "properties":{"c":{"$ref":format!("#/$defs/k{k}_{links}")}},"additionalProperties":false});
        schema["$defs"][format!("k{k}_0")] = if k + 1 == levels {
            json!({"type":"string"})
        } else {
            json!({"$ref":format!("#/$defs/l{}", k + 1)})
        };
        for j in 1..=links {
            schema["$defs"][format!("k{k}_{j}")] =
                json!({"$ref":format!("#/$defs/k{k}_{}", j - 1)});
        }
    }
    let mut value = json!(5);
    for _ in 0..levels {
        value = if extra {
            json!({"a":1,"c":value})
        } else {
            json!({"c":value})
        };
    }
    (schema, json!({"x":null,"y":value}))
}

/// `levels` closed objects nested through `c`, each with `width` declared properties beside it
/// and no chain, and the value's unexpected `a` at every level.
fn wide_levels(levels: usize, width: usize) -> (Value, Value) {
    let mut schema = json!({"type":"object","properties":{"y":{"$ref":"#/$defs/l0"}},"$defs":{}});
    for k in 0..levels {
        let mut properties = json!({});
        for p in 0..width {
            properties[format!("p{p}")] =
                json!({"type":"object","properties":{"q":{"type":"integer","minimum":p}}});
        }
        properties["c"] = if k + 1 == levels {
            json!({"type":"string"})
        } else {
            json!({"$ref":format!("#/$defs/l{}", k + 1)})
        };
        schema["$defs"][format!("l{k}")] =
            json!({"type":"object","properties":properties,"additionalProperties":false});
    }
    let mut value = json!(5);
    for _ in 0..levels {
        value = json!({"a":1,"c":value});
    }
    (schema, json!({"x":null,"y":value}))
}

/// A first error moved at every level of the value (invariant M): each level's object holds an
/// unexpected name before its failing member, so the previous pin's first error is the bottom's,
/// found by settling one level after another. The settling checks are compiled once, so the
/// compiles do not grow with the value's depth and every other count grows linearly with it,
/// through registration and installation, with and without a pending input. Each level compiled
/// the schema below it again before: 6,463 compiled positions at 20 levels of 25 links and
/// 24,123 at 40.
#[test]
fn a_first_error_moved_at_every_level_takes_linear_work() {
    on_small_stack(|| {
        let probe = Probe::new();
        type Shape = fn(usize) -> (Value, Value);
        let shapes: [(&str, Shape); 2] = [
            ("levels 25 links apart", |levels| closed_levels(levels, 25, true)),
            ("levels of 20 declared properties", |levels| wide_levels(levels, 20)),
        ];
        for (what, shape) in shapes {
            for install in [false, true] {
                for late in [false, true] {
                    let name = format!("{what}, install {install}, late {late}");
                    let mut measured: Vec<(usize, Work)> = vec![];
                    for levels in [20, 40, 80] {
                        let (schema, value) = shape(levels);
                        let (before, t, work) = probe.submit(&schema, Some(&value), late, install);
                        let at = format!("/conduits/read/arguments/ops/y{}", "/c".repeat(levels));
                        expect_outcome(&format!("{levels} {name}"), &before, &t, &refused("TPL-105", &at));
                        if let Some(&(_, first)) = measured.first() {
                            assert_eq!(work.compiles, first.compiles, "{levels} {name}: compiles grew");
                        }
                        measured.push((levels, work));
                        growth(&name, &measured);
                    }
                    linear(&name, &measured);
                }
            }
        }
    });
}

/// `levels` of `level` over `bottom`, the re-check's shapes: shared combinators of every kind
/// whose bottom fails through an unexpected name or a lone `required`, with two controls.
fn combined_levels(levels: usize, bottom: &Value, level: &dyn Fn(Value) -> Value) -> Value {
    let mut schema = json!({"type":"object","$defs":{"a0":bottom},
        "properties":{"y":{"$ref":format!("#/$defs/a{levels}")}}});
    for i in 1..=levels {
        let e = json!({"$ref":format!("#/$defs/a{}",i-1)});
        schema["$defs"][format!("a{i}")] = level(e);
    }
    schema
}

/// Ten kinds of shared level over five bottoms at 20, 40 and 80 levels: the first error is the
/// same at every depth, a few errors are received, and the work is linear in the levels.
#[test]
fn first_errors_under_shared_combinators_take_linear_work() {
    on_small_stack(|| {
        let probe = Probe::new();
        let bottoms = [
            (json!({"additionalProperties":false}), json!({"z":1})),
            (json!({"properties":{"a":true},"additionalProperties":false}), json!({"z":1})),
            (json!({"properties":{"a":true},"required":["a"],"additionalProperties":false}), json!({})),
            (json!(false), json!({"z":1})),
            (json!({"minimum":5}), json!(1)),
        ];
        type Level = fn(Value) -> Value;
        let kinds: [(&str, Level); 10] = [
            ("allOf[e,e]", |e| json!({"allOf":[e,e]})),
            ("allOf[anyOf[e,e],anyOf[e,null]]", |e| {
                json!({"allOf":[{"anyOf":[e,e]},{"anyOf":[e,{"type":"null"}]}]})
            }),
            ("anyOf[allOf[e,e],string]", |e| json!({"anyOf":[{"allOf":[e,e]},{"type":"string"}]})),
            ("oneOf[allOf[e,e],string]", |e| json!({"oneOf":[{"allOf":[e,e]},{"type":"string"}]})),
            ("allOf[e,oneOf[e,null]]", |e| json!({"allOf":[e,{"oneOf":[e,{"type":"null"}]}]})),
            ("oneOf[e,e]", |e| json!({"oneOf":[e,e]})),
            ("if object then allOf[e,e]", |e| {
                json!({"if":{"type":"object"},"then":{"allOf":[e,e]}})
            }),
            ("dependentSchemas z allOf[e,e]", |e| {
                json!({"dependentSchemas":{"z":{"allOf":[e,e]}},"allOf":[e]})
            }),
            ("$ref e beside allOf[e]", |e| json!({"$ref":e["$ref"],"allOf":[e]})),
            ("not not allOf[e,e]", |e| json!({"not":{"not":{"allOf":[e,e]}}})),
        ];
        for (kind, level) in kinds {
            for (bottom, y) in &bottoms {
                let what = format!("{kind} to {bottom}, y {y}");
                let mut measured = vec![];
                let mut first: Option<Value> = None;
                for levels in [20, 40, 80] {
                    let schema = combined_levels(levels, bottom, &level);
                    let (_, t, work) = probe.submit(&schema, Some(&json!({"x":null,"y":y})), false, false);
                    let d = &t.reply["diagnostics"][0];
                    assert_eq!(t.reply["accepted"], false, "{levels} {what}: {}", t.reply);
                    let shown = json!([d["ruleId"], located(d)]);
                    assert_eq!(*first.get_or_insert_with(|| shown.clone()), shown, "{levels} {what}");
                    assert!(work.errors <= 8, "{levels} {what}: {} errors received", work.errors);
                    measured.push((levels, work));
                    growth(&what, &measured);
                }
                linear(&what, &measured);
            }
        }
    });
}

/// Legal recursion through a property with a shared `allOf` at each level of the value: the
/// first error's work grows linearly with the depth, on registration with a literal and on
/// installation with a pending input.
#[test]
fn cycles_through_shared_all_of_take_linear_work() {
    on_small_stack(|| {
        let probe = Probe::new();
        let nested = |depth: usize, bottom: Value, each: &dyn Fn(Value) -> Value| {
            (0..depth).fold(bottom, |inner, _| each(inner))
        };
        type Shape = Box<dyn Fn(usize) -> Value>;
        let shapes: Vec<(&str, Value, Shape)> = vec![
            (
                "p closed over c, an extra name at the bottom",
                json!({"type":"object","properties":{"y":{"$ref":"#/$defs/n"}},"$defs":{
                    "n":{"allOf":[{"$ref":"#/$defs/p"},{"$ref":"#/$defs/p"}]},
                    "p":{"type":"object","properties":{"c":{"$ref":"#/$defs/n"}},"additionalProperties":false}}}),
                Box::new(move |d| nested(d, json!({"z":1}), &|i| json!({"c":i}))),
            ),
            (
                "p with a lone required q, q missing at the bottom",
                json!({"type":"object","properties":{"y":{"$ref":"#/$defs/n"}},"$defs":{
                    "n":{"allOf":[{"$ref":"#/$defs/p"},{"$ref":"#/$defs/p"}]},
                    "p":{"type":"object","properties":{"c":{"$ref":"#/$defs/n"},"q":true},
                        "required":["q"],"additionalProperties":false}}}),
                Box::new(move |d| nested(d, json!({}), &|i| json!({"q":1,"c":i}))),
            ),
            (
                "p closed, an extra name before c at every level",
                json!({"type":"object","properties":{"y":{"$ref":"#/$defs/n"}},"$defs":{
                    "n":{"allOf":[{"$ref":"#/$defs/p"},{"$ref":"#/$defs/p"}]},
                    "p":{"type":"object","properties":{"c":{"$ref":"#/$defs/n"}},"additionalProperties":false}}}),
                Box::new(move |d| nested(d, json!({"a":1,"c":5}), &|i| json!({"a":1,"c":i}))),
            ),
            (
                "n = allOf[p,q], crossing",
                json!({"type":"object","properties":{"y":{"$ref":"#/$defs/n"}},"$defs":{
                    "n":{"allOf":[{"$ref":"#/$defs/p"},{"$ref":"#/$defs/q"}]},
                    "p":{"type":"object","properties":{"c":{"$ref":"#/$defs/n"}},"additionalProperties":false},
                    "q":{"type":"object","properties":{"c":{"allOf":[{"$ref":"#/$defs/n"},{"$ref":"#/$defs/p"}]}},
                        "additionalProperties":false}}}),
                Box::new(move |d| nested(d, json!({"z":1}), &|i| json!({"c":i}))),
            ),
        ];
        for (what, schema, value) in &shapes {
            for (late, install) in [(false, false), (true, true)] {
                let name = format!("{what}, install {install}, late {late}");
                let mut measured = vec![];
                for depth in [20, 40, 80] {
                    let ops = json!({"x":null,"y":value(depth)});
                    let (before, t, work) = probe.submit(schema, Some(&ops), late, install);
                    let at_y = refused("TPL-105", "/conduits/read/arguments/ops/y");
                    expect_outcome(&format!("{depth} {name}"), &before, &t, &at_y);
                    measured.push((depth, work));
                    growth(&name, &measured);
                }
                linear(&name, &measured);
            }
        }
    });
}

/// Pattern-name matching under shared `allOf` levels visits each pair of a schema position and
/// a value once: one more level adds a constant to the work. Without that, 14, 15 and 16
/// levels took 98,678, 197,006 and 393,638 steps.
#[test]
fn pattern_names_under_shared_all_of_are_matched_once_per_position() {
    on_small_stack(|| {
        let probe = Probe::new();
        let env = probe.context.core_environment.clone();
        let core = probe.core().to_owned();
        let bottom = json!({"type":"object","patternProperties":{"^k":{"type":"integer"}}});
        let value = json!({"x":null,"y":{"k1":1,"k2":"bad"}});
        let (mut direct, mut sized) = (vec![], vec![]);
        for levels in [14, 15, 16] {
            let schema = shared_all_of(levels, &bottom, false);
            let (valid, work) = counted(|| env.valid("core", &schema, &value, &core).unwrap());
            assert!(!valid, "{levels} levels");
            direct.push((levels, work));
            growth("pattern properties under shared allOf, direct", &direct);
            sized.push(Sized {
                size: levels,
                schema,
                cases: vec![(
                    Some(value.clone()),
                    refused("TPL-105", "/conduits/read/arguments/ops/y/k2"),
                )],
            });
        }
        linear("pattern properties under shared allOf, direct", &direct);
        probe.transitions("pattern properties under shared allOf", &sized);
    });
}

/// A chain whose links each hold more than a reference: `hops` links at one value location.
fn sibling_chain(hops: usize) -> Value {
    let mut schema = json!({"type":"object","properties":{"y":{"$ref":format!("#/$defs/h{hops}")}},
        "$defs":{"h0":{"type":"string"}}});
    for i in 1..=hops {
        schema["$defs"][format!("h{i}")] =
            json!({"$ref":format!("#/$defs/h{}", i - 1),"type":["string","integer"]});
    }
    schema
}

/// Recursion over values and schemas never exhausts the provider's real 2 MiB stack (invariant
/// M, DL10). References that hold nothing else are followed to the end of their chain once, so
/// 100 levels of 100 links (which aborted registration and installation before) and 1,000 levels
/// of 10 are checked directly, and 1,100 levels, which would enter more than 2,048 schema
/// positions one inside another, are refused under SUB-011 before the provider descends.
/// Through registration and installation, with and without a pending input, 100 levels are
/// checked, a value nested 1,000 levels deep is refused under SUB-011 for its nesting as
/// before, and chains of 3,000 and 20,000 links that each hold more than a reference are
/// refused under SUB-011 for the schema nesting their value would enter, where the provider's
/// recursion through 20,000 would exhaust the stack; nothing is kept or sent.
#[test]
fn deep_values_and_long_chains_never_exhaust_the_stack() {
    on_small_stack(|| {
        let probe = Probe::new();
        let env = probe.context.core_environment.clone();
        let core = probe.core().to_owned();
        for (levels, links) in [(100, 100), (1_000, 10), (1_100, 1)] {
            let (schema, value) = closed_levels(levels, links, false);
            let direct = env.valid("core", &schema, &value, &core);
            if levels <= 1_000 {
                assert_eq!(direct, Ok(false), "{levels} levels of {links} links");
            } else {
                let refusal = direct.expect_err("1,100 levels are refused");
                for words in ["SUB-011", "2048", "DL10"] {
                    assert!(refusal.contains(words), "{levels} levels: {refusal}");
                }
                continue;
            }
            for install in [false, true] {
                for late in [false, true] {
                    let what = format!("{levels} levels of {links} links, install {install}, late {late}");
                    let (before, t, _) = probe.submit(&schema, Some(&value), late, install);
                    let outcome = if levels <= 100 {
                        let at = format!("/conduits/read/arguments/ops/y{}", "/c".repeat(levels));
                        refused("TPL-105", &at)
                    } else {
                        refused("SUB-011", "/conduits/read/arguments/ops")
                    };
                    expect_outcome(&what, &before, &t, &outcome);
                }
            }
        }
        // Both sides of the limit, directly: the chain's links, the schema's root, `y` and the
        // reference that enters the schema count one each.
        for (hops, within) in [(2_044, true), (2_045, false)] {
            let schema = sibling_chain(hops);
            let checked = env.valid("core", &schema, &json!({"y":"s"}), &core);
            if within {
                assert_eq!(checked, Ok(true), "{hops} links");
            } else {
                let refusal = checked.expect_err("over the limit");
                assert!(refusal.starts_with("SUB-011"), "{hops} links: {refusal}");
            }
        }
        // Through registration and installation, a value two levels deep that passes every
        // link but the last, so a check walks the whole chain.
        for (hops, outcome) in [
            (1_000, refused("TPL-105", "/conduits/read/arguments/ops/y")),
            (3_000, refused("SUB-011", "/conduits/read/arguments/ops")),
        ] {
            let schema = sibling_chain(hops);
            for install in [false, true] {
                for late in [false, true] {
                    let what = format!("{hops} links, install {install}, late {late}");
                    let ops = json!({"x":null,"y":5});
                    let (before, t, _) = probe.submit(&schema, Some(&ops), late, install);
                    expect_outcome(&what, &before, &t, &outcome);
                    if install && outcome.as_ref().is_some_and(|(rule, _)| *rule == "SUB-011") {
                        assert_eq!(t.reply["reason"], "invalid", "{what}: {}", t.reply);
                    }
                }
            }
        }
        // 20,000 such links: the provider's recursion would exhaust the stack here.
        let schema = sibling_chain(20_000);
        let ops = json!({"x":null,"y":5});
        let (before, t, _) = probe.submit(&schema, Some(&ops), false, false);
        let refusal = refused("SUB-011", "/conduits/read/arguments/ops");
        expect_outcome("20,000 links", &before, &t, &refusal);
    });
}

/// The allocations made on this thread. This test binary's allocator counts each request before
/// it passes it to the system's, so that a test can bound the copies of a value, which no work
/// count sees.
mod allocations {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;

    thread_local! {
        static MADE: Cell<u64> = const { Cell::new(0) };
    }

    /// The system allocator, counting the allocations and reallocations it is asked for.
    struct Counting;

    fn count() {
        // A thread being torn down has no cell left: what it allocates then is not counted.
        let _ = MADE.try_with(|made| made.set(made.get() + 1));
    }

    // SAFETY: each call goes to the system allocator unchanged. Counting touches only a
    // thread-local cell with a constant initializer, which allocates nothing.
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            count();
            // SAFETY: the caller keeps `GlobalAlloc::alloc`'s contract, which is the system's.
            unsafe { System.alloc(layout) }
        }
        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            count();
            // SAFETY: as for `alloc`.
            unsafe { System.alloc_zeroed(layout) }
        }
        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            count();
            // SAFETY: `ptr` was allocated by this allocator, which is the system's.
            unsafe { System.realloc(ptr, layout, new_size) }
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            // SAFETY: as for `realloc`.
            unsafe { System.dealloc(ptr, layout) }
        }
    }

    #[global_allocator]
    static COUNTING: Counting = Counting;

    /// `run`'s result and the allocations it made on this thread.
    pub(super) fn counted<T>(run: impl FnOnce() -> T) -> (T, u64) {
        let before = MADE.get();
        let result = run();
        (result, MADE.get() - before)
    }
}

/// `closed_levels` with no links: an unexpected `a` at every level, and at the bottom a declared
/// `b` holding `strings` strings, which no check descends into.
fn closed_levels_over_strings(levels: usize, strings: usize) -> (Value, Value) {
    let (mut schema, mut value) = closed_levels(levels, 0, true);
    schema["$defs"][format!("l{}", levels - 1)]["properties"]["b"] = json!({"type":"array"});
    let mut bottom = &mut value["y"];
    for _ in 1..levels {
        bottom = &mut bottom["c"];
    }
    bottom["b"] = (0..strings).map(|i| json!(format!("s{i}"))).collect();
    (schema, value)
}

/// A first error moved at every level of the value is settled with the moved object copied once
/// (invariant M): each level below is moved out of that copy, and into each settling check and
/// back, never copied again. So the allocations of registration and installation, with and
/// without a pending input, grow linearly with the levels when the strings at the bottom grow
/// with them too. A level copied again copies the strings below it, and the allocations grow with
/// the square of the levels.
#[test]
fn a_moved_first_error_copies_the_value_once() {
    on_small_stack(|| {
        let probe = Probe::new();
        let transition = |levels: usize, late: bool, install: bool| {
            let (schema, value) = closed_levels_over_strings(levels, 400 * levels);
            let (state, input) =
                submission(&probe.state, &probe.context, &schema, Some(&value), late, install);
            let (t, made) =
                allocations::counted(|| step(&state, input, &probe.context).unwrap());
            let at = format!("/conduits/read/arguments/ops/y{}", "/c".repeat(levels));
            let what = format!("{levels} levels, install {install}, late {late}");
            expect_outcome(&what, &state, &t, &refused("TPL-105", &at));
            made
        };
        for install in [false, true] {
            for late in [false, true] {
                // Whatever a first transition of its kind prepares once is not counted.
                transition(10, late, install);
                let what = format!("strings at the bottom, install {install}, late {late}");
                let mut measured: Vec<(usize, u64)> = vec![];
                for levels in [25, 50, 100] {
                    let made = transition(levels, late, install);
                    if let Some(&(small, before)) = measured.last() {
                        eprintln!("allocations: {what}: {before} at {small}, {made} at {levels}");
                        assert!(
                            4 * made * small as u64 <= 5 * before * levels as u64,
                            "{what}: allocations grew from {before} at {small} levels to {made} \
                             at {levels}"
                        );
                    }
                    measured.push((levels, made));
                }
            }
        }
    });
}

/// The model account pointer crosses `alternatives` branches that each apply one
/// shared object. Its pattern selects a reference to a string schema.
fn login_through_alternatives(alternatives: usize, core: &str) -> Value {
    json!({"type":"object","required":["login"],
        "properties":{"login":{"anyOf":vec![json!({"$ref":"#/$defs/holder"}); alternatives]}},
        "$defs":{"holder":{"type":"object","required":["account"],
            "patternProperties":{"^acc":{"$ref":format!("{core}#name.v1")}}}}})
}

/// The binding walk of a login place compiles each pattern once, however many alternatives
/// reach it (DL10 lets one pattern's program take 10 MiB): registering the Type compiles no more
/// patterns through 100 alternatives than through 50, and its work grows linearly with them. A
/// walk that compiled the pattern for each alternative it visited compiled one more per
/// alternative.
#[test]
fn a_binding_walk_compiles_each_pattern_once() {
    on_small_stack(|| {
        let probe = Probe::new();
        let core = probe.core().to_owned();
        let what = "a model account pointer through alternatives";
        let mut invalid = login_through_alternatives(1, &core);
        invalid["$defs"]["holder"]["patternProperties"]["^acc"] = json!({"type":"integer"});
        let (t, _) = probe.logged_in(&invalid, "/login/account");
        assert_eq!(t.reply["diagnostics"][0]["ruleId"], "LGN-001");
        let mut measured: Vec<(usize, Work)> = vec![];
        for alternatives in [50, 100] {
            let schema = login_through_alternatives(alternatives, &core);
            let (t, work) = probe.logged_in(&schema, "/login/account");
            let name = format!("{alternatives} alternatives");
            assert_eq!(t.reply["accepted"], true, "{name}: {}", abbreviated(&t.reply, 600));
            if let Some(&(_, first)) = measured.first() {
                assert_eq!(
                    work.pattern_compiles, first.pattern_compiles,
                    "{name}: pattern compiles grew"
                );
            }
            measured.push((alternatives, work));
            growth(what, &measured);
        }
        linear(what, &measured);
    });
}

/// A branch whose truth expansion decides, under `peer`: a chain of `links` references that hold
/// nothing else, ending in a reference contract beside the `not` of an integer with `names`
/// declared properties, which a name satisfies. Admission walks an end's own declared properties
/// once per link of a chain to it, a cost apart from expansion's, so they stand under `not`,
/// which the provider compiles and that walk does not enter.
fn chained_branch(links: usize, names: usize, reference: &Value) -> Value {
    let properties: serde_json::Map<_, _> = (0..names)
        .map(|i| (format!("p{i}"), json!({"type":"integer"})))
        .collect();
    let mut end = reference.clone();
    end["not"] = json!({"type":"integer","properties":properties});
    let mut schema = json!({"type":"object",
        "properties":{"peer":{"anyOf":[{"$ref":format!("#/$defs/k{links}")},{"type":"null"}]}},
        "$defs":{"k0":end}});
    for j in 1..=links {
        schema["$defs"][format!("k{j}")] = json!({"$ref":format!("#/$defs/k{}", j - 1)});
    }
    schema
}

/// Reference expansion decides each schema of a chain once, and a link's decided truth stands in
/// for the end of the chain, which its reference names once the chain is followed to its end.
/// No link compiles the end again, so with n links to an end beside n properties the positions
/// compiled grow linearly with n, and the name the branch leads to is resolved. A link that
/// compiled the end again grew them with the square of n.
#[test]
fn reference_expansion_compiles_a_chain_end_once() {
    on_small_stack(|| {
        let probe = Probe::new();
        let core = probe.core().to_owned();
        let reference = json!({"$ref":format!("{core}#pool-reference.v1")});
        let what = "a branch through links to a reference beside properties";
        let mut measured = vec![];
        for n in [50, 100, 200] {
            let schema = chained_branch(n, n, &reference);
            // The branch holds: the walk reaches the reference and reports the absent Pool.
            let (t, _) = probe.configured(&schema, &json!({"peer":"nowhere"}));
            let unresolved = t.reply["diagnostics"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|d| d["ruleId"] == "OBJ-008")
                .count();
            assert_eq!(unresolved, 1, "{n}: {}", abbreviated(&t.reply, 600));
            let (t, work) = probe.configured(&schema, &json!({"peer":"core"}));
            assert_eq!(t.reply["accepted"], true, "{n}: {}", abbreviated(&t.reply, 600));
            measured.push((n, work));
            growth(what, &measured);
        }
        linear(what, &measured);
    });
}

/// `levels` alternatives nested through `c`, each leading to a reference beside `width`
/// declared properties: registration's expansion decides one branch at every level of the value.
fn rc2_expansion_levels(levels: usize, width: usize, core: &str) -> (Value, Value) {
    let mut schema =
        json!({"type":"object","properties":{"peer":{"$ref":"#/$defs/l0"}},"$defs":{}});
    for k in 0..levels {
        let mut properties = json!({"r":{"$ref":format!("{core}#pool-reference.v1")}});
        for p in 0..width {
            properties[format!("p{p}")] =
                json!({"type":"object","properties":{"q":{"type":"integer","minimum":p}}});
        }
        if k + 1 < levels {
            properties["c"] = json!({"$ref":format!("#/$defs/l{}", k + 1)});
        }
        schema["$defs"][format!("l{k}")] =
            json!({"anyOf":[{"type":"object","properties":properties},{"type":"null"}]});
    }
    let mut value = json!({"r":"core"});
    for _ in 1..levels {
        value = json!({"r":"core","c":value});
    }
    (schema, json!({"peer":value}))
}

/// A passing branch at each level has to resolve its own Pool. The pattern of the held
/// name contract must run once per name, even when the parent also needs the child's truth.
#[test]
fn probe_rc2_expansion_per_level() {
    on_small_stack(|| {
        let probe = Probe::new();
        for width in [0, 20] {
            let mut measured = vec![];
            for levels in [20, 40, 80] {
                let (schema, mut config) = rc2_expansion_levels(levels, width, probe.core());
                let (t, work) = probe.configured(&schema, &config);
                assert_eq!(t.reply["accepted"], true, "{}", abbreviated(&t.reply, 600));
                assert_eq!(work.matches, levels as u64);
                measured.push((levels, work));
                growth("expansion at every level", &measured);
                config
                    .pointer_mut(&format!("/peer{}/r", "/c".repeat(levels - 1)))
                    .unwrap()
                    .clone_from(&json!("nowhere"));
                let (t, _) = probe.configured(&schema, &config);
                assert_eq!(
                    t.reply["diagnostics"][0]["ruleId"],
                    "OBJ-008",
                    "{}",
                    abbreviated(&t.reply, 600)
                );
            }
            linear("expansion at every level", &measured);
        }
    });
}

#[test]
fn admission_shares_a_wide_chain_end() {
    on_small_stack(|| {
        let probe = Probe::new();
        let mut measured = vec![];
        for n in [100, 200, 400, 1_000] {
            let properties: serde_json::Map<_, _> = (0..n)
                .map(|i| (format!("p{i}"), json!({"type":"integer"})))
                .collect();
            let end = json!({"allOf":[{"$ref":format!("{}#name.v1",probe.core())},{"properties":properties}]});
            let (t, work) = probe.authored(&chain(n, end));
            assert_eq!(t.reply["accepted"], true, "{}", abbreviated(&t.reply, 600));
            measured.push((n, work));
            growth("links to a wide end", &measured);
        }
    });
}

fn defaults_past_the_limit(install: bool) {
    let probe = Probe::new();
    for (links, all) in [(3_000, false), (1_100, true), (20_000, false)] {
        let mut schema = sibling_chain(links);
        if all {
            for i in 1..=links {
                schema["$defs"][format!("h{i}")] =
                    json!({"allOf":[{"$ref":format!("#/$defs/h{}",i-1)}]});
            }
        }
        for beside in [false, true] {
            let (mut state, input) =
                submission(&probe.state, &probe.context, &schema, None, false, false);
            let Input::RegisterProject {
                mut project,
                builtin,
                evidence,
                request,
                snapshots,
            } = input
            else {
                unreachable!()
            };
            let ops = &mut project.documents[0]["spec"]["inputs"]["ops"];
            let site = if beside {
                ops["default"] = json!({"y":5});
                "/inputs/ops/default"
            } else {
                ops["schema"]["properties"]["y"]["default"] = json!(5);
                if !install {
                    let (t, _) = probe.authored(&ops["schema"]);
                    let d = &t.reply["diagnostics"][0];
                    assert_eq!(d["ruleId"], "SUB-011", "{d}");
                    assert_eq!(located(d), "/spec/properties/y/default");
                }
                "/inputs/ops/schema/properties/y/default"
            };
            let input = if install {
                state = State::default();
                archive_input(builtin, project.documents)
            } else {
                Input::RegisterProject {
                    project,
                    builtin,
                    evidence,
                    request,
                    snapshots,
                }
            };
            let (t, _) = probe.counted(&state, input);
            expect_outcome(
                &format!("{links} links at {site}"),
                &state,
                &t,
                &refused("SUB-011", site),
            );
            assert!(
                t.reply["diagnostics"][0]["message"]["text"]
                    .as_str()
                    .unwrap()
                    .contains("2048")
            );
            if install {
                assert_eq!(t.reply["reason"], "invalid");
                assert!(t.decisions.iter().any(|d| {
                    d.action == "reject-archive"
                        && ["PKG-023", "SUB-011"]
                            .iter()
                            .all(|r| d.promises.iter().any(|p| p == r))
                }));
            }
        }
    }
}

#[test]
fn register_project_locates_defaults_past_the_limit() {
    on_small_stack(|| defaults_past_the_limit(false));
}

#[test]
fn install_archive_locates_defaults_past_the_limit() {
    on_small_stack(|| defaults_past_the_limit(true));
}

#[test]
fn registration_reports_the_schema_limit_at_the_requirement_argument() {
    let (state, context) = started();
    let builtin = context.builtin.clone().unwrap();
    let api = builtin.documents[0]["apiVersion"].clone();
    // A literal argument reaches check_fault without an installation value or a default.
    // With 2,045 links, checking this otherwise valid string enters 2,049 schema positions.
    let documents = vec![
        json!({"apiVersion":api,"kind":"Requirement","metadata":{"name":"rule.v1"},
            "spec":{"inputs":{"policy":{"schema":sibling_chain(2_045)}}}}),
        json!({"apiVersion":api,"kind":"Conduit","metadata":{"name":"read"},
            "spec":{"protocol":"mcp","operations":[format!("{}#inspect.v1",context.core_package)],
                "requirements":{"limit":{"requirement":"#rule.v1","arguments":{"policy":{"y":"s"}}}}}}),
    ];
    let mut input = project_input(&context, builtin, documents);
    if let Input::RegisterProject { project, .. } = &mut input {
        project.manifest = Some(json!({"apiVersion":api,"address":"example.org/test/grants"}));
    }
    let t = step(&state, input, &context).unwrap();
    expect_outcome(
        "requirement argument",
        &state,
        &t,
        &refused("SUB-011", "/objects/read/spec/requirements/limit/arguments/policy"),
    );
}

#[test]
fn agent_registration_bounds_even_a_configuration_without_object_references() {
    on_small_stack(|| {
        let probe = Probe::new();
        for links in [2_044, 2_045, 20_000] {
            let schema = sibling_chain(links);
            let (t, _) = probe.configured(&schema, &json!({"y":"s"}));
            if links == 2_044 {
                assert_eq!(t.reply["accepted"], true);
            } else {
                expect_outcome(
                    "Agent config",
                    &probe.state,
                    &t,
                    &refused("SUB-011", "/objects/worker"),
                );
                assert!(
                    t.reply["diagnostics"][0]["message"]["text"]
                        .as_str()
                        .unwrap()
                        .contains("2048")
                );
            }
        }
    });
}

/// The same schema node governs all array items. Compare with a single
/// occurrence, then add independent assertions one by one. Each new node
/// adds exactly one provider compile, whatever the number of locations.
#[test]
fn expansion_compiles_each_assertion_once_per_registration() {
    on_small_stack(|| {
        let probe = Probe::new();
        let mut base = None;
        for n in [1, 10, 100] {
            let branches = vec![json!({"type":"object"}); n];
            let schema = json!({"type":"object","properties":{"peers":{"type":"array","items":{
                "anyOf":[{"allOf":branches,"properties":{"r":{"$ref":format!("{}#pool-reference.v1",probe.core())}}},false]
            }}}});
            for locations in [1, 32] {
                let config = json!({"peers":vec![json!({"r":"core"});locations]});
                let (t, work) = probe.configured(&schema, &config);
                assert_eq!(t.reply["accepted"], true, "{}", abbreviated(&t.reply, 600));
                let first = *base.get_or_insert(work.compiles);
                assert_eq!(
                    work.compiles,
                    first + n as u64 - 1,
                    "{n} nodes at {locations} locations: {work:?}"
                );
            }
        }
    });
}
