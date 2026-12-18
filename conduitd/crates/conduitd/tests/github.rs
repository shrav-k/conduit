#![cfg(unix)]

mod conduitd_support;
mod package_target;
mod wait_support;

use package_target::package_target_dir;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    net::TcpListener,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::{Output, Stdio},
    time::Duration,
};
use tokio::{
    process::{Child, Command},
    time::sleep,
};
use uuid::Uuid;

const API: &str = "github.com/shrav-k/conduit/v0";
const CORE: &str = "github.com/shrav-k/conduit/core";
const FILE: &str = "example.org/conduit/secrets-file";
const GITHUB: &str = "example.org/conduit/github";
const OUTCOME: &str = "io.github.shrav-k.conduit/outcome";

async fn cargo(directory: &Path, args: &[&str]) -> Vec<u8> {
    let output = wait_support::async_output(
        "offline package build",
        wait_support::BUILD_HANG,
        Command::new("cargo")
            .current_dir(directory)
            .envs(package_target_dir(directory).map(|dir| ("CARGO_TARGET_DIR", dir)))
            .env("CARGO_NET_OFFLINE", "true")
            .args(args)
            .kill_on_drop(true),
    )
    .await;
    if !output.status.success() {
        let start = output.stderr.len().saturating_sub(2000);
        panic!(
            "offline build failed: {}",
            String::from_utf8_lossy(&output.stderr[start..])
        );
    }
    output.stdout
}

async fn archive(repo: &Path, name: &str) -> (String, String) {
    let directory = repo.join("packages").join(name);
    let output = cargo(
        &directory,
        &[
            "run",
            "--offline",
            "--locked",
            "--release",
            "--bin",
            "package",
        ],
    )
    .await;
    let output = String::from_utf8(output).unwrap();
    let digest = output.trim().rsplit_once("sha256:").unwrap().1;
    (
        format!(
            "{}#{digest}",
            directory.join(format!("dist/{name}.tar.gz")).display()
        ),
        format!("sha256:{digest}"),
    )
}

async fn copy_stand_in(repo: &Path, path: &Path) {
    let messages = cargo(
        &repo.join("packages/github"),
        &[
            "build",
            "--offline",
            "--locked",
            "--release",
            "--bin",
            "github-mcp-stand-in",
            "--message-format=json",
        ],
    )
    .await;
    let executable = String::from_utf8(messages)
        .unwrap()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find_map(|line| {
            if line["target"]["name"] == "github-mcp-stand-in" {
                line["executable"].as_str().map(str::to_owned)
            } else {
                None
            }
        })
        .expect("the offline build did not name the stand-in");
    fs::copy(executable, path.join("github-mcp-server")).unwrap();
}

fn no_marker(bytes: &[u8], marker: &str) {
    assert!(
        !bytes
            .windows(marker.len())
            .any(|window| window == marker.as_bytes()),
        "synthetic marker escaped the backing process"
    );
}

fn scan(directory: &Path, marker: &str) {
    for entry in fs::read_dir(directory).unwrap() {
        let entry = entry.unwrap();
        match entry.file_type().unwrap() {
            kind if kind.is_dir() => scan(&entry.path(), marker),
            kind if kind.is_file() => no_marker(&fs::read(entry.path()).unwrap(), marker),
            kind if kind.is_symlink() => no_marker(
                fs::read_link(entry.path())
                    .unwrap()
                    .as_os_str()
                    .as_encoded_bytes(),
                marker,
            ),
            _ => {}
        }
    }
}

struct Fixture<'a> {
    repo: &'a Path,
    store: PathBuf,
    home: PathBuf,
    path: PathBuf,
    marker: &'a str,
}

