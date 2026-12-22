use serde_json::{Value, json};
use std::{fs, os::unix::fs::DirBuilderExt, path::Path, process::Command};

// Cargo supplies the binary paths for integration targets. Unit tests
// use the same adjacent programs as the Runner tests.
pub(super) fn program(path: Option<&str>, name: &str) -> std::path::PathBuf {
    path.map(Into::into).unwrap_or_else(|| {
        std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join(name)
    })
}

fn fixture_program() -> std::path::PathBuf {
    program(
        option_env!("CARGO_BIN_EXE_fixture-installation"),
        "fixture-installation",
    )
}

/// Existing integration fixtures share the real startup-file and program boundary.
pub fn command(store: &Path, verb: &str, extra: &[&str]) -> Command {
    let parent = store.parent().unwrap();
    let mut command;
    if matches!(verb, "init" | "serve") {
        let secrets = parent.join(format!(
            "{}-secrets",
            store.file_name().unwrap().to_string_lossy()
        ));
        if verb == "serve" && !secrets.exists() {
            fs::DirBuilder::new().mode(0o700).create(&secrets).unwrap();
        }
        // The test store's kind, or the kind the directory already holds (V-11s-b).
        let kind = if store.join(conduitd::store_checks::FILE_STORE).is_file() {
            "file"
        } else if store.join(conduitd::store_checks::SQLITE_STORE).exists() {
            "sqlite"
        } else {
            conduitd::store_checks::kind().name()
        };
        let mut config = json!({"role":"controller","machine":{"name":"local"}, "store":kind, "storeDirectory":store, "secretsDirectory":secrets});
        for pair in extra.chunks_exact(2) {
            let number = || {
                pair[1]
                    .parse::<u64>()
                    .map(Value::from)
                    .unwrap_or_else(|_| json!(pair[1]))
            };
            match pair[0] {
                "--url" => config["listen"]["local"] = json!(pair[1]),
                "--store" => config["store"] = json!(pair[1]),
                "--grace-period-seconds" => config["stop"]["gracePeriodSeconds"] = number(),
                "--call-timeout-seconds" => config["runner"]["callTimeoutSeconds"] = number(),
                "--initialize-timeout-seconds" => {
                    config["runner"]["initializeTimeoutSeconds"] = number()
                }
                "--guard-ask-timeout-seconds" => {
                    config["runner"]["guardAskTimeoutSeconds"] = number()
                }
                "--output-cap-bytes" => config["runner"]["outputCapBytes"] = number(),
                "--output-age-seconds" => config["runner"]["outputAgeSeconds"] = number(),
                "--pass-environment" => {
                    if config["runner"]["passEnvironment"].is_null() {
                        config["runner"]["passEnvironment"] = json!([]);
                    }
                    config["runner"]["passEnvironment"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!(pair[1]));
                }
                other => panic!("unconverted startup fixture option {other}"),
            }
        }
        assert!(extra.len().is_multiple_of(2));
        let file = parent.join(format!("conduitd-{}.yaml", uuid::Uuid::new_v4()));
        fs::write(&file, serde_json::to_vec(&config).unwrap()).unwrap();
        command = Command::new(if verb == "init" {
            fixture_program()
        } else {
            program(option_env!("CARGO_BIN_EXE_conduitd"), "conduitd")
        });
        if verb == "init" {
            command.args(["controller", "init"]);
        } else {
            command.arg("run");
        }
        command.arg("--config").arg(file);
    } else {
        command = Command::new(fixture_program());
        command.arg(verb).arg("--store").arg(store).args(extra);
    }
    command
        .env("HOME", parent)
        .env("CONDUIT_CONFIG_DIR", parent.join("config"));
    command
}

#[allow(dead_code)]
pub fn first_reply(stdout: &[u8]) -> Value {
    let rows: Vec<Value> = std::str::from_utf8(stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(rows.len(), 2, "init must print two JSON lines");
    assert!(rows[1]["initialized"]["identity"].is_string());
    rows[0].clone()
}

#[allow(dead_code)]
pub fn ready(store: &Path, url: &str) -> Value {
    let ids: Value =
        serde_json::from_slice(&fs::read(store.join("fixture.json")).unwrap()).unwrap();
    assert_eq!(
        conduitd::Config::for_store(store).unwrap().controller_url,
        url
    );
    json!({"ready":{"socket":store.canonicalize().unwrap().join("client.sock"),"controller":ids["controller"]}})
}

/// For tests that are themselves the admitted executable.
#[allow(dead_code)]
pub fn initialize_here(store: &Path, url: &str) {
    let command = command(store, "init", &["--url", url]);
    let file = Path::new(command.get_args().last().unwrap());
    conduitd::install_crypto_provider();
    conduitd::client_api::fixture::initialize(file).unwrap();
}
