//! What the API says across orgs and across sources (WS-D: S-140 … S-144).
//!
//! Every test here has two orgs on two sources in one database, because that is the only
//! arrangement in which "which source is this" has more than one answer.

use axum::serve;
use chrono::{SecondsFormat, TimeDelta, Utc};
use graphify::auth::Auth;
use graphify::db::{Call, Db};
use graphify::secrets::Secrets;
use graphify::server::{router, App};
use serde_json::Value;
use tempfile::TempDir;

struct Server {
    _dir: TempDir,
    base: String,
}

impl Server {
    async fn get(&self, path: &str) -> (u16, Value) {
        let res = reqwest::get(format!("{}{path}", self.base)).await.unwrap();
        let status = res.status().as_u16();
        (status, res.json().await.unwrap_or(Value::Null))
    }
}

/// A database with whatever `fill` put in it, served. No password and no key: nothing
/// here asks a provider anything.
async fn served(fill: impl FnOnce(&mut Db)) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Db::open(dir.path().join("graphify.db")).unwrap();
    fill(&mut db);
    let store = Secrets::open(dir.path().join(".secret")).unwrap();
    let app = App::new(db, store, Auth::new(None));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { serve(listener, router(app)).await.unwrap() });
    Server { _dir: dir, base: format!("http://{addr}") }
}

fn minutes_ago(n: i64) -> String {
    (Utc::now() - TimeDelta::minutes(n)).to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn call(org: i64, id: &str, age_min: i64) -> Call {
    Call {
        id: id.into(),
        org_id: org,
        created_at: Some(minutes_ago(age_min)),
        ..Call::default()
    }
}

/// Two orgs, one on each source this build knows, the first made the way every org was
/// made before an org could say which source it is on.
fn two_sources(db: &mut Db) -> (i64, i64) {
    let pulled = db.create_org("pulled").unwrap();
    let filed = db.create_org_as("filed", "file").unwrap();
    (pulled, filed)
}

fn ids(body: &Value) -> Vec<String> {
    body.as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap().to_string())
        .collect()
}

// --- S-140: provider on every row, and a filter ----------------------------------------

/// A call does not say where it came from; its org does. The row carries the org's word
/// so a list that spans orgs can.
#[tokio::test]
async fn every_call_row_says_which_source_its_org_is_on() {
    let s = served(|db| {
        let (pulled, filed) = two_sources(db);
        db.upsert_call(&call(pulled, "p-1", 1)).unwrap();
        db.upsert_call(&call(filed, "f-1", 2)).unwrap();
    })
    .await;

    let (status, body) = s.get("/api/calls?window=1d").await;
    assert_eq!(status, 200);
    let rows = body.as_array().unwrap();
    assert_eq!(rows.len(), 2);
    for row in rows {
        let want = if row["id"] == "f-1" { "file" } else { graphify::sources::DEFAULT };
        assert_eq!(row["provider"], want, "row was {row}");
    }

    // The drawer's row is the same row.
    let (status, one) = s.get("/api/calls/f-1").await;
    assert_eq!(status, 200);
    assert_eq!(one["provider"], "file");
}

/// The filter selects by the org's source, across orgs, on both endpoints the dashboard
/// reads — so the chart and the table under it are still one selection.
#[tokio::test]
async fn the_provider_filter_selects_the_calls_of_orgs_on_that_source() {
    let s = served(|db| {
        let (pulled, filed) = two_sources(db);
        let also_filed = db.create_org_as("filed-too", "file").unwrap();
        db.upsert_call(&call(pulled, "p-1", 1)).unwrap();
        db.upsert_call(&call(pulled, "p-2", 2)).unwrap();
        db.upsert_call(&call(filed, "f-1", 3)).unwrap();
        db.upsert_call(&call(also_filed, "f-2", 4)).unwrap();
    })
    .await;

    let (_, body) = s.get("/api/calls?window=1d&provider=file").await;
    assert_eq!(ids(&body), ["f-1", "f-2"]);
    let (_, stats) = s.get("/api/stats?window=1d&provider=file").await;
    assert_eq!(stats["totals"]["calls"], 2);

    let first = graphify::sources::DEFAULT;
    let (_, body) = s.get(&format!("/api/calls?window=1d&provider={first}")).await;
    assert_eq!(ids(&body), ["p-1", "p-2"]);

    // With an org as well, both hold: an org on another source has no calls on this one.
    let (_, body) = s.get("/api/calls?window=1d&provider=file&org=1").await;
    assert_eq!(ids(&body), Vec::<String>::new());
}

