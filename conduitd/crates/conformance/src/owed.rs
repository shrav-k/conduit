use crate::{Fault, Result, sanitize};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const KINDS: [&str; 6] = [
    "uncased",
    "unbuilt",
    "no-input",
    "unrun",
    "not-observable",
    "ahead-of-build",
];

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Row {
    id: String,
    kind: String,
    reason: String,
}

#[derive(Serialize)]
struct Fragment {
    promises: Vec<Row>,
}

pub(super) struct Register {
    rows: BTreeMap<String, (String, Row)>,
    cited: BTreeMap<String, BTreeSet<String>>,
    policy: String,
}

fn fault(faults: &mut Vec<String>, path: &str, id: &str, check: u8, message: &str) {
    faults.push(format!("{path}: {id}: register check {check}: {message}"));
}

fn members(value: &Value, allowed: &[&str], path: &str, id: &str, faults: &mut Vec<String>) {
    if let Some(object) = value.as_object() {
        for member in object
            .keys()
            .filter(|member| !allowed.contains(&member.as_str()))
        {
            fault(
                faults,
                path,
                id,
                4,
                &format!("unknown member {member}; remove it"),
            );
        }
        for member in allowed
            .iter()
            .filter(|member| !object.contains_key(**member))
        {
            fault(
                faults,
                path,
                id,
                4,
                &format!("missing member {member}; supply it"),
            );
        }
    } else {
        fault(
            faults,
            path,
            id,
            4,
            "expected an object; supply the register's documented members",
        );
    }
}

