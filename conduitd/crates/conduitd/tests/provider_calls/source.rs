//! A held package-source command, launched by setup with ordinary MCP stdio.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use conduit_controller::packages::bytes_digest;
use std::io::Read;

const PREFIX: &str = "io.github.shrav-k.conduit/";
const NAME: &str = "example.org/vectors/source";
const RELEASE: &str = "example.org/s1/filesystem";

pub(super) fn peer(dir: &Path) {
    let mut repaired = false;
    for line in std::io::stdin().lock().lines() {
        let Ok(m) = serde_json::from_str::<Value>(&line.unwrap()) else {
            continue;
        };
        let mut log = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(dir.join("messages"))
            .unwrap();
        log.write_all(format!("{m}\n").as_bytes()).unwrap();
        let mode = fs::read_to_string(dir.join("mode")).unwrap();
        let mut response = json!({"jsonrpc":"2.0","id":m["id"]});
        let extension = format!("{PREFIX}implementation-interface");
        let outcome = format!("{PREFIX}outcome");
        let result = match m["method"].as_str().unwrap_or_default() {
            "initialize" => {
                json!({"protocolVersion":m["params"]["protocolVersion"],"serverInfo":{"name":"source-test","version":"1"},"capabilities":{"tools":{}}})
            }
            "server/discover" => {
                if mode == "pause-discovery" {
                    fs::write(dir.join("discovery-waiting"), "").unwrap();
                    wait_support::until(
                        "release discovery",
                        Duration::from_secs(30),
                        Duration::from_millis(10),
                        || dir.join("release-discovery").exists(),
                    );
                }
                json!({"supportedVersions":["2026-07-28"],"serverInfo":{"name":"source-test","version":"1"},"capabilities":{"extensions": if mode=="missing" {json!({})} else {json!({extension:{"revision":"v0"}})}}})
            }
            "tools/list" => json!({"tools":[]}),
            "tools/call" => {
                let mut archive = fs::read(dir.join("release")).unwrap();
                if mode == "changed" {
                    archive[4] ^= 1;
                }
                let mut result = json!({"_meta":{&outcome:"succeeded"},"structuredContent":{"archive":STANDARD.encode(archive)},"content":[]});
                match mode.as_str() {
                    "failed" | "null" => {
                        result = json!({"_meta":{&outcome:"failed"},"isError":true,"content":[{"type":"text","text":"private-provider-prose"}]});
                        if mode == "null" {
                            result["structuredContent"] = Value::Null;
                        }
                    }
                    "extra-output" => result["structuredContent"]["size"] = json!(42),
                    "missing-output" => result["structuredContent"] = json!({}),
                    "bad-block" => result["content"] = json!([{"type":"text","text":4}]),
                    "null-kind" => result["resultType"] = Value::Null,
                    "incomplete" => result["resultType"] = json!("incomplete"),
                    "flags" => result["isError"] = json!(true),
                    "reason" => result["_meta"][format!("{PREFIX}reason")] = json!("refused"),
                    "base64" => result["structuredContent"]["archive"] = json!("AB=="),
                    "wrong-id" => response["id"] = json!("wrong"),
                    "eof" => return,
                    "timeout" => continue,
                    "wait" | "wait-second" => {
                        let (waiting, release) = if mode == "wait" {
                            ("call-waiting", "release-call")
                        } else {
                            ("second-waiting", "release-second")
                        };
                        // Publish only after both the message and the chosen
                        // mode are complete. A test may now change the mode.
                        fs::write(dir.join(waiting), "").unwrap();
                        let dir = dir.to_path_buf();
                        std::thread::spawn(move || {
                            deadline("release source", || dir.join(release).exists());
                            response["result"] = result;
                            println!("{response}");
                        });
                        continue;
                    }
                    "extension" | "repair" | "twice" if !repaired || mode == "twice" => {
                        repaired = true;
                        response["error"] = if mode == "extension" {
                            json!({"code":-32021,"message":"private-provider-prose","data":{"requiredCapabilities":{"extensions":{extension:{"revision":"v0"}}}}})
                        } else {
                            json!({"code":-32020,"message":"refresh"})
                        };
                        println!("{response}");
                        continue;
                    }
                    _ => {}
                }
                result
            }
            _ => continue,
        };
        response["result"] = result;
        println!("{response}");
        std::io::stdout().flush().unwrap();
    }
}

