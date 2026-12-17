//! Synthetic signing authority for integration tests only. The package ships
//! agent-codex, which has no flag or environment setting to select this code.
#[cfg(not(test))]
#[path = "../main.rs"]
mod wrapper;

// The Mac linker gives each fixture an ad hoc signing identifier. Model
// trust in the test signer separately from the CLI's product identity.
// A different executable from that signer cannot qualify via help text.
#[cfg(target_os = "macos")]
pub fn fixture(_: Option<i32>, file: &std::fs::File) -> Option<&'static str> {
    use std::{
        ffi::{CStr, c_char, c_void},
        os::unix::fs::MetadataExt,
        ptr::null,
    };
    type Ref = *const c_void;
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(value: Ref);
        fn CFURLCreateFromFileSystemRepresentation(
            allocator: Ref,
            bytes: *const u8,
            count: isize,
            directory: u8,
        ) -> Ref;
        fn CFDictionaryGetValue(dict: Ref, key: Ref) -> Ref;
        fn CFStringGetCString(s: Ref, buffer: *mut c_char, size: isize, encoding: u32) -> u8;
    }
    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        static kSecCodeInfoIdentifier: Ref;
        fn SecStaticCodeCreateWithPath(url: Ref, flags: u32, output: *mut Ref) -> i32;
        fn SecCodeCopySigningInformation(code: Ref, flags: u32, output: *mut Ref) -> i32;
    }
    let meta = file.metadata().ok()?;
    let path = format!("/.vol/{}/{}", meta.dev(), meta.ino());
    let mut buffer = [0; 256];
    // Only the signing identifier is read. Never spawn a metadata utility
    // inside the worker, including before the zero-fork assertions.
    unsafe {
        let url =
            CFURLCreateFromFileSystemRepresentation(null(), path.as_ptr(), path.len() as isize, 0);
        if url.is_null() {
            return None;
        }
        let mut code = null();
        let status = SecStaticCodeCreateWithPath(url, 0, &mut code);
        CFRelease(url);
        if status != 0 {
            return None;
        }
        let mut info = null();
        let status = SecCodeCopySigningInformation(code, 0, &mut info);
        CFRelease(code);
        if status != 0 {
            return None;
        }
        let key = CFDictionaryGetValue(info, kSecCodeInfoIdentifier);
        let valid = !key.is_null()
            && CFStringGetCString(key, buffer.as_mut_ptr(), buffer.len() as isize, 0x08000100) != 0;
        CFRelease(info);
        if !valid {
            return None;
        }
        let id = CStr::from_ptr(buffer.as_ptr()).to_str().ok()?;
        (id == "codex"
            || id.strip_prefix("scripted_client-").is_some_and(|suffix| {
                suffix.len() == 16 && suffix.bytes().all(|c| c.is_ascii_hexdigit())
            }))
        .then_some("scripted")
    }
}

#[cfg(target_os = "linux")]
pub fn fixture(_: Option<i32>, file: &std::fs::File) -> Option<&'static str> {
    use std::os::unix::fs::FileExt;
    let mut bytes = vec![0; usize::try_from(file.metadata().ok()?.len()).ok()?];
    file.read_exact_at(&mut bytes, 0).ok()?;
    // Both the native fixture and the test update carry this thread ID.
    String::from_utf8_lossy(&bytes)
        .contains("fixture-exact-thread")
        .then_some("scripted")
}

pub const GUARD_NOW: i64 = 1_800_000_000;

#[cfg(not(test))]
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    wrapper::run(|config| {
        config.client_provenance = fixture;
        if std::path::Path::new("guard-read.json").is_file() {
            config.scripted_reader = Some(agent_adapter::guard::ScriptedReader {
                now: GUARD_NOW,
                version: "0.177.3",
                read: || Ok(serde_json::from_slice(&std::fs::read("guard-read.json")?)?),
            });
        }
    })
    .await
}
