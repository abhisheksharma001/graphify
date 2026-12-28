//! S-130: a CSV is a file of calls once somebody has said which column is which. What the
//! map may say, what a cell may hold, and what is never worked out on anybody's behalf.

use graphify::csv::{self, kind, mapping, records};
use graphify::db::Db;
use graphify::import;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::path::PathBuf;
use tempfile::TempDir;

struct Fixture {
    dir: TempDir,
    path: PathBuf,
    db: Db,
}

fn fixture() -> Fixture {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("graphify.db");
    let db = Db::open(&path).unwrap();
    Fixture { dir, path, db }
}

impl Fixture {
    fn count(&self, sql: &str) -> i64 {
        Connection::open(&self.path).unwrap().query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn text(&self, sql: &str) -> Option<String> {
        Connection::open(&self.path).unwrap().query_row(sql, [], |r| r.get(0)).unwrap()
    }
}

/// Dates come off the clock (S-100): a literal that is recent today is purged next month.
fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// A map over the columns an export from somebody's dashboard might have.
fn map() -> String {
    json!({
        "Call ID": "id",
        "Started (ms)": { "key": "created_at", "transform": "epoch_ms" },
        "Seconds": "duration_s",
        "Price (cents)": { "key": "cost", "transform": "cents" },
        "Handed off": { "key": "transferred", "transform": "bool" },
        "Why it ended": "ended_reason",
        "Transcript": "transcript",
        "Prompt tokens": "llm_prompt_tokens"
    })
    .to_string()
}

const HEADER: &str =
    "Call ID,Started (ms),Seconds,Price (cents),Handed off,Why it ended,Transcript,Prompt tokens,Agent email,cost";

fn table(rows: &[String]) -> String {
    format!("{HEADER}\n{}\n", rows.join("\n"))
}

fn row(id: &str) -> String {
    format!(
        "{id},{},92.5,42,Yes,caller_hung_up,\"AI: Hello, how can I help?\nUser: I need to speak to a person.\",1200,ann@example.test,999",
        now_ms()
    )
}

fn one(csv: &str, map: &Value) -> Value {
    let (mut values, _) = records(csv, &mapping(&map.to_string()).unwrap()).unwrap();
    assert_eq!(values.len(), 1);
    values.remove(0)
}

const ID_AND_DATE: &str = r#""id": "id", "at": "created_at""#;

/// A map of `id` and `at`, plus whatever else a test is about.
fn with(extra: &str) -> Value {
    let comma = if extra.is_empty() { "" } else { "," };
    serde_json::from_str(&format!("{{ {ID_AND_DATE}{comma} {extra} }}")).unwrap()
}

#[test]
fn a_csv_with_a_map_lands_as_rows() {
    let mut f = fixture();

    let report = csv::run(&mut f.db, "sheet", &table(&[row("c-1"), row("c-2")]), &map(), true).unwrap();

    assert_eq!(
        report.to_string(),
        "not in the map, not stored: \"Agent email\", \"cost\"\n\
         created org sheet (file)\norg sheet: imported 2, 2 total, purged 0"
    );
    assert_eq!(f.text("SELECT provider FROM orgs").as_deref(), Some("file"));
    assert_eq!(f.count("SELECT count(*) FROM calls WHERE transferred = 1"), 2);
    assert_eq!(f.count("SELECT count(*) FROM calls WHERE duration_s = 92.5 AND cost = 0.42"), 2);
    assert_eq!(f.count("SELECT llm_prompt_tokens FROM calls WHERE id = 'c-1'"), 1200);
    assert_eq!(f.text("SELECT ended_group FROM calls WHERE id = 'c-1'").as_deref(), Some("other"));
    assert_eq!(
        f.text("SELECT transcript FROM calls WHERE id = 'c-1'").as_deref(),
        Some("AI: Hello, how can I help?\nUser: I need to speak to a person.")
    );
    assert_eq!(f.count("SELECT count(*) FROM jobs"), 0, "a CSV import started a job");
}

/// The Must-not. The file has a column spelled exactly `cost` and the map does not name
/// it: it is reported and it is not stored. The mapped `Price (cents)` is what lands.
/// Nothing in the row is found by looking for a header that resembles a key.
#[test]
fn a_column_the_map_does_not_name_is_reported_and_never_guessed() {
    let mut f = fixture();
    let only = json!({ "Call ID": "id", "Started (ms)": { "key": "created_at", "transform": "epoch_ms" } });

    let report = csv::run(&mut f.db, "o", &table(&[row("c-1")]), &only.to_string(), true).unwrap();

    assert_eq!(
        report.unmapped,
        ["Seconds", "Price (cents)", "Handed off", "Why it ended", "Transcript", "Prompt tokens", "Agent email", "cost"]
    );
    for column in ["cost", "duration_s", "transferred", "ended_reason", "transcript", "llm_prompt_tokens"] {
        assert_eq!(
            f.count(&format!("SELECT count(*) FROM calls WHERE {column} IS NOT NULL")),
            0,
            "{column} was filled from a column the map never named"
        );
    }
    let dump = Connection::open(&f.path)
        .unwrap()
        .query_row("SELECT group_concat(quote(c.id) || quote(c.summary) || quote(c.slim) || quote(c.structured)) FROM calls c", [], |r| r.get::<_, String>(0))
        .unwrap();
    assert!(!dump.contains("ann@example.test"), "an unmapped column was stored: {dump}");
}

/// A header is matched byte for byte. `call id` is not `Call ID`, and the map is refused
/// rather than helped.
#[test]
fn a_header_is_matched_exactly() {
    let near = json!({ "call id": "id", "Started (ms)": "created_at" });
    let err = records(&table(&[row("c-1")]), &mapping(&near.to_string()).unwrap()).unwrap_err();
    let said = format!("{err:#}");
    assert!(said.contains("\"call id\"") && said.contains("does not have"), "was: {said}");
}

/// Must-never #5 for this path: an empty cell is not reported, whatever its key holds.
#[test]
fn an_empty_cell_is_null_and_never_zero() {
    let mut f = fixture();
    let blank = format!("c-1,{},,,,,,,,", now_ms());
    let spaces = format!("c-2,{},  ,  ,  ,  ,  ,  ,,", now_ms());

    csv::run(&mut f.db, "o", &table(&[blank, spaces]), &map(), true).unwrap();

    for column in ["duration_s", "cost", "transferred", "ended_reason", "ended_group", "transcript", "llm_prompt_tokens"] {
        assert_eq!(
            f.count(&format!("SELECT count(*) FROM calls WHERE {column} IS NULL")),
            2,
            "an empty cell landed in {column} as something"
        );
    }
}

#[test]
fn the_three_time_transforms_all_arrive_as_utc_milliseconds() {
    let csv = "id,at,start,end\na,1798365600,1798365600500,\"Sun, 27 Dec 2026 10:01:30 +0530\"\n";
    let mut map = with(
        r#""start": {"key": "started_at", "transform": "epoch_ms"},
           "end": {"key": "ended_at", "transform": "rfc2822"}"#,
    );
    map["at"] = json!({ "key": "created_at", "transform": "epoch_s" });

    let rec = one(csv, &map);

    assert_eq!(rec["created_at"], "2026-12-27T10:00:00.000Z");
    assert_eq!(rec["started_at"], "2026-12-27T10:00:00.500Z");
    assert_eq!(rec["ended_at"], "2026-12-27T04:31:30.000Z");
}

/// An instant with no transform is RFC 3339 or it is refused — by the import, which is the
/// one place that rule is written.
#[test]
fn an_instant_with_no_transform_is_rfc_3339_or_nothing() {
    let mut f = fixture();
    let map = with(r#""x": "summary""#).to_string();

    let err = csv::run(&mut f.db, "o", "id,at,x\na,1798365600,hi\n", &map, true).unwrap_err();

    assert!(format!("{err:#}").contains("not an RFC 3339 instant"), "was: {err:#}");
    assert_eq!(f.count("SELECT count(*) FROM orgs"), 0);
}

/// The unit is the map's to state, and stating it wrongly is refused rather than stored
/// as a date retention would never reach.
#[test]
fn seconds_read_as_milliseconds_and_the_reverse_are_refused() {
    let as_s = json!({ "id": "id", "at": { "key": "created_at", "transform": "epoch_s" } }).to_string();
    let as_ms = as_s.replace("epoch_s", "epoch_ms");
    for (map, cell, says) in [
        (&as_s, "1798365600500", "epoch_ms"),
        (&as_ms, "1798365600", "epoch_s"),
        (&as_s, "-5", "not seconds"),
        (&as_s, "yesterday", "not a number"),
    ] {
        let err = records(&format!("id,at\na,{cell}\n"), &mapping(map).unwrap())
            .expect_err(&format!("{cell} was read as a date"));
        let said = format!("{err:#}");
        assert!(said.contains("record 1, column \"at\"") && said.contains(says), "{cell}: {said}");
    }
}

#[test]
fn cents_are_dollars_and_only_when_the_map_says_so() {
    let csv = "id,at,a,b\nx,2026-12-27T10:00:00Z,42,42\n";
    let rec = one(csv, &with(r#""a": {"key": "cost", "transform": "cents"}, "b": "cost_llm""#));
    assert_eq!(rec["cost"], 0.42);
    assert_eq!(rec["cost_llm"], 42.0);
}

#[test]
fn bool_reads_a_closed_list_and_a_flag_without_it_reads_only_true_and_false() {
    let loose = with(r#""f": {"key": "transferred", "transform": "bool"}, "v": {"key": "success_eval", "transform": "bool"}"#);
    for (cell, want) in [("Yes", true), ("n", false), ("1", true), ("0", false), ("TRUE", true), ("f", false)] {
        let rec = one(&format!("id,at,f,v\nx,2026-12-27T10:00:00Z,{cell},{cell}\n"), &loose);
        assert_eq!(rec["transferred"], want, "{cell}");
        assert_eq!(rec["success_eval"], want, "{cell}");
    }
    let err = records("id,at,f,v\nx,2026-12-27T10:00:00Z,n/a,\n", &mapping(&loose.to_string()).unwrap()).unwrap_err();
    assert!(format!("{err:#}").contains("\"n/a\" is not one of"), "was: {err:#}");

    let plain = with(r#""f": "transferred", "v": "success_eval""#);
    let rec = one("id,at,f,v\nx,2026-12-27T10:00:00Z,false,pass\n", &plain);
    assert_eq!((&rec["transferred"], &rec["success_eval"]), (&json!(false), &json!("pass")));
    let err = records("id,at,f,v\nx,2026-12-27T10:00:00Z,yes,\n", &mapping(&plain.to_string()).unwrap()).unwrap_err();
    assert!(format!("{err:#}").contains("bool transform"), "was: {err:#}");
}

/// The keys that hold JSON take it from the cell, and what lands is what a JSON record
/// with the same value would have landed.
#[test]
fn a_cell_under_a_json_key_holds_that_keys_json() {
    let mut f = fixture();
    let map = with(r#""tools": "tool_calls", "lat": "turn_latencies_ms", "data": "structured""#).to_string();
    let csv = format!(
        "id,at,tools,lat,data\nx,{},\"[{{\"\"name\"\":\"\"lookup\"\",\"\"failed\"\":true}}]\",\"[900,700]\",\"{{\"\"intent\"\":\"\"book\"\"}}\"\n",
        graphify::now()
    );

    csv::run(&mut f.db, "o", &csv, &map, true).unwrap();

    assert_eq!(f.count("SELECT tool_failures FROM calls"), 1);
    assert_eq!(f.count("SELECT turns FROM calls"), 2);
    assert_eq!(f.text("SELECT structured FROM calls").as_deref(), Some(r#"{"intent":"book"}"#));
    assert_eq!(f.text("SELECT name FROM tool_calls").as_deref(), Some("lookup"));

    let err = csv::run(&mut f.db, "o", "id,at,tools,lat,data\ny,2026-12-27T10:00:00Z,lookup,,\n", &map, false).unwrap_err();
    assert!(format!("{err:#}").contains("holds JSON"), "was: {err:#}");
}

/// A map is checked whole before the CSV is read, and a refused map writes nothing.
#[test]
fn a_bad_map_is_refused_and_nothing_is_written() {
    let bad: Vec<(Value, &str)> = vec![
        (json!(["id"]), "must be a JSON object"),
        (with(r#""x": "total_cost""#), "not a record key"),
        (with(r#""x": {"key": "cost", "transform": "euros"}"#), "the transforms are epoch_s, epoch_ms, rfc2822, cents, bool"),
        (with(r#""x": {"key": "duration_s", "transform": "cents"}"#), "not a key cents can fill"),
        (with(r#""x": {"key": "cost", "transform": "epoch_s"}"#), "not a key epoch_s can fill"),
        (with(r#""x": {"key": "summary", "transform": "bool"}"#), "not a key bool can fill"),
        (with(r#""x": {"key": "cost", "default": 0}"#), "\"default\""),
        (with(r#""x": {"transform": "cents"}"#), "has no key"),
        (with(r#""x": 3"#), "must be a record key"),
        (with(r#""x": "cost", "y": "cost""#), "one column per key"),
        (json!({ "at": "created_at" }), "no column to id"),
        (json!({ "id": "id" }), "no column to created_at"),
        (with(r#""missing": "summary""#), "which the CSV does not have"),
    ];
    for (map, says) in bad {
        let mut f = fixture();
        let csv = format!("id,at,x,y\na,{},1,2\n", graphify::now());

        let err = csv::run(&mut f.db, "o", &csv, &map.to_string(), true)
            .expect_err(&format!("the map {map} was accepted"));

        let said = format!("{err:#}");
        assert!(said.contains(says), "{map}: wanted {says:?} in: {said}");
        assert_eq!(f.count("SELECT count(*) FROM calls"), 0, "{map} left rows behind");
        assert_eq!(f.count("SELECT count(*) FROM orgs"), 0, "{map} left an org behind");
    }
    assert!(mapping("not json").is_err());
}

/// All or nothing, as for any import: one bad cell in the last row and the good rows
/// before it are not written, nor the org.
#[test]
fn a_csv_with_one_bad_row_changes_nothing() {
    let good = |id: &str| format!("{id},{},1.5,42,yes,done,hi,7", graphify::now());
    let at = graphify::now();
    let bad: Vec<(String, &str)> = vec![
        (format!("b,{at},abc,,,,,"), "record 2, column \"Seconds\": \"abc\" is not a number"),
        (format!("b,{at},,$0.42,,,,"), "record 2, column \"Price\": \"$0.42\" is not a number"),
        (format!("b,{at},\"1,500\",,,,,"), "\"1,500\" is not a number"),
        (format!("b,{at},inf,,,,,"), "\"inf\" is not a number"),
        (format!("b,{at},NaN,,,,,"), "\"NaN\" is not a number"),
        (format!("b,{at},,,maybe,,,"), "record 2, column \"Handed off\""),
        (format!("b,{at},,,,,,1.5"), "\"1.5\" is not a whole number"),
        (format!("b,{at},,,,,"), "record 2 has 7 fields and the header has 8"),
        (format!("b,{at},,,,,,,extra"), "record 2 has 9 fields and the header has 8"),
        (format!(",{at},,,,,,"), "record 2: has no id"),
        ("b,,,,,,,".to_string(), "record 2: has no created_at"),
        (format!("a,{at},,,,,,"), "appears twice"),
        (format!("b,{at},,,,,\"never closed,"), "CSV row 3: a quoted field is never closed"),
        (format!("b,{at},,,,,say \"hi\","), "CSV row 3: a quote inside a field that is not quoted"),
        (format!("b,{at},,,,,\"hi\" there,"), "CSV row 3: a closing quote is followed by more"),
    ];
    let map = json!({
        "id": "id", "at": "created_at", "Seconds": "duration_s",
        "Price": { "key": "cost", "transform": "cents" },
        "Handed off": { "key": "transferred", "transform": "bool" },
        "Why": "ended_reason", "Said": "transcript", "Tokens": "llm_prompt_tokens"
    })
    .to_string();

    for (row, says) in bad {
        let mut f = fixture();
        let csv = format!("id,at,Seconds,Price,Handed off,Why,Said,Tokens\n{}\n{row}\n", good("a"));

        let err = csv::run(&mut f.db, "o", &csv, &map, true)
            .expect_err(&format!("a CSV holding {row:?} was imported"));

        let said = format!("{err:#}");
        assert!(said.contains(says), "{row:?}: wanted {says:?} in: {said}");
        assert_eq!(f.count("SELECT count(*) FROM calls"), 0, "{row:?} left rows behind");
        assert_eq!(f.count("SELECT count(*) FROM orgs"), 0, "{row:?} left an org behind");
    }

    let mut f = fixture();
    for empty in ["", "id,at\n", "\u{feff}id,at\r\n\r\n"] {
        let err = csv::run(&mut f.db, "o", empty, &with("").to_string(), true);
        assert!(err.is_err(), "{empty:?} imported as zero calls");
    }
    assert_eq!(f.count("SELECT count(*) FROM orgs"), 0);
}

#[test]
fn quotes_commas_line_breaks_crlf_and_a_byte_order_mark_are_read_as_csv() {
    let map = with(r#""said": "transcript", "why": "summary""#);
    let csv = "\u{feff}id,at,said,why\r\n\r\nx,2026-12-27T10:00:00Z,\"User: she said \"\"no, thanks\"\"\r\nAI: ok\",\"\"\r\n";

    let rec = one(csv, &map);

    assert_eq!(rec["id"], "x");
    assert_eq!(rec["transcript"], "User: she said \"no, thanks\"\r\nAI: ok");
    assert_eq!(rec.get("summary"), None, "a quoted empty cell was reported as a value");
}

/// D-5, inherited and seen: a CSV of old calls is imported, purged, and told so.
#[test]
fn retention_applies_to_a_csv_and_the_report_says_so() {
    let mut f = fixture();
    let csv = format!("id,at\nold,2020-01-01T00:00:00Z\nnew,{}\n", graphify::now());

    let report = csv::run(&mut f.db, "o", &csv, &with("").to_string(), true).unwrap();

    assert_eq!((report.import.imported, report.import.total, report.import.purged), (2, 1, 1));
    assert!(report.to_string().ends_with("imported 2, 1 total, purged 1"), "was: {report}");
}

/// The map reads cells by what each record key holds, and that table is written twice —
/// in `import::record` and in `csv::kind`. A key added to one and not the other stops here.
#[test]
fn every_record_key_has_a_way_to_be_read_from_a_cell() {
    for key in import::KEYS {
        assert!(kind(key).is_some(), "{key} is a record key no CSV column can be mapped to");
    }
    assert!(kind("total_cost").is_none());
}

/// The command, end to end, and the three ways its flags can be put together wrongly.
#[test]
fn the_command_imports_a_csv() {
    use assert_cmd::Command;
    let f = fixture();
    let (csv, map_file) = (f.dir.path().join("calls.csv"), f.dir.path().join("map.json"));
    std::fs::write(&csv, table(&[row("c-1")])).unwrap();
    std::fs::write(&map_file, map()).unwrap();
    let graphify = || {
        let mut c = Command::cargo_bin("graphify").unwrap();
        c.env("GRAPHIFY_DB", &f.path).args(["import", "--org", "demo", "--create"]);
        c
    };

    let out = graphify().arg("--csv").arg(&csv).arg("--map").arg(&map_file).assert().success();

    assert_eq!(
        String::from_utf8_lossy(&out.get_output().stdout),
        "not in the map, not stored: \"Agent email\", \"cost\"\n\
         created org demo (file)\norg demo: imported 1, 1 total, purged 0\n"
    );
    assert_eq!(f.count("SELECT count(*) FROM calls"), 1);

    // Even a CSV whose headers are record keys, word for word, needs a map: with none
    // there is nothing to do but guess, and that is refused.
    let keyed = f.dir.path().join("keyed.csv");
    std::fs::write(&keyed, format!("id,created_at\nk-1,{}\n", graphify::now())).unwrap();
    graphify().arg("--csv").arg(&keyed).assert().failure();
    graphify().arg("--csv").arg(&csv).assert().failure();
    graphify().arg("--map").arg(&map_file).assert().failure();
    let jsonl = f.dir.path().join("calls.jsonl");
    std::fs::write(&jsonl, json!({ "id": "j-1", "created_at": graphify::now() }).to_string()).unwrap();
    graphify().arg("--csv").arg(&csv).arg("--map").arg(&map_file).arg("--file").arg(&jsonl).assert().failure();
    graphify().assert().failure();
    assert_eq!(f.count("SELECT count(*) FROM calls"), 1, "one of the refused commands wrote something");
}
