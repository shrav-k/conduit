//! Acceptance only, never linked into the installed client. The release
//! statement and independent comparison precede this check.
use super::*;
use conduit_loader::{Specification, read_archive_files};
use flate2::read::GzDecoder;
use semver::Version;
use std::io::Read;

const MEMBERS: [&str; 5] = [
    "conduit.yaml",
    "contracts.yaml",
    "README.md",
    "release/compatibility.json",
    "bin/signer-mac",
];
const ADDRESS: &str = "example.org/conduit/signer-mac";
const VERSION: &str = "0.2.0";

fn compatibility(spec: &Specification, v: &Value, binary_hash: &str) -> Result<()> {
    let host = Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
    use Error::Compatibility;
    let minimum = v["conduit"]["minimum"]
        .as_str()
        .and_then(|s| Version::parse(s).ok())
        .ok_or(Compatibility(
            "Invalid Conduit minimum version. Restore the reviewed compatibility record.",
        ))?;
    if minimum > host {
        return Err(Compatibility(concat!(
            "Conduit ",
            env!("CARGO_PKG_VERSION"),
            " is below the signer minimum. Upgrade the client."
        )));
    }
    for value in v["conduit"]["excludes"].as_array().ok_or(Compatibility(
        "Missing Conduit version exclusions. Restore the reviewed compatibility record.",
    ))? {
        let excluded = value
            .as_str()
            .and_then(|s| Version::parse(s).ok())
            .ok_or(Compatibility(
                "Invalid excluded Conduit version. Restore the reviewed compatibility record.",
            ))?;
        if excluded == host {
            return Err(Compatibility(concat!(
                "Conduit ",
                env!("CARGO_PKG_VERSION"),
                " is excluded. Install a supported client version."
            )));
        }
    }
    for (matches, remedy) in [
        (
            v["apiVersion"] == spec.names().api_version,
            "Wrong apiVersion. Install the Conduit v0 package.",
        ),
        (
            v["version"] == VERSION,
            "Wrong signer version. Install signer-mac 0.2.0.",
        ),
        (
            v["platform"] == "darwin/arm64",
            "Wrong platform. Install the darwin/arm64 signer.",
        ),
        (
            v["minimumMacOS"] == "26.0",
            "Wrong OS minimum. Install the release for macOS 26.0.",
        ),
        (
            v["entryPoint"] == MEMBERS[4],
            "Wrong entry point. Restore bin/signer-mac.",
        ),
        (
            v["provides"] == json!([format!("{ADDRESS}#{}", signer::CONTRACT)]),
            "Missing signer contract. Install signer-mac 0.2.0 providing confirmer-signer.v1.",
        ),
        (
            v["requires"] == json!([format!("{}#schema.v1", spec.names().core_package)])
                && spec.contract("schema.v1").is_some(),
            "Schema contract mismatch. Restore the package and core with schema.v1.",
        ),
        (
            v["interfaces"] == json!({"purposes":["enroll-v1","answer-v1","console-v1"]}),
            "Purpose revision mismatch. Install the signer for enroll-v1, answer-v1 and console-v1.",
        ),
    ] {
        if !matches {
            return Err(Compatibility(remedy));
        }
    }
    if v["cdhash"] != macos::CDHASH
        || binary_hash != macos::EXECUTABLE
        || v["sha256"] != format!("sha256:{binary_hash}")
    {
        return Err(Error::Pin);
    }
    Ok(())
}

fn documents(spec: &Specification, files: &[(String, Vec<u8>)]) -> Result<()> {
    let project = read_archive_files(files, spec).map_err(|_| Error::Contract)?;
    let manifest = project.manifest.ok_or(Error::Contract)?.root.to_json();
    if manifest
        != json!({"apiVersion":spec.names().api_version,"address":ADDRESS,"version":VERSION,"exports":[signer::CONTRACT]})
        || project.documents.len() != 1
    {
        return Err(Error::Contract);
    }
    let contract = project.documents[0].root.to_json();
    if contract["kind"] != "Schema" || contract["metadata"]["name"] != signer::CONTRACT {
        return Err(Error::Contract);
    }
    let schema = conduit_loader::compile(&contract["spec"]).map_err(|_| Error::Contract)?;
    let rows: Value = serde_json::from_str(include_str!(
        "../../../../../packages/signer-mac/Tests/Fixtures/frames.json"
    ))
    .unwrap();
    for row in rows.as_array().unwrap() {
        let request = &row["request"];
        if !schema.is_valid(request) || !schema.is_valid(&row["reply"]) {
            return Err(Error::Contract);
        }
        let data = request["message"].as_str().map(|s| B64.decode(s).unwrap());
        signer::reply(&signer::line(&row["reply"])?, request, data.as_deref())?;
    }
    Ok(())
}

