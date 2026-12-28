//! S-101: the seam. What `sync` does with a source that is not Vapi, and what the seam
//! file itself is allowed to say.

use graphify::db::{Assistant, Call, Db, Org, Tool, ToolCall};
use graphify::secrets::Secrets;
use graphify::source::{Catalog, Checked, Field, Pending, Probe, Record, Scope, Source, Window};
use graphify::sources;
use graphify::sync::{self, Opts};
use rusqlite::Connection;
use std::cell::RefCell;
use std::path::PathBuf;
use tempfile::TempDir;

/// A source a test programmes. It knows nothing a real platform knows: no network, no
/// key, no JSON. What it was asked is written down so a test can read it back.
#[derive(Default)]
struct Fake {
    calls: Vec<(&'static str, String)>,
    tools: Vec<&'static str>,
    asked: RefCell<Vec<(usize, Option<String>)>>,
    saw_transfer_tools: RefCell<Vec<String>>,
}

impl Source for Fake {
    fn provider(&self) -> &'static str {
        "fake"
    }

    fn reports(&self) -> &'static [Field] {
        Field::ALL
    }

    fn check(&self) -> Probe {
        Box::pin(async { Ok(Checked { assistants: 1 }) })
    }

    fn catalog(&self, org_id: i64) -> Pending<'_, Catalog> {
        Box::pin(async move {
            Ok(Catalog {
                tools: self
                    .tools
                    .iter()
                    .map(|name| Tool {
                        id: format!("tool-{name}"),
                        org_id,
                        name: Some(name.to_string()),
                        is_transfer: true,
                        ..Tool::default()
                    })
                    .collect(),
                assistants: vec![Assistant {
                    id: "asst-1".into(),
                    org_id,
                    ..Assistant::default()
                }],
            })
        })
    }

    fn calls<'a>(&'a self, window: &'a Window, scope: &'a Scope<'a>) -> Pending<'a, Vec<Record>> {
        Box::pin(async move {
            self.asked.borrow_mut().push((window.last, window.since.clone()));
            let mut seen: Vec<String> = scope.transfer_tools.iter().cloned().collect();
            seen.sort();
            *self.saw_transfer_tools.borrow_mut() = seen;
            Ok(self
                .calls
                .iter()
                .map(|(id, created_at)| Record {
                    call: Call {
                        id: id.to_string(),
                        org_id: scope.org_id,
                        created_at: Some(created_at.clone()),
                        ..Call::default()
                    },
                    tools: vec![ToolCall {
                        name: Some("lookup".into()),
                        ..ToolCall::default()
                    }],
                })
                .collect())
        })
    }
}

struct Fixture {
    _dir: TempDir,
    path: PathBuf,
    db: Db,
}

fn fixture() -> Fixture {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("graphify.db");
    let db = Db::open(&path).unwrap();
    db.create_org("acme").unwrap();
    Fixture { _dir: dir, path, db }
}

fn opts() -> Opts {
    Opts {
        org: "acme".into(),
        last: 250,
        since: None,
    }
}

fn count(path: &PathBuf, sql: &str) -> i64 {
    Connection::open(path).unwrap().query_row(sql, [], |r| r.get(0)).unwrap()
}

#[tokio::test]
async fn sync_writes_what_any_source_hands_it() {
    let mut f = fixture();
    let fake = Fake {
        calls: vec![("a", graphify::now()), ("b", graphify::now())],
        tools: vec!["handoff"],
        ..Fake::default()
    };

    let report = sync::run(&mut f.db, &opts(), &fake).await.unwrap();

    assert_eq!(report.to_string(), "org acme: synced 2 new, 2 total, purged 0");
    assert_eq!(count(&f.path, "SELECT count(*) FROM tool_calls"), 2);
    assert_eq!(count(&f.path, "SELECT count(*) FROM assistants"), 1);
    assert_eq!(
        count(&f.path, "SELECT count(*) FROM calls WHERE synced_at IS NULL"),
        0,
        "the clock is sync's, and it did not stamp a row a source handed it"
    );
    assert_eq!(
        count(&f.path, "SELECT count(*) FROM tools WHERE fetched_at IS NULL"),
        0,
        "a catalog row was written without the time it was fetched"
    );
}

