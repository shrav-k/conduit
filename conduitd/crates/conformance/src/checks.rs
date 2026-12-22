//! Checks applied to every step result, before expectations.
use super::*;

// V-02 removed these promises while the controller still cites them in decisions.
// The orders that delete that citing code shorten this list. Only decision checks use it.
const DELETED_DECISION_PROMISES: &[&str] = &["LIF-037"];

fn decision_promises(decision: &Value, known: &BTreeSet<String>) -> Checked<()> {
    let rules = decision["promises"]
        .as_array()
        .ok_or("decision has no promises")?;
    if rules.is_empty()
        || rules.iter().any(|r| {
            r.as_str()
                .is_none_or(|s| !known.contains(s) && !DELETED_DECISION_PROMISES.contains(&s))
        })
    {
        return Err("decision lacks a requiring known promise".into());
    }
    Ok(())
}

// Derive the expected loss set from the prior admission, supplied facts
// and prior reservations, independently of the controller's report result.
fn report_losses(
    input: &Value,
    actual: &Value,
    state: &State,
    next: &State,
    allocated: &mut BTreeSet<String>,
) -> Checked<()> {
    use conduit_controller::{instances, machines};
    let machine = input["observation"]["machine"]
        .as_str()
        .ok_or("missing Machine ID")?;
    let changed = machines::admitted_runtime(state, machine).is_some_and(|pin| {
        input["facts"].as_array().is_some_and(|facts| {
            facts.iter().any(|f| {
                f["name"] == "runtimeIdentity" && f["value"].as_str().is_some_and(|v| v != pin)
            })
        })
    });
    let records = actual["records"]
        .as_array()
        .ok_or("missing observation records")?;
    let mut live = BTreeMap::new();
    if changed {
        if machines::admitted_runtime(next, machine).is_some() {
            return Err("MCH-026: changed runtime still usable".into());
        }
        for provider in state
            .objects
            .iter()
            .filter(|o| o["kind"] == "Resource")
            .filter_map(|o| o["id"].as_str())
        {
            for key in instances::live_for_provider(state, provider) {
                if key.machine == machine {
                    live.insert(key.instance.clone(), key);
                }
            }
        }
    }
    if live.len() != records.len() {
        return Err(
            "INST-015: expected exactly one loss for each live reservation on a changed Machine"
                .into(),
        );
    }
    let start = allocated.len() - state.allocated_ids.len();
    for (i, (r, (id, key))) in records.iter().zip(live).enumerate() {
        let d = &r["data"];
        if r["type"] != "object-change"
            || r["subject"] != key.object
            || d["instance"] != id
            || d["machine"] != machine
            || d["provider"] != key.provider
            || d["placement"] != key.placement
            || d["action"] != "instance-state"
            || d["state"] != "lost"
            || d["evidence"] != "runtime-changed"
            || d.get("endCause").is_some()
            || d.get("endMessage").is_some()
            || r["id"] != input["evidence"]["ids"][start + i]
            || !allocated.insert(r["id"].as_str().ok_or("missing loss record ID")?.into())
            || instances::recorded_key(next, &id) != Some(&key)
            || instances::live_for_provider(next, &key.provider).contains(&key)
        {
            return Err("INST-015: incorrect loss attribution, state or allocation".into());
        }
    }
    Ok(())
}

fn first_start_record(records: &Value, ids: &Value, state: &State) -> Checked<()> {
    let machine = state
        .objects
        .iter()
        .find(|o| o["kind"] == "Machine" && o["first_start"] == true && o.get("spec").is_none())
        .and_then(|o| o["id"].as_str())
        .ok_or("MCH-018: first start lacks the controller's Machine")?;
    let mut checks = records
        .as_array()
        .ok_or("first-start records missing")?
        .iter()
        .filter(|r| r["data"].get("check").is_some());
    let check = checks
        .next()
        .ok_or("MCH-018: first start lacks its ready check")?;
    if checks.next().is_some()
        || !ids.as_array().is_some_and(|ids| ids.contains(&check["id"]))
        || check["type"] != "object-change"
        || check["data"]["target"] != machine
        || check["data"]["action"] != "lifecycle-changed"
        || check["data"]["check"] != "first-start"
        || check["data"]["previous"] != "registered"
        || check["data"]["state"] != "ready"
    {
        return Err("MCH-018: the Machine's ready change must identify first start".into());
    }
    Ok(())
}

