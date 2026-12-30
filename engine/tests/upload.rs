//! S-131: a file of calls, sent from the browser. It is the same import — the same
//! strictness, the same all-or-nothing, the same retention, the same words back — reached
//! by a route instead of a command. What is new is only what a route adds: a size limit,
//! the session gate, and that nothing is written anywhere but the database.

use graphify::auth::Auth;
use graphify::db::Db;
use graphify::secrets::Secrets;
use graphify::server::{router, App, MAX_UPLOAD_BYTES};
use graphify::{csv, import};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::path::PathBuf;
use tempfile::TempDir;

struct Server {
    dir: TempDir,
    base: String,
}

impl Server {
    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    fn db(&self) -> PathBuf {
        self.dir.path().join("graphify.db")
    }

    fn count(&self, sql: &str) -> i64 {
        Connection::open(self.db()).unwrap().query_row(sql, [], |r| r.get(0)).unwrap()
    }

    /// Every file under the database's directory, by name.
    fn files(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        names
    }
}

/// A server over a fresh database holding one `file` org called `sheet` (id 1) and one
/// pulled org called `acme` (id 2).
async fn serve(password: Option<&str>) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("graphify.db")).unwrap();
    db.create_org_as("sheet", "file").unwrap();
    db.create_org("acme").unwrap();
    let store = Secrets::open(dir.path().join(".secret")).unwrap();
    let app = App::new(db, store, Auth::new(password.map(str::to_string)));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router(app)).await.unwrap() });
    Server { dir, base: format!("http://{addr}") }
}

async fn post(s: &Server, path: &str, body: &Value) -> (u16, Value) {
    let res = reqwest::Client::new().post(s.url(path)).json(body).send().await.unwrap();
    let status = res.status().as_u16();
    (status, res.json().await.unwrap_or(Value::Null))
}

fn now() -> String {
    graphify::now()
}

fn lines(records: &[Value]) -> String {
    records.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")
}

fn two_calls() -> String {
    lines(&[
        json!({ "id": "a", "created_at": now(), "cost": 0.4,
                "turns": [{ "role": "user", "text": "a person please" }],
                "turn_latencies_ms": [900, 700] }),
        json!({ "id": "b", "created_at": now() }),
    ])
}

/// What the command line prints for the same file into an org of the same name, in a
/// database of its own.
fn the_command_says(file: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Db::open(dir.path().join("graphify.db")).unwrap();
    db.create_org_as("sheet", "file").unwrap();
    import::run(&mut db, "sheet", file, false).unwrap().to_string()
}

#[tokio::test]
async fn an_uploaded_file_lands_as_the_command_would_have_landed_it() {
    let s = serve(None).await;
    let file = two_calls();

    let (status, body) =
        post(&s, "/api/orgs/1/import", &json!({ "format": "json", "file": file })).await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(body["report"], the_command_says(&file));
    assert_eq!(body["report"], "org sheet: imported 2, 2 total, purged 0");
    assert_eq!((body["imported"].as_i64(), body["total"].as_i64(), body["purged"].as_i64()), (Some(2), Some(2), Some(0)));
    assert_eq!(s.count("SELECT count(*) FROM calls WHERE org_id = 1"), 2);
    assert_eq!(s.count("SELECT turns FROM calls WHERE id = 'a'"), 2);
    assert_eq!(s.count("SELECT count(*) FROM calls WHERE id = 'a' AND transcript = 'User: a person please'"), 1);
    assert_eq!(s.count("SELECT count(*) FROM calls WHERE synced_at IS NULL"), 0);

    // A JSON array is the same file.
    let array = format!("[{}]", json!({ "id": "c", "created_at": now() }));
    let (status, body) =
        post(&s, "/api/orgs/1/import", &json!({ "format": "json", "file": array })).await;
    assert_eq!((status, body["report"].as_str()), (200, Some("org sheet: imported 1, 3 total, purged 0")));
}

#[tokio::test]
async fn an_uploaded_csv_goes_through_its_map_and_says_what_the_command_says() {
    let s = serve(None).await;
    let table = format!("Call ID,Started,Cost (cents),Agent notes\nx1,{},42,ignored\nx2,{},,\n", now(), now());
    let map = json!({
        "Call ID": "id",
        "Started": "created_at",
        "Cost (cents)": { "key": "cost", "transform": "cents" }
    })
    .to_string();
    let expected = {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Db::open(dir.path().join("graphify.db")).unwrap();
        db.create_org_as("sheet", "file").unwrap();
        csv::run(&mut db, "sheet", &table, &map, false).unwrap().to_string()
    };

    let (status, body) = post(
        &s,
        "/api/orgs/1/import",
        &json!({ "format": "csv", "file": table, "map": map }),
    )
    .await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(body["report"], expected);
    assert!(expected.contains("not in the map, not stored: \"Agent notes\""), "{expected}");
    assert_eq!(s.count("SELECT count(*) FROM calls WHERE org_id = 1"), 2);
    assert_eq!(s.count("SELECT count(*) FROM calls WHERE id = 'x1' AND cost = 0.42"), 1);
    assert_eq!(s.count("SELECT count(*) FROM calls WHERE id = 'x2' AND cost IS NULL"), 1);
}

