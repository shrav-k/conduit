//! Injection and mutation regressions, outside the case input vocabulary.
use super::*;
fn fields(value: &Value, allowed: &[&str], required: &[&str]) -> Checked<()> {
    let map = value
        .as_object()
        .ok_or("schema fixture metadata must be a map")?;
    if let Some(key) = map.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(problem(
            "schema-fixture",
            &format!("/{}", token(key)),
            "unknown schema fixture field",
        ));
    }
    if let Some(key) = required.iter().find(|key| !map.contains_key(**key)) {
        return Err(problem(
            "schema-fixture",
            &format!("/{key}"),
            "missing schema fixture field",
        ));
    }
    Ok(())
}

fn run_with_step(
    repository: &Path,
    fixture: &Value,
    kind: &str,
    spec: &Specification,
    context: &Context,
    step: &mut impl FnMut(&State, Input, &Context) -> Result<conduit_controller::Transition>,
) -> Checked<Value> {
    // These schema operations are read-only. Compare each actual returned state to the
    // exact snapshot used by that call, not the outer runner's unrelated state.
    let mut checked_step = |state: &State,
                            input: Input,
                            context: &Context|
     -> Checked<conduit_controller::Transition> {
        let transition = step(state, input, context).map_err(controller)?;
        if transition.state.objects != state.objects {
            return Err("stateUnchanged: schema transition changed objects".into());
        }
        Ok(transition)
    };
    let required: &[&str] = match kind {
        "schema-case" => &[
            "environment",
            "state",
            "target",
            "consumer",
            "conduit",
            "operation",
            "authored_scope",
            "samples",
        ],
        "schema-admission" => &["environment", "scope", "documents"],
        "schema-evaluation" => &["environment", "scope", "schema", "samples"],
        _ => return Err("unknown schema fixture kind".into()),
    };
    let mut allowed = required.to_vec();
    if kind == "schema-case" {
        allowed.extend(["copy_count", "narrowings", "template_scope"]);
    }
    fields(fixture, &allowed, required)?;
    if kind == "schema-case" {
        fields(
            &fixture["samples"],
            &["inputSchema", "outputSchema"],
            &["inputSchema", "outputSchema"],
        )?;
        for key in ["inputSchema", "outputSchema"] {
            for sample in fixture["samples"][key]
                .as_array()
                .ok_or("samples must be an array")?
            {
                fields(sample, &["value", "valid"], &["value", "valid"])?;
            }
        }
    } else if kind == "schema-evaluation" {
        for sample in fixture["samples"]
            .as_array()
            .ok_or("samples must be an array")?
        {
            fields(sample, &["value", "mode"], &["value", "mode"])?;
        }
    }
    let env = environment(repository, fixture, spec)?;
    if kind == "schema-admission" {
        // Document syntax/profile checks still belong to the loader; this is the following
        // semantic check, common to installation and submission. No archive is installed.
        for (i, document) in fixture["documents"]
            .as_array()
            .ok_or("missing documents")?
            .iter()
            .enumerate()
        {
            let bytes = serde_json::to_vec(document)
                .map_err(|e| sanitize("/schema", Fault::Json(e.classify())))?;
            let docs = read_bytes(Syntax::Json, &bytes)
                .map_err(|_| sanitize("/documents", Fault::Document))?;
            let document = conduit_loader::Document {
                root: docs[0].clone(),
                file: "authored.json".into(),
                index: i + 1,
            };
            spec.check(&document, conduit_loader::Role::Document)
                .map_err(|_| sanitize("/documents", Fault::Schema))?;
        }
        let input = json!({"kind":"check-authored","environment":env,"scope":fixture["scope"],"documents":fixture["documents"]});
        return serde_json::to_value(checked_step(
            &State::default(),
            serde_json::from_value(input)
                .map_err(|e| sanitize("/schema", Fault::Json(e.classify())))?,
            context,
        )?)
        .map_err(|e| sanitize("/schema", Fault::Json(e.classify())));
    }
    if kind == "schema-evaluation" {
        let mut replies = vec![];
        let mut decisions = vec![];
        for sample in fixture["samples"].as_array().ok_or("missing samples")? {
            let input = json!({"kind":"evaluate-schema","environment":env,"scope":fixture["scope"],"schema":fixture["schema"],"value":sample["value"],"mode":sample["mode"]});
            let t = checked_step(
                &State::default(),
                serde_json::from_value(input)
                    .map_err(|e| sanitize("/schema", Fault::Json(e.classify())))?,
                context,
            )?;
            replies.push(t.reply);
            decisions.extend(t.decisions);
        }
        return Ok(json!({"reply":{"samples":replies},"decisions":decisions,"records":[]}));
    }
    let mut state: State = serde_json::from_value(fixture["state"].clone())
        .map_err(|e| sanitize("/state", Fault::Json(e.classify())))?;
    let target = state
        .objects
        .iter_mut()
        .find(|o| o["id"] == fixture["target"])
        .ok_or("missing fixture target")?;
    target["schema_environment"] =
        serde_json::to_value(&env).map_err(|e| sanitize("/schema", Fault::Json(e.classify())))?;
    // Schema-only fixtures omit unrelated object metadata. Supply a complete
    // target for IFC-033's description without weakening the publisher's boundary.
    for (key, default) in [
        ("kind", json!("Resource")),
        ("name", fixture["target"].clone()),
        (
            "type",
            json!(format!("{}#interface.v1", context.core_package)),
        ),
    ] {
        if target.get(key).is_none() {
            target[key] = default;
        }
    }
    let input = json!({"kind":"tool-definition","consumer":fixture["consumer"],"conduit":fixture["conduit"],"operation":fixture["operation"]});
    let mut t = checked_step(
        &state,
        serde_json::from_value(input)
            .map_err(|e| sanitize("/schema", Fault::Json(e.classify())))?,
        context,
    )?;
    let mut verdicts = json!({});
    if !t.reply["tool"].is_null() {
        let scope = fixture["authored_scope"]
            .as_str()
            .ok_or("missing authored scope")?;
        let name = fixture["operation"]
            .as_str()
            .ok_or("missing operation")?
            .split_once('#')
            .ok_or("invalid operation")?
            .1;
        let operation = &env.scopes[scope].contracts[name];
        for key in ["inputSchema", "outputSchema"] {
            if let Some(expected) = fixture["copy_count"].as_u64() {
                let count = t.reply["tool"][key]["$defs"]
                    .as_object()
                    .map_or(0, |m| m.keys().filter(|k| k.contains('#')).count());
                if count as u64 != expected {
                    return Err(problem(
                        "schema-fixture",
                        "/copy_count",
                        "number of copies differs from expectation",
                    ));
                }
            }
            let Some(samples) = fixture["samples"][key].as_array() else {
                return Err(problem(
                    "schema-fixture",
                    &format!("/samples/{key}"),
                    "missing samples",
                ));
            };
            let schema = operation["spec"].get(key).cloned().unwrap_or_else(|| {
                if key == "inputSchema" {
                    json!({"type":"object"})
                } else {
                    json!({"type":"object","additionalProperties":false})
                }
            });
            let mut results = vec![];
            for (index, sample) in samples.iter().enumerate() {
                let mut authored_schema = schema.clone();
                if operation["spec"].get("changes").is_some() && key == "inputSchema" {
                    authored_schema["required"] = json!(["revision"]);
                }
                let mut authored = env
                    .valid(
                        scope,
                        &authored_schema,
                        &sample["value"],
                        &context.core_package,
                    )
                    .map_err(|_| sanitize("/samples", Fault::Schema))?;
                if key == "inputSchema"
                    && let Some(narrowings) = fixture.get("narrowings").and_then(Value::as_object)
                {
                    for (name, narrowing) in narrowings {
                        if let Some(value) = sample["value"].get(name) {
                            authored &= env
                                .valid(
                                    fixture["template_scope"]
                                        .as_str()
                                        .ok_or("missing template scope")?,
                                    narrowing,
                                    value,
                                    &context.core_package,
                                )
                                .map_err(|_| sanitize("/samples", Fault::Schema))?;
                        }
                    }
                }
                let published = conduit_controller::schemas::standalone_valid(
                    &t.reply["tool"][key],
                    &sample["value"],
                )
                .map_err(|_| sanitize("/samples", Fault::Schema))?;
                if authored != published || sample["valid"] != authored {
                    return Err(problem(
                        "schema-fixture",
                        &format!("/samples/{key}/{index}"),
                        "authored, published and expected verdicts must agree",
                    ));
                }
                results.push(json!({"authored":authored,"published":published}));
            }
            verdicts[key] = json!(results);
        }
    }
    t.reply["verdicts"] = verdicts;
    serde_json::to_value(t).map_err(|e| sanitize("/schema", Fault::Json(e.classify())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_state_unchanged_checks_each_actual_core_snapshot() {
        let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let spec = Specification::read(&repository.join("spec")).unwrap();
        let context = Context {
            own_launch_receiver: false,
            credential_enforcer: false,
            builtin: None,
            core_package: spec.names().core_package.clone(),
            meta_prefix: read_file(&repository.join("spec/names.yaml")).unwrap()[0]
                .root
                .to_json()["metaPrefix"]
                .as_str()
                .unwrap()
                .into(),
            templates: BTreeMap::new(),
            record_source: "urn:test".into(),
            core_environment: Environment {
                scopes: BTreeMap::new(),
            },
        };
        for (case, kind) in [
            ("schema-invalid-default", "schema-admission"),
            ("schema-defaults", "schema-evaluation"),
            ("e05-control-absent-template", "schema-case"),
        ] {
            let fixture = read_value(
                &repository.join(format!("conformance/interface/schemas/{case}/fixture.json")),
            )
            .unwrap();
            let fixture = expand(&fixture, &BTreeMap::new(), &spec).unwrap();
            run_with_step(
                &repository,
                &fixture,
                kind,
                &spec,
                &context,
                &mut conduit_controller::step,
            )
            .unwrap();
            let error = run_with_step(
                &repository,
                &fixture,
                kind,
                &spec,
                &context,
                &mut |state, input, context| {
                    let mut transition = conduit_controller::step(state, input, context)?;
                    transition.state.objects.push(json!({"id":"unexpected"}));
                    Ok(transition)
                },
            )
            .unwrap_err();
            assert!(
                error.to_string().contains("stateUnchanged"),
                "{kind}: {error}"
            );
        }
    }
}

// The crosswalk keeps injected snapshots, including unreachable publications,
// out of the executable vocabulary. Every old sample still runs in its own scope.
#[test]
fn authored_fixtures_keep_their_original_verdicts() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let suite = prepare_cases(&root).unwrap();
    let cases: BTreeMap<_, _> = suite
        .prepared
        .iter()
        .map(|(path, case)| (case.id.as_str(), path.parent().unwrap()))
        .collect();
    let checks: BTreeMap<String, Vec<Value>> =
        serde_json::from_str(include_str!("../tests/fixtures/authored.json")).unwrap();
    for (id, rows) in checks {
        for row in rows {
            let path = cases[id.as_str()].join(row["file"].as_str().unwrap());
            let fixture =
                expand(&read_value(&path).unwrap(), &BTreeMap::new(), &suite.spec).unwrap();
            let actual = run_with_step(
                &root,
                &fixture,
                row["kind"].as_str().unwrap(),
                &suite.spec,
                &suite.context,
                &mut conduit_controller::step,
            )
            .unwrap_or_else(|e| panic!("{id}: {e}"));
            let expected = expand(&row["expect"], &BTreeMap::new(), &suite.spec).unwrap();
            expect::projection(&actual["reply"], &expected["reply"], "/reply")
                .unwrap_or_else(|e| panic!("{id}: {e}"));
            for rule in expected["required_promises"]
                .as_array()
                .into_iter()
                .flatten()
            {
                assert!(
                    actual["decisions"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|d| d["promises"].as_array().unwrap().contains(rule)),
                    "{id}: missing decision citation"
                );
            }
        }
    }
}
