//! S-120: the ElevenLabs Agents connector, held to a mock that serves a hand-written
//! fixture.
//!
//! **Nothing here has seen the live service, and nothing here reaches it.** The fixture in
//! `fixtures/elevenlabs_synthetic.json` was written by hand from the types in the vendor's
//! Python SDK (`elevenlabs` 2.86.0), and every request in this file goes to a server this
//! file started on the loopback address. So these tests show that the connector does what
//! the SDK's types say an account looks like. They cannot show that an account looks like
//! that; only a recorded read of a real one (the probe in `docs/connectors.md`) can.
//!
//! In order: the fixture itself, the conformance kit, the walk over the list, `since`, an
//! empty account, a refused key and the other ways a request fails, what leaves the
//! process and where the key goes, the connection test, the mapping column by column, the
//! registry, a whole sync, and the API a browser would use.

mod kit;

use axum::serve as serve_http;
use chrono::Utc;
use graphify::auth::Auth;
use graphify::db::Db;
use graphify::secrets::Secrets;
use graphify::server::{router, App};
use graphify::source::{self, Field, Record, Scope, Source, Window};
use graphify::sources::elevenlabs::client::{Api, Retry};
use graphify::sources::elevenlabs::{record, ElevenLabs, KIND, NAME};
use graphify::sources;
use graphify::sync;
use graphify::timeline::{self, Role};
use reqwest::Method;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::OnceLock;
use tempfile::TempDir;
use tokio::sync::{Mutex, MutexGuard};
use wiremock::matchers::{method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const FIXTURE: &str = include_str!("fixtures/elevenlabs_synthetic.json");

/// A key nobody was ever issued. Long and odd enough that finding it anywhere it should
/// not be is not a coincidence.
const KEY: &str = "sk_synthetic_0f1e2d3c4b5a_never_issued";

const LIST: &str = "/v1/convai/conversations";
const AGENTS: &str = "/v1/convai/agents";

/// Retries with no real waiting, so a test of giving up costs milliseconds.
const FAST: Retry = Retry { max: 3, base_ms: 0 };

/// A loopback address nothing listens on: a request to it is refused at once.
const NOWHERE: &str = "http://127.0.0.1:1";

const ORG: i64 = 7;

/// The five conversations of the fixture, newest first, and when each started.
const NEWEST_FIRST: [&str; 5] = [
    "conv_synthetic_0005",
    "conv_synthetic_0004",
    "conv_synthetic_0003",
    "conv_synthetic_0002",
    "conv_synthetic_0001",
];
const STARTED_0003: i64 = 1_798_362_600;
const AT_0003: &str = "2026-12-27T09:10:00.000Z";

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).unwrap()
}

/// One conversation of the fixture, as the detail request returns it.
fn detail(id: &str) -> Value {
    let all = fixture();
    all["conversations"].get(id).unwrap_or_else(|| panic!("the fixture has no {id}")).clone()
}

/// The fixture's full conversation, with `change` made to it.
fn changed(id: &str, change: impl FnOnce(&mut Value)) -> Value {
    let mut raw = detail(id);
    change(&mut raw);
    raw
}

/// What the connector makes of one raw conversation.
fn mapped(raw: &Value) -> Record {
    let transfer_tools = HashSet::new();
    record::record(raw, &Scope { org_id: ORG, transfer_tools: &transfer_tools }).unwrap()
}

fn window() -> Window {
    Window { last: 50, since: None }
}

fn since(at: &str) -> Window {
    Window { last: 50, since: Some(at.to_string()) }
}

/// Serve a fixture-shaped value: the list a page at a time by cursor, each conversation
/// under its id, and the agents list. With `any_method` the mocks answer every verb, so
/// that a request which is not a GET is answered rather than refused and only an
/// assertion can catch it.
async fn mount(server: &MockServer, shape: &Value, any_method: bool) {
    let get = |at: String| {
        let mock = Mock::given(path(at));
        if any_method { mock } else { mock.and(method("GET")) }
    };
    let pages = shape["pages"].as_array().unwrap();
    // Without the `is_missing` arm the first page would also answer the request for the
    // second, and the walk would never be seen to follow a cursor.
    get(LIST.into())
        .and(query_param_is_missing("cursor"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&pages[0]))
        .mount(server)
        .await;
    for pair in pages.windows(2) {
        let cursor = pair[0]["next_cursor"].as_str().expect("a page before another has a cursor");
        get(LIST.into())
            .and(query_param("cursor", cursor))
            .respond_with(ResponseTemplate::new(200).set_body_json(&pair[1]))
            .mount(server)
            .await;
    }
    for (id, body) in shape["conversations"].as_object().unwrap() {
        get(format!("{LIST}/{id}"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(server)
            .await;
    }
    get(AGENTS.into())
        .respond_with(ResponseTemplate::new(200).set_body_json(&shape["agents"]))
        .mount(server)
        .await;
}

async fn serve(shape: &Value) -> MockServer {
    let server = MockServer::start().await;
    mount(&server, shape, false).await;
    server
}

/// A one-page account holding these conversations, each listed by a summary made from it.
fn account(details: &[Value]) -> Value {
    let summaries: Vec<Value> = details
        .iter()
        .map(|d| {
            json!({
                "agent_id": d["agent_id"],
                "conversation_id": d["conversation_id"],
                "start_time_unix_secs": d["metadata"]["start_time_unix_secs"],
                "call_duration_secs": 0,
                "message_count": 0,
                "status": d["status"],
                "call_successful": "unknown"
            })
        })
        .collect();
    let by_id: serde_json::Map<String, Value> = details
        .iter()
        .map(|d| (d["conversation_id"].as_str().unwrap().to_string(), d.clone()))
        .collect();
    json!({
        "pages": [{ "conversations": summaries, "next_cursor": null, "has_more": false }],
        "conversations": by_id,
        "agents": { "agents": [], "next_cursor": null, "has_more": false }
    })
}

fn source_at(server: &MockServer) -> ElevenLabs {
    ElevenLabs::at(server.uri(), KEY).with_retry(FAST)
}

async fn calls(source: &dyn Source, window: &Window) -> anyhow::Result<Vec<Record>> {
    let transfer_tools = HashSet::new();
    source.calls(window, &Scope { org_id: ORG, transfer_tools: &transfer_tools }).await
}

async fn faults(source: &dyn Source, window: &Window) -> Vec<String> {
    let transfer_tools = HashSet::new();
    kit::check(source, window, &Scope { org_id: ORG, transfer_tools: &transfer_tools }).await
}

fn ids(records: &[Record]) -> Vec<&str> {
    records.iter().map(|r| r.call.id.as_str()).collect()
}

async fn sent(server: &MockServer) -> Vec<Request> {
    server.received_requests().await.expect("the mock records what it is sent")
}

/// The paths asked for, in order.
async fn paths(server: &MockServer) -> Vec<String> {
    sent(server).await.iter().map(|r| r.url.path().to_string()).collect()
}

/// One query parameter of a request, or `None` when it was not sent.
fn param(req: &Request, name: &str) -> Option<String> {
    req.url.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned())
}

/// Everything an error says, cause by cause — what `{:#}` prints for a person and what
/// `{:?}` prints into a log.
fn said(e: &anyhow::Error) -> String {
    format!("{e}\n{e:#}\n{e:?}")
}

const NONE: Vec<String> = Vec::new();

// ---------------------------------------------------------------------------
// The fixture.
// ---------------------------------------------------------------------------

/// A hand-written fixture that stopped saying so would read as a recording.
#[test]
fn the_fixture_says_it_is_synthetic_and_was_never_seen_live() {
    let about = fixture()["_about"].as_str().unwrap().to_string();
    for must in ["SYNTHETIC", "shape taken from SDK v2.86.0", "never seen from the live API"] {
        assert!(about.contains(must), "the fixture's label lost {must:?}: {about}");
    }
}

/// The list and the details are two views of the same five conversations.
#[test]
fn the_fixture_lists_exactly_the_conversations_it_holds() {
    let all = fixture();
    let listed: Vec<&str> = all["pages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|p| p["conversations"].as_array().unwrap())
        .map(|c| c["conversation_id"].as_str().unwrap())
        .collect();
    assert_eq!(listed, NEWEST_FIRST);
    for id in NEWEST_FIRST {
        let raw = detail(id);
        assert_eq!(raw["conversation_id"], id);
        let summary = all["pages"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|p| p["conversations"].as_array().unwrap())
            .find(|c| c["conversation_id"] == id)
            .unwrap();
        assert_eq!(summary["start_time_unix_secs"], raw["metadata"]["start_time_unix_secs"], "{id}");
    }
}

// ---------------------------------------------------------------------------
// The conformance kit.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn the_elevenlabs_source_conforms_on_its_synthetic_fixture() {
    let server = serve(&fixture()).await;
    let source = source_at(&server);

    assert_eq!(faults(&source, &window()).await, NONE);
    // Narrowed each way on its own, because `last: 1` after a sort hides a `since` that
    // was never applied.
    assert_eq!(faults(&source, &Window { last: 2, since: None }).await, NONE);
    assert_eq!(faults(&source, &since(AT_0003)).await, NONE);

    // And the kit was looking at something: five calls, tool rows on some, none on others.
    let records = calls(&source, &window()).await.unwrap();
    assert_eq!(ids(&records), NEWEST_FIRST);
    assert_eq!(records.iter().map(|r| r.tools.len()).collect::<Vec<_>>(), [1, 2, 3, 0, 0]);
    assert!(records.iter().all(|r| r.call.org_id == ORG && r.call.synced_at.is_none()));
}

/// What the source says it reports is what the registry says, and is exactly what the
/// fixture fills: nothing undeclared, nothing declared and never shown.
#[tokio::test]
async fn it_reports_the_columns_it_declares_and_no_others() {
    let server = serve(&fixture()).await;
    let source = source_at(&server);
    let records = calls(&source, &window()).await.unwrap();

    assert_eq!(source.provider(), "elevenlabs");
    let declared = source.reports();
    assert_eq!(declared, sources::kind(NAME).unwrap().reports);
    for field in Field::ALL.iter().copied() {
        let filled = records.iter().any(|r| field.is_filled(&r.call));
        assert_eq!(
            filled,
            declared.contains(&field),
            "{}: declared {}, filled {filled}",
            field.column(),
            declared.contains(&field)
        );
    }
}

/// The columns this step could not back with a typed, described key. Each is absent from
/// the declaration, so a screen says "not reported by this source" and not "—" under a
/// heading that promised a number.
#[test]
fn what_could_not_be_confirmed_is_not_declared() {
    for absent in [
        Field::EndedAt,
        Field::RecordingUrl,
        Field::Turns,
        Field::LatTurnAvgMs,
        Field::LatTurnP50Ms,
        Field::LatTurnP95Ms,
        Field::LatModelAvgMs,
        Field::LatVoiceAvgMs,
        Field::LatTranscriberAvgMs,
        Field::LatEndpointingAvgMs,
        Field::TurnLatencies,
        Field::TurnLatenciesMs,
        Field::CostStt,
        Field::CostLlm,
        Field::CostTts,
        Field::CostPlatform,
        Field::CostTransport,
        Field::CostAnalysis,
        Field::LlmPromptTokens,
        Field::LlmCompletionTokens,
        Field::LlmCachedTokens,
        Field::TtsCharacters,
    ] {
        assert!(!KIND.reports.contains(&absent), "{} is declared", absent.column());
    }
    // Everything else is, so the two lists together are the whole table.
    assert_eq!(KIND.reports.len() + 22, Field::ALL.len());
}

// ---------------------------------------------------------------------------
// The walk over the list.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn the_list_is_walked_by_cursor_and_then_each_conversation_is_asked_for_once() {
    let server = serve(&fixture()).await;

    let records = calls(&source_at(&server), &window()).await.unwrap();

    assert_eq!(ids(&records), NEWEST_FIRST);
    let reqs = sent(&server).await;
    // Two pages, then one request per conversation: N+1, and not one more.
    assert_eq!(reqs.len(), 2 + 5);
    assert_eq!((reqs[0].url.path(), param(&reqs[0], "cursor")), (LIST, None));
    assert_eq!(
        (reqs[1].url.path(), param(&reqs[1], "cursor").as_deref()),
        (LIST, Some("synthetic-cursor-2"))
    );
    for (req, id) in reqs[2..].iter().zip(NEWEST_FIRST) {
        assert_eq!(req.url.path(), format!("{LIST}/{id}"));
        assert_eq!(req.url.query(), None, "a conversation is asked for by its path alone");
    }
    // A window of fifty asks for fifty and then, three in hand, for the other forty-seven;
    // and no bound is sent that nobody gave.
    let sizes: Vec<_> = reqs[..2].iter().map(|r| param(r, "page_size").unwrap()).collect();
    assert_eq!(sizes, ["50", "47"]);
    for req in &reqs[..2] {
        assert_eq!(param(req, "call_start_after_unix"), None);
    }
}

