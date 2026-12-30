//! Twilio Voice, the telephony leg (S-121): the client in `src/twilio.rs` and the mapping
//! in `src/sources/twilio.rs`, driven against a mock.
//!
//! **Nothing in this file has met the live service.** No account was available and no key
//! was asked for. The three fixtures under `fixtures/twilio_calls_*.json` are hand-written
//! from the vendor's published OpenAPI document — each says so in its `_synthetic` note —
//! and the mock answers the way that document says the API does. What is held here is
//! that the connector does what the document describes and keeps the rules graphify sets
//! for any connector: GET only, no audio, the credentials in one header, missing is NULL.
//! Whether the document describes the service is what a probe is for, and none was run.

mod kit;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use chrono::{TimeDelta, Utc};
use graphify::auth;
use graphify::db::{Call, Db};
use graphify::secrets::Secrets;
use graphify::server::{router, App};
use graphify::source::{Checked, Field, Record, Scope, Source, Window, ENDED_GROUPS};
use graphify::sources::twilio::{record, Twilio, ACCOUNT, KIND, NAME};
use graphify::sources::{self, PROVIDERS};
use graphify::sync;
use graphify::twilio::{fetch_calls_at, probe_at, Auth, FetchOpts, Retry, DEFAULT_BASE};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use tempfile::TempDir;
use tokio::sync::{Mutex, MutexGuard};
use wiremock::matchers::{any, header, method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const ORG: i64 = 7;

/// The account every fixture is written for.
const SID: &str = "ACaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

/// Its call list: the one path this connector may ask for.
const LIST: &str = "/2010-04-01/Accounts/ACaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/Calls.json";

/// A token unlike anything else in the tree, so any run of it in an error is a leak.
const TOKEN: &str = "Zq7Xw9Lm2Vb5Kj8Qd4Tn6Rc1Ys3Hg0Pf";

/// An account identifier for the leak tests: well formed, and unlike the fixtures' own,
/// which is all one letter and would hide in any hexadecimal string.
const SECRET_SID: &str = "ACcccccccccccccccccccccccccccccccc";

const PAGE_1: &str = include_str!("fixtures/twilio_calls_page_1.json");
const PAGE_2: &str = include_str!("fixtures/twilio_calls_page_2.json");
const EMPTY: &str = include_str!("fixtures/twilio_calls_empty.json");

/// The token page 1 names for page 2: `PA` and the last call on page 1.
const PAGE_2_TOKEN: &str = "PACA00000000000000000000000000000004";

/// Retries with no real waiting.
const FAST: Retry = Retry { max: 5, base_ms: 0 };

fn fixture(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn source(server: &MockServer) -> Twilio {
    Twilio::at(server.uri(), SID, TOKEN).retrying(FAST)
}

/// Page 1 to a first request, page 2 to the page that page 1 names. Anything else gets
/// the mock's 404, which the connector reports rather than swallows.
async fn serve_fixtures(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path(LIST))
        .and(query_param("PageToken", PAGE_2_TOKEN))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture(PAGE_2)))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(LIST))
        .and(query_param_is_missing("PageToken"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture(PAGE_1)))
        .mount(server)
        .await;
}

async fn calls(source: &Twilio, last: usize, since: Option<&str>) -> anyhow::Result<Vec<Record>> {
    let transfer_tools = HashSet::new();
    let scope = Scope {
        org_id: ORG,
        transfer_tools: &transfer_tools,
    };
    let window = Window {
        last,
        since: since.map(str::to_string),
    };
    source.calls(&window, &scope).await
}

fn ids(records: &[Record]) -> Vec<&str> {
    records.iter().map(|r| r.call.id.as_str()).collect()
}

/// One call as the mapping makes it.
fn mapped(raw: Value) -> Call {
    record(&raw, ORG).unwrap().call
}

/// The least a call can be and still be stored, plus whatever a test adds to it.
fn bare(extra: Value) -> Value {
    let mut call = json!({
        "sid": "CA00000000000000000000000000000009",
        "date_created": "Sun, 27 Dec 2026 10:05:00 +0000",
    });
    call.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    call
}

/// What a `Basic` header carries for a pair.
fn basic(account: &str, token: &str) -> String {
    B64.encode(format!("{account}:{token}"))
}

// ---------------------------------------------------------------------------
// The fixtures, through the seam.
// ---------------------------------------------------------------------------

/// The fixtures are not recordings of anything. Each one says so itself, and says which
/// published document its shape was taken from, so that nobody later takes one for the
/// probe this connector has not had.
#[test]
fn every_fixture_says_it_is_synthetic_and_where_its_shape_came_from() {
    for (name, text) in [("page 1", PAGE_1), ("page 2", PAGE_2), ("the empty page", EMPTY)] {
        let page = fixture(text);
        let note = page["_synthetic"].as_str().unwrap_or_else(|| panic!("{name} carries no `_synthetic` note"));
        for said in ["SYNTHETIC", "never seen from the live API", "twilio/twilio-oai", "a3e1143"] {
            assert!(note.contains(said), "{name}: its note does not say {said:?}: {note}");
        }
    }
}

#[tokio::test]
async fn it_conforms_on_its_fixtures() {
    let server = MockServer::start().await;
    serve_fixtures(&server).await;
    let source = source(&server);
    let transfer_tools = HashSet::new();
    let scope = Scope {
        org_id: ORG,
        transfer_tools: &transfer_tools,
    };

    let window = Window {
        last: 50,
        since: None,
    };
    assert_eq!(kit::check(&source, &window, &scope).await, Vec::<String>::new());
    // Not vacuous: both pages were read and every call on them came back.
    assert_eq!(source.calls(&window, &scope).await.unwrap().len(), 6);

    // And with a cut, which is how every sync after the first one asks.
    let window = Window {
        last: 50,
        since: Some("2026-12-26T18:29:50.000Z".into()),
    };
    assert_eq!(kit::check(&source, &window, &scope).await, Vec::<String>::new());
}

#[tokio::test]
async fn both_pages_are_read_and_the_newest_call_is_first() {
    let server = MockServer::start().await;
    serve_fixtures(&server).await;

    let records = calls(&source(&server), 250, None).await.unwrap();

    assert_eq!(
        ids(&records),
        [
            "CA00000000000000000000000000000006",
            "CA00000000000000000000000000000005",
            "CA00000000000000000000000000000004",
            "CA00000000000000000000000000000003",
            "CA00000000000000000000000000000002",
            "CA00000000000000000000000000000001",
        ]
    );
    let sent = server.received_requests().await.unwrap();
    assert_eq!(sent.len(), 2);
    // The first page is asked for by size; a first sync sends no date filter.
    assert_eq!(sent[0].url.query(), Some("PageSize=250"));
    // The second is the URI the first one named, with nothing added to it or taken away.
    assert_eq!(
        sent[1].url.query(),
        Some("PageSize=3&Page=1&PageToken=PACA00000000000000000000000000000004")
    );
}

/// The whole of one call, so that a column quietly moved to another key is seen.
#[tokio::test]
async fn a_finished_call_is_mapped_column_by_column() {
    let server = MockServer::start().await;
    serve_fixtures(&server).await;

    let records = calls(&source(&server), 250, None).await.unwrap();
    let Record { call, tools } = &records[0];

    assert_eq!(call.id, "CA00000000000000000000000000000006");
    assert_eq!(call.org_id, ORG);
    assert_eq!(call.phone_number_id.as_deref(), Some("PNbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"));
    assert_eq!(call.call_type.as_deref(), Some("inbound"));
    assert_eq!(call.status.as_deref(), Some("completed"));
    assert_eq!(call.created_at.as_deref(), Some("2026-12-27T10:05:00.000Z"));
    assert_eq!(call.started_at.as_deref(), Some("2026-12-27T10:05:02.000Z"));
    assert_eq!(call.ended_at.as_deref(), Some("2026-12-27T10:06:03.000Z"));
    assert_eq!(call.duration_s, Some(61.0));
    assert_eq!(call.ended_reason.as_deref(), Some("completed"));
    assert_eq!(call.ended_group.as_deref(), Some("unknown"));
    // The charge, as a size, in the unit the account is billed in.
    assert_eq!(call.cost, Some(0.0085));
    assert_eq!(call.cost_transport, Some(0.0085));
    assert_eq!(call.cost_currency.as_deref(), Some("USD"));
    assert!(tools.is_empty());
    // The clock is the caller's.
    assert_eq!(call.synced_at, None);

    // A charge in another currency keeps its currency: not converted, not dropped.
    let euro = &records[3].call;
    assert_eq!(euro.id, "CA00000000000000000000000000000003");
    assert_eq!((euro.cost, euro.cost_transport), (Some(0.02), Some(0.02)));
    assert_eq!(euro.cost_currency.as_deref(), Some("EUR"));
    assert_eq!(euro.phone_number_id, None);
}