impl Fixture<'_> {
    fn command(&self, verb: &str, args: &[&str]) -> Command {
        let mut child = Command::from(conduitd_support::command(&self.store, verb, args));
        child
            .current_dir(self.repo)
            .env_clear()
            .env("HOME", &self.home)
            .env("PATH", &self.path)
            .stdin(Stdio::null())
            .kill_on_drop(true);
        child
    }

    async fn cli(&self, verb: &str, args: &[&str]) -> Output {
        let output = wait_support::async_output(
            &format!("conduit {verb} child exit"),
            wait_support::HANG,
            &mut self.command(verb, args),
        )
        .await;
        no_marker(&output.stdout, self.marker);
        no_marker(&output.stderr, self.marker);
        output
    }

    async fn success(&self, verb: &str, args: &[&str]) -> Output {
        let output = self.cli(verb, args).await;
        assert!(
            output.status.success(),
            "conduit {verb} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output
    }

    fn seen(&self) -> Vec<Value> {
        let bytes = fs::read(self.home.join("seen")).unwrap();
        no_marker(&bytes, self.marker);
        String::from_utf8(bytes)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    async fn serve(&self, port: u16) -> Child {
        let mut child = self
            .command("serve", &[])
            .stdout(fs::File::create(self.home.join("serve.stdout")).unwrap())
            .stderr(fs::File::create(self.home.join("serve.stderr")).unwrap())
            .spawn()
            .unwrap();
        wait_support::future("serve port", wait_support::HANG, async {
            while tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .is_err()
            {
                assert!(
                    child.try_wait().unwrap().is_none(),
                    "serve exited before listening"
                );
                sleep(Duration::from_millis(15)).await;
            }
        })
        .await;
        child
    }
}

fn doc(kind: &str, name: &str, body: Value) -> Value {
    let mut doc = json!({"apiVersion":API,"kind":kind,"metadata":{"name":name}});
    doc.as_object_mut()
        .unwrap()
        .extend(body.as_object().unwrap().clone());
    doc
}

fn assert_setup(steps: &[Value], names: &[&str]) {
    let mut steps = steps.iter();
    for name in names {
        assert!(
            steps.any(|s| s["step"] == format!("setup {name}") && s["outcome"] == "succeeded"),
            "missing setup for {name}"
        );
    }
}

fn secrets(root: &Path) -> PathBuf {
    use std::os::unix::fs::DirBuilderExt;
    let dir = root.join("store-secrets");
    fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    dir
}
fn project(directory: &Path, marker_file: &Path, file: &str, github: &str) -> Vec<Value> {
    fs::create_dir(directory).unwrap();
    fs::write(directory.join("conduit.yaml"),json!({
        "apiVersion":API,"address":"example.org/tests/github",
        "packages":{FILE:{"version":"0.1.0","digest":file},GITHUB:{"version":"0.1.0","digest":github}}
    }).to_string()).unwrap();
    let reader = |name, template, target: Value| {
        doc(
            "Conduit",
            name,
            json!({
                "from":template,"consumer":{"kind":"Interface","name":"root"},"target":target
            }),
        )
    };
    let allowed = json!({"kind":"Resource","name":"allowed"});
    vec![
        doc(
            "Resource",
            "file-token",
            json!({"spec":{
                "type":format!("{FILE}#file-secret.v1"),"config":{"entry":marker_file.file_name().unwrap().to_str().unwrap()}
            }}),
        ),
        doc(
            "Conduit",
            "use-token",
            json!({"spec":{
                "operations":[format!("{CORE}#get-secret.v1")]
            }}),
        ),
        doc(
            "Resource",
            "repository",
            json!({"spec":{
                "type":format!("{GITHUB}#repository.v1"),"config":{"repository":"octo/allowed"},
                "inputs":{"token":{"schema":{"$ref":format!("{CORE}#secret-reference.v1")},
                    "to":["/config/token","/conduits/token/target"]}},
                "conduits":{"token":{"from":"use-token"}}
            }}),
        ),
        doc(
            "Pool",
            "pool",
            json!({"spec":{"type":format!("{CORE}#pool.v1")}}),
        ),
        doc("Pool", "github-pool", json!({"from":"pool"})),
        doc(
            "Resource",
            "token",
            json!({"from":"file-token","owner":"github-pool","machine":"local"}),
        ),
        doc(
            "Resource",
            "allowed",
            json!({"from":"repository","owner":"github-pool","machine":"local","arguments":{"token":{"kind":"Resource","name":"token"}}}),
        ),
        doc(
            "Conduit",
            "pool-management",
            json!({"spec":{
                "protocol":"mcp",
                "operations":[format!("{CORE}#set-up.v1"),format!("{CORE}#inspect.v1")]
            }}),
        ),
        reader(
            "github-admin",
            "pool-management",
            json!({"kind":"Pool","name":"github-pool"}),
        ),
        reader(
            "allowed-read",
            "example.org/conduit/github#read",
            allowed.clone(),
        ),
        doc(
            "Conduit",
            "issues-only",
            json!({"spec":{
                "protocol":"mcp","operations":[format!("{GITHUB}#issue.read.v1")]
            }}),
        ),
        reader("allowed-issues", "issues-only", allowed),
    ]
}

// Registration orders Resources by name. Submit the providers first so
// "allowed" cannot try to read a secret before "token" is ready.
async fn submit_project(
    fixture: &Fixture<'_>,
    directory: &Path,
    docs: Vec<Value>,
    markers: &[String],
) -> Vec<Value> {
    let (consumers, providers): (Vec<_>, Vec<_>) = docs.into_iter().partition(|d| {
        d["kind"] == "Resource" && d["arguments"].get("token").is_some()
            || d["kind"] == "Conduit" && d["target"]["kind"] == "Resource"
    });
    let mut steps = Vec::new();
    for batch in [providers, consumers] {
        fs::write(
            directory.join("objects.yaml"),
            batch
                .iter()
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join("\n---\n"),
        )
        .unwrap();
        let output = fixture
            .success("submit", &[directory.to_str().unwrap()])
            .await;
        for marker in markers {
            no_marker(&output.stdout, marker);
            no_marker(&output.stderr, marker);
        }
        steps.extend(
            String::from_utf8(output.stdout)
                .unwrap()
                .lines()
                .map(|line| serde_json::from_str::<Value>(line).unwrap()),
        );
    }
    steps
}

fn reply(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).expect("expected a CLI result")
}

