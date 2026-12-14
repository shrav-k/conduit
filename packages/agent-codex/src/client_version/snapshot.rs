//! Check the installed executable and the running process against the held file.
//! The executable stays in place. Keeping it open prevents file ID reuse.
use super::FileId;
use std::{fs::File, path::PathBuf};
#[cfg(target_os = "macos")]
use std::{os::unix::fs::MetadataExt, path::Path};

// Read only bounded loader metadata from the same open file we will run.
// Unknown formats and malformed command tables fail closed.
fn word(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

#[cfg(target_os = "macos")]
pub(super) fn supported_loader(file: &File) -> Option<()> {
    use std::os::unix::fs::FileExt;
    // The supported distribution is a thin, native 64-bit Mach-O. A
    // /.vol launch cannot preserve sibling-relative library resolution.
    let mut header = [0; 32];
    file.read_exact_at(&mut header, 0).ok()?;
    let cpu = if cfg!(target_arch = "aarch64") {
        0x0100_000c
    } else {
        0x0100_0007
    };
    if word(&header, 0)? != 0xfeed_facf || word(&header, 4)? != cpu || word(&header, 12)? != 2 {
        return None;
    }
    let size = word(&header, 20)? as usize;
    if size > 1024 * 1024 {
        return None;
    }
    let mut commands = vec![0; size];
    file.read_exact_at(&mut commands, 32).ok()?;
    let mut data = commands.as_slice();
    let mut system_loader = false;
    for _ in 0..word(&header, 16)? {
        // mach-o/loader.h. Mask LC_REQ_DYLD on weak and re-exported loads.
        let kind = word(data, 0)? & 0x7fff_ffff;
        let size = word(data, 4)? as usize;
        if size < 8 || !size.is_multiple_of(8) {
            return None;
        }
        let (command, rest) = data.split_at_checked(size)?;
        data = rest;
        match kind {
            // LC_RPATH, LC_DYLD_ENVIRONMENT and lazy library metadata.
            0x1c | 0x27 | 0x3a => return None,
            // LC_LOAD_DYLINKER and all forms of LC_LOAD_DYLIB.
            0x0e | 0x0c | 0x18 | 0x1f | 0x20 | 0x23 => {
                let name = command.get(word(command, 8)? as usize..)?;
                let path = std::ffi::CStr::from_bytes_until_nul(name).ok()?.to_bytes();
                if kind == 0x0e {
                    if path != b"/usr/lib/dyld" || system_loader {
                        return None;
                    }
                    system_loader = true;
                } else if !(path.starts_with(b"/usr/lib/") || path.starts_with(b"/System/Library/"))
                    || path.split(|b| *b == b'/').any(|part| part == b"..")
                {
                    return None;
                }
            }
            _ => {}
        }
    }
    (data.is_empty() && system_loader).then_some(())
}

#[cfg(target_os = "linux")]
pub(super) fn supported_loader(file: &File) -> Option<()> {
    elf_loader(file, cfg!(target_arch = "aarch64"))
}

#[cfg(any(target_os = "linux", test))]
fn elf_loader(file: &File, arm: bool) -> Option<()> {
    use std::os::unix::fs::FileExt;
    // ELF64 on the two supported Linux architectures. Accept a static
    // executable or the system interpreter without embedded search paths.
    let mut header = [0; 64];
    file.read_exact_at(&mut header, 0).ok()?;
    let machine = if arm { 183 } else { 62 };
    if &header[..7] != b"\x7fELF\x02\x01\x01"
        || !matches!(header[16], 2 | 3)
        || header[17] != 0
        || header[18] != machine
        || header[19] != 0
        || header[54..56] != [56, 0]
    {
        return None;
    }
    let offset = |data: &[u8], start: usize| -> Option<u64> {
        Some(u64::from_le_bytes(
            data.get(start..start + 8)?.try_into().ok()?,
        ))
    };
    let table = offset(&header, 32)?;
    let count = u16::from_le_bytes([header[56], header[57]]);
    if !(1..=1024).contains(&count) {
        return None;
    }
    let mut loads = Vec::new();
    let mut needed = Vec::new();
    let mut table_address = None;
    let mut interpreter = false;
    for index in 0..count {
        let mut segment = [0; 56];
        file.read_exact_at(&mut segment, table.checked_add(56 * u64::from(index))?)
            .ok()?;
        let start = offset(&segment, 8)?;
        let len = offset(&segment, 32)?;
        match word(&segment, 0)? {
            1 => loads.push((start, offset(&segment, 16)?, len)), // PT_LOAD
            2 => {
                // PT_DYNAMIC
                if len > 65536 || !len.is_multiple_of(16) {
                    return None;
                }
                let mut dynamic = vec![0; len as usize];
                file.read_exact_at(&mut dynamic, start).ok()?;
                for entry in dynamic.chunks_exact(16) {
                    match offset(entry, 0)? {
                        0 => break,
                        1 => needed.push(offset(entry, 8)?), // DT_NEEDED
                        5 => table_address = Some(offset(entry, 8)?), // DT_STRTAB
                        15 | 29 => return None,              // DT_RPATH, DT_RUNPATH
                        _ => {}
                    }
                }
            }
            3 => {
                // PT_INTERP
                if len > 256 {
                    return None;
                }
                let mut path = vec![0; len as usize];
                file.read_exact_at(&mut path, start).ok()?;
                if interpreter
                    || !matches!(
                        (arm, path.as_slice()),
                        (
                            false,
                            b"/lib64/ld-linux-x86-64.so.2\0" | b"/lib/ld-musl-x86_64.so.1\0"
                        ) | (
                            true,
                            b"/lib/ld-linux-aarch64.so.1\0" | b"/lib/ld-musl-aarch64.so.1\0"
                        )
                    )
                {
                    return None;
                }
                interpreter = true;
            }
            _ => {}
        }
    }
    // DT_NEEDED may itself name a relative file, even without a runpath.
    // Translate each virtual address through a file-backed load segment.
    if !needed.is_empty() && !interpreter {
        return None;
    }
    for index in needed {
        let address = table_address?.checked_add(index)?;
        let (position, remaining) = loads.iter().find_map(|&(start, base, len)| {
            let delta = address.checked_sub(base)?;
            Some((start.checked_add(delta)?, len.checked_sub(delta)?))
        })?;
        let mut bytes = [0; 256];
        let name = &mut bytes[..remaining.min(256) as usize];
        file.read_exact_at(name, position).ok()?;
        let name = std::ffi::CStr::from_bytes_until_nul(name).ok()?.to_bytes();
        if name.is_empty() || name.contains(&b'/') {
            return None;
        }
    }
    (!loads.is_empty()).then_some(())
}

pub(super) fn matches(pid: i32, id: &FileId) -> bool {
    #[cfg(target_os = "macos")]
    if !matches_image(pid, id) {
        return false;
    }
    executable(pid).is_some_and(|path| path.metadata().is_ok_and(|m| FileId::of(&m) == *id))
}

#[cfg(target_os = "macos")]
pub(super) fn reference(file: &File) -> Option<PathBuf> {
    let m = file.metadata().ok()?;
    Some(format!("/.vol/{}/{}", m.dev(), m.ino()).into())
}

#[cfg(target_os = "linux")]
pub(super) fn reference(file: &File) -> Option<PathBuf> {
    use std::os::fd::AsRawFd;
    Some(format!("/proc/self/fd/{}", file.as_raw_fd()).into())
}

#[cfg(target_os = "macos")]
fn executable(pid: i32) -> Option<PathBuf> {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let mut buffer = [0_u8; 4096];
    let n = unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    (n > 0).then(|| Path::new(OsStr::from_bytes(&buffer[..n as usize])).to_owned())
}

#[cfg(target_os = "macos")]
fn matches_image(pid: i32, id: &FileId) -> bool {
    // Darwin/arm64 proc_regionwithpathinfo (sys/proc_info.h). The first
    // executable mapping must back the same vnode as proc_pidpath, even
    // when the installed name was atomically replaced during discovery.
    #[repr(C)]
    struct Region {
        protection: u32,
        rest: [u32; 23],
        path: libc::vnode_info_path,
    }
    const _: () = assert!(size_of::<Region>() == 1272);
    let mut info = std::mem::MaybeUninit::<Region>::uninit();
    let size = size_of::<Region>() as i32;
    const PROC_PIDREGIONPATHINFO: i32 = 8;
    if unsafe {
        libc::proc_pidinfo(
            pid,
            PROC_PIDREGIONPATHINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    } != size
    {
        return false;
    }
    let info = unsafe { info.assume_init() };
    let stat = info.path.vip_vi.vi_stat;
    info.protection & 4 != 0 && stat.vst_ino == id.ino && u64::from(stat.vst_dev) == id.dev
}

#[cfg(target_os = "macos")]
pub(crate) use signing::provenance;

#[cfg(target_os = "macos")]
mod signing {
    use super::{File, reference};
    use std::ptr::null;
    use std::{
        ffi::{c_char, c_void},
        os::unix::ffi::OsStrExt,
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
        fn CFNumberCreate(allocator: Ref, kind: isize, value: Ref) -> Ref;
        fn CFStringCreateWithCString(allocator: Ref, text: *const c_char, encoding: u32) -> Ref;
        fn CFDictionaryCreate(
            allocator: Ref,
            keys: *const Ref,
            values: *const Ref,
            count: isize,
            key_callbacks: Ref,
            value_callbacks: Ref,
        ) -> Ref;
    }
    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        static kSecGuestAttributePid: Ref;
        fn SecStaticCodeCreateWithPath(path: Ref, flags: u32, out: *mut Ref) -> i32;
        fn SecStaticCodeCheckValidity(code: Ref, flags: u32, requirement: Ref) -> i32;
        fn SecCodeCopyGuestWithAttributes(host: Ref, attrs: Ref, flags: u32, out: *mut Ref) -> i32;
        fn SecRequirementCreateWithString(text: Ref, flags: u32, out: *mut Ref) -> i32;
        fn SecCodeCheckValidity(code: Ref, flags: u32, requirement: Ref) -> i32;
    }
    struct Owned(Ref);
    impl Owned {
        fn new(value: Ref) -> Option<Self> {
            (!value.is_null()).then(|| Self(value))
        }
    }
    impl Drop for Owned {
        fn drop(&mut self) {
            unsafe { CFRelease(self.0) }
        }
    }
    // The installed file and the live guest must satisfy the same requirement.
    // Require Apple's Developer ID chain, OpenAI's team and the CLI's signed identifier.
    const REQUIREMENT: &std::ffi::CStr = c"identifier \"codex\" and anchor apple generic \
        and certificate 1[field.1.2.840.113635.100.6.2.6] exists \
        and certificate leaf[field.1.2.840.113635.100.6.1.13] exists \
        and certificate leaf[subject.OU] = \"2DC432GLL2\"";

    fn requirement_text() -> Option<Owned> {
        unsafe {
            Owned::new(CFStringCreateWithCString(
                null(),
                REQUIREMENT.as_ptr(),
                0x08000100,
            ))
        }
    }

    #[test]
    fn production_requirement_pins_the_codex_product_and_developer_id_chain() {
        let rule = REQUIREMENT.to_str().unwrap();
        assert!(rule.starts_with("identifier \"codex\" and anchor apple generic"));
        assert!(rule.contains("certificate leaf[subject.OU] = \"2DC432GLL2\""));
        assert!(rule.contains("certificate 1[field.1.2.840.113635.100.6.2.6] exists"));
        assert!(rule.contains("certificate leaf[field.1.2.840.113635.100.6.1.13] exists"));

        let text = requirement_text().unwrap();
        let mut req = null();
        assert_eq!(
            unsafe { SecRequirementCreateWithString(text.0, 0, &mut req) },
            0
        );
        let _requirement = Owned::new(req).unwrap();
    }

    pub(crate) fn provenance(pid: Option<i32>, file: &File) -> Option<&'static str> {
        const NO_NETWORK: u32 = 1 << 29;
        const ALL_ARCHITECTURES: u32 = 1;
        let text = requirement_text()?;
        unsafe {
            let mut req = null();
            if SecRequirementCreateWithString(text.0, 0, &mut req) != 0 {
                return None;
            }
            let req = Owned::new(req)?;
            let Some(pid) = pid else {
                // Use the same file ID for static validation, probe and spawn.
                let path = reference(file)?;
                let bytes = path.as_os_str().as_bytes();
                let url = Owned::new(CFURLCreateFromFileSystemRepresentation(
                    null(),
                    bytes.as_ptr(),
                    bytes.len().try_into().ok()?,
                    0,
                ))?;
                let mut code = null();
                if SecStaticCodeCreateWithPath(url.0, 0, &mut code) != 0 {
                    return None;
                }
                let code = Owned::new(code)?;
                return (SecStaticCodeCheckValidity(code.0, NO_NETWORK | ALL_ARCHITECTURES, req.0)
                    == 0)
                    .then_some("verified");
            };
            let number = Owned::new(CFNumberCreate(null(), 3, (&raw const pid).cast()))?;
            let attrs = Owned::new(CFDictionaryCreate(
                null(),
                &kSecGuestAttributePid,
                &number.0,
                1,
                null(),
                null(),
            ))?;
            let mut guest = null();
            if SecCodeCopyGuestWithAttributes(null(), attrs.0, 0, &mut guest) != 0 {
                return None;
            }
            let guest = Owned::new(guest)?;
            (SecCodeCheckValidity(guest.0, NO_NETWORK, req.0) == 0).then_some("verified")
        }
    }
}