fn pack(manifest: &Value, contracts: &Value) -> Vec<u8> {
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::fast(),
    ));
    for (name, doc) in [("conduit.json", manifest), ("contracts.json", contracts)] {
        let data = serde_json::to_vec(doc).unwrap();
        let mut header = tar::Header::new_ustar();
        header.set_mode(0o644);
        header.set_size(data.len() as u64);
        header.set_cksum();
        tar.append_data(&mut header, name, &data[..]).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

struct Source {
    runner: Runner,
    shell: Arc<Shell>,
    dir: tempfile::TempDir,
    args: Value,
}

impl Source {
    fn new(mode: &str) -> Self {
        Self::with_records(mode, None)
    }
    fn with_records(mode: &str, retention: Option<Value>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let shell = Arc::new(
            Shell::open(
                &path.join("store"),
                boundary::context(&repository()).unwrap(),
                Config {
                    call_timeout: if matches!(mode, "timeout" | "wrong-id") {
                        Duration::from_secs(2)
                    } else {
                        wait_support::HANG
                    },
                    ..Config::default()
                },
            )
            .unwrap(),
        );
        shell.submit(json!({"kind":"first-start","machine":conduitd::local_machine(BTreeMap::new()).unwrap()}),&MissingExecutor).unwrap();
        let root = id(&shell, "root");
        let base = repository().join("conformance/conventions/providers/package-source");
        let mut docs = BTreeMap::new();
        for item in tar::Archive::new(flate2::read::GzDecoder::new(
            fs::File::open(base.join("source.tar.gz")).unwrap(),
        ))
        .entries()
        .unwrap()
        {
            let mut item = item.unwrap();
            let mut bytes = Vec::new();
            item.read_to_end(&mut bytes).unwrap();
            docs.insert(
                item.path().unwrap().to_string_lossy().into_owned(),
                serde_json::from_slice::<Value>(&bytes).unwrap(),
            );
        }
        let mut manifest = docs.remove("conduit.json").unwrap();
        manifest["implementations"]["server"]["command"] = json!([
            std::env::current_exe().unwrap(),
            "--exact",
            "scripted_runtime_provider",
            "--ignored",
            "--nocapture"
        ]);
        manifest["implementations"]["server"]["environment"] =
            json!({"TEST_SOURCE_DIR":"/location"});
        docs.get_mut("contracts.json").unwrap()["spec"]["schema"]["required"] =
            json!(["schemes", "location"]);
        if let Some(records) = retention {
            docs.get_mut("contracts.json").unwrap()["spec"]["records"] = records;
        }
        let bytes = pack(&manifest, &docs["contracts.json"]);
        let file = path.join("package");
        fs::write(&file, &bytes).unwrap();
        let digest = bytes_digest(&bytes);
        let fetch = url::Url::from_file_path(&file).unwrap().to_string();
        let reply = invoke(
            &shell,
            &MissingExecutor,
            "management.install.v1",
            json!({"address":NAME,"version":"0.1.0","digest":digest,"fetch":fetch}),
        );
        assert_eq!(outcome(&shell, &reply), "succeeded", "{reply}");
        let mut manifest = boundary::value(&base.join("manifest.json")).unwrap();
        manifest["packages"][NAME]["digest"] = json!(digest);
        let mut documents: Value =
            serde_json::from_slice(&fs::read(base.join("objects.json")).unwrap()).unwrap();
        documents[0]["spec"]["config"]["schemes"] = json!(["FiLe", "lab+pkg", "Https"]);
        documents[0]["spec"]["config"]["location"] = json!(path);
        let state = shell.state().unwrap();
        let route = state
            .objects
            .iter()
            .find(|o| o["local_name"] == "management" && o["consumer"] == root)
            .unwrap();
        let reply=shell.submit(json!({"kind":"register-project","snapshots":[],"builtin":shell.context.builtin,
            "project":{"manifest":manifest,"documents":documents,"directory":null},
            "request":{"sender":root,"caller":root,"conduit":route["id"],"target":route["target"],"operation":format!("{}#register.v1",shell.context.core_package)}}),&MissingExecutor).unwrap();
        assert_eq!(reply["accepted"], true, "{reply}");
        let bytes = fs::read(
            repository().join("conformance/fixtures/install-archives/filesystem-0.1.1.tar.gz"),
        )
        .unwrap();
        fs::write(&file, &bytes).unwrap();
        fs::write(path.join("release"), &bytes).unwrap();
        fs::write(path.join("mode"), mode).unwrap();
        let args = json!({"address":RELEASE,"version":"0.1.1","digest":bytes_digest(&bytes),"fetch":fetch});
        let runner =
            Runner::for_test(&shell, PathBuf::from(env!("CARGO_BIN_EXE_conduit"))).unwrap();
        if mode != "unready" {
            let reply = invoke(
                &shell,
                &runner,
                "core.set-up.v1",
                json!({"object":{"kind":"Resource","name":"source"}}),
            );
            assert_eq!(outcome(&shell, &reply), "succeeded", "{reply}");
        }
        Self {
            shell,
            dir,
            runner,
            args,
        }
    }
    fn install(&self, args: Value) -> Value {
        invoke(&self.shell, &self.runner, "management.install.v1", args)
    }
    fn calls(&self) -> Vec<Value> {
        log(self.dir.path())
            .into_iter()
            .filter(|m| m["method"] == "tools/call")
            .collect()
    }
    fn records(&self) -> Vec<Value> {
        self.shell
            .state()
            .unwrap()
            .records
            .iter()
            .filter(|r| r["type"] == "provider-call")
            .map(|r| r["data"].clone())
            .collect()
    }
}
fn reason(reply: &Value, why: &str, rule: &str) {
    assert_eq!(reply["_meta"][format!("{PREFIX}reason")], why, "{reply}");
    assert_eq!(
        reply["structuredContent"]["diagnostics"][0]["ruleId"], rule,
        "{reply}"
    );
}

#[test]
fn package_source_installs_through_the_held_program() {
    let mut s = Source::new("ok");
    s.args["fetch"] = json!("LaB+PkG://example.test/private-url-marker%2F1");
    let answer = s.install(s.args.clone());
    assert_eq!(outcome(&s.shell, &answer), "succeeded", "{answer}");
    let calls = s.calls();
    assert_eq!(calls.len(), 1);
    let params = &calls[0]["params"];
    assert_eq!(params["name"], "fetch-package.v1");
    assert_eq!(params["arguments"], s.args);
    let state = s.shell.state().unwrap();
    let provider = state
        .objects
        .iter()
        .find(|o| o["name"] == "source")
        .unwrap();
    let op = format!("{}#fetch-package.v1", s.shell.context.core_package);
    assert_eq!(
        params["_meta"],
        json!({
            "io.modelcontextprotocol/protocolVersion":"2026-07-28",
            "io.modelcontextprotocol/clientCapabilities":{"extensions":{format!("{PREFIX}implementation-interface"):{"revision":"v0"}}},
            format!("{PREFIX}object"):provider["id"],format!("{PREFIX}config"):provider["config"],
            format!("{PREFIX}revision"):provider["revision"],format!("{PREFIX}operation"):op,
            format!("{PREFIX}caller"):id(&s.shell,"root")
        })
    );
    assert_eq!(s.records().len(), 2);
    assert_eq!(s.records()[1]["outcome"], "succeeded");
    assert!(
        !serde_json::to_string(&*state)
            .unwrap()
            .contains("private-url-marker")
    );
    s.args["version"] = json!("0.1.1+repeat");
    s.args.as_object_mut().unwrap().remove("fetch");
    assert_eq!(outcome(&s.shell, &s.install(s.args.clone())), "succeeded");
    s.args["digest"] = json!(bytes_digest(b"other"));
    reason(&s.install(s.args.clone()), "conflict", "PKG-025");
    for url in [
        "relative",
        "file://@localhost/a",
        "https://user@localhost/a",
        "lab+pkg://@example.test/a",
        "https://example.test/%ZZ",
    ] {
        s.args["fetch"] = json!(url);
        reason(&s.install(s.args.clone()), "invalid", "PKG-023");
    }
    assert_eq!(s.calls().len(), 1);
    let Source {
        runner, shell, dir, ..
    } = s;
    drop(runner);
    drop(shell);
    let reopened = Shell::open(
        &dir.path().join("store"),
        boundary::context(&repository()).unwrap(),
        Config::default(),
    )
    .unwrap();
    assert_eq!(reopened.state().unwrap().installed_packages.len(), 2);
    let bytes = fs::read(dir.path().join("release")).unwrap();
    assert_eq!(
        fs::read(
            dir.path()
                .join("store/packages")
                .join(&bytes_digest(&bytes)[7..])
        )
        .unwrap(),
        bytes
    );
}

#[test]
fn package_source_never_falls_back() {
    let s = Source::new("changed");
    let mut different = fs::read(s.dir.path().join("release")).unwrap();
    different[4] ^= 1;
    let reply = s.install(s.args.clone());
    reason(&reply, "invalid", "PKG-026");
    let text = reply["structuredContent"]["diagnostics"][0]["message"]["text"]
        .as_str()
        .unwrap();
    assert!(
        text.contains(&bytes_digest(&different))
            && text.contains(s.args["digest"].as_str().unwrap())
    );
    assert_eq!(s.records()[1]["outcome"], "succeeded");
    assert_eq!(s.shell.direct_archive_reads(), 1);
    let mut count = 1;
    let cases = [
        ("failed", "failed"),
        ("extension", "failed"),
        ("null", "unknown"),
        ("flags", "unknown"),
        ("reason", "unknown"),
        ("missing-output", "unknown"),
        ("null-kind", "unknown"),
        ("bad-block", "unknown"),
        ("base64", "unknown"),
        ("twice", "unknown"),
    ];
    for (index, (mode, outcome)) in cases.into_iter().enumerate() {
        fs::write(s.dir.path().join("mode"), mode).unwrap();
        let reply = s.install(s.args.clone());
        reason(&reply, "unavailable", "PKG-024");
        count += if mode == "twice" { 2 } else { 1 };
        assert_eq!(s.calls().len(), count, "{mode}");
        assert_eq!(s.shell.direct_archive_reads(), 1, "{mode}");
        let records = s.records();
        // The initial wrong-digest call and each refusal have one start
        // and one end, including the call repaired once on the wire.
        assert_eq!(records.len(), 2 * (index + 2), "{mode}");
        let end = records.last().unwrap();
        assert_eq!(end["outcome"], outcome, "{mode}");
        assert_eq!(end.get("extensionRevision").is_some(), mode == "extension");
        assert!(!reply.to_string().contains("private-provider-prose"));
        assert!(
            !serde_json::to_string(&*s.shell.state().unwrap())
                .unwrap()
                .contains("private-provider-prose")
        );
        assert_eq!(s.shell.state().unwrap().installed_packages.len(), 1);
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut args = s.args.clone();
    args["fetch"] = json!(format!(
        "https://{}/archive",
        listener.local_addr().unwrap()
    ));
    fs::write(s.dir.path().join("mode"), "failed").unwrap();
    reason(&s.install(args), "unavailable", "PKG-024");
    assert_eq!(s.shell.direct_archive_reads(), 1);
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    let mut probe = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    probe.write_all(b"control").unwrap();
    wait_support::until(
        "the peer received a connection",
        Duration::from_secs(5),
        Duration::from_millis(5),
        || listener.accept().is_ok(),
    );
    assert_eq!(
        log(s.dir.path())
            .iter()
            .filter(|m| m["method"] == "server/discover")
            .count(),
        1
    );
}

#[test]
fn package_source_sends_nothing_without_readiness_or_extension() {
    for mode in ["unready", "missing"] {
        let s = Source::new(mode);
        reason(&s.install(s.args.clone()), "unavailable", "PKG-024");
        assert!(s.calls().is_empty());
        if mode == "missing" {
            assert_eq!(s.records()[1]["reason"], "unavailable");
            assert_eq!(
                s.records()[1]["missingExtension"],
                format!("{PREFIX}implementation-interface")
            );
        } else {
            assert!(s.records().is_empty());
        }
        let reply = invoke(
            &s.shell,
            &s.runner,
            "management.fetch-package.v1",
            s.args.clone(),
        );
        assert_eq!(reply["error"]["code"], -32602);
        let mut input = json!({"kind":"invoke","request":{"identity":{"kind":"object","id":id(&s.shell,"source")},"tool":"management.install.v1","arguments":s.args}});
        let denied = s.shell.submit(input.clone(), &s.runner).unwrap();
        let meta = denied.get("_meta").unwrap_or(&denied["error"]["data"]);
        assert_eq!(
            meta[format!("{PREFIX}reason")],
            "refused",
            "{mode} {denied}"
        );
        input["archive"] = json!({});
        assert!(
            s.shell
                .submit(input, &s.runner)
                .unwrap_err()
                .contains("PRV-017")
        );
        assert_eq!(s.records().len(), if mode == "missing" { 2 } else { 0 });
        assert_eq!(s.shell.direct_archive_reads(), 1);
        assert_eq!(s.shell.state().unwrap().installed_packages.len(), 1);
    }
}

#[test]
fn package_source_does_not_replay_uncertain_calls() {
    for mode in ["timeout", "wrong-id", "eof"] {
        let s = Source::new(mode);
        reason(&s.install(s.args.clone()), "unavailable", "PKG-024");
        assert_eq!(s.records()[1]["outcome"], "unknown");
        assert_eq!(s.calls().len(), 1);
        assert_eq!(s.shell.direct_archive_reads(), 1);
        assert_eq!(s.shell.state().unwrap().installed_packages.len(), 1);
    }
}

// Release held peers even if an assertion unwinds before the normal signal.
// Otherwise the scope joins a thread still waiting for the test itself.
struct HeldCalls<'a>(&'a Source);

impl Drop for HeldCalls<'_> {
    fn drop(&mut self) {
        for signal in ["release-call", "release-second"] {
            let _ = fs::write(self.0.dir.path().join(signal), "");
        }
    }
}

