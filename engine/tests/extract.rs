use graphify::extract::{extract, sha256_hex};
use serde_json::{json, Value};
use std::collections::HashSet;

const FIXTURE: &str = include_str!("fixtures/call_ended_transfer.json");

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).unwrap()
}

/// The one tool in `fixtures/tools.json` whose `type` is `transferCall`.
fn transfer_tools() -> HashSet<String> {
    HashSet::from(["acmeTransferAssistant_SpringfieldProd".to_string()])
}

fn none() -> HashSet<String> {
    HashSet::new()
}

/// Every number the spec's acceptance line names, from the real payload shape.
#[test]
fn the_fixture_extracts_the_numbers_the_spec_names() {
    let (c, tools) = extract(&fixture(), 7, &transfer_tools()).unwrap();

    assert_eq!(c.tool_calls, Some(1));
    assert_eq!(c.tool_failures, Some(0));
    assert_eq!(c.transferred, Some(true));
    assert_eq!(c.turns, Some(2));
    assert_eq!(c.lat_turn_avg_ms, Some(4553.5));
    assert_eq!(c.lat_turn_p95_ms, Some(6030.0));
    assert_eq!(c.cost_platform, Some(0.0248));
    assert_eq!(c.success_eval.as_deref(), Some("true"));

    let structured: Value = serde_json::from_str(c.structured.as_ref().unwrap()).unwrap();
    assert_eq!(structured["call_intent"], "general_info");

    // The rest of the mapping, so a regression in one column is not hidden by the eight above.
    assert_eq!(c.org_id, 7);
    assert_eq!(c.assistant_version.as_deref(), Some("v7"));
    assert_eq!(c.call_type.as_deref(), Some("inboundPhoneCall"));
    assert_eq!(c.ended_reason.as_deref(), Some("assistant-forwarded-call"));
    // A forwarded call ended cleanly; `transfer-error` is for forwards that broke.
    assert_eq!(c.ended_group.as_deref(), Some("assistant"));
    assert_eq!(c.transfer_destination.as_deref(), Some("+15550000001"));
    assert_eq!(c.lat_turn_p50_ms, Some(3077.0));
    assert_eq!(c.llm_prompt_tokens, Some(30002));
    assert_eq!(c.tts_characters, Some(199));
    assert!((c.duration_s.unwrap() - 29.799).abs() < 1e-9);
    assert!((c.cost_analysis.unwrap() - 0.0413).abs() < 1e-9);
    assert_eq!(
        c.recording_url.as_deref(),
        Some("https://example.invalid/recordings/c01-mono.wav")
    );
    // The caller owns the clock; extract stays pure.
    assert_eq!(c.synced_at, None);

    assert_eq!(tools.len(), 1);
    let t = &tools[0];
    assert_eq!(t.name.as_deref(), Some("acmeTransferAssistant_SpringfieldProd"));
    assert_eq!(t.failed, Some(false));
    assert_eq!(t.seconds_from_start, Some(27.333));
    assert_eq!(t.arguments.as_deref(), Some(r#"{"destination": "+15550000001"}"#));
    assert_eq!(t.result_excerpt.as_deref(), Some("Transfer initiated."));
}

// --- `slim` is the call's timeline, and nothing else (S-110) -----------------------------

fn timeline_of(raw: &Value) -> (String, Vec<Value>) {
    let (c, _) = extract(raw, 1, &transfer_tools()).unwrap();
    let slim = c.slim.unwrap();
    let s: Value = serde_json::from_str(&slim).unwrap();
    let events = s["timeline"].as_array().unwrap().clone();
    (slim, events)
}

/// Two keys at the top, five on every event, and no others anywhere. The five are
/// always all there: a field the provider did not report is `null`, not missing.
#[test]
fn slim_holds_a_version_and_a_timeline_of_five_keys() {
    let (slim, events) = timeline_of(&fixture());
    assert!(slim.len() < 6_144, "slim was {} bytes", slim.len());

    let s: Value = serde_json::from_str(&slim).unwrap();
    let top: Vec<&str> = s.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(top, ["timeline", "v"]);
    assert_eq!(s["v"], 2);

    assert!(!events.is_empty());
    for e in &events {
        let keys: Vec<&str> = e.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["at_s", "failed", "name", "role", "text"], "{e}");
    }
}

/// The fixture call, as it happened: greeted, asked, answered, asked again, transferred.
#[test]
fn the_timeline_is_the_call_in_order_and_in_our_words() {
    let (_, events) = timeline_of(&fixture());

    let roles: Vec<&str> = events.iter().map(|e| e["role"].as_str().unwrap()).collect();
    assert_eq!(
        roles,
        ["agent", "user", "agent", "user", "tool_call", "agent", "tool_result"]
    );

    assert_eq!(events[1]["at_s"], 7.274);
    assert_eq!(events[1]["text"], "Can I speak with someone at the front desk, please?");
    assert_eq!(events[1]["name"], Value::Null);
    assert_eq!(events[1]["failed"], Value::Null, "speech does not fail");

    let call = &events[4];
    assert_eq!(call["name"], "acmeTransferAssistant_SpringfieldProd");
    assert_eq!(call["at_s"], 27.333);
    assert_eq!(call["text"], r#"{"destination": "+15550000001"}"#);
    assert_eq!(call["failed"], false);

    let result = &events[6];
    assert_eq!(result["name"], "acmeTransferAssistant_SpringfieldProd");
    assert_eq!(result["text"], "Transfer initiated.");
    assert_eq!(result["at_s"], 29.661);
    assert_eq!(result["failed"], false);
}

/// The reason this is an allowlist (S-48). The provider adds a field, nobody here hears
/// about it, and a blob built by removals stores it. Neither a new key on the call, nor
/// one on a message, nor a message of a kind nobody has named, reaches the column.
#[test]
fn a_field_nobody_has_heard_of_does_not_survive() {
    let mut raw = fixture();
    raw["somethingShippedOnTuesday"] = json!({ "secret": "tuesday-top" });
    raw["artifact"]["somethingShippedOnTuesday"] = json!({ "secret": "tuesday-artifact" });
    raw["artifact"]["messages"][1]["somethingShippedOnTuesday"] = json!("tuesday-message");
    raw["artifact"]["messages"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "role": "whisper", "message": "tuesday-role", "secondsFromStart": 30 }));

    let (slim, events) = timeline_of(&raw);

    assert!(!slim.contains("tuesday"), "something unnamed was stored: {slim}");
    assert!(!slim.contains("somethingShippedOnTuesday"));
    assert_eq!(events.len(), timeline_of(&fixture()).1.len());
}

