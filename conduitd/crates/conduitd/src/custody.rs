//! Private custody of a consumer's repository credential (SEC-010, SEC-018).
//!
//! Each consumer read prepares one [`Credential`] privately. Only a committed
//! success can stage it. It owns the bytes, at most [`MAX_BYTES`], and clears them
//! when it drops or is invalidated, on every path including errors. It has no
//! `Clone`, no `Serialize` and a redacted `Debug`: it moves, and nothing can
//! copy, print or write it. It is bound to one start of one consumer: the
//! repository Resource at its revision, the consumer's git Conduits that the
//! credential serves with their revisions and operations, and, once the
//! controller emits that start, its Machine, controller epoch and Instance. The
//! read's provenance is kept apart from that binding.
//!
//! Its stages:
//! 1. [`Staged`], under the writer, holds it while the start still reads: a
//!    pending reservation with no usable capability. A start that cannot
//!    proceed (a later read failed, it was cancelled, it ended, a commit
//!    failed) destroys it.
//! 2. When the controller emits the start, it is bound to the Instance that
//!    start reserved and moves to the receiver registry's credential arm.
//! 3. It lends its bytes only after [`Credential::activate`] names that same
//!    Instance running at a role generation, and only for that generation.
//!    V-17e's enforcer activates and uses it at the git gateway.
//!
//! Production registers no credential arm in this cut (S4), so a production
//! controller never dispatches such a read and never stages a value.
//!
//! Memory: as for `Wiped`, only these allocations are cleared. The store
//! reply's decoding buffers, the kernel's pipe buffers and the store
//! program's own memory are outside this guarantee.
// The binding's readers, activation and the handoff are V-17e's enforcer's.
// This cut registers no production receiver, so only tests call them.
#![cfg_attr(not(test), allow(dead_code))]
use conduit_controller::{Context, State};
use serde_json::Value;
use std::collections::BTreeMap;
use zeroize::{Zeroize, Zeroizing};

/// The largest credential custody accepts: the git gateway's limit for the
/// one value it adds to a request (V-23g's receiver seam).
pub(crate) const MAX_BYTES: usize = 8192;

/// One git Conduit of the consumer that the credential serves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Destination {
    pub(crate) conduit: String,
    pub(crate) revision: String,
    pub(crate) operations: Vec<String>,
}

/// The Instance a start reserved, set when the controller emits that start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Start {
    pub(crate) instance: String,
    pub(crate) machine: String,
    /// Controller epoch from the Instance key. The role must fence this
    /// epoch and supply its current generation separately at activation.
    pub(crate) epoch: u64,
}

impl Start {
    fn of(key: &Value) -> Option<Self> {
        Some(Self {
            instance: text(&key["instance"])?,
            machine: text(&key["machine"])?,
            epoch: key["epoch"].as_u64()?,
        })
    }
}

/// What the material may serve. No value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Binding {
    pub(crate) consumer: String,
    /// The start attempt: the setup that starts the consumer, before its
    /// Instance exists.
    pub(crate) attempt: String,
    pub(crate) referrer: String,
    pub(crate) referrer_revision: String,
    pub(crate) repository: String,
    pub(crate) destinations: Vec<Destination>,
    pub(crate) start: Option<Start>,
}

/// Where the material came from, apart from what it may serve. No value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Provenance {
    pub(crate) read: String,
    pub(crate) secret: String,
    pub(crate) caller: String,
    pub(crate) parent: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// Not yet activated for a running Instance.
    Pending,
    /// Another start, Machine, epoch, Instance or generation.
    Mismatch,
    /// Invalidated or already destroyed.
    Invalidated,
}

pub(crate) struct Credential {
    value: Zeroizing<Vec<u8>>,
    binding: Binding,
    provenance: Provenance,
    generation: Option<u64>,
}

impl std::fmt::Debug for Credential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credential")
            .field("value", &"[redacted]")
            .field("binding", &self.binding)
            .field("provenance", &self.provenance)
            .field("generation", &self.generation)
            .finish()
    }
}

fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::to_owned)
}

