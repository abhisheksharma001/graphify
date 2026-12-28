//! S-144: money that can be compared. A cost has a unit, the unit is stored beside it,
//! and nothing here adds two units together or turns one into another.

use axum::serve;
use chrono::{SecondsFormat, TimeDelta, Utc};
use graphify::auth::Auth;
use graphify::db::{Call, Db};
use graphify::secrets::Secrets;
use graphify::server::{router, App};
use graphify::{export, import};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::collections::HashSet;
use tempfile::TempDir;

struct Server {
    _dir: TempDir,
    base: String,
}

impl Server {
    async fn get(&self, path: &str) -> Value {
        let res = reqwest::get(format!("{}{path}", self.base)).await.unwrap();
        assert_eq!(res.status().as_u16(), 200, "{path}");
        res.json().await.unwrap()
    }
}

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

fn recent() -> String {
    (Utc::now() - TimeDelta::minutes(5)).to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// A one-minute call that cost `cost` in `unit`.
fn priced(org: i64, id: &str, cost: f64, unit: Option<&str>) -> Call {
    Call {
        id: id.into(),
        org_id: org,
        assistant_id: Some("front-desk".into()),
        created_at: Some(recent()),
        duration_s: Some(60.0),
        cost: Some(cost),
        cost_llm: Some(cost / 2.0),
        cost_currency: unit.map(str::to_string),
        ..Call::default()
    }
}

fn close(v: &Value, want: f64) -> bool {
    v.as_f64().is_some_and(|got| (got - want).abs() < 1e-9)
}

fn record(extra: Value) -> Value {
    let mut r = json!({ "id": "c-1", "created_at": recent() });
    for (k, v) in extra.as_object().unwrap() {
        r[k] = v.clone();
    }
    r
}

fn unit_of(db_path: &std::path::Path, id: &str) -> Option<String> {
    Connection::open(db_path)
        .unwrap()
        .query_row("SELECT cost_currency FROM calls WHERE id = ?1", [id], |r| r.get(0))
        .unwrap()
}

// --- one org: the sums are dollar sums ---------------------------------------------------

/// The acceptance. Two dollars, three euros and a thousand credits are not 1005 of
/// anything: the total is the two dollars, and the rest is listed in its own unit.
#[tokio::test]
async fn a_total_is_in_one_unit_and_the_others_are_listed_beside_it() {
    let s = served(|db| {
        let org = db.create_org("mixed").unwrap();
        for c in [
            priced(org, "usd-1", 1.25, Some("USD")),
            priced(org, "usd-2", 0.75, Some("USD")),
            priced(org, "eur-1", 1.0, Some("EUR")),
            priced(org, "eur-2", 2.0, Some("EUR")),
            priced(org, "cr-1", 1000.0, Some("credits")),
        ] {
            db.upsert_call(&c).unwrap();
        }
    })
    .await;

    let stats = s.get("/api/stats?org=1&window=1d").await;

    assert!(close(&stats["totals"]["cost"], 2.0), "{}", stats["totals"]);
    assert!(close(&stats["totals"]["cost_llm"], 1.0), "{}", stats["totals"]);
    assert!(close(&stats["by_assistant"][0]["cost"], 2.0), "{}", stats["by_assistant"]);
    let bucketed: f64 = stats["per_bucket"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|b| b["cost"].as_f64())
        .sum();
    assert!((bucketed - 2.0).abs() < 1e-9, "the buckets held {bucketed}");
    // Every call is still a call: only its amount stays out of a sum it has no place in.
    assert_eq!(stats["totals"]["calls"], 5);

    assert_eq!(
        stats["cost_other"],
        json!([
            { "currency": "EUR", "calls": 2, "cost": 3.0 },
            { "currency": "credits", "calls": 1, "cost": 1000.0 },
        ])
    );
}

/// An amount whose unit nobody wrote down is in no sum — not the dollar one, and not one
/// of its own, since two of them need not be the same unit. It is counted, so it is seen.
#[tokio::test]
async fn an_amount_with_no_unit_is_counted_and_never_summed() {
    let s = served(|db| {
        let org = db.create_org("unsaid").unwrap();
        db.upsert_call(&priced(org, "a", 4.0, None)).unwrap();
        db.upsert_call(&priced(org, "b", 6.0, None)).unwrap();
    })
    .await;

    let stats = s.get("/api/stats?org=1&window=1d").await;
    assert!(stats["totals"]["cost"].is_null(), "{}", stats["totals"]);
    assert_eq!(stats["cost_other"], json!([{ "currency": null, "calls": 2, "cost": null }]));

    let compared = s.get("/api/compare?window=1d").await;
    let org = &compared["orgs"][0];
    assert!(org["cost"].is_null() && org["cost_per_minute"].is_null(), "{org}");
    assert_eq!(org["priced_calls"], 0);
    assert!(org["cost_other"][0]["cost"].is_null(), "{org}");
    assert!(org["cost_other"][0]["cost_per_minute"].is_null(), "{org}");
    assert_eq!(org["cost_other"][0]["calls"], 2);
}

/// The ordinary case says nothing extra.
#[tokio::test]
async fn an_org_priced_only_in_dollars_lists_no_other_unit() {
    let s = served(|db| {
        let org = db.create_org("plain").unwrap();
        db.upsert_call(&priced(org, "a", 0.5, Some("USD"))).unwrap();
    })
    .await;

    assert_eq!(s.get("/api/stats?org=1&window=1d").await["cost_other"], json!([]));
    assert_eq!(s.get("/api/compare?window=1d").await["orgs"][0]["cost_other"], json!([]));
}

/// A row is one call, so its amount is shown as given, with its unit.
#[tokio::test]
async fn a_call_row_carries_the_unit_of_its_cost() {
    let s = served(|db| {
        let org = db.create_org("mixed").unwrap();
        db.upsert_call(&priced(org, "eur-1", 1.0, Some("EUR"))).unwrap();
    })
    .await;

    let rows = s.get("/api/calls?org=1&window=1d").await;
    assert_eq!(rows[0]["cost"], 1.0);
    assert_eq!(rows[0]["cost_currency"], "EUR");
    assert_eq!(s.get("/api/calls/eur-1?org=1").await["cost_currency"], "EUR");
}

// --- across orgs: each unit keeps to itself ----------------------------------------------

/// One org in dollars and one in euros, compared: each has its own rate in its own unit,
/// and the euro org has no dollar figure to be ranked by.
#[tokio::test]
async fn an_org_in_another_unit_has_no_dollar_figure_to_compare() {
    let s = served(|db| {
        let usd = db.create_org("dollars").unwrap();
        let eur = db.create_org_as("euros", "file").unwrap();
        db.upsert_call(&priced(usd, "u-1", 0.30, Some("USD"))).unwrap();
        db.upsert_call(&priced(eur, "e-1", 0.50, Some("EUR"))).unwrap();
        db.upsert_call(&priced(eur, "e-2", 0.70, Some("EUR"))).unwrap();
    })
    .await;

    let body = s.get("/api/compare?window=1d").await;
    let org = |name: &str| {
        body["orgs"].as_array().unwrap().iter().find(|o| o["name"] == name).unwrap().clone()
    };

    let usd = org("dollars");
    assert!(close(&usd["cost"], 0.30) && close(&usd["cost_per_minute"], 0.30), "{usd}");
    assert_eq!(usd["cost_other"], json!([]));

    let eur = org("euros");
    assert!(eur["cost"].is_null(), "a euro is not a dollar: {eur}");
    assert!(eur["cost_per_minute"].is_null(), "{eur}");
    assert_eq!(eur["priced_calls"], 0);
    let other = &eur["cost_other"];
    assert_eq!(other.as_array().unwrap().len(), 1, "{eur}");
    assert_eq!(other[0]["currency"], "EUR");
    assert!(close(&other[0]["cost"], 1.20), "{eur}");
    assert!(close(&other[0]["cost_per_minute"], 0.60), "{eur}");
    assert_eq!(other[0]["priced_calls"], 2);
    assert_eq!(eur["calls"], 2);
}

// --- where the unit comes from -----------------------------------------------------------

/// `cost` in a call record has always been US dollars, so a record that gives an amount
/// and no unit is in dollars and the row says so. A record with no amount has no unit.
#[test]
fn a_record_with_a_cost_and_no_unit_is_in_the_formats_own_unit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("graphify.db");
    let mut db = Db::open(&path).unwrap();
    let lines = [
        record(json!({ "id": "whole", "cost": 0.42 })),
        record(json!({ "id": "part", "cost_llm": 0.10 })),
        record(json!({ "id": "free" })),
        record(json!({ "id": "euro", "cost": 0.42, "cost_currency": "EUR" })),
        record(json!({ "id": "credit", "cost": 12, "cost_currency": "credits" })),
    ];
    import::run_values(&mut db, "o", &lines, true).unwrap();

    assert_eq!(unit_of(&path, "whole").as_deref(), Some("USD"));
    assert_eq!(unit_of(&path, "part").as_deref(), Some("USD"));
    assert_eq!(unit_of(&path, "free"), None, "a unit with no amount is the unit of nothing");
    assert_eq!(unit_of(&path, "euro").as_deref(), Some("EUR"));
    assert_eq!(unit_of(&path, "credit").as_deref(), Some("credits"));
}

