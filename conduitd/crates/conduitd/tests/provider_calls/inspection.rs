// MCP 2026-07-28 with implementation-interface v0, decoded by rmcp 3.9.0.
// Both paths consume these wire answers and check the final record, including absent fields.
use super::blocks::{full_blocks, malformed_blocks};
use serde_json::{Value, json};

pub fn answer(mode: &str, prefix: &str, instance: bool) -> Value {
    if matches!(
        mode,
        "inspect-missing-capability" | "inspect-other-revision" | "inspect-sampling"
    ) {
        let required = if mode == "inspect-sampling" {
            json!({"sampling":{}})
        } else {
            // The ended record must use the locally declared revision.
            let revision = if mode == "inspect-other-revision" {
                "v1"
            } else {
                "v0"
            };
            json!({"extensions":{format!("{prefix}implementation-interface"):{"revision":revision}}})
        };
        return json!({"error":{"code":-32021,"message":"private child text","data":{"requiredCapabilities":required}}});
    }
    if mode == "inspect-no-result" {
        return json!({"error":{"code":-32000,"message":"private child text"}});
    }
    let diagnostics = json!({"diagnostics":[{"level":"error","ruleId":"IFC-055","message":{"text":"private child text"}}]});
    let (outcome, outputs) = match mode {
        "inspect-known-unknown" if instance => (
            "succeeded",
            json!({"instance":"i","source":"p","state":"unknown"}),
        ),
        "inspect-known-unknown" => ("succeeded", json!({"state":"unknown"})),
        "inspect-bad-output" => ("succeeded", json!({})),
        "inspect-failed" | "inspect-contradictory" => ("failed", diagnostics),
        "inspect-unknown" => ("unknown", diagnostics),
        _ => unreachable!(),
    };
    let mut meta = json!({format!("{prefix}outcome"):outcome});
    if mode == "inspect-contradictory" {
        meta[format!("{prefix}reason")] = json!("refused");
    }
    json!({"result":{"content":[],"structuredContent":outputs,"isError":outcome!="succeeded","_meta":meta}})
}

pub fn check(data: &Value, expected: &str, mode: &str) {
    assert_eq!(data["outcome"], expected);
    let revision = matches!(
        mode,
        "inspect-missing-capability" | "inspect-other-revision"
    )
    .then(|| json!("v0"));
    assert_eq!(data.get("extensionRevision"), revision.as_ref());
    assert!(!data.to_string().contains("private child text"));
}