/// "A record with fields missing": the second call on page 2 is an id, a date and a
/// status. Everything else stays missing — and missing is `None`, not a default.
#[tokio::test]
async fn a_record_with_fields_missing_keeps_them_missing() {
    let server = MockServer::start().await;
    serve_fixtures(&server).await;

    let records = calls(&source(&server), 250, None).await.unwrap();
    let call = &records[4].call;

    assert_eq!(call.id, "CA00000000000000000000000000000002");
    assert_eq!(call.created_at.as_deref(), Some("2026-12-26T18:29:50.000Z"));
    assert_eq!(call.status.as_deref(), Some("failed"));
    assert_eq!(call.ended_reason.as_deref(), Some("failed"));
    assert_eq!(call.ended_group.as_deref(), Some("transport"));
    // Only what was said is filled. `created_at`, `status` and the two that are made of
    // the status; nothing else.
    let filled: Vec<&str> = Field::ALL.iter().filter(|f| f.is_filled(call)).map(|f| f.column()).collect();
    assert_eq!(filled, ["status", "created_at", "ended_reason", "ended_group"]);
}

/// A call that is still going has not ended: no end, no duration, no reason, no group,
/// and no charge yet.
#[tokio::test]
async fn a_call_in_progress_has_not_ended() {
    let server = MockServer::start().await;
    serve_fixtures(&server).await;

    let records = calls(&source(&server), 250, None).await.unwrap();
    let call = &records[5].call;

    assert_eq!(call.status.as_deref(), Some("in-progress"));
    assert_eq!(call.started_at.as_deref(), Some("2026-12-26T12:00:01.000Z"));
    assert_eq!(call.ended_at, None);
    assert_eq!(call.duration_s, None);
    assert_eq!((call.ended_reason.as_deref(), call.ended_group.as_deref()), (None, None));
    assert_eq!((call.cost, call.cost_transport, call.cost_currency.as_deref()), (None, None, None));
}

#[tokio::test]
async fn an_empty_account_is_no_calls_and_not_an_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(LIST))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture(EMPTY)))
        .mount(&server)
        .await;
    let source = source(&server);

    assert!(calls(&source, 250, None).await.unwrap().is_empty());
    assert!(calls(&source, 250, Some("2026-12-01T00:00:00.000Z")).await.unwrap().is_empty());
    // An account with no calls is still an account the pair opens.
    assert_eq!(source.check().await.unwrap(), Checked { assistants: 0 });
    assert_eq!(server.received_requests().await.unwrap().len(), 3);
}

// ---------------------------------------------------------------------------
// Paging and the window.
// ---------------------------------------------------------------------------

/// `last` is the page size and the limit: a first sync asking for three reads one page of
/// three and does not go on to the page it was offered.
#[tokio::test]
async fn last_caps_the_page_size_and_stops_the_walk() {
    let server = MockServer::start().await;
    serve_fixtures(&server).await;

    let records = calls(&source(&server), 3, None).await.unwrap();

    assert_eq!(records.len(), 3);
    assert_eq!(records[0].call.id, "CA00000000000000000000000000000006");
    let sent = server.received_requests().await.unwrap();
    assert_eq!(sent.len(), 1, "the next page was fetched for nothing");
    assert_eq!(sent[0].url.query(), Some("PageSize=3"));

    // A page that comes back longer than it was asked to be is still cut to `last`.
    let records = calls(&source(&server), 2, None).await.unwrap();
    assert_eq!(
        ids(&records),
        ["CA00000000000000000000000000000006", "CA00000000000000000000000000000005"]
    );
}

/// No page is ever asked for in more than the API allows, or in none.
#[tokio::test]
async fn the_page_size_stays_inside_what_the_api_takes() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture(EMPTY)))
        .mount(&server)
        .await;
    let source = source(&server);

    calls(&source, 5000, None).await.unwrap();
    calls(&source, 1, None).await.unwrap();

    let sent = server.received_requests().await.unwrap();
    assert_eq!(sent[0].url.query(), Some("PageSize=1000"));
    assert_eq!(sent[1].url.query(), Some("PageSize=1"));
}

/// Asked for nothing, it asks for nothing.
#[tokio::test]
async fn a_window_of_none_makes_no_request() {
    let server = MockServer::start().await;
    serve_fixtures(&server).await;
    let source = source(&server);

    assert!(calls(&source, 0, None).await.unwrap().is_empty());
    assert!(calls(&source, 0, Some("2026-12-26T00:00:00.000Z")).await.unwrap().is_empty());
    assert!(server.received_requests().await.unwrap().is_empty());
}

/// `since` goes to the API as the day it falls on — which is all the documented filter
/// takes — and the answer is cut here to the instant, strictly.
#[tokio::test]
async fn since_is_sent_as_its_day_and_cut_to_the_instant() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(LIST))
        .and(query_param("PageToken", PAGE_2_TOKEN))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture(PAGE_2)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(LIST))
        .and(query_param("StartTime>", "2026-12-27"))
        .and(query_param("PageSize", "1000"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture(PAGE_1)))
        .mount(&server)
        .await;

    // Exactly when the third call on page 1 was created. "After" means after.
    let records = calls(&source(&server), 250, Some("2026-12-27T09:00:00.000Z")).await.unwrap();

    assert_eq!(
        ids(&records),
        ["CA00000000000000000000000000000006", "CA00000000000000000000000000000005"]
    );
    let sent = server.received_requests().await.unwrap();
    // On the wire the name is spelled out, as the vendor's own examples have it.
    assert_eq!(sent[0].url.query(), Some("PageSize=1000&StartTime%3E=2026-12-27"));
    assert_eq!(sent.len(), 2, "the range is read to its end, not to the first old call");
}

/// The day is the UTC day, whatever offset the instant was written in, and a bare date is
/// that day's first instant.
#[tokio::test]
async fn the_day_sent_is_the_utc_day() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture(EMPTY)))
        .mount(&server)
        .await;
    let source = source(&server);

    // Half past midnight on the 27th in India is still the 26th in UTC.
    calls(&source, 10, Some("2026-12-27T00:30:00+05:30")).await.unwrap();
    calls(&source, 10, Some("2026-12-27")).await.unwrap();

    let sent = server.received_requests().await.unwrap();
    let day = |n: usize| {
        sent[n]
            .url
            .query_pairs()
            .find(|(k, _)| k == "StartTime>")
            .map(|(_, v)| v.to_string())
    };
    assert_eq!(day(0).as_deref(), Some("2026-12-26"));
    assert_eq!(day(1).as_deref(), Some("2026-12-27"));
}

#[tokio::test]
async fn a_since_that_is_not_a_date_is_refused_before_any_request() {
    let server = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture(EMPTY)))
        .mount(&server)
        .await;

    let err = calls(&source(&server), 10, Some("last tuesday")).await.unwrap_err();

    assert!(err.to_string().contains("last tuesday"), "error was: {err}");
    assert!(server.received_requests().await.unwrap().is_empty());
}