/// The order the old code had, kept: the catalog lands before the calls are asked for, so
/// a source is told which tools are transfers by the catalog it has just returned.
#[tokio::test]
async fn the_catalog_is_stored_before_the_calls_are_asked_for() {
    let mut f = fixture();
    let fake = Fake {
        calls: vec![("a", graphify::now())],
        tools: vec!["handoff"],
        ..Fake::default()
    };

    sync::run(&mut f.db, &opts(), &fake).await.unwrap();

    assert_eq!(*fake.saw_transfer_tools.borrow(), vec!["handoff".to_string()]);
}

/// Retention is sync's and not the source's: a source that hands over a call older than
/// the org keeps does not get to keep it.
#[tokio::test]
async fn retention_applies_to_whatever_a_source_returns() {
    let mut f = fixture();
    let fake = Fake {
        calls: vec![
            ("old", "2020-01-01T00:00:00.000Z".to_string()),
            ("new", graphify::now()),
        ],
        ..Fake::default()
    };

    let report = sync::run(&mut f.db, &opts(), &fake).await.unwrap();

    assert_eq!(report.purged, 1, "{report}");
    assert_eq!(count(&f.path, "SELECT count(*) FROM calls"), 1);
    assert_eq!(
        count(&f.path, "SELECT count(*) FROM tool_calls"),
        1,
        "the purged call's tool rows outlived it"
    );
}

/// Retention's other end (S-138): a call a source dates after now would never age out, so
/// it is not stored — whichever source it is — and the report says how many were not.
/// The rest of the pull lands; a provider's one bad row is not the org's whole sync.
#[tokio::test]
async fn a_call_dated_ahead_of_the_clock_is_reported_and_not_stored() {
    let mut f = fixture();
    let fake = Fake {
        calls: vec![
            ("y3k", "2999-01-01T00:00:00.000Z".to_string()),
            ("now", graphify::now()),
        ],
        ..Fake::default()
    };

    let report = sync::run(&mut f.db, &opts(), &fake).await.unwrap();

    assert_eq!((report.new, report.total, report.refused), (1, 1, 1), "{report}");
    assert_eq!(count(&f.path, "SELECT count(*) FROM calls WHERE id = 'y3k'"), 0);
    assert_eq!(
        count(&f.path, "SELECT count(*) FROM tool_calls"),
        1,
        "the refused call's tool rows were written without it"
    );
    assert_eq!(
        report.to_string(),
        "org acme: synced 1 new, 1 total, purged 0\n\
         not stored: 1 call dated more than 5 minutes in the future"
    );

    // And the cursor the next run starts from is a call that is stored, not 2999.
    let next = Fake::default();
    sync::run(&mut f.db, &opts(), &next).await.unwrap();
    let asked = next.asked.borrow();
    assert!(asked[0].1.as_deref().is_some_and(|since| since < "2999"), "{asked:?}");
}

/// `--last` is a target size and `since` defaults to the newest stored call. Both are
/// worked out once, before the source is asked, so no source re-derives them.
#[tokio::test]
async fn the_window_a_source_sees_is_the_one_sync_worked_out() {
    let mut f = fixture();
    let newest = graphify::now();
    let first = Fake {
        calls: vec![("a", newest.clone())],
        ..Fake::default()
    };
    sync::run(&mut f.db, &opts(), &first).await.unwrap();

    let second = Fake::default();
    sync::run(&mut f.db, &opts(), &second).await.unwrap();

    assert_eq!(*first.asked.borrow(), vec![(250, None)]);
    assert_eq!(*second.asked.borrow(), vec![(249, Some(newest))]);
}

