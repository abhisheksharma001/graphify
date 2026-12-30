//! S-102: a file of calls is a source. What lands, what is refused, and what is never
//! made up.

use graphify::db::Db;
use graphify::import::{self, record};
use graphify::secrets::Secrets;
use graphify::sources;
use graphify::sync;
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
fn now() -> String {
    graphify::now()
}

/// A call that says everything the format can say.
fn full() -> Value {
    json!({
        "schema": "graphify.call/v1",
        "id": "full-1",
        "created_at": now(),
        "started_at": "2026-12-27T10:00:00+05:30",
        "ended_at": "2026-12-27T10:01:30.500+05:30",
        "assistant_id": "front-desk",
        "assistant_version": "7",
        "call_type": "inbound",
        "status": "ended",
        "ended_reason": "caller_hung_up",
        "ended_group": "customer",
        "cost": 0.42,
        "cost_llm": 0.10,
        "cost_platform": 0.05,
        "llm_prompt_tokens": 1200,
        "transferred": false,
        "success_eval": true,
        "summary": "Asked to move an appointment.",
        "structured": { "intent": "reschedule" },
        "turns": [
            { "role": "agent", "text": "Thanks for calling. How can I help?" },
            { "role": "user", "text": "I need to speak to a person about my booking." }
        ],
        "turn_latencies_ms": [900, 700, 1500, 800],
        "recording_url": "https://recordings.example.test/full-1.wav",
        "tool_calls": [
            { "name": "lookupBooking", "seconds_from_start": 12.5, "failed": false,
              "arguments": { "ref": "A1" }, "result": "found" },
            { "name": "moveBooking", "failed": true, "result": "error: slot taken" }
        ]
    })
}

/// A call that says as little as the format allows.
fn bare(id: &str) -> Value {
    json!({ "id": id, "created_at": now() })
}

fn lines(records: &[Value]) -> String {
    records.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")
}

#[test]
fn a_file_of_calls_lands_as_rows() {
    let mut f = fixture();

    let report = import::run(&mut f.db, "pipecat-prod", &lines(&[full(), bare("b")]), true).unwrap();

    assert_eq!(
        report.to_string(),
        "created org pipecat-prod (file)\norg pipecat-prod: imported 2, 2 total, purged 0"
    );
    assert_eq!(f.text("SELECT provider FROM orgs").as_deref(), Some("file"));
    assert_eq!(f.count("SELECT count(*) FROM calls WHERE synced_at IS NOT NULL"), 2);
    assert_eq!(f.count("SELECT count(*) FROM tool_calls WHERE call_id = 'full-1'"), 2);
    assert_eq!(f.count("SELECT tool_calls FROM calls WHERE id = 'full-1'"), 2);
    assert_eq!(f.count("SELECT tool_failures FROM calls WHERE id = 'full-1'"), 1);
    assert_eq!(f.count("SELECT turns FROM calls WHERE id = 'full-1'"), 4);
    assert_eq!(f.count("SELECT CAST(lat_turn_p50_ms AS INTEGER) FROM calls WHERE id = 'full-1'"), 800);
    assert_eq!(f.count("SELECT CAST(lat_turn_p95_ms AS INTEGER) FROM calls WHERE id = 'full-1'"), 1500);
    assert_eq!(f.count("SELECT CAST(lat_turn_avg_ms AS INTEGER) FROM calls WHERE id = 'full-1'"), 975);
}

/// S-139: the per-turn list is kept as it arrived — its order, and a whole number still a
/// whole number — beside the summary made from it. No list is NULL; an empty one is `[]`.
#[test]
fn the_per_turn_list_is_kept_as_it_was_received() {
    let mut f = fixture();
    let mut none_timed = bare("none-timed");
    none_timed["turn_latencies_ms"] = json!([]);
    let mut mixed = bare("mixed");
    mixed["turn_latencies_ms"] = json!([1200.5, 300, 300]);

    import::run(&mut f.db, "o", &lines(&[full(), bare("b"), none_timed, mixed]), true).unwrap();

    let list = |id: &str| f.text(&format!("SELECT turn_latencies_ms FROM calls WHERE id = '{id}'"));
    assert_eq!(list("full-1").as_deref(), Some("[900,700,1500,800]"));
    assert_eq!(list("mixed").as_deref(), Some("[1200.5,300,300]"));
    assert_eq!(list("none-timed").as_deref(), Some("[]"));
    assert_eq!(list("b"), None);
    // The other blob is one provider's and an import has never written it.
    assert_eq!(f.count("SELECT count(*) FROM calls WHERE turn_latencies IS NOT NULL"), 0);
}

