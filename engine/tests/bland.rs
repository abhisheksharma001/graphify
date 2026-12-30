//! S-123: the Bland connector.
//!
//! **Nothing here has seen the live service.** The fixture is hand-written from Bland's
//! published API reference and says so in its own first lines; these tests hold the
//! connector to that reference and to the rules every connector inherits. What they
//! cannot show is that the reference and the service agree.
//!
//! In four parts: the conformance kit over the fixture; the mapping, one rule at a time,
//! with a "missing is NULL" test per numeric column; the wire — paging, an empty account,
//! a refused key, an answer in a shape nobody expected, and what actually left the
//! process; and the registry, the key and one whole sync.

mod kit;

use assert_cmd::Command;
use chrono::{Duration as Span, SecondsFormat, Utc};
use graphify::bland::{account_at, fetch_calls_at, FetchOpts, Retry};
use graphify::db::{Db, Org};
use graphify::secrets::Secrets;
use graphify::source::{Checked, Field, Record, Scope, Source, Window, USD};
use graphify::sources::{self, bland::record, bland::Bland};
use graphify::sync::{self, Opts};
use graphify::timeline::{self, Role};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;
use tempfile::TempDir;
use wiremock::matchers::{any, method, path, path_regex, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const FIXTURE: &str = include_str!("fixtures/bland_calls.json");

/// Retries with no real waiting, so the exhaustion test costs milliseconds.
const FAST: Retry = Retry { max: 5, base_ms: 0 };
const ONCE: Retry = Retry { max: 0, base_ms: 0 };

/// A key unlike anything an error could say by accident.
const SENTINEL: &str = "sk-bland-sentinel-Zq7Xw9Lm2Vb5Kj8";

const ORG: i64 = 7;
const NONE: Vec<String> = Vec::new();

const FULL: &str = "00000000-0000-4000-8000-000000000003";
const BARE: &str = "00000000-0000-4000-8000-000000000002";
const UNANSWERED: &str = "00000000-0000-4000-8000-000000000001";

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).unwrap()
}

/// One of the fixture's calls, as `GET /v1/calls/{call_id}` would hand it over.
fn detail(id: &str) -> Value {
    fixture()["details"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["call_id"] == id)
        .unwrap_or_else(|| panic!("the fixture has no call {id}"))
        .clone()
}

/// A mock that serves the fixture: the list, and each call under its own id.
async fn served() -> MockServer {
    let fixture = fixture();
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/calls"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&fixture["list"]))
        .mount(&server)
        .await;
    for call in fixture["details"].as_array().unwrap() {
        Mock::given(method("GET"))
            .and(path(format!("/v1/calls/{}", call["call_id"].as_str().unwrap())))
            .respond_with(ResponseTemplate::new(200).set_body_json(call))
            .mount(&server)
            .await;
    }
    server
}

fn window(last: usize, since: Option<&str>) -> Window {
    Window {
        last,
        since: since.map(str::to_string),
    }
}

async fn faults(source: &dyn Source, window: &Window) -> Vec<String> {
    let transfer_tools = HashSet::new();
    let scope = Scope {
        org_id: ORG,
        transfer_tools: &transfer_tools,
    };
    kit::check(source, window, &scope).await
}

async fn records(source: &dyn Source, window: &Window) -> Vec<Record> {
    let transfer_tools = HashSet::new();
    let scope = Scope {
        org_id: ORG,
        transfer_tools: &transfer_tools,
    };
    source.calls(window, &scope).await.unwrap()
}

fn ids(records: &[Record]) -> Vec<&str> {
    records.iter().map(|r| r.call.id.as_str()).collect()
}

/// Everything an error says, both the way a person is shown it and the way a log is.
fn said(err: &anyhow::Error) -> String {
    format!("{err:#}\n{err:?}")
}

/// What was asked for, one line per request, in the order it left.
async fn asked(server: &MockServer) -> Vec<String> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|r| match r.url.query() {
            Some(q) => format!("{} {}?{q}", r.method, r.url.path()),
            None => format!("{} {}", r.method, r.url.path()),
        })
        .collect()
}

// ---------------------------------------------------------------------------
// The fixture, and the kit over it.
// ---------------------------------------------------------------------------

