//! One ElevenLabs conversation → one normalised [`Record`] (S-120). Pure: no clock, no
//! database, no request.
//!
//! **Never run against the live service.** Every key read here was taken from the types
//! of the vendor's own Python SDK, `elevenlabs` 2.86.0 from PyPI, and none has been seen
//! in a real response. A key the SDK does not type is not read, and a value whose meaning
//! the SDK does not state is not mapped. Where each comes from, under `types/`:
//!
//! - the conversation: `get_conversation_response_model.py`;
//! - its metadata, both costs and their units: `conversation_history_metadata_common_model.py`
//!   ("`cost_fiat` … in USD") and `conversation_summary_response_model.py` ("`cost` … in
//!   credits");
//! - a turn, and its two roles: `conversation_history_transcript_response_model.py`,
//!   `conversation_history_transcript_response_model_role.py`;
//! - a tool invocation and its result:
//!   `conversation_history_transcript_tool_call_common_model_output.py`,
//!   `conversation_history_transcript_other_tools_result_common_model.py`,
//!   `conversation_history_transcript_system_tool_result_common_model_output.py`;
//! - what a built-in tool did:
//!   `conversation_history_transcript_system_tool_result_common_model_output_result.py`;
//! - the telephone leg and how it was answered:
//!   `conversation_history_metadata_common_model_phone_call.py`, `call_result.py`;
//! - the analysis: `conversation_history_analysis_common_model.py`,
//!   `data_collection_result_common_model.py`, `evaluation_success_result.py`.
//!
//! What is deliberately not here is listed on `REPORTS` in `mod.rs`, with the reason.

use crate::db::{Call, ToolCall};
use crate::source::{self, Record, Scope, Speaker};
use crate::timeline::{self, Event, Role};
use anyhow::{Context, Result};
use chrono::{DateTime, SecondsFormat};
use serde_json::{Map, Value};

/// Longest tool answer kept, on a `tool_calls` row and in the timeline alike.
const RESULT_EXCERPT: usize = 500;

/// One conversation, as `GET /v1/convai/conversations/{id}` returns it, as a record.
///
/// The rule for every line: a value the platform did not send is `None`. Not 0, not
/// `false`, not `""`.
pub fn record(raw: &Value, scope: &Scope<'_>) -> Result<Record> {
    let id = text(raw, &["conversation_id"])
        .context("a conversation came back with no conversation_id")?;
    // The platform reports no creation time apart from the start, which is also what its
    // list sorts and filters by. A row with neither could never be removed by retention.
    let started_at = int(raw, &["metadata", "start_time_unix_secs"])
        .and_then(instant)
        .with_context(|| format!("conversation {id} came back with no start time"))?;

    let turns = raw.get("transcript").and_then(Value::as_array);
    let results = turns.map(|t| results(t)).unwrap_or_default();
    let tools = turns.map(|t| tool_rows(t, &results));

    let ended_reason = text(raw, &["metadata", "termination_reason"]);
    let ended_group = group(raw, ended_reason.as_deref(), &results);
    let (cost, cost_currency) = cost(raw);
    let destination = results.iter().find_map(|r| transfer(r).flatten());

    let call = Call {
        id,
        org_id: scope.org_id,
        assistant_id: text(raw, &["agent_id"]),
        assistant_version: text(raw, &["version_id"]),
        phone_number_id: text(raw, &["metadata", "phone_call", "phone_number_id"]),
        // Only a telephone leg has a direction. A conversation with none is not called a
        // web call here: the platform did not say what it was.
        call_type: text(raw, &["metadata", "phone_call", "direction"]),
        status: text(raw, &["status"]),
        created_at: Some(started_at.clone()),
        started_at: Some(started_at),
        // No end instant: the platform gives a start and a duration, and says the time a
        // caller waited in a queue is in neither. Adding the two would be a guess.
        duration_s: number(raw, &["metadata", "call_duration_secs"]),
        ended_reason,
        ended_group,
        cost,
        cost_currency,
        // `Some(true)` when a transfer to a number is on record as having succeeded.
        // Never `Some(false)`: a conversation can be handed on by other means than the
        // tool whose result is read here, so no result is not a no.
        transferred: results.iter().any(|r| transfer(r).is_some()).then_some(true),
        transfer_destination: destination,
        tool_calls: tools.as_ref().map(|t| t.len() as i64),
        // No transcript is "not reported". A transcript with no invocation is a
        // statement, and is 0. Invocations none of which has an outcome is not 0.
        tool_failures: tools.as_ref().and_then(|t| {
            (t.is_empty() || t.iter().any(|c| c.failed.is_some()))
                .then(|| t.iter().filter(|c| c.failed == Some(true)).count() as i64)
        }),
        success_eval: text(raw, &["analysis", "call_successful"]),
        summary: text(raw, &["analysis", "transcript_summary"]),
        structured: structured(raw),
        transcript: turns.and_then(|t| spoken(t)),
        // No recording URL: the platform says only whether audio exists, and the one way
        // to get it is a download, which nothing here may make.
        slim: turns.map(|t| timeline::slim(events(t, &results))),
        ..Call::default()
    };

    Ok(Record {
        call,
        tools: tools.unwrap_or_default(),
    })
}