pub(super) fn read(
    directory: &Path,
    manifest: &Value,
    entries: &[Value],
    known: &BTreeSet<String>,
) -> Result<Register> {
    let mut faults = vec![];
    let policy = manifest["newPromisesOwed"].as_str().unwrap_or("");
    if !matches!(policy, "allowed" | "refused") {
        fault(
            &mut faults,
            "conformance/manifest.yaml",
            "newPromisesOwed",
            4,
            "missing or invalid policy; set newPromisesOwed to allowed or refused",
        );
    }
    let mut cited = BTreeMap::<String, BTreeSet<String>>::new();
    for entry in entries {
        if let (Some(id), Some(promises)) = (entry["id"].as_str(), entry["promises"].as_array()) {
            for promise in promises.iter().filter_map(Value::as_str) {
                cited.entry(promise.into()).or_default().insert(id.into());
            }
        }
    }
    let mut register = Register {
        rows: BTreeMap::new(),
        cited,
        policy: policy.into(),
    };
    let mut origins = BTreeMap::new();
    let fragments = match std::fs::read_dir(directory.join("owed")) {
        Ok(entries) => {
            let mut found = vec![];
            for entry in entries {
                match entry {
                    Ok(entry) => found.push(entry),
                    Err(error) => fault(
                        &mut faults,
                        "conformance/owed/",
                        "directory",
                        4,
                        &format!(
                            "cannot read entry ({}); restore a readable directory",
                            sanitize("/owed", Fault::Io(error.kind()))
                        ),
                    ),
                }
            }
            found.sort_by_key(|entry| entry.file_name());
            found
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => vec![],
        Err(error) => {
            fault(
                &mut faults,
                "conformance/owed/",
                "directory",
                4,
                &format!(
                    "cannot read directory ({}); restore a readable directory",
                    sanitize("/owed", Fault::Io(error.kind()))
                ),
            );
            vec![]
        }
    };
    for entry in fragments {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name == "README.md" || name.starts_with('.') {
            continue;
        }
        let path = format!("conformance/owed/{name}");
        let valid_name = name.strip_suffix(".yaml").is_some_and(|stem| {
            !stem.is_empty()
                && stem
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        }) && name != "index.yaml"
            && name != "case.yaml";
        if !valid_name || !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            fault(
                &mut faults,
                &path,
                "fragment",
                4,
                "not a regular fragment; use a regular file named in lowercase letters, digits and hyphens with .yaml, never index.yaml or case.yaml",
            );
            continue;
        }
        let bytes = match std::fs::read(entry.path()) {
            Ok(bytes) => bytes,
            Err(error) => {
                fault(
                    &mut faults,
                    &path,
                    "fragment",
                    4,
                    &format!(
                        "cannot read ({}); restore a readable file",
                        sanitize("/owed", Fault::Io(error.kind()))
                    ),
                );
                continue;
            }
        };
        let value: Value = match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(error) => {
                fault(
                    &mut faults,
                    &path,
                    "fragment",
                    4,
                    &format!(
                        "invalid JSON ({}); write sorted JSON in the documented pretty form",
                        sanitize("/owed", Fault::Json(error.classify()))
                    ),
                );
                continue;
            }
        };
        members(&value, &["promises"], &path, "fragment", &mut faults);
        let Some(rows) = value["promises"].as_array() else {
            fault(
                &mut faults,
                &path,
                "promises",
                4,
                "expected a list; supply a nonempty list of rows",
            );
            continue;
        };
        if rows.is_empty() {
            fault(
                &mut faults,
                &path,
                "promises",
                4,
                "fragment is empty; delete it",
            );
        }
        let mut typed = vec![];
        let mut previous = String::new();
        for (index, row) in rows.iter().enumerate() {
            let label = row["id"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| format!("entry {}", index + 1));
            members(row, &["id", "kind", "reason"], &path, &label, &mut faults);
            for key in ["id", "kind", "reason"] {
                if !row[key].is_string() {
                    fault(
                        &mut faults,
                        &path,
                        &label,
                        4,
                        &format!("{key} is not a string; supply a string"),
                    );
                }
            }
            let (Some(id), Some(kind), Some(reason)) = (
                row["id"].as_str(),
                row["kind"].as_str(),
                row["reason"].as_str(),
            ) else {
                continue;
            };
            if id < previous.as_str() {
                fault(
                    &mut faults,
                    &path,
                    id,
                    4,
                    "rows are unsorted; sort them by id",
                );
            }
            previous = id.into();
            if let Some(first) = origins.insert(id.to_owned(), path.clone()) {
                fault(
                    &mut faults,
                    &path,
                    id,
                    4,
                    &format!("two rows, also in {first}; keep only one row"),
                );
            }
            if !known.contains(id) {
                fault(
                    &mut faults,
                    &path,
                    id,
                    4,
                    "undefined promise; remove its row or correct its id",
                );
            }
            if !KINDS.contains(&kind) {
                fault(
                    &mut faults,
                    &path,
                    id,
                    4,
                    &format!("unknown kind {kind}; use one of {}", KINDS.join(", ")),
                );
            }
            if reason.trim().is_empty() {
                fault(
                    &mut faults,
                    &path,
                    id,
                    4,
                    "reason is blank; explain why its case is owed",
                );
            }
            if register.cited.contains_key(id) && kind != "ahead-of-build" {
                fault(
                    &mut faults,
                    &path,
                    id,
                    2,
                    &format!(
                        "cited by {}; remove its row",
                        register.cited[id]
                            .iter()
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                );
            }
            if !register.cited.contains_key(id) && kind == "ahead-of-build" {
                fault(
                    &mut faults,
                    &path,
                    id,
                    3,
                    "no case cites this promise; give the row another kind",
                );
            }
            let row = Row {
                id: id.into(),
                kind: kind.into(),
                reason: reason.into(),
            };
            typed.push(row.clone());
            register
                .rows
                .insert(id.into(), (name.trim_end_matches(".yaml").into(), row));
        }
        let canonical = serde_json::to_string_pretty(&Fragment { promises: typed })
            .map_err(|e| sanitize("/owed", Fault::Json(e.classify())).to_string())?
            + "\n";
        if canonical.as_bytes() != bytes {
            fault(
                &mut faults,
                &path,
                "fragment",
                4,
                "bytes differ from the required form; write serde_json pretty JSON with promises, then id, kind, reason in each row, and a final newline",
            );
        }
    }
    for id in known {
        if !register.cited.contains_key(id) && !register.rows.contains_key(id) {
            fault(
                &mut faults,
                "conformance/owed/",
                id,
                1,
                "no citing case and no accepted row; add a case, or a row in the owing order's fragment",
            );
        }
    }
    if faults.is_empty() {
        Ok(register)
    } else {
        Err(format!(
            "{}\nSee conformance/owed/README.md",
            faults.join("\n")
        ))
    }
}

