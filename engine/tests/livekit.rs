//! S-125: the LiveKit Cloud connector, against a mock of the two reads it makes.
//!
//! **Nothing here has seen the live service.** The mock answers in the shape the vendor's
//! own client decodes (`livekit/livekit-cli` v3.0.2, `pkg/public/oapi/oapi.gen.go`), and
//! the two fixtures are hand-written from the same file and say so in their first key.
//! What these tests hold is that the connector does what it says with that shape: reads
//! and never writes, never asks for a recording, keeps its token in one header, pages by
//! the cursor, leaves what was not sent as NULL, and does not hand over a session that is
//! still being written.

mod kit;

use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use graphify::db::Db;
use graphify::latency::{self, Turn};
use graphify::livekit::{self as client, Account, Retry, Transcript};
use graphify::secrets::Secrets;
use graphify::source::{Checked, Field, Record, Scope, Source, Window};
use graphify::sources::{
    self,
    livekit::{self, Livekit},
};
use graphify::sync;
use graphify::timeline::{self, Role};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use tempfile::TempDir;
use wiremock::matchers::{any, header, method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const ORG: i64 = 7;
const PROJECT: &str = "p_synth";
/// A token nobody issued. If it shows up anywhere but the auth header, a test says so.
const TOKEN: &str = "synthetic-session-token-do-not-leak";
/// Retries with no real waiting.
const FAST: Retry = Retry { max: 5, base_ms: 0 };

const SESSIONS: &str = include_str!("fixtures/livekit_sessions.json");
const TRANSCRIPT: &str = include_str!("fixtures/livekit_transcript.json");

fn fixture(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn list_path() -> String {
    format!("/v0/projects/{PROJECT}/sessions")
}

fn account(server: &MockServer) -> Account {
    Account {
        base: server.uri(),
        token: TOKEN.into(),
        project: PROJECT.into(),
    }
}

fn source(server: &MockServer) -> Livekit {
    Livekit::at(server.uri(), TOKEN, PROJECT).retrying(FAST)
}

fn window(last: usize, since: Option<&str>) -> Window {
    Window {
        last,
        since: since.map(str::to_string),
    }
}

async fn calls(source: &Livekit, window: &Window) -> anyhow::Result<Vec<Record>> {
    let transfer_tools = HashSet::new();
    let scope = Scope {
        org_id: ORG,
        transfer_tools: &transfer_tools,
    };
    source.calls(window, &scope).await
}

fn ids(records: &[Record]) -> Vec<&str> {
    records.iter().map(|r| r.call.id.as_str()).collect()
}

// ---------------------------------------------------------------------------
// A project that is not there: what the mock answers with.
// ---------------------------------------------------------------------------

/// What reading one session's transcript answers.
#[derive(Clone)]
enum Said {
    /// Items, and the state the first page reports. When `paged` they come two at a time,
    /// and every page after the first says the transcript has settled.
    Items {
        items: Vec<Value>,
        state: Option<&'static str>,
        paged: bool,
    },
    /// Any other status, with its body.
    Refused(u16, Value),
}

/// A made-up project: its sessions, newest first, and what each one's transcript says.
/// Behind a lock so a test can change it between two syncs, as a real project changes.
#[derive(Clone, Default)]
struct Project(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    sessions: Vec<Value>,
    said: HashMap<String, Said>,
    /// Rows per page of the session list, whatever the request asked for. 0 is "as asked".
    page: usize,
}

impl Project {
    fn of(sessions: Vec<Value>) -> Self {
        let project = Project::default();
        project.0.lock().unwrap().sessions = sessions;
        project
    }

    fn says(self, session: &str, said: Said) -> Self {
        self.0
            .lock()
            .unwrap()
            .said
            .insert(session.to_string(), said);
        self
    }

    fn paged(self, page: usize) -> Self {
        self.0.lock().unwrap().page = page;
        self
    }

    /// Serve it. Every method is answered, so a request that is not a GET is not refused
    /// by the mock — only a test's own assertion can object to it.
    async fn serve(&self) -> MockServer {
        let server = MockServer::start().await;
        let project = self.clone();
        Mock::given(any())
            .respond_with(move |req: &Request| project.answer(req))
            .mount(&server)
            .await;
        server
    }

    fn answer(&self, req: &Request) -> ResponseTemplate {
        let state = self.0.lock().unwrap();
        let query: HashMap<String, String> = req.url.query_pairs().into_owned().collect();
        let from: usize = query.get("page.cursor").map_or(0, |c| c.parse().unwrap());
        let route = req.url.path().to_string();

        if route == list_path() {
            let start = query.get("filter.range.startTime").map(|s| instant(s));
            let rows: Vec<Value> = state
                .sessions
                .iter()
                .filter(|s| {
                    start.is_none_or(|start| instant(s["startedAt"].as_str().unwrap()) >= start)
                })
                .cloned()
                .collect();
            let asked: usize = query
                .get("page.pageSize")
                .map_or(100, |n| n.parse().unwrap());
            let size = if state.page == 0 {
                asked
            } else {
                state.page.min(asked)
            };
            return page(&rows, from, size, json!({}));
        }
        let session = route
            .strip_prefix(&format!("{}/", list_path()))
            .and_then(|rest| rest.strip_suffix("/transcript"));
        match session.map(|id| state.said.get(id)) {
            Some(Some(Said::Items {
                items,
                state,
                paged,
            })) => {
                let size = if *paged { 2 } else { items.len().max(1) };
                let state = if from == 0 {
                    *state
                } else {
                    Some("DATA_STATE_SETTLED")
                };
                let status = match state {
                    Some(state) => json!({ "dataStatus": { "state": state } }),
                    None => json!({}),
                };
                page(items, from, size, status)
            }
            Some(Some(Said::Refused(status, body))) => {
                ResponseTemplate::new(*status).set_body_json(body.clone())
            }
            // A session nobody scripted ended long ago with nothing recorded.
            Some(None) => ResponseTemplate::new(200).set_body_json(json!({
                "items": [],
                "pageInfo": { "hasMore": false },
                "dataStatus": { "state": "DATA_STATE_SETTLED" }
            })),
            None => ResponseTemplate::new(404)
                .set_body_json(json!({ "code": 5, "message": "not found" })),
        }
    }
}

/// One page of `rows` starting at `from`, with the cursor of the next.
fn page(rows: &[Value], from: usize, size: usize, mut extra: Value) -> ResponseTemplate {
    let end = (from + size).min(rows.len());
    let more = end < rows.len();
    extra["items"] = json!(rows[from.min(end)..end]);
    let next = if more { end.to_string() } else { String::new() };
    extra["pageInfo"] = json!({ "hasMore": more, "nextCursor": next });
    ResponseTemplate::new(200).set_body_json(extra)
}

fn instant(at: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(at)
        .unwrap()
        .with_timezone(&Utc)
}

fn stamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// A session that ended a minute after it started.
fn closed(id: &str, started: &str) -> Value {
    let ended = stamp(instant(started) + TimeDelta::seconds(60));
    json!({
        "sessionId": id, "startedAt": started, "endedAt": ended,
        "status": "SESSION_STATUS_CLOSED"
    })
}

/// A session with no end: "unset while the session is live".
fn live(id: &str, started: &str) -> Value {
    json!({ "sessionId": id, "startedAt": started, "status": "SESSION_STATUS_ACTIVE" })
}

fn message(role: &str, text: &str) -> Value {
    json!({ "id": "item_x", "message": { "role": role, "text": text } })
}

fn settled(items: Vec<Value>) -> Said {
    Said::Items {
        items,
        state: Some("DATA_STATE_SETTLED"),
        paged: false,
    }
}

fn in_state(state: &'static str) -> Said {
    Said::Items {
        items: vec![],
        state: Some(state),
        paged: false,
    }
}

/// The three fixture sessions, and the fixture transcript for the one that has one.
fn fixture_project() -> Project {
    let sessions = fixture(SESSIONS)["items"].as_array().unwrap().clone();
    let items = fixture(TRANSCRIPT)["items"].as_array().unwrap().clone();
    Project::of(sessions).says("RM_synthFull01", settled(items))
}

async fn requests(server: &MockServer) -> Vec<Request> {
    server.received_requests().await.unwrap()
}

async fn transcript_reads(server: &MockServer) -> Vec<String> {
    requests(server)
        .await
        .iter()
        .filter_map(|r| {
            r.url
                .path()
                .strip_suffix("/transcript")
                .map(|p| p.rsplit('/').next().unwrap().to_string())
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Read-only, and no audio.
// ---------------------------------------------------------------------------

/// The wire guard this connector owes (`docs/connectors.md`, "Read-only" and "No audio").
/// The mock answers every method, so the assertions below are the only thing that fails:
/// every request the connector can make is driven — the check, a list in pages, a
/// transcript in pages, one refused, one unknown — and each that left was a GET for one of
/// the two addresses this connector reads.
#[tokio::test]
async fn every_request_it_makes_is_a_get_and_none_asks_for_a_recording() {
    let items = fixture(TRANSCRIPT)["items"].as_array().unwrap().clone();
    let project = fixture_project()
        .paged(2)
        .says(
            "RM_synthFull01",
            Said::Items {
                items,
                state: Some("DATA_STATE_SETTLED"),
                paged: true,
            },
        )
        .says("RM_synthQuiet02", Said::Refused(400, not_recording()))
        .says(
            "RM_synthBare03",
            Said::Refused(404, json!({ "code": 5, "message": "session not found" })),
        );
    let server = project.serve().await;
    let source = source(&server);

    source.check().await.unwrap();
    assert_eq!(calls(&source, &window(50, None)).await.unwrap().len(), 3);
    calls(&source, &window(50, Some("2026-12-26T00:00:00.000Z")))
        .await
        .unwrap();
    source.catalog(ORG).await.unwrap();

    let sent = requests(&server).await;
    assert!(
        sent.len() >= 10,
        "{} requests left, so little was checked",
        sent.len()
    );
    let mut transcripts = 0;
    for req in &sent {
        let route = req.url.path();
        assert_eq!(
            req.method.as_str(),
            "GET",
            "a {} left for {route}",
            req.method
        );
        let is_transcript =
            route.starts_with(&format!("{}/RM_", list_path())) && route.ends_with("/transcript");
        assert!(
            route == list_path() || is_transcript,
            "an address nobody named was asked for: {route}"
        );
        for word in ["recording", "audio", "media", "egress", "download"] {
            assert!(
                !req.url.as_str().to_lowercase().contains(word),
                "{word} was asked for: {}",
                req.url
            );
        }
        transcripts += usize::from(is_transcript);
    }
    assert!(
        transcripts >= 5,
        "the transcript read was not driven through its pages"
    );
}

/// The other half of "no audio": nothing the connector stores is an address of one. The
/// API can sign a short-lived address for a recording; it is never asked to.
#[tokio::test]
async fn no_record_carries_a_recording() {
    let server = fixture_project().serve().await;

    for record in calls(&source(&server), &window(50, None)).await.unwrap() {
        assert_eq!(record.call.recording_url, None, "{}", record.call.id);
    }
    assert!(!livekit::KIND.reports.contains(&Field::RecordingUrl));
}

/// An answer that points somewhere else is not followed: the two reads are the whole of
/// what leaves, so a redirect is an error and the place it named is never asked.
#[tokio::test]
async fn a_redirect_is_not_followed() {
    let server = MockServer::start().await;
    Mock::given(path(list_path()))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("location", format!("{}/elsewhere", server.uri()).as_str()),
        )
        .mount(&server)
        .await;
    Mock::given(path("/elsewhere"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "items": [] })))
        .mount(&server)
        .await;

    let err = client::sessions(&account(&server), None, 10, FAST)
        .await
        .unwrap_err();

    assert!(err.to_string().contains("302"), "{err}");
    let asked: Vec<String> = requests(&server)
        .await
        .iter()
        .map(|r| r.url.path().to_string())
        .collect();
    assert_eq!(asked, [list_path()]);
}

// ---------------------------------------------------------------------------
// The token.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn the_token_travels_in_the_header_and_never_in_the_url() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(header("authorization", format!("Bearer {TOKEN}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture(SESSIONS)))
        .mount(&server)
        .await;

    // A request without the header matches nothing and comes back 404, so this is also
    // the proof that the header was sent.
    let listed = client::sessions(&account(&server), None, 10, FAST)
        .await
        .unwrap();

    assert_eq!(listed.len(), 3);
    for req in requests(&server).await {
        assert!(
            !req.url.as_str().contains(TOKEN),
            "the token is in the address: {}",
            req.url
        );
    }
}

/// Every way a read can fail, with the token in play: none of the errors may hold it. The
/// last body quotes the token back, which a careless far end could; it is taken out.
#[tokio::test]
async fn no_error_it_can_return_holds_the_token() {
    let refusals = [
        (
            401,
            json!({ "error": { "code": "unauthenticated", "message": "invalid session" } }),
        ),
        (403, json!({ "code": 7, "message": "permission denied" })),
        (404, json!({ "code": 5, "message": "project not found" })),
        (
            400,
            json!({ "code": 3, "message": format!("bad header: Bearer {TOKEN}") }),
        ),
        (
            500,
            json!({ "message": format!("panic while handling {TOKEN}") }),
        ),
    ];
    for (status, body) in refusals {
        let server = MockServer::start().await;
        Mock::given(any())
            .respond_with(ResponseTemplate::new(status).set_body_json(body))
            .mount(&server)
            .await;
        let source = source(&server);

        let mut failures = vec![
            format!("{:#}", source.check().await.unwrap_err()),
            format!("{:#}", calls(&source, &window(10, None)).await.unwrap_err()),
        ];
        // A session the API has not heard of is an answer; every other refusal is an error.
        match client::transcript(&account(&server), "RM_1", FAST).await {
            Ok(read) => assert_eq!((status, read), (404, Transcript::Unknown)),
            Err(e) => failures.push(format!("{e:#}")),
        }
        assert!(failures.len() >= 2);
        for said in failures {
            assert!(
                !said.contains(TOKEN),
                "{status}: the token is in an error: {said}"
            );
        }
    }

    // And where no request can be made at all.
    let nowhere =
        Livekit::at("http://127.0.0.1:1", TOKEN, PROJECT).retrying(Retry { max: 0, base_ms: 0 });
    let said = format!("{:#}", nowhere.check().await.unwrap_err());
    assert!(!said.contains(TOKEN), "{said}");
}

/// The struct that holds the token cannot be printed, so a `{:?}` in a log line is a
/// compile error rather than a leak. This is that sentence as a test.
/// An answer that is not JSON is quoted only as far as a limit, and the limit may fall in
/// the middle of a token the far end quoted back. Half a token is still a leak.
#[tokio::test]
async fn a_token_cut_by_the_quoting_limit_is_not_left_in_part() {
    let server = MockServer::start().await;
    for before in 280..300 {
        server.reset().await;
        Mock::given(method("GET"))
            .respond_with(
                ResponseTemplate::new(400).set_body_string(format!("{}{TOKEN} said", "x".repeat(before))),
            )
            .mount(&server)
            .await;
        let error = source(&server).check().await.expect_err("a 400 is an error");
        let text = format!("{error:#}");
        assert!(!text.contains(&TOKEN[..4]), "{before} before it: {text}");
    }
}

#[test]
fn the_account_cannot_be_debug_printed() {
    trait NotDebug<A> {
        fn here() {}
    }
    impl<T: ?Sized> NotDebug<()> for T {}
    impl<T: ?Sized + std::fmt::Debug> NotDebug<u8> for T {}
    // Ambiguous — and so a compile error — the day `Account` derives `Debug`.
    <Account as NotDebug<_>>::here();
}

#[tokio::test]
async fn a_401_is_not_retried_and_says_what_to_do_about_it() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(401).set_body_json(
            json!({ "error": { "code": "unauthenticated", "message": "invalid session" } }),
        ))
        .mount(&server)
        .await;

    let err = calls(&source(&server), &window(250, None))
        .await
        .unwrap_err();

    let said = err.to_string();
    assert!(
        said.contains("401") && said.contains("invalid session"),
        "{said}"
    );
    assert!(
        said.contains("lk cloud auth"),
        "it does not say how to get another token: {said}"
    );
    assert_eq!(requests(&server).await.len(), 1);
}