#[tokio::test]
async fn last_caps_the_page_the_result_and_the_conversations_asked_for() {
    let server = serve(&fixture()).await;

    // The mock hands over three whatever it is asked for, as a service is free to.
    let records = calls(&source_at(&server), &Window { last: 2, since: None }).await.unwrap();

    assert_eq!(ids(&records), ["conv_synthetic_0005", "conv_synthetic_0004"]);
    let reqs = sent(&server).await;
    assert_eq!(param(&reqs[0], "page_size").as_deref(), Some("2"));
    assert_eq!(
        paths(&server).await,
        [LIST.to_string(), format!("{LIST}/conv_synthetic_0005"), format!("{LIST}/conv_synthetic_0004")],
        "the third conversation on the page is outside the window and costs no request"
    );
}

/// A page of `n` summaries counting down from `top`.
fn page_of(top: i64, n: i64, next: Option<&str>) -> Value {
    let rows: Vec<Value> = (0..n)
        .map(|i| json!({ "conversation_id": format!("c{}", top - i), "start_time_unix_secs": top - i }))
        .collect();
    json!({ "conversations": rows, "next_cursor": next, "has_more": next.is_some() })
}

/// The cap is the vendor's: "Can not exceed 100". 250 is asked for as 100, 100 and 50.
#[tokio::test]
async fn a_page_is_never_asked_to_be_larger_than_the_cap() {
    let server = MockServer::start().await;
    for (cursor, body) in [
        (None, page_of(1_000, 100, Some("p2"))),
        (Some("p2"), page_of(900, 100, Some("p3"))),
        (Some("p3"), page_of(800, 100, Some("p4"))),
    ] {
        let mock = Mock::given(method("GET")).and(path(LIST));
        let mock = match cursor {
            Some(c) => mock.and(query_param("cursor", c)),
            None => mock.and(query_param_is_missing("cursor")),
        };
        mock.respond_with(ResponseTemplate::new(200).set_body_json(body)).mount(&server).await;
    }

    let listed = Api::open(&server.uri(), KEY, FAST).unwrap().conversations(250, None).await.unwrap();

    assert_eq!(listed.len(), 250);
    assert_eq!(listed[0]["conversation_id"], "c1000");
    assert_eq!(listed[249]["conversation_id"], "c751");
    let sizes: Vec<_> = sent(&server).await.iter().map(|r| param(r, "page_size").unwrap()).collect();
    assert_eq!(sizes, ["100", "100", "50"], "and the fourth page was never asked for");
}

/// Three ways a list can promise more and give no way to get it. Each ends the walk with
/// what was read; none is asked for again and again.
#[tokio::test]
async fn a_page_that_promises_more_and_cannot_deliver_ends_the_walk() {
    let row = json!({ "conversation_id": "c1", "start_time_unix_secs": 1 });
    for (what, first, second) in [
        ("no cursor", json!({ "conversations": [row], "has_more": true, "next_cursor": null }), None),
        (
            "the cursor it was just asked with",
            json!({ "conversations": [row], "has_more": true, "next_cursor": "again" }),
            Some(json!({ "conversations": [row], "has_more": true, "next_cursor": "again" })),
        ),
        (
            "an empty page",
            json!({ "conversations": [row], "has_more": true, "next_cursor": "next" }),
            Some(json!({ "conversations": [], "has_more": true, "next_cursor": "further" })),
        ),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path(LIST))
            .and(query_param_is_missing("cursor"))
            .respond_with(ResponseTemplate::new(200).set_body_json(first))
            .mount(&server)
            .await;
        let pages = if let Some(second) = second {
            Mock::given(method("GET"))
                .and(path(LIST))
                .respond_with(ResponseTemplate::new(200).set_body_json(second))
                .mount(&server)
                .await;
            2
        } else {
            1
        };

        let listed = Api::open(&server.uri(), KEY, FAST).unwrap().conversations(50, None).await;

        assert!(listed.is_ok(), "{what}: {listed:?}");
        assert_eq!(sent(&server).await.len(), pages, "{what}");
    }
}

/// `has_more` is the list's own word for whether to go on. A cursor beside a `false` is
/// not followed.
#[tokio::test]
async fn a_list_that_says_it_is_done_is_believed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(LIST))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "conversations": [{ "conversation_id": "c1", "start_time_unix_secs": 1 }],
            "has_more": false,
            "next_cursor": "left-over"
        })))
        .mount(&server)
        .await;

    let listed = Api::open(&server.uri(), KEY, FAST).unwrap().conversations(50, None).await.unwrap();

    assert_eq!(listed.len(), 1);
    assert_eq!(sent(&server).await.len(), 1);
}

/// The order of the result is the seam's, whatever order the list came in; and a
/// conversation the list names twice is asked about, and handed over, once.
#[tokio::test]
async fn the_result_is_newest_first_and_holds_each_conversation_once() {
    let oldest_first: Vec<Value> = NEWEST_FIRST.iter().rev().map(|id| detail(id)).collect();
    let mut shape = account(&oldest_first);
    let again = shape["pages"][0]["conversations"][0].clone();
    shape["pages"][0]["conversations"].as_array_mut().unwrap().push(again);
    let server = serve(&shape).await;
    let source = source_at(&server);

    let records = calls(&source, &window()).await.unwrap();

    assert_eq!(ids(&records), NEWEST_FIRST);
    assert_eq!(sent(&server).await.len(), 1 + 5, "the conversation listed twice was asked for once");
    assert_eq!(faults(&source, &window()).await, NONE);
}

// ---------------------------------------------------------------------------
// `since`.
// ---------------------------------------------------------------------------

/// The bound is sent in the unit the list takes, and then applied here as well, strictly:
/// the vendor does not say whether its own bound includes the instant it is given, and
/// this mock behaves as if it ignored the bound altogether.
#[tokio::test]
async fn since_is_sent_in_unix_seconds_and_applied_strictly_here() {
    let server = serve(&fixture()).await;

    let records = calls(&source_at(&server), &since(AT_0003)).await.unwrap();

    assert_eq!(ids(&records), ["conv_synthetic_0005", "conv_synthetic_0004"]);
    let reqs = sent(&server).await;
    for req in reqs.iter().filter(|r| r.url.path() == LIST) {
        assert_eq!(param(req, "call_start_after_unix"), Some(STARTED_0003.to_string()));
    }
    // The conversation that started at exactly `since`, and the two before it, are not
    // new. Knowing that took the list alone: none of the three was asked for.
    assert_eq!(
        paths(&server).await,
        [
            LIST.to_string(),
            LIST.to_string(),
            format!("{LIST}/conv_synthetic_0005"),
            format!("{LIST}/conv_synthetic_0004")
        ]
    );
}

