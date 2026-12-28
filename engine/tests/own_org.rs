//! S-183: a pattern, an assistant and a tool are one org's.
//!
//! S-104 made a call's id mean something only inside its org. Three things were still
//! looked up by a bare id, and each is held here:
//!
//! * **A job that names a pattern.** The request's org is stamped on it by the engine;
//!   the pattern it names has to be that org's, or nothing is started and nothing priced.
//! * **A verdict.** "A model said no about call X for this pattern" is about one org's
//!   call X. Another org's call with the same id is not unmatched by it.
//! * **An assistant and a tool.** A call shows the name of its own org's assistant, and a
//!   sync never writes over a row another org holds.
//!
//! The brain is a shell script that writes down what it was sent; nothing here can reach
//! a model. The source is a struct in this file; nothing here can reach a provider.

use graphify::assistants;
use graphify::auth::Auth;
use graphify::db::{Assistant, Call, Db, Tool};
use graphify::rules;
use graphify::secrets::Secrets;
use graphify::server::{router, App};
use graphify::source::{Catalog, Checked, Field, Pending, Probe, Record, Scope, Source, Window};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tempfile::TempDir;

const CRITERION: &str = "the caller asked for a person";
const PLAN: &str = r#"{"rows":[{"if_":"asked for a person","then":"counts"}],"questions":[],"confidence":0.97,"expressible":true,"reason":""}"#;
const RULE: &str = r#"{"any_phrases":["real human"],"speaker":"user"}"#;

/// A brain that writes down the request it was started with, prices it and waits.
const WRITES_DOWN: &str = r#"#!/bin/sh
here=$(dirname "$0")
read -r request
printf '%s\n' "$request" > "$here/request.txt"
echo "ESTIMATE 0.0428"
read -r go
echo '{"labels":[],"usd":0.0}'
"#;

/// Two orgs that each hold a call named `dup-1`, and a pattern apiece.
struct World {
    dir: TempDir,
    /// A file org: its ids are whatever its files say.
    ours: i64,
    theirs: i64,
    our_pattern: i64,
    their_pattern: i64,
}

impl World {
    fn path(&self) -> PathBuf {
        self.dir.path().join("graphify.db")
    }

    fn open(&self) -> Db {
        Db::open(self.path()).unwrap()
    }

    fn count(&self, sql: &str) -> i64 {
        Connection::open(self.path()).unwrap().query_row(sql, [], |r| r.get(0)).unwrap()
    }
}

fn call(db: &Db, org: i64, id: &str, transcript: &str, assistant: Option<&str>) {
    db.upsert_call(&Call {
        id: id.into(),
        org_id: org,
        created_at: Some("2026-12-27T10:00:00.000Z".into()),
        assistant_id: assistant.map(str::to_string),
        transcript: Some(transcript.into()),
        ended_reason: Some("customer-ended-call".into()),
        ended_group: Some("customer".into()),
        ..Call::default()
    })
    .unwrap();
}

fn pattern(db: &Db, org: i64, mode: &str) -> i64 {
    db.conn()
        .execute(
            "INSERT INTO patterns (org_id, name, criterion, assistant_ids, plan, rule, model, mode,
                                   daily_cap_usd, created_at)
             VALUES (?1, 'wants a person', ?2, '[]', ?3, ?4, 'sonnet', ?5, 1.0,
                     '2026-12-01T00:00:00.000Z')",
            params![org, CRITERION, PLAN, RULE, mode],
        )
        .unwrap();
    db.conn().last_insert_rowid()
}

fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("graphify.db")).unwrap();
    let ours = db.create_org_as("ours", "file").unwrap();
    let theirs = db.create_org("theirs").unwrap();
    call(&db, ours, "dup-1", "User: I just want my balance", Some("asst-shared"));
    call(&db, theirs, "dup-1", "User: get me a real human", Some("asst-shared"));
    let our_pattern = pattern(&db, ours, "hybrid");
    let their_pattern = pattern(&db, theirs, "hybrid");
    World { dir, ours, theirs, our_pattern, their_pattern }
}

// ---------------------------------------------------------------------------
// A job that names a pattern.
// ---------------------------------------------------------------------------

