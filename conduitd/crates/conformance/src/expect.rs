//! Expectations over step replies and state.
use super::*;
mod count;

#[derive(Clone, Copy)]
struct Report<'a> {
    known: &'a BTreeSet<String>,
    list: bool,
}

/// Maps are required-field projections; arrays are exact ordered sets/sequences. An empty
/// map asserts emptiness. Objects are compared in supplied allocation order, records in source order.
pub(super) fn projection(actual: &Value, expected: &Value, pointer: &'static str) -> Checked<()> {
    // Lookups have no authored field tree. Never use keys from a candidate
    // (even an unsuccessful one) to construct a diagnostic.
    project(actual, expected, &Value::Null, pointer, None)
}

// Only authored field names enter the pointer. A captured object may itself
// have IDs as keys, so stop building the path at the symbol that supplied it.
fn project(
    actual: &Value,
    expected: &Value,
    authored: &Value,
    pointer: &str,
    report: Option<Report<'_>>,
) -> Checked<()> {
    match (actual, expected) {
        (Value::Object(a), Value::Object(e)) if !e.is_empty() => {
            for (key, value) in e {
                let path = if authored.get(key).is_some() {
                    format!("{pointer}/{}", token(key))
                } else {
                    pointer.into()
                };
                let child = a
                    .get(key)
                    .ok_or_else(|| problem("projection", &path, "missing required field"))?;
                project(child, value, &authored[key], &path, report)?;
            }
            Ok(())
        }
        (Value::Object(a), Value::Object(e)) if e.is_empty() && !a.is_empty() => Err(
            Diagnostic::new("projection", pointer, Kind::Nonempty(a.len())),
        ),
        (Value::Array(a), Value::Array(e)) if a.len() == e.len() => {
            for (i, (av, ev)) in a.iter().zip(e).enumerate() {
                project(av, ev, &authored[i], &format!("{pointer}/{i}"), report)?;
            }
            Ok(())
        }
        (Value::Array(a), Value::Array(e)) => Err(Diagnostic::new(
            "projection",
            pointer,
            Kind::Count {
                expected: e.len(),
                found: a.len(),
                unmatched: report
                    .map(|r| count::unmatched(a, e, authored, pointer, r))
                    .unwrap_or_default(),
            },
        )),
        (a, e) if a == e => Ok(()),
        _ => Err(problem(
            "projection",
            pointer,
            "value differs from the expectation",
        )),
    }
}

/// Add state-derived fields before expectations and captures.
pub(super) fn prepare(actual: &mut Value, next: &State) -> Checked<()> {
    let mut object_ids = json!({});
    for o in next.objects.iter().filter(|o| o.get("spec").is_none()) {
        object_ids[o["kind"].as_str().ok_or("object kind absent")?]
            [o["name"].as_str().ok_or("object name absent")?] = o["id"].clone();
    }
    actual["objectIds"] = object_ids;
    let mut tombstone_ids = json!({});
    for stone in next.tombstones.values() {
        tombstone_ids[stone["object"]["kind"]
            .as_str()
            .ok_or("tombstone kind absent")?][stone["object"]["name"]
            .as_str()
            .ok_or("tombstone name absent")?] = stone["id"].clone();
    }
    actual["tombstoneIds"] = tombstone_ids;
    actual["tombstones"] = json!(next.tombstones.values().collect::<Vec<_>>());
    Ok(())
}

pub(super) fn framed(expected: &Value, actual: &Value, base: &Path, case: &Case) -> Checked<()> {
    let alias = expected["framed"]
        .as_str()
        .ok_or("missing framed expectation")?;
    let path = case
        .files
        .get(alias)
        .ok_or("undeclared framed file alias")?;
    let wanted =
        read_file(&base.join(path)).map_err(|_| sanitize("/expect/framed", Fault::Document))?;
    let bytes = serde_json::to_vec(&actual["framed_documents"])
        .map_err(|e| sanitize("/framed_documents", Fault::Json(e.classify())))?;
    let mut remaining = read_bytes(Syntax::Json, &bytes)
        .map_err(|_| sanitize("/framed_documents", Fault::Document))?;
    if wanted.len() != remaining.len() {
        return Err(Diagnostic::new(
            "framed",
            "/expect/framed",
            Kind::Count {
                expected: wanted.len(),
                found: remaining.len(),
                unmatched: Box::default(),
            },
        ));
    }
    for document in wanted {
        let index = remaining
            .iter()
            .position(|node| *node == document.root)
            .ok_or_else(|| {
                problem(
                    "framed",
                    &format!("/expect/framed/{}", document.index),
                    "no equal translated document",
                )
            })?;
        remaining.swap_remove(index);
    }
    Ok(())
}