/// `since` is an instant however it is written. A fraction of a second rounds the bound
/// that is sent *down*, so the service is never asked to leave out something that is new,
/// and the exact comparison is made here.
#[tokio::test]
async fn since_is_an_instant_however_it_is_written() {
    for (written, sent_as, kept) in [
        // The same instant as `AT_0003`, said from another timezone.
        ("2026-12-27T14:40:00+05:30", STARTED_0003, vec!["conv_synthetic_0005", "conv_synthetic_0004"]),
        // Half a second later: 0003 started before it, and is still not new.
        ("2026-12-27T09:10:00.500Z", STARTED_0003, vec!["conv_synthetic_0005", "conv_synthetic_0004"]),
        // Half a second earlier: 0003 started after it.
        (
            "2026-12-27T09:09:59.500Z",
            STARTED_0003 - 1,
            vec!["conv_synthetic_0005", "conv_synthetic_0004", "conv_synthetic_0003"],
        ),
    ] {
        let server = serve(&fixture()).await;

        let records = calls(&source_at(&server), &since(written)).await.unwrap();

        assert_eq!(ids(&records), kept, "{written}");
        assert_eq!(
            param(&sent(&server).await[0], "call_start_after_unix"),
            Some(sent_as.to_string()),
            "{written}"
        );
    }
}

#[tokio::test]
async fn a_since_that_is_not_an_instant_is_refused_before_anything_is_asked() {
    let server = serve(&fixture()).await;

    let err = calls(&source_at(&server), &since("yesterday")).await.unwrap_err();

    assert!(said(&err).contains("\"yesterday\", is not an instant"), "{err:#}");
    assert!(sent(&server).await.is_empty());
}

/// What is stored is the conversation, so the conversation is what the window is held to:
/// a list row that carries no start is asked about, and is still not handed over when the
/// conversation turns out to have started at or before `since`.
#[tokio::test]
async fn a_conversation_that_turns_out_not_to_be_new_is_not_handed_over() {
    let mut shape = account(&[detail("conv_synthetic_0004"), detail("conv_synthetic_0003")]);
    for row in shape["pages"][0]["conversations"].as_array_mut().unwrap() {
        row.as_object_mut().unwrap().remove("start_time_unix_secs");
    }
    let server = serve(&shape).await;
    let source = source_at(&server);

    let records = calls(&source, &since(AT_0003)).await.unwrap();

    assert_eq!(ids(&records), ["conv_synthetic_0004"]);
    assert_eq!(sent(&server).await.len(), 1 + 2, "both were asked for; the list could not say");
    assert_eq!(faults(&source, &since(AT_0003)).await, NONE);
}

// ---------------------------------------------------------------------------
// An empty account.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn an_empty_account_is_no_calls_and_no_error() {
    let server = serve(&account(&[])).await;
    let source = source_at(&server);

    assert_eq!(calls(&source, &window()).await.unwrap().len(), 0);
    assert_eq!(paths(&server).await, [LIST], "one request, and nothing to ask about");
    assert_eq!(faults(&source, &window()).await, NONE);
    assert_eq!(source.check().await.unwrap().assistants, 0);
}

// ---------------------------------------------------------------------------
// A refused key, and the other ways a request fails.
// ---------------------------------------------------------------------------

/// Answer every request with this status.
async fn refusing(status: u16) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(status)).mount(&server).await;
    server
}

#[tokio::test]
async fn a_refused_key_is_an_error_said_once_and_without_the_key() {
    let server = refusing(401).await;
    let source = source_at(&server);

    let err = calls(&source, &window()).await.unwrap_err();

    assert_eq!(err.to_string(), "GET /v1/convai/conversations returned 401 Unauthorized");
    assert!(!said(&err).contains(KEY), "the key is in the error: {err:?}");
    assert_eq!(sent(&server).await.len(), 1, "a refusal is not retried");

    // The connection test says the same of its own request, and the kit calls it a fault.
    let err = source.check().await.unwrap_err();
    assert_eq!(err.to_string(), "GET /v1/convai/agents returned 401 Unauthorized");
    assert!(!said(&err).contains(KEY));
    let found = faults(&source, &window()).await;
    assert_eq!(found, ["calls failed: GET /v1/convai/conversations returned 401 Unauthorized"]);
}

/// The key can be good for the list and refused for a conversation; that is an error too,
/// and nothing of the page that was read is handed over as if it were the account.
#[tokio::test]
async fn a_conversation_that_is_refused_fails_the_read_and_is_not_skipped() {
    for status in [401, 403, 404] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path(LIST))
            .respond_with(ResponseTemplate::new(200).set_body_json(&fixture()["pages"][1]))
            .mount(&server)
            .await;
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(status)).mount(&server).await;

        let err = calls(&source_at(&server), &window()).await.unwrap_err();

        let text = err.to_string();
        assert!(text.starts_with("GET /v1/convai/conversations/conv_synthetic_0002 returned"), "{text}");
        assert!(text.contains(&status.to_string()), "{text}");
        assert_eq!(sent(&server).await.len(), 2, "{status} is not retried");
    }
}

#[tokio::test]
async fn a_429_and_a_5xx_are_retried_and_the_next_answer_counts() {
    for status in [429, 500, 503] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(status))
            .up_to_n_times(2)
            .mount(&server)
            .await;
        mount(&server, &account(&[detail("conv_synthetic_0004")]), false).await;

        let records = calls(&source_at(&server), &window()).await.unwrap();

        assert_eq!(ids(&records), ["conv_synthetic_0004"], "{status}");
        assert_eq!(sent(&server).await.len(), 2 + 2, "{status}: two refusals, then the two reads");
    }
}

#[tokio::test]
async fn a_request_that_keeps_failing_is_given_up_on_and_says_how_it_ended() {
    let server = refusing(503).await;

    let err = calls(&source_at(&server), &window()).await.unwrap_err();

    assert_eq!(
        err.to_string(),
        "GET /v1/convai/conversations kept failing after 3 retries; the last answer was 503 \
         Service Unavailable"
    );
    assert_eq!(sent(&server).await.len(), 1 + 3);
    assert!(!said(&err).contains(KEY));
}

/// An answer that is not what the SDK types is an error. It is never an empty account:
/// "no calls" and "could not read the calls" are different sentences.
#[tokio::test]
async fn an_answer_in_some_other_shape_is_an_error_and_not_an_empty_account() {
    for (what, body, expect) in [
        ("no list", ResponseTemplate::new(200).set_body_json(json!({ "detail": "x" })), "without a conversations list"),
        ("a list that is not one", ResponseTemplate::new(200).set_body_json(json!({ "conversations": 5 })), "without a conversations list"),
        ("not JSON", ResponseTemplate::new(200).set_body_string("<html>down for maintenance</html>"), "something that is not JSON"),
        ("a row with no id", ResponseTemplate::new(200).set_body_json(json!({ "conversations": [{ "start_time_unix_secs": 1 }] })), "a row with no conversation_id"),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("GET")).and(path(LIST)).respond_with(body).mount(&server).await;

        let err = calls(&source_at(&server), &window()).await.unwrap_err();

        assert!(said(&err).contains(expect), "{what}: {err:#}");
        assert!(!said(&err).contains(KEY), "{what}");
        assert_eq!(sent(&server).await.len(), 1, "{what}: a 200 is not retried");
    }

    // The same for the agents list the connection test reads.
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "conversations": [] })))
        .mount(&server)
        .await;
    let err = source_at(&server).check().await.unwrap_err();
    assert_eq!(err.to_string(), "GET /v1/convai/agents answered without an agents list");
}

/// A conversation with no id or no start cannot be stored, sorted or aged out. It fails
/// the read by name rather than landing as a row nothing could ever remove.
#[tokio::test]
async fn a_conversation_with_no_id_or_no_start_is_refused() {
    let nameless = changed("conv_synthetic_0004", |c| {
        c.as_object_mut().unwrap().remove("conversation_id");
    });
    let undated = changed("conv_synthetic_0004", |c| {
        c["metadata"].as_object_mut().unwrap().remove("start_time_unix_secs");
    });
    let transfer_tools = HashSet::new();
    let scope = Scope { org_id: ORG, transfer_tools: &transfer_tools };

    let err = record::record(&nameless, &scope).unwrap_err();
    assert_eq!(err.to_string(), "a conversation came back with no conversation_id");
    let err = record::record(&undated, &scope).unwrap_err();
    assert_eq!(err.to_string(), "conversation conv_synthetic_0004 came back with no start time");

    // Through the source, the same conversation fails the page; the kit reports it.
    let mut shape = account(&[detail("conv_synthetic_0004")]);
    shape["conversations"]["conv_synthetic_0004"] = undated;
    let server = serve(&shape).await;
    let found = faults(&source_at(&server), &window()).await;
    assert_eq!(found, ["calls failed: conversation conv_synthetic_0004 came back with no start time"]);
}

