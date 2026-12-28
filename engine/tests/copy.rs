//! S-152: copy a pattern to another org.
//!
//! The rule this file exists for: **a pattern copied to another org never carries the
//! first org's calls, labels or matches with it**, and the number that says how good the
//! rule is — `agreement` — is never carried either. It is measured again, on the other
//! org's own calls, by a labelling job that shows its price and waits for a go.
//!
//! S-155: that job writes down what it measured when it finishes. The go is the last
//! thing anybody has to send, so a browser that goes away after it loses nothing.

use graphify::auth::Auth;
use graphify::copy::{self, Ask, Refused};
use graphify::db::{Call, Db, ToolCall};
use graphify::jobs;
use graphify::secrets::Secrets;
use graphify::server::{router, App};
use rusqlite::params;
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;
use tempfile::TempDir;

const CRITERION: &str = "the caller asked for a person";
const PLAN: &str = r#"{"rows":[{"if_":"asked for a person","then":"counts"}],"questions":[],"confidence":0.97,"expressible":true,"reason":""}"#;
const RULE: &str = r#"{"any_phrases":["real human"],"speaker":"user"}"#;

struct World {
    _dir: TempDir,
    db: Db,
    /// A pulled org with a learned pattern, its labels and its matches.
    home: i64,
    /// An org filled from a file, with calls of its own and no pattern.
    away: i64,
    pattern: i64,
}

fn call(db: &Db, org: i64, id: &str, transcript: Option<&str>, minutes_ago: i64) {
    let at = chrono::Utc::now() - chrono::TimeDelta::minutes(minutes_ago);
    db.upsert_call(&Call {
        id: id.into(),
        org_id: org,
        created_at: Some(at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
        transcript: transcript.map(str::to_string),
        ended_reason: Some("customer-ended-call".into()),
        ended_group: Some("customer".into()),
        ..Call::default()
    })
    .unwrap();
}

fn world_in(dir: TempDir) -> World {
    let mut db = Db::open(dir.path().join("graphify.db")).unwrap();
    let home = db.create_org("acme").unwrap();
    let away = db.create_org_as("imports", "file").unwrap();

    call(&db, home, "h1", Some("User: get me a real human"), 3);
    call(&db, home, "h2", Some("AI: how can I help?\nUser: book me in"), 2);
    // The same id in both orgs, on purpose: an id names a call only inside an org.
    call(&db, home, "shared", Some("User: a real human please"), 1);
    call(&db, away, "shared", Some("User: just checking my balance"), 1);
    call(&db, away, "a1", Some("User: I want a real human"), 2);
    call(&db, away, "a2", Some("AI: I can get you a real human\nUser: no thanks"), 3);
    call(&db, away, "a3", None, 4);

    db.conn()
        .execute(
            "INSERT INTO patterns (org_id, name, criterion, assistant_ids, plan, rule, chart, model,
                                   mode, daily_cap_usd, sample_size, agreement, created_at)
             VALUES (?1, 'wants a person', ?2, '[\"asst-home\"]', ?3, ?4,
                     '{\"kind\":\"Line\",\"title\":\"Asked for a person\"}', 'sonnet',
                     'hybrid', 7.5, 3, 0.9, '2026-12-01T00:00:00.000Z')",
            params![home, CRITERION, PLAN, RULE],
        )
        .unwrap();
    let pattern = db.conn().last_insert_rowid();
    for (id, llm) in [("h1", 1), ("h2", 0), ("shared", 1)] {
        db.conn()
            .execute(
                "INSERT INTO pattern_labels (pattern_id, org_id, call_id, llm_match, rule_match, evidence)
                 VALUES (?1, ?2, ?3, ?4, ?4, 'a line only this org heard')",
                params![pattern, home, id, llm],
            )
            .unwrap();
    }
    db.replace_rule_matches(pattern, &["h1".to_string(), "shared".to_string()]).unwrap();
    db.conn()
        .execute(
            "INSERT INTO pattern_matches (pattern_id, org_id, call_id, source) VALUES (?1, ?2, 'h1', 'llm')",
            params![pattern, home],
        )
        .unwrap();

    World { _dir: dir, db, home, away, pattern }
}

fn world() -> World {
    world_in(tempfile::tempdir().unwrap())
}

fn count(db: &Db, sql: &str, id: i64) -> i64 {
    db.conn().query_row(sql, [id], |r| r.get(0)).unwrap()
}

fn text(db: &Db, sql: &str, id: i64) -> Option<String> {
    db.conn().query_row(sql, [id], |r| r.get(0)).unwrap()
}

// --- what crosses, and what does not ---------------------------------------------------