/// A hand-written fixture that did not say so would read as a recorded one. The label is
/// in the file itself, so it cannot be separated from what it labels.
#[test]
fn the_fixture_says_it_is_synthetic_and_what_it_was_drawn_from() {
    let fixture = fixture();

    assert_eq!(fixture["synthetic"], true);
    let about = fixture["about"].as_str().unwrap();
    assert!(about.contains("NOT a recorded response"), "{about}");
    assert!(about.contains("never run against Bland's live API"), "{about}");

    let drawn_from: Vec<&str> =
        fixture["drawn_from"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(drawn_from.iter().any(|s| s.contains("CINTELLILABS/docs @ 42a82fc")), "{drawn_from:?}");
    assert!(drawn_from.iter().any(|s| s.contains("bland-cli 0.10.1")), "{drawn_from:?}");

    // And the list and the calls are the same calls: a detail nobody listed, or a listed
    // call with no detail, would be a fixture the tests below only half read.
    let listed: Vec<&str> =
        fixture["list"]["calls"].as_array().unwrap().iter().filter_map(|c| c["call_id"].as_str()).collect();
    let detailed: Vec<&str> =
        fixture["details"].as_array().unwrap().iter().filter_map(|c| c["call_id"].as_str()).collect();
    assert_eq!(listed, [FULL, BARE, UNANSWERED]);
    assert_eq!(listed, detailed);
}

#[tokio::test]
async fn it_conforms_on_its_fixture() {
    let server = served().await;
    let source = Bland::at(server.uri(), "k");

    assert_eq!(faults(&source, &window(50, None)).await, NONE);
    assert_eq!(ids(&records(&source, &window(50, None)).await), [FULL, BARE, UNANSWERED]);

    // Narrowed each way on its own, it still does — and it really was narrowed.
    assert_eq!(faults(&source, &window(1, None)).await, NONE);
    assert_eq!(ids(&records(&source, &window(1, None)).await), [FULL]);

    // The bare call was created in exactly this millisecond, and "after" is strict.
    let later = window(50, Some("2026-12-27T09:40:02.118Z"));
    assert_eq!(faults(&source, &later).await, NONE);
    assert_eq!(ids(&records(&source, &later).await), [FULL]);
}

// ---------------------------------------------------------------------------
// The mapping.
// ---------------------------------------------------------------------------

#[test]
fn it_maps_what_the_reference_documents() {
    let Record { call, tools } = record(&detail(FULL), ORG).unwrap();

    assert_eq!(call.id, FULL, "the id is Bland's own, unchanged");
    assert_eq!(call.org_id, ORG);
    // Microseconds and an offset in; milliseconds, UTC and a fixed width out.
    assert_eq!(call.created_at.as_deref(), Some("2026-12-27T10:03:18.025Z"));
    assert_eq!(call.started_at.as_deref(), Some("2026-12-27T10:03:25.000Z"));
    // `corrected_duration` is "88" and `call_length` is 1.5 minutes: the corrected one.
    assert_eq!(call.duration_s, Some(88.0));
    assert_eq!(call.ended_reason.as_deref(), Some("ASSISTANT"), "Bland's word, verbatim");
    assert_eq!(call.ended_group.as_deref(), Some("assistant"));
    assert_eq!(call.cost, Some(0.135));
    assert_eq!(call.cost_currency.as_deref(), Some(USD));
    assert_eq!(call.transferred, Some(true));
    assert_eq!(call.transfer_destination.as_deref(), Some("+15555550199"));
    assert_eq!(call.call_type.as_deref(), Some("outbound"));
    assert_eq!(call.status.as_deref(), Some("completed"));
    assert_eq!(call.assistant_id.as_deref(), Some("00000000-0000-4000-8000-0000000000aa"));
    assert_eq!(call.assistant_version.as_deref(), Some("3"));
    assert!(call.summary.as_deref().is_some_and(|s| s.starts_with("The caller asked")));
    assert_eq!(
        serde_json::from_str::<Value>(call.structured.as_deref().unwrap()).unwrap(),
        json!({ "intent": "reschedule", "asked_for_a_person": true })
    );
    assert_eq!(
        call.recording_url.as_deref(),
        Some("https://recordings.example.invalid/00000000-0000-4000-8000-000000000003.mp3")
    );
    assert_eq!(
        call.transcript.as_deref(),
        Some(
            "AI: Thanks for calling. How can I help?\n\
             User: I need to move my booking, and I would like to speak to a person.\n\
             AI: Of course. I am transferring you to the front desk now."
        )
    );

    // What the payload has no key for stays NULL, and no tool row is made up.
    assert!(tools.is_empty());
    assert_eq!((call.tool_calls, call.tool_failures, call.turns), (None, None, None));
    assert_eq!(call.ended_at, None, "`end_at` is when the call would have been cut off");
    assert_eq!(call.phone_number_id, None, "a phone number is not an id, and is not kept");
    assert_eq!(call.synced_at, None);
}

/// The timeline keeps the two rows that are neither side's, as system lines, and times
/// every row from when the call connected.
#[test]
fn the_timeline_is_the_call_in_order_and_in_our_words() {
    let call = record(&detail(FULL), ORG).unwrap().call;
    let events = timeline::stored(call.slim.as_deref()).expect("a version 2 timeline");

    let seen: Vec<(Role, Option<f64>)> = events.iter().map(|e| (e.role, e.at_s)).collect();
    assert_eq!(
        seen,
        [
            (Role::Agent, Some(2.25)),
            (Role::User, Some(6.5)),
            (Role::System, Some(8.0)),
            (Role::Agent, Some(9.75)),
            (Role::System, Some(11.0)),
        ]
    );
    assert_eq!(events[1].text.as_deref(), Some("I need to move my booking, and I would like to speak to a person."));
    assert!(events.iter().all(|e| e.name.is_none() && e.failed.is_none()), "speech has no tool");

    // None of the provider's shape survives: no row id, no phone number, no role word.
    let slim = call.slim.unwrap();
    for theirs in ["c_id", "transcript_id", "9000001", "+1555", "agent-action", "robot", "assistant"] {
        assert!(!slim.contains(theirs), "the timeline holds {theirs:?}: {slim}");
    }
}

/// The "missing is NULL" test for every column at once: a call that says nothing but its
/// id and its date.
#[test]
fn what_the_call_did_not_say_is_null_and_never_zero() {
    let Record { call, tools } = record(&detail(BARE), ORG).unwrap();

    assert_eq!(call.id, BARE);
    assert_eq!(call.created_at.as_deref(), Some("2026-12-27T09:40:02.118Z"));
    for field in Field::ALL {
        if *field == Field::CreatedAt {
            continue;
        }
        assert!(!field.is_filled(&call), "{} was given a value nobody reported", field.column());
    }
    assert_eq!(call.transferred, None, "not `false`: the call did not say");
    assert!(tools.is_empty());
}

/// One per numeric column the connector maps. This one is the cost: no `price` is no
/// cost and no unit — a `0` here is a call that cost nothing on the cost chart.
#[test]
fn a_call_with_no_price_has_no_cost_and_no_unit() {
    for raw in [
        json!({ "call_id": "c", "created_at": "2026-12-27T10:00:00+00:00" }),
        json!({ "call_id": "c", "created_at": "2026-12-27T10:00:00+00:00", "price": null }),
        json!({ "call_id": "c", "created_at": "2026-12-27T10:00:00+00:00", "price": "free" }),
        json!({ "call_id": "c", "created_at": "2026-12-27T10:00:00+00:00", "price": -0.02 }),
    ] {
        let call = record(&raw, ORG).unwrap().call;
        assert_eq!(call.cost, None, "{raw}");
        assert_eq!(call.cost_currency, None, "a unit with no amount is the unit of nothing: {raw}");
    }
}

/// And this one is the duration: neither key is no duration, not an instant call.
#[test]
fn a_call_with_no_length_has_no_duration() {
    for raw in [
        json!({ "call_id": "c", "created_at": "2026-12-27T10:00:00+00:00" }),
        json!({ "call_id": "c", "created_at": "2026-12-27T10:00:00+00:00",
                "call_length": null, "corrected_duration": null }),
        json!({ "call_id": "c", "created_at": "2026-12-27T10:00:00+00:00", "corrected_duration": "" }),
        json!({ "call_id": "c", "created_at": "2026-12-27T10:00:00+00:00", "call_length": -1 }),
    ] {
        assert_eq!(record(&raw, ORG).unwrap().call.duration_s, None, "{raw}");
    }
}

/// A zero the call itself states is a value. The unanswered call in the fixture says its
/// length was 0 and its price was 0, and that is what is stored — with the unit.
#[test]
fn a_zero_the_call_states_is_a_zero() {
    let call = record(&detail(UNANSWERED), ORG).unwrap().call;

    assert_eq!(call.duration_s, Some(0.0));
    assert_eq!(call.cost, Some(0.0));
    assert_eq!(call.cost_currency.as_deref(), Some(USD));
    // And the rest of what it did not say is still not said.
    assert_eq!(call.started_at, None);
    assert_eq!(call.transcript, None, "an empty list of rows is not a transcript");
    assert_eq!(call.summary, None);
    assert_eq!(call.structured, None);
    assert_eq!(call.recording_url, None);
    assert_eq!(call.assistant_id, None);
    assert_eq!(call.transferred, None);
    // No row was reported is NULL; a list that is there and empty is an empty timeline.
    assert_eq!(timeline::stored(call.slim.as_deref()), Some(vec![]));
}

#[test]
fn the_duration_is_the_corrected_seconds_and_else_the_length_in_minutes() {
    let duration = |extra: Value| {
        let mut raw = json!({ "call_id": "c", "created_at": "2026-12-27T10:00:00+00:00" });
        raw.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        record(&raw, ORG).unwrap().call.duration_s
    };

    // The reference types it as a string; the vendor's 2024 SDK typed it as a number.
    assert_eq!(duration(json!({ "corrected_duration": "45", "call_length": 9.0 })), Some(45.0));
    assert_eq!(duration(json!({ "corrected_duration": 45, "call_length": 9.0 })), Some(45.0));
    assert_eq!(duration(json!({ "corrected_duration": " 45.5 " })), Some(45.5));
    // Minutes, which the vendor's own CLI multiplies by sixty.
    assert_eq!(duration(json!({ "call_length": 0.75 })), Some(45.0));
    // A corrected duration that does not read as a number does not hide the length.
    assert_eq!(duration(json!({ "corrected_duration": "n/a", "call_length": 0.5 })), Some(30.0));
}

#[test]
fn why_a_call_ended_is_blands_word_and_one_of_the_eleven_groups() {
    let ended = |extra: Value| {
        let mut raw = json!({ "call_id": "c", "created_at": "2026-12-27T10:00:00+00:00" });
        raw.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let call = record(&raw, ORG).unwrap().call;
        (call.ended_reason, call.ended_group)
    };
    let both = |reason: &str, group: &str| (Some(reason.to_string()), Some(group.to_string()));

    // Who hung up, when the call says.
    assert_eq!(ended(json!({ "call_ended_by": "ASSISTANT", "status": "completed" })), both("ASSISTANT", "assistant"));
    assert_eq!(ended(json!({ "call_ended_by": "USER", "status": "completed" })), both("USER", "customer"));
    // Otherwise an outcome that is not a conversation.
    assert_eq!(ended(json!({ "status": "busy" })), both("busy", "customer"));
    assert_eq!(ended(json!({ "status": "no-answer", "call_ended_by": null })), both("no-answer", "customer"));
    // Words that do not say whose doing it was are `other`, and so is one nobody mapped.
    assert_eq!(ended(json!({ "status": "failed" })), both("failed", "other"));
    assert_eq!(ended(json!({ "status": "canceled" })), both("canceled", "other"));
    assert_eq!(ended(json!({ "call_ended_by": "SOMETHING_NEW" })), both("SOMETHING_NEW", "other"));
    // A status that is not a reason is no reason, and no reason is no group.
    assert_eq!(ended(json!({ "status": "completed" })), (None, None));
    assert_eq!(ended(json!({ "status": "unknown" })), (None, None));
    assert_eq!(ended(json!({})), (None, None));
}

/// `Some(false)` only when the platform positively says so, and Bland has no key that
/// does: a call with nowhere it was transferred to is "not said", not "no".
#[test]
fn a_transfer_is_a_yes_or_it_is_not_said() {
    let transfer = |to: Value| {
        let raw = json!({ "call_id": "c", "created_at": "2026-12-27T10:00:00+00:00",
                          "completed": true, "status": "completed", "transferred_to": to });
        let call = record(&raw, ORG).unwrap().call;
        (call.transferred, call.transfer_destination)
    };

    assert_eq!(transfer(json!("+15555550199")), (Some(true), Some("+15555550199".to_string())));
    assert_eq!(transfer(Value::Null), (None, None));
    assert_eq!(transfer(json!("")), (None, None));
}

#[test]
fn only_speech_is_in_the_transcript_and_a_row_nobody_named_is_nowhere() {
    let raw = json!({
        "call_id": "c", "created_at": "2026-12-27T10:00:00+00:00",
        "started_at": "2026-12-27T10:00:10+00:00",
        "transcripts": [
            { "created_at": "2026-12-27T10:00:09.400000+00:00", "user": "assistant", "text": "Hello?" },
            { "created_at": "2026-12-27T10:00:12+00:00", "user": "user", "text": "  Hi.  " },
            { "created_at": "2026-12-27T10:00:13+00:00", "user": "user", "text": "   " },
            { "created_at": "2026-12-27T10:00:14+00:00", "user": "robot", "text": "x".repeat(900) },
            { "created_at": "2026-12-27T10:00:15+00:00", "user": "narrator", "text": "a fifth kind" },
            { "created_at": "not a time", "user": "user", "text": "Still there?" },
            { "user": "assistant" }
        ]
    });
    let call = record(&raw, ORG).unwrap().call;

    assert_eq!(call.transcript.as_deref(), Some("AI: Hello?\nUser: Hi.\nUser: Still there?"));

    let events = timeline::stored(call.slim.as_deref()).unwrap();
    let seen: Vec<(Role, Option<f64>)> = events.iter().map(|e| (e.role, e.at_s)).collect();
    assert_eq!(
        seen,
        [
            // Before the second the call is said to have connected in: no time, not -0.6.
            (Role::Agent, None),
            (Role::User, Some(2.0)),
            (Role::System, Some(4.0)),
            (Role::User, None),
        ],
        "an empty row, a row with no text and a role outside the four are not events"
    );
    assert_eq!(events[2].text.as_ref().map(String::len), Some(500), "a system line is cut short");

    // With no start to count from, nothing is timed — and nothing is timed from the date
    // the request was created, which is a different instant.
    let mut unstarted = raw.clone();
    unstarted.as_object_mut().unwrap().remove("started_at");
    let events = timeline::stored(record(&unstarted, ORG).unwrap().call.slim.as_deref()).unwrap();
    assert!(events.iter().all(|e| e.at_s.is_none()), "{events:?}");
}

/// A call with no rows may still carry Bland's single string. It is read through the same
/// speakers, and text nobody can be credited with is not passed off as a transcript.
#[test]
fn a_call_with_no_rows_is_read_from_the_single_string() {
    let whole = |text: &str| {
        let raw = json!({ "call_id": "c", "created_at": "2026-12-27T10:00:00+00:00",
                          "concatenated_transcript": text });
        record(&raw, ORG).unwrap().call
    };

    let call = whole("user: Hello? \n assistant: Hi there! How can I help? \n user: Tomorrow, I think.");
    assert_eq!(
        call.transcript.as_deref(),
        Some("User: Hello?\nAI: Hi there! How can I help?\nUser: Tomorrow, I think.")
    );
    assert_eq!(call.slim, None, "no rows were reported, so there is no timeline to store");

    assert_eq!(whole("Hello? Hi there! How can I help?").transcript, None);
    assert_eq!(whole("").transcript, None);

    // Rows that hold no speech do not hide the string either — and the timeline is still
    // the rows that were sent, which here is one line that is neither side's.
    let raw = json!({
        "call_id": "c", "created_at": "2026-12-27T10:00:00+00:00",
        "transcripts": [{ "user": "robot", "text": "placeholder" }],
        "concatenated_transcript": "assistant: Hello?"
    });
    let call = record(&raw, ORG).unwrap().call;
    assert_eq!(call.transcript.as_deref(), Some("AI: Hello?"));
    let events = timeline::stored(call.slim.as_deref()).unwrap();
    assert_eq!(events.iter().map(|e| e.role).collect::<Vec<_>>(), [Role::System]);
}

#[test]
fn a_recording_is_a_url_or_it_is_nothing() {
    let recording = |url: Value| {
        let raw = json!({ "call_id": "c", "created_at": "2026-12-27T10:00:00+00:00", "recording_url": url });
        record(&raw, ORG).unwrap().call.recording_url
    };

    assert_eq!(recording(json!("https://x.example.invalid/a.mp3")), Some("https://x.example.invalid/a.mp3".into()));
    assert_eq!(recording(json!("data:audio/wav;base64,UklGRg==")), None);
    assert_eq!(recording(json!("s3://bucket/a.mp3")), None);
    assert_eq!(recording(Value::Null), None);
}

/// Every form of instant the reference shows, and one in another zone, come out in the
/// one fixed-width UTC shape — and what is not an instant is not stored as one.
#[test]
fn instants_are_utc_milliseconds_and_fixed_width() {
    let at = |created: &str, started: Value| {
        let raw = json!({ "call_id": "c", "created_at": created, "started_at": started });
        record(&raw, ORG).map(|r| (r.call.created_at, r.call.started_at))
    };

    let (created, started) =
        at("2023-12-21T23:25:14.801193+00:00", json!("2024-04-27T23:51:25+00:00")).unwrap();
    assert_eq!(created.as_deref(), Some("2023-12-21T23:25:14.801Z"));
    assert_eq!(started.as_deref(), Some("2024-04-27T23:51:25.000Z"));

    let (created, started) =
        at("2026-12-27T15:33:00+05:30", json!("2026-12-27T10:03:25.000Z")).unwrap();
    assert_eq!(created.as_deref(), Some("2026-12-27T10:03:00.000Z"));
    assert_eq!(started.as_deref(), Some("2026-12-27T10:03:25.000Z"));

    // A start that does not read as an instant is not reported; it is not passed through.
    let (_, started) = at("2026-12-27T10:00:00+00:00", json!("yesterday")).unwrap();
    assert_eq!(started, None);
}

/// A call that cannot be keyed, or cannot be dated, is an error and not a row: retention
/// deletes by `created_at` and never reaches a row without one.
#[test]
fn a_call_with_no_id_or_no_date_is_refused() {
    let no_id = record(&json!({ "created_at": "2026-12-27T10:00:00+00:00" }), ORG).unwrap_err();
    assert!(said(&no_id).contains("no call_id"), "{no_id:#}");

    for raw in [
        json!({ "call_id": "c-9" }),
        json!({ "call_id": "c-9", "created_at": null }),
        json!({ "call_id": "c-9", "created_at": "1766829600" }),
    ] {
        let err = record(&raw, ORG).unwrap_err();
        assert!(said(&err).contains("call c-9 came back with no created_at"), "{err:#}");
    }

    // The reference's field table calls the id a number. A number is taken as its own text.
    let numbered = record(&json!({ "call_id": 7395694, "created_at": "2026-12-27T10:00:00+00:00" }), ORG);
    assert_eq!(numbered.unwrap().call.id, "7395694");
}

// ---------------------------------------------------------------------------
// The wire: what is asked for, in what order, and what is done with the answer.
// ---------------------------------------------------------------------------

/// `n` list rows counting down from `top`, newest first, a second apart.
fn rows(top: u32, n: u32) -> Vec<Value> {
    (0..n).map(|i| json!({ "call_id": format!("call-{:04}", top - i), "created_at": at(top - i) })).collect()
}

/// The instant row `seq` was created at, as Bland writes one.
fn at(seq: u32) -> String {
    format!("2026-12-01T00:{:02}:{:02}.000000+00:00", seq / 60, seq % 60)
}

/// The same instant in the shape `sync` hands a source as `since`.
fn since(seq: u32) -> String {
    format!("2026-12-01T00:{:02}:{:02}.000Z", seq / 60, seq % 60)
}

fn list(rows: Vec<Value>, total: usize) -> Value {
    json!({ "total_count": total, "count": rows.len(), "calls": rows })
}

/// Any call asked for by id, answered with its id and a date. What a list test needs of a
/// detail, and no more.
async fn serve_any_detail(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path_regex(r"^/v1/calls/call-\d{4}$"))
        .respond_with(|req: &Request| {
            let id = req.url.path().rsplit('/').next().unwrap().to_string();
            let seq: u32 = id.trim_start_matches("call-").parse().unwrap();
            ResponseTemplate::new(200).set_body_json(json!({ "call_id": id, "created_at": at(seq) }))
        })
        .mount(server)
        .await;
}