/// A row is stored under the id it was listed under. An answer about some other
/// conversation is not quietly filed as the one that was asked for.
#[tokio::test]
async fn an_answer_about_another_conversation_is_refused() {
    let mut shape = account(&[detail("conv_synthetic_0004")]);
    shape["conversations"]["conv_synthetic_0004"] = detail("conv_synthetic_0003");
    let server = serve(&shape).await;

    let err = calls(&source_at(&server), &window()).await.unwrap_err();

    assert_eq!(
        err.to_string(),
        "asked for conversation \"conv_synthetic_0004\" and was handed \"conv_synthetic_0003\""
    );
}

// ---------------------------------------------------------------------------
// What leaves the process, and where the key goes.
// ---------------------------------------------------------------------------

/// What the text guard in `outbound.rs` cannot spell. These mocks answer every method, so
/// a request that is not a GET is answered rather than refused, and the assertion below is
/// the only thing that fails.
///
/// Everything the connector can do is driven: the connection test, the catalog, and a
/// read over both pages and every conversation.
#[tokio::test]
async fn every_request_this_connector_makes_is_a_get() {
    let server = MockServer::start().await;
    mount(&server, &fixture(), true).await;
    let source = source_at(&server);

    source.check().await.unwrap();
    source.catalog(ORG).await.unwrap();
    calls(&source, &window()).await.unwrap();
    calls(&source, &since(AT_0003)).await.unwrap();

    let reqs = sent(&server).await;
    assert_eq!(reqs.len(), 1 + (2 + 5) + (2 + 2), "something was left undriven");
    for req in &reqs {
        assert_eq!(req.method.as_str(), "GET", "a {} left for {}", req.method, req.url.path());
        assert!(req.body.is_empty(), "a GET for {} carried a body", req.url.path());
    }
}

/// The spec's Must-not, on the wire. The vendor's SDK has a write on the list's path, a
/// removal on a conversation's, and a path under each conversation that returns its
/// recording. Three paths are ever asked for and none of those is among them.
#[tokio::test]
async fn only_the_list_a_conversation_and_the_agents_are_ever_asked_for() {
    let server = serve(&fixture()).await;
    let source = source_at(&server);

    source.check().await.unwrap();
    source.catalog(ORG).await.unwrap();
    calls(&source, &window()).await.unwrap();

    let mut allowed: Vec<String> = vec![LIST.into(), AGENTS.into()];
    allowed.extend(NEWEST_FIRST.iter().map(|id| format!("{LIST}/{id}")));
    for asked in paths(&server).await {
        assert!(allowed.contains(&asked), "{asked} was asked for");
        assert!(!asked.ends_with("/audio"), "{asked} is a recording");
        assert!(asked.split('/').count() <= 5, "{asked} is a path under a conversation");
    }
}

/// An id is whatever the list said it was. It is one segment of the path whatever it
/// holds, so no id can turn the request into a request for somewhere else — the
/// recording, say, or another resource altogether.
#[tokio::test]
async fn an_id_is_one_path_segment_whatever_it_holds() {
    for (id, on_the_wire) in [
        ("conv_1/audio", "conv_1%2Faudio"),
        ("../../v1/voices", "..%2F..%2Fv1%2Fvoices"),
        ("a?format=mp3#x", "a%3Fformat=mp3%23x"),
        ("%2e%2e", "%252e%252e"),
    ] {
        let raw = changed("conv_synthetic_0004", |c| c["conversation_id"] = json!(id));
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path(LIST))
            .respond_with(ResponseTemplate::new(200).set_body_json(&account(std::slice::from_ref(&raw))["pages"][0]))
            .mount(&server)
            .await;
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_json(&raw)).mount(&server).await;

        let records = calls(&source_at(&server), &window()).await.unwrap();

        assert_eq!(ids(&records), [id]);
        let asked = paths(&server).await;
        assert_eq!(asked, [LIST.to_string(), format!("{LIST}/{on_the_wire}")], "{id}");
        assert_eq!(sent(&server).await[1].url.query(), None, "{id}");
    }
}

/// The three ids that are not a segment at all would have been a request for the list
/// itself, or for its parent. Refused before anything leaves.
#[tokio::test]
async fn an_id_that_is_not_a_segment_is_refused_without_a_request() {
    for id in ["", ".", ".."] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "conversations": [{ "conversation_id": id, "start_time_unix_secs": 1 }],
                "has_more": false
            })))
            .mount(&server)
            .await;

        let err = calls(&source_at(&server), &window()).await.unwrap_err();

        assert!(said(&err).contains("is not a conversation id that can be asked for"), "{id:?}: {err:#}");
        assert_eq!(paths(&server).await, [LIST], "{id:?}");
    }
}

/// The key goes out in one header, on every request, and is in nothing else that leaves:
/// not the address, not another header, not a body.
#[tokio::test]
async fn the_key_travels_in_its_own_header_and_nowhere_else() {
    let server = serve(&fixture()).await;
    let source = source_at(&server);

    source.check().await.unwrap();
    calls(&source, &since(AT_0003)).await.unwrap();

    let reqs = sent(&server).await;
    assert_eq!(reqs.len(), 1 + 4);
    for req in &reqs {
        let carried: Vec<_> = req.headers.get_all("xi-api-key").iter().collect();
        assert_eq!(carried, [KEY], "{}", req.url.path());
        assert!(!req.url.as_str().contains(KEY), "the key is in the address: {}", req.url);
        assert!(req.headers.get("authorization").is_none(), "the key was sent a second way");
        let elsewhere = req
            .headers
            .iter()
            .filter(|(name, _)| name.as_str() != "xi-api-key")
            .any(|(_, value)| value.to_str().is_ok_and(|v| v.contains(KEY)));
        assert!(!elsewhere, "the key is in another header");
        assert!(req.body.is_empty());
    }
}

/// The key is for one host. An answer that points somewhere else is not followed there —
/// the header would have gone with it — and is an error instead.
#[tokio::test]
async fn a_redirect_is_not_followed_so_the_key_reaches_no_other_host() {
    let elsewhere = MockServer::start().await;
    mount(&elsewhere, &fixture(), true).await;
    for status in [301, 302, 307, 308] {
        let server = MockServer::start().await;
        for at in [LIST, AGENTS] {
            let there = format!("{}{at}", elsewhere.uri());
            Mock::given(path(at))
                .respond_with(ResponseTemplate::new(status).insert_header("location", there.as_str()))
                .mount(&server)
                .await;
        }
        let source = source_at(&server);

        let err = calls(&source, &window()).await.unwrap_err();
        assert!(err.to_string().starts_with(&format!("GET {LIST} returned {status}")), "{err}");
        let err = source.check().await.unwrap_err();
        assert!(err.to_string().starts_with(&format!("GET {AGENTS} returned {status}")), "{err}");
        assert_eq!(sent(&server).await.len(), 2, "{status}: each was asked once and not again");
    }
    assert!(sent(&elsewhere).await.is_empty(), "a request, and the key in it, went to another host");
}

/// Every way a read can fail, and the key is in none of the sentences: not the one a
/// person is shown, not the chain a log gets.
#[tokio::test]
async fn no_error_ever_holds_the_key() {
    let mut errors = Vec::new();

    for status in [400, 401, 403, 404, 422, 429, 500] {
        let server = refusing(status).await;
        let source = source_at(&server);
        let refused = calls(&source, &window()).await.unwrap_err();
        assert!(refused.to_string().contains(&status.to_string()), "{refused}");
        errors.push(refused);
        errors.push(source.check().await.unwrap_err());
    }

    // Nothing is listening: the request never arrives.
    let nowhere = ElevenLabs::at(NOWHERE, KEY).with_retry(FAST);
    let unreachable = calls(&nowhere, &since(AT_0003)).await.unwrap_err();
    assert_eq!(unreachable.to_string(), "GET /v1/convai/conversations failed");
    // The cause is kept, for the person who has to find out why; the address it was sent
    // to, with its query, is not.
    assert!(format!("{unreachable:#}").len() > unreachable.to_string().len(), "{unreachable:#}");
    assert!(!said(&unreachable).contains("page_size"), "{unreachable:?}");
    errors.push(unreachable);
    errors.push(nowhere.check().await.unwrap_err());

    // A base that is not a URL, and a key that cannot be a header.
    errors.push(calls(&ElevenLabs::at("not a url", KEY), &window()).await.unwrap_err());
    let broken = format!("{KEY}\n");
    let unsendable = ElevenLabs::at(NOWHERE, broken.as_str());
    let err = unsendable.check().await.unwrap_err();
    assert_eq!(err.to_string(), "the key holds a character a header cannot carry, such as a line break");
    errors.push(err);
    errors.push(calls(&unsendable, &window()).await.unwrap_err());

    assert_eq!(errors.len(), 14 + 2 + 3);
    for err in &errors {
        assert!(!said(err).contains(KEY), "the key is in an error: {err:?}");
    }
}

// ---------------------------------------------------------------------------
// The connection test.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_check_is_one_get_of_the_first_page_of_agents() {
    let server = serve(&fixture()).await;

    let found = source_at(&server).check().await.unwrap();

    assert_eq!(found.assistants, 2);
    let reqs = sent(&server).await;
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].url.path(), AGENTS);
    assert_eq!(reqs[0].url.query(), Some("page_size=100"));
}

/// The retry policy that serves a sync well would leave a settings screen spinning. The
/// source here is built to retry three times, and the check still tries once.
#[tokio::test]
async fn a_check_that_fails_is_not_tried_again() {
    let server = refusing(503).await;

    let err = source_at(&server).check().await.unwrap_err();

    assert!(err.to_string().contains("after 0 retries"), "{err}");
    assert_eq!(sent(&server).await.len(), 1);
}