impl Register {
    pub(super) fn standing(&self, known: &BTreeSet<String>, expected: &BTreeSet<String>) -> String {
        let mut lines = vec![];
        let mut families = BTreeMap::<&str, (usize, usize, usize)>::new();
        let mut orders = BTreeMap::<&str, BTreeMap<&str, usize>>::new();
        for id in known {
            let cases = self.cited.get(id);
            let owed = self.rows.get(id);
            let family = families
                .entry(id.split('-').next().unwrap_or(id))
                .or_default();
            family.0 += 1;
            family.1 += usize::from(cases.is_some());
            family.2 += usize::from(owed.is_some());
            let cases = cases
                .map(|cases| {
                    cases
                        .iter()
                        .map(|case| {
                            if expected.contains(case) {
                                format!("{case} (expected failure)")
                            } else {
                                case.clone()
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_else(|| "none".into());
            let row = owed
                .map(|(order, row)| {
                    *orders
                        .entry(order)
                        .or_default()
                        .entry(&row.kind)
                        .or_default() += 1;
                    format!("{order} ({})", row.kind)
                })
                .unwrap_or_else(|| "none".into());
            lines.push(format!("{id}: cases: {cases}; owed: {row}"));
        }
        for (family, (total, cited, owed)) in families {
            lines.push(format!(
                "family {family}: {total} promises, {cited} with a case, {owed} owed"
            ));
        }
        let mut totals = BTreeMap::new();
        for (_, row) in self.rows.values() {
            *totals.entry(row.kind.as_str()).or_insert(0usize) += 1;
        }
        for (kind, count) in totals {
            lines.push(format!("kind {kind}: {count} owed"));
        }
        for (order, kinds) in orders {
            let total: usize = kinds.values().sum();
            let kinds = kinds
                .into_iter()
                .map(|(kind, count)| format!("{kind} {count}"))
                .collect::<Vec<_>>()
                .join(", ");
            lines.push(format!("order {order}: {total} owed; {kinds}"));
        }
        lines.push(format!(
            "{} promises: {} with a case, {} owed; newPromisesOwed: {}",
            known.len(),
            known
                .iter()
                .filter(|id| self.cited.contains_key(*id))
                .count(),
            self.rows.len(),
            self.policy
        ));
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Directory(PathBuf);
    impl Directory {
        fn new() -> Self {
            static SERIAL: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "conduit-owed-{}-{}",
                std::process::id(),
                SERIAL.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir(&path).unwrap();
            std::fs::create_dir(path.join("owed")).unwrap();
            Self(path)
        }
        fn path(&self, name: &str) -> PathBuf {
            self.0.join("owed").join(name)
        }
        fn fragment(&self, name: &str, rows: Vec<Row>) {
            std::fs::write(
                self.path(name),
                serde_json::to_string_pretty(&Fragment { promises: rows }).unwrap() + "\n",
            )
            .unwrap();
        }
        fn check(&self, entries: &[Value], known: &[&str]) -> Result<Register> {
            read(
                &self.0,
                &json!({"newPromisesOwed":"allowed"}),
                entries,
                &ids(known),
            )
        }
    }
    impl Drop for Directory {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }
    fn ids(values: &[&str]) -> BTreeSet<String> {
        values.iter().map(|s| (*s).into()).collect()
    }
    fn row(id: &str, kind: &str) -> Row {
        Row {
            id: id.into(),
            kind: kind.into(),
            reason: "The owing order writes the missing case.".into(),
        }
    }
    fn error(result: Result<Register>) -> String {
        result.err().expect("register must fail")
    }
    fn citation() -> Vec<Value> {
        vec![json!({"id":"case-a","promises":["TST-001"]})]
    }

    #[test]
    fn an_uncased_promise_needs_a_row() {
        let d = Directory::new();
        let message = error(d.check(&[], &["TST-001"]));
        assert!(message.contains("TST-001: register check 1"));
        assert!(message.contains("no citing case and no accepted row"));
        assert!(message.contains("add a case, or a row in the owing order's fragment"));
        d.fragment("v-test.yaml", vec![row("TST-001", "uncased")]);
        assert!(d.check(&[], &["TST-001"]).is_ok());
    }

    #[test]
    fn a_row_for_a_cited_promise_is_stale() {
        let d = Directory::new();
        for kind in KINDS.into_iter().filter(|kind| *kind != "ahead-of-build") {
            d.fragment("v-test.yaml", vec![row("TST-001", kind)]);
            let message = error(d.check(&citation(), &["TST-001"]));
            assert!(
                message.contains("TST-001: register check 2"),
                "{kind}: {message}"
            );
            assert!(message.contains("remove its row"));
            assert!(message.contains("cited by case-a"));
        }
    }

    #[test]
    fn an_ahead_of_build_row_needs_a_citing_case() {
        let d = Directory::new();
        d.fragment("v-test.yaml", vec![row("TST-001", "ahead-of-build")]);
        let message = error(d.check(&[], &["TST-001"]));
        assert!(message.contains("TST-001: register check 3"));
        assert!(message.contains("give the row another kind"));
        assert!(d.check(&citation(), &["TST-001"]).is_ok());
    }

    #[test]
    fn malformed_registers_are_refused() {
        let d = Directory::new();
        let a = row("TST-001", "uncased");
        let b = row("TST-002", "uncased");
        for (rows, needle) in [
            (vec![], "fragment is empty"),
            (vec![row("TST-099", "uncased")], "undefined promise"),
            (vec![a.clone(), a.clone()], "two rows"),
            (vec![b, a.clone()], "rows are unsorted"),
            (
                vec![row("TST-001", "unknown")],
                "unknown kind unknown; use one of uncased, unbuilt, no-input, unrun, not-observable, ahead-of-build",
            ),
            (
                vec![Row {
                    reason: " \n\t".into(),
                    ..a.clone()
                }],
                "reason is blank",
            ),
            (
                vec![Row {
                    reason: String::new(),
                    ..a.clone()
                }],
                "reason is blank",
            ),
        ] {
            d.fragment("v-test.yaml", rows);
            assert!(
                error(d.check(&[], &["TST-001", "TST-002"])).contains(needle),
                "{needle}"
            );
        }
        d.fragment("v-test.yaml", vec![a.clone()]);
        d.fragment("v-other.yaml", vec![a.clone()]);
        assert!(error(d.check(&[], &["TST-001"])).contains("two rows"));
        std::fs::remove_file(d.path("v-other.yaml")).unwrap();
        let canonical = std::fs::read_to_string(d.path("v-test.yaml")).unwrap();
        let valid = json!({"promises":[a]});
        let mut extra_root = valid.clone();
        extra_root["extra"] = json!(true);
        let mut extra_row = valid.clone();
        extra_row["promises"][0]["extra"] = json!(true);
        for (value, needle) in [
            (extra_root, "unknown member extra"),
            (extra_row, "unknown member extra"),
            (json!({}), "missing member promises"),
            (json!({"promises":null}), "expected a list"),
            (
                json!({"promises":[{"id":"TST-001","kind":"uncased"}]}),
                "missing member reason",
            ),
            (
                json!({"promises":[{"id":1,"kind":false,"reason":null}]}),
                "id is not a string",
            ),
        ] {
            std::fs::write(d.path("v-test.yaml"), value.to_string()).unwrap();
            assert!(
                error(d.check(&[], &["TST-001"])).contains(needle),
                "{needle}"
            );
        }
        for bytes in [
            canonical.trim_end().to_owned(),
            canonical.replace("  ", "    "),
            canonical.replace(
                "      \"id\": \"TST-001\",\n      \"kind\": \"uncased\",",
                "      \"kind\": \"uncased\",\n      \"id\": \"TST-001\",",
            ),
            valid.to_string(),
            "promises:\n  - id: TST-001\n    kind: uncased\n    reason: missing\n".into(),
        ] {
            std::fs::write(d.path("v-test.yaml"), bytes).unwrap();
            let message = error(d.check(&[], &["TST-001"]));
            assert!(
                message.contains("required form") || message.contains("invalid JSON"),
                "{message}"
            );
        }
        std::fs::write(d.path("v-test.yaml"), &canonical).unwrap();
        for name in [
            "Order.yaml",
            "v_test.yaml",
            "v.test.yaml",
            "case.yaml",
            "index.yaml",
            "v-test.json",
        ] {
            std::fs::write(d.path(name), &canonical).unwrap();
            assert!(
                error(d.check(&[], &["TST-001"])).contains("not a regular fragment"),
                "{name}"
            );
            std::fs::remove_file(d.path(name)).unwrap();
        }
        std::fs::create_dir(d.path("v-sub.yaml")).unwrap();
        assert!(error(d.check(&[], &["TST-001"])).contains("not a regular fragment"));
        std::fs::remove_dir(d.path("v-sub.yaml")).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(d.path("v-test.yaml"), d.path("v-link.yaml")).unwrap();
            assert!(error(d.check(&[], &["TST-001"])).contains("not a regular fragment"));
            std::fs::remove_file(d.path("v-link.yaml")).unwrap();
        }
        for name in ["README.md", ".hidden"] {
            std::fs::write(d.path(name), "not JSON").unwrap();
        }
        assert!(d.check(&[], &["TST-001"]).is_ok());
        d.fragment(
            "v-test.yaml",
            vec![Row {
                id: "TST-099".into(),
                kind: "unknown".into(),
                reason: " ".into(),
            }],
        );
        let message = error(d.check(&[], &["TST-001"]));
        for needle in [
            "undefined promise",
            "unknown kind",
            "reason is blank",
            "add a case",
        ] {
            assert!(message.contains(needle));
        }
        assert!(message.ends_with("See conformance/owed/README.md"));
    }

    #[test]
    fn the_policy_key_is_allowed_or_refused() {
        let d = Directory::new();
        for policy in ["allowed", "refused"] {
            assert!(read(&d.0, &json!({"newPromisesOwed":policy}), &[], &ids(&[])).is_ok());
        }
        for manifest in [
            json!({}),
            json!({"newPromisesOwed":null}),
            json!({"newPromisesOwed":"unknown"}),
        ] {
            assert!(
                error(read(&d.0, &manifest, &[], &ids(&[])))
                    .contains("set newPromisesOwed to allowed or refused")
            );
        }
    }

    #[test]
    fn a_missing_folder_reads_as_no_rows() {
        let d = Directory::new();
        std::fs::remove_dir(d.path("")).unwrap();
        assert!(d.check(&citation(), &["TST-001"]).is_ok());
        assert!(error(d.check(&[], &["TST-001"])).contains("add a case"));
    }

    #[test]
    fn standing_counts_each_promise_once() {
        let d = Directory::new();
        d.fragment(
            "v-test.yaml",
            vec![row("TST-001", "ahead-of-build"), row("TST-002", "unbuilt")],
        );
        let entries = vec![
            json!({"id":"case-b","promises":["TST-001"]}),
            json!({"id":"case-a","promises":["TST-001"]}),
        ];
        let register = d.check(&entries, &["TST-001", "TST-002"]).unwrap();
        let standing = register.standing(&ids(&["TST-001", "TST-002"]), &ids(&["case-b"]));
        assert!(
            standing.contains(
                "cases: case-a, case-b (expected failure); owed: v-test (ahead-of-build)"
            )
        );
        assert!(standing.contains("family TST: 2 promises, 1 with a case, 2 owed"));
        assert!(standing.contains("kind ahead-of-build: 1 owed"));
        assert!(standing.contains("order v-test: 2 owed; ahead-of-build 1, unbuilt 1"));
        assert_eq!(
            standing.lines().last(),
            Some("2 promises: 1 with a case, 2 owed; newPromisesOwed: allowed")
        );
    }
}
