//! Only trusted Rust supplies the client selection, the current authorized inventory
//! and actual window identity. None of these types deserialize page data.
use crate::{Local, Read, catalog::Catalog};
use conduit_client::operation::Name;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Identity {
    pub installation: String,
    pub admission: String,
    pub interface: String,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Target {
    pub kind: String,
    pub name: String,
    pub id: String,
    pub revision: String,
}

#[derive(Clone)]
pub struct Grant {
    pub id: String,
    pub local: String,
    pub consumer: String,
    pub target: Target,
    pub open: bool,
    pub protocol: String,
    pub operations: Vec<String>,
    /// Reviewed SHA-256 of the installed Operation source, independently checked
    /// against the target's package pin by the native reader. Never an archive hash.
    pub contracts_digest: Option<String>,
}

#[derive(Clone)]
pub struct Authority {
    pub identity: Identity,
    pub root: Target,
    pub management: Target,
    pub store: Option<Target>,
    pub objects: Vec<Target>,
    pub grants: Vec<Grant>,
}

fn unique<T>(mut items: impl Iterator<Item = T>) -> Result<T, Local> {
    let single = items.next().ok_or(Local::Route)?;
    if items.next().is_some() {
        return Err(Local::Route);
    }
    Ok(single)
}

pub(crate) enum Destination<'a> {
    Object(&'a Target),
    ResourcePackage(&'a str),
}

impl Authority {
    pub(crate) fn current(&self, target: &Target) -> Result<(), Local> {
        if target.id.is_empty()
            || target.revision.is_empty()
            || target.name.parse::<Name>().is_err()
        {
            return Err(Local::Stale);
        }
        let mut matches = self
            .objects
            .iter()
            .filter(|t| t.id == target.id || (t.kind == target.kind && t.name == target.name));
        if matches.next() != Some(target) || matches.next().is_some() {
            return Err(Local::Stale);
        }
        Ok(())
    }

    pub(crate) fn check(&self, identity: &Identity) -> Result<(), Local> {
        if &self.identity != identity
            || identity.installation.is_empty()
            || identity.admission.is_empty()
            || self.root.id != identity.interface
            || self.root.kind != "Interface"
            || self.root.name != "root"
            || self.management.kind != "Resource"
            || self.management.name != "management"
        {
            return Err(Local::Binding);
        }
        self.current(&self.root)?;
        self.current(&self.management)
    }

    // The page's read commands select a destination before checking the actual grant.
    pub(crate) fn route(
        &self,
        op: &str,
        selection: Option<&Selected>,
        catalog: &Catalog,
    ) -> Result<&Grant, Local> {
        let read = Read::from_operation(op).ok();
        if read.is_none() && op != crate::client::CLIENTS {
            return Err(Local::Withheld);
        }
        let destination = match read {
            Some(Read::Issues | Read::Issue) => {
                Destination::ResourcePackage(&catalog.tracker_digest)
            }
            Some(Read::StoreSize) => Destination::Object(
                self.store
                    .as_ref()
                    .filter(|t| t.name == "store" && t.kind == "Resource")
                    .ok_or(Local::Route)?,
            ),
            Some(Read::Inspect) => {
                let selected = selection.ok_or(Local::Stale)?;
                self.current(&selected.target)?;
                match selected.target.kind.as_str() {
                    "Resource" | "Agent" => {
                        let (kind, id) = selected.owner.as_ref().ok_or(Local::Route)?;
                        let expected = if selected.target.kind == "Agent" {
                            "Fleet"
                        } else {
                            "Pool"
                        };
                        Destination::Object(unique(
                            self.objects
                                .iter()
                                .filter(|o| o.kind == expected && o.kind == *kind && o.id == *id),
                        )?)
                    }
                    _ => Destination::Object(&self.management),
                }
            }
            _ => Destination::Object(&self.management),
        };
        self.grant(op, destination, catalog)
    }

    // An admission carries the Interface's grants, independent of the commands
    // offered by a window. A matching grant alone never makes a page form.
    pub(crate) fn grant(
        &self,
        op: &str,
        destination: Destination<'_>,
        catalog: &Catalog,
    ) -> Result<&Grant, Local> {
        let management = matches!(destination, Destination::Object(t) if t == &self.management);
        let grant = unique(self.grants.iter().filter(|grant| {
            grant.open
                && grant.protocol == "mcp"
                && grant.consumer == self.identity.interface
                && grant.operations.iter().any(|s| s == op)
                && match destination {
                    Destination::Object(t) => {
                        &grant.target == t && (!management || grant.local == "management")
                    }
                    Destination::ResourcePackage(digest) => {
                        grant.target.kind == "Resource"
                            && grant.contracts_digest.as_deref() == Some(digest)
                    }
                }
        }))?;
        if (management && !catalog.management.iter().any(|s| s == op))
            || grant.local.parse::<Name>().is_err()
            || grant.id.is_empty()
            || self
                .grants
                .iter()
                .filter(|g| g.open && (g.id == grant.id || g.local == grant.local))
                .count()
                != 1
            || grant.operations.iter().filter(|s| *s == op).count() != 1
        {
            return Err(Local::Route);
        }
        self.current(&grant.target)?;
        Ok(grant)
    }
}

pub(crate) struct Selected {
    pub target: Target,
    pub owner: Option<(String, String)>,
}

#[derive(Clone, Eq, Ord, PartialOrd, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Handle(String);

impl Handle {
    pub(crate) fn fresh() -> Result<Self, Local> {
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).map_err(|_| Local::Unavailable)?;
        Ok(Self(format!("{:032x}", u128::from_be_bytes(bytes))))
    }
}

#[derive(Eq, PartialEq, Clone, Copy)]
pub enum WindowKind {
    Main,
    Records,
}

/// Retained by the native host. The window ID comes from the invoking window.
pub struct Window {
    pub(crate) actual: u64,
    pub(crate) generation: Handle,
}

pub(crate) struct Partition {
    pub kind: WindowKind,
    pub generation: Handle,
    pub sequence: u64,
    pub forms: BTreeMap<Handle, Read>,
    pub actions: BTreeMap<Handle, String>,
    pub selections: BTreeMap<Handle, Selected>,
    pub next: Option<(Handle, conduit_client::exchange::Export)>,
    pub gap: bool,
}

impl Partition {
    pub fn new(kind: WindowKind, generation: Handle) -> Self {
        Self {
            kind,
            generation,
            sequence: 0,
            forms: BTreeMap::new(),
            actions: BTreeMap::new(),
            selections: BTreeMap::new(),
            next: None,
            gap: false,
        }
    }
}