/// `catalog: false` is a promise that nothing is listed, kept without asking anybody.
#[tokio::test]
async fn the_catalog_is_empty_and_costs_no_request() {
    let server = serve(&fixture()).await;

    let catalog = source_at(&server).catalog(ORG).await.unwrap();

    assert!(catalog.tools.is_empty() && catalog.assistants.is_empty());
    assert!(sent(&server).await.is_empty());
    assert!(!sources::kind(NAME).unwrap().catalog, "and that is what it says of itself");
}

// ---------------------------------------------------------------------------
// The mapping, column by column.
// ---------------------------------------------------------------------------

#[test]
fn a_full_conversation_maps_as_the_sdk_types_it() {
    let Record { call, tools } = mapped(&detail("conv_synthetic_0004"));

    assert_eq!(call.id, "conv_synthetic_0004");
    assert_eq!(call.org_id, ORG);
    assert_eq!(call.assistant_id.as_deref(), Some("agent_synthetic_front_desk"));
    assert_eq!(call.assistant_version.as_deref(), Some("agtvrsn_synthetic_7"));
    assert_eq!(call.phone_number_id.as_deref(), Some("phnum_synthetic_1"));
    assert_eq!(call.call_type.as_deref(), Some("inbound"));
    assert_eq!(call.status.as_deref(), Some("done"));
    // The platform has one time for a conversation, its start, and that is both.
    assert_eq!(call.created_at.as_deref(), Some("2026-12-27T09:15:00.000Z"));
    assert_eq!(call.started_at, call.created_at);
    assert_eq!(call.duration_s, Some(95.0));
    assert_eq!(call.ended_reason.as_deref(), Some("synthetic reason D, not real wording"));
    assert_eq!(call.ended_group.as_deref(), Some("other"));
    assert_eq!((call.cost, call.cost_currency.as_deref()), (Some(0.42), Some("USD")));
    assert_eq!(call.transferred, Some(true));
    assert_eq!(call.transfer_destination.as_deref(), Some("+15550100"));
    assert_eq!((call.tool_calls, call.tool_failures), (Some(2), Some(0)));
    assert_eq!(call.success_eval.as_deref(), Some("success"));
    assert_eq!(
        call.summary.as_deref(),
        Some("The caller asked to move a booking and was handed to a person.")
    );
    assert_eq!(
        call.transcript.as_deref(),
        Some(
            "AI: Thanks for calling. How can I help?\n\
             User: I need to move my booking, and I would like to speak to a person.\n\
             AI: Let me look that up.\n\
             User: Yes, that one.\n\
             AI: I will put you through now."
        )
    );
    assert_eq!(tools.len(), 2);
    assert!(call.synced_at.is_none(), "the clock is the caller's");
}

/// The fixture's conversation that says almost nothing: an id, an agent, a status and a
/// start. The test every connector owes: what was not sent is `None`. An `unwrap_or(0)`
/// anywhere in `record.rs` turns this red.
#[test]
fn what_the_platform_did_not_send_is_null_and_never_zero() {
    let Record { call, tools } = mapped(&detail("conv_synthetic_0002"));

    assert_eq!(call.id, "conv_synthetic_0002");
    assert_eq!(call.status.as_deref(), Some("in-progress"));
    assert_eq!(call.created_at.as_deref(), Some("2026-12-27T09:05:00.000Z"));

    assert_eq!(call.duration_s, None);
    assert_eq!(call.cost, None);
    assert_eq!(call.cost_currency, None, "no amount, so no unit");
    assert_eq!(call.ended_reason, None, "an empty reason is no reason");
    assert_eq!(call.ended_group, None);
    assert_eq!(call.transferred, None, "not `false`: nothing said so");
    assert_eq!(call.transfer_destination, None);
    assert_eq!(call.tool_calls, None);
    assert_eq!(call.tool_failures, None);
    assert_eq!(call.success_eval, None);
    assert_eq!(call.summary, None);
    assert_eq!(call.structured, None);
    assert_eq!(call.transcript, None);
    assert_eq!(call.slim, None);
    assert_eq!(call.assistant_version, None);
    assert_eq!(call.phone_number_id, None);
    assert_eq!(call.call_type, None, "no telephone leg is not called a web call");
    assert!(tools.is_empty());

    // And nothing the connector does not declare was filled on the way.
    for field in Field::ALL.iter().copied().filter(|f| !KIND.reports.contains(f)) {
        assert!(!field.is_filled(&call), "{} was filled", field.column());
    }
}

/// One numeric column at a time: taken away, sent as `null`, and sent as something that
/// is not an amount, it is `None`; sent as zero, it is zero, because zero is a value.
#[test]
fn each_number_is_null_when_missing_and_zero_only_when_zero_was_sent() {
    type Read = fn(&Record) -> Option<f64>;
    let columns: [(&str, &[&str], Read); 3] = [
        ("duration_s", &["metadata", "call_duration_secs"], |r| r.call.duration_s),
        ("cost (fiat)", &["metadata", "cost_fiat"], |r| r.call.cost.filter(|_| r.call.cost_currency.as_deref() == Some("USD"))),
        ("cost (credits)", &["metadata", "cost"], |r| r.call.cost.filter(|_| r.call.cost_currency.as_deref() == Some("credits"))),
    ];
    for (column, at, read) in columns {
        let with = |value: Option<Value>| {
            let raw = changed("conv_synthetic_0004", |c| {
                // The fiat amount would otherwise win over the credits being tested.
                if column == "cost (credits)" {
                    c["metadata"].as_object_mut().unwrap().remove("cost_fiat");
                }
                let parent = c.get_mut(at[0]).unwrap().as_object_mut().unwrap();
                match value {
                    Some(v) => parent.insert(at[1].into(), v),
                    None => parent.remove(at[1]),
                };
            });
            read(&mapped(&raw))
        };
        assert_eq!(with(None), None, "{column}: missing");
        assert_eq!(with(Some(Value::Null)), None, "{column}: null");
        assert_eq!(with(Some(json!("95"))), None, "{column}: a string is not a number");
        assert_eq!(with(Some(json!(-1))), None, "{column}: a negative amount is not an amount");
        assert_eq!(with(Some(json!(0))), Some(0.0), "{column}: zero is a value");
        assert_eq!(with(Some(json!(7))), Some(7.0), "{column}");
    }
}

/// S-144, for a platform that bills in credits. Dollars when it gave a fiat amount, which
/// its SDK documents as USD; its credits, as credits, when it did not; and never one made
/// into the other.
#[test]
fn a_fiat_amount_is_dollars_and_credits_stay_credits() {
    let cost = |raw: &Value| {
        let call = mapped(raw).call;
        (call.cost, call.cost_currency)
    };
    let with = |fiat: Value, credits: Value| {
        changed("conv_synthetic_0004", |c| {
            c["metadata"]["cost_fiat"] = fiat;
            c["metadata"]["cost"] = credits;
        })
    };
    let usd = Some(source::USD.to_string());
    let credits = Some(source::CREDITS.to_string());

    // Both sent: the fiat amount, untouched. Not 1250, and not 1250 times anything.
    assert_eq!(cost(&with(json!(0.42), json!(1250))), (Some(0.42), usd.clone()));
    // Credits only: stored as the number of credits, under the unit `credits`.
    assert_eq!(cost(&with(Value::Null, json!(800))), (Some(800.0), credits.clone()));
    assert_eq!(cost(&detail("conv_synthetic_0003")), (Some(800.0), credits.clone()));
    // Neither: no amount and no unit.
    assert_eq!(cost(&with(Value::Null, Value::Null)), (None, None));
    // A conversation that cost nothing cost nothing, in whichever unit said so.
    assert_eq!(cost(&with(json!(0), json!(300))), (Some(0.0), usd));
    assert_eq!(cost(&detail("conv_synthetic_0001")), (Some(0.0), credits));

    assert_eq!((source::USD, source::CREDITS), ("USD", "credits"));
    for id in NEWEST_FIRST {
        let call = mapped(&detail(id)).call;
        assert_eq!(call.cost.is_some(), call.cost_currency.is_some(), "{id}: an amount and its unit go together");
        assert!(call.cost_currency.as_deref().is_none_or(source::is_unit), "{id}");
    }
}

/// The fixture's full conversation carries the whole charging block the SDK types: both
/// prices, both charges, token counts by model and a character count. None of it is
/// stored, because the SDK describes half of it and defaults the rest to zero.
#[test]
fn no_part_of_the_cost_and_no_token_count_is_filled() {
    let raw = detail("conv_synthetic_0004");
    assert!(raw["metadata"]["charging"]["llm_usage"].is_object(), "the fixture lost its charging block");
    let call = mapped(&raw).call;

    assert_eq!(
        (call.cost_stt, call.cost_llm, call.cost_tts, call.cost_platform, call.cost_transport, call.cost_analysis),
        (None, None, None, None, None, None)
    );
    assert_eq!((call.llm_prompt_tokens, call.llm_completion_tokens, call.llm_cached_tokens), (None, None, None));
    assert_eq!(call.tts_characters, None);
    // Nor is anything made of the per-turn metrics, whose keys the SDK does not name.
    assert_eq!((call.turns, call.lat_turn_avg_ms, call.turn_latencies_ms.as_ref()), (None, None, None));
    // Nor is an end worked out from a start and a duration that leaves the queue out.
    assert_eq!(call.ended_at, None);
}