fn accept(spec: &Specification, bytes: &[u8]) -> Result<Vec<u8>> {
    if challenge::hash(bytes) != macos::ARCHIVE {
        return Err(Error::Pin);
    }
    let mut archive = tar::Archive::new(GzDecoder::new(bytes));
    let mut files = Vec::new();
    let entries = archive.entries().map_err(|_| Error::Contract)?;
    for entry in entries.raw(true) {
        let mut entry = entry.map_err(|_| Error::Contract)?;
        let name = MEMBERS.get(files.len()).ok_or(Error::Contract)?;
        let header = entry.header();
        if !header.entry_type().is_file()
            || header.as_ustar().is_none()
            || entry.path_bytes() != name.as_bytes()
            || entry.size() > 16 * 1024 * 1024
            || header.mode().ok() != Some(if *name == MEMBERS[4] { 0o755 } else { 0o644 })
        {
            return Err(Error::Contract);
        }
        let mut data = Vec::new();
        entry.read_to_end(&mut data).map_err(|_| Error::Contract)?;
        files.push((name.to_string(), data));
    }
    if files.len() != 5 {
        return Err(Error::Contract);
    }
    documents(spec, &files[..2])?;
    let (_, binary) = files.pop().unwrap();
    let record = serde_json::from_slice(&files[3].1).map_err(|_| Error::Contract)?;
    compatibility(spec, &record, &challenge::hash(&binary))?;
    Ok(binary)
}

#[test]
fn release_contract_and_pins() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let spec = Specification::read(&repo.join("spec")).unwrap();
    let docs: Vec<_> = [
        "packages/signer-mac/conduit.yaml",
        "packages/signer-mac/contracts.yaml",
    ]
    .into_iter()
    .zip(MEMBERS)
    .map(|(path, name)| (name.to_owned(), fs::read(repo.join(path)).unwrap()))
    .collect();
    documents(&spec, &docs).unwrap();
    let record = json!({"conduit":{"minimum":"0.1.0","excludes":[]},"apiVersion":spec.names().api_version,
        "version":VERSION,"platform":"darwin/arm64","minimumMacOS":"26.0","entryPoint":MEMBERS[4],
        "provides":[format!("{ADDRESS}#{}",signer::CONTRACT)],"requires":[format!("{}#schema.v1",spec.names().core_package)],
        "interfaces":{"purposes":["enroll-v1","answer-v1","console-v1"]},"cdhash":macos::CDHASH,"sha256":format!("sha256:{}",macos::EXECUTABLE)});
    compatibility(&spec, &record, macos::EXECUTABLE).unwrap();
    for (path, value) in [
        ("/version", json!("0.1.0")),
        ("/apiVersion", json!("v1")),
        ("/minimumMacOS", json!("27.0")),
        ("/entryPoint", json!("bin/unknown")),
        ("/platform", json!("linux/arm64")),
        (
            "/provides/0",
            json!("example.org/conduit/signer-mac#confirmer-signer.v2"),
        ),
        ("/requires", json!([])),
        ("/interfaces/purposes", json!(["enroll-v1", "answer-v1"])),
        (
            "/interfaces/purposes",
            json!(["enroll-v1", "answer-v1", "request-v1"]),
        ),
        ("/conduit/minimum", json!("1.0.0")),
        ("/conduit/excludes", json!(["0.1.0"])),
        ("/sha256", json!("wrong")),
        ("/cdhash", json!("wrong")),
    ] {
        let mut wrong = record.clone();
        *wrong.pointer_mut(path).unwrap() = value;
        let refusal = compatibility(&spec, &wrong, macos::EXECUTABLE).unwrap_err();
        let cause = match path {
            "/version" => "signer-mac 0.2.0",
            "/apiVersion" => "apiVersion",
            "/minimumMacOS" => "macOS 26.0",
            "/entryPoint" => "bin/signer-mac",
            "/platform" => "darwin/arm64",
            "/provides/0" => "confirmer-signer.v1",
            "/requires" => "schema.v1",
            "/interfaces/purposes" => "console-v1",
            "/conduit/minimum" => "below",
            "/conduit/excludes" => "excluded",
            _ => {
                assert_eq!(refusal, Error::Pin);
                continue;
            }
        };
        assert!(matches!(refusal, Error::Compatibility(s) if s.contains(cause)));
    }
    assert_eq!(compatibility(&spec, &record, "wrong"), Err(Error::Pin));
    assert_eq!(accept(&spec, b"other release").err(), Some(Error::Pin));

    // At release acceptance the builder supplies the retained gzip as test data.
    // The input cannot select a pin or change the installation used by the client.
    if let Some(input) = option_env!("V18K_RETAINED_SIGNER_ARCHIVE") {
        let binary = accept(&spec, &fs::read(input).unwrap()).unwrap();
        let tmp = scratch();
        let s = client(&tmp);
        let file = s.root.join("bin/signer-mac");
        fs::write(&file, binary).unwrap();
        fs::set_permissions(file, fs::Permissions::from_mode(0o700)).unwrap();
        let store = s.store().unwrap();
        // Empty input only. An accepted create would touch real hardware.
        assert_eq!(
            s.launch(&store, b"", &s.guard(i64::MAX, &|| true)).err(),
            Some(Error::Child)
        );
        assert_eq!(fs::read_dir(s.root.join("slots")).unwrap().count(), 0);
        println!("Verified retained signer and empty-frame refusal");
    }
}
