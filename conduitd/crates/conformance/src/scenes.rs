//! Resolve checked prerequisites as a single sequence before choosing a case.
//! Only control documents are read here. Fixture bytes wait for execution.
use super::*;

pub(super) struct Controls {
    case: jsonschema::Validator,
    scene: jsonschema::Validator,
    reference: jsonschema::Validator,
    contract_name: jsonschema::Validator,
}

#[derive(Deserialize)]
struct Scene {
    from: Option<String>,
    files: BTreeMap<String, String>,
    steps: Vec<Value>,
}

#[derive(Debug)]
pub(super) struct FileOrigin {
    declaration: String,
    first_use: Option<(String, usize)>,
}

impl FileOrigin {
    fn location(&self) -> SourceStep {
        match &self.first_use {
            Some((file, n)) => source(file, *n),
            None => source(&self.declaration, 0),
        }
    }
}

fn source(file: &str, number: usize) -> SourceStep {
    SourceStep {
        file: Some(file.into()),
        number,
    }
}

fn validate(validator: &jsonschema::Validator, value: &Value, file: &str) -> Checked<()> {
    validator.validate(value).map_err(|error| {
        let pointer = error.instance_path().to_string();
        let index = pointer
            .strip_prefix("/steps/")
            .and_then(|s| s.split('/').next()?.parse::<usize>().ok());
        if let Some(n) = index
            && let Some(input) = value["steps"][n].get("input")
            && input["kind"].is_string()
            && let Err(d) = steps::check_shape(input)
        {
            return d.at(source(file, n + 1));
        }
        Diagnostic::new(
            "case-schema",
            &pointer,
            Kind::CaseSchema(error.schema_path().clone()),
        )
        .at(source(file, index.map_or(0, |n| n + 1)))
    })
}

impl Controls {
    pub(super) fn new(mut schema: Value, spec: &Specification) -> Result<Self> {
        let compile = |s: &Value| {
            jsonschema::validator_for(s)
                .map_err(|_| sanitize("/case-schema", Fault::Schema).to_string())
        };
        let case = compile(&schema)?;
        schema["properties"]
            .as_object_mut()
            .ok_or("missing case properties")?
            .retain(|k, _| matches!(k.as_str(), "from" | "files" | "steps"));
        schema["required"] = json!(["files", "steps"]);
        let contract = |name| {
            spec.contract_validator(name)
                .map_err(|_| sanitize("/contracts", Fault::Schema).to_string())
        };
        Ok(Self {
            case,
            scene: compile(&schema)?,
            reference: contract("qualified-reference.v1")?,
            contract_name: contract("contract-name.v1")?,
        })
    }