/// Three spellings of one currency are three units that never add up. One shape is taken.
#[test]
fn a_unit_that_is_not_a_code_is_refused_by_name() {
    for bad in ["usd", "$", "US dollars", "Eur", "EURO", "Credits", ""] {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Db::open(dir.path().join("graphify.db")).unwrap();
        let line = record(json!({ "cost": 1.0, "cost_currency": bad }));

        let err = import::run_values(&mut db, "o", &[line], true).unwrap_err();
        let said = format!("{err:#}");
        assert!(said.contains("cost_currency"), "{bad:?} was answered with: {said}");
    }
}

/// What goes out comes back in the same unit: an export is a file `import` reads.
#[test]
fn an_export_keeps_the_unit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("graphify.db");
    let mut db = Db::open(&path).unwrap();
    let lines = [
        record(json!({ "id": "euro", "cost": 0.42, "cost_currency": "EUR" })),
        record(json!({ "id": "plain", "cost": 0.10 })),
        record(json!({ "id": "free" })),
    ];
    import::run_values(&mut db, "o", &lines, true).unwrap();

    let mut out = Vec::new();
    export::run(&db, "o", &mut out).unwrap();
    let written: Vec<Value> = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let line = |id: &str| written.iter().find(|l| l["id"] == id).unwrap();

    assert_eq!(line("euro")["cost_currency"], "EUR");
    assert_eq!(line("plain")["cost_currency"], "USD");
    assert!(line("free").get("cost_currency").is_none());
}

