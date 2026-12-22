//! Runtime-owned mechanisms. None of the sensitive input types implements Debug or Serialize.
use async_trait::async_trait;
use serde::{Deserialize, Deserializer, Serialize, de};
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_util::sync::CancellationToken;

/// Only a fixed diagnostic from the backend's source can enter an answer. Drop
/// dynamic errors at the boundary, including interpolated configuration and bindings.
#[derive(Clone, PartialEq, Eq)]
pub struct Unavailable {
    diagnostic: Option<&'static str>,
}
#[allow(non_upper_case_globals)]
pub const Unavailable: Unavailable = Unavailable { diagnostic: None };
impl Unavailable {
    pub fn because(_private: impl Into<String>) -> Self {
        Unavailable
    }
    /// A reviewed, value-free explanation of the failed step.
    pub fn diagnostic(message: &'static str) -> Self {
        Self {
            diagnostic: Some(message),
        }
    }
    pub(crate) fn message(self) -> Option<&'static str> {
        self.diagnostic
    }
}
impl std::fmt::Debug for Unavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Unavailable")
    }
}
pub type Result<T> = std::result::Result<T, Unavailable>;

#[derive(Default, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Machine {
    pub hostname: String,
    pub labels: BTreeMap<String, String>,
}
/// The configuration and revision are exclusively those of a provider call.
#[derive(Clone, Serialize, Deserialize)]
pub struct CallContext {
    pub provider: String,
    pub instance: String,
    pub machine_id: String,
    /// Admitted runtime identity for this Machine, retained for recovery (MCH-026).
    pub runtime_identity: String,
    #[serde(skip)]
    pub config: Value,
    pub revision: String,
    #[serde(skip)]
    pub machine: Machine,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RunState {
    Running,
    Stopped,
    Unknown,
}
/// Facts observed for this exact Instance. Only the controller assigns an end cause.
#[derive(Clone)]
pub struct Observation {
    pub state: RunState,
    /// Presence in the same snapshot. An exited unit is stopped but still present.
    pub presence: Cleanup,
    pub provider_id: Option<String>,
    pub terminal: Option<Terminal>,
}

impl From<RunState> for Observation {
    fn from(state: RunState) -> Self {
        Self {
            state,
            presence: Cleanup::Unknown,
            provider_id: None,
            terminal: None,
        }
    }
}

#[derive(Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Terminal {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signal: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub out_of_memory: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expired: Option<bool>,
}

/// IFC-055. The first home-holding Instance identifies this storage generation.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Erasure {
    pub resource_id: String,
    pub revision: String,
    pub machine: String,
    pub instance: String,
    pub runtime_identity: String,
    pub storage: String,
}

/// Durable recovery data only: never add input items, environment, secrets or identity.
#[derive(Clone, Serialize, Deserialize)]
pub struct RunRecord {
    pub object: String,
    pub context: CallContext,
    pub state: RunState,
    pub owed_stop: bool,
}
impl RunRecord {
    pub fn same_run(&self, other: &Self) -> bool {
        self.object == other.object
            && self.context.key() == other.context.key()
            && self.context.runtime_identity == other.context.runtime_identity
    }
}
pub(crate) type Target = (String, String, String);
impl CallContext {
    pub(crate) fn key(&self) -> Target {
        (
            self.provider.clone(),
            self.machine_id.clone(),
            self.instance.clone(),
        )
    }
}
// Each recipient has its own move-only buffer. Never give the combined wire object to a backend.
#[derive(Deserialize)]
#[serde(transparent)]
pub struct Identity {
    pub files: BTreeMap<String, String>,
}
impl Drop for Identity {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        for value in self.files.values_mut() {
            value.zeroize();
        }
    }
}
#[derive(Deserialize)]
pub(crate) struct Recipients {
    pub workload: Identity,
    pub gate: Identity,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunInput {
    pub object: String,
    pub item: Value,
    #[serde(default)]
    pub package_arguments: BTreeMap<String, String>,
    #[serde(default)]
    pub environment: BTreeMap<String, String>,
    pub program: Option<String>,
    pub archive: Option<ArchiveDescriptor>,
}

#[derive(Deserialize)]
pub struct ArchiveDescriptor {
    pub digest: String,
    #[serde(deserialize_with = "archive_size")]
    pub size: u64,
    pub urls: Vec<String>,
}

fn archive_size<'de, D: Deserializer<'de>>(deserializer: D) -> std::result::Result<u64, D::Error> {
    let number = serde_json::Number::deserialize(deserializer)?;
    if let Some(size) = number.as_u64() {
        return Ok(size);
    }
    // JSON Schema accepts integral decimals. The upper bound is exclusive because
    // u64::MAX rounds up to 2^64 as an f64.
    const U64_END: f64 = 18_446_744_073_709_551_616.0;
    number
        .as_f64()
        .filter(|size| (0.0..U64_END).contains(size) && size.fract() == 0.0)
        .map(|size| size as u64)
        .ok_or_else(|| de::Error::custom("archive size is not an unsigned 64-bit integer"))
}

/// An explicit declaration, evaluated before staging. Machine labels are exact selectors.
pub struct Declaration {
    pub registry_types: Vec<String>,
    pub transports: Vec<String>,
    pub command: bool,
    pub packaged_programs: bool,
    pub machines: Vec<MachineSelector>,
}
/// Matched against the guest hostname and labels in the call's `facts`.
/// With no reported facts, only a selector with no hostname and no labels
/// admits the call (INST-003).
pub struct MachineSelector {
    /// None means any hostname matching the labels.
    pub hostname: Option<String>,
    pub labels: BTreeMap<String, String>,
}
impl Declaration {
    fn supports_machine(&self, machine: &Machine) -> bool {
        self.machines.iter().any(|s| {
            s.hostname.as_ref().is_none_or(|h| h == &machine.hostname)
                && s.labels
                    .iter()
                    .all(|(k, v)| machine.labels.get(k) == Some(v))
        })
    }