macro_rules! inspections {
    ($( $name:ident : $mode:literal => $expected:literal ),+) => {
        $(
            #[test]
            fn $name() {
                super::check_inspection($mode, $expected);
            }
        )+
    };
}
inspections!(
    recheck_known_state_unknown: "inspect-known-unknown" => "succeeded",
    recheck_explicit_failure: "inspect-failed" => "failed",
    recheck_contradictory_inspect: "inspect-contradictory" => "unknown",
    recheck_unknown_inspect: "inspect-unknown" => "unknown",
    recheck_bad_output_inspect: "inspect-bad-output" => "unknown",
    recheck_extension_revision_comes_from_the_controller: "inspect-other-revision" => "failed",
    recheck_extension_inspect: "inspect-missing-capability" => "failed",
    recheck_inspection_without_a_result_records_unknown_and_no_state: "inspect-no-result" => "unknown",
    recheck_other_missing_capability_records_failed_without_a_revision: "inspect-sampling" => "failed"
);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Transport {
    Complete,
    EofAfter,
    Timeout,
    Malformed,
    WrongVersion,
    MalformedOpen,
    WrongVersionOpen,
    Lost,
    Silent,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Envelope {
    Valid,
    Incomplete,
    StringFlag,
    NullFlag,
    NullStructured,
    MissingContent,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Success,
    Failure,
    Extension,
}
#[derive(Clone, Copy)]
enum Content {
    Empty,
    WellFormed,
    NullBlock,
    UnknownType,
    MissingField,
    WrongType,
    EmptyArrayBlock,
    PositionalBlock,
    IconNull,
    // One row of malformed_blocks().
    Schema(usize),
}
impl Content {
    fn blocks(self) -> Value {
        match self {
            Self::Empty => json!([]),
            Self::WellFormed => {
                let mut blocks = vec![
                    json!({"type":"text","text":"private child text"}),
                    json!({"type":"image","data":"YQ==","mimeType":"image/png"}),
                    json!({"type":"audio","data":"YQ==","mimeType":"audio/wav"}),
                    json!({"type":"resource_link","uri":"test:link","name":"example"}),
                    json!({"type":"resource","resource":{"uri":"test:embedded","text":"example"}}),
                ];
                // The base of every generated row: each block with all its members.
                blocks.extend(full_blocks());
                Value::Array(blocks)
            }
            // pc4_invalid_block_{success,failure} and pc4_flag_block_before_eof_{success,failure}.
            Self::NullBlock => json!([null]),
            Self::UnknownType => json!([{"type":"other","text":"private child text"}]),
            Self::MissingField => json!([{"type":"text"}]),
            // A valid first block cannot rescue a malformed second one.
            Self::WrongType => {
                json!([{"type":"text","text":"private child text"},{"type":"text","text":false}])
            }
            Self::EmptyArrayBlock => json!([[]]),
            // Serde reads a tagged block from an array whose first element is the tag.
            Self::PositionalBlock => json!([["text", "private child text", null, null]]),
            // Serde reads null as an absent optional member.
            Self::IconNull => json!([{"type":"resource_link","uri":"test:link","name":"example",
                "icons":[{"src":"test:icon","mimeType":null}]}]),
            Self::Schema(row) => json!([malformed_blocks().swap_remove(row).1]),
        }
    }
}
impl std::fmt::Debug for Content {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            Self::Empty => "Empty",
            Self::WellFormed => "WellFormed",
            Self::NullBlock => "NullBlock",
            Self::UnknownType => "UnknownType",
            Self::MissingField => "MissingField",
            Self::WrongType => "WrongType",
            Self::EmptyArrayBlock => "EmptyArrayBlock",
            Self::PositionalBlock => "PositionalBlock",
            Self::IconNull => "IconNull",
            Self::Schema(row) => {
                let (label, block) = malformed_blocks().swap_remove(*row);
                return write!(f, "Schema({row}, {label}: {block})");
            }
        };
        f.write_str(name)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Case {
    content: Content,
    transport: Transport,
    envelope: Envelope,
    kind: Kind,
}
impl Case {
    pub fn outcome(self) -> &'static str {
        if !matches!(self.transport, Transport::Complete | Transport::EofAfter) {
            return "unknown";
        }
        if self.kind == Kind::Extension {
            return "failed";
        }
        if self.envelope != Envelope::Valid
            || !matches!(self.content, Content::Empty | Content::WellFormed)
        {
            return "unknown";
        }
        if self.kind == Kind::Success {
            "succeeded"
        } else {
            "failed"
        }
    }

    pub fn check(self, data: &Value, outputs: &Value) {
        let expected = self.outcome();
        assert_eq!(data["outcome"], expected, "{self:?}");
        assert_eq!(
            outputs.get("state"),
            (expected == "succeeded").then_some(&json!("unknown")),
            "{self:?}"
        );
        let rejected = self.kind == Kind::Extension && expected == "failed";
        assert_eq!(
            data.get("extensionRevision"),
            rejected.then_some(&json!("v0")),
            "{self:?}"
        );
        assert!(!data.to_string().contains("private child text"), "{self:?}");
        assert!(
            !outputs.to_string().contains("private child text"),
            "{self:?}"
        );
    }

    pub fn eof(self) -> bool {
        matches!(
            self.transport,
            Transport::EofAfter | Transport::Malformed | Transport::WrongVersion | Transport::Lost
        )
    }

    pub fn reply(self, instance: bool) -> Option<Value> {
        use Transport::*;
        if matches!(self.transport, Lost | Silent) {
            return None;
        }
        let prefix = "io.github.shrav-k.conduit/";
        let mut value = answer(
            match self.kind {
                Kind::Success => "inspect-known-unknown",
                Kind::Failure => "inspect-failed",
                Kind::Extension => "inspect-other-revision",
            },
            prefix,
            instance,
        );
        // Protocol errors have no tool result. Tool-like fields inside error data
        // must not override a genuine capability rejection or supply a state.
        let fields = if self.kind == Kind::Extension {
            &mut value["error"]["data"]
        } else {
            &mut value["result"]
        };
        fields["resultType"] = json!("complete");
        fields["content"] = self.content.blocks();
        match self.envelope {
            Envelope::Valid => {}
            Envelope::Incomplete => fields["resultType"] = json!("input_required"),
            Envelope::StringFlag => fields["isError"] = json!("true"),
            Envelope::NullStructured => fields["structuredContent"] = Value::Null,
            Envelope::NullFlag => fields["isError"] = Value::Null,
            Envelope::MissingContent => {
                fields.as_object_mut().unwrap().remove("content");
            }
        }
        value["jsonrpc"] = json!("2.0");
        match self.transport {
            Timeout => value["id"] = json!("unrelated"),
            WrongVersion | WrongVersionOpen => value["jsonrpc"] = json!("1.0"),
            Malformed | MalformedOpen if self.kind == Kind::Extension => {
                value["error"].as_object_mut().unwrap().remove("message");
            }
            Malformed | MalformedOpen => {
                value["error"] =
                    answer("inspect-missing-capability", prefix, instance)["error"].take();
            }
            _ => {}
        }
        Some(value)
    }
}