fn opts(last: usize, since: Option<String>) -> FetchOpts {
    FetchOpts { last, since }
}

fn call_ids(calls: &[Value]) -> Vec<&str> {
    calls.iter().map(|c| c["call_id"].as_str().unwrap()).collect()
}

/// A list of `n` calls, newest first, that honours `from`, hands over at most `cap` rows
/// whatever `limit` asked for, and states `total` — or states nothing.
async fn serve_list(server: &MockServer, n: u32, cap: usize, total: Option<usize>) {
    Mock::given(method("GET"))
        .and(path("/v1/calls"))
        .respond_with(move |req: &Request| {
            let asked = |name: &str| {
                req.url.query_pairs().find(|(k, _)| k == name).and_then(|(_, v)| v.parse::<usize>().ok())
            };
            let (from, limit) = (asked("from").unwrap_or(0), asked("limit").unwrap_or(1000));
            let page: Vec<Value> = rows(n, n).into_iter().skip(from).take(limit.min(cap)).collect();
            ResponseTemplate::new(200).set_body_json(match total {
                Some(total) => list(page, total),
                None => json!({ "calls": page }),
            })
        })
        .mount(server)
        .await;
}

fn lists(asked: &[String]) -> Vec<&str> {
    asked.iter().map(String::as_str).filter(|l| l.starts_with("GET /v1/calls?")).collect()
}

