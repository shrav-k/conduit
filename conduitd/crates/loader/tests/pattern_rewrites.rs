//! Rewrites of the specification's patterns under ruling 48, point 3.
//! Every old expression is matched by regress, as are all patterns in its new allOf/not.
mod common;
use common::*;
use conduit_loader::{Node, Value, read_file};
use serde_json::Value as Json;

#[test]
fn every_rewritten_pattern_keeps_its_verdict() {
    let cases = [
        (
            "address.v1",
            "",
            r###"^([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+(?![0-9]+(/|$))[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?(/[a-z0-9][a-z0-9._-]*)*$"###,
        ),
        (
            "qualified-reference.v1",
            "",
            r###"^([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+(?![0-9]+([/#]|$))[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?(/[a-z0-9][a-z0-9._-]*)*#(?=.{1,63}$)[a-z][a-z0-9-]*(\.[a-z][a-z0-9-]*)*$"###,
        ),
        (
            "destination.v1",
            "",
            r###"^(/(?!-(/|$))([^/~]|~[01])*)+$"###,
        ),
        (
            "template-spec.v1",
            "/$defs/reaches/properties/to/items",
            r###"^/(conduits/[a-z][a-z0-9-]{0,62}/target|(config|conduits/[a-z][a-z0-9-]{0,62}/arguments)(/(?!-(/|$))([^/~]|~[01])*)*)$"###,
        ),
        (
            "pool-template-spec.v1",
            "/$defs/reaches/properties/to/items",
            r###"^/config(/(?!-(/|$))([^/~]|~[01])*)*$"###,
        ),
        (
            "conduit-template-spec.v1",
            "/$defs/reaches/properties/to/items",
            r###"^/(operations|requirements/[a-z][a-z0-9-]{0,62}/arguments(/(?!-(/|$))([^/~]|~[01])*)*)$"###,
        ),
        (
            "server-package.v1",
            "/properties/transport/anyOf/1/properties/url",
            r###"^https?://[^\s]+$"###,
        ),
    ];

    fn strings(node: &Node, out: &mut Vec<String>) {
        match &node.value {
            Value::String(s) => out.push(s.clone()),
            Value::Array(items) => items.iter().for_each(|v| strings(v, out)),
            Value::Object(members) => members.iter().for_each(|(_, v)| strings(v, out)),
            _ => {}
        }
    }
    fn examples_in(dir: &std::path::Path, out: &mut Vec<String>) {
        for file in files_in(dir) {
            // A file rejected by the strict reader has no document value to match.
            if let Ok(documents) = read_file(&file) {
                for document in documents {
                    strings(&document.root, out);
                }
            }
        }
        for sub in directories_in(dir) {
            examples_in(&sub, out);
        }
    }
    enum Expression {
        Pattern(regress::Regex),
        All(Vec<Expression>),
        Not(Box<Expression>),
    }
    impl Expression {
        fn read(schema: &Json) -> Self {
            if let Some(p) = schema.get("pattern").and_then(Json::as_str) {
                Self::Pattern(regress::Regex::with_flags(p, "u").unwrap())
            } else if let Some(parts) = schema.get("allOf").and_then(Json::as_array) {
                Self::All(parts.iter().map(Self::read).collect())
            } else {
                Self::Not(Box::new(Self::read(&schema["not"])))
            }
        }
        fn matches(&self, s: &str) -> bool {
            match self {
                Self::Pattern(p) => {
                    regress::backends::find::<regress::backends::PikeVMExecutor>(p, s, 0)
                        .next()
                        .is_some()
                }
                Self::All(parts) => parts.iter().all(|p| p.matches(s)),
                Self::Not(p) => !p.matches(s),
            }
        }
    }
    let mut samples = Vec::new();
    examples_in(&examples(), &mut samples);
    let base = [
        "",
        "a",
        "-",
        "--",
        ".",
        "..",
        "~",
        "~0",
        "~1",
        "~2",
        "0",
        "123",
        "a.1",
        "a.org",
        "xn--a.org",
        "a_b",
        "a-b",
        "😀",
        "é",
        "a\n",
    ];
    for a in base {
        for b in base {
            for text in [
                format!("{a}.{b}"),
                format!("{a}.{b}/p"),
                format!("{a}.{b}#read.v1"),
                format!("/{a}/{b}"),
            ] {
                samples.push(text);
            }
        }
    }
    // Boundary lengths of DNS labels and export names; all template destinations, empty
    // reference tokens, dash tokens, escaped tokens, malformed escapes, line terminators.
    for n in [0, 1, 2, 62, 63, 64, 65] {
        for c in ['a', '0', '-'] {
            let part = c.to_string().repeat(n);
            samples.extend([
                format!("{part}.org"),
                format!("a.{part}"),
                format!("a.org/{part}"),
                format!("a.org#{part}"),
                format!("a.org#x.{part}"),
            ]);
        }
    }
    for token in base {
        for root in [
            "config",
            "conduits/a/arguments",
            "conduits/a/target",
            "entries/a/arguments",
            "entries/a/machine",
            "entries/a/runtime",
            "operations",
            "requirements/a/arguments",
        ] {
            for tail in ["", "/", "/x", "/-", "/--", "/~0", "/~1"] {
                samples.push(format!("/{root}/{token}{tail}"));
            }
        }
    }
    // Every ECMA-262 white space and line terminator, their near neighbors, and the code
    // points Python's shorthand used to include incorrectly.
    for code in [
        9, 10, 11, 12, 13, 32, 160, 0x1680, 0x2028, 0x2029, 0x202f, 0x205f, 0x3000, 0xfeff, 0x1c,
        0x1d, 0x1e, 0x1f, 0x85,
    ]
    .into_iter()
    .chain(0x2000..=0x200a)
    {
        for nearby in code - 1..=code + 1 {
            let c = char::from_u32(nearby).unwrap();
            for prefix in ["http://", "https://", "https://example.org/"] {
                samples.extend([format!("{prefix}{c}"), format!("{prefix}x{c}y")]);
            }
        }
    }
    // Deterministic generated strings, with useful stems so matches and refusals are both
    // common. No external RNG, locale, wall clock or network decides a test case.
    let alphabet: Vec<char> = "abc019-._~/#: 😀é\n\r\u{feff}".chars().collect();
    let stems = [
        "",
        "a.org/",
        "a.123/",
        "a.org#",
        "/config/",
        "/conduits/a/arguments/",
        "/entries/a/arguments/",
        "/requirements/a/arguments/",
        "https://",
    ];
    let mut state = 0x123456789abcdef_u64;
    for i in 0..6000 {
        let mut text = stems[i % stems.len()].to_string();
        for _ in 0..i % 70 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            text.push(alphabet[(state >> 32) as usize % alphabet.len()]);
        }
        samples.push(text);
    }
    assert!(samples.len() > 10_000);
    for (name, pointer, old) in cases {
        let old = regress::Regex::with_flags(old, "u").unwrap();
        let schema = specification()
            .contract(name)
            .unwrap()
            .pointer(pointer)
            .unwrap();
        let new = Expression::read(schema);
        let mut accepted = 0;
        for text in &samples {
            let before =
                regress::backends::find::<regress::backends::PikeVMExecutor>(&old, text, 0)
                    .next()
                    .is_some();
            assert_eq!(before, new.matches(text), "{name}{pointer}: {text:?}");
            accepted += usize::from(before);
        }
        assert!(
            accepted > 0 && accepted < samples.len(),
            "{name}: vacuous comparison"
        );
    }
}

