//! Explain a failed count without relaxing the comparison or rendering values.
use super::*;
use diagnostics::{Side, Unmatched};

pub(super) fn unmatched(
    actual: &[Value],
    expected: &[Value],
    authored: &Value,
    pointer: &str,
    report: Report<'_>,
) -> Box<[Unmatched]> {
    let unordered = report.list
        && pointer
            .strip_prefix("/reply/structuredContent/")
            .is_some_and(|field| !field.contains('/'));
    let pairs = if unordered {
        list_matches(actual, expected)
    } else {
        let mut pairs = vec![None; actual.len()];
        align(actual, expected, 0, &mut pairs);
        pairs
    };
    let mut seen = vec![false; expected.len()];
    let mut changes = vec![];
    for (index, pair) in pairs.into_iter().enumerate() {
        if let Some(e) = pair {
            seen[e] = true;
        } else {
            changes.push(describe(
                Side::Unexpected,
                index,
                &actual[index],
                pointer,
                report.known,
            ));
        }
    }
    for (index, found) in seen.into_iter().enumerate() {
        if !found {
            // A symbol may expand to an entire item. Name only what was authored.
            changes.push(describe(
                Side::Missing,
                index,
                &authored[index],
                pointer,
                report.known,
            ));
        }
    }
    changes.into_boxed_slice()
}

fn describe(
    side: Side,
    index: usize,
    item: &Value,
    pointer: &str,
    known: &BTreeSet<String>,
) -> Unmatched {
    let (kind, rule, fallback) = if pointer.ends_with("/records") {
        let event = checks::record_kind(item).unwrap_or("record");
        let data = &item["data"];
        // CON-036 identifies placement by its own access record. A permit has
        // no refusal ruleId. The presence of the link suffices, never its ID.
        if event == "access-decision" && data.get("placement").is_some() {
            ("access-decision (placement)", &data["ruleId"], "CON-036")
        } else {
            (event, &data["ruleId"], "REC-001")
        }
    } else if pointer.ends_with("/diagnostics") {
        ("diagnostic", &item["ruleId"], "projection")
    } else {
        let kind = [
            "Machine",
            "Resource",
            "Agent",
            "Interface",
            "Conduit",
            "Pool",
            "Fleet",
            "Instance",
            "dispatch",
            "cancel",
            "stop",
        ]
        .into_iter()
        .find(|name| item["kind"] == *name)
        .unwrap_or("item");
        (kind, &Value::Null, "projection")
    };
    // Only a promise from the loaded specification may supply a rule label.
    let rule = rule
        .as_str()
        .filter(|id| checks::rule_id(id))
        .and_then(|id| known.get(id))
        .map_or_else(|| fallback.into(), |id| id.clone().into());
    Unmatched {
        side,
        index,
        kind,
        rule,
    }
}

// Match an ordered subsequence by projection, not equality. Strip common
// ends first so an insertion or omission needs just one pass. For mixed
// changes split the longest common subsequence using two linear-space rows.
fn align(mut a: &[Value], mut e: &[Value], mut offset: usize, mut pairs: &mut [Option<usize>]) {
    while !a.is_empty() && !e.is_empty() && projection(&a[0], &e[0], "").is_ok() {
        pairs[0] = Some(offset);
        offset += 1;
        a = &a[1..];
        e = &e[1..];
        pairs = &mut pairs[1..];
    }
    while let (Some(last), Some(want)) = (a.last(), e.last()) {
        if projection(last, want, "").is_err() {
            break;
        }
        a = &a[..a.len() - 1];
        e = &e[..e.len() - 1];
        pairs[a.len()] = Some(offset + e.len());
    }
    if a.is_empty() || e.is_empty() {
        return;
    }
    if a.len() == 1 {
        pairs[0] = e
            .iter()
            .position(|v| projection(&a[0], v, "").is_ok())
            .map(|i| offset + i);
        return;
    }
    let mid = a.len() / 2;
    let split = {
        let left = lengths(a[..mid].iter(), e.iter());
        let right = lengths(a[mid..].iter().rev(), e.iter().rev());
        (0..=e.len())
            .max_by_key(|&i| left[i] + right[e.len() - i])
            .unwrap()
    };
    align(&a[..mid], &e[..split], offset, &mut pairs[..mid]);
    align(&a[mid..], &e[split..], offset + split, &mut pairs[mid..]);
}

fn lengths<'a>(
    actual: impl Iterator<Item = &'a Value>,
    expected: impl ExactSizeIterator<Item = &'a Value> + Clone,
) -> Vec<usize> {
    let mut row = vec![0; expected.len() + 1];
    for found in actual {
        let mut diagonal = 0;
        for (i, want) in expected.clone().enumerate() {
            let previous = row[i + 1];
            row[i + 1] = if projection(found, want, "").is_ok() {
                diagonal + 1
            } else {
                previous.max(row[i])
            };
            diagonal = previous;
        }
    }
    row
}

#[test]
fn mixed_changes_keep_order_except_in_list_results() {
    let actual = json!([{"kind":"Machine","name":"first"},{"kind":"Resource"},
        {"kind":"Machine","name":"second"},{"kind":"Pool"}]);
    let expected = json!([{"kind":"Agent"},{"kind":"Machine"},{"kind":"Machine"}]);
    let known = BTreeSet::new();
    let compare = |wanted: &Value, list| {
        let mismatch = project(
            &actual,
            wanted,
            wanted,
            "/reply/structuredContent/objects",
            Some(Report {
                known: &known,
                list,
            }),
        )
        .unwrap_err()
        .to_string();
        assert!(!mismatch.contains("first") && !mismatch.contains("second"));
        mismatch
    };
    let ordered = compare(&expected, false);
    assert!(ordered.contains("missing Agent at /reply/structuredContent/objects/0"));
    assert!(ordered.contains("unexpected Resource at /reply/structuredContent/objects/1"));
    assert!(ordered.contains("unexpected Pool at /reply/structuredContent/objects/3"));
    assert!(!ordered.contains("Machine"));

    let unordered = compare(
        &json!([{"kind":"Machine"},{"kind":"Resource"},{"name":"first"}]),
        true,
    );
    assert!(unordered.contains("unexpected Pool at /reply/structuredContent/objects/3"));
    assert_eq!(unordered.matches("unexpected").count(), 1);
    assert!(!unordered.contains("missing"));
}