// A product error can point into a map indexed by a name or a draw. Follow
// only the properties and array positions declared by the contract. Stop at
// additionalProperties, patternProperties or any unfamiliar applicator.
fn contract_error(
    rule: &'static str,
    root: &str,
    e: &jsonschema::ValidationError<'_>,
) -> Diagnostic {
    let mut pointer = root.to_owned();
    let mut schema = e.evaluation_path().as_str().split('/').skip(1);
    let mut instance = e.instance_path().as_str().split('/').skip(1);
    while let Some(keyword) = schema.next() {
        let segment = match keyword {
            "properties" => schema.next().filter(|key| instance.next() == Some(*key)),
            "items" => instance.next().filter(|s| s.parse::<usize>().is_ok()),
            "$ref" | "if" | "then" | "else" | "not" => continue,
            "allOf" | "anyOf" | "oneOf" => {
                schema.next();
                continue;
            }
            _ => break,
        };
        let Some(segment) = segment else { break };
        pointer.push('/');
        pointer.push_str(segment);
    }
    problem(rule, &pointer, "invalid value; follow the contract")
}

// Keep one closed vocabulary for validating and naming record events.
pub(super) fn record_kind(record: &Value) -> Option<&'static str> {
    [
        "access-decision",
        "request-ended",
        "invocation-dispatched",
        "invocation-ended",
        "provider-call",
        "object-change",
        "pending-action-answered",
        "controller-stop",
        "console",
        "confirmation",
        "client-join",
        "evidence-read",
    ]
    .into_iter()
    .find(|kind| record["type"] == *kind)
}

pub(super) struct Checks {
    uuid: jsonschema::Validator,
    date_time: jsonschema::Validator,
    record_validator: jsonschema::Validator,
    diagnostic_validator: jsonschema::Validator,
    condition_validator: jsonschema::Validator,
    refusal_validator: jsonschema::Validator,
}
impl Checks {
    pub(super) fn new(spec: &Specification) -> Checked<Self> {
        let record_validator = spec
            .contract_validator("record.v1")
            .map_err(|_| sanitize("/contracts", Fault::Schema))?;
        let diagnostic_validator = spec
            .contract_validator("diagnostic.v1")
            .map_err(|_| sanitize("/contracts", Fault::Schema))?;
        let condition_validator = spec
            .contract_validator("condition.v1")
            .map_err(|_| sanitize("/contracts", Fault::Schema))?;

        let refusal_validator = spec
            .contract_validator("refusal.v1")
            .map_err(|_| sanitize("/contracts", Fault::Schema))?;
        Ok(Self {
            uuid: conduit_loader::compile(&json!({"type":"string","format":"uuid"}))
                .map_err(|_| sanitize("/contracts", Fault::Schema))?,
            date_time: conduit_loader::compile(&json!({"type":"string","format":"date-time"}))
                .map_err(|_| sanitize("/contracts", Fault::Schema))?,
            record_validator,
            diagnostic_validator,
            condition_validator,
            refusal_validator,
        })
    }

    // Check every draw, even unused ones. A validator error can quote the evidence.
    pub(super) fn evidence(&self, evidence: &Value) -> Checked<()> {
        self.check_evidence(evidence, false)
    }

    // During preparation the values of earlier public captures are not yet known.
    // The execution check always validates their expansions.
    pub(super) fn check_evidence(&self, evidence: &Value, allow_symbols: bool) -> Checked<()> {
        let pending = |v: &Value| allow_symbols && v.as_str().is_some_and(|s| s.starts_with('$'));
        let ids = evidence["ids"]
            .as_array()
            .ok_or_else(|| problem("evidence-uuid", "/evidence/ids", "supply an array of UUIDs"))?;
        for (index, id) in ids.iter().enumerate() {
            if !pending(id) && !self.uuid.is_valid(id) {
                return Err(problem(
                    "evidence-uuid",
                    &format!("/evidence/ids/{index}"),
                    "supply a UUID",
                ));
            }
        }
        if !pending(&evidence["time"]) && !self.date_time.is_valid(&evidence["time"]) {
            return Err(problem(
                "evidence-time",
                "/evidence/time",
                "supply a date-time",
            ));
        }
        Ok(())
    }

