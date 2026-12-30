//! S-172: the calls a pattern matched leave as a file of test cases — this org's only,
//! nothing past retention, and the report says what stayed behind.

use graphify::db::Db;
use graphify::{import, regression, rules};
use rusqlite::types::Value as Sql;
use rusqlite::Connection;
use serde_json::{json, Value};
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

const HUMAN: &str = r#"{"any_phrases":["speak to a person"],"speaker":"user"}"#;

impl Fixture {
    fn exec(&self, sql: &str) {
        Connection::open(&self.path).unwrap().execute(sql, []).unwrap();
    }

    fn import(&mut self, org: &str, records: &[Value]) {
        let text = records.iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
        import::run(&mut self.db, org, &text, true).unwrap();
    }

    /// A free pattern on `org`, counted. Returns its id.
    fn pattern(&mut self, org: &str, name: &str, rule: &str) -> i64 {
        let conn = Connection::open(&self.path).unwrap();
        conn.execute(
            "INSERT INTO patterns (org_id, name, criterion, rule, mode)
             VALUES ((SELECT id FROM orgs WHERE name = ?1), ?2, 'The caller asks for a human.', ?3, 'free')",
            [org, name, rule],
        )
        .unwrap();
        let id = conn.last_insert_rowid();
        rules::apply(&mut self.db).unwrap();
        id
    }

