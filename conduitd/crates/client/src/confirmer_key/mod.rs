//! Mac confirmer key client. Only the controller may decide authority.
//! The caller is the trusted client adapter, never an Agent or page.
mod challenge;
// The disposable attended check is the only caller outside signer tests.
#[cfg(any(test, feature = "attended"))]
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(crate) mod console;
mod custody;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod macos;
mod signer;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub use macos::ARCHIVE as SIGNER_ARCHIVE_SHA256;
#[cfg(test)]
pub(crate) mod tests;

pub(crate) use challenge::Pending;
pub use challenge::{Challenge, Decision, Display, Enrollment, RequiredKeyClass};
use challenge::{Message, id};
pub(crate) use custody::Store;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use zeroize::{Zeroize, Zeroizing};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Platform,
    NoEnclave,
    NoSession,
    MissingSigner(PathBuf),
    SignerPin(PathBuf),
    Pin,
    Image,
    Contract,
    #[cfg(test)]
    Compatibility(&'static str),
    Missing,
    Invalidated,
    KeyMismatch,
    Unsafe,
    UnsafeFile {
        path: PathBuf,
        reason: String,
    },
    UnsafeDirectory {
        path: PathBuf,
        reason: String,
    },
    Uncertain,
    Exists,
    Challenge,
    Binding,
    Denied,
    Changed,
    Cancelled,
    Expired,
    Timeout,
    Child,
    Reply,
    Busy,
    Unavailable,
    Console,
    SharedRequestKey,
}

impl std::error::Error for Error {}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use Error::*;
        let detail = match self {
            Platform => {
                "Mac signer unavailable. Use the pinned release on Apple silicon with macOS 26 or later."
            }
            NoEnclave => "No Secure Enclave. Use a supported Mac.",
            NoSession => "No interactive session. Return to the Mac console.",
            MissingSigner(path) => {
                return write!(
                    f,
                    "IFC-071 confirmer-signer.v1. Missing signer path {path:?}. Install signer-mac 0.2.0 in the verified installation. No proof released."
                );
            }
            SignerPin(path) => {
                return write!(
                    f,
                    "IFC-071 confirmer-signer.v1. Executable digest for {path:?} differs from the release pin. Restore signer-mac 0.2.0. No proof released."
                );
            }
            #[cfg(test)]
            Compatibility(reason) => reason,
            Pin => "Executable digest differs from the release pin. Restore signer-mac 0.2.0.",
            Image => "Running image failed the pinned cdhash check. Restore signer-mac 0.2.0.",
            Contract => "Contract mismatch. Install signer-mac 0.2.0 with confirmer-signer.v1.",
            Missing => "No such local key. Check the original installation.",
            Invalidated => "Key invalidated. Reconcile enrollment before replacing it.",
            KeyMismatch => "Restored public key differs. Check the enrolled device.",
            UnsafeFile { path, reason } => {
                return write!(
                    f,
                    "IFC-071 confirmer-signer.v1. Unsafe installation file {path:?}. {reason} No proof released."
                );
            }
            UnsafeDirectory { path, reason } => {
                return write!(
                    f,
                    "IFC-071 confirmer-signer.v1. Unsafe installation directory {path:?}. {reason} No proof released."
                );
            }
            Unsafe => "Unsafe installation or metadata. Check ownership, modes and links.",
            Uncertain => {
                "Storage or creation outcome unknown. The slot may exist. Preserve it and reconcile before continuing."
            }
            Exists => "Slot or binding exists. Reconcile the original enrollment.",
            Challenge => "Invalid or oversized challenge. Obtain a fresh controller challenge.",
            Binding => "Pending request, display or key changed. Review a fresh challenge.",
            Denied => "Local authentication denied. Check the selected method.",
            Changed => {
                "Client, key or challenge changed during review. Check current status and start a fresh review."
            }
            Cancelled => "Cancelled locally. Start a new review if needed.",
            Expired => "Challenge expired. Request a fresh challenge.",
            Timeout => "Signer timed out. Check local state before starting a new review.",
            Child => "Signer exited or transport failed. Check the installed release.",
            Reply => "Invalid reply or signature. Check the signer and enrolled key.",
            Busy => "Another review is in progress. Finish it first.",
            Unavailable => {
                "Device protection unavailable. Check the local authentication settings."
            }
            Console => {
                "IFC-069, CNF-002 and CNF-008 require matching console terms, transaction and provisional key. Review a fresh console challenge."
            }
            SharedRequestKey => {
                "IFC-062 requires the client request key and the confirmer key to differ. Compare a separate request key before retrying admission."
            }
        };
        write!(
            f,
            "IFC-071 confirmer-signer.v1. {detail} No proof released."
        )
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    pub controller: String,
    pub interface: String,
    pub client: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    identity: Identity,
    pending: String,
    slot: String,
    public_key: String,
    kind: String,
}
#[derive(PartialEq, Eq)]
pub struct Candidate(Stored);
impl Candidate {
    pub fn public_key(&self) -> &str {
        &self.0.public_key
    }
    pub fn kind(&self) -> &str {
        &self.0.kind
    }
}

