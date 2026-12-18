//! Native-only selection for the installed reader. No page, environment or CLI fallback.
use crate::{
    Authority, Grant, Identity, Local, Read, Reader, Session, Target, catalog::Catalog, facts,
};
use conduit_client::{
    Client,
    request_key::{Credential, Selection},
};
use rustix::fs::{Mode, OFlags, open, openat};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::Read as _,
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
};

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Pin {
    controller: String,
    interface: String,
    client: String,
    program: String,
    socket: PathBuf,
}

impl Pin {
    fn selection(&self, program: &str) -> Result<Selection, Local> {
        if self.program != program
            || !self.socket.is_absolute()
            || [&self.controller, &self.interface, &self.client]
                .iter()
                .any(|s| s.is_empty())
        {
            return Err(Local::Binding);
        }
        Ok(Selection {
            controller: self.controller.clone(),
            interface: self.interface.clone(),
            client: self.client.clone(),
            reference: format!("conduit-reader-{program}"),
        })
    }

    fn read(path: &Path) -> Result<Self, Local> {
        let dir = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mut fd = open("/", dir, Mode::empty()).map_err(|_| Local::Unavailable)?;
        if !path.is_absolute() {
            return Err(Local::Binding);
        }
        for component in path.components().skip(1) {
            let Component::Normal(name) = component else {
                return Err(Local::Binding);
            };
            fd = openat(&fd, name, dir, Mode::empty()).map_err(|_| Local::Unavailable)?;
        }
        let directory = File::from(fd);
        let m = directory.metadata().map_err(|_| Local::Unavailable)?;
        let uid = rustix::process::geteuid().as_raw();
        if m.uid() != uid || m.mode() & 0o077 != 0 {
            return Err(Local::Binding);
        }
        let file = File::from(
            openat(
                &directory,
                "reader.json",
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map_err(|_| Local::Unavailable)?,
        );
        let m = file.metadata().map_err(|_| Local::Unavailable)?;
        if !m.is_file()
            || m.uid() != uid
            || m.mode() & 0o077 != 0
            || m.nlink() != 1
            || m.len() > 4096
        {
            return Err(Local::Binding);
        }
        serde_json::from_reader(file.take(4097)).map_err(|_| Local::Binding)
    }
}

pub(crate) struct Installed {
    directory: PathBuf,
    pin: Pin,
    image: Stamp,
}
#[derive(PartialEq)]
struct Stamp(u64, u64, i64, i64, u64);

fn image() -> Result<(File, Stamp), Local> {
    let path = std::env::current_exe().map_err(|_| Local::Unavailable)?;
    let file = File::from(
        open(
            path,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|_| Local::Unavailable)?,
    );
    let m = file.metadata().map_err(|_| Local::Unavailable)?;
    if !m.is_file()
        || m.mode() & 0o022 != 0
        || (m.uid() != 0 && m.uid() != rustix::process::geteuid().as_raw())
    {
        return Err(Local::Binding);
    }
    Ok((
        file,
        Stamp(m.dev(), m.ino(), m.ctime(), m.ctime_nsec(), m.len()),
    ))
}

impl Reader {
    /// Only the native host supplies the app's private data directory.
    pub fn installed(directory: PathBuf) -> Result<Self, Local> {
        let pin = Pin::read(&directory)?;
        let (mut file, image) = image()?;
        let mut hash = Sha256::new();
        std::io::copy(&mut file, &mut hash).map_err(|_| Local::Unavailable)?;
        let selected = pin.selection(&format!("{:x}", hash.finalize()))?;
        let identity = Identity {
            installation: selected.controller,
            admission: selected.client,
            interface: selected.interface,
        };
        let installed = Installed {
            directory,
            pin,
            image,
        };
        installed.check()?;
        Self::new(Session::pinned(identity.clone(), installed), identity)
    }
}
impl Installed {
    pub fn connect(&self) -> Result<Client, Local> {
        self.check()?;
        let selected = self.pin.selection(&self.pin.program)?;
        let credential =
            Credential::load(&self.directory, &selected).map_err(|_| Local::Unavailable)?;
        Ok(Client::new(&self.pin.socket, credential)?)
    }

