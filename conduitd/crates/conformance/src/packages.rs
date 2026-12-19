//! File boundary for snapshots and supplied archive inputs. No fetching occurs here.
use super::*;
use conduit_controller::packages::{Project, Snapshot, SnapshotSource};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Recipe {
    files: BTreeMap<String, String>,
    #[serde(default)]
    directory: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SnapshotRecipe {
    source: SnapshotSource,
    address: String,
    version: String,
    digest: String,
    #[serde(default)]
    archive: Option<String>,
    project: Recipe,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fixture {
    snapshots: Vec<SnapshotRecipe>,
    project: Recipe,
    #[serde(default)]
    artifacts: Vec<Artifact>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Artifact {
    sha256: String,
    address: String,
    implementation: String,
}
fn load(
    recipe: Recipe,
    base: &Path,
    files: &BTreeMap<String, String>,
    spec: &Specification,
    reverse_files: bool,
    framed: bool,
) -> Execution<(conduit_loader::Project, Option<String>)> {
    let mut bytes = recipe
        .files
        .iter()
        .map(|(name, alias)| {
            let path = files.get(alias).ok_or("undeclared project file alias")?;
            Ok((
                name.clone(),
                std::fs::read(base.join(path))
                    .map_err(|e| sanitize("/file", Fault::Io(e.kind())))?,
            ))
        })
        .collect::<Checked<Vec<_>>>()?;
    if reverse_files {
        bytes.reverse();
    }
    if framed {
        for (name, file) in &bytes {
            if let conduit_loader::FileRole::Documents(syntax) = conduit_loader::FileRole::of(name)
                && read_bytes(syntax, file)
                    .map_err(|_| sanitize("/equivalent", Fault::Document))?
                    .iter()
                    .any(|document| document.get("kind").is_none())
            {
                return Err(problem(
                    "SCT-015",
                    "/equivalent",
                    "equivalent project must hold framed documents",
                )
                .into());
            }
        }
    }
    let p = read_submitted_files(&bytes, spec).map_err(|errors| {
        let Some(d) = errors.0.first() else {
            return Failure::Harness(sanitize("/files", Fault::Document));
        };
        Failure::Product(diagnostics::submitted(d, recipe.files.keys()))
    })?;
    Ok((p, recipe.directory))
}

fn wire_project(project: &conduit_loader::Project, directory: Option<String>) -> Project {
    Project {
        manifest: project.manifest.as_ref().map(|d| d.root.to_json()),
        documents: project.documents.iter().map(|d| d.root.to_json()).collect(),
        directory,
    }
}
#[derive(Clone, Copy)]
pub(super) struct Registration<'a> {
    pub evidence: &'a Value,
    pub request: &'a Value,
    pub order: usize,
    pub framed: bool,
}

pub(super) fn run(
    base: &Path,
    file: &str,
    files: &BTreeMap<String, String>,
    state: &State,
    spec: &Specification,
    context: &Context,
    registration: Option<Registration<'_>>,
) -> Execution<conduit_controller::Transition> {
    let (input, loaded) = project_input(base, file, files, spec, registration)?;
    let mut transition = conduit_controller::step(state, input, context).map_err(controller)?;
    if let Some(diagnostics) = transition.reply["diagnostics"].as_array_mut() {
        for diagnostic in diagnostics {
            loaded.locate_diagnostic(diagnostic);
        }
    }
    Ok(transition)
}

pub(super) fn project_input(
    base: &Path,
    file: &str,
    files: &BTreeMap<String, String>,
    spec: &Specification,
    registration: Option<Registration<'_>>,
) -> Execution<(Input, conduit_loader::Project)> {
    let path = files.get(file).ok_or("undeclared context fixture")?;
    let fixture: Fixture = serde_json::from_value(read_fixture(&base.join(path), "/file")?)
        .map_err(|e| sanitize("/file", Fault::Json(e.classify())))?;
    let mut snapshots = vec![];
    for recipe in fixture.snapshots {
        if !matches!(recipe.source, SnapshotSource::PreinstalledSnapshot) {
            return Err("fixture snapshots must be labelled preinstalled-snapshot".into());
        }
        if let Some(alias) = recipe.archive {
            let path = files.get(&alias).ok_or("undeclared snapshot archive")?;
            let bytes = std::fs::read(base.join(path))
                .map_err(|e| sanitize("/file", Fault::Io(e.kind())))?;
            if conduit_controller::packages::bytes_digest(&bytes) != recipe.digest {
                return Err("snapshot archive evidence digest differs".into());
            }
        }
        let (loaded, directory) = load(recipe.project, base, files, spec, false, false)?;
        snapshots.push(Snapshot {
            source: recipe.source,
            address: recipe.address,
            version: recipe.version,
            digest: recipe.digest,
            project: wire_project(&loaded, directory),
        });
    }
    for artifact in fixture.artifacts {
        let snapshot = snapshots
            .iter()
            .find(|s| s.address == artifact.address)
            .ok_or("artifact names no snapshot")?;
        let pin = snapshot
            .project
            .manifest
            .as_ref()
            .ok_or("artifact snapshot has no manifest")?["implementations"]
            [&artifact.implementation]["package"]["fileSha256"]
            .as_str()
            .ok_or("artifact item has no fileSha256")?;
        if pin != artifact.sha256 {
            return Err("Package artifact pin differs from recorded SHA-256".into());
        }
    }
    let builtin = builtin(spec)?;
    let (loaded, directory) = load(
        fixture.project,
        base,
        files,
        spec,
        registration.is_some_and(|input| input.order == 2),
        registration.is_some_and(|input| input.framed),
    )?;
    let mut project = wire_project(&loaded, directory);
    if registration.is_some_and(|input| input.order == 1) {
        project.documents.reverse();
    }
    if registration.is_some_and(|input| input.order == 2) && !project.documents.is_empty() {
        project.documents.rotate_left(1);
    }
    let input = if let Some(input) = registration {
        Input::RegisterProject {
            snapshots,
            builtin,
            project,
            evidence: serde_json::from_value(input.evidence.clone())
                .map_err(|e| sanitize("/evidence", Fault::Json(e.classify())))?,
            request: serde_json::from_value(input.request.clone())
                .map_err(|e| sanitize("/request", Fault::Json(e.classify())))?,
        }
    } else {
        Input::ResolveProject {
            snapshots,
            builtin,
            project,
        }
    };
    Ok((input, loaded))
}

pub(super) fn builtin(spec: &Specification) -> Checked<Project> {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let core = conduit_loader::read_project(&repository.join("spec/core"), spec)
        .map_err(|_| sanitize("/builtin", Fault::Document))?;
    let mut documents = core
        .documents
        .iter()
        .map(|d| d.root.to_json())
        .collect::<Vec<_>>();
    let mut paths = std::fs::read_dir(repository.join("spec/schemas"))
        .map_err(|e| sanitize("/contracts", Fault::Io(e.kind())))?
        .map(|entry| {
            entry
                .map(|e| e.path())
                .map_err(|e| sanitize("/contracts", Fault::Io(e.kind())))
        })
        .collect::<Checked<Vec<_>>>()?;
    paths.sort();
    for path in paths {
        if path.extension().is_some_and(|e| e == "yaml") {
            documents.extend(
                read_file(&path)
                    .map_err(|_| sanitize("/contracts", Fault::Document))?
                    .iter()
                    .map(|d| d.root.to_json()),
            );
        }
    }
    Ok(Project {
        manifest: core.manifest.map(|d| d.root.to_json()),
        documents,
        directory: Some("file:///builtin/".into()),
    })
}

pub(super) fn install(
    base: &Path,
    input: &Value,
    files: &BTreeMap<String, String>,
    state: &State,
    spec: &Specification,
    context: &Context,
) -> Checked<conduit_controller::Transition> {
    let path = files
        .get(input["file"].as_str().ok_or("missing archive fixture")?)
        .ok_or("undeclared archive fixture")?;
    let mut recipe = read_fixture(&base.join(path), "/file")?;
    let completion = recipe
        .get_mut("completion")
        .ok_or("missing fetching completion")?;
    if completion["status"] == "complete" {
        let alias = completion["file"].as_str().ok_or("missing archive alias")?;
        let path = files.get(alias).ok_or("undeclared archive alias")?;
        let bytes =
            std::fs::read(base.join(path)).map_err(|e| sanitize("/file", Fault::Io(e.kind())))?;
        completion
            .as_object_mut()
            .ok_or("invalid completion")?
            .remove("file");
        completion["bytes"] = json!(bytes);
    }
    conduit_controller::step(
        state,
        Input::InstallArchive {
            archive: serde_json::from_value(recipe)
                .map_err(|e| sanitize("/file", Fault::Json(e.classify())))?,
            snapshots: vec![],
            builtin: builtin(spec)?,
        },
        context,
    )
    .map_err(controller)
}
