//! S-136: an org's calls leave as the file the import reads. What comes back the same,
//! what the format cannot carry, and that the report says which is which.

use graphify::db::Db;
use graphify::{export, import};
use rusqlite::types::Value as Sql;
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

    fn exec(&self, sql: &str) {
        Connection::open(&self.path).unwrap().execute(sql, []).unwrap();
    }

    fn import(&mut self, org: &str, records: &[Value]) {
        let text = records.iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
        import::run(&mut self.db, org, &text, true).unwrap();
    }

    fn export(&self, org: &str) -> (String, export::Report) {
        let mut out = Vec::new();
        let report = export::run(&self.db, org, &mut out).unwrap();
        (String::from_utf8(out).unwrap(), report)
    }

    /// Every row of `table`, every column but the ones named, as `column=value` text.
    fn dump(&self, table: &str, order: &str, skip: &[&str]) -> Vec<Vec<String>> {
        let conn = Connection::open(&self.path).unwrap();
        let mut stmt = conn.prepare(&format!("SELECT * FROM {table} ORDER BY {order}")).unwrap();
        let names: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
        let rows = stmt
            .query_map([], |r| {
                let mut row = Vec::new();
                for (i, name) in names.iter().enumerate() {
                    if !skip.contains(&name.as_str()) {
                        row.push(format!("{name}={:?}", r.get::<_, Sql>(i)?));
                    }
                }
                Ok(row)
            })
            .unwrap();
        rows.map(Result::unwrap).collect()
    }
}

/// Dates come off the clock (S-100): a literal that is recent today is purged next month.
fn now() -> String {
    graphify::now()
}

/// A call that says everything the format can say and the database keeps.
fn full() -> Value {
    json!({
        "schema": "graphify.call/v1",
        "id": "full-1",
        "created_at": now(),
        "started_at": "2026-12-27T10:00:00+05:30",
        "ended_at": "2026-12-27T10:01:30.500+05:30",
        "duration_s": 90.5,
        "assistant_id": "front-desk",
        "assistant_version": "7",
        "phone_number_id": "pn-1",
        "call_type": "inbound",
        "status": "ended",
        "ended_reason": "caller_hung_up",
        "ended_group": "customer",
        "cost": 0.42,
        "cost_stt": 0.01,
        "cost_llm": 0.10,
        "cost_tts": 0.2,
        "cost_platform": 0.05,
        "cost_transport": 0.03,
        "cost_analysis": 0.03,
        "llm_prompt_tokens": 1200,
        "llm_completion_tokens": 90,
        "llm_cached_tokens": 0,
        "tts_characters": 512,
        "transferred": false,
        "transfer_destination": "+15550100",
        "success_eval": "true",
        "summary": "Asked to move an appointment.",
        "structured": { "intent": "reschedule", "nested": { "n": 1.5 } },
        "transcript": "AI: Thanks for calling.\nUser: I need to speak to a person, \"now\".",
        "recording_url": "https://recordings.example.test/full-1.wav",
        // Not in order, a whole number beside a fraction, and one value twice: what comes
        // back out has to be this list and not a tidied one (S-139).
        "turn_latencies_ms": [900, 700.5, 1500, 800, 900],
        "tool_calls": [
            { "name": "lookupBooking", "seconds_from_start": 12.5, "failed": false,
              "arguments": "{\"ref\":\"A1\"}", "result": "found" },
            { "name": "moveBooking", "failed": true, "result": "error: slot taken" },
            {}
        ]
    })
}

fn bare(id: &str) -> Value {
    json!({ "id": id, "created_at": now() })
}

/// The same records, re-dated from one reading of the clock: the first is the oldest and
/// each one after it is a second newer.
///
/// `full()` and `bare()` each read the clock for themselves, which is all a test needs
/// that only wants its calls recent. A test whose answer turns on which call is *older*
/// cannot use those stamps: two reads a line apart land on either side of a millisecond
/// about one run in a hundred, and the file — oldest call first — then comes out in
/// another order (S-167).
fn oldest_first(mut records: Vec<Value>) -> Vec<Value> {
    let newest = chrono::Utc::now();
    let n = records.len() as i64;
    for (i, record) in records.iter_mut().enumerate() {
        let at = newest - chrono::Duration::seconds(n - i as i64);
        record["created_at"] = json!(at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    }
    records
}

/// The call ids of a file, in the order its lines are in.
fn ids(file: &str) -> Vec<String> {
    file.lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap()["id"].as_str().unwrap().to_string())
        .collect()
}