/// The acceptance, and the Must-never. With the copy made to carry `agreement` and
/// `sample_size` (two more columns in `Db::copy_pattern`) the first block fails; with it
/// made to copy `pattern_labels` the second does.
#[test]
fn a_copy_carries_the_definition_and_nothing_the_pattern_found() {
    let mut w = world();

    let made = copy::copy(&mut w.db, w.pattern, w.away).unwrap();
    let copy = w.db.pattern(made.id).unwrap().unwrap();
    let original = w.db.pattern(w.pattern).unwrap().unwrap();

    // The definition.
    assert_eq!(copy.org_id, Some(w.away));
    assert_eq!(copy.name, original.name);
    assert_eq!(copy.criterion, original.criterion);
    assert_eq!(copy.plan, original.plan);
    assert_eq!(copy.rule, original.rule);
    assert_eq!(copy.chart, original.chart);
    assert_eq!(copy.model, original.model);
    // "Learned on" is when the model learned it, which is not the day it was copied.
    assert_eq!(copy.created_at, original.created_at);

    // Not the measurement: NULL, which the screen draws as a dash, and never 0.
    assert_eq!(copy.agreement, None);
    assert_eq!(copy.sample_size, None);
    // Not the first org's agents, and not its spending.
    assert_eq!(copy.assistant_ids.as_deref(), Some("[]"));
    assert_eq!(copy.mode.as_deref(), Some("free"));
    assert_eq!(copy.daily_cap_usd, Some(1.0));

    // No label came with it.
    assert_eq!(count(&w.db, "SELECT count(*) FROM pattern_labels WHERE pattern_id = ?1", made.id), 0);
    // Every match it has is the other org's own call, found there by the rule, just now.
    let matched: Vec<(i64, String, String)> = w
        .db
        .conn()
        .prepare("SELECT org_id, call_id, source FROM pattern_matches WHERE pattern_id = ?1 ORDER BY call_id")
        .unwrap()
        .query_map([made.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(matched, [(w.away, "a1".to_string(), "rule".to_string())]);
    assert_eq!((made.matched, made.of), (1, 4));
}

/// The first org's pattern is exactly what it was.
#[test]
fn the_original_is_not_touched() {
    let mut w = world();
    let before = format!("{:?}", w.db.pattern(w.pattern).unwrap());

    copy::copy(&mut w.db, w.pattern, w.away).unwrap();

    assert_eq!(format!("{:?}", w.db.pattern(w.pattern).unwrap()), before);
    assert_eq!(count(&w.db, "SELECT count(*) FROM pattern_labels WHERE pattern_id = ?1", w.pattern), 3);
    assert_eq!(count(&w.db, "SELECT count(*) FROM pattern_matches WHERE pattern_id = ?1", w.pattern), 3);
    assert_eq!(w.db.list_patterns(w.home).unwrap().len(), 1);
    assert_eq!(w.db.list_patterns(w.away).unwrap().len(), 1);
}

/// `shared` is a match in the first org and exists, with other words, in the second. The
/// copy's count is of the second org's call, which does not match.
#[test]
fn a_call_id_both_orgs_hold_is_counted_as_the_other_orgs_call() {
    let mut w = world();

    let made = copy::copy(&mut w.db, w.pattern, w.away).unwrap();

    assert_eq!(
        count(&w.db, "SELECT count(*) FROM pattern_matches WHERE pattern_id = ?1 AND call_id = 'shared'", made.id),
        0
    );
}

#[test]
fn a_copy_is_refused_where_there_is_nothing_to_copy_or_nowhere_to_put_it() {
    let mut w = world();

    assert!(matches!(copy::copy(&mut w.db, w.pattern, w.home), Err(Refused::Bad(m)) if m.contains("another one")));
    assert!(matches!(copy::copy(&mut w.db, w.pattern, 99), Err(Refused::Missing(m)) if m.contains("no org 99")));
    assert!(matches!(copy::copy(&mut w.db, 99, w.away), Err(Refused::Missing(m)) if m.contains("no pattern 99")));

    w.db.conn().execute("UPDATE patterns SET rule = NULL WHERE id = ?1", [w.pattern]).unwrap();
    assert!(matches!(copy::copy(&mut w.db, w.pattern, w.away), Err(Refused::Conflict(m)) if m.contains("no rule")));
    // A refusal wrote nothing.
    assert_eq!(w.db.list_patterns(w.away).unwrap().len(), 0);
}

// --- what will not mean the same there -------------------------------------------------

#[test]
fn a_copy_says_which_words_will_not_mean_there_what_they_meant_here() {
    let mut w = world();
    assert_eq!(copy::copy(&mut w.db, w.pattern, w.away).unwrap().warnings, Vec::<String>::new());

    // The first org's provider's own codes (S-151), and a tool only the first org has.
    w.db.conn()
        .execute(
            "UPDATE patterns SET rule = ?2 WHERE id = ?1",
            params![
                w.pattern,
                r#"{"ended_reasons":["customer-ended-call"],"tool_called":["bookAppointment","lookup"]}"#
            ],
        )
        .unwrap();
    w.db.replace_tool_calls(
        w.away,
        "a1",
        &[ToolCall { name: Some("Lookup".into()), ..ToolCall::default() }],
    )
    .unwrap();

    let warnings = copy::copy(&mut w.db, w.pattern, w.away).unwrap().warnings;

    assert_eq!(warnings.len(), 2, "{warnings:?}");
    assert!(warnings[0].contains("customer-ended-call") && warnings[0].contains("own codes"), "{warnings:?}");
    assert!(warnings[1].contains("bookAppointment") && warnings[1].contains("imports"), "{warnings:?}");
    // `lookup` is a tool the other org's calls did invoke, whatever its capitals.
    assert!(!warnings[1].contains("lookup"), "{warnings:?}");
}

// --- the check: built, priced, and only then read --------------------------------------

fn ask() -> Ask<'static> {
    Ask { model: "sonnet", max_usd: 2.0, last: None }
}

/// The request is for the pattern's own org's calls and the pattern's own question, and
/// building it starts nothing and writes nothing.
#[test]
fn a_check_is_a_labelling_of_the_patterns_own_orgs_calls() {
    let mut w = world();
    let made = copy::copy(&mut w.db, w.pattern, w.away).unwrap();
    let jobs_before = count(&w.db, "SELECT count(*) + ?1 * 0 FROM jobs", 0);

    let check = copy::check(&w.db, made.id, &ask()).unwrap();

    assert_eq!(check.org_id, w.away);
    assert_eq!(check.body["org_id"], json!(w.away));
    assert_eq!(check.body["criterion"], json!(CRITERION));
    assert_eq!(check.body["plan"], serde_json::from_str::<Value>(PLAN).unwrap());
    assert_eq!((check.body["model"].clone(), check.body["max_usd"].clone()), (json!("sonnet"), json!(2.0)));
    // Newest first; `a3` has no transcript and is not sent; no id of the first org's.
    assert_eq!(check.body["call_ids"], json!(["shared", "a1", "a2"]));
    assert_eq!(check.calls, 3);
    // No `pattern_id`: the brain stores nothing on its own; `record` does, after the go.
    assert!(check.body.get("pattern_id").is_none());

    assert_eq!(count(&w.db, "SELECT count(*) + ?1 * 0 FROM jobs", 0), jobs_before);
    assert_eq!(count(&w.db, "SELECT count(*) FROM pattern_labels WHERE pattern_id = ?1", made.id), 0);
}

#[test]
fn a_check_is_refused_without_a_cap_a_sample_or_anything_to_read() {
    let mut w = world();
    let made = copy::copy(&mut w.db, w.pattern, w.away).unwrap();

    for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let asked = Ask { max_usd: bad, ..ask() };
        assert!(matches!(copy::check(&w.db, made.id, &asked), Err(Refused::Bad(m)) if m.contains("max_usd")), "{bad}");
    }
    for bad in [0, copy::MAX_SAMPLE + 1] {
        let asked = Ask { last: Some(bad), ..ask() };
        assert!(matches!(copy::check(&w.db, made.id, &asked), Err(Refused::Bad(m)) if m.contains("last")), "{bad}");
    }
    assert_eq!(copy::check(&w.db, made.id, &Ask { last: Some(1), ..ask() }).unwrap().calls, 1);

    w.db.conn().execute("UPDATE calls SET transcript = NULL WHERE org_id = ?1", [w.away]).unwrap();
    assert!(matches!(copy::check(&w.db, made.id, &ask()), Err(Refused::Conflict(m)) if m.contains("no calls with a transcript")));
}