    pub fn supports_packaged_programs(&self, machine: &Machine) -> bool {
        self.packaged_programs && self.command && self.supports_machine(machine)
    }

    pub fn supports(&self, item: &Value, machine: &Machine) -> bool {
        if !self.supports_machine(machine) {
            return false;
        }
        if let Some(command) = item.get("command") {
            let Some(program) = command[0].as_str() else {
                return false;
            };
            // MAN-010 defines paths by `/`, independently of the provider host's OS.
            return self.command && (!program.contains('/') || program.starts_with('/'));
        }
        let package = &item["package"];
        self.registry_types
            .iter()
            .any(|s| package["registryType"] == *s)
            && self
                .transports
                .iter()
                .any(|s| package["transport"]["type"] == *s)
    }
}

/// Semantic checks shared by the protocol handler and packaged-program backends.
pub fn check_packaged_program(
    item: &Value,
    program: &str,
) -> std::result::Result<(), &'static str> {
    let original = item["command"][0].as_str();
    if !original.is_some_and(|path| path.contains('/') && !path.starts_with('/'))
        || item.get("package").is_some()
    {
        return Err(
            "start-instance.v1 item must be a command item with a relative program (CTR-016)",
        );
    }
    if program.is_empty()
        || program.starts_with('/')
        || program.contains('\0')
        || program.split('/').any(|part| part == "..")
    {
        return Err(
            "start-instance.v1 program must be a relative path inside the archive (MAN-013)",
        );
    }
    let original = original.unwrap();
    let paired = program
        .strip_prefix("platforms/")
        .and_then(|path| {
            let mut parts = path.splitn(3, '/');
            let os = parts.next()?;
            let arch = parts.next()?;
            let path = parts.next()?;
            Some(!os.is_empty() && !arch.is_empty() && path == original)
        })
        .unwrap_or(false);
    if program != original && !paired {
        return Err(
            "start-instance.v1 program must equal the item's path or its platforms/os/arch path (MAN-013)",
        );
    }
    Ok(())
}
pub trait ByteChannel: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> ByteChannel for T {}
pub type Channel = Box<dyn ByteChannel>;

/// What a backend can prove about the units of one exact (provider, Machine, object,
/// Instance) tuple. Only `Absent` lets the kit record an end without a stop owed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cleanup {
    /// A complete listing by the tuple's full identity found no unit.
    Absent,
    /// A unit for the tuple remains, whether or not it can still run.
    Present,
    /// The backend could not answer completely.
    #[default]
    Unknown,
}

/// A start that did not deliver a channel, with what the backend proved about the tuple.
pub struct StartFailed {
    pub reason: Unavailable,
    pub cleanup: Cleanup,
}
impl std::fmt::Debug for StartFailed {
    /// Like `Unavailable`, never prints a diagnostic.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "StartFailed({:?})", self.cleanup)
    }
}
impl From<Unavailable> for StartFailed {
    /// Without a proof the kit owns cleanup and stops the tuple itself.
    fn from(reason: Unavailable) -> Self {
        Self {
            reason,
            cleanup: Cleanup::Unknown,
        }
    }
}

/// A definitive result from the actor that held exclusion through removal.
/// An error instead of this result leaves the intent open for recovery.
pub enum ErasureOutcome {
    Erased,
    Failed { partial_effect: bool },
}

