//! Every case uses public inputs. Legacy profiles can still assert setup facts.
use super::*;

// RFC 6901. The first token also determines which observation the case can use.
fn pointer_root<'a>(pointer: &'a str, place: &SourceStep, field: &'static str) -> Checked<&'a str> {
    if let Some(path) = pointer.strip_prefix('/')
        && path.split('~').skip(1).all(|s| s.starts_with(['0', '1']))
    {
        return Ok(path.split('/').next().unwrap());
    }
    Err(problem(
        field,
        &format!("/{field}"),
        "pointer is invalid; start with / and escape ~ as ~0 and / as ~1 in each token",
    )
    .at(place.clone()))
}

pub(super) fn check_case(case: &Case) -> Checked<()> {
    let mut resolved = false;
    for (index, step) in case.steps.iter().enumerate() {
        let place = case.location(index);
        if let Some(captures) = step["capture"].as_object() {
            for pointer in captures.values() {
                let root = pointer_root(pointer.as_str().unwrap_or_default(), &place, "capture")?;
                if !matches!(root, "reply" | "records") {
                    return Err(problem(
                        "capture",
                        "/capture",
                        "capture pointers must begin /reply or /records",
                    )
                    .at(place));
                }
            }
        }
        let expect = &step["expect"];
        for assertion in expect["absent"].as_array().into_iter().flatten() {
            if let Some(pointer) = assertion.as_str() {
                let root = pointer_root(pointer, &place, "absent")?;
                if !matches!(root, "reply" | "records" | "external_intents") {
                    return Err(problem(
                        "absent",
                        "/expect/absent",
                        "absent pointers must begin /reply, /records or /external_intents",
                    )
                    .at(place));
                }
            } else if case.profile.is_none()
                && assertion["under"]
                    .as_array()
                    .is_some_and(|scopes| scopes.contains(&json!("/state")))
            {
                return Err(
                    problem("absent", "/expect/absent", "cannot scan private state").at(place),
                );
            }
        }
        let kind = step["input"]["kind"].as_str().unwrap_or("");
        for (n, group) in expect["schema_samples"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let matches = match kind {
                "read" => group.get("format").is_some(),
                "resolve-project" => group.get("contract").is_some(),
                "install-archive" => group.get("type").is_some(),
                "list-tools" => {
                    group.get("tool").is_some() && (resolved || group.get("scope").is_none())
                }
                _ => false,
            };
            if !matches {
                return Err(problem("schema-samples", &format!("/expect/schema_samples/{n}"),
                    "sample source does not match this step; resolve the project before checking a scoped tool").at(place));
            }
        }
        if kind == "resolve-project" {
            resolved = expect["reply"]["accepted"] == true;
        }
        let allowed = [
            "first-start",
            "machine-observe",
            "machine-report",
            "machine-evidence",
            "install-archive",
            "resolve-project",
            "register-project",
            "founded-client",
            "confirmation-plan",
            "registration-orders",
            "submit-files",
            "invoke",
            "complete",
            "respond",
            "setup-report",
            "cancel",
            "instance-home",
            "restore-state",
            "stop",
            "list-tools",
            "export-records",
            "load",
            "translate",
            "read",
        ];
        if !allowed.contains(&kind) {
            return Err(
                problem("portable", "/input/kind", "use a client or provider input").at(place),
            );
        }
        for key in [
            "object_facts",
            "invocation_facts",
            "object_count",
            "absent_objects",
            "tombstone_count",
            "tombstone_facts",
            "tombstones",
            "absent_tombstones",
            "objectIds",
            "inventory_facts",
            "stored_record_facts",
        ] {
            if expect.get(key).is_some() {
                return Err(problem(
                    "portable",
                    &format!("/expect/{key}"),
                    "portable cases may not assert private state",
                )
                .at(place));
            }
        }
        if ![
            "first-start",
            "submit-files",
            "register-project",
            "registration-orders",
            "install-archive",
            "resolve-project",
        ]
        .contains(&kind)
        {
            for key in ["state", "stateUnchanged", "required_promises"] {
                if expect.get(key).is_some() {
                    return Err(problem(
                        "portable",
                        &format!("/expect/{key}"),
                        "assert this field only in a step that builds state",
                    )
                    .at(place));
                }
            }
        }
    }
    Ok(())
}
pub(super) fn after_step(expected: &Value, actual: &Value, c: &Context) -> Checked<()> {
    if let Some((reason, place)) = checks::reason(&actual["reply"], c) {
        let same =
            checks::reason(&expected["reply"], c).is_some_and(|(r, p)| r == reason && p == place);
        let asserts_rule = expected
            .pointer(place)
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .is_some_and(|d| d["ruleId"].as_str().is_some());
        if !same || !asserts_rule {
            let requirement = match reason {
                "refused" => {
                    "portable case: assert the observed reason refused and its first deciding ruleId at the reply path"
                }
                "invalid" => {
                    "portable case: assert the observed reason invalid and its first deciding ruleId at the reply path"
                }
                "unavailable" => {
                    "portable case: assert the observed reason unavailable and its first deciding ruleId at the reply path"
                }
                _ => {
                    "portable case: assert the observed reason and its first deciding ruleId at the reply path"
                }
            };
            return Err(problem("portable-reason", place, requirement));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn case(kind: &str) -> Case {
        serde_json::from_value(json!({"id":"new","layers":["convention"],"promises":["ACC-001"],"title":"case","profile":"first-build","initial":{"recipe":"empty"},"files":{},"steps":[{"input":{"kind":kind},"expect":{"reply":{}}}]})).unwrap()
    }
    #[test]
    fn portable_inputs_state_assertions_and_pointers_are_enforced() {
        for kind in [
            "access-fixture",
            "request-fixture",
            "lifecycle-fixture",
            "request",
            "expire-outputs",
            "schema-case",
            "schema-admission",
            "schema-evaluation",
            "validate-values",
            "future",
        ] {
            assert_eq!(
                check_case(&case(kind)).unwrap_err().to_string(),
                "step 1: /input/kind: use a client or provider input [rule=portable]"
            );
        }
        for kind in [
            "first-start",
            "machine-observe",
            "machine-report",
            "machine-evidence",
            "install-archive",
            "resolve-project",
            "register-project",
            "founded-client",
            "confirmation-plan",
            "registration-orders",
            "submit-files",
            "invoke",
            "complete",
            "respond",
            "setup-report",
            "cancel",
            "restore-state",
            "stop",
            "list-tools",
            "export-records",
            "load",
            "translate",
            "read",
        ] {
            check_case(&case(kind)).unwrap();
        }
        for key in [
            "object_facts",
            "invocation_facts",
            "object_count",
            "absent_objects",
            "tombstone_count",
            "tombstone_facts",
            "tombstones",
            "absent_tombstones",
            "objectIds",
            "inventory_facts",
            "stored_record_facts",
        ] {
            let mut c = case("invoke");
            c.steps[0]["expect"][key] = json!([]);
            assert_eq!(
                check_case(&c).unwrap_err().to_string(),
                format!(
                    "step 1: /expect/{key}: portable cases may not assert private state [rule=portable]"
                )
            );
        }
        for key in ["state", "stateUnchanged", "required_promises"] {
            let mut c = case("invoke");
            c.steps[0]["expect"][key] = json!({});
            assert_eq!(
                check_case(&c).unwrap_err().to_string(),
                format!(
                    "step 1: /expect/{key}: assert this field only in a step that builds state [rule=portable]"
                )
            );
            c.steps[0]["input"]["kind"] = json!("first-start");
            check_case(&c).unwrap();
        }
        let mut c = case("invoke");
        c.steps[0]["expect"]["absent"] = json!(["/state"]);
        assert_eq!(
            check_case(&c).unwrap_err().to_string(),
            "step 1 absent: /expect/absent: absent pointers must begin /reply, /records or /external_intents [rule=absent]"
        );
        c.steps[0]["expect"]["absent"] = json!(["/reply/x", "/records/0", "/external_intents/0"]);
        check_case(&c).unwrap();
        c.steps[0]["capture"] = json!({"x":"/state"});
        assert_eq!(
            check_case(&c).unwrap_err().to_string(),
            "step 1 capture: /capture: capture pointers must begin /reply or /records [rule=capture]"
        );
        c.steps[0]["capture"] = json!({"x":"/records/0"});
        check_case(&c).unwrap();
    }
    #[test]
    fn portable_reasons_assert_reason_and_first_deciding_rule_at_same_place() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let spec = Specification::read(&root.join("spec")).unwrap();
        let c = Context {
            builtin: None,
            core_package: spec.names().core_package.clone(),
            meta_prefix: "test/".into(),
            templates: BTreeMap::new(),
            own_launch_receiver: false,
            credential_enforcer: false,
            record_source: "urn:test".into(),
            core_environment: conduit_controller::schemas::Environment {
                scopes: BTreeMap::new(),
            },
        };
        let actual = json!({"reply":{"reason":"invalid","diagnostics":[{"ruleId":"OPS-029"}]}});
        for expected in [
            json!({"reply":{}}),
            json!({"reply":{"reason":"invalid"}}),
            json!({"reply":{"reason":"refused","diagnostics":[{"ruleId":"OPS-029"}]}}),
        ] {
            assert_eq!(
                after_step(&expected, &actual, &c).unwrap_err(),
                problem(
                    "portable-reason",
                    "/reply/diagnostics",
                    "portable case: assert the observed reason invalid and its first deciding ruleId at the reply path"
                )
            );
        }
        after_step(&actual, &actual, &c).unwrap();
    }
}