/// An org row from before the column meant anything holds NULL. It is on the first source
/// there was, everywhere: in the org list, on its calls, and under the filter.
#[tokio::test]
async fn an_org_with_no_provider_in_its_row_is_on_the_first_source_everywhere() {
    let first = graphify::sources::DEFAULT;
    let s = served(|db| {
        db.conn()
            .execute("INSERT INTO orgs (name, provider) VALUES ('old', NULL)", [])
            .unwrap();
        db.upsert_call(&call(1, "o-1", 1)).unwrap();
    })
    .await;

    let (_, orgs) = s.get("/api/orgs").await;
    assert_eq!(orgs[0]["provider"], first);
    let (_, body) = s.get("/api/calls?window=1d").await;
    assert_eq!(body[0]["provider"], first);
    let (_, body) = s.get(&format!("/api/calls?window=1d&provider={first}")).await;
    assert_eq!(ids(&body), ["o-1"]);
    let (_, body) = s.get("/api/calls?window=1d&provider=file").await;
    assert_eq!(ids(&body), Vec::<String>::new());
}

/// A source nobody has heard of is a 400 that names the ones there are — not an empty
/// list, which reads as "that source had no calls".
#[tokio::test]
async fn a_provider_this_build_does_not_know_is_refused_not_answered_with_nothing() {
    let s = served(|db| {
        two_sources(db);
    })
    .await;

    for path in ["/api/calls?provider=carrier-pigeon", "/api/stats?provider=carrier-pigeon"] {
        let (status, body) = s.get(path).await;
        assert_eq!(status, 400, "{path}");
        let said = body["error"].as_str().unwrap();
        assert!(said.contains("carrier-pigeon") && said.contains("file"), "said: {said}");
    }
}

// --- S-141: compare sources ------------------------------------------------------------

fn org_named<'a>(body: &'a Value, name: &str) -> &'a Value {
    body["orgs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["name"] == name)
        .unwrap_or_else(|| panic!("no org {name} in {body}"))
}

/// The numbers the comparison is made of, for one org, worked by hand.
#[tokio::test]
async fn each_org_is_summarised_over_its_own_calls() {
    let s = served(|db| {
        let (pulled, filed) = two_sources(db);
        // Four calls: two minutes at $0.30 and one minute at $0.15 are priced and timed;
        // one is priced with no duration and one is timed with no price.
        for (id, cost, secs, group, transferred, p50, p95) in [
            ("p-1", Some(0.30), Some(120.0), "customer", Some(true), Some(400.0), Some(900.0)),
            ("p-2", Some(0.15), Some(60.0), "customer", Some(false), Some(600.0), Some(1100.0)),
            ("p-3", Some(9.00), None, "timeout", Some(false), None, None),
            ("p-4", None, Some(600.0), "assistant", None, Some(800.0), Some(1500.0)),
        ] {
            db.upsert_call(&Call {
                cost,
                cost_currency: cost.map(|_| "USD".into()),
                duration_s: secs,
                ended_group: Some(group.into()),
                transferred,
                lat_turn_p50_ms: p50,
                lat_turn_p95_ms: p95,
                ..call(pulled, id, 5)
            })
            .unwrap();
        }
        db.upsert_call(&call(filed, "f-1", 5)).unwrap();
    })
    .await;

    let (status, body) = s.get("/api/compare?window=1d").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["orgs"].as_array().unwrap().len(), 2);

    let p = org_named(&body, "pulled");
    assert_eq!(p["provider"], graphify::sources::DEFAULT);
    assert_eq!(p["calls"], 4);
    assert_eq!(p["by_ended_group"]["customer"], 2);
    assert_eq!(p["by_ended_group"]["timeout"], 1);
    assert_eq!(p["latency_p50"], 600.0);
    assert_eq!(p["latency_p95"], 1500.0);
    // $0.45 over three minutes. The $9 call has no length and the ten-minute call has no
    // price; neither is in the rate, and both would have moved it.
    assert_eq!(p["priced_calls"], 2);
    assert_eq!(p["priced_minutes"], 3.0);
    assert!((p["cost_per_minute"].as_f64().unwrap() - 0.15).abs() < 1e-9, "{p}");
    assert!((p["cost"].as_f64().unwrap() - 9.45).abs() < 1e-9, "{p}");
    // One of the three calls that said either way. The fourth did not say.
    assert_eq!(p["transfers"], 1);
    assert_eq!(p["transfer_known"], 3);
    assert!((p["transfer_rate"].as_f64().unwrap() - 1.0 / 3.0).abs() < 1e-9, "{p}");
}