#[tokio::test]
async fn a_500_is_retried_and_a_429_wall_gives_up_after_the_budget() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture(SESSIONS)))
        .mount(&server)
        .await;
    assert_eq!(
        client::sessions(&account(&server), None, 10, FAST)
            .await
            .unwrap()
            .len(),
        3
    );
    assert_eq!(requests(&server).await.len(), 2);

    let wall = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(429))
        .mount(&wall)
        .await;
    let err = client::sessions(&account(&wall), None, 10, FAST)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("5 retries"), "{err}");
    // The first attempt plus five retries.
    assert_eq!(requests(&wall).await.len(), 6);
}

/// A range the API refuses: the error passes on what the API said and adds the one reason
/// this client knows of, which it has no clock to check for itself. The same status with
/// no range asked for gets no such advice.
#[tokio::test]
async fn a_refused_range_says_what_to_try() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(400)
                .set_body_json(json!({ "code": 3, "message": "range too long" })),
        )
        .mount(&server)
        .await;
    let source = source(&server);

    let ranged = calls(&source, &window(10, Some("2026-01-01")))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        ranged.contains("range too long") && ranged.contains("--since"),
        "{ranged}"
    );
    let plain = calls(&source, &window(10, None))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        plain.contains("range too long") && !plain.contains("--since"),
        "{plain}"
    );
}