impl HeldCalls<'_> {
    #[track_caller]
    fn progress(&self, what: &str, waits: usize, mut ready: impl FnMut() -> bool) {
        // Detect a cross-version queue directly. Leave time for cleanup
        // before the runner's hang limit even for an unrelated deadlock.
        wait_support::until(
            what,
            wait_support::HANG / 2,
            Duration::from_millis(10),
            || self.0.shell.install_waits() > waits || ready(),
        );
        assert_eq!(self.0.shell.install_waits(), waits, "PKG-032: {what}");
    }
}

#[test]
fn package_source_serializes_only_equivalent_installs_and_repairs_once() {
    let s = Source::new("wait");
    std::thread::scope(|threads| {
        let calls = HeldCalls(&s);
        let first = threads.spawn(|| s.install(s.args.clone()));
        calls.progress("source received the install", 0, || {
            s.dir.path().join("call-waiting").exists()
        });
        assert_eq!(s.calls().len(), 1);
        let mut other = s.args.clone();
        other["version"] = json!("0.1.1+second");
        other["digest"] = json!(bytes_digest(b"other"));
        let mut independent = s.args.clone();
        independent["version"] = json!("0.1.2");
        independent["fetch"] = json!("file:///absent");
        fs::write(s.dir.path().join("mode"), "repair").unwrap();
        let second = threads.spawn(|| s.install(other));
        calls.progress("equivalent version queued", 1, || {
            s.shell.install_waits() == 1 || second.is_finished()
        });
        let third = threads.spawn(|| s.install(independent));
        calls.progress("independent version completes", 1, || third.is_finished());
        let answer = third.join().unwrap();
        assert!(!first.is_finished() && !second.is_finished());
        fs::write(s.dir.path().join("release-call"), "").unwrap();
        assert_eq!(outcome(&s.shell, &first.join().unwrap()), "succeeded");
        reason(&second.join().unwrap(), "conflict", "PKG-025");
        assert_eq!(answer["_meta"][format!("{PREFIX}reason")], "invalid");
    });
    assert_eq!(s.calls().len(), 3);
    assert_eq!(s.records().len(), 4);
    assert_eq!(
        log(s.dir.path())
            .iter()
            .filter(|m| m["method"] == "tools/list")
            .count(),
        1
    );
}

