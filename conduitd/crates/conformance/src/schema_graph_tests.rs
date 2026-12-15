use super::*;
use conduit_controller::{
    archives::{ArchiveInput, FetchCompletion},
    packages::{Project, bytes_digest},
    step,
};

fn mutual_wide() -> Value {
    let wide_a: Vec<Value> = (0..64).map(|_| json!({"$ref":"#/$defs/b"})).collect();
    let wide_b: Vec<Value> = (0..64).map(|_| json!({"$ref":"#/$defs/a"})).collect();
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
        let address = "example.org/test/grants";
        let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        for (path, value) in [
            (
                "conduit.json",
                json!({"apiVersion":api,"address":address,"version":"1.0.0","exports":if accepted {json!(["read"])} else {json!(["read","observer-t"])}}),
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
    use std::time::Instant;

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
        let start = Instant::now();
        let result = step(&state, input, &context).unwrap();
        let elapsed = start.elapsed();
        let d = &result.reply["diagnostics"][0];
        assert_eq!(d["ruleId"], "TPL-105", "{d}");
        assert_eq!(
            d["locations"][0]["logicalLocations"][0]["fullyQualifiedName"],
            "/objects/observer-t/spec/conduits/read/arguments/ops/p99",
            "{d}"
        );
        assert_eq!(state.objects, result.state.objects);
        elapsed
    };
    // Compare the same transition without a hole on this machine. Allow
    // headroom for the separate validators and for other concurrent tests.
    let literal = measure(false);
    let partial = measure(true);
    assert!(
        partial <= 4 * literal,
        "partial {partial:?}, literal {literal:?}"
    );
}
