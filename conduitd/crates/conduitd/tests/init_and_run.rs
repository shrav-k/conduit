mod wait_support;
use fs2::FileExt;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::mpsc,
};

struct Lab {
    temp: tempfile::TempDir,
    file: PathBuf,
    store: PathBuf,
    secrets: PathBuf,
    config: Value,
}
impl Lab {
    fn new() -> Self {
        let temp = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
        let file = temp.path().join("conduitd.yaml");
        let store = temp.path().join("store");
        let secrets = temp.path().join("secrets");
        let kind = conduitd::store_checks::kind().name();
        let config = json!({"role":"controller","machine":{"name":"local"},"store":kind,"storeDirectory":store,"secretsDirectory":secrets});
        let lab = Self {
            temp,
            file,
            store,
            secrets,
            config,
        };
        lab.write();
        lab
    }
    fn write(&self) {
        fs::write(&self.file, serde_json::to_vec(&self.config).unwrap()).unwrap();
    }
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_conduitd"));
        command
            .args(args)
            .arg("--config")
            .arg(&self.file)
            .env("HOME", self.temp.path())
            .env("CONDUIT_CONFIG_DIR", self.temp.path().join("client"));
        command
    }
    fn init(&self) -> Output {
        self.command(&["controller", "init"]).output().unwrap()
    }
    fn controller_machine(&self) -> Value {
        conduitd::store_checks::committed_document(&self.store)["objects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["kind"] == "Machine" && o["first_start"] == true)
            .unwrap()
            .clone()
    }
    fn hold_writer_lease(&self) -> fs::File {
        let lease = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(self.store.join("writer.lock"))
            .unwrap();
        lease.try_lock_exclusive().unwrap();
        lease
    }
    fn initialized(&self) -> Value {
        let output = Command::new(env!("CARGO_BIN_EXE_fixture-installation"))
            .args(["controller", "init", "--config"])
            .arg(&self.file)
            .env("HOME", self.temp.path())
            .env("CONDUIT_CONFIG_DIR", self.temp.path().join("client"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let rows: Vec<Value> = std::str::from_utf8(&output.stdout)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["started"], true);
        rows[1]["initialized"].clone()
    }
}

type Snapshot = BTreeMap<PathBuf, (u32, u32, u64, Vec<u8>)>;

fn snapshot(path: &Path) -> Snapshot {
    fn visit(path: &Path, rows: &mut Snapshot) {
        let Ok(metadata) = fs::symlink_metadata(path) else {
            return;
        };
        let bytes = if metadata.is_file() {
            Sha256::digest(fs::read(path).unwrap()).to_vec()
        } else if metadata.is_symlink() {
            fs::read_link(path)
                .unwrap()
                .as_os_str()
                .as_encoded_bytes()
                .to_vec()
        } else {
            Vec::new()
        };
        rows.insert(
            path.into(),
            (metadata.mode(), metadata.uid(), metadata.ino(), bytes),
        );
        if metadata.is_dir() {
            for entry in fs::read_dir(path).unwrap() {
                visit(&entry.unwrap().path(), rows);
            }
        }
    }
    let mut rows = BTreeMap::new();
    visit(path, &mut rows);
    rows
}

fn refusal(output: &Output, words: &[&str]) {
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    for word in words {
        assert!(error.contains(word), "missing {word:?}: {error}");
    }
}

#[test]
fn console_provider_absence_leaves_no_unsigned_installation_or_bootstrap() {
    let lab = Lab::new();
    let before = snapshot(lab.temp.path());
    let init = lab.init();
    refusal(&init, &["CNF-002", "console-v1"]);
    assert!(init.stdout.is_empty());
    assert_eq!(snapshot(lab.temp.path()), before);
    let recover = lab.command(&["confirmer", "recover"]).output().unwrap();
    refusal(&recover, &["CNF-008", "No code was spent"]);
    assert!(recover.stdout.is_empty());
    assert_eq!(snapshot(lab.temp.path()), before);
}

#[test]
fn repeated_slash_after_tilde_stays_inside_home_for_both_directories() {
    for key in ["storeDirectory", "secretsDirectory"] {
        for value in ["~//missing-directory", "~///missing-directory"] {
            let mut lab = Lab::new();
            lab.initialized();
            lab.config[key] = json!(value);
            lab.write();
            let before = snapshot(lab.temp.path());
            let output = lab
                .command(&["run"])
                .env_clear()
                .env("HOME", lab.temp.path())
                .env("TMPDIR", lab.temp.path())
                .output()
                .unwrap();
            let expected = lab.temp.path().join("missing-directory");
            refusal(&output, &[expected.to_str().unwrap(), "nothing changed"]);
            assert_eq!(snapshot(lab.temp.path()), before);
        }
    }
}

#[test]
fn init_makes_a_new_store_and_generates_its_trust_domain() {
    let mut domains = Vec::new();
    for empty in [false, true] {
        let lab = Lab::new();
        if empty {
            fs::create_dir(&lab.store).unwrap();
            fs::set_permissions(&lab.store, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let initialized = lab.initialized();
        assert_eq!(initialized["store"], json!(lab.store));
        let measures = fs::read_to_string(lab.store.join("commit-measures.jsonl")).unwrap();
        let first: Value = serde_json::from_str(&measures).unwrap();
        assert_eq!(first["input"], "first-start");
        assert_eq!(first["writes"], 1);
        assert!(first["openMicros"].is_u64());
        assert_eq!(initialized["epoch"], 1);
        let identity = initialized["identity"].as_str().unwrap();
        let domain = identity
            .strip_prefix("spiffe://")
            .unwrap()
            .strip_suffix("/conduit/controller")
            .unwrap();
        assert!(conduit_controller::valid_trust_domain(domain));
        assert_eq!(domain.len(), 64);
        domains.push(domain.to_owned());
        assert_eq!(
            fs::read_to_string(lab.store.join("controller-id")).unwrap(),
            identity
        );
        let (format, epoch) = conduitd::store_checks::marker(&lab.store);
        let kind = conduitd::store_checks::kind().name();
        let version = if kind == "file" { 8 } else { 1 };
        assert_eq!(format, format!("conduit-store-{kind}/{version}"));
        assert_eq!(epoch, 1);
        let disk = conduitd::store_checks::committed_document(&lab.store);
        assert!(disk.get("version").is_none());
        assert_eq!(disk["objects"][0]["status"]["trustDomain"], domain);
        let secrets = fs::symlink_metadata(&lab.secrets).unwrap();
        assert!(secrets.is_dir());
        assert_eq!(secrets.mode() & 0o7777, 0o700);
        assert_eq!(secrets.uid(), unsafe { libc::geteuid() });
    }
    assert_ne!(domains[0], domains[1]);
}

#[test]
fn opening_alone_cannot_start_run_or_make_init_repeatable() {
    let lab = Lab::new();
    let check_local = |partial| {
        for args in [&["inspect"][..], &["value", "list"]] {
            let output = Command::new(env!("CARGO_BIN_EXE_fixture-installation"))
                .args(args)
                .arg("--store")
                .arg(&lab.store)
                .env("HOME", lab.temp.path())
                .env("CONDUIT_CONFIG_DIR", lab.temp.path().join("client"))
                .output()
                .unwrap();
            refusal(
                &output,
                &[
                    "store is not initialized",
                    "D-33",
                    "run conduitd controller init",
                ],
            );
            let error = String::from_utf8_lossy(&output.stderr);
            assert_eq!(error.contains("move it aside"), partial, "{error}");
        }
    };
    check_local(false);
    assert!(!lab.store.exists());
    fs::create_dir(&lab.store).unwrap();
    fs::set_permissions(&lab.store, fs::Permissions::from_mode(0o700)).unwrap();
    check_local(false);
    assert!(fs::read_dir(&lab.store).unwrap().next().is_none());
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let shell = conduitd::Shell::open(
        &lab.store,
        conduitd::boundary::context(&repo).unwrap(),
        conduitd::Config::default(),
    )
    .unwrap();
    drop(shell);
    check_local(true);
    refusal(
        &lab.command(&["run"]).output().unwrap(),
        &[
            "holds no store",
            "D-33",
            "move it aside",
            "conduitd controller init",
        ],
    );
    refusal(
        &lab.init(),
        &["not empty", "holds no store", "move it aside", "D-33"],
    );
    assert!(!conduitd::store_initialized(&lab.store));
    assert!(!lab.store.join("commit-measures.jsonl").exists());
    assert!(!lab.secrets.exists());
}

#[test]
fn init_refuses_an_existing_store_and_changes_nothing() {
    let lab = Lab::new();
    lab.initialized();
    let before = snapshot(lab.temp.path());
    refusal(
        &lab.init(),
        &[
            "already holds a store",
            "new store only",
            "D-33",
            "conduitd run",
            "storeDirectory",
            "nothing changed",
        ],
    );
    assert_eq!(snapshot(lab.temp.path()), before);
}

#[test]
fn init_refuses_a_folder_that_is_not_empty() {
    for files in [vec!["writer.lock", "authority.json"], vec!["unrelated"]] {
        let lab = Lab::new();
        fs::create_dir(&lab.store).unwrap();
        for name in &files {
            fs::write(lab.store.join(name), b"synthetic incomplete fixture").unwrap();
        }
        let before = snapshot(lab.temp.path());
        let output = lab.init();
        refusal(
            &output,
            &[
                "not empty",
                "holds no store",
                "move it aside",
                "D-33",
                "nothing changed",
            ],
        );
        refusal(&output, &files);
        assert_eq!(snapshot(lab.temp.path()), before);
        assert!(!lab.secrets.exists());
    }
    for directory in [false, true] {
        let lab = Lab::new();
        if directory {
            fs::create_dir(&lab.store).unwrap();
            fs::set_permissions(&lab.store, fs::Permissions::from_mode(0o755)).unwrap();
        } else {
            fs::write(&lab.store, b"fixture").unwrap();
        }
        let before = snapshot(lab.temp.path());
        refusal(
            &lab.init(),
            if directory {
                &["has mode 0755", "D-36", "chmod 700", "nothing changed"]
            } else {
                &[
                    "not a real directory",
                    "D-36",
                    "another storeDirectory",
                    "nothing changed",
                ]
            },
        );
        assert_eq!(snapshot(lab.temp.path()), before);
    }
    let mut lab = Lab::new();
    lab.config["storeDirectory"] = json!(lab.temp.path().join("missing-parent/store"));
    lab.write();
    let before = snapshot(lab.temp.path());
    refusal(
        &lab.init(),
        &[
            "parent directory",
            "D-36",
            "create the parent",
            "nothing changed",
        ],
    );
    assert_eq!(snapshot(lab.temp.path()), before);
}

#[test]
fn init_refuses_an_identity_in_the_file_or_a_trust_domain_option() {
    let mut lab = Lab::new();
    lab.config["identity"] = json!("spiffe://pinned.test/conduit/controller");
    lab.write();
    let before = snapshot(lab.temp.path());
    refusal(
        &lab.init(),
        &["D-33", "remove `identity:`", "nothing changed"],
    );
    assert_eq!(snapshot(lab.temp.path()), before);
    for option in ["--trust-domain", "--label"] {
        let output = lab
            .command(&["controller", "init", option, "test"])
            .output()
            .unwrap();
        refusal(&output, &["unknown argument", option]);
        assert_eq!(snapshot(lab.temp.path()), before);
    }
}

#[test]
fn init_refuses_parent_links_and_overlapping_secret_directories() {
    for kind in ["parent-link", "inside-store", "around-store"] {
        let mut lab = Lab::new();
        let parent = lab.temp.path().join("parent");
        let wanted = parent.join("secret");
        match kind {
            "parent-link" => {
                let real = lab.temp.path().join("real");
                fs::create_dir(&real).unwrap();
                std::os::unix::fs::symlink(real, &parent).unwrap();
                lab.config["secretsDirectory"] = json!(wanted);
            }
            "inside-store" => lab.config["secretsDirectory"] = json!(lab.store.join("entry")),
            _ => lab.config["storeDirectory"] = json!(lab.secrets.join("store")),
        }
        lab.write();
        let before = snapshot(lab.temp.path());
        let output = lab.command(&["controller", "init"]).output().unwrap();
        refusal(
            &output,
            &[
                "secretsDirectory",
                if kind == "parent-link" {
                    "symbolic link"
                } else {
                    "storeDirectory"
                },
            ],
        );
        assert_eq!(before, snapshot(lab.temp.path()));
    }
}

#[test]
fn run_refuses_before_opening() {
    let mut lab = Lab::new();
    let initialized = lab.initialized();
    let base = lab.config.clone();
    let _lease = lab.hold_writer_lease();
    // The kind the Lab did not name: refused before opening, by name (D-36).
    let other = match conduitd::store_checks::kind() {
        conduitd::StoreKind::File => conduitd::StoreKind::Sqlite,
        conduitd::StoreKind::Sqlite => conduitd::StoreKind::File,
    };
    let says = format!("says store: {}", other.name());
    for (key, value, words) in [
        (
            "role",
            json!("machine"),
            vec!["role: machine", "D-32", "set `role: controller`"],
        ),
        (
            "store",
            json!(other.name()),
            vec!["store refused", says.as_str(), "D-36", "export and import"],
        ),
        (
            "storeDirectory",
            json!(lab.temp.path().join("missing")),
            vec!["holds no store", "conduitd controller init", "D-33"],
        ),
        (
            "secretsDirectory",
            json!(lab.temp.path().join("missing-secrets")),
            vec!["secretsDirectory", "0700", "D-36", "create it"],
        ),
        (
            "identity",
            json!("spiffe://other.test/conduit/controller"),
            vec![
                "other.test",
                initialized["identity"].as_str().unwrap(),
                "D-33",
                "set identity:",
                "or remove it",
            ],
        ),
        (
            "listen",
            json!({"local":"http://127.0.0.1:1/mcp"}),
            vec![
                "http://127.0.0.1:1/mcp",
                "http://127.0.0.1:3000/mcp",
                "fixed token audience",
                "D-33",
                "remove listen.local",
            ],
        ),
    ] {
        lab.config = base.clone();
        lab.config[key] = value;
        lab.write();
        let before = snapshot(lab.temp.path());
        let output = lab.command(&["run"]).output().unwrap();
        refusal(&output, &words);
        refusal(
            &output,
            &[if key == "store" {
                "Nothing was opened or changed"
            } else {
                "nothing changed"
            }],
        );
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            !error.contains("active shell") && !error.contains("Some(") && !error.contains("None")
        );
        assert_eq!(snapshot(lab.temp.path()), before);
    }
    lab.config = base;
    lab.config["identity"] = initialized["identity"].clone();
    lab.write();
    for kind in ["mode", "file", "link"] {
        let wrong = lab.temp.path().join(kind);
        match kind {
            "mode" => {
                fs::create_dir(&wrong).unwrap();
                fs::set_permissions(&wrong, fs::Permissions::from_mode(0o755)).unwrap();
            }
            "file" => fs::write(&wrong, b"fixture").unwrap(),
            _ => std::os::unix::fs::symlink(&lab.secrets, &wrong).unwrap(),
        }
        lab.config["secretsDirectory"] = json!(wrong);
        lab.write();
        let before = snapshot(lab.temp.path());
        refusal(
            &lab.command(&["run"]).output().unwrap(),
            &[
                "secretsDirectory",
                "real directory",
                "0700",
                "D-36",
                "create it",
                match kind {
                    "mode" => "a directory",
                    "file" => "a file",
                    _ => "a symbolic link",
                },
                "nothing changed",
            ],
        );
        assert_eq!(snapshot(lab.temp.path()), before);
    }
    lab.config["secretsDirectory"] = json!(lab.secrets);
    lab.write();
    fs::write(lab.store.join("controller-id"), "invalid-identity").unwrap();
    let before = snapshot(lab.temp.path());
    refusal(
        &lab.command(&["run"]).output().unwrap(),
        &[
            "invalid identity",
            "FST-007",
            "restore controller-id",
            "nothing changed",
        ],
    );
    assert_eq!(snapshot(lab.temp.path()), before);
    fs::remove_file(lab.store.join("controller-id")).unwrap();
    let before = snapshot(lab.temp.path());
    refusal(
        &lab.command(&["run"]).output().unwrap(),
        &[
            "controller-id",
            "missing or unreadable",
            "D-33",
            "restore controller-id",
            "backup",
            "nothing changed",
        ],
    );
    assert_eq!(snapshot(lab.temp.path()), before);
    fs::write(
        lab.store.join("controller-id"),
        initialized["identity"].as_str().unwrap(),
    )
    .unwrap();
    let address = lab.store.join("controller-url.json");
    for missing in [false, true] {
        if missing {
            fs::remove_file(&address).unwrap();
        } else {
            fs::write(&address, b"invalid JSON").unwrap();
        }
        let before = snapshot(lab.temp.path());
        refusal(
            &lab.command(&["run"]).output().unwrap(),
            &[
                "listen.local",
                "D-33",
                "make a new store with conduitd controller init",
                "nothing changed",
            ],
        );
        assert_eq!(snapshot(lab.temp.path()), before);
    }
}

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn run_serves_with_its_identity_pinned() {
    let mut lab = Lab::new();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    drop(listener);
    lab.config["listen"] = json!({"local":url});
    lab.write();
    let initialized = lab.initialized();
    lab.config["identity"] = initialized["identity"].clone();
    let machine = lab.controller_machine();
    let report = || {
        let document = conduitd::store_checks::committed_document(&lab.store);
        document["machine_reports"][machine["id"].as_str().unwrap()].clone()
    };
    let initial = report();
    for key in ["lease", "platform", "type"] {
        lab.config["machine"][key] = machine[key].clone();
    }
    lab.config.as_object_mut().unwrap().remove("listen");
    lab.write();
    let mut server = Server(
        lab.command(&["run"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let stdout = server.0.stdout.take().unwrap();
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        BufReader::new(stdout).read_line(&mut line).unwrap();
        let _ = send.send(line);
    });
    let ready = wait_support::receive("controller ready line", wait_support::HANG, &receive);
    let domain = initialized["identity"]
        .as_str()
        .unwrap()
        .split('/')
        .nth(2)
        .unwrap();
    let file = lab
        .temp
        .path()
        .join("client/machine-role")
        .join(format!("{:x}", Sha256::digest(domain)))
        .join("epoch");
    assert_eq!(fs::read_to_string(file).unwrap(), "1");
    assert_eq!(
        serde_json::from_str::<Value>(&ready).unwrap(),
        json!({"ready":{"socket":lab.store.canonicalize().unwrap().join("client.sock"),"controller":domain}})
    );
    let refreshed = report();
    assert_eq!(lab.controller_machine(), machine);
    assert_eq!(refreshed["legacy"], initial["legacy"]);
    let version = &refreshed["observed"]["conduitdVersion"];
    assert_eq!(version["value"], env!("CARGO_PKG_VERSION"));
    assert_ne!(
        version["heartbeat"],
        initial["observed"]["conduitdVersion"]["heartbeat"]
    );
    assert_eq!(
        version["transition"],
        initial["observed"]["conduitdVersion"]["transition"]
    );
    let output = Command::new(env!("CARGO_BIN_EXE_fixture-installation"))
        .args(["tools", "--store"])
        .arg(&lab.store)
        .env("HOME", lab.temp.path())
        .env("CONDUIT_CONFIG_DIR", lab.temp.path().join("client"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        fs::read_to_string(lab.store.join("controller-id")).unwrap(),
        initialized["identity"].as_str().unwrap()
    );
}

#[test]
#[cfg(target_os = "macos")]
fn the_default_file_is_the_macs_path() {
    let lab = Lab::new();
    let directory = lab.temp.path().join("Library/Application Support/Conduit");
    fs::create_dir_all(&directory).unwrap();
    fs::copy(&lab.file, directory.join("conduitd.yaml")).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_conduitd"))
        .args(["controller", "init"])
        .env("HOME", lab.temp.path())
        .env("CONDUIT_CONFIG_DIR", lab.temp.path().join("client"))
        .output()
        .unwrap();
    refusal(&output, &["CNF-002", "console-v1"]);
    assert!(!lab.store.exists());
    fs::write(directory.join("conduitd.yaml"), b"role: invalid").unwrap();
    let invalid = Command::new(env!("CARGO_BIN_EXE_conduitd"))
        .args(["controller", "init"])
        .env("HOME", lab.temp.path())
        .output()
        .unwrap();
    refusal(&invalid, &["conduitd.yaml", "role"]);
}

const FILE_STORE: &str = conduitd::store_checks::FILE_STORE;
const SQLITE_STORE: &str = conduitd::store_checks::SQLITE_STORE;

impl Lab {
    fn listening(&mut self) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        drop(listener);
        self.config["listen"] = json!({"local":url});
        self.write();
    }
    fn serve(&self) -> Server {
        let mut server = Server(
            self.command(&["run"])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let stdout = server.0.stdout.take().unwrap();
        let (send, receive) = mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            BufReader::new(stdout).read_line(&mut line).unwrap();
            let _ = send.send(line);
        });
        let ready = wait_support::receive("controller ready line", wait_support::HANG, &receive);
        assert!(ready.contains("\"ready\""), "{ready}");
        server
    }
    fn cli(&self, command: &str) -> Output {
        Command::new(env!("CARGO_BIN_EXE_fixture-installation"))
            .args([command, "--store"])
            .arg(&self.store)
            .env("HOME", self.temp.path())
            .env("CONDUIT_CONFIG_DIR", self.temp.path().join("client"))
            .output()
            .unwrap()
    }
    fn assert_marker_refusal(&self, path: &Path, words: &[&str]) {
        let bytes = fs::read(path).unwrap();
        for held in [false, true] {
            let _lease = held.then(|| self.hold_writer_lease());
            // records opens a writer and can fall back to a serving controller.
            // tools reads the snapshot directly, without the lease.
            for output in [
                self.command(&["run"]).output().unwrap(),
                self.cli("records"),
                self.cli("tools"),
            ] {
                refusal(&output, words);
                assert!(output.stdout.is_empty());
            }
            assert_eq!(fs::read(path).unwrap(), bytes);
        }
    }
}

fn stop(server: &mut Server) {
    let pid = server.0.id().to_string();
    assert!(
        Command::new("kill")
            .args(["-TERM", &pid])
            .status()
            .unwrap()
            .success()
    );
    let status = wait_support::child("conduitd run to stop", wait_support::HANG, &mut server.0);
    assert!(status.success(), "{status}");
}

#[test]
fn the_other_kind_of_store_is_refused_unchanged() {
    for (held, named, file) in [
        (
            conduitd::StoreKind::File,
            conduitd::StoreKind::Sqlite,
            FILE_STORE,
        ),
        (
            conduitd::StoreKind::Sqlite,
            conduitd::StoreKind::File,
            SQLITE_STORE,
        ),
    ] {
        let mut lab = Lab::new();
        lab.config["store"] = json!(held.name());
        lab.write();
        lab.initialized();
        lab.config["store"] = json!(named.name());
        lab.write();
        let before = snapshot(lab.temp.path());
        let says = format!("{} says store: {}", lab.file.display(), named.name());
        let keep = format!("set store: {}", held.name());
        refusal(
            &lab.command(&["run"]).output().unwrap(),
            &[
                "store refused",
                lab.store.to_str().unwrap(),
                file,
                &says,
                &keep,
                "D-36",
                "Nothing was opened or changed",
            ],
        );
        assert_eq!(snapshot(lab.temp.path()), before);
        refusal(&lab.init(), &["already holds a store", "nothing changed"]);
        assert_eq!(snapshot(lab.temp.path()), before);
    }
}

#[test]
fn two_stores_in_one_directory_are_refused() {
    let lab = Lab::new();
    lab.initialized();
    // Stores are told apart by their files alone, so any file of the other name is a store.
    let other = match conduitd::store_checks::kind() {
        conduitd::StoreKind::File => SQLITE_STORE,
        conduitd::StoreKind::Sqlite => FILE_STORE,
    };
    fs::write(lab.store.join(other), b"another store").unwrap();
    fs::set_permissions(lab.store.join(other), fs::Permissions::from_mode(0o600)).unwrap();
    let before = snapshot(lab.temp.path());
    let both = format!("two stores ({FILE_STORE} and {SQLITE_STORE})");
    let words = [
        "store refused",
        both.as_str(),
        "never chooses",
        "D-36",
        "Move one away",
    ];
    refusal(&lab.command(&["run"]).output().unwrap(), &words);
    assert_eq!(snapshot(lab.temp.path()), before);
    // The conduit program reads no conduitd.yaml; its own open refuses the same.
    let output = Command::new(env!("CARGO_BIN_EXE_fixture-installation"))
        .args(["inspect", "--store"])
        .arg(&lab.store)
        .env("HOME", lab.temp.path())
        .env("CONDUIT_CONFIG_DIR", lab.temp.path().join("client"))
        .output()
        .unwrap();
    refusal(&output, &words);
    assert_eq!(snapshot(lab.temp.path()), before);
    refusal(&lab.init(), &["already holds a store", "nothing changed"]);
    assert_eq!(snapshot(lab.temp.path()), before);
}

#[test]
fn init_and_run_serve_a_sqlite_store() {
    let mut lab = Lab::new();
    lab.config["store"] = json!(conduitd::StoreKind::Sqlite.name());
    lab.listening();
    lab.initialized();
    let database = fs::symlink_metadata(lab.store.join(SQLITE_STORE)).unwrap();
    assert!(database.is_file());
    assert_eq!(database.mode() & 0o7777, 0o600);
    assert!(!lab.store.join(FILE_STORE).exists());
    for round in 0..2 {
        let mut server = lab.serve();
        let output = lab.cli("tools");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        if round == 1 {
            // A second controller is refused by the lease, as on the file store.
            refusal(&lab.command(&["run"]).output().unwrap(), &["active shell"]);
        }
        stop(&mut server);
    }
    assert!(!lab.store.join(FILE_STORE).exists());
}

// Make real frames for a valid but uninitialized document. The store normally
// truncates its WAL on each commit, so use its bundled SQLite for VACUUM.
fn default_image_wal(source: &Path) -> Vec<u8> {
    use std::ffi::{CString, c_char, c_int, c_void};
    use std::ptr::null_mut;
    type Callback =
        unsafe extern "C" fn(*mut c_void, c_int, *mut *mut c_char, *mut *mut c_char) -> c_int;
    unsafe extern "C" {
        fn sqlite3_open(path: *const c_char, db: *mut *mut c_void) -> c_int;
        fn sqlite3_exec(
            db: *mut c_void,
            sql: *const c_char,
            callback: Option<Callback>,
            arg: *mut c_void,
            error: *mut *mut c_char,
        ) -> c_int;
        fn sqlite3_close(db: *mut c_void) -> c_int;
    }
    let marker = vec![
        ("epoch".into(), "1".into()),
        ("controllerDocumentVersion".into(), "8".into()),
    ];
    conduit_store_sqlite::Store::open(source, marker)
        .unwrap()
        .commit(
            br#"{"allocated_ids":[],"instances":{"highWater":null,"rows":{}},"objects":[],"records":[],"started":false,"trust":"empty"}"#,
            &BTreeMap::new(),
        )
        .unwrap();
    let db_path = source.join(SQLITE_STORE);
    let path = CString::new(db_path.as_os_str().as_encoded_bytes()).unwrap();
    let mut db = null_mut();
    // SAFETY: both C strings outlive the calls. Only this test uses the
    // returned handle, until close. No callback or error buffer is requested.
    let sql = c"PRAGMA wal_autocheckpoint=0; VACUUM;";
    assert_eq!(unsafe { sqlite3_open(path.as_ptr(), &mut db) }, 0);
    let result = unsafe { sqlite3_exec(db, sql.as_ptr(), None, null_mut(), null_mut()) };
    let wal = fs::read(source.join(format!("{SQLITE_STORE}-wal")));
    assert_eq!(unsafe { sqlite3_close(db) }, 0);
    assert_eq!(result, 0);
    let frames = wal.unwrap();
    assert!(frames.len() > 32);
    frames
}

fn open_sqlite_for_creation(dir: &Path) -> conduitd::Result<conduitd::Shell> {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    conduitd::Shell::open(
        dir,
        conduitd::boundary::context(&repo)?,
        conduitd::Config {
            store: Some(conduitd::StoreKind::Sqlite),
            ..Default::default()
        },
    )
}

fn start_sqlite(shell: &conduitd::Shell) -> conduitd::Result<Value> {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/cases/conventions/s1/whole/case.yaml");
    let mut input = conduitd::boundary::value(&fixture)?["steps"][0]["input"].clone();
    input.as_object_mut().unwrap().remove("trustDomain");
    shell.submit(input, &conduitd::MissingExecutor)
}

#[test]
fn nonempty_journal_through_first_start() {
    let temp = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let dir = temp.path();
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
    let journal = dir.join("state.db-journal");
    fs::write(&journal, b"orphan").unwrap();
    let shell = open_sqlite_for_creation(dir).unwrap();
    let error = start_sqlite(&shell).unwrap_err();
    assert!(
        error.contains("D-36") && error.contains("state.db-journal"),
        "{error}"
    );
    assert_eq!(fs::read(&journal).unwrap(), b"orphan");
    assert!(!dir.join(SQLITE_STORE).exists());
}

#[test]
fn nonempty_wal_through_first_start() {
    let source = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let frames = default_image_wal(source.path());
    let temp = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let dir = temp.path();
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
    let wal = dir.join(format!("{SQLITE_STORE}-wal"));
    fs::write(&wal, &frames).unwrap();
    let shell = open_sqlite_for_creation(dir).unwrap();
    assert!(!conduitd::store_initialized(dir));
    assert!(!dir.join(format!("{SQLITE_STORE}-shm")).exists());
    for _ in 0..2 {
        let error = start_sqlite(&shell).unwrap_err();
        for word in [
            "state.db-wal",
            "D-36",
            "not published",
            "preserve",
            "empty directory",
        ] {
            assert!(error.contains(word), "{error}");
        }
        assert_eq!(fs::read(&wal).unwrap(), frames);
        assert!(!dir.join(SQLITE_STORE).exists());
        assert!(!dir.join("commit-measures.jsonl").exists());
        assert!(!shell.state().unwrap().started);
    }
    drop(shell);
    // An empty main file cannot legitimize these frames either.
    let db = dir.join(SQLITE_STORE);
    fs::write(&db, []).unwrap();
    fs::set_permissions(&db, fs::Permissions::from_mode(0o600)).unwrap();
    let error = open_sqlite_for_creation(dir).err().unwrap();
    assert!(
        error.contains("D-36") && error.contains("state.db-wal"),
        "{error}"
    );
    assert_eq!(fs::metadata(db).unwrap().len(), 0);
    assert_eq!(fs::read(wal).unwrap(), frames);

    // With its actual database the very same WAL must allow normal recovery.
    let original = source.path();
    fs::set_permissions(original, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(original.join(format!("{SQLITE_STORE}-wal")), frames).unwrap();
    let recovered = open_sqlite_for_creation(original).unwrap();
    assert!(!recovered.state().unwrap().started);
    let measure = fs::read(original.join("commit-measures.jsonl")).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&measure).unwrap()["input"],
        "recover"
    );
}

#[test]
fn linked_wal_through_first_start() {
    let temp = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let dir = temp.path().join("store");
    let shell = open_sqlite_for_creation(&dir).unwrap();
    let target = temp.path().join("empty");
    fs::write(&target, []).unwrap();
    let wal = dir.join(format!("{SQLITE_STORE}-wal"));
    // A check only at open would miss this entry. Even a link to an empty
    // regular file must not be followed or removed when publishing the store.
    std::os::unix::fs::symlink(&target, &wal).unwrap();
    let error = start_sqlite(&shell).unwrap_err();
    assert!(
        error.contains("D-36") && error.contains("state.db-wal"),
        "{error}"
    );
    assert_eq!(fs::read_link(wal).unwrap(), target);
    assert_eq!(fs::metadata(target).unwrap().len(), 0);
    assert!(!conduitd::store_initialized(&dir));
}

#[test]
fn empty_wal_through_first_start() {
    let temp = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let dir = temp.path().join("store");
    let shell = open_sqlite_for_creation(&dir).unwrap();
    let wal = dir.join(format!("{SQLITE_STORE}-wal"));
    fs::write(&wal, []).unwrap();
    assert_eq!(start_sqlite(&shell).unwrap()["started"], true);
    let disk = conduit_store_sqlite::read_only(&dir).unwrap().unwrap();
    let image: Value = serde_json::from_slice(&disk.committed.document).unwrap();
    assert_eq!(
        image,
        serde_json::to_value(shell.state().unwrap().as_ref()).unwrap()
    );
    assert_eq!(image["started"], true);
    assert_eq!(image["objects"].as_array().unwrap().len(), 10);
    assert_eq!(image["records"].as_array().unwrap().len(), 20);
}

#[test]
fn readers_leave_a_sqlite_store_unchanged() {
    let mut lab = Lab::new();
    lab.config["store"] = json!(conduitd::StoreKind::Sqlite.name());
    lab.listening();
    lab.initialized();
    let database = lab.store.join(SQLITE_STORE);
    let names = || {
        fs::read_dir(&lab.store)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.starts_with(SQLITE_STORE))
            .collect::<Vec<_>>()
    };
    let sorted = |mut names: Vec<String>| {
        names.sort();
        names
    };
    // Stopped: state.db is unchanged, and only SQLite's two sidecars appear.
    assert_eq!(names(), [SQLITE_STORE]);
    let bytes = fs::read(&database).unwrap();
    assert_eq!(
        conduitd::store_checks::committed_document(&lab.store)["started"],
        true
    );
    assert_eq!(fs::read(&database).unwrap(), bytes);
    let wal = format!("{SQLITE_STORE}-wal");
    let shm = format!("{SQLITE_STORE}-shm");
    assert_eq!(
        sorted(names()),
        [SQLITE_STORE.to_owned(), shm.clone(), wal.clone()]
    );
    for (name, length) in [(&wal, 0), (&shm, 32_768)] {
        let metadata = fs::symlink_metadata(lab.store.join(name)).unwrap();
        assert_eq!((metadata.len(), metadata.mode() & 0o7777), (length, 0o600));
    }
    // Running: the conduit program reads through the store and adds nothing.
    let mut server = lab.serve();
    let bytes = fs::read(&database).unwrap();
    let before = sorted(names());
    let output = lab.cli("tools");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fs::read(&database).unwrap(), bytes);
    assert_eq!(sorted(names()), before);
    stop(&mut server);
}