/// Nothing the vendor publishes says which way the list is sorted. With a cut, which
/// calls come back must not depend on it. These two pages run oldest first, and the first
/// already holds as many calls after the cut as were asked for: a walk that stopped there
/// would hand back the two oldest. The two newest are returned, newest first.
#[tokio::test]
async fn with_a_cut_the_order_of_the_list_decides_nothing() {
    let call = |n: u32, hour: u32| {
        json!({
            "sid": format!("CA{n:032}"),
            "date_created": format!("Sun, 27 Dec 2026 {hour:02}:00:00 +0000"),
            "status": "completed",
        })
    };
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(query_param("PageToken", "PACA2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "calls": [call(4, 12), call(5, 13), call(6, 14)],
            "next_page_uri": null,
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(query_param_is_missing("PageToken"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "calls": [call(1, 9), call(2, 10), call(3, 11)],
            "next_page_uri": format!("{LIST}?PageSize=1000&Page=1&PageToken=PACA2"),
        })))
        .mount(&server)
        .await;

    let records = calls(&source(&server), 2, Some("2026-12-27T09:30:00.000Z")).await.unwrap();

    assert_eq!(
        ids(&records),
        [
            "CA00000000000000000000000000000006",
            "CA00000000000000000000000000000005",
        ]
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
}

/// A long range is cut down to the newest `last` as it is read. A call with no readable
/// date is never one of those let go on the way: it reaches the mapping, which refuses it
/// by name, rather than vanishing from a range that happened to be longer than `last`.
#[tokio::test]
async fn a_call_with_no_date_is_refused_and_not_dropped_from_a_long_range() {
    let dated = |n: u32| {
        json!({
            "sid": format!("CA{n:032}"),
            "date_created": format!("Sun, 27 Dec 2026 10:{n:02}:00 +0000"),
        })
    };
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(query_param("PageToken", "PACA2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "calls": [dated(4), dated(5), dated(6)],
            "next_page_uri": null,
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(query_param_is_missing("PageToken"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "calls": [dated(1), { "sid": "CA-undated", "status": "completed" }, dated(2), dated(3)],
            "next_page_uri": format!("{LIST}?PageSize=1000&Page=1&PageToken=PACA2"),
        })))
        .mount(&server)
        .await;

    // Six dated calls after the cut and room for two.
    let err = calls(&source(&server), 2, Some("2026-12-27T00:00:00.000Z")).await.unwrap_err();

    assert!(
        err.to_string().contains("call CA-undated came back with no readable date_created"),
        "error was: {err}"
    );
}

/// A call handed over twice — one page overlapping the next — is one call.
#[tokio::test]
async fn a_call_on_two_pages_is_returned_once() {
    let server = MockServer::start().await;
    // Every request gets page 1, which names a next page; that page is page 1 again.
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture(PAGE_1)))
        .mount(&server)
        .await;

    let records = calls(&source(&server), 250, None).await.unwrap();

    assert_eq!(records.len(), 3);
    // And a page that names itself as the next one ends the walk instead of looping.
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
}

/// A `next_page_uri` that never runs out is stopped, with an error, after a fixed number
/// of pages — not followed until something else gives way.
#[tokio::test]
async fn a_walk_that_never_ends_is_stopped() {
    let server = MockServer::start().await;
    let pages = Arc::new(AtomicUsize::new(0));
    let counter = pages.clone();
    Mock::given(method("GET"))
        .respond_with(move |_: &Request| {
            let n = counter.fetch_add(1, Ordering::SeqCst) + 1;
            ResponseTemplate::new(200).set_body_json(json!({
                "calls": [],
                "next_page_uri": format!("{LIST}?PageSize=50&Page={n}&PageToken=PA{n}"),
            }))
        })
        .mount(&server)
        .await;

    let err = calls(&source(&server), 250, None).await.unwrap_err();

    assert!(err.to_string().contains("after 500 pages"), "error was: {err}");
    assert_eq!(pages.load(Ordering::SeqCst), 500);
}

#[tokio::test]
async fn an_answer_without_a_list_of_calls_is_an_error_not_an_empty_account() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "message": "hello" })))
        .mount(&server)
        .await;

    let err = calls(&source(&server), 250, None).await.unwrap_err();

    assert!(err.to_string().contains("without a `calls` list"), "error was: {err}");
}

// ---------------------------------------------------------------------------
// Where the next request goes is not for a response to decide.
// ---------------------------------------------------------------------------

/// The next request carries the account's credentials. A `next_page_uri` naming anything
/// but this account's call list is refused, and nothing is sent to it.
#[tokio::test]
async fn a_next_page_that_is_not_this_accounts_call_list_is_not_followed() {
    for next in [
        // Somebody else's account.
        "/2010-04-01/Accounts/ACbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/Calls.json?PageSize=50&Page=1",
        // Another host, three ways.
        "https://example.invalid/2010-04-01/Accounts/ACaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/Calls.json?Page=1",
        "//example.invalid/2010-04-01/Accounts/ACaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/Calls.json?Page=1",
        "@example.invalid/2010-04-01/Accounts/ACaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/Calls.json?Page=1",
        // This account, another resource: a recording is never asked for.
        "/2010-04-01/Accounts/ACaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/Recordings.json?PageSize=50",
        "/2010-04-01/Accounts/ACaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/Calls/CA00000000000000000000000000000006/Recordings.json?x=/Calls.json?",
        // The list's own path with something after it that is not a query.
        "/2010-04-01/Accounts/ACaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/Calls.json/../Recordings.json",
        "/2010-04-01/Accounts/ACaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/Calls.json",
    ] {
        let server = MockServer::start().await;
        Mock::given(any())
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "calls": [],
                "next_page_uri": next,
            })))
            .mount(&server)
            .await;

        let err = calls(&source(&server), 250, None).await.unwrap_err();

        assert!(err.to_string().contains("not followed"), "{next}: error was: {err}");
        let sent = server.received_requests().await.unwrap();
        assert_eq!(sent.len(), 1, "{next}: a second request was made");
        assert_eq!(sent[0].url.path(), LIST);
    }
}

/// The identifier is hexadecimal and may be typed in either case; the API may spell it in
/// the other one. That is the same account, and its next page is followed.
#[tokio::test]
async fn the_accounts_own_next_page_is_followed_whatever_case_it_is_spelled_in() {
    let typed = "ACAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    let server = MockServer::start().await;
    serve_fixtures(&server).await;
    // The first request goes out under the identifier as typed, and is answered with
    // page 1. Page 1 names its next page under the lower-case spelling, which is where
    // the fixtures are served.
    Mock::given(method("GET"))
        .and(path(format!("/2010-04-01/Accounts/{typed}/Calls.json")))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture(PAGE_1)))
        .mount(&server)
        .await;

    let source = Twilio::at(server.uri(), typed, TOKEN).retrying(FAST);
    let records = calls(&source, 250, None).await.unwrap();

    assert_eq!(records.len(), 6);
}

/// A redirect is a second request to wherever the first one said. None is made.
#[tokio::test]
async fn a_redirect_is_not_followed() {
    let elsewhere = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture(EMPTY)))
        .mount(&elsewhere)
        .await;
    let server = MockServer::start().await;
    Mock::given(any())
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("Location", format!("{}{LIST}", elsewhere.uri()).as_str()),
        )
        .mount(&server)
        .await;

    let err = calls(&source(&server), 250, None).await.unwrap_err();

    assert!(err.to_string().contains("302"), "error was: {err}");
    assert_eq!(server.received_requests().await.unwrap().len(), 1, "a redirect is not retried");
    assert!(
        elsewhere.received_requests().await.unwrap().is_empty(),
        "the credentials were carried to where the redirect pointed"
    );
}

// ---------------------------------------------------------------------------
// Read-only, and no audio.
// ---------------------------------------------------------------------------

/// The wire test of this connector's own. The mock answers every method, so a request
/// that was not a GET would be answered rather than refused, and the assertions below are
/// the only thing that fails. Every request the connector can make is driven: a first
/// sync, a sync with a cut, both of them across a page boundary, the connection test, and
/// the catalog, which makes none.
#[tokio::test]
async fn every_request_it_makes_is_a_get_of_the_call_list() {
    let server = MockServer::start().await;
    Mock::given(any())
        .and(query_param("PageToken", PAGE_2_TOKEN))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture(PAGE_2)))
        .mount(&server)
        .await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture(PAGE_1)))
        .mount(&server)
        .await;
    let source = source(&server);

    assert_eq!(calls(&source, 250, None).await.unwrap().len(), 6);
    assert_eq!(calls(&source, 250, Some("2026-12-26T00:00:00.000Z")).await.unwrap().len(), 6);
    source.check().await.unwrap();
    let catalog = source.catalog(ORG).await.unwrap();
    assert!(catalog.assistants.is_empty() && catalog.tools.is_empty());

    let sent = server.received_requests().await.unwrap();
    // Two pages, twice, and one for the connection test. The catalog asked for nothing.
    assert_eq!(sent.len(), 5, "{:?}", sent.iter().map(|r| r.url.to_string()).collect::<Vec<_>>());
    for req in &sent {
        assert_eq!(req.method.as_str(), "GET", "a {} left for {}", req.method, req.url.path());
        // No audio (Must-never): every call on these pages names a `Recordings` resource
        // of its own, and not one of them is asked for. The call list is the only path.
        assert_eq!(req.url.path(), LIST, "a request left for something that is not the call list");
    }
}

/// The same Must-never, held on the text of the connector's two files. A recording is a
/// sub-resource with a path of its own, listed on every call under `subresource_uris`; a
/// request for one would have to spell that path, or read that key, in one of these
/// files. Neither does, neither names an audio file, and the mapping never touches the
/// column a recording's address would go in.
#[test]
fn neither_file_can_name_a_recording_or_an_audio_file() {
    for (file, text) in [
        ("engine/src/twilio.rs", include_str!("../src/twilio.rs")),
        ("engine/src/sources/twilio.rs", include_str!("../src/sources/twilio.rs")),
    ] {
        for named in ["Recordings", "subresource_uris", "recording_url", "/Media", ".mp3", ".wav"] {
            assert!(!text.contains(named), "{file} names {named:?}");
        }
    }
}

