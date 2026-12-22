//! Required-field and ordering checks in addition to the permissive record.v1 schema.
use super::*;

pub(super) fn transition(
    actual: &Value,
    before: &State,
    state: &State,
    context: &Context,
    supplied_key: Option<&str>,
) -> Checked<()> {
    let records = actual["records"].as_array().ok_or("records absent")?;
    // Compare the request itself, even when no invocation was allocated. Child
    // invocations can have their own keys, so check the outer access and ending.
    if let Some(key) = supplied_key
        && !records.is_empty()
    {
        for kind in ["access-decision", "request-ended"] {
            if kind == "request-ended" && actual["reply"]["pending"] == true {
                continue;
            }
            let r = if kind == "access-decision" {
                records.iter().find(|r| r["type"] == kind)
            } else {
                records.iter().rev().find(|r| r["type"] == kind)
            }
            .ok_or_else(|| {
                problem(
                    "REC-001",
                    &format!("/records/{kind}"),
                    "keyed request lacks a required record",
                )
            })?;
            if r["data"]["idempotencyKey"] != key {
                return Err(problem(
                    "REC-002",
                    &format!("/records/{kind}/data/idempotencyKey"),
                    "record lacks the supplied request key",
                ));
            }
        }
    }
    let list = format!("{}#list.v1", context.core_package);
    // A newly retained list always describes the current objects.
    for v in &state.invocations {
        if v["state"] == "succeeded"
            && v.get("retained").is_some()
            && !before.invocations.contains(v)
        {
            let output = &v["retained"]["outputs"];
            if v["operation"] == list {
                machine_rows(output, state)?;
            }
            builtin_output(&v["operation"], output, context)?;
        }
    }
    let reply = &actual["reply"];
    if reply["_meta"][format!("{}outcome", context.meta_prefix)] == "succeeded" {
        let id = &reply["_meta"][format!("{}invocation", context.meta_prefix)];
        let v = state
            .invocations
            .iter()
            .find(|v| v["id"] == *id)
            .ok_or("succeeded reply lacks its invocation")?;
        let output = &reply["structuredContent"];
        if v["operation"] == list {
            // OPS-009 returns the result checked on the original dispatch. A
            // Machine on that list may since have been removed or replaced.
            let prior = before.invocations.iter().find(|old| {
                old["id"] == *id
                    && old["state"] == "succeeded"
                    && old["attempt"].is_u64()
                    && old["attempt"] == v["attempt"]
            });
            if let Some(old) = prior {
                if supplied_key.is_none()
                    || old["key"].as_str() != supplied_key
                    || old != v
                    || records.iter().any(|r| {
                        r["type"] == "invocation-dispatched" && r["data"]["invocation"] == *id
                    })
                {
                    return Err(
                        "OPS-009: list repeat changed its invocation or dispatched again".into(),
                    );
                }
                if old["retained"].get("outputs") != Some(output)
                    || old["retained"]["content"] != reply["content"]
                {
                    return Err("OPS-009: list repeat changed the retained result".into());
                }
            } else {
                machine_rows(output, state)?;
            }
        }
        builtin_output(&v["operation"], output, context)?;
    }
    if records
        .iter()
        .any(|r| r["data"]["action"] == "records-purged")
        && before
            .invocations
            .iter()
            .any(|v| !state.invocations.contains(v))
    {
        return Err("REC-004 / OPS-008: purge changed the invocation index".into());
    }
    let mut ids = BTreeSet::new();
    for r in &state.records {
        if !ids.insert((r["source"].to_string(), r["id"].to_string())) {
            return Err("REC-003: duplicate occurrence identity".into());
        }
    }
    for (position, r) in records.iter().enumerate() {
        let data = &r["data"];
        if r["source"] != context.record_source {
            return Err("DL8: undocumented record source".into());
        }
        if data["operation"]
            .as_str()
            .is_some_and(|op| context.is_run_operation(op))
            && (data["inputs"].get("identity").is_some() || data["inputs"].get("secrets").is_some())
        {
            return Err("IFC-058 / REC-002: run record contains identity or secrets".into());
        }
        if r["type"] == "access-decision"
            && data["permitted"] == false
            && data.get("reason").is_none()
        {
            return Err("REC-001: refused access lacks its reason".into());
        }
        if r["type"] == "provider-call" {
            let fetch = data["operation"] == format!("{}#fetch-package.v1", context.core_package);
            if fetch && (data.get("invocation").is_some() || data.get("serving").is_some()) {
                return Err("IFC-055: fetch-package has no invocation or serving ID".into());
            }
            for f in ["target", "operation"]
                .into_iter()
                .chain(fetch.then_some("caller"))
            {
                if !data[f].is_string() {
                    return Err(problem(
                        "REC-002",
                        &format!("/records/data/{f}"),
                        "provider call lacks required field",
                    ));
                }
            }
            if [
                "start-instance.v1",
                "stop-instance.v1",
                "inspect-instance.v1",
            ]
            .iter()
            .any(|n| data["operation"] == format!("{}#{n}", context.core_package))
                && !r["subject"].is_string()
            {
                return Err("REC-002: provider run record lacks CloudEvent subject".into());
            }
        }
        if ["invocation-dispatched", "invocation-ended"]
            .iter()
            .any(|kind| r["type"] == *kind)
        {
            let v = state
                .invocations
                .iter()
                .find(|v| v["id"] == data["invocation"])
                .ok_or("REC-002: invocation record lacks an index entry")?;
            for (field, stored) in [
                ("caller", "caller"),
                ("target", "target"),
                ("operation", "operation"),
                ("idempotencyKey", "key"),
                ("serving", "serving"),
            ] {
                if let Some(expected) = v.get(stored).filter(|v| !v.is_null())
                    && data.get(field) != Some(expected)
                {
                    return Err(problem(
                        "REC-002",
                        &format!("/records/data/{field}"),
                        "record differs from its invocation",
                    ));
                }
            }
            if v["conduit"].is_string() {
                for (field, stored) in [("consumer", "sender"), ("conduit", "conduit")] {
                    if data[field] != v[stored] {
                        return Err(problem(
                            "REC-002",
                            &format!("/records/data/{field}"),
                            "invocation record lacks required field",
                        ));
                    }
                }
            }
            if r["type"] == "invocation-dispatched" && v["hook"] != true {
                let permitted = |r: &Value| {
                    r["type"] == "access-decision"
                        && r["data"]["invocation"] == v["id"]
                        && r["data"]["permitted"] == true
                };
                let earlier = |r: &Value| {
                    permitted(r)
                        && data["attempt"].as_u64().is_some()
                        && data["attempt"] == v["attempt"]
                        && r["data"]["attempt"] == data["attempt"]
                };
                if !records[..position].iter().any(permitted) && !before.records.iter().any(earlier)
                {
                    return Err(
                        "ACC-002 / REC-001: dispatch has no preceding permitted access record"
                            .into(),
                    );
                }
            }
            if r["type"] == "invocation-ended" && data.get("outcome").is_none() {
                return Err("REC-002: invocation ending lacks outcome".into());
            }
        }
    }
    // Invocation outputs must retain every portable inspection part. In particular, records
    // are compared as an exact ordered list, rather than accepting a projected subsequence.
    let output = &actual["reply"]["structuredContent"];
    if output.get("declared").is_some() && output.get("records").is_some() {
        let o = state
            .objects
            .iter()
            .find(|o| o["id"] == output["id"])
            .ok_or("LIF-013: inspected object absent")?;
        if o["kind"] == "Machine" && o.get("spec").is_none() {
            let status = &output["status"];
            if !status["available"].is_boolean()
                || output["declared"].get("facts").is_some()
                || output["declared"].get("status").is_some()
            {
                return Err("OBS-001: Machine inspection lost availability or mixed observations into declared".into());
            }
            if o["state"] != "ready" && o["first_start"] != true {
                let hidden = status["facts"]
                    .as_object()
                    .is_none_or(|facts| facts.keys().any(|k| k != "reachable"))
                    || [
                        "sharing",
                        "hostname",
                        "labels",
                        "runtimeIdentity",
                        "providerId",
                    ]
                    .iter()
                    .any(|k| status.get(*k).is_some())
                    || status["conditions"].as_array().is_none_or(|conditions| {
                        conditions.iter().any(|c| {
                            !matches!(
                                c["type"].as_str(),
                                Some("machine-reachable" | "machine-platform-mismatch")
                            )
                        })
                    });
                if hidden {
                    return Err(
                        "MCH-021: inspection disclosed a withheld Machine observation".into(),
                    );
                }
            }
        }
        let mut packages = output["packages"].clone();
        if let Some(items) = packages.as_array_mut() {
            for item in items.iter_mut().filter_map(Value::as_object_mut) {
                item.remove("documents");
            }
        }
        let stored_packages = o.get("packages").cloned().unwrap_or_else(|| {
            json!([{
                "address": context.core_package,
                "version": context.builtin.as_ref().and_then(|b| b.manifest.as_ref())
                    .map(|m| m["version"].clone()).unwrap_or(Value::Null),
            }])
        });
        if output["revision"] != o["revision"] || packages != stored_packages {
            return Err("LIF-013: inspection omitted object identities or packages".into());
        }
        if o.get("state").is_some() && output["status"]["state"] != o["state"] {
            return Err("LIF-013: inspection omitted lifecycle state".into());
        }
        if o.get("spec").is_some() && output["status"].get("state").is_some() {
            return Err("LIF-012: template inspection has a lifecycle state".into());
        }
        if output["declared"]["config"] != o["config"] {
            return Err("LIF-013: inspection omitted resolved configuration".into());
        }
        let own_invocation =
            &actual["reply"]["_meta"][format!("{}invocation", context.meta_prefix)];
        let relevant: BTreeSet<_> = state
            .invocations
            .iter()
            .filter(|v| {
                v["target"] == o["id"]
                    || v["object"] == o["id"]
                    || references(&v["arguments"], &o["id"])
                    || v["input_objects"]
                        .as_array()
                        .is_some_and(|ids| ids.contains(&o["id"]))
            })
            .map(|v| v["id"].to_string())
            .collect();
        let unknown: Vec<_> = state
            .invocations
            .iter()
            .filter(|v| v["state"] == "unknown" && relevant.contains(&v["id"].to_string()))
            .map(|v| v["id"].clone())
            .collect();
        if o.get("spec").is_none() && output["status"]["unreconciled"] != json!(unknown) {
            return Err("LIF-013 / OPS-008: inspection omitted an unknown invocation".into());
        }
        let expected: Vec<_> = state
            .records
            .iter()
            .filter(|r| {
                if r["data"]["invocation"] == *own_invocation
                    && ["invocation-ended", "request-ended"]
                        .iter()
                        .any(|k| r["type"] == *k)
                {
                    return false;
                }
                r["subject"] == o["id"]
                    || [
                        "target",
                        "object",
                        "caller",
                        "consumer",
                        "conduit",
                        "fleet",
                        "loginResource",
                    ]
                    .iter()
                    .any(|f| r["data"][f] == o["id"])
                    || (r["type"] == "pending-action-answered"
                        && r["data"]["answer"]["subject"]
                            .as_array()
                            .is_some_and(|items| items.iter().any(|item| item["id"] == o["id"])))
                    || references(&r["data"]["inputs"], &o["id"])
                    || relevant.contains(&r["data"]["invocation"].to_string())
                    || relevant.contains(&r["data"]["serving"].to_string())
            })
            .cloned()
            .map(|mut record| {
                // REC-008. Compare the public Machine answer in its original
                // position. The stored notice retains the neighbors it named.
                if state.trust.active().is_ok()
                    && record["type"] == "pending-action-answered"
                    && record["data"]["answer"]["subject"][0]["kind"] == "Machine"
                    && matches!(
                        record["data"]["answer"]["kind"].as_str(),
                        Some("notice" | "admission")
                    )
                {
                    record["data"]["answer"]["evidence"] = json!([]);
                }
                record
            })
            .collect();
        if output["records"] != json!(expected) {
            return Err("LIF-013 / REC-005: inspection omitted, added or reordered records".into());
        }
        if output["recordGaps"] != json!(state.record_gaps)
            || output["recordsComplete"] != state.record_gaps.is_empty()
        {
            return Err("REC-006: inspection hid a record gap".into());
        }
    }
    Ok(())
}
// OPS-036 lists are sets. Use the committed ID, never the position or a
// self-reported lifecycle state, to decide what a Machine row may disclose.
fn machine_rows(output: &Value, state: &State) -> Checked<()> {
    for row in output["objects"].as_array().into_iter().flatten() {
        let stored = state.objects.iter().find(|o| o["id"] == row["id"]);
        if row["kind"] != "Machine" && !stored.is_some_and(|o| o["kind"] == "Machine") {
            continue;
        }
        let machine = stored
            .filter(|o| o["kind"] == row["kind"] && o["name"] == row["name"])
            .ok_or("OPS-036: list row does not identify the stored Machine")?;
        let template = machine.get("spec").is_some();
        if row["template"] != template {
            return Err("OPS-036: Machine row disagrees with its stored template flag".into());
        }
        let mut fields = row.as_object().unwrap().keys();
        if template {
            if fields.any(|k| !matches!(k.as_str(), "kind" | "id" | "name" | "template")) {
                return Err("LIF-012: Machine template list row includes object fields".into());
            }
            continue;
        }
        if row["state"] != machine["state"] {
            return Err("OPS-036: Machine list row changed the stored lifecycle state".into());
        }
        if machine["state"] != "ready"
            && machine["first_start"] != true
            && fields.any(|key| {
                !matches!(
                    key.as_str(),
                    "kind"
                        | "name"
                        | "id"
                        | "template"
                        | "state"
                        | "revision"
                        | "type"
                        | "host"
                        | "platform"
                        | "lease"
                        | "exclusive"
                        | "available"
                        | "reachable"
                        | "disconnected"
                        | "isolation"
                )
            })
        {
            return Err("MCH-021: list disclosed a withheld Machine observation".into());
        }
    }
    Ok(())
}