#[test]
fn damaged_sqlite_stores_are_refused_by_name() {
    for problem in ["mode", "type", "access"] {
        let mut lab = Lab::new();
        lab.config["store"] = json!(conduitd::StoreKind::Sqlite.name());
        lab.write();
        lab.initialized();
        let database = lab.store.join(SQLITE_STORE);
        let repair = match problem {
            "mode" => {
                fs::set_permissions(&database, fs::Permissions::from_mode(0o644)).unwrap();
                "set state.db to mode 0600"
            }
            "type" => {
                fs::rename(&database, lab.store.join("saved")).unwrap();
                fs::create_dir(&database).unwrap();
                "put the regular database file at state.db"
            }
            _ => {
                fs::create_dir(lab.store.join(format!("{SQLITE_STORE}-wal"))).unwrap();
                "check access to the store directory"
            }
        };
        let output = lab.command(&["run"]).output().unwrap();
        refusal(&output, &[repair, "D-36"]);
        assert!(!String::from_utf8_lossy(&output.stderr).contains("backup"));
    }
    for damage in ["bytes", "epoch"] {
        let mut lab = Lab::new();
        lab.config["store"] = json!(conduitd::StoreKind::Sqlite.name());
        lab.write();
        lab.initialized();
        let database = lab.store.join(SQLITE_STORE);
        fs::remove_file(&database).unwrap();
        let words = if damage == "bytes" {
            fs::write(&database, b"not a database").unwrap();
            fs::set_permissions(&database, fs::Permissions::from_mode(0o600)).unwrap();
            ["cannot be read", "D-36", "restore it from a backup"]
        } else {
            // A store made through the crate, whose marker says epoch 2.
            let marker = vec![
                ("epoch".to_owned(), "2".to_owned()),
                ("controllerDocumentVersion".to_owned(), "8".to_owned()),
            ];
            let mut store = conduit_store_sqlite::Store::open(&lab.store, marker).unwrap();
            store
                .commit(br#"{"started":true}"#, &BTreeMap::new())
                .unwrap();
            drop(store);
            ["is not a store this conduitd reads", "epoch: 2", "D-07"]
        };
        let bytes = fs::read(&database).unwrap();
        let output = lab.command(&["run"]).output().unwrap();
        refusal(&output, &words);
        refusal(
            &output,
            &[
                database.to_str().unwrap(),
                "state.db is unchanged",
                "open and close remove",
            ],
        );
        assert_eq!(fs::read(&database).unwrap(), bytes);
    }
}

// Both generations predate held login grants. Use a founding document without
// Agents so the marker, not an invalid login, must decide before epoch recovery.
fn refuse_previous_document(kind: &str, version: &str) {
    let mut lab = Lab::new();
    lab.config["store"] = json!(kind);
    lab.write();
    initialize_with_evidence(&lab, 3);
    let mut state = conduitd::store_checks::committed_document(&lab.store);
    assert!(state["trust"]["active"].get("recovery").is_some());
    assert!(state["instances"].is_object());
    if version == "6" {
        state.as_object_mut().unwrap().remove("instances");
    }
    let (path, found, expected, unchanged) = if kind == "file" {
        let path = lab.store.join(FILE_STORE);
        let mut wrapper: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let format = format!("conduit-store-file/{version}");
        wrapper["format"] = json!(format);
        wrapper["state"] = state;
        fs::write(&path, serde_json::to_vec(&wrapper).unwrap()).unwrap();
        (
            path,
            format,
            "conduit-store-file/8",
            "Nothing was opened or changed",
        )
    } else {
        let path = lab.store.join(SQLITE_STORE);
        let image = conduit_store_sqlite::read_only(&lab.store)
            .unwrap()
            .unwrap()
            .committed;
        fs::remove_file(&path).unwrap();
        let marker = vec![
            ("epoch".to_owned(), "1".to_owned()),
            ("controllerDocumentVersion".to_owned(), version.to_owned()),
        ];
        conduit_store_sqlite::Store::open(&lab.store, marker)
            .unwrap()
            .commit(&serde_json::to_vec(&state).unwrap(), &image.output_times)
            .unwrap();
        (
            path,
            format!("controllerDocumentVersion: {version}"),
            "controllerDocumentVersion: 8",
            "state.db is unchanged",
        )
    };
    let words = [
        "D-07",
        &found,
        expected,
        unchanged,
        "conduitd controller init",
        "new empty directory",
    ];
    lab.assert_marker_refusal(&path, &words);
    both_refuse(&lab, &words);
}

#[test]
fn file_refuses_version_7_before_recovery() {
    refuse_previous_document("file", "7");
}

#[test]
fn sqlite_refuses_version_7_before_recovery() {
    refuse_previous_document("sqlite", "7");
}

#[test]
fn file_refuses_version_6_before_recovery() {
    refuse_previous_document("file", "6");
}

#[test]
fn sqlite_refuses_version_6_before_recovery() {
    refuse_previous_document("sqlite", "6");
}

#[test]
fn old_file_marker_is_refused_even_with_a_writer() {
    let mut lab = Lab::new();
    lab.config["store"] = json!(conduitd::StoreKind::File.name());
    lab.listening();
    lab.initialized();
    let path = lab.store.join(FILE_STORE);
    let mut wrapper: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(wrapper["format"], "conduit-store-file/8");
    for prior in (1..=7).chain([9]) {
        wrapper["format"] = json!(format!("conduit-store-file/{prior}"));
        fs::write(&path, serde_json::to_vec(&wrapper).unwrap()).unwrap();
        lab.assert_marker_refusal(
            &path,
            &[
                path.to_str().unwrap(),
                &format!(r#"found format: "conduit-store-file/{prior}""#),
                "conduit-store-file/8",
                "D-07",
                "Nothing was opened or changed",
                "conduitd controller init",
                "new empty directory",
            ],
        );
    }
}

#[test]
fn sqlite_requires_the_machine_document_version() {
    let mut lab = Lab::new();
    lab.config["store"] = json!(conduitd::StoreKind::Sqlite.name());
    lab.listening();
    lab.initialized();
    let read = conduit_store_sqlite::read_only(&lab.store)
        .unwrap()
        .unwrap();
    assert_eq!(
        read.marker,
        [
            ("epoch".into(), "1".into()),
            ("controllerDocumentVersion".into(), "8".into())
        ]
    );
    let output = lab.cli("records");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!output.stdout.is_empty());

    // Recreate the same document with an epoch-only marker or an unsupported version.
    // The CLI also checks the marker when reading without the writer lease.
    let database = lab.store.join(SQLITE_STORE);
    fs::remove_file(&database).unwrap();
    for prior in [
        None,
        Some("1"),
        Some("2"),
        Some("3"),
        Some("4"),
        Some("5"),
        Some("6"),
        Some("7"),
        Some("9"),
    ] {
        if prior.is_some() {
            fs::remove_file(&database).unwrap();
        }
        let mut marker = vec![("epoch".to_owned(), "1".to_owned())];
        if let Some(version) = prior {
            marker.push(("controllerDocumentVersion".to_owned(), version.to_owned()));
        }

        let mut store = conduit_store_sqlite::Store::open(&lab.store, marker).unwrap();
        store
            .commit(&read.committed.document, &read.committed.output_times)
            .unwrap();
        drop(store);
        let found = prior.map_or_else(
            || "found epoch: 1".to_owned(),
            |version| format!("found epoch: 1, controllerDocumentVersion: {version}"),
        );
        let words = [
            database.to_str().unwrap(),
            &found,
            "controllerDocumentVersion: 8",
            "D-07",
            "state.db is unchanged",
            "conduitd controller init",
            "new empty directory",
        ];
        lab.assert_marker_refusal(&database, &words);
    }
}

#[test]
fn the_selector_picks_the_test_store() {
    for (value, made) in [
        ("file", Some(FILE_STORE)),
        ("sqlite", Some(SQLITE_STORE)),
        ("disk", None),
    ] {
        let temp = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
        let store = temp.path().join("store");
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "selector_child", "--nocapture"])
            .env("CONDUITD_TEST_STORE", value)
            .env("SELECTOR_CHILD_STORE", &store)
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&output.stderr);
        match made {
            Some(file) => {
                assert!(output.status.success(), "{error}");
                assert!(store.join(file).is_file(), "{value} made no {file}");
                let other = if file == FILE_STORE {
                    SQLITE_STORE
                } else {
                    FILE_STORE
                };
                assert!(!store.join(other).exists());
            }
            None => {
                assert!(!output.status.success());
                assert!(error.contains("CONDUITD_TEST_STORE") && error.contains("file or sqlite"));
                assert!(!store.exists(), "a refused selector created the store");
            }
        }
    }
}