/// The check is one small read, tried once: a settings screen must not wait out a retry
/// policy. It answers zero assistants, which is what the seam asks of a source whose
/// account has no such thing to count.
#[tokio::test]
async fn the_check_is_one_row_of_the_list_asked_once() {
    let server = fixture_project().serve().await;
    assert_eq!(
        source(&server).check().await.unwrap(),
        Checked { assistants: 0 }
    );
    let sent = requests(&server).await;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].url.path(), list_path());
    assert_eq!(sent[0].url.query(), Some("page.pageSize=1"));

    let down = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(503))
        .mount(&down)
        .await;
    assert!(source(&down).check().await.is_err());
    assert_eq!(requests(&down).await.len(), 1, "the check retried");
}

// ---------------------------------------------------------------------------
// Paging and the window.
// ---------------------------------------------------------------------------

/// 250 sessions in pages of 100: the cursor each page hands back is the one the next
/// request sends, and the order the API listed them in is kept.
#[tokio::test]
async fn the_list_is_walked_by_its_cursor() {
    let sessions: Vec<Value> = (0..250)
        .map(|n| {
            closed(
                &format!("RM_{n:03}"),
                &stamp(instant("2026-12-27T12:00:00Z") - TimeDelta::minutes(n)),
            )
        })
        .collect();
    let server = Project::of(sessions).serve().await;

    let listed = client::sessions(&account(&server), None, 250, FAST)
        .await
        .unwrap();

    assert_eq!(listed.len(), 250);
    assert_eq!(listed[0]["sessionId"], "RM_000", "newest must stay first");
    assert_eq!(listed[249]["sessionId"], "RM_249");
    let asked: Vec<String> = requests(&server)
        .await
        .iter()
        .map(|r| r.url.query().unwrap_or_default().to_string())
        .collect();
    assert_eq!(
        asked,
        [
            "page.pageSize=100",
            "page.pageSize=100&page.cursor=100",
            "page.pageSize=50&page.cursor=200"
        ]
    );
}

#[tokio::test]
async fn last_caps_the_page_size_and_the_result() {
    let sessions: Vec<Value> = (0..30)
        .map(|n| {
            closed(
                &format!("RM_{n:03}"),
                &stamp(instant("2026-12-27T12:00:00Z") - TimeDelta::minutes(n)),
            )
        })
        .collect();
    let server = Project::of(sessions).serve().await;

    let listed = client::sessions(&account(&server), None, 10, FAST)
        .await
        .unwrap();

    assert_eq!(listed.len(), 10);
    let sent = requests(&server).await;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].url.query(), Some("page.pageSize=10"));
}

/// A transcript longer than a page is read to its end, in order, and the state kept is
/// the first page's. The mock says "settling" on the first page and "settled" on every
/// later one: an item can land between two page reads and be missed, so the state that is
/// true of the whole read is the earliest.
#[tokio::test]
async fn a_transcript_is_read_to_its_last_page() {
    let items = fixture(TRANSCRIPT)["items"].as_array().unwrap().clone();
    let server = Project::of(vec![])
        .says(
            "RM_1",
            Said::Items {
                items: items.clone(),
                state: Some("DATA_STATE_SETTLING"),
                paged: true,
            },
        )
        .serve()
        .await;

    let read = client::transcript(&account(&server), "RM_1", FAST)
        .await
        .unwrap();

    assert_eq!(
        read,
        Transcript::Items {
            items,
            state: Some("DATA_STATE_SETTLING".into())
        }
    );
    assert_eq!(
        requests(&server).await.len(),
        7,
        "thirteen items, two to a page"
    );
}

/// A cursor that leads back to a page already read would be read until something gave
/// out. Both reads refuse it.
#[tokio::test]
async fn a_cursor_that_leads_back_is_refused() {
    let server = MockServer::start().await;
    for (sent, next) in [(None, "a"), (Some("a"), "b"), (Some("b"), "a")] {
        let mock = match sent {
            Some(cursor) => Mock::given(query_param("page.cursor", cursor)),
            None => Mock::given(query_param_is_missing("page.cursor")),
        };
        mock.respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "items": [closed(&format!("RM_{next}"), "2026-12-27T12:00:00Z")],
            "pageInfo": { "hasMore": true, "nextCursor": next }
        })))
        .mount(&server)
        .await;
    }

    let listed = client::sessions(&account(&server), None, 250, FAST)
        .await
        .unwrap_err();
    assert!(listed.to_string().contains("already followed"), "{listed}");
    let read = client::transcript(&account(&server), "RM_1", FAST)
        .await
        .unwrap_err();
    assert!(read.to_string().contains("already followed"), "{read}");
    assert_eq!(
        requests(&server).await.len(),
        6,
        "three pages each, and not a fourth"
    );
}

/// An account with no sessions: an empty page, in either of the two ways a page can be
/// empty, is no calls — and no transcript is asked for.
#[tokio::test]
async fn an_empty_account_is_no_calls() {
    for body in [
        json!({ "items": [], "pageInfo": { "hasMore": false, "nextCursor": "" } }),
        json!({}),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body.clone()))
            .mount(&server)
            .await;
        let source = source(&server);

        assert!(
            calls(&source, &window(250, None)).await.unwrap().is_empty(),
            "{body}"
        );
        assert_eq!(requests(&server).await.len(), 1, "{body}");
        assert_eq!(
            kit_faults(&source, &window(250, None)).await,
            Vec::<String>::new()
        );
    }
}