/// What the conversation cost, and in what. Dollars when the platform gave a fiat amount,
/// which it documents as USD; otherwise its credits, stored as credits. Never both, and
/// never one turned into the other: there is no rate here and none is looked up.
fn cost(raw: &Value) -> (Option<f64>, Option<String>) {
    if let Some(dollars) = number(raw, &["metadata", "cost_fiat"]) {
        return (Some(dollars), Some(source::USD.to_string()));
    }
    match number(raw, &["metadata", "cost"]) {
        Some(credits) => (Some(credits), Some(source::CREDITS.to_string())),
        None => (None, None),
    }
}

/// Which of the eleven groups the conversation's end belongs to. `None` when the platform
/// gave no reason: no reason, no group.
///
/// The platform's own reason is a free string — the SDK types it as text and neither it
/// nor the vendor's OpenAPI document lists a value — so no reason is mapped by its
/// wording: a table of codes nobody has seen would be a table of guesses. What decides
/// the group is evidence the SDK does enumerate, read by the names it gives:
///
/// - the call never reached a person — the telephone leg was busy, was not answered or
///   was answered by voicemail, or the agent's voicemail detection fired → `customer`;
/// - otherwise the agent's own end-of-call tool is on record as having run → `assistant`;
/// - otherwise the reason is one nobody has mapped, which is `other`.
fn group(raw: &Value, reason: Option<&str>, results: &[&Value]) -> Option<String> {
    reason?;
    let outcome = |kind: &str| {
        results.iter().any(|r| text(r, &["result", "result_type"]).as_deref() == Some(kind))
    };
    let answered = text(raw, &["metadata", "phone_call", "call_result"]);

    let group = if matches!(answered.as_deref(), Some("busy" | "no_answer" | "voicemail"))
        || outcome("voicemail_detection_success")
    {
        "customer"
    } else if outcome("end_call_success") {
        "assistant"
    } else {
        "other"
    };
    Some(group.to_string())
}

/// `Some` when this tool result is a transfer to a number that succeeded; inside it, the
/// number, when the result carries one. A hand-off from one agent to another inside the
/// platform is not a transfer: the caller is still talking to the platform.
///
/// The SDK lists four such results, one for each way the platform reaches a telephone
/// network, all spelled `transfer_to_number_<how>_success`; the failure is
/// `transfer_to_number_error`. Matched by that spelling rather than by the four names,
/// three of which are other companies' names and are not this file's to say.
fn transfer(result: &Value) -> Option<Option<String>> {
    let kind = text(result, &["result", "result_type"])?;
    (kind.starts_with("transfer_to_number_") && kind.ends_with("_success"))
        .then(|| text(result, &["result", "transfer_number"]))
}

/// Every tool result on every turn, in the order the transcript has them.
fn results(turns: &[Value]) -> Vec<&Value> {
    turns
        .iter()
        .filter_map(|t| t.get("tool_results").and_then(Value::as_array))
        .flatten()
        .collect()
}

/// Every tool invocation on every turn, each beside the result that answers it.
fn tool_rows(turns: &[Value], results: &[&Value]) -> Vec<ToolCall> {
    let mut out = Vec::new();
    for turn in turns {
        let at_s = number(turn, &["time_in_call_secs"]);
        for call in turn.get("tool_calls").and_then(Value::as_array).into_iter().flatten() {
            let request = text(call, &["request_id"]);
            let result = request.as_deref().and_then(|id| {
                results
                    .iter()
                    .find(|r| text(r, &["request_id"]).as_deref() == Some(id))
            });
            out.push(ToolCall {
                name: text(call, &["tool_name"]),
                seconds_from_start: at_s,
                // No result is a call that never came back, which is not a call that did
                // not fail. The platform's own flag, and nothing read out of the text.
                failed: result.and_then(|r| r.get("is_error")).and_then(Value::as_bool),
                arguments: text(call, &["params_as_json"]),
                result_excerpt: result
                    .and_then(|r| r.get("result_value"))
                    .and_then(Value::as_str)
                    .map(excerpt),
            });
        }
    }
    out
}

