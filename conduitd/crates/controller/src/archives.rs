//! Archive admission from supplied bytes only. No archive is extracted onto a filesystem.
use crate::registration::ReportedFault;
use crate::{Context, Result, Transition, decision, packages::*};
use conduit_loader::{
    Document, FileRole, Names, Specification, Syntax, diagnostic_result, read_archive_files,
    read_bytes,
};
use flate2::read::MultiGzDecoder;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
};

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArchiveInput {
    pub name: String,
    pub address: String,
    pub version: String,
    pub digest: String,
    /// The shell's eventual package directory, as an absolute file URL; never read here.
    pub directory: Option<String>,
    pub completion: FetchCompletion,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "status", rename_all = "kebab-case", deny_unknown_fields)]
pub enum FetchCompletion {
    Complete { bytes: Vec<u8> },
    Unavailable,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Member {
    File { bytes: Vec<u8>, mode: u32 },
    Directory,
    Link { target: String },
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstalledPackage {
    pub package: Snapshot,
    /// A virtual unpacked directory, retaining programs and other non-document files too.
    pub files: BTreeMap<String, Member>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub programs: BTreeMap<String, Program>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Program {
    Single { path: String },
    PerPlatform { path: String },
}

impl Program {
    pub fn path(&self, item: &str, node: &str, pair: Option<&str>) -> Result<String> {
        match self {
            Self::Single { path } => Ok(path.clone()),
            Self::PerPlatform { path } => pair
                .map(|pair| format!("platforms/{pair}/{path}"))
                .ok_or_else(|| format!("MAN-013: item {item} is refused on node {node}: its platform pair is missing; supply the node's os and arch labels to select a per-platform program")),
        }
    }
}
fn diagnostic(rule: &str, message: impl Into<String>) -> ReportedFault {
    ReportedFault {
        rule: rule.into(),
        diagnostic: json!({"ruleId":rule,"level":"error","message":{"text":message.into()}}),
        prior_sort_key: None,
    }
}
fn reject(t: &mut Transition, diagnostics: Vec<ReportedFault>) -> crate::explain::Rejection {
    let rule = diagnostics
        .first()
        .expect("archive rejection has a fault")
        .rule
        .clone();
    let mut rules: BTreeSet<_> = diagnostics.iter().map(|d| d.rule.as_str()).collect();
    rules.insert("PKG-023");
    t.decisions.push(decision(
        "reject-archive",
        &rules.into_iter().collect::<Vec<_>>(),
        &[],
        json!({}),
        vec![],
    ));
    t.reply = json!({"accepted":false,"reason":"invalid","diagnostics":diagnostics});
    crate::explain::Rejection::new("invalid", &rule)
}

fn specification(builtin: &Project, context: &Context) -> Result<Specification> {
    // The same supplied built-in schema documents as resolution uses. Reconstitute the
    // strict loader's pure interface, without reading spec/ or assigned names here.
    let bytes = serde_json::to_vec(&builtin.documents).map_err(|e| e.to_string())?;
    let documents: Vec<_> = read_bytes(Syntax::Json, &bytes)
        .map_err(|e| e.to_string())?
        .into_iter()
        .enumerate()
        .map(|(i, root)| Document {
            file: "builtin.json".into(),
            index: i + 1,
            root,
        })
        .collect();
    let names = Names {
        core_package: context.core_package.clone(),
        api_version: builtin
            .documents
            .first()
            .and_then(|d| d["apiVersion"].as_str())
            .ok_or("built-in documents have no apiVersion")?
            .into(),
    };
    Specification::from_documents(names, &documents).map_err(|e| e.to_string())
}

/// PKG-004/026 precede decompression. Publication is atomic after every loader/resolver check.
pub(crate) fn install(
    t: &mut Transition,
    input: ArchiveInput,
    snapshots: Vec<Snapshot>,
    builtin: Project,
    context: &Context,
) -> Result<Option<crate::explain::Rejection>> {
    install_with_confirmation(t, input, snapshots, builtin, context, &[])
}

pub(crate) fn install_with_confirmation(
    t: &mut Transition,
    input: ArchiveInput,
    snapshots: Vec<Snapshot>,
    builtin: Project,
    context: &Context,
    confirmed: &[serde_json::Value],
) -> Result<Option<crate::explain::Rejection>> {
    let mut diagnostics = vec![];
    if !input.digest.strip_prefix("sha256:").is_some_and(|h| {
        h.len() == 64
            && h.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }) {
        diagnostics.push(diagnostic(
            "PKG-004",
            format!("{}: invalid digest {}", input.name, input.digest),
        ));
    }
    if semver::Version::parse(&input.version).is_err() {
        diagnostics.push(diagnostic(
            "PKG-001",
            format!("{}: invalid version {}", input.name, input.version),
        ));
    }
    if input.address == context.core_package {
        diagnostics.push(diagnostic(
            "NAM-021",
            format!("cannot install at {}", input.address),
        ));
    }
    if !diagnostics.is_empty() {
        return Ok(Some(reject(t, diagnostics)));
    }
    let mut entries = catalog_entries(&t.state, snapshots);
    // Validate supplied catalog metadata even on an already-installed path.
    Catalog::new(builtin.clone(), entries.clone(), &context.core_package)?;
    // PKG-029 reserves a submitted address only while an existing object selects
    // that project's contracts or implementations. A retained but unused context
    // alone is not a holder, and catalog package selections do not reserve it.
    if t.state.objects.iter().any(|object| {
        object["held"]["contexts"]["project"]["address"] == input.address
            && object["packages"]
                .as_array()
                .is_some_and(|packages| packages.iter().any(|p| p["address"] == input.address))
    }) {
        t.decisions.push(decision(
            "submitted-project-address-held",
            &["PKG-029", "MAN-016"],
            &[],
            json!({"address":input.address}),
            vec![],
        ));
        t.reply = json!({"accepted":false,"reason":"conflict","diagnostics":[crate::explain::diagnostic(&t.state, &json!({"operation":format!("install of {} {}", input.address, input.version)}), context, "conflict", "PKG-029")?]});
        return Ok(Some(crate::explain::Rejection::new("conflict", "PKG-029")));
    }
    if let Some(package) = entries
        .iter()
        .find(|s| s.address == input.address && version_equal(&s.version, &input.version))
    {
        let same = package.digest == input.digest;
        t.decisions.push(decision(
            "already-installed",
            &[if same { "PKG-027" } else { "PKG-025" }, "PKG-003"],
            &[],
            json!({"address":input.address,"digest":package.digest}),
            vec![],
        ));
        t.reply = if same {
            json!({"accepted":true,"outcome":"succeeded","diagnostics":[],"changed":false})
        } else {
            json!({"accepted":false,"reason":"conflict","diagnostics":[crate::explain::diagnostic(&t.state, &json!({"operation":format!("install of {} {}", input.address, input.version)}), context, "conflict", "PKG-025")?]})
        };
        return Ok((!same).then(|| crate::explain::Rejection::new("conflict", "PKG-025")));
    }
    let bytes = match input.completion {
        FetchCompletion::Unavailable => {
            t.decisions.push(decision(
                "archive-unavailable",
                &["PKG-024"],
                &[],
                json!({"archive":input.name}),
                vec![],
            ));
            t.reply = json!({"accepted":false,"reason":"unavailable","diagnostics":[crate::explain::diagnostic(&t.state, &json!({"operation":format!("install of {} {}", input.address, input.version)}), context, "unavailable", "PKG-024")?]});
            return Ok(Some(crate::explain::Rejection::new(
                "unavailable",
                "PKG-024",
            )));
        }
        FetchCompletion::Complete { bytes } => bytes,
    };
    let digest = bytes_digest(&bytes);
    if digest != input.digest {
        return Ok(Some(reject(
            t,
            vec![diagnostic(
                "PKG-026",
                format!(
                    "{}: expected {}, archive has {digest}",
                    input.name, input.digest
                ),
            )],
        )));
    }
    t.decisions.push(decision(
        "verify-archive-digest",
        &["PKG-004", "PKG-026"],
        &[],
        json!({"archive":input.name,"digest":digest}),
        vec![],
    ));
    let files = match unpack(&bytes) {
        Ok(files) => files,
        Err((rule, message)) => {
            return Ok(Some(reject(
                t,
                vec![diagnostic(rule, format!("{}: {message}", input.name))],
            )));
        }
    };
    t.decisions.push(decision(
        "unpack-archive",
        &["PKG-022", "MAN-013", "MAN-014"],
        &["DL7"],
        json!({"archive":input.name,"format":"ustar"}),
        vec![],
    ));
    let mut selected = vec![];
    for name in files
        .keys()
        .filter(|n| !n.contains('/') && FileRole::of(n) != FileRole::NotRead)
    {
        match resolve(&files, name) {
            Ok(Some(Member::File { bytes, .. })) => selected.push((name.clone(), bytes.clone())),
            Ok(Some(Member::Directory)) => {}
            _ => diagnostics.push(diagnostic(
                "SUB-010",
                format!("{name}: cannot be read as a regular file"),
            )),
        }
    }
    if !selected
        .iter()
        .any(|(n, _)| matches!(FileRole::of(n), FileRole::Manifest(_)))
    {
        diagnostics.push(diagnostic(
            "MAN-013",
            format!("{}: no manifest at archive root", input.name),
        ));
    }
    if !diagnostics.is_empty() {
        return Ok(Some(reject(t, diagnostics)));
    }
    let spec = specification(&builtin, context)?;
    let loaded = match read_archive_files(&selected, &spec) {
        Ok(project) => project,
        Err(errors) => {
            return Ok(Some(reject(
                t,
                errors
                    .0
                    .iter()
                    .map(|error| ReportedFault::received(diagnostic_result(error)))
                    .collect::<Result<Vec<_>>>()?,
            )));
        }
    };
    for document in &loaded.documents {
        if document.root.get("from").is_some() {
            diagnostics.push(diagnostic(
                "MAN-011",
                format!(
                    "{} document {}: an archive holds an object",
                    document.file, document.index
                ),
            ));
        }
    }
    let project = Project {
        manifest: loaded.manifest.as_ref().map(|d| d.root.to_json()),
        documents: loaded.documents.iter().map(|d| d.root.to_json()).collect(),
        directory: input.directory,
    };
    let manifest = project
        .manifest
        .as_ref()
        .expect("selected a manifest and loader accepted");
    if manifest["address"] != input.address
        || !version_equal(manifest["version"].as_str().unwrap_or(""), &input.version)
    {
        diagnostics.push(diagnostic(
            "PKG-017",
            format!(
                "{}: asked for {} {}, manifest states {} {}",
                input.name, input.address, input.version, manifest["address"], manifest["version"]
            ),
        ));
    }
    if !diagnostics.is_empty() {
        return Ok(Some(reject(t, diagnostics)));
    }
    let package = Snapshot {
        source: SnapshotSource::InstalledArchive,
        address: input.address,
        version: input.version,
        digest,
        project,
    };
    entries.push(package.clone());
    // Resolve as a package scope, not as a submitted project: exports, dependencies and
    // every document are checked with the same semantics as the existing catalog.
    let candidate = format!("snapshot-{}", entries.len() - 1);
    let resolution = Catalog::new(builtin, entries.clone(), &context.core_package)?.resolve_at(
        &Project {
            manifest: None,
            documents: vec![],
            directory: None,
        },
        &candidate,
    )?;
    t.decisions.extend(resolution.decisions);
    if resolution.reply["accepted"] != true {
        let mut diagnostics = resolution.reply["diagnostics"]
            .as_array()
            .ok_or("resolution diagnostics missing")?
            .iter()
            .cloned()
            .map(ReportedFault::received)
            .collect::<Result<Vec<_>>>()?;
        for d in &mut diagnostics {
            loaded.locate_diagnostic(&mut d.diagnostic);
            if d.rule == "PKG-006" {
                d.rule = "PKG-028".into();
                d.diagnostic["ruleId"] = json!("PKG-028");
            }
        }
        return Ok(Some(reject(t, diagnostics)));
    }
    let mut programs = BTreeMap::new();
    if let Some(items) = package
        .project
        .manifest
        .as_ref()
        .and_then(|manifest| manifest["implementations"].as_object())
    {
        for (name, item) in items {
            let Some(program) = item["command"][0]
                .as_str()
                .filter(|p| crate::packages::relative_program(p))
            else {
                continue;
            };
            let per_platform = !matches!(resolve(&files, program), Ok(Some(Member::File { .. })))
                && files.keys().any(|path| {
                    let Some(path) = path.strip_prefix("platforms/") else {
                        return false;
                    };
                    let mut parts = path.splitn(3, '/');
                    let (Some(os), Some(arch), Some(_)) =
                        (parts.next(), parts.next(), parts.next())
                    else {
                        return false;
                    };
                    matches!(
                        resolve(&files, &format!("platforms/{os}/{arch}/{program}")),
                        Ok(Some(Member::File { .. }))
                    )
                });
            programs.insert(
                name.clone(),
                if per_platform {
                    Program::PerPlatform {
                        path: program.into(),
                    }
                } else {
                    Program::Single {
                        path: program.into(),
                    }
                },
            );
            if !per_platform {
                continue;
            }
            let declarations = &resolution.reply["contexts"][&candidate]["program_platforms"][name];
            for (ty, platforms) in declarations.as_object().into_iter().flatten() {
                if platforms.is_null() {
                    diagnostics.push(diagnostic("MAN-013", format!(
                        "{}: per-platform item {name} is selected by Type {ty}, which lists no platforms; list machine.platforms on the Type or provide one program at {program} (MAN-013)",
                        input.name
                    )));
                }
            }
            let pairs: BTreeSet<_> = declarations
                .as_object()
                .into_iter()
                .flat_map(|types| types.values())
                .filter_map(serde_json::Value::as_array)
                .flatten()
                .filter_map(serde_json::Value::as_str)
                .collect();
            for pair in pairs.into_iter() {
                let path = format!("platforms/{pair}/{program}");
                if !matches!(resolve(&files, &path), Ok(Some(Member::File { mode, .. })) if mode & 0o100 != 0)
                {
                    diagnostics.push(diagnostic("MAN-013", format!(
                        "{}: item {name}, Type platform {pair}: {path} is not an executable regular file in the archive (MAN-013)",
                        input.name
                    )));
                }
            }
        }
    }
    if !diagnostics.is_empty() {
        return Ok(Some(reject(t, diagnostics)));
    }
    // Resolve first so local and Schema-contract refs use the admitted catalog,
    // including each release's own dependency pins (NAM-014, SCH-015).
    let env = serde_json::from_value(resolution.reply["environment"].clone())
        .map_err(|e| e.to_string())?;
    // NAM-024 applies in either installation order, only within one contract name.
    for (i, installed) in entries[..entries.len() - 1]
        .iter()
        .enumerate()
        .filter(|(_, s)| s.address == package.address)
    {
        let old_version = semver::Version::parse(&installed.version).map_err(|e| e.to_string())?;
        let new_version = semver::Version::parse(&package.version).map_err(|e| e.to_string())?;
        let installed_scope = format!("snapshot-{i}");
        let (earlier, later) = if old_version.cmp_precedence(&new_version).is_lt() {
            (&installed_scope, &candidate)
        } else {
            (&candidate, &installed_scope)
        };
        diagnostics.extend(
            release_default_diagnostics(&env, earlier, later, &context.core_package)?
                .into_iter()
                .map(ReportedFault::received)
                .collect::<Result<Vec<_>>>()?,
        );
    }
    t.decisions.push(decision(
        "compare-release-defaults",
        &["NAM-024", "SCH-007", "SCH-009", "SCH-015"],
        &[],
        json!({"address":package.address,"version":package.version}),
        vec![],
    ));
    if !diagnostics.is_empty() {
        return Ok(Some(reject(t, diagnostics)));
    }
    if let Some(rejection) =
        crate::client_ids::install_rejection(t, &package, &entries[..entries.len() - 1], confirmed)
    {
        return Ok(Some(rejection));
    }
    t.decisions.push(decision(
        "install-archive",
        &[
            "NAM-013", "PKG-017", "PKG-023", "PKG-028", "MAN-011", "SUB-005",
        ],
        &["DL7"],
        json!({"address":package.address,"version":package.version,"digest":package.digest}),
        vec![],
    ));
    t.reply = json!({"accepted":true,"outcome":"succeeded","diagnostics":resolution.reply["diagnostics"],"changed":true,"package":package});
    t.state.installed_packages.push(InstalledPackage {
        package,
        files,
        programs,
    });
    Ok(None)
}
type ArchiveResult<T> = std::result::Result<T, (&'static str, String)>;
fn malformed(message: impl ToString) -> (&'static str, String) {
    ("PKG-022", message.to_string())
}
fn unsafe_path(message: impl ToString) -> (&'static str, String) {
    ("MAN-014", message.to_string())
}
fn member_path(path: &[u8]) -> ArchiveResult<String> {
    let s = std::str::from_utf8(path).map_err(malformed)?;
    if s.starts_with('/') || s.split('/').any(|c| c == "..") {
        return Err(unsafe_path(format!("unsafe member {s}")));
    }
    Ok(s.split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect::<Vec<_>>()
        .join("/"))
}
fn link_path(parent: &str, target: &str) -> ArchiveResult<String> {
    if target.starts_with('/') {
        return Err(unsafe_path(format!("absolute link {target}")));
    }
    // Keep `..` until resolution: a preceding component may itself be a link.
    Ok(if parent.is_empty() {
        target.into()
    } else {
        format!("{parent}/{target}")
    })
}
/// Resolve links in memory, including links used as a member's parent. Safety checks
/// allow forward/dangling targets; reads additionally require every parent to exist
/// as a directory, before applying a following `.` or `..` (MAN-011/SUB-010).
fn resolved_path(
    files: &BTreeMap<String, Member>,
    path: &str,
    require_directories: bool,
) -> ArchiveResult<String> {
    let mut path = path.to_owned();
    let mut visited = BTreeSet::new();
    let mut expansions = 0;
    loop {
        if !visited.insert(path.clone()) {
            return Err(malformed(format!("link cycle at {path}")));
        }
        let parts: Vec<_> = path.split('/').collect();
        let mut walked = vec![];
        let mut replacement = None;
        for (i, part) in parts.iter().enumerate() {
            match *part {
                "" | "." => continue,
                ".." => {
                    if walked.pop().is_none() {
                        return Err(unsafe_path(format!("link outside archive: {path}")));
                    }
                    continue;
                }
                _ => walked.push(*part),
            }
            let prefix = walked.join("/");
            if let Some(Member::Link { target }) = files.get(&prefix) {
                replacement = Some(if i + 1 == parts.len() {
                    target.clone()
                } else {
                    format!("{target}/{}", parts[i + 1..].join("/"))
                });
                break;
            }
            if require_directories
                && i + 1 < parts.len()
                && !matches!(files.get(&prefix), Some(Member::Directory))
            {
                return Err(malformed(format!(
                    "{prefix}: intermediate component is not an existing directory"
                )));
            }
        }
        match replacement {
            Some(next) => {
                if expansions == 40 {
                    return Err(malformed("more than 40 link expansions"));
                }
                expansions += 1;
                path = next;
            }
            None => return Ok(walked.join("/")),
        }
    }
}
pub fn resolve<'a>(
    files: &'a BTreeMap<String, Member>,
    path: &str,
) -> ArchiveResult<Option<&'a Member>> {
    Ok(files.get(&resolved_path(files, path, true)?))
}
fn unpack(bytes: &[u8]) -> ArchiveResult<BTreeMap<String, Member>> {
    let mut tar_bytes = vec![];
    MultiGzDecoder::new(bytes)
        .read_to_end(&mut tar_bytes)
        .map_err(malformed)?;
    if tar_bytes.len() < 1024
        || tar_bytes.len() % 512 != 0
        || !tar_bytes[tar_bytes.len() - 1024..].iter().all(|b| *b == 0)
    {
        return Err(malformed("truncated tar archive"));
    }
    let mut archive = tar::Archive::new(tar_bytes.as_slice());
    let mut files = BTreeMap::new();
    let mut end = 0;
    for entry in archive.entries().map_err(malformed)?.raw(true) {
        let mut entry = entry.map_err(malformed)?;
        let mut name = member_path(&entry.path_bytes())?;
        if entry.header().as_ustar().is_none() {
            return Err(malformed(format!("{name}: DL7 accepts USTAR only")));
        }
        let size = entry.size();
        end = usize::try_from(
            entry
                .raw_file_position()
                .checked_add(
                    size.checked_add(511)
                        .ok_or_else(|| malformed("member size overflow"))?
                        / 512
                        * 512,
                )
                .ok_or_else(|| malformed("member size overflow"))?,
        )
        .map_err(malformed)?;
        if end > tar_bytes.len() {
            return Err(malformed(format!("{name}: truncated member")));
        }
        if let Some((parent, leaf)) = name.rsplit_once('/') {
            let parent = resolved_path(&files, parent, false)
                .map_err(|(rule, m)| (rule, format!("{name}: {m}")))?;
            name = if parent.is_empty() {
                leaf.into()
            } else {
                format!("{parent}/{leaf}")
            };
        }
        let parts: Vec<_> = name.split('/').collect();
        for i in 1..parts.len() {
            let parent = parts[..i].join("/");
            match files.get(&parent) {
                None => {
                    files.insert(parent, Member::Directory);
                }
                Some(Member::Directory) => {}
                _ => return Err(malformed(format!("{name}: parent is not a directory"))),
            }
        }
        let kind = entry.header().entry_type();
        let member = if kind.is_file() {
            let mode = entry.header().mode().map_err(malformed)?;
            let mut bytes = vec![];
            entry.read_to_end(&mut bytes).map_err(malformed)?;
            Member::File { bytes, mode }
        } else if kind.is_dir() {
            Member::Directory
        } else if kind.is_symlink() || kind.is_hard_link() {
            let target = entry
                .link_name_bytes()
                .ok_or_else(|| malformed(format!("{name}: missing link target")))?;
            let target = std::str::from_utf8(&target).map_err(malformed)?;
            let parent = if kind.is_hard_link() {
                ""
            } else {
                name.rsplit_once('/').map_or("", |(p, _)| p)
            };
            let target =
                link_path(parent, target).map_err(|(_, m)| unsafe_path(format!("{name}: {m}")))?;
            if kind.is_hard_link() {
                match resolve(&files, &target)
                    .map_err(|(rule, m)| (rule, format!("{name}: {m}")))?
                {
                    Some(Member::File { bytes, mode }) => Member::File {
                        bytes: bytes.clone(),
                        mode: *mode,
                    },
                    _ => {
                        return Err(malformed(format!(
                            "{name}: hard link target is not an earlier regular file"
                        )));
                    }
                }
            } else {
                // Reject an escaping target even if a later member overwrites this link.
                resolved_path(&files, &target, false)
                    .map_err(|(rule, m)| (rule, format!("{name}: {m}")))?;
                Member::Link { target }
            }
        } else {
            return Err(malformed(format!("{name}: unsupported USTAR entry type")));
        };
        if name.is_empty() {
            if !matches!(member, Member::Directory) {
                return Err(malformed("archive root is not a directory"));
            }
            continue;
        }
        if !matches!(member, Member::Directory)
            && files.keys().any(|p| p.starts_with(&format!("{name}/")))
        {
            return Err(malformed(format!(
                "{name}: cannot replace a nonempty directory"
            )));
        }
        files.insert(name, member);
    }
    if tar_bytes.len().saturating_sub(end) < 1024 || tar_bytes[end..].iter().any(|b| *b != 0) {
        return Err(malformed(
            "tar has no two-block terminator or has trailing content",
        ));
    }
    // Never follow a link on disk. Resolve all retained paths to detect cycles even in
    // non-document content; path traversal was rejected before any names were normalized.
    for name in files.keys() {
        resolved_path(&files, name, false).map_err(|(rule, m)| (rule, format!("{name}: {m}")))?;
    }
    Ok(files)
}

#[cfg(test)]
mod explanation_record_tests {
    use super::*;

    #[test]
    fn install_records_single_and_per_platform_programs_and_rejects_missing_pairs() {
        use std::io::Write;
        let c = crate::login_resource_tests::context();
        let api = c.builtin.as_ref().unwrap().manifest.as_ref().unwrap()["apiVersion"].clone();
        let manifest = json!({"apiVersion":api,"address":"example.org/programs","version":"1.0.0",
            "implementations":{"server":{"command":["bin/server"],"implements":["#probe.v1"]}}});
        let documents = json!([
            {"apiVersion":api,"kind":"Operation","metadata":{"name":"probe.v1"},"spec":{}},
            {"apiVersion":api,"kind":"Type","metadata":{"name":"service.v1"},"spec":{
                "family":"Resource","machine":{"kinds":["computer"],"platforms":["linux/arm64","darwin/arm64"]},
                "requires":["#probe.v1"],"implementation":{"#probe.v1":"#server"}}}
        ]);
        for form in [
            "single",
            "per-platform",
            "dotted-per-platform",
            "missing-pair",
        ] {
            let mut manifest = manifest.clone();
            if form == "dotted-per-platform" {
                manifest["implementations"]["server"]["command"][0] = json!("./bin/server");
            }
            let mut tar = tar::Builder::new(Vec::new());
            let mut append = |path: &str, bytes: &[u8], mode| {
                let mut header = tar::Header::new_ustar();
                header.set_mode(mode);
                header.set_uid(0);
                header.set_gid(0);
                header.set_mtime(0);
                header.set_size(bytes.len() as u64);
                tar.append_data(&mut header, path, bytes).unwrap();
            };
            append(
                "conduit.json",
                &serde_json::to_vec(&manifest).unwrap(),
                0o644,
            );
            append(
                "contracts.json",
                &serde_json::to_vec(&documents).unwrap(),
                0o644,
            );
            if form == "single" {
                append("bin/server", b"program", 0o755);
            } else {
                append("platforms/linux/arm64/bin/server", b"linux", 0o755);
                if form != "missing-pair" {
                    append("platforms/darwin/arm64/bin/server", b"darwin", 0o755);
                }
            }
            let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            gzip.write_all(&tar.into_inner().unwrap()).unwrap();
            let bytes = gzip.finish().unwrap();
            let archive = ArchiveInput {
                name: form.into(),
                address: "example.org/programs".into(),
                version: "1.0.0".into(),
                digest: bytes_digest(&bytes),
                directory: Some("file:///installed/programs/".into()),
                completion: FetchCompletion::Complete { bytes },
            };
            let t = crate::step(
                &crate::State::default(),
                crate::Input::InstallArchive {
                    archive,
                    snapshots: vec![],
                    builtin: c.builtin.clone().unwrap(),
                },
                &c,
            )
            .unwrap();
            if form == "missing-pair" {
                assert_eq!(t.reply["accepted"], false);
                assert_eq!(t.reply["diagnostics"][0]["ruleId"], "MAN-013");
                assert!(t.state.installed_packages.is_empty());
                let text = t.reply["diagnostics"][0]["message"]["text"]
                    .as_str()
                    .unwrap();
                for word in [
                    "server",
                    "darwin/arm64",
                    "platforms/darwin/arm64/bin/server",
                ] {
                    assert!(text.contains(word));
                }
            } else {
                assert_eq!(t.reply["accepted"], true, "{}", t.reply);
                let program = &t.state.installed_packages[0].programs["server"];
                let expected = if form == "single" {
                    "bin/server"
                } else if form == "dotted-per-platform" {
                    "platforms/linux/arm64/./bin/server"
                } else {
                    "platforms/linux/arm64/bin/server"
                };
                assert_eq!(
                    program
                        .path("server", "local", Some("linux/arm64"))
                        .unwrap(),
                    expected
                );
            }
        }
    }

    const API: &str = "github.com/shrav-k/conduit/v0";
    const CORE: &str = "github.com/shrav-k/conduit/core";
    fn platform_project(listed: bool, mixed: bool) -> Project {
        let mut machine = json!({"kinds":["computer"]});
        if listed {
            machine["platforms"] = json!(["linux/arm64", "darwin/arm64"]);
        }
        let mut documents = vec![
            json!({"apiVersion":API,"kind":"Operation","metadata":{"name":"probe.v1"},"spec":{}}),
            json!({"apiVersion":API,"kind":"Type","metadata":{"name":"service.v1"},"spec":{"family":"Resource","machine":machine,"requires":["#probe.v1"],"implementation":{"#probe.v1":"#server"}}}),
        ];
        if mixed {
            let mut other = documents[1].clone();
            other["metadata"]["name"] = json!("portable.v1");
            other["spec"]["machine"]
                .as_object_mut()
                .unwrap()
                .remove("platforms");
            documents.push(other);
        }
        Project {
            manifest: Some(
                json!({"apiVersion":API,"address":"example.org/edges","version":"1.0.0","implementations":{"server":{"command":["bin/server"],"implements":["#probe.v1"]}}}),
            ),
            documents,
            directory: Some("file:///fixture/".into()),
        }
    }
    fn install_platform_project(listed: bool, mixed: bool, paired: bool) -> crate::Transition {
        use std::io::Write;
        let c = crate::login_resource_tests::context();
        let p = platform_project(listed, mixed);
        let mut tar = tar::Builder::new(Vec::new());
        let mut append = |name: &str, bytes: &[u8], mode| {
            let mut h = tar::Header::new_ustar();
            h.set_mode(mode);
            h.set_uid(0);
            h.set_gid(0);
            h.set_mtime(0);
            h.set_size(bytes.len() as u64);
            tar.append_data(&mut h, name, bytes).unwrap();
        };
        append(
            "conduit.json",
            &serde_json::to_vec(&p.manifest.unwrap()).unwrap(),
            0o644,
        );
        append(
            "contracts.json",
            &serde_json::to_vec(&p.documents).unwrap(),
            0o644,
        );
        if paired {
            append("platforms/linux/arm64/bin/server", b"test", 0o755);
            append("platforms/darwin/arm64/bin/server", b"test", 0o755);
        } else {
            append("bin/server", b"test", 0o755);
        }
        let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gzip.write_all(&tar.into_inner().unwrap()).unwrap();
        let bytes = gzip.finish().unwrap();
        let archive = ArchiveInput {
            name: "edge.tar.gz".into(),
            address: "example.org/edges".into(),
            version: "1.0.0".into(),
            digest: bytes_digest(&bytes),
            directory: Some("file:///fixture/".into()),
            completion: FetchCompletion::Complete { bytes },
        };
        crate::step(
            &crate::State::default(),
            crate::Input::InstallArchive {
                archive,
                snapshots: vec![],
                builtin: c.builtin.clone().unwrap(),
            },
            &c,
        )
        .unwrap()
    }
    #[test]
    fn optional_platforms_single_program_is_accepted() {
        let t = install_platform_project(false, false, false);
        assert_eq!(t.reply["accepted"], true, "{}", t.reply);
    }
    #[test]
    fn listed_platforms_single_program_is_accepted() {
        let t = install_platform_project(true, false, false);
        assert_eq!(t.reply["accepted"], true, "{}", t.reply);
    }
    #[test]
    fn per_pair_program_requires_type_platforms() {
        let t = install_platform_project(false, false, true);
        assert_eq!(t.reply["accepted"], false, "{}", t.reply);
        assert_eq!(t.reply["diagnostics"][0]["ruleId"], "MAN-013");
        let text = t.reply["diagnostics"][0]["message"]["text"]
            .as_str()
            .unwrap();
        assert!(
            text.contains("server")
                && text.contains("service.v1")
                && text.contains("lists no platforms")
        );
        assert!(t.state.installed_packages.is_empty());
    }
    #[test]
    fn mixed_platform_presence_preserves_man010() {
        let c = crate::login_resource_tests::context();
        let catalog = Catalog::new(c.builtin.unwrap(), vec![], CORE).unwrap();
        let reply = catalog
            .resolve(&platform_project(true, true))
            .unwrap()
            .reply;
        assert_eq!(reply["accepted"], false, "{}", reply);
        assert_eq!(reply["diagnostics"][0]["ruleId"], "MAN-010");
        let text = reply["diagnostics"][0]["message"]["text"].as_str().unwrap();
        assert!(
            text.contains("server") && text.contains("service.v1") && text.contains("portable.v1")
        );
    }

    #[test]
    fn pkg033_location_points_to_machine_kinds() {
        let c = crate::login_resource_tests::context();
        let catalog = Catalog::new(c.builtin.unwrap(), vec![], CORE).unwrap();
        let mut p = platform_project(true, false);
        p.documents[1]["spec"]["machine"]["kinds"] = json!(["sandbox"]);
        let reply = catalog.resolve(&p).unwrap().reply;
        assert_eq!(reply["diagnostics"][0]["ruleId"], "PKG-033");
        assert_eq!(
            reply["diagnostics"][0]["locations"][0]["logicalLocations"][0]["fullyQualifiedName"],
            "/objects/service.v1/spec/machine/kinds"
        );
    }

    #[test]
    fn archive_rejection_rule_is_independent_of_serialized_diagnostic() {
        let (state, _) = crate::explain::tests::fixture();
        let mut t = crate::explain::tests::transition(state);
        let mut fault = diagnostic("PKG-004", "invalid digest");
        fault.diagnostic.as_object_mut().unwrap().remove("ruleId");
        let rejection = reject(&mut t, vec![fault]);
        assert_eq!(rejection.reason, "invalid");
        assert_eq!(rejection.rule, "PKG-004");
        assert!(t.reply["diagnostics"][0].get("ruleId").is_none());
    }
}