struct Server {
    world: World,
    port: u16,
}

impl Server {
    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    /// What the stand-in brain was started with, once it has been; `None` if it never was.
    async fn sent(&self) -> Option<Value> {
        let file = self.world.dir.path().join("request.txt");
        for _ in 0..50 {
            if let Ok(text) = std::fs::read_to_string(&file) {
                if let Ok(value) = serde_json::from_str(text.trim()) {
                    return Some(value);
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        None
    }

    fn started(&self) -> bool {
        self.world.dir.path().join("request.txt").exists()
    }
}

async fn serve() -> Server {
    let world = world();
    let brain = world.dir.path().join("brain.sh");
    std::fs::write(&brain, WRITES_DOWN).unwrap();
    std::fs::set_permissions(&brain, std::fs::Permissions::from_mode(0o755)).unwrap();
    let store = Secrets::open(world.dir.path().join(".secret")).unwrap();
    let app = App::new(world.open(), store, Auth::new(None))
        .with_brain(brain.to_string_lossy())
        .with_go_wait(Duration::from_secs(600));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, router(app)).await.unwrap() });
    Server { world, port }
}

async fn post(s: &Server, path: &str, body: &Value) -> (u16, Value) {
    let res = reqwest::Client::new()
        .post(s.url(path))
        .header("content-type", "application/json")
        .body(body.to_string())
        .send()
        .await
        .unwrap();
    let status = res.status().as_u16();
    let text = res.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

async fn get(s: &Server, path: &str) -> Value {
    let res = reqwest::get(s.url(path)).await.unwrap();
    assert_eq!(res.status().as_u16(), 200, "{path}");
    res.json().await.unwrap()
}

/// A labelling request as the wizard sends one, with whatever a test adds.
fn label(extra: Value) -> Value {
    let mut body = json!({
        "criterion": CRITERION,
        "plan": serde_json::from_str::<Value>(PLAN).unwrap(),
        "call_ids": ["dup-1"],
        "model": "sonnet",
        "max_usd": 1.0,
    });
    for (key, value) in extra.as_object().unwrap() {
        body[key.as_str()] = value.clone();
    }
    body
}

fn message(body: &Value) -> String {
    body["error"].as_str().unwrap_or_default().to_string()
}

/// The finding. Before S-183 this answered 202, the job parked on its price, and a go
/// stored labels about our call under their pattern.
#[tokio::test]
async fn a_labelling_job_cannot_name_another_orgs_pattern() {
    let s = serve().await;
    let path = format!("/api/patterns/label?org={}", s.world.ours);

    let (status, body) = post(&s, &path, &label(json!({ "pattern_id": s.world.their_pattern }))).await;

    assert_eq!(status, 404, "{body}");
    let said = message(&body);
    assert!(
        said.contains(&format!("org {} has no pattern {}", s.world.ours, s.world.their_pattern)),
        "{said}"
    );
    // Nothing was started: no job to park on a price, and no brain to be told to go.
    assert_eq!(s.world.count("SELECT count(*) FROM jobs"), 0);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!s.started(), "the brain was started for a pattern of another org");
}

/// A pattern id nobody holds is the same refusal. Labels stored against it would be
/// waiting for whichever pattern is next given that number.
#[tokio::test]
async fn a_labelling_job_cannot_name_a_pattern_nobody_has() {
    let s = serve().await;
    let path = format!("/api/patterns/label?org={}", s.world.ours);

    let (status, body) = post(&s, &path, &label(json!({ "pattern_id": 9_999 }))).await;

    assert_eq!(status, 404, "{body}");
    assert!(message(&body).contains("has no pattern 9999"), "{body}");
    assert_eq!(s.world.count("SELECT count(*) FROM jobs"), 0);
}