#[test]
fn selector_child() {
    let Some(store) = std::env::var_os("SELECTOR_CHILD_STORE") else {
        return;
    };
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let context = conduitd::boundary::context(&repository).unwrap();
    let dir = Path::new(&store);
    let shell = conduitd::Shell::open(dir, context, conduitd::Config::default())
        .unwrap_or_else(|error| panic!("{error}"));
    assert!(!conduitd::store_initialized(dir));
    assert!(!dir.join(FILE_STORE).exists() && !dir.join(SQLITE_STORE).exists());
    let machine = conduitd::local_machine(BTreeMap::new()).unwrap();
    let reply = shell
        .submit(
            json!({"kind":"first-start","machine":machine}),
            &conduitd::MissingExecutor,
        )
        .unwrap();
    assert_eq!(reply["started"], true);
}

fn machine_refusal(lab: &Lab, words: &[&str]) {
    // A first SQLite read may create its sidecars. Check the cold directory
    // before mark reads anything, then compare the complete warm snapshot.
    let cold = snapshot(&lab.store);
    let output = lab.command(&["run"]).output().unwrap();
    refusal(&output, words);
    let mut after = snapshot(&lab.store);
    if lab.store.join(SQLITE_STORE).is_file() {
        refusal(
            &output,
            &[
                "committed store is unchanged",
                "state.db-wal",
                "state.db-shm",
            ],
        );
        for suffix in ["-wal", "-shm"] {
            let path = lab.store.join(format!("{SQLITE_STORE}{suffix}"));
            if !cold.contains_key(&path) && after.remove(&path).is_some() {
                assert!(fs::symlink_metadata(&path).unwrap().is_file());
                if suffix == "-wal" {
                    assert_eq!(fs::metadata(&path).unwrap().len(), 0);
                }
            }
        }
    } else {
        refusal(&output, &["nothing changed"]);
    }
    assert_eq!(after, cold);
    let committed = conduitd::store_checks::mark(&lab.store);
    let before = snapshot(&lab.store);
    refusal(&lab.command(&["run"]).output().unwrap(), words);
    assert_eq!(snapshot(&lab.store), before);
    assert_eq!(conduitd::store_checks::mark(&lab.store), committed);
}