// A missing scope invalidates the case even after a match. Save the first
// actual mismatch for its normal place in the assertion order.
pub(super) fn absence_mismatch(
    expected: &mut Value,
    actual: &Value,
) -> Checked<Option<Diagnostic>> {
    let Some(absent) = expected
        .as_object_mut()
        .and_then(|fields| fields.remove("absent"))
    else {
        return Ok(None);
    };
    let list = absent.as_array().ok_or_else(|| {
        problem(
            "absent",
            "/expect/absent",
            "supply an array of absence assertions",
        )
    })?;
    let mut mismatch = None;
    for (i, assertion) in list.iter().enumerate() {
        let at = format!("/expect/absent/{i}");
        if let Some(text) = assertion["text"].as_str() {
            let scopes = assertion["under"]
                .as_array()
                .ok_or_else(|| problem("absent", &at, "missing absence scope"))?;
            for (j, scope) in scopes.iter().enumerate() {
                let field = format!("{at}/under/{j}");
                // Only the scope names defined in the schema may be displayed.
                let path = match scope.as_str() {
                    Some("/reply") => "/reply",
                    Some("/records") => "/records",
                    Some("/external_intents") => "/external_intents",
                    Some("/state") => "/state",
                    Some("/input_required") => "/input_required",
                    _ => {
                        return Err(problem(
                            "absent",
                            &field,
                            "invalid absence scope; choose a public scope",
                        ));
                    }
                };
                let part = actual
                    .pointer(path)
                    .ok_or_else(|| Diagnostic::new("absent", &field, Kind::MissingScope(path)))?;
                if contains_text(part, text) {
                    mismatch.get_or_insert_with(|| {
                        Diagnostic::new("absent", &field, Kind::UnexpectedText(path))
                    });
                }
            }
        } else {
            let pointer = assertion
                .as_str()
                .ok_or_else(|| problem("absent", &at, "invalid pointer"))?;
            if actual.pointer(pointer).is_some() {
                mismatch.get_or_insert_with(|| problem("absent", &at, "unexpected field"));
            }
        }
    }
    Ok(mismatch)
}

// Only registration introduces an object ID. Remember public targets across
// scenes and body steps, including founding objects that have no capture.
pub(super) fn registrations(records: &Value, registered: &mut BTreeSet<String>) -> Checked<()> {
    for (index, record) in records.as_array().into_iter().flatten().enumerate() {
        if record["type"] == "object-change"
            && record["data"]["action"] == "registered"
            && let Some(id) = record["data"]["target"].as_str()
            && !registered.insert(id.to_owned())
        {
            return Err(problem(
                "record-ids",
                &format!("/records/{index}/data/target"),
                "registration reused a previously registered object ID",
            ));
        }
    }
    Ok(())
}

// Group IDs returned together, before captures become available to later steps.
// Only the case schema's public, literal pointers can appear in these groups.
fn record_ids(actual: &Value, groups: &Value) -> Checked<()> {
    let malformed = || {
        problem(
            "record-ids",
            "/record_ids",
            "group public ID pointers in arrays",
        )
    };
    let mut seen = BTreeSet::new();
    for group in groups.as_array().ok_or_else(malformed)? {
        let (first, rest) = group
            .as_array()
            .and_then(|g| g.split_first())
            .ok_or_else(malformed)?;
        let lookup = |pointer: &str| {
            actual
                .pointer(pointer)
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .ok_or_else(|| problem("record-ids", pointer, "expected a returned ID"))
        };
        let pointer = first.as_str().ok_or_else(malformed)?;
        let id = lookup(pointer)?;
        if !seen.insert(id) {
            return Err(problem(
                "record-ids",
                pointer,
                "different groups must identify distinct IDs",
            ));
        }
        for field in rest {
            let pointer = field.as_str().ok_or_else(malformed)?;
            if lookup(pointer)? != id {
                return Err(problem(
                    "record-ids",
                    pointer,
                    "ID differs from the first ID in its group",
                ));
            }
        }
    }
    Ok(())
}

