//! What the validator is given beyond the crate's defaults: the grammars of `uuid` and
//! `duration` that SCH-004 cites, and `pattern` evaluated as ECMA-262 with the `u` flag
//! (SCH-016).

use jsonschema::{Keyword, ValidationError, paths::Location};
use serde_json::{Map, Value};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

/// Whether a string matches the grammar of a UUID in RFC 9562, section 4:
///
/// ```text
/// UUID     = 4hexOctet "-" 2hexOctet "-" 2hexOctet "-" 2hexOctet "-" 6hexOctet
/// hexOctet = HEXDIG HEXDIG
/// HEXDIG   = DIGIT / "A" / "B" / "C" / "D" / "E" / "F"
/// ```
///
/// The quoted letters of ABNF match either case (RFC 5234, section 2.3), and RFC 9562 says the
/// letters are case-insensitive on input. The grammar fixes no version and no variant: the Nil
/// UUID and the Max UUID, which RFC 9562 defines, match it, and so does a UUID whose variant
/// field is one that RFC 9562 reserves. JSON Schema 2020-12 cites RFC 4122 for this format;
/// SCH-004 has the grammar of RFC 9562 checked, and the two grammars are the same.
pub fn is_uuid(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(at, byte)| match at {
            8 | 13 | 18 | 23 => *byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

/// Whether a string matches the grammar of a duration in RFC 3339, appendix A:
///
/// ```text
/// dur-second = 1*DIGIT "S"
/// dur-minute = 1*DIGIT "M" [dur-second]
/// dur-hour   = 1*DIGIT "H" [dur-minute]
/// dur-time   = "T" (dur-hour / dur-minute / dur-second)
/// dur-day    = 1*DIGIT "D"
/// dur-week   = 1*DIGIT "W"
/// dur-month  = 1*DIGIT "M" [dur-day]
/// dur-year   = 1*DIGIT "Y" [dur-month]
/// dur-date   = (dur-day / dur-month / dur-year) [dur-time]
/// duration   = "P" (dur-date / dur-time / dur-week)
/// ```
///
/// The quoted letters of ABNF match either case (RFC 5234, section 2.3), as for [`is_uuid`]
/// and as the schema profile says, so `p1d` matches; the `jsonschema` crate's own check takes
/// only capitals. A digit is ASCII, and a fraction, a sign and a week beside another unit are
/// not in the grammar.
pub fn is_duration(text: &str) -> bool {
    /// The designators of a run of units, each after one or more digits, or none where the
    /// run is not of that form.
    fn units(text: &[u8]) -> Option<Vec<u8>> {
        let mut designators = Vec::new();
        let mut digits = 0;
        for byte in text {
            if byte.is_ascii_digit() {
                digits += 1;
            } else if digits > 0 && byte.is_ascii_alphabetic() {
                designators.push(byte.to_ascii_uppercase());
                digits = 0;
            } else {
                return None;
            }
        }
        (digits == 0).then_some(designators)
    }
    let bytes = text.as_bytes();
    let Some(rest) = bytes
        .strip_prefix(b"P")
        .or_else(|| bytes.strip_prefix(b"p"))
    else {
        return false;
    };
    let (date, time) = match rest.iter().position(|b| b.eq_ignore_ascii_case(&b'T')) {
        Some(at) => (&rest[..at], Some(&rest[at + 1..])),
        None => (rest, None),
    };
    let (Some(date), time) = (units(date), time.map(units)) else {
        return false;
    };
    let date_ok = matches!(
        date.as_slice(),
        b"" | b"D" | b"M" | b"MD" | b"Y" | b"YM" | b"YMD"
    );
    match time {
        None => date.as_slice() == b"W" || (date_ok && !date.is_empty()),
        Some(None) => false,
        Some(Some(time)) => {
            date_ok && matches!(time.as_slice(), b"H" | b"HM" | b"HMS" | b"M" | b"MS" | b"S")
        }
    }
}

/// The largest program that matching one pattern may need: 10 MiB (10,485,760 bytes), the
/// default size limit of the [regex](https://crates.io/crates/regex) crate. A limit that this
/// controller states under DL10: a pattern over it is rejected under SUB-011 (owner,
/// 2026-12-16).
pub const PATTERN_PROGRAM_LIMIT: usize = 10 * (1 << 20);

/// Why a pattern is not accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PatternFault {
    /// Outside the interoperable tokens, or not ECMA-262 in Unicode mode (SCH-016).
    Syntax(String),
    /// Its linear-time program is larger than [`PATTERN_PROGRAM_LIMIT`] (SUB-011).
    TooLarge,
}

/// The words of a [`PatternFault::TooLarge`], by which a validator's build error is told apart.
pub(crate) const TOO_LARGE: &str = "the pattern's linear-time matching program is larger than";

impl PatternFault {
    /// The ID of the promise the rejection rests on.
    pub fn rule(&self) -> &'static str {
        match self {
            Self::Syntax(_) => "SCH-016",
            Self::TooLarge => "SUB-011",
        }
    }
}

