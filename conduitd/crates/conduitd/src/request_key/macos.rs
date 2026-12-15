//! File-based login Keychain only (D-73). The legacy SecAccess API grants
//! prompt-free use to the creating program. Other programs need OS consent.
//! This module is compiled out of unit tests.
use super::*;
use Unavailable::Protection;
use core_foundation::{
    array::{CFArray, CFArrayRef},
    base::{CFType, CFTypeRef, TCFType},
    boolean::CFBoolean,
    data::{CFData, CFDataRef},
    dictionary::CFDictionary,
    number::CFNumber,
    string::{CFString, CFStringRef},
};
use security_framework::{
    key::{Algorithm, SecKey},
    os::macos::keychain::SecKeychain,
};
use security_framework_sys::{
    base::{SecKeychainRef, errSecItemNotFound},
    item::*,
    key::{SecKeyCopyAttributes, SecKeyCreateRandomKey},
    keychain_item::SecItemCopyMatching,
};
use std::{
    ffi::{CStr, OsStr, c_char},
    mem::MaybeUninit,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::Path,
    ptr,
};

// SDK SecAccess.h, SecACL.h, SecTrustedApplication.h and SecKeychainItem.h.
// Legacy opaque objects are CF types. All successful Copy/Create outputs
// transfer one retain to the caller, including the description from each ACL.
#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    static kSecAttrAccess: CFStringRef;
    static kSecAttrApplicationTag: CFStringRef;
    static kSecAttrIsExtractable: CFStringRef;
    static kSecACLAuthorizationAny: CFStringRef;
    static kSecACLAuthorizationSign: CFStringRef;
    fn SecKeychainGetStatus(chain: SecKeychainRef, status: *mut u32) -> i32;
    fn SecTrustedApplicationCreateFromPath(path: *const c_char, app: *mut CFTypeRef) -> i32;
    fn SecTrustedApplicationCopyData(app: CFTypeRef, data: *mut CFDataRef) -> i32;
    fn SecAccessCreate(label: CFStringRef, trusted: CFArrayRef, access: *mut CFTypeRef) -> i32;
    fn SecKeychainItemCopyAccess(key: CFTypeRef, access: *mut CFTypeRef) -> i32;
    fn SecAccessCopyACLList(access: CFTypeRef, acls: *mut CFArrayRef) -> i32;
    fn SecACLCopyAuthorizations(acl: CFTypeRef) -> CFArrayRef;
    fn SecACLCopyContents(
        acl: CFTypeRef,
        apps: *mut CFArrayRef,
        label: *mut CFStringRef,
        selector: *mut u16,
    ) -> i32;
}

fn login(creating: bool) -> Result<SecKeychain> {
    // Resolve the effective user's home via the OS. Neither an environment
    // variable nor the configurable default keychain selects this store.
    let mut buf = vec![0u8; 16384];
    let mut entry = MaybeUninit::<libc::passwd>::uninit();
    let mut found = ptr::null_mut();
    let uid = rustix::process::geteuid().as_raw();
    // SAFETY: entry and found are writable. The pw_dir C string is used only
    // after a successful lookup and copied while its backing buffer is live.
    let path = unsafe {
        if libc::getpwuid_r(
            uid,
            entry.as_mut_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
            &mut found,
        ) != 0
            || found.is_null()
            || (*found).pw_dir.is_null()
        {
            return Err(Protection);
        }
        let home = Path::new(OsStr::from_bytes(
            CStr::from_ptr((*found).pw_dir).to_bytes(),
        ));
        if !home.is_absolute() {
            return Err(Protection);
        }
        home.join("Library/Keychains/login.keychain-db")
    };
    let metadata = path.symlink_metadata().map_err(|_| Protection)?;
    if !metadata.is_file() || metadata.uid() != uid || metadata.mode() & 0o022 != 0 {
        return Err(Protection);
    }
    let chain = SecKeychain::open(path).map_err(|_| Protection)?;
    // SecKeychainOpen can succeed for a missing file. Require unlocked, read
    // and, for initial generation, write. Never unlock or create a keychain.
    let mut state = 0;
    let required = if creating { 1 | 2 | 4 } else { 1 | 2 };
    // SAFETY: chain owns its retained reference, state is writable for this call.
    if unsafe { SecKeychainGetStatus(chain.as_concrete_TypeRef(), &mut state) } != 0
        || state & required != required
    {
        return Err(Protection);
    }
    Ok(chain)
}

const LABEL: &str = "Conduit HTTP request key";

