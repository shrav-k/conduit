//! The program's settings, read once at its start, and the settings each call carries.
use crate::{reasons, shape};
use runtime_provider_kit::{Unavailable, names};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    time::Duration,
};

/// The manifest maps the setting `socket` here.
pub const SOCKET_VARIABLE: &str = "DOCKER_PROVIDER_SOCKET";
/// The manifest maps the setting `maxLifetime` here.
pub const MAX_LIFETIME_VARIABLE: &str = "DOCKER_PROVIDER_MAX_LIFETIME";
/// The Type's default for `maxLifetime`, in seconds.
pub const DEFAULT_MAX_LIFETIME: u64 = 3600;

pub struct Settings {
    pub home: PathBuf,
    pub socket: PathBuf,
    pub max_lifetime: Duration,
}

impl Settings {
    /// Reads the three variables through `variable`; a refusal names the variable, never a value.
    pub fn from_variables(variable: impl Fn(&str) -> Option<OsString>) -> Result<Self, String> {
        let home = variable(names::STATE_DIR_VARIABLE)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                format!(
                    "the docker provider needs {}, its state directory (INST-009), to start",
                    names::STATE_DIR_VARIABLE
                )
            })?;
        let home = PathBuf::from(home);
        if !home.is_absolute() {
            return Err(format!(
                "the docker provider needs {} to be an absolute path",
                names::STATE_DIR_VARIABLE
            ));
        }
        let socket = variable(SOCKET_VARIABLE)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                format!(
                    "the docker provider needs {SOCKET_VARIABLE}, the setting `socket`, to start"
                )
            })?;
        let socket = PathBuf::from(socket);
        if !socket.is_absolute() {
            return Err(format!(
                "the docker provider needs {SOCKET_VARIABLE}, the setting `socket`, to be an absolute path"
            ));
        }
        let seconds = match variable(MAX_LIFETIME_VARIABLE) {
            None => DEFAULT_MAX_LIFETIME,
            Some(value) => value
                .to_str()
                .and_then(|text| text.parse::<u64>().ok())
                .filter(|seconds| (1..=i32::MAX as u64).contains(seconds))
                .ok_or_else(|| {
                    format!(
                        "the docker provider needs {MAX_LIFETIME_VARIABLE}, the setting \
                         `maxLifetime`, to be whole seconds from 1 to 2147483647"
                    )
                })?,
        };
        Ok(Self {
            home,
            socket,
            max_lifetime: Duration::from_secs(seconds),
        })
    }
}

/// The image a call's configuration names, by digest; anything else is refused before Docker.
pub fn image_reference(config: &Value) -> Result<String, Unavailable> {
    config["image"]
        .as_str()
        .filter(|image| shape::image_by_digest(image))
        .map(str::to_owned)
        .ok_or_else(|| Unavailable::diagnostic(reasons::IMAGE_FORM))
}

/// The lowercase hex SHA-256 of the provider's home path: stable across restarts, no path.
pub fn provider_label(home: &Path) -> String {
    Sha256::digest(home.as_os_str().as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The hostname as the controller's local Machine carries it: trimmed and lowercase.
pub fn local_hostname() -> Result<String, String> {
    let mut buffer = [0u8; 256];
    // SAFETY: the buffer is valid for its whole length, which is passed with it.
    let status = unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) };
    let end = buffer.iter().position(|byte| *byte == 0);
    let name = (status == 0)
        .then_some(end)
        .flatten()
        .and_then(|end| std::str::from_utf8(&buffer[..end]).ok())
        .map(|name| name.trim().to_lowercase())
        .filter(|name| !name.is_empty());
    name.ok_or_else(|| "the docker provider could not read this computer's hostname".to_owned())
}