    pub(super) fn read(
        &self,
        directory: &Path,
        path: &Path,
        spec: &Specification,
        context: &Context,
    ) -> Checked<Case> {
        let relative = path
            .strip_prefix(directory)
            .unwrap_or(path)
            .display()
            .to_string();
        let value = read_fixture(path, "/").map_err(|d| d.at(source(&relative, 0)))?;
        let id = value["id"].as_str().unwrap_or("missing case ID");
        let label = format!("{id} {relative}");
        validate(&self.case, &value, &label)?;
        let mut case: Case = serde_json::from_value(value)
            .map_err(|e| sanitize("/", Fault::Json(e.classify())).at(source(&label, 0)))?;
        case.repository = Some(
            directory
                .join("..")
                .canonicalize()
                .map_err(|e| sanitize("/files", Fault::Io(e.kind())).at(source(&label, 0)))?,
        );
        let mut blocks = vec![(
            path.to_owned(),
            Scene {
                from: case.from.take(),
                files: std::mem::take(&mut case.files),
                steps: std::mem::take(&mut case.steps),
            },
        )];
        let mut visited = BTreeSet::new();
        while let Some(name) = blocks.last().and_then(|(_, s)| s.from.as_ref()) {
            let file = directory.join("scenes").join(format!("{name}.yaml"));
            let file_label = format!("{label}: scene {name}");
            if !visited.insert(name.clone()) {
                return Err(problem(
                    "scene",
                    "/from",
                    "scene cycle; remove the repeated from reference",
                )
                .at(source(&file_label, 0)));
            }
            let metadata = file
                .symlink_metadata()
                .map_err(|e| sanitize("/from", Fault::Io(e.kind())).at(source(&file_label, 0)))?;
            if !metadata.is_file() || file.parent().unwrap().is_symlink() {
                return Err(problem(
                    "scene",
                    "/from",
                    "unknown scene; supply a regular file in scenes",
                )
                .at(source(&file_label, 0)));
            }
            let value = read_fixture(&file, "/from").map_err(|d| d.at(source(&file_label, 0)))?;
            validate(&self.scene, &value, &file_label)?;
            blocks.push((
                file,
                serde_json::from_value(value).map_err(|e| {
                    sanitize("/from", Fault::Json(e.classify())).at(source(&file_label, 0))
                })?,
            ));
        }
        let mut symbols = BTreeMap::new();
        for (file, block) in blocks.into_iter().rev() {
            let label = if file == path {
                case.setup_steps = case.steps.len();
                label.clone()
            } else {
                format!(
                    "{} scene {}",
                    case.id,
                    file.strip_prefix(directory).unwrap_or(&file).display()
                )
            };
            let base = file
                .parent()
                .unwrap()
                .canonicalize()
                .map_err(|e| sanitize("/files", Fault::Io(e.kind())).at(source(&label, 0)))?;
            for (alias, relative) in block.files {
                // Bound lexical traversal even for an absent fixture. The
                // canonical target is checked again just before execution.
                let root = case.repository.as_ref().unwrap();
                let inside = base.strip_prefix(root).is_ok_and(|dir| {
                    dir.join(&relative)
                        .components()
                        .try_fold(0usize, |depth, part| match part {
                            std::path::Component::Normal(_) => Some(depth + 1),
                            std::path::Component::CurDir => Some(depth),
                            std::path::Component::ParentDir => depth.checked_sub(1),
                            _ => None,
                        })
                        .is_some()
                });
                if !inside || case.files.contains_key(&alias) || alias.is_empty() {
                    return Err(problem("file-alias",&format!("/files/{}",token(&alias)),"invalid file alias; use a unique alias and relative path inside the repository").at(source(&label,0)));
                }
                case.file_origins.insert(
                    alias.clone(),
                    FileOrigin {
                        declaration: label.clone(),
                        first_use: None,
                    },
                );
                let path = base
                    .join(relative)
                    .into_os_string()
                    .into_string()
                    .map_err(|_| {
                        problem(
                            "file-alias",
                            &format!("/files/{}", token(&alias)),
                            "non-UTF8 file path; use a UTF-8 path",
                        )
                        .at(source(&label, 0))
                    })?;
                case.files.insert(alias, path);
            }
            for (n, step) in block.steps.into_iter().enumerate() {
                let at = |d: Diagnostic| d.at(source(&label, n + 1));
                let input = &step["input"];
                expand(input, &symbols, spec).map_err(|d| at(d.field("/input")))?;
                let expect =
                    expand(&step["expect"], &symbols, spec).map_err(|d| at(d.field("/expect")))?;
                // @core is expanded here. Earlier captures are still null placeholders.
                for (i, group) in expect["schema_samples"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .enumerate()
                {
                    if let Some(operation) = group["operation"].as_str()
                        && !(self.reference.is_valid(&group["operation"])
                            && operation
                                .split_once('#')
                                .is_some_and(|(_, name)| self.contract_name.is_valid(&json!(name))))
                    {
                        return Err(at(problem(
                            "schema-samples",
                            &format!("/expect/schema_samples/{i}/operation"),
                            "select an operation by qualified package address and contract name",
                        )));
                    }
                    // Check literal built-ins before selection. Captures and project
                    // operations need the resolution available during replay.
                    if group.get("scope").is_none()
                        && let Some(op) =
                            schemas::operation(&context.core_environment, "core", group)
                    {
                        schemas::tool_samples(
                            op,
                            group,
                            "outputSchema",
                            &format!("/expect/schema_samples/{i}/outputSchema"),
                        )
                        .map_err(at)?;
                    }
                }
                for alias in [
                    input.get("file"),
                    input.get("equivalent"),
                    step["expect"].get("framed"),
                ]
                .into_iter()
                .flatten()
                .chain(input["files"].as_array().into_iter().flatten())
                .filter_map(Value::as_str)
                {
                    if let Some(origin) = case.file_origins.get_mut(alias) {
                        origin
                            .first_use
                            .get_or_insert_with(|| (label.clone(), n + 1));
                    } else if !alias.starts_with('$') {
                        return Err(at(problem(
                            "file-alias",
                            "/files",
                            "undeclared file alias; declare it in files before use",
                        )));
                    }
                }
                let mut supplied = input.clone();
                if case.profile.is_none() || input["kind"] == "founded-client" {
                    supply(&mut supplied, case.steps.len()).map_err(at)?;
                }
                steps::validate(&supplied).map_err(at)?;
                if supplied["kind"] == "restore-state"
                    && let Some(evidence) = supplied.get("evidence")
                {
                    checks::Checks::new(spec)?
                        .check_evidence(evidence, true)
                        .map_err(at)?;
                }
                if let Some(captures) = step["capture"].as_object() {
                    for name in captures.keys() {
                        if name.is_empty() || symbols.insert(name.clone(), Value::Null).is_some() {
                            return Err(at(problem(
                                "capture",
                                "/capture",
                                "invalid capture; use a fresh symbol",
                            )));
                        }
                    }
                }
                if case.profile.is_none() {
                    case.origins.push((label.clone(), n + 1));
                }
                case.steps.push(step);
            }
        }
        portable::check_case(&case)?;
        Ok(case)
    }
}

impl Case {
    pub(super) fn check_files(&self) -> Checked<()> {
        if let Some(root) = &self.repository {
            for (alias, file) in &self.files {
                let field = format!("/files/{}", token(alias));
                let at = || self.file_origins[alias].location();
                let access = |e: std::io::Error| sanitize(&field, Fault::Io(e.kind())).at(at());
                let path = Path::new(file).canonicalize().map_err(access)?;
                if !path.starts_with(root) || !path.metadata().map_err(access)?.is_file() {
                    return Err(Diagnostic::new("file-alias", &field, Kind::FileAlias).at(at()));
                }
            }
        }
        Ok(())
    }

