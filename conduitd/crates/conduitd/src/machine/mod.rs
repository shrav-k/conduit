//! Built-in computer role. The runner owns the processes and sessions.
pub(crate) mod egress;
mod epoch;
pub(crate) mod lease;
use crate::{
    Result,
    runner::{ProcessGroup, Run},
};
use conduit_controller::{Context, State};
pub(crate) use epoch::Fence;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, Weak},
    time::{Duration, SystemTime},
};
use uuid::{ContextV7, Timestamp, Uuid};

pub(crate) struct Computer {
    id: String,
    pub lease: Duration,
    pub isolation: String,
}

impl Computer {
    pub fn stored(state: &State, context: &Context) -> Result<Self> {
        let computer = state.objects.iter().find(|o| {
            o["kind"] == "Machine" && o["first_start"] == true && o.get("spec").is_none()
        });
        // Package and process unit fixtures can run before first start.
        // Use the actual computer template for their synthetic host.
        #[cfg(test)]
        let computer = computer.or_else(|| {
            context
                .templates
                .get("computer")
                .filter(|_| !state.started)
                .map(|t| &t["spec"])
        });
        let computer =
            computer.ok_or("Missing controller Machine (D-33). Restore the initialized store.")?;
        let id = computer["id"].as_str();
        #[cfg(test)]
        let id = id.or_else(|| (!state.started).then_some("test-computer"));
        let id =
            id.ok_or("Missing controller Machine ID (D-33). Restore the initialized store.")?;
        let bad_type = "The controller Machine needs a computer Type with isolation none (CTR-019). Restore its original Type.";
        let (package, name) = computer["type"]
            .as_str()
            .and_then(|ty| ty.rsplit_once('#'))
            .ok_or(bad_type)?;
        if package != context.core_package || name != "computer.v1" {
            return Err(bad_type.into());
        }
        let spec = &context
            .core_environment
            .scopes
            .get("core")
            .and_then(|scope| scope.contracts.get(name))
            .ok_or(bad_type)?["spec"];
        let isolation = spec["isolation"]
            .as_str()
            .filter(|iso| {
                spec["family"] == "Machine" && spec["kind"] == "computer" && *iso == "none"
            })
            .ok_or(bad_type)?
            .to_owned();
        let invalid = "Invalid controller Machine lease (OBJ-029). Restore a positive duration in s, m or h within the clock range.";
        let value = match computer.get("lease") {
            None => "5m",
            Some(v) => v
                .as_str()
                .filter(|s| conduit_controller::valid_machine_lease(s))
                .ok_or(invalid)?,
        };
        // OBJ-029 already checked the syntax. Convert only validated units.
        let (digits, unit) = value.split_at(value.len() - 1);
        let seconds = digits
            .parse::<u64>()
            .ok()
            .and_then(|n| {
                n.checked_mul(match unit {
                    "s" => 1,
                    "m" => 60,
                    "h" => 3600,
                    _ => unreachable!(),
                })
            })
            .ok_or(invalid)?;
        Ok(Self {
            id: id.to_owned(),
            lease: Duration::from_secs(seconds),
            isolation,
        })
    }
}

// INST-012. One sequence for every attachment, even if wall time goes backwards.
// V-16a will supply this ID at the controller boundary.
fn mint(now: Duration) -> Uuid {
    static SEQUENCE: Mutex<ContextV7> = Mutex::new(ContextV7::new());
    let sequence = SEQUENCE.lock().unwrap();
    Uuid::new_v7(Timestamp::from_unix(
        &*sequence,
        now.as_secs(),
        now.subsec_nanos(),
    ))
}

#[derive(Clone, Debug)]
pub(crate) struct Instance {
    pub id: Uuid,
    pub object: String,
    machine: String,
    pub started: Duration,
    // IFC-060. Both the provider ownership record and its replaceable
    // bridge carry this Instance. A native Instance never has a gate.
    pub pin: Option<crate::identity::Pin>,
    pub isolation: String,
}

impl Instance {
    pub(crate) fn same_start(&self, other: &Self) -> bool {
        self.id == other.id && self.object == other.object && self.machine == other.machine
    }

    fn new(object: &str, machine: &str, isolation: &str) -> Self {
        let started = SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default();
        Self {
            id: mint(started),
            object: object.into(),
            machine: machine.into(),
            started,
            pin: None,
            isolation: isolation.into(),
        }
    }

    pub fn label(&self) -> String {
        format!(
            "object {}, Machine {}, Instance {} (started at Unix second {}, isolation {})",
            self.object,
            self.machine,
            self.id,
            self.started.as_secs(),
            self.isolation
        )
    }
}

// A reservation lives through publication and the report commit. Weak entries
// cease to exclude a new start even when an initialization future is dropped.
pub(crate) struct Start {
    pub candidate: Instance,
    pub generation: u64,
    pub prior: Option<Arc<Run>>,
    // A guard can start a native program before we can publish its group.
    // Keep this fact through initialization, cleanup and the report commit.
    pub native_spawned: std::sync::atomic::AtomicBool,
    pub initializing: std::sync::OnceLock<Arc<ProcessGroup>>,
    pub stop: std::sync::OnceLock<(Uuid, String)>,
}

