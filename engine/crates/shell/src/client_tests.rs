use super::*;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use p256::ecdsa::{Signature, VerifyingKey, signature::Verifier};
use std::fs;
use std::os::unix::fs::PermissionsExt;

fn established(path: &Path) -> Shell {
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let config = Config {
        engine_url: format!("http://{}/mcp", listener.local_addr().unwrap()),
        ..Config::default()
    };
    let shell = Shell::open(path, boundary::context(&repository).unwrap(), config).unwrap();
    shell.submit(json!({"kind":"first-start","machine":{"hostname":"client-tests.example","labels":{"kubernetes.io/hostname":"client-tests.example","kubernetes.io/os":"linux","kubernetes.io/arch":"amd64"},"state":"reachable"}}), &MissingExecutor).unwrap();
    shell
}

fn root(shell: &Shell) -> String {
    shell
        .state()
        .unwrap()
        .objects
        .iter()
        .find(|o| o["kind"] == "Interface" && o["name"] == "root" && o.get("spec").is_none())
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .into()
}

fn request(shell: &Shell, operation: &str) -> Value {
    json!({"kind":"invoke","request":{"identity":{"kind":"instance","id":root(shell)},"tool":format!("management.{operation}"),"arguments":{"interface":"root","name":"app"}}})
}

fn admit(shell: &Shell) -> Value {
    let reply = shell
        .submit(request(shell, "admit-client.v1"), &MissingExecutor)
        .unwrap();
    assert!(reply["_meta"][format!("{}outcome", shell.context.meta_prefix)] == "succeeded");
    reply
}

fn clients(shell: &Shell) -> Value {
    let input = json!({"kind":"invoke","request":{"identity":{"kind":"instance","id":root(shell)},"tool":"management.inspect.v1","arguments":{"object":{"kind":"Interface","name":"root"}}}});
    shell.submit(input, &MissingExecutor).unwrap()["structuredContent"]["status"]["clients"].clone()
}

fn file_count(path: &Path) -> usize {
    fs::read_dir(path.join("clients"))
        .map(|entries| entries.count())
        .unwrap_or(0)
}

fn contains(bytes: &[u8], needle: &[u8]) -> bool {
    bytes.windows(needle.len()).any(|window| window == needle)
}

fn check_other_files(path: &Path, token_path: &Path, token: &[u8], signature: &[u8]) {
    for entry in fs::read_dir(path).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if path == token_path {
            continue;
        }
        if entry.file_type().unwrap().is_dir() {
            check_other_files(&path, token_path, token, signature);
        } else if entry.file_type().unwrap().is_file() {
            let bytes = fs::read(&path).unwrap();
            assert!(
                !contains(&bytes, token),
                "token occurrence count must be zero"
            );
            assert!(
                !contains(&bytes, signature),
                "signature occurrence count must be zero"
            );
        }
    }
}