// SAFETY: callers pass only live trusted application objects from Security.
// Apple documents SecTrustedApplicationCopyData as opaque, possibly a hash.
// The published SecTrustedApplication.cpp returns the path plus NUL. Only
// that implementation supports recognizing a replacement at the same path.
// Always Allow appends a trusted app, preserving the original entry.
unsafe fn entry_digest(app: CFTypeRef) -> Result<[u8; 32]> {
    let mut data = ptr::null();
    // SAFETY: app is borrowed for the call. CopyData returns owned CFData.
    if unsafe { SecTrustedApplicationCopyData(app, &mut data) } != 0 || data.is_null() {
        return Err(Protection);
    }
    // SAFETY: the checked Copy result transfers its retain to this wrapper.
    let data = unsafe { CFData::wrap_under_create_rule(data) };
    if data.is_empty() {
        return Err(Protection);
    }
    Ok(Sha256::digest(data.bytes()).into())
}

fn access() -> Result<(CFType, [u8; 32])> {
    // SAFETY: NULL designates the current application, never a caller-supplied
    // path. The singleton array retains the trusted object through SecAccessCreate.
    // Both successful create results are checked and adopted exactly once.
    unsafe {
        let mut app = ptr::null();
        if SecTrustedApplicationCreateFromPath(ptr::null(), &mut app) != 0 || app.is_null() {
            return Err(Protection);
        }
        let app = CFType::wrap_under_create_rule(app);
        let digest = entry_digest(app.as_CFTypeRef())?;
        let list = CFArray::from_CFTypes(&[app]);
        let label = CFString::new(LABEL);
        let mut access = ptr::null();
        if SecAccessCreate(
            label.as_concrete_TypeRef(),
            list.as_concrete_TypeRef(),
            &mut access,
        ) != 0
            || access.is_null()
        {
            return Err(Protection);
        }
        Ok((CFType::wrap_under_create_rule(access), digest))
    }
}

fn inspect_access(key: &SecKey) -> Result<Inspection> {
    // SAFETY: a permanent file-based SecKey is also a SecKeychainItem on
    // macOS. Each owned result is adopted once. Borrowed ACL, authorization
    // and application entries stay inside their retaining array's lifetime.
    unsafe {
        let mut access = ptr::null();
        if SecKeychainItemCopyAccess(key.as_CFTypeRef(), &mut access) != 0 || access.is_null() {
            return Err(Protection);
        }
        let access = CFType::wrap_under_create_rule(access);
        let mut list = ptr::null();
        if SecAccessCopyACLList(access.as_CFTypeRef(), &mut list) != 0 || list.is_null() {
            return Err(Protection);
        }
        let list = CFArray::<CFTypeRef>::wrap_under_create_rule(list);
        let mut signing_lists = Vec::new();
        for acl in &list {
            let tags = SecACLCopyAuthorizations(*acl);
            if tags.is_null() {
                return Err(Protection);
            }
            let tags = CFArray::<CFString>::wrap_under_create_rule(tags);
            if !tags.iter().any(|tag| {
                *tag == CFString::wrap_under_get_rule(kSecACLAuthorizationSign)
                    || *tag == CFString::wrap_under_get_rule(kSecACLAuthorizationAny)
            }) {
                continue;
            }
            let mut apps = ptr::null();
            let mut label = ptr::null();
            let mut selector = 0;
            if SecACLCopyContents(*acl, &mut apps, &mut label, &mut selector) != 0 {
                return Err(Protection);
            }
            if !label.is_null() {
                drop(CFString::wrap_under_create_rule(label))
            }
            if apps.is_null() {
                signing_lists.push(None);
                continue;
            }
            let apps = CFArray::<CFTypeRef>::wrap_under_create_rule(apps);
            let entries = apps
                .iter()
                .map(|app| entry_digest(*app))
                .collect::<Result<Vec<_>>>()?;
            signing_lists.push(Some(entries));
        }
        Ok(Inspection {
            public: public(key)?,
            signing_lists,
        })
    }
}

fn lookup(chain: &SecKeychain, tag: &[u8]) -> Result<SecKey> {
    let search = CFArray::from_CFTypes(std::slice::from_ref(chain));
    // SAFETY: SDK keys and values are immortal CFStrings. The dictionary
    // retains the strings, array and tag until SecItemCopyMatching returns.
    // LimitAll with ReturnRef returns an owned array of borrowed key refs.
    unsafe {
        let s = |k| CFString::wrap_under_get_rule(k);
        let query = CFDictionary::from_CFType_pairs(&[
            (s(kSecClass), s(kSecClassKey).as_CFType()),
            (s(kSecAttrKeyClass), s(kSecAttrKeyClassPrivate).as_CFType()),
            (
                s(kSecAttrKeyType),
                s(kSecAttrKeyTypeECSECPrimeRandom).as_CFType(),
            ),
            (
                s(kSecAttrApplicationTag),
                CFData::from_buffer(tag).as_CFType(),
            ),
            (s(kSecMatchSearchList), search.as_CFType()),
            (
                s(kSecUseDataProtectionKeychain),
                CFBoolean::false_value().as_CFType(),
            ),
            (s(kSecMatchLimit), s(kSecMatchLimitAll).as_CFType()),
            (s(kSecReturnRef), CFBoolean::true_value().as_CFType()),
        ]);
        let mut result = ptr::null();
        let status = SecItemCopyMatching(query.as_concrete_TypeRef(), &mut result);
        if status == errSecItemNotFound {
            return Err(Unavailable::Missing);
        }
        if status != 0 || result.is_null() {
            return Err(Protection);
        }
        let keys = CFType::wrap_under_create_rule(result)
            .downcast_into::<CFArray>()
            .ok_or(Protection)?;
        if keys.len() != 1 {
            return Err(Protection);
        }
        let item = CFType::wrap_under_get_rule(*keys.get(0).ok_or(Protection)?);
        if !item.instance_of::<SecKey>() {
            return Err(Protection);
        }
        Ok(SecKey::wrap_under_get_rule(
            item.as_CFTypeRef().cast_mut().cast(),
        ))
    }
}