/// Pages of 100 then 30 from a list that states no total, asking for 250: the walk moves
/// by index, and a page that comes back short is the last one.
#[tokio::test]
async fn the_list_is_walked_by_index_until_a_page_comes_back_short() {
    let server = MockServer::start().await;
    for (from, page) in [("0", rows(1000, 100)), ("100", rows(900, 30))] {
        Mock::given(method("GET"))
            .and(path("/v1/calls"))
            .and(query_param("from", from))
            .and(query_param("limit", "100"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "calls": page })))
            .mount(&server)
            .await;
    }
    serve_any_detail(&server).await;

    let calls = fetch_calls_at(&server.uri(), "k", &opts(250, None), FAST).await.unwrap();

    assert_eq!(calls.len(), 130);
    assert_eq!(calls[0]["call_id"], "call-1000", "newest must stay first");
    assert_eq!(calls[129]["call_id"], "call-0871");
    let asked = asked(&server).await;
    assert_eq!(asked[..2], ["GET /v1/calls?from=0&limit=100", "GET /v1/calls?from=100&limit=100"]);
    assert_eq!(asked.len(), 2 + 130, "two pages, and each call read once by id");
    assert_eq!(asked[2], "GET /v1/calls/call-1000");
}

/// A full last page is followed by a page that says so: the total the list reports ends
/// the walk without one more request for nothing.
#[tokio::test]
async fn the_total_the_list_reports_ends_the_walk() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/calls"))
        .and(query_param("from", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(list(rows(100, 100), 100)))
        .mount(&server)
        .await;
    serve_any_detail(&server).await;

    let calls = fetch_calls_at(&server.uri(), "k", &opts(250, None), FAST).await.unwrap();

    assert_eq!(calls.len(), 100);
    let lists = asked(&server).await.iter().filter(|l| l.starts_with("GET /v1/calls?")).count();
    assert_eq!(lists, 1);
}

/// The reason the total is believed before the size of a page. A service that hands over
/// forty rows when asked for a hundred has not run out: stopping there would leave sixty
/// calls unsynced for good — the next sync asks only for calls newer than the newest one
/// stored — and nothing would say so.
#[tokio::test]
async fn a_short_page_is_not_the_end_while_the_list_says_there_are_more() {
    let server = MockServer::start().await;
    serve_list(&server, 100, 40, Some(100)).await;
    serve_any_detail(&server).await;

    let calls = fetch_calls_at(&server.uri(), "k", &opts(250, None), FAST).await.unwrap();

    assert_eq!(calls.len(), 100);
    assert_eq!((calls[0]["call_id"].as_str(), calls[99]["call_id"].as_str()), (Some("call-0100"), Some("call-0001")));
    let asked = asked(&server).await;
    assert_eq!(
        lists(&asked),
        ["GET /v1/calls?from=0&limit=100", "GET /v1/calls?from=40&limit=100", "GET /v1/calls?from=80&limit=100"]
    );
    assert_eq!(asked.len(), 3 + 100);
}

/// What that costs. A total that says more than the list will hand over is one request
/// for a page with nothing on it, and then the walk is over.
#[tokio::test]
async fn a_total_that_overstates_costs_one_request_and_no_more() {
    let server = MockServer::start().await;
    serve_list(&server, 130, 1000, Some(5000)).await;
    serve_any_detail(&server).await;

    let (base, all) = (server.uri(), opts(250, None));
    let walk = fetch_calls_at(&base, "k", &all, FAST);
    let calls = tokio::time::timeout(Duration::from_secs(20), walk).await.expect("the walk did not end").unwrap();

    assert_eq!(calls.len(), 130);
    assert_eq!(
        lists(&asked(&server).await),
        ["GET /v1/calls?from=0&limit=100", "GET /v1/calls?from=100&limit=100", "GET /v1/calls?from=130&limit=100"]
    );
}

#[tokio::test]
async fn last_caps_what_is_asked_for_and_what_is_read() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/calls"))
        .and(query_param("limit", "5"))
        .respond_with(ResponseTemplate::new(200).set_body_json(list(rows(40, 5), 40)))
        .mount(&server)
        .await;
    serve_any_detail(&server).await;

    let calls = fetch_calls_at(&server.uri(), "k", &opts(5, None), FAST).await.unwrap();

    assert_eq!(call_ids(&calls), ["call-0040", "call-0039", "call-0038", "call-0037", "call-0036"]);
    assert_eq!(asked(&server).await.len(), 1 + 5, "one page of five, and five calls");
}

