//! File input, case validation and assertions. This crate owns all I/O for the pure core.
mod checks;
mod diagnostics;
mod expect;
mod expected;
mod owed;
mod packages;
pub mod pieces;
mod portable;
mod records;
mod scenes;
mod schemas;
#[cfg(test)]
mod source_tests;
mod steps;
mod storage;
use conduit_controller::{Context, Input, State};
use conduit_loader::{
    Specification, Syntax, diagnostic_result as diagnostic, read_bytes, read_file,
    read_submitted_files,
};
use diagnostics::{
    Checked, Diagnostic, Fault, Kind, SourceStep, controller, problem, sanitize, token,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, String>;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    id: String,
    layers: Vec<String>,
    promises: Vec<String>,
    title: String,
    profile: Option<String>,
    from: Option<String>,
    #[serde(default)]
    initial: Initial,
    files: BTreeMap<String, String>,
    #[serde(skip)]
    file_origins: BTreeMap<String, scenes::FileOrigin>,
    steps: Vec<Value>,
    #[serde(skip)]
    origins: Vec<(String, usize)>,
    #[serde(skip)]
    setup_steps: usize,
    #[serde(skip)]
    repository: Option<PathBuf>,
}
#[derive(Debug, Default, Deserialize)]
#[serde(tag = "recipe", rename_all = "kebab-case", deny_unknown_fields)]
enum Initial {
    #[default]
    Empty,
}

#[derive(Debug, PartialEq)]
pub struct CaseReport {
    pub id: String,
    pub promises: Vec<String>,
    pub steps: usize,
    pub storage: Vec<Value>,
}

#[derive(Debug, PartialEq)]
pub struct ExpectedFailure {
    pub id: String,
    pub promises: Vec<String>,
    pub reason: String,
    pub error: String,
}

impl std::fmt::Display for ExpectedFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "EXPECTED FAILURE {} ({}): {}",
            self.id,
            self.promises.join(", "),
            self.reason
        )?;
        for line in self.error.lines() {
            write!(f, "\n  {line}")?;
        }
        Ok(())
    }
}

#[derive(Debug, PartialEq)]
pub struct RunReport {
    pub passed: Vec<CaseReport>,
    pub expected_failures: Vec<ExpectedFailure>,
}

fn read_value(path: &Path) -> Result<Value> {
    read_fixture(path, "/").map_err(|d| d.to_string())
}

fn read_fixture(path: &Path, pointer: &'static str) -> Checked<Value> {
    let bytes = std::fs::read(path).map_err(|e| sanitize(pointer, Fault::Io(e.kind())))?;
    let syntax =
        Syntax::of(&path.to_string_lossy()).ok_or_else(|| sanitize(pointer, Fault::Document))?;
    let documents = read_bytes(syntax, &bytes).map_err(|_| sanitize(pointer, Fault::Document))?;
    if documents.len() != 1 {
        return Err(problem(
            "document",
            pointer,
            "expected one control document",
        ));
    }
    Ok(documents[0].to_json())
}

fn paths(directory: &Path, expected_failures: &Path, found: &mut Vec<PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(directory)
        .map_err(|e| sanitize("/conformance", Fault::Io(e.kind())).to_string())?
    {
        let path = entry
            .map_err(|e| sanitize("/conformance", Fault::Io(e.kind())).to_string())?
            .path();
        if path == expected_failures || path == expected_failures.with_file_name("owed") {
            continue;
        }
        if path.is_symlink() {
            return Err("symlink in the case tree; use regular directories and files".into());
        }
        if path.is_dir() {
            paths(&path, expected_failures, found)?;
        } else if path
            .file_name()
            .is_some_and(|s| s == "case.yaml" || s == "index.yaml")
        {
            found.push(path);
        }
    }
    Ok(())
}

#[test]
fn case_discovery_skips_only_top_level_expected_failures() {
    let directory =
        std::env::temp_dir().join(format!("conduit-case-discovery-{}", std::process::id()));
    let fragments = directory.join("expected-failures");
    let nested = directory.join("language").join("expected-failures");
    std::fs::create_dir_all(&fragments).unwrap();
    std::fs::create_dir_all(nested.join("sample")).unwrap();
    for path in [
        fragments.join("index.yaml"),
        fragments.join("case.yaml"),
        nested.join("index.yaml"),
        nested.join("sample").join("case.yaml"),
    ] {
        std::fs::write(path, "not read during discovery").unwrap();
    }
    let mut found = vec![];
    let result = paths(&directory, &fragments, &mut found);
    std::fs::remove_dir_all(&directory).unwrap();
    result.unwrap();
    found.sort();
    assert_eq!(
        found,
        vec![
            nested.join("index.yaml"),
            nested.join("sample").join("case.yaml")
        ]
    );
}

/// Run every discovered case. Unsupported inputs and invalid assertions fail, never skip.
pub fn run_suite(repository: &Path) -> Result<RunReport> {
    run_matching(repository, "")
}

/// Run a development subset by stable ID prefix; the register check still covers all cases.
pub fn run_matching(repository: &Path, prefix: &str) -> Result<RunReport> {
    let threads = vector_threads(std::env::var("CONDUIT_VECTOR_THREADS"))?;
    run_matching_with_threads(repository, prefix, threads)
}

fn vector_threads(value: std::result::Result<String, std::env::VarError>) -> Result<usize> {
    match value {
        Ok(value) if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) => value
            .parse::<usize>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or("CONDUIT_VECTOR_THREADS must be a positive integer".into()),
        Ok(_) | Err(std::env::VarError::NotUnicode(_)) => {
            Err("CONDUIT_VECTOR_THREADS must be a positive integer".into())
        }
        Err(std::env::VarError::NotPresent) => std::thread::available_parallelism()
            .map(usize::from)
            .map_err(|e| sanitize("/workers", Fault::Io(e.kind())).to_string()),
    }
}

struct PreparedCases {
    spec: Specification,
    context: Context,
    known_promises: BTreeSet<String>,
    register: owed::Register,
    expected: BTreeMap<String, expected::Listed>,
    prepared: Vec<(PathBuf, Case)>,
}

fn prepare_cases(repository: &Path) -> Result<PreparedCases> {
    prepare(repository, None)
}

// Only generated tests may skip other bodies. Inventory always checks every body.
fn prepare(repository: &Path, exact: Option<&str>) -> Result<PreparedCases> {
    let directory = repository.join("conformance");
    let mut found = vec![];
    paths(&directory, &directory.join("expected-failures"), &mut found)
        .map_err(|e| format!("conformance/: {e}; pass the repository root"))?;
    found.sort();
    let mut metadata = pieces::Files::new();
    for name in ["manifest.yaml", "case.schema.json"] {
        metadata.insert(
            name.into(),
            std::fs::read(directory.join(name))
                .map_err(|e| sanitize(&format!("/{name}"), Fault::Io(e.kind())).to_string())?,
        );
    }
    let mut cases = vec![];
    for path in found {
        if path.file_name().is_some_and(|s| s == "index.yaml") {
            let relative = path.strip_prefix(&directory).map_err(|e| e.to_string())?;
            metadata.insert(
                relative.to_string_lossy().into_owned(),
                std::fs::read(&path)
                    .map_err(|e| sanitize("/index", Fault::Io(e.kind())).to_string())?,
            );
        } else {
            cases.push(path);
        }
    }
    metadata.extend(pieces::read_schema_pieces(&directory)?);
    if cases.is_empty() {
        return Err("no conformance cases found".into());
    }
    let manifest = read_value(&directory.join("manifest.yaml"))?;
    if manifest.get("cases").is_some() {
        return Err(pieces::repair(
            "manifest.yaml",
            "",
            "still has cases; an entry belongs in the index.yaml of the directory holding its case directory",
        ));
    }
    let indexed = pieces::entries(&metadata)?;
    let inventory: Vec<_> = indexed.iter().map(|(_, entry)| entry.clone()).collect();
    let spec = Specification::read(&repository.join("spec"))
        .map_err(|_| sanitize("/spec", Fault::Document).to_string())?;
    let schema = pieces::assemble(&metadata)?;
    let controls = scenes::Controls::new(schema, &spec)?;
    let profile = read_value(&repository.join("conformance/profiles/first-build.yaml"))?;
    if profile["DL10"]["nesting"] != conduit_loader::MAX_DEPTH {
        return Err("profile/loader depth mismatch".into());
    }
    let (context, known_promises) = case_context(repository, &spec, &profile)?;
    let ids: BTreeSet<_> = inventory
        .iter()
        .map(|entry| entry["id"].as_str().unwrap().to_owned())
        .collect();
    let selected = exact
        .map(|id| {
            let entry = inventory
                .iter()
                .find(|entry| entry["id"] == id)
                .ok_or_else(|| format!("unknown case {id}; rebuild the generated tests"))?;
            Ok::<_, String>(directory.join(entry["case"].as_str().unwrap()))
        })
        .transpose()?;
    let mut seen = BTreeSet::new();
    let mut prepared = vec![];
    for path in cases {
        if selected.as_ref().is_some_and(|file| file != &path) {
            continue;
        }
        let case = controls
            .read(&directory, &path, &spec, &context)
            .map_err(|d| d.to_string())?;
        let relative = path
            .strip_prefix(&directory)
            .map_err(|e| e.to_string())?
            .to_string_lossy();
        let location = || SourceStep {
            file: Some(format!("{} {relative}", case.id)),
            number: 0,
        };
        if !seen.insert(case.id.clone()) {
            return Err(problem(
                "unique-case-id",
                "/id",
                "duplicate case ID; give each case a unique ID",
            )
            .at(location())
            .to_string());
        }
        let (piece, entry) = indexed
            .iter()
            .find(|(_, entry)| entry["id"] == case.id)
            .ok_or_else(|| {
                pieces::repair(
                    &relative,
                    &format!("{}: ", case.id),
                    &format!(
                        "case missing from coverage index; add its entry to {}",
                        pieces::index_for(&relative).unwrap_or_default()
                    ),
                )
            })?;
        if entry["case"] != relative.as_ref() || entry["promises"] != json!(case.promises) {
            return Err(pieces::repair(
                piece,
                &format!("{}: ", case.id),
                "coverage index differs from case; correct its case path and promises",
            ));
        }
        for (index, promise) in case.promises.iter().enumerate() {
            if !known_promises.contains(promise) {
                return Err(problem(
                    "known-promise",
                    &format!("/promises/{index}"),
                    "unknown promise; cite a promise defined in the specification",
                )
                .at(location())
                .to_string());
            }
        }
        prepared.push((path, case));
    }
    for (piece, entry) in &indexed {
        let id = entry["id"].as_str().expect("validated index ID");
        if exact.is_none_or(|want| want == id) && !seen.contains(id) {
            return Err(pieces::repair(
                piece,
                &format!("{id}: "),
                "entry lists a missing case; restore the case or remove its entry",
            ));
        }
    }
    let expected = expected::read(&directory, &ids)?;
    let register = owed::read(&directory, &manifest, &inventory, &known_promises)?;
    prepared.sort_by(|a, b| a.1.id.cmp(&b.1.id));
    Ok(PreparedCases {
        spec,
        context,
        known_promises,
        register,
        expected,
        prepared,
    })
}