#[tokio::test]
async fn github_through_the_controller() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap();
    let (file, file_digest) = archive(&repo, "secrets-file").await;
    let (github, github_digest) = archive(&repo, "github").await;
    let home = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let root = home.path().canonicalize().unwrap();
    let marker = format!("synthetic-{}", Uuid::new_v4());
    let marker_file = secrets(&root).join("marker");
    fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&marker_file)
        .unwrap()
        .write_all(marker.as_bytes())
        .unwrap();
    let fixture = Fixture {
        repo: &repo,
        store: root.join("store"),
        home: root.join("home"),
        path: root.join("bin"),
        marker: &marker,
    };
    fs::create_dir(&fixture.home).unwrap();
    fs::create_dir(&fixture.path).unwrap();
    copy_stand_in(&repo, &fixture.path).await;
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    fixture
        .success("init", &["--url", &format!("http://127.0.0.1:{port}/mcp")])
        .await;
    let mut serve = fixture.serve(port).await;
    fixture.success("install", &[&file]).await;
    fixture.success("install", &[&github]).await;
    let directory = root.join("project");
    let docs = project(&directory, &marker_file, &file_digest, &github_digest);
    let steps = submit_project(&fixture, &directory, docs, std::slice::from_ref(&marker)).await;
    assert_setup(
        &steps,
        &["Pool/github-pool", "Resource/token", "Resource/allowed"],
    );

    assert!(
        !fixture.home.join("seen").exists(),
        "front started upstream before a read"
    );
    for (tool, args, number) in [
        ("allowed-read.issue.read.v1", r#"{"number":1}"#, 1),
        ("allowed-read.pull-request.list.v1", r#"{"limit":5}"#, 5),
    ] {
        let result = reply(&fixture.success("call", &[tool, args]).await);
        assert_eq!(result["_meta"][OUTCOME], "succeeded");
        assert_eq!(
            result["structuredContent"],
            json!({"data":{"owner":"octo","repo":"allowed","number":number}})
        );
    }
    let seen = fixture.seen();
    assert_eq!(seen.len(), 3);
    assert!(
        seen[0]["digest"] == format!("{:x}", Sha256::digest(marker.as_bytes())),
        "controller did not deliver the file-store marker"
    );
    assert_eq!(
        seen[0]["arguments"],
        json!(["stdio", "--read-only", "--toolsets", "issues,pull_requests"])
    );
    assert_eq!(
        seen[0]["environment"],
        json!(["GITHUB_PERSONAL_ACCESS_TOKEN", "HOME", "PATH"])
    );
    assert_eq!(
        seen[1],
        json!({"tool":"issue_read","arguments":{"method":"get","owner":"octo","repo":"allowed","issue_number":1}})
    );
    assert_eq!(
        seen[2],
        json!({"tool":"list_pull_requests","arguments":{"owner":"octo","repo":"allowed","perPage":5}})
    );

    assert!(
        !fixture
            .cli(
                "call",
                &[
                    "allowed-read.issue.read.v1",
                    r#"{"number":1,"repository":"octo/other"}"#
                ]
            )
            .await
            .status
            .success()
    );
    let tools = reply(&fixture.success("tools", &[]).await);
    let names: Vec<_> = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert!(names.contains(&"allowed-issues.issue.read.v1"));
    assert!(!names.contains(&"allowed-issues.pull-request.read.v1"));
    let refused = fixture
        .cli(
            "call",
            &["allowed-issues.pull-request.read.v1", r#"{"number":1}"#],
        )
        .await;
    assert!(!refused.status.success());
    assert!(
        refused
            .stderr
            .windows(b"refused".len())
            .any(|window| window == b"refused")
            || refused
                .stdout
                .windows(b"refused".len())
                .any(|window| window == b"refused")
    );
    assert!(
        fixture.seen() == seen,
        "a rejected call reached the backing server"
    );

    let output = fixture.success("records", &[]).await;
    let records = String::from_utf8(output.stdout).unwrap();
    for operation in ["issue.read.v1", "pull-request.list.v1"] {
        let operation = format!("{GITHUB}#{operation}");
        assert!(
            records
                .lines()
                .map(|line| serde_json::from_str::<Value>(line).unwrap())
                .any(|record| record["type"] == "request-ended"
                    && record["data"]["operation"] == operation
                    && record["data"]["outcome"] == "succeeded"
                    && record["data"]["conduit"].is_string()
                    && record["data"].get("outputs").is_none())
        );
    }

    let pid = seen[0]["process"].as_i64().unwrap() as i32;
    assert_eq!(unsafe { libc::kill(pid, 0) }, 0);
    assert_eq!(
        unsafe { libc::kill(serve.id().unwrap() as i32, libc::SIGTERM) },
        0
    );
    assert!(
        wait_support::async_child("serve child exit", wait_support::HANG, &mut serve)
            .await
            .success()
    );
    wait_support::future("stand-in exit", wait_support::HANG, async {
        while unsafe { libc::kill(pid, 0) } == 0 {
            sleep(Duration::from_millis(15)).await;
        }
    })
    .await;
    scan(&fixture.store, &marker);
    for path in ["serve.stdout", "serve.stderr"] {
        no_marker(&fs::read(fixture.home.join(path)).unwrap(), &marker);
    }
    println!("stand-in call: {}", seen[1]);
}

#[tokio::test]
async fn pull_requests_through_roots_write_conduit() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap();
    let (file, file_digest) = archive(&repo, "secrets-file").await;
    let (github, github_digest) = archive(&repo, "github").await;
    let temp = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let root = temp.path().canonicalize().unwrap();
    let markers = [
        format!("synthetic-{}", Uuid::new_v4()),
        format!("synthetic-{}", Uuid::new_v4()),
    ];
    let dir = secrets(&root);
    let files = [dir.join("read-marker"), dir.join("write-marker")];
    for (path, marker) in files.iter().zip(&markers) {
        fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(path)
            .unwrap()
            .write_all(marker.as_bytes())
            .unwrap();
    }
    let fixture = Fixture {
        repo: &repo,
        store: root.join("store"),
        home: root.join("home"),
        path: root.join("bin"),
        marker: &markers[0],
    };
    fs::create_dir(&fixture.home).unwrap();
    fs::create_dir(&fixture.path).unwrap();
    fs::write(fixture.home.join("pulls.json"), "[]").unwrap();
    copy_stand_in(&repo, &fixture.path).await;
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    fixture
        .success("init", &["--url", &format!("http://127.0.0.1:{port}/mcp")])
        .await;
    let mut serve = fixture.serve(port).await;
    fixture.success("install", &[&file]).await;
    fixture.success("install", &[&github]).await;
    let directory = root.join("project");
    let mut docs = project(&directory, &files[0], &file_digest, &github_digest);
    docs.extend([
        doc("Resource","write-file-token",json!({"spec":{
            "type":format!("{FILE}#file-secret.v1"),"config":{"entry":"write-marker"}
        }})),
        doc("Resource","writer-t",json!({"spec":{
            "type":format!("{GITHUB}#pull-requests.v1"),"config":{"repository":"octo/allowed","base":"main"},
            "inputs":{"token":{"schema":{"$ref":format!("{CORE}#secret-reference.v1")},
                "to":["/config/token","/conduits/token/target"]}},
            "conduits":{"token":{"from":"use-token"}}
        }})),
        doc("Resource","write-token",json!({"from":"write-file-token","owner":"github-pool","machine":"local"})),
        doc("Resource","writer",json!({"from":"writer-t","owner":"github-pool","machine":"local","arguments":{"token":{"kind":"Resource","name":"write-token"}}})),
        doc("Conduit","allowed-write",json!({"from":format!("{GITHUB}#write"),
            "consumer":{"kind":"Interface","name":"root"},
            "target":{"kind":"Resource","name":"writer"}
        })),
    ]);
    let steps = submit_project(&fixture, &directory, docs, &markers).await;
    assert_setup(
        &steps,
        &[
            "Pool/github-pool",
            "Resource/token",
            "Resource/write-token",
            "Resource/allowed",
            "Resource/writer",
        ],
    );
    let outputs = [
        json!({"number":1,"url":"https://github.com/octo/allowed/pull/1"}),
        json!({"sha":"3333333333333333333333333333333333333333"}),
    ];
    for ((name,args),expected) in [
        ("pull-request.create.v1",json!({"head":"topic/change","title":"Change title","body":"Change body"})),
        ("pull-request.merge.v1",json!({"number":1,"expectedHead":"1111111111111111111111111111111111111111","title":"Squash title","message":"Squash message"})),
    ].into_iter().zip(&outputs) {
        let output = fixture.success("call",&[&format!("allowed-write.{name}"),&args.to_string()]).await;
        for marker in &markers { no_marker(&output.stdout,marker); no_marker(&output.stderr,marker); }
        let result = reply(&output);
        assert_eq!(result["_meta"][OUTCOME],"succeeded");
        assert_eq!(&result["structuredContent"],expected);
    }
    let seen = fixture.seen();
    assert_eq!(seen.len(), 5);
    assert!(
        seen[0]["digest"] == format!("{:x}", Sha256::digest(markers[1].as_bytes())),
        "wrong write credential"
    );
    assert_eq!(
        seen[0]["arguments"],
        json!([
            "stdio",
            "--tools",
            "list_pull_requests,create_pull_request,pull_request_read,merge_pull_request"
        ])
    );
    assert_eq!(
        seen[0]["environment"],
        json!(["GITHUB_PERSONAL_ACCESS_TOKEN", "HOME", "PATH"])
    );
    let tools_output = fixture.success("tools", &[]).await;
    for marker in &markers {
        no_marker(&tools_output.stdout, marker);
        no_marker(&tools_output.stderr, marker);
    }
    let tools = reply(&tools_output);
    assert!(tools["tools"].as_array().unwrap().iter().all(|tool| {
        let name = tool["name"].as_str().unwrap();
        !name.starts_with("allowed-read.")
            || !(name.ends_with("create.v1") || name.ends_with("merge.v1"))
    }));
    let records = fixture.success("records", &[]).await;
    for marker in &markers {
        no_marker(&records.stdout, marker);
        no_marker(&records.stderr, marker);
    }
    let records: Vec<Value> = String::from_utf8(records.stdout)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    for (name, expected) in ["pull-request.create.v1", "pull-request.merge.v1"]
        .into_iter()
        .zip(&outputs)
    {
        assert!(records.iter().any(|r| r["type"] == "request-ended"
            && r["data"]["operation"] == format!("{GITHUB}#{name}")
            && r["data"]["outcome"] == "succeeded"
            && r["data"]["outputs"] == *expected));
    }
    assert_eq!(
        unsafe { libc::kill(serve.id().unwrap() as i32, libc::SIGTERM) },
        0
    );
    assert!(
        wait_support::async_child("serve child exit", wait_support::HANG, &mut serve)
            .await
            .success()
    );
    wait_support::future("stand-in exit", wait_support::HANG, async {
        for pid in seen.iter().filter_map(|r| r["process"].as_i64()) {
            while unsafe { libc::kill(pid as i32, 0) } == 0 {
                sleep(Duration::from_millis(15)).await;
            }
        }
    })
    .await;
    for marker in &markers {
        scan(&fixture.store, marker);
        for name in ["seen", "serve.stdout", "serve.stderr"] {
            no_marker(&fs::read(fixture.home.join(name)).unwrap(), marker);
        }
    }
    println!("stand-in create: {}", seen[2]);
    println!("stand-in merge: {}", seen[4]);
}
