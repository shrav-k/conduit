// Support modules remain usable without a declaration in their including test.
#[allow(clippy::duplicate_mod)]
#[path = "../wait_support/mod.rs"]
mod wait_support;
use super::{Fixture, Start, deadline, groups, id, invoke, log, outcome, repository};
use conduit_controller::{Input, packages::bytes_digest, step_owned};
use conduitd::{MissingExecutor, Shell, boundary, local_machine};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, os::unix::fs::PermissionsExt, path::Path};

const ADDRESS: &str = "example.org/test/platform-resource";
const VERSION: &str = "1.0.0";
const API: &str = "github.com/shrav-k/conduit/v0";
const CORE: &str = "github.com/shrav-k/conduit/core";

struct Archive {
    pair: String,
    bytes: Vec<u8>,
    digest: String,
}

fn host_pair() -> String {
    let machine = local_machine(BTreeMap::new()).unwrap();
    format!(
        "{}/{}",
        machine["labels"]["kubernetes.io/os"].as_str().unwrap(),
        machine["labels"]["kubernetes.io/arch"].as_str().unwrap()
    )
}

impl Archive {
    fn new() -> Self {
        let pair = host_pair();
        let other = if pair == "linux/arm64" {
            "darwin/arm64"
        } else {
            "linux/arm64"
        };
        Self::for_platforms([pair.as_str(), other])
    }

    fn for_platforms(platforms: [&str; 2]) -> Self {
        let pair = host_pair();
        let retire = format!("{CORE}#retire-hook.v1");
        let manifest = json!({
            "apiVersion":API, "address":ADDRESS, "version":VERSION, "exports":["service.v1"],
            "implementations":{"server":{"command":["bin/server"],
                "implements":[retire], "environment":{"TEST_PROVIDER_DIR":"/directory",
                    "FIXTURE_EXECUTABLE":"/executable"}}}
        });
        let contract = json!({
            "apiVersion":API, "kind":"Type", "metadata":{"name":"service.v1"},
            "spec":{"family":"Resource", "machine":{"kinds":["computer","container-host"],"platforms":platforms}, "requires":[retire],
                "implementation":{retire:"#server"},
                "schema":{"type":"object","required":["directory","executable"],
                    "properties":{"directory":{"type":"string"},"executable":{"type":"string"}}}}
        });
        let manifest = serde_json::to_vec(&manifest).unwrap();
        let contract = serde_json::to_vec(&contract).unwrap();
        let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut tar = tar::Builder::new(gzip);
        let server = b"#!/bin/sh\nexec \"$FIXTURE_EXECUTABLE\" --exact scripted_runtime_provider --ignored --nocapture\n";
        let mut append = |path: &str, contents: &[u8], mode| {
            let mut header = tar::Header::new_ustar();
            header.set_mode(mode);
            header.set_uid(0);
            header.set_gid(0);
            header.set_mtime(0);
            header.set_size(contents.len() as u64);
            tar.append_data(&mut header, path, contents).unwrap();
        };
        append("conduit.json", &manifest, 0o644);
        append("type.json", &contract, 0o644);
        for platform in platforms {
            let contents: &[u8] = if platform == pair {
                server
            } else {
                b"#!/bin/sh\nexit 1\n"
            };
            append(&format!("platforms/{platform}/bin/server"), contents, 0o755);
        }
        let bytes = tar.into_inner().unwrap().finish().unwrap();
        Self {
            pair,
            digest: bytes_digest(&bytes),
            bytes,
        }
    }

    fn kept_path(&self, root: &Path) -> std::path::PathBuf {
        root.join("store/packages")
            .join(self.digest.strip_prefix("sha256:").unwrap())
    }

    fn install(&self, fixture: &Fixture) {
        let source = fixture.temp.path().join("source archive.tar.gz");
        fs::write(&source, &self.bytes).unwrap();
        let reply = invoke(
            &fixture.shell,
            &MissingExecutor,
            "management.install.v1",
            json!({"address":ADDRESS,"version":VERSION,"digest":self.digest,
                "fetch":url::Url::from_file_path(source).unwrap().to_string()}),
        );
        assert!(
            !reply["isError"].as_bool().unwrap(),
            "archive install failed"
        );
    }

