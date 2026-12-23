use super::*;
use conduit_controller::packages::bytes_digest;
use store::WriteFault;

// A concurrently forked child can retain a dropped fixture's flock until exec.
// Retry only fixture opens, never production opens or competing-owner assertions.
pub(crate) fn fixture_open<T>(mut open: impl FnMut() -> Result<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match open() {
            Ok(value) => return value,
            Err(error)
                if error == "store already has an active shell" && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => panic!("fixture open failed: {error}"),
        }
    }
}

fn open(path: &Path) -> Shell {
    fixture_open(|| Shell::open(path, context(), Config::default()))
}

#[test]
fn fixture_reopen_keeps_competing_owners_out() {
    use std::os::{fd::AsRawFd, unix::net::UnixStream};
    let temp = temporary();
    let store = crate::store_checks::open_store(temp.path()).unwrap();
    assert_eq!(
        crate::store_checks::open_store(temp.path()).err().unwrap(),
        "store already has an active shell"
    );
    assert_eq!(
        Shell::open(temp.path(), context(), Config::default())
            .err()
            .unwrap(),
        "store already has an active shell"
    );
    let (parent, child) = UnixStream::pair().unwrap();
    let parent_fd = parent.as_raw_fd();
    let child_fd = child.as_raw_fd();
    // The child uses only async-signal-safe calls between fork and _exit. It
    // merely holds inherited descriptors; it never opens or reads a store file.
    let pid = unsafe { libc::fork() };
    assert!(pid >= 0);
    if pid == 0 {
        unsafe {
            libc::close(parent_fd);
            let mut byte = 0u8;
            while libc::read(child_fd, (&mut byte as *mut u8).cast(), 1) < 0 {}
            libc::_exit(0);
        }
    }
    drop(child);
    struct ChildLease(libc::pid_t, UnixStream);
    impl Drop for ChildLease {
        fn drop(&mut self) {
            let _ = self.1.write_all(b"release");
            while unsafe { libc::waitpid(self.0, std::ptr::null_mut(), 0) } < 0 {
                if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
                    break;
                }
            }
        }
    }
    let mut child = ChildLease(pid, parent);
    drop(store);
    let mut attempts = 0;
    let reopened = fixture_open(|| {
        let result = crate::store_checks::open_store(temp.path());
        attempts += 1;
        if attempts == 1 {
            assert_eq!(
                result.as_ref().err().unwrap(),
                "store already has an active shell"
            );
            child.1.write_all(b"release").unwrap();
        }
        result
    });
    assert!(attempts >= 2);
    assert_eq!(
        crate::store_checks::open_store(temp.path()).err().unwrap(),
        "store already has an active shell"
    );
    drop(reopened);
}

mod programs {
    use super::*;
    use crate::runner::tests::{
        WritablePrograms, exec_output, installed_command_state, installed_program, test_runner,
    };
    use conduit_controller::archives::Member;
    use std::os::unix::fs::MetadataExt;

    fn fixture(marker: &str) -> (Value, State) {
        let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut tar = tar::Builder::new(gzip);
        let script = format!("#!/bin/sh\nprintf '{marker}'");
        for (name, bytes, mode) in [
            ("lib/worker", script.as_bytes(), 0o755),
            ("lib/data", b"data".as_slice(), 0o640),
            ("lib/removed", b"removed".as_slice(), 0o444),
        ] {
            let mut header = tar::Header::new_ustar();
            header.set_mode(mode);
            header.set_uid(0);
            header.set_gid(0);
            header.set_mtime(0);
            header.set_size(bytes.len() as u64);
            tar.append_data(&mut header, name, bytes).unwrap();
        }
        let mut header = tar::Header::new_ustar();
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_mode(0o777);
        header.set_size(0);
        header.set_uid(0);
        header.set_gid(0);
        header.set_mtime(0);
        tar.append_link(&mut header, "bin/worker", "../lib/worker")
            .unwrap();
        let bytes = tar.into_inner().unwrap().finish().unwrap();
        let files = boundary::archive_metadata::unpack(&bytes).unwrap();
        let digest = bytes_digest(&bytes);
        let item = json!({"command":["/old-install/bin/worker"]});
        let mut state = installed_command_state(&item, "./bin/worker", files);
        state.installed_packages[0].package.digest = digest.clone();
        state.objects[0]["held"]["contexts"]["snapshot-0"]["digest"] = json!(digest);
        (item, state)
    }

    fn root(parent: &Path, state: &State) -> PathBuf {
        parent.join("store/programs").join(
            state.installed_packages[0]
                .package
                .digest
                .strip_prefix("sha256:")
                .unwrap(),
        )
    }

    fn check_tree(root: &Path, state: &State) {
        fn paths(root: &Path, path: &Path, found: &mut BTreeSet<String>) {
            for entry in fs::read_dir(path).unwrap() {
                let path = entry.unwrap().path();
                found.insert(path.strip_prefix(root).unwrap().to_str().unwrap().into());
                if fs::symlink_metadata(&path).unwrap().is_dir() {
                    paths(root, &path, found);
                }
            }
        }
        let files = &state.installed_packages[0].files;
        let mut found = BTreeSet::new();
        paths(root, root, &mut found);
        assert_eq!(found, files.keys().cloned().collect());
        assert_eq!(
            fs::symlink_metadata(root).unwrap().permissions().mode() & 0o7777,
            0o555
        );
        for (name, member) in files {
            let path = root.join(name);
            let metadata = fs::symlink_metadata(&path).unwrap();
            match member {
                Member::Directory => {
                    assert!(metadata.is_dir());
                    assert_eq!(metadata.permissions().mode() & 0o7777, 0o555);
                }
                Member::File { bytes, mode } => {
                    assert!(metadata.is_file());
                    assert_eq!(metadata.permissions().mode() & 0o7777, mode & 0o555);
                    assert_eq!(fs::read(path).unwrap(), *bytes);
                }
                Member::Link { target } => {
                    assert!(metadata.is_symlink());
                    assert_eq!(
                        path.canonicalize().unwrap(),
                        root.join(target).canonicalize().unwrap()
                    );
                }
            }
        }
    }