/// A committed result from the protected enrollment exchange, never a possession reply.
pub struct Receipt<'a> {
    pub identity: &'a Identity,
    pub pending: &'a str,
    pub public_key: &'a str,
    pub kind: &'a str,
    pub key_id: &'a str,
    pub class: &'a str,
}

/// Protected transport material. No Debug, Display or general record serialization.
pub struct Proof {
    fields: serde_json::Value,
    public_key: String,
    canonical: Vec<u8>,
}
impl Proof {
    /// Borrow for the current exchange. Dropping the proof clears the signature and message.
    pub fn evidence(&self) -> (&serde_json::Value, &str, &[u8]) {
        (&self.fields, &self.public_key, &self.canonical)
    }

    /// Transfer custody. The recipient must clear both the fields and the canonical bytes.
    pub fn into_evidence(mut self) -> (serde_json::Value, String, Vec<u8>) {
        (
            self.fields.take(),
            std::mem::take(&mut self.public_key),
            std::mem::take(&mut self.canonical),
        )
    }
}
impl Drop for Proof {
    fn drop(&mut self) {
        crate::exchange::wipe(&mut self.fields);
        self.canonical.zeroize();
    }
}

pub struct Client {
    root: PathBuf,
    identity: Identity,
    #[cfg(test)]
    fake: Option<tests::Fake>,
}

struct Guard<'a> {
    deadline: Option<Instant>,
    reservation: Option<&'a Stored>,
    reserved: std::cell::Cell<bool>,
    expires: i64,
    current: &'a dyn Fn() -> bool,
    #[cfg(test)]
    clock: Option<&'a std::cell::Cell<i64>>,
}
impl Guard<'_> {
    fn start_transport(&mut self, budget: Duration) {
        let end = Instant::now() + budget;
        self.deadline = Some(self.deadline.map_or(end, |expiry| expiry.min(end)));
    }

    // The child must still be suspended and verified. A missing or substituted
    // executable cannot consume a slot. Once reserved, never retry on ambiguity.
    #[cfg(any(test, all(target_os = "macos", target_arch = "aarch64")))]
    fn before_send(&self, store: &Store) -> Result<()> {
        self.check()?;
        if let Some(c) = self.reservation {
            store.reserve(c)?;
            self.reserved.set(true);
        }
        Ok(())
    }

    fn check(&self) -> Result<()> {
        if !(self.current)() {
            return Err(Error::Changed);
        }
        let now = || chrono::Utc::now().timestamp_millis();
        #[cfg(test)]
        let now = || self.clock.map_or_else(now, |c| c.get());
        if now() >= self.expires {
            return Err(Error::Expired);
        }
        if self.deadline.is_some_and(|d| Instant::now() >= d) {
            return Err(Error::Timeout);
        }
        Ok(())
    }
}

#[cfg(any(test, all(target_os = "macos", target_arch = "aarch64")))]
fn require_macos(version: &[u8]) -> Result<()> {
    let major = version
        .split(|&b| b == b'.')
        .next()
        .and_then(|s| std::str::from_utf8(s).ok())
        .and_then(|s| s.parse::<u32>().ok());
    if major.is_some_and(|v| v >= 26) {
        Ok(())
    } else {
        Err(Error::Platform)
    }
}