/// An org whose calls carried none of it has a count and nothing else. Not a rate of
/// zero, not a cost of zero, not a latency of zero.
#[tokio::test]
async fn an_org_that_reported_nothing_has_nulls_and_never_zeroes() {
    let s = served(|db| {
        let (_, filed) = two_sources(db);
        db.upsert_call(&call(filed, "f-1", 5)).unwrap();
        db.upsert_call(&call(filed, "f-2", 6)).unwrap();
    })
    .await;

    let (_, body) = s.get("/api/compare?window=1d").await;
    let f = org_named(&body, "filed");
    assert_eq!(f["calls"], 2);
    for key in [
        "latency_p50",
        "latency_p95",
        "cost",
        "cost_per_minute",
        "priced_minutes",
        "transfers",
        "transfer_rate",
    ] {
        assert!(f[key].is_null(), "{key} was {} for calls that never said", f[key]);
    }
    // These two are counts of calls, and no call said: zero is the answer.
    assert_eq!(f["transfer_known"], 0);
    assert_eq!(f["priced_calls"], 0);

    // An org with no calls in the window is still in the list — it is an org — with a
    // count of none and an empty map, not a map of zeroes.
    let p = org_named(&body, "pulled");
    assert_eq!(p["calls"], 0);
    assert_eq!(p["by_ended_group"], serde_json::json!({}));
    assert!(p["cost_per_minute"].is_null());
}

/// Priced calls that all ran for no time at all have a cost and no rate: the division has
/// no answer, and neither infinity nor zero is one.
#[tokio::test]
async fn a_cost_over_no_minutes_is_not_a_rate() {
    let s = served(|db| {
        let (pulled, _) = two_sources(db);
        db.upsert_call(&Call {
            cost: Some(0.20),
            cost_currency: Some("USD".into()),
            duration_s: Some(0.0),
            ..call(pulled, "p-1", 5)
        })
        .unwrap();
    })
    .await;

    let (_, body) = s.get("/api/compare?window=1d").await;
    let p = org_named(&body, "pulled");
    assert_eq!(p["priced_calls"], 1);
    assert!(p["cost_per_minute"].is_null(), "{p}");
}