#[test]
fn run_refuses_changes_to_the_controller_machine_declaration() {
    let mut lab = Lab::new();
    lab.initialized();
    let machine = lab.controller_machine();
    // A regression must fail the test rather than start a server.
    let _lease = lab.hold_writer_lease();
    for (key, changed) in [("lease", "1h"), ("platform", "other/arch")] {
        let stored = machine[key].as_str().unwrap();
        lab.config["machine"][key] = json!(changed);
        lab.write();
        machine_refusal(
            &lab,
            &[
                &format!("machine.{key} {changed}"),
                &format!("Set machine.{key} to {stored}"),
                "D-33",
                "make a new store with conduitd controller init",
            ],
        );
        lab.config["machine"].as_object_mut().unwrap().remove(key);
    }
    // An unsupported Type is rejected while parsing, before the first store read.
    lab.config["machine"]["type"] = json!("example.org/types#other.v1");
    lab.write();
    let before = snapshot(&lab.store);
    refusal(
        &lab.command(&["run"]).output().unwrap(),
        &[
            "example.org/types#other.v1",
            &format!("Set machine.type to {}", machine["type"].as_str().unwrap()),
            "D-33",
            "nothing changed",
        ],
    );
    assert_eq!(snapshot(&lab.store), before);
}

#[test]
fn init_and_run_check_the_controller_machine_name() {
    let mut lab = Lab::new();
    for name in ["management", "access", "core"] {
        lab.config["machine"]["name"] = json!(name);
        lab.write();
        refusal(
            &lab.init(),
            &[
                "machine.name",
                name,
                "management",
                "access",
                "core",
                "IFC-014",
                "nothing changed",
            ],
        );
        assert!(!lab.store.exists());
    }
    lab.config["machine"]["name"] = json!("workbench");
    lab.write();
    lab.initialized();
    lab.config["machine"]["name"] = json!("elsewhere");
    lab.write();
    machine_refusal(
        &lab,
        &[
            "machine.name",
            "workbench",
            "elsewhere",
            "Set machine.name to workbench",
            "select the store matching elsewhere",
            "D-33",
        ],
    );

    let mut document = conduitd::store_checks::committed_document(&lab.store);
    document["objects"]
        .as_array_mut()
        .unwrap()
        .retain(|o| o["kind"] != "Machine");
    let path = lab.store.join(FILE_STORE);
    if path.is_file() {
        let mut disk: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        disk["state"] = document;
        fs::write(path, serde_json::to_vec(&disk).unwrap()).unwrap();
    } else {
        let read = conduit_store_sqlite::read_only(&lab.store)
            .unwrap()
            .unwrap();
        let mut store = conduit_store_sqlite::Store::open(&lab.store, read.marker).unwrap();
        store
            .commit(
                &serde_json::to_vec(&document).unwrap(),
                &read.committed.output_times,
            )
            .unwrap();
    }
    machine_refusal(
        &lab,
        &[
            "no controller Machine",
            "D-33",
            "compatible store",
            "restore a compatible backup",
        ],
    );
}