#[cfg(target_os = "linux")]
fn executable(pid: i32) -> Option<PathBuf> {
    Some(format!("/proc/{pid}/exe").into())
}

#[cfg(target_os = "linux")]
pub(crate) fn provenance(_pid: Option<i32>, file: &File) -> Option<&'static str> {
    use std::os::fd::AsRawFd;
    // No vendor trust root is available for IMA signatures here. An existing
    // assertion we cannot verify, or a failed lookup, must not pass as absent.
    let rc = unsafe {
        libc::fgetxattr(
            file.as_raw_fd(),
            c"security.ima".as_ptr(),
            std::ptr::null_mut(),
            0,
        )
    };
    (rc < 0
        && matches!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ENODATA | libc::ENOTSUP)
        ))
    .then_some("unverified")
}

#[cfg(test)]
mod tests {
    #[test]
    fn elf_loader_checks_system_interpreter_and_relative_libraries_without_execution() {
        use std::os::unix::fs::FileExt;
        let file = tempfile::tempfile().unwrap();
        // Synthetic header and program table only. No executable instructions.
        let mut bytes = [0u8; 512];
        bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        bytes[16] = 3;
        bytes[18] = 62;
        bytes[32] = 64;
        bytes[54] = 56;
        bytes[56] = 1;
        bytes[64] = 1; // PT_LOAD
        bytes[96..104].copy_from_slice(&512u64.to_le_bytes());
        let passes = |data: &[u8], arm| {
            file.write_all_at(data, 0).unwrap();
            super::elf_loader(&file, arm).is_some()
        };
        assert!(passes(&bytes, false));
        assert!(!passes(&bytes, true));
        bytes[18] = 183;
        assert!(passes(&bytes, true));
        bytes[56] = 3;
        let loader = b"/lib/ld-linux-aarch64.so.1\0";
        bytes[120] = 3; // PT_INTERP
        bytes[128] = 240;
        bytes[152] = loader.len() as u8;
        bytes[240..240 + loader.len()].copy_from_slice(loader);
        bytes[176] = 2; // PT_DYNAMIC
        bytes[184..192].copy_from_slice(&288u64.to_le_bytes());
        bytes[208] = 48;
        bytes[288] = 5; // DT_STRTAB
        bytes[296..304].copy_from_slice(&352u64.to_le_bytes());
        bytes[304] = 1; // DT_NEEDED
        bytes[352..361].copy_from_slice(b"libc.so.6");
        assert!(passes(&bytes, true));
        bytes[352] = b'/';
        assert!(!passes(&bytes, true));
        bytes[304] = 29; // DT_RUNPATH
        assert!(!passes(&bytes, true));
        bytes[304] = 0;
        bytes[240] = b'.';
        assert!(!passes(&bytes, true));
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn an_adhoc_signature_is_not_the_vendor() {
        let pid = std::process::id() as i32;
        let file = std::fs::File::open(super::executable(pid).unwrap()).unwrap();
        assert!(super::matches_image(
            pid,
            &super::FileId::of(&file.metadata().unwrap())
        ));
        assert_eq!(super::provenance(None, &file), None);
        assert_eq!(super::provenance(Some(pid), &file), None);
    }
}
