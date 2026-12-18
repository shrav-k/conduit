//! End-to-end pipe and running-image checks. Positive frames only to SignerCore's fake.
use super::*;
use macos::Image;
use std::process::Command;

fn tool(command: &mut Command) -> String {
    let o = command
        .output()
        .unwrap_or_else(|e| panic!("cannot run {:?} ({e})", command.get_program()));
    assert!(
        o.status.success(),
        "{:?} failed ({})\n{}",
        command.get_program(),
        o.status,
        String::from_utf8_lossy(&o.stderr)
    );
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}
#[test]
#[should_panic(expected = "missing-confirmer-child-input")]
fn reports_tool_stderr() {
    tool(Command::new("/bin/cat").arg("missing-confirmer-child-input"));
}

fn fingerprint(file: &Path) -> (String, String) {
    let description = tool(
        Command::new("/usr/bin/codesign")
            .args(["-d", "--verbose=4"])
            .arg(file),
    );
    let code = description
        .lines()
        .find_map(|l| l.strip_prefix("CDHash="))
        .unwrap();
    (challenge::hash(&fs::read(file).unwrap()), code.into())
}

pub(super) struct Driver {
    sha: String,
    cdhash: String,
}
impl Driver {
    fn install(root: &Path) -> Self {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let sources = repo.join("packages/signer-mac/Sources/SignerCore");
        let compiler = || {
            let mut c = Command::new("/usr/bin/xcrun");
            c.env_clear()
                .env("HOME", root)
                .env("TMPDIR", root)
                .current_dir(root)
                .args([
                    "swiftc",
                    "-swift-version",
                    "6",
                    "-target",
                    "arm64-apple-macosx26.0",
                    "-module-cache-path",
                ])
                .arg(root.join("cache"));
            c
        };
        let obj = root.join("SignerCore.o");
        let binary = root.join("bin/signer-mac");
        let mut core = compiler();
        core.args(["-emit-module", "-emit-module-path"])
            .arg(root.join("SignerCore.swiftmodule"))
            .args([
                "-emit-object",
                "-whole-module-optimization",
                "-module-name",
                "SignerCore",
            ]);
        for file in ["Frame", "NativeFailure", "Pipe", "Provider", "Store"] {
            core.arg(sources.join(format!("{file}.swift")));
        }
        tool(core.arg("-o").arg(&obj));
        tool(
            compiler()
                .arg("-I")
                .arg(root)
                .arg(obj)
                .arg(repo.join("packages/signer-mac/Tests/Pipe.swift"))
                .arg("-o")
                .arg(&binary),
        );
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
        let deps = tool(
            Command::new("/usr/bin/xcrun")
                .args(["otool", "-L"])
                .arg(&binary),
        );
        assert!(
            !deps.contains("LocalAuthentication")
                && !deps.contains("CryptoKit")
                && !deps.contains("CryptoTokenKit")
        );
        let (sha, cdhash) = fingerprint(&binary);
        Self { sha, cdhash }
    }
    fn image(&self) -> Image<'_> {
        Image {
            sha: &self.sha,
            cdhash: &self.cdhash,
            args: &[],
            after_hash: None,
        }
    }
    pub(super) fn exchange(
        &self,
        s: &Client,
        store: &Store,
        frame: &[u8],
        g: &Guard<'_>,
        mode: &str,
    ) -> Result<Zeroizing<Vec<u8>>> {
        let mut image = self.image();
        let vectors = s.root.join("vectors.json");
        let trace = s.root.join("trace");
        let args = [mode, vectors.to_str().unwrap(), trace.to_str().unwrap()];
        image.args = &args;
        macos::run(store, frame, g, image)
    }
}

fn vectors() -> Value {
    let mut rows = json!([{"request":{},"reply":{"publicKey":point()}}]);
    for v in [ENROLL, ANSWER] {
        let m = bytes(v);
        let high = high_s(key().sign(m));
        rows.as_array_mut().unwrap().push(json!({"request":{"message":B64.encode(m)},"reply":{"signature":B64.encode(high.to_der())}}));
    }
    rows
}