fn unchanged_except_new_sidecars(lab: &Lab, before: Snapshot) {
    let mut after = snapshot(lab.temp.path());
    if lab.store.join(SQLITE_STORE).is_file() {
        for suffix in ["-wal", "-shm"] {
            let path = lab.store.join(format!("{SQLITE_STORE}{suffix}"));
            if !before.contains_key(&path) && after.remove(&path).is_some() {
                let meta = fs::symlink_metadata(path).unwrap();
                assert!(meta.is_file());
                if suffix == "-wal" {
                    assert_eq!(meta.len(), 0);
                }
            }
        }
    }
    assert_eq!(after, before);
}

fn both_refuse(lab: &Lab, words: &[&str]) {
    let project = lab.temp.path().join("project");
    fs::create_dir(&project).unwrap();
    let docs = [
        ("conduit.json", json!({"address":"example.org/test/repair"})),
        (
            "0.json",
            json!({"kind":"Pool","metadata":{"name":"test-pool"},"spec":{"type":"github.com/shrav-k/conduit/core#pool.v1"}}),
        ),
        (
            "1.json",
            json!({"kind":"Pool","metadata":{"name":"workspace"},"from":"test-pool"}),
        ),
    ];
    for (file, mut doc) in docs {
        doc["apiVersion"] = json!("github.com/shrav-k/conduit/v0");
        fs::write(project.join(file), doc.to_string()).unwrap();
    }
    let config = lab.temp.path().join("client");
    let mut register = Command::new(env!("CARGO_BIN_EXE_fixture-installation"));
    register
        .args(["register", "--store"])
        .arg(&lab.store)
        .arg(project)
        .env("HOME", lab.temp.path())
        .env("CONDUIT_CONFIG_DIR", &config);
    for mut command in [lab.command(&["run"]), register] {
        let before = snapshot(lab.temp.path());
        let result = wait_support::output("startup refusal", wait_support::HANG, &mut command);
        refusal(&result, words);
        if words[0] != "MCH-036" {
            assert!(!String::from_utf8_lossy(&result.stderr).contains("MCH-036"));
        }
        assert!(result.stdout.is_empty());
        unchanged_except_new_sidecars(lab, before);
    }
}