/// The id is read as what it has to be. A string that looks like one, a fraction and a
/// list are refused here rather than passed on for the brain to judge after it started.
#[tokio::test]
async fn a_pattern_id_that_is_not_a_whole_number_is_refused() {
    let s = serve().await;
    let path = format!("/api/patterns/label?org={}", s.world.ours);
    let ours = s.world.our_pattern;

    for wrong in [json!(ours.to_string()), json!(1.5), json!(true), json!([ours]), json!({ "id": ours })] {
        let (status, body) = post(&s, &path, &label(json!({ "pattern_id": wrong }))).await;
        assert_eq!(status, 400, "{wrong} -> {body}");
        assert!(message(&body).contains("pattern_id must be a whole number"), "{wrong} -> {body}");
    }
    assert_eq!(s.world.count("SELECT count(*) FROM jobs"), 0);
}

/// The other three kinds go through the same door, so they are held to it as well: the
/// rule is about a job that names a pattern, not about one route.
#[tokio::test]
async fn every_kind_of_job_is_held_to_it() {
    let s = serve().await;
    for kind in ["plan", "clarify", "label", "synthesize"] {
        let path = format!("/api/patterns/{kind}?org={}", s.world.ours);
        let (status, body) = post(&s, &path, &label(json!({ "pattern_id": s.world.their_pattern }))).await;
        assert_eq!(status, 404, "{kind} -> {body}");
    }
    assert_eq!(s.world.count("SELECT count(*) FROM jobs"), 0);
}

/// What still works: the org's own pattern, and it reaches the brain as it was sent,
/// beside the org the engine stamped.
#[tokio::test]
async fn a_labelling_job_for_the_orgs_own_pattern_starts() {
    let s = serve().await;
    let path = format!("/api/patterns/label?org={}", s.world.ours);

    let (status, body) = post(&s, &path, &label(json!({ "pattern_id": s.world.our_pattern }))).await;

    assert_eq!(status, 202, "{body}");
    let sent = s.sent().await.expect("the brain was never started");
    assert_eq!(sent["pattern_id"], json!(s.world.our_pattern));
    assert_eq!(sent["org_id"], json!(s.world.ours));
}

/// And the wizard's first labelling, which has no pattern yet (S-24 writes the row
/// afterwards): no `pattern_id`, or a null one, is nothing to check.
#[tokio::test]
async fn a_labelling_job_with_no_pattern_starts_as_it_always_did() {
    let s = serve().await;
    let path = format!("/api/patterns/label?org={}", s.world.ours);

    let (status, body) = post(&s, &path, &label(json!({}))).await;
    assert_eq!(status, 202, "{body}");
    let sent = s.sent().await.expect("the brain was never started");
    assert!(sent.get("pattern_id").is_none(), "{sent}");

    let (status, body) = post(&s, &path, &label(json!({ "pattern_id": null }))).await;
    assert_eq!(status, 202, "{body}");
}

// ---------------------------------------------------------------------------
// A verdict is about one org's call.
// ---------------------------------------------------------------------------

fn said_no(w: &World, pattern: i64, org: i64, call: &str) {
    Connection::open(w.path())
        .unwrap()
        .execute(
            "INSERT INTO pattern_labels (pattern_id, org_id, call_id, llm_match, rule_match, evidence)
             VALUES (?1, ?2, ?3, 0, NULL, 'not what was asked')",
            params![pattern, org, call],
        )
        .unwrap();
}

/// Their hybrid pattern's rule matches their `dup-1`. A model's no about *our* `dup-1`,
/// stored under their pattern — which is what the unfixed labelling job left behind —
/// does not take their call out of the count.
#[test]
fn a_no_about_another_orgs_call_does_not_unmatch_this_orgs() {
    let w = world();
    said_no(&w, w.their_pattern, w.ours, "dup-1");
    let mut db = w.open();

    let applied = rules::apply_one(&mut db, w.their_pattern).unwrap().unwrap();

    assert_eq!((applied.matched, applied.of), (1, 1));
    assert_eq!(
        w.count("SELECT count(*) FROM pattern_matches WHERE source = 'rule' AND call_id = 'dup-1'"),
        1
    );
}

/// The control: a no about their own call still does, which is the whole of what a
/// hybrid pattern pays a model for (S-28).
#[test]
fn a_no_about_this_orgs_own_call_still_unmatches_it() {
    let w = world();
    said_no(&w, w.their_pattern, w.theirs, "dup-1");
    let mut db = w.open();

    let applied = rules::apply_one(&mut db, w.their_pattern).unwrap().unwrap();

    assert_eq!((applied.matched, applied.of), (0, 1));
}

