//! IFC-061. Use the kernel's audit token directly. A PID or a path
//! could identify another executable by the time of the guest lookup.
use super::*;
use std::os::fd::AsFd;

#[derive(Clone, Copy)]
pub struct Peer {
    pub(super) program: [u8; 20],
}

impl Peer {
    // Mirrors ClientSocket::accept. The Linux store fixture checks uid and
    // supplies a synthetic program. It cannot attest to a macOS code hash.
    pub(super) const fn program_check() -> &'static str {
        if cfg!(all(target_os = "linux", feature = "store-checks")) {
            "synthetic"
        } else {
            "cdhash"
        }
    }

    #[cfg(not(target_os = "macos"))]
    pub fn read(_socket: &impl AsFd, _owner: u32) -> Result<Self> {
        Err("IFC-061: local client service requires verifiable program identity".into())
    }

    #[cfg(target_os = "macos")]
    pub fn read(socket: &impl AsFd, owner: u32) -> Result<Self> {
        use std::os::fd::AsRawFd;
        let fd = socket.as_fd().as_raw_fd();
        let (mut user, mut group) = (0, 0);
        // SAFETY: fd remains borrowed, and both outputs are writable uid/gid values.
        if unsafe { libc::getpeereid(fd, &mut user, &mut group) } != 0 || user != owner {
            return Err("IFC-061: the peer must run as the installation owner".into());
        }
        let mut audit = [0u8; 32];
        let mut length = audit.len() as libc::socklen_t;
        // SAFETY: audit_token_t is eight 32-bit words. Check the returned
        // length before treating this opaque buffer as a guest attribute.
        if unsafe {
            libc::getsockopt(
                fd,
                libc::SOL_LOCAL,
                libc::LOCAL_PEERTOKEN,
                audit.as_mut_ptr().cast(),
                &mut length,
            )
        } != 0
            || length as usize != audit.len()
        {
            return Err("IFC-061: cannot verify the socket peer's audit token".into());
        }
        Ok(Self {
            program: cdhash(&audit)?,
        })
    }

    pub(super) fn require(&self, program: &[u8; 20]) -> Result<()> {
        if self.program != *program {
            return Err(
                "IFC-061: the program differs from the admitted build. Re-admission is required."
                    .into(),
            );
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
fn cdhash(audit: &[u8; 32]) -> Result<[u8; 20]> {
    use core_foundation::{
        base::{CFType, TCFType},
        data::CFData,
        dictionary::{CFDictionary, CFDictionaryRef},
        string::{CFString, CFStringRef},
    };
    use security_framework::os::macos::code_signing::{Flags, GuestAttributes, SecCode};
    use security_framework_sys::code_signing::{SecCodeCheckValidity, SecStaticCodeRef};
    use std::ptr;

    // SecCode.h accepts a dynamic Code here. Only generic information
    // (including kSecCodeInfoUnique) is needed, never certificates or trust.
    unsafe extern "C" {
        static kSecCodeInfoUnique: CFStringRef;
        fn SecCodeCopySigningInformation(
            code: SecStaticCodeRef,
            flags: u32,
            info: *mut CFDictionaryRef,
        ) -> i32;
    }
    let invalid = "IFC-061: cannot validate the peer's signed program identity";
    let token = CFData::from_buffer(audit);
    let mut attrs = GuestAttributes::new();
    attrs.set_audit_token(token.as_concrete_TypeRef());
    let guest =
        SecCode::copy_guest_with_attribues(None, &attrs, Flags::NONE).map_err(|_| invalid)?;
    let code = guest.as_concrete_TypeRef();
    let mut info = ptr::null();
    // SAFETY: guest owns a live SecCode. Verify the running image before
    // querying signing information. Wrap the Copy result exactly once.
    let (info, unique) = unsafe {
        if SecCodeCheckValidity(code, Flags::NO_NETWORK_ACCESS.bits(), ptr::null_mut()) != 0
            || SecCodeCopySigningInformation(code.cast(), 0, &mut info) != 0
            || info.is_null()
        {
            return Err(invalid.into());
        }
        (
            CFDictionary::<CFString, CFType>::wrap_under_create_rule(info),
            CFString::wrap_under_get_rule(kSecCodeInfoUnique),
        )
    };
    let hash = info
        .find(&unique)
        .and_then(|v| v.downcast::<CFData>())
        .ok_or(invalid)?;
    hash.bytes().try_into().map_err(|_| invalid.into())
}