// ---------------------------------------------------------------------------
// The credentials: one header, and nothing else.
// ---------------------------------------------------------------------------

/// Both halves travel as HTTP Basic, on every page, and nowhere in a URL. The account
/// identifier is in the *path* of every request, because the API puts it there; it is in
/// no query and no user-info, and the token is in no part of any URL at all.
#[tokio::test]
async fn the_pair_travels_in_the_authorization_header_and_the_token_never_in_a_url() {
    let server = MockServer::start().await;
    let expected = format!("Basic {}", basic(SID, TOKEN));
    Mock::given(method("GET"))
        .and(header("authorization", expected.as_str()))
        .and(query_param("PageToken", PAGE_2_TOKEN))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture(PAGE_2)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(header("authorization", expected.as_str()))
        .and(query_param_is_missing("PageToken"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture(PAGE_1)))
        .mount(&server)
        .await;
    let source = source(&server);

    // A request without the header matches neither mock and comes back 404, so these
    // succeeding is the header being right on the first page and on the second.
    assert_eq!(calls(&source, 250, None).await.unwrap().len(), 6);
    source.check().await.unwrap();

    let sent = server.received_requests().await.unwrap();
    assert_eq!(sent.len(), 3);
    for req in &sent {
        let url = req.url.as_str();
        no_part_of(TOKEN, 6, url);
        no_part_of(&basic(SID, TOKEN), 12, url);
        assert_eq!(req.url.username(), "", "user-info in {url}");
        assert_eq!(req.url.password(), None, "user-info in {url}");
        assert!(!req.url.query().unwrap_or_default().contains(SID), "the account is in a query: {url}");
        assert_eq!(req.headers.get_all("authorization").iter().count(), 1);
    }
}

/// Fails when `text` holds any run of `n` characters of `secret`.
#[track_caller]
fn no_part_of(secret: &str, n: usize, text: &str) {
    let chars: Vec<char> = secret.chars().collect();
    for window in chars.windows(n) {
        let part: String = window.iter().collect();
        assert!(!text.contains(&part), "{part:?}, a piece of a credential, is in: {text}");
    }
}

/// Every way an error is ever shown — the one line the API passes to the browser, the
/// chain the command line prints, and the debug form a panic or a log would carry — holds
/// no part of either credential, no `Basic` value, and no URL (the URL names the account).
#[track_caller]
fn names_no_credential(err: &anyhow::Error) {
    let text = format!("{err}\n{err:#}\n{err:?}");
    no_part_of(SECRET_SID, 8, &text);
    no_part_of(TOKEN, 6, &text);
    no_part_of(&basic(SECRET_SID, TOKEN), 12, &text);
    assert!(!text.contains("://"), "a URL is in an error: {text}");
    assert!(!text.contains("/2010-04-01"), "a request path is in an error: {text}");
}

/// The sentinel pair, against `server`.
fn secret_source(server: &MockServer) -> Twilio {
    Twilio::at(server.uri(), SECRET_SID, TOKEN).retrying(FAST)
}

/// Every error the connector can return from a request, each made to happen with a
/// sentinel pair, and each one read in every form it can be shown in. The bodies below
/// quote the pair back, the way a careless server or proxy might: an error never quotes a
/// body.
#[tokio::test]
async fn no_error_names_a_credential_or_a_url() {
    let echo = format!("no such account {SECRET_SID}; token {TOKEN}; Basic {}", basic(SECRET_SID, TOKEN));
    let own_list = format!("/2010-04-01/Accounts/{SECRET_SID}/Calls.json");
    let cases: Vec<(&str, ResponseTemplate, &str)> = vec![
        ("rejected", ResponseTemplate::new(401).set_body_string(echo.clone()), "401"),
        ("forbidden", ResponseTemplate::new(403).set_body_string(echo.clone()), "403"),
        ("not found", ResponseTemplate::new(404).set_body_string(echo.clone()), "404"),
        ("redirected", ResponseTemplate::new(302).insert_header("Location", own_list.as_str()), "302"),
        ("throttled", ResponseTemplate::new(429).set_body_string(echo.clone()), "kept failing"),
        ("broken", ResponseTemplate::new(503).set_body_string(echo.clone()), "kept failing"),
        ("not json", ResponseTemplate::new(200).set_body_string(echo.clone()), "body"),
        ("no list", ResponseTemplate::new(200).set_body_json(json!({ "detail": echo })), "without a `calls` list"),
        (
            "foreign next page",
            ResponseTemplate::new(200).set_body_json(json!({
                "calls": [],
                "next_page_uri": format!("/2010-04-01/Accounts/{SECRET_SID}/Recordings.json?t={TOKEN}"),
            })),
            "not followed",
        ),
        (
            "a call with no id",
            ResponseTemplate::new(200).set_body_json(json!({ "calls": [{ "account_sid": SECRET_SID }] })),
            "no sid",
        ),
        (
            "a call with no date",
            ResponseTemplate::new(200).set_body_json(json!({
                "calls": [{ "sid": "CA00000000000000000000000000000001", "account_sid": SECRET_SID }],
            })),
            "no readable date_created",
        ),
    ];

    for (what, response, says) in cases {
        let server = MockServer::start().await;
        Mock::given(any()).respond_with(response).mount(&server).await;
        let source = secret_source(&server);

        let err = calls(&source, 250, None).await.unwrap_err();
        assert!(format!("{err:#}").contains(says), "{what}: error was: {err:#}");
        names_no_credential(&err);

        // The connection test asks the same question of the same resource. It does not
        // read the calls, so a call it could not have mapped is not its failure.
        match source.check().await {
            Err(err) => names_no_credential(&err),
            Ok(_) => assert!(what.starts_with("a call") || what == "foreign next page", "{what}: the check passed"),
        }
    }

    // Nothing listening at all: the client's own error is the one that names a URL. The
    // port is one that was just open and has been closed again.
    let closed = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}", listener.local_addr().unwrap())
    };
    let nowhere = Twilio::at(closed, SECRET_SID, TOKEN).retrying(FAST);
    let err = calls(&nowhere, 250, None).await.unwrap_err();
    assert!(err.to_string().contains("GET Calls failed"), "error was: {err}");
    names_no_credential(&err);
    names_no_credential(&nowhere.check().await.unwrap_err());
}

/// The identifier is typed by a person and goes into a path. One that is not shaped like
/// one is refused before anything is sent — and refused without being repeated, because
/// what was typed into that field might as easily have been the token.
#[tokio::test]
async fn an_account_identifier_that_is_not_one_is_refused_without_a_request_or_an_echo() {
    let server = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture(EMPTY)))
        .mount(&server)
        .await;

    for typed in [
        TOKEN,
        "",
        "AC123",
        "ACaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "ACzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz",
        "acaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "CAaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "ACaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/..",
        "ACaaaaaaaaaaaaaaaaaaaaaaaaaaaa?x=1",
        "ACaaaaaaaaaaaaaaaaaaaaaaaaaaaaa#aa",
        "AC aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "ACääääääääääääääää",
    ] {
        let source = Twilio::at(server.uri(), typed, TOKEN).retrying(FAST);
        for err in [
            calls(&source, 250, None).await.unwrap_err(),
            source.check().await.unwrap_err(),
        ] {
            let text = format!("{err}\n{err:#}\n{err:?}");
            assert!(text.contains("account SID is not one"), "{typed:?}: error was: {text}");
            if typed.len() >= 6 {
                assert!(!text.contains(typed), "{typed:?} was repeated in: {text}");
            }
            no_part_of(TOKEN, 6, &text);
        }
    }
    assert!(server.received_requests().await.unwrap().is_empty(), "something was sent");
}

