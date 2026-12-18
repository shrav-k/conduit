use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use flate2::read::GzDecoder;
use p256::ecdsa::{Signature, VerifyingKey, signature::Verifier};
use semver::Version;
use std::io::Read;

fn vectors() -> Vec<Value> {
    serde_json::from_str(include_str!("Fixtures/frames.json")).unwrap()
}

fn document(name: &str) -> Result<Value> {
    Ok(serde_json::from_slice(&fs::read(
        Path::new(ROOT).join(name),
    )?)?)
}

#[test]
fn schema_and_signatures() -> Result<()> {
    let manifest = document("conduit.yaml")?;
    let export = document("contracts.yaml")?;
    assert_eq!(
        manifest,
        json!({
            "apiVersion":"github.com/shrav-k/conduit/v0", "address":"example.org/conduit/signer-mac",
            "version":env!("CARGO_PKG_VERSION"), "exports":["confirmer-signer.v1"]
        })
    );
    assert_eq!(export["kind"], "Schema");
    assert_eq!(export["metadata"]["name"], manifest["exports"][0]);
    assert_eq!(export["apiVersion"], manifest["apiVersion"]);
    let schema = jsonschema::validator_for(&export["spec"])?;
    let rows = vectors();
    let decode = |v: &Value| B64.decode(v.as_str().unwrap()).unwrap();
    let key = VerifyingKey::from_sec1_bytes(&decode(&rows[0]["reply"]["publicKey"]))?;
    for row in &rows {
        for frame in [&row["request"], &row["reply"]] {
            assert!(schema.is_valid(frame));
            let mut extra = frame.clone();
            extra["path"] = json!("ignored");
            assert!(!schema.is_valid(&extra));
            for field in frame.as_object().unwrap().keys() {
                let mut missing = frame.clone();
                missing.as_object_mut().unwrap().remove(field);
                assert!(!schema.is_valid(&missing));
            }
        }
        let mut mixed = row["reply"].clone();
        mixed["error"] = json!("denied");
        assert!(!schema.is_valid(&mixed));
        if row["request"]["op"] == "sign" {
            let message = decode(&row["request"]["message"]);
            let der = decode(&row["reply"]["signature"]);
            let signature = Signature::from_der(&der)?;
            assert!(signature.to_der().as_bytes() == der);
            key.verify(&message, &signature)?;
            for other in &rows[1..] {
                if row != other {
                    assert!(
                        key.verify(&decode(&other["request"]["message"]), &signature)
                            .is_err()
                    );
                }
            }
        }
    }
    let a = decode(&rows[2]["request"]["message"]);
    let b = decode(&rows[3]["request"]["message"]);
    assert!(a.len() == b.len() && a.iter().zip(&b).filter(|(a, b)| a != b).count() == 1);
    Ok(())
}

// Acceptance witnesses only. The client owns the independent reviewed pin.
fn accepts(record: &Value, host: &str, binary: &[u8], hash: &str) -> bool {
    let host = Version::parse(host).unwrap();
    record["version"] == "0.2.0"
        && record["platform"] == "darwin/arm64"
        && record["entryPoint"] == ENTRY
        && record["sha256"] == digest(binary)
        && record["cdhash"] == hash
        && record["apiVersion"] == "github.com/shrav-k/conduit/v0"
        && record["provides"] == json!([CONTRACT])
        && record["requires"] == json!(["github.com/shrav-k/conduit/core#schema.v1"])
        && record["interfaces"] == json!({"purposes":["enroll-v1","answer-v1","console-v1"]})
        && record["conduit"]["minimum"] == MINIMUM
        && host >= Version::parse(MINIMUM).unwrap()
        && record["conduit"]["excludes"]
            .as_array()
            .is_some_and(|list| !list.contains(&json!(host.to_string())))
}

