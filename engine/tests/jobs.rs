//! The engine running the brain: what reaches the child, what comes back, and the one
//! thing that has to happen before a single call is read.
//!
//! Every test here uses a fake brain — a shell script that records what it was handed and
//! prints what the test wants it to print. Nothing spawns Python, nothing needs a key that
//! works, and no test can reach a model even by accident.

use graphify::auth::Auth;
use graphify::db::Db;
use graphify::jobs;
use graphify::notices::Notices;
use graphify::secrets::Secrets;
use graphify::server::{router, sweep_abandoned, App};
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;
use tempfile::TempDir;
use tokio::sync::{Mutex, MutexGuard};

/// `Secrets::get` reads `ANTHROPIC_API_KEY` before it reads the store, and a spawned child
/// inherits whatever this process has. Anything asserting about what a key looks like on
/// the far side takes this first, and clears both.
async fn env_lock() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(())).lock().await
}

fn clear_env() {
    for var in [
        "ANTHROPIC_API_KEY",
        "OPENAI_API_KEY",
        "TYPESAFE_API_KEY",
        "GRAPHIFY_SECRET",
    ] {
        std::env::remove_var(var);
    }
}

// --- the fake brain -------------------------------------------------------------------

/// The preamble every fake brain starts with: write down the arguments and what the key
/// variables looked like, so a test can ask afterwards. `TYPESAFE_API_KEY` is written down
/// for the same reason the other two are, and the test about it wants to read `unset`.
const RECORD: &str = r#"#!/bin/sh
here=$(dirname "$0")
{
  echo "argv: $*"
  echo "anthropic: ${ANTHROPIC_API_KEY:-unset}"
  echo "openai: ${OPENAI_API_KEY:-unset}"
  echo "typesafe: ${TYPESAFE_API_KEY:-unset}"
} >> "$here/seen.txt"
"#;

/// A brain that reads the request, prints a price, waits for the go, then reports.
const LABELS: &str = r#"
read -r request
printf '%s\n' "$request" > "$here/request.json"
echo "ESTIMATE 0.0428"
read -r go
if [ "$go" != "GO" ]; then
  echo "the engine said $go instead of GO" >&2
  exit 1
fi
echo "PROGRESS 1/3" >&2
echo "PROGRESS 2/3" >&2
echo "PROGRESS 3/3" >&2
echo '{"labels":[{"call_id":"c1","match":true}],"usd":0.0123,"stopped":null}'
"#;

/// A brain that quotes something which is not a price and then waits for a go it must
/// never be given. The `read` after the quote is what makes the test mean something: if
/// the engine parks anyway, this child is sitting there ready to be told to read.
fn bad_quote(quote: &str) -> String {
    format!(
        r#"
read -r request
echo "ESTIMATE {quote}"
read -r go
echo '{{"labels":[{{"call_id":"c1","match":true}}],"usd":0.0123,"stopped":null}}'
"#
    )
}

/// A brain that answers straight off, the way `plan` and `clarify` do.
const ANSWERS: &str = r#"
request=$(cat)
printf '%s\n' "$request" > "$here/request.json"
echo '{"confidence":0.91,"expressible":true}'
"#;

/// The same, but priced: since S-33 `plan` and `clarify` quote themselves before the call
/// and report what it cost after it, without ever parking on a go.
const PRICED_ANSWER: &str = r#"
request=$(cat)
printf '%s\n' "$request" > "$here/request.json"
echo "ESTIMATE 0.0438"
echo '{"confidence":0.91,"expressible":true,"usd":0.0031}'
"#;

/// Write a fake brain into `dir` and return its path.
fn fake(dir: &Path, body: &str) -> String {
    let path = dir.join("brain.sh");
    std::fs::write(&path, format!("{RECORD}{body}")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_string_lossy().into_owned()
}

/// Everything the fake brain wrote down about how it was called.
fn seen(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("seen.txt")).unwrap_or_default()
}

/// The request line the fake brain was handed, parsed.
fn request(dir: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(dir.join("request.json")).unwrap()).unwrap()
}

// --- the server -----------------------------------------------------------------------

struct Server {
    dir: TempDir,
    base: String,
}

impl Server {
    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    fn path(&self) -> PathBuf {
        self.dir.path().to_path_buf()
    }

    /// A second connection on the same file, for asking what actually landed.
    fn db(&self) -> Db {
        Db::open(self.dir.path().join("graphify.db")).unwrap()
    }
}

/// A live server over a fresh database holding one org, pointed at `brain`.
async fn boot(
    dir: TempDir,
    brain: &str,
    wait: Duration,
    limit: Duration,
    fill: impl FnOnce(&Db, i64),
) -> Server {
    let db = Db::open(dir.path().join("graphify.db")).unwrap();
    let org = db.create_org("acme").unwrap();
    fill(&db, org);

    let store = Secrets::open(dir.path().join(".secret")).unwrap();
    let app = App::new(db, store, Auth::new(None))
        .with_brain(brain)
        .with_job_clocks(wait, limit);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router(app)).await.unwrap() });
    Server {
        dir,
        base: format!("http://{addr}"),
    }
}

/// A server whose brain is the script `body`. The script is written into the server's own
/// directory, so `seen.txt` and `request.json` land where the test can read them and go
/// when the test does.
async fn served(body: &str) -> Server {
    served_for(body, GO_WAIT).await
}

/// The same, with the go-wait wound down to something a test can sit through.
async fn served_for(body: &str, wait: Duration) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let brain = fake(dir.path(), body);
    boot(dir, &brain, wait, RUN_LIMIT, |_, _| {}).await
}

/// The same, with the silence limit wound down instead of the go-wait.
async fn served_within(body: &str, limit: Duration) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let brain = fake(dir.path(), body);
    boot(dir, &brain, GO_WAIT, limit, |_, _| {}).await
}

/// A server pointed at a binary of the test's choosing, over a database it fills itself.
async fn serve_with(brain: &str, fill: impl FnOnce(&Db, i64)) -> Server {
    boot(tempfile::tempdir().unwrap(), brain, GO_WAIT, RUN_LIMIT, fill).await
}

/// Long enough that no test reaches it by being slow.
const GO_WAIT: Duration = Duration::from_secs(600);

/// The same, for the other clock.
const RUN_LIMIT: Duration = Duration::from_secs(600);

/// One client for the whole file, so the connections are pooled.
///
/// `reqwest::get` and `Client::new()` each build a client that is dropped with the request,
/// which means a fresh TCP connection per call and a socket left in `TIME_WAIT` after it.
/// `until` polls every 20ms and this file runs most of its tests at once, so that is
/// thousands of sockets against the sixteen thousand ports a machine has to hand out — and
/// the failure when they run out is `AddrNotAvailable` on a connect, in whichever test
/// happened to ask next rather than in whichever one was greedy.
fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(reqwest::Client::new)
}

async fn get(url: &str) -> (u16, Value) {
    let res = client().get(url).send().await.unwrap();
    let status = res.status().as_u16();
    (status, res.json().await.unwrap_or(Value::Null))
}

async fn send(method: reqwest::Method, url: &str, body: Value) -> (u16, Value) {
    let res = client()
        .request(method, url)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = res.status().as_u16();
    (status, res.json().await.unwrap_or(Value::Null))
}

async fn post(url: &str, body: Value) -> (u16, Value) {
    send(reqwest::Method::POST, url, body).await
}

async fn put(url: &str, body: Value) -> (u16, Value) {
    send(reqwest::Method::PUT, url, body).await
}