    pub fn check(&self) -> Result<(), Local> {
        if image().is_ok_and(|(_, stamp)| stamp == self.image)
            && Pin::read(&self.directory).is_ok_and(|pin| pin == self.pin)
        {
            Ok(())
        } else {
            Err(Local::Binding)
        }
    }
}

fn field(row: &Value, key: &str) -> Result<String, Local> {
    row[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or(Local::Binding)
}

// OPS-036. Contract rows have template=false too, but no lifecycle revision.
pub(crate) fn lifecycle(kind: &str) -> bool {
    matches!(
        kind,
        "Interface" | "Agent" | "Resource" | "Pool" | "Fleet" | "Conduit" | "Machine"
    )
}

// Bootstrap is limited to the two reads on the declared, protected management
// route. Never derive a destination from a name in a page or from a Record.
pub(crate) fn listed(list: &Value, identity: &Identity) -> Result<Vec<Target>, Local> {
    let mut objects = Vec::<Target>::new();
    let mut ids = std::collections::BTreeSet::new();
    let mut names = std::collections::BTreeSet::new();
    for row in list["objects"].as_array().ok_or(Local::Binding)? {
        let kind = field(row, "kind")?;
        if row["template"] != false || !lifecycle(&kind) {
            continue;
        }
        let target = Target {
            kind,
            name: field(row, "name")?,
            id: field(row, "id")?,
            // Keep the observed ID for grant comparisons. Authority::current
            // rejects an empty revision for every destination.
            revision: row["revision"].as_str().unwrap_or_default().into(),
        };
        if !ids.insert(target.id.clone())
            || !names.insert((target.kind.clone(), target.name.clone()))
        {
            return Err(Local::Binding);
        }
        objects.push(target);
    }
    let root = objects
        .iter()
        .find(|o| o.kind == "Interface" && o.name == "root")
        .ok_or(Local::Stale)?;
    if root.id != identity.interface {
        return Err(Local::Binding);
    }
    Ok(objects)
}

pub(crate) fn inventory(
    identity: Identity,
    objects: Vec<Target>,
    inspection: &Value,
) -> Result<Authority, Local> {
    let named = |kind: &str, name: &str| {
        objects
            .iter()
            .find(|o| o.kind == kind && o.name == name)
            .cloned()
    };
    let root = named("Interface", "root").ok_or(Local::Stale)?;
    let management = named("Resource", "management").ok_or(Local::Stale)?;
    let store = named("Resource", "store");
    if root.id != identity.interface || inspection["id"] != root.id {
        return Err(Local::Binding);
    }
    if !root.revision.is_empty() && inspection["revision"] != root.revision {
        return Err(Local::Stale);
    }
    let mut grants = Vec::new();
    for grant in inspection["inventory"]["consumes"]
        .as_array()
        .ok_or(Local::Stale)?
    {
        if grant["state"] != "ready" {
            continue;
        }
        if grant["consumer"]["id"] != identity.interface || grant["consumer"]["kind"] != "Interface"
        {
            return Err(Local::Binding);
        }
        // A grant can outlive visibility of its target in List. Its identity
        // still counts for loss detection, but it cannot supply a revision.
        let endpoint = &grant["target"];
        let target = match objects.iter().find(|o| {
            endpoint["id"] == o.id && endpoint["kind"] == o.kind && endpoint["name"] == o.name
        }) {
            Some(listed) => listed.clone(),
            None => Target {
                kind: field(endpoint, "kind")?,
                name: field(endpoint, "name")?,
                id: field(endpoint, "id")?,
                revision: String::new(),
            },
        };
        if grant["localName"] == "management" && grant["protocol"].is_null() {
            return Err(Local::Stale);
        }
        grants.push(Grant {
            id: field(&grant["conduit"], "id")?,
            local: field(grant, "localName")?,
            consumer: root.id.clone(),
            target,
            open: true,
            protocol: grant["protocol"].as_str().unwrap_or_default().into(),
            operations: facts::operations(&grant["operations"]),
            // An archive pin alone cannot verify a third-party contract.
            contracts_digest: None,
        });
    }
    let authority = Authority {
        identity,
        objects,
        root,
        management,
        store,
        grants,
    };
    authority
        .route(Read::List.operation(), None, Catalog::pinned()?)
        .map_err(|e| if e == Local::Route { Local::Binding } else { e })?;
    authority.check(&authority.identity)?;
    Ok(authority)
}

impl Authority {
    /// Losing a grant or any of its operations invalidates open views and
    /// saved correlations, even if the route has already been reopened.
    pub(crate) fn retains(&self, prior: &Self) -> bool {
        prior.grants.iter().all(|g| {
            self.grants.iter().any(|n| {
                n.id == g.id
                    && n.local == g.local
                    && n.target.id == g.target.id
                    && n.protocol == g.protocol
                    && g.operations.iter().all(|op| n.operations.contains(op))
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn public_selection_must_remain_private_and_unchanged() {
        use std::fs::{self, DirBuilder, OpenOptions, Permissions};
        use std::io::Write;
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
        let base = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("selection-{}", std::process::id()));
        DirBuilder::new().mode(0o700).create(&base).unwrap();
        let file = base.join("reader.json");
        let entry = json!({"controller":"site","client":"app","interface":"root",
                           "program":"image","socket":"/test/socket"});
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&file)
            .unwrap();
        write!(output, "{entry}").unwrap();
        drop(output);
        let mut host = Installed {
            directory: base.clone(),
            pin: Pin::read(&base).unwrap(),
            image: image().unwrap().1,
        };
        assert!(host.check().is_ok());
        host.image.1 ^= 1;
        assert!(host.check().is_err());
        host.image.1 ^= 1;
        host.pin.client = "other".into();
        assert!(host.check().is_err());
        fs::set_permissions(&file, Permissions::from_mode(0o644)).unwrap();
        assert!(matches!(Pin::read(&base), Err(Local::Binding)));
        fs::set_permissions(&file, Permissions::from_mode(0o600)).unwrap();
        fs::set_permissions(&base, Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(Pin::read(&base), Err(Local::Binding)));
        fs::set_permissions(&base, Permissions::from_mode(0o700)).unwrap();
        let link = base.join("alias");
        fs::hard_link(&file, &link).unwrap();
        assert!(matches!(Pin::read(&base), Err(Local::Binding)));
        fs::remove_file(&file).unwrap();
        symlink(&link, &file).unwrap();
        assert!(Pin::read(&base).is_err());
        fs::remove_file(&file).unwrap();
        fs::rename(&link, &file).unwrap();
        symlink(&base, &link).unwrap();
        assert!(Pin::read(&link).is_err());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn independent_installed_selection() {
        let mut pin: Pin = serde_json::from_value(json!({
            "controller":"site", "client":"reader", "interface":"root-id",
            "program":"build", "socket":"/test/socket"
        }))
        .unwrap();
        assert!(pin.selection("changed").is_err());
        assert_eq!(
            pin.selection("build").unwrap().reference,
            "conduit-reader-build"
        );
        pin.socket = "relative".into();
        assert!(pin.selection("build").is_err());
        pin.socket = "/test/socket".into();
        pin.client.clear();
        assert!(pin.selection("build").is_err());
    }
}