#[test]
fn package_source_wire_refusal_preserves_the_shared_instance() {
    use conduit_controller::source::{Delivery, Plan};
    use std::sync::OnceLock;

    // Capture a plan that passed the archive precheck. Settle its request
    // before the runner reaches the wire, so only this claim is stale.
    struct Delayed(OnceLock<Plan>);
    impl Executor for Delayed {
        fn fetch_package(&self, plan: &Plan) -> Delivery {
            assert!(self.0.set(plan.clone()).is_ok());
            Delivery::NotSent
        }
    }
    let s = Source::new("failed");
    let delayed = Delayed(OnceLock::new());
    let reply = invoke(&s.shell, &delayed, "management.install.v1", s.args.clone());
    reason(&reply, "unavailable", "PKG-024");
    let plan = delayed.0.get().unwrap();
    let before = s.shell.state().unwrap();
    assert!(!plan.current(&before, &s.shell.context));

    // Refuse discovery first, then the call once discovery is cached.
    for cached in [false, true] {
        let messages = log(s.dir.path());
        let delivery = s.runner.fetch_package(plan);
        assert!(matches!(delivery, Delivery::Unknown | Delivery::NotSent));
        assert_eq!(log(s.dir.path()), messages);
        assert_eq!(s.shell.state().unwrap().instances, before.instances);
        if !cached {
            reason(&s.install(s.args.clone()), "unavailable", "PKG-024");
            assert_eq!(s.calls().len(), 1);
        }
    }
    fs::write(s.dir.path().join("mode"), "ok").unwrap();
    assert_eq!(outcome(&s.shell, &s.install(s.args.clone())), "succeeded");
    assert_eq!(s.calls().len(), 2);
    assert_eq!(s.shell.state().unwrap().instances, before.instances);
}