#[test]
fn admitting_a_client_writes_one_private_token_file() {
    let temp = tempfile::tempdir().unwrap();
    let shell = established(temp.path());
    let reply = admit(&shell);
    let output = &reply["structuredContent"];
    assert_eq!(
        output["file"],
        format!("clients/{}.jwt", output["client"]["id"].as_str().unwrap())
    );
    let path = temp.path().join(output["file"].as_str().unwrap());
    let metadata = fs::symlink_metadata(&path).unwrap();
    assert!(metadata.is_file());
    assert_eq!(metadata.permissions().mode() & 0o777, 0o600);
    assert_eq!(
        fs::metadata(path.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    let token = fs::read_to_string(&path).unwrap();
    let parts: Vec<_> = token.split('.').collect();
    assert_eq!(parts.len(), 3);
    let schema = &shell.context.core_environment.scopes["core"].contracts["run.v1"]["spec"]["inputSchema"]
        ["properties"]["identity"]["properties"];
    let identity = shell.materialize_identity(&json!({"materializeFor":root(&shell),"environmentNames":schema["environment"]["required"],"fileNames":schema["files"]["required"]})).unwrap();
    let jwks: Value =
        serde_json::from_slice(&fs::read(identity.directory.join("jwks.json")).unwrap()).unwrap();
    let key = &jwks["keys"][0];
    let mut point = vec![4];
    point.extend(B64.decode(key["x"].as_str().unwrap()).unwrap());
    point.extend(B64.decode(key["y"].as_str().unwrap()).unwrap());
    let public = VerifyingKey::from_sec1_bytes(&point).unwrap();
    let signature = Signature::from_slice(&B64.decode(parts[2]).unwrap()).unwrap();
    assert!(
        public
            .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &signature)
            .is_ok()
    );
    let claims: Value = serde_json::from_slice(&B64.decode(parts[1]).unwrap()).unwrap();
    assert!(
        claims["sub"]
            == format!(
                "spiffe://{}/conduit/instance/{}",
                shell.authority.trust_domain(),
                root(&shell)
            )
    );
    assert!(claims["aud"] == json!([shell.config.engine_url]));
    assert!(claims["client_id"] == output["client"]["id"]);
    assert!(claims.get("scope").is_none());
    let header: Value = serde_json::from_slice(&B64.decode(parts[0]).unwrap()).unwrap();
    assert!(header["alg"] == "ES256" && header["kid"] == "store");
    assert!(
        claims["iat"].is_i64() && claims["exp"].as_i64().unwrap() > claims["iat"].as_i64().unwrap()
    );
    assert!(uuid::Uuid::parse_str(claims["jti"].as_str().unwrap()).is_ok());
    for value in [&reply, &json!(shell.state().unwrap().records)] {
        let bytes = serde_json::to_vec(value).unwrap();
        assert!(!contains(&bytes, token.as_bytes()));
        assert!(!contains(&bytes, parts[2].as_bytes()));
    }
    check_other_files(temp.path(), &path, token.as_bytes(), parts[2].as_bytes());
    assert_eq!(file_count(temp.path()), 1);
    assert_eq!(clients(&shell).as_array().unwrap().len(), 1);
}

#[test]
fn a_token_file_that_cannot_be_made_admits_nothing() {
    let temp = tempfile::tempdir().unwrap();
    let shell = established(temp.path());
    shell
        .client_file_fault
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let reply = shell
        .submit(request(&shell, "admit-client.v1"), &MissingExecutor)
        .unwrap();
    assert!(reply["_meta"][format!("{}outcome", shell.context.meta_prefix)] == "failed");
    assert!(
        shell
            .state()
            .unwrap()
            .records
            .iter()
            .rev()
            .find(|r| r["data"]["operation"]
                == format!("{}#admit-client.v1", shell.context.core_package))
            .unwrap()["data"]["outcome"]
            == "failed"
    );
    assert_eq!(file_count(temp.path()), 0);
    assert_eq!(clients(&shell), json!([]));
    shell
        .client_file_fault
        .store(false, std::sync::atomic::Ordering::SeqCst);
    admit(&shell);
    assert_eq!(file_count(temp.path()), 1);
}

#[test]
fn removing_a_client_deletes_its_file_and_a_repeat_writes_none() {
    let temp = tempfile::tempdir().unwrap();
    let shell = established(temp.path());
    let mut input = request(&shell, "admit-client.v1");
    input["key"] = json!(uuid::Uuid::new_v4().to_string());
    let first = shell.submit(input.clone(), &MissingExecutor).unwrap();
    let path = temp
        .path()
        .join(first["structuredContent"]["file"].as_str().unwrap());
    let bytes = fs::read(&path).unwrap();
    let repeat = shell.submit(input.clone(), &MissingExecutor).unwrap();
    assert!(repeat["structuredContent"] == first["structuredContent"]);
    assert!(fs::read(&path).unwrap() == bytes);
    assert_eq!(file_count(temp.path()), 1);
    let removed = shell
        .submit(request(&shell, "remove-client.v1"), &MissingExecutor)
        .unwrap();
    assert!(removed["structuredContent"]["client"] == first["structuredContent"]["client"]);
    assert!(!path.exists());
    assert_eq!(clients(&shell), json!([]));
    shell.submit(input, &MissingExecutor).unwrap();
    assert!(!path.exists());
    let next = admit(&shell);
    assert!(
        next["structuredContent"]["client"]["id"] != first["structuredContent"]["client"]["id"]
    );
    assert_eq!(file_count(temp.path()), 1);
}

#[test]
fn the_open_deletes_token_files_no_admitted_client_names() {
    let temp = tempfile::tempdir().unwrap();
    let shell = established(temp.path());
    let reply = admit(&shell);
    let path = temp
        .path()
        .join(reply["structuredContent"]["file"].as_str().unwrap());
    let bytes = fs::read(&path).unwrap();
    let orphan = temp
        .path()
        .join("clients")
        .join(format!("{}.jwt", uuid::Uuid::new_v4()));
    fs::write(&orphan, uuid::Uuid::new_v4().as_bytes()).unwrap();
    let context = shell.context.clone();
    let config = shell.config.clone();
    drop(shell);
    let _reopened = Shell::open(temp.path(), context, config).unwrap();
    assert!(!orphan.exists());
    assert!(fs::read(path).unwrap() == bytes);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_token_naming_a_client_is_refused_until_acceptance() {
    install_crypto_provider();
    let temp = tempfile::tempdir().unwrap();
    let shell = Arc::new(established(temp.path()));
    let reply = admit(&shell);
    let token = fs::read_to_string(
        temp.path()
            .join(reply["structuredContent"]["file"].as_str().unwrap()),
    )
    .unwrap();
    let shutdown = tokio_util::sync::CancellationToken::new();
    let executor = Arc::new(server::ServingExecutor::new(Arc::new(MissingExecutor)));
    let (ready, waiting) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(server::serve_with_ready(
        shell.clone(),
        executor,
        shutdown.clone(),
        move || {
            let _ = ready.send(());
        },
    ));
    tokio::time::timeout(Duration::from_secs(15), waiting)
        .await
        .unwrap()
        .unwrap();
    let response = reqwest::Client::new()
        .post(&shell.config.engine_url)
        .bearer_auth(&token)
        .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"management.inspect.v1","arguments":{"object":{"kind":"Interface","name":"root"}}}}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);
    let state = shell.state().unwrap();
    assert!(
        state.records.last().unwrap()["data"]
            .get("caller")
            .is_none()
    );
    shutdown.cancel();
    tokio::time::timeout(Duration::from_secs(15), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

#[test]
fn a_store_started_before_this_order_answers_by_its_existing_rules() {
    let temp = tempfile::tempdir().unwrap();
    let shell = established(temp.path());
    let context = shell.context.clone();
    let config = shell.config.clone();
    {
        let writer = shell.writer.lock().unwrap();
        let mut stored = writer.store.read().unwrap();
        let conduit = stored
            .state
            .objects
            .iter_mut()
            .find(|o| o["kind"] == "Conduit" && o["local_name"] == "management")
            .unwrap();
        conduit["operations"].as_array_mut().unwrap().retain(|op| {
            !["admit-client.v1", "remove-client.v1"]
                .iter()
                .any(|name| op == &format!("{}#{name}", context.core_package))
        });
        writer.store.write(&stored).unwrap();
    }
    drop(shell);
    let shell = Shell::open(temp.path(), context, config).unwrap();
    let reply = shell
        .submit(request(&shell, "admit-client.v1"), &MissingExecutor)
        .unwrap();
    let prefix = &shell.context.meta_prefix;
    let outcome = reply["_meta"][format!("{prefix}outcome")]
        .as_str()
        .or_else(|| reply["_meta"][format!("{prefix}reason")].as_str())
        .or_else(|| reply["error"]["data"][format!("{prefix}reason")].as_str())
        .unwrap_or("absent");
    let rule = reply["structuredContent"]["diagnostics"][0]["ruleId"]
        .as_str()
        .or_else(|| reply["error"]["data"]["diagnostics"][0]["ruleId"].as_str())
        .unwrap_or("absent");
    assert_eq!(outcome, "refused");
    assert_eq!(rule, "ACC-001");
    assert_eq!(file_count(temp.path()), 0);
    assert_eq!(clients(&shell), json!([]));
}

#[test]
fn client_files_never_follow_links_or_survive_failed_state_writes() {
    let temp = tempfile::tempdir().unwrap();
    let shell = established(temp.path());
    let clients_path = temp.path().join("clients");
    fs::remove_dir(&clients_path).unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), &clients_path).unwrap();
    let reply = shell
        .submit(request(&shell, "admit-client.v1"), &MissingExecutor)
        .unwrap();
    assert!(reply["_meta"][format!("{}outcome", shell.context.meta_prefix)] == "failed");
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
    assert_eq!(clients(&shell), json!([]));
    fs::remove_file(&clients_path).unwrap();
    let admitted = admit(&shell);
    let id = admitted["structuredContent"]["client"]["id"]
        .as_str()
        .unwrap();
    let path = temp
        .path()
        .join(admitted["structuredContent"]["file"].as_str().unwrap());
    let token = fs::read(&path).unwrap();
    let writer = shell.writer.lock().unwrap();
    assert!(writer.store.write_admitted_client(id, &token).is_err());
    assert!(fs::read(&path).unwrap() == token);
    let linked_id = uuid::Uuid::new_v4().to_string();
    let target = outside.path().join("untouched");
    let original = uuid::Uuid::new_v4().as_bytes().to_vec();
    fs::write(&target, &original).unwrap();
    std::os::unix::fs::symlink(&target, clients_path.join(format!("{linked_id}.jwt"))).unwrap();
    assert!(
        writer
            .store
            .write_admitted_client(&linked_id, &token)
            .is_err()
    );
    assert!(fs::read(target).unwrap() == original);
    drop(writer);

    for fault in [
        store::WriteFault::Write,
        store::WriteFault::FileSync,
        store::WriteFault::Rename,
        store::WriteFault::DirectorySync,
    ] {
        let temp = tempfile::tempdir().unwrap();
        let shell = established(temp.path());
        *shell.writer.lock().unwrap().store.fault.borrow_mut() = Some(fault);
        let reply = shell
            .submit(request(&shell, "admit-client.v1"), &MissingExecutor)
            .unwrap();
        if fault == store::WriteFault::DirectorySync {
            assert_succeeded_with_records(&shell, &reply, "admit-client.v1");
            assert_eq!(file_count(temp.path()), 1);
            assert_eq!(clients(&shell).as_array().unwrap().len(), 1);
            assert!(
                temp.path()
                    .join(reply["structuredContent"]["file"].as_str().unwrap())
                    .is_file()
            );
        } else {
            assert_eq!(file_count(temp.path()), 0);
            assert!(reply["_meta"][format!("{}outcome", shell.context.meta_prefix)] != "succeeded");
            assert_eq!(clients(&shell), json!([]));
        }
    }
}