/// The platform says whether audio exists and offers it as a download. No URL is stored,
/// because there is none, and no download is made, because none may be.
#[test]
fn audio_is_never_a_url_here() {
    for id in NEWEST_FIRST {
        let raw = detail(id);
        assert!(raw["has_audio"].is_boolean(), "{id}");
        assert_eq!(mapped(&raw).call.recording_url, None, "{id}");
    }
}

/// How a conversation ended. The reason is the platform's own words, kept as they came;
/// its wording decides nothing, because no published source lists what it can say.
#[test]
fn the_reason_is_kept_verbatim_and_the_group_comes_from_typed_evidence() {
    let ended = |raw: &Value| {
        let call = mapped(raw).call;
        (call.ended_reason, call.ended_group)
    };
    let group = |raw: &Value| ended(raw).1;
    let some = |s: &str| Some(s.to_string());

    // The fixture's three kinds of evidence.
    assert_eq!(
        ended(&detail("conv_synthetic_0005")),
        (some("synthetic reason E, not real wording"), some("customer")),
        "voicemail: the call never reached a person"
    );
    assert_eq!(group(&detail("conv_synthetic_0003")), some("assistant"), "the agent's own end-of-call tool ran");
    assert_eq!(group(&detail("conv_synthetic_0001")), some("customer"), "the call was not answered");
    assert_eq!(group(&detail("conv_synthetic_0004")), some("other"), "a reason and nothing that says more");

    // No reason, no group — whatever else is known. Both NULL, as the spec's table has it.
    for nothing in [json!(""), json!("   "), Value::Null, json!(17)] {
        let raw = changed("conv_synthetic_0001", |c| c["metadata"]["termination_reason"] = nothing.clone());
        assert_eq!(ended(&raw), (None, None), "{nothing}");
    }
    let raw = changed("conv_synthetic_0001", |c| {
        c["metadata"].as_object_mut().unwrap().remove("termination_reason");
    });
    assert_eq!(ended(&raw), (None, None));

    // How the telephone leg was answered, one value at a time.
    for (answered, expect) in [
        ("busy", "customer"),
        ("no_answer", "customer"),
        ("voicemail", "customer"),
        // Answered says who picked up, not who hung up; a failed leg is not known to be
        // anybody's doing.
        ("answered", "other"),
        ("failed", "other"),
        ("something_new", "other"),
    ] {
        let raw = changed("conv_synthetic_0001", |c| c["metadata"]["phone_call"]["call_result"] = json!(answered));
        assert_eq!(group(&raw), some(expect), "{answered}");
    }

    // The wording is not read: a reason that sounds like a customer's is still `other`.
    let raw = changed("conv_synthetic_0004", |c| {
        c["metadata"]["termination_reason"] = json!("customer hung up, assistant ended, timeout, error")
    });
    assert_eq!(ended(&raw), (some("customer hung up, assistant ended, timeout, error"), some("other")));

    // Never reaching a person outranks the agent then hanging up on the machine.
    let raw = changed("conv_synthetic_0003", |c| c["metadata"]["phone_call"] = json!({ "call_result": "voicemail" }));
    assert_eq!(group(&raw), some("customer"));

    // The evidence is the result the SDK names, and nothing that merely resembles it.
    let raw = changed("conv_synthetic_0003", |c| {
        c["transcript"][2]["tool_results"][0]["result"] = json!({ "result_type": "some_other_result" })
    });
    assert_eq!(group(&raw), some("other"));

    for id in NEWEST_FIRST {
        let (reason, group) = ended(&detail(id));
        assert_eq!(reason.is_some(), group.is_some(), "{id}: both or neither");
        assert!(group.is_none_or(|g| source::ENDED_GROUPS.contains(&g.as_str())), "{id}");
    }
}

#[test]
fn a_transfer_is_true_only_when_one_is_on_record_as_having_succeeded() {
    let transfer = |raw: &Value| {
        let call = mapped(raw).call;
        (call.transferred, call.transfer_destination)
    };
    let result = |kind: Value| {
        changed("conv_synthetic_0004", |c| c["transcript"][4]["tool_results"][0]["result"] = kind)
    };
    let number = Some("+15550100".to_string());

    assert_eq!(transfer(&detail("conv_synthetic_0004")), (Some(true), number.clone()));
    // Each way the SDK lists of reaching a telephone network, by the one spelling they share.
    for how in ["twilio", "sip", "exotel"] {
        let raw = result(json!({ "result_type": format!("transfer_to_number_{how}_success"), "transfer_number": "+15550100" }));
        assert_eq!(transfer(&raw), (Some(true), number.clone()), "{how}");
    }
    // One of them carries no number. The transfer still happened; where to is not known.
    let raw = result(json!({ "result_type": "transfer_to_number_amazon_connect_success" }));
    assert_eq!(transfer(&raw), (Some(true), None));

    // A transfer that failed, a hand-off to another agent, and no result at all: `None`,
    // and never `false`. A conversation can be handed on by means this does not read.
    for not_one in [
        json!({ "result_type": "transfer_to_number_error", "transfer_number": "+15550100" }),
        json!({ "result_type": "transfer_to_agent_success" }),
        json!({ "result_type": "end_call_success" }),
        Value::Null,
    ] {
        assert_eq!(transfer(&result(not_one.clone())), (None, None), "{not_one}");
    }
    for id in ["conv_synthetic_0005", "conv_synthetic_0003", "conv_synthetic_0002", "conv_synthetic_0001"] {
        assert_eq!(transfer(&detail(id)), (None, None), "{id}");
    }
}

#[test]
fn each_invocation_is_a_row_beside_the_result_that_answers_it() {
    let Record { call, tools } = mapped(&detail("conv_synthetic_0003"));
    let row = |i: usize| {
        let t = &tools[i];
        (t.name.as_deref(), t.seconds_from_start, t.failed, t.arguments.as_deref(), t.result_excerpt.as_deref())
    };

    assert_eq!(tools.len(), 3);
    assert_eq!(
        row(0),
        (
            Some("cancel_order"),
            Some(9.0),
            Some(true),
            Some("{\"order\": \"synthetic-1\"}"),
            Some("error: the order service did not answer")
        )
    );
    // Invoked, and no result ever came back: not known to have failed, not known not to.
    assert_eq!(row(1), (Some("send_receipt"), Some(9.0), None, Some("{}"), None));
    assert_eq!(row(2), (Some("end_call"), Some(30.0), Some(false), Some("{\"reason\": \"nothing more to do\"}"), Some("Call ended.")));
    // The failure is the platform's own flag. One of three failed.
    assert_eq!((call.tool_calls, call.tool_failures), (Some(3), Some(1)));
}

#[test]
fn the_tool_counts_say_what_is_known_and_nothing_more() {
    let counts = |raw: &Value| {
        let rec = mapped(raw);
        (rec.call.tool_calls, rec.call.tool_failures, rec.tools.len())
    };

    // A transcript in which nothing was invoked is a statement: none, and none failed.
    assert_eq!(counts(&detail("conv_synthetic_0001")), (Some(0), Some(0), 0));
    // No transcript is no statement.
    assert_eq!(counts(&detail("conv_synthetic_0002")), (None, None, 0));
    let raw = changed("conv_synthetic_0003", |c| c["transcript"] = Value::Null);
    assert_eq!(counts(&raw), (None, None, 0));

    // Invocations, none of which has a result: how many is known, how many failed is not.
    let raw = changed("conv_synthetic_0003", |c| {
        for turn in c["transcript"].as_array_mut().unwrap() {
            turn.as_object_mut().unwrap().remove("tool_results");
        }
    });
    assert_eq!(counts(&raw), (Some(3), None, 3));

    // A result that does not carry the flag says nothing about failure either.
    let raw = changed("conv_synthetic_0005", |c| {
        c["transcript"][0]["tool_results"][0].as_object_mut().unwrap().remove("is_error");
    });
    assert_eq!(counts(&raw), (Some(1), None, 1));

    // A turn's time is the only time a tool row has; without it the row has none.
    let raw = changed("conv_synthetic_0005", |c| {
        c["transcript"][0].as_object_mut().unwrap().remove("time_in_call_secs");
    });
    assert_eq!(mapped(&raw).tools[0].seconds_from_start, None);
}

/// A tool can answer with a megabyte. What is kept is the first 500 characters, cut
/// between characters and not through one.
#[test]
fn a_tool_result_is_kept_as_an_excerpt() {
    let long = "é".repeat(700);
    let raw = changed("conv_synthetic_0005", |c| {
        c["transcript"][0]["tool_results"][0]["result_value"] = json!(long);
    });
    let rec = mapped(&raw);

    let kept = rec.tools[0].result_excerpt.as_deref().unwrap();
    assert_eq!(kept.chars().count(), 500);
    assert!(kept.chars().all(|c| c == 'é'));
    let events = timeline::stored(rec.call.slim.as_deref()).unwrap();
    let answer = events.iter().find(|e| e.role == Role::ToolResult).unwrap();
    assert_eq!(answer.text.as_deref().map(|t| t.chars().count()), Some(500));
}

/// The transcript is in the seam's labels, not the platform's roles, and holds what was
/// said: a turn with no words, or from a role the SDK does not list, is nobody's line.
#[test]
fn the_transcript_is_what_each_side_said_under_the_seams_labels() {
    let spoken = |raw: &Value| mapped(raw).call.transcript;

    assert_eq!(
        spoken(&detail("conv_synthetic_0003")).as_deref(),
        Some("User: Cancel my order, please.\nAI: One moment.\nAI: I could not cancel it just now. Goodbye.")
    );
    assert_eq!(
        spoken(&detail("conv_synthetic_0005")).as_deref(),
        Some("AI: Hello, this is a reminder about tomorrow's appointment.")
    );
    // An empty transcript is a conversation in which nobody spoke: no text, not "".
    assert_eq!(spoken(&detail("conv_synthetic_0001")), None);

    let raw = changed("conv_synthetic_0003", |c| {
        c["transcript"][0]["role"] = json!("supervisor");
        c["transcript"][1]["message"] = Value::Null;
        c["transcript"][2]["message"] = json!("   ");
    });
    assert_eq!(spoken(&raw), None);
    assert!(!spoken(&detail("conv_synthetic_0004")).unwrap().contains("agent:"));
}