#[test]
fn package_source_stop_during_discovery_withholds_the_call() {
    let s = Source::new("pause-discovery");
    std::thread::scope(|threads| {
        let request = threads.spawn(|| s.install(s.args.clone()));
        deadline("provider discovery", || {
            s.dir.path().join("discovery-waiting").exists()
        });
        assert!(
            log(s.dir.path())
                .iter()
                .any(|m| m["method"] == "server/discover")
        );
        let before = s.records();
        let stopped = s
            .shell
            .submit(json!({"kind":"stop","means":"test"}), &MissingExecutor);
        fs::write(s.dir.path().join("release-discovery"), "").unwrap();
        assert_eq!(before.len(), 1);
        assert_eq!(before[0]["started"], true);
        stopped.unwrap();
        let reply = request.join().unwrap();
        assert!(s.calls().is_empty());
        assert_eq!(
            reply["structuredContent"]["diagnostics"][0]["ruleId"], "OPS-037",
            "{reply}"
        );
        assert_eq!(s.records().len(), 2);
        assert_eq!(s.shell.state().unwrap().installed_packages.len(), 1);
    });
}

#[test]
fn verify_typed_decoder() {
    // A plausible success with complete blocks and valid bytes, but not a
    // complete CallToolResult. The SDK rejects this result discriminator.
    let s = Source::new("incomplete");
    reason(&s.install(s.args.clone()), "unavailable", "PKG-024");
    assert_eq!(s.records()[1]["outcome"], "unknown");
    assert_eq!(s.calls().len(), 1);
    assert_eq!(s.shell.state().unwrap().installed_packages.len(), 1);
}

