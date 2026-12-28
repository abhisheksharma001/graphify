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