/// A field a source did not report is NULL in the row. Not 0: the fake reports no cost,
/// no duration and no tool counts, and a chart must be able to tell that from "free",
/// "instant" and "none".
#[tokio::test]
async fn what_a_source_did_not_report_is_null_and_never_zero() {
    let mut f = fixture();
    let fake = Fake {
        calls: vec![("a", graphify::now())],
        ..Fake::default()
    };
    sync::run(&mut f.db, &opts(), &fake).await.unwrap();

    for column in ["cost", "duration_s", "tool_calls", "tool_failures", "turns", "transferred"] {
        assert_eq!(
            count(&f.path, &format!("SELECT count(*) FROM calls WHERE {column} IS NULL")),
            1,
            "{column} was given a value nobody reported"
        );
    }
}

fn org(provider: Option<&str>) -> Org {
    Org {
        id: 1,
        name: "acme".into(),
        provider: provider.map(str::to_string),
        keep_days: None,
        max_calls: None,
        created_at: None,
    }
}

fn store(dir: &TempDir) -> Secrets {
    Secrets::open(dir.path().join(".secret")).unwrap()
}

/// An org row from before the column meant anything is a Vapi org, as the column's
/// default has always said.
#[test]
fn an_org_with_no_provider_is_the_first_provider_there_was() {
    assert_eq!(sources::provider_of(&org(None)), "vapi");
    assert_eq!(sources::provider_of(&org(Some("vapi"))), "vapi");
}

#[test]
fn an_org_whose_provider_nobody_knows_gets_no_source() {
    let f = fixture();
    let dir = TempDir::new().unwrap();

    let err = sources::open(&f.db, &store(&dir), &org(Some("carrier-pigeon")))
        .err()
        .expect("a source was built for a provider this build has never heard of");

    let said = err.to_string();
    assert!(said.contains("carrier-pigeon"), "was: {said}");
    assert!(said.contains("vapi"), "the message does not say what is known: {said}");
}

/// The sentence a person has always been shown, word for word, now that it comes from
/// behind the seam. Skipped when the environment supplies a key, because then there is
/// one and the sentence would be wrong.
#[test]
fn a_keyless_org_is_told_what_it_was_always_told() {
    if std::env::var("VAPI_API_KEY").is_ok() {
        return;
    }
    let f = fixture();
    let dir = TempDir::new().unwrap();

    let err = sources::open(&f.db, &store(&dir), &org(None))
        .err()
        .expect("a source was built with no key anywhere");

    assert_eq!(
        err.to_string(),
        "no Vapi key for org acme: set VAPI_API_KEY or store one via the API"
    );
}

/// The seam describes sources; it is not one. No platform's name and no HTTP client, the
/// same rule `decide.rs` is held to for the same reason: the first vendor word in this
/// file is the abstraction taking one vendor's shape.
#[test]
fn the_seam_names_no_platform_and_no_client() {
    let text = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/source.rs"),
    )
    .unwrap()
    .to_lowercase();

    assert!(text.len() > 500, "source.rs is nearly empty, so nothing was checked");
    for word in [
        "vapi", "retell", "eleven", "twilio", "bland", "livekit", "synthflow", "pipecat",
        "openai", "reqwest", "hyper", "endedreason", "serde_json",
    ] {
        assert!(!text.contains(word), "source.rs names {word}");
    }
}

/// And nothing outside `sources/` builds a platform's source by name: `sync`, the
/// catalog writer and the CLI go through the seam or through `sources::open`.
#[test]
fn only_the_registry_knows_which_platform_an_org_is_on() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for file in ["sync.rs", "assistants.rs", "cli.rs"] {
        let text = std::fs::read_to_string(src.join(file)).unwrap();
        for word in ["crate::vapi", "graphify::vapi", "vapi::", "extract::", "Vapi::"] {
            assert!(!text.contains(word), "{file} reaches past the seam: {word}");
        }
    }
}