// Reuse one provider for a single content, envelope and kind. The last reply closes
// its pipe, so no later case needs to race the child's exit or restart the provider.
macro_rules! envelope {
    ($name:ident, $envelope:ident) => {
        mod $name {
            use super::*;

            #[test]
            fn success() {
                check_reply(CONTENT, Envelope::$envelope, Kind::Success);
            }
            #[test]
            fn failure() {
                check_reply(CONTENT, Envelope::$envelope, Kind::Failure);
            }
            #[test]
            fn extension() {
                check_reply(CONTENT, Envelope::$envelope, Kind::Extension);
            }
        }
    };
}

macro_rules! block {
    ($name:ident, $content:ident $(, $missing:ident)?) => {
        mod $name {
            use super::*;
            const CONTENT: Content = Content::$content;

            envelope!(valid, Valid);
            envelope!(incomplete, Incomplete);
            envelope!(string_flag, StringFlag);
            envelope!(null_flag, NullFlag);
            envelope!(null_structured, NullStructured);
            // Only one wire value when the content field itself is missing.
            $(envelope!($missing, MissingContent);)?
        }
    };
}

macro_rules! replies {
    ($name:ident, $($transport:ident),+) => {
        mod $name {
            use super::*;

            fn check_reply(content: Content, envelope: Envelope, kind: Kind) {
                super::super::check_cases([$(Transport::$transport),+].map(|transport| Case {
                    transport,
                    envelope,
                    kind,
                    content,
                }));
            }

            block!(empty, Empty, missing_content);
            block!(well_formed, WellFormed);
            block!(null_block, NullBlock);

            mod invalid_blocks {
                use super::*;
                block!(unknown_type, UnknownType);
                block!(missing_field, MissingField);
                block!(wrong_type, WrongType);
                block!(empty_array_block, EmptyArrayBlock);
            }

            // Shapes the SDK reads as blocks and the MCP schema refuses.
            block!(positional_block, PositionalBlock);
            block!(icon_null, IconNull);
        }
    };
}

replies!(complete_timeout_and_eof, Complete, Timeout, EofAfter);
replies!(malformed_open_and_eof, MalformedOpen, Malformed);
replies!(wrong_version_open_and_eof, WrongVersionOpen, WrongVersion);

// Content decides the outcome only in a correlated, complete reply with a valid envelope.
// Partition each reader's selected rows, including any added later, among the named tests.
fn schema_table(kind: Kind, group: usize, groups: usize) {
    for (row, _) in malformed_blocks()
        .iter()
        .enumerate()
        .filter(|(_, (_, block))| super::runs_row(block))
        .skip(group)
        .step_by(groups)
    {
        super::check_cases(
            [Transport::Complete, Transport::EofAfter].map(|transport| Case {
                transport,
                envelope: Envelope::Valid,
                kind,
                content: Content::Schema(row),
            }),
        );
    }
}

macro_rules! schema_groups {
    ($($name:ident),+) => {
        const GROUPS: &[&str] = &[$(stringify!($name)),+];
        $(
            mod $name {
                use super::*;

                fn check_group(kind: Kind) {
                    let group = GROUPS.iter().position(|&name| name == stringify!($name)).unwrap();
                    schema_table(kind, group, GROUPS.len());
                }

                #[test]
                fn success() {
                    check_group(Kind::Success);
                }
                #[test]
                fn failure() {
                    check_group(Kind::Failure);
                }
            }
        )+
    };
}

schema_groups!(
    schema_01, schema_02, schema_03, schema_04, schema_05, schema_06, schema_07, schema_08,
    schema_09, schema_10, schema_11, schema_12, schema_13, schema_14, schema_15, schema_16,
    schema_17, schema_18, schema_19, schema_20
);

#[test]
fn invalid_open_replies_and_no_reply() {
    // Lost and silent transmit no fields, so each has a single wire history.
    super::check_cases([Transport::Silent, Transport::Lost].map(|transport| Case {
        transport,
        envelope: Envelope::Valid,
        kind: Kind::Success,
        content: Content::Empty,
    }));
}
