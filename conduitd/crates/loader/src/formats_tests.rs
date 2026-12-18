//! The linear-time reading of a pattern against the reading that came before it: the
//! interoperable tokens, then `regress` on the pattern as written, matching by backtracking.

use super::*;
use std::collections::BTreeSet;
use std::path::Path;

/// The verdict and message before the linear matcher: the tokens, then `regress` on the
/// pattern as written.
fn before(pattern: &str) -> Result<regress::Regex, PatternFault> {
    interoperable_tokens(pattern).map_err(PatternFault::Syntax)?;
    regress::Regex::with_flags(pattern, "u").map_err(|e| PatternFault::Syntax(e.to_string()))
}

struct Seeded(u64);

impl Seeded {
    fn pick(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

#[test]
fn checking_without_bars_keeps_every_syntax_verdict_and_message() {
    // Valid and invalid pieces alike: unbalanced groups, lone brackets and braces, reversed
    // ranges and counts, and bars where an alternative may be empty.
    let pieces = [
        "a", "é", "😀", "|", "||", "(", ")", "()", "(|)", "[", "]", "[]", "[^]", "[a-z]", "[z-a]",
        "[|]", "[a|b]", "{", "}", "{2}", "{2,1}", "{1,3}", "{0,}", "*", "+", "?", "??", "^", "$",
        r"\|", r"\(", r"\]", r"\-", "-", "&", "~",
    ];
    let mut seed = Seeded(0x14_2020_0016_0495);
    let mut compared = 0;
    let mut refused = 0;
    for _ in 0..20_000 {
        let pattern: String = (0..=seed.pick(8))
            .map(|_| pieces[seed.pick(pieces.len())])
            .collect();
        let Ok(tokens) = interoperable_tokens(&pattern) else {
            continue;
        };
        let written = regress::Regex::with_flags(&pattern, "u").map_err(|e| e.to_string());
        let checked = regress::Regex::with_flags(&tokens.checked, "u").map_err(|e| e.to_string());
        assert_eq!(written.is_ok(), checked.is_ok(), "{pattern:?}");
        assert_eq!(written.err(), checked.err(), "{pattern:?}");
        compared += 1;
        refused += usize::from(ecma_regex(&pattern).is_err());
    }
    assert!(
        compared > 5_000 && refused > 500 && refused < compared,
        "{compared} {refused}"
    );
}

#[test]
fn counts_beyond_what_regex_reads_are_clamped() {
    for (pattern, translated) in [
        ("a{0000000000007}", "a{7}"),
        ("a{000}", "a{0}"),
        ("a{3,}", "a{3,}"),
        ("a{4294967296}", "a{4294967295}"),
        ("a{1,99999999999999999999}?", "a{1,4294967295}?"),
    ] {
        assert_eq!(
            interoperable_tokens(pattern).unwrap().translated,
            translated
        );
    }
    // Repeating an expression that matches only the empty string repeats nothing more.
    let empty = ecma_regex("^(){4294967296}$").unwrap();
    assert!(empty.is_match("") && !empty.is_match("a"));
    // Any other expression repeated that often has a program over the limit.
    for pattern in [
        "a{4294967296}",
        "(a|){99999999999999999999}",
        "a{4294967296,}",
    ] {
        before(pattern).unwrap();
        assert_eq!(ecma_regex(pattern).unwrap_err(), PatternFault::TooLarge);
    }
}

/// Every string in a document, and every `pattern` and `patternProperties` key.
fn collect(node: &crate::Node, strings: &mut BTreeSet<String>, patterns: &mut BTreeSet<String>) {
    use crate::Value;
    match &node.value {
        Value::String(s) if s.chars().count() <= 200 => {
            strings.insert(s.clone());
        }
        Value::Array(items) => items.iter().for_each(|v| collect(v, strings, patterns)),
        Value::Object(members) => {
            for (key, value) in members {
                match (key.as_str(), &value.value) {
                    ("pattern", Value::String(p)) => {
                        patterns.insert(p.clone());
                    }
                    ("patternProperties", Value::Object(keys)) => {
                        patterns.extend(keys.iter().map(|(k, _)| k.clone()));
                    }
                    _ => {}
                }
                collect(value, strings, patterns);
            }
        }
        _ => {}
    }
}

fn walk(directory: &Path, out: &mut Vec<std::path::PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(directory)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        let name = path.file_name().unwrap().to_string_lossy();
        if name.starts_with('.') || name == "target" || name == "node_modules" {
            continue;
        }
        if path.is_dir() {
            walk(&path, out);
        } else if ["yaml", "yml", "json"]
            .iter()
            .any(|e| path.extension().is_some_and(|x| x == *e))
        {
            out.push(path);
        }
    }
}

#[test]
fn every_pattern_in_the_repository_keeps_its_verdict_and_its_matches() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut files = vec![];
    // The packages are walked but not among the crate's declared reads: the gate treats a read
    // of a package as a build of it. A change to a package alone does not select this test.
    for area in [
        root.join("spec"),
        root.join("conformance"),
        root.join("packages"),
        root.join("conduitd/examples"),
    ] {
        walk(&area, &mut files);
    }
    let mut strings = BTreeSet::new();
    let mut patterns = BTreeSet::new();
    let mut unread = 0;
    for file in &files {
        // A file the strict reader rejects holds no value to collect; such files are few.
        match crate::read_file(file) {
            Ok(documents) => documents
                .iter()
                .for_each(|d| collect(&d.root, &mut strings, &mut patterns)),
            Err(_) => unread += 1,
        }
    }
    assert!(
        files.len() > 500 && unread * 20 < files.len(),
        "{unread} of {}",
        files.len()
    );
    assert!(patterns.len() > 50, "{patterns:?}");
    // The strings of the documents, every one up to 80 characters taken evenly to at most
    // 4,000, and generated strings from the characters the patterns name.
    let short: Vec<String> = strings
        .into_iter()
        .filter(|s| s.chars().count() <= 80)
        .collect();
    let step = short.len().div_ceil(4_000).max(1);
    let mut samples: Vec<String> = short.into_iter().step_by(step).collect();
    let alphabet: Vec<char> = "az09-._~/#:@ 😀é\n".chars().collect();
    let mut seed = Seeded(0x0495);
    for i in 0..1_500 {
        samples.push(
            (0..i % 70)
                .map(|_| alphabet[seed.pick(alphabet.len())])
                .collect(),
        );
    }
    let (mut accepted, mut matched, mut unmatched) = (0, 0, 0);
    let mut over_limit = vec![];
    for pattern in &patterns {
        let after = ecma_regex(pattern);
        match (before(pattern), &after) {
            // DL10's limit refuses what `regress` accepted; only the case that shows it may.
            (Ok(_), Err(PatternFault::TooLarge)) => over_limit.push(pattern.as_str()),
            (Ok(old), Ok(new)) => {
                accepted += 1;
                for text in &samples {
                    // Whether a match exists does not depend on the order in which a matcher
                    // tries paths; regress's PikeVM avoids backtracking's cost on long strings.
                    let expected =
                        regress::backends::find::<regress::backends::PikeVMExecutor>(&old, text, 0)
                            .next()
                            .is_some();
                    assert_eq!(new.is_match(text), expected, "{pattern:?} on {text:?}");
                    if expected {
                        matched += 1;
                    } else {
                        unmatched += 1;
                    }
                }
            }
            (Err(old), Err(new)) => assert_eq!(&old, new, "{pattern:?}"),
            (old, _) => panic!("{pattern:?}: {:?} became {after:?}", old.map(drop)),
        }
    }
    assert_eq!(over_limit, ["^(a{1000}){1000}$"]);
    assert!(accepted > 50 && matched > 1_000 && unmatched > 1_000);
}