// ---------------------------------------------------------------------------
// An assistant and a tool.
// ---------------------------------------------------------------------------

/// What a sync of `theirs` stored: one assistant and one tool.
fn their_catalog(w: &World) {
    let conn = Connection::open(w.path()).unwrap();
    conn.execute(
        "INSERT INTO assistants (id, org_id, name, version, system_prompt, prompt_sha256, fetched_at)
         VALUES ('asst-shared', ?1, 'Collections Bot', 'v1', 'You collect debts.', 'hash-1',
                 '2026-12-27T00:00:00.000Z')",
        params![w.theirs],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO tools (id, org_id, name, type, is_transfer, fetched_at)
         VALUES ('tool-shared', ?1, 'handoff', 'transferCall', 1, '2026-12-27T00:00:00.000Z')",
        params![w.theirs],
    )
    .unwrap();
}

/// The finding. Our file says `assistant_id: asst-shared`; that id is theirs. Our rows
/// say "—" for the name (NULL), in the table, the drawer and the per-assistant stats.
#[tokio::test]
async fn a_call_does_not_wear_another_orgs_assistant() {
    let s = serve().await;
    their_catalog(&s.world);
    let (ours, theirs) = (s.world.ours, s.world.theirs);

    let rows = get(&s, &format!("/api/calls?org={ours}")).await;
    assert_eq!(rows[0]["assistant_id"], "asst-shared");
    assert_eq!(rows[0]["assistant_name"], Value::Null, "the table: {}", rows[0]);

    let one = get(&s, &format!("/api/calls/dup-1?org={ours}")).await;
    assert_eq!(one["assistant_name"], Value::Null, "the drawer");

    let stats = get(&s, &format!("/api/stats?org={ours}")).await;
    assert_eq!(stats["by_assistant"][0]["assistant_id"], "asst-shared");
    assert_eq!(stats["by_assistant"][0]["name"], Value::Null, "the stats");

    // Theirs still has its name, in the same three places.
    let rows = get(&s, &format!("/api/calls?org={theirs}")).await;
    assert_eq!(rows[0]["assistant_name"], "Collections Bot");
    let one = get(&s, &format!("/api/calls/dup-1?org={theirs}")).await;
    assert_eq!(one["assistant_name"], "Collections Bot");
    let stats = get(&s, &format!("/api/stats?org={theirs}")).await;
    assert_eq!(stats["by_assistant"][0]["name"], "Collections Bot");

    // And a list across both orgs names each row by its own org's catalog.
    let rows = get(&s, "/api/calls").await;
    let named: Vec<(i64, Value)> = rows
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["org_id"].as_i64().unwrap(), r["assistant_name"].clone()))
        .collect();
    assert!(named.contains(&(ours, Value::Null)), "{named:?}");
    assert!(named.contains(&(theirs, json!("Collections Bot"))), "{named:?}");
}

/// A source whose account lists these two things, whoever asks.
struct Lists;

impl Source for Lists {
    fn provider(&self) -> &'static str {
        "fake"
    }

    fn reports(&self) -> &'static [Field] {
        Field::ALL
    }

    fn check(&self) -> Probe {
        Box::pin(async { Ok(Checked { assistants: 1 }) })
    }

    fn catalog(&self, org_id: i64) -> Pending<'_, Catalog> {
        Box::pin(async move {
            Ok(Catalog {
                tools: vec![Tool {
                    id: "tool-shared".into(),
                    org_id,
                    name: Some("lookup".into()),
                    kind: Some("function".into()),
                    is_transfer: false,
                    fetched_at: None,
                }],
                assistants: vec![Assistant {
                    id: "asst-shared".into(),
                    org_id,
                    name: Some("Somebody else's bot".into()),
                    version: Some("v9".into()),
                    system_prompt: Some("A different prompt.".into()),
                    prompt_sha256: Some("hash-9".into()),
                    ..Assistant::default()
                }],
            })
        })
    }

    fn calls<'a>(&'a self, _: &'a Window, _: &'a Scope<'a>) -> Pending<'a, Vec<Record>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