    #[test]
    fn runs_of_one_digest_share_one_read_only_copy() {
        let parent = temporary();
        let _writable = WritablePrograms(parent.path().join("store/programs"));
        let (_shell, runner) = test_runner(parent.path());
        let (item, state) = fixture("shared-program");
        let (first, args) = installed_program(&runner, &item, &state).unwrap();
        let inode = fs::metadata(&first).unwrap().ino();
        assert_eq!(
            exec_output(&runner, &first, &args, parent.path(), &BTreeMap::new()),
            "shared-program"
        );
        let (second, args) = installed_program(&runner, &item, &state).unwrap();
        assert_eq!(first, second, "runs must share one program directory");
        assert_eq!(fs::metadata(&second).unwrap().ino(), inode);
        assert_eq!(second, root(parent.path(), &state).join("./bin/worker"));
        check_tree(&root(parent.path(), &state), &state);
        assert_eq!(
            exec_output(&runner, &second, &args, parent.path(), &BTreeMap::new()),
            "shared-program"
        );
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    assert_eq!(installed_program(&runner, &item, &state).unwrap().0, first)
                });
            }
        });
        let (other_item, other_state) = fixture("another-program");
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    assert_eq!(
                        installed_program(&runner, &other_item, &other_state)
                            .unwrap()
                            .0,
                        root(parent.path(), &other_state).join("./bin/worker")
                    );
                });
            }
        });
        let (other, args) = installed_program(&runner, &other_item, &other_state).unwrap();
        assert_ne!(other, first);
        check_tree(&root(parent.path(), &other_state), &other_state);
        assert_eq!(
            exec_output(&runner, &other, &args, parent.path(), &BTreeMap::new()),
            "another-program"
        );
        assert_eq!(
            fs::read_dir(parent.path().join("store/programs"))
                .unwrap()
                .count(),
            2
        );
        for invalid in [
            "sha256:bad".to_string(),
            format!("sha256:{}", "A".repeat(64)),
            "other:digest".into(),
        ] {
            let mut bad = state.clone();
            bad.installed_packages[0].package.digest = invalid.clone();
            bad.objects[0]["held"]["contexts"]["snapshot-0"]["digest"] = json!(invalid);
            let error = installed_program(&runner, &item, &bad).unwrap_err();
            for expected in [
                &invalid,
                &bad.installed_packages[0].package.address,
                &bad.installed_packages[0].package.version,
            ] {
                assert!(error.contains(expected));
            }
        }
    }

    #[test]
    fn an_altered_program_copy_is_made_again_before_the_next_run() {
        let parent = temporary();
        let _writable = WritablePrograms(parent.path().join("store/programs"));
        let (shell, runner) = test_runner(parent.path());
        shell.submit(first_start_input(), &MissingExecutor).unwrap();
        let (item, state) = fixture("shared-program");
        let (first, args) = installed_program(&runner, &item, &state).unwrap();
        assert_eq!(
            exec_output(&runner, &first, &args, parent.path(), &BTreeMap::new()),
            "shared-program"
        );
        assert_eq!(
            first,
            installed_program(&runner, &item, &state).unwrap().0,
            "runs must share one program directory"
        );
        let root = root(parent.path(), &state);
        fs::set_permissions(root.join("lib"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(root.join("lib/worker"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(root.join("lib/worker"), b"altered").unwrap();
        fs::write(root.join("lib/extra"), b"extra").unwrap();
        fs::remove_file(root.join("lib/removed")).unwrap();
        let (second, args) = installed_program(&runner, &item, &state).unwrap();
        assert_eq!(first, second);
        check_tree(&root, &state);
        assert_eq!(
            exec_output(&runner, &second, &args, parent.path(), &BTreeMap::new()),
            "shared-program"
        );
        let stale: Vec<_> = fs::read_dir(parent.path().join("store/programs"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                p.file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .starts_with(".stale-")
            })
            .collect();
        assert_eq!(stale.len(), 1);
        assert_eq!(fs::read(stale[0].join("lib/worker")).unwrap(), b"altered");
        // Relative links remain with the quarantined tree, not the replacement.
        assert_eq!(fs::read(stale[0].join("bin/worker")).unwrap(), b"altered");
        let outside = parent.path().join("outside-sentinel");
        fs::write(&outside, b"untouched").unwrap();
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o400)).unwrap();
        // Isolate each mismatch so mode checks cannot conceal missing byte, target,
        // kind or membership checks. Restore temporary write access after each edit.
        for change in [
            "bytes",
            "file-mode",
            "directory-mode",
            "link-target",
            "file-kind",
            "extra",
            "missing",
            "root-mode",
        ] {
            match change {
                "bytes" => {
                    fs::set_permissions(root.join("lib/worker"), fs::Permissions::from_mode(0o755))
                        .unwrap();
                    fs::write(root.join("lib/worker"), b"different bytes").unwrap();
                    fs::set_permissions(root.join("lib/worker"), fs::Permissions::from_mode(0o555))
                        .unwrap();
                }
                "file-mode" => {
                    fs::set_permissions(root.join("lib/worker"), fs::Permissions::from_mode(0o755))
                        .unwrap()
                }
                "directory-mode" => {
                    fs::set_permissions(root.join("lib"), fs::Permissions::from_mode(0o755))
                        .unwrap()
                }
                "link-target" => {
                    fs::set_permissions(root.join("bin"), fs::Permissions::from_mode(0o755))
                        .unwrap();
                    let target = fs::read_link(root.join("bin/worker")).unwrap();
                    fs::remove_file(root.join("bin/worker")).unwrap();
                    // Same resolution, different target bytes (even Path equality normalizes this).
                    std::os::unix::fs::symlink(
                        format!("{}/./worker", target.parent().unwrap().display()),
                        root.join("bin/worker"),
                    )
                    .unwrap();
                    fs::set_permissions(root.join("bin"), fs::Permissions::from_mode(0o555))
                        .unwrap();
                }
                "file-kind" => {
                    fs::set_permissions(root.join("lib"), fs::Permissions::from_mode(0o755))
                        .unwrap();
                    fs::remove_file(root.join("lib/data")).unwrap();
                    std::os::unix::fs::symlink(&outside, root.join("lib/data")).unwrap();
                    fs::set_permissions(root.join("lib"), fs::Permissions::from_mode(0o555))
                        .unwrap();
                }
                "extra" | "missing" => {
                    fs::set_permissions(root.join("lib"), fs::Permissions::from_mode(0o755))
                        .unwrap();
                    if change == "extra" {
                        fs::write(root.join("lib/extra"), b"extra").unwrap();
                    } else {
                        fs::remove_file(root.join("lib/removed")).unwrap();
                    }
                    fs::set_permissions(root.join("lib"), fs::Permissions::from_mode(0o555))
                        .unwrap();
                }
                "root-mode" => {
                    fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap()
                }
                _ => unreachable!(),
            }
            let count = fs::read_dir(parent.path().join("store/programs"))
                .unwrap()
                .count();
            assert_eq!(installed_program(&runner, &item, &state).unwrap().0, first);
            check_tree(&root, &state);
            assert_eq!(
                fs::read_dir(parent.path().join("store/programs"))
                    .unwrap()
                    .count(),
                count + 1,
                "mismatch not quarantined: {change}"
            );
        }
        // A failed quarantine/materialization identifies the complete package.
        fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
        let programs = parent.path().join("store/programs");
        fs::set_permissions(&programs, fs::Permissions::from_mode(0o500)).unwrap();
        let failed = installed_program(&runner, &item, &state);
        fs::set_permissions(&programs, fs::Permissions::from_mode(0o700)).unwrap();
        let error = failed.unwrap_err();
        let package = &state.installed_packages[0].package;
        for expected in [&package.address, &package.version, &package.digest] {
            assert!(error.contains(expected));
        }
        installed_program(&runner, &item, &state).unwrap();
        check_tree(&root, &state);
        let inode = fs::metadata(&root).unwrap().ino();
        let building = parent.path().join("store/programs/.building-interrupted");
        fs::create_dir(&building).unwrap();
        fs::write(building.join("partial"), b"partial").unwrap();
        std::os::unix::fs::symlink(&outside, building.join("link")).unwrap();
        fs::set_permissions(&building, fs::Permissions::from_mode(0o555)).unwrap();
        drop(runner);
        drop(shell);
        let (_shell, _runner) = test_runner(parent.path());
        assert!(!stale[0].exists());
        assert!(!building.exists());
        check_tree(&root, &state);
        assert_eq!(fs::metadata(&root).unwrap().ino(), inode);
        assert_eq!(fs::read(&outside).unwrap(), b"untouched");
        assert_eq!(
            fs::metadata(&outside).unwrap().permissions().mode() & 0o7777,
            0o400
        );
        assert_eq!(
            fs::read_dir(parent.path().join("store/programs"))
                .unwrap()
                .count(),
            1
        );
        let store = parent.path().join("store");
        let before = crate::store_checks::mark(&store);
        let blocked = programs.join(".building-blocked");
        fs::create_dir(&blocked).unwrap();
        fs::set_permissions(&programs, fs::Permissions::from_mode(0o500)).unwrap();
        let failed = crate::runner::cleanup_program_copies(&programs);
        fs::set_permissions(&programs, fs::Permissions::from_mode(0o700)).unwrap();
        let error = failed.unwrap_err();
        assert!(error.contains(&format!(
            "cannot remove the leftover program copy {}:",
            blocked.display()
        )));
        assert!(error.contains("the committed state is unchanged by program cleanup"));
        assert!(error.contains(&format!(
            "make {} writable or remove it, and start again",
            blocked.display()
        )));
        assert!(crate::store_checks::unchanged(&store, &before));
        crate::runner::cleanup_program_copies(&programs).unwrap();
        assert!(!blocked.exists());
    }
}

const ADDRESS: &str = "example.org/package-store";

fn pack(version: &str) -> Vec<u8> {
    let manifest = serde_json::to_vec(&json!({
        "apiVersion":"github.com/shrav-k/conduit/v0", "address":ADDRESS, "version":version
    }))
    .unwrap();
    let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(gzip);
    for (name, bytes, mode) in [
        ("conduit.json", manifest.as_slice(), 0o644),
        ("payload", b"original".as_slice(), 0o755),
    ] {
        let mut header = tar::Header::new_ustar();
        header.set_mode(mode);
        header.set_uid(0);
        header.set_gid(0);
        header.set_mtime(0);
        header.set_size(bytes.len() as u64);
        tar.append_data(&mut header, name, bytes).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

fn start(path: &Path) -> Shell {
    let shell = open(path);
    shell
        .submit(
            json!({"kind":"first-start","machine":{"hostname":"package-store.test","state":"reachable","labels":{"kubernetes.io/hostname":"package-store.test","kubernetes.io/os":"darwin","kubernetes.io/arch":"arm64"}}}),
            &MissingExecutor,
        )
        .unwrap();
    shell
}

fn install_input(shell: &Shell, bytes: &[u8], version: &str) -> Value {
    json!({"kind":"install-archive","snapshots":[],"builtin":shell.context.builtin,
        "archive":{"name":"package.tar.gz","address":ADDRESS,"version":version,
        "digest":bytes_digest(bytes),"directory":"file:///archive/package/",
        "completion":{"status":"complete","bytes":bytes}}})
}

fn public_input(shell: &Shell, source: &Path, bytes: &[u8]) -> Value {
    fs::write(source, bytes).unwrap();
    let root = shell
        .state()
        .unwrap()
        .objects
        .iter()
        .find(|o| o["kind"] == "Interface" && o["name"] == "root")
        .unwrap()["id"]
        .clone();
    json!({"kind":"invoke","request":{"identity":{"kind":"object","id":root},
        "tool":"management.install.v1","arguments":{"address":ADDRESS,"version":"1.0.0",
        "digest":bytes_digest(bytes),"fetch":url::Url::from_file_path(source).unwrap().as_str()}}})
}

fn same_disk(shell: &Shell) {
    let stored = store::read_committed(&shell.directory).unwrap();
    assert!(
        *shell.state().unwrap() == stored.state,
        "memory differs from disk"
    );
    let writer = shell.writer.lock().unwrap();
    let memory = writer.store.take().unwrap();
    assert_eq!(memory.output_times, stored.output_times);
    writer.store.remember(memory);
}

fn copy(path: &Path, bytes: &[u8]) -> PathBuf {
    path.join(bytes_digest(bytes).strip_prefix("sha256:").unwrap())
}

// Compare the public failure surface except for generated IDs, times and diagnostics.
fn normalize(value: &mut Value, ids: &BTreeSet<String>) {
    match value {
        Value::String(s) if ids.contains(s) => *s = "<id>".into(),
        Value::String(s) if chrono::DateTime::parse_from_rfc3339(s).is_ok() => *s = "<time>".into(),
        Value::Array(items) => items.iter_mut().for_each(|v| normalize(v, ids)),
        Value::Object(fields) => {
            for (key, value) in fields {
                if matches!(key.as_str(), "message" | "text") && value.is_string() {
                    *value = json!("<diagnostic>");
                } else {
                    normalize(value, ids);
                }
            }
        }
        _ => {}
    }
}

#[test]
fn a_failed_keep_leaves_the_store_as_it_was() {
    let bytes = pack("1.0.0");
    let temp = temporary();
    let shell = start(temp.path());
    fs::write(temp.path().join("packages"), b"blocked").unwrap();
    let before = crate::store_checks::mark(temp.path());
    assert!(
        shell
            .submit(install_input(&shell, &bytes, "1.0.0"), &MissingExecutor)
            .is_err()
    );
    assert!(crate::store_checks::unchanged(temp.path(), &before));
    assert!(shell.state().unwrap().installed_packages.is_empty());
    same_disk(&shell);

    let mut surfaces = Vec::new();
    for broken in [true, false] {
        let temp = temporary();
        let shell = start(temp.path());
        let input = public_input(&shell, &temp.path().join("source"), &bytes);
        let reply = if broken {
            fs::write(temp.path().join("packages"), b"blocked").unwrap();
            shell.submit(input, &MissingExecutor).unwrap()
        } else {
            // Fail the publication write after the same durable access decision.
            let mut decision = Exchange::Decide(None);
            shell
                .commit_source(input.clone(), true, &mut decision)
                .unwrap();
            let Exchange::Decide(Some(plan)) = decision else {
                panic!("no source decision")
            };
            *shell.writer.lock().unwrap().store.fault.borrow_mut() = Some(WriteFault::Write);
            shell
                .commit_source(
                    input,
                    true,
                    &mut Exchange::Resume(
                        plan,
                        SourceDelivery::Bytes(bytes.clone()),
                        Some("file:///archive/package/".into()),
                    ),
                )
                .unwrap()
                .ticket
                .wait()
                .unwrap()
        };
        let state = shell.state().unwrap();
        assert!(state.installed_packages.is_empty());
        let mut surface =
            json!({"reply":reply,"records":state.records,"packages":state.installed_packages});
        normalize(&mut surface, &state.allocated_ids);
        surfaces.push(surface);
        same_disk(&shell);
    }
    assert_eq!(surfaces[0], surfaces[1]);

    let temp = temporary();
    let shell = start(temp.path());
    let input = install_input(&shell, &bytes, "1.0.0");
    *shell.writer.lock().unwrap().store.fault.borrow_mut() = Some(WriteFault::Rename);
    assert!(shell.submit(input.clone(), &MissingExecutor).is_err());
    assert!(copy(&temp.path().join("packages"), &bytes).is_file());
    assert!(shell.state().unwrap().installed_packages.is_empty());
    same_disk(&shell);
    assert_eq!(
        shell.submit(input, &MissingExecutor).unwrap()["changed"],
        true
    );
    same_disk(&shell);
    drop(shell);
    let shell = open(temp.path());
    assert_eq!(shell.state().unwrap().installed_packages.len(), 1);
    same_disk(&shell);
}

#[test]
fn package_source_trace_excludes_retained_content() {
    let temp = temporary();
    let shell = start(temp.path());
    // Seed a retained provider call in the test store. The next transition
    // must preserve its records in storage but omit their content in a trace.
    let retained = json!({"type":"provider-call","data":{"sourceRequest":"request",
        "inputs":{"fetch":"lab+pkg:retained"},"outputs":{"archive":"cmV0YWluZWQ="}}});
    {
        let writer = shell.writer.lock().unwrap();
        let mut memory = writer.store.take().unwrap();
        Arc::make_mut(&mut memory.state)
            .records
            .push(retained.clone());
        writer.store.remember(memory);
    }
    let transitions = shell.trace_all();
    shell
        .submit(
            install_input(&shell, &pack("1.0.0"), "1.0.0"),
            &MissingExecutor,
        )
        .unwrap();
    assert!(shell.state().unwrap().records.contains(&retained));
    same_disk(&shell);
    let trace = transitions.lock().unwrap();
    let records = &trace.last().unwrap().state.records;
    let record = records
        .iter()
        .find(|r| r["type"] == "provider-call")
        .unwrap();
    assert_eq!(record["data"]["sourceRequest"], "request");
    assert!(record["data"].get("inputs").is_none());
    assert!(record["data"].get("outputs").is_none());
    drop(trace);

    // Export copies the stored evidence into the reply. Only the observer's
    // copy should omit the source content.
    let actual = shell
        .submit(json!({"kind":"export-records"}), &MissingExecutor)
        .unwrap();
    let records = actual["records"].as_array().unwrap();
    let index = records.iter().position(|r| r == &retained).unwrap();
    assert!(shell.state().unwrap().records.contains(&retained));
    same_disk(&shell);
    let export = || {
        let reply = shell
            .submit(json!({"kind":"export-records"}), &MissingExecutor)
            .unwrap();
        assert_eq!(reply["records"][index], retained);
    };
    let (guard, pointer) = shell.trace_last(
        move |t| {
            let pointers = json!({"record":format!("/reply/records/{index}")});
            (
                http::guard_reply(t),
                capture_values(t, pointers.as_object().unwrap()),
            )
        },
        export,
    );
    let trace = transitions.lock().unwrap();
    for exported in [
        &trace.last().unwrap().reply["records"][index],
        &guard["records"][index],
        pointer[0].1.as_ref().unwrap(),
    ] {
        assert_eq!(exported["data"]["sourceRequest"], "request");
        assert!(exported["data"].get("inputs").is_none());
        assert!(exported["data"].get("outputs").is_none());
    }
}

#[test]
fn package_source_trace_redacts_retained_inspection() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    struct Source(Vec<u8>);
    impl Executor for Source {
        fn builtin_runner(&self, intent: &Value, _: Option<&RunIdentity>) -> Result<Execution> {
            let inputs = &intent["inputs"];
            Ok(Execution::SetupReport(
                json!({"kind":"start-instance","outcome":"succeeded",
                "machine":inputs["machine"],"object":inputs["object"],"instance":inputs["instance"]}),
            ))
        }
        fn fetch_package(&self, _: &Plan) -> SourceDelivery {
            SourceDelivery::provider(json!({"archive":STANDARD.encode(&self.0)}))
        }
    }

    let temp = temporary();
    let shell = start(temp.path());
    let root = json!(actor(&shell, "root"));
    claim_file(&shell, &root);
    // Opt the fixture's held source Type into recording both halves of the fetch.
    {
        let writer = shell.writer.lock().unwrap();
        let mut memory = writer.store.take().unwrap();
        let provider = Arc::make_mut(&mut memory.state)
            .objects
            .iter_mut()
            .find(|o| o["name"] == "source")
            .unwrap();
        let ty = provider["held"]["environment"]["scopes"]
            .as_object_mut()
            .unwrap()
            .values_mut()
            .find_map(|scope| scope.get_mut("contracts")?.get_mut("source.v1"))
            .unwrap();
        ty["spec"]["records"] = json!({"inputs":true,"outputs":true});
        writer.store.remember(memory);
    }
    let source = Source(pack("1.0.0"));
    let invoke = |tool: &str, arguments: &Value| {
        let reply = shell
            .submit(
                json!({"kind":"invoke","request":{
            "identity":{"kind":"object","id":root},"tool":tool,"arguments":arguments}}),
                &source,
            )
            .unwrap();
        assert_eq!(
            reply["isError"], false,
            "{tool} {}",
            reply["structuredContent"]["diagnostics"]
        );
        reply
    };
    let object = json!({"object":{"kind":"Resource","name":"source"}});
    invoke("core.set-up.v1", &object);
    let args = json!({"address":ADDRESS,"version":"1.0.0","digest":bytes_digest(&source.0),
        "fetch":"lab+pkg:retained"});
    invoke("management.install.v1", &args);
    let reply = invoke("core.inspect.v1", &object);
    let records = &reply["structuredContent"]["records"];
    let index = shell
        .state()
        .unwrap()
        .invocations
        .iter()
        .position(|v| v["retained"]["outputs"]["records"] == *records)
        .unwrap();
    let mut expected = records.clone();
    let mut calls = expected
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .filter(|r| r["type"] == "provider-call" && r["data"]["sourceRequest"].is_string());
    let start = calls.next().unwrap()["data"].as_object_mut().unwrap();
    let end = calls.next().unwrap()["data"].as_object_mut().unwrap();
    assert_eq!(start["sourceRequest"], end["sourceRequest"]);
    assert_eq!(start.remove("inputs"), Some(args));
    assert_eq!(
        end.remove("outputs"),
        Some(json!({"archive":STANDARD.encode(&source.0)}))
    );

    // Observe later commits independently, after inspect has left the reply.
    let export = || {
        shell
            .submit(json!({"kind":"export-records"}), &MissingExecutor)
            .unwrap();
    };
    let transitions = shell.trace_all();
    export();
    let path = format!("/state/invocations/{index}/retained/outputs/records");
    let captured = shell.trace_last(
        move |t| {
            let pointers = json!({"records":path});
            capture_values(t, pointers.as_object().unwrap())
        },
        export,
    );
    let trace = transitions.lock().unwrap();
    let kept = &trace.last().unwrap().state.invocations[index]["retained"]["outputs"]["records"];
    assert_eq!(
        shell.state().unwrap().invocations[index]["retained"]["outputs"]["records"],
        *records
    );
    same_disk(&shell);
    assert_eq!(
        (kept == &expected, captured[0].1.as_ref() == Some(&expected)),
        (true, true),
        "retained inspect records must omit fetch content in (trace, pointer)"
    );
}

#[test]
fn package_source_requires_durable_permission_and_never_replays() {
    let bytes = pack("1.0.0");
    for fault in [WriteFault::Write, WriteFault::DirectorySync] {
        let temp = temporary();
        let shell = start(temp.path());
        let input = public_input(&shell, &temp.path().join("source"), &bytes);
        *shell.writer.lock().unwrap().store.fault.borrow_mut() = Some(fault);
        let reply = shell.submit(input.clone(), &MissingExecutor).unwrap();
        assert_eq!(
            reply["structuredContent"]["diagnostics"][0]["ruleId"], "REC-007",
            "{reply}"
        );
        assert_eq!(shell.direct_archive_reads(), 0);
        assert!(shell.state().unwrap().installed_packages.is_empty());
        same_disk(&shell);
        let mut decision = Exchange::Decide(None);
        shell
            .commit_source(input.clone(), true, &mut decision)
            .unwrap();
        assert!(matches!(decision, Exchange::Decide(Some(_))));
        drop(shell);
        let shell = open(temp.path());
        assert!(shell.state().unwrap().installed_packages.is_empty());
        assert_eq!(shell.direct_archive_reads(), 0);
        let reply = shell.submit(input, &MissingExecutor).unwrap();
        assert_eq!(reply["isError"], false, "{reply}");
        assert_eq!(shell.direct_archive_reads(), 1);
        same_disk(&shell);
    }
}

#[test]
fn package_source_checks_the_uri_then_the_exact_archive() {
    let temp = temporary();
    let mut shell = start(temp.path());
    shell.config.call_timeout = Duration::from_secs(1);
    let file = temp.path().join("source");
    let mut input = public_input(&shell, &file, b"not gzip");
    let args = &mut input["request"]["arguments"];
    let fetch = args.as_object_mut().unwrap().remove("fetch").unwrap();
    for uri in [
        None,
        Some("ssh://127.0.0.1:0/release"),
        Some("https:/127.0.0.1:0/path"),
        Some("file:relative"),
        Some("file://@localhost/a"),
        Some("https://@127.0.0.1:0/a"),
        Some("https://example.test/a%ZZ"),
    ] {
        if let Some(uri) = uri {
            input["request"]["arguments"]["fetch"] = json!(uri);
        }
        let reply = shell.submit(input.clone(), &MissingExecutor).unwrap();
        assert_eq!(
            reply["structuredContent"]["diagnostics"][0]["ruleId"], "PKG-023",
            "{reply}"
        );
    }
    assert_eq!(shell.direct_archive_reads(), 0);
    input["request"]["arguments"]["fetch"] = fetch;
    let reply = shell.submit(input.clone(), &MissingExecutor).unwrap();
    assert_eq!(
        reply["structuredContent"]["diagnostics"][0]["ruleId"], "PKG-022",
        "{reply}"
    );
    fs::remove_file(&file).unwrap();
    let reply = shell.submit(input.clone(), &MissingExecutor).unwrap();
    assert_eq!(
        reply["structuredContent"]["diagnostics"][0]["ruleId"], "PKG-024",
        "{reply}"
    );
    // A pipe with no writer would return zero bytes from a nonblocking read.
    // Only regular files are sources, so it must fail before digest comparison.
    let name = std::ffi::CString::new(file.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: name is a live NUL-terminated path inside the disposable directory.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let reply = shell.submit(input, &MissingExecutor).unwrap();
    assert_eq!(
        reply["structuredContent"]["diagnostics"][0]["ruleId"],
        "PKG-024"
    );
    assert_eq!(shell.direct_archive_reads(), 3);
    assert!(shell.state().unwrap().installed_packages.is_empty());
    same_disk(&shell);
}

#[test]
fn package_source_https_requires_trust_and_a_complete_success() {
    use rustls::{ServerConfig, ServerConnection, StreamOwned, pki_types::PrivatePkcs8KeyDer};
    use std::io::{Read, Write};
    let temp = temporary();
    let shell = start(temp.path());
    let bytes = pack("1.0.0");
    let mut input = public_input(&shell, &temp.path().join("source"), &bytes);
    let peer = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
    let tls = Arc::new(
        ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![peer.cert.der().clone()],
                PrivatePkcs8KeyDer::from(peer.signing_key.serialize_der()).into(),
            )
            .unwrap(),
    );
    let mut roots = rustls::RootCertStore::empty();
    roots.add(peer.cert.der().clone()).unwrap();
    for status in ["untrusted", "302 Found", "206 Partial Content", "200 OK"] {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        input["request"]["arguments"]["fetch"] =
            json!(format!("https://{address}/archive?q=1#fragment"));
        if status != "untrusted" {
            *shell.installs.roots.lock().unwrap() = Some(roots.clone());
        }
        std::thread::scope(|threads| {
            threads.spawn(|| {
                let (tcp,_)=listener.accept().unwrap();
                tcp.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
                let mut stream=StreamOwned::new(ServerConnection::new(tls.clone()).unwrap(),tcp);
                let mut data=Vec::new();
                let mut buf=[0;1024];
                if status=="untrusted" {
                    assert!(stream.read(&mut buf).is_err());
                    return;
                }
                while !data.ends_with(b"\r\n\r\n") {
                    let n=stream.read(&mut buf).unwrap();
                    assert_ne!(n,0);
                    data.extend_from_slice(&buf[..n]);
                }
                assert_eq!(String::from_utf8(data).unwrap().to_ascii_lowercase(),format!("get /archive?q=1 http/1.1\r\nhost: {address}\r\n\r\n"));
                let mut response=format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Encoding: gzip\r\nLocation: /other\r\nConnection: close\r\n\r\n",bytes.len()).into_bytes();
                response.extend(&bytes);
                stream.write_all(&response).unwrap();
                stream.flush().unwrap();
            });
            let reply = shell.submit(input.clone(), &MissingExecutor).unwrap();
            if status == "200 OK" {
                assert_eq!(reply["isError"], false, "{reply}");
                assert_eq!(
                    fs::read(copy(&temp.path().join("packages"), &bytes)).unwrap(),
                    bytes
                );
            } else {
                assert_eq!(
                    reply["structuredContent"]["diagnostics"][0]["ruleId"], "PKG-024",
                    "{reply}"
                );
                assert!(shell.state().unwrap().installed_packages.is_empty());
            }
        });
    }
    assert_eq!(shell.direct_archive_reads(), 4);
}

// OPS-023, read top to bottom. Exercise each cause alone, then each
// compatible pair on the same install boundary, including the record write.
// Within a class the table pins which first diagnostic this path supplies.
#[test]
fn matrix_refusal_pairs() {
    refusal_pairs(1, false);
}

#[test]
fn matrix_refusal_pairs_other_direct_grants() {
    for grants in [0, 2, 3] {
        refusal_pairs(grants, false);
    }
}

#[test]
fn matrix_refusal_pairs_claimed() {
    for grants in 0..=3 {
        refusal_pairs(grants, true);
    }
}

// Both the unfounded store tests and the founded socket tests use this same
// inert source. Leave publication to the caller and never start the provider.
pub(crate) fn install_file_source(shell: &Shell) -> (Value, Value) {
    let base = repository().join("conformance/conventions/providers/package-source");
    let mut archive = boundary::value(&base.join("source.json")).unwrap();
    archive["completion"] =
        json!({"status":"complete","bytes":fs::read(base.join("source.tar.gz")).unwrap()});
    let reply = shell
        .submit(
            json!({"kind":"install-archive","snapshots":[],"builtin":shell.context.builtin,
        "archive":archive}),
            &MissingExecutor,
        )
        .unwrap();
    assert_eq!(reply["accepted"], true, "{reply}");
    let manifest = boundary::value(&base.join("manifest.json")).unwrap();
    let documents: Value =
        serde_json::from_slice(&fs::read(base.join("objects.json")).unwrap()).unwrap();
    (manifest, documents)
}

// In the unfounded store the file claim must keep the direct reader idle
// even when the source cannot deliver.
fn claim_file(shell: &Shell, root: &Value) {
    let (manifest, documents) = install_file_source(shell);
    let state = shell.state().unwrap();
    let path = state
        .objects
        .iter()
        .find(|o| o["consumer"] == *root && o["local_name"] == "management")
        .unwrap();
    let reply = shell
        .submit(
            json!({"kind":"register-project","snapshots":[],"builtin":shell.context.builtin,
        "project":{"manifest":manifest,"documents":documents,"directory":null},
        "request":{"sender":root,"caller":root,"conduit":path["id"],"target":path["target"],
        "operation":format!("{}#register.v1",shell.context.core_package)}}),
            &MissingExecutor,
        )
        .unwrap();
    assert_eq!(reply["accepted"], true, "{reply}");
}

fn refusal_pairs(grants: usize, claimed: bool) {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Cause {
        Unreadable,
        Stopping,
        Authority,
        Recording,
        Denied,
        NonRoot,
        Relative,
        UserInfo,
        Malformed,
        Schema,
        Missing,
        Unclaimed,
        Unused,
        Key,
        Held,
        Digest,
        Restricted,
        Unreachable,
    }
    use Cause::*;
    let order = [
        (Unreadable, "invalid", "OPS-023"),
        (Stopping, "unavailable", "OPS-037"),
        (Authority, "unavailable", "ACC-037"),
        (Recording, "unavailable", "REC-007"),
        (Denied, "refused", "ACC-001"),
        (NonRoot, "refused", "LGN-012"),
        (Relative, "invalid", "PKG-023"),
        (UserInfo, "invalid", "PKG-023"),
        (Malformed, "invalid", "PKG-023"),
        (Schema, "invalid", "OPS-033"),
        (Missing, "invalid", "PKG-023"),
        (Unclaimed, "invalid", "PKG-023"),
        (Unused, "invalid", "LGN-012"),
        (Key, "conflict", "OPS-010"),
        (Held, "conflict", "PKG-029"),
        (Digest, "conflict", "PKG-025"),
        (Restricted, "unavailable", "ACC-014"),
        (Unreachable, "unavailable", "PKG-024"),
    ];
    let temp = temporary();
    let shell = start(temp.path());
    let mut original = public_input(&shell, &temp.path().join("source"), &pack("1.0.0"));
    original["key"] = json!("install");
    let saved = shell.submit(original.clone(), &MissingExecutor).unwrap();
    assert_eq!(saved["isError"], false);
    if claimed {
        claim_file(&shell, &original["request"]["identity"]["id"]);
    }
    let installed = shell.state().unwrap();
    let op = format!("{}#install.v1", shell.context.core_package);
    let reason = format!("{}reason", shell.context.meta_prefix);
    let absent = url::Url::from_file_path(temp.path().join("absent")).unwrap();
    let mut failures = Vec::new();
    for (i, &(first, why, rule)) in order.iter().enumerate() {
        for &(second, ..) in &order[i..] {
            let causes = [first, second];
            let has = |cause| causes.contains(&cause);
            // One fetch field, a pin or a missing release. A changed
            // caller cannot reuse root's key. An installed pin never reads.
            let uri = |v| matches!(v, Relative | UserInfo | Malformed | Missing | Unclaimed);
            let pin = has(Unused) || has(Digest);
            if first != second
                && (uri(first) && uri(second)
                    || pin && (has(Missing) || has(Unclaimed) || has(Unreachable))
                    || has(Denied) && has(Restricted)
                    || has(NonRoot) && has(Key))
            {
                continue;
            }
            let mut input = original.clone();
            if !has(Key) {
                input.as_object_mut().unwrap().remove("key");
            }
            let request = &mut input["request"];
            let mut state = (*installed).clone();
            let mut path = state
                .objects
                .iter()
                .find(|o| {
                    o["local_name"] == "management" && o["consumer"] == request["identity"]["id"]
                })
                .unwrap()
                .clone();
            if has(NonRoot) {
                let mut guest = state
                    .objects
                    .iter()
                    .find(|o| o["id"] == request["identity"]["id"])
                    .unwrap()
                    .clone();
                guest["id"] = json!("guest");
                guest["name"] = json!("guest");
                guest["first_start"] = json!(false);
                guest["from"] = json!("guest-template");
                request["identity"]["id"] = guest["id"].clone();
                path["consumer"] = guest["id"].clone();
                path["id"] = json!("guest-management");
                state.objects.extend([guest, path.clone()]);
            }
            // IFC-014 makes local tool names unique. Vary the number of
            // grants to this target, including open alternatives on both
            // sides of the named grant. Only the requested tool can apply.
            let missing = grants == 0 || has(Denied);
            let (winner, why, rule) = if missing && i > 4 {
                order[4]
            } else {
                (first, why, rule)
            };
            if missing {
                state.objects.retain(|o| o["id"] != path["id"]);
            } else if has(Restricted) {
                let grant = state
                    .objects
                    .iter_mut()
                    .find(|o| o["id"] == path["id"])
                    .unwrap();
                grant["operationLimits"][&op] = json!({"when":"true"});
            }
            for n in usize::from(!missing)..grants {
                let mut other = path.clone();
                let name = json!(format!("also-{n}"));
                for field in ["name", "id", "local_name"] {
                    other[field] = name.clone();
                }
                if !has(Restricted) {
                    other["operationLimits"][&op] = json!({"when":"true"});
                }
                if n == 1 {
                    state.objects.insert(0, other);
                } else {
                    state.objects.push(other);
                }
            }
            if has(Stopping) {
                state.stop = Some(conduit_controller::StopState::Stopped);
            }
            if has(Unreadable) {
                request["readable"] = json!(false);
            }
            if has(Authority) {
                request["authority_readable"] = json!(false);
            }
            let args = &mut request["arguments"];
            if !pin {
                args["address"] = json!("example.org/new-release");
            }
            if has(Held) {
                state.objects.push(json!({
                    "id":"project-holder","name":"project-holder","kind":"Resource","spec":{},
                    "held":{"contexts":{"project":{"address":args["address"]}}},
                    "packages":[{"address":args["address"]}]
                }));
            }
            if has(Digest) {
                args["digest"] = json!(bytes_digest(b"different"));
            }
            if has(Schema) {
                args.as_object_mut().unwrap().remove("digest");
            }
            if has(NonRoot) || has(Unused) {
                args["confirmClientIds"] = json!(["unused"]);
            }
            args["fetch"] = json!(absent.as_str());
            if has(Relative) {
                args["fetch"] = json!("relative");
            }
            if has(UserInfo) {
                args["fetch"] = json!("file://@localhost/pkg");
            }
            if has(Malformed) {
                args["fetch"] = json!("bad uri");
            }
            if has(Unclaimed) {
                args["fetch"] = json!("unknown:pkg");
            }
            if has(Missing) {
                args.as_object_mut().unwrap().remove("fetch");
            }
            {
                let writer = shell.writer.lock().unwrap();
                let mut memory = writer.store.take().unwrap();
                memory.state = Arc::new(state);
                writer.store.remember(memory);
                if has(Recording) {
                    *writer.store.fault.borrow_mut() = Some(WriteFault::Write);
                }
            }
            let reads = shell.direct_archive_reads();
            let reply = shell
                .submit(input, &MissingExecutor)
                .unwrap_or_else(|e| panic!("{causes:?}: {e}"));
            let observed = if let Some(error) = reply.get("error") {
                // A missing grant means the tool was never presented.
                assert_eq!(error["code"], -32602);
                (
                    &error["data"][&reason],
                    &error["data"]["diagnostics"][0]["ruleId"],
                )
            } else {
                (
                    &reply["_meta"][&reason],
                    &reply["structuredContent"]["diagnostics"][0]["ruleId"],
                )
            };
            if *observed.0 != why || *observed.1 != rule {
                failures.push(format!(
                    "grants={grants} claimed={claimed} {causes:?} expected {why} {rule}, got {observed:?}"
                ));
            }
            assert_eq!(
                shell.direct_archive_reads() - reads,
                usize::from(winner == Unreachable && !claimed),
                "{causes:?}"
            );
            let end = shell.state().unwrap();
            assert!(end.source_requests.is_empty());
            assert_eq!(end.installed_packages.len(), 1 + usize::from(claimed));
            // The registered claimant was never set up. It blocks direct
            // reads without starting a call against an absent Instance.
            assert!(
                end.records.iter().all(|r| r["type"] != "provider-call"),
                "{causes:?}"
            );
            assert_eq!(
                end.records.iter().skip(installed.records.len()).any(|r| {
                    r["type"] == "request-ended" && r["data"]["sourceRequest"].is_string()
                }),
                winner == Unreachable,
                "{causes:?}"
            );
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