fn builtin_output(operation: &Value, output: &Value, context: &Context) -> Checked<()> {
    let Some(name) = operation
        .as_str()
        .and_then(|op| op.strip_prefix(&format!("{}#", context.core_package)))
    else {
        return Ok(());
    };
    let (scope, core) = context
        .core_environment
        .scopes
        .iter()
        .find(|(_, s)| s.address == context.core_package)
        .ok_or("core schema scope absent")?;
    let contract = core
        .contracts
        .get(name)
        .ok_or("built-in output contract absent")?;
    if let Some(schema) = contract["spec"].get("outputSchema")
        && !context
            .core_environment
            .valid(scope, schema, output, &context.core_package)
            .map_err(|_| sanitize("/reply", Fault::Schema))?
    {
        return Err(problem(
            "outputSchema",
            "/reply/structuredContent",
            "built-in output violates outputSchema",
        ));
    }
    Ok(())
}
fn references(value: &Value, id: &Value) -> bool {
    match value {
        Value::Object(m) => m.get("id") == Some(id) || m.values().any(|v| references(v, id)),
        Value::Array(a) => a.iter().any(|v| references(v, id)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> Context {
        Context {
            builtin: None,
            core_package: "test.core".into(),
            meta_prefix: "test/".into(),
            templates: BTreeMap::new(),
            own_launch_receiver: false,
            credential_enforcer: false,
            record_source: "urn:test".into(),
            core_environment: conduit_controller::schemas::Environment {
                scopes: BTreeMap::new(),
            },
        }
    }

    #[test]
    fn supplied_key_is_required_on_both_records_without_an_invocation() {
        let state = State::default();
        let valid = json!({"records":[
            {"source":"urn:test","type":"access-decision","data":{"permitted":false,"reason":"refused","idempotencyKey":"key"}},
            {"source":"urn:test","type":"request-ended","data":{"reason":"refused","idempotencyKey":"key"}}
        ],"reply":{}});
        assert!(transition(&valid, &state, &state, &context(), Some("key")).is_ok());
        for indices in [vec![0], vec![1], vec![0, 1]] {
            let mut omitted = valid.clone();
            for i in indices {
                omitted["records"][i]["data"]
                    .as_object_mut()
                    .unwrap()
                    .remove("idempotencyKey");
            }
            assert!(transition(&omitted, &state, &state, &context(), Some("key")).is_err());
        }
        let mut wrong = valid;
        wrong["records"][1]["data"]["idempotencyKey"] = json!("another-key");
        assert!(transition(&wrong, &state, &state, &context(), Some("key")).is_err());
    }

    #[test]
    fn builtin_output_schema_rejects_status_without_state() {
        let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let spec = Specification::read(&repository.join("spec")).unwrap();
        let mut c = context();
        c.core_package = spec.names().core_package.clone();
        c.core_environment =
            schemas::environment(&repository, &json!({"environment":{"scopes":{}}}), &spec)
                .unwrap();
        let operation = json!(format!("{}#inspect.v1", c.core_package));
        let mut output = json!({"id":"00000000-0000-4000-8000-000000000001","revision":"r1",
            "packages":[],"declared":{},"records":[],"recordGaps":[],"recordsComplete":true});
        assert!(builtin_output(&operation, &output, &c).is_ok());
        output["status"] = json!({"conditions":[],"unreconciled":[]});
        assert!(builtin_output(&operation, &output, &c).is_err());
        output["status"]["state"] = json!("registered");
        assert!(builtin_output(&operation, &output, &c).is_ok());
        output["status"]["isolation"] = json!("unknown");
        assert!(builtin_output(&operation, &output, &c).is_err());
        output["status"]
            .as_object_mut()
            .unwrap()
            .remove("isolation");
        output["status"]["state"] = json!("invented-template-state");
        assert!(builtin_output(&operation, &output, &c).is_err());
    }

    #[test]
    fn builtin_output_schema_rejects_documents_in_implementation_packages() {
        let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let spec = Specification::read(&repository.join("spec")).unwrap();
        let c = Context {
            core_package: spec.names().core_package.clone(),
            core_environment: schemas::environment(
                &repository,
                &json!({"environment":{"scopes":{}}}),
                &spec,
            )
            .unwrap(),
            ..context()
        };
        let operation = json!(format!("{}#inspect.v1", c.core_package));
        let digest = format!("sha256:{}", "1".repeat(64));
        let package = json!({"address":"example.org/demo","digest":digest});
        let documents = json!([{"kind":"Schema","name":"note.v1","digest":digest}]);
        let read = "example.org/demo#read.v1";
        let mut output = json!({
            "id":"object","revision":"r1","packages":[package],"declared":{},"records":[],
            "recordGaps":[],"recordsComplete":true,
            "implementations":{read:{"selection":"example.org/demo#reader","package":package}}
        });
        output["packages"][0]["documents"] = documents.clone();
        builtin_output(&operation, &output, &c)
            .expect("documents are valid on a submission package");

        output["implementations"][read]["package"]["documents"] = documents;
        let error = builtin_output(&operation, &output, &c)
            .expect_err("the schema must reject documents on an implementation's package");
        assert!(
            error
                .to_string()
                .contains("built-in output violates outputSchema"),
            "{error}"
        );
    }

    #[test]
    fn optional_schema_members_remain_required_where_they_apply() {
        let mut state = State::default();
        state.invocations.push(json!({"id":"invocation","caller":"caller","sender":"consumer","target":"target","conduit":"conduit","operation":"test.core#write.v1","key":"key","serving":"parent"}));
        let data = json!({"invocation":"invocation","caller":"caller","consumer":"consumer","target":"target","conduit":"conduit","operation":"test.core#write.v1","idempotencyKey":"key","serving":"parent"});
        let access = json!({"source":"urn:test","id":"access","type":"access-decision","data":{"invocation":"invocation","permitted":true}});
        let dispatch =
            json!({"source":"urn:test","id":"dispatch","type":"invocation-dispatched","data":data});
        let valid = json!({"records":[access,dispatch],"reply":{}});
        assert!(transition(&valid, &State::default(), &state, &context(), None).is_ok());
        for field in [
            "invocation",
            "caller",
            "consumer",
            "target",
            "conduit",
            "operation",
            "idempotencyKey",
            "serving",
        ] {
            let mut omitted = valid.clone();
            omitted["records"][1]["data"]
                .as_object_mut()
                .unwrap()
                .remove(field);
            assert!(
                transition(&omitted, &State::default(), &state, &context(), None).is_err(),
                "missing {field} passed"
            );
        }
        let reversed = json!({"records":[valid["records"][1],valid["records"][0]],"reply":{}});
        assert!(transition(&reversed, &State::default(), &state, &context(), None).is_err());
    }

    #[test]
    fn discovery_can_separate_access_and_dispatch_for_the_same_attempt() {
        let mut before = State::default();
        before.invocations.push(json!({"id":"call","attempt":2}));
        before.records.push(
            json!({"source":"urn:test","id":"access","type":"access-decision",
            "data":{"invocation":"call","attempt":2,"permitted":true}}),
        );
        let dispatch = json!({"records":[{"source":"urn:test","id":"dispatch","type":"invocation-dispatched",
            "data":{"invocation":"call","attempt":2}}],"reply":{}});
        assert!(transition(&dispatch, &before, &before, &context(), None).is_ok());
        for (field, invalid) in [
            ("invocation", json!("another")),
            ("attempt", json!(1)),
            ("permitted", json!(false)),
        ] {
            let mut unrelated = before.clone();
            unrelated.records[0]["data"][field] = invalid;
            assert!(transition(&dispatch, &unrelated, &before, &context(), None).is_err());
        }
        let mut stale_dispatch = dispatch.clone();
        stale_dispatch["records"][0]["data"]["attempt"] = json!(1);
        before.records[0]["data"]["attempt"] = json!(1);
        assert!(transition(&stale_dispatch, &before, &before, &context(), None).is_err());
    }

    #[test]
    fn inspection_cannot_hide_a_record_or_an_unknown_invocation() {
        let mut state = State::default();
        state.objects.push(
            json!({"id":"object","revision":"r","packages":[],"config":{},"state":"registered"}),
        );
        state
            .invocations
            .push(json!({"id":"unknown","target":"object","state":"unknown"}));
        state.records.push(json!({"source":"urn:test","id":"event","type":"object-change","data":{"target":"object"}}));
        let valid = json!({"records":[],"reply":{"structuredContent":{"id":"object","revision":"r","packages":[],"declared":{"config":{}},"status":{"state":"registered","unreconciled":["unknown"]},"records":state.records,"recordGaps":[],"recordsComplete":true}}});
        assert!(transition(&valid, &State::default(), &state, &context(), None).is_ok());
        for path in ["records", "status"] {
            let mut omitted = valid.clone();
            if path == "status" {
                omitted["reply"]["structuredContent"]["status"]["unreconciled"] = json!([]);
            } else {
                omitted["reply"]["structuredContent"]["records"] = json!([]);
            }
            assert!(transition(&omitted, &State::default(), &state, &context(), None).is_err());
        }
    }

    fn list_context() -> Context {
        let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let spec = Specification::read(&repository.join("spec")).unwrap();
        let mut c = context();
        c.core_package = spec.names().core_package.clone();
        c.core_environment =
            schemas::environment(&repository, &json!({"environment":{"scopes":{}}}), &spec)
                .unwrap();
        c
    }

    #[test]
    fn machine_list_repeat_requires_the_original_output_after_removal() {
        let c = list_context();
        let local = json!({"kind":"Machine","id":"00000000-0000-4000-8000-000000000001",
            "name":"local","template":false,"state":"ready"});
        let removed = json!({"kind":"Machine","id":"00000000-0000-4000-8000-000000000002",
            "name":"other","template":false,"state":"registered"});
        let original = json!({"objects":[local,removed],"packages":[],"tombstones":[]});
        let before = State {
            objects: vec![local.clone()],
            invocations: vec![
                json!({"id":"list","key":"snapshot","attempt":1,"state":"succeeded",
                "operation":format!("{}#list.v1", c.core_package),
                "retained":{"outputs":original,"content":[]}}),
            ],
            ..State::default()
        };
        let repeat = json!({"records":[],
            "decisions":[{"action":"answer-repeat","facts":{"invocation":"list"}}],
            "reply":{"_meta":{"test/outcome":"succeeded","test/invocation":"list"},
                "structuredContent":original,"content":[],"isError":false}});
        let check = |actual: &Value| transition(actual, &before, &before, &c, Some("snapshot"));

        // Returning today's perfectly valid list would lose the removed row.
        let mut changed = repeat.clone();
        changed["reply"]["structuredContent"]["objects"] = json!([local]);
        assert!(check(&changed).unwrap_err().to_string().contains("OPS-009"));
        for (key, value) in [
            ("name", json!("different")),
            ("template", json!(true)),
            ("state", json!("ready")),
            ("sharing", json!({"neighbors":1})),
        ] {
            let mut changed = repeat.clone();
            changed["reply"]["structuredContent"]["objects"][1][key] = value;
            assert!(
                check(&changed).unwrap_err().to_string().contains("OPS-009"),
                "{key}"
            );
        }
        check(&repeat).unwrap();
        assert!(transition(&repeat, &before, &before, &c, Some("fresh")).is_err());

        // Even an exact match must still satisfy the list output schema.
        let mut invalid = before.clone();
        invalid.invocations[0]["retained"]["outputs"]["objects"] = json!(false);
        let mut malformed = repeat.clone();
        malformed["reply"]["structuredContent"]["objects"] = json!(false);
        assert!(
            transition(&malformed, &invalid, &invalid, &c, Some("snapshot"))
                .unwrap_err()
                .to_string()
                .contains("outputSchema")
        );

        // A new attempt on the same invocation cannot reuse the historical rows.
        let mut retried = before.clone();
        retried.invocations[0]["attempt"] = json!(2);
        retried.invocations[0]["retained"]["outputs"]["objects"] = json!([local]);
        assert!(
            transition(&repeat, &before, &retried, &c, Some("snapshot"))
                .unwrap_err()
                .to_string()
                .contains("OPS-036")
        );

        let mut fresh = repeat.clone();
        fresh["decisions"] = json!([]);
        fresh["reply"]["_meta"]["test/invocation"] = json!("new");
        let mut next = before.clone();
        let mut invocation = before.invocations[0].clone();
        invocation["id"] = json!("new");
        invocation["key"] = json!("fresh");
        next.invocations.push(invocation);
        let check_fresh = |state: &State| {
            transition(&fresh, &before, state, &c, Some("fresh"))
                .unwrap_err()
                .to_string()
        };
        // Both newly retained output and a fresh reply must use current identities.
        assert!(check_fresh(&next).contains("OPS-036"));
        next.invocations[1]["retained"]["outputs"]["objects"] = json!([local]);
        assert!(check_fresh(&next).contains("OPS-036"));
    }

    #[test]
    fn machine_list_disclosure_follows_identity_in_any_order() {
        let c = list_context();
        let local = "00000000-0000-4000-8000-000000000001";
        let template = "00000000-0000-4000-8000-000000000002";
        let guest = "00000000-0000-4000-8000-000000000003";
        let state = State {
            objects: vec![
                json!({"kind":"Machine","id":local,"name":"local","first_start":true,"state":"ready"}),
                json!({"kind":"Machine","id":template,"name":"containers","spec":{}}),
                json!({"kind":"Machine","id":guest,"name":"lab-guest","state":"registered"}),
            ],
            invocations: vec![
                json!({"id":"list","state":"succeeded","operation":format!("{}#list.v1", c.core_package)}),
            ],
            ..State::default()
        };
        let check = |objects: &[Value]| {
            let actual = json!({"records":[],"reply":{
                "_meta":{"test/outcome":"succeeded","test/invocation":"list"},
                "structuredContent":{"objects":objects,"packages":[],"tombstones":[]}
            }});
            transition(&actual, &state, &state, &c, None)
        };
        let mut rows = [
            json!({"kind":"Machine","id":local,"name":"local","template":false,"state":"ready","available":true}),
            json!({"kind":"Machine","id":template,"name":"containers","template":true}),
            json!({"kind":"Machine","id":guest,"name":"lab-guest","template":false,"state":"registered","available":false}),
        ];
        check(&rows).unwrap();
        rows.swap(0, 1);
        check(&rows).unwrap();
        rows.swap(0, 1);
        rows.reverse();
        check(&rows).unwrap();
        for (key, value) in [
            ("sharing", json!({"neighbors":1,"socketHolders":"unknown"})),
            ("runtimeIdentity", json!("withheld")),
            ("facts", json!({"hostname":"withheld.example"})),
        ] {
            let mut leaked = rows.clone();
            leaked[0][key] = value;
            assert!(
                check(&leaked).unwrap_err().to_string().contains("MCH-021"),
                "{key}"
            );
        }
        let mut wrong_id = rows.clone();
        wrong_id[0]["id"] = json!(local);
        assert!(check(&wrong_id).is_err());
        let mut unknown = rows.clone();
        unknown[0]["isolation"] = json!("unknown");
        assert!(
            check(&unknown)
                .unwrap_err()
                .to_string()
                .contains("outputSchema")
        );
        rows[1]["available"] = json!(false);
        assert!(check(&rows).is_err());
    }

    #[test]
    fn machine_inspection_rejects_private_facts_and_changed_history() {
        let state = State {
            objects: vec![
                json!({"kind":"Machine","id":"m","revision":"r","packages":[],"config":{},"state":"registered"}),
            ],
            records: vec![
                json!({"source":"urn:test","id":"one","type":"object-change","data":{"target":"m"}}),
                json!({"source":"urn:test","id":"two","type":"object-change","data":{"target":"m"}}),
            ],
            ..State::default()
        };
        let valid = json!({"records":[],"reply":{"structuredContent":{"id":"m","revision":"r","packages":[],"declared":{"config":{}},"status":{"state":"registered","available":false,"facts":{},"conditions":[],"unreconciled":[]},"records":state.records,"recordGaps":[],"recordsComplete":true}}});
        let check = |v: &Value| transition(v, &State::default(), &state, &context(), None);
        check(&valid).unwrap();
        let mut leak = valid.clone();
        leak["reply"]["structuredContent"]["status"]["facts"]["runtimeIdentity"] =
            json!("private-runtime");
        assert!(check(&leak).unwrap_err().to_string().contains("MCH-021"));
        for records in [
            json!([state.records[0]]),
            json!([state.records[1], state.records[0]]),
        ] {
            let mut changed = valid.clone();
            changed["reply"]["structuredContent"]["records"] = records;
            assert!(check(&changed).unwrap_err().to_string().contains("REC-005"));
        }
    }
}