#[test]
fn console_vectors_through_swift() {
    let tmp = scratch();
    let mut s = client(&tmp);
    s.identity.controller = "installation-console".into();
    s.identity.interface = "id-5".into();
    s.fake.as_mut().unwrap().driver = Some(Driver::install(&s.root));
    let index: Value =
        serde_json::from_str(include_str!("../../../../vectors/client/console.json")).unwrap();
    assert_eq!(index.as_array().unwrap().len(), CONSOLE_CASES.len());
    for ((kind, signed), row) in CONSOLE_CASES.into_iter().zip(index.as_array().unwrap()) {
        let raw = signed.strip_suffix('\n').unwrap().as_bytes();
        let payload = payload(signed);
        let terms = &row["terms"];
        let public = payload["publicKey"].as_str().unwrap();
        let challenge = ConsoleChallenge {
            transaction: kind,
            transaction_id: payload["transactionId"].as_str().unwrap(),
            epoch: 1,
            key_id: payload["keyId"].as_str().unwrap(),
            nonce: payload["nonce"].as_str().unwrap(),
            expires: "2030-01-01T00:01:00Z",
        };
        assert_eq!(challenge::hash(raw), row["sha256"]);
        // The driver can only return the vector's signature on an exact match.
        let vectors = json!([
            {"request":{},"reply":{"publicKey":public}},
            {"request":{"message":B64.encode(raw)},"reply":{"signature":row["signature"]}},
        ]);
        fs::write(
            s.root.join("vectors.json"),
            serde_json::to_vec(&vectors).unwrap(),
        )
        .unwrap();
        if kind != ConsoleKind::RecoveryAdmission {
            s.create(challenge.transaction_id, &|| true).unwrap();
        }
        let mut displayed = false;
        let proof = s
            .console(ConsoleTransaction {
                challenge,
                terms,
                signing_bytes: raw,
                show: &mut |d| {
                    assert!(!displayed);
                    assert_eq!(d.terms, terms);
                    assert_eq!(d.controller, s.identity.controller);
                    assert_eq!(d.interface, s.identity.interface);
                    assert_eq!(d.public_key, public);
                    assert!(d.challenge.transaction == kind);
                    assert_eq!(d.challenge.expires, challenge.expires);
                    displayed = true;
                    true
                },
                current: &|| true,
            })
            .unwrap();
        assert!(displayed);
        let (fields, key, bytes) = proof.evidence();
        assert_eq!(bytes, raw);
        assert_eq!(key, public);
        let mut expected = payload;
        expected["signature"] = row["signature"].clone();
        assert_eq!(fields, &expected);
    }
    assert_eq!(
        fs::read_to_string(s.root.join("trace")).unwrap(),
        "PCPTRSIPCPTRSIPTRSI"
    );
}