/// Poll one job until it reaches `want`, or give up and say where it got to instead.
///
/// Threads and subprocesses take a moment, and this file starts a shell for nearly every
/// test at once; a fixed sleep long enough to be safe on a loaded machine would be long
/// enough to make the suite tedious on an idle one. The budget is generous because the
/// whole file still finishes in seconds — nothing waits for it unless something is wrong.
async fn until(server: &Server, id: i64, want: &str) -> Value {
    let url = server.url(&format!("/api/jobs/{id}"));
    let mut last = Value::Null;
    let started = std::time::Instant::now();
    for _ in 0..1500 {
        let (status, body) = get(&url).await;
        assert_eq!(status, 200, "{body}");
        if body["status"] == want {
            return body;
        }
        last = body;
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("job {id} never reached {want} in {:?}; it is at {last}", started.elapsed());
}

/// Start a labelling job and answer with its id.
async fn label(server: &Server) -> i64 {
    let (status, body) = post(
        &server.url("/api/patterns/label?org=1"),
        json!({"criterion": "asked for a human", "call_ids": ["c1"], "model": "sonnet", "max_usd": 1.0}),
    )
    .await;
    assert_eq!(status, 202, "{body}");
    body["id"].as_i64().unwrap()
}

/// Whether this row is a job the machine never let start.
///
/// Two things, and both are what keeps the reading narrow: the engine's own reason for
/// ending the row is the silence clock, and the brain never got as far as a quote. So the
/// interval that ran out is the one between spawning a shell and its first line, which is
/// setup. A job that quoted and *then* went quiet ran out of the same clock and is exactly
/// what the tests below came for. That the row is over at all is the caller's:
/// `park_or_die` asks only about a row carrying a `finished_at`.
///
/// The reason is read off `note` and the quote out of the log, which is where each of them
/// is the original: S-65 put the engine's sentence on the row because the log copy is
/// best-effort, and the quote is the brain's own line, written to the log by the one append
/// `converse` checks — a quote that did not reach the log is a job that never parked.
fn never_started(body: &Value) -> bool {
    let note = body["note"].as_str().unwrap_or_default();
    let log = body["log"].as_str().unwrap_or_default();
    note.contains("said nothing for") && !log.contains("ESTIMATE ")
}

/// How many labelling jobs a test will start before calling the machine an answer.
const STARTUP_TRIES: usize = 3;

/// Start a labelling job and wait until it is parked on its go.
///
/// The tests that wind the silence limit down to `A_SHORT_SILENCE` set it for the interval
/// after the go, and this one runs on it too: the engine's clock starts when the child is
/// spawned and stops only once the job parks. Measured over whole-suite runs, a healthy
/// child's first word arrives at a median of two to four seconds and has been seen at 6.8,
/// against a six-second budget — a shell starting on a machine running the rest of the
/// suite, and no statement about the engine at all. That outcome is thrown away and another
/// job started. Every other ending is the verdict the test came for and is reported whole.
async fn parked(server: &Server) -> i64 {
    let mut starved = Value::Null;
    for _ in 0..STARTUP_TRIES {
        let id = label(server).await;
        match park_or_die(server, id).await {
            Ok(id) => return id,
            Err(body) => starved = body,
        }
    }
    panic!("no labelling job got as far as its price in {STARTUP_TRIES} tries; last: {starved}");
}

/// Poll one labelling job until it parks, or hand back the row it ended on instead.
///
/// Every ending but a starved start is asserted on here rather than returned, because the
/// caller's only answer to a row is to start another job and no other row deserves one.
async fn park_or_die(server: &Server, id: i64) -> Result<i64, Value> {
    let url = server.url(&format!("/api/jobs/{id}"));
    let started = std::time::Instant::now();
    for _ in 0..1500 {
        let (status, body) = get(&url).await;
        assert_eq!(status, 200, "{body}");
        if body["status"] == jobs::WAITING {
            return Ok(id);
        }
        if body["finished_at"].is_string() {
            assert!(never_started(&body), "job {id} ended instead of parking: {body}");
            return Err(body);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("job {id} never reached waiting in {:?}", started.elapsed());
}

// --- the acceptance -------------------------------------------------------------------

#[tokio::test]
async fn a_label_job_that_is_never_told_to_go_stays_waiting_and_spends_nothing() {
    let server = served(LABELS).await;
    let id = parked(&server).await;

    // Long enough that a brain which was going to read anything would have.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (_, body) = get(&server.url(&format!("/api/jobs/{id}"))).await;
    assert_eq!(body["status"], jobs::WAITING);
    assert_eq!(body["cost_usd"], 0.0);
    assert!(body["output"].is_null(), "nothing came back: {body}");

    let db = server.db();
    assert_eq!(db.spend_on(&graphify::now()[..10], 1).unwrap(), 0.0);
    let total: f64 = db
        .conn()
        .query_row("SELECT COALESCE(SUM(usd), 0) FROM spend", [], |r| r.get(0))
        .unwrap();
    assert_eq!(total, 0.0, "a job nobody approved booked spend");
}

#[tokio::test]
async fn the_go_is_what_starts_the_reading() {
    let server = served(LABELS).await;
    let id = parked(&server).await;

    let (status, body) = post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await;
    assert_eq!(status, 200, "{body}");

    let done = until(&server, id, jobs::DONE).await;
    assert_eq!(done["output"]["labels"][0]["call_id"], "c1");
    assert_eq!(done["cost_usd"], 0.0123);
    assert!(done["finished_at"].is_string());

    // What the job cost is booked against the org that asked for it, on the day it ran.
    let spent = server.db().spend_on(&graphify::now()[..10], 1).unwrap();
    assert!((spent - 0.0123).abs() < 1e-9, "spend was {spent}");
}

// --- what reaches the child -----------------------------------------------------------

#[tokio::test]
async fn only_the_brains_own_keys_travel_in_the_environment_and_never_in_the_argv() {
    let _guard = env_lock().await;
    clear_env();

    let server = served(ANSWERS).await;
    {
        // Written through the same store the engine reads them back through, so what the
        // child sees is what a settings screen would have put there.
        let store = Secrets::open(server.path().join(".secret")).unwrap();
        let db = server.db();
        store.set(&db, None, "anthropic", "sk-ant-fake-0001").unwrap();
        store.set(&db, None, "openai", "sk-openai-fake-0002").unwrap();
        // Set, and still not the brain's to read: the install holds it for the engine's
        // own decision connector, and this child has no caller for it (S-74).
        store.set(&db, None, "typesafe", "ts-fake-0003").unwrap();
    }

    let (status, body) = post(&server.url("/api/patterns/plan?org=1"), json!({"criterion": "x"})).await;
    assert_eq!(status, 202, "{body}");
    until(&server, body["id"].as_i64().unwrap(), jobs::DONE).await;

    let seen = seen(&server.path());
    assert!(seen.contains("anthropic: sk-ant-fake-0001"), "{seen}");
    assert!(seen.contains("openai: sk-openai-fake-0002"), "{seen}");
    assert!(
        seen.contains("typesafe: unset"),
        "the TypeSafe key reached a process with no caller for it: {seen}"
    );
    let argv = seen.lines().find(|l| l.starts_with("argv:")).unwrap();
    assert!(!argv.contains("sk-ant"), "a key reached the command line: {argv}");
    assert!(!argv.contains("sk-openai"), "a key reached the command line: {argv}");
    assert!(!seen.contains("ts-fake-0003"), "the TypeSafe key reached the child: {seen}");
}

#[tokio::test]
async fn the_engine_never_says_yes_on_the_analysts_behalf() {
    let server = served(LABELS).await;
    parked(&server).await;
    let seen = seen(&server.path());
    let argv = seen.lines().find(|l| l.starts_with("argv:")).unwrap();
    // `--yes` is the brain's own escape hatch for a person at a terminal. An engine that
    // passed it would be the thing approving the spend, which is the whole point of the go.
    assert!(!argv.contains("--yes"), "{argv}");
    assert!(argv.starts_with("argv: label --db "), "{argv}");
}

#[tokio::test]
async fn the_brain_is_pointed_at_the_database_the_engine_is_holding() {
    let server = served(ANSWERS).await;
    let (_, body) = post(&server.url("/api/patterns/plan?org=1"), json!({"criterion": "x"})).await;
    until(&server, body["id"].as_i64().unwrap(), jobs::DONE).await;

    let seen = seen(&server.path());
    let argv = seen.lines().find(|l| l.starts_with("argv:")).unwrap();
    let db = server.path().join("graphify.db");
    assert!(argv.contains(db.to_str().unwrap()), "{argv}");
}

#[tokio::test]
async fn the_request_reaches_the_brain_exactly_as_it_arrived() {
    let server = served(ANSWERS).await;
    let sent = json!({"criterion": "asked for a human", "system_prompt": "you are a bot"});
    let (_, body) = post(&server.url("/api/patterns/plan?org=1"), sent.clone()).await;
    until(&server, body["id"].as_i64().unwrap(), jobs::DONE).await;

    // Byte for byte the object the caller sent — no `org`, no wrapper. The brain names the
    // keys it did not expect, and it can only do that if the engine has not added any.
    assert_eq!(request(&server.path()), sent);
}

// --- what comes back ------------------------------------------------------------------

#[tokio::test]
async fn the_price_is_readable_before_anything_is_spent() {
    let server = served(LABELS).await;
    let id = parked(&server).await;
    let (_, body) = get(&server.url(&format!("/api/jobs/{id}"))).await;
    assert_eq!(body["estimate_usd"], 0.0428);
    assert_eq!(body["cost_usd"], 0.0);
}

#[tokio::test]
async fn progress_lines_become_a_progress_reading() {
    let server = served(LABELS).await;
    let id = parked(&server).await;
    post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await;
    let done = until(&server, id, jobs::DONE).await;
    assert_eq!(done["progress"], json!({"done": 3, "of": 3}));
    assert!(done["log"].as_str().unwrap().contains("PROGRESS 1/3"));
}

#[tokio::test]
async fn a_job_that_has_reported_nothing_has_no_progress_rather_than_zero() {
    let server = served(ANSWERS).await;
    let (_, body) = post(&server.url("/api/patterns/plan?org=1"), json!({"criterion": "x"})).await;
    let done = until(&server, body["id"].as_i64().unwrap(), jobs::DONE).await;
    // Not `0/0`: a bar drawn at nought per cent says the job has got nowhere, and this one
    // simply never said.
    assert!(done["progress"].is_null(), "{done}");
    assert!(done["estimate_usd"].is_null(), "{done}");
}

#[tokio::test]
async fn a_brain_that_exits_one_is_a_failed_job_with_its_complaint_kept() {
    let server = served(
        r#"
read -r request
echo "label: has no field criterio" >&2
exit 1
"#,
    )
    .await;
    let (_, body) = post(
        &server.url("/api/patterns/label?org=1"),
        json!({"criterio": "typed wrong"}),
    )
    .await;
    let failed = until(&server, body["id"].as_i64().unwrap(), jobs::FAILED).await;
    assert!(
        failed["log"].as_str().unwrap().contains("has no field criterio"),
        "{failed}"
    );
    assert_eq!(failed["cost_usd"], 0.0);
    let total: f64 = server
        .db()
        .conn()
        .query_row("SELECT COALESCE(SUM(usd), 0) FROM spend", [], |r| r.get(0))
        .unwrap();
    assert_eq!(total, 0.0);
}

#[tokio::test]
async fn a_last_line_that_is_not_json_is_a_failed_job_and_not_a_half_read_one() {
    let server = served(
        r#"
read -r request
echo "Traceback (most recent call last)"
"#,
    )
    .await;
    let (_, body) = post(&server.url("/api/patterns/plan?org=1"), json!({"criterion": "x"})).await;
    let failed = until(&server, body["id"].as_i64().unwrap(), jobs::FAILED).await;
    assert!(
        failed["log"].as_str().unwrap().contains("was not JSON"),
        "{failed}"
    );
}

#[tokio::test]
async fn a_brain_that_is_not_installed_is_a_failed_job_and_not_a_crash() {
    let server = serve_with("/nonexistent/graphify-brain", |_, _| {}).await;
    let (status, body) = post(&server.url("/api/patterns/plan?org=1"), json!({"criterion": "x"})).await;
    assert_eq!(status, 202, "{body}");
    let failed = until(&server, body["id"].as_i64().unwrap(), jobs::FAILED).await;
    assert!(
        failed["log"]
            .as_str()
            .unwrap()
            .contains("could not start /nonexistent/graphify-brain"),
        "{failed}"
    );
}

// --- the go ---------------------------------------------------------------------------

#[tokio::test]
async fn a_go_for_a_job_that_is_not_waiting_is_refused() {
    let server = served(LABELS).await;
    let id = parked(&server).await;

    let (first, _) = post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await;
    assert_eq!(first, 200);
    // The second click finds nothing parked. One go per job, whatever the browser does.
    let (second, body) = post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await;
    assert_eq!(second, 409, "{body}");

    let (missing, _) = post(&server.url("/api/jobs/9999/go"), json!({})).await;
    assert_eq!(missing, 409);
}

#[tokio::test]
async fn a_function_that_does_not_wait_never_parks() {
    let server = served(ANSWERS).await;
    let (_, body) = post(&server.url("/api/patterns/clarify?org=1"), json!({"criterion": "x"})).await;
    let id = body["id"].as_i64().unwrap();
    let done = until(&server, id, jobs::DONE).await;
    assert_eq!(done["kind"], "clarify");
    assert_eq!(done["output"]["confidence"], 0.91);
    // It reached `done` without anyone approving anything, which is what "does not wait"
    // means. A go arriving now has nothing to wake.
    let (status, _) = post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await;
    assert_eq!(status, 409);
}

#[tokio::test]
async fn more_parked_jobs_than_the_cap_are_refused_rather_than_spawned() {
    let server = served(LABELS).await;
    for _ in 0..jobs::MAX_LIVE {
        parked(&server).await;
    }
    let (status, body) = post(
        &server.url("/api/patterns/label?org=1"),
        json!({"criterion": "one more"}),
    )
    .await;
    assert_eq!(status, 429, "{body}");
    assert!(body["error"].as_str().unwrap().contains("waiting for a go"));
}

#[tokio::test]
async fn a_job_for_an_org_that_does_not_exist_is_never_started() {
    let server = served(ANSWERS).await;
    let (status, body) = post(&server.url("/api/patterns/plan?org=77"), json!({"criterion": "x"})).await;
    assert_eq!(status, 404, "{body}");
    let (missing, _) = get(&server.url("/api/jobs/1")).await;
    assert_eq!(missing, 404, "a refused request still made a row");
}

#[tokio::test]
async fn a_brain_request_that_is_not_an_object_is_refused() {
    let server = served(ANSWERS).await;
    let (status, body) = post(&server.url("/api/patterns/plan?org=1"), json!(["criterion"])).await;
    assert_eq!(status, 400, "{body}");
}

// --- patterns -------------------------------------------------------------------------

/// One pattern with a rule, and three calls, one of which the rule matches. The one it
/// matches is the oldest, so a `last` that cuts the selection cuts it out.
fn a_pattern(db: &Db, org: i64) {
    db.conn()
        .execute(
            "INSERT INTO patterns (id, org_id, name, criterion, plan, rule, chart, model, mode,
                                   daily_cap_usd, sample_size, agreement, created_at)
             VALUES (1, ?1, 'asked for a human', 'caller asked for a human',
                     '{\"rows\":[]}', '{\"any_phrases\":[\"get me a human\"]}',
                     '{\"kind\":\"Line\",\"title\":\"Handoffs\"}', 'sonnet', 'free',
                     1.0, 250, 0.984, '2026-09-04T00:00:00.000Z')",
            rusqlite::params![org],
        )
        .unwrap();
    for (id, at, transcript) in [
        ("c1", "2026-09-01T09:00:00.000Z", "User: get me a human"),
        ("c2", "2026-09-02T09:00:00.000Z", "User: what are your hours"),
        ("c3", "2026-09-03T09:00:00.000Z", "User: thanks"),
    ] {
        db.conn()
            .execute(
                "INSERT INTO calls (id, org_id, created_at, transcript) VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![id, org, at, transcript],
            )
            .unwrap();
    }
}

#[tokio::test]
async fn the_patterns_list_parses_its_json_columns() {
    let server = serve_with("/nonexistent/brain", a_pattern).await;
    let (status, body) = get(&server.url("/api/patterns?org=1")).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body[0]["rule"]["any_phrases"][0], "get me a human");
    assert_eq!(body[0]["chart"]["title"], "Handoffs");
    assert_eq!(body[0]["agreement"], 0.984);
    assert_eq!(body[0]["mode"], "free");
}

#[tokio::test]
async fn a_rule_the_engine_refuses_is_never_stored() {
    let server = serve_with("/nonexistent/brain", a_pattern).await;
    let (status, body) = put(
        &server.url("/api/patterns/1"),
        json!({"rule": {"min_turns": 3}, "mode": "free", "daily_cap_usd": 1.0}),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    assert!(body["error"].as_str().unwrap().contains("min_turns"), "{body}");

    // Still the rule it had. A refusal that half-wrote would be worse than no edit at all.
    let (_, list) = get(&server.url("/api/patterns?org=1")).await;
    assert_eq!(list[0]["rule"]["any_phrases"][0], "get me a human");
}

#[tokio::test]
async fn a_mode_or_a_cap_that_is_not_one_is_refused() {
    let server = serve_with("/nonexistent/brain", a_pattern).await;
    let bad_mode = json!({"rule": null, "mode": "sometimes", "daily_cap_usd": 1.0});
    assert_eq!(put(&server.url("/api/patterns/1"), bad_mode).await.0, 400);
    let no_cap = json!({"rule": null, "mode": "hybrid", "daily_cap_usd": 0.0});
    assert_eq!(put(&server.url("/api/patterns/1"), no_cap).await.0, 400);
    let missing = json!({"mode": "hybrid"});
    assert_eq!(put(&server.url("/api/patterns/1"), missing).await.0, 422);
}

#[tokio::test]
async fn a_rule_the_engine_accepts_comes_back_as_the_row_that_was_stored() {
    let server = serve_with("/nonexistent/brain", a_pattern).await;
    let (status, body) = put(
        &server.url("/api/patterns/1"),
        json!({
            "rule": {"any_phrases": ["speak to someone"], "speaker": "user"},
            "mode": "hybrid",
            "daily_cap_usd": 2.5
        }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["rule"]["any_phrases"][0], "speak to someone");
    assert_eq!(body["mode"], "hybrid");
    assert_eq!(body["daily_cap_usd"], 2.5);
}

#[tokio::test]
async fn applying_one_pattern_counts_the_calls_its_rule_matches() {
    let server = serve_with("/nonexistent/brain", a_pattern).await;
    let (status, body) = post(&server.url("/api/patterns/1/apply"), json!({})).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, json!({"matched": 1, "of": 3}));

    let matched: Vec<String> = {
        let db = server.db();
        let conn = db.conn();
        let mut stmt = conn
            .prepare("SELECT call_id FROM pattern_matches WHERE pattern_id = 1 AND source = 'rule'")
            .unwrap();
        let rows = stmt.query_map([], |r| r.get(0)).unwrap();
        rows.collect::<rusqlite::Result<Vec<_>>>().unwrap()
    };
    assert_eq!(matched, vec!["c1".to_string()]);
}

#[tokio::test]
async fn applying_a_pattern_with_no_rule_says_so_rather_than_matching_everything() {
    let server = serve_with("/nonexistent/brain", |db, org| {
        db.conn()
            .execute(
                "INSERT INTO patterns (id, org_id, name, mode) VALUES (1, ?1, 'half made', 'free')",
                rusqlite::params![org],
            )
            .unwrap();
    })
    .await;
    let (status, body) = post(&server.url("/api/patterns/1/apply"), json!({})).await;
    assert_eq!(status, 400, "{body}");
    assert!(body["error"].as_str().unwrap().contains("no rule"), "{body}");
}

#[tokio::test]
async fn a_pattern_that_does_not_exist_is_a_404_on_every_route_that_names_one() {
    let server = serve_with("/nonexistent/brain", |_, _| {}).await;
    assert_eq!(post(&server.url("/api/patterns/9/apply"), json!({})).await.0, 404);
    let edit = json!({"rule": null, "mode": "free", "daily_cap_usd": 1.0});
    assert_eq!(put(&server.url("/api/patterns/9"), edit).await.0, 404);
}

// --- what must not come back out ------------------------------------------------------

#[tokio::test]
async fn a_key_the_engine_handed_the_child_never_comes_back_in_the_log() {
    let _guard = env_lock().await;
    clear_env();

    // A brain that does the worst plausible thing with its key: prints it, in a traceback
    // and again in its result. Unlikely from `graphify-brain` itself, and entirely
    // ordinary from an HTTP library repeating a request it could not send.
    let server = served(
        r#"
read -r request
echo "httpx.ConnectError while sending Authorization: Bearer $ANTHROPIC_API_KEY" >&2
printf '{"confidence":0.5,"note":"key was %s"}\n' "$ANTHROPIC_API_KEY"
"#,
    )
    .await;
    {
        let store = Secrets::open(server.path().join(".secret")).unwrap();
        let db = server.db();
        store.set(&db, None, "anthropic", "sk-ant-fake-secret-value").unwrap();
    }

    let (_, body) = post(&server.url("/api/patterns/plan?org=1"), json!({"criterion": "x"})).await;
    let done = until(&server, body["id"].as_i64().unwrap(), jobs::DONE).await;

    let whole = done.to_string();
    assert!(!whole.contains("sk-ant-fake-secret-value"), "{whole}");
    assert!(done["log"].as_str().unwrap().contains("Bearer ***"), "{done}");
    assert_eq!(done["output"]["note"], "key was ***");

    // Not only out of the response: out of the row it was read from. A key written to the
    // database in clear is a key in clear whether or not anyone asks for it today.
    let stored: String = server
        .db()
        .conn()
        .query_row("SELECT log || COALESCE(output, '') FROM jobs WHERE id = 1", [], |r| r.get(0))
        .unwrap();
    assert!(!stored.contains("sk-ant-fake-secret-value"), "{stored}");
}

#[tokio::test]
async fn a_job_nobody_approves_is_killed_unspent_rather_than_held_for_ever() {
    // The engine waits half an hour for a go. What is under test is the end of that wait,
    // not its length, so this server's is a fifth of a second.
    let server = served_for(LABELS, Duration::from_millis(200)).await;
    let (_, body) = post(
        &server.url("/api/patterns/label?org=1"),
        json!({"criterion": "asked for a human"}),
    )
    .await;
    let id = body["id"].as_i64().unwrap();

    let gone = until(&server, id, jobs::EXPIRED).await;
    assert_eq!(gone["cost_usd"], 0.0);
    assert!(gone["output"].is_null(), "{gone}");
    assert!(
        gone["log"].as_str().unwrap().contains("nobody approved the price"),
        "{gone}"
    );
    // Expired, not failed: walking away from a quote is not a thing going wrong. And a
    // go arriving afterwards has nothing to wake.
    assert_eq!(post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await.0, 409);

    let total: f64 = server
        .db()
        .conn()
        .query_row("SELECT COALESCE(SUM(usd), 0) FROM spend", [], |r| r.get(0))
        .unwrap();
    assert_eq!(total, 0.0);
}

#[tokio::test]
async fn a_job_left_running_by_a_dead_engine_does_not_block_the_next_one() {
    let dir = tempfile::tempdir().unwrap();
    let brain = fake(dir.path(), ANSWERS);
    // Rows exactly like the ones a killed engine leaves: children that no longer exist,
    // and nothing in any registry that could ever finish them.
    let server = boot(dir, &brain, GO_WAIT, RUN_LIMIT, |db, org| {
        for _ in 0..jobs::MAX_LIVE {
            db.create_job("label", jobs::WAITING, org, "{}", "2026-09-03T00:00:00.000Z")
                .unwrap();
        }
    })
    .await;

    let (status, body) = post(&server.url("/api/patterns/plan?org=1"), json!({"criterion": "x"})).await;
    assert_eq!(status, 202, "the cap was still counting jobs from a dead process: {body}");
    until(&server, body["id"].as_i64().unwrap(), jobs::DONE).await;

    let (_, swept) = get(&server.url("/api/jobs/1")).await;
    // `abandoned` since S-64 and not `expired`. The same sweep and the same row: what
    // changed is that `expired` is defined as killed *unspent* at a deadline, and a job a
    // dead engine left behind has neither a deadline nor, usually, an unspent run.
    assert_eq!(swept["status"], jobs::ABANDONED);
    assert!(swept["finished_at"].is_string(), "{swept}");
}

#[tokio::test]
async fn a_pattern_is_listed_with_how_many_calls_of_the_selection_it_matched() {
    let server = serve_with("/nonexistent/brain", a_pattern).await;

    // Nothing applied yet, so nothing matched. Zero, and not a missing field: the count was
    // taken and the answer is none.
    let (status, body) = get(&server.url("/api/patterns?org=1")).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body[0]["matched"], 0);

    post(&server.url("/api/patterns/1/apply"), json!({})).await;
    let (_, body) = get(&server.url("/api/patterns?org=1")).await;
    assert_eq!(body[0]["matched"], 1);
}

#[tokio::test]
async fn a_rule_edited_to_match_nothing_reads_zero_and_charts_nothing() {
    let server = serve_with("/nonexistent/brain", a_pattern).await;
    post(&server.url("/api/patterns/1/apply"), json!({})).await;

    let edit = json!({
        "rule": {"any_phrases": ["nobody has ever said this"]},
        "mode": "free",
        "daily_cap_usd": 1.0,
    });
    assert_eq!(put(&server.url("/api/patterns/1"), edit).await.0, 200);
    let (status, body) = post(&server.url("/api/patterns/1/apply"), json!({})).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, json!({"matched": 0, "of": 3}));

    let (_, list) = get(&server.url("/api/patterns?org=1")).await;
    assert_eq!(list[0]["matched"], 0);

    // And the chart is empty rather than a flat line of zeroes: an axis with no instants
    // on it is no chart at all.
    let (_, stats) = get(&server.url("/api/stats?org=1&pattern=1")).await;
    assert_eq!(stats["totals"]["calls"], 0);
    assert_eq!(stats["per_bucket"], json!([]));
}

