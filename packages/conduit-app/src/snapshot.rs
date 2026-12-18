//! A single main-window refresh. All follow-up requests use handles issued
//! during this refresh. No page-selected route, history scope or cursor.
use super::*;
use crate::{Control, Input};

const HISTORY: u64 = 3;
const MAX_PAGES: usize = 8;
const MAX_DETAILS: usize = 32;
const MAX_INSPECTIONS: usize = 32;

// A running condition never supplies an Instance ID. Leave this projection
// absent until the installed producer supplies identified runs.
#[derive(Serialize)]
struct Instance {
    id: String,
    object: String,
    state: String,
    cause: Option<String>,
    message: Option<String>,
}

#[derive(Serialize, Default)]
pub(super) struct Snapshot {
    reports: Vec<Report>,
    reference: Option<String>,
    inspected: bool,
    instances: Option<Vec<Instance>>,
}

impl Reader {
    async fn observe(&self, window: &Window, slot: u64, command: Command) -> Result<Report, Local> {
        let mut result = None;
        self.session
            .read(window, slot, command, |report| {
                result = Some(report.clone())
            })
            .await?;
        result.ok_or(Local::Stale)
    }

    async fn sample(&self, command: Command) -> Result<Report, Local> {
        self.observe(&self.main, MAIN, command).await
    }

    async fn history(&self, snapshot: &mut Snapshot) -> Result<(), Local> {
        let window = self.session.open(HISTORY, WindowKind::Records)?;
        let mut command = Command::Records;
        for _ in 0..MAX_PAGES {
            let mut report = self.observe(&window, HISTORY, command).await?;
            let next = match &mut report.outcome {
                Outcome::Succeeded(View::Records { next, .. }) => next.take(),
                _ => None,
            };
            snapshot.reports.push(report);
            let Some(handle) = next else { break };
            command = Command::Next(handle);
        }
        if self.session.active() {
            self.session.close(&window, HISTORY)?;
        }
        Ok(())
    }

    async fn collect(
        &self,
        forms: &[Form],
        actions: &mut Vec<crate::Action>,
    ) -> Result<Snapshot, Local> {
        let mut snapshot = Snapshot::default();
        let mut targets = Vec::new();
        if let Some(list) = forms.iter().find(|f| f.read == Read::List) {
            let listed = self
                .sample(Command::Submit {
                    form: list.handle.clone(),
                    entries: vec![],
                })
                .await?;
            if let Outcome::Succeeded(View::Objects { objects, .. }) = &listed.outcome {
                snapshot.reference = Some(token()?);
                targets.extend(
                    objects
                        .iter()
                        .filter(|o| !o.template && crate::installed::lifecycle(&o.kind))
                        .map(|o| o.selection.clone()),
                );
            }
            snapshot.reports.push(listed);
            if !self.active() {
                return Ok(snapshot);
            }
        }
        match self.sample(Command::Clients).await {
            Ok(report) => snapshot.reports.push(report),
            Err(Local::Route) => (),
            Err(e) => return Err(e),
        }
        if !self.active() {
            return Ok(snapshot);
        }
        let mut gone = std::collections::BTreeSet::new();
        for action in actions.iter().take(MAX_DETAILS) {
            let detail = self.sample(Command::Detail(action.handle.clone())).await?;
            if matches!(detail.outcome, Outcome::Local(Local::ActionGone)) {
                gone.insert(action.id.clone());
            }
            snapshot.reports.push(detail);
            if !self.active() {
                return Ok(snapshot);
            }
        }
        if snapshot.reference.is_some()
            && let Some(form) = forms.iter().find(|f| f.read == Read::Inspect)
        {
            let Control::Object(fields) = &form.root.control else {
                return Err(Local::Schema);
            };
            let field = fields
                .iter()
                .find(|f| matches!(f.control, Control::Selection))
                .ok_or(Local::Schema)?
                .handle;
            snapshot.inspected = targets.len() <= MAX_INSPECTIONS;
            for target in targets.into_iter().take(MAX_INSPECTIONS) {
                let Some(handle) = target else {
                    snapshot.inspected = false;
                    continue;
                };
                let command = Command::Submit {
                    form: form.handle.clone(),
                    entries: vec![Entry {
                        field,
                        value: Input::Selection(handle),
                    }],
                };
                let report = match self.sample(command).await {
                    Ok(report) => report,
                    Err(Local::Route) => {
                        snapshot.inspected = false;
                        continue;
                    }
                    Err(err) => return Err(err),
                };
                snapshot.inspected &= matches!(
                    report.outcome,
                    Outcome::Succeeded(View::Inspection {
                        unresolved: Some(_),
                        ..
                    })
                );
                snapshot.reports.push(report);
                if !self.active() {
                    return Ok(snapshot);
                }
            }
        }
        actions.retain(|action| !gone.contains(&action.id));
        for report in &mut snapshot.reports {
            if let Outcome::Succeeded(
                View::Objects {
                    pending, delays, ..
                }
                | View::Inspection {
                    pending, delays, ..
                },
            ) = &mut report.outcome
            {
                pending.retain(|d| !gone.contains(&d.id));
                delays.retain(|d| !gone.contains(&d.id));
            }
        }
        self.history(&mut snapshot).await?;
        Ok(snapshot)
    }