/// The caller's number is not one of the columns of `Call`, on purpose, and there is no
/// key in a timeline it could sit under. Nor is anything else the provider knows about
/// the caller, the line or the session.
#[test]
fn the_callers_number_does_not_land() {
    let (slim, _) = timeline_of(&fixture());

    assert!(
        !slim.contains("+15550000000"),
        "the caller's number is somewhere in the blob: {slim}"
    );
    for gone in ["customer", "forwardedPhoneNumber", "variableValues", "logUrl", "monitor"] {
        assert!(!slim.contains(gone), "slim still carries {gone}");
    }
}

/// The prompt is stored once per assistant version. A call does not carry a copy of it,
/// and since version 2 not a hash of it either: nothing read the hash.
#[test]
fn the_system_prompt_is_not_on_the_call() {
    let (slim, events) = timeline_of(&fixture());

    assert!(!slim.contains("service-desk voice assistant"), "the prompt is in slim");
    assert!(events.iter().all(|e| e["role"] != "system"));
    assert_eq!(sha256_hex(""), sha256_hex(""));
    assert_ne!(sha256_hex("a"), sha256_hex("b"));
}

/// An in-progress call has no artifact yet, so nothing has been reported about what
/// happened on it. That is no timeline — NULL — and not an empty one, which would say the
/// call was looked at and nothing happened. A call whose message list is there and empty
/// is the one that has an empty timeline.
#[test]
fn a_call_with_no_messages_reported_has_no_timeline() {
    let mut raw = fixture();
    raw.as_object_mut().unwrap().remove("artifact");
    let (c, _) = extract(&raw, 1, &transfer_tools()).unwrap();
    assert_eq!(c.slim, None);

    let mut raw = fixture();
    raw["artifact"]["messages"] = json!([]);
    let (c, _) = extract(&raw, 1, &transfer_tools()).unwrap();
    assert_eq!(c.slim.as_deref(), Some(r#"{"v":2,"timeline":[]}"#));
}

/// A tool that never answered has a call on the timeline, no result, and an outcome
/// nobody knows — `null`, which is not `false`.
#[test]
fn a_tool_call_with_no_result_is_on_the_timeline_with_no_outcome() {
    let mut raw = fixture();
    raw["artifact"]["messages"]
        .as_array_mut()
        .unwrap()
        .retain(|m| m["role"] != "tool_call_result");

    let (_, events) = timeline_of(&raw);

    let call = events.iter().find(|e| e["role"] == "tool_call").unwrap();
    assert_eq!(call["failed"], Value::Null);
    assert!(events.iter().all(|e| e["role"] != "tool_result"));
}

/// A long tool answer is kept as the excerpt the column keeps, not whole.
#[test]
fn a_tool_result_is_an_excerpt() {
    let mut raw = fixture();
    let long = "x".repeat(4_000);
    for m in raw["artifact"]["messages"].as_array_mut().unwrap() {
        if m["role"] == "tool_call_result" {
            m["result"] = json!(long);
        }
    }

    let (_, events) = timeline_of(&raw);

    let result = events.iter().find(|e| e["role"] == "tool_result").unwrap();
    assert_eq!(result["text"].as_str().unwrap().len(), 500);
}

/// The rule the whole extractor exists to keep: absent is not zero.
#[test]
fn everything_missing_stays_null() {
    let (c, tools) = extract(&json!({ "id": "c1" }), 1, &none()).unwrap();

    assert_eq!(c.id, "c1");
    assert_eq!(c.cost, None);
    assert_eq!(c.cost_platform, None);
    assert_eq!(c.cost_analysis, None);
    assert_eq!(c.duration_s, None);
    assert_eq!(c.turns, None);
    assert_eq!(c.tool_calls, None);
    assert_eq!(c.tool_failures, None);
    assert_eq!(c.transferred, None);
    assert_eq!(c.lat_turn_avg_ms, None);
    assert_eq!(c.lat_turn_p50_ms, None);
    assert_eq!(c.lat_turn_p95_ms, None);
    assert_eq!(c.turn_latencies, None);
    assert_eq!(c.ended_group, None);
    assert_eq!(c.recording_url, None);
    assert!(tools.is_empty());
}

/// An in-progress call has an artifact, just an empty one. Counts are 0, not NULL, because
/// the arrays are really there and really empty.
#[test]
fn an_empty_artifact_counts_zero_but_a_missing_one_stays_null() {
    let empty = json!({
        "id": "c1",
        "artifact": { "messages": [], "performanceMetrics": { "turnLatencies": [] } }
    });
    let (c, _) = extract(&empty, 1, &none()).unwrap();
    assert_eq!(c.tool_calls, Some(0));
    assert_eq!(c.tool_failures, Some(0));
    assert_eq!(c.turns, Some(0));
    // Still no latency samples, so the percentiles have nothing to report.
    assert_eq!(c.lat_turn_p95_ms, None);
}

#[test]
fn a_transfer_tool_counts_even_when_the_ended_reason_does_not() {
    let raw = json!({
        "id": "c1",
        "endedReason": "customer-ended-call",
        "artifact": { "messages": [{
            "role": "tool_calls",
            "toolCalls": [{ "id": "t1", "function": { "name": "acmeTransferAssistant_SpringfieldProd" } }]
        }]}
    });
    assert_eq!(extract(&raw, 1, &transfer_tools()).unwrap().0.transferred, Some(true));
    // The same call, if that tool were not a transfer tool for this org.
    assert_eq!(extract(&raw, 1, &none()).unwrap().0.transferred, Some(false));
}

#[test]
fn a_destination_number_alone_is_a_transfer() {
    let raw = json!({ "id": "c1", "destination": { "type": "number", "number": "+15550000001" } });
    assert_eq!(extract(&raw, 1, &none()).unwrap().0.transferred, Some(true));
}

/// No evidence means "no" for a finished call and "not yet" for a running one.
#[test]
fn no_evidence_is_false_once_ended_and_null_while_running() {
    let ended = json!({ "id": "c1", "status": "ended", "endedReason": "customer-ended-call" });
    assert_eq!(extract(&ended, 1, &none()).unwrap().0.transferred, Some(false));

    let running = json!({ "id": "c1", "status": "in-progress" });
    assert_eq!(extract(&running, 1, &none()).unwrap().0.transferred, None);
}

#[test]
fn an_empty_or_complaining_result_is_a_failure() {
    let raw = json!({ "id": "c1", "artifact": { "messages": [
        { "role": "tool_calls", "toolCalls": [
            { "id": "t1", "function": { "name": "a" } },
            { "id": "t2", "function": { "name": "b" } },
            { "id": "t3", "function": { "name": "c" } },
            { "id": "t4", "function": { "name": "d" } }
        ]},
        { "role": "tool_call_result", "toolCallId": "t1", "result": "Booked." },
        { "role": "tool_call_result", "toolCallId": "t2", "result": "  " },
        { "role": "tool_call_result", "toolCallId": "t3", "result": "Upstream ERROR 500" },
        { "role": "tool_call_result", "toolCallId": "t4", "result": "Lookup Failed" }
    ]}});
    let (c, tools) = extract(&raw, 1, &none()).unwrap();

    assert_eq!(c.tool_calls, Some(4));
    assert_eq!(c.tool_failures, Some(3));
    let flags: Vec<_> = tools.iter().map(|t| t.failed).collect();
    assert_eq!(flags, vec![Some(false), Some(true), Some(true), Some(true)]);
}

/// A tool that never came back is unknown, not failed.
#[test]
fn a_tool_call_with_no_result_is_null_not_failed() {
    let raw = json!({ "id": "c1", "artifact": { "messages": [
        { "role": "tool_calls", "toolCalls": [{ "id": "t1", "function": { "name": "a" } }] }
    ]}});
    let (c, tools) = extract(&raw, 1, &none()).unwrap();
    assert_eq!(c.tool_calls, Some(1));
    assert_eq!(c.tool_failures, Some(0));
    assert_eq!(tools[0].failed, None);
    assert_eq!(tools[0].result_excerpt, None);
}

#[test]
fn duration_needs_both_ends() {
    let both = json!({
        "id": "c1",
        "startedAt": "2026-09-03T17:24:27.607Z",
        "endedAt": "2026-09-03T17:24:57.406Z"
    });
    assert!((extract(&both, 1, &none()).unwrap().0.duration_s.unwrap() - 29.799).abs() < 1e-9);

    let open = json!({ "id": "c1", "startedAt": "2026-09-03T17:24:27.607Z" });
    assert_eq!(extract(&open, 1, &none()).unwrap().0.duration_s, None);

    let junk = json!({ "id": "c1", "startedAt": "yesterday", "endedAt": "today" });
    assert_eq!(extract(&junk, 1, &none()).unwrap().0.duration_s, None);
}

#[test]
fn a_call_without_an_id_is_an_error() {
    let err = extract(&json!({ "status": "ended" }), 1, &none()).unwrap_err();
    assert!(err.to_string().contains("no id"), "error was: {err}");
}