/// The step's test. Calls go in, come out as a file, go into a second database from that
/// file, and every column record v1 can carry is the same in both — as are the tool rows,
/// and as is the file the second database exports.
#[test]
fn an_export_imports_back_as_the_same_rows() {
    let mut a = fixture();
    let mut silent = bare("silent");
    silent["tool_calls"] = json!([]);
    let mut unknown = bare("unknown");
    unknown["tool_calls"] = json!([{ "name": "lookup" }]);
    let mut untimed = bare("untimed");
    untimed["turn_latencies_ms"] = json!([]);
    // Stored in the order they are dated. A file is oldest call first, so this one lists
    // the calls as they were stored and the copy is written by the same inserts, in the
    // same order, as the original was.
    a.import("first", &oldest_first(vec![full(), bare("bare"), silent, unknown, untimed]));

    let (file, report) = a.export("first");
    let mut b = fixture();
    import::run(&mut b.db, "second", &file, true).unwrap();

    // The org's name and id are the destination's; `synced_at` is the clock's.
    let skip = ["org_id", "synced_at"];
    assert_eq!(a.dump("calls", "id", &skip), b.dump("calls", "id", &skip));
    // The whole table, row for row in the order it was written. That is a fair thing to
    // ask only because the file's order is the stored order, which is asserted and not
    // assumed; the test below is the other case, where it is not.
    assert_eq!(ids(&file), ["full-1", "bare", "silent", "unknown", "untimed"]);
    assert_eq!(a.dump("tool_calls", "rowid", &[]), b.dump("tool_calls", "rowid", &[]));
    assert_eq!(a.count("SELECT count(*) FROM tool_calls"), 4);
    assert_eq!(b.export("second").0, file, "the second generation is not the first");
    assert_eq!(
        report,
        export::Report { org: "first".into(), exported: 5, keep_days: 14, ..Default::default() }
    );
    assert_eq!(report.to_string(), "org first: exported 5 calls");

    // Latency is part of the round trip (S-139), and the comparison above is not passing
    // on NULLs: the copy has the count, the three statistics and the list itself.
    assert_eq!(
        b.dump("calls", "id", &[])
            .iter()
            .find(|row| row.contains(&"id=Text(\"full-1\")".to_string()))
            .unwrap()
            .iter()
            .filter(|c| c.starts_with("turns=") || c.starts_with("lat_turn_") || c.starts_with("turn_latencies_ms="))
            .collect::<Vec<_>>(),
        [
            "turns=Integer(5)",
            "lat_turn_avg_ms=Real(960.1)",
            "lat_turn_p50_ms=Real(900.0)",
            "lat_turn_p95_ms=Real(1500.0)",
            "turn_latencies_ms=Text(\"[900,700.5,1500,800,900]\")",
        ]
    );
    let line = |id: &str| -> Value {
        file.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()).find(|v| v["id"] == id).unwrap()
    };
    assert_eq!(line("full-1")["turn_latencies_ms"].to_string(), "[900,700.5,1500,800,900]");
    // "No turns were timed" is a statement and round-trips as one; no list is no key.
    assert_eq!(line("untimed")["turn_latencies_ms"], json!([]));
    assert_eq!(line("bare").get("turn_latencies_ms"), None);
}