/// The timeline (`slim`): speech as it was said, each invocation beside its outcome, each
/// result as an excerpt — and nothing of a turn but that. Five keys an event, no sixth.
#[test]
fn the_timeline_is_speech_invocations_and_results_in_order() {
    let call = mapped(&detail("conv_synthetic_0003")).call;
    let events = timeline::stored(call.slim.as_deref()).expect("a timeline this build reads");

    let seen: Vec<_> = events
        .iter()
        .map(|e| (e.role, e.at_s, e.name.as_deref(), e.failed, e.text.as_deref()))
        .collect();
    assert_eq!(
        seen,
        [
            (Role::User, Some(3.0), None, None, Some("Cancel my order, please.")),
            (Role::Agent, Some(9.0), None, None, Some("One moment.")),
            (Role::ToolCall, Some(9.0), Some("cancel_order"), Some(true), Some("{\"order\": \"synthetic-1\"}")),
            (Role::ToolCall, Some(9.0), Some("send_receipt"), None, Some("{}")),
            (Role::ToolResult, Some(9.0), Some("cancel_order"), Some(true), Some("error: the order service did not answer")),
            (Role::Agent, Some(30.0), None, None, Some("I could not cancel it just now. Goodbye.")),
            (Role::ToolCall, Some(30.0), Some("end_call"), Some(false), Some("{\"reason\": \"nothing more to do\"}")),
            (Role::ToolResult, Some(30.0), Some("end_call"), Some(false), Some("Call ended.")),
        ]
    );

    // An allowlist: the caller's number, the agent's, the ids and the model names that
    // the fixture's full conversation carries are in neither blob that is stored.
    let full = mapped(&detail("conv_synthetic_0004")).call;
    let stored = format!("{}{}", full.slim.as_deref().unwrap(), full.structured.as_deref().unwrap());
    for kept_out in ["+15550123", "+15550101", "synthetic-call-sid-4", "synthetic-model", "user_synthetic_1", "conference"] {
        assert!(!stored.contains(kept_out), "{kept_out} is in a stored blob");
    }
    // The number a tool was handed is its arguments, and is there because it was said.
    assert!(full.slim.as_deref().unwrap().contains("+15550100"));

    // No transcript, no timeline; an empty one is an empty timeline.
    assert_eq!(mapped(&detail("conv_synthetic_0002")).call.slim, None);
    let empty = mapped(&detail("conv_synthetic_0001")).call;
    assert_eq!(timeline::stored(empty.slim.as_deref()), Some(Vec::new()));
}

/// What the platform's data collection gathered, under the keys the platform gave it. A
/// value it asked for and did not get stays `null`; its prose about each value is dropped.
#[test]
fn collected_data_is_one_object_of_values() {
    let structured = |raw: &Value| mapped(raw).call.structured.map(|s| serde_json::from_str::<Value>(&s).unwrap());

    assert_eq!(
        structured(&detail("conv_synthetic_0004")),
        Some(json!({ "intent": "reschedule", "party_size": 4, "callback_number": null }))
    );
    // Nothing collected is no report, not an empty one.
    assert_eq!(structured(&detail("conv_synthetic_0003")), None);
    let raw = changed("conv_synthetic_0004", |c| c["analysis"]["data_collection_results"] = json!({}));
    assert_eq!(structured(&raw), None);
    let raw = changed("conv_synthetic_0004", |c| c["analysis"] = Value::Null);
    let call = mapped(&raw).call;
    assert_eq!((call.structured, call.summary, call.success_eval), (None, None, None));
}

/// The verdict is the platform's own word, kept as it came — including its word for not
/// knowing, which is a verdict it reached and not a verdict this file withheld.
#[test]
fn the_verdict_is_the_platforms_own_word() {
    let verdict = |id: &str| mapped(&detail(id)).call.success_eval;
    assert_eq!(verdict("conv_synthetic_0004").as_deref(), Some("success"));
    assert_eq!(verdict("conv_synthetic_0003").as_deref(), Some("failure"));
    assert_eq!(verdict("conv_synthetic_0005").as_deref(), Some("unknown"));
    assert_eq!(verdict("conv_synthetic_0001"), None, "no analysis ran");
}

/// Seconds since the epoch become the one shape every instant has at the seam, so that
/// string order is time order.
#[test]
fn a_start_in_unix_seconds_becomes_a_fixed_width_utc_instant() {
    let started = |secs: Value| {
        let raw = changed("conv_synthetic_0004", |c| c["metadata"]["start_time_unix_secs"] = secs);
        let transfer_tools = HashSet::new();
        record::record(&raw, &Scope { org_id: ORG, transfer_tools: &transfer_tools }).map(|r| r.call.created_at)
    };

    assert_eq!(started(json!(1_798_362_900)).unwrap().as_deref(), Some("2026-12-27T09:15:00.000Z"));
    assert_eq!(started(json!(0)).unwrap().as_deref(), Some("1970-01-01T00:00:00.000Z"));
    // Not a whole number of seconds is not what the SDK types, and is not guessed at.
    for not_a_start in [json!("1798362900"), json!(1_798_362_900.5), Value::Null, json!(i64::MAX)] {
        assert!(started(not_a_start.clone()).is_err(), "{not_a_start}");
    }
}

// ---------------------------------------------------------------------------
// The registry.
// ---------------------------------------------------------------------------

/// The environment is one per process and these tests run in threads. Anything that opens
/// a source through the registry reads `ELEVENLABS_API_KEY`, so it takes this first.
async fn env_lock() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    let guard = LOCK.get_or_init(|| Mutex::new(())).lock().await;
    std::env::remove_var("ELEVENLABS_API_KEY");
    guard
}

struct Store {
    _dir: TempDir,
    path: std::path::PathBuf,
    db: Db,
    secrets: Secrets,
}

/// A database with one org on this provider, and somewhere to keep its key.
fn store() -> Store {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("graphify.db");
    let db = Db::open(&path).unwrap();
    db.create_org_as("voice", NAME).unwrap();
    let secrets = Secrets::open(dir.path().join(".secret")).unwrap();
    Store { _dir: dir, path, db, secrets }
}

/// Every byte of every file the store has written: the database, its journal, the file
/// the encryption key is in.
fn on_disk(s: &Store) -> String {
    let dir = s.path.parent().unwrap();
    let mut all = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        all.extend(std::fs::read(entry.unwrap().path()).unwrap());
    }
    assert!(all.len() > 4_096, "nothing was read from {}", dir.display());
    String::from_utf8_lossy(&all).into_owned()
}

#[test]
fn the_kind_says_what_this_connector_is() {
    assert_eq!(NAME, "elevenlabs");
    assert!(sources::PROVIDERS.contains(&NAME));
    assert_ne!(sources::PROVIDERS[0], NAME, "a client that names no provider does not get this one");

    let kind = sources::kind(NAME).unwrap();
    assert_eq!(kind.provider, NAME);
    assert_eq!(kind.secrets, [NAME], "one key, under the provider's own name");
    assert_eq!(graphify::secrets::org_names(NAME), [NAME]);
    assert_eq!(graphify::secrets::env_var(NAME), Some("ELEVENLABS_API_KEY"));
    assert!(!kind.catalog);
    assert!(kind.per_turn.is_none());
}

#[tokio::test]
async fn the_registry_opens_it_with_the_orgs_stored_key() {
    let _guard = env_lock().await;
    let server = serve(&fixture()).await;
    let s = store();
    let org = s.db.org_by_name("voice").unwrap().unwrap();

    // No key: a sentence that says what to do, and no request.
    let Err(err) = sources::open_at(&s.db, &s.secrets, &org, Some(&server.uri())) else {
        panic!("a source was opened with no key");
    };
    assert_eq!(
        err.to_string(),
        "no ElevenLabs key for org voice: set ELEVENLABS_API_KEY or store one via the API"
    );

    s.secrets.set(&s.db, Some(org.id), NAME, KEY).unwrap();
    let source = sources::open_at(&s.db, &s.secrets, &org, Some(&server.uri())).unwrap();

    assert_eq!(source.provider(), NAME);
    assert_eq!(source.check().await.unwrap().assistants, 2);
    let reqs = sent(&server).await;
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].headers.get("xi-api-key").unwrap(), KEY, "the stored key is the one sent");

    // Stored encrypted: nothing beside the database holds its text.
    assert!(!on_disk(&s).contains(KEY));
}

#[tokio::test]
async fn the_environment_supplies_the_key_under_the_vendors_own_variable() {
    let _guard = env_lock().await;
    let server = serve(&fixture()).await;
    let s = store();
    let org = s.db.org_by_name("voice").unwrap().unwrap();
    s.secrets.set(&s.db, Some(org.id), NAME, "sk_stored_and_overridden").unwrap();

    std::env::set_var("ELEVENLABS_API_KEY", KEY);
    let opened = sources::open_at(&s.db, &s.secrets, &org, Some(&server.uri()));
    std::env::remove_var("ELEVENLABS_API_KEY");

    opened.unwrap().check().await.unwrap();
    assert_eq!(sent(&server).await[0].headers.get("xi-api-key").unwrap(), KEY, "the environment wins");
}

