use super::*;
use crate::{
    Shell,
    client_api::http::{Release, ResponseBody},
};
use axum::{
    body::{Body, Bytes},
    response::Response,
};
use tokio::{
    sync::watch,
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

struct Tail {
    shell: Arc<Shell>,
    who: Principal,
    changes: watch::Receiver<()>,
    end: CancellationToken,
    open: Open,
    remaining: usize,
}

// One pull may fit several complete frames in the existing release
// window. Commit their separate results together, before returning bytes.
// An empty rescan, a hidden event or a lookahead is never a result.
#[derive(Default)]
struct Pull {
    replies: Vec<Reply>,
    frames: String,
    released: Vec<Released>,
}

impl Pull {
    fn push(&mut self, query: &mut Query, mut scan: Scan) -> Result<bool> {
        if !query.stream || scan.delivery.is_err() {
            self.released.extend(scan.released);
            self.replies.push(scan.delivery);
            return Ok(false);
        }
        let page = scan.delivery.as_mut().map_err(|_| UNAVAILABLE)?;
        let through = page["through"].as_str().ok_or(UNAVAILABLE)?.to_owned();
        let event = page["events"][0].is_object();
        let mut data = if event {
            page["events"][0].take()
        } else {
            json!({"kind":"bookmark"})
        };
        data["prev"] = json!(query.after);
        let frame = format!("id: {through}\ndata: {data}\n\n");
        if self.frames.len() + frame.len() > FRAME && !self.frames.is_empty() {
            // Retry from the last complete link on the next pull.
            return Ok(false);
        }
        self.released.extend(scan.released);
        self.replies.push(scan.delivery);
        if frame.len() > FRAME {
            return Ok(false);
        }
        self.frames.push_str(&frame);
        query.after = Some(through);
        Ok(event)
    }
}

impl Tail {
    async fn next(&mut self) -> Result<Pull> {
        let result = self.wait().await;
        let shell = self.shell.clone();
        let data = client_read(&self.who, self.open.query.stream);
        tokio::task::spawn_blocking(move || {
            let pull = result.unwrap_or_else(|why| Pull {
                replies: vec![Err(Problem::new(why))],
                ..Pull::default()
            });
            record_follow(&shell, data, &pull.replies)?;
            Ok(pull)
        })
        .await
        .map_err(|_| UNAVAILABLE)?
    }

    async fn wait(&mut self) -> Result<Pull> {
        let room = self
            .open
            .fence
            .capacity(self.open.query.stream)
            .await?
            .min(self.remaining);
        let timeout = if self.open.query.stream {
            5
        } else {
            self.open.query.wait
        };
        let deadline = Instant::now() + Duration::from_secs(timeout);
        loop {
            // The watch was registered under the writer lock. Mark it seen
            // *before* the scan. Also rescan when a hint never arrives.
            self.changes.borrow_and_update();
            let (shell, who, mut query) = (
                self.shell.clone(),
                self.who.clone(),
                self.open.query.clone(),
            );
            let pull = tokio::task::spawn_blocking(move || -> Result<Option<Pull>> {
                let locked = shell.writer.lock().map_err(|_| UNAVAILABLE)?;
                if !locked.held_records.is_empty() || shell.outcome_unknown.is_cancelled() {
                    return Err(UNAVAILABLE.into());
                }
                let s = locked.store.snapshot()?;
                if s.stop.is_some() {
                    return Err("OPS-037: controller stopping".into());
                }
                let identity = dispatch::identity(&s, &who)?;
                drop(locked);
                let mut pull = Pull::default();
                for _ in 0..room {
                    let scan = query.scan(&s, &shell.context, &identity, None, Utc::now())?;
                    if scan.released.is_empty() {
                        if !pull.replies.is_empty() {
                            break;
                        }
                        if Instant::now() < deadline {
                            return Ok(None);
                        }
                    }
                    // A gap has its own terminal frame and release check.
                    if !pull.replies.is_empty() && scan.delivery.is_err() {
                        break;
                    }
                    if !pull.push(&mut query, scan)? {
                        break;
                    }
                }
                Ok(Some(pull))
            })
            .await
            .map_err(|_| UNAVAILABLE)??;
            if let Some(mut pull) = pull {
                self.open
                    .fence
                    .include(std::mem::take(&mut pull.released))?;
                return Ok(pull);
            }
            tokio::select! {
                _=self.end.cancelled()=>return Err("OPS-037: controller stopping".into()),
                changed=self.changes.changed()=>changed.map_err(|_|UNAVAILABLE)?,
                _=tokio::time::sleep_until(deadline.min(Instant::now()+Duration::from_millis(250)))=>{}
            }
        }
    }

    fn finish(&mut self, detail: &str) -> Option<Bytes> {
        let cursor = self.open.query.after.take()?;
        let data = json!({"ruleId":"IFC-075","cursor":cursor,"detail":detail});
        Some(format!("event: end\ndata: {data}\n\n").into())
    }

    fn gap(&mut self, problem: Problem) -> Option<Bytes> {
        self.open.query.after = None;
        let gap = problem.gap.as_ref()?;
        let (rule, _) = problem.classification();
        let (_, detail) = problem.message.split_once(": ")?;
        let data = json!({"ruleId":rule,"detail":detail,"gap":gap});
        Some(format!("event: gap\ndata: {data}\n\n").into())
    }

    async fn frame(&mut self) -> Option<Bytes> {
        self.open.query.after.as_ref()?;
        if self.remaining == 0 {
            return self.finish("Stream event limit reached. Resume from this cursor.");
        }
        let mut pull = self.next().await.ok()?;
        let count = pull.replies.len();
        let page = match pull.replies.pop()? {
            Ok(page) => page,
            Err(problem) => return self.gap(problem),
        };
        if pull.frames.is_empty() {
            return self
                .finish("The next event exceeds the frame limit. Read history after this cursor.");
        }
        self.open.query.after = Some(page["through"].as_str()?.to_owned());
        if page["events"].as_array()?.is_empty() {
            Some(pull.frames.into())
        } else {
            self.remaining -= count;
            self.open.fence.track(pull.frames.into()).ok()
        }
    }
}

pub(in crate::client_api) async fn respond(
    shell: Arc<Shell>,
    session: &Session,
    changes: watch::Receiver<()>,
    end: CancellationToken,
    release: &Release,
    mut response: Response,
) -> Result<Response> {
    let Some(open) = release.read.as_ref().and_then(reads::Read::follow) else {
        return Ok(response);
    };
    if !response.status().is_success() {
        return Ok(response);
    }
    let mut tail = Tail {
        shell: shell.clone(),
        who: release.who.clone(),
        changes,
        end,
        open: open.clone(),
        remaining: STREAM_LIMIT,
    };
    if open.query.stream {
        // Pull only on demand. There is no producer task or unbounded queue.
        *response.body_mut() =
            Body::from_stream(futures_util::stream::unfold(tail, |mut tail| async move {
                let frame = tail.frame().await?;
                Some((Ok::<_, std::io::Error>(frame), tail))
            }));
        response.headers_mut().insert(
            "content-type",
            axum::http::HeaderValue::from_static("text/event-stream"),
        );
    } else if open.query.wait > 0 {
        let reply = tail.next().await?.replies.pop().ok_or(UNAVAILABLE)?;
        let body = ResponseBody::feed(&shell.context, "/client/history", reply);
        let locked = shell.writer.lock().map_err(|_| UNAVAILABLE)?;
        let state = locked.store.snapshot()?;
        let nonce = session.next_nonce(&state, Utc::now())?;
        let actor = release.who.recheck(&state).is_ok().then_some(&release.who);
        response = body.response(nonce, actor)?;
    }
    Ok(response)
}