/// S-167. A file's order is oldest call first; the order calls were stored in is whatever
/// the source sent. When the two differ the copy numbers its tool rows differently across
/// calls — and must not differ at all inside one. The round trip above used to meet this
/// case only when the clock ticked between two of its records (about one run in a
/// hundred, and it was red each time); here it is built from the data, on every run.
#[test]
fn a_call_stored_later_and_dated_earlier_keeps_its_tools_in_the_order_received() {
    let tools = |names: &[&str]| -> Value {
        names.iter().map(|n| json!({ "name": n, "failed": false })).collect()
    };
    // Names are out of alphabetical order and one repeats, so no sort and no
    // de-duplication can pass for "the order received".
    let mut older = bare("b-older");
    older["tool_calls"] = tools(&["second", "first", "third"]);
    let mut newer = bare("a-newer");
    newer["tool_calls"] = tools(&["zeta", "alpha", "zeta", "mid"]);
    // Dated from one reading of the clock, then stored the other way round: newest first.
    let mut records = oldest_first(vec![older, newer]);
    records.reverse();
    let mut a = fixture();
    a.import("first", &records);

    let (file, _) = a.export("first");
    let mut b = fixture();
    import::run(&mut b.db, "second", &file, true).unwrap();

    assert_eq!(ids(&file), ["b-older", "a-newer"], "the file is oldest call first");
    let lines: Vec<Value> = file.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let names = |line: &Value| -> Vec<String> {
        line["tool_calls"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect()
    };
    assert_eq!(names(&lines[0]), ["second", "first", "third"]);
    assert_eq!(names(&lines[1]), ["zeta", "alpha", "zeta", "mid"]);

    // The premise, asserted rather than assumed: across calls the two databases number
    // their rows in opposite orders...
    let owners = |f: &Fixture| -> Vec<String> {
        f.dump("tool_calls", "rowid", &[]).into_iter().map(|row| row[0].clone()).collect()
    };
    assert_eq!(owners(&a)[0], "call_id=Text(\"a-newer\")");
    assert_eq!(owners(&b)[0], "call_id=Text(\"b-older\")");
    // ...and inside a call every row is the same row in the same place.
    assert_eq!(
        a.dump("tool_calls", "call_id, rowid", &[]),
        b.dump("tool_calls", "call_id, rowid", &[])
    );
    assert_eq!(a.count("SELECT count(*) FROM tool_calls"), 7);
    assert_eq!(b.export("second").0, file, "the second generation is not the first");
}

/// Must-never #5, outbound: what is NULL in the database is a key the line does not have.
/// Not `null`, not 0, not `false`, not `[]`.
#[test]
fn what_is_null_is_not_written_at_all() {
    let mut f = fixture();
    f.import("o", &[bare("b")]);

    let (file, _) = f.export("o");

    let line: Value = serde_json::from_str(file.trim_end()).unwrap();
    let keys: Vec<&String> = line.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["created_at", "id", "schema"], "was: {file}");
    assert_eq!(file.lines().count(), 1);
}

/// No tool data, no tools used, and tools whose outcome nobody reported are three
/// different things going in (S-102) and are still three coming out.
#[test]
fn no_tool_data_an_empty_list_and_unknown_failures_stay_apart() {
    let mut f = fixture();
    let mut silent = bare("silent");
    silent["tool_calls"] = json!([]);
    let mut unknown = bare("unknown");
    unknown["tool_calls"] = json!([{ "name": "lookup" }]);
    f.import("o", &[bare("none"), silent, unknown]);

    let (file, _) = f.export("o");
    let by_id = |id: &str| -> Value {
        file.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()).find(|v| v["id"] == id).unwrap()
    };

    assert_eq!(by_id("none").get("tool_calls"), None);
    assert_eq!(by_id("silent")["tool_calls"], json!([]));
    assert_eq!(by_id("unknown")["tool_calls"], json!([{ "name": "lookup" }]));
}

