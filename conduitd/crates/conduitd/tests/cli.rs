mod conduitd_support;
mod wait_support;
use serde_json::Value;
use std::path::Path;
use std::process::{Command, Output};

#[test]
fn serve_and_init_store_name_conduitd() {
    let parent = tempfile::tempdir().unwrap();
    let store = parent.path().join("unopened");
    for arguments in [
        vec!["serve", "--help"],
        vec!["serve", "--https-roots", "/nonexistent-roots"],
        vec!["init", "--store", store.to_str().unwrap()],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_conduit"))
            .args(&arguments)
            .env("HOME", parent.path())
            .output()
            .unwrap();
        assert!(!output.status.success());
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains(if arguments[0] == "serve" {
            "conduitd run"
        } else {
            "conduitd controller init"
        }));
        assert!(
            error.contains("conduitd --help")
                && error.contains("D-32")
                && error.contains("nothing was written")
        );
        assert!(!store.exists());
    }
    let output = Command::new(env!("CARGO_BIN_EXE_conduit"))
        .args(["init", "--grace-period-seconds", "1"])
        .env("HOME", parent.path())
        .current_dir(parent.path())
        .output()
        .unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("belonged to conduit serve")
            && error.contains("conduitd run")
            && error.contains("stop.gracePeriodSeconds")
            && error.contains("D-32")
    );
    assert!(!parent.path().join("conduit.yaml").exists());
}

#[test]
fn conduitd_version_names_the_crate_version_and_the_commit() {
    let parent = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_conduitd"))
        .arg("--version")
        .env("HOME", parent.path())
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap().trim(),
        conduitd::daemon::version_line()
    );
    assert!(
        conduitd::daemon::version_line()
            .starts_with(&format!("conduitd {} (commit ", env!("CARGO_PKG_VERSION")))
    );
    for args in [vec![], vec!["--help"], vec!["controller", "--help"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_conduitd"))
            .args(args)
            .env("HOME", parent.path())
            .output()
            .unwrap();
        assert!(output.status.success());
        let help = String::from_utf8(output.stdout).unwrap();
        assert!(
            help.contains("controller init")
                && help.contains("conduitd run")
                && help.contains("--config FILE")
        );
    }
    let output = Command::new(env!("CARGO_BIN_EXE_conduitd"))
        .arg("controller")
        .env("HOME", parent.path())
        .output()
        .unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("controller needs a verb")
            && error.contains("this build has init")
            && error.contains("D-32")
    );
    let output = Command::new(env!("CARGO_BIN_EXE_conduitd"))
        .arg("unknown")
        .env("HOME", parent.path())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("unknown command \"unknown\"; run conduitd --help for commands")
    );
}