fn inspect(bytes: &[u8], pin: &str, binary: &[u8], record: &Value) -> Result<()> {
    ensure!(digest(bytes) == pin, "gzip digest");
    let mut archive = tar::Archive::new(GzDecoder::new(bytes));
    let mut entries = archive.entries()?;
    for name in MEMBERS {
        let mut item = entries.next().context("missing member")??;
        let header = item.header();
        ensure!(
            header.as_ustar().is_some()
                && header.entry_type().is_file()
                && header.uid()? == 0
                && header.gid()? == 0
                && header.mtime()? == 0
                && header.mode()? == if name == ENTRY { 0o755 } else { 0o644 }
                && item.path()?.as_ref() == Path::new(name),
            "unexpected member"
        );
        let mut data = Vec::new();
        item.read_to_end(&mut data)?;
        match name {
            ENTRY => ensure!(data == binary, "executable mismatch"),
            "release/compatibility.json" => ensure!(
                serde_json::from_slice::<Value>(&data)? == *record,
                "record mismatch"
            ),
            _ => ensure!(
                data == fs::read(Path::new(ROOT).join(name))?,
                "document mismatch"
            ),
        }
    }
    ensure!(entries.next().is_none(), "extra member");
    Ok(())
}

#[test]
fn verifier_rejects_other_cli_package_version() {
    let check = |field: &str| {
        let cli = format!(
            "[package]\nname = \"conduitd\"\n{field}\n[package.metadata.example]\nversion = \"0.1.0\"\n"
        );
        compatibility_for_manifests(b"fixture", &"1".repeat(40), "version: 0.1.0", &cli)
    };
    for field in [
        "version = \"0.0.9\"",
        "version = \"0.2.0\"",
        "",
        "version = 1",
        "version =",
    ] {
        assert!(check(field).is_err(), "accepted CLI field {field:?}");
    }
    assert!(check("version='0.1.0' # tested baseline").is_ok());
}

#[test]
fn verifier_rejects_other_core_version() {
    let check = |core: &str| {
        compatibility_for_manifests(
            b"fixture",
            &"1".repeat(40),
            core,
            "[package]\nversion='0.1.0'",
        )
    };
    for core in [
        "version: 0.1.0\n---\nversion: 0.0.9",
        "version: 0.1.0\nversion: 0.1.0",
        "version: 0.0.9\nversion: 0.1.0",
        "version: 0.2.0",
        "  version: 0.1.0",
        "",
    ] {
        assert!(check(core).is_err(), "accepted ambiguous or untested core");
    }
    assert!(check("version: 0.1.0\nmetadata:\n  version: 0.0.9").is_ok());
}