/// `since` is "strictly after". A full page that reaches it ends the walk there, and only
/// the newer calls are read — the ones at or before it cost no request at all.
#[tokio::test]
async fn since_ends_the_walk_and_only_newer_calls_are_read() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/calls"))
        .respond_with(ResponseTemplate::new(200).set_body_json(list(rows(200, 100), 5000)))
        .mount(&server)
        .await;
    serve_any_detail(&server).await;

    let calls = fetch_calls_at(&server.uri(), "k", &opts(100, Some(since(150))), FAST).await.unwrap();

    assert_eq!(calls.len(), 50);
    assert_eq!(calls[0]["call_id"], "call-0200");
    assert_eq!(calls[49]["call_id"], "call-0151", "call-0150 was created at `since`, not after it");
    let asked = asked(&server).await;
    assert_eq!(asked.iter().filter(|l| l.starts_with("GET /v1/calls?")).count(), 1, "{asked:?}");
    assert_eq!(asked.len(), 1 + 50);
}

/// Bland writes microseconds and `since` is milliseconds. A call in the same millisecond
/// as the newest one stored is that call, not a newer one; and one old row in the middle
/// of a page does not cost the newer row that follows it.
#[tokio::test]
async fn since_is_compared_as_an_instant_and_over_the_whole_page() {
    let server = MockServer::start().await;
    let page = vec![
        json!({ "call_id": "call-0009", "created_at": "2026-12-01T00:00:09.000000+00:00" }),
        json!({ "call_id": "call-0005", "created_at": "2026-12-01T00:00:05.801193+00:00" }),
        json!({ "call_id": "call-0008", "created_at": "2026-12-01T05:30:08+05:30" }),
    ];
    Mock::given(method("GET"))
        .and(path("/v1/calls"))
        .respond_with(ResponseTemplate::new(200).set_body_json(list(page, 3)))
        .mount(&server)
        .await;
    serve_any_detail(&server).await;

    // The same instant, as `sync` writes it and as a person in another zone might.
    for since in ["2026-12-01T00:00:05.801Z", "2026-12-01T05:30:05.801+05:30"] {
        let since = Some(since.to_string());
        let calls = fetch_calls_at(&server.uri(), "k", &opts(50, since.clone()), FAST).await.unwrap();
        assert_eq!(call_ids(&calls), ["call-0009", "call-0008"], "{since:?}");

        let source = Bland::at(server.uri(), "k");
        let found = records(&source, &window(50, since.as_deref())).await;
        assert_eq!(ids(&found), ["call-0009", "call-0008"], "{since:?}");
    }
}

/// The paging has never been seen to run. A service that took no notice of `from` would
/// hand back the first page for ever; the walk takes each call once and stops.
#[tokio::test]
async fn a_list_that_ignores_the_index_is_not_walked_for_ever() {
    let server = MockServer::start().await;
    // No total, and a full page every time, whatever was asked for.
    Mock::given(method("GET"))
        .and(path("/v1/calls"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "calls": rows(100, 100) })))
        .mount(&server)
        .await;
    serve_any_detail(&server).await;

    let (base, all) = (server.uri(), opts(250, None));
    let walk = fetch_calls_at(&base, "k", &all, FAST);
    let calls = tokio::time::timeout(Duration::from_secs(20), walk)
        .await
        .expect("the walk did not end")
        .unwrap();

    assert_eq!(calls.len(), 100, "each call once");
    let lists = asked(&server).await.iter().filter(|l| l.starts_with("GET /v1/calls?")).count();
    assert_eq!(lists, 2, "the page that added nothing was the last one asked for");
}

/// A call that arrives between two requests moves every row down by one, so the next page
/// starts with the row the last one ended on. It is taken once.
#[tokio::test]
async fn a_row_that_comes_back_twice_is_taken_once() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/calls"))
        .and(query_param("from", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "calls": rows(200, 100) })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/calls"))
        .and(query_param("from", "100"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "calls": rows(101, 20) })))
        .mount(&server)
        .await;
    serve_any_detail(&server).await;

    let calls = fetch_calls_at(&server.uri(), "k", &opts(250, None), FAST).await.unwrap();

    assert_eq!(calls.len(), 119, "call-0101 was on both pages");
    let mut unique: Vec<&str> = call_ids(&calls);
    unique.dedup();
    assert_eq!(unique.len(), 119);
}

#[tokio::test]
async fn an_empty_account_is_no_calls_and_not_an_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/calls"))
        .respond_with(ResponseTemplate::new(200).set_body_json(list(vec![], 0)))
        .mount(&server)
        .await;
    let source = Bland::at(server.uri(), "k");

    assert_eq!(faults(&source, &window(50, None)).await, NONE);
    assert!(records(&source, &window(50, None)).await.is_empty());
    assert_eq!(asked(&server).await, ["GET /v1/calls?from=0&limit=50", "GET /v1/calls?from=0&limit=50"]);
}

/// The other side of that: an answer with no list in it is not an empty account. A
/// connector that read "nothing I recognise" as "no calls" would pass every sync quietly.
#[tokio::test]
async fn an_answer_with_no_list_in_it_is_an_error_and_not_an_empty_account() {
    for body in [json!({ "count": 0 }), json!({ "calls": null }), json!({ "calls": "none" }), json!([])] {
        let server = MockServer::start().await;
        Mock::given(any()).respond_with(ResponseTemplate::new(200).set_body_json(&body)).mount(&server).await;

        let err = fetch_calls_at(&server.uri(), "k", &opts(10, None), FAST).await.unwrap_err();

        assert!(said(&err).contains("answered without a list of calls"), "{body}: {err:#}");
    }
}

#[tokio::test]
async fn a_401_is_not_retried_and_says_the_status_and_nothing_else() {
    let server = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({ "message": "Unauthorized" })))
        .mount(&server)
        .await;

    let err = fetch_calls_at(&server.uri(), SENTINEL, &opts(10, None), FAST).await.unwrap_err();

    assert_eq!(err.to_string(), "GET /v1/calls returned 401 Unauthorized");
    assert!(!said(&err).contains(SENTINEL));
    assert_eq!(server.received_requests().await.unwrap().len(), 1);

    // And through the source, which is what a sync and a settings page see.
    let source = Bland::at(server.uri(), SENTINEL);
    let said_by_kit = faults(&source, &window(10, None)).await;
    assert_eq!(said_by_kit, ["calls failed: GET /v1/calls returned 401 Unauthorized"]);
}

#[tokio::test]
async fn a_500_is_retried_and_a_429_wall_gives_up_after_the_budget() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/calls"))
        .respond_with(ResponseTemplate::new(500))
        .up_to_n_times(2)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/calls"))
        .respond_with(ResponseTemplate::new(200).set_body_json(list(rows(3, 3), 3)))
        .mount(&server)
        .await;
    serve_any_detail(&server).await;

    let calls = fetch_calls_at(&server.uri(), "k", &opts(10, None), FAST).await.unwrap();
    assert_eq!(calls.len(), 3);
    assert_eq!(asked(&server).await.len(), 3 + 3, "two failures, the page, and three calls");

    let wall = MockServer::start().await;
    Mock::given(any()).respond_with(ResponseTemplate::new(429)).mount(&wall).await;
    let err = fetch_calls_at(&wall.uri(), "k", &opts(10, None), FAST).await.unwrap_err();
    assert_eq!(err.to_string(), "GET /v1/calls kept failing after 5 retries");
    assert_eq!(wall.received_requests().await.unwrap().len(), 6);
}

