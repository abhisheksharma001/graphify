//! S-163: `graphify demo`. A dataset that says it is made up, leaves out what it does not
//! know rather than zeroing it, reaches nothing, and never lands among real calls.

use assert_cmd::Command;
use chrono::{DateTime, Duration, Utc};
use graphify::db::{Call, Db};
use graphify::{demo, import};
use rusqlite::Connection;
use serde_json::Value;
use std::path::PathBuf;
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    path: PathBuf,
    db: Db,
}

fn fixture() -> Fixture {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("graphify.db");
    let db = Db::open(&path).unwrap();
    Fixture { _dir: dir, path, db }
}

fn count(path: &PathBuf, sql: &str) -> i64 {
    Connection::open(path).unwrap().query_row(sql, [], |r| r.get(0)).unwrap()
}

fn text<'a>(record: &'a Value, key: &str) -> Option<&'a str> {
    record.get(key).and_then(Value::as_str)
}

// ---------------------------------------------------------------------------
// It says what it is.
// ---------------------------------------------------------------------------

/// Four labels on every call, because any one of them can be the only thing on screen:
/// the id in the table, the assistant on a chart, the summary and the structured data in
/// the drawer.
#[test]
fn every_call_says_it_is_synthetic() {
    let calls = demo::dataset(Utc::now());
    assert_eq!(calls.len(), demo::CALLS);
    for call in &calls {
        let id = text(call, "id").unwrap();
        assert!(id.starts_with(demo::ID_PREFIX), "{id} is not marked synthetic");
        assert!(text(call, "assistant_id").unwrap().starts_with("synthetic-"), "{id}");
        assert!(text(call, "summary").unwrap().starts_with("Synthetic call"), "{id}");
        assert_eq!(call["structured"]["synthetic"], Value::Bool(true), "{id}");
        // No URL at all: a made-up recording link is a link to something.
        assert!(call.get("recording_url").is_none(), "{id} carries a recording URL");
    }
}

#[test]
fn the_command_says_so_too() {
    let dir = TempDir::new().unwrap();
    let output = Command::cargo_bin("graphify")
        .unwrap()
        .env("GRAPHIFY_DB", dir.path().join("graphify.db"))
        .arg("demo")
        .assert()
        .success();
    let stdout = String::from_utf8_lossy(&output.get_output().stdout).to_string();
    assert!(stdout.contains("created org demo (file)"), "{stdout}");
    assert!(stdout.contains("imported 240, 240 total, purged 0"), "{stdout}");
    assert!(stdout.contains("synthetic"), "{stdout}");
    assert!(stdout.contains("no real person"), "{stdout}");
}

// ---------------------------------------------------------------------------
// Missing is NULL, never 0.
// ---------------------------------------------------------------------------

/// The keys the demo leaves out of some calls on purpose. For each: at least one call
/// carries it and at least one does not — otherwise it is not demonstrating anything.
const SOMETIMES: [&str; 9] = [
    "cost",
    "cost_llm",
    "llm_prompt_tokens",
    "turn_latencies_ms",
    "tool_calls",
    "transferred",
    "success_eval",
    "ended_reason",
    "call_type",
];

#[test]
fn what_the_demo_does_not_know_it_leaves_out() {
    let calls = demo::dataset(Utc::now());
    for key in SOMETIMES {
        let with = calls.iter().filter(|c| c.get(key).is_some()).count();
        assert!(with > 0, "no demo call carries {key}");
        assert!(with < calls.len(), "every demo call carries {key}");
    }
}

/// And what it leaves out it does not write as a zero, a null or an empty string
/// instead. Every number in every record is a positive one; the only zero the demo may
/// state is "this call made no tool calls", which is an empty list and a fact.
#[test]
fn no_number_in_the_demo_is_a_zero_standing_in_for_nothing() {
    for call in demo::dataset(Utc::now()) {
        let id = text(&call, "id").unwrap().to_string();
        for (key, value) in call.as_object().unwrap() {
            assert!(!value.is_null(), "{id}.{key} is null; leave the key out");
            assert_ne!(value.as_str(), Some(""), "{id}.{key} is an empty string");
            if let Some(n) = value.as_f64() {
                assert!(n > 0.0, "{id}.{key} is {n}");
            }
            if key == "turn_latencies_ms" {
                let list = value.as_array().unwrap();
                assert!(!list.is_empty(), "{id} has an empty latency list");
                assert!(list.iter().all(|ms| ms.as_f64().unwrap() > 0.0), "{id}.{key}");
            }
        }
        // The parts are the total, to the hundredth of a cent.
        if let Some(total) = call.get("cost").and_then(Value::as_f64) {
            let parts: f64 = ["cost_stt", "cost_llm", "cost_tts", "cost_platform", "cost_transport"]
                .iter()
                .map(|k| call[*k].as_f64().unwrap())
                .sum();
            assert!((parts - total).abs() < 1e-9, "{id}: parts {parts} != cost {total}");
        }
    }
}