/// The join the seam must not drop: Vapi's source is told which tools are transfers by
/// the catalog `sync` stored a moment earlier, and a call that used one is a transfer even
/// though its `endedReason` says something else. Nothing drove this path end to end before
/// S-101 moved it, which is how a refactor loses it without a test going red.
#[tokio::test]
async fn a_transfer_only_the_catalog_can_name_survives_the_seam() {
    use graphify::sources::vapi::Vapi;
    use serde_json::json;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    let serve = |at: &'static str, body: serde_json::Value| {
        Mock::given(method("GET"))
            .and(path(at))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
    };
    serve(
        "/tool",
        json!([{ "id": "t1", "type": "transferCall", "function": { "name": "handoff" } }]),
    )
    .mount(&server)
    .await;
    serve("/assistant", json!([])).mount(&server).await;
    serve("/squad", json!([])).mount(&server).await;
    serve(
        "/call",
        json!([{
            "id": "c1",
            "createdAt": graphify::now(),
            "endedReason": "customer-ended-call",
            "artifact": { "messages": [{
                "role": "tool_calls",
                "toolCalls": [{ "id": "x", "function": { "name": "handoff", "arguments": "{}" } }]
            }]}
        }]),
    )
    .mount(&server)
    .await;

    let mut f = fixture();
    sync::run(&mut f.db, &opts(), &Vapi::at(server.uri(), "k")).await.unwrap();

    assert_eq!(
        count(&f.path, "SELECT transferred FROM calls WHERE id = 'c1'"),
        1,
        "the call used a transfer tool and was not counted as transferred"
    );
}

// --- "test connection" goes through the seam (S-109) ---------------------------------------

use graphify::sources::vapi::Vapi;

/// What the check sends: one request, a GET, for the smallest list there is. Read off a
/// mock that answers every method and every path, so anything else that left would be
/// seen here rather than assumed away.
#[tokio::test]
async fn a_check_is_one_get_for_one_small_thing() {
    use wiremock::matchers::any;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    Mock::given(any())
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!([{ "id": "a-1" }, { "id": "a-2" }])),
        )
        .mount(&server)
        .await;

    let found = Vapi::at(server.uri(), "sk-check-0001").check().await.unwrap();

    assert_eq!(found, Checked { assistants: 2 });
    let sent = server.received_requests().await.unwrap();
    let lines: Vec<String> = sent.iter().map(|r| format!("{} {}", r.method, r.url.path())).collect();
    assert_eq!(lines, ["GET /assistant"], "a connectivity test sent more than one read");
    assert!(sent[0].body.is_empty(), "a check sent a body");
}

/// A settings screen waits on this. An endpoint that is down is asked once and the answer
/// is the failure — not five more tries with a doubling sleep between them.
#[tokio::test]
async fn a_check_that_fails_is_not_tried_again() {
    use wiremock::matchers::any;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    Mock::given(any()).respond_with(ResponseTemplate::new(503)).mount(&server).await;

    let err = Vapi::at(server.uri(), "sk-check-0002").check().await.unwrap_err().to_string();

    assert!(err.contains("after 0 retries"), "{err}");
    assert!(!err.contains("sk-check-0002"), "the key is in the failure: {err}");
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

/// A source with no account has nothing to ask, and does not answer "ok" to it.
#[tokio::test]
async fn a_source_with_no_account_does_not_pass_a_check() {
    let err = sources::file::File.check().await.unwrap_err().to_string();

    assert!(err.contains("no connection to test"), "{err}");
}

/// The answer to a check is awaited by an API handler after it has let go of the
/// database, on whichever thread the runtime picks. That is only possible if the question
/// borrows nothing from the source and can cross threads — which is a property of the
/// type, so it is asserted on the type.
#[test]
fn a_check_can_be_awaited_away_from_the_source_that_made_it() {
    fn crosses_threads<T: Send + 'static>(_: &T) {}

    let probe = {
        let source = Vapi::at("http://unused.invalid", "k");
        source.check()
    };
    crosses_threads(&probe);
}
