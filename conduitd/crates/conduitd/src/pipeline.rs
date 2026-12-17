//! The writer owns every attempt from the durable write through publication.
//! A consumer can take an Intent apart, but only this module can issue one.
use super::*;
use conduit_controller::RecordFault;

pub struct Writer {
    pub(super) reservations: Reservations,
    pub(super) store: Store,
    // MCH-036: opening an absent store must not advance role evidence.
    pub(super) creation_fence: Option<machine::Fence>,
    pub(super) waiters: BTreeMap<(String, u64), Vec<Weak<ReplyCell>>>,
    pub(super) read_values: BTreeMap<String, zeroize::Zeroizing<String>>,
    // REC-007: the replied-to steps waiting for the next state write.
    pub(super) held_records: VecDeque<RecordFault>,
    pub(super) open_micros: Option<u64>,
    pub(super) unwritten: u64,
    // CLT-003: keep failed cleanup pending even when a later commit changes no clients.
    pub(super) client_files_dirty: bool,
}

impl Writer {
    pub(super) fn new(
        store: Store,
        creation_fence: Option<machine::Fence>,
        open_micros: Option<u64>,
    ) -> Self {
        Writer {
            reservations: Reservations::default(),
            store,
            creation_fence,
            waiters: BTreeMap::new(),
            read_values: BTreeMap::new(),
            held_records: VecDeque::new(),
            open_micros,
            unwritten: 0,
            client_files_dirty: false,
        }
    }
}

pub(super) struct Intent {
    pub(super) permit: Option<Permit>,
    pub(super) descriptor: Value,
    pub(super) secrets: Option<Wiped>,
    pub(super) from_record_fault: bool,
    _issued: (),
}

#[cfg(test)]
impl std::ops::Deref for Intent {
    type Target = Value;
    fn deref(&self) -> &Value {
        &self.descriptor
    }
}

#[derive(Clone, Copy)]
pub(super) enum Publisher<'a> {
    Shell(&'a Shell),
    // Unit tests of cold stores have no executor or live reservations.
    #[cfg(test)]
    Offline,
}

impl Publisher<'_> {
    /// Invariant N, the one commit tail. Every durable state change, by the
    /// Shell or a client writer, runs this under the writer lock after its
    /// durable write: reserve and discharge, publish (the caller's step),
    /// then issue permits, or settle the reservations when publication fails.
    pub(super) fn commit<T>(
        self,
        writer: &mut Writer,
        mut t: Transition,
        from_record_fault: bool,
        publish: impl FnOnce(&mut Writer, &mut Transition) -> Result<(T, Vec<Option<Wiped>>)>,
    ) -> Result<(T, Vec<Intent>)> {
        let reserved = writer.reserve(&t);
        let (result, bindings) = match publish(writer, &mut t) {
            Ok(published) => published,
            Err(error) => {
                match self {
                    Self::Shell(shell) => {
                        // Even a publication failure cannot retract a durable refusal.
                        if !shell.outcome_unknown.is_cancelled() {
                            writer.publish(&t.request_replies);
                        }
                        shell.settle_batch(writer, reserved, Unsent::Publication)?;
                    }
                    #[cfg(test)]
                    Self::Offline => assert!(reserved.is_empty()),
                }
                return Err(error);
            }
        };
        assert_eq!(bindings.len(), t.external_intents.len());
        let intents = t
            .external_intents
            .into_iter()
            .zip(bindings)
            .map(|(descriptor, secrets)| {
                let permit =
                    dispatch_key(&descriptor).and_then(|key| writer.reservations.issue(key));
                Intent {
                    descriptor,
                    secrets,
                    permit,
                    from_record_fault,
                    _issued: (),
                }
            })
            .collect();
        Ok((result, intents))
    }
}

pub(super) fn bindings(writer: &mut Writer, descriptors: &[Value]) -> Result<Vec<Option<Wiped>>> {
    descriptors
        .iter()
        .map(|descriptor| {
            let secrets = if let Some(bindings) = descriptor.get("secretBindings") {
                // The launch's copy of each value is cleared on every exit from here.
                let mut secrets = Wiped::new(bindings.clone());
                let mut used = BTreeSet::new();
                for map in secrets.as_object_mut().unwrap().values_mut() {
                    for value in map.as_object_mut().unwrap().values_mut() {
                        let id = value.as_str().ok_or("missing secret read ID")?;
                        used.insert(id.to_owned());
                        *value = json!(
                            writer
                                .read_values
                                .get(id)
                                .ok_or("secret read value unavailable")?
                                .as_str()
                        );
                    }
                }
                for id in used {
                    writer.read_values.remove(&id);
                }
                Some(secrets)
            } else {
                None
            };

            Ok(secrets)
        })
        .collect()
}

pub(super) fn notices(
    before: &State,
    previous_asks: &BTreeSet<String>,
    state: &State,
    context: &Context,
) -> Result<(Vec<Value>, Vec<Value>)> {
    let mut notifications = conduit_controller::access::tool_list_changes(before, state, context)?;
    for o in before
        .objects
        .iter()
        .filter(|o| o.get("spec").is_none() && (o["kind"] == "Agent" || o["kind"] == "Interface"))
    {
        if !state.objects.iter().any(|n| n["id"] == o["id"])
            || o["kind"] == "Interface"
                && state
                    .objects
                    .iter()
                    .any(|n| n["id"] == o["id"] && n["_clients"] != o["_clients"])
        {
            notifications.push(json!({"consumer":o["id"],"method":"consumer-ended"}));
        }
    }
    // Only committed state starts timers, including asks born in completions.
    let guard_asks = state.guard_asks.values()
            .filter(|ask| !previous_asks.contains(&ask.invocation))
            .filter_map(|ask| {
                let invocation = state.invocations.iter().find(|v| v["id"] == ask.invocation && v["state"] == "in-progress")?;
                Some(json!({"invocation":ask.invocation,"attempt":invocation["attempt"],"startedAt":ask.started_at}))
            }).collect();

    Ok((notifications, guard_asks))
}