/// The only latency a line may carry is a per-turn list that was received (S-139). A row
/// that holds a summary and no list — every call imported before the list was kept, and
/// every pulled call — gets no list made up for it from the summary, and the component
/// latencies have no key at all. Both are counted, so the NULLs in a re-import are not
/// mistaken for calls that never had latency.
#[test]
fn a_per_turn_list_that_was_not_received_is_never_written() {
    let mut f = fixture();
    let mut timed = bare("timed");
    timed["turn_latencies_ms"] = json!([900, 700, 1500]);
    f.import("o", &[timed, bare("before"), bare("pulled"), bare("plain")]);
    // A row as it was stored before the list was kept: the summary and nothing else.
    f.exec("UPDATE calls SET turns = 3, lat_turn_avg_ms = 1033.3, lat_turn_p50_ms = 900.0,
                             lat_turn_p95_ms = 1500.0 WHERE id = 'before'");
    // What a pulled call carries beside it, none of which has a key.
    f.exec("UPDATE calls SET lat_model_avg_ms = 410.0 WHERE id = 'pulled'");

    let (file, report) = f.export("o");

    let line = |id: &str| -> Value {
        file.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()).find(|v| v["id"] == id).unwrap()
    };
    assert_eq!(line("timed")["turn_latencies_ms"], json!([900, 700, 1500]));
    for id in ["before", "pulled", "plain"] {
        let text = line(id).to_string();
        assert!(!text.contains("latenc") && !text.contains("lat_"), "{id}: {text}");
    }
    assert_eq!((report.latency, report.components), (1, 1));
    assert_eq!(
        report.to_string(),
        "org o: exported 4 calls\n\
         not exported: latency on 1 call (only its summary is stored: no per-turn list was \
         received, and record v1 carries nothing else)\n\
         not exported: component latency on 1 call (record v1 has no key for it)"
    );
    let mut b = fixture();
    import::run(&mut b.db, "o", &file, true).unwrap();
    assert_eq!(b.count("SELECT count(*) FROM calls WHERE turns IS NULL AND lat_turn_avg_ms IS NULL"), 3);
    assert_eq!(b.count("SELECT count(*) FROM calls WHERE turn_latencies_ms IS NOT NULL"), 1);
}

