use super::*;

#[derive(Clone)]
struct Store {
    text: String,
    other: bool,
    cursor: String,
    hashes: BTreeMap<String, [u8; 32]>,
    fail: bool,
    commits: usize,
}
impl Default for Store {
    fn default() -> Self {
        Self {
            text: "Go".into(),
            other: false,
            cursor: "C40".into(),
            hashes: BTreeMap::new(),
            fail: false,
            commits: 0,
        }
    }
}
impl Checkpoint for Store {
    fn cursor(&self) -> Option<String> {
        Some(self.cursor.clone())
    }
    fn seen(&self, id: &str) -> Option<[u8; 32]> {
        self.hashes.get(id).copied()
    }
    fn commit(
        &mut self,
        prior: Option<&str>,
        events: &[&Event],
        through: &str,
    ) -> Result<(), Error> {
        assert_eq!(prior, Some(self.cursor.as_str()));
        let mut staged = self.clone();
        for event in events {
            assert!(
                staged
                    .hashes
                    .insert(event.event_id.clone(), event.fingerprint())
                    .is_none()
            );
            if event.change["record"] == "completion" {
                staged.other = true
            } else {
                staged
                    .text
                    .push_str(event.change["record"].as_str().unwrap());
            }
        }
        if self.fail {
            return Err(broken());
        }
        staged.cursor = through.into();
        staged.commits += 1;
        *self = staged;
        Ok(())
    }
}

fn frame(n: u8) -> String {
    let prev = n - 1;
    let change = if n == 42 { "completion" } else { "!" };
    format!(
        "id: C{n}\ndata: {{\"prev\":\"C{prev}\",\"eventId\":\"E{n}\",\"kind\":\"record\",\"change\":{{\"record\":\"{change}\",\"time\":\"then\",\"source\":\"é\"}}}}\n\n"
    )
}
fn deliver(session: &Session, s: &mut Store, bytes: &[u8]) -> Result<usize, Error> {
    let mut parser = sse::Parser::default();
    let mut received = 0;
    for b in bytes {
        if let Some(sse::Frame::Link(prev, page)) = parser.push(*b)? {
            received += page.events.len();
            session.apply(s, Some(&prev), &page, false)?;
        }
    }
    Ok(received)
}
#[test]
fn feed_resume_after_every_byte_and_commit() {
    let reader = Reader::default();
    let frames = (41..=43).map(frame).collect::<String>();
    let oracle = [
        ("Go", false, "C40"),
        ("Go!", false, "C41"),
        ("Go!", true, "C42"),
        ("Go!!", true, "C43"),
    ];
    for cut in 0..=frames.len() {
        let mut s = Store::default();
        let session = reader.take_over();
        let received = deliver(&session, &mut s, &frames.as_bytes()[..cut]).unwrap();
        let prefix = frames.as_bytes()[..cut]
            .windows(2)
            .filter(|b| *b == b"\n\n")
            .count();
        assert_eq!(
            (s.text.as_str(), s.other, s.cursor.as_str()),
            oracle[prefix]
        );
        let next = reader.take_over();
        assert_eq!(
            deliver(&session, &mut s, frame(41).as_bytes()),
            Err(Error::Stale)
        );
        assert_eq!(
            received + deliver(&next, &mut s, frames.as_bytes()).unwrap(),
            prefix + 3
        );
        assert_eq!((s.text.as_str(), s.other, s.cursor.as_str()), oracle[3]);
        assert_eq!(s.commits, 3);
    }
    let mut s = Store::default();
    for n in 41..=43 {
        let session = reader.take_over();
        let bytes = frame(n);
        s.fail = true;
        assert!(deliver(&session, &mut s, bytes.as_bytes()).is_err());
        assert_eq!(s.cursor, format!("C{}", n - 1));
        s.fail = false;
        deliver(&reader.take_over(), &mut s, bytes.as_bytes()).unwrap();
    }
    assert_eq!((s.text.as_str(), s.other, s.cursor.as_str()), oracle[3]);
}

