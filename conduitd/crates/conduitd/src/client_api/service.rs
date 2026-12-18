//! Owner-only HTTP service. Commit and schedule on a blocking worker even if
//! the HTTP reader disappears. No controller lock travels across an await.
use super::http::{Release, ResponseBody};
use super::*;
use crate::{Executor, Shell, server::ServingExecutor};
use axum::{Router, body::Body, extract::ConnectInfo, http::Request as Frame, response::Response};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

pub(crate) fn bind(shell: &Shell) -> Result<Option<ClientSocket>> {
    let mut locked = shell
        .writer
        .lock()
        .map_err(|_| "ACC-037: writer unavailable")?;
    let writer = Writer::new(&mut locked, Publisher::Shell(shell));
    match &writer.store.snapshot()?.trust {
        Trust::Active(_) => writer.bind_clients().map(Some),
        Trust::Founding { .. } => {
            Err("CNF-002: complete initialization at the console before serving".into())
        }
        Trust::Empty => Ok(None),
    }
}

struct Committed {
    response: Response,
    changes: watch::Receiver<()>,
}

// The worker owns the guard. A client Writer only borrows it, just as
// it borrows the locked store when no executor is attached.
struct RequestLock<'a> {
    shell: &'a Shell,
    guard: Option<std::sync::MutexGuard<'a, crate::Writer>>,
}

impl ServiceLock for RequestLock<'_> {
    fn held(&self) -> &crate::Writer {
        self.guard.as_deref().expect("writer held")
    }
    fn held_mut(&mut self) -> &mut crate::Writer {
        self.guard.as_deref_mut().expect("writer held")
    }
    fn release(&mut self) {
        drop(self.guard.take());
    }
    fn reacquire(&mut self) -> Result<()> {
        let guard = self.shell.writer.lock();
        let poisoned = guard.is_err();
        let locked = self
            .guard
            .insert(guard.unwrap_or_else(std::sync::PoisonError::into_inner));
        if poisoned || !locked.held_records.is_empty() || self.shell.outcome_unknown.is_cancelled()
        {
            return Err("REC-007: restore recording before serving clients".into());
        }
        Ok(())
    }
}

fn execute(
    shell: Arc<Shell>,
    executor: Arc<ServingExecutor>,
    session: Session,
    parts: axum::http::request::Parts,
    body: p256::elliptic_curve::zeroize::Zeroizing<Vec<u8>>,
) -> Result<Committed> {
    let mut intents = vec![];
    let locked = shell
        .writer
        .lock()
        .map_err(|_| "ACC-037: writer unavailable")?;
    if !locked.held_records.is_empty() || shell.outcome_unknown.is_cancelled() {
        return Err("REC-007: restore recording before serving clients".into());
    }
    let mut lock = RequestLock {
        shell: &shell,
        guard: Some(locked),
    };
    let mut writer = Writer {
        locked: Lock::Serving {
            guard: &mut lock,
            executor: executor.as_ref(),
        },
        publisher: Publisher::Shell(&shell),
        notifications: vec![],
        asks: vec![],
    };
    let response = session.request(
        &mut writer,
        &shell.context,
        &parts,
        &body,
        Utc::now(),
        Some(&mut intents),
    );
    drop(body);
    let Writer {
        notifications,
        asks,
        ..
    } = writer;
    let mut locked = lock
        .guard
        .expect("the request returned with the writer guard");
    if let Err(error) = locked.store.snapshot() {
        shell.outcome_unknown.cancel();
        shell.settle_batch(
            &mut locked,
            intents
                .iter()
                .filter_map(|i| i.permit.as_ref().map(|p| p.key().clone())),
            crate::Unsent::Publication,
        )?;
        return Err(error);
    }
    let changes = locked.store.publications.subscribe();
    // After this commit the controller owns the work, on every exit below,
    // private delivery included. The worker takes the writer lock only after
    // this request releases it. The reader owns only the right to wait for a
    // result, including during a lost initial reply.
    drive(&shell, &executor, intents, notifications, asks);
    if let Ok(response) = &response
        && let Some(once) = response.extensions().get::<private::Once>()
    {
        let mut job = once.take()?;
        let mut read = response
            .extensions()
            .get::<Release>()
            .cloned()
            .ok_or("SEC-016: missing private reader")?;
        read.read = Some(job.delivery()?);
        let call = job.committed(&locked.store, &shell.context, Arc::downgrade(&shell))?;
        drop(locked);
        let target = call.resource["id"]
            .as_str()
            .ok_or("SEC-007: missing private target")?
            .to_owned();
        let execution = executor.private_dispatch(call);
        let holders = executor.private_holders(&target);
        let mut locked = shell
            .writer
            .lock()
            .map_err(|_| "REC-007: writer unavailable")?;
        let now = Utc::now();
        let body = job.finish(
            &mut Writer::new(&mut locked, Publisher::Shell(&shell)),
            &shell.context,
            execution,
            holders,
            now,
        )?;
        let nonce = session.next_nonce(locked.store.snapshot()?.as_ref(), now)?;
        let mut response = body.response(nonce, Some(&read.who))?;
        // Only a successful delivery contains private bytes. A partial
        // or lost completion returns the closed OPS-027 problem.
        if !response.status().is_success() {
            read.read = None;
        }
        response.extensions_mut().insert(read);
        return Ok(Committed { response, changes });
    }
    drop(locked);
    Ok(Committed {
        response: response?,
        changes,
    })
}