    fn cases(&self, org: &str, pattern: &str) -> (Vec<Value>, regression::Report) {
        let mut out = Vec::new();
        let report = regression::run(&self.db, org, pattern, &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        (text.lines().map(|l| serde_json::from_str(l).unwrap()).collect(), report)
    }

    fn dump(&self, table: &str) -> Vec<Vec<String>> {
        let conn = Connection::open(&self.path).unwrap();
        let mut stmt = conn.prepare(&format!("SELECT * FROM {table} ORDER BY rowid")).unwrap();
        let n = stmt.column_count();
        let rows = stmt
            .query_map([], |r| (0..n).map(|i| Ok(format!("{:?}", r.get::<_, Sql>(i)?))).collect())
            .unwrap();
        rows.map(Result::unwrap).collect()
    }
}

/// Dates come off the clock (S-100).
fn now() -> String {
    graphify::now()
}

fn asks(id: &str) -> Value {
    json!({
        "id": id,
        "created_at": now(),
        "duration_s": 42.5,
        "assistant_id": "front-desk",
        "ended_reason": "caller_hung_up",
        "ended_group": "customer",
        "transferred": false,
        "turns": [
            { "role": "agent", "text": "Thanks for calling." },
            { "role": "user", "text": "I want to speak to a person." },
            { "role": "agent", "text": "I can help with that here." }
        ],
        "tool_calls": [ { "name": "lookupBooking", "failed": true, "arguments": "{\"ref\":\"A1\"}" } ]
    })
}

fn other(id: &str) -> Value {
    json!({ "id": id, "created_at": now(), "transcript": "AI: Hello.\nUser: What are your hours?" })
}

/// The step's test: a matched call comes out as one line that says whose it is, which
/// pattern caught it, what was said in order, what the agent did, and when it expires.
#[test]
fn a_matched_call_is_a_case_and_an_unmatched_one_is_not() {
    let mut f = fixture();
    f.import("o", &[asks("hit"), other("miss")]);
    let id = f.pattern("o", "Asked for a human", HUMAN);

    let (cases, report) = f.cases("o", "Asked for a human");

    assert_eq!(cases.len(), 1);
    let case = &cases[0];
    let created = case["created_at"].as_str().unwrap().to_string();
    let keep_until = case["keep_until"].as_str().unwrap().to_string();
    let span = chrono::DateTime::parse_from_rfc3339(&keep_until).unwrap()
        - chrono::DateTime::parse_from_rfc3339(&created).unwrap();
    assert_eq!(span, chrono::Duration::days(14), "keep_until is not created_at plus what the org keeps");
    assert_eq!(
        *case,
        json!({
            "schema": "graphify.case/v1",
            "org": "o",
            "pattern": { "id": id, "name": "Asked for a human", "criterion": "The caller asks for a human." },
            "call_id": "hit",
            "created_at": created,
            "keep_until": keep_until,
            "matched_by": ["rule"],
            "assistant_id": "front-desk",
            "turns": [
                { "role": "agent", "text": "Thanks for calling." },
                { "role": "user", "text": "I want to speak to a person." },
                { "role": "agent", "text": "I can help with that here." }
            ],
            "tool_calls": [ { "name": "lookupBooking", "failed": true, "arguments": "{\"ref\":\"A1\"}" } ],
            "observed": { "ended_reason": "caller_hung_up", "ended_group": "customer",
                          "transferred": false, "duration_s": 42.5 }
        })
    );
    assert_eq!(report.to_string(), "org o, pattern Asked for a human: exported 1 case");
    // The same pattern, by the id the dashboard shows for one nobody named.
    assert_eq!(f.cases("o", &format!("#{id}")).0, cases);
}

/// Absent is NULL: a call that reported nothing but its transcript-free self is a case
/// with no `turns`, no `tool_calls`, no `observed` — never an empty list or a zero — and
/// the report says a case has nothing to replay.
#[test]
fn what_a_call_did_not_report_is_not_in_its_case() {
    let mut f = fixture();
    f.import("o", &[json!({ "id": "bare", "created_at": now(), "ended_group": "timeout" })]);
    f.pattern("o", "Timed out", r#"{"ended_groups":["timeout"]}"#);

    let (cases, report) = f.cases("o", "Timed out");

    let keys: Vec<&str> = cases[0].as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        ["call_id", "created_at", "keep_until", "matched_by", "observed", "org", "pattern", "schema"]
    );
    assert_eq!(cases[0]["observed"], json!({ "ended_group": "timeout" }));
    assert_eq!(
        report.to_string(),
        "org o, pattern Timed out: exported 1 case\n\
         1 case without turns (no transcript was reported for the call)"
    );
}

/// D-5 on the way out: a matched call older than the org keeps is not written even if no
/// purge has run, and the report names it. One with no date cannot be aged and is counted.
#[test]
fn a_matched_call_past_retention_is_named_and_not_exported() {
    let mut f = fixture();
    f.import("o", &[asks("kept"), asks("old"), asks("undated")]);
    f.pattern("o", "p", HUMAN);
    f.exec("UPDATE calls SET created_at = '2020-01-01T00:00:00.000Z' WHERE id = 'old'");
    f.exec("UPDATE calls SET created_at = NULL WHERE id = 'undated'");

    let (cases, report) = f.cases("o", "p");

    assert_eq!(cases.iter().map(|c| c["call_id"].as_str().unwrap()).collect::<Vec<_>>(), ["kept"]);
    assert_eq!(
        report.to_string(),
        "org o, pattern p: exported 1 case\n\
         not exported: 1 matched call (older than the 14 days this org keeps): old\n\
         not exported: 1 matched call (no created_at, so no date it ages out on)"
    );

    // The org's own, shorter window decides, and `keep_until` follows it.
    f.exec("UPDATE orgs SET keep_days = 2");
    f.exec("UPDATE calls SET created_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-3 days') WHERE id = 'kept'");
    let (cases, report) = f.cases("o", "p");
    assert!(cases.is_empty());
    assert_eq!((report.aged_out.len(), report.keep_days), (2, 2));
}

/// A match whose call has been purged since is said, not skipped in silence.
#[test]
fn a_match_whose_call_is_gone_is_counted() {
    let mut f = fixture();
    f.import("o", &[asks("a"), asks("b")]);
    f.pattern("o", "p", HUMAN);
    f.exec("DELETE FROM calls WHERE id = 'b'");

    let (cases, report) = f.cases("o", "p");

    assert_eq!((cases.len(), report.gone), (1, 1));
    assert!(report.to_string().ends_with("not exported: 1 matched call (no longer stored)"));
}

/// The set stays with its org: a pattern is found only inside the org named, another
/// org's call with the same id is never read, and each line says where it is from.
#[test]
fn a_set_holds_one_orgs_calls_and_only_its_own_patterns() {
    let mut f = fixture();
    f.import("ours", &[asks("shared-id"), other("quiet")]);
    f.import("theirs", &[asks("shared-id"), asks("theirs-only"), asks("quiet")]);
    let ours = f.pattern("ours", "ours-p", HUMAN);
    let theirs = f.pattern("theirs", "theirs-p", HUMAN);
    // Stray match rows pointing this org's pattern at the other org's calls: one whose
    // id this org does not hold, and one whose id it holds on a call that did not match.
    for call in ["theirs-only", "quiet"] {
        f.exec(&format!(
            "INSERT INTO pattern_matches (pattern_id, org_id, call_id, source)
             VALUES ({ours}, (SELECT id FROM orgs WHERE name = 'theirs'), '{call}', 'rule')"
        ));
    }

    let (cases, report) = f.cases("ours", "ours-p");

    assert_eq!(cases.len(), 1);
    assert_eq!((cases[0]["org"].as_str(), cases[0]["call_id"].as_str()), (Some("ours"), Some("shared-id")));
    assert_eq!(report.gone, 2, "a stray match is not this org's call and is said so");

    let mut out = Vec::new();
    for wanted in ["theirs-p".to_string(), format!("#{theirs}")] {
        let err = regression::run(&f.db, "ours", &wanted, &mut out).unwrap_err();
        assert_eq!(err.to_string(), format!("org ours has no pattern {wanted:?}"));
    }
    let err = regression::run(&f.db, "typo", "ours-p", &mut out).unwrap_err();
    assert_eq!(err.to_string(), "no org named typo");
    assert!(out.is_empty());
}

/// Two patterns under one name are not guessed between.
#[test]
fn a_name_two_patterns_share_is_refused_with_their_ids() {
    let mut f = fixture();
    f.import("o", &[asks("a")]);
    let one = f.pattern("o", "dup", HUMAN);
    let two = f.pattern("o", "dup", HUMAN);

    let err = regression::run(&f.db, "o", "dup", &mut Vec::new()).unwrap_err();

    assert_eq!(
        err.to_string(),
        format!("org o has 2 patterns named \"dup\"; name one by id: #{one}, #{two}")
    );
}

/// A model's match and a rule's are both matches, and the case says which it was.
#[test]
fn a_case_says_what_matched_it() {
    let mut f = fixture();
    f.import("o", &[asks("both"), other("llm-only")]);
    let id = f.pattern("o", "p", HUMAN);
    for call in ["both", "llm-only"] {
        f.exec(&format!(
            "INSERT INTO pattern_matches (pattern_id, org_id, call_id, source)
             VALUES ({id}, (SELECT id FROM orgs WHERE name = 'o'), '{call}', 'llm')"
        ));
    }

    let (cases, _) = f.cases("o", "p");

    let by: Vec<(&str, &Value)> =
        cases.iter().map(|c| (c["call_id"].as_str().unwrap(), &c["matched_by"])).collect();
    assert!(by.contains(&("both", &json!(["llm", "rule"]))), "was: {by:?}");
    assert!(by.contains(&("llm-only", &json!(["llm"]))), "was: {by:?}");
}

/// It reads. No row changes, no rule is re-run, no job starts.
#[test]
fn a_regression_export_writes_nothing_to_the_database() {
    let mut f = fixture();
    f.import("o", &[asks("a"), other("b")]);
    f.pattern("o", "p", HUMAN);
    // A rule edited since the last count would match the other call if it were re-run.
    f.exec(r#"UPDATE patterns SET rule = '{"any_phrases":["hours"],"speaker":"user"}'"#);
    let tables = ["calls", "tool_calls", "patterns", "pattern_matches", "jobs", "spend"];
    let before: Vec<_> = tables.iter().map(|t| f.dump(t)).collect();

    let (cases, _) = f.cases("o", "p");

    assert_eq!(cases.len(), 1, "the set is the matches as last counted");
    assert_eq!(cases[0]["call_id"], "a", "the rule was re-run by an export");
    assert_eq!(before, tables.iter().map(|t| f.dump(t)).collect::<Vec<_>>());
}

/// The command: cases on standard output and nothing else there, the report on standard
/// error — and the file is not one `import` will take into any org.
#[test]
fn the_command_writes_cases_to_stdout_and_import_refuses_the_file() {
    use assert_cmd::Command;
    let mut f = fixture();
    f.import("demo", &[asks("a"), other("b")]);
    f.pattern("demo", "Asked for a human", HUMAN);
    let graphify = |args: &[&str]| {
        let mut c = Command::cargo_bin("graphify").unwrap();
        c.env("GRAPHIFY_DB", &f.path).args(args);
        c
    };

    let out = graphify(&["export", "--org", "demo", "--pattern", "Asked for a human"]).assert().success();

    let stdout = String::from_utf8_lossy(&out.get_output().stdout).to_string();
    assert_eq!(stdout.lines().count(), 1);
    let case: Value = serde_json::from_str(stdout.trim_end()).unwrap();
    assert_eq!(case["schema"], "graphify.case/v1");
    assert_eq!(
        String::from_utf8_lossy(&out.get_output().stderr),
        "org demo, pattern Asked for a human: exported 1 case\n"
    );

    let file = f._dir.path().join("cases.jsonl");
    std::fs::write(&file, &stdout).unwrap();
    let refused = graphify(&["import", "--org", "elsewhere", "--create", "--file", file.to_str().unwrap()])
        .assert()
        .failure();
    let said = String::from_utf8_lossy(&refused.get_output().stderr).to_string();
    assert!(said.contains("has a key this format does not know"), "was: {said}");
    let conn = Connection::open(&f.path).unwrap();
    let calls: i64 = conn.query_row("SELECT count(*) FROM calls", [], |r| r.get(0)).unwrap();
    let orgs: i64 = conn.query_row("SELECT count(*) FROM orgs", [], |r| r.get(0)).unwrap();
    assert_eq!((calls, orgs), (2, 1), "a case was read back in as a call");

    let out = graphify(&["export", "--org", "demo", "--pattern", "typo"]).assert().failure();
    assert!(out.get_output().stdout.is_empty());
}