#[test]
fn plan_and_apply_are_unknown_commands() {
    for args in [
        vec!["plan"],
        vec!["apply"],
        vec!["plan", "./project"],
        vec!["apply", "--replace", "shared"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_conduit"))
            .args(&args)
            .output()
            .unwrap();
        assert!(!output.status.success());
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.contains("D-32: unknown command"));
        assert!(error.contains("Use conduit --help to list commands"));
        assert!(error.contains("No request was sent"));
        assert!(!error.contains(args[0]));
        assert!(!error.contains("unknown argument"));
    }
    let output = Command::new(env!("CARGO_BIN_EXE_conduit"))
        .args(["plan", "--help"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("D-32: help for unknown command"));
    assert!(error.contains("Use conduit --help to list commands"));
    assert!(error.contains("No request was sent"));
    assert!(!error.contains("plan"));
    let output = Command::new(env!("CARGO_BIN_EXE_conduit"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(output.status.success());
    let help = String::from_utf8(output.stdout).unwrap();
    assert!(!help.contains("conduit plan"));
    assert!(!help.contains("conduit apply"));
}

fn command(store: &Path, verb: &str, extra: &[&str]) -> Output {
    let output = conduitd_support::command(store, verb, extra)
        .output()
        .unwrap();
    if verb == "inspect" {
        let rows: Vec<Value> = String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert!(!rows.is_empty());
        assert_eq!(
            output.status.success(),
            rows.iter()
                .all(|r| conduitd::author::succeeded(&r["result"]))
        );
        return output;
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

#[test]
fn init_inspect_and_export() {
    let parent = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let store = parent.path().join("store");
    let first = command(&store, "init", &[]);
    assert_eq!(
        conduitd_support::first_reply(&first.stdout)["started"],
        true
    );
    let state = conduitd::store_checks::committed_document(&store);
    let ids: Vec<_> = state["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["id"].clone())
        .collect();
    let before = conduitd::store_checks::mark(&store);
    let repeated = conduitd_support::command(&store, "init", &[])
        .output()
        .unwrap();
    assert!(!repeated.status.success());
    assert!(String::from_utf8_lossy(&repeated.stderr).contains("already holds a store"));
    assert!(conduitd::store_checks::unchanged(&store, &before));
    let inspection = command(&store, "inspect", &[]);
    let inspection: String = String::from_utf8(inspection.stdout).unwrap();
    let lines: Vec<Value> = inspection
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert!(
        lines
            .iter()
            .any(|v| v["object"]["name"] == "root" && v["result"]["isError"] == false)
    );
    let machine = lines
        .iter()
        .find(|row| row["object"]["name"] == "local")
        .unwrap();
    let view = &machine["result"]["structuredContent"];
    assert_eq!(view["status"]["available"], true);
    assert_eq!(
        view["status"]["facts"]["conduitdVersion"],
        env!("CARGO_PKG_VERSION")
    );
    assert!(view["status"].get("labels").is_none());
    assert!(
        view["records"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["data"]["check"] == "first-start" && r["data"]["target"] == view["id"])
    );
    let records = command(&store, "records", &[]);
    let exported: Vec<Value> = String::from_utf8(records.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let after = conduitd::store_checks::committed_document(&store);
    assert_eq!(exported, after["records"].as_array().unwrap().clone());
    assert_eq!(
        ids,
        after["objects"].as_array().unwrap()[..10]
            .iter()
            .map(|v| v["id"].clone())
            .collect::<Vec<_>>()
    );
}

#[test]
fn serve_management_commands_and_fixed_audience() {
    let parent = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let store = parent.path().join("store");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let url = format!("http://127.0.0.1:{port}/mcp");
    command(&store, "init", &["--url", &url]);
    let different =
        conduitd_support::command(&store, "serve", &["--url", "http://127.0.0.1:1/mcp"])
            .env("CONDUIT_CONFIG_DIR", parent.path().join("config"))
            .output()
            .unwrap();
    assert!(!different.status.success());
    assert!(String::from_utf8_lossy(&different.stderr).contains("fixed token audience"));
    struct Server(std::process::Child);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut server = Server(
        conduitd_support::command(&store, "serve", &[])
            .env("CONDUIT_CONFIG_DIR", parent.path().join("config"))
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap(),
    );
    wait_support::until(
        "server port",
        wait_support::HANG,
        std::time::Duration::from_millis(20),
        || {
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                return true;
            }
            assert!(server.0.try_wait().unwrap().is_none(), "server exited");
            false
        },
    );
    let tools = command(&store, "tools", &[]);
    let tools: Value = serde_json::from_slice(&tools.stdout).unwrap();
    assert_eq!(tools["cacheScope"], "private");
    assert!(
        tools["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "access.close.v1")
    );
    let result = command(
        &store,
        "call",
        &[
            "management.inspect.v1",
            r#"{"object":{"kind":"Interface","name":"root"}}"#,
        ],
    );
    let result: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(result["isError"], false);
    // Several separate author processes initialize and send requests concurrently.
    // Serial repeats also cover the intermittent sequential failure in the run.
    for _ in 0..2 {
        std::thread::scope(|scope| {
            let threads: Vec<_> = (0..8)
                .map(|i| {
                    let store = &store;
                    scope.spawn(move || {
                        if i % 2 == 0 {
                            command(store, "tools", &[]);
                        } else {
                            command(
                                store,
                                "call",
                                &[
                                    "management.inspect.v1",
                                    r#"{"object":{"kind":"Interface","name":"root"}}"#,
                                ],
                            );
                        }
                    })
                })
                .collect();
            for thread in threads {
                thread.join().unwrap();
            }
        });
    }
    let failed = Command::new(env!("CARGO_BIN_EXE_fixture-installation"))
        .env("CONDUIT_CONFIG_DIR", parent.path().join("config"))
        .args(["call", "--store"])
        .arg(&store)
        .args([
            "management.inspect.v1",
            r#"{"object":{"kind":"Resource","name":"absent"}}"#,
        ])
        .output()
        .unwrap();
    assert!(!failed.status.success());
    assert!(serde_json::from_slice::<Value>(&failed.stdout).is_ok());
    let tools_by_kind = command(&store, "tools", &["--as", "Interface/root"]);
    assert_eq!(
        serde_json::from_slice::<Value>(&tools_by_kind.stdout).unwrap()["tools"],
        tools["tools"]
    );
    let absent = Command::new(env!("CARGO_BIN_EXE_fixture-installation"))
        .env("CONDUIT_CONFIG_DIR", parent.path().join("config"))
        .args(["tools", "--store"])
        .arg(&store)
        .args(["--as", "Agent/absent"])
        .output()
        .unwrap();
    assert!(!absent.status.success());
    assert!(String::from_utf8_lossy(&absent.stderr).contains("does not exist"));

    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let context = conduitd::boundary::context(&repo).unwrap();
    let api = conduit_loader::Specification::read(&repo.join("spec"))
        .unwrap()
        .names()
        .api_version
        .clone();
    let core = context.core_package;
    let project = parent.path().join("partial");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(
        project.join("conduit.json"),
        serde_json::json!({"apiVersion":api,"address":"example.org/test/partial"}).to_string(),
    )
    .unwrap();
    let docs = serde_json::json!([
        {"apiVersion":api,"kind":"Type","metadata":{"name":"empty.v1"},"spec":{"family":"Resource","machine":"none","schema":{"type":"object"},"offers":[],"requires":[]}},
        {"apiVersion":api,"kind":"Pool","metadata":{"name":"team-template"},"spec":{"type":format!("{core}#pool.v1")}},
        {"apiVersion":api,"kind":"Pool","metadata":{"name":"team"},"from":"team-template"},
        {"apiVersion":api,"kind":"Conduit","metadata":{"name":"team-inspection"},"spec":{"protocol":"mcp","operations":[format!("{core}#inspect.v1")]}},
        {"apiVersion":api,"kind":"Conduit","metadata":{"name":"root-team-inspection"},"from":"team-inspection","consumer":{"kind":"Interface","name":"root"},"target":{"kind":"Pool","name":"team"}},
        {"apiVersion":api,"kind":"Resource","metadata":{"name":"empty-template"},"spec":{"type":"#empty.v1"}},
        {"apiVersion":api,"kind":"Resource","metadata":{"name":"empty"},"from":"empty-template","owner":"team"}
    ]);
    std::fs::write(project.join("documents.json"), docs.to_string()).unwrap();
    let partial = Command::new(env!("CARGO_BIN_EXE_fixture-installation"))
        .env("CONDUIT_CONFIG_DIR", parent.path().join("config"))
        .args(["submit", "--store"])
        .arg(&store)
        .arg(&project)
        .output()
        .unwrap();
    // FLEET-005 supplies root's setup authority even though the authored path only inspects.
    assert!(
        partial.status.success(),
        "{} {}",
        String::from_utf8_lossy(&partial.stderr),
        String::from_utf8_lossy(&partial.stdout)
    );
    let rows: Vec<Value> = String::from_utf8(partial.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let steps: Vec<_> = rows.iter().filter(|r| r.get("step").is_some()).collect();
    assert_eq!(
        steps.len(),
        4,
        "{rows:?}: {}",
        String::from_utf8_lossy(&partial.stderr)
    );
    assert_eq!(steps[0]["step"], "registration");
    assert_eq!(steps[0]["outcome"], "succeeded");
    assert_eq!(steps[1]["step"], "open Conduit/root-team-inspection");
    assert_eq!(steps[1]["outcome"], "succeeded");
    assert_eq!(steps[2]["step"], "setup Pool/team");
    assert_eq!(steps[2]["outcome"], "succeeded");
    assert_eq!(steps[3]["step"], "setup Resource/empty");
    assert_eq!(steps[3]["outcome"], "succeeded");
    let first_step = rows.iter().position(|r| r.get("step").is_some()).unwrap();
    assert!(rows[first_step..].iter().all(|r| r.get("step").is_some()));
    let no_run_client = Command::new(env!("CARGO_BIN_EXE_fixture-installation"))
        .env("CONDUIT_CONFIG_DIR", parent.path().join("config"))
        .args(["tools", "--store"])
        .arg(&store)
        .args(["--as", "Resource/empty"])
        .output()
        .unwrap();
    assert!(!no_run_client.status.success());
    assert!(String::from_utf8_lossy(&no_run_client.stderr).contains("object exists"));
    use std::os::unix::fs::PermissionsExt;
    assert!(!store.join("client-tokens").exists());
    assert_eq!(
        std::fs::metadata(&store).unwrap().permissions().mode() & 0o777,
        0o700
    );
    for name in ["fixture.json", "client.sock"] {
        assert_eq!(
            std::fs::metadata(store.join(name))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
    let pid = server.0.id().to_string();
    let signal = Command::new("kill").args(["-TERM", &pid]).status().unwrap();
    assert!(signal.success());
    assert!(wait_support::child("server exit", wait_support::HANG, &mut server.0).success());
    let records = command(&store, "records", &[]);
    assert!(
        String::from_utf8(records.stdout)
            .unwrap()
            .contains("request-ended")
    );
}

#[test]
fn help_describes_every_command_without_store_access() {
    let verbs = [
        "init",
        "register",
        "submit",
        "replace",
        "install",
        "retire",
        "unregister",
        "inspect",
        "pending",
        "answer",
        "sign-in",
        "value",
        "records",
        "tools",
        "call",
    ];
    let all = Command::new(env!("CARGO_BIN_EXE_conduit"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(all.status.success());
    let all_help = String::from_utf8_lossy(&all.stdout);
    for text in [
        "CONDUIT_CONFIG_DIR",
        "--client REF",
        "admitted client",
        "IFC-061",
        "controller context",
        "root client",
    ] {
        assert!(all_help.contains(text), "missing {text}: {all_help}");
    }
    assert!(all_help.lines().all(|line| line.trim_end() == line));
    for verb in verbs {
        assert!(String::from_utf8_lossy(&all.stdout).contains(&format!("conduit {verb}")));
        let help = Command::new(env!("CARGO_BIN_EXE_conduit"))
            .args([verb, "--help"])
            .output()
            .unwrap();
        assert!(help.status.success());
        assert!(String::from_utf8_lossy(&help.stdout).contains("Example:"));
    }
}

#[test]
fn version_names_the_crate_version_and_the_commit() {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let commit = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(repository)
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .unwrap_or_else(|| "unknown".into());
    let output = Command::new(env!("CARGO_BIN_EXE_conduit"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        format!(
            "conduit {} (commit {}){}\n",
            env!("CARGO_PKG_VERSION"),
            commit.trim(),
            // A build with test targets names its store-checks feature (V-11s-b).
            if cfg!(feature = "store-checks") {
                " (store-checks)"
            } else {
                ""
            }
        )
    );
}

fn stamp_command(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{command:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().into()
}

fn stamp_git(repository: &Path, args: &[&str]) -> String {
    stamp_command(Command::new("git").current_dir(repository).args(args))
}

fn stamp_fixture(repository: &Path) -> (String, String) {
    use std::fs::{create_dir, write};

    write(
        repository.join("Cargo.toml"),
        "[package]\nname = \"stamp-probe\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
    )
    .unwrap();
    write(repository.join("build.rs"), include_str!("../build.rs")).unwrap();
    create_dir(repository.join("src")).unwrap();
    write(
        repository.join("src/main.rs"),
        "fn main() { println!(\"{}\", env!(\"CLI_GIT_COMMIT\")); }\n",
    )
    .unwrap();

    // Write two commit objects while leaving HEAD and the branches untouched.
    write(repository.join("object"), "").unwrap();
    let tree = stamp_git(repository, &["hash-object", "-w", "-t", "tree", "object"]);
    let commit = |message| {
        let identity = "Stamp Probe <probe@example.invalid> 1000000000 +0000";
        write(
            repository.join("object"),
            format!("tree {tree}\nauthor {identity}\ncommitter {identity}\n\n{message}\n"),
        )
        .unwrap();
        stamp_git(repository, &["hash-object", "-w", "-t", "commit", "object"])
    };
    let commits = (commit("first"), commit("second"));
    std::fs::remove_file(repository.join("object")).unwrap();
    commits
}

fn build_stamp(repository: &Path) -> String {
    stamp_command(Command::new(env!("CARGO")).current_dir(repository).args([
        "build",
        "--offline",
        "--target-dir",
        "target",
    ]));
    stamp_command(&mut Command::new(
        repository
            .join("target/debug/stamp-probe")
            .with_extension(std::env::consts::EXE_EXTENSION),
    ))
}

#[test]
fn version_refreshes_when_an_intermediate_symbolic_ref_changes() {
    let parent = tempfile::tempdir().unwrap();
    let repository = parent.path().join("repository");
    stamp_command(Command::new("git").current_dir(parent.path()).args([
        "init",
        "--quiet",
        "--template=",
        "--object-format=sha1",
        "--initial-branch=entry",
        "--separate-git-dir=git",
        "repository",
    ]));
    let (first, second) = stamp_fixture(&repository);
    stamp_git(&repository, &["update-ref", "refs/heads/first", &first]);
    stamp_git(&repository, &["update-ref", "refs/heads/second", &second]);
    stamp_git(
        &repository,
        &["symbolic-ref", "refs/heads/entry", "refs/heads/bridge"],
    );
    stamp_git(
        &repository,
        &["symbolic-ref", "refs/heads/bridge", "refs/heads/first"],
    );
    assert_eq!(build_stamp(&repository), first);

    stamp_git(
        &repository,
        &["symbolic-ref", "refs/heads/bridge", "refs/heads/second"],
    );
    assert_eq!(stamp_git(&repository, &["rev-parse", "HEAD"]), second);
    assert_eq!(build_stamp(&repository), second);
}

#[test]
fn version_refreshes_when_a_reftable_branch_moves() {
    let repository = tempfile::tempdir().unwrap();
    let repository = repository.path();
    let init = Command::new("git")
        .current_dir(repository)
        .args([
            "init",
            "--quiet",
            "--template=",
            "--object-format=sha1",
            "--initial-branch=entry",
            "--ref-format=reftable",
        ])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&init.stderr);
    if !init.status.success() && stderr.contains("unknown option") && stderr.contains("ref-format")
    {
        return;
    }
    assert!(init.status.success(), "{stderr}");
    assert_eq!(
        stamp_git(repository, &["rev-parse", "--show-ref-format"]),
        "reftable"
    );
    let (first, second) = stamp_fixture(repository);
    stamp_git(repository, &["update-ref", "refs/heads/entry", &first]);
    assert_eq!(build_stamp(repository), first);

    stamp_git(repository, &["update-ref", "refs/heads/entry", &second]);
    assert_eq!(stamp_git(repository, &["rev-parse", "HEAD"]), second);
    assert_eq!(build_stamp(repository), second);
}

#[test]
fn registration_does_not_install_s1_packages() {
    let parent = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let store = parent.path().join("store");
    command(&store, "init", &[]);
    let project =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../conformance/fixtures/s1/project");
    let output = Command::new(env!("CARGO_BIN_EXE_fixture-installation"))
        .env("CONDUIT_CONFIG_DIR", parent.path().join("config"))
        .env("HOME", parent.path())
        .args(["register", "--store"])
        .arg(&store)
        .arg(project)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let state = conduitd::store_checks::committed_document(&store);
    for key in ["installed_packages", "preinstalled_snapshots"] {
        assert!(
            state
                .get(key)
                .is_none_or(|v| v.as_array().unwrap().is_empty())
        );
    }
}

#[test]
fn root_defaults_allow_startup_setup_and_inspection_while_serving() {
    use serde_json::json;
    use std::fs;
    let parent = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let store = parent.path().join("store");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    command(
        &store,
        "init",
        &["--url", &format!("http://127.0.0.1:{port}/mcp")],
    );
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let api = conduit_loader::Specification::read(&repo.join("spec"))
        .unwrap()
        .names()
        .api_version
        .clone();
    let core = conduitd::boundary::context(&repo).unwrap().core_package;
    let project = parent.path().join("project");
    fs::create_dir(&project).unwrap();
    fs::write(
        project.join("conduit.json"),
        json!({"apiVersion":api,"address":"example.org/test/repair"}).to_string(),
    )
    .unwrap();
    let docs = [
        json!({"apiVersion":api,"kind":"Type","metadata":{"name":"empty.v1"},"spec":{"family":"Resource","machine":"none","schema":{"type":"object"},"offers":[],"requires":[]}}),
        json!({"apiVersion":api,"kind":"Pool","metadata":{"name":"test-pool"},"spec":{"type":format!("{core}#pool.v1")}}),
        json!({"apiVersion":api,"kind":"Pool","metadata":{"name":"workspace"},"from":"test-pool"}),
        json!({"apiVersion":api,"kind":"Resource","metadata":{"name":"empty-resource"},"spec":{"type":"#empty.v1","config":{}}}),
        json!({"apiVersion":api,"kind":"Resource","metadata":{"name":"repair-me"},"from":"empty-resource","owner":"workspace"}),
    ];
    for (i, doc) in docs.iter().enumerate() {
        fs::write(project.join(format!("{i}.json")), doc.to_string()).unwrap();
    }
    let registration = Command::new(env!("CARGO_BIN_EXE_fixture-installation"))
        .env("CONDUIT_CONFIG_DIR", parent.path().join("config"))
        .env("HOME", parent.path())
        .arg("register")
        .arg("--store")
        .arg(&store)
        .arg(&project)
        .output()
        .unwrap();
    // FLEET-005: root needs no authored Pool Conduit to set up or inspect its Resource.
    assert!(
        registration.status.success(),
        "{}",
        String::from_utf8_lossy(&registration.stderr)
    );
    let roles = parent.path().join("config/machine-role");
    let role = fs::read_dir(roles).unwrap().next().unwrap().unwrap().path();
    assert_eq!(fs::read_to_string(role.join("epoch")).unwrap(), "1");
    struct Server(std::process::Child);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let stderr = parent.path().join("serve.stderr");
    let mut server = Server(
        conduitd_support::command(&store, "serve", &[])
            .env("CONDUIT_CONFIG_DIR", parent.path().join("config"))
            .stdout(std::process::Stdio::null())
            .stderr(fs::File::create(&stderr).unwrap())
            .spawn()
            .unwrap(),
    );
    wait_support::until(
        "server port",
        wait_support::HANG,
        std::time::Duration::from_millis(10),
        || {
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                return true;
            }
            assert!(
                server.0.try_wait().unwrap().is_none(),
                "{}",
                fs::read_to_string(&stderr).unwrap()
            );
            false
        },
    );
    let before = conduitd::store_checks::committed_document(&store);
    assert!(
        before["records"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["type"] == "request-ended"
                && r["data"]["operation"] == format!("{core}#set-up.v1")
                && r["data"]["outcome"] == "succeeded")
    );
    let default_name = before["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| {
            o["kind"] == "Conduit"
                && o["local_name"] == "workspace"
                && o["provenance"]["cause"] == "default"
        })
        .unwrap()["name"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(default_name.starts_with("root-pool-"));
    let read_lines = |output: Output| -> Vec<Value> {
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect()
    };
    let listed = command(
        &store,
        "call",
        &["management.list.v1", r#"{"kind":"Machine"}"#],
    );
    let result: Value = serde_json::from_slice(&listed.stdout).unwrap();
    let machines = result["structuredContent"]["objects"].as_array().unwrap();
    assert_eq!(machines.len(), 1);
    assert_eq!(machines[0]["name"], "local");
    assert_eq!(machines[0]["available"], true);
    assert_eq!(machines[0]["isolation"], "none");
    let inspected = read_lines(command(&store, "inspect", &[]));
    let resource = inspected
        .iter()
        .find(|r| r["object"]["name"] == "repair-me")
        .unwrap();
    assert_eq!(resource["result"]["isError"], false);
    assert_eq!(
        resource["result"]["structuredContent"]["status"]["state"],
        "ready"
    );
    // Registration through call leaves this standalone Conduit registered, not open.
    let closed = json!({"documents":[{"apiVersion":api,"kind":"Conduit","metadata":{"name":"closed-route"},"from":format!("{core}#root-pool"),"consumer":{"kind":"Interface","name":"root"},"target":{"kind":"Pool","name":"workspace"}}]});
    let registered = command(
        &store,
        "call",
        &["management.register.v1", &closed.to_string()],
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&registered.stdout).unwrap()["isError"],
        false
    );
    let assert_inspection = |rows: &[Value]| {
        let resource = rows
            .iter()
            .find(|r| r["object"]["name"] == "repair-me")
            .unwrap();
        assert_eq!(
            resource["result"]["structuredContent"]["status"]["state"],
            "ready"
        );
        let root = rows.iter().find(|r| r["object"]["name"] == "root").unwrap();
        let paths = root["consumedConduits"].as_array().unwrap();
        assert_eq!(paths.len(), 6);
        for (target, template) in [
            ("management", "management"),
            ("access", "access"),
            ("local", "machine"),
        ] {
            assert!(paths.iter().any(|p| {
                p["target"]["name"] == target
                    && p["open"] == true
                    && p["name"]
                        .as_str()
                        .is_some_and(|n| n.starts_with(&format!("root-{template}-")))
            }));
        }
        for (name, open) in [(default_name.as_str(), true), ("closed-route", false)] {
            assert!(
                paths.iter().any(|p| p["name"] == name
                    && p["open"] == open
                    && p["target"]["id"].is_string()),
                "{paths:?}"
            );
        }
    };
    assert_inspection(&read_lines(command(&store, "inspect", &[])));
    let after = conduitd::store_checks::committed_document(&store);
    let root_id = &before["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["name"] == "root")
        .unwrap()["id"];
    let inspections: Vec<_> = after["records"]
        .as_array()
        .unwrap()
        .iter()
        .skip(before["records"].as_array().unwrap().len())
        .filter(|r| {
            r["type"] == "invocation-dispatched"
                && r["data"]["operation"] == format!("{core}#inspect.v1")
        })
        .collect();
    assert!(!inspections.is_empty());
    assert!(
        inspections
            .iter()
            .all(|r| r["data"]["caller"] == *root_id && r["data"]["consumer"] == *root_id)
    );
    unsafe {
        libc::kill(server.0.id() as i32, libc::SIGTERM);
    }
    assert!(server.0.wait().unwrap().success());
    assert_inspection(&read_lines(command(&store, "inspect", &[])));
}

#[test]
fn local_command_errors_explain_the_shape_without_echoing_input() {
    let home = tempfile::tempdir().unwrap();
    let marker = "synthetic-local-marker";
    for (args, rule, usage) in [
        (vec![marker], "D-32", "--help"),
        (vec![marker, "--help"], "D-32", "--help"),
        (vec!["init", marker], "D-32", "conduit init"),
        (
            vec!["call", "--client", marker, "--client", marker],
            "D-32",
            "--client REF",
        ),
        (
            vec!["call", "--client", marker, marker],
            "IFC-065",
            "ROUTE.OPERATION",
        ),
        (
            vec!["call", "--client", marker, "management.list.v1", "[]"],
            "IFC-065",
            "JSON object",
        ),
        (
            vec![
                "call",
                "--client",
                marker,
                "management.list.v1",
                "--arguments-file",
                marker,
            ],
            "IFC-065",
            "PATH|-",
        ),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_conduit"))
            .args(args)
            .current_dir(home.path())
            .env_clear()
            .env("HOME", home.path())
            .output()
            .unwrap();
        let message = String::from_utf8(output.stderr).unwrap();
        assert!(!output.status.success() && output.stdout.is_empty());
        assert!(
            message.contains(rule)
                && message.contains("No request was sent")
                && message.contains(usage)
        );
        assert!(!message.contains(marker) && !message.contains("IFC-061"));
    }
}