/// Before any effect, including a recovery stop, compare the connected runtime's
/// identity with `CallContext::runtime_identity` on that connection. Never act on
/// a different runtime or use it to prove absence (MCH-026).
#[async_trait]
pub trait RuntimeBackend: Send + Sync + 'static {
    type Staged: Send;
    /// Opt in only with a private durable directory outside every Resource home.
    /// One server owns it and the run ledger together for its entire lifetime.
    fn erasure_directory(&self) -> Option<std::path::PathBuf> {
        None
    }
    /// Read the first holder recorded on the volume at creation, independently
    /// of the requested Instance. Return None only for proved absence on the
    /// admitted runtime. Missing ownership evidence or attachments are errors.
    async fn storage_generation(
        &self,
        _context: &CallContext,
        _object: &str,
    ) -> Result<Option<String>> {
        Err(Unavailable)
    }
    /// On the acting connection verify the admitted runtime, exclusive ownership
    /// of this exact generation, whole-unit absence and no attachments. Hold
    /// those conditions through deletion. A refusal before any deletion is a
    /// definite failure with partial_effect false. Return Err only when the
    /// outcome is unknown. Recovery can continue the same remaining generation.
    async fn erase(&self, _context: &CallContext, _request: &Erasure) -> Result<ErasureOutcome> {
        Err(Unavailable)
    }
    fn declaration(&self) -> Declaration;
    /// Return exactly the units observed in the backend, including orphans, with their
    /// original provider-call context. Never infer presence from a ledger entry. Return
    /// Err if the inventory is incomplete or any unit cannot be identified.
    async fn inventory(&self) -> Result<Vec<RunRecord>>;
    /// On cancellation, clean staged material before returning. Err starts no run.
    async fn stage(
        &self,
        context: &CallContext,
        input: &RunInput,
        cancel: &CancellationToken,
    ) -> Result<Self::Staged>;
    /// A cancelled start must finish without any later launch. Err may have started a tree.
    /// Report `Cleanup::Absent` only after proving the tuple holds no unit; otherwise the kit
    /// stops the tuple. Enforce the supplied lifetime on the run's machine too.
    async fn start(
        &self,
        context: &CallContext,
        object: &str,
        staged: Self::Staged,
        cancel: &CancellationToken,
        lifetime: std::time::Duration,
    ) -> std::result::Result<Channel, StartFailed>;
    /// Deliver only the workload share after attachment. No program may run before receipt.
    async fn deliver(&self, channel: &mut Channel, workload: &Identity) -> Result<()>;
    /// Ok proves that the whole tree is gone and that no backend restart can follow.
    async fn stop(&self, context: &CallContext, object: &str) -> Result<()>;
    /// Stopped proves that no run this provider started for this ID on this machine can run.
    /// It does not prove that the unit was removed; see `presence`. The kit never calls it:
    /// `observe` decides. It is a convenience for other callers.
    async fn state(&self, context: &CallContext, object: &str) -> Result<RunState> {
        Ok(self.observe(context, object).await?.state)
    }
    /// Check only the requested tuple. An exited unit is still present until it has
    /// been removed. An incomplete read must return Unknown. Inventory is for startup.
    async fn presence(&self, context: &CallContext, object: &str) -> Cleanup {
        self.observe(context, object)
            .await
            .map(|o| o.presence)
            .unwrap_or_default()
    }
    /// Observe state, presence and any known terminal evidence in one scoped read.
    async fn observe(&self, context: &CallContext, object: &str) -> Result<Observation>;
}
#[async_trait]
pub trait StateStore: Send + Sync + 'static {
    async fn load(&self) -> Result<Vec<RunRecord>>;
    /// Atomic durable upsert by (provider, Machine, object, Instance), acknowledged only after commit.
    /// Storage must survive provider retirement and be usable by the external stop drainer.
    async fn save(&self, record: &RunRecord) -> Result<()>;
}
#[async_trait]
pub trait Gate: Send + Sync + 'static {
    const VERIFY_CREDENTIALS: bool = true;
    /// Only the gate receives the per-start key. Failed opens close their channel.
    /// Opening must quiesce on cancellation, leaving no listener after it returns Err.
    async fn open(
        &self,
        channel: Channel,
        identity: &Identity,
        cancel: &CancellationToken,
    ) -> Result<Arc<dyn GateHandle>>;
}
#[async_trait]
pub trait GateHandle: Send + Sync {
    /// A current Streamable HTTP URL, containing no secret or identity material.
    fn url(&self) -> String;
    /// Idempotent; closes the listener and channel before returning.
    async fn close(&self);
    /// Resolves when the gate or its channel ends, even without further incoming calls.
    async fn ended(&self);
}

impl ArchiveDescriptor {
    /// Call on the exact buffer immediately before each unpack, including cache hits.
    /// A successful check conveys no permission to follow links outside the extraction root.
    pub fn verify<'a>(&self, bytes: &'a [u8]) -> std::result::Result<&'a [u8], String> {
        use ring::digest::{SHA256, digest};
        use std::fmt::Write;
        if bytes.len() as u64 != self.size {
            return Err(format!(
                "Wrong archive size (INST-004). Expected {} bytes, received {}. Restore the installed archive.",
                self.size,
                bytes.len()
            ));
        }
        let mut actual = String::from("sha256:");
        for byte in digest(&SHA256, bytes).as_ref() {
            write!(actual, "{byte:02x}").unwrap();
        }
        if actual != self.digest {
            return Err(format!(
                "Wrong archive digest (INST-004). Expected {}, received {actual}. Restore the installed archive.",
                self.digest
            ));
        }
        Ok(bytes)
    }
}