impl std::fmt::Display for PatternFault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Syntax(why) => f.write_str(why),
            Self::TooLarge => write!(
                f,
                "{TOO_LARGE} {PATTERN_PROGRAM_LIMIT} bytes (10 MiB), the limit on a pattern that \
                 this controller states under DL10; lower its repetition counts or split it \
                 into several patterns"
            ),
        }
    }
}

/// A pattern using the interoperable tokens of JSON Schema 2020-12, core, section 6.4,
/// plus escaped pattern punctuation, read as ECMA-262 in Unicode mode (SCH-016), and matched
/// in time linear in the length of the text.
///
/// `regress` checks the syntax, so that SCH-016 and its messages are those of an ECMA-262
/// parser. The tokens leave out backreferences and lookaround, so every accepted pattern is a
/// regular expression, and the `regex` crate, whose matching never backtracks, matches its
/// translation. Nothing falls back to a backtracking matcher: a pattern whose program would
/// pass [`PATTERN_PROGRAM_LIMIT`] is rejected (owner, 2026-12-16).
pub fn ecma_regex(pattern: &str) -> Result<Pattern, PatternFault> {
    crate::work::pattern_compiled();
    let tokens = interoperable_tokens(pattern).map_err(PatternFault::Syntax)?;
    regress::Regex::with_flags(&tokens.checked, "u")
        .map_err(|error| PatternFault::Syntax(error.to_string()))?;
    // `regress` refuses groups and classes nested more than 256 deep before this point.
    // `regex` counts each group, alternation, concatenation and repetition as a level, so its
    // default of 250 would reject patterns that ECMA-262 accepts. Lifted, it compiles the
    // deepest accepted shapes on a 2 MiB stack (`tests/pattern_rewrites.rs`).
    regex::RegexBuilder::new(&tokens.translated)
        .size_limit(PATTERN_PROGRAM_LIMIT)
        .nest_limit(u32::MAX)
        .build()
        .map(Pattern)
        .map_err(|error| match error {
            regex::Error::CompiledTooBig(_) => PatternFault::TooLarge,
            // Not reached for a pattern that the tokens and `regress` accept; the
            // differential tests compare the two readings.
            other => PatternFault::Syntax(other.to_string()),
        })
}

/// A pattern accepted by [`ecma_regex`], ready to match.
#[derive(Clone, Debug)]
pub struct Pattern(regex::Regex);

impl Pattern {
    /// Whether the pattern matches anywhere in the text: a pattern is not anchored.
    pub fn is_match(&self, text: &str) -> bool {
        crate::work::matched(text.len());
        self.0.is_match(text)
    }
}

/// A pattern read through the interoperable tokens.
struct Tokens {
    /// The pattern, with each `|` outside a class left out, for the syntax check. The tokens
    /// allow no quantifier straight after a `|`, so each alternative is checked as it would
    /// be beside the bar. `regress` holds a run of alternatives as nested pairs, and its
    /// recursion over them overflows a 2 MiB stack near 30,000 alternatives.
    checked: String,
    /// The same expression in the syntax of the `regex` crate.
    translated: String,
}

/// A count of a range quantifier, as `regex` reads one: at most `u32::MAX`. A larger count
/// repeats an expression that matches only the empty string as that count does, and makes
/// the program of any other pass [`PATTERN_PROGRAM_LIMIT`].
fn count(out: &mut String, digits: &[char]) {
    let digits: String = digits.iter().skip_while(|d| **d == '0').collect();
    match digits.parse::<u32>() {
        Ok(n) => out.push_str(&n.to_string()),
        Err(_) if digits.is_empty() => out.push('0'),
        Err(_) => out.push_str(&u32::MAX.to_string()),
    }
}