#[test]
fn artifact_and_compatibility() -> Result<()> {
    let binary = b"fixture";
    let hash = "1".repeat(40);
    let record = compatibility(binary, &hash)?;
    let mut gzip = archive(binary, &record)?;
    let pin = digest(&gzip);
    inspect(&gzip, &pin, binary, &record)?;
    gzip[9] ^= 1;
    assert!(inspect(&gzip, &pin, binary, &record).is_err());
    assert!(accepts(&record, MINIMUM, binary, &hash));
    assert!(!accepts(&record, "0.0.9", binary, &hash));
    assert!(!accepts(&record, MINIMUM, b"changed", &hash));
    assert!(!accepts(&record, MINIMUM, binary, "wrong"));
    for (path, value) in [
        ("/version", json!("0.1.0")),
        ("/platform", json!("darwin/amd64")),
        ("/apiVersion", json!("wrong/v1")),
        ("/provides/0", json!("wrong.v1")),
        ("/requires/0", json!("wrong.v1")),
        ("/interfaces/purposes", json!(["enroll-v1", "answer-v1"])),
        ("/interfaces/purposes/2", json!("request-v1")),
        ("/conduit/minimum", json!("0.0.1")),
        ("/conduit/minimum", Value::Null),
        ("/conduit/excludes", json!([MINIMUM])),
    ] {
        let mut altered = record.clone();
        *altered.pointer_mut(path).unwrap() = value;
        assert!(!accepts(&altered, MINIMUM, binary, &hash));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    // SwiftPM can share package-local state even with separate scratch paths.
    static SWIFT: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn failed_tool_reports_stderr() {
        let message = checked(Command::new("/bin/cat").arg("missing-signer-test-input"))
            .unwrap_err()
            .to_string();
        assert!(message.contains("missing-signer-test-input"));
    }

    use std::{
        os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
        path::PathBuf,
        process::{Child, Stdio},
        thread::sleep,
        time::Duration,
    };

    fn scratch(prefix: &str) -> Result<tempfile::TempDir> {
        let private = fs::Permissions::from_mode(0o700);
        let dir = tempfile::Builder::new()
            .prefix(prefix)
            .permissions(private.clone())
            .tempdir()?;
        fs::set_permissions(dir.path(), private)?;
        Ok(dir)
    }

    fn isolated(path: &Path) -> Result<()> {
        fs::DirBuilder::new().mode(0o700).create(path)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
        Ok(())
    }

    fn links(dir: &Path, file: &Path) -> Result<String> {
        checked(tool(dir, "/usr/bin/xcrun").args(["otool", "-L"]).arg(file))
    }

    fn fake_suite(dir: &Path) -> Result<PathBuf> {
        let log = checked(&mut swift(dir, "test")).context("Swift fake suite")?;
        let summary = log
            .lines()
            .find(|line| line.contains("Test run with ") && line.contains(" passed"))
            .context("Swift test count missing")?;
        let number = summary
            .split("Test run with ")
            .nth(1)
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .parse::<usize>()?;
        ensure!(
            number > 0 && !log.contains("fake-device-only"),
            "Missing Swift tests or disclosure"
        );
        writeln!(std::io::stdout().lock(), "{summary}")?;
        let debug = dir.join("scratch/out/Products/Debug");
        let driver = dir.join("pipe-fixture");
        checked(
            tool(dir, "/usr/bin/xcrun")
                .args(["swiftc", "-swift-version", "6", "-target", TRIPLE, "-I"])
                .arg(&debug)
                .arg(debug.join("SignerCore.o"))
                .args(["Tests/Pipe.swift", "-o"])
                .arg(&driver),
        )?;
        for file in [
            &driver,
            &debug.join("SignerTests.xctest/Contents/MacOS/SignerTests"),
        ] {
            let deps = links(dir, file)?;
            assert!(
                !deps.contains("LocalAuthentication")
                    && !deps.contains("CryptoKit")
                    && !deps.contains("CryptoTokenKit")
            );
        }
        Ok(driver)
    }

    struct Fixture {
        driver: PathBuf,
        store: PathBuf,
        trace: PathBuf,
    }

    fn frame(value: &Value) -> Vec<u8> {
        format!("{value}\n").into_bytes()
    }

    impl Fixture {
        fn new(dir: &Path, driver: &Path) -> Result<Self> {
            let store = dir.join("store");
            isolated(&store)?;
            Ok(Self {
                driver: driver.into(),
                store,
                trace: dir.join("events"),
            })
        }

        fn start(&self, mode: &str) -> Result<Child> {
            let trace = fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&self.trace)?;
            trace.set_permissions(fs::Permissions::from_mode(0o600))?;
            Ok(Command::new(&self.driver)
                .env_clear()
                .current_dir(&self.store)
                .arg(mode)
                .arg(Path::new(ROOT).join("Tests/Fixtures/frames.json"))
                .arg(&self.trace)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()?)
        }

        fn exchange(&self, input: &[u8], mode: &str, expected: &[u8], events: &str) -> Result<()> {
            let mut child = self.start(mode)?;
            child.stdin.take().unwrap().write_all(input)?;
            let output = child.wait_with_output()?;
            ensure!(
                output.status.success() != expected.is_empty()
                    && output.stdout == expected
                    && output.stderr.is_empty(),
                "Unexpected pipe output for {mode} ({})",
                output.status
            );
            ensure!(
                fs::read_to_string(&self.trace)? == events,
                "Wrong provider sequence for {mode}"
            );
            Ok(())
        }

        fn interruption(&self, mode: &str, input: &[u8]) -> Result<()> {
            let mut child = self.start(mode)?;
            child.stdin.take().unwrap().write_all(input)?;
            if mode == "hold" {
                for _ in 0..400 {
                    if fs::read(&self.trace)? == b"PARS" {
                        break;
                    }
                    sleep(Duration::from_millis(10));
                }
                ensure!(
                    fs::read(&self.trace)? == b"PARS",
                    "Simulated prompt never started"
                );
                // This is our own live, unreaped test driver.
                checked(
                    Command::new("/bin/kill")
                        .env_clear()
                        .args(["-TERM", &child.id().to_string()]),
                )?;
            }
            let out = child.wait_with_output()?;
            ensure!(
                out.status.success() == (mode == "orphan")
                    && out.stderr.is_empty()
                    && out.stdout.is_empty()
                    && fs::read(&self.trace)? == b"PARSI",
                "Interrupted {mode} must invalidate and release nothing"
            );
            Ok(())
        }
    }

    fn refusal(row: &Value, code: &str) -> Value {
        let mut result = row["reply"].clone();
        result.as_object_mut().unwrap().remove("signature");
        result.as_object_mut().unwrap().remove("publicKey");
        result["error"] = json!(code);
        result
    }

    fn pipe_tests(f: &Fixture) -> Result<()> {
        let rows = vectors();
        let create = frame(&rows[0]["request"]);
        let sign = frame(&rows[2]["request"]);
        let schema = jsonschema::validator_for(&document("contracts.yaml")?["spec"])?;
        let mut bad = vec![
            b"not-json\n".to_vec(),
            [&create[..], &create].concat(),
            create[..create.len() - 1].to_vec(),
            [create.as_slice(), b"x"].concat(),
            vec![b'x'; 65537],
        ];
        bad.push([b"{\"op\":\"create\",".as_slice(), &create[1..]].concat());
        for (field, value) in [
            ("slot", "../outside"),
            ("contract", "confirmer-signer.v2"),
            ("id", "BAD"),
            ("algorithm", "none"),
            ("prompt", "DisclosureMarker"),
            ("op", "delete"),
            ("publicKey", "BA=="),
            ("message", "AQ=="),
        ] {
            let mut req = rows[2]["request"].clone();
            req[field] = json!(value);
            bad.push(frame(&req));
        }
        for message in [
            br#"["request-v1",{}]"#.as_slice(),
            br#"["act-v1",{}]"#,
            br#"["console-v1", {}]"#,
            br#"["console-v2",{}]"#,
            br#"["console-v1",{"transactionId":"t}]"#,
            br#"["enroll-v1",{"subject":"t}]"#,
            br#"["answer-v1",{"client":"t}]"#,
            &[0; 32],
            b"[\"answer-v1\",{\xff}]",
            b" [\"answer-v1\",{}]",
            b"[\"answer-v1\",{}]\n",
        ] {
            let mut req = rows[2]["request"].clone();
            req["message"] = json!(B64.encode(message));
            bad.push(frame(&req));
        }
        for input in bad {
            f.exchange(&input, "bad", &[], "")?;
        }
        assert_eq!(fs::read_dir(&f.store)?.count(), 0);

        let mut first = f.start("ok")?;
        first.stdin.as_mut().unwrap().write_all(&create)?;
        sleep(Duration::from_millis(80));
        assert!(fs::read(&f.trace)?.is_empty());
        drop(first.stdin.take());
        let out = first.wait_with_output()?;
        assert!(
            out.status.success() && out.stdout == frame(&rows[0]["reply"]) && out.stderr.is_empty()
        );
        assert!(fs::read(&f.trace)? == b"PC");
        for row in &rows[1..] {
            f.exchange(
                &frame(&row["request"]),
                "ok",
                &frame(&row["reply"]),
                if row == &rows[1] { "PERSI" } else { "PARSI" },
            )?;
        }
        for code in ["cancelled", "denied", "no-session", "unavailable"] {
            let error = refusal(&rows[2], code);
            assert!(schema.is_valid(&error));
            f.exchange(&sign, code, &frame(&error), "PARSI")?;
        }
        f.interruption("hold", &sign)?;
        f.interruption("orphan", &sign)?;

        let path = fs::read_dir(&f.store)?.next().unwrap()?.path();
        assert!(fs::read(&path)? == b"fake-device-only" && fs::read_dir(&f.store)?.count() == 1);
        let mut other = rows[2]["request"].clone();
        let slot = "a".repeat(32);
        other["slot"] = json!(slot);
        f.exchange(
            &frame(&other),
            "ok",
            &frame(&refusal(&rows[2], "missing")),
            "P",
        )?;
        let copy = f.store.join(format!("{slot}.se-key"));
        fs::copy(&path, &copy)?;
        let mut point = B64.decode(other["publicKey"].as_str().unwrap())?;
        // The opposite point on the curve has the same x and the negated y.
        let key = VerifyingKey::from_sec1_bytes(&point)?;
        use p256::elliptic_curve::sec1::ToEncodedPoint;
        point = (-*key.as_affine())
            .to_encoded_point(false)
            .as_bytes()
            .to_vec();
        other["publicKey"] = json!(B64.encode(point));
        f.exchange(
            &frame(&other),
            "ok",
            &frame(&refusal(&rows[2], "key-mismatch")),
            "PARI",
        )?;
        fs::write(&path, b"foreign-device")?;
        f.exchange(
            &sign,
            "ok",
            &frame(&refusal(&rows[2], "invalidated")),
            "PARI",
        )?;
        assert!(fs::read(path)? == b"foreign-device");
        Ok(())
    }

    #[test]
    fn swift_and_pipe() -> Result<()> {
        let _guard = SWIFT.lock().unwrap_or_else(|e| e.into_inner());
        let root = scratch("pipe-")?;
        let dir = root.path();
        let driver = fake_suite(dir)?;
        pipe_tests(&Fixture::new(dir, &driver)?)?;
        let rows = vectors();
        let create = frame(&rows[0]["request"]);
        let race = scratch("race-")?;
        let f = Fixture::new(race.path(), &driver)?;
        let mut one = f.start("race")?;
        let mut two = f.start("race")?;
        for child in [&mut one, &mut two] {
            child.stdin.as_mut().unwrap().write_all(&create)?;
        }
        drop(one.stdin.take());
        drop(two.stdin.take());
        let mut wins = 0;
        for child in [one, two] {
            let out = child.wait_with_output()?;
            assert!(out.status.success() && out.stderr.is_empty());
            if out.stdout == frame(&rows[0]["reply"]) {
                wins += 1;
            } else {
                assert!(
                    ["exists", "uncertain"]
                        .iter()
                        .any(|code| out.stdout == frame(&refusal(&rows[0], code)))
                );
            }
        }
        assert_eq!(wins, 1);
        assert_eq!(
            fs::read(&f.trace)?.iter().filter(|&&c| c == b'C').count(),
            1
        );
        let lost = scratch("lost-")?;
        let f = Fixture::new(lost.path(), &driver)?;
        let mut child = f.start("lost")?;
        drop(child.stdout.take());
        child.stdin.take().unwrap().write_all(&create)?;
        let out = child.wait_with_output()?;
        assert!(!out.status.success() && out.stderr.is_empty());
        f.exchange(&create, "ok", &frame(&refusal(&rows[0], "exists")), "P")?;
        f.exchange(
            &frame(&rows[1]["request"]),
            "ok",
            &frame(&rows[1]["reply"]),
            "PERSI",
        )?;
        Ok(())
    }

    #[test]
    fn reproducible_release() -> Result<()> {
        let _guard = SWIFT.lock().unwrap_or_else(|e| e.into_inner());
        let a = scratch("build-")?;
        let b = scratch("rebuild-")?;
        versions(a.path())?;
        let (binary, record) = build(a.path())?;
        let (again, other) = build(b.path())?;
        let bytes = archive(&binary, &record)?;
        ensure!(
            binary == again && record == other && bytes == archive(&again, &other)?,
            "Release bytes differ"
        );
        println!(
            "{} {} {}",
            digest(&bytes),
            digest(&binary),
            record["cdhash"]
        );
        inspect(&bytes, &digest(&bytes), &binary, &record)?;
        let text = String::from_utf8_lossy(&binary);
        for marker in [
            ROOT,
            "/Users/",
            a.path().to_str().unwrap(),
            b.path().to_str().unwrap(),
            "RecordingFake",
            "TestSession",
            "fake-device-only",
            "DisclosureMarker",
        ] {
            assert!(!text.contains(marker));
        }
        let executable = a.path().join("scratch/release/signer-mac");
        let deps = links(a.path(), &executable)?;
        assert!(deps.contains("LocalAuthentication") && deps.contains("CryptoKit"));
        // The archived bytes equal this signed image. Empty stdin is the only
        // production probe. It cannot name a slot, operation or message.
        let empty = a.path().join("empty");
        isolated(&empty)?;
        let out = Command::new(executable)
            .env_clear()
            .current_dir(&empty)
            .stdin(Stdio::null())
            .output()?;
        assert!(out.status.code() == Some(1) && out.stderr.is_empty() && out.stdout.is_empty());
        assert_eq!(fs::read_dir(empty)?.count(), 0);
        Ok(())
    }
}