/// Repeated atoms finish on a suffix that does not match. No backtracking matcher finishes
/// these: `^(a+)+$` tries 2^64 ways to split 64 letters before the `!`, and `a*a*b` about 10^10
/// starts and splits of 100,000 letters, so the test's guard is that each match ends at all;
/// the gate stops a test that runs past its time limit. The matcher's linear time is the
/// `regex` crate's guarantee, not something this test measures: the counted bytes are the
/// text's length, recorded before matching, and only show one match per text.
#[test]
fn repeated_atoms_finish_on_a_nonmatching_suffix() {
    for (pattern, text) in [
        (
            "^(a+)+$",
            (|n: usize| format!("{}!", "a".repeat(n))) as fn(usize) -> String,
        ),
        ("a*a*b", |n: usize| "a".repeat(1_000 * n)),
    ] {
        let regex = ecma_regex(pattern).unwrap();
        let mut read = vec![];
        for n in [64, 128] {
            let text = text(n);
            let before = crate::work::counts();
            assert!(!regex.is_match(&text), "{pattern}");
            let after = crate::work::counts();
            assert_eq!(after.matches - before.matches, 1, "{pattern}");
            read.push(after.matched_bytes - before.matched_bytes);
        }
        assert!(read[1] <= 2 * read[0], "{pattern}: read {read:?}");
    }
}