#[test]
fn the_platform_fee_lands_in_the_platform_column() {
    let mut f = fixture();
    import::run(&mut f.db, "o", &lines(&[full()]), true).unwrap();

    let (cost, platform, llm): (f64, f64, f64) = Connection::open(&f.path)
        .unwrap()
        .query_row("SELECT cost, cost_platform, cost_llm FROM calls", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .unwrap();
    assert_eq!((cost, platform, llm), (0.42, 0.05, 0.10));
    assert_eq!(f.text("SELECT success_eval FROM calls").as_deref(), Some("true"));
    assert_eq!(
        f.text("SELECT structured FROM calls").as_deref(),
        Some(r#"{"intent":"reschedule"}"#)
    );
}

/// The whole of Must-never #5 for this path. A call that reported nothing but its id and
/// its date has no cost, no duration, no tool count and no verdict — and none of those is
/// zero, false or an empty string.
#[test]
fn what_the_file_did_not_say_is_null_and_never_zero() {
    let mut f = fixture();
    import::run(&mut f.db, "o", &lines(&[bare("b")]), true).unwrap();

    for column in [
        "cost", "cost_stt", "cost_llm", "cost_tts", "cost_platform", "cost_transport",
        "cost_analysis", "duration_s", "llm_prompt_tokens", "tts_characters", "transferred",
        "tool_calls", "tool_failures", "turns", "lat_turn_avg_ms", "lat_turn_p50_ms",
        "lat_turn_p95_ms", "ended_reason", "ended_group", "success_eval", "summary",
        "structured", "transcript", "recording_url", "started_at", "assistant_id", "slim",
    ] {
        assert_eq!(
            f.count(&format!("SELECT count(*) FROM calls WHERE {column} IS NULL")),
            1,
            "{column} was given a value the file never reported"
        );
    }
    assert_eq!(f.count("SELECT count(*) FROM tool_calls"), 0);
}

/// `null` is "not reported", the same as leaving the key off.
#[test]
fn an_explicit_null_is_not_reported_either() {
    let rec = record(&json!({ "id": "a", "created_at": now(), "cost": null, "turns": null }), 1)
        .unwrap();
    assert_eq!(rec.call.cost, None);
    assert_eq!(rec.call.transcript, None);
}

/// Tool calls with no `failed` on any of them: how many failed is unknown, not none. An
/// empty list is a different statement — the agent called no tools — and that is a zero.
#[test]
fn failures_are_unknown_until_the_file_says_and_zero_only_when_it_does() {
    let unsaid = json!({ "id": "a", "created_at": now(), "tool_calls": [{ "name": "x" }] });
    let rec = record(&unsaid, 1).unwrap();
    assert_eq!(rec.call.tool_calls, Some(1));
    assert_eq!(rec.call.tool_failures, None);

    let none = json!({ "id": "a", "created_at": now(), "tool_calls": [] });
    let rec = record(&none, 1).unwrap();
    assert_eq!((rec.call.tool_calls, rec.call.tool_failures), (Some(0), Some(0)));

    let said = json!({ "id": "a", "created_at": now(), "tool_calls": [{ "failed": false }] });
    assert_eq!(record(&said, 1).unwrap().call.tool_failures, Some(0));
}

#[test]
fn turns_become_the_transcript_the_rule_engine_reads() {
    let rec = record(&full(), 1).unwrap();
    assert_eq!(
        rec.call.transcript.as_deref(),
        Some(
            "AI: Thanks for calling. How can I help?\n\
             User: I need to speak to a person about my booking."
        )
    );
}

/// Every stored instant is UTC to the millisecond, whatever offset the file used: that
/// one width is what lets retention and `since` compare instants as text.
#[test]
fn instants_are_rewritten_as_utc_milliseconds_and_duration_is_read_off_them() {
    let rec = record(&full(), 1).unwrap();
    assert_eq!(rec.call.started_at.as_deref(), Some("2026-12-27T04:30:00.000Z"));
    assert_eq!(rec.call.ended_at.as_deref(), Some("2026-12-27T04:31:30.500Z"));
    assert_eq!(rec.call.duration_s, Some(90.5));
}

#[test]
fn a_reason_with_no_group_is_other_and_no_reason_is_no_group() {
    let with = json!({ "id": "a", "created_at": now(), "ended_reason": "zx-81" });
    assert_eq!(record(&with, 1).unwrap().call.ended_group.as_deref(), Some("other"));
    assert_eq!(record(&bare("a"), 1).unwrap().call.ended_group, None);
}

/// One bad record anywhere and nothing is written — not the good records before it, and
/// not the org `--create` would have made.
#[test]
fn a_file_with_one_bad_record_changes_nothing() {
    let bad: Vec<(Value, &str)> = vec![
        (json!({ "id": "x", "created_at": now(), "total_cost": 3 }), "total_cost"),
        (json!({ "id": "x", "created_at": now(), "cost": "0.42" }), "cost must be a number"),
        (json!({ "created_at": now() }), "has no id"),
        (json!({ "id": "  ", "created_at": now() }), "has no id"),
        (json!({ "id": "x" }), "has no created_at"),
        (json!({ "id": "x", "created_at": "yesterday" }), "RFC 3339"),
        (json!({ "id": "x", "created_at": now(), "ended_group": "bored" }), "ended_group"),
        (
            json!({ "id": "x", "created_at": now(), "transcript": "User: hi",
                    "turns": [{ "role": "user", "text": "hi" }] }),
            "both transcript and turns",
        ),
        (
            json!({ "id": "x", "created_at": now(), "turns": [{ "role": "caller", "text": "hi" }] }),
            "turns[0].role",
        ),
        (
            json!({ "id": "x", "created_at": now(), "recording_url": "data:audio/wav;base64,AAAA" }),
            "audio itself is never imported",
        ),
        (
            json!({ "id": "x", "created_at": now(), "tool_calls": [{ "name": "a", "audio": "…" }] }),
            "tool_calls[0]",
        ),
        (json!({ "id": "x", "created_at": now(), "llm_prompt_tokens": 1.5 }), "whole number"),
        (json!({ "id": "x", "created_at": now(), "schema": "graphify.call/v9" }), "v9"),
        (json!({ "id": "good", "created_at": now() }), "appears twice"),
        (json!("just a string"), "not a JSON object"),
    ];

    for (record, says) in bad {
        let mut f = fixture();
        let text = lines(&[bare("good"), record.clone()]);

        let err = import::run(&mut f.db, "o", &text, true).expect_err(&format!(
            "a file holding {record} was imported"
        ));

        let said = format!("{err:#}");
        assert_eq!(f.count("SELECT count(*) FROM calls"), 0, "{record} left rows behind");
        assert_eq!(f.count("SELECT count(*) FROM orgs"), 0, "{record} left an org behind");
        assert!(said.contains("record 2"), "{record}: the error names no record: {said}");
        assert!(said.contains(says), "{record}: wanted {says:?} in: {said}");
    }
}

#[test]
fn a_json_array_and_json_lines_are_the_same_file() {
    let mut f = fixture();
    let array = Value::Array(vec![bare("a"), bare("b")]).to_string();

    let report = import::run(&mut f.db, "o", &format!("\n  {array}"), true).unwrap();

    assert_eq!(report.imported, 2);
    assert!(import::parse("  \n ").is_err(), "an empty file imported as zero calls");
    let said = format!("{:#}", import::parse("{\"id\":\"a\"}\nnot json").unwrap_err());
    assert!(said.contains("line 2"), "was: {said}");
}

/// An id is a call inside an org (S-104). A file may carry an id another org already
/// holds: it lands as this org's call, beside theirs, and theirs is as it was. Until the
/// key was `(org_id, id)` this had to be refused, because the write would have moved
/// their row.
#[test]
fn an_id_another_org_holds_lands_beside_it_and_their_call_is_untouched() {
    let mut f = fixture();
    let mut theirs = bare("shared");
    theirs["summary"] = json!("theirs");
    import::run(&mut f.db, "theirs", &lines(&[theirs]), true).unwrap();
    let mut ours = bare("shared");
    ours["summary"] = json!("ours");

    let report = import::run(&mut f.db, "ours", &lines(&[bare("fine"), ours]), true).unwrap();

    assert_eq!((report.imported, report.total), (2, 2));
    assert_eq!(f.count("SELECT count(*) FROM calls WHERE id = 'shared'"), 2);
    assert_eq!(
        f.text("SELECT summary FROM calls WHERE id = 'shared' AND org_id = 1").as_deref(),
        Some("theirs")
    );
    assert_eq!(
        f.text("SELECT summary FROM calls WHERE id = 'shared' AND org_id = 2").as_deref(),
        Some("ours")
    );
}

/// Importing the same id into the same org again is an update, as a re-sync is.
#[test]
fn importing_a_call_again_replaces_it() {
    let mut f = fixture();
    import::run(&mut f.db, "o", &lines(&[bare("a")]), true).unwrap();
    let mut again = bare("a");
    again["summary"] = json!("second time");

    let report = import::run(&mut f.db, "o", &lines(&[again]), false).unwrap();

    assert_eq!((report.imported, report.total, report.created), (1, 1, false));
    assert_eq!(f.text("SELECT summary FROM calls").as_deref(), Some("second time"));
}

#[test]
fn an_org_filled_by_a_pull_does_not_take_a_file_and_a_missing_org_is_not_invented() {
    let mut f = fixture();
    f.db.create_org("acme").unwrap();

    let err = import::run(&mut f.db, "acme", &lines(&[bare("a")]), true).unwrap_err();
    assert!(err.to_string().contains("vapi org"), "was: {err}");

    let err = import::run(&mut f.db, "typo", &lines(&[bare("a")]), false).unwrap_err();
    assert!(err.to_string().contains("--create"), "was: {err}");
    assert_eq!(f.count("SELECT count(*) FROM orgs"), 1);
    assert_eq!(f.count("SELECT count(*) FROM calls"), 0);
}

/// D-5 holds for a file as it does for a pull: a call older than the org keeps is
/// imported and then purged, and the report says so rather than leaving it to be found.
#[test]
fn retention_applies_to_an_import_and_the_report_says_so() {
    let mut f = fixture();
    let old = json!({ "id": "old", "created_at": "2020-01-01T00:00:00Z" });

    let report = import::run(&mut f.db, "o", &lines(&[old, bare("new")]), true).unwrap();

    assert_eq!((report.imported, report.total, report.purged), (2, 1, 1));
    assert_eq!(f.text("SELECT id FROM calls").as_deref(), Some("new"));
}

/// D-5 has two ends (S-138). A call dated after now is never older than the cutoff, so a
/// file that wrote 2999 would keep its calls for ever: the whole file is refused, with
/// the record named, and nothing — not the good record before it, not the org — is left.
#[test]
fn a_call_dated_ahead_of_the_clock_refuses_the_whole_file() {
    for (ahead, text) in [
        (json!({ "id": "x", "created_at": "2999-01-01T00:00:00Z" }), None),
        // In another offset it is still the same instant, and still tomorrow.
        (
            json!({ "id": "x", "created_at":
                (chrono::Utc::now() + chrono::Duration::days(1))
                    .with_timezone(&chrono::FixedOffset::east_opt(19800).unwrap())
                    .to_rfc3339() }),
            None,
        ),
        // Just past the allowance.
        (
            json!({ "id": "x", "created_at":
                (chrono::Utc::now() + chrono::Duration::seconds(sync::MAX_CLOCK_SKEW_S + 60))
                    .to_rfc3339() }),
            Some("5 minutes"),
        ),
    ] {
        let mut f = fixture();

        let err = import::run(&mut f.db, "o", &lines(&[bare("good"), ahead.clone()]), true)
            .expect_err(&format!("a file holding {ahead} was imported"));

        let said = format!("{err:#}");
        assert_eq!(f.count("SELECT count(*) FROM calls"), 0, "{ahead} left rows behind");
        assert_eq!(f.count("SELECT count(*) FROM orgs"), 0, "{ahead} left an org behind");
        assert!(said.contains("record 2"), "the error names no record: {said}");
        assert!(said.contains("created_at") && said.contains("in the future"), "{said}");
        if let Some(text) = text {
            assert!(said.contains(text), "wanted {text:?} in: {said}");
        }
    }
}

/// The allowance is for two clocks that disagree a little, and it is real: a call stamped
/// a minute ahead of this machine is a call from a machine a minute fast.
#[test]
fn a_call_inside_the_clock_skew_allowance_is_imported() {
    let mut f = fixture();
    let soon = json!({ "id": "soon", "created_at":
        (chrono::Utc::now() + chrono::Duration::seconds(60)).to_rfc3339() });

    let report = import::run(&mut f.db, "o", &lines(&[soon]), true).unwrap();

    assert_eq!((report.imported, report.total), (1, 1));
}

/// The acceptance sentence's second half: a rule re-counts over imported calls with no
/// model in the loop, and the import itself is what re-counts it.
#[test]
fn a_rule_recounts_over_imported_calls_for_nothing() {
    let mut f = fixture();
    import::run(&mut f.db, "o", &lines(&[bare("seed")]), true).unwrap();
    Connection::open(&f.path)
        .unwrap()
        .execute(
            "INSERT INTO patterns (org_id, name, criterion, rule, mode)
             VALUES (1, 'wants a human', 'asked for a person', ?1, 'free')",
            [json!({
                "any_phrases": ["speak to a person"],
                "speaker": "user",
                "tool_failed": true,
                "ended_groups": ["customer"]
            })
            .to_string()],
        )
        .unwrap();

    let report = import::run(&mut f.db, "o", &lines(&[full(), bare("quiet")]), false).unwrap();

    assert!(
        report.to_string().ends_with("wants a human: 1 of 3 calls"),
        "was: {report}"
    );
    assert_eq!(
        f.text("SELECT call_id FROM pattern_matches WHERE source = 'rule'").as_deref(),
        Some("full-1")
    );
    assert_eq!(f.count("SELECT count(*) FROM jobs"), 0, "an import started a job");
}

/// Why `file` is a source at all: the morning's `sync --org all` reaches an imported org,
/// needs no key for it, pulls nothing, and still ages its calls out.
#[tokio::test]
async fn sync_over_a_file_org_needs_no_key_and_still_applies_retention() {
    let mut f = fixture();
    import::run(&mut f.db, "o", &lines(&[bare("a")]), true).unwrap();
    Connection::open(&f.path)
        .unwrap()
        .execute("UPDATE calls SET created_at = '2020-01-01T00:00:00.000Z'", [])
        .unwrap();
    let org = f.db.org_by_name("o").unwrap().unwrap();
    let secrets = Secrets::open(f.dir.path().join(".secret")).unwrap();

    let source = sources::open(&f.db, &secrets, &org).unwrap();
    assert_eq!(source.provider(), "file");
    let opts = sync::Opts {
        org: "o".into(),
        last: 250,
        since: None,
    };
    let report = sync::run(&mut f.db, &opts, source.as_ref()).await.unwrap();

    assert_eq!(report.to_string(), "org o: synced 0 new, 0 total, purged 1");
}

/// The command, end to end, as a person types it.
#[test]
fn the_command_imports_a_file() {
    use assert_cmd::Command;
    let f = fixture();
    let file = f.dir.path().join("calls.jsonl");
    std::fs::write(&file, lines(&[full(), bare("b")])).unwrap();

    let out = Command::cargo_bin("graphify")
        .unwrap()
        .env("GRAPHIFY_DB", &f.path)
        .args(["import", "--org", "demo", "--create", "--file"])
        .arg(&file)
        .assert()
        .success();

    assert_eq!(
        String::from_utf8_lossy(&out.get_output().stdout),
        "created org demo (file)\norg demo: imported 2, 2 total, purged 0\n"
    );
    assert_eq!(f.count("SELECT count(*) FROM calls"), 2);
}