#[test]
fn verified_swift_driver_and_swapped_image() {
    let tmp = scratch();
    let mut s = client(&tmp);
    let root = s.root.clone();
    let binary = root.join("bin/signer-mac");
    let driver = Driver::install(&root);
    fs::write(
        root.join("vectors.json"),
        serde_json::to_vec(&vectors()).unwrap(),
    )
    .unwrap();
    let store = s.store().unwrap();
    let guard = s.guard(i64::MAX, &|| true);
    // The production pin rejects this test image, even for empty input.
    assert_eq!(
        s.launch(&store, b"", &guard),
        Err(Error::SignerPin(binary.clone()))
    );
    let mut wrong = driver.image();
    wrong.cdhash = macos::CDHASH;
    assert_eq!(macos::run(&store, b"", &guard, wrong), Err(Error::Image));
    assert!(!root.join("trace").exists());
    drop(store);
    s.fake.as_mut().unwrap().driver = Some(driver);
    let backup = root.join("driver");
    fs::rename(&binary, &backup).unwrap();
    assert_eq!(
        s.create("pending", &|| true).err(),
        Some(Error::MissingSigner(binary.clone()))
    );
    symlink(&backup, &binary).unwrap();
    assert_file_refusal(
        s.create("pending", &|| true).err().unwrap(),
        &binary,
        "Symlink",
    );
    fs::remove_file(&binary).unwrap();
    fs::write(&binary, b"wrong image").unwrap();
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(
        s.create("pending", &|| true).err(),
        Some(Error::SignerPin(binary.clone()))
    );
    fs::rename(&backup, &binary).unwrap();
    let driver = s.fake.as_mut().unwrap().driver.as_mut().unwrap();
    let original = std::mem::replace(&mut driver.cdhash, macos::CDHASH.into());
    assert_eq!(s.create("pending", &|| true).err(), Some(Error::Image));
    s.fake.as_mut().unwrap().driver.as_mut().unwrap().cdhash = original;
    assert_eq!(s.pending("pending").err(), Some(Error::Missing));
    assert!(!root.join("trace").exists());
    let c = s.create("pending", &|| true).unwrap();
    let e: Enrollment = serde_json::from_value(payload(ENROLL)).unwrap();
    let proof = s
        .possess("pending", &serde_json::to_vec(&e).unwrap(), &e, &|| true)
        .unwrap();
    assert!(proof.canonical == bytes(ENROLL));
    s.bind(receipt(&s.identity, &c)).unwrap();
    let a = confirm(&s, Decision::Approve, &|| true).unwrap();
    let high =
        Signature::from_der(&B64.decode(a.fields["signature"].as_str().unwrap()).unwrap()).unwrap();
    assert!(high.normalize_s().is_some());
    let vk = *key().verifying_key();
    assert!(vk.verify(bytes(ANSWER), &high).is_ok());
    let b = ACT.replace("target-a", "target-b");
    let answer_b = ANSWER.replace(&challenge::hash(bytes(ACT)), &challenge::hash(bytes(&b)));
    assert!(vk.verify(bytes(&answer_b), &high).is_err());
    let trace = root.join("trace");
    assert_eq!(fs::read_to_string(&trace).unwrap(), "PCPERSIPARSI");
    // A missing slot stops in Swift before it makes a signing context.
    let mut absent = s.enrolled("key-a").unwrap().0;
    absent.slot = signer::random().unwrap();
    let act = payload(ACT);
    let challenge = challenge();
    let message = pending(&s.identity, &challenge, &point(), &act)
        .answer(Decision::Approve, 1_893_456_060_000)
        .unwrap();
    assert_eq!(
        s.exchange(
            &s.store().unwrap(),
            &absent,
            Some(&message),
            &s.guard(message.expires, &|| true)
        )
        .err(),
        Some(Error::Missing)
    );
    let slots = root.join("slots");
    fs::set_permissions(&slots, fs::Permissions::from_mode(0o755)).unwrap();
    assert_directory_refusal(
        confirm(&s, Decision::Approve, &|| true).err().unwrap(),
        &slots,
        "0700",
    );
    fs::set_permissions(&slots, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(fs::read_to_string(&trace).unwrap(), "PCPERSIPARSIP");
    let mut changed = vectors();
    let different = SigningKey::from_slice(&[2; 32]).unwrap();
    changed[0]["reply"]["publicKey"] =
        json!(B64.encode(different.verifying_key().to_encoded_point(false).as_bytes()));
    let rows = root.join("vectors.json");
    fs::write(&rows, serde_json::to_vec(&changed).unwrap()).unwrap();
    assert_eq!(
        confirm(&s, Decision::Approve, &|| true).err(),
        Some(Error::KeyMismatch)
    );
    assert!(fs::read_to_string(&trace).unwrap().ends_with("PARI"));
    fs::write(&rows, serde_json::to_vec(&vectors()).unwrap()).unwrap();
    let fake = s.fake.as_mut().unwrap();
    fake.fault.set("hold");
    fake.timeout = Duration::from_millis(500);
    assert_eq!(
        confirm(&s, Decision::Approve, &|| true).err(),
        Some(Error::Timeout)
    );
    assert!(fs::read_to_string(&trace).unwrap().ends_with("PARSI"));
    s.fake.as_mut().unwrap().timeout = Duration::from_secs(8);
    let before = fs::metadata(&trace).unwrap().len();
    assert_eq!(
        confirm(&s, Decision::Approve, &|| fs::metadata(&trace)
            .unwrap()
            .len()
            < before + 4)
        .err(),
        Some(Error::Changed)
    );
    assert_eq!(fs::metadata(&trace).unwrap().len(), before + 5);
    let driver = s.fake.as_ref().unwrap().driver.as_ref().unwrap();
    let store = s.store().unwrap();
    let binary = root.join("bin/signer-mac");
    let other = root.join("alternate");
    // The replacement must never execute under the original image's pin.
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/confirmer/child.rs");
    tool(
        Command::new("rustc")
            .env("TMPDIR", &root)
            .arg(source)
            .arg("-o")
            .arg(&other),
    );
    fs::set_permissions(&other, fs::Permissions::from_mode(0o700)).unwrap();
    let (sha, cdhash) = fingerprint(&other);
    assert_ne!(cdhash, driver.cdhash);
    let swap = || fs::rename(&other, &binary).unwrap();
    let mut image = driver.image();
    image.after_hash = Some(&swap);
    let guard = s.guard(i64::MAX, &|| true);
    assert_eq!(
        macos::run(&store, b"test", &guard, image),
        Err(Error::Image)
    );
    assert!(!root.join("slots/started").exists());
    let image = || Image {
        sha: &sha,
        cdhash: &cdhash,
        args: &[],
        after_hash: None,
    };
    // A plain dup clears CLOEXEC. Without the spawn flag this descriptor
    // would be visible inside the child's scan range.
    use std::os::fd::AsRawFd;
    let inherited = rustix::io::dup(fs::File::open("/").unwrap()).unwrap();
    assert!((3..1024).contains(&inherited.as_raw_fd()));
    assert!(rustix::io::fcntl_getfd(&inherited).unwrap().is_empty());
    assert!(std::env::vars_os().next().is_some());
    assert_eq!(
        macos::run(&store, b"test", &guard, image())
            .unwrap()
            .as_slice(),
        b"ok"
    );
    drop(inherited);
    fs::set_permissions(root.join("bin"), fs::Permissions::from_mode(0o777)).unwrap();
    assert_directory_refusal(
        macos::run(&store, b"", &guard, image()).unwrap_err(),
        &root.join("bin"),
        "group or world writes",
    );
}
