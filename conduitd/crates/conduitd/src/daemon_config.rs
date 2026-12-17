//! Strict startup configuration, read before opening a store.
use crate::{Config, Result, StoreKind};
use serde_json::{Map, Value};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

pub(crate) struct Configuration {
    pub store: StoreKind,
    pub store_directory: PathBuf,
    pub secrets_directory: PathBuf,
    pub identity: Option<String>,
    pub machine: Map<String, Value>,
    pub listen: Option<String>,
    pub runtime: Config,
}

pub(crate) fn default_file() -> Result<PathBuf> {
    if !cfg!(target_os = "macos") {
        return Err("--config FILE is required on this platform (D-32); nothing changed".into());
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).filter(|p| p.is_absolute())
        .ok_or("cannot locate conduitd.yaml: HOME must name an absolute directory, or give --config FILE (D-32); nothing changed")?;
    Ok(home.join("Library/Application Support/Conduit/conduitd.yaml"))
}

impl Configuration {
    pub fn read(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: cannot read configuration: {e}; expected a readable conduitd.yaml (D-36); nothing changed", path.display()))?;
        let home = std::env::var_os("HOME").map(PathBuf::from);
        Self::parse(path, &bytes, home.as_deref())
    }

    fn parse(path: &Path, bytes: &[u8], home: Option<&Path>) -> Result<Self> {
        let reader = Reader(path);
        let documents = conduit_loader::read_bytes(conduit_loader::Syntax::Yaml, bytes)
            .map_err(|e| format!("{}: configuration document: {e}; expected one strict YAML mapping (D-36); nothing changed", path.display()))?;
        if documents.len() != 1 {
            return Err(reader.error(
                "document",
                &format!("{} documents", documents.len()),
                "exactly one YAML mapping",
            ));
        }
        let value = documents[0].to_json();
        let top = reader.object(
            "document",
            &value,
            &[
                "role",
                "store",
                "storeDirectory",
                "secretsDirectory",
                "identity",
                "machine",
                "listen",
                "runner",
                "stop",
            ],
        )?;
        let role = reader.string("role", reader.required(top, "role")?)?;
        if !["controller", "machine"].contains(&role.as_str()) {
            return Err(reader.error("role", &role, "controller or machine"));
        }
        if role == "machine" {
            return Err("role: machine: the machine role is built into the controller in v0 (D-32); it comes with the network stage; set `role: controller`; nothing changed".into());
        }
        let machine = reader.object(
            "machine",
            reader.required(top, "machine")?,
            &["name", "type", "platform", "lease"],
        )?;
        let name = reader.string(
            "machine.name",
            machine
                .get("name")
                .ok_or_else(|| reader.error("machine.name", "a missing key", "a required name"))?,
        )?;
        if !conduit_controller::valid_machine_name(&name) {
            return Err(reader.error("machine.name", &name, "an OBJ-001 name"));
        }
        if ["management", "access", "core"].contains(&name.as_str()) {
            return Err(reader.error(
                "machine.name",
                &name,
                "a name other than management, access and core (IFC-014)",
            ));
        }
        for key in ["type", "platform", "lease"] {
            if let Some(value) = machine.get(key) {
                reader.string(&format!("machine.{key}"), value)?;
            }
        }
        let computer = "github.com/shrav-k/conduit/core#computer.v1";
        if let Some(ty) = machine.get("type")
            && ty != computer
        {
            return Err(format!(
                "{}: machine.type: found {ty}. Only {computer} is supported (D-33). Set machine.type to {computer} or omit it. Startup stopped and nothing changed.",
                path.display()
            ));
        }
        if let Some(lease) = machine.get("lease").and_then(Value::as_str)
            && !conduit_controller::valid_machine_lease(lease)
        {
            return Err(reader.error(
                "machine.lease",
                lease,
                "a positive whole number followed by s, m or h (OBJ-029)",
            ));
        }
        let store = reader.string("store", reader.required(top, "store")?)?;
        let store = match store.as_str() {
            "file" => StoreKind::File,
            "sqlite" => StoreKind::Sqlite,
            _ => return Err(reader.error("store", &store, "file or sqlite")),
        };
        let store_directory = reader.path(
            "storeDirectory",
            reader.required(top, "storeDirectory")?,
            home,
        )?;
        let secrets_directory = reader.path(
            "secretsDirectory",
            reader.required(top, "secretsDirectory")?,
            home,
        )?;
        let store_key = directory_key(&store_directory);
        let secrets_key = directory_key(&secrets_directory);
        if store_key.starts_with(&secrets_key) || secrets_key.starts_with(&store_key) {
            return Err(reader.error(
                "secretsDirectory",
                &secrets_directory.display().to_string(),
                "a directory different from storeDirectory, with neither inside the other",
            ));
        }
        let identity = top
            .get("identity")
            .map(|v| reader.string("identity", v))
            .transpose()?;
        if let Some(identity) = &identity
            && !valid_identity(identity)
        {
            return Err(reader.error(
                "identity",
                identity,
                "spiffe://T/conduit/controller with a valid trust domain",
            ));
        }
        let listen = if let Some(value) = top.get("listen") {
            let listen = reader.object("listen", value, &["local"])?;
            listen
                .get("local")
                .map(|v| reader.string("listen.local", v))
                .transpose()?
        } else {
            None
        };
        if let Some(local) = &listen {
            crate::local_controller_url(local).map_err(|e| {
                reader.error("listen.local", local, &format!("a loopback MCP URL: {e}"))
            })?;
        }
        let mut runtime = Config {
            store: Some(store),
            ..Config::default()
        };
        if let Some(value) = top.get("runner") {
            let runner = reader.object(
                "runner",
                value,
                &[
                    "callTimeoutSeconds",
                    "initializeTimeoutSeconds",
                    "guardAskTimeoutSeconds",
                    "outputCapBytes",
                    "outputAgeSeconds",
                    "passEnvironment",
                ],
            )?;
            for (key, destination) in [
                ("callTimeoutSeconds", &mut runtime.call_timeout),
                ("initializeTimeoutSeconds", &mut runtime.initialize_timeout),
                ("guardAskTimeoutSeconds", &mut runtime.guard_ask_timeout),
                ("outputAgeSeconds", &mut runtime.max_output_age),
            ] {
                if let Some(value) = runner.get(key) {
                    *destination =
                        Duration::from_secs(reader.number(&format!("runner.{key}"), value)?);
                }
            }
            if let Some(value) = runner.get("outputCapBytes") {
                runtime.max_output_bytes = usize::try_from(
                    reader.number("runner.outputCapBytes", value)?,
                )
                .map_err(|_| {
                    reader.error(
                        "runner.outputCapBytes",
                        &value.to_string(),
                        "a nonnegative byte count that fits this platform",
                    )
                })?;
            }
            if let Some(value) = runner.get("passEnvironment") {
                let items = value.as_array().ok_or_else(|| {
                    reader.error(
                        "runner.passEnvironment",
                        &value.to_string(),
                        "a list of strings",
                    )
                })?;
                runtime.pass_environment = items
                    .iter()
                    .enumerate()
                    .map(|(i, v)| reader.string(&format!("runner.passEnvironment[{i}]"), v))
                    .collect::<Result<_>>()?;
            }
        }
        if let Some(value) = top.get("stop") {
            let stop = reader.object("stop", value, &["gracePeriodSeconds"])?;
            if let Some(value) = stop.get("gracePeriodSeconds") {
                runtime.grace_period =
                    Duration::from_secs(reader.number("stop.gracePeriodSeconds", value)?);
                if std::time::Instant::now()
                    .checked_add(runtime.grace_period)
                    .is_none()
                {
                    return Err(reader.error(
                        "stop.gracePeriodSeconds",
                        &value.to_string(),
                        "a grace period that fits the monotonic clock",
                    ));
                }
            }
        }
        Ok(Self {
            store,
            store_directory,
            secrets_directory,
            identity,
            machine: machine.clone(),
            listen,
            runtime,
        })
    }

