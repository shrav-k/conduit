//! Route delivery and withdrawal, and the lifecycle of each request through
//! its last reply frame. The authenticated start supplies the binding, limits
//! and receiver. None of these can be selected on the request wire.
use super::{Audit, Error, Instance, ReplyLimits, RouteBinding, git, receiver::Credentialer};
use crate::{Shell, runner::Inner};
use axum::body::{Body, Bytes};
use conduit_controller::State;
use hyper::{Request, Response};
use std::sync::{
    Arc, Mutex, Weak,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

type Exchange = (Request<Bytes>, oneshot::Sender<Response<Body>>);
type Receiver = Box<dyn Credentialer>;
pub(crate) struct Delivery {
    pub instance: Instance,
    pub generation: u64,
    pub epoch: u64,
    pub grant: String,
    pub revision: String,
    pub target: String,
    pub target_revision: String,
    pub limits: ReplyLimits,
    pub receiver: Option<Receiver>,
    pub ready: oneshot::Sender<Result<mpsc::Sender<Exchange>, Error>>,
    #[cfg(test)]
    pub(super) peer: super::tests::Peer,
}

#[derive(Default)]
pub(crate) struct Registry(Mutex<Vec<Weak<Route>>>);

pub(super) struct Route {
    pub binding: RouteBinding,
    pub limits: ReplyLimits,
    instance: Instance,
    receiver: Mutex<Option<Receiver>>,
    pub cut: CancellationToken,
    expired: AtomicBool,
    #[cfg(test)]
    pub(super) peer: super::tests::Peer,
}

impl Registry {
    fn attach(&self, route: &Arc<Route>) -> Result<(), Error> {
        let mut routes = self.0.lock().map_err(|_| Error::Unknown)?;
        routes.retain(|r| r.strong_count() > 0);
        if routes.iter().filter_map(Weak::upgrade).any(|r| {
            r.binding.instance == route.binding.instance
                && r.binding.repository.path() == route.binding.repository.path()
                && !r.cut.is_cancelled()
        }) {
            return Err(Error::AmbiguousPath);
        }
        routes.push(Arc::downgrade(route));
        Ok(())
    }

    fn remove_matching(&self, expired: bool, matches: impl Fn(&Route) -> bool) {
        self.0.lock().unwrap().retain(|weak| {
            let Some(route) = weak.upgrade() else {
                return false;
            };
            if !matches(&route) {
                return true;
            }
            let mut receiver = route.receiver.lock().unwrap();
            route.expired.store(expired, Ordering::Release);
            route.cut.cancel();
            receiver.take();
            false
        });
    }

    // Called under the controller writer immediately on durable publication.
    pub(crate) fn committed(&self, state: &State) {
        if state.stop.is_some() {
            self.withdraw_all(false);
            return;
        }
        let mut changed = std::collections::BTreeSet::new();
        for r in self.0.lock().unwrap().iter().filter_map(Weak::upgrade) {
            if !r.matches(state) {
                changed.insert(r.binding.grant.clone());
            }
        }
        for id in changed {
            self.withdraw(&id);
        }
    }

    pub(crate) fn withdraw(&self, grant: &str) {
        self.remove_matching(false, |r| r.binding.grant == grant);
    }

    pub(crate) fn withdraw_all(&self, expired: bool) {
        self.remove_matching(expired, |_| true);
    }
}

impl Route {
    fn matches(&self, state: &State) -> bool {
        let b = &self.binding;
        RouteBinding::resolve(state, &self.instance, b.generation, b.epoch, &b.grant).as_ref()
            == Some(b)
    }

    pub fn withdrawn(&self) -> Error {
        if self.expired.load(Ordering::Acquire) {
            Error::Expired
        } else {
            Error::Denied
        }
    }

    // The writer excludes a committed withdrawal. The receiver lock excludes
    // a pushed withdrawal. Neither lock is held across an async suspension.
    pub fn checked<T>(
        &self,
        owner: &Inner,
        op: &str,
        shape: Result<(), Error>,
        perform: impl FnOnce(
            Option<&dyn Credentialer>,
            &crate::machine::lease::Role,
        ) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let b = &self.binding;
        if shape == Err(Error::Unreadable) {
            return Err(Error::Unreadable);
        }
        owner.git_use(&self.instance, b.generation, b.epoch, |state, role| {
            let receiver = self.receiver.lock().map_err(|_| Error::Unknown)?;
            if self.cut.is_cancelled() || !self.matches(state) {
                return Err(self.withdrawn());
            }
            b.decide(state, op, shape, receiver.is_some())?;
            perform(receiver.as_deref(), role)
        })
    }

    async fn handle(
        &self,
        owner: &Inner,
        shell: &Shell,
        request: Request<Bytes>,
        reply: &mut git::Reply,
    ) -> Result<(), Error> {
        let (op, mut shape) = git::classify(&request, &self.binding);
        if shape.is_ok()
            && (request.body().len() > git::LIMIT
                || request.method() == "GET" && !request.body().is_empty())
        {
            shape = Err(Error::Invalid)
        }
        let audit = Audit::new(shell, &self.binding, op);
        let decision = self.checked(owner, op, shape, |_, _| Ok(()));
        #[cfg(test)]
        self.peer.pause("decision");
        audit.decision(decision)?;
        #[cfg(test)]
        self.peer.pause("record");
        let result = tokio::select! {
            biased;
            _=shell.outcome_unknown.cancelled()=>Err(Error::Unknown),
            _=self.cut.cancelled()=>Err(self.withdrawn()),
            _=tokio::time::sleep(self.limits.total)=>Err(Error::Transport),
            r=git::exchange(self,owner,&audit,op,request,reply)=>r,
        };
        if result != Err(Error::Record) {
            audit.keep(super::Event::End {
                failure: result.as_ref().err().cloned(),
                sent: reply.sent,
            })?;
        }
        result
    }
}

fn bind(owner: &Inner, d: &mut Delivery) -> Result<Arc<Route>, Error> {
    let shell = owner.shell.upgrade().ok_or(Error::Unknown)?;
    owner.git_use(&d.instance, d.generation, d.epoch, |state, _| {
        let binding = RouteBinding::resolve(state, &d.instance, d.generation, d.epoch, &d.grant)
            .ok_or(Error::Denied)?;
        if binding.revision != d.revision
            || binding.target != d.target
            || binding.target_revision != d.target_revision
        {
            return Err(Error::Denied);
        }
        if binding.credential.is_some() {
            let target = super::object(state, &binding.target).ok_or(Error::Unknown)?;
            if !conduit_controller::grants::git_slot(target, &shell.context)
                .map_err(|_| Error::Unknown)?
            {
                return Err(Error::Missing);
            }
        }
        if binding.credential.is_none() && d.receiver.is_some() {
            return Err(Error::Missing);
        }
        let route = Arc::new(Route {
            binding,
            limits: d.limits,
            instance: d.instance.clone(),
            receiver: Mutex::new(d.receiver.take()),
            cut: CancellationToken::new(),
            expired: AtomicBool::new(false),
            #[cfg(test)]
            peer: d.peer.clone(),
        });
        shell.git.attach(&route)?;
        Ok(route)
    })
}

pub(crate) async fn serve(owner: Weak<Inner>, mut deliveries: mpsc::Receiver<Delivery>) {
    while let Some(mut d) = deliveries.recv().await {
        let Some(role) = owner.upgrade() else { break };
        let route = match bind(&role, &mut d) {
            Ok(r) => r,
            Err(e) => {
                let _ = d.ready.send(Err(e));
                continue;
            }
        };
        let (tx, mut rx) = mpsc::channel::<Exchange>(1);
        if d.ready.send(Ok(tx)).is_err() {
            continue;
        }
        let weak = owner.clone();
        tokio::spawn(async move {
            while let Some((req, reply)) = rx.recv().await {
                let Some(role) = weak.upgrade() else { break };
                let Some(shell) = role.shell.upgrade() else {
                    break;
                };
                let mut reply = git::Reply::new(reply);
                let result = route.handle(&role, &shell, req, &mut reply).await;
                reply.finish(result, &route.binding.name);
            }
        });
    }
}