    fn install_legacy(&self, root: &Path, shell: Shell) -> Shell {
        let input: Input = serde_json::from_value(json!({
            "kind":"install-archive","snapshots":[],"builtin":shell.context.builtin,
            "archive":{"name":"platforms-resource.tar.gz","address":ADDRESS,"version":VERSION,
                "digest":self.digest,"directory":"file:///archive/platform-resource/",
                "completion":{"status":"complete","bytes":self.bytes}}
        }))
        .unwrap();
        let transition =
            step_owned((*shell.state().unwrap()).clone(), input, &shell.context).unwrap();
        assert_eq!(transition.reply["changed"], true);
        let config = shell.config.clone();
        drop(shell);
        let directory = root.join("store");
        // File only: this writes a file store's bytes from before order 278, which no SQLite
        // store held; a new SQLite store is first rewritten as a file store with its document.
        let state_file = directory.join(conduitd::store_checks::FILE_STORE);
        let mut stored: Value = if state_file.is_file() {
            serde_json::from_slice(&fs::read(&state_file).unwrap()).unwrap()
        } else {
            let document = conduitd::store_checks::committed_document(&directory);
            for suffix in ["", "-wal", "-shm"] {
                let name = format!("{}{suffix}", conduitd::store_checks::SQLITE_STORE);
                let _ = fs::remove_file(directory.join(name));
            }
            json!({"format":"conduit-store-file/7","epoch":1,"state":document,"output_times":{}})
        };
        stored["state"]["installed_packages"] = json!(transition.state.installed_packages);
        fs::write(&state_file, serde_json::to_vec(&stored).unwrap()).unwrap();
        fs::set_permissions(&state_file, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(!self.kept_path(root).exists());
        Shell::open(
            &directory,
            boundary::context(&repository()).unwrap(),
            config,
        )
        .unwrap()
    }

    fn register(&self, fixture: &Fixture, guest: bool) {
        let reply = self.register_project(fixture, guest);
        assert_eq!(
            reply["accepted"], true,
            "platform Resource registration failed"
        );
    }

    fn register_project(&self, fixture: &Fixture, guest: bool) -> Value {
        let directory = fixture.temp.path().join("local-service");
        fs::create_dir(&directory).unwrap();
        fs::write(directory.join("mode"), "success").unwrap();
        let mut resource = json!({"apiVersion":API,"kind":"Resource","metadata":{"name":"service"},
            "from":"platform-template","machine":"local","owner":"core"});
        if guest {
            resource["machine"] = json!("guest");
        }
        let state = fixture.shell.state().unwrap();
        let root = id(&fixture.shell, "root");
        let route = state
            .objects
            .iter()
            .find(|o| o["local_name"] == "management" && o["consumer"] == root)
            .unwrap();
        fixture.shell.submit(json!({"kind":"register-project","snapshots":[],"builtin":fixture.shell.context.builtin,
            "project":{"manifest":{"apiVersion":API,"address":"example.org/test/platform-project",
                "packages":{ADDRESS:{"version":VERSION,"digest":self.digest}}},
                "documents":[{"apiVersion":API,"kind":"Resource","metadata":{"name":"platform-template"},
                    "spec":{"type":format!("{ADDRESS}#service.v1"),"config":{
                        "directory":directory,"executable":std::env::current_exe().unwrap()}}},resource]},
            "request":{"sender":root,"caller":root,"conduit":route["id"],"target":route["target"],
                "operation":format!("{CORE}#register.v1")}}), &MissingExecutor).unwrap()
    }
}

fn fixture(archive: Option<&Archive>) -> Fixture {
    Fixture::with_store("success", wait_support::HANG, |root, shell| match archive {
        Some(archive) => archive.install_legacy(root, shell),
        None => shell,
    })
}

fn service_request(fixture: &Fixture, tool: &str) -> Value {
    invoke(
        &fixture.shell,
        &fixture.runner,
        tool,
        json!({"object":{"kind":"Resource","name":"service"}}),
    )
}

fn provider_calls(fixture: &Fixture) -> Vec<Value> {
    log(fixture.temp.path())
        .into_iter()
        .filter(|message| message["method"] == "tools/call")
        .map(|message| message["params"].clone())
        .collect()
}

#[test]
fn placement_rejects_platform_labels_from_different_pairs() {
    let pair = host_pair();
    let (os, arch) = pair.split_once('/').unwrap();
    let other_os = if os == "linux" { "darwin" } else { "linux" };
    let other_arch = if arch == "arm64" { "amd64" } else { "arm64" };
    let first = format!("{os}/{other_arch}");
    let second = format!("{other_os}/{arch}");
    let archive = Archive::for_platforms([&first, &second]);
    let fixture = fixture(None);
    archive.install(&fixture);
    let reply = archive.register_project(&fixture, false);
    assert_eq!(
        reply["accepted"], false,
        "crossed platform labels must reject placement"
    );
    let diagnostics = reply["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0]["ruleId"], "MCH-004");
    assert_eq!(
        diagnostics[0]["message"]["text"],
        format!(
            r#"service: object "service": Machine "local" declares platform "{pair}"; Type "{}#service.v1" lists platforms ["{first}","{second}"]. Choose a Machine with a listed platform."#,
            ADDRESS
        )
    );
    assert!(
        !fixture
            .shell
            .state()
            .unwrap()
            .objects
            .iter()
            .any(|object| object["name"] == "service")
    );
}

#[test]
fn run_v2_without_a_url_ends_unknown_without_a_bridge() {
    let archive = Archive::new();
    let f = Fixture::new("no-url");
    archive.install(&f);
    archive.register(&f, true);
    let b = f.binding("service");
    let p = f.attach(&b);
    let before = groups(&f);
    // K accepts a validated running observation without a route. No usable bridge follows.
    let r = f.send(&b, Start);
    assert_eq!(r.record["data"]["outcome"], "succeeded");
    assert!(r.observation.as_ref().unwrap().get("url").is_none());
    assert!(p.bridge_call(&b, &r, "ping.v1", json!({})).is_err());
    assert_eq!(groups(&f), before);
    let count = f.temp.path().join("gate-count");
    deadline("gate observation file", || count.exists());
    assert_eq!(fs::read_to_string(count).unwrap(), "0");
}

#[test]
fn run_v2_sends_the_pair_program_and_the_kept_archive() {
    let archive = Archive::new();
    let f = fixture(None);
    archive.install(&f);
    archive.register(&f, true);
    let b = f.binding("service");
    let r = f.send(&b, Start);
    assert_eq!(
        r.record["data"]["outcome"], "succeeded",
        "{}",
        r.record["data"]["reason"]
    );
    let calls = provider_calls(&f);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["name"], "start-instance.v1");
    let inputs = &calls[0]["arguments"];
    assert_eq!(inputs["program"], "platforms/linux/arm64/bin/server");
    assert_eq!(inputs["item"]["command"][0], "bin/server");
    assert_eq!(inputs["archive"]["digest"], archive.digest);
    assert_eq!(inputs["archive"]["size"], archive.bytes.len());
    assert_eq!(
        inputs["archive"]["urls"],
        json!([url::Url::from_file_path(archive.kept_path(f.temp.path()))
            .unwrap()
            .to_string()])
    );
    assert!(r.record["data"].get("identity").is_none());
    f.ping(&b, &r).unwrap();
    assert!(
        fs::read_to_string(f.temp.path().join("gate-count"))
            .unwrap()
            .trim()
            .parse::<usize>()
            .unwrap()
            > 0
    );
}

#[test]
fn run_v2_is_never_sent_to_a_run_v1_provider_or_without_a_kept_archive() {
    let archive = Archive::new();
    let refused = |f: &Fixture| {
        let b = f.binding("service");
        let mut unsupported = b.clone();
        unsupported.provider = id(&f.shell, "service");
        assert!(
            f.runner
                .attach_provider(unsupported, f.admission())
                .is_err()
        );
        let report = f.send(&b, Start);
        assert_eq!(report.record["data"]["outcome"], "unavailable");
        assert!(
            report.record["data"]["reason"]
                .as_str()
                .unwrap()
                .contains("archive")
        );
        assert!(provider_calls(f).is_empty());
    };
    let legacy = fixture(Some(&archive));
    archive.register(&legacy, true);
    refused(&legacy);
    assert!(!archive.kept_path(legacy.temp.path()).exists());
    let kept = fixture(None);
    archive.install(&kept);
    archive.register(&kept, true);
    let path = archive.kept_path(kept.temp.path());
    fs::remove_file(&path).unwrap();
    refused(&kept);
    assert!(!path.exists());
    fs::create_dir(&path).unwrap();
    refused(&kept);
    assert!(path.is_dir());
}

#[test]
fn own_runner_runs_the_program_for_the_machines_pair() {
    let archive = Archive::new();
    let fixture = fixture(None);
    archive.install(&fixture);
    archive.register(&fixture, false);
    let reply = service_request(&fixture, "core.set-up.v1");
    assert_eq!(
        outcome(&fixture.shell, &reply),
        "succeeded",
        "platform own-runner setup"
    );
    assert!(
        log(&fixture.temp.path().join("local-service"))
            .iter()
            .any(|m| m["method"] == "initialize")
    );
}

#[test]
fn recorded_per_platform_program_survives_reload_and_runs_the_host_pair() {
    let archive = Archive::new();
    let fixture = fixture(Some(&archive));
    let state = fixture.shell.state().unwrap();
    let package = state
        .installed_packages
        .iter()
        .find(|p| p.package.address == ADDRESS)
        .unwrap();
    assert_eq!(
        package.programs["server"]
            .path("server", "local", Some(&archive.pair))
            .unwrap(),
        format!("platforms/{}/bin/server", archive.pair)
    );
    drop(state);
    archive.register(&fixture, false);
    let reply = service_request(&fixture, "core.set-up.v1");
    assert_eq!(outcome(&fixture.shell, &reply), "succeeded");
    assert!(
        log(&fixture.temp.path().join("local-service"))
            .iter()
            .any(|m| m["method"] == "initialize")
    );
}
