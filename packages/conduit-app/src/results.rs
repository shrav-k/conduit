use crate::{Handle, Identity, View};
use conduit_client::{Error, Observation, Problem, Reply};
use serde::{Serialize, Serializer};
use serde_json::Value;

/// No request text, server payload, provider error or correlation is printable here.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Local {
    Unavailable,
    Replaced,
    Unread,
    Withheld,
    Route,
    Schema,
    Input,
    Stale,
    ActionGone,
    Binding,
    Uncertain,
    UnreadMismatch,
    UncertainMismatch,
}

impl Local {
    pub(crate) fn uncertain(self) -> bool {
        matches!(self, Self::Uncertain | Self::UncertainMismatch)
    }

    pub fn explanation(self) -> (&'static str, &'static str) {
        match self {
            Self::Unavailable => (
                "IFC-061",
                "Local access is unavailable. Check the private connection and request provider.",
            ),
            Self::Replaced => (
                "IFC-061",
                "The private socket changed. No request was sent. Verify the installation and reconnect.",
            ),
            Self::Unread => (
                "IFC-067",
                "The read reply was lost or invalid. No effect needs checking. Read again.",
            ),
            Self::UnreadMismatch => (
                "IFC-062",
                "The reply did not confirm the selected Interface. The client discarded it. Read again.",
            ),
            Self::UncertainMismatch => (
                "IFC-062",
                "The reply did not confirm the selected Interface. The client discarded it. Check the original request without repeating it.",
            ),
            Self::Withheld => (
                "IFC-033",
                "Withheld locally. This operation has no approved ordinary read view.",
            ),
            Self::Route => (
                "IFC-064",
                "Withheld locally. No single verified open Conduit lists this read for the selected target.",
            ),
            Self::Schema => (
                "IFC-033",
                "Withheld locally. The pinned schemas cannot produce a supported form.",
            ),
            Self::Input => (
                "IFC-065",
                "Withheld locally. Check the fields against the read form and remove extra inputs.",
            ),
            Self::Stale => (
                "LIF-031",
                "Withheld locally. Refresh the selection and its identity and revision.",
            ),
            Self::ActionGone => (
                "PND-009",
                "This action is no longer available for review. Its outcome is unknown. Refresh the inbox.",
            ),
            Self::Binding => (
                "IFC-062",
                "Withheld locally. The active admission, Interface or window no longer matches this view.",
            ),
            Self::Uncertain => (
                "IFC-080",
                "The reply was lost or invalid after a possible send. Check the original request without repeating it.",
            ),
        }
    }
}

impl Serialize for Local {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (rule, detail) = self.explanation();
        #[derive(Clone, Serialize)]
        struct Reason {
            kind: &'static str,
            rule: &'static str,
            detail: &'static str,
        }
        let kind = match self {
            Self::ActionGone => "action-unavailable",
            Self::Unavailable => "local-unavailable",
            Self::Replaced => "replaced",
            Self::Unread | Self::UnreadMismatch => "unread",
            Self::Uncertain | Self::UncertainMismatch => "uncertain",
            _ => "withheld-locally",
        };
        Reason { kind, rule, detail }.serialize(serializer)
    }
}