fn assert_succeeded_with_records(shell: &Shell, reply: &Value, operation: &str) {
    assert!(reply["_meta"][format!("{}outcome", shell.context.meta_prefix)] == "succeeded");
    let invocation = &reply["_meta"][format!("{}invocation", shell.context.meta_prefix)];
    let state = shell.state().unwrap();
    let ending = state
        .records
        .iter()
        .rev()
        .find(|record| {
            record["type"] == "invocation-ended" && record["data"]["invocation"] == *invocation
        })
        .unwrap();
    assert!(ending["data"]["operation"] == format!("{}#{operation}", shell.context.core_package));
    assert!(ending["data"]["outcome"] == "succeeded");
    if let Some(client) = reply["structuredContent"].get("client") {
        assert!(ending["data"]["outputs"]["client"] == *client);
        assert!(ending["data"].get("inputs").is_none());
        assert!(ending["data"]["outputs"].get("file").is_none());
    }
}

#[test]
fn directory_sync_admission_keeps_its_file_and_repeat() {
    let temp = tempfile::tempdir().unwrap();
    let shell = established(temp.path());
    let mut input = request(&shell, "admit-client.v1");
    input["key"] = json!(uuid::Uuid::new_v4().to_string());
    *shell.writer.lock().unwrap().store.fault.borrow_mut() = Some(store::WriteFault::DirectorySync);
    let reply = shell.submit(input.clone(), &MissingExecutor).unwrap();
    assert_succeeded_with_records(&shell, &reply, "admit-client.v1");
    let admitted = clients(&shell);
    assert_eq!(admitted.as_array().unwrap().len(), 1);
    assert_eq!(file_count(temp.path()), 1);
    assert!(admitted[0]["id"] == reply["structuredContent"]["client"]["id"]);
    let path = temp
        .path()
        .join(reply["structuredContent"]["file"].as_str().unwrap());
    let bytes = fs::read(&path).unwrap();
    let repeat = shell.submit(input, &MissingExecutor).unwrap();
    assert!(repeat["structuredContent"] == reply["structuredContent"]);
    assert!(fs::read(&path).unwrap() == bytes);
    let context = shell.context.clone();
    let config = shell.config.clone();
    drop(shell);
    let reopened = Shell::open(temp.path(), context, config).unwrap();
    assert_eq!(clients(&reopened).as_array().unwrap().len(), 1);
    assert!(fs::read(path).unwrap() == bytes);
}

