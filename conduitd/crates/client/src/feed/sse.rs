//! A disconnect drops the uncommitted bytes including any partially parsed ID.
use super::*;

pub(super) enum Frame {
    Gap(Option<String>),
    End(String),
    Link(String, Page),
}
#[derive(Default)]
pub(super) struct Parser {
    buffer: Vec<u8>,
    cr: bool,
    pub retry: Option<Duration>,
}
impl Parser {
    pub fn push(&mut self, b: u8) -> Result<Option<Frame>, Error> {
        let cr = std::mem::replace(&mut self.cr, b == b'\r');
        if b == b'\n' && cr {
            return Ok(None);
        }
        if self.buffer.len() >= 65536 {
            return Err(broken());
        }
        self.buffer.push(if b == b'\r' { b'\n' } else { b });
        if self.buffer == b"\n" {
            self.buffer.clear();
            return Ok(None);
        }
        if !self.buffer.ends_with(b"\n\n") {
            return Ok(None);
        }
        let bytes = std::mem::take(&mut self.buffer);
        let mut data = Vec::new();
        let mut id = None;
        let mut event = None;
        for line in std::str::from_utf8(&bytes).map_err(|_| broken())?.lines() {
            let (field, v) = line.split_once(':').unwrap_or((line, ""));
            let value = v.strip_prefix(' ').unwrap_or(v);
            match field {
                "data" => data.push(value),
                "id" if !value.is_empty() && !value.contains('\0') && id.is_none() => {
                    id = Some(value)
                }
                "event" if event.is_none() && matches!(value, "message" | "gap" | "end") => {
                    event = Some(value)
                }
                "retry" => {
                    if let Ok(ms) = value.parse::<u64>() {
                        self.retry = Some(Duration::from_millis(ms))
                    }
                }
                "event" | "id" => return Err(broken()),
                _ => (),
            }
        }
        if data.is_empty() {
            return Ok(None);
        }
        let mut v = strict(data.join("\n").as_bytes()).ok_or_else(broken)?;
        if event == Some("end") {
            if id.is_some() || v["ruleId"] != "IFC-075" {
                return Err(broken());
            }
            let cursor = v["cursor"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(broken)?;
            return Ok(Some(Frame::End(cursor.into())));
        }
        if event == Some("gap") {
            if id.is_some() || v["ruleId"] != "IFC-076" {
                return Err(broken());
            }
            return Ok(Some(Frame::Gap(gap_cursor(&v["gap"])?)));
        }
        let through = id.ok_or_else(broken)?.to_owned();
        let prev = v
            .get_mut("prev")
            .ok_or_else(broken)?
            .take()
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(broken)?
            .to_owned();
        v.as_object_mut().ok_or_else(broken)?.remove("prev");
        let events = if v == json!({"kind":"bookmark"}) {
            vec![]
        } else {
            vec![serde_json::from_value(v).map_err(|_| broken())?]
        };
        Ok(Some(Frame::Link(
            prev,
            Page {
                events,
                through,
                older: None,
                more: false,
                gap: None,
            },
        )))
    }
}