// Hand committed work and its permits to one blocking worker. Its own exit
// settles any permit it did not deliver (CON-041).
fn drive(
    shell: &Arc<Shell>,
    executor: &Arc<ServingExecutor>,
    intents: Vec<Intent>,
    notifications: Vec<Value>,
    asks: Vec<Value>,
) {
    if notifications.is_empty() && asks.is_empty() && intents.is_empty() {
        return;
    }
    let (shell, executor) = (shell.clone(), executor.clone());
    tokio::task::spawn_blocking(move || {
        if let Err(error) =
            shell.drive_committed(intents, notifications, asks, false, executor.as_ref())
        {
            eprintln!("conduit: committed client work stopped before delivery: {error}");
        }
    });
}

fn resume(
    shell: &Shell,
    session: &Session,
    mut release: Release,
) -> Result<Option<(Response, Release)>> {
    let mut locked = shell
        .writer
        .lock()
        .map_err(|_| "ACC-037: writer unavailable")?;
    let writer = &mut Writer::new(&mut locked, Publisher::Shell(shell));
    let now = Utc::now();
    let action = release
        .waiting
        .as_ref()
        .ok_or("IFC-072: no attached wait")?;
    let input = json!({"taskId":release.task_id,"action":action});
    let body = match writer.poll_task(&shell.context, &release.who, &input, now) {
        Ok(view) => {
            let state = writer.store.snapshot()?;
            let v = state
                .invocations
                .iter()
                .find(|v| v["id"] == view.invocation)
                .ok_or("IFC-072: missing task")?;
            let revision = writer.store.turns.revision(v, now);
            if view.pending
                && if action == "wait" {
                    view.body["state"] == "pending"
                } else {
                    release.revision.as_ref() == Some(&revision)
                }
            {
                return Ok(None);
            }
            release.revision = Some(revision);
            ResponseBody::task(view)
        }
        Err(why) => ResponseBody::problem(&shell.context, "/client/task", &why),
    };
    let state = writer.store.snapshot()?;
    let nonce = session.next_nonce(&state, now)?;
    let actor = release.who.recheck(&state).is_ok().then_some(&release.who);
    Ok(Some((body.response(nonce, actor)?, release)))
}

async fn serve_request(
    shell: Arc<Shell>,
    executor: Arc<ServingExecutor>,
    session: Session,
    req: Frame<Body>,
    end: CancellationToken,
) -> Result<Response> {
    let (parts, body) = req.into_parts();
    use futures_util::StreamExt;
    use p256::elliptic_curve::zeroize::{Zeroize, Zeroizing};
    let mut bytes = Zeroizing::new(Vec::with_capacity(http::LIMIT));
    let mut stream = body.into_data_stream();
    while let Some(chunk) = stream.next().await {
        match chunk {
            Ok(chunk) if chunk.len() <= http::LIMIT - bytes.len() => {
                bytes.extend_from_slice(&chunk)
            }
            _ => {
                bytes.zeroize();
                bytes.push(0); // Bounded decoder returns the unreadable-body problem.
                break;
            }
        }
    }
    let (owner, caller) = (shell.clone(), session.clone());
    let mut reply =
        tokio::task::spawn_blocking(move || execute(owner, executor, caller, parts, bytes))
            .await
            .map_err(|_| "REC-007: request worker stopped")??;
    if let Some(mut release) = reply.response.extensions().get::<Release>().cloned() {
        if release.waiting.is_some() {
            loop {
                tokio::select! {
                    _=end.cancelled()=>{},
                    changed=reply.changes.changed()=>changed.map_err(|_|"OPS-037: controller stopped")?,
                    _=tokio::time::sleep(std::time::Duration::from_millis(250))=>{}
                }
                let (owner, caller, read) = (shell.clone(), session.clone(), release.clone());
                if let Some((response, current)) =
                    tokio::task::spawn_blocking(move || resume(&owner, &caller, read))
                        .await
                        .map_err(|_| "REC-007: wait worker stopped")??
                {
                    release = current;
                    reply.response = response;
                    break;
                }
                if end.is_cancelled() {
                    return Err("OPS-037: controller is stopping".into());
                }
            }
        }
        reply.response = feed::respond(
            shell.clone(),
            &session,
            reply.changes,
            end,
            &release,
            reply.response,
        )
        .await?;
        // A feed gap can disclose a visible event and its resume cursor on 503.
        let feed_gap = reply.response.status() == 503
            && release
                .read
                .as_ref()
                .and_then(reads::Read::follow)
                .is_some();
        if reply.response.status().is_success() || feed_gap {
            session.protect(&shell, release)?;
        }
    }
    Ok(reply.response)
}

pub(super) fn failure(ctx: &conduit_controller::Context, path: &str, why: &str) -> Response {
    // No authority or new nonce can be established when the writer fails.
    ResponseBody::problem(ctx, path, why)
        .response(String::new(), None)
        .expect("fixed service diagnostics and headers fit the bounded response")
}

pub(crate) async fn serve(
    socket: ClientSocket,
    shell: Arc<Shell>,
    executor: Arc<ServingExecutor>,
    end: CancellationToken,
) -> Result<()> {
    let stop = end.clone();
    let app = Router::new().fallback(
        move |ConnectInfo(session): ConnectInfo<Session>, req: Frame<Body>| {
            let (shell, executor, end) = (shell.clone(), executor.clone(), end.clone());
            async move {
                let path = req.uri().path().to_owned();
                match serve_request(shell.clone(), executor, session.clone(), req, end).await {
                    Ok(response) => response,
                    Err(message) if message.starts_with("IFC-061:") => {
                        // Suppress every byte, including the HTTP status line.
                        session.close();
                        Response::new(Body::empty())
                    }
                    Err(why) => failure(&shell.context, &path, &why),
                }
            }
        },
    );
    axum::serve(socket, app.into_make_service_with_connect_info::<Session>())
        .with_graceful_shutdown(stop.cancelled_owned())
        .await
        .map_err(|_| "IFC-061: client listener stopped".into())
}