fn initialize_with_evidence(lab: &Lab, highest: u64) -> PathBuf {
    let initialized = lab.initialized();
    let domain = initialized["identity"]
        .as_str()
        .unwrap()
        .split('/')
        .nth(2)
        .unwrap();
    let config = lab.temp.path().join("client");
    let folder = config
        .join("machine-role")
        .join(format!("{:x}", Sha256::digest(domain)));
    assert!(!folder.exists());
    fs::create_dir_all(&folder).unwrap();
    for dir in [&folder, folder.parent().unwrap()] {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let file = folder.join("epoch");
    fs::write(&file, highest.to_string()).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    file
}

#[test]
fn stale_role_refuses_both_programs_before_recovery() {
    let lab = Lab::new();
    let path = initialize_with_evidence(&lab, 3);
    both_refuse(
        &lab,
        &[
            "MCH-036",
            "epoch 1",
            "epoch 3",
            "older store",
            path.to_str().unwrap(),
            "current user",
            "0700",
            "0600",
        ],
    );
}

#[test]
fn uncreatable_evidence_precedes_registration() {
    let lab = Lab::new();
    lab.initialized();
    let config = lab.temp.path().join("client");
    fs::create_dir(&config).unwrap();
    fs::set_permissions(&config, fs::Permissions::from_mode(0o500)).unwrap();
    both_refuse(
        &lab,
        &[
            "MCH-036",
            "Restore",
            config.to_str().unwrap(),
            "machine-role/",
            "/epoch",
            "write and search",
            "current user",
            "0700",
            "0600",
        ],
    );
}

#[test]
fn sqlite_snapshot_leaves_the_store_unchanged() {
    let mut lab = Lab::new();
    lab.config["store"] = json!("sqlite");
    lab.write();
    lab.initialized();
    let before = snapshot(lab.temp.path());
    assert!(before.contains_key(&lab.store.join(SQLITE_STORE)));
    let document = conduitd::store_checks::committed_document(&lab.store);
    assert_eq!(document["started"], true);
    assert_eq!(conduitd::store_checks::marker(&lab.store).1, 1);
    unchanged_except_new_sidecars(&lab, before);
}

#[test]
fn store_validation_precedes_stale_evidence() {
    // Pair each status mismatch with the same document marked unstarted.
    // Evidence 3 would mask it; evidence 1 would let the damaged store serve.
    for (problem, started, highest) in [
        ("version", true, 3),
        ("missing", true, 3),
        ("mismatch", true, 3),
        ("mismatch", false, 3),
        ("mismatch", true, 1),
        ("mismatch", false, 1),
        ("flag-only", false, 3),
        ("flag-only", false, 1),
    ] {
        let lab = Lab::new();
        initialize_with_evidence(&lab, highest);
        let mut doc = conduitd::store_checks::committed_document(&lab.store);
        assert_eq!(doc["started"], true);
        doc["started"] = json!(started);
        let core = doc["objects"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|o| o["kind"] == "Pool" && o["name"] == "core" && o.get("spec").is_none())
            .unwrap();
        assert_eq!(core["status"]["epoch"], 1);
        let expected: &[&str] = match problem {
            "version" | "mismatch" => {
                // Even a mismatched epoch cannot mask an incompatible document.
                core["status"]["epoch"] = json!(2);
                if problem == "version" {
                    &["D-07"]
                } else {
                    &["FST-007", "status epoch 2", "store epoch 1"]
                }
            }
            "missing" => {
                core["status"].as_object_mut().unwrap().remove("epoch");
                &["FST-007"]
            }
            "flag-only" => &["FST-007", "core Pool", "started"],
            _ => unreachable!(),
        };
        let file = lab.store.join(FILE_STORE);
        if file.is_file() {
            let mut disk: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
            if problem == "version" {
                disk["format"] = json!("conduit-store-file/1");
            }
            disk["state"] = doc;
            fs::write(file, serde_json::to_vec(&disk).unwrap()).unwrap();
        } else {
            let mut read = conduit_store_sqlite::read_only(&lab.store)
                .unwrap()
                .unwrap();
            if problem == "version" {
                fs::remove_file(lab.store.join(SQLITE_STORE)).unwrap();
                read.marker
                    .retain(|(k, _)| k != "controllerDocumentVersion");
            }
            let mut store = conduit_store_sqlite::Store::open(&lab.store, read.marker).unwrap();
            store
                .commit(
                    &serde_json::to_vec(&doc).unwrap(),
                    &read.committed.output_times,
                )
                .unwrap();
        }
        both_refuse(&lab, expected);
    }
}

fn previous_generation(sqlite: bool) {
    for namesake in [false, true] {
        let mut lab = Lab::new();
        lab.config["store"] = json!(if sqlite { "sqlite" } else { "file" });
        lab.listening();
        lab.initialized();
        let mut state = conduitd::store_checks::committed_document(&lab.store);
        let store = state["objects"].as_array_mut().unwrap().pop().unwrap();
        assert_eq!(store["name"], "store");
        state["records"].as_array_mut().unwrap().truncate(18);
        if namesake {
            state["objects"].as_array_mut().unwrap().push(json!({"kind":"Resource","name":"store","from":"user-defined","id":store["id"],"owner":store["owner"],"state":"ready","revision":"before"}));
        }
        let mut words = vec!["D-07", "conduitd controller init", "new empty directory"];
        let path = if sqlite {
            let path = lab.store.join(SQLITE_STORE);
            fs::remove_file(&path).unwrap();
            let mut db = conduit_store_sqlite::Store::open(
                &lab.store,
                vec![
                    ("epoch".into(), "1".into()),
                    ("controllerDocumentVersion".into(), "2".into()),
                ],
            )
            .unwrap();
            db.commit(&serde_json::to_vec(&state).unwrap(), &BTreeMap::new())
                .unwrap();
            words.extend([
                "controllerDocumentVersion: 2",
                "controllerDocumentVersion: 8",
            ]);
            path
        } else {
            let path = lab.store.join(FILE_STORE);
            fs::write(
                &path,
                json!({"format":"conduit-store-file/2","epoch":1,"state":state,"output_times":{}})
                    .to_string(),
            )
            .unwrap();
            words.extend(["conduit-store-file/2", "conduit-store-file/8"]);
            path
        };
        lab.assert_marker_refusal(&path, &words);
    }
}

#[test]
fn file_refuses_previous_generation() {
    previous_generation(false)
}

#[test]
fn sqlite_refuses_previous_generation() {
    previous_generation(true)
}

#[test]
fn store_grant_through_cli() {
    let mut lab = Lab::new();
    lab.listening();
    lab.initialized();
    let cli = |args: &[&str], success: bool| {
        let out = Command::new(env!("CARGO_BIN_EXE_fixture-installation"))
            .args(args)
            .arg("--store")
            .arg(&lab.store)
            .env("HOME", lab.temp.path())
            .env("CONDUIT_CONFIG_DIR", lab.temp.path().join("client"))
            .output()
            .unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        assert_eq!(
            out.status.success(),
            success,
            "{} {text}",
            String::from_utf8_lossy(&out.stderr)
        );
        if success {
            text
        } else {
            format!("{text}{}", String::from_utf8_lossy(&out.stderr))
        }
    };
    let inspect = || {
        let row = cli(&["inspect"], true)
            .lines()
            .map(|s| serde_json::from_str::<Value>(s).unwrap())
            .find(|v| v["object"]["kind"] == "Resource" && v["object"]["name"] == "store")
            .unwrap();
        let view = &row["result"]["structuredContent"];
        assert!(view["status"]["store"]["stateBytes"].as_u64().unwrap() > 0);
        assert!(!view.to_string().contains(lab.store.to_str().unwrap()));
        view["id"].clone()
    };
    let id = inspect();
    let mut server = lab.serve();
    assert_eq!(id, inspect());
    let tool = "meter.store-size.v1";
    assert!(!cli(&["tools"], true).contains(tool));
    stop(&mut server);
    let project = lab.temp.path().join("project");
    fs::create_dir(&project).unwrap();
    let api = "github.com/shrav-k/conduit/v0";
    fs::write(
        project.join("conduit.json"),
        json!({"apiVersion":api,"address":"example.org/meter"}).to_string(),
    )
    .unwrap();
    fs::write(project.join("template.json"),json!({"apiVersion":api,"kind":"Conduit","metadata":{"name":"measure"},"spec":{"protocol":"mcp","operations":["github.com/shrav-k/conduit/core#store-size.v1"]}}).to_string()).unwrap();
    fs::write(project.join("object.json"),json!({"apiVersion":api,"kind":"Conduit","metadata":{"name":"meter"},"from":"measure","consumer":{"kind":"Interface","name":"root"},"target":{"kind":"Resource","name":"store"}}).to_string()).unwrap();
    cli(&["register", project.to_str().unwrap()], true);
    for close in [false, true] {
        let mut server = lab.serve();
        assert!(cli(&["tools"], true).contains(tool));
        let reply: Value = serde_json::from_str(&cli(&["call", tool, "{}"], true)).unwrap();
        let status = &reply["structuredContent"];
        assert!(status["stateBytes"].as_u64().unwrap() > 0);
        assert_eq!(status["warning"], false);
        eprintln!("{tool} structuredContent {status}");
        if close {
            cli(&["call", "access.close.v1", r#"{"conduit":"meter"}"#], true);
            assert!(!cli(&["tools"], true).contains(tool));
            let refused = cli(&["call", tool, "{}"], false);
            assert!(
                refused.contains("ACC-001") && !refused.contains("stateBytes"),
                "{refused}"
            );
        }
        stop(&mut server);
    }
    assert_eq!(id, inspect());
}

// Linux gives a directory made inside a setgid directory the setgid bit, whatever mode
// mkdir asks for; macOS does not. Darwin's listener also refuses a group-writable ancestor
// of the client socket (IFC-061), so there the shared parent omits group write.
mod setgid_parent {
    use super::*;
    use std::os::unix::fs::FileTypeExt;

    const SHARED: u32 = if cfg!(target_os = "linux") {
        0o2770
    } else {
        0o2750
    };

    fn mode(path: &Path, expected: u32) {
        let actual = fs::symlink_metadata(path).unwrap().mode() & 0o7777;
        assert_eq!(
            actual, expected,
            "{path:?} has mode {actual:04o}, expected {expected:04o}"
        );
    }

    fn shared(path: &Path) {
        fs::set_permissions(path, fs::Permissions::from_mode(SHARED)).unwrap();
        mode(path, SHARED);
    }

    // Every directory in the store is exactly 0700, but sealed program copies (0555).
    fn store_directories(store: &Path) {
        fn visit(path: &Path, sealed: bool) {
            let metadata = fs::symlink_metadata(path).unwrap();
            if !metadata.is_dir() {
                return;
            }
            let name = path.file_name().unwrap().to_string_lossy();
            let sealed = sealed
                || (path.parent().and_then(Path::file_name) == Some("programs".as_ref())
                    && !name.starts_with(".building-"));
            mode(path, if sealed { 0o555 } else { 0o700 });
            for entry in fs::read_dir(path).unwrap() {
                visit(&entry.unwrap().path(), sealed);
            }
        }
        visit(store, false);
    }

    #[test]
    fn controller_init_and_run_under_a_shared_parent() {
        let mut lab = Lab::new();
        let base = lab.temp.path().to_owned();
        shared(&base);
        lab.secrets = base.join("private/secrets");
        lab.config["secretsDirectory"] = json!(lab.secrets);
        lab.listening();
        assert_eq!(lab.initialized()["epoch"], 1);
        assert_eq!(conduitd::store_checks::marker(&lab.store).1, 1);
        mode(&base.join("private"), 0o700);
        mode(&lab.secrets, 0o700);
        mode(&lab.store, 0o700);
        for file in conduitd::store_checks::store_files(&lab.store) {
            mode(&file, 0o600);
        }
        let mut server = lab.serve();
        for name in ["work", "programs", "run-groups"] {
            mode(&lab.store.join(name), 0o700);
        }
        store_directories(&lab.store);
        mode(&base.join("client"), 0o700);
        mode(&base, SHARED);
        stop(&mut server);
    }

    #[test]
    fn run_creates_epoch_evidence_under_a_shared_parent() {
        let mut lab = Lab::new();
        lab.listening();
        lab.initialized();
        let config = lab.temp.path().join("client");
        let role = config.join("machine-role");
        assert!(!role.exists(), "init already made {role:?}");
        if config.exists() {
            shared(&config);
        } else {
            shared(lab.temp.path());
        }
        let mut server = lab.serve();
        mode(&role, 0o700);
        for entry in fs::read_dir(&role).unwrap() {
            let domain = entry.unwrap().path();
            mode(&domain, 0o700);
            mode(&domain.join("epoch"), 0o600);
        }
        stop(&mut server);
    }

    #[test]
    fn client_socket_parent_is_private_at_bind() {
        let mut lab = Lab::new();
        let shared_parent = lab.temp.path().join("shared");
        fs::create_dir(&shared_parent).unwrap();
        shared(&shared_parent);
        lab.store = shared_parent.join("store");
        lab.config["storeDirectory"] = json!(lab.store);
        lab.listening();
        lab.initialized();
        mode(&lab.store, 0o700);
        let mut server = lab.serve();
        let socket = lab.store.join("client.sock");
        assert!(
            fs::symlink_metadata(&socket)
                .unwrap()
                .file_type()
                .is_socket()
        );
        mode(&socket, 0o600);
        store_directories(&lab.store);
        stop(&mut server);
    }
}
