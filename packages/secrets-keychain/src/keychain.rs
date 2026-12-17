use std::{
    fs::{self, Metadata},
    io::ErrorKind,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

// Only the settings command's output and the Security framework calls differ under test.
// Everything below, from parsing the default path to mapping a failed lookup, runs as built.
#[cfg(test)]
use crate::doubles as os;
#[cfg(not(test))]
use native as os;

pub(super) const UNLOCK_STATE: u32 = 1;
pub(super) const ITEM_NOT_FOUND: i32 = -25300;

const DEDICATED: &str = "keychain store could not be read: only a dedicated keychain is allowed";
const DEFAULT_CHECK: &str =
    "keychain store could not be read: the default keychain path could not be verified";
const INTERACTION: &str =
    "keychain store could not be read: user interaction could not be disabled";
const OPEN: &str = "keychain store could not be read: keychain file could not be opened";

static INTERACTION_STATE: Mutex<()> = Mutex::new(());

type FileIdentity = (u64, u64);

fn file_identity(metadata: &Metadata) -> FileIdentity {
    (metadata.dev(), metadata.ino())
}

fn is_protected(
    candidate: &Path,
    default: &Path,
    identities: Option<(FileIdentity, FileIdentity)>,
) -> bool {
    candidate == default || identities.is_some_and(|(candidate, default)| candidate == default)
}

fn is_login_name(path: &Path) -> bool {
    path.file_name().is_some_and(|name| {
        let bytes = name.as_encoded_bytes();
        bytes.eq_ignore_ascii_case(b"login.keychain")
            || bytes.eq_ignore_ascii_case(b"login.keychain-db")
    })
}

async fn dedicated_path(path: &Path) -> Result<(PathBuf, FileIdentity), &'static str> {
    if is_login_name(path) {
        return Err(DEDICATED);
    }
    let default = default_path().await?;
    if is_protected(path, &default, None) {
        return Err(DEDICATED);
    }
    let path = match path.canonicalize() {
        Ok(path) => path,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Err("keychain store could not be read: keychain file is missing");
        }
        Err(_) => {
            return Err("keychain store could not be read: keychain file could not be inspected");
        }
    };
    // Resolve the parent first so the path check also works with a missing database.
    let default_in_canonical_parent = default
        .parent()
        .ok_or(DEFAULT_CHECK)?
        .canonicalize()
        .map_err(|_| DEFAULT_CHECK)?
        .join(default.file_name().ok_or(DEFAULT_CHECK)?);
    if is_login_name(&path) || is_protected(&path, &default_in_canonical_parent, None) {
        return Err(DEDICATED);
    }
    let metadata = path
        .metadata()
        .map_err(|_| "keychain store could not be read: keychain file could not be inspected")?;
    if !metadata.is_file() {
        return Err("keychain store could not be read: path is not a regular file");
    }
    // A hard link would hide the file's other name from canonicalize.
    if metadata.nlink() != 1 {
        return Err(DEDICATED);
    }
    let identity = file_identity(&metadata);
    // Metadata follows a symlink at the reported name without opening the keychain.
    let identities = match fs::metadata(&default) {
        Ok(metadata) => Some((identity, file_identity(&metadata))),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(_) => return Err(DEFAULT_CHECK),
    };
    if is_protected(&path, &default, identities) {
        return Err(DEDICATED);
    }
    Ok((path, identity))
}

pub(super) async fn read(
    path: &Path,
    service: &str,
    account: &str,
) -> Result<String, &'static str> {
    let (path, identity) = dedicated_path(path).await?;
    let password = read_item(&path, service, account)?;
    if !fs::metadata(&path).is_ok_and(|metadata| file_identity(&metadata) == identity) {
        return Err(DEDICATED);
    }
    let bytes: &[u8] = password.as_ref();
    if bytes.len() > crate::MAX_VALUE_BYTES {
        return Err("keychain store could not be read: value exceeds 65536 bytes");
    }
    std::str::from_utf8(bytes)
        .map(str::to_owned)
        .map_err(|_| "keychain store could not be read: value is not valid UTF-8")
}

pub(super) fn read_error(code: i32, status: Option<u32>) -> &'static str {
    if status.is_some_and(|bits| bits & UNLOCK_STATE == 0) {
        "keychain store could not be read: keychain is locked"
    } else if code == ITEM_NOT_FOUND {
        "keychain store could not be read: generic password item is missing"
    } else {
        "keychain store could not be read: access to the item was refused"
    }
}

/// The user's default keychain, which no locator may name. An unsuccessful or unfinished
/// settings command, or a path it prints ambiguously, proves nothing and refuses the read.
pub(super) async fn default_path() -> Result<PathBuf, &'static str> {
    let output = tokio::time::timeout(Duration::from_secs(30), os::default_keychain_output())
        .await
        .map_err(|_| DEFAULT_CHECK)?
        .map_err(|_| DEFAULT_CHECK)?;
    if !output.status.success() {
        return Err(DEFAULT_CHECK);
    }
    // Refuse an ambiguous or malformed path instead of guessing at CLI escaping.
    let text = std::str::from_utf8(&output.stdout).map_err(|_| DEFAULT_CHECK)?;
    let path = text
        .trim()
        .strip_prefix('"')
        .and_then(|text| text.strip_suffix('"'))
        .filter(|text| !text.contains(['"', '\\', '\n', '\r', '\0']))
        .map(Path::new)
        .filter(|path| path.is_absolute())
        .ok_or(DEFAULT_CHECK)?;
    Ok(path.to_owned())
}

