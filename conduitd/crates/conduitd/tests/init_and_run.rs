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
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("conduitd.yaml");
        let store = temp.path().join("store");
        let secrets = temp.path().join("secrets");
        let config = json!({"role":"controller","store":"file","storeDirectory":store,"secretsDirectory":secrets});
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
    fn initialized(&self) -> Value {
        let output = self.init();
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
        let disk: Value =
            serde_json::from_slice(&fs::read(lab.store.join("state.json")).unwrap()).unwrap();
        assert_eq!(disk["format"], "conduit-store-file/1");
        assert_eq!(disk["epoch"], 1);
        assert!(disk.get("version").is_none());
        assert_eq!(disk["state"]["objects"][0]["status"]["trustDomain"], domain);
        let secrets = fs::symlink_metadata(&lab.secrets).unwrap();
        assert!(secrets.is_dir());
        assert_eq!(secrets.mode() & 0o7777, 0o700);
        assert_eq!(secrets.uid(), unsafe { libc::geteuid() });
    }
    assert_ne!(domains[0], domains[1]);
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
fn run_refuses_before_opening() {
    let mut lab = Lab::new();
    let initialized = lab.initialized();
    let base = lab.config.clone();
    let lease = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(lab.store.join("writer.lock"))
        .unwrap();
    lease.try_lock_exclusive().unwrap();
    for (key, value, words) in [
        (
            "role",
            json!("machine"),
            vec!["role: machine", "D-32", "set `role: controller`"],
        ),
        (
            "store",
            json!("sqlite"),
            vec!["store: sqlite", "no SQLite store", "store: file"],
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
        refusal(&output, &["nothing changed"]);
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
    assert_eq!(
        serde_json::from_str::<Value>(&ready).unwrap(),
        json!({"ready":{"store":lab.store.canonicalize().unwrap(),"url":url}})
    );
    let output = Command::new(env!("CARGO_BIN_EXE_conduit"))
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
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(lab.store.join("controller-id").is_file());
}