// ECMA classes have literals and ranges. Spell each literal by code point
// so that [, &&, -- and ~~ cannot become nested classes or set operations.
fn class(out: &mut String, negated: bool, atoms: &[(char, bool)]) {
    use std::fmt::Write;
    out.push('[');
    if negated != atoms.is_empty() {
        out.push('^');
    }
    if atoms.is_empty() {
        out.push_str(r"\x{0}-\x{10ffff}");
    }
    let mut i = 0;
    while i < atoms.len() {
        write!(out, r"\x{{{:x}}}", atoms[i].0 as u32).unwrap();
        if i + 2 < atoms.len() && atoms[i + 1] == ('-', false) {
            write!(out, r"-\x{{{:x}}}", atoms[i + 2].0 as u32).unwrap();
            i += 2;
        }
        i += 1;
    }
    out.push(']');
}

/// Tokenize before compiling: constructs accepted by a regex library but outside SCH-016
/// must not enter an authored schema. The Python checker uses the same token list.
fn interoperable_tokens(pattern: &str) -> Result<Tokens, String> {
    let mut tokens = Tokens {
        checked: String::with_capacity(pattern.len()),
        translated: String::with_capacity(pattern.len()),
    };
    let chars: Vec<char> = pattern.chars().collect();
    let mut at = 0;
    let mut can_quantify = false;
    while at < chars.len() {
        let start = at;
        let c = chars[at];
        // Whether the token is written to both outputs as it stands.
        let mut verbatim = true;
        match c {
            '\\' => {
                at += 1;
                if !chars
                    .get(at)
                    .is_some_and(|c| "^$\\.*+?()[]{}|".contains(*c))
                {
                    return Err("only escaped pattern punctuation is allowed".into());
                }
                can_quantify = true;
            }
            '[' => {
                at += 1;
                let mut atoms = vec![];
                let negated = chars.get(at) == Some(&'^');
                if negated {
                    at += 1;
                }
                while at < chars.len() && chars[at] != ']' {
                    let escaped = chars[at] == '\\';
                    if escaped {
                        at += 1;
                        if !chars
                            .get(at)
                            .is_some_and(|c| "^$\\.*+?()[]{}|-".contains(*c))
                        {
                            return Err(
                                "only escaped pattern punctuation is allowed in a class".into()
                            );
                        }
                    }
                    atoms.push((chars[at], escaped));
                    at += 1;
                }
                if chars.get(at) != Some(&']') {
                    return Err("an unclosed character class".into());
                }
                class(&mut tokens.translated, negated, &atoms);
                tokens.checked.extend(&chars[start..=at]);
                verbatim = false;
                can_quantify = true;
            }
            '(' => {
                if chars.get(at + 1) == Some(&'?') {
                    return Err("only simple grouping is allowed".into());
                }
                can_quantify = false;
            }
            '|' => {
                tokens.translated.push('|');
                verbatim = false;
                can_quantify = false;
            }
            '^' | '$' => can_quantify = false,
            '*' | '+' | '?' | '{' => {
                if !can_quantify {
                    return Err("a quantifier without an atom".into());
                }
                if c == '{' {
                    at += 1;
                    let begin = at;
                    while chars.get(at).is_some_and(char::is_ascii_digit) {
                        at += 1;
                    }
                    if at == begin {
                        return Err("a range quantifier needs a decimal count".into());
                    }
                    tokens.translated.push('{');
                    count(&mut tokens.translated, &chars[begin..at]);
                    if chars.get(at) == Some(&',') {
                        at += 1;
                        let upper = at;
                        while chars.get(at).is_some_and(char::is_ascii_digit) {
                            at += 1;
                        }
                        tokens.translated.push(',');
                        if at > upper {
                            count(&mut tokens.translated, &chars[upper..at]);
                        }
                    }
                    if chars.get(at) != Some(&'}') {
                        return Err("an unclosed range quantifier".into());
                    }
                    tokens.translated.push('}');
                    tokens.checked.extend(&chars[start..=at]);
                    verbatim = false;
                }
                if chars.get(at + 1) == Some(&'?') {
                    at += 1;
                    if !verbatim {
                        tokens.translated.push('?');
                        tokens.checked.push('?');
                    }
                }
                can_quantify = false;
            }
            '.' => return Err("the wildcard is outside the interoperable tokens".into()),
            _ => can_quantify = true,
        }
        if verbatim {
            tokens.checked.extend(&chars[start..=at]);
            tokens.translated.extend(&chars[start..=at]);
        }
        at += 1;
    }
    Ok(tokens)
}