/// Who a turn belongs to. The platform has two roles; anything else is nobody's line.
fn speaker(turn: &Value) -> Option<Speaker> {
    match turn.get("role").and_then(Value::as_str)? {
        "user" => Some(Speaker::User),
        "agent" => Some(Speaker::Agent),
        _ => None,
    }
}

/// The transcript as `User: …` / `AI: …` rows, or `None` when nobody said anything.
fn spoken(turns: &[Value]) -> Option<String> {
    let lines: Vec<String> = turns
        .iter()
        .filter_map(|t| Some(source::line(speaker(t)?, &text(t, &["message"])?)))
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// The conversation as a timeline (S-110): speech as it was said, each invocation beside
/// its outcome, each result as an excerpt. An allowlist — nothing of a turn but what is
/// mapped onto the timeline's five keys is kept.
fn events(turns: &[Value], results: &[&Value]) -> Vec<Event> {
    let mut out = Vec::new();
    let mut rows = tool_rows(turns, results).into_iter();
    for turn in turns {
        let at_s = number(turn, &["time_in_call_secs"]);
        if let (Some(who), Some(said)) = (speaker(turn), text(turn, &["message"])) {
            let role = match who {
                Speaker::User => Role::User,
                Speaker::Agent => Role::Agent,
                Speaker::System => Role::System,
            };
            out.push(Event::said(role, at_s, said));
        }
        let invoked = turn.get("tool_calls").and_then(Value::as_array).map_or(0, Vec::len);
        for row in rows.by_ref().take(invoked) {
            out.push(Event {
                at_s,
                role: Role::ToolCall,
                text: row.arguments,
                name: row.name,
                failed: row.failed,
            });
        }
        for result in turn.get("tool_results").and_then(Value::as_array).into_iter().flatten() {
            out.push(Event {
                at_s,
                role: Role::ToolResult,
                text: result.get("result_value").and_then(Value::as_str).map(excerpt),
                name: text(result, &["tool_name"]),
                failed: result.get("is_error").and_then(Value::as_bool),
            });
        }
    }
    out
}

/// What the platform's data collection gathered, as one object keyed as the platform
/// keyed it, each key to its `value`. A value it asked for and did not get stays `null`.
/// The rationale beside each value is the model's prose about it and is not kept.
fn structured(raw: &Value) -> Option<String> {
    let collected = at(raw, &["analysis", "data_collection_results"])?.as_object()?;
    let values: Map<String, Value> = collected
        .iter()
        .map(|(name, result)| (name.clone(), result.get("value").cloned().unwrap_or(Value::Null)))
        .collect();
    // Nothing collected is nothing to report, not an empty report.
    (!values.is_empty()).then(|| Value::Object(values).to_string())
}

/// Epoch seconds → the one shape every instant has at the seam: UTC, milliseconds, fixed
/// width, so that string order is time order.
pub(super) fn instant(epoch_s: i64) -> Option<String> {
    DateTime::from_timestamp(epoch_s, 0).map(|at| at.to_rfc3339_opts(SecondsFormat::Millis, true))
}

fn at<'a>(raw: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(raw, |v, key| v.get(key))
}

/// A string that says something. An empty one is a key with nothing in it.
fn text(raw: &Value, path: &[&str]) -> Option<String> {
    at(raw, path)?.as_str().filter(|s| !s.trim().is_empty()).map(str::to_string)
}

fn int(raw: &Value, path: &[&str]) -> Option<i64> {
    at(raw, path)?.as_i64()
}

/// A number that can be an amount: finite and not negative. Anything else is not a value
/// the platform is known to send, and is treated as not sent.
fn number(raw: &Value, path: &[&str]) -> Option<f64> {
    at(raw, path)?.as_f64().filter(|n| n.is_finite() && *n >= 0.0)
}

fn excerpt(s: &str) -> String {
    match s.char_indices().nth(RESULT_EXCERPT) {
        Some((cut, _)) => s[..cut].to_string(),
        None => s.to_string(),
    }
}