/// The same strictness and the same all-or-nothing: one bad record anywhere and nothing
/// is written, and the answer is the import's own sentence — the record and the reason.
#[tokio::test]
async fn a_bad_file_is_refused_whole_with_the_reason() {
    let s = serve(None).await;
    let good = json!({ "id": "good", "created_at": now() });
    let bad: Vec<(Value, &str)> = vec![
        (json!({ "id": "x", "created_at": now(), "total_cost": 3 }), "total_cost"),
        (json!({ "id": "x", "created_at": now(), "cost": "0.42" }), "cost must be a number"),
        (json!({ "id": "x" }), "has no created_at"),
        (json!({ "id": "good", "created_at": now() }), "appears twice"),
        (json!({ "id": "x", "created_at": now(), "recording_url": "data:audio/wav;base64,AAAA" }), "audio itself is never imported"),
        (json!({ "id": "x", "created_at": "2999-01-01T00:00:00Z" }), "in the future"),
    ];

    for (record, says) in bad {
        let file = lines(&[good.clone(), record.clone()]);
        let (status, body) =
            post(&s, "/api/orgs/1/import", &json!({ "format": "json", "file": file })).await;

        let said = body["error"].as_str().unwrap_or_default();
        assert_eq!(status, 400, "{record}: {body}");
        assert!(said.contains("record 2"), "{record}: the refusal names no record: {said}");
        assert!(said.contains(says), "{record}: wanted {says:?} in: {said}");
        assert_eq!(s.count("SELECT count(*) FROM calls"), 0, "{record} left rows behind");
    }

    // A CSV is held to the same thing, by its own reader and then by the import's.
    let table = format!("id,when\nx1,{}\nx2,not a date\n", now());
    let map = json!({ "id": "id", "when": "created_at" }).to_string();
    let (status, body) =
        post(&s, "/api/orgs/1/import", &json!({ "format": "csv", "file": table, "map": map })).await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(s.count("SELECT count(*) FROM calls"), 0);

    for (file, says) in [("", "holds no call records"), ("[1, 2", "not a JSON array"), ("{nope", "line 1")] {
        let (status, body) =
            post(&s, "/api/orgs/1/import", &json!({ "format": "json", "file": file })).await;
        assert_eq!(status, 400, "{file:?}: {body}");
        assert!(body["error"].as_str().unwrap().contains(says), "{file:?}: {body}");
    }
}

/// D-5 holds for an upload as for any import, and the report says so.
#[tokio::test]
async fn retention_applies_to_an_upload_and_the_report_says_so() {
    let s = serve(None).await;
    let file = lines(&[
        json!({ "id": "old", "created_at": "2020-01-01T00:00:00Z" }),
        json!({ "id": "new", "created_at": now() }),
    ]);

    let (status, body) =
        post(&s, "/api/orgs/1/import", &json!({ "format": "json", "file": file })).await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(body["report"], "org sheet: imported 2, 1 total, purged 1");
    assert_eq!(s.count("SELECT count(*) FROM calls"), 1);
}

/// S-180: the review's own upload. A leap second and a year that reaches 10000 in UTC are
/// dates retention could never age; the route refuses the file as the command does, and a
/// purge that finds such rows already stored says how many in every field that reports it.
#[tokio::test]
async fn an_upload_with_a_date_the_database_cannot_read_is_refused_whole() {
    let s = serve(None).await;
    let file = json!([
        { "id": "http-old", "created_at": "2019-06-30T23:59:59Z" },
        { "id": "http-leap", "created_at": "2019-06-30T23:59:60Z", "transcript": "User: my SSN is 000-00-0000" },
        { "id": "http-10000", "created_at": "9999-12-31T23:59:59-23:59" },
    ])
    .to_string();

    let (status, body) =
        post(&s, "/api/orgs/1/import", &json!({ "format": "json", "file": file })).await;

    let said = body["error"].as_str().unwrap_or_default();
    assert_eq!(status, 400, "{body}");
    assert!(said.contains("record 2") && said.contains("leap second"), "{said}");
    assert_eq!(s.count("SELECT count(*) FROM calls"), 0, "the file left rows behind");

    // Rows from before the rule, found by the next upload's purge.
    let conn = Connection::open(s.db()).unwrap();
    for (id, at) in [("leap", "2019-06-30T23:59:60.000Z"), ("y10k", "+10000-01-01T23:58:59.000Z")] {
        conn.execute("INSERT INTO calls (org_id, id, created_at) VALUES (1, ?1, ?2)", [id, at]).unwrap();
    }
    let fine = lines(&[json!({ "id": "fine", "created_at": now() })]);
    let (status, body) =
        post(&s, "/api/orgs/1/import", &json!({ "format": "json", "file": fine })).await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body["report"],
        "org sheet: imported 1, 1 total, purged 2 (2 of them had a date the database cannot read)"
    );
    assert_eq!((body["purged"].as_i64(), body["purged_unreadable"].as_i64()), (Some(2), Some(2)));
    assert_eq!(s.count("SELECT count(*) FROM calls"), 1);
}