/// One generic password from the store at `path`, which no prompt may answer. Each step
/// runs only once the one before it succeeded.
pub(super) fn read_item(
    path: &Path,
    service: &str,
    account: &str,
) -> Result<impl AsRef<[u8]> + use<>, &'static str> {
    // Dropping the framework guard enables interaction for the whole process.
    let _exclusive = INTERACTION_STATE.lock().map_err(|_| INTERACTION)?;
    let _interaction = os::disable_user_interaction().map_err(|_| INTERACTION)?;
    if !matches!(os::user_interaction_allowed(), Ok(false)) {
        return Err(INTERACTION);
    }
    let keychain = os::open(path).map_err(|_| OPEN)?;
    os::find_generic_password(&keychain, service, account).map_err(|code| {
        // The store's lock answers first, but only a status call that succeeded reports it.
        let mut status = 0;
        let result = os::keychain_status(&keychain, &mut status);
        read_error(code, (result == 0).then_some(status))
    })
}

// The framework calls exactly as the store makes them. Unit tests never compile this.
#[cfg(not(test))]
mod native {
    use core_foundation::base::TCFType;
    use security_framework::{
        base::Result,
        os::macos::{
            keychain::{KeychainUserInteractionLock, SecKeychain},
            passwords::SecKeychainItemPassword,
        },
    };
    use std::{
        ffi::c_void,
        io,
        path::Path,
        process::{Output, Stdio},
    };

    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        fn SecKeychainGetStatus(keychain: *mut c_void, status: *mut u32) -> i32;
    }

    pub(super) async fn default_keychain_output() -> io::Result<Output> {
        tokio::process::Command::new("/usr/bin/security")
            .args(["default-keychain", "-d", "user"])
            .env_clear()
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output()
            .await
    }

    pub(super) fn disable_user_interaction() -> Result<KeychainUserInteractionLock> {
        SecKeychain::disable_user_interaction()
    }

    pub(super) fn user_interaction_allowed() -> Result<bool> {
        SecKeychain::user_interaction_allowed()
    }

    pub(super) fn open(path: &Path) -> Result<SecKeychain> {
        SecKeychain::open(path)
    }

    pub(super) fn find_generic_password(
        keychain: &SecKeychain,
        service: &str,
        account: &str,
    ) -> std::result::Result<SecKeychainItemPassword, i32> {
        keychain
            .find_generic_password(service, account)
            .map(|(password, _)| password)
            .map_err(|error| error.code())
    }

    pub(super) fn keychain_status(keychain: &SecKeychain, status: &mut u32) -> i32 {
        unsafe { SecKeychainGetStatus(keychain.as_concrete_TypeRef().cast(), status) }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn a_known_lock_answers_before_the_item_code() {
        let locked = "keychain store could not be read: keychain is locked";
        let missing = "keychain store could not be read: generic password item is missing";
        let refused = "keychain store could not be read: access to the item was refused";
        // Not found, interaction not allowed, authentication failed and cancelled.
        for code in [ITEM_NOT_FOUND, -25308, -25293, -128] {
            let item = if code == ITEM_NOT_FOUND {
                missing
            } else {
                refused
            };
            // An unreadable status cannot report a lock.
            assert_eq!(read_error(code, None), item);
            for bits in 0..8 {
                let expected = if bits & UNLOCK_STATE == 0 {
                    locked
                } else {
                    item
                };
                assert_eq!(read_error(code, Some(bits)), expected);
            }
        }
    }

    #[test]
    fn protects_the_default_path_and_its_file_identity() {
        let directory = tempfile::tempdir().unwrap();
        let default = directory.path().join("default.keychain-db");
        fs::write(&default, []).unwrap();
        assert!(is_protected(&default, &default, None));

        let symlink_path = directory.path().join("reported.keychain-db");
        symlink(&default, &symlink_path).unwrap();
        let hard_link = directory.path().join("hard-link.keychain-db");
        fs::hard_link(&default, &hard_link).unwrap();
        let case_variant = directory.path().join("DEFAULT.KEYCHAIN-DB");
        if !case_variant.exists() {
            // On case-sensitive volumes, give the spelling the same identity explicitly.
            symlink(&default, &case_variant).unwrap();
        }

        let identity = |path: &Path| file_identity(&fs::metadata(path).unwrap());
        for alias in [&symlink_path, &hard_link, &case_variant] {
            assert_ne!(alias, &default);
            let identities = Some((identity(alias), identity(&default)));
            assert!(is_protected(alias, &default, identities));
            assert!(is_protected(&default, alias, identities));
        }

        let other = directory.path().join("dedicated.keychain-db");
        fs::write(&other, []).unwrap();
        assert!(!is_protected(
            &other,
            &default,
            Some((identity(&other), identity(&default)))
        ));
        assert!(!is_protected(&other, &default, None));
        let (device, inode) = identity(&default);
        assert!(!is_protected(
            &other,
            &default,
            Some(((device.wrapping_add(1), inode), (device, inode)))
        ));
    }
}