// ---------------------------------------------------------------------------
// A whole sync.
// ---------------------------------------------------------------------------

/// The fixture, moved so that its newest conversation started an hour ago. A sync refuses
/// a call dated ahead of the clock and ages out one older than the retention window, so
/// a fixture with fixed dates would pass today and fail in a fortnight.
fn redated() -> (Value, i64) {
    let mut shape = fixture();
    let newest = shape["pages"][0]["conversations"][0]["start_time_unix_secs"].as_i64().unwrap();
    let by = Utc::now().timestamp() - 3_600 - newest;
    for page in shape["pages"].as_array_mut().unwrap() {
        for row in page["conversations"].as_array_mut().unwrap() {
            let at = row["start_time_unix_secs"].as_i64().unwrap();
            row["start_time_unix_secs"] = json!(at + by);
        }
    }
    for (_, raw) in shape["conversations"].as_object_mut().unwrap() {
        let at = raw["metadata"]["start_time_unix_secs"].as_i64().unwrap();
        raw["metadata"]["start_time_unix_secs"] = json!(at + by);
    }
    (shape, newest + by)
}

fn rows<T: rusqlite::types::FromSql>(path: &std::path::Path, sql: &str) -> Vec<T> {
    let conn = rusqlite::Connection::open(path).unwrap();
    let mut stmt = conn.prepare(sql).unwrap();
    let found = stmt.query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap();
    found
}

/// End to end, through the same door the binary uses: `sources::open_at` for the org, then
/// `sync::run`. The first sync stores the account; the second asks only for what started
/// after the newest stored conversation, and asks about no conversation again.
#[tokio::test]
async fn a_sync_stores_the_account_and_the_next_one_asks_only_for_what_is_newer() {
    let _guard = env_lock().await;
    let (shape, newest) = redated();
    let server = serve(&shape).await;
    let mut s = store();
    let org = s.db.org_by_name("voice").unwrap().unwrap();
    s.secrets.set(&s.db, Some(org.id), NAME, KEY).unwrap();
    let opts = sync::Opts { org: "voice".into(), last: 1000, since: None };

    let source = sources::open_at(&s.db, &s.secrets, &org, Some(&server.uri())).unwrap();
    let first = sync::run(&mut s.db, &opts, source.as_ref()).await.unwrap();

    assert_eq!((first.new, first.total, first.refused, first.purged), (5, 5, 0, 0), "{first}");
    let stored: Vec<String> = rows(&s.path, "SELECT id FROM calls ORDER BY created_at DESC");
    assert_eq!(stored, NEWEST_FIRST);
    // Dollars where the platform gave a fiat amount, credits where it gave credits, and no
    // unit where it gave no amount. Nothing was turned into anything.
    let costs: Vec<String> = rows(
        &s.path,
        "SELECT printf('%s %s', ifnull(cost, 'NULL'), ifnull(cost_currency, 'NULL')) FROM calls ORDER BY created_at DESC",
    );
    assert_eq!(costs, ["0.09 USD", "0.42 USD", "800.0 credits", "NULL NULL", "0.0 credits"]);
    let tool_rows: Vec<i64> = rows(&s.path, "SELECT count(*) FROM tool_calls");
    assert_eq!(tool_rows, [6]);
    let stamped: Vec<i64> = rows(&s.path, "SELECT count(*) FROM calls WHERE synced_at IS NOT NULL AND org_id = 1");
    assert_eq!(stamped, [5]);
    // No catalog was read and none was written.
    let listed: Vec<i64> = rows(&s.path, "SELECT (SELECT count(*) FROM assistants) + (SELECT count(*) FROM tools)");
    assert_eq!(listed, [0]);
    assert_eq!(sent(&server).await.len(), 2 + 5);

    let second = sync::run(&mut s.db, &opts, source.as_ref()).await.unwrap();

    assert_eq!((second.new, second.total), (0, 5), "{second}");
    let reqs = sent(&server).await;
    let after: Vec<&Request> = reqs[7..].iter().collect();
    assert!(!after.is_empty(), "the second sync asked for nothing at all");
    for req in after {
        assert_eq!(req.url.path(), LIST, "a stored conversation was asked for again");
        assert_eq!(param(req, "call_start_after_unix"), Some(newest.to_string()));
    }
    // The key was never written anywhere a reader of the database could find it.
    assert!(!on_disk(&s).contains(KEY));
}

// ---------------------------------------------------------------------------
// The API a browser would use.
// ---------------------------------------------------------------------------

/// A server over a fresh database whose sources are aimed at `base` — the one way a base
/// is ever set, and one only a test can reach.
async fn api(base: &str) -> (TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("graphify.db")).unwrap();
    db.create_org("acme").unwrap();
    let secrets = Secrets::open(dir.path().join(".secret")).unwrap();
    let app = App::new(db, secrets, Auth::new(None)).with_source_base(base);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { serve_http(listener, router(app)).await.unwrap() });
    (dir, at)
}

/// What a browser does, and everything it was ever told.
struct Browser {
    http: reqwest::Client,
    at: String,
    heard: Vec<String>,
}

impl Browser {
    async fn ask(&mut self, verb: Method, route: &str, body: Option<Value>) -> (u16, Value) {
        // The dashboard sends every request as JSON, body or no body, and since S-181 the
        // API answers a write that is not: 415.
        let mut req = self
            .http
            .request(verb, format!("{}{route}", self.at))
            .header("content-type", "application/json");
        if let Some(body) = body {
            req = req.json(&body);
        }
        let res = req.send().await.unwrap();
        let status = res.status().as_u16();
        let text = res.text().await.unwrap();
        self.heard.push(text.clone());
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }
}

/// An org is made on this provider, holds this provider's key and no other, and its
/// connection is tested — and at no point does a response carry the key.
#[tokio::test]
async fn an_org_on_this_provider_is_made_keyed_and_tested_over_the_api() {
    let _guard = env_lock().await;
    let account = serve(&fixture()).await;
    let (_dir, at) = api(&account.uri()).await;
    let mut browser = Browser { http: reqwest::Client::new(), at, heard: Vec::new() };
    let (status, kinds) = browser.ask(Method::GET, "/api/sources", None).await;
    let kind = kinds.as_array().unwrap().iter().find(|k| k["provider"] == NAME).expect("the provider is offered");
    assert_eq!(status, 200);
    assert_eq!((&kind["secrets"], &kind["catalog"]), (&json!([NAME]), &json!(false)));
    assert!(kind["reports"].as_array().unwrap().contains(&json!("cost_currency")));
    assert!(!kind["reports"].as_array().unwrap().contains(&json!("recording_url")));

    let (status, made) = browser.ask(Method::POST, "/api/orgs", Some(json!({ "name": "voice", "provider": NAME }))).await;
    assert_eq!((status, &made["provider"]), (201, &json!(NAME)));
    let org = made["id"].as_i64().unwrap();

    // No key yet: the test is refused with the sentence that says what to do.
    let (status, body) = browser.ask(Method::POST, &format!("/api/orgs/{org}/test"), None).await;
    assert_eq!(status, 400);
    assert!(body["error"].as_str().unwrap().contains("set ELEVENLABS_API_KEY or store one"), "{body}");
    assert!(sent(&account).await.is_empty());

    // Another provider's key is not this org's to hold.
    let (status, _) = browser.ask(Method::PUT, &format!("/api/orgs/{org}/secrets/vapi"), Some(json!({ "value": "x" }))).await;
    assert_eq!(status, 400);

    let (status, listed) =
        browser.ask(Method::PUT, &format!("/api/orgs/{org}/secrets/{NAME}"), Some(json!({ "value": KEY }))).await;
    assert_eq!(status, 200);
    assert_eq!(listed, json!([{ "name": NAME, "set": true, "last4": "sued" }]));

    let (status, body) = browser.ask(Method::POST, &format!("/api/orgs/{org}/test"), None).await;
    assert_eq!((status, body), (200, json!({ "ok": true, "assistants": 2 })));
    let reqs = sent(&account).await;
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].headers.get("xi-api-key").unwrap(), KEY);

    assert_eq!(browser.heard.len(), 6);
    for body in &browser.heard {
        assert!(!body.contains(KEY), "a response carried the key: {body}");
    }
}

/// A key the account refuses is an answer, not a server error, and the answer is the
/// status and not the key.
#[tokio::test]
async fn a_refused_key_is_reported_over_the_api_without_the_key() {
    let _guard = env_lock().await;
    let account = refusing(401).await;
    let (_dir, at) = api(&account.uri()).await;
    let http = reqwest::Client::new();

    let made: Value = http
        .post(format!("{at}/api/orgs"))
        .json(&json!({ "name": "voice", "provider": NAME }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let org = made["id"].as_i64().unwrap();
    http.put(format!("{at}/api/orgs/{org}/secrets/{NAME}"))
        .json(&json!({ "value": KEY }))
        .send()
        .await
        .unwrap();
    let res = http
        .post(format!("{at}/api/orgs/{org}/test"))
        .header("content-type", "application/json")
        .send()
        .await
        .unwrap();

    assert_eq!(res.status().as_u16(), 200);
    let text = res.text().await.unwrap();
    assert!(!text.contains(KEY), "the key is in the answer: {text}");
    let body: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        body,
        json!({ "ok": false, "error": "GET /v1/convai/agents returned 401 Unauthorized" })
    );
    assert_eq!(sent(&account).await.len(), 1, "a refused key is not tried again");
}