/// Validate the entire tree even when an individual execution fails.
pub fn inventory(repository: &Path) -> Result<BTreeMap<String, String>> {
    let suite = prepare_cases(repository)?;
    let root = repository.join("conformance");
    Ok(suite
        .prepared
        .into_iter()
        .map(|(p, c)| {
            (
                c.id,
                p.strip_prefix(&root)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
            )
        })
        .collect())
}

/// One generated test runs on its calling thread, regardless of vector pool size.
pub fn run_exact(repository: &Path, id: &str) -> Result<RunReport> {
    let suite = prepare(repository, Some(id))?;
    let (path, case) = suite.prepared.first().ok_or("missing indexed case")?;
    if case.id != id {
        return Err(format!(
            "index for {id} names {}, correct its path",
            case.id
        ));
    }
    suite.verdicts(vec![(case, suite.execute(path, case))])
}

impl PreparedCases {
    fn execute(&self, path: &Path, case: &Case) -> Execution<Vec<Value>> {
        run_case_steps(path, case, &self.spec, &self.context, &self.known_promises)
            .map(|run| run.storage)
    }
}

/// Run a subset with an explicit worker count, without changing the process environment.
pub fn run_matching_with_threads(
    repository: &Path,
    prefix: &str,
    threads: usize,
) -> Result<RunReport> {
    if threads == 0 {
        return Err("vector thread count must be positive".into());
    }
    let suite = prepare_cases(repository)?;
    let matching: Vec<_> = suite
        .prepared
        .iter()
        .filter(|(_, case)| case.id.starts_with(prefix))
        .collect();
    let cursor = std::sync::atomic::AtomicUsize::new(0);
    let batches = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads.min(matching.len()))
            .map(|_| {
                let matching = &matching;
                let cursor = &cursor;
                let suite = &suite;
                scope.spawn(move || {
                    let mut completed = vec![];
                    loop {
                        let index = cursor.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some((path, case)) = matching.get(index) else {
                            break;
                        };
                        completed.push((index, suite.execute(path, case)));
                    }
                    completed
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join())
            .collect::<Vec<_>>()
    });
    let mut completed = vec![];
    for batch in batches {
        completed.extend(batch.map_err(|_| "conformance case worker panicked")?);
    }
    completed.sort_by_key(|(index, _)| *index);
    suite.verdicts(
        completed
            .into_iter()
            .map(|(i, result)| (&matching[i].1, result))
            .collect(),
    )
}

impl PreparedCases {
    fn verdicts(&self, completed: Vec<(&Case, Execution<Vec<Value>>)>) -> Result<RunReport> {
        let mut reports = vec![];
        let mut expected_failures = vec![];
        let mut failures = vec![];
        for (case, result) in completed {
            match (result, self.expected.get(&case.id)) {
                (Ok(storage), None) => reports.push(CaseReport {
                    id: case.id.clone(),
                    promises: case.promises.clone(),
                    steps: case.steps.len(),
                    storage,
                }),
                (Err(Failure::Product(error)), Some(listed)) => expected_failures.push(ExpectedFailure {
                    id: case.id.clone(),
                    promises: case.promises.clone(),
                    reason: listed.reason.clone(),
                    error: error.to_string(),
                }),
                (Ok(_), Some(listed)) => failures.push(format!(
                    "{} [{}]: passes, but {} lists it as an expected failure ({}); remove its entry",
                    case.id,
                    case.promises.join(", "),
                    listed.path,
                    listed.reason
                )),
                (Err(error), _) => failures.push(format!(
                    "{} [{}]: {}",
                    case.id,
                    case.promises.join(", "), error.message()
                )),
            }
        }
        if !failures.is_empty() {
            let expected_count = if expected_failures.is_empty() {
                String::new()
            } else {
                format!("; {} expected failures", expected_failures.len())
            };
            let failed = failures.len();
            failures.extend(expected_failures.iter().map(ToString::to_string));
            return Err(format!(
                "{} cases passed{expected_count}; {failed} failed\n{}",
                reports.len(),
                failures.join("\n")
            ));
        }
        if reports.is_empty() && expected_failures.is_empty() {
            return Err("no cases matched the requested prefix".into());
        }
        Ok(RunReport {
            passed: reports,
            expected_failures,
        })
    }
}

/// Fail closed on controls, fixtures and prerequisites. Only a measured product
/// result in the case body may satisfy an expected-failure entry.
#[derive(Debug)]
enum Failure {
    Product(Diagnostic),
    Harness(Diagnostic),
}
type Execution<T> = std::result::Result<T, Failure>;
impl From<Diagnostic> for Failure {
    fn from(problem: Diagnostic) -> Self {
        Self::Harness(problem)
    }
}
impl From<&'static str> for Failure {
    fn from(message: &'static str) -> Self {
        Self::Harness(message.into())
    }
}
impl Failure {
    fn message(self) -> String {
        match self {
            Self::Product(d) | Self::Harness(d) => d.to_string(),
        }
    }
}

/// Load the core contracts used by both portable cases and the boundary tests.
#[doc(hidden)]
pub fn core_environment(
    repository: &Path,
    spec: &Specification,
) -> Result<conduit_controller::schemas::Environment> {
    schemas::environment(repository, &json!({"environment":{"scopes":{}}}), spec)
        .map_err(|d| d.to_string())
}

fn case_context(
    repository: &Path,
    spec: &Specification,
    profile: &Value,
) -> Result<(Context, BTreeSet<String>)> {
    let mut context = Context {
        builtin: Some(packages::builtin(spec).map_err(|d| d.to_string())?),
        core_package: spec.names().core_package.clone(),
        meta_prefix: read_file(&repository.join("spec/names.yaml"))
            .map_err(|_| sanitize("/spec/names", Fault::Document).to_string())?[0]
            .root
            .to_json()["metaPrefix"]
            .as_str()
            .unwrap()
            .into(),
        templates: BTreeMap::new(),
        core_environment: core_environment(repository, spec)?,
        own_launch_receiver: false,
        credential_enforcer: false,
        record_source: profile["DL8"]["source"]
            .as_str()
            .ok_or("profile needs DL8.source")?
            .into(),
    };
    for document in read_file(&repository.join("spec/core/templates.yaml"))
        .map_err(|_| sanitize("/spec/core/templates", Fault::Document).to_string())?
    {
        let value = document.root.to_json();
        let name = value["metadata"]["name"]
            .as_str()
            .ok_or("built-in template has no name")?;
        context.templates.insert(name.into(), value);
    }
    Ok((context, defined_promises(repository)?))
}

