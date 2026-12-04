//! Scratch fixtures shared with the harness tests. No ambient store is opened.
use conduit_shell::{Config, MissingExecutor, Shell, boundary};
use serde_json::{Value, json};
use std::{
    fs,
    net::TcpListener,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

pub type Result<T> = std::result::Result<T, String>;

pub fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

pub fn is_client_operation(operation: &str) -> bool {
    ["admit-client.v1", "remove-client.v1"]
        .iter()
        .any(|name| operation.ends_with(name))
}

pub fn established(path: &Path, repository: &Path) -> Result<Shell> {
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        .map_err(|_| "scratch mode failed")?;
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|_| "loopback bind failed")?;
    let address = listener
        .local_addr()
        .map_err(|_| "loopback address failed")?;
    if address.port() == 3000 {
        return Err("default port allocated".into());
    }
    let config = Config {
        engine_url: format!("http://{address}/mcp"),
        ..Config::default()
    };
    drop(listener);
    let shell = Shell::open(path, boundary::context(repository)?, config)?;
    shell.submit(json!({"kind":"first-start","machine":{"hostname":"probe.example","labels":{"kubernetes.io/hostname":"probe.example","kubernetes.io/os":"linux","kubernetes.io/arch":"amd64"},"state":"reachable"}}), &MissingExecutor)?;
    Ok(shell)
}

pub fn management(shell: &Shell) -> Result<Value> {
    shell
        .state()?
        .objects
        .iter()
        .find(|o| o["kind"] == "Conduit" && o["local_name"] == "management")
        .cloned()
        .ok_or("root management absent".into())
}

/// The only direct store edit: retain every field and every other operation.
pub fn older_store(path: &Path) -> Result<(Shell, Value, Value)> {
    let shell = established(path, &repository())?;
    let before = management(&shell)?;
    let context = shell.context.clone();
    let config = shell.config.clone();
    drop(shell);
    let file = path.join("state.json");
    let mode = fs::metadata(&file)
        .map_err(|_| "state metadata failed")?
        .permissions();
    let mut stored: Value =
        serde_json::from_slice(&fs::read(&file).map_err(|_| "state read failed")?)
            .map_err(|_| "state JSON failed")?;
    let object = stored["state"]["objects"]
        .as_array_mut()
        .ok_or("state objects absent")?
        .iter_mut()
        .find(|o| o["id"] == before["id"])
        .ok_or("management absent in state")?;
    object["operations"]
        .as_array_mut()
        .ok_or("operations absent")?
        .retain(|op| !op.as_str().is_some_and(is_client_operation));
    let after = object.clone();
    fs::write(
        &file,
        serde_json::to_vec(&stored).map_err(|_| "state encoding failed")?,
    )
    .map_err(|_| "state write failed")?;
    fs::set_permissions(&file, mode).map_err(|_| "state mode failed")?;
    Ok((Shell::open(path, context, config)?, before, after))
}

/// Preserve text byte for byte except the two Operation documents and named list items.
pub fn double_text(original: &str) -> (String, usize, usize) {
    let mut documents = 0;
    let mut items = 0;
    let mut kept = Vec::new();
    for document in original.split("---\n") {
        let operation = document.lines().any(|l| l == "kind: Operation")
            && document
                .lines()
                .any(|l| matches!(l, "  name: admit-client.v1" | "  name: remove-client.v1"));
        if operation {
            documents += 1;
            continue;
        }
        let filtered: String = document
            .split_inclusive('\n')
            .filter(|line| {
                let remove =
                    line.trim_start().starts_with("- ") && is_client_operation(line.trim());
                if remove {
                    items += 1;
                }
                !remove
            })
            .collect();
        kept.push(filtered);
    }
    (kept.join("---\n"), documents, items)
}

pub fn make_double(destination: &Path) -> Result<Vec<Value>> {
    fn copy(source: &Path, target: &Path, relative: &Path, edits: &mut Vec<Value>) -> Result<()> {
        fs::create_dir(target).map_err(|_| "double directory failed")?;
        let mut entries: Vec<_> = fs::read_dir(source)
            .map_err(|_| "spec listing failed")?
            .collect::<std::io::Result<_>>()
            .map_err(|_| "spec entry failed")?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let name = entry.file_name();
            let rel = relative.join(&name);
            let ty = entry.file_type().map_err(|_| "spec type failed")?;
            if ty.is_dir() {
                copy(&entry.path(), &target.join(name), &rel, edits)?;
            } else if ty.is_file() {
                if rel.starts_with("core") && rel.extension().is_some_and(|e| e == "yaml") {
                    let original =
                        fs::read_to_string(entry.path()).map_err(|_| "spec read failed")?;
                    let (modified, documents, items) = double_text(&original);
                    if documents + items != 0 {
                        edits.push(json!({"file":format!("spec/{}", rel.display()),"operation_documents_removed":documents,"list_items_removed":items,"lines_removed":original.lines().count() - modified.lines().count()}));
                    }
                    fs::write(target.join(name), modified).map_err(|_| "double write failed")?;
                } else {
                    fs::copy(entry.path(), target.join(name)).map_err(|_| "spec copy failed")?;
                }
            } else {
                return Err("spec has a non-regular entry".into());
            }
        }
        Ok(())
    }
    let mut edits = Vec::new();
    copy(
        &repository().join("spec"),
        &destination.join("spec"),
        Path::new(""),
        &mut edits,
    )?;
    Ok(edits)
}