/// Through the import and into the table: the calls that did not report a value hold
/// NULL in its column, and no column holds a 0 that nobody stated.
#[test]
fn the_stored_demo_has_nulls_where_nothing_was_reported_and_no_zeros() {
    let mut f = fixture();
    demo::run(&mut f.db, Utc::now()).unwrap();

    for column in [
        "cost",
        "cost_stt",
        "llm_prompt_tokens",
        "lat_turn_avg_ms",
        "lat_turn_p95_ms",
        "turns",
        "tool_calls",
        "tool_failures",
        "transferred",
        "success_eval",
        "ended_reason",
        "ended_group",
    ] {
        let nulls = count(&f.path, &format!("SELECT count(*) FROM calls WHERE {column} IS NULL"));
        assert!(nulls > 0, "every demo call has a {column}; none shows a missing one");
        assert!(nulls < demo::CALLS as i64, "no demo call has a {column}");
    }
    for column in ["cost", "cost_stt", "cost_llm", "cost_tts", "cost_transport",
        "duration_s", "llm_prompt_tokens", "llm_completion_tokens", "tts_characters", "turns",
        "lat_turn_avg_ms", "lat_turn_p50_ms", "lat_turn_p95_ms"]
    {
        let zeros = count(&f.path, &format!("SELECT count(*) FROM calls WHERE {column} = 0"));
        assert_eq!(zeros, 0, "{zeros} demo calls store {column} = 0");
    }
    // The one zero that is a statement: a call that reported an empty list of tool calls.
    assert!(count(&f.path, "SELECT count(*) FROM calls WHERE tool_calls = 0") > 0);
    // Nothing the demo never mentions was invented on the way in.
    // `slim` is not in this list since S-110: it is the call's timeline, built from the
    // turns and tool calls the record itself carries, so it holds nothing the demo did
    // not say. What is held instead: where it is set, it is the v2 shape and nothing else.
    assert_eq!(
        count(&f.path, "SELECT count(*) FROM calls WHERE slim IS NOT NULL AND slim NOT LIKE '{\"v\":2,\"timeline\":%'"),
        0
    );
    for column in ["recording_url", "cost_analysis", "llm_cached_tokens", "assistant_version"] {
        let set = count(&f.path, &format!("SELECT count(*) FROM calls WHERE {column} IS NOT NULL"));
        assert_eq!(set, 0, "{column} was filled for {set} demo calls");
    }
}

// ---------------------------------------------------------------------------
// It lands whole, in its own org, and stays there.
// ---------------------------------------------------------------------------

#[test]
fn the_demo_lands_in_a_file_org_of_its_own_and_survives_retention() {
    let mut f = fixture();
    let report = demo::run(&mut f.db, Utc::now()).unwrap();

    assert!(report.import.created);
    assert_eq!(report.import.imported, demo::CALLS);
    assert_eq!(report.import.total, demo::CALLS as i64);
    // Dated inside the retention window, so the import that wrote them purged none.
    assert_eq!(report.import.purged, 0);

    let org = f.db.org_by_name(demo::ORG).unwrap().unwrap();
    assert_eq!(org.provider.as_deref(), Some("file"));
    assert_eq!(count(&f.path, "SELECT count(*) FROM calls"), demo::CALLS as i64);
    assert!(count(&f.path, "SELECT count(*) FROM tool_calls") > 0);
    assert_eq!(
        count(&f.path, "SELECT count(*) FROM calls WHERE id NOT LIKE 'synthetic-%'"),
        0
    );
    // Free, and silent: no model was asked anything and no secret was stored.
    assert_eq!(count(&f.path, "SELECT count(*) FROM jobs"), 0);
    assert_eq!(count(&f.path, "SELECT count(*) FROM secrets"), 0);
}