fn defined_promises(repository: &Path) -> Result<BTreeSet<String>> {
    let mut known_promises = BTreeSet::new();
    for directory in ["promises", "conventions", "interface"] {
        for entry in std::fs::read_dir(repository.join("spec").join(directory))
            .map_err(|e| sanitize("/spec", Fault::Io(e.kind())).to_string())?
        {
            let path = entry
                .map_err(|e| sanitize("/spec", Fault::Io(e.kind())).to_string())?
                .path();
            if path.extension().is_none_or(|e| e != "yaml") {
                continue;
            }
            for document in
                read_file(&path).map_err(|_| sanitize("/spec", Fault::Document).to_string())?
            {
                if let Some(items) = document.root.to_json().as_array() {
                    for item in items {
                        if let Some(id) = item["id"].as_str()
                            && !known_promises.insert(id.to_string())
                        {
                            return Err(format!(
                                "{}: duplicate definition {id}; keep one promise",
                                path.display()
                            ));
                        }
                    }
                }
            }
        }
    }
    if known_promises.is_empty() {
        return Err(
            "spec/: no promises found. Check the area folders (CONTRIBUTING rule 1)".into(),
        );
    }
    Ok(known_promises)
}

fn expand(
    value: &Value,
    symbols: &BTreeMap<String, Value>,
    spec: &Specification,
) -> Checked<Value> {
    Ok(match value {
        Value::String(s) if s.starts_with('$') => {
            symbols.get(&s[1..]).cloned().ok_or_else(|| {
                problem(
                    "capture",
                    "",
                    "unresolved symbol; capture the symbol in an earlier step",
                )
            })?
        }
        Value::String(s) if s == "@apiVersion" => json!(spec.names().api_version),
        Value::String(s) if s.starts_with("@core#") => {
            json!(format!("{}#{}", spec.names().core_package, &s[6..]))
        }
        Value::Array(a) => Value::Array(
            a.iter()
                .map(|v| expand(v, symbols, spec))
                .collect::<Checked<_>>()?,
        ),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, v)| {
                    let key = if let Some(local) = k.strip_prefix("@core#") {
                        format!("{}#{local}", spec.names().core_package)
                    } else {
                        k.clone()
                    };
                    Ok((key, expand(v, symbols, spec)?))
                })
                .collect::<Checked<_>>()?,
        ),
        v => v.clone(),
    })
}

/// Follow JSON Schema's evaluation pointer, resolving each by-reference applicator rather
/// than treating its traversal as a pointer into one physical schema file.
fn keyword_value(spec: &Specification, root: &str, location: &str) -> Checked<Value> {
    let mut document = spec
        .contract(root)
        .ok_or("unknown root Schema contract")?
        .clone();
    let mut current = json!({"$ref":"#"});
    for token in location
        .strip_prefix('/')
        .ok_or("keywordLocation is not a pointer")?
        .split('/')
    {
        if token == "$ref" {
            let reference = current["$ref"]
                .as_str()
                .ok_or("keywordLocation traverses a missing $ref")?;
            current = if let Some(pointer) = reference.strip_prefix('#') {
                document
                    .pointer(pointer)
                    .ok_or("unresolved schema pointer")?
                    .clone()
            } else {
                let name = reference
                    .strip_prefix(&format!("{}#", spec.names().core_package))
                    .ok_or("unsupported schema reference")?;
                document = spec
                    .contract(name)
                    .ok_or("unresolved Schema contract")?
                    .clone();
                document.clone()
            };
        } else {
            current = current
                .pointer(&format!("/{token}"))
                .ok_or("keywordLocation reaches no schema keyword")?
                .clone();
        }
    }
    Ok(current)
}

struct CaseRun {
    #[cfg(test)]
    state: State,
    storage: Vec<Value>,
    #[cfg(test)]
    trace: Vec<Value>,
}

fn run_case_steps(
    path: &Path,
    case: &Case,
    spec: &Specification,
    context: &Context,
    known: &BTreeSet<String>,
) -> Execution<CaseRun> {
    let mut index = 0;
    run_steps(
        path,
        case,
        spec,
        context,
        known,
        &mut index,
        steps::Founded::run,
    )
    .map_err(|failure| {
        let source = case.location(index);
        match failure {
            Failure::Product(d) if index >= case.setup_steps => {
                Failure::Product(d.field("/expect").at(source))
            }
            // No failure in a prerequisite can satisfy a listing.
            Failure::Product(d) | Failure::Harness(d) => {
                Failure::Harness(d.field("/input").at(source))
            }
        }
    })
}

fn run_steps(
    path: &Path,
    case: &Case,
    spec: &Specification,
    context: &Context,
    known: &BTreeSet<String>,
    current: &mut usize,
    run_step: impl Fn(&mut steps::Founded, &steps::Step<'_>, usize) -> Execution<(Value, State)>,
) -> Execution<CaseRun> {
    if case.profile.as_deref().is_some_and(|p| p != "first-build")
        || case.title.is_empty()
        || case.layers.is_empty()
    {
        return Err("unsupported profile or initial recipe".into());
    }
    let base = path.parent().ok_or("case has no directory")?;
    case.check_files()?;
    #[cfg(test)]
    let mut trace = vec![];
    let mut state = match &case.initial {
        Initial::Empty => State::default(),
    };
    let mut clients = steps::Founded::for_case(case);
    let mut storage = vec![];
    let mut symbols = BTreeMap::new();
    let mut registered = BTreeSet::new();
    let mut resolution = None;
    let checks = checks::Checks::new(spec)?;
    for (index, raw_step) in case.steps.iter().enumerate() {
        *current = index;
        let mut input =
            expand(&raw_step["input"], &symbols, spec).map_err(|d| d.field("/input"))?;
        if case.profile.is_none() || input["kind"] == "founded-client" {
            scenes::supply(&mut input, index)?;
        }
        if let Some(evidence) = input.get("evidence") {
            checks.evidence(evidence)?;
        }
        let kind = input["kind"].as_str().ok_or("input has no kind")?;
        let step = steps::Step {
            base,
            case,
            input: &input,
            kind,
            state: &state,
            context,
            spec,
            resolution: resolution.as_ref(),
        };
        let (mut actual, next) = run_step(&mut clients, &step, index)?;
        checks
            .run(&input, &actual, &state, &next, context, known)
            .map_err(|d| d.field("/reply"))?;
        let mut expected =
            expand(&raw_step["expect"], &symbols, spec).map_err(|d| d.field("/expect"))?;
        if case.profile.is_some() {
            expect::prepare(&mut actual, &next)?;
        }
        let absence = expect::absence_mismatch(&mut expected, &actual)?;
        portable::after_step(&expected, &actual, context).map_err(Failure::Product)?;
        if raw_step["input"]["kind"] == "translate" && actual["accepted"] == true {
            expect::framed(&expected, &actual, base, case)?;
        }
        expect::check(raw_step, expected, absence, &step, known, &next, &actual)
            .map_err(Failure::Product)?;
        expect::registrations(&actual["records"], &mut registered).map_err(Failure::Product)?;
        if let Some(captures) = raw_step["capture"].as_object() {
            for (name, pointer) in captures {
                if symbols.contains_key(name) {
                    return Err(
                        problem("capture", "/capture", "symbol rebound; use a fresh name").into(),
                    );
                }
                let value =
                    actual
                        .pointer(pointer.as_str().ok_or_else(|| {
                            problem("capture", "/capture", "invalid capture pointer")
                        })?)
                        .ok_or_else(|| {
                            problem(
                                "capture",
                                &format!("/capture/{}", token(name)),
                                "capture pointer missing; choose a returned field",
                            )
                        })?;
                symbols.insert(name.clone(), value.clone());
            }
        }
        if kind == "resolve-project" {
            resolution = actual["reply"].get("environment").cloned();
        }
        if actual.get("decisions").is_some() {
            storage.push(storage::sample(index + 1, kind, &state, &next)?);
        }
        #[cfg(test)]
        trace.push(json!([
            actual["reply"],
            actual["records"],
            actual["external_intents"]
        ]));
        state = next;
    }
    Ok(CaseRun {
        #[cfg(test)]
        state,
        storage,
        #[cfg(test)]
        trace,
    })
}

#[cfg(test)]
mod coverage_tests {
    use super::*;

    #[test]
    fn runner_and_schema_promise_ids_match_index() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let index: Value =
            serde_json::from_slice(&std::fs::read(root.join("spec/index.json")).unwrap()).unwrap();
        let mut expected = BTreeSet::new();
        for item in index["promises"].as_array().unwrap() {
            let id = item["id"].as_str().unwrap();
            assert!(expected.insert(id.to_owned()), "duplicate index entry {id}");
        }
        assert!(!expected.is_empty(), "spec/index.json contains no promises");
        for (reader, ids) in [
            ("runner", defined_promises(&root).unwrap()),
            ("schema", schemas::scanned_promises(&root.join("spec"))),
        ] {
            let differences: Vec<_> = ids.symmetric_difference(&expected).collect();
            assert!(
                differences.is_empty(),
                "{reader} and spec/index.json disagree on {differences:?}"
            );
        }
    }

    #[test]
    fn thread_count_requires_positive_ascii_integers() {
        for value in [
            "",
            "0",
            "-1",
            "+1",
            " 1",
            "1 ",
            "1.0",
            "no",
            "999999999999999999999999",
        ] {
            assert!(
                vector_threads(Ok(value.into()))
                    .unwrap_err()
                    .contains("CONDUIT_VECTOR_THREADS")
            );
        }
        assert_eq!(vector_threads(Ok("1".into())).unwrap(), 1);
        assert_eq!(vector_threads(Ok("4".into())).unwrap(), 4);
        assert_eq!(
            vector_threads(Err(std::env::VarError::NotPresent)).unwrap(),
            usize::from(std::thread::available_parallelism().unwrap())
        );
        assert!(
            vector_threads(Err(std::env::VarError::NotUnicode(
                std::ffi::OsString::from("invalid")
            )))
            .unwrap_err()
            .contains("CONDUIT_VECTOR_THREADS")
        );
    }
}