/// The vendor's own client takes an answer wrapped in `{ data, errors }` and so does this
/// one — and an `errors` list is a failure whatever the status line said.
#[tokio::test]
async fn a_wrapped_answer_is_unwrapped_and_a_list_of_errors_is_a_failure() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/calls"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "data": list(rows(2, 2), 2), "errors": null })),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path_regex(r"^/v1/calls/call-\d{4}$"))
        .respond_with(|req: &Request| {
            let id = req.url.path().rsplit('/').next().unwrap().to_string();
            ResponseTemplate::new(200).set_body_json(json!({
                "data": { "call_id": id, "created_at": "2026-12-01T00:00:00+00:00", "price": 0.5 },
                "errors": null
            }))
        })
        .mount(&server)
        .await;

    let found = records(&Bland::at(server.uri(), "k"), &window(10, None)).await;
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].call.cost, Some(0.5));

    let refusing = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": null,
            "errors": [{ "error": "RATE", "message": "Too many requests" }, { "message": "Slow down" }]
        })))
        .mount(&refusing)
        .await;
    let err = fetch_calls_at(&refusing.uri(), "k", &opts(10, None), FAST).await.unwrap_err();
    assert_eq!(err.to_string(), "GET /v1/calls answered with an error: Too many requests; Slow down");

    // An entry with a code and no message still says what it is.
    let coded = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": null, "errors": [{ "error": "NOT_FOUND" }] })))
        .mount(&coded)
        .await;
    let err = fetch_calls_at(&coded.uri(), "k", &opts(10, None), FAST).await.unwrap_err();
    assert_eq!(err.to_string(), "GET /v1/calls answered with an error: NOT_FOUND");

    // And one with neither is a failure all the same, whatever came beside it.
    let mute = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": list(rows(2, 2), 2), "errors": [{ "code": 17 }] })))
        .mount(&mute)
        .await;
    let err = fetch_calls_at(&mute.uri(), "k", &opts(10, None), FAST).await.unwrap_err();
    assert_eq!(err.to_string(), "GET /v1/calls answered with an error it did not put into words");
}

/// The mock-server test for missing fields: a call whose detail says only its id and its
/// date comes through the client and the source as a row of NULLs, and a call the list
/// could not date is still read.
#[tokio::test]
async fn a_call_that_says_almost_nothing_is_still_a_call() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/calls"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "calls": [{ "call_id": "call-0007" }] })))
        .mount(&server)
        .await;
    serve_any_detail(&server).await;
    let source = Bland::at(server.uri(), "k");

    let found = records(&source, &window(10, Some(&since(3)))).await;

    assert_eq!(ids(&found), ["call-0007"]);
    let call = &found[0].call;
    assert_eq!((call.cost, call.cost_currency.as_deref(), call.duration_s), (None, None, None));
    assert_eq!((call.transcript.as_deref(), call.slim.as_deref()), (None, None));
    assert_eq!(faults(&source, &window(10, Some(&since(3)))).await, NONE);

    // A call whose own date is not after `since` is left out even though the list, which
    // carried no date for it, could not say so.
    assert!(records(&source, &window(10, Some(&since(7)))).await.is_empty());
}

/// A detail with no id, or no date, fails the sync out loud rather than landing as a row
/// under a made-up key or one retention can never remove.
#[tokio::test]
async fn a_detail_that_cannot_be_keyed_or_dated_fails_the_sync() {
    for (detail, expected) in [
        (json!({ "created_at": "2026-12-01T00:00:00+00:00" }), "no call_id"),
        (json!({ "call_id": "call-0001" }), "call call-0001 came back with no created_at"),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/calls"))
            .respond_with(ResponseTemplate::new(200).set_body_json(list(rows(1, 1), 1)))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v1/calls/call-0001"))
            .respond_with(ResponseTemplate::new(200).set_body_json(&detail))
            .mount(&server)
            .await;

        let said = faults(&Bland::at(server.uri(), "k"), &window(10, None)).await;

        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].starts_with("calls failed") && said[0].contains(expected), "{said:?}");
    }
}

// ---------------------------------------------------------------------------
// The wire: what left the process.
// ---------------------------------------------------------------------------

/// The fixture behind a mock that answers every method and every path, so a POST, or a
/// request for something nobody meant to ask for, is answered rather than refused and
/// the assertions below are the only thing that can fail.
async fn answers_anything() -> MockServer {
    let fixture = fixture();
    let server = MockServer::start().await;
    Mock::given(any())
        .respond_with(move |req: &Request| {
            let path = req.url.path();
            let body = match path.strip_prefix("/v1/calls/") {
                _ if path == "/v1/calls" => fixture["list"].clone(),
                Some(id) => fixture["details"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|d| d["call_id"] == id)
                    .cloned()
                    .unwrap_or_else(|| json!({ "call_id": id, "created_at": "2026-12-01T00:00:00+00:00" })),
                None => json!({ "status": "active", "billing": { "current_balance": 1.0, "refill_to": null }, "total_calls": 3 }),
            };
            ResponseTemplate::new(200).set_body_json(body)
        })
        .mount(&server)
        .await;
    server
}

/// Every request the connector can make, driven through the source and through the
/// client: each one a GET, none with a body, and none for a recording. The paths are
/// compared whole, so a new request cannot join them unnoticed.
#[tokio::test]
async fn every_request_bland_is_sent_is_a_get_and_none_is_for_audio() {
    let server = answers_anything().await;
    let source = Bland::at(server.uri(), SENTINEL);

    assert_eq!(source.check().await.unwrap(), Checked { assistants: 0 });
    let catalog = source.catalog(ORG).await.unwrap();
    assert!(catalog.tools.is_empty() && catalog.assistants.is_empty());
    assert_eq!(records(&source, &window(50, None)).await.len(), 3);
    account_at(&server.uri(), SENTINEL, ONCE).await.unwrap();
    fetch_calls_at(&server.uri(), SENTINEL, &opts(1, None), ONCE).await.unwrap();

    let sent = server.received_requests().await.unwrap();
    assert!(!sent.is_empty(), "nothing left the process, so nothing was checked");
    for req in &sent {
        assert_eq!(req.method.as_str(), "GET", "a {} left for {}", req.method, req.url.path());
        assert!(req.body.is_empty(), "GET {} carried a body", req.url.path());
        let path = req.url.path().to_lowercase();
        for audio in ["recording", "audio", "media", "listen", "download"] {
            assert!(!path.contains(audio), "a request left for {path}, which names {audio}");
        }
    }
    assert_eq!(
        asked(&server).await,
        [
            "GET /v1/me".to_string(),
            "GET /v1/calls?from=0&limit=50".to_string(),
            format!("GET /v1/calls/{FULL}"),
            format!("GET /v1/calls/{BARE}"),
            format!("GET /v1/calls/{UNANSWERED}"),
            "GET /v1/me".to_string(),
            "GET /v1/calls?from=0&limit=1".to_string(),
            format!("GET /v1/calls/{FULL}"),
        ],
        "the catalog asks for nothing, and nothing else was asked for"
    );
}

/// The text side of "no audio". The vendor documents two ways to download a recording, and
/// neither of the connector's files spells a path one could be fetched from: `recording_url`
/// is a key, not a path, and it is the only way either file says the word.
#[test]
fn neither_file_spells_a_path_to_a_recording() {
    for file in ["src/bland.rs", "src/sources/bland.rs"] {
        let text = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(file)).unwrap();
        assert!(text.len() > 2000, "{file} is nearly empty, so nothing was checked");
        let lower = text.to_lowercase();
        for path in ["/recording", "recordings/", "/audio", "/media", "/listen", "/download"] {
            assert!(!lower.contains(path), "{file} spells {path:?}");
        }
        let mentions = lower.matches("recording").count();
        assert_eq!(mentions, lower.matches("recording_url").count() + lower.matches("recordingurl").count(),
            "{file} says \"recording\" somewhere that is not the column or its key");
    }
}