/// A stored list that is not one — not JSON, or not a list — is not passed on as if it
/// were. It is counted with the latency that did not leave.
#[test]
fn a_stored_list_that_cannot_be_read_is_counted_and_not_written() {
    let mut f = fixture();
    f.import("o", &[bare("a"), bare("b")]);
    f.exec("UPDATE calls SET turn_latencies_ms = 'not json' WHERE id = 'a'");
    f.exec(r#"UPDATE calls SET turn_latencies_ms = '{"p50":900}' WHERE id = 'b'"#);

    let (file, report) = f.export("o");

    assert!(!file.contains("latenc"), "was: {file}");
    assert_eq!((report.exported, report.latency), (2, 2));
}

/// What a pulled call may hold that the format has no legal spelling for is dropped by
/// name and counted, and what has no key at all never leaves.
#[test]
fn a_value_the_format_cannot_spell_is_counted_and_never_reshaped() {
    let mut f = fixture();
    f.import("o", &[bare("list"), bare("text"), bare("audio"), bare("fine")]);
    f.exec(r#"UPDATE calls SET structured = '["a","b"]' WHERE id = 'list'"#);
    f.exec(r#"UPDATE calls SET structured = 'not json at all' WHERE id = 'text'"#);
    f.exec("UPDATE calls SET recording_url = 'data:audio/wav;base64,QUJDRA==' WHERE id = 'audio'");
    f.exec(r#"UPDATE calls SET structured = '{"ok":true}', recording_url = 'http://r.example.test/1' WHERE id = 'fine'"#);
    f.exec(r#"UPDATE calls SET slim = '{"marker":"SLIM-ONLY"}', turn_latencies = '[{"marker":"BLOB-ONLY"}]'"#);

    let (file, report) = f.export("o");

    assert_eq!((report.exported, report.structured, report.recording_url), (4, 2, 1));
    assert!(!file.contains("QUJDRA"), "audio left in an export: {file}");
    assert!(!file.contains("SLIM-ONLY") && !file.contains("BLOB-ONLY"), "was: {file}");
    assert!(file.contains(r#""structured":{"ok":true}"#) && file.contains("http://r.example.test/1"));
    assert_eq!(file.matches("structured").count(), 1);
    assert!(report.to_string().contains("not exported: structured on 2 calls (it is not a JSON object)"));
    assert!(report.to_string().contains("not exported: recording_url on 1 call (it is not an http(s) URL)"));
}

/// Every line is checked with the import's own reader before the first is written. A row
/// the import would refuse stops the export, names the call, and leaves the output empty.
#[test]
fn a_row_the_import_would_refuse_stops_the_export_before_a_line_is_written() {
    let mut f = fixture();
    f.import("o", &[bare("a"), bare("b")]);
    f.exec("UPDATE calls SET ended_reason = 'x', ended_group = 'bored' WHERE id = 'b'");

    let mut out = Vec::new();
    let err = export::run(&f.db, "o", &mut out).unwrap_err();

    let said = format!("{err:#}");
    assert!(said.contains("call \"b\"") && said.contains("ended_group"), "was: {said}");
    assert!(out.is_empty(), "wrote {:?} before failing", String::from_utf8_lossy(&out));
}

/// D-5: a call older than the org keeps is gone, whether or not a purge has run since. It
/// is not exported, and neither is a call with no date, which no record can be.
#[test]
fn a_call_past_retention_is_not_exported_even_before_it_is_purged() {
    let mut f = fixture();
    f.import("o", &[bare("old"), bare("undated"), bare("kept")]);
    f.exec("UPDATE calls SET created_at = '2020-01-01T00:00:00.000Z' WHERE id = 'old'");
    f.exec("UPDATE calls SET created_at = NULL WHERE id = 'undated'");

    let (file, report) = f.export("o");

    assert_eq!((report.exported, report.expired, report.undated), (1, 1, 1));
    assert!(file.contains("\"kept\"") && !file.contains("\"old\"") && !file.contains("\"undated\""));
    assert_eq!(
        report.to_string(),
        "org o: exported 1 call\nnot exported: 1 call (older than the 14 days this org keeps)\n\
         not exported: 1 call (no created_at, which a record needs)"
    );

    f.exec("UPDATE orgs SET keep_days = 2");
    f.exec("UPDATE calls SET created_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-3 days') WHERE id = 'kept'");
    let (file, report) = f.export("o");
    assert_eq!((file.as_str(), report.exported, report.expired, report.keep_days), ("", 0, 2, 2));
}

#[test]
fn only_the_named_org_is_exported_and_a_missing_org_is_an_error() {
    let mut f = fixture();
    f.import("ours", &[bare("mine")]);
    f.import("theirs", &[bare("not-mine")]);

    let (file, report) = f.export("ours");

    assert_eq!(report.exported, 1);
    assert!(file.contains("\"mine\"") && !file.contains("not-mine"), "was: {file}");
    let mut out = Vec::new();
    let err = export::run(&f.db, "typo", &mut out).unwrap_err();
    assert_eq!(err.to_string(), "no org named typo");
    assert!(out.is_empty());
}

/// An export reads. It changes no row, starts no job, and leaves every call where it was.
#[test]
fn an_export_writes_nothing_to_the_database() {
    let mut f = fixture();
    f.import("o", &[full(), bare("b")]);
    f.exec("UPDATE calls SET created_at = '2020-01-01T00:00:00.000Z' WHERE id = 'b'");
    let before = (f.dump("calls", "id", &[]), f.dump("tool_calls", "rowid", &[]));

    f.export("o");

    assert_eq!(before, (f.dump("calls", "id", &[]), f.dump("tool_calls", "rowid", &[])));
    assert_eq!(f.count("SELECT count(*) FROM jobs"), 0, "an export started a job");
}

/// The command, as a person types it: the records on standard output and nothing else
/// there, the report on standard error.
#[test]
fn the_command_writes_records_to_stdout_and_the_report_to_stderr() {
    use assert_cmd::Command;
    let mut f = fixture();
    let mut timed = full();
    timed["turn_latencies_ms"] = json!([900]);
    f.import("demo", &[timed, bare("b")]);
    let graphify = |org: &str| {
        let mut c = Command::cargo_bin("graphify").unwrap();
        c.env("GRAPHIFY_DB", &f.path).args(["export", "--org", org]);
        c
    };

    let out = graphify("demo").assert().success();

    let stdout = String::from_utf8_lossy(&out.get_output().stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert_eq!(stdout.lines().count(), 2);
    for line in stdout.lines() {
        import::record(&serde_json::from_str(line).unwrap(), 1).unwrap();
    }
    assert_eq!(
        stderr,
        "org demo: exported 2 calls\n"
    );

    // And back in through the command, from the file a shell redirect would have made.
    let file = f.dir.path().join("calls.jsonl");
    std::fs::write(&file, &stdout).unwrap();
    let other = fixture();
    Command::cargo_bin("graphify")
        .unwrap()
        .env("GRAPHIFY_DB", &other.path)
        .args(["import", "--org", "copy", "--create", "--file"])
        .arg(&file)
        .assert()
        .success();
    assert_eq!(other.count("SELECT count(*) FROM calls"), 2);

    let out = graphify("typo").assert().failure();
    assert!(out.get_output().stdout.is_empty());
}
