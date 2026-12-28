//! What happened on a call, in order, in graphify's own words (S-110).
//!
//! This is what the `slim` column holds from version 2 on, and the whole of it:
//!
//! ```json
//! { "v": 2, "timeline": [ { "at_s": 7.2, "role": "user", "text": "…", "name": null, "failed": null } ] }
//! ```
//!
//! Version 1 was one provider's payload with most of its keys removed. The call drawer
//! could only read it by knowing that provider's shape, and every source after the first
//! would have needed a drawer of its own. Version 2 is written by every source in this
//! one shape and the drawer reads nothing else.
//!
//! **Five keys, always all five, and no sixth.** S-48 is why: a blob is stored and served,
//! so a key nobody named is a key nobody decided to keep. A source maps what it has onto
//! these and drops the rest; there is nowhere here to put a caller's number.
//!
//! This file names no provider and reads no provider's JSON. Each source builds
//! [`Event`]s in its own file.

use crate::rules::{self, Side};
use serde::{Deserialize, Serialize};

/// The version this build writes. A blob without it — every row written before this
/// step — is not a timeline, and [`stored`] says so rather than guessing at it.
pub const VERSION: u64 = 2;

/// Who or what an event is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// The caller.
    User,
    /// The voice agent.
    Agent,
    /// The agent invoking a tool. `name` is the tool, `text` its arguments, and `failed`
    /// is whether the call failed, when that is known.
    ToolCall,
    /// What a tool answered. `name` is the tool, `text` an excerpt of the answer.
    ToolResult,
    /// A line that is neither side's: a system notice, or a speaker nobody labelled.
    System,
}

/// One thing that happened. A field the source did not report is `None` — written as
/// `null`, never left out, so a reader can tell "not reported" from "not a field".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    /// Seconds from the start of the call.
    pub at_s: Option<f64>,
    pub role: Role,
    pub text: Option<String>,
    /// The tool's name, on the two tool roles. `None` on speech.
    pub name: Option<String>,
    /// Whether a tool call failed. `None` on speech, and on a tool call nobody reported
    /// the outcome of — which is not `false`.
    pub failed: Option<bool>,
}

impl Event {
    /// Something one side said.
    pub fn said(role: Role, at_s: Option<f64>, text: impl Into<String>) -> Self {
        Event { at_s, role, text: Some(text.into()), name: None, failed: None }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Blob {
    v: u64,
    timeline: Vec<Event>,
}

/// The `slim` column for these events.
pub fn slim(events: Vec<Event>) -> String {
    serde_json::to_string(&Blob { v: VERSION, timeline: events })
        .expect("a timeline is strings, numbers and booleans")
}

/// The timeline a `slim` column holds, or `None` if it does not hold one: the column is
/// NULL, or it was written before version 2, or it is not what this build writes.
pub fn stored(slim: Option<&str>) -> Option<Vec<Event>> {
    let blob: Blob = serde_json::from_str(slim?).ok()?;
    (blob.v == VERSION).then_some(blob.timeline)
}

/// One tool invocation as the columns have it.
#[derive(Debug, Clone, Copy)]
pub struct ToolRow<'a> {
    pub name: Option<&'a str>,
    pub seconds_from_start: Option<f64>,
    pub failed: Option<bool>,
    pub arguments: Option<&'a str>,
    pub result_excerpt: Option<&'a str>,
}

/// The events one tool invocation is: the call, and its result if there was one.
pub fn tool_events(tool: ToolRow<'_>, result_at_s: Option<f64>) -> Vec<Event> {
    let mut out = vec![Event {
        at_s: tool.seconds_from_start,
        role: Role::ToolCall,
        text: tool.arguments.map(str::to_string),
        name: tool.name.map(str::to_string),
        failed: tool.failed,
    }];
    if let Some(result) = tool.result_excerpt {
        out.push(Event {
            at_s: result_at_s,
            role: Role::ToolResult,
            text: Some(result.to_string()),
            name: tool.name.map(str::to_string),
            failed: tool.failed,
        });
    }
    out
}

/// A timeline from the normalised columns alone: the transcript's turns, then the tool
/// calls.
///
/// Two callers. A source whose data is already the columns — a file of call records —
/// has nothing richer to build one from. And a row written before version 2 has no
/// timeline stored, so the API makes one from what the row does have rather than show an
/// empty drawer for every call synced before an upgrade.
///
/// The transcript carries no times, so its turns cannot be placed among the tool calls:
/// speech comes first, in order, and the tool calls after, in theirs. The turn parser is
/// the rule engine's own, so the drawer and a rule cannot disagree about who said a line.
pub fn from_columns(transcript: Option<&str>, tools: &[ToolRow<'_>]) -> Vec<Event> {
    let mut out: Vec<Event> = transcript
        .map(rules::turns)
        .unwrap_or_default()
        .into_iter()
        .map(|(side, text)| {
            let role = match side {
                Side::User => Role::User,
                Side::Bot => Role::Agent,
                Side::Other => Role::System,
            };
            Event::said(role, None, text)
        })
        .collect();
    for tool in tools {
        out.extend(tool_events(*tool, None));
    }
    out
}