#[tokio::test]
async fn the_call_list_can_be_cut_to_one_patterns_matches() {
    let server = serve_with("/nonexistent/brain", a_pattern).await;
    post(&server.url("/api/patterns/1/apply"), json!({})).await;

    let (status, body) = get(&server.url("/api/calls?org=1&pattern=1")).await;
    assert_eq!(status, 200, "{body}");
    let ids: Vec<&str> = body
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec!["c1"]);
}

#[tokio::test]
async fn a_matched_call_carries_the_reason_it_was_labelled_only_under_its_own_pattern() {
    let server = serve_with("/nonexistent/brain", a_pattern).await;
    server
        .db()
        .conn()
        .execute(
            "INSERT INTO pattern_labels (pattern_id, org_id, call_id, llm_match, rule_match, evidence)
             VALUES (1, 1, 'c1', 1, 1, 'the caller says \"get me a human\" at 0:14')",
            [],
        )
        .unwrap();
    post(&server.url("/api/patterns/1/apply"), json!({})).await;

    let (status, body) = get(&server.url("/api/calls?org=1&pattern=1")).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body[0]["evidence"], "the caller says \"get me a human\" at 0:14");

    // The same call, asked for without naming a pattern. A reason belongs to the pair, so
    // there is nothing to report here — and NULL, not the string, is what says so.
    let (_, all) = get(&server.url("/api/calls?org=1")).await;
    let c1 = all.as_array().unwrap().iter().find(|c| c["id"] == "c1").unwrap();
    assert!(c1["evidence"].is_null(), "{c1}");

    // And a call the model never read is in the list with no reason rather than out of it.
    let (_, drawer) = get(&server.url("/api/calls/c2")).await;
    assert!(drawer["evidence"].is_null(), "{drawer}");
}

#[tokio::test]
async fn a_pattern_narrows_the_selection_rather_than_paging_its_own_matches() {
    let server = serve_with("/nonexistent/brain", a_pattern).await;
    post(&server.url("/api/patterns/1/apply"), json!({})).await;

    // `last=1` is the newest call, which is `c3`. The only call this pattern matched is the
    // oldest, so the answer is none — not "the newest matched call", which is what folding
    // the pattern into the `WHERE` would have returned.
    let (_, body) = get(&server.url("/api/calls?org=1&last=1&pattern=1")).await;
    assert_eq!(body, json!([]));

    // And the count beside the pattern's name says the same thing about the same calls.
    let (_, list) = get(&server.url("/api/patterns?org=1&last=1")).await;
    assert_eq!(list[0]["matched"], 0);
}

#[tokio::test]
async fn a_pattern_list_without_an_org_says_which_parameter_is_missing() {
    let server = serve_with("/nonexistent/brain", a_pattern).await;
    let (status, body) = get(&server.url("/api/patterns")).await;
    assert_eq!(status, 400, "{body}");
    assert!(body["error"].as_str().unwrap().contains("org"), "{body}");
}

/// S-33. Before it, every message in the wizard's chat cost money and booked none: the one
/// place the register left the spec's "no model call without a shown cost" broken.
///
/// Nothing in the engine changed for it — which is the thing worth holding down. `plan`
/// reports what it spent the way `label` already did, so the row and the day's spend pick
/// it up through the path that was already there.
#[tokio::test]
async fn a_plan_books_what_it_cost_without_ever_parking() {
    let server = served(PRICED_ANSWER).await;

    let (status, body) = post(
        &server.url("/api/patterns/plan?org=1"),
        json!({"criterion": "asked for a person", "max_usd": 1.0}),
    )
    .await;
    assert_eq!(status, 202, "{body}");
    let id = body["id"].as_i64().unwrap();
    let done = until(&server, id, jobs::DONE).await;

    // The price it quoted, off the log, and the price it paid, off the row.
    assert_eq!(done["estimate_usd"], 0.0438);
    assert_eq!(done["cost_usd"], 0.0031);

    let spent = server.db().spend_on(&graphify::now()[..10], 1).unwrap();
    assert!((spent - 0.0031).abs() < 1e-9, "the day's spend was {spent}");
}

/// S-34. The wizard picks a model in step one and the brain prices the message at that
/// model's rate, so the picked model has to survive the trip. The engine knows nothing
/// about the field and that is the point of the test: the body is forwarded whole, so a
/// field the brain adds needs no change here.
#[tokio::test]
async fn a_plan_reaches_the_brain_with_the_model_the_wizard_picked() {
    let server = served(PRICED_ANSWER).await;

    let (status, body) = post(
        &server.url("/api/patterns/plan?org=1"),
        json!({"criterion": "asked for a person", "model": "opus", "max_usd": 1.0}),
    )
    .await;
    assert_eq!(status, 202, "{body}");
    until(&server, body["id"].as_i64().unwrap(), jobs::DONE).await;

    let sent = request(&server.path());
    assert_eq!(sent["model"], "opus");
    assert_eq!(sent["criterion"], "asked for a person");
    assert_eq!(sent["max_usd"], 1.0);
}

/// The go stays the Send button. A plan that parked would hold one of the four live slots
/// for half an hour over four tenths of a cent.
#[tokio::test]
async fn a_plan_is_never_parked_on_a_go() {
    let server = served(PRICED_ANSWER).await;

    let (_, body) = post(
        &server.url("/api/patterns/plan?org=1"),
        json!({"criterion": "asked for a person", "max_usd": 1.0}),
    )
    .await;
    let done = until(&server, body["id"].as_i64().unwrap(), jobs::DONE).await;

    assert_eq!(done["status"], jobs::DONE);
    // 409 and not 404: the row exists. What it is not, and never was, is parked on a go.
    let (status, why) = post(&server.url(&format!("/api/jobs/{}/go", body["id"])), json!({})).await;
    assert_eq!(status, 409, "a plan answered a go: {why}");
}

// --- reading a price back out of a log --------------------------------------------------

/// `estimate` is what the API answers `estimate_usd` with, and it is the same judgement
/// the supervisor parks on. Tested here rather than through a server because the guard
/// added by S-37 means a bad quote never reaches a log any more — so a log that already
/// has one, written before that guard existed, is the only way this is reached.
#[test]
fn a_price_read_back_out_of_a_log_is_one_that_can_be_shown_to_someone() {
    assert_eq!(jobs::estimate("ESTIMATE 0.1094\n"), Some(0.1094));
    // Free is not missing: a run with nothing to read costs nothing, and that is a figure.
    assert_eq!(jobs::estimate("ESTIMATE 0\n"), Some(0.0));
    assert_eq!(jobs::estimate("ESTIMATE abc\n"), None);
    assert_eq!(jobs::estimate("ESTIMATE nan\n"), None);
    assert_eq!(jobs::estimate("ESTIMATE inf\n"), None);
    assert_eq!(jobs::estimate("ESTIMATE -5\n"), None);
    // The last one wins, which is how it read before and how a re-quote should behave.
    assert_eq!(jobs::estimate("ESTIMATE 0.2\nPROGRESS 1/2\nESTIMATE 0.3\n"), Some(0.3));
    assert_eq!(jobs::estimate("PROGRESS 1/2\n"), None);
}