/// An org filled by a pull does not take a file, an org that is not there is not made,
/// and a request that does not say what it is sending is not guessed at.
#[tokio::test]
async fn only_a_file_org_takes_an_upload_and_only_a_request_that_says_what_it_is() {
    let s = serve(None).await;
    let file = two_calls();

    let (status, body) = post(&s, "/api/orgs/2/import", &json!({ "format": "json", "file": file })).await;
    assert_eq!(status, 400, "{body}");
    assert!(body["error"].as_str().unwrap().contains("filled by `graphify sync`"), "{body}");

    let (status, _) = post(&s, "/api/orgs/99/import", &json!({ "format": "json", "file": file })).await;
    assert_eq!(status, 404);
    assert_eq!(s.count("SELECT count(*) FROM orgs"), 2);

    for (body, says) in [
        (json!({ "format": "xml", "file": file }), "format"),
        (json!({ "format": "csv", "file": "id\nx\n" }), "map"),
        (json!({ "format": "json", "file": file, "map": "{}" }), "map"),
    ] {
        let (status, answer) = post(&s, "/api/orgs/1/import", &body).await;
        assert_eq!(status, 400, "{body}: {answer}");
        assert!(answer["error"].as_str().unwrap().contains(says), "{answer}");
    }
    let (status, _) = post(&s, "/api/orgs/1/import", &json!({ "format": "json", "file": file, "path": "/etc/passwd" })).await;
    assert!((400..500).contains(&status), "a key nobody named was accepted: {status}");

    assert_eq!(s.count("SELECT count(*) FROM calls"), 0);
}

