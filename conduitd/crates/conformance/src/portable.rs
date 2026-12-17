//! D36: cases added after order 046a exercise the public boundary.
use super::*;

#[derive(Default)]
pub(super) struct Controls {
    internal: BTreeSet<String>,
    exceptions: BTreeMap<String, Exception>,
}
struct Exception {
    initial: bool,
}
fn repair(problem: impl std::fmt::Display) -> String {
    format!(
        "conformance/internal-cases.yaml: {problem}. See conformance/README.md, \"Portable cases\"."
    )
}
fn members(value: &Value, keys: &[&str]) -> bool {
    value
        .as_object()
        .is_some_and(|o| o.len() == keys.len() && keys.iter().all(|k| o.contains_key(*k)))
}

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

impl Controls {
    #[cfg(test)]
    fn read(value: &Value, cases: &BTreeMap<&str, &Case>) -> Result<Self> {
        Self::read_inventory(
            value,
            cases,
            &cases.keys().map(|id| id.to_string()).collect(),
        )
    }
    pub(super) fn read_inventory(
        value: &Value,
        cases: &BTreeMap<&str, &Case>,
        ids: &BTreeSet<String>,
    ) -> Result<Self> {
        if !members(value, &["cases", "exceptions"]) {
            return Err(repair("supply an object with only cases and exceptions"));
        }
        let list = value["cases"]
            .as_array()
            .ok_or_else(|| repair("make cases a list of case IDs"))?;
        let mut controls = Self::default();
        let mut previous: Option<&str> = None;
        for id in list {
            let id = id
                .as_str()
                .ok_or_else(|| repair("make every cases entry a string"))?;
            if !ids.contains(id) {
                return Err(repair(format!(
                    "{id}: restore the missing case or remove its ID"
                )));
            }
            if previous.is_some_and(|p| p >= id) {
                return Err(repair(format!(
                    "{id}: sort cases in byte order without duplicates"
                )));
            }
            controls.internal.insert(id.into());
            previous = Some(id);
        }
        let list = value["exceptions"]
            .as_array()
            .ok_or_else(|| repair("make exceptions a list"))?;
        previous = None;
        for entry in list {
            if !members(entry, &["case", "initial", "steps", "state", "why"]) {
                return Err(repair(
                    "give each exception only case, initial, steps, state and why",
                ));
            }
            let id = entry["case"]
                .as_str()
                .ok_or_else(|| repair("give each exception a case ID string"))?;
            if !ids.contains(id) {
                return Err(repair(format!(
                    "{id}: restore the exception's missing case or remove its exception"
                )));
            }
            let limit = cases.get(id).map_or(usize::MAX, |case| case.steps.len());
            if controls.internal.contains(id) {
                return Err(repair(format!(
                    "{id}: remove the exception for an internal case"
                )));
            }
            if previous.is_some_and(|p| p >= id) {
                return Err(repair(format!(
                    "{id}: sort exceptions by case in byte order without duplicates"
                )));
            }
            previous = Some(id);
            let initial = entry["initial"]
                .as_bool()
                .ok_or_else(|| repair(format!("{id}: make initial a boolean")))?;
            if !["recovery", "crash", "restore"]
                .iter()
                .any(|state| entry["state"] == *state)
            {
                return Err(repair(format!(
                    "{id}: state must be recovery, crash or restore"
                )));
            }
            if !entry["why"]
                .as_str()
                .is_some_and(|why| !why.trim().is_empty() && why.trim().ends_with(['.', '!', '?']))
            {
                return Err(repair(format!(
                    "{id}: give why a nonempty sentence explaining why requests cannot reach the state"
                )));
            }
            let steps = entry["steps"]
                .as_array()
                .ok_or_else(|| repair(format!("{id}: make steps a list of step numbers")))?;

            let mut last = 0;
            for number in steps {
                let n = number
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(|| {
                        repair(format!("{id}: give steps integer numbers starting from 1"))
                    })?;
                if n == 0 || n > limit {
                    return Err(repair(format!(
                        "{id}: keep exception step numbers within 1 to {}",
                        limit
                    )));
                }
                if n <= last {
                    return Err(repair(format!(
                        "{id}: sort steps ascending without duplicates"
                    )));
                }

                last = n;
            }
            controls.exceptions.insert(id.into(), Exception { initial });
        }
        Ok(controls)
    }
    pub(super) fn check_case(&self, case: &Case) -> Checked<()> {
        let internal = self.internal.contains(&case.id);
        let exception = self.exceptions.get(&case.id);
        if !internal
            && !matches!(case.initial, Initial::Empty)
            && !exception.is_some_and(|e| e.initial)
        {
            return Err(problem(
                "portable",
                "/initial",
                "portable case: initial must be empty unless a recovery, crash or restore exception permits it",
            ));
        }
        for (index, step) in case.steps.iter().enumerate() {
            let place = case.location(index);
            // Retained cases can assert private facts, but cannot pass them to later steps.
            if let Some(captures) = step["capture"].as_object() {
                for pointer in captures.values() {
                    let root =
                        pointer_root(pointer.as_str().unwrap_or_default(), &place, "capture")?;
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
                    if !internal && !matches!(root, "reply" | "records" | "external_intents") {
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
            if internal {
                continue;
            }
            let kind = step["input"]["kind"].as_str().unwrap_or("");
            let allowed = [
                "first-start",
                "machine-observe",
                "machine-report",
                "install-archive",
                "resolve-project",
                "register-project",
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
    pub(super) fn after_step(
        &self,
        id: &str,
        expected: &Value,
        actual: &Value,
        c: &Context,
    ) -> Checked<()> {
        if self.internal.contains(id) {
            return Ok(());
        }
        if let Some((reason, place)) = checks::reason(&actual["reply"], c) {
            let same = checks::reason(&expected["reply"], c)
                .is_some_and(|(r, p)| r == reason && p == place);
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
}

#[cfg(test)]
mod tests {
    use super::*;
    fn case(kind: &str) -> Case {
        serde_json::from_value(json!({"id":"new","layers":["convention"],"promises":["ACC-001"],"title":"case","profile":"first-build","initial":{"recipe":"empty"},"files":{},"steps":[{"input":{"kind":kind},"expect":{"reply":{}}}]})).unwrap()
    }
    #[test]
    fn control_file_rejects_every_malformed_member() {
        let sample = case("invoke");
        let cases = BTreeMap::from([("new", &sample)]);
        let good = json!({"cases":[],"exceptions":[]});
        Controls::read(&good, &cases).unwrap();
        for (value, message) in [
            (json!([]), "supply an object with only cases and exceptions"),
            (
                json!({"cases":[],"exceptions":[],"extra":true}),
                "supply an object with only cases and exceptions",
            ),
            (
                json!({"cases":{},"exceptions":[]}),
                "make cases a list of case IDs",
            ),
            (
                json!({"cases":[1],"exceptions":[]}),
                "make every cases entry a string",
            ),
            (
                json!({"cases":["missing"],"exceptions":[]}),
                "restore the missing case or remove its ID",
            ),
            (
                json!({"cases":["new","new"],"exceptions":[]}),
                "sort cases in byte order without duplicates",
            ),
            (
                json!({"cases":[],"exceptions":{}}),
                "make exceptions a list",
            ),
            (
                json!({"cases":[],"exceptions":[{}]}),
                "give each exception only case, initial, steps, state and why",
            ),
        ] {
            let error = Controls::read(&value, &cases).err().unwrap();
            assert!(
                error.starts_with("conformance/internal-cases.yaml: ") && error.contains(message),
                "{error}"
            );
        }
        let entry = json!({"case":"new","initial":false,"steps":[1],"state":"recovery","why":"Requests cannot reach this state."});
        for (key, value, message) in [
            ("case", json!(1), "case ID string"),
            ("case", json!("missing"), "missing case"),
            ("initial", json!("no"), "initial a boolean"),
            (
                "state",
                json!("normal"),
                "state must be recovery, crash or restore",
            ),
            ("why", json!(""), "nonempty sentence"),
            ("steps", json!(true), "list of step numbers"),
            ("steps", json!(["1"]), "integer numbers starting from 1"),
            ("steps", json!([0]), "within 1 to 1"),
            ("steps", json!([2]), "within 1 to 1"),
            (
                "steps",
                json!([1, 1]),
                "sort steps ascending without duplicates",
            ),
        ] {
            let mut e = entry.clone();
            e[key] = value;
            let error = Controls::read(&json!({"cases":[],"exceptions":[e]}), &cases)
                .err()
                .unwrap();
            assert!(
                error.starts_with("conformance/internal-cases.yaml: ") && error.contains(message),
                "{error}"
            );
        }
        assert!(
            Controls::read(&json!({"cases":["new"],"exceptions":[entry]}), &cases)
                .err()
                .unwrap()
                .contains("exception for an internal case")
        );
        assert!(
            Controls::read(&json!({"cases":[],"exceptions":[entry,entry]}), &cases)
                .err()
                .unwrap()
                .contains("sort exceptions")
        );
        let a = case("invoke");
        let z = case("invoke");
        let cases = BTreeMap::from([("a", &a), ("z", &z)]);
        assert!(
            Controls::read(&json!({"cases":["z","a"],"exceptions":[]}), &cases)
                .err()
                .unwrap()
                .contains("byte order")
        );
    }
    #[test]
    fn portable_inputs_state_assertions_and_pointers_are_enforced() {
        let controls = Controls::default();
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
                controls.check_case(&case(kind)).unwrap_err().to_string(),
                "step 1: /input/kind: use a client or provider input [rule=portable]"
            );
        }
        for kind in [
            "first-start",
            "machine-observe",
            "machine-report",
            "install-archive",
            "resolve-project",
            "register-project",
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
            controls.check_case(&case(kind)).unwrap();
        }
        let mut c = case("invoke");
        c.initial = Initial::Snapshot {
            file: "fixture".into(),
        };
        assert!(
            controls
                .check_case(&c)
                .unwrap_err()
                .to_string()
                .starts_with("/initial: portable case: initial must be")
        );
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
                controls.check_case(&c).unwrap_err().to_string(),
                format!(
                    "step 1: /expect/{key}: portable cases may not assert private state [rule=portable]"
                )
            );
        }
        for key in ["state", "stateUnchanged", "required_promises"] {
            let mut c = case("invoke");
            c.steps[0]["expect"][key] = json!({});
            assert_eq!(
                controls.check_case(&c).unwrap_err().to_string(),
                format!(
                    "step 1: /expect/{key}: assert this field only in a step that builds state [rule=portable]"
                )
            );
            c.steps[0]["input"]["kind"] = json!("first-start");
            controls.check_case(&c).unwrap();
        }
        let mut c = case("invoke");
        c.steps[0]["expect"]["absent"] = json!(["/state"]);
        assert_eq!(
            controls.check_case(&c).unwrap_err().to_string(),
            "step 1 absent: /expect/absent: absent pointers must begin /reply, /records or /external_intents [rule=absent]"
        );
        c.steps[0]["expect"]["absent"] = json!(["/reply/x", "/records/0", "/external_intents/0"]);
        controls.check_case(&c).unwrap();
        c.steps[0]["capture"] = json!({"x":"/state"});
        assert_eq!(
            controls.check_case(&c).unwrap_err().to_string(),
            "step 1 capture: /capture: capture pointers must begin /reply or /records [rule=capture]"
        );
        c.steps[0]["capture"] = json!({"x":"/records/0"});
        controls.check_case(&c).unwrap();
    }
    #[test]
    fn recovery_exception_cannot_restore_retired_fixture_inputs() {
        let mut c = case("restore-state");
        c.initial = Initial::Snapshot {
            file: "fixture".into(),
        };
        let cases = BTreeMap::from([("new", &c)]);
        let mut value = json!({"cases":[],"exceptions":[{"case":"new","initial":true,"steps":[1],"state":"recovery","why":"Requests cannot reach this state."}]});
        Controls::read(&value, &cases)
            .unwrap()
            .check_case(&c)
            .unwrap();
        c.steps[0]["input"]["kind"] = json!("lifecycle-fixture");
        let cases = BTreeMap::from([("new", &c)]);
        assert!(
            Controls::read(&value, &cases)
                .unwrap()
                .check_case(&c)
                .is_err()
        );
        value["exceptions"][0]["steps"] = json!([]);
        assert!(
            Controls::read(&value, &cases)
                .unwrap()
                .check_case(&c)
                .unwrap_err()
                .to_string()
                .contains("/input/kind")
        );
        value["exceptions"][0]["state"] = json!("normal");
        assert!(
            Controls::read(&value, &cases)
                .err()
                .unwrap()
                .contains("state must be recovery, crash or restore")
        );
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
            record_source: "urn:test".into(),
            core_environment: conduit_controller::schemas::Environment {
                scopes: BTreeMap::new(),
            },
        };
        let controls = Controls::default();
        let actual = json!({"reply":{"reason":"invalid","diagnostics":[{"ruleId":"OPS-029"}]}});
        for expected in [
            json!({"reply":{}}),
            json!({"reply":{"reason":"invalid"}}),
            json!({"reply":{"reason":"refused","diagnostics":[{"ruleId":"OPS-029"}]}}),
        ] {
            assert_eq!(
                controls
                    .after_step("new", &expected, &actual, &c)
                    .unwrap_err(),
                problem(
                    "portable-reason",
                    "/reply/diagnostics",
                    "portable case: assert the observed reason invalid and its first deciding ruleId at the reply path"
                )
            );
        }
        controls.after_step("new", &actual, &actual, &c).unwrap();
    }
}