fn row(path: &Path, sql: &str) -> (i64, Option<String>) {
    Connection::open(path).unwrap().query_row(sql, [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
}

/// The write side of the same finding. An org's sync lists an assistant and a tool whose
/// ids another org already holds. Before S-183 both rows were replaced: they moved to
/// the syncing org, prompt and all. Now they stay as they were, and the report says so.
#[tokio::test]
async fn a_sync_does_not_take_what_another_org_holds() {
    let w = world();
    their_catalog(&w);
    let db = w.open();

    let report = assistants::run(&db, "ours", &Lists).await.unwrap();

    assert_eq!(
        row(&w.path(), "SELECT org_id, name FROM assistants WHERE id = 'asst-shared'"),
        (w.theirs, Some("Collections Bot".into()))
    );
    assert_eq!(
        row(&w.path(), "SELECT org_id, system_prompt FROM assistants WHERE id = 'asst-shared'"),
        (w.theirs, Some("You collect debts.".into()))
    );
    assert_eq!(
        row(&w.path(), "SELECT org_id, name FROM tools WHERE id = 'tool-shared'"),
        (w.theirs, Some("handoff".into()))
    );
    assert_eq!(w.count("SELECT is_transfer FROM tools WHERE id = 'tool-shared'"), 1);
    // Said, not swallowed: nothing was written for this org, and the line says why.
    let line = report.to_string();
    assert!(line.contains("0 tools, 0 assistants written"), "{line}");
    assert!(line.contains("1 assistant and 1 tool not stored"), "{line}");
    assert!(line.contains("another org"), "{line}");
}

/// An id another org holds is not "unchanged" for this one either. Before S-183 the
/// question "is it stored and current" was asked by id alone, so an org that had never
/// stored the assistant was told it was up to date.
#[tokio::test]
async fn another_orgs_copy_is_not_this_orgs_up_to_date_one() {
    let w = world();
    let conn = Connection::open(w.path()).unwrap();
    // Theirs holds exactly what the source lists: same version, same prompt hash.
    conn.execute(
        "INSERT INTO assistants (id, org_id, name, version, prompt_sha256)
         VALUES ('asst-shared', ?1, 'Somebody else''s bot', 'v9', 'hash-9')",
        params![w.theirs],
    )
    .unwrap();
    let db = w.open();

    let report = assistants::run(&db, "ours", &Lists).await.unwrap();

    assert!(!report.to_string().contains("1 unchanged"), "{report}");
    assert!(report.to_string().contains("1 assistant not stored"), "{report}");
    assert_eq!(report.unchanged, 0);
}

/// What still works: an org's own rows are written, rewritten when they change and left
/// alone when they have not — by the org that holds them.
#[tokio::test]
async fn an_org_still_writes_and_rewrites_its_own() {
    let w = world();
    let db = w.open();

    let first = assistants::run(&db, "theirs", &Lists).await.unwrap();
    assert_eq!((first.tools, first.written, first.unchanged), (1, 1, 0));
    assert_eq!(
        row(&w.path(), "SELECT org_id, name FROM assistants WHERE id = 'asst-shared'"),
        (w.theirs, Some("Somebody else's bot".into()))
    );

    let again = assistants::run(&db, "theirs", &Lists).await.unwrap();
    assert_eq!((again.tools, again.written, again.unchanged), (1, 0, 1));
    assert!(!again.to_string().contains("not stored"), "{again}");

    // A changed row is rewritten in place.
    Connection::open(w.path())
        .unwrap()
        .execute("UPDATE assistants SET version = 'v1', name = 'old name', org_id = ?1", params![w.theirs])
        .unwrap();
    let changed = assistants::run(&db, "theirs", &Lists).await.unwrap();
    assert_eq!((changed.written, changed.unchanged), (1, 0));
    assert_eq!(
        row(&w.path(), "SELECT org_id, name FROM assistants WHERE id = 'asst-shared'"),
        (w.theirs, Some("Somebody else's bot".into()))
    );
    assert_eq!(w.count("SELECT count(*) FROM assistants"), 1);
    assert_eq!(w.count("SELECT count(*) FROM tools"), 1);
}