#[cfg(test)]
mod explanation_regressions {
    use super::*;
    use conduit_controller::{
        Evidence, Input, State,
        access::{AccessRequest, Identity},
    };

    #[test]
    fn type_default_registration_checks_the_retained_object_sequence() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let spec = Specification::read(&root.join("spec")).unwrap();
        let (state, context) = started();
        let fixture =
            read_value(&case_fixtures().join("language/registration/type-default/case.yaml"))
                .unwrap();
        let mut step = expand(&fixture["steps"][0], &BTreeMap::new(), &spec).unwrap();
        super::scenes::first_start_ids(&mut step["expect"]["state"]["objects"]);
        // The retained case supplies evidence and expectations. Recreate the framed
        // project locally, with a Type default and a placed Agent in its new Fleet.
        let api = &spec.names().api_version;
        let project = conduit_controller::packages::Project {
            manifest: Some(json!({"apiVersion":api,"address":"example.org/test/type-default"})),
            documents: vec![
                json!({"apiVersion":api,"kind":"Type","metadata":{"name":"test.v1"},
                    "spec":{"family":"Agent","machine":{"kinds":["computer"]},"offers":[],"requires":[],
                    "schema":{"type":"object","properties":{"value":{"type":"string","default":"type"}}}}}),
                json!({"apiVersion":api,"kind":"Agent","metadata":{"name":"worker"},"spec":{"type":"#test.v1"}}),
                json!({"apiVersion":api,"kind":"Agent","metadata":{"name":"a"},"from":"#worker","owner":"s1","machine":"local"}),
                json!({"apiVersion":api,"kind":"Fleet","metadata":{"name":"s1"},"from":format!("{}#fleet", context.core_package)}),
            ],
            directory: None,
        };
        let input = Input::RegisterProject {
            snapshots: vec![],
            builtin: packages::builtin(&spec).unwrap(),
            project,
            evidence: serde_json::from_value(step["input"]["evidence"].clone()).unwrap(),
            request: serde_json::from_value(step["input"]["request"].clone()).unwrap(),
        };
        let result = conduit_controller::step(&state, input, &context).unwrap();
        assert_eq!(result.reply["accepted"], true, "{}", result.reply);
        expect::projection(
            &json!(result.state.objects),
            &step["expect"]["state"]["objects"],
            "/state/objects",
        )
        .unwrap();
    }

    #[test]
    fn equivalent_fails_on_a_differing_framed_project() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let spec = Specification::read(&root.join("spec")).unwrap();
        let (state, context) = started();
        let established =
            read_value(&case_fixtures().join("language/registration/type-default/case.yaml"))
                .unwrap();
        let mut input = established["steps"][0]["input"].clone();
        input["request"]["operation"] = json!(format!("{}#register.v1", context.core_package));
        input["equivalent"] = json!("other");
        let temporary = std::env::temp_dir().join(format!(
            "conduit-equivalent-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&temporary).unwrap();
        let case: Case = serde_json::from_value(json!({
            "id":"equivalent-test","layers":["language"],"promises":["SCT-015"],
            "title":"Differing operation","profile":"first-build","initial":{"recipe":"empty"},
            "files":{"fixture":"fixture.json","other":"other.json","left":"left.json","right":"right.json"},
            "steps":[]
        })).unwrap();
        for (fixture, doc, operation) in [
            ("fixture.json", "left", "open.v1"),
            ("other.json", "right", "close.v1"),
        ] {
            let recipe = json!({"snapshots":[],"project":{"files":{"template.json":doc}}});
            std::fs::write(temporary.join(fixture), recipe.to_string()).unwrap();
            let frame = json!({
                "apiVersion":spec.names().api_version,"kind":"Conduit","metadata":{"name":"review"},
                "spec":{"protocol":"mcp",
                    "operations":[format!("{}#{operation}", context.core_package)]}
            });
            std::fs::write(temporary.join(format!("{doc}.json")), frame.to_string()).unwrap();
        }
        let outcome = steps::run(&steps::Step {
            base: &temporary,
            case: &case,
            input: &input,
            kind: "register-project",
            state: &state,
            context: &context,
            spec: &spec,
            resolution: None,
        });
        std::fs::remove_dir_all(temporary).unwrap();
        let Err(error) = outcome else {
            panic!("registration accepted a differing framed project")
        };
        let error = error.message();
        assert!(error.contains("operations"), "{error}");
    }

    mod schema_graph {
        include!("schema_graph_tests.rs");
    }

    fn started() -> (State, Context) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let spec = Specification::read(&root.join("spec")).unwrap();
        let mut context = Context {
            builtin: Some(packages::builtin(&spec).unwrap()),
            core_package: spec.names().core_package.clone(),
            meta_prefix: read_value(&root.join("spec/names.yaml")).unwrap()["metaPrefix"]
                .as_str()
                .unwrap()
                .into(),
            templates: BTreeMap::new(),
            core_environment: core_environment(&root, &spec).unwrap(),
            own_launch_receiver: false,
            credential_enforcer: false,
            record_source: "urn:conduit:test".into(),
        };
        for doc in read_file(&root.join("spec/core/templates.yaml")).unwrap() {
            let doc = doc.root.to_json();
            context
                .templates
                .insert(doc["metadata"]["name"].as_str().unwrap().into(), doc);
        }
        let case = read_value(&case_fixtures().join("conventions/list/from-first-start/case.yaml"))
            .unwrap();
        let input = serde_json::from_value(case["steps"][0]["input"].clone()).unwrap();
        let state = conduit_controller::step(&State::default(), input, &context)
            .unwrap()
            .state;
        (state, context)
    }

    fn call(
        state: &State,
        context: &Context,
        tool: &str,
        arguments: Value,
        archive: Option<conduit_controller::archives::ArchiveInput>,
    ) -> conduit_controller::Transition {
        call_with_key(state, context, tool, arguments, archive, None)
    }

    fn call_with_key(
        state: &State,
        context: &Context,
        tool: &str,
        arguments: Value,
        archive: Option<conduit_controller::archives::ArchiveInput>,
        key: Option<&str>,
    ) -> conduit_controller::Transition {
        let root = state
            .objects
            .iter()
            .find(|o| o["from"] == format!("{}#root", context.core_package))
            .unwrap();
        conduit_controller::step(
            state,
            Input::Invoke {
                evidence: Evidence {
                    state_bytes: None,
                    time: "2026-11-09T13:00:00Z".into(),
                    ids: (1000 + state.allocated_ids.len()..1100 + state.allocated_ids.len())
                        .map(|n| format!("00000000-0000-4000-8046-a0000000{n:04}"))
                        .collect(),
                    revisions: (0..100)
                        .map(|n| format!("review-{}-{n}", state.allocated_ids.len()))
                        .collect(),
                    suffixes: (0..100).map(|n| format!("a{n:04}")).collect(),
                },
                request: AccessRequest {
                    identity: Identity::Object {
                        id: root["id"].as_str().unwrap().into(),
                        client: None,
                    },
                    tool: tool.into(),
                    arguments,
                    serving: None,
                    readable: true,
                    authority_readable: true,
                    client_capabilities: None,
                    sign_in_login: None,
                    sign_in_return: None,
                },
                key: key.map(str::to_owned),
                archive,
            },
            context,
        )
        .unwrap()
    }

    #[test]
    fn root_declaring_first_start_machine_lost_by_bare_name_reports_exists() {
        let (state, context) = started();
        let result = call(
            &state,
            &context,
            "management.declare-lost.v1",
            json!({"machine":"local"}),
            None,
        );
        let diagnostic = &result.reply["structuredContent"]["diagnostics"][0];
        assert_eq!(diagnostic["ruleId"], "LIF-034");
        let refusal = &diagnostic["properties"]["refusal"];
        assert_eq!(refusal["tier"], 2);
        assert_eq!(refusal["exists"], true);
        assert_eq!(refusal["named"]["objects"], json!(["local"]));
    }

    const SHARED_ID: &str = "placeholder-shared";
    const CLIENT_PACKAGE: &str = "example.org/package";
    const CLIENT_PROJECT: &str = "example.org/project";
    const OTHER_CLIENT_ADDRESS: &str = "example.org/other";

    fn client_type(context: &Context, name: &str, client_id: &str) -> Value {
        let api = &context.builtin.as_ref().unwrap().documents[0]["apiVersion"];
        let hooks = [
            "sign-in-hook.v1",
            "model-account-hook.v1",
            "sign-out-hook.v1",
        ]
        .map(|hook| format!("{}#{hook}", context.core_package));
        json!({"apiVersion":api,"kind":"Type","metadata":{"name":name},"spec":{
            "family":"Resource","machine":"none","requires":hooks,
            "schema":{"type":"object","properties":{"account":{"type":["string","null"]}},
                      "required":["account"]},
            "signIn":{"modelAccount":"/account","logins":[{"name":"device","return":"device",
                "authorization":"https://example.org/device","clientId":client_id}]}
        }})
    }

    fn client_project(context: &Context, address: &str, name: &str, client_id: &str) -> Value {
        let mut ty = client_type(context, "signed.v1", client_id);
        ty["spec"]["machine"] = json!({
            "kinds":["computer"],
            "platforms":["darwin/arm64","linux/amd64","linux/arm64"]
        });
        let api = &ty["apiVersion"];
        let hooks = ty["spec"]["requires"].as_array().unwrap();
        let implementation: serde_json::Map<_, _> = hooks
            .iter()
            .map(|hook| (hook.as_str().unwrap().into(), json!("#hooks")))
            .collect();
        json!({"manifest":{"apiVersion":api,"address":address,
            "implementations":{"hooks":{"implements":hooks,"command":["test-hooks"]}}},
            "documents":[ty,{"apiVersion":api,"kind":"Resource","metadata":{"name":name},
                "spec":{"type":"#signed.v1","config":{"account":null},"implementation":implementation}}]})
    }

    fn client_archive(
        context: &Context,
        address: &str,
        version: &str,
        types: &[&str],
    ) -> conduit_controller::archives::ArchiveInput {
        let documents = types
            .iter()
            .map(|name| client_type(context, name, SHARED_ID))
            .collect();
        client_archive_with_types(context, address, version, documents)
    }

    fn client_archive_with_types(
        context: &Context,
        address: &str,
        version: &str,
        documents: Vec<Value>,
    ) -> conduit_controller::archives::ArchiveInput {
        let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        let mut archive = tar::Builder::new(encoder);
        let api = &context.builtin.as_ref().unwrap().documents[0]["apiVersion"];
        for (name, value) in [
            (
                "conduit.json",
                json!({"apiVersion":api,"address":address,"version":version}),
            ),
            ("types.json", json!(documents)),
        ] {
            let bytes = serde_json::to_vec(&value).unwrap();
            let mut header = tar::Header::new_ustar();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o644);
            archive
                .append_data(&mut header, name, bytes.as_slice())
                .unwrap();
        }
        let bytes = archive.into_inner().unwrap().finish().unwrap();
        conduit_controller::archives::ArchiveInput {
            name: "client-types.tar.gz".into(),
            address: address.into(),
            version: version.into(),
            digest: conduit_controller::packages::bytes_digest(&bytes),
            directory: None,
            completion: conduit_controller::archives::FetchCompletion::Complete { bytes },
        }
    }

    fn client_install_args(archive: &conduit_controller::archives::ArchiveInput) -> Value {
        json!({"address":archive.address,"version":archive.version,"digest":archive.digest,
            "fetch":"file:///fixture/client-types.tar.gz"})
    }

    fn install_client_archive(
        state: &State,
        context: &Context,
        archive: conduit_controller::archives::ArchiveInput,
        confirmed: Option<&[&str]>,
    ) -> conduit_controller::Transition {
        let mut args = client_install_args(&archive);
        if let Some(confirmed) = confirmed {
            args["confirmClientIds"] = json!(confirmed);
        }
        call(state, context, "management.install.v1", args, Some(archive))
    }

    fn client_id_rejection(
        result: &conduit_controller::Transition,
        state: &State,
        context: &Context,
        reason: &str,
    ) {
        assert_eq!(
            result.reply["_meta"][format!("{}reason", context.meta_prefix)],
            reason
        );
        assert_eq!(
            result.reply["structuredContent"]["diagnostics"][0]["ruleId"],
            "LGN-012"
        );
        assert!(result.state.objects == state.objects);
        assert!(result.state.installed_packages == state.installed_packages);
        assert_eq!(result.state.invocations, state.invocations);
    }

    fn client_id_succeeded(result: &conduit_controller::Transition, context: &Context) {
        assert_eq!(
            result.reply["_meta"][format!("{}outcome", context.meta_prefix)],
            "succeeded"
        );
    }

    #[test]
    fn install_reports_a_client_id_shared_across_addresses() {
        let (state, context) = started();
        let installed = install_client_archive(
            &state,
            &context,
            client_archive(&context, CLIENT_PACKAGE, "0.1.0", &["signed.v1"]),
            None,
        );
        client_id_succeeded(&installed, &context);
        let output = &installed.reply["structuredContent"];
        assert_eq!(
            output["logins"],
            json!([{"type":format!("{CLIENT_PACKAGE}#signed.v1"),
            "logins":client_type(&context,"signed.v1",SHARED_ID)["spec"]["signIn"]["logins"]}])
        );
        assert_eq!(output["destructiveOperations"], json!([]));
        let registered = call(
            &state,
            &context,
            "management.register.v1",
            client_project(&context, CLIENT_PROJECT, "signed-template", SHARED_ID),
            None,
        );
        client_id_succeeded(&registered, &context);
        for (held, address, place) in [
            (
                &installed.state,
                CLIENT_PACKAGE,
                format!("installed package {CLIENT_PACKAGE} 0.1.0"),
            ),
            (
                &registered.state,
                CLIENT_PROJECT,
                "a submitted project held by a template or object".into(),
            ),
        ] {
            let result = install_client_archive(
                held,
                &context,
                client_archive(&context, OTHER_CLIENT_ADDRESS, "0.1.0", &["signed.v1"]),
                None,
            );
            client_id_rejection(&result, held, &context, "conflict");
            assert_eq!(
                result.reply["structuredContent"]["diagnostics"],
                json!([{
                    "ruleId":"LGN-012","level":"error","message":{"text":format!(
                        "Client ID {SHARED_ID} is stated by Type {OTHER_CLIENT_ADDRESS}#signed.v1 in this package and by Type {address}#signed.v1 in {place}, at another address; root may confirm the sharing by sending install.v1 for this package with confirmClientIds listing {SHARED_ID}.")}
                }])
            );
        }
        let same_address = install_client_archive(
            &installed.state,
            &context,
            client_archive(
                &context,
                CLIENT_PACKAGE,
                "0.2.0",
                &["signed.v1", "sibling.v1"],
            ),
            None,
        );
        client_id_succeeded(&same_address, &context);
        assert_eq!(same_address.state.installed_packages.len(), 2);
        assert!(
            same_address
                .records
                .iter()
                .all(|r| r["data"].get("inputs").is_none())
        );
    }

    #[test]
    fn duplicate_fleet_conflicts_without_colliding_with_its_own_default() {
        let (state, context) = started();
        let api = &context.builtin.as_ref().unwrap().documents[0]["apiVersion"];
        let project = json!({"manifest":{"apiVersion":api,"address":"example.org/fleets"},
            "documents":[{"apiVersion":api,"kind":"Fleet","metadata":{"name":"maintainers"},
                "from":format!("{}#fleet", context.core_package)}]});
        let held = call(
            &state,
            &context,
            "management.register.v1",
            project.clone(),
            None,
        );
        client_id_succeeded(&held, &context);

        let duplicate = call(
            &held.state,
            &context,
            "management.register.v1",
            project,
            None,
        );
        let rules: Vec<_> = duplicate.reply["structuredContent"]["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .map(|diagnostic| diagnostic["ruleId"].as_str().unwrap())
            .collect();
        assert_eq!(
            duplicate.reply["_meta"][format!("{}reason", context.meta_prefix)],
            "conflict",
            "diagnostic rules: {rules:?}"
        );
        assert_eq!(rules, ["OBJ-002"]);
        assert_eq!(duplicate.state.objects, held.state.objects);
        assert_eq!(duplicate.state.invocations, held.state.invocations);
        assert!(duplicate.external_intents.is_empty());
    }

    #[test]
    fn client_id_conflicts_include_pool_fleet_name_clashes() {
        let (state, context) = started();
        let mut held = client_project(&context, CLIENT_PROJECT, "held-template", SHARED_ID);
        let api = held["manifest"]["apiVersion"].clone();
        held["documents"].as_array_mut().unwrap().extend([
            json!({"apiVersion":api,"kind":"Pool","metadata":{"name":"pool-template"},
                "spec":{"type":format!("{}#pool.v1", context.core_package)}}),
            json!({"apiVersion":api,"kind":"Pool","metadata":{"name":"clashing"},
                "from":"pool-template"}),
        ]);
        let held = call(&state, &context, "management.register.v1", held, None);
        client_id_succeeded(&held, &context);

        let mut proposed =
            client_project(&context, OTHER_CLIENT_ADDRESS, "new-template", SHARED_ID);
        proposed["documents"].as_array_mut().unwrap().push(
            json!({"apiVersion":api,"kind":"Fleet","metadata":{"name":"clashing"},
                "from":format!("{}#fleet", context.core_package)}),
        );
        let result = call(
            &held.state,
            &context,
            "management.register.v1",
            proposed.clone(),
            None,
        );
        assert_eq!(
            result.reply["_meta"][format!("{}reason", context.meta_prefix)],
            "conflict"
        );
        let rules: Vec<_> = result.reply["structuredContent"]["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .map(|diagnostic| diagnostic["ruleId"].as_str().unwrap())
            .collect();
        assert_eq!(rules, ["OBJ-025", "LGN-012"]);
        assert_eq!(result.state.objects, held.state.objects);
        assert_eq!(result.state.invocations, held.state.invocations);

        proposed["documents"][1]["spec"]["type"] = json!("#missing.v1");
        let invalid = call(
            &held.state,
            &context,
            "management.register.v1",
            proposed,
            None,
        );
        assert_eq!(
            invalid.reply["_meta"][format!("{}reason", context.meta_prefix)],
            "invalid"
        );
        assert!(
            invalid.reply["structuredContent"]["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .all(|diagnostic| diagnostic["ruleId"] != "LGN-012")
        );
    }

    #[test]
    fn client_id_diagnostics_keep_distinct_held_submissions() {
        let (mut state, context) = started();
        for (name, description) in [
            ("first", "First release"),
            ("second", "Second release"),
            ("first-copy", "First release"),
        ] {
            let mut project = client_project(&context, CLIENT_PROJECT, name, SHARED_ID);
            project["documents"][0]["metadata"]["description"] = json!(description);
            let held = call(&state, &context, "management.register.v1", project, None);
            client_id_succeeded(&held, &context);
            state = held.state;
        }
        for result in [
            install_client_archive(
                &state,
                &context,
                client_archive(&context, OTHER_CLIENT_ADDRESS, "0.1.0", &["signed.v1"]),
                None,
            ),
            call(
                &state,
                &context,
                "management.register.v1",
                client_project(&context, OTHER_CLIENT_ADDRESS, "new-template", SHARED_ID),
                None,
            ),
        ] {
            client_id_rejection(&result, &state, &context, "conflict");
            let diagnostics = result.reply["structuredContent"]["diagnostics"]
                .as_array()
                .unwrap();
            assert_eq!(
                diagnostics.len(),
                2,
                "one report per held submission digest"
            );
            assert_eq!(diagnostics[0], diagnostics[1]);
        }
    }

    #[test]
    fn partial_confirmation_on_installed_pin() {
        let (state, c) = started();
        let archive = |address| {
            client_archive_with_types(
                &c,
                address,
                "0.1.0",
                vec![
                    client_type(&c, "a.v1", "id-a"),
                    client_type(&c, "b.v1", "id-b"),
                ],
            )
        };
        let first = install_client_archive(&state, &c, archive(CLIENT_PACKAGE), None);
        client_id_succeeded(&first, &c);
        let other = archive(OTHER_CLIENT_ADDRESS);
        let partial = install_client_archive(&first.state, &c, other.clone(), Some(&["id-a"]));
        client_id_rejection(&partial, &first.state, &c, "conflict");
        assert!(
            partial.reply["structuredContent"]["diagnostics"][0]["message"]["text"]
                .as_str()
                .unwrap()
                .contains("id-b")
        );

        // Both LGN-012 causes apply to the new package. Report all unused
        // confirmations, without disclosing the lower-priority sharing conflict.
        let both = install_client_archive(
            &first.state,
            &c,
            other.clone(),
            Some(&["extra-b", "id-a", "extra-a"]),
        );
        client_id_rejection(&both, &first.state, &c, "invalid");
        let messages = both.reply["structuredContent"]["diagnostics"]
            .as_array()
            .unwrap();
        assert_eq!(messages.len(), 2);
        for (item, id) in messages.iter().zip(["extra-a", "extra-b"]) {
            let text = item["message"]["text"].as_str().unwrap();
            assert!(text.contains(id) && !text.contains("id-b"));
        }

        let tool = "management.install.v1";
        let key = Some("shared");
        let mut args = client_install_args(&other);
        args["confirmClientIds"] = json!(["id-a", "id-b"]);
        let installed = call_with_key(
            &first.state,
            &c,
            tool,
            args.clone(),
            Some(other.clone()),
            key,
        );
        client_id_succeeded(&installed, &c);
        let state = &installed.state;
        let invocation = format!("{}invocation", c.meta_prefix);
        let replay = call_with_key(state, &c, tool, args.clone(), None, key);
        assert_eq!(replay.reply, installed.reply);
        assert_eq!(replay.state.invocations, state.invocations);

        // A new key (OPS-008) or no key (OPS-011) starts a fresh invocation.
        // PKG-027 leaves the pin alone.
        for ids in [
            None,
            Some(json!([])),
            Some(json!(["id-a", "id-b"])),
            Some(json!(["id-a"])),
        ] {
            let mut fresh = client_install_args(&other);
            if let Some(ids) = ids {
                fresh["confirmClientIds"] = ids;
            }
            for fresh_key in [None, Some("fresh")] {
                let result = call_with_key(state, &c, tool, fresh.clone(), None, fresh_key);
                client_id_succeeded(&result, &c);
                assert_ne!(
                    result.reply["_meta"][&invocation],
                    installed.reply["_meta"][&invocation]
                );
                assert_eq!(
                    result.reply["structuredContent"],
                    installed.reply["structuredContent"]
                );
                assert!(result.state.installed_packages == state.installed_packages);
                assert!(result.external_intents.is_empty());
            }
        }
        args["confirmClientIds"] = json!(["id-a", "unused"]);
        client_id_rejection(
            &call(state, &c, tool, args.clone(), None),
            state,
            &c,
            "invalid",
        );

        // A valid subset contributes no OPS-023 candidate. Cross the remaining
        // conflicts and unavailability, including a changed request under key.
        args["confirmClientIds"] = json!(["id-a"]);
        for keyed in [false, true] {
            for held in [false, true] {
                for different in [false, true] {
                    for restricted in [false, true] {
                        let mut state = state.clone();
                        let mut args = args.clone();
                        if held {
                            state.objects.push(json!({
                                "id":"holder","name":"holder","kind":"Resource","spec":{},
                                "held":{"contexts":{"project":{"address":OTHER_CLIENT_ADDRESS}}},
                                "packages":[{"address":OTHER_CLIENT_ADDRESS}]
                            }));
                        }
                        if different {
                            args["digest"] = json!(format!("sha256:{}", "0".repeat(64)));
                        }
                        if restricted {
                            super::source_tests::restrict_install(&mut state, &c);
                        }
                        let result =
                            call_with_key(&state, &c, tool, args, None, keyed.then_some("shared"));
                        let expected = match (keyed, held, different, restricted) {
                            (true, ..) => ("conflict", "OPS-010"),
                            (_, true, ..) => ("conflict", "PKG-029"),
                            (_, _, true, _) => ("conflict", "PKG-025"),
                            (_, _, _, true) => ("unavailable", "ACC-014"),
                            _ => {
                                client_id_succeeded(&result, &c);
                                continue;
                            }
                        };
                        assert_eq!(
                            result.reply["_meta"][format!("{}reason", c.meta_prefix)],
                            expected.0
                        );
                        assert_eq!(
                            result.reply["structuredContent"]["diagnostics"][0]["ruleId"],
                            expected.1
                        );
                        assert_eq!(result.state.invocations, state.invocations);
                    }
                }
            }
        }
    }

    #[test]
    fn install_confirm_client_ids_is_roots_alone() {
        let (mut state, context) = started();
        let root = state
            .objects
            .iter()
            .find(|o| o["name"] == "root")
            .unwrap()
            .clone();
        let mut guest = root.clone();
        guest["id"] = json!("guest");
        guest["name"] = json!("guest");
        guest["from"] = json!("guest-template");
        guest["first_start"] = json!(false);
        let mut path = state
            .objects
            .iter()
            .find(|o| o["consumer"] == root["id"] && o["local_name"] == "management")
            .unwrap()
            .clone();
        path["id"] = json!("guest-management");
        path["consumer"] = json!("guest");
        state.objects.extend([guest, path]);
        state
            .invocations
            .push(json!({"id":"parent","target":"guest","caller":root["id"],
            "sender":root["id"],"state":"in-progress","hook":true}));
        let archive = client_archive(&context, CLIENT_PACKAGE, "0.1.0", &["signed.v1"]);
        let mut malformed = archive.clone();
        let bytes = b"not an archive".to_vec();
        malformed.digest = conduit_controller::packages::bytes_digest(&bytes);
        malformed.completion = conduit_controller::archives::FetchCompletion::Complete { bytes };
        let mut args = client_install_args(&malformed);
        args["confirmClientIds"] = json!([]);
        for serving in [None, Some("parent".into())] {
            let result = conduit_controller::step(
                &state,
                Input::Invoke {
                    evidence: Evidence {
                        state_bytes: None,
                        time: "2026-11-09T13:00:00Z".into(),
                        ids: (0..20)
                            .map(|n| format!("00000000-0000-4000-8046-a0004242{n:04}"))
                            .collect(),
                        revisions: vec![],
                        suffixes: vec![],
                    },
                    request: AccessRequest {
                        identity: Identity::Object {
                            id: "guest".into(),
                            client: None,
                        },
                        tool: "management.install.v1".into(),
                        arguments: args.clone(),
                        serving,
                        readable: true,
                        authority_readable: true,
                        client_capabilities: None,
                        sign_in_login: None,
                        sign_in_return: None,
                    },
                    key: None,
                    archive: Some(malformed.clone()),
                },
                &context,
            )
            .unwrap();
            client_id_rejection(&result, &state, &context, "refused");
            assert!(result.decisions.iter().all(|decision| !matches!(
                decision.action.as_str(),
                "verify-archive-digest" | "unpack-archive"
            )));
            assert!(
                result.reply["structuredContent"]["diagnostics"][0]["properties"]["refusal"]
                    .is_object()
            );
        }
        let installed = install_client_archive(&state, &context, archive, None);
        client_id_succeeded(&installed, &context);
        let held = &installed.state;
        let other = client_archive(&context, OTHER_CLIENT_ADDRESS, "0.1.0", &["signed.v1"]);
        let direct = conduit_controller::step(
            held,
            Input::InstallArchive {
                archive: other.clone(),
                snapshots: vec![],
                builtin: context.builtin.clone().unwrap(),
            },
            &context,
        )
        .unwrap();
        assert_eq!(direct.reply["reason"], "conflict");
        assert_eq!(direct.reply["diagnostics"][0]["ruleId"], "LGN-012");
        let invalid = install_client_archive(
            held,
            &context,
            other.clone(),
            Some(&[SHARED_ID, "placeholder-unused"]),
        );
        client_id_rejection(&invalid, held, &context, "invalid");
        assert_eq!(
            invalid.reply["structuredContent"]["diagnostics"],
            json!([{
                "ruleId":"LGN-012","level":"error","message":{"text":"confirmClientIds lists placeholder-unused, which no Type of this package shares with a Type at another address; list only shared client IDs."}
            }])
        );
        let keyed_install = |state: &State| {
            let mut arguments = client_install_args(&other);
            arguments["confirmClientIds"] = json!([SHARED_ID]);
            call_with_key(
                state,
                &context,
                "management.install.v1",
                arguments,
                Some(other.clone()),
                Some("confirm-install"),
            )
        };
        let confirmed = keyed_install(held);
        client_id_succeeded(&confirmed, &context);
        assert_eq!(confirmed.state.installed_packages.len(), 2);
        let invocation = &confirmed.reply["_meta"][format!("{}invocation", context.meta_prefix)];
        let mut record_count = 0;
        for record in &confirmed.records {
            if record["data"]["invocation"] == *invocation {
                record_count += 1;
                assert_eq!(
                    record["data"]["inputs"],
                    json!({"confirmClientIds":[SHARED_ID]})
                );
            }
        }
        assert_eq!(record_count, 5);
        let repeated = keyed_install(&confirmed.state);
        client_id_succeeded(&repeated, &context);
        assert!(
            repeated
                .records
                .iter()
                .any(|record| record["type"] == "access-decision"
                    && record["data"]["invocation"] == *invocation)
        );
        assert!(
            repeated
                .records
                .iter()
                .all(|record| record["data"].get("inputs").is_none())
        );
        // OPS-009 answers the retained repeat even if the ID would
        // no longer be shared in a fresh request against today's catalog.
        let mut changed = confirmed.state.clone();
        changed
            .installed_packages
            .retain(|p| p.package.address != CLIENT_PACKAGE);
        assert_eq!(changed.installed_packages.len(), 1);
        client_id_succeeded(&keyed_install(&changed), &context);
        let unused = install_client_archive(
            &confirmed.state,
            &context,
            other.clone(),
            Some(&["placeholder-unused"]),
        );
        client_id_rejection(&unused, &confirmed.state, &context, "invalid");
        for ids in [None, Some([SHARED_ID].as_slice())] {
            let unchanged = install_client_archive(&confirmed.state, &context, other.clone(), ids);
            client_id_succeeded(&unchanged, &context);
            assert!(unchanged.state.installed_packages == confirmed.state.installed_packages);
        }
    }

    fn client_replace(
        state: &State,
        context: &Context,
        project: &Value,
    ) -> conduit_controller::Transition {
        let name = &project["documents"][1]["metadata"]["name"];
        let stored = state
            .objects
            .iter()
            .find(|o| o["name"] == *name && o.get("spec").is_some())
            .unwrap();
        call(
            state,
            context,
            "management.replace.v1",
            json!({
                "template":project["documents"][1],"contracts":[project["documents"][0]],
                "manifest":project["manifest"],"revision":stored["revision"],
            }),
            None,
        )
    }

    #[test]
    fn submission_reports_a_client_id_shared_across_addresses() {
        let (state, context) = started();
        let old = client_project(
            &context,
            OTHER_CLIENT_ADDRESS,
            "replaceable",
            "placeholder-unused",
        );
        let baseline = call(&state, &context, "management.register.v1", old, None);
        client_id_succeeded(&baseline, &context);
        let held_project = client_project(&context, CLIENT_PROJECT, "held-template", SHARED_ID);
        let registered = call(
            &baseline.state,
            &context,
            "management.register.v1",
            held_project.clone(),
            None,
        );
        client_id_succeeded(&registered, &context);
        let archive = client_archive(&context, CLIENT_PACKAGE, "0.1.0", &["signed.v1"]);
        let installed = install_client_archive(&baseline.state, &context, archive.clone(), None);
        client_id_succeeded(&installed, &context);
        for (held, address, place) in [
            (
                &installed.state,
                CLIENT_PACKAGE,
                format!("installed package {CLIENT_PACKAGE} 0.1.0"),
            ),
            (
                &registered.state,
                CLIENT_PROJECT,
                "a submitted project held by a template or object".into(),
            ),
        ] {
            let submission =
                client_project(&context, OTHER_CLIENT_ADDRESS, "new-template", SHARED_ID);
            let replacement =
                client_project(&context, OTHER_CLIENT_ADDRESS, "replaceable", SHARED_ID);
            for result in [
                call(held, &context, "management.register.v1", submission, None),
                client_replace(held, &context, &replacement),
            ] {
                client_id_rejection(&result, held, &context, "conflict");
                assert_eq!(
                    result.reply["structuredContent"]["diagnostics"],
                    json!([{
                        "ruleId":"LGN-012","level":"error","message":{"text":format!(
                            "Client ID {SHARED_ID} is stated by Type {OTHER_CLIENT_ADDRESS}#signed.v1 in this project and by Type {address}#signed.v1 in {place}, at another address; a submission accepts no confirmation: give the Type another client ID, or have root install the project as a package with confirmClientIds listing {SHARED_ID}.")}
                    }])
                );
            }
        }
        let same = call(
            &registered.state,
            &context,
            "management.register.v1",
            client_project(&context, CLIENT_PROJECT, "same-address", SHARED_ID),
            None,
        );
        client_id_succeeded(&same, &context);
        let confirmed = install_client_archive(&same.state, &context, archive, Some(&[SHARED_ID]));
        client_id_succeeded(&confirmed, &context);
        let noop = client_replace(&confirmed.state, &context, &held_project);
        client_id_succeeded(&noop, &context);
        assert_eq!(noop.state.objects, confirmed.state.objects);
    }

    #[test]
    fn verify_invalid_precedes_conflict() {
        let (mut state, context) = started();
        let address = "example.org/sample";
        state.objects[0]["held"]["contexts"]["project"]["address"] = json!(address);
        state.objects[0]["packages"] = json!([{"address":address}]);
        let rules=[None,Some("unknown:pkg"),Some("file:///pkg")].map(|uri| {
            let mut args=json!({"address":address,"version":"0.1.0","digest":format!("sha256:{}","0".repeat(64))});
            if let Some(uri)=uri {args["fetch"]=json!(uri);}
            let t=call(&state,&context,"management.install.v1",args,None);
            assert!(t.external_intents.is_empty());
            t.reply["structuredContent"]["diagnostics"][0]["ruleId"].clone()
        });
        assert_eq!(rules, ["PKG-023", "PKG-023", "PKG-029"]);
    }

    #[test]
    fn verify_unused_confirmation() {
        let (state, context) = started();
        let archive = client_archive(&context, CLIENT_PACKAGE, "0.1.0", &["signed.v1"]);
        let installed = install_client_archive(&state, &context, archive.clone(), None);
        client_id_succeeded(&installed, &context);
        let repeat = install_client_archive(&installed.state, &context, archive, Some(&["unused"]));
        client_id_rejection(&repeat, &installed.state, &context, "invalid");
    }

    #[test]
    fn install_generic_diagnostics_name_the_invoking_tool() {
        use conduit_controller::archives::{ArchiveInput, FetchCompletion};
        use conduit_controller::packages::{Project, Snapshot, SnapshotSource};
        let (started, context) = started();
        let address = "example.org/sample";
        let digest = format!("sha256:{}", "0".repeat(64));
        for (rule, reason) in [
            ("PKG-024", "unavailable"),
            ("PKG-025", "conflict"),
            ("PKG-029", "conflict"),
        ] {
            let mut state = started.clone();
            if rule == "PKG-025" {
                state.preinstalled_snapshots.push(Snapshot {
                    source: SnapshotSource::PreinstalledSnapshot,
                    address: address.into(),
                    version: "0.1.0".into(),
                    digest: format!("sha256:{}", "1".repeat(64)),
                    project: Project {
                        manifest: None,
                        documents: vec![],
                        directory: None,
                    },
                });
            } else if rule == "PKG-029" {
                state.objects[0]["held"]["contexts"]["project"]["address"] = json!(address);
                state.objects[0]["packages"] = json!([{"address":address}]);
            }
            let input = ArchiveInput {
                name: "sample".into(),
                address: address.into(),
                version: "0.1.0".into(),
                digest: digest.clone(),
                directory: None,
                completion: FetchCompletion::Unavailable,
            };
            let result = call(
                &state,
                &context,
                "management.install.v1",
                json!({"address":address,"version":"0.1.0","digest":digest,"fetch":"file:///sample.tar.gz"}),
                Some(input.clone()),
            );
            assert_eq!(
                result.reply["_meta"][format!("{}reason", context.meta_prefix)],
                reason
            );
            let diagnostic = &result.reply["structuredContent"]["diagnostics"][0];
            assert_eq!(diagnostic["ruleId"], rule);
            let message = format!(
                "management.install.v1 reports {reason} under {rule}: {}",
                conduit_controller::explain::REASON_CAUSES
                    .iter()
                    .find(|(id, _)| *id == rule)
                    .unwrap()
                    .1
            );
            assert_eq!(diagnostic["message"]["text"], message);
            assert_eq!(
                result.reply["content"][0]["text"],
                format!("{reason}: {message}")
            );
            let ended = result
                .records
                .iter()
                .find(|r| r["type"] == "request-ended")
                .unwrap();
            assert_eq!(ended["data"]["ruleId"], rule);
            let direct = conduit_controller::step(
                &state,
                Input::InstallArchive {
                    archive: input,
                    snapshots: state.preinstalled_snapshots.clone(),
                    builtin: context.builtin.clone().unwrap(),
                },
                &context,
            )
            .unwrap();
            assert_eq!(direct.reply["diagnostics"][0]["ruleId"], rule);
            assert_eq!(
                direct.reply["diagnostics"][0]["message"]["text"],
                message.replacen(
                    "management.install.v1",
                    &format!("install of {address} 0.1.0"),
                    1
                )
            );
        }
    }

    #[test]
    fn registration_preflight_records_invalid_rule_after_sorted_conflict() {
        let (state, context) = started();
        let api = context.builtin.as_ref().unwrap().documents[0]["apiVersion"].clone();
        let result = call(
            &state,
            &context,
            "management.register.v1",
            json!({"documents":[
                {"apiVersion":api,"kind":"Interface","metadata":{"name":"person"},"spec":{"type":format!("{}#interface.v1",context.core_package)}},
                {"apiVersion":api,"kind":"Interface","metadata":{"name":"root"},"from":"#person"},
                {"apiVersion":api,"kind":"Interface","metadata":{"name":"zz-invalid"},"from":"#missing"}
            ]}),
            None,
        );
        assert_eq!(
            result.reply["_meta"][format!("{}reason", context.meta_prefix)],
            "invalid"
        );
        let diagnostics = result.reply["structuredContent"]["diagnostics"]
            .as_array()
            .unwrap();
        assert_eq!(diagnostics[0]["ruleId"], "OBJ-002");
        assert!(diagnostics.iter().any(|d| d["ruleId"] == "TPL-102"));
        let ended = result
            .records
            .iter()
            .find(|r| r["type"] == "request-ended")
            .unwrap();
        assert_eq!(ended["data"]["reason"], "invalid");
        assert_eq!(ended["data"]["ruleId"], "TPL-102");
    }

    #[test]
    fn install_trial_records_its_deciding_rule_and_specific_message() {
        use conduit_controller::archives::{ArchiveInput, FetchCompletion};
        let (state, context) = started();
        let result = call(
            &state,
            &context,
            "management.install.v1",
            json!({
                "address":"example.org/sample", "version":"0.1.0",
                "digest":format!("sha256:{}", "0".repeat(64)), "fetch":"file:///sample.tar.gz"
            }),
            Some(ArchiveInput {
                name: "sample".into(),
                address: "example.org/sample".into(),
                version: "0.1.0".into(),
                digest: format!("sha256:{}", "0".repeat(64)),
                directory: None,
                completion: FetchCompletion::Complete {
                    bytes: vec![1, 2, 3],
                },
            }),
        );
        assert_eq!(
            result.reply["_meta"][format!("{}reason", context.meta_prefix)],
            "invalid"
        );
        assert_eq!(
            result.reply["structuredContent"]["diagnostics"][0]["ruleId"],
            "PKG-026"
        );
        assert!(
            result.reply["structuredContent"]["diagnostics"][0]["message"]["text"]
                .as_str()
                .unwrap()
                .contains("expected")
        );
        let ended = result
            .records
            .iter()
            .find(|r| r["type"] == "request-ended")
            .unwrap();
        assert_eq!(ended["data"]["ruleId"], "PKG-026");
    }
    #[test]
    fn registration_preserves_retired_placement_fault_message() {
        let (mut state, context) = started();
        let local = |o: &&mut Value| o["kind"] == "Machine" && o["name"] == "local";
        state.objects.iter_mut().find(local).unwrap()["state"] = json!("registered");
        let api = context.builtin.as_ref().unwrap().documents[0]["apiVersion"].clone();
        let core = &context.core_package;
        let result = call(
            &state,
            &context,
            "management.register.v1",
            json!({"manifest":{"apiVersion":api,"address":"example.org/test/retirement"},"documents":[
                {"apiVersion":api,"kind":"Type","metadata":{"name":"member.v1"},"spec":{"family":"Resource","machine":{"kinds":["computer"]}}},
                {"apiVersion":api,"kind":"Resource","metadata":{"name":"member-template"},"spec":{"type":"#member.v1"}},
                {"apiVersion":api,"kind":"Pool","metadata":{"name":"custom-template"},"spec":{
                    "type":format!("{core}#pool.v1")}},
                {"apiVersion":api,"kind":"Pool","metadata":{"name":"custom"},"from":"#custom-template"},
                {"apiVersion":api,"kind":"Resource","metadata":{"name":"first"},"owner":"custom","from":"#member-template","machine":"local"}
            ]}),
            None,
        );
        assert_eq!(
            result.reply["_meta"][format!("{}outcome", context.meta_prefix)],
            "succeeded",
            "{}",
            result.reply
        );
        let mut state = result.state;
        assert!(
            state
                .objects
                .iter()
                .any(|o| o["name"] == "first" && o["state"] == "registered")
        );
        state.objects.iter_mut().find(local).unwrap()["state"] = json!("retired");
        let result = call(
            &state,
            &context,
            "management.register.v1",
            json!({"documents":[{"apiVersion":api,"kind":"Resource","metadata":{"name":"second"},"owner":"custom","from":"member-template","machine":"local"}]}),
            None,
        );
        assert_eq!(
            result.reply["_meta"][format!("{}reason", context.meta_prefix)],
            "invalid"
        );
        assert_eq!(
            result.reply["structuredContent"]["diagnostics"][0]["ruleId"],
            "MCH-008"
        );
        let message = "second: Machine local is retired. Name a live Machine.";
        assert_eq!(
            result.reply["structuredContent"]["diagnostics"][0]["message"]["text"],
            message
        );
        assert!(
            result.reply["content"][0]["text"]
                .as_str()
                .unwrap()
                .ends_with(message)
        );
        let ended = result
            .records
            .iter()
            .find(|r| r["type"] == "request-ended")
            .unwrap();
        assert_eq!(ended["data"]["ruleId"], "MCH-008");
        assert_eq!(state.objects, result.state.objects);
        assert_eq!(state.invocations, result.state.invocations);
        assert!(result.external_intents.is_empty());
    }
}

/// The crate fixture root shared by its regression tests.
#[doc(hidden)]
pub fn case_fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cases")
}

/// Check the complete register and report promise standing without executing a case.
pub fn standing(repository: &Path) -> Result<String> {
    let suite = prepare_cases(repository)?;
    Ok(suite
        .register
        .standing(&suite.known_promises, &suite.expected.into_keys().collect()))
}

#[cfg(test)]
mod runner_tests;
