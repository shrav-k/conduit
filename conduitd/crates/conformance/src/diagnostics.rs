//! The case boundary carries a rule, source, field path and error kind.
//! No draw, expanded value, controller message or formatted library error
//! belongs here. Source and pointer indices never participate in redaction.

pub(super) type Checked<T> = std::result::Result<T, Diagnostic>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SourceStep {
    pub file: Option<String>,
    pub number: usize,
}

impl std::fmt::Display for SourceStep {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(file) = &self.file {
            if self.number == 0 {
                return f.write_str(file);
            }
            write!(f, "{file} ")?;
        }
        write!(f, "step {}", self.number)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Unmatched {
    pub side: Side,
    pub index: usize,
    pub kind: &'static str,
    pub rule: std::borrow::Cow<'static, str>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Side {
    Unexpected,
    Missing,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Requirement(&'static str),
    Count {
        expected: usize,
        found: usize,
        unmatched: Box<[Unmatched]>,
    },
    Nonempty(usize),
    UnexpectedText(&'static str),
    MissingScope(&'static str),
    Extra(&'static str),
    RejectedDocument {
        file: Option<String>,
        number: usize,
    },
    CaseSchema(jsonschema::paths::Location),
    FileAlias,
    Fault(Fault),
}

// Only categories cross this boundary, never Display or Debug on the error.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Fault {
    Storage(serde_json::error::Category),
    Json(serde_json::error::Category),
    Identity(serde_json::error::Category),
    Client(serde_json::error::Category),
    Io(std::io::ErrorKind),
    Document,
    Schema,
    Controller,
}

pub(super) fn sanitize(pointer: &str, fault: Fault) -> Diagnostic {
    let rule = match fault {
        Fault::Storage(_) => "D19",
        Fault::Json(_) => "typed-input",
        Fault::Identity(_) => "identity-map",
        Fault::Client(_) => "identity-client",
        Fault::Io(_) if pointer == "/from" => "scene",
        Fault::Io(_) if pointer.starts_with("/files/") => "file-alias",
        Fault::Io(_) => "fixture-io",
        Fault::Document => "document",
        Fault::Schema => "schema",
        Fault::Controller => "controller-input",
    };
    Diagnostic::new(rule, pointer, Kind::Fault(fault))
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Diagnostic {
    rule: std::borrow::Cow<'static, str>,
    source: Option<SourceStep>,
    pointer: String,
    kind: Kind,
}

impl Diagnostic {
    pub(super) fn new(rule: &'static str, pointer: &str, kind: Kind) -> Self {
        Self {
            rule: rule.into(),
            source: None,
            pointer: pointer.to_owned(),
            kind,
        }
    }

    pub(super) fn at(mut self, source: SourceStep) -> Self {
        self.source.get_or_insert(source);
        self
    }

    pub(super) fn field(mut self, pointer: &str) -> Self {
        if self.pointer.is_empty() {
            self.pointer = pointer.into();
        }
        self
    }
}

pub(super) fn problem(rule: &'static str, pointer: &str, reason: &'static str) -> Diagnostic {
    Diagnostic::new(rule, pointer, Kind::Requirement(reason))
}

impl From<&'static str> for Diagnostic {
    fn from(reason: &'static str) -> Self {
        // Existing invariant checks use fixed spec rule labels.
        let rule = reason
            .split_once(": ")
            .map_or("case-input", |(rule, _)| rule);
        problem(rule, "", reason)
    }
}

impl std::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(at) = &self.source {
            write!(f, "{at}")?;
            if self.rule == "capture" || self.rule == "absent" {
                write!(f, " {}", self.rule)?;
            }
            write!(f, ": ")?;
        }
        if !self.pointer.is_empty() {
            write!(f, "{}: ", self.pointer)?;
        }
        match &self.kind {
            Kind::Requirement(text) => f.write_str(text)?,
            Kind::Count {
                expected,
                found,
                unmatched,
            } => {
                write!(f, "expected {expected} items, found {found}")?;
                for item in unmatched {
                    let side = match item.side {
                        Side::Unexpected => "unexpected",
                        Side::Missing => "missing",
                    };
                    write!(
                        f,
                        "; {side} {} at {}/{} (position {}, rule={})",
                        item.kind,
                        self.pointer,
                        item.index,
                        item.index + 1,
                        item.rule
                    )?;
                }
            }
            Kind::MissingScope(path) => write!(
                f,
                "absence scope missing at {path}; choose a scope returned by this step"
            )?,
            Kind::UnexpectedText(path) => write!(f, "unexpected text under {path}")?,
            Kind::Nonempty(n) => write!(f, "expected an empty map, found {n} fields")?,
            Kind::Extra(tag) => write!(f, "{tag} accepts only kind; remove the extra field")?,
            Kind::RejectedDocument { file, number } => {
                if let Some(file) = file {
                    write!(f, "{file} ")?;
                }
                write!(f, "document {number} rejected by the loader")?;
            }
            Kind::CaseSchema(keyword) => write!(
                f,
                "case schema violation ({keyword}); correct the input, assertion or control fields"
            )?,
            Kind::FileAlias => write!(
                f,
                "file alias {} needs a regular file inside the repository; correct files",
                self.pointer.trim_start_matches("/files/")
            )?,
            Kind::Fault(fault) => match fault {
                Fault::Storage(kind) => write!(
                    f,
                    "storage encoding failed ({kind:?}); check the stored records and invocations"
                )?,
                Fault::Json(kind) => write!(
                    f,
                    "invalid {} ({kind:?}); supply the fields of the declared type",
                    self.pointer.rsplit('/').next().unwrap_or("input")
                )?,
                Fault::Identity(kind) => write!(
                    f,
                    "invalid identity ({kind:?}); use none or unreadable with kind alone, or object with a string id and optional client"
                )?,
                Fault::Client(kind) => write!(
                    f,
                    "invalid client ({kind:?}); supply a map containing only the strings id and name"
                )?,
                Fault::Io(kind) if self.rule == "scene" => write!(
                    f,
                    "unknown scene ({kind:?}); supply a regular file in scenes"
                )?,
                Fault::Io(kind) if self.rule == "file-alias" => write!(
                    f,
                    "file alias {} is unavailable ({kind:?}); supply a regular file inside the repository",
                    self.pointer.trim_start_matches("/files/")
                )?,
                Fault::Io(kind) => write!(
                    f,
                    "file access failed ({kind:?}); supply a readable regular file"
                )?,
                Fault::Document => {
                    f.write_str("invalid document; supply one strict YAML or JSON document")?
                }
                Fault::Schema => {
                    f.write_str("schema check failed; check the declared contract and references")?
                }
                Fault::Controller => f.write_str(
                    "controller rejected the input; check its fields and earlier steps",
                )?,
            },
        }
        write!(f, " [rule={}]", self.rule)
    }
}

// Resolve the loader's location against authored names. Neither a resolved
// filesystem path nor the loader's free-text message belongs in the report.
pub(super) fn submitted<'a>(
    d: &conduit_loader::Diagnostic,
    mut names: impl Iterator<Item = &'a String>,
) -> Diagnostic {
    let file = names.find(|name| Some(*name) == d.file.as_ref()).cloned();
    Diagnostic::new(
        d.rule,
        d.pointer.as_deref().unwrap_or("/"),
        Kind::RejectedDocument {
            file,
            number: d.document.unwrap_or(1),
        },
    )
}

// The controller returns strings. Match the fixed part of each refusal,
// never looking for a rule inside interpolated names, IDs or schema text.
pub(super) fn controller(error: String) -> Diagnostic {
    match error.as_str() {
        "reused ID allocation" => problem(
            "allocation",
            "/evidence/ids",
            "reused ID allocation; supply fresh UUIDs",
        ),
        "exhausted ID allocations" => problem(
            "allocation",
            "/evidence/ids",
            "exhausted ID allocations; supply enough UUIDs",
        ),
        "completion names no invocation" => problem(
            "completion",
            "/invocation",
            "completion names no invocation",
        ),
        "report names no setup" => problem("setup-report", "/invocation", "report names no setup"),
        "store read requires committed stateBytes (FST-008)" => problem(
            "FST-008",
            "/evidence/stateBytes",
            "store read requires committed stateBytes; supply the committed store size",
        ),
        "malformed trustDomain (FST-007)" | "trustDomain never changes (FST-007)" => problem(
            "FST-007",
            "/trustDomain",
            "supply the original, well-formed trust domain",
        ),
        "invalid controller epoch (FST-007)"
        | "first-start cannot change the initial epoch of 1 (FST-007)" => problem(
            "FST-007",
            "/epoch",
            "first start requires the initial epoch of 1",
        ),
        "invalid machine instruction (MCH-036)" | "invalid lower epoch report (MCH-036)" => {
            problem(
                "MCH-036",
                "/report",
                "check the instruction and reported epoch",
            )
        }
        "invalid machine role end report (INST-014)" => problem(
            "INST-014",
            "/report",
            "supply a valid Machine role end report",
        ),
        "invalid first-start machine evidence (MCH-021)"
        | "Missing reported Machine hostname or labels (MCH-021). No runner instruction was issued."
        | "run Machine missing (MCH-021)" => problem(
            "MCH-021",
            "/machine",
            "check the Machine and its reported hostname and labels",
        ),
        "Invalid provider stop outcome (IFC-055)."
        | "Missing original provider (IFC-055)."
        | "Missing stop subject (IFC-055)."
        | "Missing placement for stop (IFC-055)." => problem(
            "IFC-055",
            "/report",
            "check the provider stop outcome and original placement",
        ),
        "the core Type computer.v1 lacks its platform list (CTR-019); nothing changed" => problem(
            "CTR-019",
            "/machine/platform",
            "restore the platform list for computer.v1",
        ),
        msg if msg.starts_with("sign-in.v1 reached its preflight ")
            && msg.ends_with("(ACC-033 row 16, LGN-004)") =>
        {
            problem(
                "ACC-033",
                "/request",
                "check the caller and sign-in target under LGN-004",
            )
        }
        msg if msg.starts_with("machine.name ") && msg.ends_with("(OBJ-001); nothing changed") => {
            problem("OBJ-001", "/machine/name", "supply a valid Machine name")
        }
        msg if msg.starts_with("machine.name ") && msg.ends_with("(IFC-014); nothing changed") => {
            problem(
                "IFC-014",
                "/machine/name",
                "choose a name outside the root's local names",
            )
        }
        msg if msg.starts_with("machine.type ") && msg.ends_with("(D-33); nothing changed") => {
            problem("D-33", "/machine/type", "use the built-in computer.v1 Type")
        }
        msg if msg.starts_with("machine.platform ")
            && msg.ends_with("(OBJ-029); nothing changed") =>
        {
            problem(
                "OBJ-029",
                "/machine/platform",
                "use a declared platform matching the report",
            )
        }
        msg if msg.starts_with("machine.lease ") && msg.ends_with("(OBJ-029); nothing changed") => {
            problem(
                "OBJ-029",
                "/machine/lease",
                "supply a positive whole number followed by s, m or h",
            )
        }
        msg if msg.starts_with("Startup report rejected under OBS-002. ") => problem(
            "OBS-002",
            "/evidence/time",
            "supply an observation time in the request interval",
        ),
        msg if msg.starts_with("Startup report rejected under MCH-021. ") => {
            problem("MCH-021", "/machine", "check the reported Machine facts")
        }
        msg if msg.starts_with("SUB-005 at ") => {
            problem("SUB-005", "/input", "correct the submitted schema")
        }
        msg => {
            // In these formats the controller itself fills the rule slot.
            // In particular, a rule-shaped substring in the detail is never used.
            let rule = msg
                .strip_prefix("replacement was not validated: ")
                .or_else(|| msg.strip_prefix("no outcome cause for "))
                .or_else(|| {
                    msg.strip_prefix("explanation has no cause for ")?
                        .split_once(" (")
                        .map(|(rule, _)| rule)
                });
            let mut refusal = sanitize("/input", Fault::Controller);
            if let Some(rule) = rule.filter(|r| super::checks::rule_id(r)) {
                refusal.rule = rule.to_owned().into();
            } else if let Some((prefix, _)) = msg.split_once(": ") {
                // These errors can contain arbitrary details after the colon.
                // Accept only the controller's fixed rule prefixes.
                const PREFIXES: &[&str] = &[
                    "ACC-014", "CON-016", "CON-017", "FST-001", "IFC-033", "LGN-004", "MAN-013",
                    "NAM-014", "NAM-020", "PKG-018", "SCH-015", "SCH-016", "SEC-009", "SUB-005",
                    "SUB-011", "TPL-101",
                ];
                if let Some(&rule) = PREFIXES.iter().find(|&&rule| rule == prefix) {
                    refusal.rule = rule.into();
                }
            }
            refusal
        }
    }
}

pub(super) fn token(name: &str) -> String {
    name.replace('~', "~0").replace('/', "~1")
}