// --- the quote the engine will not park on ---------------------------------------------

/// Start a labelling job against a brain that quotes `quote`, and return the failed row.
///
/// `until` would sit through six hundred seconds of `waiting` before it gave up, so the
/// wait is wound down: a run that parks here is a bug, and the test should say so quickly.
async fn refused(quote: &str) -> (Server, Value) {
    let server = served_for(&bad_quote(quote), Duration::from_millis(200)).await;
    let (status, body) = post(
        &server.url("/api/patterns/label?org=1"),
        json!({"criterion": "asked for a human", "call_ids": ["c1"], "model": "sonnet", "max_usd": 1.0}),
    )
    .await;
    assert_eq!(status, 202, "{body}");
    let failed = until(&server, body["id"].as_i64().unwrap(), jobs::FAILED).await;
    (server, failed)
}

/// Nothing this job did can have cost anything: not the row, not the day, not the ledger.
fn spent_nothing(server: &Server, job: &Value) {
    assert_eq!(job["cost_usd"], 0.0);
    assert!(job["output"].is_null(), "something came back: {job}");
    let db = server.db();
    assert_eq!(db.spend_on(&graphify::now()[..10], 1).unwrap(), 0.0);
    let total: f64 = db
        .conn()
        .query_row("SELECT COALESCE(SUM(usd), 0) FROM spend", [], |r| r.get(0))
        .unwrap();
    assert_eq!(total, 0.0, "a job that never showed a price booked spend");
}