#[test]
fn directory_sync_client_removal_deletes_before_reply() {
    let temp = tempfile::tempdir().unwrap();
    let shell = established(temp.path());
    admit(&shell);
    *shell.writer.lock().unwrap().store.fault.borrow_mut() = Some(store::WriteFault::DirectorySync);
    let reply = shell
        .submit(request(&shell, "remove-client.v1"), &MissingExecutor)
        .unwrap();
    assert_succeeded_with_records(&shell, &reply, "remove-client.v1");
    assert_eq!(file_count(temp.path()), 0);
    assert_eq!(clients(&shell), json!([]));
}

#[test]
fn directory_sync_interface_removal_deletes_before_reply() {
    let temp = tempfile::tempdir().unwrap();
    let shell = established(temp.path());
    let api = &shell.context.templates["root"]["apiVersion"];
    let documents = json!([
        {"apiVersion":api,"kind":"Interface","metadata":{"name":"client-interface"},"spec":{"type":format!("{}#interface.v1",shell.context.core_package)}},
        {"apiVersion":api,"kind":"Interface","metadata":{"name":"secondary"},"from":"#client-interface"}
    ]);
    let registration = shell.submit(json!({"kind":"invoke","request":{"identity":{"kind":"instance","id":root(&shell)},"tool":"management.register.v1","arguments":{"documents":documents}}}), &MissingExecutor).unwrap();
    assert_succeeded_with_records(&shell, &registration, "register.v1");
    let mut input = request(&shell, "admit-client.v1");
    input["request"]["arguments"]["interface"] = json!("secondary");
    let admission = shell.submit(input, &MissingExecutor).unwrap();
    assert_succeeded_with_records(&shell, &admission, "admit-client.v1");
    assert_eq!(file_count(temp.path()), 1);
    let id = admission["structuredContent"]["client"]["interface"]["id"].clone();
    *shell.writer.lock().unwrap().store.fault.borrow_mut() = Some(store::WriteFault::DirectorySync);
    let reply = shell.submit(json!({"kind":"invoke","request":{"identity":{"kind":"instance","id":root(&shell)},"tool":"management.retire.v1","arguments":{"instance":{"kind":"Interface","name":"secondary"}}}}), &MissingExecutor).unwrap();
    assert_succeeded_with_records(&shell, &reply, "retire.v1");
    assert!(
        !shell
            .state()
            .unwrap()
            .objects
            .iter()
            .any(|object| object["id"] == id)
    );
    assert_eq!(file_count(temp.path()), 0);
}

