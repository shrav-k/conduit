//! Per-user CLI files, independent of the project and controller store.

use crate::{Config, Result, author, local_controller_url, store};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

const CONTEXT_FILE: &str = "context.json";

pub fn escape_line_breaks(text: &str) -> String {
    text.replace('\n', "\\n").replace('\r', "\\r")
}

pub fn directory() -> Result<PathBuf> {
    if let Some(value) = std::env::var_os("CONDUIT_CONFIG_DIR").filter(|value| !value.is_empty()) {
        let directory = PathBuf::from(value);
        return if directory.is_absolute() {
            Ok(directory)
        } else {
            Err("CONDUIT_CONFIG_DIR must be absolute".into())
        };
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    if !home.is_absolute() {
        return Err(
            "HOME must be set to an absolute path when CONDUIT_CONFIG_DIR is absent or empty"
                .into(),
        );
    }
    Ok(home.join(".config/conduit"))
}

/// Public discovery alone supplies neither proof nor a trust pin.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientEndpoint {
    pub socket: PathBuf,
    pub controller: String,
    pub version: String,
}
impl ClientEndpoint {
    pub fn record(&self) -> Result<()> {
        let dir = directory()?;
        write_private(
            &dir,
            CONTEXT_FILE,
            &serde_json::to_vec(self).map_err(|_| "IFC-061: cannot encode client endpoint")?,
        )
        .map_err(|error| {
            format!(
                "cannot write {:?}: {}",
                dir.join(CONTEXT_FILE),
                escape_line_breaks(&error)
            )
        })
    }

    pub fn read() -> Result<Self> {
        let file = directory()?.join(CONTEXT_FILE);
        let invalid = "IFC-061: start the controller and select an admitted client by reference";
        let endpoint: Self =
            serde_json::from_slice(&store::private_read(&file).map_err(|_| invalid)?)
                .map_err(|_| invalid)?;
        if !endpoint.socket.is_absolute()
            || endpoint.controller.is_empty()
            || endpoint.version.is_empty()
        {
            return Err(invalid.into());
        }
        Ok(endpoint)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControllerContext {
    pub store: PathBuf,
    pub url: String,
    pub version: String,
}

impl ControllerContext {
    pub fn record(&self) -> Result<()> {
        let directory =
            directory().map_err(|error| format!("cannot locate {CONTEXT_FILE}: {error}"))?;
        let file = directory.join(CONTEXT_FILE);
        let write = || {
            let bytes = serde_json::to_vec(self).map_err(|error| error.to_string())?;
            write_private(&directory, CONTEXT_FILE, &bytes)
        };
        write().map_err(|error| format!("cannot write {file:?}: {error}"))
    }
}

/// Locate and verify the current serving store without opening it for recovery.
pub async fn current() -> Result<(PathBuf, ControllerContext)> {
    let file = directory()
        .map_err(|error| format!("cannot locate {CONTEXT_FILE}: {error}"))?
        .join(CONTEXT_FILE);
    let bytes = fs::read(&file).map_err(|error| format!("cannot read {file:?}: {error}"))?;
    let invalid = || {
        format!(
            "{file:?} must contain exactly three strings named store, url and version, with an absolute store path"
        )
    };
    if bytes.iter().find(|byte| !byte.is_ascii_whitespace()) != Some(&b'{') {
        return Err(invalid());
    }
    let context: ControllerContext = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    if !context.store.is_absolute() {
        return Err(invalid());
    }
    let store_error = |cause: &str| format!("{file:?}: store {:?} {cause}", context.store);
    if !crate::store::initialized(&context.store) {
        return Err(store_error("is not initialized"));
    }
    let fixed = Config::for_context(&context.store)
        .map_err(|error| store_error(&format!("cannot be read: {error}")))?;
    if fixed.controller_url != context.url {
        return Err(store_error(
            "has a fixed URL that differs from the context URL",
        ));
    }
    let endpoint = local_controller_url(&context.url)
        .map_err(|error| store_error(&format!("has an invalid fixed URL: {error}")))?;
    author::require_serving(&context.store, &endpoint, true)
        .await
        .map_err(|error| {
            store_error(&format!(
                "has no serving controller at {} as its root: {error}",
                escape_line_breaks(&context.url)
            ))
        })?;
    Ok((file, context))
}

pub(crate) fn cache_archive(hex: &str, bytes: &[u8]) {
    let write = || {
        let packages = directory()
            .map_err(|error| format!("cannot locate packages/{hex}: {error}"))?
            .join("packages");
        write_private(&packages, hex, bytes)
            .map_err(|error| format!("cannot write {:?}: {error}", packages.join(hex)))
    };
    if let Err(error) = write() {
        eprintln!("conduit install: cache was not written: {error}");
    }
}

// Each missing configuration directory is made exactly 0700, even under a setgid parent.
fn write_private(directory: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    store::exact_directory_all(directory, 0o700)
        .map_err(|error| format!("cannot create its directory with mode 0700: {error}"))?;
    store::atomic_write(directory, name, bytes)
}

// Linux would give each new directory the parent's setgid bit; macOS never does.
#[cfg(test)]
#[test]
fn private_cache_under_a_setgid_parent_is_exactly_0700() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let temp = tempfile::tempdir().unwrap();
    let mode = |path: &Path| fs::symlink_metadata(path).unwrap().mode() & 0o7777;
    fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o2770)).unwrap();
    assert_eq!(mode(temp.path()), 0o2770);
    let cache = temp.path().join("config/packages");
    write_private(&cache, "archive", b"test").unwrap();
    assert_eq!(mode(cache.parent().unwrap()), 0o700);
    assert_eq!(mode(&cache), 0o700);
    assert_eq!(mode(&cache.join("archive")), 0o600);
    assert_eq!(mode(temp.path()), 0o2770);
}