#[test]
fn verify_type_retention() {
    let mut observed = vec![];
    for (inputs, outputs) in [(true, true), (true, false), (false, true), (false, false)] {
        let mode = if outputs && !inputs {
            "extra-output"
        } else {
            "ok"
        };
        let s = Source::with_records(mode, Some(json!({"inputs":inputs,"outputs":outputs})));
        let mut args = s.args.clone();
        args["fetch"] = json!("lab+pkg:fixture");
        let reply = s.install(args.clone());
        assert_eq!(outcome(&s.shell, &reply), "succeeded");
        let records = s.records();
        let archive = STANDARD.encode(fs::read(s.dir.path().join("release")).unwrap());
        let debug = format!("{:?}", s.shell.state().unwrap());
        assert!(!debug.contains("lab+pkg:fixture") && !debug.contains(&archive));
        assert!(
            !reply.to_string().contains("lab+pkg:fixture") && !reply.to_string().contains(&archive)
        );
        let start = records[0].get("inputs");
        let end = records[1].get("outputs");
        assert_eq!(
            start.map(|v| v["address"].clone()),
            inputs.then(|| args["address"].clone())
        );
        let mut expected = json!({"archive":archive});
        if mode == "extra-output" {
            expected["size"] = json!(42);
        }
        observed.push((
            start == inputs.then_some(&args),
            end == outputs.then_some(&expected),
        ));
        assert!(
            s.shell
                .state()
                .unwrap()
                .records
                .iter()
                .filter(|r| r["type"] != "provider-call")
                .all(|r| {
                    let data = r["data"].to_string();
                    !data.contains("lab+pkg:fixture") && !data.contains(&archive)
                })
        );
    }
    assert_eq!(observed, [(true, true); 4]);
}

#[test]
fn verify_purge_during_call() {
    let s = Source::new("wait");
    std::thread::scope(|threads| {
        let calls = HeldCalls(&s);
        let install = threads.spawn(|| s.install(s.args.clone()));
        calls.progress("held fetch", 0, || {
            s.dir.path().join("call-waiting").exists()
        });
        assert_eq!(s.calls().len(), 1);
        let before = s.shell.state().unwrap();
        let purge = threads.spawn(|| purge(&s));
        // Observe actual contention before releasing the peer. A purge that
        // bypasses settlement must also release it so the test can finish.
        calls.progress("purge waiting for settlement", 0, || {
            s.shell.purge_waits() > 0 || purge.is_finished()
        });
        let early = purge.is_finished();
        fs::write(s.dir.path().join("release-call"), "").unwrap();
        let reply = install.join().unwrap();
        assert_purge_refused(&s, &purge.join().unwrap(), &before.records);
        assert!(!early);
        assert_eq!(s.shell.purge_waits(), 1);
        assert_eq!(outcome(&s.shell, &reply), "succeeded");
        let state = s.shell.state().unwrap();
        let settled = state
            .records
            .iter()
            .position(|r| r["type"] == "request-ended" && r["data"].get("sourceRequest").is_some())
            .unwrap();
        let refused = state
            .records
            .iter()
            .position(|r| r["type"] == "request-ended" && r["data"]["ruleId"] == "CNF-010")
            .unwrap();
        assert!(settled < refused);
        assert_eq!(s.calls().len(), 1);
        let records = s.records();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0]["started"], true);
        assert_eq!(records[1]["outcome"], "succeeded");
    });
    let prior = s.shell.state().unwrap();
    let Source {
        runner, shell, dir, ..
    } = s;
    drop(runner);
    drop(shell);
    let reopened = Shell::open(
        &dir.path().join("store"),
        boundary::context(&repository()).unwrap(),
        Config::default(),
    )
    .unwrap();
    let state = reopened.state().unwrap();
    assert_eq!(state.installed_packages.len(), 2);
    assert!(state.records.starts_with(&prior.records));
    assert!(state.record_gaps.is_empty());
    assert!(state.source_requests.is_empty());
}