    pub(super) fn location(&self, index: usize) -> SourceStep {
        match self.origins.get(index) {
            Some((file, n)) => source(file, *n),
            None => SourceStep {
                file: None,
                number: index + 1,
            },
        }
    }
}

// Founding, registration approval and signed opens have their own block.
// Never take a draw from the controller input they accompany.
pub(super) fn client_ids(index: usize) -> Vec<String> {
    (1..=256)
        .map(|n| format!("00000000-0000-4000-b018-{:012}", index * 256 + n))
        .collect()
}

// Reserve disjoint blocks so explicit evidence or unused draws never shift later steps.
pub(super) fn supply(input: &mut Value, index: usize) -> Checked<()> {
    let (ids, revisions, suffixes) = match input["kind"].as_str() {
        Some("first-start") => (30, 10, 4),
        Some("founded-client") => (64, 0, 0),
        Some("machine-observe") => (1, 0, 0),
        Some("machine-report") => (0, 0, 0),
        Some(
            "register-project"
            | "registration-orders"
            | "submit-files"
            | "invoke"
            | "complete"
            | "respond"
            | "cancel"
            | "setup-report"
            | "restore-state"
            | "stop",
        ) => (256, 128, 128),
        _ => return Ok(()),
    };
    let start = index * 256;
    let evidence = input
        .as_object_mut()
        .unwrap()
        .entry("evidence")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| problem("evidence", "/evidence", "supply an evidence map"))?;
    evidence
        .entry("time")
        .or_insert_with(|| json!("2026-12-01T12:00:05Z"));
    let draws = |count| (start + 1)..=(start + count);
    evidence.entry("ids").or_insert_with(|| {
        json!(
            draws(ids)
                .map(|n| format!("00000000-0000-4000-8000-{n:012}"))
                .collect::<Vec<_>>()
        )
    });
    if revisions > 0 {
        evidence.entry("revisions").or_insert_with(|| {
            json!(
                draws(revisions)
                    .map(|n| format!("r{n}"))
                    .collect::<Vec<_>>()
            )
        });
        if start + suffixes > 0xfffff && !evidence.contains_key("suffixes") {
            return Err("generated suffix sequence exhausted; supply explicit suffixes".into());
        }
        evidence.entry("suffixes").or_insert_with(|| {
            json!(
                draws(suffixes)
                    .map(|n| format!("{n:05x}"))
                    .collect::<Vec<_>>()
            )
        });
    }
    Ok(())
}