/// The keyword `pattern`, evaluated by an ECMA-262 matcher. It takes the place of the crate's
/// own `pattern`, which translates a pattern into the syntax of another matcher as far as it
/// can, and passes one with a lookaround to that matcher untranslated.
struct EcmaPattern {
    pattern: String,
    regex: Pattern,
}

impl<'i> Keyword<'i> for EcmaPattern {
    fn validate(&self, instance: &'i Value) -> Result<(), ValidationError<'i>> {
        if self.is_valid(instance) {
            Ok(())
        } else {
            Err(ValidationError::custom(format!(
                "{instance} does not match the pattern '{}'",
                self.pattern
            )))
        }
    }

    fn is_valid(&self, instance: &'i Value) -> bool {
        // A pattern is not anchored: it is valid where the expression matches anywhere.
        match instance {
            Value::String(text) => self.regex.is_match(text),
            _ => true,
        }
    }
}

/// The prefix of the message of a schema that holds a `pattern` an ECMA-262 matcher rejects.
pub(crate) const NOT_ECMA: &str = "not a regular expression of ECMA-262";

/// One compilation per distinct source in a prepared set of validators, a rejection
/// included. The keyword factory is shared by the provider. No instances are retained.
#[derive(Clone, Default)]
pub struct Patterns(Arc<Mutex<BTreeMap<String, Result<Pattern, PatternFault>>>>);

impl Patterns {
    pub fn get(&self, pattern: &str) -> Result<Pattern, PatternFault> {
        // A panic while the lock was held leaves no partial entry: insertion is the last step.
        let mut cache = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cache
            .entry(pattern.into())
            .or_insert_with(|| ecma_regex(pattern))
            .clone()
    }
    pub fn options(&self) -> jsonschema::ValidationOptions<'static> {
        let patterns = self.clone();
        jsonschema::draft202012::options()
            .should_validate_formats(true)
            .should_ignore_unknown_formats(false)
            .with_format("uuid", is_uuid)
            .with_format("duration", is_duration)
            .with_keyword("pattern", move |parent, value, location| {
                pattern_keyword(&patterns, parent, value, location)
            })
    }
}

fn pattern_keyword<'a>(
    patterns: &Patterns,
    _parent: &'a Map<String, Value>,
    value: &'a Value,
    _location: Location,
) -> Result<Box<dyn for<'i> Keyword<'i>>, ValidationError<'a>> {
    let pattern = value
        .as_str()
        .ok_or_else(|| ValidationError::custom("`pattern` is not a string"))?;
    let regex = patterns.get(pattern).map_err(|fault| match fault {
        PatternFault::Syntax(why) => {
            ValidationError::custom(format!("{NOT_ECMA}: '{pattern}': {why}"))
        }
        PatternFault::TooLarge => ValidationError::custom(fault.to_string()),
    })?;
    Ok(Box::new(EcmaPattern {
        pattern: pattern.to_string(),
        regex,
    }))
}

/// The validator's options: JSON Schema 2020-12 (SCH-001), every format the profile lists
/// asserted and not only annotated (SCH-001, SCH-004), `uuid` by [`is_uuid`], `duration` by
/// [`is_duration`], a format the crate does not know rejected rather than ignored, and
/// `pattern` as ECMA-262 (SCH-016).
///
/// The crate checks `date-time` and `date` by RFC 3339, and `uri` and `uri-reference` by RFC
/// 3986, the grammars the profile cites. `patternProperties` is still matched by the crate's
/// own controller, which cannot be replaced; no schema of the specification uses it, and the core
/// matches it itself when it validates the schemas that authors write, from increment 2, as
/// the first build's log of increment 1 records.
pub fn options() -> jsonschema::ValidationOptions<'static> {
    Patterns::default().options()
}

#[cfg(test)]
#[path = "formats_tests.rs"]
mod tests;