// CNF-010 / REC-004. A root request without active trust waits for the
// earlier fetches, but cannot authorize erasure of their evidence.
fn assert_purge_refused(s: &Source, reply: &Value, prior: &[Value]) {
    assert_eq!(reply["isError"], true);
    reason(reply, "unavailable", "CNF-010");
    let state = s.shell.state().unwrap();
    assert!(state.records.starts_with(prior));
    assert!(state.record_gaps.is_empty());
    assert!(
        !state
            .records
            .iter()
            .any(|r| r["data"]["action"] == "records-purged")
    );
    let purge = format!("{}#purge.v1", s.shell.context.core_package);
    assert!(!state.invocations.iter().any(|v| v["operation"] == purge));
}

fn purge(s: &Source) -> Value {
    invoke(
        &s.shell,
        &s.runner,
        "management.purge.v1",
        json!({"before":chrono::Utc::now().to_rfc3339()}),
    )
}

fn purge_with_two_calls(late: bool) {
    let s = Source::new("wait");
    std::thread::scope(|threads| {
        let calls = HeldCalls(&s);
        let first = threads.spawn(|| s.install(s.args.clone()));
        calls.progress("first call", 0, || {
            s.dir.path().join("call-waiting").exists()
        });
        let start_purge = || {
            let before = s.shell.state().unwrap();
            let pending = threads.spawn(|| purge(&s));
            calls.progress("purge waits on first call", 0, || {
                s.shell.purge_waits() > 0 || pending.is_finished()
            });
            assert!(!pending.is_finished());
            (pending, before)
        };
        let pending = late.then(start_purge);
        let mut other = s.args.clone();
        other["version"] = json!("0.1.2");
        fs::write(s.dir.path().join("mode"), "wait-second").unwrap();
        let second = threads.spawn(|| s.install(other));
        calls.progress("second call", 0, || {
            s.dir.path().join("second-waiting").exists()
        });
        let (pending, before) = pending.unwrap_or_else(start_purge);
        fs::write(s.dir.path().join("release-call"), "").unwrap();
        let result = first.join().unwrap();
        calls.progress("purge waits only for earlier calls", 0, || {
            s.shell.purge_waits() >= 2 || pending.is_finished()
        });
        assert_eq!(
            pending.is_finished(),
            late,
            "second call arrived after purge: {late}"
        );
        assert_eq!(s.shell.purge_waits(), if late { 1 } else { 2 });
        assert_eq!(s.shell.state().unwrap().source_requests.len(), 1);
        fs::write(s.dir.path().join("release-second"), "").unwrap();
        let other = second.join().unwrap();
        let refusal = pending.join().unwrap();
        assert_eq!(outcome(&s.shell, &result), "succeeded");
        assert_eq!(other["_meta"][format!("{PREFIX}reason")], "invalid");
        assert_purge_refused(&s, &refusal, &before.records);
        assert!(s.shell.state().unwrap().source_requests.is_empty());
        assert_eq!(s.calls().len(), 2);
    });
}

#[test]
fn matrix_concurrency_recheck() {
    purge_with_two_calls(false);
    purge_with_two_calls(true);
}

fn race_release(with_purge: bool) {
    let s = Source::new("wait");
    std::thread::scope(|threads| {
        let calls = HeldCalls(&s);
        let first = threads.spawn(|| s.install(s.args.clone()));
        calls.progress("waiting for first call", 0, || {
            s.dir.path().join("call-waiting").exists()
        });
        let prior = s.shell.state().unwrap();
        let purge = with_purge.then(|| threads.spawn(|| purge(&s)));
        if let Some(purge) = &purge {
            calls.progress("purge waits", 0, || {
                s.shell.purge_waits() > 0 || purge.is_finished()
            });
            assert!(!purge.is_finished());
        }
        let mut independent = s.args.clone();
        independent["version"] = json!("0.1.2");
        independent["fetch"] = json!("file:///absent");
        fs::write(s.dir.path().join("mode"), "repair").unwrap();
        let second = threads.spawn(|| s.install(independent));
        calls.progress("independent version completes before release", 0, || {
            second.is_finished() || first.is_finished()
        });
        let done = second.is_finished() && !first.is_finished();
        let before = s.calls().len();
        fs::write(s.dir.path().join("release-call"), "").unwrap();
        let after = second.join().unwrap();
        assert_eq!(outcome(&s.shell, &first.join().unwrap()), "succeeded");
        if let Some(p) = purge {
            assert_purge_refused(&s, &p.join().unwrap(), &prior.records);
        }
        assert_eq!(after["_meta"][format!("{PREFIX}reason")], "invalid");
        assert_eq!(s.calls().len(), 3);
        assert!(s.shell.state().unwrap().source_requests.is_empty());
        assert!(
            done && before == 3,
            "PKG-032 independent release waited, calls before release {before}, after 3, purge {with_purge}"
        );
    });
}
#[test]
fn matrix_concurrency_control() {
    race_release(false)
}
#[test]
fn matrix_concurrency_purge() {
    race_release(true)
}