/// What `graphify sync` prints is what a cron job's log holds. With a pair in the
/// environment that cannot work, the command fails before anything is sent, says which
/// half is at fault, and prints no part of either — the half that was typed wrongly
/// included, since what lands in the wrong field is as likely as not the other half.
#[test]
fn the_sync_command_prints_neither_half_when_it_fails() {
    // One character short of being an identifier, so it is refused by its shape.
    const NOT_AN_SID: &str = "ACcccccccccccccccccccccccccccccccz";
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("graphify.db");
    Db::open(&path).unwrap().create_org_as("carrier", NAME).unwrap();
    let sync = || {
        let mut cmd = assert_cmd::Command::cargo_bin("graphify").unwrap();
        cmd.args(["sync", "--org", "carrier"])
            .env("GRAPHIFY_DB", &path)
            .env_remove("GRAPHIFY_SECRET")
            .env_remove("TWILIO_ACCOUNT_SID")
            .env_remove("TWILIO_AUTH_TOKEN")
            // Nothing below is meant to send anything. Were the checks that stop it ever
            // lost, the request would go to a proxy that is not there — never to the
            // vendor, with whatever is in this environment.
            .env("HTTPS_PROXY", "http://127.0.0.1:9")
            .env("https_proxy", "http://127.0.0.1:9")
            .env("ALL_PROXY", "http://127.0.0.1:9")
            .env("all_proxy", "http://127.0.0.1:9")
            .env_remove("NO_PROXY")
            .env_remove("no_proxy");
        cmd
    };
    let printed = |cmd: &mut assert_cmd::Command| {
        let output = cmd.assert().failure().get_output().clone();
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    };

    // Half a pair: the half that is missing is named, the half that is there is not shown.
    let text = printed(sync().env("TWILIO_ACCOUNT_SID", SECRET_SID));
    assert!(text.contains("no Twilio auth token for org carrier: set TWILIO_AUTH_TOKEN"), "{text}");
    no_part_of(SECRET_SID, 6, &text);

    // A whole pair whose identifier is not one.
    let text = printed(sync().env("TWILIO_ACCOUNT_SID", NOT_AN_SID).env("TWILIO_AUTH_TOKEN", TOKEN));
    assert!(text.contains("the account SID is not one"), "{text}");
    no_part_of(NOT_AN_SID, 6, &text);
    no_part_of(TOKEN, 6, &text);
    assert!(!text.contains("://"), "a URL was printed: {text}");
}

// ---------------------------------------------------------------------------
// A 401, retries, and the connection test.
// ---------------------------------------------------------------------------

/// A rejected pair is said once, as what it is, and is not tried again.
#[tokio::test]
async fn a_401_is_reported_and_not_retried() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;

    let err = calls(&source(&server), 250, None).await.unwrap_err();

    assert_eq!(err.to_string(), "GET Calls returned 401 Unauthorized");
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_500_is_retried_and_the_next_try_counts() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    serve_fixtures(&server).await;

    let records = calls(&source(&server), 250, None).await.unwrap();

    assert_eq!(records.len(), 6);
    assert_eq!(server.received_requests().await.unwrap().len(), 3);
}

#[tokio::test]
async fn a_429_wall_gives_up_after_the_budget() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(429))
        .mount(&server)
        .await;

    let err = calls(&source(&server), 250, None).await.unwrap_err();

    assert!(err.to_string().contains("5 retries"), "error was: {err}");
    // The first attempt plus five retries.
    assert_eq!(server.received_requests().await.unwrap().len(), 6);
}

/// "Is this pair any good": one GET, for one call's worth of the list. Not the account
/// resource, which answers with the account's token in its body.
#[tokio::test]
async fn a_check_is_one_get_for_one_call() {
    let server = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture(PAGE_1)))
        .mount(&server)
        .await;

    // Awaited after the source that made it is gone, which is how the API uses it.
    let probe = source(&server).check();
    let found = probe.await.unwrap();

    // A carrier account has no assistants to count.
    assert_eq!(found, Checked { assistants: 0 });
    let sent = server.received_requests().await.unwrap();
    assert_eq!(sent.len(), 1, "the check went on to a second page");
    assert_eq!(sent[0].method.as_str(), "GET");
    assert_eq!(sent[0].url.path(), LIST);
    assert_eq!(sent[0].url.query(), Some("PageSize=1"));
}