// --- the record: this org's labels, this pattern's question ----------------------------

/// A finished labelling job, written straight into `jobs` as the engine would leave it.
fn finished(db: &Db, org: i64, criterion: &str, labels: Value) -> i64 {
    let input = json!({ "org": org, "body": {
        "criterion": criterion, "plan": serde_json::from_str::<Value>(PLAN).unwrap(),
        "call_ids": [], "model": "sonnet", "max_usd": 2.0, "org_id": org,
    }});
    let id = db.create_job("label", jobs::RUNNING, org, &input.to_string(), &graphify::now()).unwrap();
    db.conn()
        .execute(
            "UPDATE jobs SET status = 'done', output = ?2, finished_at = ?3 WHERE id = ?1",
            params![id, json!({ "labels": labels, "usd": 0.01 }).to_string(), graphify::now()],
        )
        .unwrap();
    id
}

fn away_labels() -> Value {
    json!([
        { "call_id": "a1", "match": true, "evidence": "I want a real human" },
        { "call_id": "a2", "match": false, "evidence": "no thanks" },
        // The labeller says yes; the rule, which wants the words, says no.
        { "call_id": "shared", "match": true, "evidence": "just checking my balance" },
    ])
}

#[test]
fn recording_measures_the_rule_on_this_orgs_calls_and_writes_it_on_this_orgs_pattern() {
    let mut w = world();
    let made = copy::copy(&mut w.db, w.pattern, w.away).unwrap();
    let job = finished(&w.db, w.away, CRITERION, away_labels());

    let r = copy::record(&mut w.db, made.id, job).unwrap();

    assert_eq!((r.agreed, r.of, r.matched_by_rule, r.matched_by_model, r.gone), (2, 3, 1, 2, 0));
    assert!((r.agreement - 2.0 / 3.0).abs() < 1e-9);

    let copy = w.db.pattern(made.id).unwrap().unwrap();
    assert_eq!(copy.sample_size, Some(3));
    assert!((copy.agreement.unwrap() - 2.0 / 3.0).abs() < 1e-9);
    // Per org: the original keeps the figure its own sample gave it.
    let original = w.db.pattern(w.pattern).unwrap().unwrap();
    assert_eq!((original.agreement, original.sample_size), (Some(0.9), Some(3)));

    let rows: Vec<(i64, String, bool, bool)> = w
        .db
        .conn()
        .prepare("SELECT org_id, call_id, llm_match, rule_match FROM pattern_labels WHERE pattern_id = ?1 ORDER BY call_id")
        .unwrap()
        .query_map([made.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        rows,
        [
            (w.away, "a1".to_string(), true, true),
            (w.away, "a2".to_string(), false, false),
            (w.away, "shared".to_string(), true, false),
        ]
    );
    assert_eq!(
        text(&w.db, "SELECT evidence FROM pattern_labels WHERE pattern_id = ?1 AND call_id = 'shared'", made.id).as_deref(),
        Some("just checking my balance")
    );
}

#[test]
fn recording_the_same_job_twice_writes_the_same_rows_once() {
    let mut w = world();
    let made = copy::copy(&mut w.db, w.pattern, w.away).unwrap();
    let job = finished(&w.db, w.away, CRITERION, away_labels());

    let first = copy::record(&mut w.db, made.id, job).unwrap();
    let second = copy::record(&mut w.db, made.id, job).unwrap();

    assert_eq!(first, second);
    assert_eq!(count(&w.db, "SELECT count(*) FROM pattern_labels WHERE pattern_id = ?1", made.id), 3);
}

/// The Must-never from the other side: labels bought on one org's calls are never written
/// on another org's pattern, whoever asks. With the org comparison removed from
/// `labels_for` the first assertion fails.
#[test]
fn another_orgs_labels_are_never_recorded_on_this_orgs_pattern() {
    let mut w = world();
    let made = copy::copy(&mut w.db, w.pattern, w.away).unwrap();
    let home_job = finished(&w.db, w.home, CRITERION, json!([{ "call_id": "shared", "match": true }]));

    let refused = copy::record(&mut w.db, made.id, home_job);

    assert!(matches!(refused, Err(Refused::Conflict(m)) if m.contains("another org's calls")));
    assert_eq!(count(&w.db, "SELECT count(*) FROM pattern_labels WHERE pattern_id = ?1", made.id), 0);
    assert_eq!(w.db.pattern(made.id).unwrap().unwrap().agreement, None);
}

#[test]
fn a_job_that_is_not_a_finished_labelling_of_this_question_is_not_recorded() {
    let mut w = world();
    let made = copy::copy(&mut w.db, w.pattern, w.away).unwrap();

    let other_question = finished(&w.db, w.away, "the caller was rude", away_labels());
    assert!(matches!(copy::record(&mut w.db, made.id, other_question), Err(Refused::Conflict(m)) if m.contains("different criterion")));

    let waiting = finished(&w.db, w.away, CRITERION, away_labels());
    w.db.conn().execute("UPDATE jobs SET status = 'waiting' WHERE id = ?1", [waiting]).unwrap();
    assert!(matches!(copy::record(&mut w.db, made.id, waiting), Err(Refused::Conflict(m)) if m.contains("is waiting")));

    let a_plan = finished(&w.db, w.away, CRITERION, away_labels());
    w.db.conn().execute("UPDATE jobs SET kind = 'plan' WHERE id = ?1", [a_plan]).unwrap();
    assert!(matches!(copy::record(&mut w.db, made.id, a_plan), Err(Refused::Bad(m)) if m.contains("not a labelling")));

    let empty = finished(&w.db, w.away, CRITERION, json!([]));
    assert!(matches!(copy::record(&mut w.db, made.id, empty), Err(Refused::Conflict(m)) if m.contains("labelled no calls")));

    assert!(matches!(copy::record(&mut w.db, made.id, 9999), Err(Refused::Missing(_))));
    assert_eq!(w.db.pattern(made.id).unwrap().unwrap().agreement, None);
}

/// A call retention took between the go and the record is left out of the figure, and
/// said — not counted as a disagreement, and not as an agreement.
#[test]
fn a_labelled_call_that_is_gone_is_left_out_and_counted_as_gone() {
    let mut w = world();
    let made = copy::copy(&mut w.db, w.pattern, w.away).unwrap();
    let job = finished(&w.db, w.away, CRITERION, away_labels());
    w.db.conn().execute("DELETE FROM calls WHERE org_id = ?1 AND id = 'shared'", [w.away]).unwrap();

    let r = copy::record(&mut w.db, made.id, job).unwrap();

    assert_eq!((r.agreed, r.of, r.gone), (2, 2, 1));
    assert_eq!(w.db.pattern(made.id).unwrap().unwrap().sample_size, Some(2));
}

// --- over the wire: the price, the go, and nothing before it ---------------------------

const RECORD: &str = "#!/bin/sh\nhere=$(dirname \"$0\")\n";

/// A brain that reads the request, prints a price, waits for the go, then labels the
/// other org's three calls.
const LABELS: &str = r#"
read -r request
printf '%s\n' "$request" > "$here/request.json"
echo "ESTIMATE 0.0428"
read -r go
if [ "$go" != "GO" ]; then exit 1; fi
echo "went" > "$here/went.txt"
echo '{"labels":[{"call_id":"a1","match":true,"evidence":"I want a real human"},{"call_id":"a2","match":false,"evidence":"no thanks"},{"call_id":"shared","match":true,"evidence":"just checking my balance"}],"usd":0.0123,"stopped":null}'
"#;

struct Served {
    base: String,
    dir: std::path::PathBuf,
    /// The database file, for a second connection on it.
    store: std::path::PathBuf,
    home: i64,
    away: i64,
    pattern: i64,
    _keep: (TempDir, TempDir),
}

impl Served {
    /// A second connection on the same file: for asking what landed, and for changing
    /// something under a job while it is parked on its price.
    fn db(&self) -> Db {
        Db::open(&self.store).unwrap()
    }
}

async fn served() -> Served {
    served_with(LABELS, "").await
}

/// A server whose brain is the script `brain`, over the world after `sql` has been run on
/// it. The SQL is how a test makes one table refuse a write (see `engine/tests/jobs.rs`).
async fn served_with(brain: &str, sql: &str) -> Served {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_path_buf();
    let script = path.join("brain.sh");
    std::fs::write(&script, format!("{RECORD}{brain}")).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

    let keep = tempfile::tempdir().unwrap();
    let store = keep.path().join("graphify.db");
    let w = world_in(keep);
    let (home, away, pattern) = (w.home, w.away, w.pattern);
    let World { _dir: keep, db, .. } = w;
    db.conn().execute_batch(sql).unwrap();
    let secrets = Secrets::open(path.join(".secret")).unwrap();
    let app = App::new(db, secrets, Auth::new(None))
        .with_brain(script.to_string_lossy())
        .with_job_clocks(Duration::from_secs(600), Duration::from_secs(600));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router(app)).await.unwrap() });
    Served { base: format!("http://{addr}"), dir: path, store, home, away, pattern, _keep: (keep, dir) }
}