impl Credential {
    /// Prepares the value without copying it. `None`, with the value cleared, for
    /// an empty or oversized value or a read that is not a consumer's
    /// credential in `state`.
    pub(crate) fn from_read(state: &State, read: &str, value: Zeroizing<String>) -> Option<Self> {
        let value = Self::bytes(value)?;
        let v = state.invocations.iter().find(|v| v["id"] == read)?;
        let credential = v["secret_read"].get("credential")?;
        let object = |id: &Value| {
            state
                .objects
                .iter()
                .find(|o| o["id"] == *id && o.get("spec").is_none())
        };
        let referrer = object(&credential["referrer"])?;
        let destinations = credential["destinations"]
            .as_array()?
            .iter()
            .map(|d| {
                let operations = d["operations"]
                    .as_array()?
                    .iter()
                    .map(text)
                    .collect::<Option<Vec<_>>>()?;
                Some(Destination {
                    conduit: text(&d["conduit"])?,
                    revision: text(&d["revision"])?,
                    operations,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            value,
            binding: Binding {
                consumer: text(&credential["consumer"])?,
                attempt: text(&v["secret_read"]["run"])?,
                referrer: text(&referrer["id"])?,
                referrer_revision: text(&referrer["revision"])?,
                repository: text(&referrer["config"]["repository"])
                    .filter(|url| !url.is_empty())?,
                destinations,
                start: None,
            },
            provenance: Provenance {
                read: read.to_owned(),
                secret: text(&v["target"])?,
                caller: text(&v["caller"])?,
                parent: text(v["secret_read"].get("setup").unwrap_or(&v["serving"]))?,
            },
            generation: None,
        })
    }

    /// Moves the string's allocation into custody, or clears it when its size
    /// is outside custody's bounds.
    pub(crate) fn bytes(mut value: Zeroizing<String>) -> Option<Zeroizing<Vec<u8>>> {
        let bytes = Zeroizing::new(std::mem::take(&mut *value).into_bytes());
        (!bytes.is_empty() && bytes.len() <= MAX_BYTES).then_some(bytes)
    }

    pub(crate) fn binding(&self) -> &Binding {
        &self.binding
    }

    pub(crate) fn provenance(&self) -> &Provenance {
        &self.provenance
    }

    fn bind(&mut self, start: Start) {
        self.binding.start = Some(start);
    }

    /// The registered enforcer reports the bound Instance running at a role
    /// generation. Any other start, Machine, epoch or Instance is refused and
    /// leaves it unusable; a second activation is refused.
    pub(crate) fn activate(&mut self, start: &Start, generation: u64) -> Result<(), Refusal> {
        if self.value.is_empty() {
            return Err(Refusal::Invalidated);
        }
        if self.binding.start.as_ref() != Some(start) || self.generation.is_some() {
            return Err(Refusal::Mismatch);
        }
        self.generation = Some(generation);
        Ok(())
    }

    /// The handoff: lends the bytes to `apply` for one use by the activated
    /// Instance at its generation, and returns only what `apply` returns.
    /// There is no method that returns the bytes.
    pub(crate) fn lend<R>(
        &self,
        instance: &str,
        generation: u64,
        apply: impl FnOnce(&[u8]) -> R,
    ) -> Result<R, Refusal> {
        if self.value.is_empty() {
            return Err(Refusal::Invalidated);
        }
        let Some(bound) = self.generation else {
            return Err(Refusal::Pending);
        };
        if bound != generation
            || self
                .binding
                .start
                .as_ref()
                .is_none_or(|s| s.instance != instance)
        {
            return Err(Refusal::Mismatch);
        }
        Ok(apply(&self.value))
    }

    /// Clears the bytes now. Every later use is refused.
    pub(crate) fn invalidate(&mut self) {
        self.value.zeroize();
        self.generation = None;
    }
}

/// Pending reservations: credentials read for a start that has not been
/// emitted, keyed by the start attempt. Never persisted.
#[derive(Default)]
pub(crate) struct Staged(BTreeMap<String, Vec<Credential>>);

impl Staged {
    pub(crate) fn stage(&mut self, credential: Credential) {
        self.0
            .entry(credential.binding.attempt.clone())
            .or_default()
            .push(credential);
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.0.values().map(Vec::len).sum()
    }

    /// After a commit: a start emitted in `intents` takes its credentials,
    /// bound to the Instance it reserved, to `receive`; a start still reading
    /// keeps them; every other start's are destroyed. With no `receive`, as
    /// after a failed commit or with no registered arm, nothing is handed and
    /// an emitted start's credentials are destroyed.
    pub(crate) fn settle<'a>(
        &mut self,
        state: &State,
        context: &Context,
        intents: impl Iterator<Item = &'a Value> + Clone,
        receive: Option<fn(Credential)>,
    ) -> crate::Result<()> {
        let attempts: Vec<String> = self.0.keys().cloned().collect();
        for attempt in attempts {
            let start = intents.clone().find(|intent| {
                intent["invocation"] == attempt.as_str()
                    && intent["operation"]
                        .as_str()
                        .is_some_and(|op| context.is_run_operation(op))
            });
            if let Some(intent) = start {
                let credentials = self.0.remove(&attempt).unwrap_or_default();
                let Some(receive) = receive else { continue };
                // Check the whole batch before the first handoff.
                if credentials
                    .iter()
                    .any(|c| c.binding.consumer != intent["subject"])
                {
                    return Err("SEC-010: the start names another consumer. No credential or start was sent.".into());
                }
                let start = Start::of(&intent["instanceKey"]).ok_or(
                    "SEC-010: the start lacks its Instance key. No credential or start was sent.",
                )?;
                for mut credential in credentials {
                    credential.bind(start.clone());
                    receive(credential);
                }
                continue;
            }
            let reading = state.invocations.iter().any(|run| {
                run["id"] == attempt.as_str()
                    && run["state"] == "in-progress"
                    && run["secret_reads"]["credential_reads"].is_object()
            });
            if !reading {
                self.0.remove(&attempt);
            }
        }
        Ok(())
    }
}