/// The first provider bills in dollars and its call object does not say so; the row does.
#[test]
fn a_pulled_call_with_a_cost_is_in_dollars_and_one_without_has_no_unit() {
    let tools = HashSet::new();
    let (billed, _) =
        graphify::extract::extract(&json!({ "id": "a", "cost": 0.2 }), 1, &tools).unwrap();
    let (unbilled, _) = graphify::extract::extract(&json!({ "id": "b" }), 1, &tools).unwrap();

    assert_eq!(billed.cost_currency.as_deref(), Some("USD"));
    assert_eq!(unbilled.cost_currency, None);
}

/// The rows already in a database were written when `cost` could only mean dollars.
#[test]
fn a_database_from_before_the_column_has_its_costs_in_dollars() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("graphify.db");
    let old = Connection::open(&path).unwrap();
    for sql in [
        include_str!("../migrations/0001_init.sql"),
        include_str!("../migrations/0002_global_secrets.sql"),
        include_str!("../migrations/0003_jobs_org.sql"),
        include_str!("../migrations/0004_jobs_note.sql"),
        include_str!("../migrations/0005_call_org_key.sql"),
        include_str!("../migrations/0006_cost_platform.sql"),
    ] {
        old.execute_batch(sql).unwrap();
    }
    old.execute_batch(
        "PRAGMA user_version = 6;
         INSERT INTO orgs (id, name) VALUES (1, 'acme');
         INSERT INTO calls (id, org_id, cost, cost_llm)
           VALUES ('whole', 1, 0.25, NULL), ('part', 1, NULL, 0.05), ('free', 1, NULL, NULL);",
    )
    .unwrap();
    drop(old);

    Db::open(&path).unwrap();

    assert_eq!(unit_of(&path, "whole").as_deref(), Some("USD"));
    assert_eq!(unit_of(&path, "part").as_deref(), Some("USD"));
    assert_eq!(unit_of(&path, "free"), None);
}

/// Whichever source a record came from, it is stored through one door, and the door does
/// not let an amount in without a unit — nor part of a batch in beside the one refused.
#[test]
fn a_cost_with_no_unit_is_refused_at_the_door_and_nothing_is_written() {
    use graphify::source::Record;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("graphify.db");
    let mut db = Db::open(&path).unwrap();
    let org = db.create_org("o").unwrap();
    let batch = |unit: Option<&str>| {
        vec![
            Record { call: priced(org, "good", 1.0, Some("USD")), tools: Vec::new() },
            Record { call: priced(org, "bad", 1.0, unit), tools: Vec::new() },
        ]
    };

    for unit in [None, Some("usd"), Some("dollars")] {
        let err = graphify::sync::store(&mut db, batch(unit)).unwrap_err();
        assert!(format!("{err:#}").contains("call bad"), "{unit:?}: {err:#}");
        let stored: i64 = Connection::open(&path)
            .unwrap()
            .query_row("SELECT count(*) FROM calls", [], |r| r.get(0))
            .unwrap();
        assert_eq!(stored, 0, "{unit:?} left rows behind");
    }
    graphify::sync::store(&mut db, batch(Some("credits"))).unwrap();
}
