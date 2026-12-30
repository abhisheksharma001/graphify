//! Raw Vapi call JSON -> one `calls` row, its `tool_calls` rows, and the call's timeline,
//! which is what `slim` holds (S-110). Raw never lands, and `slim` is the only blob
//! written: it is built by naming what is kept, so a key nobody here has heard of is not
//! stored.
//!
//! Every Vapi field is optional in practice — an in-progress call has an empty artifact,
//! and analysis fields only appear once the call ends. A field that is not there stays
//! NULL. Nothing here ever substitutes 0 for "we don't know".

use crate::db::{Call, ToolCall};
use crate::ended_reason;
use crate::source::{self, Speaker};
use crate::timeline::{self, Event, Role};
use anyhow::{bail, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashSet;

/// Longest `result` kept, on a `tool_calls` row and in the timeline alike. The rest of a
/// tool's answer is not stored anywhere: nothing reads past the excerpt.
const RESULT_EXCERPT: usize = 500;

/// Turn one raw call into the rows the sync path writes.
///
/// `transfer_tools` holds the names of tools whose `tools.is_transfer` is 1. A call that
/// invoked one counts as transferred even when `endedReason` says something else, which
/// happens whenever the transfer itself is what ended the call badly.
///
/// `synced_at` is deliberately left NULL: the caller owns the clock, so this stays a pure
/// function and its tests need no time control.
pub fn extract(
    raw: &Value,
    org_id: i64,
    transfer_tools: &HashSet<String>,
) -> Result<(Call, Vec<ToolCall>)> {
    let Some(id) = str_at(raw, &["id"]) else {
        bail!("call has no id");
    };

    let started_at = str_at(raw, &["startedAt"]);
    let ended_at = str_at(raw, &["endedAt"]);
    let ended_reason = str_at(raw, &["endedReason"]);
    let messages = at(raw, &["artifact", "messages"]).and_then(Value::as_array);
    let tools = tool_rows(messages);
    let transferred = transferred(raw, ended_reason.as_deref(), &tools, transfer_tools);

    // Latencies. `turns` counts the entries Vapi recorded, whether or not each one
    // carries a usable `turnLatency`, so it stays a turn count and not a sample count.
    let turn_latencies = at(raw, &["artifact", "performanceMetrics", "turnLatencies"])
        .and_then(Value::as_array);
    let mut turn_ms: Vec<f64> = turn_latencies
        .map(|a| a.iter().filter_map(|t| f64_at(t, &["turnLatency"])).collect())
        .unwrap_or_default();
    turn_ms.sort_by(f64::total_cmp);

    let mut call = Call {
        id,
        org_id,
        assistant_id: str_at(raw, &["assistantId"]),
        assistant_version: str_at(
            raw,
            &["artifact", "assistantActivations", "0", "assistantVersion"],
        ),
        phone_number_id: str_at(raw, &["phoneNumberId"]),
        call_type: str_at(raw, &["type"]),
        status: str_at(raw, &["status"]),
        created_at: str_at(raw, &["createdAt"]),
        duration_s: seconds_between(started_at.as_deref(), ended_at.as_deref()),
        ended_group: ended_reason
            .as_deref()
            .map(|r| ended_reason::group(Some(r)).to_string()),
        started_at,
        ended_reason,
        ended_at,

        cost: f64_at(raw, &["cost"]),
        cost_stt: f64_at(raw, &["costBreakdown", "stt"]),
        cost_llm: f64_at(raw, &["costBreakdown", "llm"]),
        cost_tts: f64_at(raw, &["costBreakdown", "tts"]),
        cost_platform: f64_at(raw, &["costBreakdown", "vapi"]),
        cost_transport: f64_at(raw, &["costBreakdown", "transport"]),
        cost_analysis: analysis_cost(raw),
        llm_prompt_tokens: i64_at(raw, &["costBreakdown", "llmPromptTokens"]),
        llm_completion_tokens: i64_at(raw, &["costBreakdown", "llmCompletionTokens"]),
        llm_cached_tokens: i64_at(raw, &["costBreakdown", "llmCachedPromptTokens"]),
        tts_characters: i64_at(raw, &["costBreakdown", "ttsCharacters"]),

        transferred,
        transfer_destination: str_at(raw, &["destination", "number"]),
        tool_calls: messages.map(|_| tools.len() as i64),
        tool_failures: messages.map(|m| tool_failures(m)),
        turns: turn_latencies.map(|a| a.len() as i64),

        lat_turn_avg_ms: f64_at(raw, &["artifact", "performanceMetrics", "turnLatencyAverage"]),
        lat_turn_p50_ms: percentile(&turn_ms, 0.50),
        lat_turn_p95_ms: percentile(&turn_ms, 0.95),
        lat_model_avg_ms: f64_at(raw, &["artifact", "performanceMetrics", "modelLatencyAverage"]),
        lat_voice_avg_ms: f64_at(raw, &["artifact", "performanceMetrics", "voiceLatencyAverage"]),
        lat_transcriber_avg_ms: f64_at(
            raw,
            &["artifact", "performanceMetrics", "transcriberLatencyAverage"],
        ),
        lat_endpointing_avg_ms: f64_at(
            raw,
            &["artifact", "performanceMetrics", "endpointingLatencyAverage"],
        ),
        turn_latencies: turn_latencies.map(|a| Value::Array(a.clone()).to_string()),

        success_eval: str_at(raw, &["analysis", "successEvaluation"]),
        summary: str_at(raw, &["analysis", "summary"]),
        structured: at(raw, &["analysis", "structuredData"]).map(Value::to_string),
        transcript: str_at(raw, &["transcript"]).map(|t| source::transcript(&t, speaker)),
        recording_url: str_at(raw, &["artifact", "recordingUrl"]),
        // No messages reported is no timeline — NULL — and not an empty one, which would
        // say the call was looked at and nothing happened on it.
        slim: messages.map(|m| timeline::slim(timeline(m, &tools))),
        synced_at: None,
        // Not this source's to fill (S-139): see `sources/vapi.rs`, `REPORTS`.
        turn_latencies_ms: None,
        cost_currency: None,
    };
    // This platform bills in US dollars, and says so nowhere on the call: the unit is a
    // fact about the platform, written here because this is the platform's file. Only
    // beside an amount — a call it did not price has no unit either.
    if call.has_cost() {
        call.cost_currency = Some(crate::source::USD.to_string());
    }

    Ok((call, tools))
}

/// Who Vapi's transcript string puts before a colon (S-154). `AI` and `User` are what
/// every call read so far carries; the other spellings are the ones the rule engine used
/// to accept on Vapi's behalf, kept here so that no line it once read goes unread.
fn speaker(head: &str) -> Option<Speaker> {
    match head.to_ascii_lowercase().as_str() {
        "user" | "human" => Some(Speaker::User),
        "ai" | "bot" | "assistant" => Some(Speaker::Agent),
        "system" => Some(Speaker::System),
        _ => None,
    }
}

/// Every `toolCalls[]` entry across every `tool_calls` message, paired with its result.
fn tool_rows(messages: Option<&Vec<Value>>) -> Vec<ToolCall> {
    let Some(messages) = messages else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for m in messages {
        if str_at(m, &["role"]).as_deref() != Some("tool_calls") {
            continue;
        }
        let seconds_from_start = f64_at(m, &["secondsFromStart"]);
        for c in at(m, &["toolCalls"]).and_then(Value::as_array).into_iter().flatten() {
            let id = str_at(c, &["id"]);
            let result = id.as_deref().and_then(|id| result_for(messages, id));
            out.push(ToolCall {
                name: str_at(c, &["function", "name"]),
                seconds_from_start,
                // No result message at all means the call never came back, which is not
                // the same as a result that reported an error. Leave it NULL.
                failed: result.as_deref().map(is_failure),
                arguments: str_at(c, &["function", "arguments"]),
                result_excerpt: result.map(|r| excerpt(&r)),
            });
        }
    }
    out
}

fn result_for(messages: &[Value], tool_call_id: &str) -> Option<String> {
    messages.iter().find_map(|m| {
        (str_at(m, &["role"]).as_deref() == Some("tool_call_result")
            && str_at(m, &["toolCallId"]).as_deref() == Some(tool_call_id))
        .then(|| str_at(m, &["result"]).unwrap_or_default())
    })
}

/// Count failures over the result messages themselves, so a result that arrives without a
/// matching invocation still shows up in the total.
fn tool_failures(messages: &[Value]) -> i64 {
    messages
        .iter()
        .filter(|m| str_at(m, &["role"]).as_deref() == Some("tool_call_result"))
        .filter(|m| is_failure(&str_at(m, &["result"]).unwrap_or_default()))
        .count() as i64
}

/// Vapi has no failure flag on a tool result — the tool's own text is all there is.
fn is_failure(result: &str) -> bool {
    let r = result.trim().to_ascii_lowercase();
    r.is_empty() || r.contains("error") || r.contains("failed")
}

fn excerpt(s: &str) -> String {
    match s.char_indices().nth(RESULT_EXCERPT) {
        Some((cut, _)) => s[..cut].to_string(),
        None => s.to_string(),
    }
}

/// Three ways a call can be a transfer; any one of them is enough.
///
/// With no evidence the answer is `false` only for a call that actually ended — a call
/// still running has not transferred *yet*, which is a NULL, not a no.
fn transferred(
    raw: &Value,
    ended_reason: Option<&str>,
    tools: &[ToolCall],
    transfer_tools: &HashSet<String>,
) -> Option<bool> {
    let by_reason = ended_reason == Some("assistant-forwarded-call");
    let by_destination = at(raw, &["destination", "number"]).is_some_and(Value::is_string);
    let by_tool = tools
        .iter()
        .filter_map(|t| t.name.as_deref())
        .any(|n| transfer_tools.contains(n));

    if by_reason || by_destination || by_tool {
        Some(true)
    } else {
        ended_reason.map(|_| false)
    }
}

/// The three analysis line items, summed. Vapi bills them separately and omits the block
/// entirely when no analysis ran, which is a NULL cost rather than a free one.
fn analysis_cost(raw: &Value) -> Option<f64> {
    let b = at(raw, &["costBreakdown", "analysisCostBreakdown"])?;
    Some(
        ["summary", "structuredData", "successEvaluation"]
            .iter()
            .filter_map(|k| f64_at(b, &[k]))
            .sum(),
    )
}

/// The per-turn latencies as `turn_latencies` stores them — the array this file wrote
/// there, in this provider's spelling — in the normalised shape (S-173).
///
/// A key a turn does not carry, or carries as something that is not a number, is `None`
/// on that turn. A 0 the provider wrote is a 0: it said that part took no time. `None`
/// for the whole list when what is stored is not an array of objects.
pub fn per_turn(stored: &str) -> Option<Vec<crate::latency::Turn>> {
    let list: Vec<Value> = serde_json::from_str(stored).ok()?;
    list.iter()
        .map(|t| {
            t.is_object().then(|| crate::latency::Turn {
                turn_ms: f64_at(t, &["turnLatency"]),
                transcriber_ms: f64_at(t, &["transcriberLatency"]),
                endpointing_ms: f64_at(t, &["endpointingLatency"]),
                model_ms: f64_at(t, &["modelLatency"]),
                voice_ms: f64_at(t, &["voiceLatency"]),
            })
        })
        .collect()
}

/// Nearest-rank percentile: the p95 of two turns is the slower turn, not a blend of both.
fn percentile(sorted: &[f64], p: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let rank = (p * sorted.len() as f64).ceil().max(1.0) as usize;
    sorted.get(rank - 1).copied()
}

/// Seconds between two ISO-8601 instants. NULL if either is missing or unparseable.
fn seconds_between(from: Option<&str>, to: Option<&str>) -> Option<f64> {
    let from = chrono::DateTime::parse_from_rfc3339(from?).ok()?;
    let to = chrono::DateTime::parse_from_rfc3339(to?).ok()?;
    Some((to - from).num_milliseconds() as f64 / 1000.0)
}

/// The call as a timeline (S-110): `timeline.rs`'s five keys and nothing of this
/// provider's shape. This is the whole of what `slim` holds.
///
/// Built from the same messages the tool rows are, in the order they were logged:
/// speech as it was said, each tool call beside the outcome its row already worked out,
/// each result as an excerpt. Still an allowlist (S-48), and a narrower one than before:
/// a message whose role is not named below is not stored, and neither is any key of a
/// message that is not mapped onto one of the five. The system message is the prompt,
/// which is stored once per assistant version and not again on every call.
fn timeline(messages: &[Value], tools: &[ToolCall]) -> Vec<Event> {
    let mut out = Vec::new();
    // Tool rows are in message order, so walking both in step pairs each invocation with
    // the row that already holds its outcome.
    let mut rows = tools.iter();
    for m in messages {
        let at_s = f64_at(m, &["secondsFromStart"]);
        match str_at(m, &["role"]).as_deref() {
            Some("user") => out.extend(spoken(Role::User, at_s, m)),
            Some("bot") | Some("assistant") => out.extend(spoken(Role::Agent, at_s, m)),
            Some("tool_calls") => {
                let n = at(m, &["toolCalls"]).and_then(Value::as_array).map_or(0, Vec::len);
                for row in rows.by_ref().take(n) {
                    out.push(Event {
                        at_s,
                        role: Role::ToolCall,
                        text: row.arguments.clone(),
                        name: row.name.clone(),
                        failed: row.failed,
                    });
                }
            }
            Some("tool_call_result") => {
                let result = str_at(m, &["result"]).unwrap_or_default();
                out.push(Event {
                    at_s,
                    role: Role::ToolResult,
                    failed: Some(is_failure(&result)),
                    text: Some(excerpt(&result)),
                    name: str_at(m, &["name"]),
                });
            }
            _ => {}
        }
    }
    out
}

/// A line of speech, if the message has one. An empty message is not a turn.
fn spoken(role: Role, at_s: Option<f64>, m: &Value) -> Option<Event> {
    let text = str_at(m, &["message"]).filter(|t| !t.trim().is_empty())?;
    Some(Event::said(role, at_s, text))
}

/// Hex SHA-256, so a call can point at a system prompt without carrying a copy of it.
pub fn sha256_hex(s: &str) -> String {
    format!("{:x}", Sha256::digest(s.as_bytes()))
}

/// Walk a JSON path. A numeric segment indexes an array, so `["a", "0", "b"]` works.
pub fn at<'a>(v: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut cur = v;
    for key in path {
        cur = match cur {
            Value::Array(a) => a.get(key.parse::<usize>().ok()?)?,
            _ => cur.get(key)?,
        };
    }
    Some(cur)
}

pub fn str_at(v: &Value, path: &[&str]) -> Option<String> {
    at(v, path)?.as_str().map(str::to_string)
}

fn f64_at(v: &Value, path: &[&str]) -> Option<f64> {
    at(v, path)?.as_f64()
}

fn i64_at(v: &Value, path: &[&str]) -> Option<i64> {
    at(v, path)?.as_i64()
}