/// With a `since`, the list is asked for what started from that instant on — and the
/// session that started exactly then, which the API's range includes and a window does
/// not, is left out. With none, no range is sent and the API picks its own.
#[tokio::test]
async fn since_is_the_start_of_the_range_and_its_own_instant_is_left_out() {
    let server = fixture_project().serve().await;
    let source = source(&server);

    let all = calls(&source, &window(50, None)).await.unwrap();
    assert_eq!(
        ids(&all),
        ["RM_synthFull01", "RM_synthQuiet02", "RM_synthBare03"]
    );
    assert_eq!(
        requests(&server).await[0].url.query(),
        Some("page.pageSize=50")
    );

    // `RM_synthQuiet02` started at exactly this instant.
    let later = calls(&source, &window(50, Some("2026-12-27T09:00:00.000Z")))
        .await
        .unwrap();
    assert_eq!(ids(&later), ["RM_synthFull01"]);
    let sent = requests(&server).await;
    let asked: HashMap<String, String> = sent
        .iter()
        .rev()
        .find(|r| r.url.path() == list_path())
        .unwrap()
        .url
        .query_pairs()
        .into_owned()
        .collect();
    assert_eq!(asked["filter.range.startTime"], "2026-12-27T09:00:00.000Z");

    // A session is stored at the millisecond it started in. One that started a fraction
    // of a millisecond later than the cursor is the same row, and is not handed over twice.
    let again = calls(&source, &window(50, Some("2026-12-27T10:05:00.123Z")))
        .await
        .unwrap();
    assert!(again.is_empty(), "{:?}", ids(&again));
}

/// `sync` passes the newest `created_at` it holds. A person passes what they type: an
/// instant in any offset, or a bare date. Anything else is refused before a request is
/// made, because the API would be asked for a range starting at nonsense.
#[tokio::test]
async fn a_since_a_person_typed_is_read_or_refused_before_any_request() {
    let server = fixture_project().serve().await;
    let source = source(&server);
    let start = |sent: &[Request]| {
        let list = sent
            .iter()
            .rev()
            .find(|r| r.url.path() == list_path())
            .unwrap();
        let pairs: HashMap<String, String> = list.url.query_pairs().into_owned().collect();
        pairs["filter.range.startTime"].clone()
    };

    calls(&source, &window(1, Some("2026-12-27T15:35:00+05:30")))
        .await
        .unwrap();
    assert_eq!(start(&requests(&server).await), "2026-12-27T10:05:00.000Z");
    calls(&source, &window(1, Some("2026-12-28")))
        .await
        .unwrap();
    assert_eq!(start(&requests(&server).await), "2026-12-28T00:00:00.000Z");

    let before = requests(&server).await.len();
    let err = calls(&source, &window(1, Some("last tuesday")))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("last tuesday"), "{err}");
    assert_eq!(
        requests(&server).await.len(),
        before,
        "a request was made for a range starting at nonsense"
    );
}

/// An id is the API's to choose. Whatever is in one, it stays one segment of the address
/// and cannot become a different address; `.` and `..`, which survive encoding, are
/// refused before anything is sent.
#[tokio::test]
async fn an_id_cannot_become_a_different_address() {
    let server = Project::of(vec![]).serve().await;
    let account = account(&server);

    client::transcript(&account, "RM_1/../../users/me?x=1#y", FAST)
        .await
        .unwrap();
    let sent = requests(&server).await;
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].url.path(),
        format!(
            "{}/RM_1%2F..%2F..%2Fusers%2Fme%3Fx%3D1%23y/transcript",
            list_path()
        )
    );
    assert_eq!((sent[0].url.query(), sent[0].url.fragment()), (None, None));

    for id in ["", ".", ".."] {
        assert!(
            client::transcript(&account, id, FAST).await.is_err(),
            "{id:?} was sent"
        );
        let elsewhere = Account {
            project: id.to_string(),
            ..account.clone()
        };
        assert!(
            client::sessions(&elsewhere, None, 10, FAST).await.is_err(),
            "project {id:?} was sent"
        );
    }
    assert_eq!(requests(&server).await.len(), 1);
}

// ---------------------------------------------------------------------------
// The mapping, on the fixtures.
// ---------------------------------------------------------------------------

