//! S-110: the timeline's own shape, apart from any source that writes one.

use graphify::timeline::{self, Event, Role, ToolRow};
use serde_json::{json, Value};

fn tool<'a>(name: &'a str, at: Option<f64>, failed: Option<bool>, result: Option<&'a str>) -> ToolRow<'a> {
    ToolRow { name: Some(name), seconds_from_start: at, failed, arguments: Some("{}"), result_excerpt: result }
}

#[test]
fn what_is_written_is_read_back_the_same() {
    let events = vec![
        Event::said(Role::User, Some(1.5), "hello"),
        Event { at_s: None, role: Role::ToolResult, text: None, name: Some("t".into()), failed: Some(true) },
    ];

    let slim = timeline::slim(events.clone());

    assert_eq!(timeline::stored(Some(&slim)), Some(events));
}

/// The five keys, with a `null` where a source had nothing — never a key left out.
#[test]
fn every_event_is_written_with_all_five_keys() {
    let slim = timeline::slim(vec![Event::said(Role::System, None, "line busy")]);

    let v: Value = serde_json::from_str(&slim).unwrap();
    assert_eq!(
        v,
        json!({ "v": 2, "timeline": [
            { "at_s": null, "role": "system", "text": "line busy", "name": null, "failed": null }
        ]})
    );
}

/// What a `slim` column can hold that is not a timeline: nothing, the blob every row had
/// before this version, a later version, a sixth key, text that is not JSON. None of them
/// is read as one — the reader falls back to the columns instead of half-trusting it.
#[test]
fn anything_that_is_not_this_versions_timeline_is_not_read_as_one() {
    for not_one in [
        None,
        Some(r#"{"analysis":{},"artifact":{"messages":[]}}"#),
        Some(r#"{"v":1,"timeline":[]}"#),
        Some(r#"{"v":3,"timeline":[]}"#),
        Some(r#"{"v":2,"timeline":[],"customer":{"number":"+15550000000"}}"#),
        Some(r#"{"v":2,"timeline":[{"at_s":null,"role":"user","text":"hi","name":null,"failed":null,"phone":"+15550000000"}]}"#),
        Some(r#"{"v":2,"timeline":[{"at_s":null,"role":"caller","text":"hi","name":null,"failed":null}]}"#),
        Some("not json"),
    ] {
        assert_eq!(timeline::stored(not_one), None, "{not_one:?}");
    }
    assert_eq!(timeline::stored(Some(r#"{"v":2,"timeline":[]}"#)), Some(vec![]));
}

/// From the columns: the transcript's turns in order, by the rule engine's own parser,
/// then the tool calls. A continuation line stays with the turn it continues.
#[test]
fn the_columns_make_a_timeline_of_speech_then_tools() {
    let transcript = "AI: Thanks for calling.\nUser: I need a person.\nIt is about: my booking.\nSystem: transferred";
    let tools = [tool("lookup", Some(4.0), Some(false), Some("found")), tool("move", None, None, None)];

    let events = timeline::from_columns(Some(transcript), &tools);

    let seen: Vec<(Role, Option<&str>)> = events.iter().map(|e| (e.role, e.text.as_deref())).collect();
    assert_eq!(
        seen,
        [
            (Role::Agent, Some("Thanks for calling.")),
            (Role::User, Some("I need a person.\nIt is about: my booking.")),
            (Role::System, Some("transferred")),
            (Role::ToolCall, Some("{}")),
            (Role::ToolResult, Some("found")),
            (Role::ToolCall, Some("{}")),
        ]
    );
    // Speech from a transcript has no time, and is not given one.
    assert!(events[..3].iter().all(|e| e.at_s.is_none()));
    assert_eq!(events[3].at_s, Some(4.0));
    // A tool nobody reported the outcome of has none, and no result event either.
    assert_eq!(events[5].failed, None);
}

#[test]
fn a_call_with_nothing_said_and_no_tools_has_an_empty_timeline() {
    assert_eq!(timeline::from_columns(None, &[]), vec![]);
    assert_eq!(timeline::slim(vec![]), r#"{"v":2,"timeline":[]}"#);
}

/// The file source writes one too, from the record's turns and tool calls.
#[test]
fn an_imported_record_carries_a_timeline() {
    let record = json!({
        "id": "r-1",
        "created_at": graphify::now(),
        "turns": [
            { "role": "agent", "text": "Hello." },
            { "role": "user", "text": "Hi." }
        ],
        "tool_calls": [{ "name": "lookup", "seconds_from_start": 2.5, "failed": true, "result": "error: none" }]
    });

    let call = graphify::import::record(&record, 1).unwrap().call;

    let events = timeline::stored(call.slim.as_deref()).expect("an imported call has no timeline");
    let roles: Vec<Role> = events.iter().map(|e| e.role).collect();
    assert_eq!(roles, [Role::Agent, Role::User, Role::ToolCall, Role::ToolResult]);
    assert_eq!(events[2].failed, Some(true));
    assert_eq!(events[2].at_s, Some(2.5));
}

/// The seam's rule, for this file too: it describes what every source writes, so it names
/// none of them and reads none of their JSON.
#[test]
fn the_timeline_names_no_provider() {
    let text = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/timeline.rs"),
    )
    .unwrap()
    .to_lowercase();

    assert!(text.len() > 500);
    for word in ["vapi", "retell", "eleven", "twilio", "bland", "serde_json::value", "secondsfromstart"] {
        assert!(!text.contains(word), "timeline.rs names {word}");
    }
}