    fn reply(&self, input: &Value, actual: &Value, c: &Context) -> Checked<()> {
        if ![
            "machine-observe",
            "machine-report",
            "invoke",
            "request",
            "submit-files",
            "register-project",
            "registration-orders",
            "install-archive",
            "resolve-project",
            "complete",
            "respond",
            "cancel",
            "setup-report",
            "list-tools",
        ]
        .iter()
        .any(|kind| input["kind"] == *kind)
        {
            return Ok(());
        }
        let reply = &actual["reply"];
        if let Some((reason, pointer)) = reason(reply, c) {
            let diagnostics = actual.pointer(pointer).and_then(Value::as_array);
            if !diagnostics.is_some_and(|ds| {
                ds.iter()
                    .any(|d| d["level"] == "error" && d["ruleId"].as_str().is_some_and(rule_id))
            }) {
                return Err(problem(
                    "IFC-050",
                    pointer,
                    "a reply with a reason must have an error diagnostic with a ruleId",
                ));
            }
            let diagnostics = diagnostics.unwrap();
            if reason == "refused"
                && (diagnostics.len() != 1
                    || diagnostics[0].pointer("/properties/refusal").is_none())
            {
                return Err(problem(
                    "ACC-056",
                    pointer,
                    "a refused reply must hold exactly one diagnostic with refusal properties",
                ));
            }
            for diagnostic in diagnostics {
                self.diagnostic_validator
                    .validate(diagnostic)
                    .map_err(|e| contract_error("diagnostic.v1", "/diagnostics", &e))?;
                if let Some(refusal) = diagnostic.pointer("/properties/refusal") {
                    self.refusal_validator
                        .validate(refusal)
                        .map_err(|e| contract_error("refusal.v1", "/properties/refusal", &e))?;
                }
            }
        }
        if reply["isError"] == true {
            let status = reply["_meta"]
                .get(format!("{}reason", c.meta_prefix))
                .or_else(|| reply["_meta"].get(format!("{}outcome", c.meta_prefix)))
                .and_then(Value::as_str)
                .unwrap_or("");
            let messages: Vec<&str> = reply["structuredContent"]["diagnostics"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|d| d["level"] == "error")
                .filter_map(|d| d["message"]["text"].as_str())
                .collect();
            let text = if messages.is_empty() {
                status.into()
            } else {
                format!("{status}: {}", messages.join(" "))
            };
            if reply["content"][0] != json!({"type":"text","text":text}) {
                return Err(
                    "IFC-025: first text block must match the outcome and final error messages"
                        .into(),
                );
            }
        }
        Ok(())
    }
    pub(super) fn run(
        &self,
        input: &Value,
        actual: &Value,
        state: &State,
        next: &State,
        context: &Context,
        known: &BTreeSet<String>,
    ) -> Checked<()> {
        let kind = input["kind"].as_str().ok_or("input has no kind")?;
        self.reply(input, actual, context)?;
        if matches!(kind, "machine-observe" | "machine-report") {
            let reply = &actual["reply"];
            if ((kind == "machine-observe" || reply["accepted"] == false)
                && actual["records"] != json!([]))
                || actual["external_intents"] != json!([])
                || next.objects != state.objects
            {
                return Err(
                    "OBS-001: report changed objects, wrote records or caused effects".into(),
                );
            }
            if reply["accepted"] == false {
                if state != next || reply["reason"] != "invalid" {
                    return Err(
                        "MCH-021: invalid observation changed state or lacks its reason".into(),
                    );
                }
            } else if kind == "machine-observe" {
                let id = input["evidence"]["ids"][0]
                    .as_str()
                    .ok_or("missing observation allocation")?;
                let mut allocated = state.allocated_ids.clone();
                if !allocated.insert(id.into())
                    || next.allocated_ids != allocated
                    || reply["observation"] != json!({"id":id,"machine":input["machine"]})
                    || !reply["provider"].is_string()
                {
                    return Err("MCH-021: observation lacks its fresh ID or binding".into());
                }
            } else {
                let mut allocated = state.allocated_ids.clone();
                let mut expected = json!({"accepted":true});
                if let Some(actions) = reply.get("pendingAction") {
                    let id = actions[0].as_str().ok_or("MCH-022: missing action ID")?;
                    let guest = &input["observation"]["machine"];
                    let mut open =
                        next.pending_actions
                            .values()
                            .map(|e| &e["action"])
                            .filter(|a| {
                                a["kind"] == "admission"
                                    && a["subject"][0]["id"] == *guest
                                    && a.get("answer").is_none()
                            });
                    let action = open.next().ok_or("MCH-022: missing pending admission")?;
                    if open.next().is_some()
                        || action["id"] != id
                        || action["subject"][0]["kind"] != "Machine"
                        || action["subject"].as_array().is_none_or(|v| v.len() != 1)
                        || action["evidence"] != json!([])
                    {
                        return Err(
                            "MCH-022: duplicate, misdirected or unprotected admission".into()
                        );
                    }
                    if let Some(old) = state.pending_actions.get(id) {
                        if old["action"] != *action {
                            return Err("MCH-022: refresh changed the action or its expiry".into());
                        }
                    } else if input["evidence"]["ids"][0] != id || !allocated.insert(id.into()) {
                        return Err("PND-001: admission lacks a fresh allocation".into());
                    }
                    expected["pendingAction"] = json!([id]);
                }
                for (id, e) in &next.pending_actions {
                    if e["action"]["kind"] == "notice"
                        && !state.pending_actions.contains_key(id)
                        && (e["action"]["subject"][0]["id"] != input["observation"]["machine"]
                            || input["evidence"]["ids"][0] != *id
                            || !allocated.insert(id.clone()))
                    {
                        return Err(
                            "MCH-028: new Machine notice has no unique allocation for this guest"
                                .into(),
                        );
                    }
                }
                report_losses(input, actual, state, next, &mut allocated)?;
                if *reply != expected || next.allocated_ids != allocated {
                    return Err("MCH-021: unexpected report result or allocation".into());
                }
            }
        }
        if kind == "first-start" && actual["reply"]["started"] == true {
            first_start_record(&actual["records"], &input["evidence"]["ids"], next)?;
        }
        if let Some(decisions) = actual["decisions"].as_array() {
            for d in decisions {
                decision_promises(d, known)?;
            }
            for r in next.records.iter().chain(
                actual["records"]
                    .as_array()
                    .ok_or("transition has no records")?
                    .iter(),
            ) {
                self.record_validator
                    .validate(r)
                    .map_err(|e| contract_error("record.v1", "/records", &e))?;
                if record_kind(r).is_none() {
                    return Err("undocumented record event type".into());
                }
                if r["type"] == "provider-call" {
                    for field in [
                        "serving",
                        "conduit",
                        "consumer",
                        "idempotencyKey",
                        "filters",
                    ] {
                        if r["data"].get(field).is_some() {
                            return Err(problem(
                                "IFC-055 / REC-002",
                                &format!("/records/data/{field}"),
                                "provider record contains a forbidden field",
                            ));
                        }
                    }
                }
            }
            let appended = actual["records"].as_array().ok_or("missing records")?;
            let mut retained = if kind == "restore-state" && input["records_purged"] == true {
                vec![]
            } else {
                state.records.clone()
            };
            // A successful purge is the only core transition permitted to remove records.
            let purged: BTreeSet<String> = appended
                .iter()
                .filter(|r| r["data"]["action"] == "records-purged")
                .flat_map(|r| r["data"]["purged"].as_array().into_iter().flatten())
                .map(|r| format!("{}:{}", r["source"], r["id"]))
                .collect();
            retained.extend(appended.iter().cloned());
            retained.retain(|r| !purged.contains(&format!("{}:{}", r["source"], r["id"])));
            if next.records != retained {
                return Err("REC-003: records were changed or omitted from the transition".into());
            }
        }
        if actual.get("decisions").is_some() {
            records::transition(actual, state, next, context, input["key"].as_str())
                .map_err(|d| d.field("/records"))?;
        }
        for condition in next
            .objects
            .iter()
            .flat_map(|o| o["status"]["conditions"].as_array().into_iter().flatten())
            .chain(
                actual["reply"]["structuredContent"]["status"]["conditions"]
                    .as_array()
                    .into_iter()
                    .flatten(),
            )
        {
            self.condition_validator
                .validate(condition)
                .map_err(|e| contract_error("condition.v1", "/conditions", &e))?;
        }
        for diagnostics in [
            actual.get("diagnostics"),
            actual.get("reply").and_then(|r| r.get("diagnostics")),
        ]
        .into_iter()
        .flatten()
        {
            for d in diagnostics.as_array().ok_or("invalid diagnostic array")? {
                self.diagnostic_validator
                    .validate(d)
                    .map_err(|e| contract_error("diagnostic.v1", "/diagnostics", &e))?;
            }
        }

        Ok(())
    }
}