impl Start {
    pub fn label(&self) -> String {
        self.prior
            .as_ref()
            .map_or(&self.candidate, |r| &r.instance)
            .label()
    }
}

pub(crate) struct ProviderRun {
    pub instance: Instance,
    pub provider: Uuid,
    pub target: String,
    pub url: Option<String>,
}

#[derive(Default)]
pub(crate) struct Instances {
    machine: String,
    host_isolation: String,
    live: BTreeMap<Uuid, Arc<Run>>,
    pub providers: BTreeMap<String, ProviderRun>,
    current: BTreeMap<String, Uuid>,
    pending: BTreeMap<String, Weak<Start>>,
    replaced: BTreeMap<Uuid, Uuid>,
}

impl Instances {
    pub fn new(host: Computer) -> Self {
        Self {
            machine: host.id,
            host_isolation: host.isolation,
            ..Self::default()
        }
    }

    pub fn get(&self, object: &str) -> Option<&Arc<Run>> {
        self.live.get(self.current.get(object)?)
    }

    pub fn owns(&self, run: &Run) -> bool {
        self.live
            .get(&run.instance.id)
            .is_some_and(|r| std::ptr::eq(&**r, run))
    }

    pub fn values(&self) -> impl Iterator<Item = &Arc<Run>> {
        self.live.values()
    }

    pub fn reserve(&mut self, object: &str, generation: u64) -> Result<Arc<Start>> {
        if let Some(start) = self.pending.get(object).and_then(Weak::upgrade) {
            return Err(format!(
                "{} is still starting or under inspection (INST-004)",
                start.candidate.label()
            ));
        }
        let start = Arc::new(Start {
            // Only a proved incumbent can carry its ID through bridge repair.
            candidate: Instance::new(object, &self.machine, &self.host_isolation),
            generation,
            prior: self.get(object).cloned(),
            native_spawned: Default::default(),
            initializing: Default::default(),
            stop: Default::default(),
        });
        self.pending.insert(object.into(), Arc::downgrade(&start));
        Ok(start)
    }

    pub fn reserved(&self, start: &Arc<Start>) -> bool {
        let object = &start.candidate.object;
        self.pending
            .get(object)
            .is_some_and(|slot| slot.ptr_eq(&Arc::downgrade(start)))
    }

    pub fn current_start(&self, start: &Arc<Start>) -> bool {
        self.reserved(start)
            && start.stop.get().is_none_or(|(id, target)| {
                self.get(target)
                    .is_some_and(|r| r.instance.id == *id && r.live())
            })
            && match (self.get(&start.candidate.object), &start.prior) {
                (None, None) => true,
                (Some(now), Some(prior)) => Arc::ptr_eq(now, prior),
                _ => false,
            }
    }

    pub fn publish(&mut self, start: &Arc<Start>, run: Arc<Run>) -> bool {
        let object = &start.candidate.object;
        if !self.current_start(start) {
            return false;
        }
        if let Some(previous) = self.insert(object.clone(), run) {
            previous.group.stop();
        }
        true
    }

    pub fn insert(&mut self, object: String, run: Arc<Run>) -> Option<Arc<Run>> {
        let id = run.instance.id;
        let old = self.remove(&object);
        if let Some(prior) = &old
            && prior.instance.id != id
        {
            self.replaced.insert(prior.instance.id, id);
        }
        self.live.insert(id, run);
        self.current.insert(object, id);
        old
    }

    pub fn invalidate_all(&mut self) -> Vec<Arc<Start>> {
        // A published start may still be committing its report. Only groups
        // without a published owner require separate cleanup.
        std::mem::take(&mut self.pending)
            .into_values()
            .filter_map(|slot| slot.upgrade())
            .filter(|s| {
                s.initializing
                    .get()
                    .is_some_and(|group| !self.values().any(|r| Arc::ptr_eq(&r.group, group)))
            })
            .collect()
    }

    pub fn invalidate(&mut self, object: &str) -> Option<Arc<Start>> {
        self.pending.remove(object)?.upgrade()
    }

    pub fn remove(&mut self, object: &str) -> Option<Arc<Run>> {
        self.live.remove(&self.current.remove(object)?)
    }

    pub fn drain(&mut self) -> BTreeMap<String, Arc<Run>> {
        self.pending.clear();
        self.providers.clear();
        std::mem::take(&mut self.current)
            .into_iter()
            .map(|(object, id)| (object, self.live.remove(&id).unwrap()))
            .collect()
    }
}

#[cfg(test)]
#[test]
fn ordered_even_with_equal_or_regressing_wall_time() {
    let now = SystemTime::UNIX_EPOCH.elapsed().unwrap();
    let a = mint(now);
    let b = mint(now);
    let c = mint(now - Duration::from_secs(3));
    assert!(a < b && b < c);
    assert_eq!(c.get_version_num(), 7);
}