pub(super) fn check(
    raw_step: &Value,
    expected: Value,
    absence_mismatch: Option<Diagnostic>,
    step: &steps::Step<'_>,
    known: &BTreeSet<String>,
    next: &State,
    actual: &Value,
) -> Checked<()> {
    let (spec, state) = (step.spec, step.state);
    let report = Report {
        known,
        list: raw_step["input"]["kind"] == "invoke"
            && raw_step["input"]["request"]["tool"]
                .as_str()
                .is_some_and(|t| t.ends_with(".list.v1")),
    };
    let mut fields = expected.as_object().ok_or("missing expectation")?.clone();
    if raw_step["input"]["kind"] == "translate" {
        fields.remove("framed");
    }
    if let Some(assertions) = fields.remove("schema_samples") {
        schemas::samples(
            step.kind,
            step.context,
            step.resolution,
            actual,
            &assertions,
        )?;
    }
    if fields.remove("record_ids").is_some() {
        record_ids(actual, &raw_step["expect"]["record_ids"])?;
    }
    if let Some(count) = fields.remove("object_count") {
        projection(&json!(next.objects.len()), &count, "/object_count")?;
    }
    let tombstones = next.tombstones.values().cloned().collect::<Vec<_>>();
    for (key, values) in [
        ("tombstone_facts", &tombstones),
        ("object_facts", &next.objects),
        ("invocation_facts", &next.invocations),
    ] {
        if let Some(facts) = fields.remove(key) {
            for (i, fact) in facts
                .as_array()
                .ok_or_else(|| {
                    problem("facts", &format!("/expect/{key}"), "facts must be an array")
                })?
                .iter()
                .enumerate()
            {
                let at = format!("/expect/{key}/{i}");
                let found = values
                    .iter()
                    .find(|v| {
                        (key == "tombstone_facts" && projection(v, fact, key).is_ok())
                            || fact.get("id").is_some_and(|id| v["id"] == *id)
                            || fact
                                .get("name")
                                .is_some_and(|n| v["name"] == *n && v.get("spec").is_none())
                    })
                    .ok_or_else(|| problem("facts", &at, "missing expected fact"))?;
                project(found, fact, &raw_step["expect"][key][i], &at, Some(report))?;
            }
        }
    }
    if let Some(groups) = fields.remove("inventory_facts") {
        for (key, facts) in groups
            .as_object()
            .ok_or_else(|| problem("inventory-facts", "/expect/inventory_facts", "supply a map"))?
        {
            let entries = actual["reply"]["structuredContent"]["inventory"][key]
                .as_array()
                .ok_or_else(|| {
                    problem(
                        "inventory-facts",
                        "/expect/inventory_facts",
                        "inventory array absent",
                    )
                })?;
            for fact in facts.as_array().ok_or_else(|| {
                problem(
                    "inventory-facts",
                    "/expect/inventory_facts",
                    "inventory facts must be arrays",
                )
            })? {
                if !entries
                    .iter()
                    .any(|entry| projection(entry, fact, "/expect/inventory_facts").is_ok())
                {
                    return Err(problem(
                        "inventory-facts",
                        "/expect/inventory_facts",
                        "missing expected fact",
                    ));
                }
            }
        }
    }
    for key in ["record_facts", "stored_record_facts"] {
        if let Some(facts) = fields.remove(key) {
            let mut cursor = 0;
            let records = if key == "stored_record_facts" {
                &next.records
            } else {
                actual["records"]
                    .as_array()
                    .ok_or_else(|| problem("record-facts", "/records", "missing records"))?
            };
            for fact in facts.as_array().ok_or_else(|| {
                problem(
                    "record-facts",
                    &format!("/expect/{key}"),
                    "record facts must be an array",
                )
            })? {
                let found = records[cursor..]
                    .iter()
                    .position(|r| projection(r, fact, key).is_ok())
                    .ok_or_else(|| {
                        problem(
                            "record-facts",
                            &format!("/expect/{key}"),
                            "missing ordered record",
                        )
                    })?;
                cursor += found + 1;
            }
        }
    }
    if let Some(count) = fields.remove("tombstone_count") {
        projection(&json!(next.tombstones.len()), &count, "/tombstone_count")?;
    }
    for (field, subject) in [
        ("absent_tombstones", "unexpected tombstone"),
        ("absent_objects", "unexpected object"),
    ] {
        if let Some(absent) = fields.remove(field) {
            let ids = absent.as_array().ok_or_else(|| {
                problem("absence", &format!("/expect/{field}"), "supply an array")
            })?;
            for (index, id) in ids.iter().enumerate() {
                let at = format!("/expect/{field}/{index}");
                let id = id
                    .as_str()
                    .ok_or_else(|| problem("absence", &at, "supply a string ID"))?;
                let found = if field == "absent_tombstones" {
                    next.tombstones.contains_key(id)
                } else {
                    next.objects.iter().any(|o| o["id"] == id)
                };
                if found {
                    return Err(problem("absence", &at, subject));
                }
            }
        }
    }
    if let Some(unchanged) = fields.remove("stateUnchanged") {
        if unchanged != true {
            return Err(problem(
                "state-unchanged",
                "/expect/stateUnchanged",
                "supply true when present",
            ));
        }
        if next.objects != state.objects
            || next.installed_packages != state.installed_packages
            || next.tombstones != state.tombstones
        {
            return Err(problem(
                "state-unchanged",
                "/expect/stateUnchanged",
                "objects changed",
            ));
        }
    }
    if let Some(message) = absence_mismatch {
        return Err(message);
    }
    if let Some(rules) = fields.remove("required_promises") {
        let cited: BTreeSet<&str> = actual["decisions"]
            .as_array()
            .ok_or_else(|| {
                problem(
                    "required-promises",
                    "/expect/required_promises",
                    "no decisions",
                )
            })?
            .iter()
            .flat_map(|d| {
                d["promises"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
            })
            .collect();
        for (index, rule) in rules
            .as_array()
            .ok_or_else(|| {
                problem(
                    "required-promises",
                    "/expect/required_promises",
                    "supply an array of promise IDs",
                )
            })?
            .iter()
            .enumerate()
        {
            let at = format!("/expect/required_promises/{index}");
            let rule = rule
                .as_str()
                .ok_or_else(|| problem("required-promises", &at, "supply a promise ID"))?;
            if !cited.contains(rule) {
                return Err(problem(
                    "required-promises",
                    &at,
                    "uncited expected promise",
                ));
            }
        }
    }
    if let Some(assertions) = fields.remove("diagnostic_facts") {
        for (index, assertion) in assertions
            .as_array()
            .ok_or_else(|| {
                problem(
                    "diagnostic-facts",
                    "/expect/diagnostic_facts",
                    "supply an array",
                )
            })?
            .iter()
            .enumerate()
        {
            let fail = |why| {
                problem(
                    "diagnostic-facts",
                    &format!("/expect/diagnostic_facts/{index}"),
                    why,
                )
            };
            let n = assertion["index"]
                .as_u64()
                .ok_or_else(|| fail("diagnostic index missing"))? as usize;
            let d = actual["diagnostics"]
                .get(n)
                .ok_or_else(|| fail("expected diagnostic absent"))?;
            for word in assertion["message_contains"]
                .as_array()
                .ok_or_else(|| fail("missing message assertions"))?
            {
                if !d["message"]["text"]
                    .as_str()
                    .is_some_and(|s| s.contains(word.as_str().unwrap_or("\0")))
                {
                    return Err(fail("diagnostic omits required text"));
                }
            }
            if assertion["translation_absent"] == true
                && d["properties"].get("translation").is_some()
            {
                return Err(fail("unexpected translation property"));
            }
            if assertion["keyword_location"] == true {
                let pointer = d["properties"]["keywordLocation"]
                    .as_str()
                    .ok_or_else(|| fail("keywordLocation absent"))?;
                if !pointer.starts_with('/') {
                    return Err(fail("keywordLocation is not a pointer"));
                }
                let keyword = pointer
                    .rsplit('/')
                    .next()
                    .ok_or_else(|| fail("empty keywordLocation"))?;
                if assertion["keyword"] != keyword {
                    return Err(fail("keywordLocation names a different keyword"));
                }
                // The fixture states the portable contract/keyword, not a bundler path.
                let contract = assertion["contract"]
                    .as_str()
                    .ok_or_else(|| fail("missing contract"))?;
                let schema = spec
                    .contract(contract)
                    .ok_or_else(|| fail("unknown diagnostic contract"))?;
                let expected_keyword = schema
                    .pointer(
                        assertion["pointer"]
                            .as_str()
                            .ok_or_else(|| fail("missing keyword pointer"))?,
                    )
                    .ok_or_else(|| fail("assertion points to no contract keyword"))?;
                let root = assertion["root_schema"]
                    .as_str()
                    .ok_or_else(|| fail("missing pinned root schema"))?;
                if &keyword_value(spec, root, pointer).map_err(|d| {
                    d.field(&format!(
                        "/expect/diagnostic_facts/{index}/keyword_location"
                    ))
                })? != expected_keyword
                {
                    return Err(fail(
                        "keywordLocation does not reach the asserted failing keyword",
                    ));
                }
            }
        }
    }
    let expected = Value::Object(fields);
    if report.list {
        let mut comparable = actual.clone();
        list_sets(&mut comparable, &expected);
        project(
            &comparable,
            &expected,
            &raw_step["expect"],
            "",
            Some(report),
        )
    } else {
        project(actual, &expected, &raw_step["expect"], "", Some(report))
    }
}

fn contains_text(value: &Value, text: &str) -> bool {
    match value {
        Value::String(value) => value.contains(text),
        Value::Array(values) => values.iter().any(|value| contains_text(value, text)),
        Value::Object(values) => values
            .iter()
            .any(|(key, value)| key.contains(text) || contains_text(value, text)),
        _ => false,
    }
}

/// OPS-036 states no list ordering. Match projections by augmenting paths, so an early
/// broad expected item cannot consume the only match of a later specific item.
fn list_sets(actual: &mut Value, expected: &Value) {
    let Some(expected) = expected
        .pointer("/reply/structuredContent")
        .and_then(Value::as_object)
    else {
        return;
    };
    for (key, expected) in expected {
        let Some(expected) = expected.as_array() else {
            continue;
        };
        let Some(actual) = actual["reply"]["structuredContent"][key].as_array_mut() else {
            continue;
        };
        if expected.len() != actual.len() {
            continue;
        }
        let matched = list_matches(actual, expected);
        if matched.iter().all(Option::is_some) {
            let mut ordered = vec![Value::Null; actual.len()];
            for (a, e) in matched.into_iter().enumerate() {
                ordered[e.unwrap()] = actual[a].clone();
            }
            *actual = ordered;
        }
    }
}

fn list_matches(actual: &[Value], expected: &[Value]) -> Vec<Option<usize>> {
    let edges: Vec<Vec<usize>> = expected
        .iter()
        .map(|item| {
            actual
                .iter()
                .enumerate()
                .filter_map(|(i, a)| projection(a, item, "").is_ok().then_some(i))
                .collect()
        })
        .collect();
    fn augment(
        e: usize,
        edges: &[Vec<usize>],
        matched: &mut [Option<usize>],
        seen: &mut [bool],
    ) -> bool {
        for &a in &edges[e] {
            if seen[a] {
                continue;
            }
            seen[a] = true;
            if matched[a].is_none_or(|old| augment(old, edges, matched, seen)) {
                matched[a] = Some(e);
                return true;
            }
        }
        false
    }
    let mut matched = vec![None; actual.len()];
    for e in 0..expected.len() {
        augment(e, &edges, &mut matched, &mut vec![false; actual.len()]);
    }
    matched
}

#[test]
fn record_id_groups_require_nonempty_independent_ids() {
    let groups = json!([
        ["/reply/objects/0/id", "/records/0/data/target"],
        ["/reply/objects/1/id", "/records/1/data/target"]
    ]);
    let returned = |id: Value| {
        json!({
            "reply":{"objects":[{"id":"a"},{"id":id}]},
            "records":[{"data":{"target":"a"}},{"data":{"target":id}}]
        })
    };
    record_ids(&returned(json!("b")), &groups).unwrap();
    for id in [json!("a"), json!(""), Value::Null] {
        let error = record_ids(&returned(id), &groups).unwrap_err().to_string();
        assert!(
            error.contains("/reply/objects/1/id") && error.contains("[rule=record-ids]"),
            "{error}"
        );
    }
}

#[cfg(test)]
mod list_set_tests {
    use super::*;
    #[test]
    fn reversed_list_items_pass_and_missing_item_fails() {
        let expected =
            json!({"reply":{"structuredContent":{"objects":[{"name":"b"},{"name":"a"}]}}});
        let mut actual = json!({"reply":{"structuredContent":{"objects":[{"name":"a","id":"1"},{"name":"b","id":"2"}]}}});
        list_sets(&mut actual, &expected);
        projection(&actual, &expected, "").unwrap();
        actual["reply"]["structuredContent"]["objects"]
            .as_array_mut()
            .unwrap()
            .pop();
        list_sets(&mut actual, &expected);
        assert!(
            projection(&actual, &expected, "")
                .unwrap_err()
                .to_string()
                .contains("expected 2 items, found 1")
        );
    }
    #[test]
    fn augmenting_paths_preserve_specific_matches() {
        let expected = json!({"reply":{"structuredContent":{"objects":[{"kind":"Pool"},{"kind":"Pool","name":"only"}]}}});
        let mut actual = json!({"reply":{"structuredContent":{"objects":[{"kind":"Pool","name":"only"},{"kind":"Pool","name":"other"}]}}});
        list_sets(&mut actual, &expected);
        projection(&actual, &expected, "").unwrap();
        actual["reply"]["structuredContent"]["objects"][1]["name"] = json!("wrong");
        list_sets(&mut actual, &expected);
        assert!(projection(&actual, &expected, "").is_err());
    }
}