impl Client {
    /// The caller selects the verified installation, never an executable or slot path.
    pub fn open(root: &Path, identity: Identity) -> Result<Self> {
        if !cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            return Err(Error::Platform);
        }
        if ![&identity.controller, &identity.interface, &identity.client]
            .iter()
            .all(|s| id(s))
        {
            return Err(Error::Binding);
        }
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        macos::check_platform()?;
        Store::open(root)?;
        Ok(Self {
            root: root.into(),
            identity,
            #[cfg(test)]
            fake: None,
        })
    }

    fn store(&self) -> Result<Store> {
        #[cfg(test)]
        if let Some(fake) = &self.fake {
            return Store::open_from(&fake.base, &self.root);
        }
        Store::open(&self.root)
    }

    fn timeout(&self) -> Duration {
        let timeout = Duration::from_secs(120);
        #[cfg(test)]
        let timeout = self.fake.as_ref().map_or(timeout, |f| f.timeout);
        timeout
    }

    fn review<'a>(&'a self, expires: i64, current: &'a dyn Fn() -> bool) -> Guard<'a> {
        // A wall-clock rollback must not extend the original validity window.
        let start = Instant::now();
        let now = chrono::Utc::now().timestamp_millis();
        #[cfg(test)]
        let now = self.fake.as_ref().map_or(now, |f| f.clock.get());
        let remaining = Duration::from_millis(expires.saturating_sub(now).max(0) as u64);
        Guard {
            deadline: start.checked_add(remaining),
            reservation: None,
            reserved: std::cell::Cell::new(false),
            expires,
            current,
            #[cfg(test)]
            clock: self.fake.as_ref().map(|f| &f.clock),
        }
    }

    fn guard<'a>(&'a self, expires: i64, current: &'a dyn Fn() -> bool) -> Guard<'a> {
        let mut guard = self.review(expires, current);
        guard.start_transport(self.timeout());
        guard
    }

    pub fn create(&self, pending: &str, current: &dyn Fn() -> bool) -> Result<Candidate> {
        let mut guard = self.guard(i64::MAX, current);
        guard.check()?;
        let store = self.store()?;
        let mut c = Store::prepare(&self.identity, pending)?;
        guard.reservation = Some(&c);
        c.public_key = self
            .exchange(&store, &c, None, &guard)
            .map_err(|error| match error {
                Error::Child
                | Error::Timeout
                | Error::Reply
                | Error::Changed
                | Error::Cancelled
                | Error::Contract
                    if guard.reserved.get() =>
                {
                    Error::Uncertain
                }
                other => other,
            })?;
        store.publish(&c)?;
        Ok(Candidate(c))
    }

    pub fn pending(&self, pending: &str) -> Result<Candidate> {
        self.store()?
            .pending(&self.identity, pending)
            .map(Candidate)
    }
    pub fn enrolled(&self, key_id: &str) -> Result<Candidate> {
        self.store()?.active(&self.identity, key_id).map(Candidate)
    }

    pub fn bind(&self, r: Receipt<'_>) -> Result<()> {
        if r.identity != &self.identity {
            return Err(Error::Binding);
        }
        self.store()?.bind(r)
    }

    /// Revalidate cancellation, handoff, freeze and key status through the
    /// trusted adapter's live predicate before sending and before release.
    pub(crate) fn possess(
        &self,
        pending: &str,
        raw: &[u8],
        expected: &Enrollment,
        current: &dyn Fn() -> bool,
    ) -> Result<Proof> {
        let store = self.store()?;
        let c = store.pending(&self.identity, pending)?;
        let msg = Message::enrollment(raw, expected, &self.identity, &c.public_key)?;
        let guard = self.guard(msg.expires, current);
        let mut sig = Zeroizing::new(self.exchange(&store, &c, Some(&msg), &guard)?);
        if store.pending(&self.identity, pending)? != c {
            return Err(Error::Binding);
        }
        guard.check()?;
        Ok(msg.proof(std::mem::take(&mut sig), c.public_key))
    }

    /// Display the protected terms and keep them visible through the OS prompt.
    /// A local cancellation produces no signed denial.
    pub(crate) fn confirm(
        &self,
        pending: &Pending<'_>,
        raw: &[u8],
        show: impl FnOnce(Display<'_>) -> Option<Decision>,
        current: &dyn Fn() -> bool,
    ) -> Result<Proof> {
        let expires = pending.check(raw, &self.identity)?;
        let mut guard = self.review(expires, current);
        guard.check()?;
        let store = self.store()?;
        let c = store.active(&self.identity, pending.key_id)?;
        if pending.public_key != c.public_key {
            return Err(Error::KeyMismatch);
        }
        let decision = show(pending.display()).ok_or(Error::Cancelled)?;
        guard.check()?;
        guard.start_transport(self.timeout());
        let msg = pending.answer(decision, expires)?;
        if store.active(&self.identity, pending.key_id)? != c {
            return Err(Error::Binding);
        }
        let mut sig = Zeroizing::new(self.exchange(&store, &c, Some(&msg), &guard)?);
        if store.active(&self.identity, pending.key_id)? != c {
            return Err(Error::Binding);
        }
        guard.check()?;
        Ok(msg.proof(std::mem::take(&mut sig), c.public_key))
    }
}

/// Check a disposable installation and its slots, starting at the fixture
/// boundary. No signer, keys or credentials are required or returned.
#[cfg(feature = "test-hooks")]
pub fn check_custody_for_test(installation: &Path) -> Result<()> {
    Store::open_from(installation, installation).map(drop)
}