#[test]
fn client_file_cleanup_retries_after_a_filesystem_error() {
    let temp = tempfile::tempdir().unwrap();
    let shell = established(temp.path());
    admit(&shell);
    let clients_path = temp.path().join("clients");
    let parked = temp.path().join("parked-clients");
    fs::rename(&clients_path, &parked).unwrap();
    std::os::unix::fs::symlink(&parked, &clients_path).unwrap();
    assert!(
        shell
            .submit(request(&shell, "remove-client.v1"), &MissingExecutor)
            .is_err()
    );
    assert_eq!(fs::read_dir(&parked).unwrap().count(), 1);
    fs::remove_file(&clients_path).unwrap();
    fs::rename(&parked, &clients_path).unwrap();
    assert_eq!(clients(&shell), json!([]));
    assert_eq!(file_count(temp.path()), 0);
}

#[test]
fn a_removal_whose_recovery_write_also_fails_deletes_before_reply() {
    let temp = tempfile::tempdir().unwrap();
    let shell = established(temp.path());
    admit(&shell);
    assert_eq!(file_count(temp.path()), 1);
    {
        let writer = shell.writer.lock().unwrap();
        let mut faults = writer.store.faults.borrow_mut();
        faults.push_back(store::WriteFault::DirectorySync);
        faults.push_back(store::WriteFault::DirectorySync);
    }
    let reply = shell
        .submit(request(&shell, "remove-client.v1"), &MissingExecutor)
        .unwrap();
    // CLT-003: no later commit may do the deletion this reply already reports.
    let files = file_count(temp.path());
    assert!(reply["_meta"][format!("{}outcome", shell.context.meta_prefix)] == "succeeded");
    assert_eq!(files, 0);
    assert_eq!(clients(&shell), json!([]));
}