#[test]
fn machine_report_traces_match_inline_and_from_first_start() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let suite = prepare_cases(&root).unwrap();
    let run = |path: &Path, case: &Case| {
        run_case_steps(
            path,
            case,
            &suite.spec,
            &suite.context,
            &suite.known_promises,
        )
        .map(|r| r.trace)
        .map_err(Failure::message)
    };
    let mut cases: BTreeMap<_, _> = suite
        .prepared
        .into_iter()
        .map(|(path, case)| (case.id.clone(), (path, case)))
        .collect();
    let (old_path, old) = cases.remove("machines-reported-facts").unwrap();
    let (path, mut replay) = cases.remove("machines-observation-replay").unwrap();
    let inline = run(&old_path, &old).unwrap();
    assert_eq!(inline.len(), 24);
    // Replay the retained body unedited, including its explicit evidence and all
    // its private checks. Only the prerequisite comes from the new case.
    replay.steps.truncate(1);
    replay.steps.extend_from_slice(&old.steps[1..]);
    replay.origins.truncate(1);
    let shared = run(&path, &replay).unwrap();
    assert!(inline == shared, "reply, record or intent trace changed");
    for trace in [&inline, &shared] {
        assert_eq!(trace[4][0]["accepted"], true);
        assert_eq!(trace[5][0]["reason"], "invalid");
        assert_eq!(trace[5][0]["diagnostics"][0]["ruleId"], "MCH-021");
        assert_eq!(
            trace[12][0]["structuredContent"]["diagnostics"][0]["ruleId"],
            "MCH-009"
        );
        assert_eq!(trace[12][2], json!([]));

        // The third observation changes reachability without retiring the guest
        // (MCH-011, LIF-023).
        let guest = &trace[2][0]["structuredContent"];
        assert_eq!(
            trace[20],
            json!([{
                "observation": {
                    "machine": guest["id"],
                    "id": "00000000-0000-4000-b13b-000000002000"
                },
                "provider": guest["declared"]["host"]["id"]
            }, [], []])
        );
        assert_eq!(trace[21], json!([{"accepted": true}, [], []]));
        let inspection = &trace[22][0];
        assert_eq!(inspection["isError"], false);
        assert_eq!(inspection["structuredContent"]["id"], guest["id"]);
        let status = &inspection["structuredContent"]["status"];
        assert_eq!(status["state"], "registered");
        assert_eq!(status["available"], false);
        assert_eq!(status["reachable"], false);
        assert_eq!(trace[22][2], json!([]));
        assert_eq!(trace[23][0]["complete"], true);
    }
    replay.steps[5]["expect"]["reply"]["diagnostics"][0]["ruleId"] = json!("MCH-009");
    assert!(
        run(&path, &replay)
            .unwrap_err()
            .contains("/diagnostics/0/ruleId")
    );
    replay.steps[0]["input"]["evidence"]["ids"] = json!([]);
    let error = run(&path, &replay).unwrap_err();
    assert!(
        error.contains("first-start.yaml step 1") && error.contains("exhausted"),
        "{error}"
    );
}