#[test]
fn pools_accept_only_config_destinations_and_no_entries() {
    use serde_json::json;
    let load = |document: Json| submit(&[("pool.json", &document.to_string())]);
    let spec = json!({"type":format!("{}#pool.v1",core())});
    let framed = |spec: &Json| json!({"apiVersion":api(),"kind":"Pool","metadata":{"name":"workspace"},"spec":spec});
    let templates =
        |spec: &Json| json!({"apiVersion":api(),"templates":{"pools":{"workspace":spec}}});
    let inline = |spec: &Json| json!({"apiVersion":api(),"pools":{"workspace":spec}});
    for (shape, location) in [
        (&framed as &dyn Fn(&Json) -> Json, "/spec"),
        (&templates, "/templates/pools/workspace/entries"),
        (&inline, "/pools/workspace/entries"),
    ] {
        load(shape(&spec)).unwrap();
        for entries in [json!({}), json!({"x":{"from":"directory"}})] {
            let mut pool = spec.clone();
            pool["entries"] = entries;
            let errors = load(shape(&pool)).unwrap_err();
            assert_eq!(errors.rules(), ["SUB-005"]);
            assert_eq!(errors.0[0].pointer.as_deref(), Some(location), "{errors}");
            assert!(errors.to_string().contains("entries"), "{errors}");
        }
    }
    for pointer in ["/config", "/config/entry/a~1b/~0", "/config/--"] {
        let mut pool = spec.clone();
        pool["inputs"] = json!({"item":{"schema":{"type":"string"},"to":[pointer]}});
        load(framed(&pool)).unwrap();
        load(templates(&pool)).unwrap();
    }
    for pointer in [
        "/entries/x/machine",
        "/entries/x/runtime",
        "/entries/x/arguments",
        "/entries/x/arguments/item",
        "/config/-/a",
        "/config/-",
        "/config/~2",
        "/config/~",
    ] {
        let mut pool = spec.clone();
        pool["inputs"] = json!({"item":{"schema":{"type":"string"},"to":[pointer]}});
        for document in [framed(&pool), templates(&pool)] {
            let errors = load(document).unwrap_err();
            assert_eq!(errors.rules(), ["SUB-005"]);
            assert!(
                errors.0.iter().any(|d| d
                    .pointer
                    .as_deref()
                    .is_some_and(|p| p.ends_with("/inputs/item/to/0"))),
                "{errors}"
            );
        }
    }
}