#[tokio::test]
async fn a_quote_that_is_not_a_number_fails_the_job_instead_of_parking_it() {
    let (server, failed) = refused("abc").await;
    assert_eq!(failed["status"], jobs::FAILED);
    // The text is in the reason because whoever reads this log needs to know what the
    // brain actually said, not that something unspecified was wrong with it.
    assert!(failed["log"].as_str().unwrap().contains(r#"quoted "abc""#), "{failed}");
    assert!(failed["estimate_usd"].is_null(), "{failed}");
    spent_nothing(&server, &failed);
}

#[tokio::test]
async fn a_quote_of_nan_fails_the_job_rather_than_reaching_the_browser_as_no_price() {
    // `"nan".parse::<f64>()` is `Ok(NaN)` and serde_json writes a non-finite float as
    // `null`, so without the check this parks and the browser is handed a waiting job
    // with no price on it — which is the state S-36 had to teach the wizard to draw.
    let (server, failed) = refused("nan").await;
    assert_eq!(failed["status"], jobs::FAILED);
    assert!(failed["log"].as_str().unwrap().contains(r#"quoted "nan""#), "{failed}");
    spent_nothing(&server, &failed);
}

#[tokio::test]
async fn a_quote_of_inf_fails_the_job_for_the_same_reason_nan_does() {
    let (server, failed) = refused("inf").await;
    assert_eq!(failed["status"], jobs::FAILED);
    assert!(failed["log"].as_str().unwrap().contains(r#"quoted "inf""#), "{failed}");
    spent_nothing(&server, &failed);
}

#[tokio::test]
async fn a_negative_quote_never_reaches_the_go_button() {
    // This one parses and serialises perfectly well. Left alone it would put `-$5.0000`
    // on the button that buys, which is worse than the dash a missing price gets: a dash
    // says nobody knows what this costs, and a number says somebody does.
    let (server, failed) = refused("-5").await;
    assert_eq!(failed["status"], jobs::FAILED);
    assert!(failed["log"].as_str().unwrap().contains(r#"quoted "-5""#), "{failed}");
    assert!(failed["estimate_usd"].is_null(), "{failed}");
    spent_nothing(&server, &failed);
}

#[tokio::test]
async fn the_text_of_a_bad_quote_is_scrubbed_before_it_reaches_the_log() {
    let _guard = env_lock().await;
    clear_env();

    // A brain broken enough to print something other than a price on its `ESTIMATE` line
    // is broken enough to print anything there, and it is holding the keys when it does.
    let server = served_for(&bad_quote("sk-ant-fake-0001"), Duration::from_millis(200)).await;
    {
        let store = Secrets::open(server.path().join(".secret")).unwrap();
        store.set(&server.db(), None, "anthropic", "sk-ant-fake-0001").unwrap();
    }
    let (_, body) = post(
        &server.url("/api/patterns/label?org=1"),
        json!({"criterion": "asked for a human", "call_ids": ["c1"], "model": "sonnet", "max_usd": 1.0}),
    )
    .await;
    let failed = until(&server, body["id"].as_i64().unwrap(), jobs::FAILED).await;

    let log = failed["log"].as_str().unwrap();
    assert!(!log.contains("sk-ant-fake-0001"), "a key reached the log: {log}");
    assert!(log.contains("***"), "the reason lost the text entirely: {log}");
}

#[tokio::test]
async fn a_bad_quote_is_never_parked_on_even_for_a_moment() {
    // The status the job is refused at matters as much as the one it ends at. A job that
    // touches `waiting` on its way to `failed` was, for that moment, a job a `go` could
    // have been sent to.
    let server = served_for(&bad_quote("nan"), Duration::from_millis(200)).await;
    let (_, body) = post(
        &server.url("/api/patterns/label?org=1"),
        json!({"criterion": "asked for a human", "call_ids": ["c1"], "model": "sonnet", "max_usd": 1.0}),
    )
    .await;
    let id = body["id"].as_i64().unwrap();

    let url = server.url(&format!("/api/jobs/{id}"));
    let mut seen = Vec::new();
    for _ in 0..1500 {
        let (_, job) = get(&url).await;
        let status = job["status"].as_str().unwrap_or_default().to_string();
        if seen.last() != Some(&status) {
            seen.push(status.clone());
        }
        if status == jobs::FAILED {
            break;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    assert!(seen.contains(&jobs::FAILED.to_string()), "never failed: {seen:?}");
    assert!(!seen.contains(&jobs::WAITING.to_string()), "it parked on a bad quote: {seen:?}");

    // And the one call that could have spent something is refused, because there is no
    // parked job for it to approve.
    let (status, why) = post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await;
    assert_eq!(status, 409, "a job that never showed a price answered a go: {why}");
}

// --- the no ---------------------------------------------------------------------------

#[tokio::test]
async fn a_parked_job_that_is_turned_down_is_killed_unspent() {
    let server = served(LABELS).await;
    let id = parked(&server).await;

    let (status, body) = post(&server.url(&format!("/api/jobs/{id}/stop")), json!({})).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], jobs::EXPIRED);

    let gone = until(&server, id, jobs::EXPIRED).await;
    // The same status a timeout leaves, because it is the same fact: killed having read
    // nothing. What differs is the sentence, and the sentence is the whole point of not
    // reusing the timeout's.
    assert!(
        gone["log"].as_str().unwrap().contains("the price was turned down"),
        "{gone}"
    );
    assert!(
        !gone["log"].as_str().unwrap().contains("nobody approved the price in time"),
        "a job somebody declined in a moment was recorded as one nobody got to: {gone}"
    );
    spent_nothing(&server, &gone);
}

#[tokio::test]
async fn a_job_turned_down_gives_its_slot_back_at_once() {
    // The bug this step is for. Four parked jobs are the engine's whole budget, and until
    // now the only way past that was to wait out `GO_WAIT` — half an hour, in a message
    // that told the analyst to "abandon one" and gave them nowhere to do it.
    let server = served(LABELS).await;
    let mut ids = Vec::new();
    for _ in 0..jobs::MAX_LIVE {
        ids.push(parked(&server).await);
    }
    let (full, _) = post(
        &server.url("/api/patterns/label?org=1"),
        json!({"criterion": "one more"}),
    )
    .await;
    assert_eq!(full, 429);

    let (stopped, _) = post(&server.url(&format!("/api/jobs/{}/stop", ids[0])), json!({})).await;
    assert_eq!(stopped, 200);
    // Waited for, not assumed: the row is what `live_jobs` counts, and the supervisor
    // writes it after killing the child.
    until(&server, ids[0], jobs::EXPIRED).await;

    let (again, body) = post(
        &server.url("/api/patterns/label?org=1"),
        json!({"criterion": "one more"}),
    )
    .await;
    assert_eq!(again, 202, "the freed slot was not free: {body}");
    until(&server, body["id"].as_i64().unwrap(), jobs::WAITING).await;
}

/// The quote is answered once, whichever way it is answered.
///
/// S-38's claim, and it is about the parked map alone. Since S-63 a `/stop` after the go is
/// no longer a refusal — it reaches the running job instead — so the go asked twice is what
/// says the map answers once. That a stop after the go is a *different* answer rather than
/// no answer is asserted below, with a brain that is still running when it arrives.
#[tokio::test]
async fn a_stop_and_a_go_are_the_same_decision_asked_twice() {
    let server = served(LABELS).await;

    // A go, then a second go: the run is already reading and the map it was parked in is
    // empty, so there is nothing left to approve.
    let going = parked(&server).await;
    assert_eq!(post(&server.url(&format!("/api/jobs/{going}/go")), json!({})).await.0, 200);
    let (late, body) = post(&server.url(&format!("/api/jobs/{going}/go")), json!({})).await;
    assert_eq!(late, 409, "a job that had already been told to go accepted a second go: {body}");
    let done = until(&server, going, jobs::DONE).await;
    assert_eq!(done["cost_usd"], 0.0123, "the second click took money off a run that had started");

    // A no, then a go: the child is dead, and the second click finds an empty map.
    let stopping = parked(&server).await;
    assert_eq!(post(&server.url(&format!("/api/jobs/{stopping}/stop")), json!({})).await.0, 200);
    let (after, why) = post(&server.url(&format!("/api/jobs/{stopping}/go")), json!({})).await;
    assert_eq!(after, 409, "a job that was turned down answered a go: {why}");
    let gone = until(&server, stopping, jobs::EXPIRED).await;
    assert_eq!(gone["cost_usd"], 0.0);
}

#[tokio::test]
async fn a_stop_for_a_job_that_is_not_waiting_is_refused_the_way_a_go_is() {
    let server = served(LABELS).await;
    let (missing, _) = post(&server.url("/api/jobs/9999/stop"), json!({})).await;
    assert_eq!(missing, 409);

    // A kind that never parks has nothing to turn down either.
    let server = served(ANSWERS).await;
    let (_, body) = post(&server.url("/api/patterns/clarify?org=1"), json!({"criterion": "x"})).await;
    let id = body["id"].as_i64().unwrap();
    until(&server, id, jobs::DONE).await;
    let (status, why) = post(&server.url(&format!("/api/jobs/{id}/stop")), json!({})).await;
    assert_eq!(status, 409, "{why}");
}

// --- when the database is the thing that fails ----------------------------------------
//
// S-37 and S-38 both ended saying a control here was right and unproven, and both named
// the same missing thing: a `Db` that can be told to fail. It did not need building.
// SQLite can be told to fail by SQL — a `RAISE(ABORT)` trigger makes one table's writes
// return a real `rusqlite::Error` on the real path — and `boot` already hands a test the
// database before the server starts.

/// The ledger refuses to be written.
const NO_SPEND: &str = "CREATE TRIGGER no_spend BEFORE INSERT ON spend
   BEGIN SELECT RAISE(ABORT, 'the ledger is not writable'); END;";

/// The close refuses to be written. `finished_at` is only ever set by the close, so this
/// stops that one statement and leaves every other write to `jobs` alone.
const NO_CLOSE: &str = "CREATE TRIGGER no_close BEFORE UPDATE OF finished_at ON jobs
   BEGIN SELECT RAISE(ABORT, 'the row is not writable'); END;";

/// Every write of `status` refuses. At boot that is only the sweep, because nothing has
/// run yet — and it is a different column from `NO_CLOSE`'s, so the two stay separable
/// even though the close writes both.
const NO_SWEEP: &str = "CREATE TRIGGER no_sweep BEFORE UPDATE OF status ON jobs
   BEGIN SELECT RAISE(ABORT, 'the queue is not writable'); END;";

/// The job log refuses to be written, which is what S-37's one checked write is for.
const NO_LOG: &str = "CREATE TRIGGER no_log BEFORE UPDATE OF log ON jobs
   BEGIN SELECT RAISE(ABORT, 'the log is not writable'); END;";

/// A server over a database that has been sabotaged before it booted.
async fn served_but_broken(body: &str, sql: &'static str) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let brain = fake(dir.path(), body);
    boot(dir, &brain, GO_WAIT, RUN_LIMIT, |db, _| {
        db.conn().execute_batch(sql).unwrap();
    })
    .await
}

/// Poll one job until its log says `needle`. The failures below are quiet by design — the
/// row does not move — so the log is what says the engine got there and gave up.
async fn until_log(server: &Server, id: i64, needle: &str) -> Value {
    let url = server.url(&format!("/api/jobs/{id}"));
    for _ in 0..1500 {
        let (status, body) = get(&url).await;
        assert_eq!(status, 200, "{body}");
        if body["log"].as_str().is_some_and(|l| l.contains(needle)) {
            return body;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let (_, body) = get(&url).await;
    panic!("no {needle:?} in the log after 30s: {body}");
}

/// What the org has actually been charged today.
fn ledger(server: &Server) -> f64 {
    server.db().spend_on(&graphify::now()[..10], 1).unwrap()
}

#[tokio::test]
async fn a_cost_that_cannot_be_booked_does_not_leave_a_done_job() {
    let server = served_but_broken(LABELS, NO_SPEND).await;
    let id = parked(&server).await;
    let (status, body) = post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await;
    assert_eq!(status, 200, "{body}");

    // The brain ran and the money is gone. What must not happen is the row saying so while
    // the ledger does not, because the cap is the ledger and nothing else.
    let job = until_log(&server, id, "could not close this job out").await;
    assert_ne!(job["status"], jobs::DONE, "a done row with no spend: {job}");
    assert_eq!(job["status"], jobs::RUNNING);
    assert_eq!(job["cost_usd"], 0.0, "the row carries a cost: {job}");
    assert_eq!(ledger(&server), 0.0);
}

#[tokio::test]
async fn a_close_that_cannot_be_written_does_not_book_the_spend_either() {
    let server = served_but_broken(LABELS, NO_CLOSE).await;
    let id = parked(&server).await;
    let (status, body) = post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await;
    assert_eq!(status, 200, "{body}");

    // The mirror of the one above, and the reason the two writes share a transaction: a
    // ledger that runs ahead of the rows is a cap that closes early, which is the same
    // fault pointing the other way.
    let job = until_log(&server, id, "could not close this job out").await;
    assert_ne!(job["status"], jobs::DONE);
    assert_eq!(
        ledger(&server),
        0.0,
        "money was booked against a job that never closed"
    );
}

#[tokio::test]
async fn an_ordinary_close_moves_the_row_and_the_ledger_together_every_time() {
    let server = served(LABELS).await;

    for run in 1..=2 {
        let id = parked(&server).await;
        let (status, body) = post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await;
        assert_eq!(status, 200, "{body}");
        let done = until(&server, id, jobs::DONE).await;
        assert_eq!(done["cost_usd"], 0.0123);

        // The day's total, not the job's: the booking still adds to what is there, which
        // is the half of `add_spend` that moving it into the transaction could have lost.
        let want = 0.0123 * f64::from(run);
        assert!(
            (ledger(&server) - want).abs() < 1e-9,
            "after {run} runs the ledger says {}",
            ledger(&server)
        );
    }
}

#[tokio::test]
async fn a_quote_that_cannot_be_recorded_fails_the_job_instead_of_parking_it() {
    let server = served_but_broken(LABELS, NO_LOG).await;
    let (status, body) = post(
        &server.url("/api/patterns/label?org=1"),
        json!({"criterion": "asked for a human", "call_ids": ["c1"], "model": "sonnet", "max_usd": 1.0}),
    )
    .await;
    assert_eq!(status, 202, "{body}");
    let id = body["id"].as_i64().unwrap();

    // S-37's control, proved at last. The price lives in the log, so a log that cannot be
    // written is a quote that is not on record, and a job must not park on a price nobody
    // can be shown. It fails instead, and it fails without spending.
    let job = until(&server, id, jobs::FAILED).await;
    assert_ne!(job["status"], jobs::WAITING);
    assert_eq!(job["cost_usd"], 0.0);
    assert_eq!(ledger(&server), 0.0);
}

// --- and when the sweep at boot is the thing that fails ---------------------------------

/// A database holding one abandoned job, and nothing else. No server: these two are about
/// what the sweep returns, and a server would only hide it by calling it first.
fn left_behind(dir: &TempDir) -> Db {
    let db = Db::open(dir.path().join("graphify.db")).unwrap();
    let org = db.create_org("acme").unwrap();
    db.create_job("label", jobs::WAITING, org, "{}", "2026-09-03T00:00:00.000Z")
        .unwrap();
    db
}

#[test]
fn a_sweep_that_cannot_run_says_what_it_costs_and_not_only_what_failed() {
    let dir = tempfile::tempdir().unwrap();
    let db = left_behind(&dir);
    db.conn().execute_batch(NO_SWEEP).unwrap();

    let said = sweep_abandoned(&db).expect("a sweep that could not run said nothing at all");
    assert!(
        said.contains("the queue is not writable"),
        "the operator cannot tell what went wrong: {said:?}"
    );
    assert!(
        said.contains(&jobs::MAX_LIVE.to_string()) && said.contains("refused"),
        "the operator is told a statement failed but not that the queue is gone: {said:?}"
    );
}

#[test]
fn an_ordinary_sweep_clears_the_slots_and_says_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let db = left_behind(&dir);

    assert_eq!(sweep_abandoned(&db), None);
    assert_eq!(db.live_jobs(jobs::RUNNING, jobs::WAITING).unwrap(), 0);
}

#[tokio::test]
async fn a_sweep_that_cannot_run_does_not_stop_the_rest_of_the_product() {
    let dir = tempfile::tempdir().unwrap();
    let brain = fake(dir.path(), LABELS);
    let server = boot(dir, &brain, GO_WAIT, RUN_LIMIT, |db, org| {
        for _ in 0..jobs::MAX_LIVE {
            db.create_job("label", jobs::WAITING, org, "{}", "2026-09-03T00:00:00.000Z")
                .unwrap();
        }
        db.conn().execute_batch(NO_SWEEP).unwrap();
    })
    .await;

    // What the failure costs, in full: the queue is held by rows nobody can reach, and the
    // 429 tells the operator to abandon one of them. That is the sentence's claim, proved.
    let (status, refused) = post(
        &server.url("/api/patterns/plan?org=1"),
        json!({"criterion": "x"}),
    )
    .await;
    assert_eq!(status, 429, "{refused}");

    // And what it does not cost. Everything reading another table is unharmed, which is
    // why booting anyway is the right policy rather than a convenient one.
    let (status, orgs) = get(&server.url("/api/orgs")).await;
    assert_eq!(status, 200, "{orgs}");

    // The rows the sweep could not clear are still readable, which is what the comment on
    // the call has claimed since S-22 and nothing checked.
    let (status, stale) = get(&server.url("/api/jobs/1")).await;
    assert_eq!(status, 200, "{stale}");
    assert_eq!(stale["status"], jobs::WAITING);
}

// --- and where the person at the browser finds out ---------------------------------------

/// The board, read the way the banner reads it.
async fn notices(server: &Server) -> (Vec<Value>, i64) {
    let (status, body) = get(&server.url("/api/notices")).await;
    assert_eq!(status, 200, "{body}");
    (
        body["notices"].as_array().unwrap().clone(),
        body["dropped"].as_i64().unwrap(),
    )
}

/// Every notice's text, joined, for the assertions that only care that something was said.
fn said(notices: &[Value]) -> String {
    notices
        .iter()
        .map(|n| n["text"].as_str().unwrap())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn a_board_keeps_what_it_can_and_counts_what_it_could_not() {
    let board = Notices::new();
    for n in 0..Notices::KEEP + 3 {
        board.push(format!("notice {n}"));
    }

    let (kept, dropped) = board.all();
    assert_eq!(kept.len(), Notices::KEEP);
    // Newest first, and the three that fell off are the three oldest.
    assert_eq!(kept[0].text, format!("notice {}", Notices::KEEP + 2));
    assert_eq!(dropped, 3, "the bound lost three notices in silence");
}

#[test]
fn a_board_nothing_has_happened_to_says_nothing() {
    let (kept, dropped) = Notices::new().all();
    assert!(kept.is_empty());
    assert_eq!(dropped, 0);
}

#[tokio::test]
async fn a_sweep_that_cannot_run_is_on_the_board_and_not_only_on_stderr() {
    // A row for the sweep to fail on. The trigger fires per row, so a database with
    // nothing left behind is one where the sweep succeeds by having nothing to do.
    let dir = tempfile::tempdir().unwrap();
    let brain = fake(dir.path(), LABELS);
    let server = boot(dir, &brain, GO_WAIT, RUN_LIMIT, |db, org| {
        db.create_job("label", jobs::WAITING, org, "{}", "2026-09-03T00:00:00.000Z")
            .unwrap();
        db.conn().execute_batch(NO_SWEEP).unwrap();
    })
    .await;

    // S-40 wrote this sentence and sent it where nobody was looking. This is the whole
    // point of the step: the person who has the tab open can now read it.
    let (kept, dropped) = notices(&server).await;
    assert_eq!(kept.len(), 1, "the boot said nothing: {kept:?}");
    assert!(
        said(&kept).contains(&jobs::MAX_LIVE.to_string()),
        "the notice names the error but not the cost: {kept:?}"
    );
    assert_eq!(dropped, 0);
}

#[tokio::test]
async fn a_close_that_cannot_be_written_is_on_the_board_and_says_what_it_holds() {
    let server = served_but_broken(LABELS, NO_CLOSE).await;
    let id = parked(&server).await;
    let (status, body) = post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await;
    assert_eq!(status, 200, "{body}");
    until_log(&server, id, "could not close this job out").await;

    let (kept, _) = notices(&server).await;
    let text = said(&kept);
    assert!(
        text.contains(&format!("job {id}")),
        "the notice does not say which job: {kept:?}"
    );
    // The consequence, which this sentence did not carry before it had a reader: the row
    // is still live and one of the four slots is gone until a restart.
    assert!(
        text.contains("running") && text.contains(&jobs::MAX_LIVE.to_string()),
        "the operator is told a write failed but not that a slot is held: {kept:?}"
    );
}

#[tokio::test]
async fn a_server_that_nothing_has_gone_wrong_on_has_an_empty_board() {
    let server = served(LABELS).await;
    let id = parked(&server).await;
    let (status, body) = post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await;
    assert_eq!(status, 200, "{body}");
    until(&server, id, jobs::DONE).await;

    // A job that ran, was paid for and closed leaves nothing to say. A banner that appears
    // on an ordinary afternoon is a banner nobody reads on the day it matters.
    let (kept, dropped) = notices(&server).await;
    assert!(kept.is_empty(), "an ordinary run said something: {kept:?}");
    assert_eq!(dropped, 0);
}

// --- and what the row was, all the way along ------------------------------------------
//
// The seam a fourth time, and for the opposite purpose. `RAISE(ABORT)` above makes one
// write fail; this makes every write remembered. `park` says *"Only a go changes the row"*
// and nothing checked it, and three steps deferred checking it on the grounds that it
// needed a clock the test owns. It does not. When the row said something is not the claim
// — which statements ran is — and a database can be asked that directly.

/// Every status a job is ever written, in the order it was written.
const TRAIL: &str = "CREATE TABLE trail (n INTEGER PRIMARY KEY, job INTEGER NOT NULL,
                       status TEXT NOT NULL);
   CREATE TRIGGER trail_born AFTER INSERT ON jobs
     BEGIN INSERT INTO trail (job, status) VALUES (new.id, new.status); END;
   CREATE TRIGGER trail_moved AFTER UPDATE OF status ON jobs
     BEGIN INSERT INTO trail (job, status) VALUES (new.id, new.status); END;";

/// A server whose every status write is written down as well as applied.
async fn watched(body: &str, wait: Duration) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let brain = fake(dir.path(), body);
    boot(dir, &brain, wait, RUN_LIMIT, |db, _| {
        db.conn().execute_batch(TRAIL).unwrap();
    })
    .await
}

fn trail(server: &Server, id: i64) -> Vec<String> {
    let db = server.db();
    let mut ask = db
        .conn()
        .prepare("SELECT status FROM trail WHERE job = ?1 ORDER BY n")
        .unwrap();
    let mut rows = ask.query([id]).unwrap();
    let mut seen = Vec::new();
    while let Some(row) = rows.next().unwrap() {
        seen.push(row.get::<_, String>(0).unwrap());
    }
    seen
}

#[tokio::test]
async fn a_job_that_is_turned_down_was_running_once_and_only_before_its_price() {
    let server = watched(LABELS, GO_WAIT).await;
    let id = parked(&server).await;
    assert_eq!(post(&server.url(&format!("/api/jobs/{id}/stop")), json!({})).await.0, 200);
    until(&server, id, jobs::EXPIRED).await;

    // The whole history, not a poll of the current status: the claim is that `running`
    // never comes back after the price is shown, and only a history can say never. The
    // one `running` here is the span between the process starting and the quote landing,
    // which is what `running` is documented to mean and is not the one in question.
    assert_eq!(
        trail(&server, id),
        ["running", "waiting", "expired"],
        "a job that was turned down read something"
    );
}

#[tokio::test]
async fn a_job_nobody_answered_in_time_has_the_history_of_one_turned_down() {
    let server = watched(LABELS, Duration::from_millis(200)).await;
    let (_, body) = post(
        &server.url("/api/patterns/label?org=1"),
        json!({"criterion": "asked for a human"}),
    )
    .await;
    let id = body["id"].as_i64().unwrap();
    until(&server, id, jobs::EXPIRED).await;

    // Identical, which is the point S-38 made in prose when it refused to add a `stopped`
    // status: walking away and being walked away from are the same fact about the row, and
    // the reason line is the only place they differ.
    assert_eq!(trail(&server, id), ["running", "waiting", "expired"]);
}

#[tokio::test]
async fn a_job_told_to_go_is_written_running_a_second_time() {
    // The guard the other three rest on. A trail that recorded nothing would pass every
    // assertion above, because every one of them is about something not being there.
    let server = watched(LABELS, GO_WAIT).await;
    let id = parked(&server).await;
    assert_eq!(post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await.0, 200);
    until(&server, id, jobs::DONE).await;

    assert_eq!(trail(&server, id), ["running", "waiting", "running", "done"]);
}

#[tokio::test]
async fn a_kind_that_never_parks_is_running_and_then_finished() {
    let server = watched(ANSWERS, GO_WAIT).await;
    let (_, body) = post(&server.url("/api/patterns/clarify?org=1"), json!({"criterion": "x"})).await;
    let id = body["id"].as_i64().unwrap();
    until(&server, id, jobs::DONE).await;

    // No `waiting` anywhere, because nothing ever asked: `clarify` is handed its request
    // and its end-of-file together and has no go to block on.
    assert_eq!(trail(&server, id), ["running", "done"]);
}

// --- what a job costs when the brain does not say -------------------------------------

/// A brain that quotes $0.0428, waits for the go, and then answers with `result`.
///
/// The quote is the point of it: every one of these jobs has a price on record, put there
/// by the same brain, checked by `price` and written to the log, before the line that fails
/// to repeat it.
fn priced_but(result: &str) -> String {
    format!(
        r#"
read -r request
echo "ESTIMATE 0.0428"
read -r go
echo '{result}'
"#
    )
}

/// Run one labelling job through `priced_but` to `done` and hand back the finished job.
async fn booked(result: &str) -> (Server, Value) {
    let server = served(&priced_but(result)).await;
    let id = parked(&server).await;
    assert_eq!(post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await.0, 200);
    let done = until(&server, id, jobs::DONE).await;
    (server, done)
}

#[tokio::test]
async fn a_job_that_does_not_say_what_it_cost_is_booked_at_what_it_quoted() {
    // Four ways for a result to carry no price, and the fourth is the one that used to go
    // through untouched: `-5` parses as a number and would be written into `cost_usd` and
    // handed to the browser as what this job cost. `price` has refused a negative on the
    // quote since S-37 for that reason; `money` is now the same judgement on the result.
    for result in [
        r#"{"labels":[{"call_id":"c1","match":true}],"stopped":null}"#,
        r#"{"labels":[],"usd":null,"stopped":null}"#,
        r#"{"labels":[],"usd":"0.0123","stopped":null}"#,
        r#"{"labels":[],"usd":-5,"stopped":null}"#,
    ] {
        let (_server, done) = booked(result).await;
        assert_eq!(done["cost_usd"], 0.0428, "booked wrong for {result}");
        // The output is still there and the job still reads `done`: the money is spent
        // either way, and failing it would lose the labels without recovering a cent.
        assert!(done["output"].is_object(), "the result was thrown away: {done}");
        assert!(
            done["log"].as_str().unwrap().contains("booked at the $0.0428 it quoted"),
            "the log does not say what happened: {done}"
        );
    }
}

#[tokio::test]
async fn a_job_that_says_what_it_cost_is_booked_at_that_and_not_at_its_quote() {
    // The quote is a fallback, not a floor. A run that came in under what it quoted books
    // what it came in at.
    let (server, done) = booked(r#"{"labels":[],"usd":0.0123,"stopped":null}"#).await;
    assert_eq!(done["cost_usd"], 0.0123);
    assert_eq!(done["estimate_usd"], 0.0428);
    assert_eq!(ledger(&server), 0.0123);
    assert!(done["log"].as_str().unwrap().contains("ESTIMATE 0.0428"));
    assert!(!done["log"].as_str().unwrap().contains("did not say what it cost"), "{done}");
}

#[tokio::test]
async fn a_job_that_says_it_cost_nothing_is_still_booked_at_nothing() {
    // The half of the rule that keeps zero meaning what it means. A run the cap stopped
    // before it sent anything really did cost nothing, says so, and must not be given its
    // ceiling instead — that would be the same substitution wearing the other sign.
    let (server, done) = booked(r#"{"labels":[],"usd":0,"stopped":"cap"}"#).await;
    assert_eq!(done["cost_usd"], 0.0);
    assert_eq!(ledger(&server), 0.0, "a free run reached the ledger");
}

#[tokio::test]
async fn what_a_silent_job_books_reaches_the_ledger_the_daily_cap_reads() {
    // The row is a report; the ledger is an input. `sync.rs` works out what is left of the
    // day as `cap_usd - spend_on(day, org)`, so a booking that stops at the row leaves
    // every later run that day quoted against a budget that never shrank.
    let (server, _done) = booked(r#"{"labels":[],"stopped":null}"#).await;
    assert_eq!(ledger(&server), 0.0428);
}

#[tokio::test]
async fn a_job_with_no_price_and_no_quote_is_booked_at_nothing_and_says_so() {
    // The tier reached by a brain that neither quotes nor prices. In the product that
    // shape is `daily`, which D-8 gives a cap instead of a click and which therefore prints
    // no `ESTIMATE`; `ANSWERS` is the cheapest fake that produces it. There is no number to
    // fall back on, and inventing one from the request would let whoever wrote the request
    // decide what an unpriced job cost. So the zero stands — what changes is that it no
    // longer passes for a job that was free.
    let server = served(ANSWERS).await;
    let (_, body) = post(&server.url("/api/patterns/plan?org=1"), json!({"criterion": "x"})).await;
    let done = until(&server, body["id"].as_i64().unwrap(), jobs::DONE).await;

    assert_eq!(done["cost_usd"], 0.0);
    assert!(done["estimate_usd"].is_null(), "{done}");
    assert_eq!(ledger(&server), 0.0);
    assert!(
        done["log"].as_str().unwrap().contains("quoted no price either"),
        "a job booked at nothing said nothing about it: {done}"
    );
}

#[tokio::test]
async fn the_price_a_silent_job_is_booked_at_is_the_one_the_browser_was_shown() {
    // `converse` carries the quote forward rather than reading it back out of the log, and
    // this is the risk that buys: two `ESTIMATE` lines, and the number booked has to be the
    // number `estimate` reads back for `GET /api/jobs/{id}`, which is the last one.
    let server = served(
        r#"
read -r request
echo "ESTIMATE 0.0100"
read -r go
echo "ESTIMATE 0.0428"
echo '{"labels":[],"stopped":null}'
"#,
    )
    .await;
    let id = parked(&server).await;
    assert_eq!(post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await.0, 200);
    let done = until(&server, id, jobs::DONE).await;

    assert_eq!(done["estimate_usd"], 0.0428, "{done}");
    assert_eq!(done["cost_usd"], 0.0428, "{done}");
}

// --- what a job spent before it died ---------------------------------------------------

/// A brain that quotes, waits for the go, prints `parting` and then fails.
///
/// The quote matters here only because a labelling job has to be parked and released to
/// reach the brain at all; what is under test is the last line before a non-zero exit.
fn died_saying(parting: &str) -> String {
    format!(
        r#"
read -r request
echo "ESTIMATE 0.0428"
read -r go
{parting}
echo 'the model answered with something that will not parse' >&2
exit 1
"#
    )
}

/// Run one labelling job through `died_saying` to `failed` and hand back the finished job.
async fn died(parting: &str) -> (Server, Value) {
    let server = served(&died_saying(parting)).await;
    let id = parked(&server).await;
    assert_eq!(post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await.0, 200);
    let job = until(&server, id, jobs::FAILED).await;
    (server, job)
}

#[tokio::test]
async fn a_job_that_failed_after_spending_is_booked_at_what_it_spent() {
    // The brain reached a model, was billed, and could not coerce the answer. Before S-58
    // this row read `failed` with a cost of zero and the ledger never heard about it.
    let (server, job) = died(r#"echo '{"usd":0.039}'"#).await;
    assert_eq!(job["cost_usd"], 0.039, "{job}");
    assert_eq!(ledger(&server), 0.039, "the cap reads the ledger and nothing else");
    assert!(
        job["log"].as_str().unwrap().contains("failed after spending $0.0390"),
        "the substitution is not on the record: {job}"
    );
}

#[tokio::test]
async fn what_a_failed_job_spent_reaches_the_ledger_the_daily_cap_reads() {
    // The consequence, not the column. `sync.rs` works out what is left of the day by
    // subtracting this ledger from the cap, so a failure booked at zero raises the day's
    // budget by exactly what it spent.
    let server = served(&died_saying(r#"echo '{"usd":0.039}'"#)).await;
    for _ in 0..3 {
        let id = parked(&server).await;
        assert_eq!(post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await.0, 200);
        until(&server, id, jobs::FAILED).await;
    }
    assert!((ledger(&server) - 0.117).abs() < 1e-9, "ledger: {}", ledger(&server));
}

#[tokio::test]
async fn a_job_that_failed_before_spending_is_booked_at_nothing_and_says_nothing() {
    // The brain got as far as saying it had spent nothing, which is what every failure
    // before a model reports. Zero is correct and `db.rs` writes no ledger row for it, so
    // there is nothing to announce either.
    let (server, job) = died(r#"echo '{"usd":0}'"#).await;
    assert_eq!(job["cost_usd"], 0.0, "{job}");
    assert_eq!(ledger(&server), 0.0);
    let log = job["log"].as_str().unwrap();
    assert!(!log.contains("failed after spending"), "a free failure was announced: {log}");
    assert!(!log.contains("without saying"), "a job that said so was called silent: {log}");
}

#[tokio::test]
async fn a_job_that_died_without_saying_what_it_spent_says_that_much() {
    // A killed process leaves nothing behind. Zero is the only number available, and it is
    // a different claim from the one above — so the log carries which one this is rather
    // than letting the two share a value the way S-56 and S-57 both found them sharing one.
    for parting in ["", "echo 'not json at all'", r#"echo '{"usd":-5}'"#] {
        let (server, job) = died(parting).await;
        assert_eq!(job["cost_usd"], 0.0, "booked something for {parting:?}: {job}");
        assert_eq!(ledger(&server), 0.0);
        assert!(
            job["log"].as_str().unwrap().contains("without saying what it had spent"),
            "silence went unrecorded for {parting:?}: {job}"
        );
    }
}

#[tokio::test]
async fn a_job_that_finished_is_not_touched_by_any_of_this() {
    // The `Ok` branch is S-57's and this step does not reach into it. Same brain shape, same
    // parting line, one difference: it exits zero.
    let brain = r#"
read -r request
echo "ESTIMATE 0.0428"
read -r go
echo '{"labels":[],"usd":0.039,"stopped":null}'
"#;
    let server = served(brain).await;
    let id = parked(&server).await;
    assert_eq!(post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await.0, 200);
    let done = until(&server, id, jobs::DONE).await;
    assert_eq!(done["cost_usd"], 0.039);
    assert_eq!(ledger(&server), 0.039);
    assert!(!done["log"].as_str().unwrap().contains("failed after spending"), "{done}");
}


// --- a brain that stops answering -----------------------------------------------------
//
// `GO_WAIT` used to be the only duration in `jobs.rs`, and it covers the interval where a
// labelling job sits at its price. After the go there was no clock at all: `converse` read
// stdout to end-of-file and `supervise` called `child.wait()`, and a child that never wrote
// another line and never exited was waited on for as long as the engine ran. Nothing on the
// far side has a clock either — no client in `baml_src/clients.baml` declares a request
// timeout, and a socket that was accepted and never answered has not failed, so
// `retry_policy Backoff` never sees it.

/// Short enough to sit through, long enough that starting a shell is not itself mistaken for
/// a silence. The clock starts when the child is spawned, so a brain that never gets as far
/// as reading its request is a brain saying nothing — which is right, and which is why this
/// cannot be tightened: every test in this file runs at once, and three seconds was not
/// always enough for a shell to reach its first line on a machine running the rest of them.
const A_SHORT_SILENCE: Duration = Duration::from_secs(6);

/// A brain that takes the go and then says nothing at all, which is what a provider that
/// accepts the connection and never answers looks like from up here.
///
/// `exec`, so the shell is replaced rather than left waiting on a child of its own. A
/// grandchild would inherit the pipes and hold them open past the kill, which is a real
/// limit of killing one process and is written up in this step's Not-done — it is not what
/// these tests are measuring.
const GOES_QUIET: &str = r#"
read -r request
echo "ESTIMATE 0.0428"
read -r go
exec sleep 300
"#;

#[tokio::test]
async fn a_brain_that_stops_answering_is_stopped() {
    let server = served_within(GOES_QUIET, A_SHORT_SILENCE).await;
    let id = parked(&server).await;
    assert_eq!(post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await.0, 200);

    let done = until(&server, id, jobs::FAILED).await;
    let log = done["log"].as_str().unwrap();
    assert!(log.contains("said nothing for 6s and was stopped"), "{log}");
    // Nothing is booked for it. The child printed no last line, so there is no figure to
    // read, and S-58's rule is that a number nobody has is not zero — it is said out loud.
    assert_eq!(done["cost_usd"], 0.0);
    // This brain announces nothing on its way, so there is no figure to fall back on and
    // S-62's third tier says so rather than passing a zero off as a price (S-58's rule).
    assert!(log.contains("reported nothing on the way"), "{log}");
}

#[tokio::test]
async fn the_slot_a_silent_child_held_comes_back() {
    // Four of them is every slot there is, and before this step the fifth request was
    // refused until somebody restarted the engine: `stop` reaches a parked child only, and
    // `sweep_abandoned` runs once, at startup.
    let server = served_within(GOES_QUIET, A_SHORT_SILENCE).await;
    // Started together rather than one after another, so the four clocks run at once and the
    // test costs one silence instead of four.
    let mut ids = Vec::new();
    for _ in 0..jobs::MAX_LIVE {
        ids.push(parked(&server).await);
    }
    for id in &ids {
        assert_eq!(post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await.0, 200);
    }
    for id in &ids {
        until(&server, *id, jobs::FAILED).await;
    }

    assert_eq!(server.db().live_jobs(jobs::RUNNING, jobs::WAITING).unwrap(), 0);
    let (status, body) = post(
        &server.url("/api/patterns/label?org=1"),
        json!({"criterion": "asked for a human", "call_ids": ["c1"], "model": "sonnet", "max_usd": 1.0}),
    )
    .await;
    assert_eq!(status, 202, "{body}");
}

#[tokio::test]
async fn a_brain_that_keeps_talking_is_left_alone_however_long_it_takes() {
    // The whole reason this clock is on silence and not on runtime. This child runs for
    // longer than the limit and is never quiet for a twentieth of it.
    let brain = r#"
read -r request
echo "ESTIMATE 0.0428"
read -r go
i=0
while [ $i -lt 24 ]; do
  echo "PROGRESS $i/24" >&2
  sleep 0.3
  i=$((i + 1))
done
echo '{"labels":[],"usd":0.0231,"stopped":null}'
"#;
    let server = served_within(brain, A_SHORT_SILENCE).await;
    let id = parked(&server).await;
    assert_eq!(post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await.0, 200);

    let done = until(&server, id, jobs::DONE).await;
    assert_eq!(done["cost_usd"], 0.0231);
    assert!(!done["log"].as_str().unwrap().contains("said nothing"), "{done}");
}

#[tokio::test]
async fn a_job_parked_on_its_price_is_not_a_job_saying_nothing() {
    // A parked child is silent on purpose and `GO_WAIT` is what bounds it. A second clock
    // over the same wait would make the shorter of the two the real one, and half an hour to
    // read a plan table would quietly become four hundred milliseconds.
    let dir = tempfile::tempdir().unwrap();
    let brain = fake(dir.path(), LABELS);
    let server = boot(dir, &brain, GO_WAIT, A_SHORT_SILENCE, |_, _| {}).await;
    let id = parked(&server).await;
    tokio::time::sleep(A_SHORT_SILENCE + Duration::from_millis(500)).await;

    let (status, body) = get(&server.url(&format!("/api/jobs/{id}"))).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], jobs::WAITING, "the parked child was killed by the wrong clock");
    assert_eq!(post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await.0, 200);
    assert_eq!(until(&server, id, jobs::DONE).await["cost_usd"], 0.0123);
}

// --- a start the machine starved (S-67) -----------------------------------------------

/// A brain that says nothing the first time it is spawned and behaves the second.
///
/// What a machine too busy to start a shell looks like from the engine's side: the row is
/// killed by the silence clock with an empty log and no quote on it. The marker is written
/// before the stall rather than after, because the stall ends in a kill and nothing after
/// `exec` runs.
const SLOW_TO_START: &str = r#"
if [ ! -f "$here/started" ]; then
  : > "$here/started"
  exec sleep 300
fi
read -r request
echo "ESTIMATE 0.0428"
read -r go
echo '{"labels":[{"call_id":"c1","match":true}],"usd":0.0123,"stopped":null}'
"#;

#[tokio::test]
async fn a_child_the_machine_never_let_start_is_started_again() {
    let server = served_within(SLOW_TO_START, A_SHORT_SILENCE).await;
    // The second row, not the first: the first is on the record as failed, and reading that
    // row is how this was decided. Nothing is hidden and nothing is retried but the start.
    let id = parked(&server).await;
    assert_eq!(id, 2);

    let (_, first) = get(&server.url("/api/jobs/1")).await;
    assert_eq!(first["status"], jobs::FAILED, "{first}");
    assert_eq!(first["cost_usd"], 0.0, "a job that never started booked money: {first}");

    // And the job that did start is an ordinary one, all the way to its price and its go.
    assert_eq!(post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await.0, 200);
    assert_eq!(until(&server, id, jobs::DONE).await["cost_usd"], 0.0123);
}

#[test]
fn a_job_that_quoted_before_it_went_quiet_is_an_answer_and_not_a_slow_start() {
    // The reading from the other side, and the whole of what keeps it narrow. Both of these
    // rows were killed by the same clock for the same reason; only one of them is setup.
    let quiet = "the brain said nothing for 6s and was stopped";
    let quiet_at_once = json!({
        "status": "failed",
        "note": format!("{quiet}; it reported nothing on the way either"),
        "log": format!("{quiet}; it reported nothing on the way either\n"),
    });
    assert!(never_started(&quiet_at_once));

    let quiet_after_working = json!({
        "status": "failed",
        "note": format!("{quiet}; the $0.8210 it had reported spending has been booked"),
        "log": format!("ESTIMATE 1.0000\nSPENT 0.821000\n{quiet}; the $0.8210 it had \
                        reported spending has been booked\n"),
    });
    assert!(!never_started(&quiet_after_working), "a run that had spent money was retried");

    // An ending that is not this clock's is never setup, however little the job said.
    let fell_over = json!({
        "status": "failed",
        "note": Value::Null,
        "log": "BamlError: no key for 'Sonnet'\n",
    });
    assert!(!never_started(&fell_over));
}

// --- what a killed brain had already spent (S-62) ---------------------------------------

/// A labelling brain that reads twenty waves, says what each one has cost it, and then
/// stalls on the twenty-first. `exec` for the reason `GOES_QUIET` says.
const SPENDS_THEN_QUIET: &str = r#"
read -r request
echo "ESTIMATE 1.0000"
read -r go
i=1
while [ $i -le 20 ]; do
  echo "PROGRESS $i/21" >&2
  echo "SPENT 0.$(printf '%06d' $((i * 41050)))" >&2
  i=$((i + 1))
done
exec sleep 300
"#;

/// What the last of those twenty lines says.
const TWENTY_WAVES: f64 = 0.821_000;

#[tokio::test]
async fn a_killed_child_is_booked_at_what_it_said_it_had_spent() {
    let server = served_within(SPENDS_THEN_QUIET, A_SHORT_SILENCE).await;
    let id = parked(&server).await;
    assert_eq!(post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await.0, 200);

    let done = until(&server, id, jobs::FAILED).await;
    let log = done["log"].as_str().unwrap();
    assert_eq!(done["cost_usd"], TWENTY_WAVES, "{log}");
    assert!(log.contains("said nothing for 6s and was stopped"), "{log}");
    assert!(log.contains("$0.8210 it had reported spending"), "{log}");
}

#[tokio::test]
async fn what_a_killed_child_spent_reaches_the_days_ledger() {
    // The row is what the browser shows; the ledger is what the cap is worked out from, and
    // `sync.rs` subtracts one from the other. A cost booked into the row alone is a day
    // whose remaining budget is still wrong.
    let server = served_within(SPENDS_THEN_QUIET, A_SHORT_SILENCE).await;
    let id = parked(&server).await;
    assert_eq!(post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await.0, 200);
    until(&server, id, jobs::FAILED).await;

    let day = graphify::now().split('T').next().unwrap().to_string();
    assert_eq!(server.db().spend_on(&day, 1).unwrap(), TWENTY_WAVES);
}

#[tokio::test]
async fn a_child_that_finishes_is_booked_at_its_own_last_line() {
    // The announcement is a fallback and never more than that. A brain that exits on its own
    // has said what the whole run cost, and that figure is the complete one.
    let brain = r#"
read -r request
echo "ESTIMATE 0.0428"
read -r go
echo "PROGRESS 1/1" >&2
echo "SPENT 0.900000" >&2
echo '{"labels":[{"call_id":"c1","match":true}],"usd":0.0123,"stopped":null}'
"#;
    let server = served_within(brain, A_SHORT_SILENCE).await;
    let id = parked(&server).await;
    assert_eq!(post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await.0, 200);

    assert_eq!(until(&server, id, jobs::DONE).await["cost_usd"], 0.0123);
}

#[tokio::test]
async fn a_failed_child_that_printed_no_result_is_booked_at_what_it_announced() {
    // The other way to reach the same gap, and the one that does not need a watchdog: a
    // brain that was billed and then died on its own without printing S-58's last line.
    let brain = r#"
read -r request
echo "ESTIMATE 1.0000"
read -r go
echo "SPENT 0.500000" >&2
echo "died on the way home" >&2
exit 1
"#;
    let server = served_within(brain, A_SHORT_SILENCE).await;
    let id = parked(&server).await;
    assert_eq!(post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await.0, 200);

    let done = until(&server, id, jobs::FAILED).await;
    assert_eq!(done["cost_usd"], 0.5, "{done}");
    assert!(done["log"].as_str().unwrap().contains("$0.5000 it had reported"), "{done}");
}

#[tokio::test]
async fn a_spend_line_that_is_not_money_is_not_taken_for_money() {
    // Same four ways in as S-37's quote, on the same parser. A total that does not parse, a
    // non-finite one that serialises as `null`, and a negative one that would reach the row
    // looking like a refund.
    let brain = r#"
read -r request
echo "ESTIMATE 1.0000"
read -r go
echo "SPENT nought" >&2
echo "SPENT nan" >&2
echo "SPENT inf" >&2
echo "SPENT -5" >&2
exec sleep 300
"#;
    let server = served_within(brain, A_SHORT_SILENCE).await;
    let id = parked(&server).await;
    assert_eq!(post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await.0, 200);

    let done = until(&server, id, jobs::FAILED).await;
    assert_eq!(done["cost_usd"], 0.0, "{done}");
    assert!(done["log"].as_str().unwrap().contains("reported nothing on the way"), "{done}");
}

// --- a run a person can stop (S-63) ---------------------------------------------------

/// A healthy long labelling run: forty waves, never silent, spending as it goes. The
/// silence limit never fires on this one, which is the point — `RUN_LIMIT` is a bound on
/// a brain that has stopped talking and says nothing about one that is working.
const LONG_RUN: &str = r#"
read -r request
echo "ESTIMATE 1.0000"
read -r go
i=1
while [ $i -le 40 ]; do
  echo "PROGRESS $i/40" >&2
  echo "SPENT 0.$(printf '%06d' $((i * 25000)))" >&2
  sleep 0.2
  i=$((i + 1))
done
echo '{"labels":[],"usd":1.000000,"stopped":null}'
"#;

/// Start a labelling run on `LONG_RUN` and wait until it is properly under way.
async fn running(server: &Server) -> i64 {
    let id = parked(server).await;
    assert_eq!(post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await.0, 200);
    until_log(server, id, "PROGRESS 3/40").await;
    id
}

#[tokio::test]
async fn a_running_job_can_be_stopped() {
    let server = served(LONG_RUN).await;
    let id = running(&server).await;

    let (code, said) = post(&server.url(&format!("/api/jobs/{id}/stop")), json!({})).await;
    assert_eq!(code, 200, "a run that was spending refused to stop: {said}");
    // The answer names the status the row will carry, not `expired`: this one has spent.
    assert_eq!(said["status"], jobs::STOPPED, "{said}");

    let row = until(&server, id, jobs::STOPPED).await;
    let log = row["log"].as_str().unwrap();
    assert!(log.contains("stopped while it was working"), "{log}");
}

#[tokio::test]
async fn a_stopped_run_stops_reading() {
    // The defect this closes, and the only assertion in the file that is about a child
    // still being alive: before S-63 the stop was refused and the run went on to read every
    // call it had been quoted for.
    let server = served(LONG_RUN).await;
    let id = running(&server).await;

    let at_stop = get(&server.url(&format!("/api/jobs/{id}"))).await.1;
    let before = at_stop["progress"]["done"].as_i64().unwrap();
    assert_eq!(post(&server.url(&format!("/api/jobs/{id}/stop")), json!({})).await.0, 200);
    let row = until(&server, id, jobs::STOPPED).await;

    // Forty waves is what it was going to read. It stopped within a few of where it was
    // when the button was pressed, and nowhere near the end.
    let done = row["progress"]["done"].as_i64().unwrap();
    assert!(done < 40, "the run read every wave it had been quoted for: {row}");
    assert!(done >= before, "the run went backwards: {before} then {done}");
}

#[tokio::test]
async fn a_stopped_run_is_booked_at_what_it_had_spent() {
    // S-62 is what makes the stop safe, and this is the assertion that says so: the figure
    // is the last `SPENT` line the child got out before it was killed, which is a quarter of
    // a cent times however many waves it had reached.
    let server = served(LONG_RUN).await;
    let id = running(&server).await;
    assert_eq!(post(&server.url(&format!("/api/jobs/{id}/stop")), json!({})).await.0, 200);

    let row = until(&server, id, jobs::STOPPED).await;
    let log = row["log"].as_str().unwrap();
    let cost = row["cost_usd"].as_f64().unwrap();
    // Against the child's own last announcement rather than against a sum worked out here:
    // what the row should carry is the figure that came off the wire, and a second
    // arithmetic in the test is a second thing to be wrong.
    let announced: f64 = log
        .lines()
        .filter_map(|l| l.trim().strip_prefix("SPENT "))
        .next_back()
        .expect("the child announced nothing")
        .parse()
        .unwrap();
    assert_eq!(cost, announced, "booked something other than what it announced: {log}");
    assert!(cost > 0.0, "a run that had spent was booked at nothing: {log}");
    assert!(log.contains("has been booked"), "{log}");
}

#[tokio::test]
async fn what_a_stopped_run_spent_reaches_the_days_ledger() {
    // The row is what the browser shows; the ledger is what the day's remaining budget is
    // worked out from. A stop that booked into one and not the other would be a cap raised
    // by exactly the amount the stop saved, which is the second Must-never.
    let server = served(LONG_RUN).await;
    let id = running(&server).await;
    assert_eq!(post(&server.url(&format!("/api/jobs/{id}/stop")), json!({})).await.0, 200);
    let row = until(&server, id, jobs::STOPPED).await;

    let day = graphify::now().split('T').next().unwrap().to_string();
    assert_eq!(server.db().spend_on(&day, 1).unwrap(), row["cost_usd"].as_f64().unwrap());
}

#[tokio::test]
async fn the_slot_a_stopped_run_held_comes_back() {
    // A stopped job that stayed `running` would hold one of `MAX_LIVE` until the engine was
    // restarted, which is the 429 the stop exists to relieve.
    let server = served(LONG_RUN).await;
    let id = running(&server).await;
    assert_eq!(post(&server.url(&format!("/api/jobs/{id}/stop")), json!({})).await.0, 200);
    until(&server, id, jobs::STOPPED).await;

    let (again, body) = post(
        &server.url("/api/patterns/label?org=1"),
        json!({"criterion": "one more", "call_ids": ["c1"], "model": "sonnet", "max_usd": 1.0}),
    )
    .await;
    assert_eq!(again, 202, "the stopped run was still holding its slot: {body}");
}

#[tokio::test]
async fn a_run_is_stopped_once() {
    let server = served(LONG_RUN).await;
    let id = running(&server).await;
    assert_eq!(post(&server.url(&format!("/api/jobs/{id}/stop")), json!({})).await.0, 200);

    // The second click, while the first is still being carried out. Nothing is left to
    // answer it — the same `false` the parked map gives the second of two clicks.
    let (twice, body) = post(&server.url(&format!("/api/jobs/{id}/stop")), json!({})).await;
    assert_eq!(twice, 409, "a run was stopped twice: {body}");

    let row = until(&server, id, jobs::STOPPED).await;
    // And once it is over, which is the other way of asking the same thing.
    assert_eq!(post(&server.url(&format!("/api/jobs/{id}/stop")), json!({})).await.0, 409);
    assert_eq!(row["status"], jobs::STOPPED);
}

#[tokio::test]
async fn a_run_that_was_not_stopped_is_not_marked_stopped() {
    // The flag is asked for and never set by anything else: a run nobody touched ends where
    // it was going to end, and `stopped` is not a status the engine reaches on its own.
    let server = served(LABELS).await;
    let id = parked(&server).await;
    assert_eq!(post(&server.url(&format!("/api/jobs/{id}/go")), json!({})).await.0, 200);

    let row = until(&server, id, jobs::DONE).await;
    assert_eq!(row["cost_usd"], 0.0123);
    assert!(!row["log"].as_str().unwrap().contains("stopped while it was working"), "{row}");
}

// --- what a dead engine spent (S-64) ----------------------------------------------------

/// A database holding one job that a dead process left mid-flight, with `log` as the lines
/// that process had already written into it.
///
/// Built by hand rather than by running a child, because what is under test is the sweep
/// and a real child would have a real supervisor still alive to finish the row underneath
/// it. The last test in this section runs one anyway, against a log the engine wrote.
fn mid_flight(dir: &TempDir, log: &str) -> (Db, i64) {
    let db = Db::open(dir.path().join("graphify.db")).unwrap();
    let org = db.create_org("acme").unwrap();
    let id = db
        .create_job("label", jobs::RUNNING, org, "{}", "2026-09-03T00:00:00.000Z")
        .unwrap();
    for line in log.lines() {
        db.append_job_log(id, line.trim()).unwrap();
    }
    (db, id)
}

/// The same figure as `ledger` above, off a `Db` this section already has open. Two
/// helpers because the sweep tests have no server to ask through.
fn ledger_of(db: &Db) -> f64 {
    db.spend_on(&graphify::now()[..10], 1).unwrap()
}

/// Waves of a run that was reporting its running total the way `cost.announce` does.
const ANNOUNCED: &str = "
PROGRESS 1/40
SPENT 0.025000
PROGRESS 10/40
SPENT 0.250000
";

#[test]
fn a_run_a_dead_engine_left_is_booked_at_what_it_announced() {
    // The defect. Before this step the sweep wrote `expired` over the row and booked
    // nothing, so a quarter of a dollar left the org's account and no ledger counted it —
    // and `sync` sizes a day's remaining budget by subtracting that ledger from the cap.
    let dir = tempfile::tempdir().unwrap();
    let (db, id) = mid_flight(&dir, ANNOUNCED);

    assert_eq!(sweep_abandoned(&db), None);

    let row = db.job(id).unwrap().unwrap();
    assert_eq!(row.cost_usd, 0.25, "the run was closed at the wrong price: {row:?}");
    assert!(
        row.log.contains("the process running this job is gone"),
        "the row does not say why it was closed: {}",
        row.log
    );
}

#[test]
fn what_a_dead_engine_left_reaches_the_days_ledger() {
    // The row carrying a cost is half of it. The cap is computed off `spend`, so a cost on
    // a row that the ledger never heard about is the same silence with a figure on it.
    let dir = tempfile::tempdir().unwrap();
    let (db, _) = mid_flight(&dir, ANNOUNCED);
    assert_eq!(ledger_of(&db), 0.0);

    assert_eq!(sweep_abandoned(&db), None);

    assert_eq!(ledger_of(&db), 0.25, "the day's cap was raised by what nobody booked");
}

#[test]
fn a_run_a_dead_engine_left_is_not_called_expired() {
    // `expired` is defined in `jobs.rs` as killed *unspent*, and this one has spent. The
    // same argument S-63 made for `stopped`, one death further out.
    let dir = tempfile::tempdir().unwrap();
    let (db, id) = mid_flight(&dir, ANNOUNCED);

    assert_eq!(sweep_abandoned(&db), None);

    let row = db.job(id).unwrap().unwrap();
    assert_eq!(row.status, jobs::ABANDONED);
    assert!(row.finished_at.is_some(), "{row:?}");
}

#[test]
fn a_run_that_announced_nothing_is_booked_at_nothing_and_says_so() {
    // A job killed before it ever reached a model — a parked quote, most of the time. There
    // is no figure to read and S-58's rule is that a number nobody has is not zero, so the
    // row says that rather than carrying a zero that looks like a price.
    let dir = tempfile::tempdir().unwrap();
    let (db, id) = mid_flight(&dir, "PROGRESS 1/40\n");

    assert_eq!(sweep_abandoned(&db), None);

    let row = db.job(id).unwrap().unwrap();
    assert_eq!(row.cost_usd, 0.0);
    assert_eq!(ledger_of(&db), 0.0);
    assert!(row.log.contains("reported nothing on the way"), "{}", row.log);
}

#[test]
fn a_run_that_announced_zero_is_not_a_run_that_announced_nothing() {
    // S-58's two zeros, reached through the sweep. Both book nothing and they are different
    // claims, so the sentence in the row has to be the other one.
    let dir = tempfile::tempdir().unwrap();
    let (db, id) = mid_flight(&dir, "PROGRESS 1/40\nSPENT 0.000000\n");

    assert_eq!(sweep_abandoned(&db), None);

    let row = db.job(id).unwrap().unwrap();
    assert_eq!(row.cost_usd, 0.0);
    assert!(
        row.log.contains("reported spending nothing by then"),
        "a run that said zero was filed as one that said nothing: {}",
        row.log
    );
}

#[test]
fn a_run_with_no_org_is_closed_without_a_cost() {
    // Money is booked against an org and this row has none, so there is nowhere to put the
    // figure. Writing it on the row anyway would be this step's own defect one layer in: a
    // cost that no ledger counted. It is said in the log instead.
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("graphify.db")).unwrap();
    db.create_org("acme").unwrap();
    db.conn()
        .execute(
            "INSERT INTO jobs (id, kind, status, org_id, input, cost_usd, log, created_at)
             VALUES (7, 'label', ?1, NULL, '{}', 0, 'SPENT 0.250000', '2026-09-03T00:00:00.000Z')",
            [jobs::RUNNING],
        )
        .unwrap();

    assert_eq!(sweep_abandoned(&db), None);

    let row = db.job(7).unwrap().unwrap();
    assert_eq!(row.status, jobs::ABANDONED);
    assert_eq!(row.cost_usd, 0.0, "a cost was written that no ledger counted");
    assert_eq!(ledger_of(&db), 0.0);
    assert!(row.log.contains("nowhere to book it"), "{}", row.log);
}

#[tokio::test]
async fn the_sweep_books_off_a_log_a_real_run_wrote() {
    // The one test here that does not build its own log. Everything above asserts about
    // lines this file typed; this one asserts that what the engine actually writes into the
    // column while a child is working is a thing the sweep can read back.
    let server = served(LONG_RUN).await;
    let id = running(&server).await;
    let db = server.db();
    let announced = db
        .job(id)
        .unwrap()
        .unwrap()
        .log
        .lines()
        .rev()
        .find_map(|l| l.trim().strip_prefix("SPENT ").map(str::to_string))
        .expect("the run wrote no running total at all");

    // What the next boot does about the row this process is holding.
    assert_eq!(sweep_abandoned(&db), None);

    let row = db.job(id).unwrap().unwrap();
    assert_eq!(row.status, jobs::ABANDONED);
    assert_eq!(
        format!("{:.6}", row.cost_usd),
        announced,
        "the sweep booked a different figure from the last one the run announced"
    );
}

// --- what the engine says wins (S-65) ---------------------------------------------------

/// A `daily` run's stderr, where pattern 3 fell over, its traceback was printed, its
/// verdicts were salvaged (S-60) and the run carried on.
///
/// `brain/src/graphify_brain/daily.py` catches per pattern and keeps going, so a line
/// naming an exception sitting above everything that happened afterwards is the ordinary
/// shape of a long run's log rather than an unlucky one.
const SALVAGED: &str = "
PROGRESS 1/9
SPENT 0.041000
Traceback (most recent call last):
ValueError: pattern 3 asked about a column that is not there
pattern 3 refund window: failed after reading 40 calls, whose verdicts have been applied
PROGRESS 3/9
SPENT 0.213000
";

#[tokio::test]
async fn the_engines_sentence_about_an_ending_is_on_the_row() {
    // The defect this step is for. The sentence existed and was only ever in `log`, mixed
    // into everything the child had written, where the browser's guess at which line
    // matters could lose it to a traceback from work that recovered.
    let (_server, job) = died(r#"echo '{"usd":0.039}'"#).await;

    let note = job["note"].as_str().expect("the engine's ending carries no sentence");
    assert!(note.contains("failed after spending $0.0390"), "{job}");
    // And still in the log, in the order it happened, for whoever is reading the trail.
    assert!(job["log"].as_str().unwrap().contains(note), "{job}");
}

#[tokio::test]
async fn an_ending_the_brain_wrote_itself_carries_no_sentence() {
    // The null is the point. A brain that raised and said it had spent nothing is an
    // ending the engine has nothing to add to, and its own complaint is what a reader
    // wants. An empty string here would be a headline of nothing at all.
    let (_server, job) = died(r#"echo '{"usd":0}'"#).await;

    assert!(job["note"].is_null(), "the engine added a sentence it had no business adding: {job}");
    assert!(
        job["log"].as_str().unwrap().contains("will not parse"),
        "the brain's own complaint is not there to fall back on: {job}"
    );
}

#[test]
fn a_job_still_running_has_no_ending_to_describe() {
    let dir = tempfile::tempdir().unwrap();
    let (db, id) = mid_flight(&dir, SALVAGED);

    assert!(db.job(id).unwrap().unwrap().note.is_none(), "a live job was given an ending");
}

#[test]
fn the_sweeps_sentence_is_on_the_row_and_not_only_in_the_log() {
    // The abandon path (S-64), which is the one whose sentence matters most: it names
    // money booked against the org on a run that produced nothing.
    let dir = tempfile::tempdir().unwrap();
    let (db, id) = mid_flight(&dir, SALVAGED);

    assert_eq!(sweep_abandoned(&db), None);

    let row = db.job(id).unwrap().unwrap();
    let note = row.note.expect("the sweep closed the row without saying why");
    assert!(note.contains("the process running this job is gone"), "{note}");
    assert!(note.contains("$0.2130"), "the sentence does not name what was booked: {note}");
    assert!(row.log.contains(&note), "the log lost its copy of the sentence");
}

#[test]
fn the_sentence_and_the_cost_are_written_together() {
    // One transaction, not two statements in an order somebody has to remember. A row
    // carrying a cost and no sentence is a figure nobody was told about; the reverse is a
    // sentence about money that was never booked.
    let dir = tempfile::tempdir().unwrap();
    let (db, id) = mid_flight(&dir, SALVAGED);

    assert_eq!(sweep_abandoned(&db), None);

    let row = db.job(id).unwrap().unwrap();
    assert_eq!(row.cost_usd, 0.213);
    assert_eq!(ledger_of(&db), 0.213);
    assert!(row.note.is_some(), "the cost landed and the sentence explaining it did not");
}

// --- a call id belongs to its org (S-104) ----------------------------------------------

/// A labelling request names calls by id, and an id is a call only inside an org. The
/// brain is told which org — and it is the org of the request, never a field the browser
/// chose: a body that says another org's number is overruled by the URL it was sent to.
#[tokio::test]
async fn the_brain_is_told_whose_calls_a_request_names_and_the_url_decides() {
    let server = served(LABELS).await;

    let (status, body) = post(
        &server.url("/api/patterns/label?org=1"),
        json!({"criterion": "asked for a human", "call_ids": ["c1"], "model": "sonnet",
               "max_usd": 1.0, "org_id": 99}),
    )
    .await;
    assert_eq!(status, 202, "{body}");
    let id = body["id"].as_i64().unwrap();

    let job = server.db().job(id).unwrap().unwrap();
    let input: Value = serde_json::from_str(job.input.as_deref().unwrap()).unwrap();
    assert_eq!(input["org"], 1);
    assert_eq!(input["body"]["org_id"], 1, "the brain was handed the browser's org: {input}");
}