/// The key is in the `authorization` header, in the form the reference says to send it,
/// and in nothing else that leaves.
#[tokio::test]
async fn the_key_travels_in_the_authorization_header_and_nowhere_else() {
    let server = answers_anything().await;
    let source = Bland::at(server.uri(), SENTINEL);
    source.check().await.unwrap();
    records(&source, &window(50, None)).await;

    let sent = server.received_requests().await.unwrap();
    assert_eq!(sent.len(), 5);
    for req in &sent {
        let auth: Vec<&str> =
            req.headers.get_all("authorization").iter().map(|v| v.to_str().unwrap()).collect();
        assert_eq!(auth, [format!("Bearer {SENTINEL}")], "{} {}", req.method, req.url);
        assert!(!req.url.as_str().contains(SENTINEL), "the key is in the URL: {}", req.url);
        let elsewhere = req
            .headers
            .iter()
            .filter(|(name, _)| name.as_str() != "authorization")
            .any(|(_, value)| value.to_str().is_ok_and(|v| v.contains(SENTINEL)));
        assert!(!elsewhere, "the key is in a second header");
    }
}

/// Whatever a list returns as an id, the path asked for is that call's and nothing under
/// it: an id cannot add a segment, so it cannot name the recording.
#[tokio::test]
async fn an_id_cannot_add_a_segment_to_the_path() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/calls"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "calls": [
            { "call_id": "abc/recording", "created_at": "2026-12-01T00:00:02+00:00" },
            { "call_id": "a b?fields=x#y", "created_at": "2026-12-01T00:00:01+00:00" }
        ]})))
        .mount(&server)
        .await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "call_id": "x", "created_at": "2026-12-01T00:00:00+00:00" })))
        .mount(&server)
        .await;

    fetch_calls_at(&server.uri(), "k", &opts(10, None), FAST).await.unwrap();

    let sent = server.received_requests().await.unwrap();
    let lines: Vec<String> = sent
        .iter()
        .skip(1)
        .map(|r| format!("{}?{}", r.url.path(), r.url.query().unwrap_or("")))
        .collect();
    assert_eq!(lines, ["/v1/calls/abc%2Frecording?", "/v1/calls/a%20b%3Ffields%3Dx%23y?"]);
    for req in &sent {
        assert!(!req.url.path().ends_with("/recording"), "{}", req.url);
        assert!(req.url.path_segments().unwrap().count() <= 3, "{}", req.url);
    }

    // The two ids no escaping helps: a URL reads them as "here" and "up". They are
    // refused, and no call is asked for — not the others on the page either.
    for dots in [".", ".."] {
        let server = MockServer::start().await;
        Mock::given(any())
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "calls": [
                { "call_id": "call-0002", "created_at": "2026-12-01T00:00:02+00:00" },
                { "call_id": dots, "created_at": "2026-12-01T00:00:01+00:00" }
            ]})))
            .mount(&server)
            .await;

        let err = fetch_calls_at(&server.uri(), "k", &opts(10, None), FAST).await.unwrap_err();

        assert_eq!(err.to_string(), "GET /v1/calls listed a call whose call_id is not an id");
        assert_eq!(asked(&server).await, ["GET /v1/calls?from=0&limit=10"]);
    }
}

/// A sentinel key through every way the connector can fail. The key travels in a header,
/// so no message has a reason to hold it — and this is what would notice one that did.
#[tokio::test]
async fn the_key_is_in_no_error_the_connector_can_return() {
    let mut errors: Vec<(&str, anyhow::Error)> = Vec::new();

    for (what, status) in [("a refused key", 401), ("a forbidden key", 403), ("a server that is down", 503)] {
        let server = MockServer::start().await;
        Mock::given(any()).respond_with(ResponseTemplate::new(status)).mount(&server).await;
        errors.push((what, fetch_calls_at(&server.uri(), SENTINEL, &opts(10, None), FAST).await.unwrap_err()));
        errors.push((what, account_at(&server.uri(), SENTINEL, ONCE).await.unwrap_err()));
        errors.push((what, Bland::at(server.uri(), SENTINEL).check().await.unwrap_err()));
    }

    // A service that quotes the header it refused, in each place it could.
    let quoting = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": null,
            "errors": [{ "error": "AUTH", "message": format!("the key {SENTINEL} is not valid") }]
        })))
        .mount(&quoting)
        .await;
    let quoted = fetch_calls_at(&quoting.uri(), SENTINEL, &opts(10, None), FAST).await.unwrap_err();
    assert_eq!(quoted.to_string(), "GET /v1/calls answered with an error: the key *** is not valid");
    errors.push(("a service that quotes the key back", quoted));

    let garbled = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200).set_body_string(format!("<html>{SENTINEL}</html>")))
        .mount(&garbled)
        .await;
    errors.push(("a body that is not JSON", fetch_calls_at(&garbled.uri(), SENTINEL, &opts(10, None), FAST).await.unwrap_err()));

    let shapeless = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "echo": SENTINEL })))
        .mount(&shapeless)
        .await;
    errors.push(("an answer with no list", fetch_calls_at(&shapeless.uri(), SENTINEL, &opts(10, None), FAST).await.unwrap_err()));

    let keyless = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "calls": [{ "note": SENTINEL }] })))
        .mount(&keyless)
        .await;
    errors.push(("a listed call with no id", fetch_calls_at(&keyless.uri(), SENTINEL, &opts(10, None), FAST).await.unwrap_err()));

    let missing = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/calls"))
        .respond_with(ResponseTemplate::new(200).set_body_json(list(rows(1, 1), 1)))
        .mount(&missing)
        .await;
    Mock::given(any()).respond_with(ResponseTemplate::new(404)).mount(&missing).await;
    errors.push(("a call that is gone", fetch_calls_at(&missing.uri(), SENTINEL, &opts(10, None), FAST).await.unwrap_err()));

    // Nothing listening at all.
    let nowhere = "http://127.0.0.1:1";
    errors.push(("no service", fetch_calls_at(nowhere, SENTINEL, &opts(10, None), ONCE).await.unwrap_err()));

    // A key no header can carry, which is refused before anything is sent.
    let unsendable = format!("{SENTINEL}\nx-injected: 1");
    let refused = account_at(&quoting.uri(), &unsendable, ONCE).await.unwrap_err();
    assert_eq!(refused.to_string(), "the Bland key holds a character an HTTP header cannot carry");
    errors.push(("a key a header cannot carry", refused));

    assert_eq!(errors.len(), 16, "every way of failing above is in the list");
    for (what, err) in &errors {
        let said = said(err);
        assert!(!said.contains(SENTINEL), "{what}: the key is in the failure: {said}");
        assert!(!said.contains(&SENTINEL[9..]), "{what}: a piece of the key is in the failure: {said}");
    }
}

/// What a check sends: one request, a GET, for the account — and when it fails it is not
/// tried again, because a settings screen is waiting on it.
#[tokio::test]
async fn a_check_is_one_get_of_the_account_tried_once() {
    let server = answers_anything().await;
    let found = Bland::at(server.uri(), SENTINEL).check().await.unwrap();
    assert_eq!(found, Checked { assistants: 0 }, "an account has no assistants to count");
    assert_eq!(asked(&server).await, ["GET /v1/me"]);

    let down = MockServer::start().await;
    Mock::given(any()).respond_with(ResponseTemplate::new(503)).mount(&down).await;
    let err = Bland::at(down.uri(), SENTINEL).check().await.unwrap_err().to_string();
    assert_eq!(err, "GET /v1/me kept failing after 0 retries");
    assert_eq!(down.received_requests().await.unwrap().len(), 1);

    let refusing = MockServer::start().await;
    Mock::given(any()).respond_with(ResponseTemplate::new(401)).mount(&refusing).await;
    let err = Bland::at(refusing.uri(), SENTINEL).check().await.unwrap_err().to_string();
    assert_eq!(err, "GET /v1/me returned 401 Unauthorized");
}