fn public(key: &SecKey) -> Result<Vec<u8>> {
    // Only the public half ever leaves Security.framework.
    key.public_key()
        .and_then(|p| p.external_representation())
        .map(|p| p.to_vec())
        .ok_or(Protection)
}

impl Store for Platform {
    type Key = SecKey;

    fn generate(&self, tag: &[u8]) -> Result<Material> {
        let chain = login(true)?;
        match lookup(&chain, tag) {
            Err(Unavailable::Missing) => {}
            Ok(_) => return Err(Unavailable::Exists),
            Err(e) => return Err(e),
        }
        let (acl, creation_entry) = access()?;
        // SAFETY: all SDK strings are immutable. Nested dictionaries retain
        // their CF values, including the chain and singleton access list.
        // A successful Create returns one owned private key. There is no
        // error out pointer and no token or Data Protection fallback.
        let key = unsafe {
            let s = |k| CFString::wrap_under_get_rule(k);
            let no = CFBoolean::false_value().as_CFType();
            let yes = CFBoolean::true_value().as_CFType();
            let private = CFDictionary::from_CFType_pairs(&[
                (s(kSecAttrIsPermanent), yes.clone()),
                (
                    s(kSecAttrApplicationTag),
                    CFData::from_buffer(tag).as_CFType(),
                ),
                (s(kSecAttrLabel), CFString::new(LABEL).as_CFType()),
                (s(kSecAttrAccess), acl),
                (s(kSecAttrIsExtractable), no.clone()),
                (s(kSecAttrCanSign), yes),
                (s(kSecAttrCanDecrypt), no.clone()),
                (s(kSecAttrCanUnwrap), no.clone()),
                (s(kSecAttrCanDerive), no.clone()),
            ]);
            let parameters = CFDictionary::from_CFType_pairs(&[
                (
                    s(kSecAttrKeyType),
                    s(kSecAttrKeyTypeECSECPrimeRandom).as_CFType(),
                ),
                (s(kSecAttrKeySizeInBits), CFNumber::from(256i32).as_CFType()),
                (s(kSecUseDataProtectionKeychain), no),
                (s(kSecUseKeychain), chain.as_CFType()),
                (s(kSecPrivateKeyAttrs), private.as_CFType()),
            ]);
            let key = SecKeyCreateRandomKey(parameters.as_concrete_TypeRef(), ptr::null_mut());
            if key.is_null() {
                return Err(Unavailable::Uncertain);
            }
            SecKey::wrap_under_create_rule(key)
        };
        Ok(Material {
            public: public(&key).map_err(|_| Unavailable::Uncertain)?,
            creation_entry,
        })
    }

    fn open(&self, tag: &[u8]) -> Result<SecKey> {
        lookup(&login(false)?, tag)
    }

    fn inspect(&self, key: &SecKey) -> Result<Inspection> {
        // SAFETY: the key stays live. CopyAttributes returns an owned CF
        // dictionary. Compare typed CFBooleans, never try a private export.
        unsafe {
            let attrs = SecKeyCopyAttributes(key.as_concrete_TypeRef());
            if attrs.is_null() {
                return Err(Protection);
            }
            let attrs = CFDictionary::<CFString, CFType>::wrap_under_create_rule(attrs);
            let flag = |k| {
                attrs
                    .find(CFString::wrap_under_get_rule(k))
                    .and_then(|v| v.downcast::<CFBoolean>())
                    .map(bool::from)
            };
            require_software_key(
                flag(kSecAttrIsExtractable),
                flag(kSecAttrCanSign),
                attrs.contains_key(&CFString::wrap_under_get_rule(kSecAttrTokenID)),
            )?;
        }
        inspect_access(key)
    }

    fn sign(&self, key: &SecKey, message: &[u8]) -> Result<Vec<u8>> {
        key.create_signature(Algorithm::ECDSASignatureMessageX962SHA256, message)
            .map_err(|e| signing_failure(e.code() as i64))
    }
}