#[test]
fn feed_resume_rejects_gaps_conflicts_and_unknown_kinds() {
    let mut s = Store::default();
    let r = Reader::default().take_over();
    for wire in [
        "id: x\ndata: 3\n\n".into(),
        frame(42),
        frame(41).replace("C40", "wrong"),
        frame(41).replace("record", "unrecognized"),
        frame(41).replace("E41", ""),
        frame(41).replace("id: C41", "id: C40"),
        frame(41).replace("id: C41", "id: C41\nid: C42"),
    ] {
        assert!(deliver(&r, &mut s, wire.as_bytes()).is_err());
        assert_eq!(s.cursor, "C40");
    }
    deliver(&r, &mut s, frame(41).as_bytes()).unwrap();
    assert!(deliver(&r, &mut s, frame(41).replace("!", "?").as_bytes()).is_err());
    assert!(deliver(&r, &mut s, frame(43).as_bytes()).is_err());
    let same = frame(41)
        .replace("id: C41", "id: next")
        .replace("C40", "C41");
    deliver(&r, &mut s, same.as_bytes()).unwrap();
    assert_eq!(s.cursor, "next");
    assert_eq!(s.text, "Go!");
    deliver(
        &r,
        &mut s,
        b": keepalive\r\n\r\nid: last\r\ndata: {\"kind\":\"bookmark\",\"prev\":\"next\"}\r\n\r\n",
    )
    .unwrap();
    assert_eq!(s.cursor, "last");
    assert!(deliver(&r, &mut s, &vec![b'x'; 65537]).is_err());
}

#[test]
fn feed_resume_rejects_invalid_end_frames() {
    let valid = "event: end\ndata: {\"ruleId\":\"IFC-075\",\"cursor\":\"C40\"}\n\n";
    let session = Reader::default().take_over();
    for bad in [
        format!("id: C41\n{valid}"),
        format!("event: gap\n{valid}"),
        valid.replace("IFC-075", "IFC-076"),
        valid.replace("C40", ""),
    ] {
        let mut store = Store::default();
        assert!(deliver(&session, &mut store, bad.as_bytes()).is_err());
        assert_eq!(store.commits, 0);
    }
}

#[test]
fn feed_tail_and_batch_apply_the_same_events() {
    let r = Reader::default().take_over();
    let mut s = Store::default();
    let events = (41..=43)
        .map(|n| Event {
            event_id: format!("E{n}"),
            kind: Kind::Record,
            change: json!({"record":if n==42{"completion"}else{"!"},"time":"then","source":"é"}),
        })
        .collect();
    let page = Page {
        events,
        older: None,
        more: false,
        through: "C43".into(),
        gap: None,
    };
    r.apply(&mut s, Some("C40"), &page, false).unwrap();
    let mut stream = Store::default();
    deliver(
        &r,
        &mut stream,
        (41..=43).map(frame).collect::<String>().as_bytes(),
    )
    .unwrap();
    assert_eq!(
        (s.text.as_str(), s.other, s.cursor.as_str()),
        ("Go!!", true, "C43")
    );
    assert_eq!(s.hashes, stream.hashes);
    r.apply(
        &mut s,
        None,
        &Page {
            through: "C40".into(),
            ..page
        },
        true,
    )
    .unwrap();
    assert_eq!(s.cursor, "C43");
}

#[test]
fn feed_oversize_returns_the_gap_cursor_instead_of_retrying_the_same_page() {
    use crate::transport::{Response, encode};
    let mut headers = hyper::HeaderMap::new();
    headers.insert("content-type", "application/problem+json".parse().unwrap());
    headers.insert("conduit-reason", "unavailable".parse().unwrap());
    headers.insert(
        "conduit-interface",
        encode("root").unwrap().parse().unwrap(),
    );
    let body = json!({"type":"/problems/unavailable","title":"Service unavailable","status":503,
        "detail":"The next visible event exceeds the page size limit.",
        "gap":{"missing":"event","cursor":"C41"},
        "diagnostic":{"ruleId":"IFC-076","level":"error","message":{"text":"Event exceeds page size."}}});
    let response = Response {
        status: 503,
        headers,
        body: body.to_string().into_bytes().into(),
    };
    let wire = Wire::private(
        "history",
        crate::exchange::body(&json!({"fleet":"red"})).unwrap(),
    );
    let reply = response.interpret(&wire, |_| None::<()>).unwrap();
    assert!(matches!(
        Step::problem(reply),
        Ok(Step::Stop(End::Gap { cursor: Some(cursor) })) if cursor == "C41"
    ));

    let mut parser = sse::Parser::default();
    let bytes = b"event: gap\ndata: {\"ruleId\":\"IFC-076\",\"gap\":{\"missing\":\"event\",\"cursor\":\"C41\"}}\n\n";
    for &b in &bytes[..bytes.len() - 1] {
        assert!(parser.push(b).unwrap().is_none());
    }
    assert!(matches!(
        parser.push(b'\n'),
        Ok(Some(sse::Frame::Gap(Some(cursor)))) if cursor == "C41"
    ));
    assert!(gap_cursor(&json!({"missing":"event"})).is_err());
    assert!(gap_cursor(&json!({"missing":"event","cursor":""})).is_err());
    assert_eq!(
        gap_cursor(&json!({"from":"after-cursor","to":"retained-boundary"})),
        Ok(None)
    );
}