/// The size limit, at both of the places a too-big upload can be stopped: the file inside
/// a body that fits, and a body that does not fit at all. Either way it is a 413 that
/// says what the limit is, and nothing is stored.
#[tokio::test]
async fn an_upload_over_the_limit_is_refused_and_says_the_limit() {
    let s = serve(None).await;
    let record = json!({ "id": "a", "created_at": now() }).to_string();

    let padded = format!("{record}\n{}", " ".repeat(MAX_UPLOAD_BYTES));
    let (status, body) = post(&s, "/api/orgs/1/import", &json!({ "format": "json", "file": padded })).await;
    assert_eq!(status, 413, "{body}");
    let said = body["error"].as_str().unwrap();
    assert!(said.contains("8 MiB") && said.contains("graphify import"), "{said}");

    let huge = format!("{record}\n{}", " ".repeat(3 * MAX_UPLOAD_BYTES));
    let res = reqwest::Client::new()
        .post(s.url("/api/orgs/1/import"))
        .json(&json!({ "format": "json", "file": huge }))
        .send()
        .await;
    // A server may close the connection on a body it stopped reading; if it answered,
    // the answer is the same refusal.
    if let Ok(res) = res {
        assert_eq!(res.status().as_u16(), 413);
        let body: Value = res.json().await.unwrap_or(Value::Null);
        assert!(body["error"].as_str().unwrap_or_default().contains("8 MiB"), "{body}");
    }

    // Just under it is fine: the limit is the stated one and not a smaller default.
    let under = format!("{record}\n{}", " ".repeat(MAX_UPLOAD_BYTES - record.len() - 1));
    let (status, body) = post(&s, "/api/orgs/1/import", &json!({ "format": "json", "file": under })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(s.count("SELECT count(*) FROM calls"), 1);
}

/// The same gate as every other route: with a password set, no session means no import.
#[tokio::test]
async fn an_upload_needs_the_session_every_other_route_needs() {
    let s = serve(Some("hunter2")).await;
    let body = json!({ "format": "json", "file": two_calls() });

    let (status, answer) = post(&s, "/api/orgs/1/import", &body).await;
    assert_eq!(status, 401, "{answer}");
    assert_eq!(s.count("SELECT count(*) FROM calls"), 0);

    let http = reqwest::Client::new();
    let login = http
        .post(s.url("/api/login"))
        .json(&json!({ "password": "hunter2" }))
        .send()
        .await
        .unwrap();
    let cookie = login.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
    let res = http
        .post(s.url("/api/orgs/1/import"))
        .header("cookie", cookie)
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    assert_eq!(s.count("SELECT count(*) FROM calls"), 2);
}

/// The dry run checks the whole file exactly as the import would and writes nothing.
#[tokio::test]
async fn a_dry_run_says_what_would_land_and_writes_nothing() {
    let s = serve(None).await;
    post(&s, "/api/orgs/1/import", &json!({ "format": "json", "file": lines(&[json!({ "id": "a", "created_at": now() })]) })).await;
    let before = s.count("SELECT count(*) FROM calls");
    let stamped: String = Connection::open(s.db()).unwrap().query_row("SELECT synced_at FROM calls", [], |r| r.get(0)).unwrap();
    let file = lines(&[
        json!({ "id": "a", "created_at": now(), "cost": 1.0 }),
        json!({ "id": "b", "created_at": now() }),
        json!({ "id": "old", "created_at": "2020-01-01T00:00:00Z" }),
    ]);

    let (status, body) =
        post(&s, "/api/orgs/1/import", &json!({ "format": "json", "file": file, "dry_run": true })).await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(body["dry_run"], true);
    assert_eq!(
        body["report"],
        "org sheet: would import 3 (2 new, 1 replacing a stored call); 1 older than the 14 days \
         this org keeps would be purged at once\nnothing was written"
    );
    assert_eq!(s.count("SELECT count(*) FROM calls"), before);
    assert_eq!(s.count("SELECT count(*) FROM calls WHERE cost IS NOT NULL"), 0);
    let after: String = Connection::open(s.db()).unwrap().query_row("SELECT synced_at FROM calls", [], |r| r.get(0)).unwrap();
    assert_eq!(after, stamped, "the dry run rewrote the stored call");

    // And a file the import would refuse is refused by the dry run in the same words.
    let bad = lines(&[json!({ "id": "x", "created_at": now(), "total_cost": 3 })]);
    let (status, body) =
        post(&s, "/api/orgs/1/import", &json!({ "format": "json", "file": bad, "dry_run": true })).await;
    assert_eq!(status, 400);
    assert!(body["error"].as_str().unwrap().contains("record 1"), "{body}");
}

/// The upload is never a file. After good uploads, a refused one and a dry run, the
/// database's directory holds the database, SQLite's own files beside it, and the key
/// file — and the two files that handle the upload name no way of making one.
#[tokio::test]
async fn an_upload_is_never_written_to_disk() {
    let s = serve(None).await;
    let marker = "MARKER-7c1f-only-in-the-upload";
    let file = lines(&[json!({ "id": "a", "created_at": now(), "summary": marker })]);
    for body in [
        json!({ "format": "json", "file": file }),
        json!({ "format": "json", "file": file, "dry_run": true }),
        json!({ "format": "json", "file": format!("{file}\n{{\"id\":\"bad\"}}") }),
    ] {
        post(&s, "/api/orgs/1/import", &body).await;
    }

    for name in s.files() {
        assert!(
            name == ".secret" || name.starts_with("graphify.db"),
            "something was written beside the database: {name}"
        );
    }
    let temp = std::env::temp_dir();
    let leaked = std::fs::read_dir(&temp)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter(|e| e.metadata().is_ok_and(|m| m.len() < 1_000_000))
        .any(|e| std::fs::read(e.path()).is_ok_and(|bytes| {
            bytes.windows(marker.len()).any(|w| w == marker.as_bytes())
        }));
    assert!(!leaked, "the upload was found in a file under {}", temp.display());

    for source in ["src/server.rs", "src/import.rs", "src/csv.rs"] {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(source),
        )
        .unwrap();
        let code: String = text
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        for word in ["std::fs", "fs::", "File::create", "OpenOptions", "tempfile", "temp_dir", "std::io::Write"] {
            assert!(!code.contains(word), "{source} names {word}");
        }
    }
}

/// S-131's Must-not, as far as a type can say it: checking a file needs no database, so
/// it cannot be holding the lock on one.
#[test]
fn checking_a_file_takes_no_database() {
    let values = import::parse(&two_calls()).unwrap();
    let records: Vec<graphify::source::Record> = import::check(&values).unwrap();
    assert_eq!(records.len(), 2);
    assert!(import::check(&[json!({ "id": "x" })]).is_err());
}