#[test]
fn evidence_is_repeatable_and_keeps_explicit_fields() {
    let mut first = json!({"kind":"invoke","evidence":{"stateBytes":12}});
    supply(&mut first, 0).unwrap();
    let mut second = json!({"kind":"invoke"});
    supply(&mut second, 1).unwrap();
    let mut explicit = first.clone();
    supply(&mut explicit, 1).unwrap();
    assert_eq!(explicit, first);
    assert_eq!(first["evidence"]["stateBytes"], 12);
    assert!(second["evidence"].get("stateBytes").is_none());
    for field in ["ids", "revisions", "suffixes"] {
        assert!(
            first["evidence"][field]
                .as_array()
                .unwrap()
                .iter()
                .all(|value| !second["evidence"][field]
                    .as_array()
                    .unwrap()
                    .contains(value))
        );
    }
}

// The retained dump used a hand-assigned root-system Conduit in the slot now
// occupied by root-pool. Keep every object projection and its exact position,
// substituting only the three IDs drawn differently at real first start.
#[cfg(test)]
pub(super) fn first_start_ids(objects: &mut Value) {
    for (index, draw) in [(7, 8), (8, 25), (9, 28)] {
        objects[index]["id"] = json!(format!("00000000-0000-4000-8000-{draw:012}"));
    }
}

#[test]
fn first_start_registers_the_holder_before_install_conflicts() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let suite = prepare_cases(&root).unwrap();
    let mut cases: BTreeMap<_, _> = suite
        .prepared
        .into_iter()
        .map(|(path, c)| (c.id.clone(), (path, c)))
        .collect();
    let (path, case) = cases.remove("archives-registered-project-holder").unwrap();
    assert_eq!(case.setup_steps, 1);
    let run = run_case_steps(
        &path,
        &case,
        &suite.spec,
        &suite.context,
        &suite.known_promises,
    )
    .unwrap();
    assert_eq!(
        run.state.objects[7]["from"],
        format!("{}#root-pool", suite.context.core_package)
    );
    assert_eq!(run.state.objects[7]["local_name"], "core");
    assert_eq!(run.trace[1][0]["accepted"], true);
    assert_eq!(run.trace[5][0]["reason"], "conflict");
    assert_eq!(run.trace[5][2], json!([]));
    assert_eq!(run.trace[10][0]["changed"], true);
    assert_eq!(run.trace[12][0]["diagnostics"][0]["ruleId"], "MAN-016");
}

#[test]
fn interrupted_setup_recovers_only_reached_state_without_redispatch() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let suite = prepare(&root, Some("instances-restart-ends-instances")).unwrap();
    let (path, mut case) = suite.prepared.into_iter().next().unwrap();
    let mut recovery = case
        .steps
        .iter()
        .find(|s| s["input"]["kind"] == "restore-state")
        .unwrap()["input"]
        .clone();
    let setup = case
        .steps
        .iter()
        .position(|s| s["capture"].get("agent-setup").is_some())
        .unwrap();
    case.steps.truncate(setup + 1);
    let run = |case: &Case| {
        run_case_steps(
            &path,
            case,
            &suite.spec,
            &suite.context,
            &suite.known_promises,
        )
    };
    let pending = run(&case).unwrap();
    let id = &pending.trace[setup][0]["invocation"];
    assert!(id.is_string());
    assert!(
        pending
            .state
            .invocations
            .iter()
            .any(|v| v["id"] == *id && v["state"] == "in-progress")
    );
    recovery["records_purged"] = json!(true);
    case.steps.push(json!({"input":recovery,"expect":{"reply":{"restored":true},"external_intents":[],"required_promises":["IMP-007"]}}));
    let recovered = run(&case).unwrap();
    assert!(
        !recovered
            .state
            .invocations
            .iter()
            .any(|v| v["state"] == "in-progress")
    );
    assert_eq!(
        recovered.state.record_gaps.last().unwrap()["records"]
            .as_array()
            .unwrap()
            .len(),
        pending.state.records.len()
    );
    assert!(
        recovered
            .state
            .records
            .iter()
            .any(|r| r["type"] == "invocation-ended" && r["data"]["invocation"] == *id)
    );
    case.steps[setup + 1]["input"]
        .as_object_mut()
        .unwrap()
        .remove("evidence");
    assert!(
        run(&case)
            .err()
            .unwrap()
            .message()
            .contains("interrupted recovery")
    );
}