impl From<Error> for Local {
    fn from(error: Error) -> Self {
        match error {
            Error::Unread { check: "IFC-062" } => Self::UnreadMismatch,
            Error::Uncertain {
                check: "IFC-062", ..
            } => Self::UncertainMismatch,
            Error::Uncertain { .. } | Error::JoinUncertain => Self::Uncertain,
            Error::Input { .. } => Self::Input,
            Error::Replaced { .. } => Self::Replaced,
            Error::Unread { .. } => Self::Unread,
            Error::Stale => Self::Stale,
            Error::Confirmation(_) => Self::Withheld,
            Error::Unavailable { .. } | Error::Proof(_) | Error::Challenge { .. } => {
                Self::Unavailable
            }
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub actor: Identity,
    pub invocation: Option<String>,
    pub outcome: Outcome,
    pub needs_checking: usize,
    pub check: Option<Handle>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "kebab-case", tag = "state", content = "result")]
pub enum Outcome {
    Succeeded(View),
    Accepted {
        #[serde(rename = "taskId")]
        task_id: String,
    },
    Invalid(Diagnostic),
    Unauthenticated(Diagnostic),
    Frozen(Diagnostic),
    Paused(Diagnostic),
    Refused(Diagnostic),
    Conflict(Diagnostic),
    Unavailable(Diagnostic),
    Failed(Diagnostic),
    Unknown(Diagnostic),
    Local(Local),
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostic {
    pub status: u16,
    #[serde(rename = "type")]
    pub kind: String,
    pub title: String,
    pub rule: String,
    pub tier: Option<u64>,
    pub detail: String,
    pub retry_after: Option<u64>,
}

pub(crate) fn rule(value: &Value) -> Option<String> {
    let rule = value.as_str()?;
    let (family, n) = rule.split_once('-')?;
    ((2..=8).contains(&family.len())
        && family.bytes().all(|c| c.is_ascii_uppercase())
        && n.len() == 3
        && n.bytes().all(|c| c.is_ascii_digit()))
    .then(|| rule.to_owned())
}

fn rate_detail(diagnostic: &Value) -> Option<String> {
    use conduit_client::operation::{Name, Qualified, Time};
    let rate = diagnostic.pointer("/properties/rate")?;
    let local = rate["conduit"].as_str()?.parse::<Name>().ok()?;
    let op = rate["operation"].as_str()?.parse::<Qualified>().ok()?;
    let (_, name) = op.as_str().split_once('#')?;
    let reset = rate["reset"].as_str()?.parse::<Time>().ok()?;
    let count = rate["window"]["calls"].as_u64()?;
    let per = rate["window"]["per"].as_str()?;
    let digits = per.strip_suffix(['s', 'm', 'h', 'd'])?;
    if digits.parse::<u64>().ok()? == 0 || !digits.bytes().all(|n| n.is_ascii_digit()) {
        return None;
    }
    Some(format!(
        "The {} Conduit has used its {count} {name} calls in {per}. The window resets at {}.",
        local.as_str(),
        reset.as_str()
    ))
}

impl Diagnostic {
    // No echoed inputs, recursive diagnostic properties, restriction arguments or
    // arbitrary extensions. Release only the reviewed public wording for this rule.
    pub(crate) fn project(
        status: u16,
        kind: &str,
        title: &str,
        detail: &str,
        diagnostic: &Value,
        retry: Option<&str>,
    ) -> Result<Self, Local> {
        let rule = rule(&diagnostic["ruleId"]).ok_or(Local::Uncertain)?;
        let expected = match (status, kind) {
            (400, "/problems/invalid") => "Invalid request",
            (401 | 403, "/problems/refused") => "Request refused",
            (409, "/problems/conflict") => "Request conflict",
            (502, "/problems/failed") => "Operation failed",
            (502, "/problems/unknown") => "Outcome unknown",
            (503, "/problems/unavailable") => "Service unavailable",
            _ => return Err(Local::Uncertain),
        };
        if title != expected {
            return Err(Local::Uncertain);
        }
        let rate = rate_detail(diagnostic);
        let approved = match rule.as_str() {
            "PROTO-007" => rate.as_deref().unwrap_or_default(),
            "IFC-067" => "The request body is unreadable. Send one valid JSON object.",
            "IFC-032" => {
                "No object was established. Obtain a connection nonce and present fresh client proof."
            }
            "CLT-004" => {
                "This client is frozen. Keep its key. Another active client of this Interface or root can thaw it with the required signature."
            }
            "CNF-006" => {
                "This admission is paused pending root's review. Only root can resume it with resume-approval.v1."
            }
            "REC-008" => {
                "Only an active root client may request a full export. Request a scoped export, or use an active root client."
            }
            "IFC-016" => {
                "Task access requires the original Interface and open Conduit. Continue from an active client of the initiating Interface. No other Interface can."
            }
            "ACC-001" => {
                "No open Conduit from the caller to the named target lists this operation. The original grant must still be open."
            }
            "IFC-073" => {
                "Another client took over this input. Get fresh request state before replying."
            }
            "OPS-032" => {
                "This invocation is still in progress. Look up the original request to check its result."
            }
            "ACC-037" => {
                "The controller could not read admission state. Restore access to that state before trying again."
            }
            "OPS-003" => {
                "The implementation confirmed failure before any effect. Check its availability before requesting a new attempt."
            }
            "REC-007" => {
                "The invocation was dispatched but its end could not be recorded. Check its status before deciding whether to act."
            }
            _ => "",
        };
        let detail = if !approved.is_empty() && approved == detail {
            approved
        } else {
            "Withheld locally. The diagnostic text has no approved display for this rule."
        };
        Ok(Self {
            status,
            kind: kind.into(),
            title: title.into(),
            rule,
            detail: detail.into(),
            tier: diagnostic
                .pointer("/properties/refusal/tier")
                .and_then(Value::as_u64)
                .filter(|n| matches!(n, 1 | 2)),
            retry_after: retry.and_then(|s| s.parse().ok()),
        })
    }