#[test]
fn resource_example_fails_only_on_depends_on() {
    let file = "OBJ-019-depends-on-in-snake-case.yaml";
    let text = std::fs::read_to_string(examples().join("invalid").join(file)).unwrap();
    let errors = submit(&[(file, &text)]).unwrap_err();
    assert_eq!(errors.rules(), ["SUB-005"]);
    assert_eq!(errors.0[0].pointer.as_deref(), Some(""));
    assert!(errors.to_string().contains("depends_on"), "{errors}");
    submit(&[(file, &text.replace("depends_on: [cache]", ""))]).unwrap();
}

// The profile syntax is ECMA-262 with u. Check the linear matcher against
// that grammar, especially the class operators of Rust's regex syntax.
#[test]
fn interoperable_patterns_keep_unicode_and_class_membership() {
    fn compare(p: &str, texts: &[&str]) {
        let expected = regress::Regex::with_flags(p, "u").unwrap();
        let actual = conduit_loader::formats::ecma_regex(p).unwrap();
        for text in texts {
            assert_eq!(
                actual.is_match(text),
                expected.find(text).is_some(),
                "{p:?} on {text:?}"
            );
        }
    }
    let atoms = [
        "a",
        "b",
        "0",
        "😀",
        "é",
        r"\.",
        r"\[",
        r"\\",
        "[[]",
        "[]",
        "[^]",
        "[^[]",
        "[&&]",
        "[a&&b]",
        "[||]",
        "[~~]",
        "[--a]",
        "[-a-z]",
        "[a-b-c]",
        "[a-z-]",
        r"[\-a]",
        r"[\[\]]",
        "[^^]",
        "[🌀-😃]",
        "[^\n]",
        "(x|y)",
        "()",
        "[[:abc:]",
        "[0-9]",
        "[a-zA-Z]",
        "[a-z0-9._-]",
    ];
    let samples = [
        "", "a", "x", "aa", "b", "[", "]", "-", "&", "|", "~", "^", ":", "\n", "a\n", "é", "😀",
        "🌀", "😃", "😄",
    ];
    for atom in atoms {
        compare(atom, &samples);
    }
    let mut seed = 0x14_2020_0016_u64;
    let mut pick = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as usize % n
    };
    let alphabet = "0abcxyé&😀[-]~\n^|.\\".chars().collect::<Vec<_>>();
    for _ in 0..20_000 {
        let mut p = String::from(if pick(2) == 0 { "^" } else { "" });
        for _ in 0..=pick(4) {
            p.push_str(atoms[pick(atoms.len())]);
            p.push_str(["", "?", "+", "{1,3}", "{0,2}?", "*", "{002}", "{01,}"][pick(8)]);
            // An alternative may be empty, before or after a bar.
            p.push_str(["", "", "", "|", "||"][pick(5)]);
        }
        if pick(2) == 0 {
            p.push('$');
        }
        let text: String = (0..pick(65))
            .map(|_| alphabet[pick(alphabet.len())])
            .collect();
        compare(&p, &[&text, samples[pick(samples.len())]]);
    }
}

/// Run on a thread with the stack the controller has: 2 MiB. A build without optimization
/// uses several times the stack per level, so there the shapes are checked for their result
/// on a larger one, and the 2 MiB bound is the release build's.
fn on_controller_stack(check: impl FnOnce() + Send + 'static) {
    let stack = if cfg!(debug_assertions) { 64 } else { 2 } << 20;
    std::thread::Builder::new()
        .stack_size(stack)
        .spawn(check)
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn many_alternatives_are_checked_without_exhausting_the_stack() {
    // `regress` held 30,000 alternatives as nested pairs and overflowed a 2 MiB stack,
    // aborting the process, before it could answer.
    on_controller_stack(|| {
        let word = |mut i: usize| {
            let mut w = String::from("x");
            while i > 0 {
                w.push(char::from(b'a' + (i % 26) as u8));
                i /= 26;
            }
            w
        };
        let pattern = format!(
            "^({})$",
            (0..50_000).map(word).collect::<Vec<_>>().join("|")
        );
        let regex = conduit_loader::formats::ecma_regex(&pattern).unwrap();
        assert!(regex.is_match(&word(49_999)) && !regex.is_match("y"));
    });
}

#[test]
fn the_deepest_groups_ecma_262_accepts_compile_on_the_controller_stack() {
    use conduit_loader::formats::{PatternFault, ecma_regex};
    // Each level holds a group, an alternation, a sequence and a repetition: the most that
    // `regex` counts and recurses through for one level that `regress` counts.
    let shape = |levels: usize| {
        let mut p = String::from("[a-z]");
        for _ in 0..levels {
            p = format!("(a|b{p}*c|d)");
        }
        p
    };
    on_controller_stack(move || {
        let deepest = (1..1_000)
            .take_while(|n| regress::Regex::with_flags(&shape(*n), "u").is_ok())
            .last()
            .unwrap();
        assert!(deepest >= 250, "{deepest}");
        let regex = ecma_regex(&shape(deepest)).unwrap();
        assert!(regex.is_match("a") && !regex.is_match("x"));
        let Err(PatternFault::Syntax(why)) = ecma_regex(&shape(deepest + 1)) else {
            panic!("one level deeper is accepted");
        };
        assert!(why.contains("too deeply nested"), "{why}");
    });
}