// ---------------------------------------------------------------------------
// The registry, the key, and one whole sync.
// ---------------------------------------------------------------------------

struct Stored {
    dir: TempDir,
    db: Db,
}

fn stored() -> Stored {
    let dir = TempDir::new().unwrap();
    let db = Db::open(dir.path().join("graphify.db")).unwrap();
    Stored { dir, db }
}

fn org(db: &Db, name: &str) -> Org {
    db.create_org_as(name, "bland").unwrap();
    db.org_by_name(name).unwrap().unwrap()
}

#[test]
fn the_registry_knows_the_provider_and_its_one_key() {
    let kind = sources::kind("bland").expect("the registry does not know the provider");

    assert!(sources::PROVIDERS.contains(&"bland"));
    assert_eq!(kind.secrets, ["bland"], "one key, under the provider's own name");
    assert_eq!(graphify::secrets::org_names("bland"), ["bland"]);
    assert_eq!(graphify::secrets::env_var("bland"), Some("BLAND_API_KEY"));
    assert!(!kind.catalog, "there is no catalog to offer a prompt from");
    assert!(kind.per_turn.is_none());
    for never in [Field::ToolCalls, Field::EndedAt, Field::LatTurnAvgMs, Field::SuccessEval, Field::PhoneNumberId] {
        assert!(!kind.reports.contains(&never), "{} is declared and nothing fills it", never.column());
    }
}

/// The whole path a sync takes to its source: an org row that says `bland`, the org's own
/// stored key, and a request that carries it — and an org with no key is told what to do.
#[tokio::test]
async fn the_registry_opens_a_bland_org_on_its_own_stored_key() {
    // `Secrets` reads the real environment first, and a key there would be the one sent.
    if std::env::var("BLAND_API_KEY").is_ok() {
        return;
    }
    let f = stored();
    let secrets = Secrets::open(f.dir.path().join(".secret")).unwrap();
    let acme = org(&f.db, "acme");

    let err = sources::open(&f.db, &secrets, &acme).err().expect("a source was built with no key");
    assert_eq!(err.to_string(), "no Bland key for org acme: set BLAND_API_KEY or store one via the API");

    secrets.set(&f.db, Some(acme.id), "bland", SENTINEL).unwrap();
    let server = answers_anything().await;
    let source = sources::open_at(&f.db, &secrets, &acme, Some(&server.uri())).unwrap();

    assert_eq!(source.provider(), "bland");
    assert_eq!(source.check().await.unwrap(), Checked { assistants: 0 });
    let sent = server.received_requests().await.unwrap();
    assert_eq!(sent[0].headers.get("authorization").unwrap().to_str().unwrap(), format!("Bearer {SENTINEL}"));
}

/// The environment wins over the store, under the variable the vendor's own tools read —
/// shown by the binary, which is the only place a test controls the environment.
#[test]
fn the_environment_supplies_the_key_under_the_vendors_own_variable() {
    let f = stored();
    org(&f.db, "acme");
    let path = f.dir.path().join("graphify.db");
    drop(f.db);

    let doctor = |key: Option<&str>| {
        let mut cmd = Command::cargo_bin("graphify").unwrap();
        cmd.env("GRAPHIFY_DB", &path).env_remove("GRAPHIFY_SECRET").env_remove("BLAND_API_KEY");
        if let Some(key) = key {
            cmd.env("BLAND_API_KEY", key);
        }
        let output = cmd.arg("doctor").assert().success();
        let out = output.get_output();
        format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
    };

    let text = doctor(Some(SENTINEL));
    assert!(text.contains("present, from the environment (BLAND_API_KEY)"), "{text}");
    assert!(!text.contains(&SENTINEL[9..]), "a piece of the key was printed:\n{text}");

    let text = doctor(None);
    assert!(text.contains("missing — set BLAND_API_KEY"), "{text}");
}

/// One sync, end to end, against a mock: the rows land, what was not said is NULL in the
/// database and not 0, the cost has its unit, and a second sync asks only for what is
/// newer. The calls are dated from the clock, because retention is.
#[tokio::test]
async fn a_sync_stores_what_bland_said_and_nothing_it_did_not() {
    let ago = |minutes: i64| {
        (Utc::now() - Span::minutes(minutes)).to_rfc3339_opts(SecondsFormat::Micros, false)
    };
    let (newest, older) = (ago(5), ago(50));
    let details = vec![
        json!({
            "call_id": "call-0002", "created_at": newest, "started_at": newest, "inbound": true,
            "status": "completed", "call_ended_by": "USER", "price": 0.2, "corrected_duration": "61",
            "transcripts": [{ "user": "user", "text": "Hello?", "created_at": newest }]
        }),
        json!({ "call_id": "call-0001", "created_at": older }),
    ];
    let listed: Vec<Value> = details
        .iter()
        .map(|d| json!({ "call_id": d["call_id"], "created_at": d["created_at"] }))
        .collect();

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/calls"))
        .respond_with(ResponseTemplate::new(200).set_body_json(list(listed, 2)))
        .mount(&server)
        .await;
    for call in &details {
        Mock::given(method("GET"))
            .and(path(format!("/v1/calls/{}", call["call_id"].as_str().unwrap())))
            .respond_with(ResponseTemplate::new(200).set_body_json(call))
            .mount(&server)
            .await;
    }

    let mut f = stored();
    org(&f.db, "acme");
    let source = Bland::at(server.uri(), "k");
    let opts = Opts { org: "acme".into(), last: 250, since: None };

    let report = sync::run(&mut f.db, &opts, &source).await.unwrap();
    assert_eq!(report.to_string(), "org acme: synced 2 new, 2 total, purged 0");

    let path = f.dir.path().join("graphify.db");
    let count = |sql: &str| -> i64 { Connection::open(&path).unwrap().query_row(sql, [], |r| r.get(0)).unwrap() };
    assert_eq!(count("SELECT count(*) FROM calls WHERE id = 'call-0002' AND cost = 0.2 AND cost_currency = 'USD' AND duration_s = 61 AND ended_group = 'customer' AND call_type = 'inbound'"), 1);
    for column in ["cost", "cost_currency", "duration_s", "started_at", "ended_reason", "ended_group", "transferred", "transcript", "slim", "status", "call_type"] {
        assert_eq!(
            count(&format!("SELECT count(*) FROM calls WHERE id = 'call-0001' AND {column} IS NULL")),
            1,
            "{column} was given a value nobody reported"
        );
    }
    // What this source never reports is NULL on every call it stored, and no tool row
    // was written for a call that has no tool data.
    for column in ["tool_calls", "tool_failures", "turns", "ended_at", "lat_turn_avg_ms", "success_eval", "phone_number_id"] {
        assert_eq!(count(&format!("SELECT count(*) FROM calls WHERE {column} IS NOT NULL")), 0, "{column}");
    }
    assert_eq!(count("SELECT count(*) FROM tool_calls"), 0);
    assert_eq!(count("SELECT count(*) FROM calls WHERE synced_at IS NULL"), 0, "the clock is sync's");

    // The second run reads the list once, finds nothing newer, and reads no call again.
    let before = server.received_requests().await.unwrap().len();
    let report = sync::run(&mut f.db, &opts, &source).await.unwrap();
    assert_eq!(report.to_string(), "org acme: synced 0 new, 2 total, purged 0");
    let after = asked(&server).await;
    assert_eq!(after.len(), before + 1, "{after:?}");
    assert!(after.last().unwrap().starts_with("GET /v1/calls?from=0&limit="), "{after:?}");
}