#[test]
fn an_interface_removal_whose_recovery_write_also_fails_deletes_before_reply() {
    let temp = tempfile::tempdir().unwrap();
    let shell = established(temp.path());
    let api = &shell.context.templates["root"]["apiVersion"];
    let documents = json!([
        {"apiVersion":api,"kind":"Interface","metadata":{"name":"client-interface"},"spec":{"type":format!("{}#interface.v1",shell.context.core_package)}},
        {"apiVersion":api,"kind":"Interface","metadata":{"name":"secondary"},"from":"#client-interface"}
    ]);
    let registration = shell.submit(json!({"kind":"invoke","request":{"identity":{"kind":"instance","id":root(&shell)},"tool":"management.register.v1","arguments":{"documents":documents}}}), &MissingExecutor).unwrap();
    assert_succeeded_with_records(&shell, &registration, "register.v1");
    let mut input = request(&shell, "admit-client.v1");
    input["request"]["arguments"]["interface"] = json!("secondary");
    let admission = shell.submit(input, &MissingExecutor).unwrap();
    assert_succeeded_with_records(&shell, &admission, "admit-client.v1");
    assert_eq!(file_count(temp.path()), 1);
    {
        let writer = shell.writer.lock().unwrap();
        let mut faults = writer.store.faults.borrow_mut();
        faults.push_back(store::WriteFault::DirectorySync);
        faults.push_back(store::WriteFault::DirectorySync);
    }
    let reply = shell.submit(json!({"kind":"invoke","request":{"identity":{"kind":"instance","id":root(&shell)},"tool":"management.retire.v1","arguments":{"instance":{"kind":"Interface","name":"secondary"}}}}), &MissingExecutor).unwrap();
    let files = file_count(temp.path());
    assert!(reply["_meta"][format!("{}outcome", shell.context.meta_prefix)] == "succeeded");
    assert_eq!(files, 0);
}