/// A person is waiting on the button: a check that fails is not tried again, whatever the
/// source's own retry policy is.
#[tokio::test]
async fn a_check_that_fails_is_not_tried_again() {
    let server = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;

    let err = source(&server).check().await.unwrap_err();

    assert!(err.to_string().contains("kept failing after 0 retries"), "error was: {err}");
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

/// The client's own functions take the same two guards as the source built on them.
#[tokio::test]
async fn the_client_alone_is_held_to_the_same_account_and_host() {
    let server = MockServer::start().await;
    serve_fixtures(&server).await;
    let auth = Auth {
        account: SID.into(),
        token: TOKEN.into(),
    };
    let opts = FetchOpts {
        last: 250,
        since: None,
    };

    let raw = fetch_calls_at(&server.uri(), &auth, &opts, FAST).await.unwrap();
    assert_eq!(raw.len(), 6);
    // Raw: as the API returned them, the note in the fixture's envelope left behind.
    assert_eq!(raw[0]["sid"], "CA00000000000000000000000000000006");
    probe_at(&server.uri(), &auth).await.unwrap();

    // A base with a slash on the end is the same base.
    let slashed = format!("{}/", server.uri());
    assert_eq!(fetch_calls_at(&slashed, &auth, &opts, FAST).await.unwrap().len(), 6);
    for req in server.received_requests().await.unwrap() {
        assert_eq!(req.url.path(), LIST);
    }
    assert_eq!(DEFAULT_BASE, "https://api.twilio.com");
}

// ---------------------------------------------------------------------------
// Missing is NULL, never 0 — one test per numeric column this connector maps.
// ---------------------------------------------------------------------------

/// The ways a value can be not there. The schema marks every property nullable and
/// describes several as "empty", so all of them are "not said".
fn not_there(key: &str) -> Vec<Value> {
    vec![
        bare(json!({})),
        bare(json!({ key: null })),
        bare(json!({ key: "" })),
        bare(json!({ key: "   " })),
        bare(json!({ key: "soon" })),
        // A number where the schema says a string is not a value this connector was
        // told how to read.
        bare(json!({ key: 12 })),
    ]
}

/// `duration` is empty for a call that was busy, failed, not answered or still going.
/// That is no duration — not a call that lasted no time.
#[test]
fn a_missing_duration_is_null_and_not_zero_seconds() {
    for raw in not_there("duration") {
        assert_eq!(mapped(raw.clone()).duration_s, None, "{raw}");
    }
    for bad in ["-5", "NaN", "inf"] {
        assert_eq!(mapped(bare(json!({ "duration": bad }))).duration_s, None, "{bad}");
    }
    // A zero that was said is a zero.
    assert_eq!(mapped(bare(json!({ "duration": "0" }))).duration_s, Some(0.0));
    assert_eq!(mapped(bare(json!({ "duration": " 61 " }))).duration_s, Some(61.0));
}

/// A call that has not been priced has no cost. It did not cost nothing.
#[test]
fn a_missing_price_is_a_null_cost_and_not_a_cost_of_zero() {
    for mut raw in not_there("price") {
        raw["price_unit"] = json!("USD");
        assert_eq!(mapped(raw.clone()).cost, None, "{raw}");
    }
    assert_eq!(mapped(bare(json!({ "price": "0.00000", "price_unit": "USD" }))).cost, Some(0.0));
}

/// The same for the part of the cost this source can name.
#[test]
fn a_missing_price_is_a_null_transport_cost_and_not_zero() {
    for mut raw in not_there("price") {
        raw["price_unit"] = json!("USD");
        assert_eq!(mapped(raw.clone()).cost_transport, None, "{raw}");
    }
    assert_eq!(
        mapped(bare(json!({ "price": "0.00000", "price_unit": "USD" }))).cost_transport,
        Some(0.0)
    );
}

/// No amount, no unit — and no unit, no amount. A unit beside nothing is the unit of
/// nothing; an amount with no unit cannot be added to anything.
#[test]
fn a_cost_and_its_unit_arrive_together_or_not_at_all() {
    let costs = |raw: Value| {
        let call = mapped(raw);
        (call.cost, call.cost_transport, call.cost_currency)
    };
    let none = (None, None, None);

    // A unit and no price.
    assert_eq!(costs(bare(json!({ "price": null, "price_unit": "USD" }))), none);
    // A price and nothing that is a unit. "Always capitalized", the schema says, so one
    // that is not is not corrected into one; and `credits` is not a currency.
    for unit in [json!(null), json!(""), json!("usd"), json!("US"), json!("DOLLARS"), json!("credits"), json!(840)] {
        assert_eq!(costs(bare(json!({ "price": "-0.0085", "price_unit": unit }))), none, "{unit}");
    }
    assert_eq!(costs(bare(json!({ "price": "-0.0085" }))), none);
}

/// The sign. Every priced call in the vendor's examples is below zero: a charge is written
/// as money leaving the account, and is stored as its size. A price above zero is in no
/// example of a call and nothing says what it would mean, so it is not stored as a cost —
/// and it is certainly not stored as a negative one.
#[test]
fn a_charge_is_stored_as_its_size_and_a_positive_price_is_not_stored() {
    let priced = |price: &str| {
        let call = mapped(bare(json!({ "price": price, "price_unit": "USD" })));
        (call.cost, call.cost_transport, call.cost_currency)
    };
    let usd = |amount: f64| (Some(amount), Some(amount), Some("USD".to_string()));

    assert_eq!(priced("-0.00850"), usd(0.0085));
    assert_eq!(priced("-0.200"), usd(0.2));
    assert_eq!(priced("-12"), usd(12.0));
    assert_eq!(priced("0.00850"), (None, None, None));
    for nonsense in ["NaN", "-inf", "inf", "free"] {
        assert_eq!(priced(nonsense), (None, None, None), "{nonsense}");
    }
    // Zero either way round is zero, and not a negative one.
    for zero in ["0", "-0", "-0.00000"] {
        let (cost, _, _) = priced(zero);
        assert!(cost == Some(0.0) && cost.unwrap().is_sign_positive(), "{zero}: {cost:?}");
    }
}

// ---------------------------------------------------------------------------
// How a call ended.
// ---------------------------------------------------------------------------

/// The status is the only thing the resource says about how a call ended. The vendor's
/// document names eight and defines none, so this table is the reading, in one place.
#[test]
fn a_status_and_a_direction_become_a_reason_and_a_group() {
    let cases: [(&str, Option<&str>, Option<&str>); 19] = [
        // Not over: no reason, no group.
        ("queued", Some("outbound-api"), None),
        ("ringing", Some("inbound"), None),
        ("in-progress", Some("inbound"), None),
        ("in-progress", None, None),
        // Over, and nothing says who hung up.
        ("completed", Some("inbound"), Some("unknown")),
        ("completed", Some("outbound-api"), Some("unknown")),
        ("completed", None, Some("unknown")),
        // The far end of a call this account placed was engaged, or let it ring.
        ("busy", Some("outbound-api"), Some("customer")),
        ("no-answer", Some("outbound-api"), Some("customer")),
        ("no-answer", Some("outbound-dial"), Some("customer")),
        ("busy", Some("trunking-terminating"), Some("customer")),
        // The same words on a call that came in, or whose direction is not said, do not
        // say which side declined. Nobody is named.
        ("busy", Some("inbound"), Some("other")),
        ("no-answer", Some("trunking-originating"), Some("other")),
        ("no-answer", None, Some("other")),
        ("busy", Some("sideways"), Some("other")),
        // The carrier could not put it through.
        ("failed", Some("outbound-api"), Some("transport")),
        ("failed", None, Some("transport")),
        // Stopped before it was answered, by a side the word does not name; and a word
        // that is not on the list at all.
        ("canceled", Some("outbound-api"), Some("other")),
        ("something-new", Some("inbound"), Some("other")),
    ];

    for (status, direction, group) in cases {
        let call = mapped(bare(json!({ "status": status, "direction": direction })));
        assert_eq!(call.status.as_deref(), Some(status));
        assert_eq!(call.call_type.as_deref(), direction);
        assert_eq!(call.ended_group.as_deref(), group, "{status} / {direction:?}");
        // The reason is the status, verbatim, exactly when there is a group.
        assert_eq!(call.ended_reason.as_deref(), group.map(|_| status), "{status} / {direction:?}");
        if let Some(group) = group {
            assert!(ENDED_GROUPS.contains(&group), "{group} is not one of the eleven");
        }
    }

    // No status at all is no reason and no group, not `other`.
    let call = mapped(bare(json!({ "direction": "inbound" })));
    assert_eq!((call.status, call.ended_reason, call.ended_group), (None, None, None));
}

// ---------------------------------------------------------------------------
// Instants, and the two things a call must have.
// ---------------------------------------------------------------------------

#[test]
fn an_rfc_2822_date_becomes_a_fixed_width_utc_instant() {
    let at = |text: &str| mapped(bare(json!({ "start_time": text }))).started_at;

    assert_eq!(at("Sun, 27 Dec 2026 10:05:02 +0000").as_deref(), Some("2026-12-27T10:05:02.000Z"));
    // Another offset is the same instant, said in UTC.
    assert_eq!(at("Sun, 27 Dec 2026 15:35:02 +0530").as_deref(), Some("2026-12-27T10:05:02.000Z"));
    assert_eq!(at("Sat, 26 Dec 2026 23:30:00 -0800").as_deref(), Some("2026-12-27T07:30:00.000Z"));
    // The zone as a name, which the same format allows.
    assert_eq!(at("Sun, 27 Dec 2026 10:05:02 GMT").as_deref(), Some("2026-12-27T10:05:02.000Z"));
    // Something that is not a date is no date. It is not an error and it is not today.
    for odd in ["", "soon", "2026-12-27T10:05:02Z", "27/12/2026"] {
        assert_eq!(at(odd), None, "{odd}");
    }

    let call = mapped(bare(json!({ "end_time": "Sun, 27 Dec 2026 10:06:03 +0000" })));
    assert_eq!(call.ended_at.as_deref(), Some("2026-12-27T10:06:03.000Z"));
    assert_eq!(call.created_at.as_deref(), Some("2026-12-27T10:05:00.000Z"));
}

/// A call that cannot be keyed is an error, not a row under a made-up id. And one with no
/// creation date is refused too: retention deletes by it, so a row without one is a row
/// that is never removed.
#[test]
fn a_call_with_no_id_or_no_creation_date_is_refused() {
    let no_id = record(&json!({ "date_created": "Sun, 27 Dec 2026 10:05:00 +0000" }), ORG);
    assert!(no_id.unwrap_err().to_string().contains("no sid"));
    let empty_id = record(&json!({ "sid": " ", "date_created": "Sun, 27 Dec 2026 10:05:00 +0000" }), ORG);
    assert!(empty_id.unwrap_err().to_string().contains("no sid"));

    for date in [json!(null), json!(""), json!("soon"), json!(1798366500)] {
        let err = record(&json!({ "sid": "CA1", "date_created": date }), ORG).unwrap_err();
        assert!(
            err.to_string().contains("call CA1 came back with no readable date_created"),
            "{date}: {err}"
        );
    }
}

/// One call that cannot be mapped fails the page, as it does for the first connector: a
/// sync that silently stored five calls out of six would be a count nobody could trust.
#[tokio::test]
async fn one_call_that_cannot_be_mapped_fails_the_read() {
    let server = MockServer::start().await;
    let mut page = fixture(PAGE_2);
    page["calls"][1].as_object_mut().unwrap().remove("date_created");
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page))
        .mount(&server)
        .await;

    let err = calls(&source(&server), 250, None).await.unwrap_err();

    assert!(
        err.to_string().contains("call CA00000000000000000000000000000002 came back with no readable"),
        "error was: {err}"
    );
}

// ---------------------------------------------------------------------------
// What it says it is (S-103, S-108, S-150).
// ---------------------------------------------------------------------------

/// S-108's acceptance, with the connector it was waiting for: a telephony leg declares no
/// transcript — nor turns, tools, latency, analysis, agent or model cost — and the API
/// says so to whoever asks.
#[test]
fn it_declares_what_a_telephony_leg_can_report_and_nothing_else() {
    let declared: Vec<&str> = KIND.reports.iter().map(|f| f.column()).collect();
    assert_eq!(
        declared,
        [
            "phone_number_id",
            "call_type",
            "status",
            "created_at",
            "started_at",
            "ended_at",
            "duration_s",
            "ended_reason",
            "ended_group",
            "cost",
            "cost_transport",
            "cost_currency",
        ]
    );
    for never in [
        Field::AssistantId,
        Field::Transcript,
        Field::Turns,
        Field::ToolCalls,
        Field::ToolFailures,
        Field::Transferred,
        Field::LatTurnP50Ms,
        Field::LatModelAvgMs,
        Field::SuccessEval,
        Field::Summary,
        Field::Structured,
        Field::CostLlm,
        Field::CostStt,
        Field::CostTts,
        Field::LlmPromptTokens,
        // No audio: a recording is a sub-resource, never asked for, so there is no URL.
        Field::RecordingUrl,
    ] {
        assert!(!KIND.reports.contains(&never), "{} is declared", never.column());
    }

    let kind = sources::kind(NAME).expect("the registry knows the provider");
    assert_eq!(Twilio::at("http://unused.invalid", SID, TOKEN).reports(), kind.reports);
    assert!(PROVIDERS.contains(&NAME));
    // Two secrets, in the order a person is asked for them, each with its own override.
    assert_eq!(kind.secrets, [ACCOUNT, NAME]);
    assert_eq!(sources::env_var(ACCOUNT), Some("TWILIO_ACCOUNT_SID"));
    assert_eq!(sources::env_var(NAME), Some("TWILIO_AUTH_TOKEN"));
    // Calls, and no agents: nothing offers to read a prompt that is not there.
    assert!(!kind.catalog);
    assert!(kind.per_turn.is_none());

    // What goes to the browser.
    let said = serde_json::to_value(kind).unwrap();
    assert_eq!(said["provider"], "twilio");
    assert_eq!(said["secrets"], json!(["twilio_account_sid", "twilio"]));
    assert_eq!(said["catalog"], false);
    let reports = said["reports"].as_array().unwrap();
    assert!(reports.contains(&json!("duration_s")) && !reports.contains(&json!("transcript")));
    // Not the names of the variables: a browser has no use for them.
    assert!(!said.to_string().contains("TWILIO_"), "{said}");
}