#[test]
fn installed_pin_accepts_all_some_or_no_shared_client_ids() {
    let s = Source::new("ok");
    let api = &s.shell.context.builtin.as_ref().unwrap().documents[0]["apiVersion"];
    let hooks = [
        "sign-in-hook.v1",
        "model-account-hook.v1",
        "sign-out-hook.v1",
    ]
    .map(|hook| format!("{}#{hook}", s.shell.context.core_package));
    let types = ["a", "b"].map(|name| {
        json!({
            "apiVersion":api,"kind":"Type","metadata":{"name":format!("{name}.v1")},
            "spec":{"family":"Resource","machine":"none","requires":hooks,
                "schema":{"type":"object","properties":{"account":{"type":["string","null"]}},
                    "required":["account"]},
                "signIn":{"modelAccount":"/account","logins":[{"name":"device","return":"device",
                    "authorization":"https://example.org/device","clientId":format!("id-{name}")}]}}
        })
    });
    let release = |address: &str| {
        let manifest = json!({"apiVersion":api,"address":address,"version":"0.1.0"});
        let bytes = pack(&manifest, &json!(types));
        fs::write(s.dir.path().join("release"), &bytes).unwrap();
        json!({"address":address,"version":"0.1.0","digest":bytes_digest(&bytes),"fetch":"lab+pkg:fixture"})
    };
    let first = s.install(release("example.org/package"));
    assert_eq!(outcome(&s.shell, &first), "succeeded", "{first}");
    let mut args = release("example.org/other");
    args["confirmClientIds"] = json!(["id-a", "id-b"]);
    let original = s.install(args.clone());
    assert_eq!(outcome(&s.shell, &original), "succeeded", "{original}");
    let installed = s.shell.state().unwrap();
    let invocation = format!("{PREFIX}invocation");
    for ids in [
        Some(json!(["id-a", "id-b"])),
        None,
        Some(json!([])),
        Some(json!(["id-a"])),
    ] {
        args.as_object_mut().unwrap().remove("confirmClientIds");
        if let Some(ids) = &ids {
            args["confirmClientIds"] = ids.clone();
        }
        let reply = s.install(args.clone());
        assert_eq!(outcome(&s.shell, &reply), "succeeded", "{reply}");
        assert_eq!(reply["structuredContent"], original["structuredContent"]);
        let id = &reply["_meta"][&invocation];
        assert_ne!(*id, original["_meta"][&invocation]);
        let state = s.shell.state().unwrap();
        assert!(state.installed_packages == installed.installed_packages);
        assert!(state.source_requests.is_empty());
        let access = state
            .records
            .iter()
            .find(|r| r["type"] == "access-decision" && r["data"]["invocation"] == *id)
            .unwrap();
        assert_eq!(
            access["data"].get("inputs").cloned(),
            ids.map(|ids| json!({"confirmClientIds":ids}))
        );
        assert_eq!(s.calls().len(), 2);
        assert_eq!(s.shell.direct_archive_reads(), 1); // the provider's own package
    }
}

#[test]
fn matrix_confirm_real() {
    let s = Source::new("ok");
    let keyed = |args: Value| {
        let ticket = s
            .shell
            .begin(
                json!({"kind":"invoke","key":"confirmation-repeat",
            "request":{"identity":{"kind":"object","id":id(&s.shell,"root")},
            "tool":"management.install.v1","arguments":args}}),
                &s.runner,
            )
            .unwrap();
        deadline("keyed install", || ticket.try_reply().unwrap().is_some());
        ticket.try_reply().unwrap().unwrap()
    };
    assert_eq!(outcome(&s.shell, &keyed(s.args.clone())), "succeeded");
    assert_eq!(outcome(&s.shell, &keyed(s.args.clone())), "succeeded");
    let mut changed = s.args.clone();
    changed["fetch"] = json!("file:///different");
    reason(&keyed(changed), "conflict", "OPS-010");
    let mut invalid = s.args.clone();
    invalid["confirmClientIds"] = json!(["unused"]);
    reason(&s.install(invalid.clone()), "invalid", "LGN-012");
    let reply = keyed(invalid);
    assert_eq!(s.calls().len(), 1);
    assert_eq!(s.shell.state().unwrap().installed_packages.len(), 2);
    let observed = (
        &reply["_meta"][format!("{PREFIX}reason")],
        &reply["structuredContent"]["diagnostics"][0]["ruleId"],
    );
    assert_eq!(observed, (&json!("invalid"), &json!("LGN-012")));
}