async fn send(method: reqwest::Method, url: &str, body: Value) -> (u16, Value) {
    let res = reqwest::Client::new().request(method, url).json(&body).send().await.unwrap();
    (res.status().as_u16(), res.json().await.unwrap_or(Value::Null))
}

async fn post(url: &str, body: Value) -> (u16, Value) {
    send(reqwest::Method::POST, url, body).await
}

async fn job_until(s: &Served, id: i64, want: &str) -> Value {
    for _ in 0..1500 {
        let (_, body) = send(reqwest::Method::GET, &format!("{}/api/jobs/{id}", s.base), Value::Null).await;
        if body["status"] == want {
            return body;
        }
        assert!(body["finished_at"].is_null(), "job {id} ended instead of reaching {want}: {body}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("job {id} never reached {want}");
}

fn went(dir: &Path) -> bool {
    dir.join("went.txt").exists()
}

/// The whole path a person takes, and where the money is: copy (free), check (a price and
/// nothing read), go (the read). The record that used to follow is still answered.
#[tokio::test]
async fn a_copy_is_free_and_its_check_reads_nothing_until_the_go() {
    let s = served().await;

    // Copy. No job, no brain.
    let (status, made) = post(&format!("{}/api/patterns/{}/copy", s.base, s.pattern), json!({ "org": s.away })).await;
    assert_eq!(status, 201, "{made}");
    let copy = made["pattern"]["id"].as_i64().unwrap();
    assert_eq!(made["pattern"]["org_id"], json!(s.away));
    assert_eq!(made["pattern"]["agreement"], Value::Null);
    assert_eq!(made["pattern"]["sample_size"], Value::Null);
    assert_eq!((made["matched"].clone(), made["of"].clone()), (json!(1), json!(4)));
    assert!(!s.dir.join("request.json").exists(), "a copy started the brain");

    // Check. A job that parks on its price.
    let (status, started) =
        post(&format!("{}/api/patterns/{copy}/check", s.base), json!({ "model": "sonnet", "max_usd": 2.0 })).await;
    assert_eq!(status, 202, "{started}");
    assert_eq!(started["calls"], json!(3));
    let job = started["id"].as_i64().unwrap();
    let parked = job_until(&s, job, jobs::WAITING).await;
    assert_eq!(parked["estimate_usd"], json!(0.0428));
    assert_eq!(parked["cost_usd"], json!(0.0));

    // Nothing has been read, and nothing can be recorded off a job nobody approved.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!went(&s.dir), "the brain read calls without a go");
    let (early, why) = post(&format!("{}/api/patterns/{copy}/agreement", s.base), json!({ "job": job })).await;
    assert_eq!(early, 409, "{why}");
    assert!(why["error"].as_str().unwrap().contains("is waiting"), "{why}");

    // What the brain was asked: the other org's calls and the pattern's own question.
    let asked: Value = serde_json::from_str(&std::fs::read_to_string(s.dir.join("request.json")).unwrap()).unwrap();
    assert_eq!(asked["org_id"], json!(s.away));
    assert_eq!(asked["criterion"], json!(CRITERION));
    assert_eq!(asked["call_ids"], json!(["shared", "a1", "a2"]));

    // The go, and only then the read.
    let (status, _) = post(&format!("{}/api/jobs/{job}/go", s.base), json!({})).await;
    assert_eq!(status, 200);
    job_until(&s, job, jobs::DONE).await;
    assert!(went(&s.dir));

    // The third request, which an older client still sends. Free, and it is this org's
    // figure — already written by the job's own finish (S-155), and written again as it was.
    let (status, r) = post(&format!("{}/api/patterns/{copy}/agreement", s.base), json!({ "job": job })).await;
    assert_eq!(status, 200, "{r}");
    assert_eq!((r["agreed"].clone(), r["of"].clone()), (json!(2), json!(3)));
    assert_eq!(r["pattern"]["sample_size"], json!(3));
}

#[tokio::test]
async fn the_routes_say_what_is_wrong_with_the_status_it_deserves() {
    let s = served().await;
    let copy_to = |pattern: i64, org: i64| post_owned(format!("{}/api/patterns/{pattern}/copy", s.base), json!({ "org": org }));

    assert_eq!(copy_to(s.pattern, 99).await.0, 404);
    assert_eq!(copy_to(99, s.away).await.0, 404);
    assert_eq!(copy_to(s.pattern, 1).await.0, 400);
    // An unknown key is refused rather than ignored: `{"orgs": 2}` must not copy anywhere.
    let (status, _) = post(&format!("{}/api/patterns/{}/copy", s.base, s.pattern), json!({ "org": s.away, "labels": true })).await;
    assert!(status == 400 || status == 422, "{status}");

    let (status, why) =
        post(&format!("{}/api/patterns/{}/check", s.base, s.pattern), json!({ "model": "sonnet", "max_usd": 0 })).await;
    assert_eq!(status, 400, "{why}");
    assert!(!s.dir.join("request.json").exists(), "a refused check started the brain");
}

async fn post_owned(url: String, body: Value) -> (u16, Value) {
    post(&url, body).await
}

// --- S-155: the job's own finish writes the agreement ----------------------------------

/// A brain the cap stopped before it labelled anything: a result, no labels, no cost.
const NO_LABELS: &str = r#"
read -r request
echo "ESTIMATE 0.0428"
read -r go
if [ "$go" != "GO" ]; then exit 1; fi
echo '{"labels":[],"usd":0,"stopped":"cap"}'
"#;

/// A brain that takes the go and falls over, having said what it had spent by then.
const FALLS_OVER: &str = r#"
read -r request
echo "ESTIMATE 0.0428"
read -r go
if [ "$go" != "GO" ]; then exit 1; fi
echo "the model's answer would not parse" >&2
echo '{"usd":0.0050}'
exit 1
"#;

/// The figure cannot be written on a pattern: `agreement` is only ever set by a record.
/// SQLite told to fail by SQL, as `engine/tests/jobs.rs` does it.
const NO_FIGURE: &str = "CREATE TRIGGER no_figure BEFORE UPDATE OF agreement ON patterns
   BEGIN SELECT RAISE(ABORT, 'the pattern is not writable'); END;";

/// The close cannot be written: `finished_at` is only ever set by the close.
const NO_CLOSE: &str = "CREATE TRIGGER no_close BEFORE UPDATE OF finished_at ON jobs
   BEGIN SELECT RAISE(ABORT, 'the row is not writable'); END;";

/// Every write a record makes leaves a mark as it lands: one per label row put on a
/// pattern, one per figure set on one. "Once" is then something a test can count.
const COUNTED: &str = "CREATE TABLE written (what TEXT);
   CREATE TRIGGER label_written AFTER INSERT ON pattern_labels
   BEGIN INSERT INTO written VALUES ('label'); END;
   CREATE TRIGGER figure_written AFTER UPDATE OF agreement ON patterns
   BEGIN INSERT INTO written VALUES ('figure'); END;";

/// A brain that labels the three calls and does not say what that cost.
const NO_COST: &str = r#"
read -r request
echo "ESTIMATE 0.0428"
read -r go
if [ "$go" != "GO" ]; then exit 1; fi
echo '{"labels":[{"call_id":"a1","match":true},{"call_id":"a2","match":false},{"call_id":"shared","match":false}],"stopped":null}'
"#;

/// A brain that takes the go, says what it has spent so far, and is still reading.
const STILL_READING: &str = r#"
read -r request
echo "ESTIMATE 0.0428"
read -r go
if [ "$go" != "GO" ]; then exit 1; fi
echo "SPENT 0.004000" >&2
exec sleep 300
"#;

async fn get(url: &str) -> (u16, Value) {
    send(reqwest::Method::GET, url, Value::Null).await
}

/// How many label rows and how many figures have been written since `COUNTED` was set up.
fn written(db: &Db) -> (i64, i64) {
    let of = |what: &str| -> i64 {
        db.conn().query_row("SELECT count(*) FROM written WHERE what = ?1", [what], |r| r.get(0)).unwrap()
    };
    (of("label"), of("figure"))
}

/// Wait for a job's log to say `words`, and answer the job as it then is. For a job whose
/// row is not going to move.
async fn job_saying(s: &Served, id: i64, words: &str) -> Value {
    for _ in 0..1500 {
        let job = get(&format!("{}/api/jobs/{id}", s.base)).await.1;
        if job["log"].as_str().is_some_and(|log| log.contains(words)) {
            return job;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("job {id} never said {words:?}");
}

/// Copy the pattern to the other org and start its check. Answers the copy and the job
/// once the job is parked on its price, having read nothing.
async fn parked_check(s: &Served) -> (i64, i64) {
    let (status, made) = post(&format!("{}/api/patterns/{}/copy", s.base, s.pattern), json!({ "org": s.away })).await;
    assert_eq!(status, 201, "{made}");
    let copy = made["pattern"]["id"].as_i64().unwrap();
    let (status, started) =
        post(&format!("{}/api/patterns/{copy}/check", s.base), json!({ "model": "sonnet", "max_usd": 2.0 })).await;
    assert_eq!(status, 202, "{started}");
    let job = started["id"].as_i64().unwrap();
    job_until(s, job, jobs::WAITING).await;
    (copy, job)
}

/// Say go and wait for the job to end as `ends`. The go is the last thing a browser sends.
async fn told_to_go(s: &Served, job: i64, ends: &str) -> Value {
    let (status, said) = post(&format!("{}/api/jobs/{job}/go", s.base), json!({})).await;
    assert_eq!(status, 200, "{said}");
    job_until(s, job, ends).await
}

/// One pattern, as the list gives it to the browser.
async fn listed(s: &Served, org: i64, id: i64) -> Value {
    let (status, rows) = get(&format!("{}/api/patterns?org={org}", s.base)).await;
    assert_eq!(status, 200, "{rows}");
    rows.as_array().unwrap().iter().find(|p| p["id"] == json!(id)).cloned().unwrap_or(Value::Null)
}

/// A pattern's label rows: whose call, which call, what the model said, what the rule said.
fn label_rows(db: &Db, pattern: i64) -> Vec<(i64, String, bool, bool)> {
    db.conn()
        .prepare("SELECT org_id, call_id, llm_match, rule_match FROM pattern_labels WHERE pattern_id = ?1 ORDER BY call_id")
        .unwrap()
        .query_map([pattern], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// A pattern's figure: `(agreement, sample_size)`. `None` for a pattern that is gone.
fn figure(db: &Db, pattern: i64) -> Option<(Option<f64>, Option<i64>)> {
    db.pattern(pattern).unwrap().map(|p| (p.agreement, p.sample_size))
}

/// What an org was charged on the day a job closed. The day is the row's own, so a test
/// that runs across midnight still asks about the right one.
fn charged(db: &Db, org: i64, job: &Value) -> f64 {
    db.spend_on(&job["finished_at"].as_str().unwrap()[..10], org).unwrap()
}

fn note(job: &Value) -> &str {
    job["note"].as_str().unwrap_or_default()
}

/// The step's test. Start, go, and nothing else: by the time the job reads `done` the
/// pattern carries this org's figure and its label rows, written once, and the engine has
/// said so on the job. Without the record in the job's own finish the pattern still reads
/// NULL here.
#[tokio::test]
async fn a_check_that_finishes_has_written_its_own_agreement_once() {
    let s = served_with(LABELS, COUNTED).await;
    let (copy, job) = parked_check(&s).await;
    assert_eq!(written(&s.db()), (0, 0), "a copy, or a price, wrote a measurement");
    // Parked on its price: nothing is measured, which is NULL and not 0.
    let before = listed(&s, s.away, copy).await;
    assert_eq!((before["agreement"].clone(), before["sample_size"].clone()), (Value::Null, Value::Null));

    let done = told_to_go(&s, job, jobs::DONE).await;

    // No third request was sent, and the list the browser reads has the figure.
    let after = listed(&s, s.away, copy).await;
    assert_eq!(after["sample_size"], json!(3), "{after}");
    assert!((after["agreement"].as_f64().unwrap_or(-1.0) - 2.0 / 3.0).abs() < 1e-9, "{after}");
    let db = s.db();
    assert_eq!(
        label_rows(&db, copy),
        [
            (s.away, "a1".to_string(), true, true),
            (s.away, "a2".to_string(), false, false),
            (s.away, "shared".to_string(), true, false),
        ]
    );
    // Once: three label rows and one figure landed, not six and two.
    assert_eq!(written(&db), (3, 1));
    // The engine's own sentence about this ending says what it wrote, and where — whole,
    // because the screen shows it as it is — and the log carries the same words.
    assert_eq!(
        note(&done),
        format!(
            "this check is written on pattern {copy}: the rule and the model agree on 2 of 3 calls; \
             the rule matched 1 and the model 2"
        ),
        "{done}"
    );
    assert!(note(&done).starts_with(copy::WRITTEN), "{done}");
    assert!(done["log"].as_str().unwrap().contains(note(&done)), "{done}");
    // One close: the cost is on the row and in the ledger, once.
    assert_eq!(done["cost_usd"], json!(0.0123));
    assert_eq!(charged(&db, s.away, &done), 0.0123);
    // The row says which pattern it was a check of. The brain was never told.
    let input: Value = serde_json::from_str(db.job(job).unwrap().unwrap().input.as_deref().unwrap()).unwrap();
    assert_eq!(input["pattern"], json!(copy), "{input}");
    let asked: Value = serde_json::from_str(&std::fs::read_to_string(s.dir.join("request.json")).unwrap()).unwrap();
    assert!(asked.get("pattern").is_none() && asked.get("pattern_id").is_none(), "{asked}");
    // The first org's pattern keeps the figure its own sample gave it, and its own rows.
    assert_eq!(figure(&db, s.pattern), Some((Some(0.9), Some(3))));
    assert!(label_rows(&db, s.pattern).iter().all(|row| row.0 == s.home));
}

/// An older client still sends the third request. It is answered as it always was, finds
/// the figure already there, and changes nothing: the same rows, once.
#[tokio::test]
async fn recording_a_finished_check_again_through_the_route_changes_nothing() {
    let s = served().await;
    let (copy, job) = parked_check(&s).await;
    told_to_go(&s, job, jobs::DONE).await;
    let db = s.db();
    let (rows, was) = (label_rows(&db, copy), figure(&db, copy));
    assert_eq!(rows.len(), 3, "the job wrote no label rows of its own");

    for _ in 0..2 {
        let (status, r) = post(&format!("{}/api/patterns/{copy}/agreement", s.base), json!({ "job": job })).await;
        assert_eq!(status, 200, "{r}");
        assert_eq!((r["agreed"].clone(), r["of"].clone(), r["gone"].clone()), (json!(2), json!(3), json!(0)));
        assert_eq!(r["pattern"]["sample_size"], json!(3));
    }

    assert_eq!(label_rows(&db, copy), rows);
    assert_eq!(figure(&db, copy), was);
}

/// S-152's rule about a call retention took, at the place the record now happens: the
/// call is left out of both sides of the figure, counted, and the count is said.
#[tokio::test]
async fn a_labelled_call_purged_before_the_job_ended_is_left_out_and_counted() {
    let s = served().await;
    let (copy, job) = parked_check(&s).await;
    // After the request named the call and before the job ends, as a `sync` at six would.
    s.db().conn().execute("DELETE FROM calls WHERE org_id = ?1 AND id = 'shared'", [s.away]).unwrap();

    let done = told_to_go(&s, job, jobs::DONE).await;

    let db = s.db();
    assert_eq!(figure(&db, copy), Some((Some(1.0), Some(2))));
    assert_eq!(label_rows(&db, copy).iter().map(|row| row.1.as_str()).collect::<Vec<_>>(), ["a1", "a2"]);
    assert!(note(&done).contains("agree on 2 of 2 calls"), "{done}");
    assert!(note(&done).contains("1 labelled call ") && note(&done).contains("neither figure"), "{done}");
}

/// The other conditions S-152 set, where they are now enforced: at the job's own finish,
/// against the pattern as it is then. Each case changes something under a parked check.
/// The job is paid for, so it closes `done`, books its cost and keeps its labels; it
/// writes nothing on the pattern — NULL stays NULL, never 0 — and says why. The route,
/// asked afterwards, gives the same reason and writes nothing either.
#[tokio::test]
async fn a_check_whose_pattern_is_no_longer_what_it_was_asked_about_writes_nothing() {
    // (what changes while the job is parked, the reason given, the route's status)
    let cases = [
        ("UPDATE patterns SET criterion = 'the caller was rude' WHERE id = ?1", "different criterion or plan", 409),
        ("UPDATE patterns SET plan = '{\"rows\":[]}' WHERE id = ?1", "different criterion or plan", 409),
        // The Must-never: labels bought on one org's calls, and a pattern that is another's.
        (
            "UPDATE patterns SET org_id = (SELECT id FROM orgs WHERE name = 'acme') WHERE id = ?1",
            "another org's calls",
            409,
        ),
        ("UPDATE patterns SET rule = NULL WHERE id = ?1", "no rule to check", 409),
        (
            "DELETE FROM calls WHERE org_id = (SELECT org_id FROM patterns WHERE id = ?1)",
            "none of the calls",
            409,
        ),
        ("DELETE FROM patterns WHERE id = ?1", "no pattern", 404),
    ];
    for (sql, why, refusal) in cases {
        let s = served().await;
        let (copy, job) = parked_check(&s).await;
        assert!(s.db().conn().execute(sql, [copy]).unwrap() >= 1, "{sql} changed nothing");

        let done = told_to_go(&s, job, jobs::DONE).await;

        let db = s.db();
        assert_eq!(done["cost_usd"], json!(0.0123), "{sql}: {done}");
        assert_eq!(charged(&db, s.away, &done), 0.0123, "{sql}");
        assert_eq!(done["output"]["labels"].as_array().map(Vec::len), Some(3), "{sql}: {done}");
        assert!(note(&done).starts_with(&format!("this check wrote nothing on pattern {copy}: ")), "{sql}: {done}");
        assert!(!note(&done).starts_with(copy::WRITTEN), "{sql}: {done}");
        assert!(note(&done).contains(why), "{sql}: {done}");
        assert!(note(&done).ends_with("what it returned is kept in this job"), "{sql}: {done}");
        assert!(label_rows(&db, copy).is_empty(), "{sql}");
        assert!(matches!(figure(&db, copy), None | Some((None, None))), "{sql}");

        let (status, said) = post(&format!("{}/api/patterns/{copy}/agreement", s.base), json!({ "job": job })).await;
        assert_eq!(status, refusal, "{sql}: {said}");
        assert!(said["error"].as_str().unwrap_or_default().contains(why), "{sql}: {said}");
        assert!(label_rows(&db, copy).is_empty(), "{sql}");
    }
}

/// Only a check records itself. The wizard's labelling asks the same question of the same
/// calls and is somebody's draft: nobody said to write it on a pattern, so it is not
/// written on one. The route still does it when it is asked to.
#[tokio::test]
async fn a_labelling_that_was_not_started_as_a_check_writes_on_no_pattern() {
    let s = served().await;
    let (status, made) = post(&format!("{}/api/patterns/{}/copy", s.base, s.pattern), json!({ "org": s.away })).await;
    assert_eq!(status, 201, "{made}");
    let copy = made["pattern"]["id"].as_i64().unwrap();
    let (status, started) = post(
        &format!("{}/api/patterns/label?org={}", s.base, s.away),
        json!({
            "criterion": CRITERION, "plan": serde_json::from_str::<Value>(PLAN).unwrap(),
            "call_ids": ["shared", "a1", "a2"], "model": "sonnet", "max_usd": 2.0,
        }),
    )
    .await;
    assert_eq!(status, 202, "{started}");
    let job = started["id"].as_i64().unwrap();
    job_until(&s, job, jobs::WAITING).await;

    let done = told_to_go(&s, job, jobs::DONE).await;

    let db = s.db();
    assert_eq!(figure(&db, copy), Some((None, None)));
    assert!(label_rows(&db, copy).is_empty());
    assert_eq!(done["note"], Value::Null, "{done}");
    let input: Value = serde_json::from_str(db.job(job).unwrap().unwrap().input.as_deref().unwrap()).unwrap();
    assert!(input.get("pattern").is_none(), "{input}");

    let (status, r) = post(&format!("{}/api/patterns/{copy}/agreement", s.base), json!({ "job": job })).await;
    assert_eq!(status, 200, "{r}");
    assert_eq!(figure(&db, copy).unwrap().1, Some(3));
}

/// Only a check that ends `done`. One that fell over after the go has spent money and has
/// no labels: it books what it said it spent and writes nothing.
#[tokio::test]
async fn a_check_that_does_not_end_done_writes_nothing() {
    let s = served_with(FALLS_OVER, "").await;
    let (copy, job) = parked_check(&s).await;

    let failed = told_to_go(&s, job, jobs::FAILED).await;

    let db = s.db();
    assert_eq!(failed["cost_usd"], json!(0.005), "{failed}");
    assert_eq!(charged(&db, s.away, &failed), 0.005);
    assert_eq!(figure(&db, copy), Some((None, None)));
    assert!(label_rows(&db, copy).is_empty());
    assert!(!note(&failed).contains("pattern"), "{failed}");
}

/// Nor one a person stopped while it was reading. It is booked at what it had spent, as
/// any stopped run is, and the pattern is left as it was.
#[tokio::test]
async fn a_check_that_is_stopped_after_its_go_writes_nothing() {
    let s = served_with(STILL_READING, "").await;
    let (copy, job) = parked_check(&s).await;
    let (status, said) = post(&format!("{}/api/jobs/{job}/go", s.base), json!({})).await;
    assert_eq!(status, 200, "{said}");
    job_saying(&s, job, "SPENT 0.004000").await;

    let (status, said) = post(&format!("{}/api/jobs/{job}/stop", s.base), json!({})).await;
    assert_eq!(status, 200, "{said}");
    let stopped = job_until(&s, job, jobs::STOPPED).await;

    let db = s.db();
    assert_eq!(stopped["cost_usd"], json!(0.004), "{stopped}");
    assert_eq!(charged(&db, s.away, &stopped), 0.004);
    assert_eq!(figure(&db, copy), Some((None, None)));
    assert!(label_rows(&db, copy).is_empty());
    assert!(!note(&stopped).contains("pattern"), "{stopped}");
}

/// A check that labelled its calls and did not say what that cost is booked at its quote,
/// as any job is, and the row says both things: what it wrote first — the opening is what
/// a reader tells the two endings apart by — and then what was booked.
#[tokio::test]
async fn a_check_that_did_not_say_what_it_cost_says_so_after_what_it_wrote() {
    let s = served_with(NO_COST, "").await;
    let (copy, job) = parked_check(&s).await;

    let done = told_to_go(&s, job, jobs::DONE).await;

    let db = s.db();
    assert_eq!(figure(&db, copy), Some((Some(1.0), Some(3))));
    assert_eq!(done["cost_usd"], json!(0.0428), "{done}");
    assert_eq!(charged(&db, s.away, &done), 0.0428);
    assert_eq!(
        note(&done),
        format!(
            "this check is written on pattern {copy}: the rule and the model agree on 3 of 3 calls; \
             the rule matched 1 and the model 1; this job did not say what it cost, so it is booked \
             at the $0.0428 it quoted"
        ),
        "{done}"
    );
}

/// The ordinary way for a paid check to have nothing to measure: the cap stopped it before
/// it labelled a call. The job is `done` and says so; the pattern keeps its dash.
#[tokio::test]
async fn a_check_that_labelled_nothing_says_so_and_leaves_the_pattern_unmeasured() {
    let s = served_with(NO_LABELS, "").await;
    let (copy, job) = parked_check(&s).await;

    let done = told_to_go(&s, job, jobs::DONE).await;

    let after = listed(&s, s.away, copy).await;
    assert_eq!((after["agreement"].clone(), after["sample_size"].clone()), (Value::Null, Value::Null), "{after}");
    assert!(note(&done).contains(&format!("wrote nothing on pattern {copy}")), "{done}");
    assert!(note(&done).contains("labelled no calls"), "{done}");
}

/// The close, the cost and the agreement are one transaction, and the money comes first.
/// When the figure cannot be written, the label rows that went in ahead of it come back
/// out, and the job is closed and booked without them rather than left open.
#[tokio::test]
async fn an_agreement_that_cannot_be_written_does_not_keep_a_paid_job_open() {
    let s = served_with(LABELS, NO_FIGURE).await;
    let (copy, job) = parked_check(&s).await;

    let done = told_to_go(&s, job, jobs::DONE).await;

    let db = s.db();
    assert_eq!(done["cost_usd"], json!(0.0123), "{done}");
    assert_eq!(charged(&db, s.away, &done), 0.0123);
    assert!(label_rows(&db, copy).is_empty(), "half a measurement was left behind");
    assert_eq!(figure(&db, copy), Some((None, None)));
    assert!(note(&done).contains(&format!("wrote nothing on pattern {copy}")), "{done}");
    assert!(note(&done).contains("the pattern is not writable"), "{done}");
}

/// The mirror, and what one transaction buys over two writes in a row: a check whose row
/// cannot be closed has written no agreement. A figure is only ever on a pattern beside
/// a job that reads `done` (S-152), and this one still reads `running`.
#[tokio::test]
async fn a_check_whose_row_cannot_be_closed_writes_no_agreement() {
    let s = served_with(LABELS, NO_CLOSE).await;
    let (copy, job) = parked_check(&s).await;
    let (status, said) = post(&format!("{}/api/jobs/{job}/go", s.base), json!({})).await;
    assert_eq!(status, 200, "{said}");

    // The row does not move, so the log is what says the engine got there and gave up.
    let stuck = job_saying(&s, job, "could not close this job out").await;

    assert_eq!(stuck["status"], jobs::RUNNING);
    let db = s.db();
    assert!(label_rows(&db, copy).is_empty(), "labels were written by a job that never closed");
    assert_eq!(figure(&db, copy), Some((None, None)));
    assert_eq!(db.conn().query_row("SELECT count(*) FROM spend", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    // And it claims nothing about the check, written or kept: neither happened.
    assert!(!stuck["log"].as_str().unwrap().contains("this check"), "{stuck}");
    assert_eq!(stuck["note"], Value::Null, "{stuck}");
}

/// The screen that starts a check tells a check that wrote its agreement from one that
/// closed without by how the engine's sentence opens. That makes the opening a contract
/// between two languages, and this is what holds both ends of it: the sentence a real
/// check writes starts with `copy::WRITTEN` (asserted above, on a job that ran), and the
/// screen's source says the same words.
#[test]
fn the_screen_reads_the_opening_the_engine_writes() {
    let screen = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("ui/src/patterns/Elsewhere.tsx");
    let source = std::fs::read_to_string(&screen).unwrap_or_else(|e| panic!("{} is not readable: {e}", screen.display()));
    let line = format!("const WRITTEN = '{} '", copy::WRITTEN);

    assert!(
        source.contains(&line),
        "{} no longer holds `{line}`: the screen would report a check that wrote its agreement \
         as one that wrote nothing",
        screen.display()
    );
}