/// The declaration, against what the fixtures really fill: nothing undeclared is filled,
/// and nothing declared is filled nowhere.
#[tokio::test]
async fn the_declaration_is_exactly_what_the_fixtures_fill() {
    let server = MockServer::start().await;
    serve_fixtures(&server).await;
    let records = calls(&source(&server), 250, None).await.unwrap();

    let filled: Vec<Field> = Field::ALL
        .iter()
        .copied()
        .filter(|f| records.iter().any(|r| f.is_filled(&r.call)))
        .collect();
    assert_eq!(filled, KIND.reports);
    assert!(records.iter().all(|r| r.tools.is_empty()));
}

// ---------------------------------------------------------------------------
// The whole path: the store, the API, and a sync.
// ---------------------------------------------------------------------------

/// `Secrets` reads the environment before the store, and tests share one process. Every
/// test that opens a source through the store takes this first. Async, because the
/// environment is read on the far side of an `await`.
async fn env_lock() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(())).lock().await
}

const VARIABLES: [&str; 3] = ["TWILIO_ACCOUNT_SID", "TWILIO_AUTH_TOKEN", "GRAPHIFY_SECRET"];

/// The environment with none of the pair in it, put back that way when a test ends —
/// passed or not, so one failure does not become five.
struct CleanEnv;

impl CleanEnv {
    fn new() -> Self {
        for var in VARIABLES {
            std::env::remove_var(var);
        }
        CleanEnv
    }
}

impl Drop for CleanEnv {
    fn drop(&mut self) {
        for var in VARIABLES {
            std::env::remove_var(var);
        }
    }
}

struct Store {
    dir: TempDir,
    db: Db,
    secrets: Secrets,
    org: i64,
}

/// A database with one org on this provider, and nothing stored for it yet.
fn store() -> Store {
    let dir = TempDir::new().unwrap();
    let db = Db::open(dir.path().join("graphify.db")).unwrap();
    let secrets = Secrets::open(dir.path().join(".secret")).unwrap();
    let org = db.create_org_as("carrier", NAME).unwrap();
    Store { dir, db, secrets, org }
}

/// Neither half alone opens anything, and the sentence says which half is missing and
/// where to put it — without saying anything about the half that is there.
#[tokio::test]
async fn the_source_opens_only_with_both_halves_of_the_pair() {
    let _guard = env_lock().await;
    let _env = CleanEnv::new();
    let s = store();
    let org = s.db.org_by_id(s.org).unwrap().unwrap();
    let open = |base: Option<&str>| sources::open_at(&s.db, &s.secrets, &org, base).map(|_| ());

    let err = open(None).unwrap_err().to_string();
    assert_eq!(err, "no Twilio account SID for org carrier: set TWILIO_ACCOUNT_SID or store one via the API");

    // The token alone opens nothing either, and it is not what the sentence shows.
    s.secrets.set(&s.db, Some(s.org), NAME, TOKEN).unwrap();
    let err = open(None).unwrap_err().to_string();
    assert_eq!(err, "no Twilio account SID for org carrier: set TWILIO_ACCOUNT_SID or store one via the API");
    s.db.conn().execute("DELETE FROM secrets", []).unwrap();

    s.secrets.set(&s.db, Some(s.org), ACCOUNT, SECRET_SID).unwrap();
    let err = open(None).unwrap_err().to_string();
    assert_eq!(err, "no Twilio auth token for org carrier: set TWILIO_AUTH_TOKEN or store one via the API");
    no_part_of(SECRET_SID, 8, &err);

    s.secrets.set(&s.db, Some(s.org), NAME, TOKEN).unwrap();
    open(None).unwrap();

    // Each half is its own row, sealed: neither is in the database file as it was typed.
    let bytes = std::fs::read(s.dir.path().join("graphify.db")).unwrap();
    let file = String::from_utf8_lossy(&bytes);
    assert!(!file.contains(TOKEN) && !file.contains(SECRET_SID), "a credential is stored in the clear");
}

/// The pair as stored reaches the API as the pair, and the environment wins over the
/// store for each half separately — the order every key has always been read in.
#[tokio::test]
async fn the_stored_pair_is_what_is_sent_and_the_environment_wins_over_it() {
    let _guard = env_lock().await;
    let _env = CleanEnv::new();
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(LIST))
        .and(header("authorization", format!("Basic {}", basic(SID, TOKEN)).as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture(EMPTY)))
        .mount(&server)
        .await;
    let s = store();
    let org = s.db.org_by_id(s.org).unwrap().unwrap();
    s.secrets.set(&s.db, Some(s.org), ACCOUNT, SID).unwrap();
    s.secrets.set(&s.db, Some(s.org), NAME, "a-token-that-was-rotated-away").unwrap();

    // The stored token is the wrong one, so the mock does not know the header: 404.
    let source = sources::open_at(&s.db, &s.secrets, &org, Some(&server.uri())).unwrap();
    assert!(source.check().await.is_err());

    // The right one in the environment overrides it, and the stored identifier stays.
    std::env::set_var("TWILIO_AUTH_TOKEN", TOKEN);
    let source = sources::open_at(&s.db, &s.secrets, &org, Some(&server.uri())).unwrap();
    assert_eq!(source.check().await.unwrap(), Checked { assistants: 0 });
    assert_eq!(source.provider(), NAME);
}

struct Api {
    _dir: TempDir,
    base: String,
}

impl Api {
    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }
}

/// The engine's API over an empty database, with every source pointed at `provider`.
async fn api(provider: &MockServer) -> Api {
    let dir = TempDir::new().unwrap();
    let db = Db::open(dir.path().join("graphify.db")).unwrap();
    let secrets = Secrets::open(dir.path().join(".secret")).unwrap();
    let app = App::new(db, secrets, auth::Auth::new(None)).with_source_base(provider.uri());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router(app)).await.unwrap() });
    Api {
        _dir: dir,
        base: format!("http://{addr}"),
    }
}

async fn send(http: &reqwest::Client, verb: reqwest::Method, url: &str, body: Value) -> (u16, Value) {
    let res = http.request(verb, url).json(&body).send().await.unwrap();
    let status = res.status().as_u16();
    (status, res.json().await.unwrap_or(Value::Null))
}