/// Reason and diagnostic place, measured from a step result, shared with portable assertions.
pub(super) fn reason<'a>(reply: &'a Value, c: &Context) -> Option<(&'a str, &'static str)> {
    if let Some(reason) = reply["reason"].as_str() {
        return Some((reason, "/reply/diagnostics"));
    }
    if let Some(reason) = reply["_meta"]
        .get(format!("{}reason", c.meta_prefix))
        .and_then(Value::as_str)
    {
        return Some((reason, "/reply/structuredContent/diagnostics"));
    }
    reply["error"]["data"]
        .get(format!("{}reason", c.meta_prefix))
        .and_then(Value::as_str)
        .map(|reason| (reason, "/reply/error/data/diagnostics"))
}
pub(super) fn rule_id(rule: &str) -> bool {
    rule.split_once('-').is_some_and(|(prefix, digits)| {
        !prefix.is_empty()
            && prefix.bytes().all(|b| b.is_ascii_uppercase())
            && digits.len() == 3
            && digits.bytes().all(|b| b.is_ascii_digit())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn product_pointers_stop_before_dynamic_map_keys() {
        let marker = "b19ed1f1-6980-4518-a2a7-cf47a962d778";
        let contract = jsonschema::validator_for(&json!({
            "properties":{"data":{"items":{"properties":{"models":{
                "additionalProperties":{"type":"number"}
            }}}}}
        }))
        .unwrap();
        let value = json!({"data":[{"models":{(marker):false}}]});
        let error = contract.validate(&value).unwrap_err();
        assert!(error.instance_path().as_str().contains(marker));
        let text = contract_error("record.v1", "/records", &error).to_string();
        assert!(text.contains("/records/data/0/models:") && !text.contains(marker));
    }

    #[test]
    fn first_start_check_follows_the_machine_across_record_and_id_orders() {
        let state = State {
            objects: vec![
                json!({"kind":"Machine","id":"guest"}),
                json!({"kind":"Pool","id":"core","first_start":true}),
                json!({"kind":"Machine","id":"local","first_start":true}),
            ],
            ..State::default()
        };
        let ids = json!(["ready", "core", "guest", "local"]);
        let ready = json!({"id":"ready","type":"object-change","data":{
            "check":"first-start","target":"local","action":"lifecycle-changed",
            "previous":"registered","state":"ready"
        }});
        let other = json!({"data":{"target":"core"}});
        for records in [json!([ready, other]), json!([other, ready])] {
            first_start_record(&records, &ids, &state).unwrap();
        }
        for records in [json!([other]), json!([ready, ready])] {
            assert!(first_start_record(&records, &ids, &state).is_err());
        }
        for target in ["core", "guest"] {
            let mut wrong = ready.clone();
            wrong["data"]["target"] = json!(target);
            assert!(first_start_record(&json!([wrong]), &ids, &state).is_err());
        }
    }

    #[test]
    fn decision_accepts_a_deleted_promise_still_cited_by_the_controller() {
        for id in DELETED_DECISION_PROMISES {
            decision_promises(&json!({"promises":[id]}), &BTreeSet::new()).unwrap();
        }
    }

    #[test]
    fn decision_rejects_a_promise_neither_defined_nor_listed() {
        assert_eq!(
            decision_promises(&json!({"promises":["UNKNOWN-999"]}), &BTreeSet::new()).unwrap_err(),
            Diagnostic::from("decision lacks a requiring known promise")
        );
    }

    #[test]
    fn deleted_decision_promises_are_not_defined_in_the_spec() {
        fn check(directory: &Path) {
            for entry in std::fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    check(&path);
                } else if let Ok(text) = std::fs::read_to_string(&path) {
                    for line in text.lines() {
                        if let Some(id) = line.strip_prefix("- id: ") {
                            assert!(
                                !DELETED_DECISION_PROMISES.contains(&id.trim()),
                                "{} defines {}",
                                path.display(),
                                id
                            );
                        }
                    }
                }
            }
        }
        check(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../spec"));
    }

    fn fixture() -> (Checks, Context) {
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
        (Checks::new(&spec).unwrap(), c)
    }
    #[test]
    fn refusal_causes_match_spec_table_verbatim() {
        let text = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../spec/conventions/access.yaml"),
        )
        .unwrap();
        let pinned = conduit_controller::explain::REFUSAL_CAUSES;
        let rows = text
            .split_once("- id: ACC-056")
            .unwrap()
            .1
            .split("- id: ACC-057")
            .next()
            .unwrap();
        let missing: Vec<_> = rows
            .lines()
            .filter_map(|l| l.strip_prefix("    | ")?.split_once(" | "))
            .filter(|(rule, _)| {
                rule.bytes().next().is_some_and(|b| b.is_ascii_uppercase()) && *rule != "Rule"
            })
            .filter(|(rule, _)| !pinned.iter().any(|(r, _)| r == rule))
            .map(|(rule, _)| rule)
            .collect();
        assert_eq!(
            missing,
            [
                "ACC-008",
                "FLEET-012",
                "HOOK-005",
                "ACC-058",
                "ACC-064",
                "PRP-001",
                "PRP-002",
                "PRP-004",
                "CON-008",
                "CON-031",
                "MCH-015",
                "CLT-011",
                "IFC-016",
                "IMP-008"
            ]
        );
        for (rule, cause) in pinned {
            assert!(
                text.lines()
                    .any(|l| l == format!("    | {rule} | {cause} |")),
                "{rule}"
            );
        }
    }
    #[test]
    fn reason_checks_reject_each_fault_at_all_three_places() {
        let (checks, c) = fixture();
        let input = json!({"kind":"invoke"});
        for (base, place) in [
            (json!({"reason":"refused"}), "/reply/diagnostics"),
            (
                json!({"_meta":{"test/reason":"refused"}}),
                "/reply/structuredContent/diagnostics",
            ),
            (
                json!({"error":{"data":{"test/reason":"refused"}}}),
                "/reply/error/data/diagnostics",
            ),
        ] {
            for diagnostics in [
                Value::Null,
                json!([]),
                json!([{"ruleId":"bad","level":"error"}]),
                json!([{"ruleId":"ACC-001","level":"warning"}]),
            ] {
                let mut actual = json!({"reply":base});
                insert(&mut actual, place, diagnostics);
                assert_eq!(
                    checks.reply(&input, &actual, &c).unwrap_err(),
                    problem(
                        "IFC-050",
                        place,
                        "a reply with a reason must have an error diagnostic with a ruleId"
                    )
                );
            }
            for ds in [
                json!([{"ruleId":"ACC-001","level":"error"}]),
                json!([{"ruleId":"ACC-001","level":"error"},{"ruleId":"ACC-001","level":"error"}]),
            ] {
                let mut actual = json!({"reply":base});
                insert(&mut actual, place, ds.clone());
                assert_eq!(
                    checks.reply(&input, &actual, &c).unwrap_err(),
                    problem(
                        "ACC-056",
                        place,
                        "a refused reply must hold exactly one diagnostic with refusal properties"
                    )
                );
            }
            let mut actual = json!({"reply":base});
            insert(
                &mut actual,
                place,
                json!([{"ruleId":"ACC-001","level":"error","message":{"text":"cause"},"properties":{"refusal":{"tier":1,"operation":"tool","named":{},"cause":"Cause.","exists":true}}}]),
            );
            assert!(
                checks
                    .reply(&input, &actual, &c)
                    .unwrap_err()
                    .to_string()
                    .contains("rule=refusal.v1")
            );
            insert(
                &mut actual,
                place,
                json!([{"ruleId":"ACC-001","level":"error","properties":{"refusal":{"tier":1}}}]),
            );
            assert!(
                checks
                    .reply(&input, &actual, &c)
                    .unwrap_err()
                    .to_string()
                    .contains("rule=diagnostic.v1")
            );
        }
    }
    fn insert(actual: &mut Value, path: &str, value: Value) {
        let parts: Vec<_> = path.trim_start_matches('/').split('/').collect();
        let mut at = actual;
        for key in &parts[..parts.len() - 1] {
            if !at[*key].is_object() {
                at[*key] = json!({});
            }
            at = &mut at[*key];
        }
        at[parts[parts.len() - 1]] = value;
    }
    #[test]
    fn first_text_checks_final_messages_and_excludes_non_requests() {
        let (checks, c) = fixture();
        let mut actual = json!({"reply":{"isError":true,"_meta":{"test/outcome":"failed"},"content":[{"type":"text","text":"failed"}],"structuredContent":{"diagnostics":[{"ruleId":"LIF-020","level":"error","message":{"text":"final"}}]}}});
        assert_eq!(
            checks
                .reply(&json!({"kind":"complete"}), &actual, &c)
                .unwrap_err(),
            Diagnostic::from(
                "IFC-025: first text block must match the outcome and final error messages"
            )
        );
        actual["reply"]["content"][0]["text"] = json!("failed: final");
        checks
            .reply(&json!({"kind":"complete"}), &actual, &c)
            .unwrap();
        for kind in ["load", "read", "translate"] {
            checks
                .reply(
                    &json!({"kind":kind}),
                    &json!({"reply":{"reason":"invalid"}}),
                    &c,
                )
                .unwrap();
        }
    }
}