    pub fn machine_report(&self, context: &conduit_controller::Context) -> Result<Value> {
        let mut report = crate::local_machine(std::collections::BTreeMap::new())?;
        report.as_object_mut().unwrap().extend(self.machine.clone());
        let machine = serde_json::from_value(report.clone())
            .map_err(|e| format!("machine: {e} (D-33); nothing changed"))?;
        conduit_controller::first_start_machine_declaration(&machine, context)?;
        Ok(report)
    }

    pub fn check_stored_machine(&self, objects: &[Value]) -> Result<()> {
        let stopped = match self.store {
            StoreKind::File => "Startup stopped and nothing changed.",
            StoreKind::Sqlite => {
                "Startup stopped. The committed store is unchanged; a read may leave state.db-wal and state.db-shm beside it."
            }
        };
        let stored = objects
            .iter()
            .find(|o| o["kind"] == "Machine" && o["first_start"] == true)
            .ok_or_else(|| format!("store has no controller Machine (D-33). Select a compatible store or restore a compatible backup. {stopped}"))?;
        // Defaults apply at init. A run compares only the fields the author supplied.
        for key in ["name", "lease", "platform", "type"] {
            let Some(configured) = self.machine.get(key).and_then(Value::as_str) else {
                continue;
            };
            let value = stored[key].as_str().ok_or_else(|| format!(
                "store's controller Machine has no machine.{key} (D-33). Select a compatible store or restore a compatible backup. {stopped}"
            ))?;
            if configured != value {
                let repair = if key == "name" {
                    format!(
                        "Set machine.name to {value} or select the store matching {configured}."
                    )
                } else {
                    format!(
                        "Set machine.{key} to {value}, or make a new store with conduitd controller init."
                    )
                };
                return Err(format!(
                    "machine.{key} {configured} differs from the store's controller Machine {key} {value} (D-33). {repair} {stopped}"
                ));
            }
        }
        Ok(())
    }
}