    fn from_problem(p: Problem) -> Result<Self, Local> {
        Self::project(
            p.status,
            &p.kind,
            &p.title,
            &p.detail,
            p.diagnostic().value(),
            p.retry_after.as_deref(),
        )
    }
}

impl Outcome {
    pub(crate) fn cuts_access(&self) -> bool {
        matches!(
            self,
            Self::Frozen(_)
                | Self::Paused(_)
                | Self::Unauthenticated(_)
                | Self::Local(Local::Binding | Local::Replaced)
                | Self::Refused(_)
        )
    }
}

pub(crate) struct Received<T> {
    pub invocation: Option<String>,
    pub result: Result<T, Outcome>,
}

pub(crate) fn receive<T, U>(
    actor: &Identity,
    reply: Reply<T>,
    project: impl FnOnce(T) -> U,
) -> Result<Received<U>, Local> {
    use Observation::*;
    // The client can validate these problems before a caller is established.
    // Never infer an echo from the host's selection.
    match (&reply.interface, &reply.observation) {
        (None, Invalid(_) | Frozen(_) | Paused(_) | Unauthenticated(_)) => (),
        (None, Unavailable(problem)) if problem.rule() == "ACC-037" => (),
        (Some(_), Frozen(_) | Paused(_) | Unauthenticated(_)) => return Err(Local::Binding),
        (Some(echo), _) if echo.as_str() == actor.interface => (),
        _ => return Err(Local::Binding),
    }
    let outcome = match reply.observation {
        Succeeded(value) => {
            return Ok(Received {
                invocation: reply.invocation.map(|v| v.as_str().to_owned()),
                result: Ok(project(value)),
            });
        }
        Accepted(task) => Outcome::Accepted {
            task_id: task.id().as_str().to_owned(),
        },
        Progress(_) => return Err(Local::Uncertain),
        Invalid(p) => Outcome::Invalid(Diagnostic::from_problem(p)?),
        Unauthenticated(p) => Outcome::Unauthenticated(Diagnostic::from_problem(p)?),
        Frozen(p) => Outcome::Frozen(Diagnostic::from_problem(p)?),
        Paused(p) => Outcome::Paused(Diagnostic::from_problem(p)?),
        Refused(p) => Outcome::Refused(Diagnostic::from_problem(p)?),
        Conflict(p) => Outcome::Conflict(Diagnostic::from_problem(p)?),
        Unavailable(p) => Outcome::Unavailable(Diagnostic::from_problem(p)?),
        Failed(p) => Outcome::Failed(Diagnostic::from_problem(p)?),
        Unknown(p) => Outcome::Unknown(Diagnostic::from_problem(p)?),
    };
    Ok(Received {
        invocation: reply.invocation.map(|v| v.as_str().to_owned()),
        result: Err(outcome),
    })
}