#[test]
fn the_demo_is_spread_over_days_and_none_of_it_is_in_the_future() {
    let now = Utc::now();
    let calls = demo::dataset(now);
    let at = |c: &Value| DateTime::parse_from_rfc3339(text(c, "created_at").unwrap()).unwrap();

    let newest = at(&calls[0]).with_timezone(&Utc);
    let oldest = at(calls.last().unwrap()).with_timezone(&Utc);
    assert!(newest < now, "the newest demo call is dated {newest}, after now");
    assert!(now - oldest > Duration::days(10), "the demo spans less than ten days");
    assert!(now - oldest < Duration::days(13), "the demo reaches back past retention's reach");
    for pair in calls.windows(2) {
        assert!(at(&pair[0]) > at(&pair[1]), "the demo is not newest first");
    }
    for call in &calls {
        let ended = DateTime::parse_from_rfc3339(text(call, "ended_at").unwrap()).unwrap();
        assert!(ended.with_timezone(&Utc) < now, "a demo call ends after now");
    }
}

/// Same clock, same calls: a screenshot of the demo is reproducible, and running it twice
/// replaces the rows rather than adding to them.
#[test]
fn the_demo_is_the_same_demo_every_time() {
    let now = Utc::now();
    assert_eq!(demo::dataset(now), demo::dataset(now));

    let mut f = fixture();
    demo::run(&mut f.db, now - Duration::days(1)).unwrap();
    let again = demo::run(&mut f.db, now).unwrap();
    assert!(!again.import.created);
    assert_eq!(again.import.total, demo::CALLS as i64);
    assert_eq!(count(&f.path, "SELECT count(*) FROM orgs"), 1);
}

/// Every record is one the import accepts on its own terms — the demo has no private way
/// of writing a row.
#[test]
fn every_demo_record_is_a_valid_call_record() {
    for (n, call) in demo::dataset(Utc::now()).iter().enumerate() {
        import::record(call, 1).unwrap_or_else(|e| panic!("demo record {}: {e:#}", n + 1));
    }
}

// ---------------------------------------------------------------------------
// It never lands among real calls.
// ---------------------------------------------------------------------------

#[test]
fn an_org_called_demo_that_holds_other_calls_is_left_alone() {
    let mut f = fixture();
    let real = format!(
        r#"{{"id": "real-1", "created_at": "{}", "cost": 0.42}}"#,
        graphify::now()
    );
    import::run(&mut f.db, demo::ORG, &real, true).unwrap();

    let said = format!("{:#}", demo::run(&mut f.db, Utc::now()).unwrap_err());
    assert!(said.contains("did not make"), "{said}");
    assert!(said.contains("nothing was written"), "{said}");
    assert_eq!(count(&f.path, "SELECT count(*) FROM calls"), 1);
    assert_eq!(count(&f.path, "SELECT count(*) FROM calls WHERE id = 'real-1'"), 1);
}

/// An org called `demo` that pulls from a provider is not a `file` org, and the import's
/// own refusal covers it: nothing is written and the org keeps its provider.
#[test]
fn an_org_called_demo_that_is_not_a_file_org_is_left_alone() {
    let mut f = fixture();
    f.db.create_org(demo::ORG).unwrap();

    let said = format!("{:#}", demo::run(&mut f.db, Utc::now()).unwrap_err());
    assert!(said.contains("vapi org"), "{said}");
    assert_eq!(count(&f.path, "SELECT count(*) FROM calls"), 0);
}

/// A synthetic id that some other org already holds does not stop the demo, and does not
/// touch that org's call: since S-104 a call id belongs to its org.
#[test]
fn a_synthetic_id_another_org_holds_is_left_alone_and_the_demo_lands_beside_it() {
    let mut f = fixture();
    let org = f.db.create_org_as("elsewhere", "file").unwrap();
    let id = format!("{}0007", demo::ID_PREFIX);
    f.db.upsert_call(&Call {
        id: id.clone(),
        org_id: org,
        created_at: Some(graphify::now()),
        ..Call::default()
    })
    .unwrap();

    demo::run(&mut f.db, Utc::now()).unwrap();
    assert_eq!(count(&f.path, "SELECT count(*) FROM orgs"), 2);
    assert_eq!(count(&f.path, "SELECT count(*) FROM calls"), demo::CALLS as i64 + 1);
    // The other org's row is still the bare one written above: nothing of the demo's.
    assert_eq!(
        count(&f.path, &format!("SELECT count(*) FROM calls WHERE id = '{id}' AND org_id = {org} AND transcript IS NULL AND cost IS NULL")),
        1
    );
}