pub(crate) fn valid_identity(identity: &str) -> bool {
    identity
        .strip_prefix("spiffe://")
        .and_then(|s| s.strip_suffix("/conduit/controller"))
        .is_some_and(conduit_controller::valid_trust_domain)
}

// Compare equivalent spellings without changing the path that filesystem checks inspect.
fn directory_key(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut key = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                key.pop();
            }
            Component::CurDir => (),
            component => key.push(component.as_os_str()),
        }
        if let Ok(resolved) = key.canonicalize() {
            key = resolved;
        }
    }
    key
}

struct Reader<'a>(&'a Path);
impl Reader<'_> {
    fn error(&self, key: &str, found: &str, accepted: &str) -> String {
        let rule = match key {
            "role" => "D-32",
            "identity" => "D-33, FST-007",
            key if key == "machine" || key.starts_with("machine.") => "D-33",
            _ => "D-36",
        };
        format!(
            "{}: {key}: found {found}; expected {accepted} ({rule}); nothing changed",
            self.0.display()
        )
    }
    fn object<'a>(
        &self,
        key: &str,
        value: &'a Value,
        allowed: &[&str],
    ) -> Result<&'a Map<String, Value>> {
        let object = value
            .as_object()
            .ok_or_else(|| self.error(key, &value.to_string(), "a mapping"))?;
        if let Some(unknown) = object.keys().find(|key| !allowed.contains(&key.as_str())) {
            return Err(self.error(
                &format!("{key}.{unknown}"),
                "an unknown key",
                &format!("only {}", allowed.join(", ")),
            ));
        }
        Ok(object)
    }
    fn required<'a>(&self, object: &'a Map<String, Value>, key: &str) -> Result<&'a Value> {
        object
            .get(key)
            .ok_or_else(|| self.error(key, "a missing key", "a required string"))
    }
    fn string(&self, key: &str, value: &Value) -> Result<String> {
        value
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| self.error(key, &value.to_string(), "a string"))
    }
    fn number(&self, key: &str, value: &Value) -> Result<u64> {
        value
            .as_u64()
            .ok_or_else(|| self.error(key, &value.to_string(), "a nonnegative integer"))
    }
    fn path(&self, key: &str, value: &Value, home: Option<&Path>) -> Result<PathBuf> {
        let text = self.string(key, value)?;
        let path = if let Some(tail) = text.strip_prefix("~/") {
            home.filter(|p| p.is_absolute())
                .ok_or_else(|| {
                    self.error(
                        key,
                        "~/ without an absolute HOME",
                        "an absolute path or ~/ with an absolute HOME",
                    )
                })?
                .join(tail.trim_start_matches('/'))
        } else {
            PathBuf::from(&text)
        };
        if !path.is_absolute() {
            return Err(self.error(key, &text, "an absolute path or a path beginning ~/"));
        }
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn base() -> Value {
        json!({"role":"controller", "machine":{"name":"local"}, "store":"file", "storeDirectory":"/tmp/conduit-config-store", "secretsDirectory":"/tmp/conduit-config-secrets"})
    }
    fn parse(value: &Value) -> Result<Configuration> {
        Configuration::parse(
            Path::new("startup.yaml"),
            value.to_string().as_bytes(),
            Some(Path::new("/tmp/conduit-home")),
        )
    }
    #[test]
    fn configuration_requires_machine_name_and_checks_its_declaration() {
        let mut missing = base();
        missing.as_object_mut().unwrap().remove("machine");
        assert!(parse(&missing).err().unwrap().contains("machine"));
        missing["role"] = json!("machine");
        let error = parse(&missing).err().unwrap();
        assert!(
            error.contains("D-32") && error.contains("set `role: controller`"),
            "{error}"
        );
        for machine in [
            json!({}),
            json!({"name":"management"}),
            json!({"name":"access"}),
            json!({"name":"core"}),
            json!({"name":"Bad"}),
            json!({"name":"local","unknown":1}),
            json!({"name":"local","type":"example.org/types#other.v1"}),
            json!({"name":"local","lease":"0m"}),
            json!({"name":"local","lease":"01m"}),
        ] {
            let mut config = base();
            config["machine"] = machine;
            let error = parse(&config).err().unwrap();
            assert!(
                error.contains("D-33") && error.contains("nothing changed"),
                "{error}"
            );
        }
        let context =
            crate::boundary::context(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
                .unwrap();
        let mut mismatch = base();
        mismatch["machine"]["platform"] = json!("unsupported/other");
        assert!(
            parse(&mismatch)
                .unwrap()
                .machine_report(&context)
                .unwrap_err()
                .contains("differs")
        );
        let mut config = base();
        config["machine"]["name"] = json!("workbench");
        config["machine"]["lease"] = json!("12m");
        let report = parse(&config).unwrap().machine_report(&context).unwrap();
        assert_eq!(report["name"], "workbench");
        assert_eq!(report["lease"], "12m");
    }
    #[test]
    fn run_checks_only_the_machine_fields_supplied() {
        let mut config = base();
        let stored = [json!({"kind":"Machine","first_start":true,"name":"local",
            "type":"example.org/old#other.v1","lease":"1h","platform":"linux/arm64"})];
        parse(&config)
            .unwrap()
            .check_stored_machine(&stored)
            .unwrap();
        config["machine"]["type"] = json!("github.com/shrav-k/conduit/core#computer.v1");
        let error = parse(&config)
            .unwrap()
            .check_stored_machine(&stored)
            .unwrap_err();
        for detail in [
            "machine.type",
            "computer.v1",
            "example.org/old#other.v1",
            "D-33",
            "conduitd controller init",
        ] {
            assert!(error.contains(detail), "{error}");
        }
    }
    #[test]
    fn configuration_requires_one_strict_document() {
        for bytes in [
            "",
            "---\nrole: controller\n---\nrole: controller",
            "role: controller\nrole: machine",
            "role: [",
            "[]",
        ] {
            let error = Configuration::parse(Path::new("startup.yaml"), bytes.as_bytes(), None)
                .err()
                .unwrap();
            assert!(error.contains("startup.yaml") && error.contains("nothing changed"));
        }
    }
    #[test]
    fn configuration_rejects_unknown_missing_and_wrongly_typed_keys() {
        for key in ["role", "store", "storeDirectory", "secretsDirectory"] {
            let mut value = base();
            value.as_object_mut().unwrap().remove(key);
            assert!(parse(&value).err().unwrap().contains(key));
            value[key] = json!(3);
            assert!(parse(&value).is_err());
        }
        for (key, value) in [
            ("unknown", json!(true)),
            ("listen", json!({"remote":"x"})),
            ("runner", json!({"unknown":1})),
            ("stop", json!({"unknown":1})),
            ("identity", json!(false)),
            ("runner", json!({"passEnvironment":[1]})),
            ("runner", json!({"passEnvironment":"PATH"})),
            ("listen", json!({"local":3})),
            ("stop", json!([])),
        ] {
            let mut config = base();
            config[key] = value;
            let error = parse(&config).err().unwrap();
            assert!(
                error.contains(key)
                    && error.contains("found")
                    && error.contains("expected")
                    && error.contains("nothing changed")
            );
        }
        for key in [
            "callTimeoutSeconds",
            "initializeTimeoutSeconds",
            "guardAskTimeoutSeconds",
            "outputCapBytes",
            "outputAgeSeconds",
        ] {
            for value in [json!(-1), json!(1.5), json!("30")] {
                let mut config = base();
                config["runner"] = json!({key:value});
                assert!(parse(&config).is_err());
            }
        }
        let mut config = base();
        config["stop"] = json!({"gracePeriodSeconds":-1});
        assert!(parse(&config).is_err());
    }
    #[test]
    fn configuration_checks_paths_identity_and_loopback_address() {
        for (key, value) in [
            ("role", "worker"),
            ("store", "memory"),
            ("storeDirectory", "relative"),
            ("secretsDirectory", "/tmp/conduit-config-store"),
            ("secretsDirectory", "/tmp/unused/../conduit-config-store"),
            ("identity", "spiffe://Invalid/conduit/controller"),
            ("identity", "spiffe://valid/conduit/object"),
        ] {
            let mut config = base();
            config[key] = json!(value);
            assert!(parse(&config).is_err());
        }
        let mut config = base();
        config["listen"] = json!({"local":"http://192.0.2.1:3000/mcp"});
        assert!(parse(&config).is_err());
        config = base();
        config["storeDirectory"] = json!("~/store");
        assert!(
            Configuration::parse(
                Path::new("startup.yaml"),
                config.to_string().as_bytes(),
                None
            )
            .is_err()
        );
    }
    #[test]
    fn configuration_expands_home_and_reads_runner_and_stop() {
        let mut config = base();
        config["storeDirectory"] = json!("~/store");
        config["identity"] = json!("spiffe://valid.test/conduit/controller");
        config["runner"] = json!({"callTimeoutSeconds":1,"initializeTimeoutSeconds":2,"guardAskTimeoutSeconds":3,"outputCapBytes":4,"outputAgeSeconds":5,"passEnvironment":["PATH"]});
        config["stop"] = json!({"gracePeriodSeconds":6});
        let config = parse(&config).unwrap();
        assert_eq!(config.store_directory, Path::new("/tmp/conduit-home/store"));
        assert_eq!(config.runtime.call_timeout, Duration::from_secs(1));
        assert_eq!(config.runtime.initialize_timeout, Duration::from_secs(2));
        assert_eq!(config.runtime.guard_ask_timeout, Duration::from_secs(3));
        assert_eq!(config.runtime.max_output_bytes, 4);
        assert_eq!(config.runtime.max_output_age, Duration::from_secs(5));
        assert_eq!(config.runtime.pass_environment, ["PATH"]);
        assert_eq!(config.runtime.grace_period, Duration::from_secs(6));
    }
}
