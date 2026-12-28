//! S-173: what each turn waited on, as the API hands it to the waterfall. A turn says what
//! its source said about it and nothing else: a component the source did not report is
//! `null`, a call with no per-turn data is `null` and not `[]`, and nothing is added up.

use graphify::db::{Call, Db};
use graphify::extract::extract;
use graphify::latency::{self, Turn};
use graphify::source::Field;
use graphify::sources::{self, Kind};
use graphify::{import, queries};
use serde_json::{json, Value};
use std::collections::HashSet;
use tempfile::TempDir;

const PULLED: &str = include_str!("fixtures/call_ended_transfer.json");

fn db() -> (TempDir, Db) {
    let dir = TempDir::new().unwrap();
    let db = Db::open(dir.path().join("graphify.db")).unwrap();
    (dir, db)
}

/// The detail of one call, as JSON: what `GET /api/calls/{id}` answers with.
fn served(db: &Db, org: i64, id: &str) -> Value {
    serde_json::to_value(queries::call(db, org, id).unwrap().unwrap()).unwrap()
}

fn total(ms: f64) -> Value {
    json!({ "turn_ms": ms, "transcriber_ms": null, "endpointing_ms": null, "model_ms": null, "voice_ms": null })
}

/// A file's list is the turns, in the order it was sent, each with its total and with
/// every component `null`: the format has no key for one, so none is drawn.
#[test]
fn an_imported_list_is_one_total_per_turn_and_no_component() {
    let (_dir, mut db) = db();
    let record = json!({ "id": "a", "created_at": graphify::now(), "turn_latencies_ms": [900, 700.5, 1500] });
    import::run(&mut db, "o", &record.to_string(), true).unwrap();

    let call = served(&db, 1, "a");

    assert_eq!(call["turn_latency"], json!([total(900.0), total(700.5), total(1500.0)]));
}

/// No list is `null`. An empty list is a list. Neither is the other, and neither is a 0.
#[test]
fn a_call_with_no_per_turn_latency_is_null_and_an_empty_list_is_empty() {
    let (_dir, mut db) = db();
    let records = [
        json!({ "id": "none", "created_at": graphify::now() }),
        json!({ "id": "empty", "created_at": graphify::now(), "turn_latencies_ms": [] }),
    ];
    let text = records.iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
    import::run(&mut db, "o", &text, true).unwrap();

    assert_eq!(served(&db, 1, "none")["turn_latency"], Value::Null);
    assert_eq!(served(&db, 1, "empty")["turn_latency"], json!([]));
}

/// A pulled call's per-turn objects come out in the normalised shape, as the provider
/// reported them: the fixture's second turn says its model and voice took 0 ms, and that
/// is a 0 the provider wrote, not one made here.
#[test]
fn a_pulled_calls_components_are_served_per_turn() {
    let (_dir, db) = db();
    let org = db.create_org("pulled").unwrap();
    let raw: Value = serde_json::from_str(PULLED).unwrap();
    let (call, _) = extract(&raw, org, &HashSet::new()).unwrap();
    let id = call.id.clone();
    db.upsert_call(&call).unwrap();

    let served = served(&db, org, &id);

    assert_eq!(
        served["turn_latency"],
        json!([
            { "turn_ms": 6030.0, "transcriber_ms": 2786.0, "endpointing_ms": 205.0, "model_ms": 1704.0, "voice_ms": 1292.0 },
            { "turn_ms": 3077.0, "transcriber_ms": 2313.0, "endpointing_ms": 0.0, "model_ms": 0.0, "voice_ms": 0.0 }
        ])
    );
}

/// What a turn does not carry is `null` on that turn — not 0, and not the other turns'
/// problem. Anything that is not the array of objects the connector writes is not read.
#[test]
fn a_key_a_turn_does_not_carry_is_null_on_that_turn() {
    let kind = sources::kind("vapi").unwrap();
    let stored = r#"[{"turnLatency": 1200, "modelLatency": 400}, {"voiceLatency": "fast"}, {}]"#;

    let turns = latency::turns(Some(kind), None, Some(stored)).unwrap();

    assert_eq!(
        turns,
        vec![
            Turn { turn_ms: Some(1200.0), model_ms: Some(400.0), ..Turn::default() },
            Turn::default(),
            Turn::default(),
        ]
    );
    for not_it in ["not json", "{}", "[1, 2]", r#"[{"turnLatency": 1}, 7]"#] {
        assert_eq!(latency::turns(Some(kind), None, Some(not_it)), None, "{not_it}");
    }
}

fn reader(_: &str) -> Option<Vec<Turn>> {
    Some(vec![Turn {
        turn_ms: Some(1000.0),
        transcriber_ms: Some(100.0),
        endpointing_ms: Some(200.0),
        model_ms: Some(300.0),
        voice_ms: Some(400.0),
    }])
}

fn made_up(reports: &'static [Field]) -> Kind {
    Kind { provider: "made-up", secrets: &[], reports, catalog: false, proven: false, per_turn: Some(reader), env: &[] }
}

/// The declaration decides (S-108). A component whose column the source does not declare
/// is not passed on even when its reader hands one over; a per-turn column the source
/// does not declare is not read at all; and a source nobody knows reports nothing.
#[test]
fn nothing_a_source_does_not_declare_is_served() {
    let some = made_up(&[Field::TurnLatencies, Field::LatModelAvgMs]);
    assert_eq!(
        latency::turns(Some(&some), None, Some("[]")),
        Some(vec![Turn { turn_ms: Some(1000.0), model_ms: Some(300.0), ..Turn::default() }])
    );

    let neither = made_up(&[Field::LatModelAvgMs, Field::Turns]);
    assert_eq!(latency::turns(Some(&neither), Some("[900]"), Some("[]")), None);

    let list_only = made_up(&[Field::TurnLatenciesMs]);
    assert_eq!(
        latency::turns(Some(&list_only), Some("[900]"), Some("[]")),
        Some(vec![Turn { turn_ms: Some(900.0), ..Turn::default() }])
    );
    assert_eq!(latency::turns(Some(&list_only), None, Some("[]")), None);

    assert_eq!(latency::turns(None, Some("[900]"), Some("[]")), None);
}

/// A stored list with something in it that is not a number is not a list of latencies.
#[test]
fn a_list_that_is_not_numbers_is_not_read() {
    let file = sources::kind("file").unwrap();
    for not_it in ["not json", "{}", r#"[900, "slow"]"#, "[900, null]"] {
        assert_eq!(latency::turns(Some(file), Some(not_it), None), None, "{not_it}");
    }
}

/// A call stored under a provider this build does not know is still served; it has no
/// per-turn latency, because nobody declared any.
#[test]
fn a_call_of_an_unknown_source_is_served_without_one() {
    let (_dir, db) = db();
    let org = db.create_org_as("pigeons", "carrier-pigeon").unwrap();
    db.upsert_call(&Call {
        id: "p".into(),
        org_id: org,
        turn_latencies_ms: Some("[900]".into()),
        ..Call::default()
    })
    .unwrap();

    assert_eq!(served(&db, org, "p")["turn_latency"], Value::Null);
}