/// From the Settings page's side: an org is made on the provider, each half is stored
/// under its own name, and the connection test says the pair works — with no part of
/// either half in any response on the way.
#[tokio::test]
async fn an_org_is_made_its_pair_is_stored_and_the_connection_is_tested_through_the_api() {
    let _guard = env_lock().await;
    let _env = CleanEnv::new();
    let provider = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/2010-04-01/Accounts/{SECRET_SID}/Calls.json")))
        .and(header("authorization", format!("Basic {}", basic(SECRET_SID, TOKEN)).as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture(EMPTY)))
        .mount(&provider)
        .await;
    let s = api(&provider).await;
    let http = reqwest::Client::new();
    let mut seen = String::new();

    let (status, listed) = send(&http, reqwest::Method::GET, &s.url("/api/sources"), json!(null)).await;
    assert_eq!(status, 200);
    let ours = listed.as_array().unwrap().iter().find(|k| k["provider"] == NAME).expect("listed");
    assert_eq!(ours["secrets"], json!([ACCOUNT, NAME]));
    assert_eq!(ours["catalog"], false);
    assert!(!ours["reports"].as_array().unwrap().contains(&json!("transcript")));

    let (status, org) =
        send(&http, reqwest::Method::POST, &s.url("/api/orgs"), json!({ "name": "carrier", "provider": NAME })).await;
    assert_eq!(status, 201, "{org}");
    assert_eq!(org["provider"], NAME);
    let id = org["id"].as_i64().unwrap();

    // Nothing stored: the test says which half is missing, and asks nobody.
    let (status, body) = send(&http, reqwest::Method::POST, &s.url(&format!("/api/orgs/{id}/test")), json!(null)).await;
    assert_eq!(status, 400);
    assert!(body["error"].as_str().unwrap().contains("no Twilio account SID"), "{body}");

    for (name, value) in [(ACCOUNT, SECRET_SID), (NAME, TOKEN)] {
        let (status, body) = send(
            &http,
            reqwest::Method::PUT,
            &s.url(&format!("/api/orgs/{id}/secrets/{name}")),
            json!({ "value": value }),
        )
        .await;
        assert_eq!(status, 200, "{body}");
        seen.push_str(&body.to_string());
    }
    // What comes back is a status: both names, both set, four characters of each.
    let (_, statuses) = send(&http, reqwest::Method::GET, &s.url(&format!("/api/orgs/{id}/secrets")), json!(null)).await;
    assert_eq!(statuses[0]["name"], ACCOUNT);
    assert_eq!(statuses[1]["name"], NAME);
    assert!(statuses[0]["set"] == true && statuses[1]["set"] == true, "{statuses}");
    seen.push_str(&statuses.to_string());

    // A key for another provider cannot be parked on this org.
    let (status, _) = send(
        &http,
        reqwest::Method::PUT,
        &s.url(&format!("/api/orgs/{id}/secrets/vapi")),
        json!({ "value": "k" }),
    )
    .await;
    assert_ne!(status, 200);

    let (status, body) = send(&http, reqwest::Method::POST, &s.url(&format!("/api/orgs/{id}/test")), json!(null)).await;
    assert_eq!((status, &body), (200, &json!({ "ok": true, "assistants": 0 })));
    seen.push_str(&body.to_string());

    // The store keeps a four-character tail for the page to show; no more of either half
    // than that is in anything that came back.
    no_part_of(SECRET_SID, 5, &seen);
    no_part_of(TOKEN, 5, &seen);
    assert_eq!(provider.received_requests().await.unwrap().len(), 1);
}

/// A pair the provider rejects is an answer the page can show, and the answer names
/// neither half — even when the provider's own body quotes them back.
#[tokio::test]
async fn a_rejected_pair_is_reported_through_the_api_without_either_half() {
    let _guard = env_lock().await;
    let _env = CleanEnv::new();
    let provider = MockServer::start().await;
    Mock::given(any())
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_string(format!("{SECRET_SID}:{TOKEN} is not a pair this service knows")),
        )
        .mount(&provider)
        .await;
    let s = api(&provider).await;
    let http = reqwest::Client::new();
    let (_, org) =
        send(&http, reqwest::Method::POST, &s.url("/api/orgs"), json!({ "name": "carrier", "provider": NAME })).await;
    let id = org["id"].as_i64().unwrap();
    for (name, value) in [(ACCOUNT, SECRET_SID), (NAME, TOKEN)] {
        send(&http, reqwest::Method::PUT, &s.url(&format!("/api/orgs/{id}/secrets/{name}")), json!({ "value": value }))
            .await;
    }

    let (status, body) = send(&http, reqwest::Method::POST, &s.url(&format!("/api/orgs/{id}/test")), json!(null)).await;

    assert_eq!(status, 200);
    assert_eq!(body, json!({ "ok": false, "error": "GET Calls returned 401 Unauthorized" }));

    // And an identifier that is not one is said so, without being repeated.
    send(&http, reqwest::Method::PUT, &s.url(&format!("/api/orgs/{id}/secrets/{ACCOUNT}")), json!({ "value": TOKEN }))
        .await;
    let (_, body) = send(&http, reqwest::Method::POST, &s.url(&format!("/api/orgs/{id}/test")), json!(null)).await;
    assert_eq!(body["ok"], false);
    assert!(body["error"].as_str().unwrap().contains("account SID is not one"), "{body}");
    no_part_of(TOKEN, 5, &body.to_string());
}

/// A stored call, as far as this file looks at one.
#[derive(Debug, PartialEq)]
struct Stored {
    id: String,
    duration_s: Option<f64>,
    cost: Option<f64>,
    cost_currency: Option<String>,
    ended_group: Option<String>,
    transcript: Option<String>,
}

/// A sync, as `graphify sync` runs one: the source opened from the store, `sync::run`
/// over it, and the calls in the database afterwards — then a second sync, which asks
/// only for what is newer than what it holds and stores nothing twice.
#[tokio::test]
async fn a_sync_stores_the_calls_and_the_next_one_asks_only_for_what_is_new() {
    let _guard = env_lock().await;
    let _env = CleanEnv::new();
    // Dated from the clock, so that retention — fourteen days — never reaches them; and
    // from one reading of it, so the day the second sync sends is the day expected.
    let now = Utc::now();
    let ago = |minutes: i64| (now - TimeDelta::minutes(minutes)).to_rfc2822();
    let call = |n: u32, minutes: i64, extra: Value| {
        let mut call = json!({ "sid": format!("CA{n:032}"), "date_created": ago(minutes), "status": "completed" });
        call.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        call
    };
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(LIST))
        .and(query_param("PageToken", "PACA2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "calls": [call(1, 180, json!({ "status": "no-answer", "direction": "outbound-api" }))],
            "next_page_uri": null,
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(LIST))
        .and(query_param_is_missing("PageToken"))
        .and(query_param_is_missing("StartTime>"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "calls": [
                call(3, 60, json!({ "duration": "61", "price": "-0.00850", "price_unit": "USD" })),
                call(2, 120, json!({ "duration": "30", "price": "-0.02000", "price_unit": "EUR" })),
            ],
            "next_page_uri": format!("{LIST}?PageSize=250&Page=1&PageToken=PACA2"),
        })))
        .mount(&server)
        .await;
    // The second sync sends a date filter; one new call has arrived since the first.
    Mock::given(method("GET"))
        .and(path(LIST))
        .and(query_param("PageSize", "1000"))
        .and(query_param("StartTime>", (now - TimeDelta::minutes(60)).format("%Y-%m-%d").to_string()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "calls": [
                call(4, 5, json!({ "duration": "12" })),
                call(3, 60, json!({ "duration": "61", "price": "-0.00850", "price_unit": "USD" })),
            ],
            "next_page_uri": null,
        })))
        .mount(&server)
        .await;

    let mut s = store();
    s.secrets.set(&s.db, Some(s.org), ACCOUNT, SID).unwrap();
    s.secrets.set(&s.db, Some(s.org), NAME, TOKEN).unwrap();
    let org = s.db.org_by_id(s.org).unwrap().unwrap();
    let source = sources::open_at(&s.db, &s.secrets, &org, Some(&server.uri())).unwrap();
    let opts = sync::Opts {
        org: "carrier".into(),
        last: 250,
        since: None,
    };

    let first = sync::run(&mut s.db, &opts, source.as_ref()).await.unwrap();
    assert_eq!((first.new, first.total, first.refused), (3, 3, 0));

    let second = sync::run(&mut s.db, &opts, source.as_ref()).await.unwrap();
    assert_eq!((second.new, second.total, second.refused), (1, 4, 0));

    // What is in the table is what the mapping made: a missing cost is NULL, an amount
    // has its unit, and nothing was written under a column this source does not declare.
    let rows: Vec<Stored> = s
        .db
        .conn()
        .prepare(
            "SELECT id, duration_s, cost, cost_currency, ended_group, transcript
             FROM calls WHERE org_id = ?1 ORDER BY created_at DESC",
        )
        .unwrap()
        .query_map([s.org], |r| {
            Ok(Stored {
                id: r.get(0)?,
                duration_s: r.get(1)?,
                cost: r.get(2)?,
                cost_currency: r.get(3)?,
                ended_group: r.get(4)?,
                transcript: r.get(5)?,
            })
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let row = |n: u32, duration_s: Option<f64>, cost: Option<(f64, &str)>, group: &str| Stored {
        id: format!("CA{n:032}"),
        duration_s,
        cost: cost.map(|(amount, _)| amount),
        cost_currency: cost.map(|(_, unit)| unit.to_string()),
        ended_group: Some(group.to_string()),
        transcript: None,
    };
    assert_eq!(
        rows,
        [
            row(4, Some(12.0), None, "unknown"),
            row(3, Some(61.0), Some((0.0085, "USD")), "unknown"),
            row(2, Some(30.0), Some((0.02, "EUR")), "unknown"),
            row(1, None, None, "customer"),
        ]
    );

    let sent = server.received_requests().await.unwrap();
    assert_eq!(sent.len(), 3);
    assert!(sent.iter().all(|r| r.method.as_str() == "GET" && r.url.path() == LIST));
}