/// The window is one window for every org, and the source filter chooses among orgs.
#[tokio::test]
async fn the_comparison_is_over_one_window_and_can_be_narrowed_to_a_source() {
    let s = served(|db| {
        let (pulled, filed) = two_sources(db);
        db.upsert_call(&call(pulled, "p-new", 10)).unwrap();
        db.upsert_call(&call(pulled, "p-old", 60 * 30)).unwrap();
        db.upsert_call(&call(filed, "f-new", 10)).unwrap();
        db.upsert_call(&call(filed, "f-old", 60 * 30)).unwrap();
    })
    .await;

    let (_, day) = s.get("/api/compare?window=1d").await;
    assert_eq!(org_named(&day, "pulled")["calls"], 1);
    assert_eq!(org_named(&day, "filed")["calls"], 1);
    let (_, week) = s.get("/api/compare?window=7d").await;
    assert_eq!(org_named(&week, "pulled")["calls"], 2);
    assert_eq!(org_named(&week, "filed")["calls"], 2);

    let (_, only) = s.get("/api/compare?window=7d&provider=file").await;
    let names: Vec<&str> =
        only["orgs"].as_array().unwrap().iter().map(|o| o["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["filed"]);
}

/// A filter that would make it a question about one org is refused, not ignored: an
/// ignored `org=2` would answer with every org under a URL that says one.
#[tokio::test]
async fn a_filter_that_narrows_to_one_org_is_refused_by_the_comparison() {
    let s = served(|db| {
        two_sources(db);
    })
    .await;

    for path in [
        "/api/compare?window=1d&org=1",
        "/api/compare?window=1d&last=10",
        "/api/compare?window=1d&assistant_id=a-1",
        "/api/compare?window=1d&call_id=c-1",
    ] {
        let (status, body) = s.get(path).await;
        assert_eq!(status, 400, "{path} answered {body}");
        assert!(body["error"].as_str().unwrap().contains("every org"), "{body}");
    }
    let (status, _) = s.get("/api/compare?window=1d&typo=1").await;
    assert_eq!(status, 400);
}

// --- S-143: all orgs at once -----------------------------------------------------------

/// Every org's calls on one axis: same bucket size, same instants, so the buckets of two
/// orgs can be laid over each other by their stamps.
#[tokio::test]
async fn every_org_is_bucketed_on_the_same_axis() {
    let s = served(|db| {
        let (pulled, filed) = two_sources(db);
        // Three and two days back for one org; two days back and today for the other.
        db.upsert_call(&call(pulled, "p-1", 60 * 24 * 3)).unwrap();
        db.upsert_call(&call(pulled, "p-2", 60 * 24 * 2)).unwrap();
        db.upsert_call(&call(pulled, "p-3", 60 * 24 * 2)).unwrap();
        db.upsert_call(&call(filed, "f-1", 60 * 24 * 2)).unwrap();
        db.upsert_call(&call(filed, "f-2", 1)).unwrap();
    })
    .await;

    let (status, body) = s.get("/api/compare?window=7d").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["bucket_size"], "1d");

    let stamps = |name: &str| -> Vec<String> {
        org_named(&body, name)["per_bucket"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b["bucket"].as_str().unwrap().to_string())
            .collect()
    };
    let (p, f) = (stamps("pulled"), stamps("filed"));
    assert_eq!(p, f, "two orgs asked with one window are on one axis");
    assert_eq!(p.len(), 8, "seven days back to today, both ends included");

    let total = |name: &str| -> i64 {
        org_named(&body, name)["per_bucket"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b["calls"].as_i64().unwrap())
            .sum()
    };
    // Each org's buckets add up to that org's calls, and to nobody else's.
    assert_eq!(total("pulled"), 3);
    assert_eq!(total("filed"), 2);
    assert_eq!(org_named(&body, "pulled")["calls"], 3);

    // A day is hourly, for every org at once.
    let (_, day) = s.get("/api/compare?window=1d").await;
    assert_eq!(day["bucket_size"], "1h");
}

/// The newest call is the newest one stored, whatever the window: it is what tells a
/// quiet org from a narrow window.
#[tokio::test]
async fn an_org_says_when_its_newest_call_was_even_outside_the_window() {
    let s = served(|db| {
        let (pulled, _) = two_sources(db);
        db.upsert_call(&call(pulled, "p-old", 60 * 24 * 5)).unwrap();
    })
    .await;

    let (_, body) = s.get("/api/compare?window=1d").await;
    let p = org_named(&body, "pulled");
    assert_eq!(p["calls"], 0);
    assert_eq!(p["per_bucket"], serde_json::json!([]));
    assert!(p["newest_call"].is_string(), "{p}");
    // An org with nothing stored has no newest call. Not the epoch, not now.
    assert!(org_named(&body, "filed")["newest_call"].is_null());
}

/// No orgs is an answer too: an empty list, and still the bucket size the window means.
#[tokio::test]
async fn a_database_with_no_orgs_compares_nothing_without_failing() {
    let s = served(|_| {}).await;
    let (status, body) = s.get("/api/compare?window=1d").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["orgs"], serde_json::json!([]));
    assert_eq!(body["bucket_size"], "1h");
}