    pub(super) async fn refresh(
        &self,
        request: Refresh,
        reply: impl FnOnce(Value),
    ) -> Result<(), Local> {
        let generation = token()?;
        {
            let mut state = self.state()?;
            if !state.active {
                return Err(Local::Binding);
            }
            state.generation.clone_from(&generation);
            state.forms.clear();
            state.anchor = None;
            state.listed = false;
        }
        self.session.renew(&self.main, MAIN)?;
        let mut report = self.sample(Command::Inbox).await?;
        let mut forms = Vec::new();
        let mut missing = Vec::new();
        let mut snapshot = None;
        let mut incomplete = None;
        if matches!(report.outcome, Outcome::Succeeded(View::Inbox(_)))
            && let Err(outcome) = self.session.discover().await
        {
            if outcome.cuts_access() {
                report.outcome = outcome;
                report.invocation = None;
            } else {
                incomplete = Some(Report {
                    outcome,
                    invocation: None,
                    ..report.clone()
                });
            }
        }
        if let Outcome::Succeeded(View::Inbox(actions)) = &mut report.outcome {
            for read in [
                Read::List,
                Read::Inspect,
                Read::StoreSize,
                Read::Issues,
                Read::Issue,
            ] {
                match self.session.form(&self.main, MAIN, read) {
                    Ok(form) => forms.push(form),
                    Err(reason) => missing.push(Missing { read, reason }),
                }
            }
            if request.snapshot {
                let mut data = self.collect(&forms, actions).await?;
                if let Some(cut) = data.reports.pop_if(|r| r.outcome.cuts_access()) {
                    report = cut;
                } else {
                    data.reports.extend(incomplete);
                    snapshot = Some(data);
                }
            }
        }
        if report.outcome.cuts_access() {
            self.invalidate()?;
            reply(
                serde_json::to_value(Page::Dashboard {
                    generation: &generation,
                    forms: vec![],
                    missing: vec![],
                    snapshot: None,
                    checks: vec![],
                    report: &report,
                })
                .map_err(|_| Local::Schema)?,
            );
            return Ok(());
        }
        let checks = self.session.checks(&self.main)?;
        report.needs_checking = checks.len();
        self.session.publish(|| {
            let mut state = self.state()?;
            state.verify(&generation)?;
            state.forms = forms.iter().map(|f| (f.handle.clone(), f.read)).collect();
            if let Some(reference) = snapshot.as_ref().and_then(|s| s.reference.clone()) {
                state.anchor = Some(Anchor {
                    reference,
                    invocation: None,
                });
                state.listed = true;
            }
            reply(
                serde_json::to_value(Page::Dashboard {
                    generation: &generation,
                    forms,
                    missing,
                    snapshot,
                    checks,
                    report: &report,
                })
                .map_err(|_| Local::Schema)?,
            );
            Ok(())
        })
    }
}