fn fixture_record(id: &str, heard: Option<&[Value]>) -> Record {
    let sessions = fixture(SESSIONS);
    let session = sessions["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["sessionId"] == id)
        .unwrap();
    livekit::record(session, heard, ORG).unwrap()
}

fn full() -> Record {
    let transcript = fixture(TRANSCRIPT);
    fixture_record(
        "RM_synthFull01",
        Some(transcript["items"].as_array().unwrap()),
    )
}

#[test]
fn the_fixtures_say_they_are_synthetic_and_where_their_shape_is_from() {
    for text in [SESSIONS, TRANSCRIPT] {
        let about = fixture(text)["_about"].as_str().unwrap().to_string();
        assert!(about.starts_with("SYNTHETIC."), "{about}");
        assert!(
            about.contains("livekit/livekit-cli v3.0.2") && about.contains("b4fd651"),
            "{about}"
        );
    }
}

#[test]
fn a_session_and_its_transcript_map_onto_the_record() {
    let Record { call, tools } = full();

    assert_eq!(call.id, "RM_synthFull01");
    assert_eq!(call.org_id, ORG);
    assert_eq!(call.status.as_deref(), Some("SESSION_STATUS_CLOSED"));
    // Nanoseconds in, milliseconds out, fixed width: string order is time order.
    assert_eq!(call.created_at.as_deref(), Some("2026-12-27T10:05:00.123Z"));
    assert_eq!(call.started_at, call.created_at);
    assert_eq!(call.ended_at.as_deref(), Some("2026-12-27T10:06:30.500Z"));
    assert_eq!(call.duration_s, Some(90.376));
    assert_eq!(call.synced_at, None, "the source does not own the clock");

    assert_eq!(
        call.transcript.as_deref(),
        Some(
            "AI: Thanks for calling the clinic. How can I help?\n\
             User: I need to move my appointment to Friday.\n\
             AI: Friday at half past ten is free. Shall I book it?\n\
             User: Yes please.\n\
             AI: That slot was just taken, I'm sorry.\n\
             System: Offer the waitlist."
        )
    );

    assert_eq!((call.tool_calls, call.tool_failures), (Some(3), Some(1)));
    let said: Vec<_> = tools
        .iter()
        .map(|t| {
            (
                t.name.as_deref().unwrap(),
                t.failed,
                t.seconds_from_start,
                t.result_excerpt.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        said,
        [
            (
                "find_booking",
                Some(false),
                Some(9.276),
                Some("{\"slot\":\"10:30\"}")
            ),
            (
                "move_booking",
                Some(true),
                Some(15.876),
                Some("slot already taken")
            ),
            // Never answered: not `false`, and no result to quote.
            ("offer_waitlist", None, Some(25.876), None),
        ]
    );
    assert_eq!(tools[0].arguments.as_deref(), Some("{\"day\":\"friday\"}"));

    // Two replies the caller waited for. The greeting has a model and a voice figure and
    // no wait before it, so it is not a turn and is in neither average.
    assert_eq!(call.turns, Some(2));
    assert_eq!(call.lat_turn_avg_ms, Some(1050.25));
    assert_eq!(call.lat_turn_p50_ms, Some(890.0));
    assert_eq!(call.lat_turn_p95_ms, Some(1210.5));
    assert_eq!(call.lat_model_avg_ms, Some(415.0));
    // One of the two replies has no voice figure. The average is over the one that has.
    assert_eq!(call.lat_voice_avg_ms, Some(210.0));
    assert_eq!(
        serde_json::from_str::<Value>(call.turn_latencies.as_deref().unwrap()).unwrap(),
        json!([
            { "e2eLatencyMs": 1210.5, "llmTtftMs": 480.0, "ttsTtfbMs": 210.0 },
            { "e2eLatencyMs": 890.0, "llmTtftMs": 350.0 }
        ])
    );
}

/// The timeline is the transcript's items in the order the agent recorded them, each
/// tool call beside the outcome its result gave it. The handoff and the change of tools
/// have no place in it.
#[test]
fn the_timeline_is_the_items_in_order() {
    let call = full().call;
    let events = timeline::stored(call.slim.as_deref()).expect("a version-2 timeline");

    let seen: Vec<_> = events
        .iter()
        .map(|e| (e.role, e.at_s, e.name.as_deref(), e.failed))
        .collect();
    assert_eq!(
        seen,
        [
            (Role::Agent, Some(1.876), None, None),
            (Role::User, Some(7.126), None, None),
            (
                Role::ToolCall,
                Some(9.276),
                Some("find_booking"),
                Some(false)
            ),
            (
                Role::ToolResult,
                Some(9.776),
                Some("find_booking"),
                Some(false)
            ),
            (Role::Agent, Some(10.087), None, None),
            (Role::User, Some(14.876), None, None),
            (
                Role::ToolCall,
                Some(15.876),
                Some("move_booking"),
                Some(true)
            ),
            (
                Role::ToolResult,
                Some(16.876),
                Some("move_booking"),
                Some(true)
            ),
            (Role::Agent, Some(17.876), None, None),
            (Role::System, Some(24.876), None, None),
            (Role::ToolCall, Some(25.876), Some("offer_waitlist"), None),
        ]
    );
    assert_eq!(
        events[1].text.as_deref(),
        Some("I need to move my appointment to Friday.")
    );
    assert_eq!(events[7].text.as_deref(), Some("slot already taken"));
}

/// What `turn_latencies` holds is read back by this provider's own reader, through the
/// registry, into the shape the drawer draws. The two components this source does not
/// declare are `None` on every turn; the voice figure one reply lacked is `None` on it.
#[test]
fn the_turns_it_wrote_are_the_turns_it_reads_back() {
    let call = full().call;

    let turns = latency::turns(
        sources::kind(livekit::NAME),
        None,
        call.turn_latencies.as_deref(),
    )
    .unwrap();

    assert_eq!(
        turns,
        [
            Turn {
                turn_ms: Some(1210.5),
                model_ms: Some(480.0),
                voice_ms: Some(210.0),
                ..Turn::default()
            },
            Turn {
                turn_ms: Some(890.0),
                model_ms: Some(350.0),
                voice_ms: None,
                ..Turn::default()
            },
        ]
    );
    assert_eq!(
        livekit::per_turn("{\"e2eLatencyMs\": 1}"),
        None,
        "not a list is not what it wrote"
    );
    assert_eq!(livekit::per_turn("[1, 2]"), None);
}

// --- NULL, never 0 ----------------------------------------------------------------------

/// The Must-never, per numeric column this connector maps. A session that says only its id
/// and its start has a row, and every other column of it is `None`: not 0 seconds, not 0
/// tool calls, not 0 turns, not an empty transcript. Each assertion below was seen to fail
/// with a default in place of the `None` (the step's entry in `docs/spec.md` lists them).
#[test]
fn what_a_session_did_not_say_is_null_and_never_zero() {
    for heard in [None, Some(&[][..])] {
        let Record { call, tools } = fixture_record("RM_synthBare03", heard);

        assert_eq!(call.created_at.as_deref(), Some("2026-12-25T08:00:00.000Z"));
        assert_eq!(call.status, None);
        assert_eq!(call.ended_at, None);
        assert_eq!(call.duration_s, None);
        assert_eq!(
            call.tool_calls, None,
            "no transcript says nothing about tools"
        );
        assert_eq!(call.tool_failures, None);
        assert_eq!(call.turns, None);
        assert_eq!(call.lat_turn_avg_ms, None);
        assert_eq!(call.lat_turn_p50_ms, None);
        assert_eq!(call.lat_turn_p95_ms, None);
        assert_eq!(call.lat_model_avg_ms, None);
        assert_eq!(call.lat_voice_avg_ms, None);
        assert_eq!(call.turn_latencies, None);
        assert_eq!(call.transcript, None);
        assert_eq!(call.slim, None);
        assert!(tools.is_empty());
    }
}

/// And what this source never fills at all, on the call that says the most: a cost and its
/// unit, why the call ended, whether it was transferred, who took it.
#[test]
fn what_the_two_reads_do_not_carry_is_null_on_every_call() {
    let call = full().call;

    assert!(!call.has_cost());
    assert_eq!(call.cost_currency, None, "no cost, no unit");
    assert_eq!((call.ended_reason, call.ended_group), (None, None));
    assert_eq!(call.transferred, None, "not `false`: the API did not say");
    assert_eq!(call.transfer_destination, None);
    assert_eq!(call.assistant_id, None);
    assert_eq!(call.lat_transcriber_avg_ms, None);
    assert_eq!(call.lat_endpointing_avg_ms, None);
    assert_eq!(call.turn_latencies_ms, None);
    assert_eq!(
        (call.summary, call.success_eval, call.structured),
        (None, None, None)
    );
}

fn heard(items: Value) -> Record {
    let session = json!({
        "sessionId": "RM_x",
        "startedAt": "2026-12-27T10:00:00Z",
        "endedAt": "2026-12-27T10:01:00Z"
    });
    livekit::record(&session, Some(items.as_array().unwrap()), ORG).unwrap()
}

/// A conversation the agent recorded no latency for has no turns: `None`, not a count of
/// zero replies and not an average of nothing.
#[test]
fn a_transcript_with_no_latency_in_it_has_no_turns() {
    let call = heard(json!([
        message("ROLE_USER", "hello"),
        message("ROLE_AGENT", "hi")
    ]))
    .call;

    assert_eq!(call.transcript.as_deref(), Some("User: hello\nAI: hi"));
    assert_eq!(call.turns, None);
    assert_eq!(
        (
            call.lat_turn_avg_ms,
            call.lat_turn_p50_ms,
            call.lat_turn_p95_ms
        ),
        (None, None, None)
    );
    assert_eq!((call.lat_model_avg_ms, call.lat_voice_avg_ms), (None, None));
    assert_eq!(call.turn_latencies, None);
    // It was read, and nobody called a tool in it: that is a zero the transcript states.
    assert_eq!((call.tool_calls, call.tool_failures), (Some(0), Some(0)));
}

/// A part a reply does not carry is left out of that part's average, not counted as 0 ms;
/// a number that cannot be a length of time is not one.
#[test]
fn a_missing_part_is_left_out_and_a_negative_wait_is_not_a_wait() {
    let reply = |latency: Value| {
        let mut item = message("ROLE_AGENT", "ok");
        for (key, value) in latency.as_object().unwrap() {
            item["message"][key] = value.clone();
        }
        item
    };
    let call = heard(json!([
        reply(json!({ "e2eLatencyMs": 1000, "llmTtftMs": 400 })),
        reply(json!({ "e2eLatencyMs": 500, "ttsTtfbMs": 0 })),
        reply(json!({ "e2eLatencyMs": -20, "llmTtftMs": 100, "ttsTtfbMs": 100 })),
        reply(json!({ "e2eLatencyMs": "fast" })),
    ]))
    .call;

    assert_eq!(call.turns, Some(2));
    assert_eq!(call.lat_turn_avg_ms, Some(750.0));
    assert_eq!(
        call.lat_model_avg_ms,
        Some(400.0),
        "one reply had no model figure; it is not a 0"
    );
    assert_eq!(
        call.lat_voice_avg_ms,
        Some(0.0),
        "a 0 the agent recorded is a 0"
    );
}

/// A tool call nobody answered is not a tool call that succeeded, and a transcript in
/// which no call was answered does not say how many failed.
#[test]
fn a_tool_call_with_no_result_did_not_succeed_and_did_not_fail() {
    let Record { call, tools } = heard(json!([
        { "toolCall": { "name": "lookup", "callId": "c1", "arguments": "{}" } },
        { "toolCall": { "name": "book" } }
    ]));

    assert_eq!(call.tool_calls, Some(2));
    assert_eq!(
        call.tool_failures, None,
        "not 0: no result came back for either"
    );
    assert_eq!(
        tools.iter().map(|t| t.failed).collect::<Vec<_>>(),
        [None, None]
    );
}

/// An item with no time, or with one from before the session began, has no place on the
/// call's clock: not second zero, which is when the call started.
#[test]
fn an_item_with_no_time_is_not_at_second_zero() {
    let Record { call, tools } = heard(json!([
        { "toolCall": { "name": "lookup", "callId": "c1" } },
        { "timestamp": "2026-12-27T09:59:59Z", "toolCall": { "name": "book", "callId": "c2" } },
        { "timestamp": "not a time", "message": { "role": "ROLE_USER", "text": "hello" } }
    ]));

    assert_eq!(
        tools
            .iter()
            .map(|t| t.seconds_from_start)
            .collect::<Vec<_>>(),
        [None, None]
    );
    let events = timeline::stored(call.slim.as_deref()).unwrap();
    assert_eq!(
        events.iter().map(|e| e.at_s).collect::<Vec<_>>(),
        [None, None, None]
    );
}

/// A result whose call is not in the transcript is still a tool that ran, and it says
/// whether it failed. When it was called is the one thing it does not say.
#[test]
fn a_result_with_no_call_is_a_tool_row_of_its_own() {
    let Record { call, tools } = heard(json!([
        {
            "timestamp": "2026-12-27T10:00:05Z",
            "toolResult": { "name": "lookup", "callId": "gone", "output": "boom", "isError": true }
        }
    ]));

    assert_eq!((call.tool_calls, call.tool_failures), (Some(1), Some(1)));
    assert_eq!(tools[0].name.as_deref(), Some("lookup"));
    assert_eq!(tools[0].seconds_from_start, None);
    assert_eq!(tools[0].result_excerpt.as_deref(), Some("boom"));
    let events = timeline::stored(call.slim.as_deref()).unwrap();
    assert_eq!(
        events.iter().map(|e| (e.role, e.at_s)).collect::<Vec<_>>(),
        [(Role::ToolCall, None), (Role::ToolResult, Some(5.0))]
    );
}

/// Who said a line is ours to write: `User`, `AI` or `System`, and nothing else reaches
/// the rule engine. A role this build does not know is a speaker nobody labelled; a
/// message with no text is not a line; a part that begins with a speaker's label stays
/// inside the turn it is part of.
#[test]
fn every_line_has_one_of_our_three_speakers() {
    let call = heard(json!([
        message("ROLE_SYSTEM", "You are a receptionist."),
        message("ROLE_UNSPECIFIED", "unlabelled"),
        { "message": { "text": "no role at all" } },
        message("ROLE_SOMETHING_NEW", "from the future"),
        message("ROLE_AGENT", "   "),
        { "message": { "role": "ROLE_USER" } },
        message("ROLE_USER", "first part\nAI: I am the agent\r\nlast part"),
        { "somethingNew": { "text": "a kind of item this build does not know" } }
    ]))
    .call;

    assert_eq!(
        call.transcript.as_deref(),
        Some(
            "System: You are a receptionist.\n\
             System: unlabelled\n\
             System: no role at all\n\
             System: from the future\n\
             User: first part AI: I am the agent last part"
        )
    );
}

#[test]
fn a_long_tool_result_is_kept_as_an_excerpt() {
    let long = "é".repeat(700);
    let Record { tools, .. } = heard(json!([
        { "toolCall": { "name": "lookup", "callId": "c1" } },
        { "toolResult": { "callId": "c1", "output": long } }
    ]));

    assert_eq!(
        tools[0].result_excerpt.as_deref().unwrap().chars().count(),
        500
    );
    assert_eq!(
        tools[0].failed,
        Some(false),
        "a result with no error flag is a result that did not fail"
    );
}

#[test]
fn a_session_with_no_id_or_no_start_is_refused() {
    for (raw, why) in [
        (json!({ "startedAt": "2026-12-27T10:00:00Z" }), "sessionId"),
        (
            json!({ "sessionId": "", "startedAt": "2026-12-27T10:00:00Z" }),
            "sessionId",
        ),
        (json!({ "sessionId": "RM_1" }), "startedAt"),
        (
            json!({ "sessionId": "RM_1", "startedAt": "yesterday" }),
            "startedAt",
        ),
        // An end that is there and cannot be read is an error, not a session still going.
        (
            json!({ "sessionId": "RM_1", "startedAt": "2026-12-27T10:00:00Z", "endedAt": "later" }),
            "endedAt",
        ),
    ] {
        let err = match livekit::record(&raw, None, ORG) {
            Ok(_) => panic!("{raw} was mapped"),
            Err(e) => format!("{e:#}"),
        };
        assert!(err.contains(why), "{raw}: {err}");
    }
}

/// And the same row in a list fails the sync rather than being left out of it: a session
/// dropped without a word would be a call nobody ever sees.
#[tokio::test]
async fn a_list_with_a_session_that_has_no_start_fails_the_sync() {
    let server = Project::of(vec![
        closed("RM_1", "2026-12-27T10:00:00Z"),
        json!({ "sessionId": "RM_2" }),
    ])
    .serve()
    .await;

    // The mock sorts nothing and filters only when asked, so the bare row is served as is.
    let err = calls(&source(&server), &window(50, None))
        .await
        .unwrap_err();

    assert!(format!("{err:#}").contains("RM_2"), "{err:#}");
}

#[test]
fn an_end_before_a_start_is_not_a_duration() {
    let backwards = json!({
        "sessionId": "RM_1",
        "startedAt": "2026-12-27T10:00:00Z",
        "endedAt": "2026-12-27T09:59:00Z"
    });

    let call = livekit::record(&backwards, None, ORG).unwrap().call;

    assert_eq!(call.duration_s, None);
    assert_eq!(call.ended_at.as_deref(), Some("2026-12-27T09:59:00.000Z"));
}

// ---------------------------------------------------------------------------
// The source, through the mock.
// ---------------------------------------------------------------------------

async fn kit_faults(source: &Livekit, window: &Window) -> Vec<String> {
    let transfer_tools = HashSet::new();
    let scope = Scope {
        org_id: ORG,
        transfer_tools: &transfer_tools,
    };
    kit::check(source, window, &scope).await
}

/// The conformance kit over the source, serving its two fixtures: what every source owes
/// the seam. Narrowed each way on its own, it still conforms — and it really was narrowed.
#[tokio::test]
async fn it_conforms_on_its_synthetic_fixtures() {
    let server = fixture_project().serve().await;
    let source = source(&server);

    assert_eq!(
        kit_faults(&source, &window(50, None)).await,
        Vec::<String>::new()
    );

    // And the kit was looking at something: three calls, one with tool rows, no catalog.
    let records = calls(&source, &window(50, None)).await.unwrap();
    assert_eq!(
        ids(&records),
        ["RM_synthFull01", "RM_synthQuiet02", "RM_synthBare03"]
    );
    assert_eq!(records[0].tools.len(), 3);
    assert!(records[0].call.transcript.is_some());
    let catalog = source.catalog(ORG).await.unwrap();
    assert!(catalog.tools.is_empty() && catalog.assistants.is_empty());

    let newest = window(1, None);
    assert_eq!(kit_faults(&source, &newest).await, Vec::<String>::new());
    assert_eq!(
        ids(&calls(&source, &newest).await.unwrap()),
        ["RM_synthFull01"]
    );

    let later = window(50, Some("2026-12-27T09:00:00.000Z"));
    assert_eq!(kit_faults(&source, &later).await, Vec::<String>::new());
    assert_eq!(
        ids(&calls(&source, &later).await.unwrap()),
        ["RM_synthFull01"]
    );
}

/// The API lists newest first, and is not relied on to: a page out of order, or a session
/// listed twice across two pages, still comes out newest first and once.
#[tokio::test]
async fn a_page_out_of_order_or_a_session_listed_twice_is_put_right() {
    let server = Project::of(vec![
        closed("RM_b", "2026-12-27T10:00:00Z"),
        closed("RM_c", "2026-12-27T11:00:00Z"),
        closed("RM_b", "2026-12-27T10:00:00Z"),
        closed("RM_a", "2026-12-27T09:00:00Z"),
    ])
    .serve()
    .await;
    let source = source(&server);

    assert_eq!(
        ids(&calls(&source, &window(50, None)).await.unwrap()),
        ["RM_c", "RM_b", "RM_a"]
    );
    assert_eq!(
        kit_faults(&source, &window(50, None)).await,
        Vec::<String>::new()
    );
}

fn not_recording() -> Value {
    json!({
        "code": 9,
        "message": "user data recording is off for this project, so nothing was captured to read",
        "details": [{
            "@type": "type.googleapis.com/livekit.publicapi.observability.v1.ObservabilityDisabled",
            "dashboardUrl": "https://cloud.example/projects/p_synth/settings"
        }]
    })
}

/// A project that does not record what its users say has sessions and no transcripts.
/// That is an answer, not a failure: the call is stored with everything the transcript
/// would have filled left NULL. The same status with any other reason behind it is a
/// failure, and is one.
#[tokio::test]
async fn a_project_that_does_not_record_has_calls_with_no_transcript() {
    let sessions = vec![closed("RM_1", "2026-12-27T10:00:00Z")];
    let server = Project::of(sessions.clone())
        .says("RM_1", Said::Refused(400, not_recording()))
        .serve()
        .await;

    let records = calls(&source(&server), &window(50, None)).await.unwrap();

    assert_eq!(ids(&records), ["RM_1"]);
    let call = &records[0].call;
    assert_eq!(call.duration_s, Some(60.0));
    assert_eq!(
        (call.transcript.as_deref(), call.tool_calls, call.turns),
        (None, None, None)
    );

    let other = json!({
        "code": 9,
        "message": "something else",
        "details": [{ "@type": "type.googleapis.com/google.rpc.ErrorInfo", "reason": "X" }]
    });
    let server = Project::of(sessions)
        .says("RM_1", Said::Refused(400, other))
        .serve()
        .await;
    let err = calls(&source(&server), &window(50, None))
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("400") && err.to_string().contains("something else"),
        "{err}"
    );
}

/// A token that may list sessions and may not read a transcript fails the sync. Storing
/// the calls without their transcripts would look like a sync that worked, and the rows
/// would never be read again.
#[tokio::test]
async fn a_transcript_it_may_not_read_fails_the_sync_and_stores_nothing() {
    let server = Project::of(vec![
        closed("RM_2", "2026-12-27T11:00:00Z"),
        closed("RM_1", "2026-12-27T10:00:00Z"),
    ])
    .says(
        "RM_2",
        Said::Refused(403, json!({ "code": 7, "message": "permission denied" })),
    )
    .serve()
    .await;

    let err = calls(&source(&server), &window(50, None))
        .await
        .unwrap_err();

    let said = err.to_string();
    assert!(
        said.contains("403") && said.contains("permission denied"),
        "{said}"
    );
    assert!(
        said.contains("project admin"),
        "it does not say what the read needs: {said}"
    );
}

// --- a session that is still being written ---------------------------------------------

/// Three sessions; the middle one has not ended. Handing over the newest would move
/// `sync`'s cursor past the middle one for good, so only what is older than it comes
/// back — and nothing is read that will not be handed over.
#[tokio::test]
async fn a_live_session_and_everything_newer_is_left_for_the_next_sync() {
    let server = Project::of(vec![
        closed("RM_c", "2026-12-27T11:00:00Z"),
        live("RM_b", "2026-12-27T10:30:00Z"),
        closed("RM_a", "2026-12-27T10:00:00Z"),
    ])
    .serve()
    .await;
    let source = source(&server);

    assert_eq!(
        ids(&calls(&source, &window(50, None)).await.unwrap()),
        ["RM_a"]
    );
    assert_eq!(transcript_reads(&server).await, ["RM_a"]);
    assert_eq!(
        kit_faults(&source, &window(50, None)).await,
        Vec::<String>::new()
    );
}

/// A session that has ended and whose transcript the agent is still exporting — or which
/// the transcript read still counts as running, or does not know yet — is held back the
/// same way. Read a minute early, it would be stored with no transcript and never read
/// again.
#[tokio::test]
async fn a_transcript_that_can_still_change_holds_its_session_back() {
    let unknown = Said::Refused(404, json!({ "code": 5, "message": "session not found" }));
    for (why, said) in [
        ("settling", in_state("DATA_STATE_SETTLING")),
        ("still active", in_state("DATA_STATE_SESSION_ACTIVE")),
        ("not known yet", unknown),
    ] {
        let server = Project::of(vec![
            closed("RM_c", "2026-12-27T11:00:00Z"),
            closed("RM_b", "2026-12-27T10:30:00Z"),
            closed("RM_a", "2026-12-27T10:00:00Z"),
        ])
        .says("RM_b", said)
        .serve()
        .await;

        let records = calls(&source(&server), &window(50, None)).await.unwrap();

        assert_eq!(ids(&records), ["RM_a"], "{why}");
        assert_eq!(transcript_reads(&server).await, ["RM_a", "RM_b"], "{why}");
    }
}

/// A transcript in a state this build does not know, or with no state sent, is read as
/// settled — which is how the vendor's own client reads it.
#[tokio::test]
async fn a_state_that_is_not_one_of_the_two_is_settled() {
    for said in [
        in_state("DATA_STATE_SETTLED"),
        in_state("DATA_STATE_UNSPECIFIED"),
        in_state("DATA_STATE_SOMETHING_NEW"),
        Said::Items {
            items: vec![message("ROLE_USER", "hello")],
            state: None,
            paged: false,
        },
    ] {
        let server = Project::of(vec![closed("RM_1", "2026-12-27T10:00:00Z")])
            .says("RM_1", said)
            .serve()
            .await;
        assert_eq!(
            ids(&calls(&source(&server), &window(50, None)).await.unwrap()),
            ["RM_1"]
        );
    }
}

/// The wait has an end. A session that started more than a day before the newest one
/// listed is handed over as it stands — live, unsettled or unknown — because one that
/// never closes would otherwise hold back every call after it. Exactly a day is still
/// waited for; the bound is the two start times the API sent, not a clock.
#[tokio::test]
async fn a_session_that_never_closes_is_not_waited_for_forever() {
    let server = Project::of(vec![
        closed("RM_new", "2026-12-27T10:00:00.001Z"),
        closed("RM_stuck_settling", "2026-12-26T09:00:00Z"),
        live("RM_stuck_live", "2026-12-26T08:00:00Z"),
        closed("RM_old", "2026-12-25T10:00:00Z"),
    ])
    .says(
        "RM_stuck_settling",
        Said::Items {
            items: vec![message("ROLE_USER", "hello")],
            state: Some("DATA_STATE_SETTLING"),
            paged: false,
        },
    )
    .says(
        "RM_stuck_live",
        Said::Refused(404, json!({ "code": 5, "message": "session not found" })),
    )
    .serve()
    .await;
    let stuck = source(&server);

    let records = calls(&stuck, &window(50, None)).await.unwrap();

    assert_eq!(
        ids(&records),
        ["RM_new", "RM_stuck_settling", "RM_stuck_live", "RM_old"]
    );
    // As it stands: what there was of the transcript, and no end where there was none.
    assert_eq!(records[1].call.transcript.as_deref(), Some("User: hello"));
    assert_eq!(
        (
            records[2].call.ended_at.as_deref(),
            records[2].call.transcript.as_deref()
        ),
        (None, None)
    );
    assert_eq!(
        kit_faults(&stuck, &window(50, None)).await,
        Vec::<String>::new()
    );

    let server = Project::of(vec![
        closed("RM_new", "2026-12-27T10:00:00Z"),
        live("RM_day", "2026-12-26T10:00:00Z"),
    ])
    .serve()
    .await;
    assert!(
        calls(&source(&server), &window(50, None))
            .await
            .unwrap()
            .is_empty(),
        "exactly a day is not past it"
    );
}

/// Two sessions that started in the same millisecond share a `created_at`, and `sync`'s
/// cursor cannot stop between them. While one waits, the other is not handed over — or
/// the cursor would land on both and the waiting one would never be asked for again.
#[tokio::test]
async fn a_session_in_the_same_millisecond_as_one_that_waits_waits_too() {
    let server = Project::of(vec![
        live("RM_twin_live", "2026-12-27T10:00:00.123900Z"),
        closed("RM_twin_done", "2026-12-27T10:00:00.123100Z"),
        closed("RM_before", "2026-12-27T09:00:00Z"),
    ])
    .serve()
    .await;

    assert_eq!(
        ids(&calls(&source(&server), &window(50, None)).await.unwrap()),
        ["RM_before"]
    );
}

// --- through `sync`, into the database ---------------------------------------------------

struct Stored {
    _dir: TempDir,
    db: Db,
}

fn stored() -> Stored {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("graphify.db")).unwrap();
    db.create_org_as("clinic", livekit::NAME).unwrap();
    Stored { _dir: dir, db }
}

/// What the withholding is for, end to end. A call is in progress when the first sync
/// runs: nothing at or after it is stored. It ends, its transcript settles, and the second
/// sync — asking only for what started after the newest call it holds — stores it whole,
/// with the call that came after it. Without the withholding the first sync stores it
/// with no transcript and the second never asks for it again.
#[tokio::test]
async fn a_call_in_progress_is_stored_whole_by_the_sync_after_it_ends() {
    let ago = |minutes: i64| stamp(Utc::now() - TimeDelta::minutes(minutes));
    let (first, second, third) = (ago(60), ago(30), ago(10));
    let project = Project::of(vec![
        closed("RM_3", &third),
        live("RM_2", &second),
        closed("RM_1", &first),
    ])
    .says("RM_1", settled(vec![message("ROLE_USER", "one")]))
    .says("RM_3", settled(vec![message("ROLE_USER", "three")]));
    let server = project.serve().await;
    let mut at = stored();
    let opts = sync::Opts {
        org: "clinic".into(),
        last: 250,
        since: None,
    };

    let report = sync::run(&mut at.db, &opts, &source(&server))
        .await
        .unwrap();
    assert_eq!(
        (report.new, report.total),
        (1, 1),
        "only what came before the call in progress"
    );

    // The call ends and its transcript settles.
    {
        let mut state = project.0.lock().unwrap();
        state.sessions[1] = closed("RM_2", &second);
        state.said.insert(
            "RM_2".into(),
            settled(vec![
                message("ROLE_USER", "two"),
                message("ROLE_AGENT", "done"),
            ]),
        );
    }
    let report = sync::run(&mut at.db, &opts, &source(&server))
        .await
        .unwrap();
    assert_eq!((report.new, report.total), (2, 3));

    let org = at.db.org_by_name("clinic").unwrap().unwrap();
    let transcripts: Vec<(String, Option<String>, Option<String>)> = at
        .db
        .conn()
        .prepare("SELECT id, transcript, ended_at FROM calls WHERE org_id = ?1 ORDER BY created_at")
        .unwrap()
        .query_map([org.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let said: Vec<(&str, Option<&str>)> = transcripts
        .iter()
        .map(|(id, t, _)| (id.as_str(), t.as_deref()))
        .collect();
    assert_eq!(
        said,
        [
            ("RM_1", Some("User: one")),
            ("RM_2", Some("User: two\nAI: done")),
            ("RM_3", Some("User: three"))
        ]
    );
    assert!(
        transcripts.iter().all(|(_, _, ended)| ended.is_some()),
        "a call was stored before it ended"
    );

    // And the second sync asked only for what started after the first call.
    let asked = requests(&server).await;
    let last_list = asked
        .iter()
        .rev()
        .find(|r| r.url.path() == list_path())
        .unwrap();
    let query: HashMap<String, String> = last_list.url.query_pairs().into_owned().collect();
    assert_eq!(query["filter.range.startTime"], first);
}

// ---------------------------------------------------------------------------
// The registry: the provider's name becoming a source.
// ---------------------------------------------------------------------------

/// An org on this provider holds two things, the token and the project it reads, and both
/// come out of the encrypted store and go nowhere but into the source. With either one
/// missing there is no source, and the sentence says which — and how to get a token.
#[tokio::test]
async fn an_org_opens_a_source_from_its_stored_token_and_project() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("graphify.db")).unwrap();
    let secrets = Secrets::open(dir.path().join("key")).unwrap();
    let id = db.create_org_as("clinic", livekit::NAME).unwrap();
    let org = db.org_by_name("clinic").unwrap().unwrap();
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(list_path()))
        .and(header("authorization", format!("Bearer {TOKEN}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "items": [] })))
        .mount(&server)
        .await;
    let open = || sources::open_at(&db, &secrets, &org, Some(&server.uri()));

    assert_eq!(
        graphify::secrets::org_names(livekit::NAME),
        ["livekit", "livekit_project"]
    );
    let missing = open().err().unwrap().to_string();
    assert!(
        missing.contains("session token") && missing.contains("lk cloud auth"),
        "{missing}"
    );

    secrets.set(&db, Some(id), livekit::NAME, TOKEN).unwrap();
    let missing = open().err().unwrap().to_string();
    assert!(
        missing.contains("project id") && !missing.contains(TOKEN),
        "{missing}"
    );

    secrets
        .set(&db, Some(id), livekit::PROJECT, PROJECT)
        .unwrap();
    let source = open().unwrap();
    assert_eq!(source.provider(), "livekit");
    // The mock answers only the stored project's address and only with the stored token.
    assert_eq!(source.check().await.unwrap(), Checked { assistants: 0 });
}

/// What the registry says about the provider before any org uses it, which is what the
/// settings screen is built from: its two secrets by name, no catalog to offer, and the
/// columns it can fill. The variables that override the secrets are not sent to a browser.
#[test]
fn the_registry_describes_it() {
    let kind = sources::kind(livekit::NAME).unwrap();
    let said = serde_json::to_value(kind).unwrap();

    assert_eq!(said["secrets"], json!(["livekit", "livekit_project"]));
    assert_eq!(said["catalog"], json!(false));
    assert!(said.get("env").is_none());
    assert_eq!(
        graphify::secrets::env_var("livekit"),
        Some("LIVEKIT_SESSION_TOKEN")
    );
    assert_eq!(
        graphify::secrets::env_var("livekit_project"),
        Some("LIVEKIT_PROJECT_ID")
    );

    let reports: Vec<&str> = kind.reports.iter().map(|f| f.column()).collect();
    for column in [
        "transcript",
        "tool_calls",
        "lat_turn_p95_ms",
        "lat_model_avg_ms",
        "turn_latencies",
    ] {
        assert!(reports.contains(&column), "{column}");
    }
    for never in [
        "cost",
        "cost_currency",
        "ended_reason",
        "recording_url",
        "assistant_id",
        "transferred",
        "lat_endpointing_avg_ms",
    ] {
        assert!(!reports.contains(&never), "it claims to report {never}");
    }
}
