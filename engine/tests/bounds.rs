//! S-184: a file and a rule have a size, and a refusal has a length.
//!
//! Three things had a limit in bytes, or none, and were built in full before anybody
//! looked at them:
//!
//! * **A rule.** Each regular expression is limited in what it compiles to; how many a
//!   rule holds was not, and a rule runs over a whole org with the database held.
//! * **An upload.** Eight megabytes of commas is eight million fields; four million
//!   one-character rows are four million rows. Neither is a call record. Both were split
//!   into every piece before the first was checked, and any number at once.
//! * **A refusal.** It quoted what it refused, whole: a seven-megabyte value came back as
//!   a seven-megabyte error.
//!
//! What a file or a rule inside the limits does is the same as before, and the tests that
//! say so are the ones that were already here (`csv.rs`, `import.rs`, `upload.rs`,
//! `rules.rs`). No model and no provider is anywhere near this file.

use graphify::auth::Auth;
use graphify::db::Db;
use graphify::secrets::Secrets;
use graphify::server::{router, App, MAX_ERROR};
use graphify::{csv, import, rules};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Duration;
use tempfile::TempDir;

/// What a refusal said, whole, with every cause on the one line the API and the command
/// both print.
fn refusal<T>(result: anyhow::Result<T>) -> String {
    match result {
        Ok(_) => panic!("was accepted"),
        Err(e) => format!("{e:#}"),
    }
}

fn now() -> String {
    graphify::now()
}

// ---------------------------------------------------------------------------
// A rule.
// ---------------------------------------------------------------------------

/// A rule whose `key` holds `n` different words.
fn rule_with(key: &str, n: usize) -> String {
    let list: Vec<String> = (0..n).map(|i| format!("w{i}")).collect();
    json!({ key: list }).to_string()
}

#[test]
fn a_rule_holds_at_most_fifty_regular_expressions() {
    assert_eq!(rules::MAX_REGEXES, 50);
    assert!(rules::validate(&rule_with("regex", 50), "pattern p").is_ok());
    assert_eq!(
        refusal(rules::validate(&rule_with("regex", 51), "pattern p")),
        "pattern p: regex holds 51 expressions, and a rule holds at most 50"
    );
}

#[test]
fn every_other_list_in_a_rule_has_a_longest_length() {
    assert_eq!(rules::MAX_LISTED, 200);
    for key in ["any_phrases", "ended_reasons", "ended_groups", "tool_called", "tool_not_called"] {
        assert!(rules::validate(&rule_with(key, 200), "pattern p").is_ok(), "{key}");
        assert_eq!(
            refusal(rules::validate(&rule_with(key, 201), "pattern p")),
            format!("pattern p: {key} holds 201 entries, and a list in a rule holds at most 200"),
        );
    }
}

/// The phrases and the expressions together, in bytes: what there is to compile and to
/// search every line for.
#[test]
fn the_phrases_and_expressions_of_a_rule_have_a_total_size() {
    assert_eq!(rules::MAX_PATTERN_BYTES, 16 * 1024);
    let sized = |phrase: usize, regex: &str| {
        json!({ "any_phrases": ["a".repeat(phrase)], "regex": [regex] }).to_string()
    };
    // 16,380 + 4 is all of it.
    assert!(rules::validate(&sized(16_380, "bcde"), "pattern p").is_ok());
    assert_eq!(
        refusal(rules::validate(&sized(16_380, "bcdef"), "pattern p")),
        "pattern p: the phrases and regular expressions add up to 16385 bytes, and a rule \
         holds at most 16384"
    );
    // Either list can use it up by itself.
    let phrases = json!({ "any_phrases": ["a".repeat(16_384), "b"] }).to_string();
    assert!(refusal(rules::validate(&phrases, "pattern p")).contains("add up to 16385 bytes"));
    let regexes = json!({ "regex": ["a{2}".repeat(4_096), "b"] }).to_string();
    assert!(refusal(rules::validate(&regexes, "pattern p")).contains("add up to 16385 bytes"));
    // Bytes, as the limit says: an é is two of them.
    let accents = json!({ "any_phrases": ["é".repeat(8_193)] }).to_string();
    assert!(refusal(rules::validate(&accents, "pattern p")).contains("add up to 16386 bytes"));
    // The other lists are names and codes; they are counted, not weighed.
    let codes = json!({ "ended_reasons": ["x".repeat(20_000)] }).to_string();
    assert!(rules::validate(&codes, "pattern p").is_ok());
}

/// Counting is cheap and compiling is not, so the count comes first. The first of these
/// fifty-one is not a regular expression at all: were they compiled before they were
/// counted, that is what the refusal would be about.
#[test]
fn an_oversized_rule_is_refused_before_any_of_it_is_compiled() {
    let mut list: Vec<String> = (0..51).map(|i| format!("w{i}")).collect();
    list[0] = "(".into();
    let said = refusal(rules::validate(&json!({ "regex": list }).to_string(), "pattern p"));
    assert_eq!(said, "pattern p: regex holds 51 expressions, and a rule holds at most 50");

    // And the size is weighed before the compiling too.
    let heavy = json!({ "regex": ["(", "a".repeat(16_384)] }).to_string();
    assert!(refusal(rules::validate(&heavy, "pattern p")).contains("add up to 16385 bytes"));

    // A rule inside every limit is still told what is wrong with it, as before.
    let said = refusal(rules::validate(r#"{"regex":["("]}"#, "pattern p"));
    assert!(said.starts_with("pattern p: bad regex \"(\""), "was: {said}");
}

// ---------------------------------------------------------------------------
// A server: one `file` org called `sheet` (id 1) holding one pattern (id 1).
// ---------------------------------------------------------------------------

const RULE: &str = r#"{"any_phrases":["real human"],"speaker":"user"}"#;

struct Server {
    dir: TempDir,
    base: String,
    addr: std::net::SocketAddr,
    /// The same `App` the router was given: it can say whether a file has the turn.
    app: App,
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

    fn text(&self, sql: &str) -> String {
        Connection::open(self.db()).unwrap().query_row(sql, [], |r| r.get(0)).unwrap()
    }
}

async fn serve() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("graphify.db")).unwrap();
    let org = db.create_org_as("sheet", "file").unwrap();
    db.conn()
        .execute(
            "INSERT INTO patterns (org_id, name, criterion, assistant_ids, plan, rule, model, mode,
                                   daily_cap_usd, created_at)
             VALUES (?1, 'wants a person', 'asked for a person', '[]', '{}', ?2, 'sonnet', 'free',
                     1.0, '2026-12-01T00:00:00.000Z')",
            params![org, RULE],
        )
        .unwrap();
    let store = Secrets::open(dir.path().join(".secret")).unwrap();
    let app = App::new(db, store, Auth::new(None));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = router(app.clone());
    tokio::spawn(async move { axum::serve(listener, served).await.unwrap() });
    Server { dir, base: format!("http://{addr}"), addr, app }
}

/// The status, and the answer exactly as it came: how long it is, is the point.
async fn send(request: reqwest::RequestBuilder) -> (u16, String) {
    let res = request.send().await.unwrap();
    let status = res.status().as_u16();
    (status, res.text().await.unwrap())
}

async fn upload(s: &Server, body: &Value) -> (u16, String) {
    send(reqwest::Client::new().post(s.url("/api/orgs/1/import")).json(body)).await
}

/// The sentence in an error answer.
fn error(answer: &str) -> String {
    let body: Value = serde_json::from_str(answer).unwrap_or(Value::Null);
    body["error"].as_str().unwrap_or_else(|| panic!("no error in {answer}")).to_string()
}

#[tokio::test]
async fn the_api_refuses_an_oversized_rule_and_keeps_the_one_it_had() {
    let s = serve().await;
    let rule: Value = serde_json::from_str(&rule_with("regex", 51)).unwrap();

    let (status, answer) = send(
        reqwest::Client::new()
            .put(s.url("/api/patterns/1"))
            .json(&json!({ "rule": rule, "mode": "free", "daily_cap_usd": 1.0 })),
    )
    .await;

    assert_eq!(status, 400, "{answer}");
    assert_eq!(error(&answer), "pattern 1: regex holds 51 expressions, and a rule holds at most 50");
    assert_eq!(s.text("SELECT rule FROM patterns WHERE id = 1"), RULE);
}

/// A database from before the limit may hold a rule over it. It is not run: the pattern
/// is named and the limit said, the way a rule that no longer compiles is.
#[tokio::test]
async fn a_rule_stored_before_the_limit_is_refused_by_name_when_it_is_run() {
    let s = serve().await;
    {
        let mut db = Db::open(s.db()).unwrap();
        import::run(
            &mut db,
            "sheet",
            &json!([{ "id": "a", "created_at": now(), "transcript": "User: a real human please" }])
                .to_string(),
            false,
        )
        .unwrap();
        assert_eq!(s.count("SELECT count(*) FROM pattern_matches WHERE pattern_id = 1"), 1);
        db.conn()
            .execute("UPDATE patterns SET rule = ?1 WHERE id = 1", [rule_with("regex", 51)])
            .unwrap();

        let said = refusal(rules::apply_org(&mut db, 1));
        assert_eq!(
            said,
            "pattern wants a person: regex holds 51 expressions, and a rule holds at most 50"
        );
    }

    let (status, answer) =
        send(reqwest::Client::new().post(s.url("/api/patterns/1/apply")).json(&Value::Null)).await;

    assert_eq!(status, 400, "{answer}");
    assert_eq!(
        error(&answer),
        "pattern wants a person: regex holds 51 expressions, and a rule holds at most 50"
    );
    // What the rule matched while it could be run is left as it was.
    assert_eq!(s.count("SELECT count(*) FROM pattern_matches WHERE pattern_id = 1"), 1);
}

// ---------------------------------------------------------------------------
// A CSV row.
// ---------------------------------------------------------------------------

fn id_and_date() -> csv::Mapping {
    csv::mapping(r#"{"id":"id","at":"created_at"}"#).unwrap()
}

/// A header of `id`, `at` and enough others to make `n`, over one row of the same width.
fn wide(n: usize) -> String {
    let mut header = vec!["id".to_string(), "at".to_string()];
    header.extend((2..n).map(|i| format!("c{i}")));
    let mut row = vec!["a".to_string(), now()];
    row.extend((2..n).map(|_| String::new()));
    format!("{}\n{}\n", header.join(","), row.join(","))
}

#[test]
fn a_csv_row_holds_at_most_a_thousand_columns() {
    assert_eq!(csv::MAX_COLUMNS, 1_000);
    let map = id_and_date();

    let (records, unmapped) = csv::records(&wide(1_000), &map).unwrap();
    assert_eq!((records.len(), unmapped.len()), (1, 998));

    assert_eq!(
        refusal(csv::records(&wide(1_001), &map)),
        "CSV row 1 has more than 1000 columns, the most a CSV here may have"
    );

    // Any row, not only the header. A thousand fields under a header of two is the old
    // refusal; a thousand and one is this one, and names the row.
    let under = format!("id,at\na,{}{}\n", now(), ",".repeat(998));
    assert_eq!(refusal(csv::records(&under, &map)), "record 1 has 1000 fields and the header has 2");
    let over = format!("id,at\na,{}{}\n", now(), ",".repeat(999));
    assert_eq!(
        refusal(csv::records(&over, &map)),
        "CSV row 2 has more than 1000 columns, the most a CSV here may have"
    );
    // Quoted fields count like any other.
    let quoted = format!("id,at\n{}\n", vec!["\"\""; 1_001].join(","));
    assert_eq!(
        refusal(csv::records(&quoted, &map)),
        "CSV row 2 has more than 1000 columns, the most a CSV here may have"
    );
}

/// The review's file: the largest upload there is, all of it commas. It was eight million
/// empty fields and then a refusal that listed every one of them.
#[test]
fn a_line_of_nothing_but_commas_is_refused_at_its_thousand_and_first_field() {
    let commas = format!("{}\n", ",".repeat(8 * 1024 * 1024 - 1));
    let said = refusal(csv::records(&commas, &id_and_date()));
    assert!(said.len() < 200, "a refusal of {} bytes", said.len());
    assert_eq!(said, "CSV row 1 has more than 1000 columns, the most a CSV here may have");
}

// ---------------------------------------------------------------------------
// How many records.
// ---------------------------------------------------------------------------

const TOO_MANY_FOR_THREE: &str = "the file holds more than 3 call records, the most an upload \
     may hold; import a bigger file with `graphify import`";

/// The count is made as the records are read, so the file is given up at the first one
/// past the limit. Each of these has something after that record which is not a file of
/// calls at all, and is never reached.
#[test]
fn a_file_is_counted_while_it_is_read_and_not_after() {
    // A JSON array.
    assert_eq!(import::parse_at_most("[1,2,3]", 3).unwrap().len(), 3);
    assert_eq!(import::parse_at_most(" [1, 2, 3 ] ", 3).unwrap().len(), 3);
    assert_eq!(refusal(import::parse_at_most("[1,2,3,4]", 3)), TOO_MANY_FOR_THREE);
    assert_eq!(refusal(import::parse_at_most("[1,2,3,4,{{{", 3)), TOO_MANY_FOR_THREE);
    // The record past the limit is stepped over, not built: this one could not be built.
    assert!(refusal(import::parse("[1e999999]")).contains("number out of range"));
    assert_eq!(refusal(import::parse_at_most("[1,2,3,1e999999]", 3)), TOO_MANY_FOR_THREE);

    // JSON Lines. A blank line is not a record.
    assert_eq!(import::parse_at_most("{}\n\n{}\n{}\n\n", 3).unwrap().len(), 3);
    assert_eq!(refusal(import::parse_at_most("{}\n{}\n{}\n{}\n", 3)), TOO_MANY_FOR_THREE);
    assert_eq!(refusal(import::parse_at_most("{}\n{}\n{}\n{}\nnot json\n", 3)), TOO_MANY_FOR_THREE);

    // A CSV: the header is not a record.
    let map = id_and_date();
    let rows = |n: usize| format!("id,at\n{}", format!("a,{}\n", now()).repeat(n));
    assert_eq!(csv::records_at_most(&rows(3), &map, 3).unwrap().0.len(), 3);
    assert_eq!(refusal(csv::records_at_most(&rows(4), &map, 3)), TOO_MANY_FOR_THREE);
    let then_broken = format!("{}b,\"never closed\n", rows(4));
    assert_eq!(refusal(csv::records_at_most(&then_broken, &map, 3)), TOO_MANY_FOR_THREE);
}

/// What was true of a file before is still true of it: these are `parse` and `records`
/// with a limit nobody reaches, and they say what they said.
#[test]
fn a_file_inside_the_limit_is_read_as_it_always_was() {
    assert_eq!(
        refusal(import::parse_at_most("[1,2", 3)),
        refusal(import::parse("[1,2")),
    );
    assert!(refusal(import::parse_at_most("[1,2", 3)).starts_with("the file starts with `[` but is not a JSON array"));
    assert_eq!(refusal(import::parse_at_most("[1,2] x", 3)), refusal(import::parse("[1,2] x")));
    assert_eq!(refusal(import::parse_at_most("{}\nnope\n", 3)), refusal(import::parse("{}\nnope\n")));
    assert!(refusal(import::parse_at_most("{}\nnope\n", 3)).starts_with("line 2 is not a JSON object"));
    assert_eq!(refusal(import::parse_at_most("[]", 3)), "the file holds no call records");
    assert_eq!(refusal(import::parse_at_most("\n\n", 3)), "the file holds no call records");
    let whole = r#"[{"id":"a","n":1.0,"big":18446744073709551615,"neg":-3,"t":[true,null,"x"]}]"#;
    assert_eq!(import::parse_at_most(whole, 3).unwrap(), import::parse(whole).unwrap());
    assert_eq!(
        import::parse_at_most(whole, 3).unwrap()[0].to_string(),
        r#"{"big":18446744073709551615,"id":"a","n":1.0,"neg":-3,"t":[true,null,"x"]}"#
    );
}

/// The limit is the route's. The command reads a file from where it already is, on the
/// machine of the person who ran it, and an export of a busy org is such a file.
#[test]
fn the_command_reads_a_file_of_any_length() {
    let n = import::MAX_RECORDS + 1;
    let array = format!("[{}]", vec!["0"; n].join(","));
    assert_eq!(import::parse(&array).unwrap().len(), n);
    assert_eq!(import::parse(&"0\n".repeat(n)).unwrap().len(), n);
    let sheet = format!("id,at\n{}", "a,2026-12-27T10:00:00Z\n".repeat(n));
    assert_eq!(csv::records(&sheet, &id_and_date()).unwrap().0.len(), n);
}

/// `n` of the smallest call records there are, one to a line.
fn smallest(n: usize) -> String {
    let at = now();
    (0..n).map(|i| format!(r#"{{"id":"c{i}","created_at":"{at}"}}"#)).collect::<Vec<_>>().join("\n")
}

#[tokio::test]
async fn an_upload_holds_at_most_a_hundred_thousand_records() {
    assert_eq!(import::MAX_RECORDS, 100_000);
    let s = serve().await;
    let said = "the file holds more than 100000 call records, the most an upload may hold; \
                import a bigger file with `graphify import`";

    let lines = smallest(100_001);
    let array = format!("[{}]", lines.replace('\n', ","));
    let sheet = format!("id,at\n{}", format!("a,{}\n", now()).repeat(100_001));
    let map = r#"{"id":"id","at":"created_at"}"#;
    for body in [
        json!({ "format": "json", "file": lines }),
        json!({ "format": "json", "file": array }),
        json!({ "format": "csv", "file": sheet, "map": map }),
        json!({ "format": "json", "file": lines, "dry_run": true }),
    ] {
        let (status, answer) = upload(&s, &body).await;
        assert_eq!(status, 400, "{}", &answer[..answer.len().min(300)]);
        assert_eq!(error(&answer), said);
    }
    assert_eq!(s.count("SELECT count(*) FROM calls"), 0);
}

// ---------------------------------------------------------------------------
// One at a time.
// ---------------------------------------------------------------------------

const TURNED_AWAY: &str = "another file is being imported; one is read at a time, so send this one \
     again when that has finished";

/// The largest file there can be is sent, and while it is being read three more arrive.
/// Each is told to come back, at once: none is read beside the first and none is queued —
/// a queue of files is the memory this is here to bound.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_upload_is_read_at_a_time() {
    let s = serve().await;
    let big = json!({ "format": "json", "file": smallest(100_000), "dry_run": true });
    let small = json!({ "format": "json", "file": smallest(1), "dry_run": true });

    let first = {
        let (url, body) = (s.url("/api/orgs/1/import"), big.clone());
        tokio::spawn(async move { send(reqwest::Client::new().post(url).json(&body)).await })
    };
    // Until the first has the turn: it has arrived, and is about to be read.
    while !s.app.importing() {
        assert!(!first.is_finished(), "the first upload was answered and never seen holding the turn");
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    for _ in 0..3 {
        let (status, answer) = upload(&s, &small).await;
        assert_eq!(status, 429, "read beside the first: {answer}");
        assert_eq!(error(&answer), TURNED_AWAY);
    }

    let (status, answer) = first.await.unwrap();
    assert_eq!(status, 200, "{}", &answer[..answer.len().min(300)]);
    let body: Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(body["records"], 100_000, "{answer}");

    // And the turn is free again once the file that had it is done with.
    assert!(!s.app.importing());
    let (status, answer) = upload(&s, &small).await;
    assert_eq!(status, 200, "{answer}");
}

/// The turn belongs to the reading, not to the connection. A caller who sends a file and
/// hangs up has still set the server reading it; until that stops, the next file waits.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_caller_who_hangs_up_does_not_give_the_turn_away() {
    use tokio::io::AsyncWriteExt;
    let s = serve().await;
    let big = json!({ "format": "json", "file": smallest(100_000), "dry_run": true }).to_string();
    let small = json!({ "format": "json", "file": smallest(1), "dry_run": true });

    let mut caller = tokio::net::TcpStream::connect(s.addr).await.unwrap();
    let head = format!(
        "POST /api/orgs/1/import HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\n\r\n",
        s.addr,
        big.len()
    );
    caller.write_all(head.as_bytes()).await.unwrap();
    caller.write_all(big.as_bytes()).await.unwrap();
    let asked = std::time::Instant::now();
    while !s.app.importing() {
        assert!(asked.elapsed() < Duration::from_secs(60), "the upload never took the turn");
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    // Gone, and long enough ago for the server to have noticed.
    drop(caller);
    tokio::time::sleep(Duration::from_millis(20)).await;

    let (status, answer) = upload(&s, &small).await;
    assert_eq!(status, 429, "read beside a file still being read: {answer}");
    assert_eq!(error(&answer), TURNED_AWAY);

    // The reading ends by itself, and the turn with it.
    while s.app.importing() {
        assert!(asked.elapsed() < Duration::from_secs(60), "the turn never came back");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let (status, answer) = upload(&s, &small).await;
    assert_eq!(status, 200, "{answer}");
}

/// The turn is the file's for as long as its records are in memory: while they are read,
/// while they are checked, and while they are written. From the moment it is taken until
/// the upload is answered, it is never free.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_turn_is_held_until_the_file_is_written() {
    let s = serve().await;
    // Written, not a dry run: the writing is the longer half, and the half this is about.
    let body = json!({ "format": "json", "file": smallest(2_500) });

    let first = {
        let url = s.url("/api/orgs/1/import");
        tokio::spawn(async move { send(reqwest::Client::new().post(url).json(&body)).await })
    };
    while !s.app.importing() {
        assert!(!first.is_finished(), "the upload was answered and never seen holding the turn");
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    while !first.is_finished() {
        if !s.app.importing() {
            // Free: then the answer is already on its way, and is here in a moment.
            tokio::time::sleep(Duration::from_millis(250)).await;
            assert!(first.is_finished(), "the turn was free while the file was still being written");
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    let (status, answer) = first.await.unwrap();
    assert_eq!(status, 200, "{answer}");
    assert_eq!(s.count("SELECT count(*) FROM calls"), 2_500);
}

/// However an upload ends, the next one is read.
#[tokio::test]
async fn the_turn_comes_back_whatever_became_of_the_upload() {
    let s = serve().await;
    let good = json!({ "format": "json", "file": smallest(2) });
    let endings = [
        // Refused for what is in it.
        (json!({ "format": "json", "file": "[1]" }), 400),
        // Refused before it is read at all.
        (json!({ "format": "json", "file": "[]", "map": "{}" }), 400),
        (json!({ "format": "json", "file": "x".repeat(8 * 1024 * 1024 + 1) }), 413),
        (json!({ "format": "json", "file": "[]", "dry_run": "yes" }), 422),
        // Over the record limit.
        (json!({ "format": "json", "file": "0\n".repeat(100_001) }), 400),
        // Checked and not written.
        (json!({ "format": "json", "file": smallest(2), "dry_run": true }), 200),
        // Written.
        (good.clone(), 200),
    ];
    for (body, expected) in endings {
        let (status, answer) = upload(&s, &body).await;
        assert_eq!(status, expected, "{}", &answer[..answer.len().min(300)]);
        let (status, answer) = upload(&s, &good).await;
        assert_eq!(status, 200, "after a {expected}: {}", &answer[..answer.len().min(300)]);
    }
}

// ---------------------------------------------------------------------------
// What a refusal says back.
// ---------------------------------------------------------------------------

/// Seven thousand nines: a value nobody means, and long enough to see being cut.
fn nines() -> String {
    "9".repeat(7_000)
}

/// The first eighty of them, which is what is said back.
fn eighty() -> String {
    "9".repeat(80)
}

fn checked(record: Value) -> String {
    refusal(import::check(&[record]))
}

#[test]
fn a_record_is_refused_with_eighty_characters_of_the_value_and_how_long_it_was() {
    assert_eq!(graphify::SHOWN, 80);
    let (big, head) = (nines(), eighty());
    let cut = format!("\"{head}\"… (7000 characters)");

    assert_eq!(
        checked(json!({ "id": "a", "created_at": big })),
        format!("record 1: created_at is {cut}, which is not an RFC 3339 instant")
    );
    assert_eq!(
        checked(json!({ "id": "a", "created_at": now(), "started_at": big })),
        format!("record 1: started_at is {cut}, which is not an RFC 3339 instant")
    );
    assert_eq!(
        checked(json!({ "id": "a", "created_at": now(), big.clone(): 1 })),
        format!("record 1: has a key this format does not know: {cut}")
    );
    assert_eq!(
        checked(json!({ "id": "a", "created_at": now(), "schema": big })),
        format!("record 1: schema is {cut}; this build reads graphify.call/v1")
    );
    assert!(checked(json!({ "id": "a", "created_at": now(), "ended_group": big }))
        .starts_with(&format!("record 1: ended_group is {cut}; it must be one of ")));
    assert!(checked(json!({ "id": "a", "created_at": now(), "cost_currency": big }))
        .starts_with(&format!("record 1: cost_currency is {cut}; it must be an ISO 4217 code")));
    assert_eq!(
        checked(json!({ "id": "a", "created_at": now(), "turns": [{ "role": big, "text": "x" }] })),
        format!("record 1: turns[0].role is {cut}; it must be user, agent or system")
    );
    assert_eq!(
        checked(json!({ "id": "a", "created_at": now(),
                        "turns": [{ "role": "user", "text": "x", big.clone(): 1 }] })),
        format!("record 1: turns[0] has a key this format does not know: {cut}")
    );
    assert_eq!(
        checked(json!({ "id": "a", "created_at": now(), "tool_calls": [{ big.clone(): 1 }] })),
        format!("record 1: tool_calls[0] has a key this format does not know: {cut}")
    );

    // A value of the wrong type is said back as the JSON it was, and that is cut the same
    // way: eighty characters of it, the quote it opens with being one of them.
    let seventy_nine = "9".repeat(79);
    assert_eq!(
        checked(json!({ "id": "a", "created_at": now(), "duration_s": big })),
        format!("record 1: duration_s must be a number, and is \"{seventy_nine}… (7002 characters)")
    );
    let seventy_four = "9".repeat(74);
    assert_eq!(
        checked(json!({ "id": "a", "created_at": now(), "duration_s": { "k": big } })),
        format!(
            "record 1: duration_s must be a number, and is {{\"k\":\"{seventy_four}… (7008 characters)"
        )
    );
    assert_eq!(
        checked(json!({ "id": "a", "created_at": now(), "tool_calls": [{ "name": { "k": big } }] })),
        format!(
            "record 1: tool_calls[0].name must be a string, and is {{\"k\":\"{seventy_four}… (7008 characters)"
        )
    );

    // An id that comes twice.
    let twice = [
        json!({ "id": big, "created_at": now() }),
        json!({ "id": big, "created_at": now() }),
    ];
    assert_eq!(
        refusal(import::check(&twice)),
        format!("record 2: id {cut} appears twice in this file")
    );

    // An instant can be long and still be one: RFC 3339 puts no end to the fraction of a
    // second. The two refusals S-180 added quote what was sent, and are cut the same way.
    let fraction = "0".repeat(7_000);
    let leap = checked(json!({ "id": "a", "created_at": format!("2026-12-31T23:59:60.{fraction}Z") }));
    assert!(leap.contains("… (7021 characters), a leap second (:60)"), "was: {}", &leap[..leap.len().min(300)]);
    assert!(leap.len() < 400, "a refusal of {} bytes", leap.len());
    let far = checked(json!({ "id": "a", "created_at": format!("9999-12-31T23:59:59.{fraction}-23:59") }));
    assert!(far.contains("… (7026 characters), which is year 10000 in UTC"), "was: {}", &far[..far.len().min(300)]);
    assert!(far.len() < 400, "a refusal of {} bytes", far.len());
}

/// What is short is said back whole, in the words it always was.
#[test]
fn a_short_value_is_said_back_whole() {
    assert_eq!(
        checked(json!({ "id": "a", "created_at": "yesterday" })),
        "record 1: created_at is \"yesterday\", which is not an RFC 3339 instant"
    );
    assert_eq!(
        checked(json!({ "id": "a", "created_at": now(), "colour": "red" })),
        "record 1: has a key this format does not know: \"colour\""
    );
    assert_eq!(
        checked(json!({ "id": "a", "created_at": now(), "duration_s": "long" })),
        "record 1: duration_s must be a number, and is \"long\""
    );
    assert_eq!(
        checked(json!({ "id": "a", "created_at": now(), "duration_s": [1, 2] })),
        "record 1: duration_s must be a number, and is [1,2]"
    );
    // Exactly eighty characters is still the whole of it.
    let eighty = eighty();
    assert_eq!(
        checked(json!({ "id": "a", "created_at": eighty })),
        format!("record 1: created_at is \"{eighty}\", which is not an RFC 3339 instant")
    );
    // And it is characters that are counted, never bytes cut in the middle of one.
    let accents = "é".repeat(81);
    assert_eq!(
        checked(json!({ "id": "a", "created_at": accents })),
        format!(
            "record 1: created_at is \"{}\"… (81 characters), which is not an RFC 3339 instant",
            "é".repeat(80)
        )
    );
    // A turn with no role, or one that is not a word.
    assert_eq!(
        checked(json!({ "id": "a", "created_at": now(), "turns": [{ "text": "x" }] })),
        "record 1: turns[0].role must be user, agent or system"
    );
    assert_eq!(
        checked(json!({ "id": "a", "created_at": now(), "turns": [{ "role": "robot", "text": "x" }] })),
        "record 1: turns[0].role is \"robot\"; it must be user, agent or system"
    );
}

/// One row under a header, read through `map`.
fn cell_refusal(map: &Value, header: &str, row: &str) -> String {
    let map = csv::mapping(&map.to_string()).unwrap();
    refusal(csv::records(&format!("{header}\n{row}\n"), &map))
}

#[test]
fn a_cell_is_refused_with_eighty_characters_of_it() {
    let (big, head) = (nines(), eighty());
    let cut = format!("\"{head}\"… (7000 characters)");
    let at = now();
    let base = |key: Value| json!({ "id": "id", "at": "created_at", "x": key });
    let row = |cell: &str| format!("a,{at},{cell}");

    assert_eq!(
        cell_refusal(&base(json!("llm_prompt_tokens")), "id,at,x", &row(&big)),
        format!("record 1, column \"x\": {cut} is not a whole number")
    );
    let letters = "x".repeat(7_000);
    let cut_letters = format!("\"{}\"… (7000 characters)", "x".repeat(80));
    assert_eq!(
        cell_refusal(&base(json!("duration_s")), "id,at,x", &row(&letters)),
        format!("record 1, column \"x\": {cut_letters} is not a number")
    );
    assert!(cell_refusal(&base(json!("transferred")), "id,at,x", &row(&big))
        .starts_with(&format!("record 1, column \"x\": {cut} is not true or false; ")));
    assert_eq!(
        cell_refusal(&base(json!({ "key": "transferred", "transform": "bool" })), "id,at,x", &row(&big)),
        format!("record 1, column \"x\": {cut} is not one of true/false, yes/no, y/n, t/f, 1/0")
    );
    assert_eq!(
        cell_refusal(&base(json!({ "key": "started_at", "transform": "rfc2822" })), "id,at,x", &row(&big)),
        format!("record 1, column \"x\": {cut} is not an RFC 2822 date")
    );
    // A number can be long and still be one. These two say the number back as it was
    // written, with no quotes, and that is cut too.
    let seconds = format!("1{}.{}", "0".repeat(20), "0".repeat(6_978));
    assert_eq!(seconds.len(), 7_000);
    assert_eq!(
        cell_refusal(&base(json!({ "key": "started_at", "transform": "epoch_s" })), "id,at,x", &row(&seconds)),
        format!(
            "record 1, column \"x\": {}… (7000 characters) is not seconds since 1970; if it is \
             milliseconds, the transform is epoch_ms",
            &seconds[..80]
        )
    );
    let millis = format!("0.{}", "0".repeat(6_998));
    assert_eq!(
        cell_refusal(&base(json!({ "key": "started_at", "transform": "epoch_ms" })), "id,at,x", &row(&millis)),
        format!(
            "record 1, column \"x\": {}… (7000 characters) is not milliseconds since 1970; if it \
             is seconds, the transform is epoch_s",
            &millis[..80]
        )
    );
    // A date left as written is the importer's to refuse, and it cuts it.
    let (records, _) = csv::records(&format!("id,at\na,{big}\n"), &id_and_date()).unwrap();
    assert_eq!(
        refusal(import::check(&records)),
        format!("record 1: created_at is {cut}, which is not an RFC 3339 instant")
    );
}

#[test]
fn a_header_is_said_back_cut_and_a_list_of_them_stops_at_fifty() {
    let (big, head) = (nines(), eighty());
    let cut = format!("\"{head}\"… (7000 characters)");
    let at = now();

    // The column a refusal is about.
    let map = json!({ "id": "id", "at": "created_at", big.clone(): "duration_s" });
    assert_eq!(
        cell_refusal(&map, &format!("id,at,{big}"), &format!("a,{at},soon")),
        format!("record 1, column {cut}: \"soon\" is not a number")
    );
    // A header that comes twice.
    assert_eq!(
        cell_refusal(&map, &format!("id,at,{big},{big}"), &format!("a,{at},1,2")),
        format!("the CSV has more than one column named {cut}; the map cannot say which")
    );
    // A column the map names and the file does not have: the file's own columns are
    // listed, each one cut, and the list stops.
    let sixty: Vec<String> = (0..60).map(|i| format!("c{i}")).collect();
    let listed: Vec<String> = sixty.iter().take(50).map(|c| format!("{c:?}")).collect();
    assert_eq!(
        cell_refusal(&json!({ "id": "id", "at": "created_at" }), &sixty.join(","), ""),
        format!(
            "the map names column \"at\", which the CSV does not have; its columns are {} and 10 more",
            listed.join(", ")
        )
    );
    let said = cell_refusal(
        &json!({ "id": "id", "at": "created_at" }),
        &format!("id,{big},c"),
        "",
    );
    assert_eq!(
        said,
        format!("the map names column \"at\", which the CSV does not have; its columns are \"id\", {cut}, \"c\"")
    );

    // The map's own words: a map is a person's, and at most 64 KiB of an upload, and what
    // is said back of it is cut all the same.
    let refused = |map: Value| refusal(csv::mapping(&map.to_string()));
    assert!(refused(json!({ "id": "id", "at": "created_at", big.clone(): "colour" }))
        .starts_with(&format!("the map sends column {cut} to \"colour\", which is not a record key; ")));
    assert!(refused(json!({ "id": "id", "at": "created_at", "x": big }))
        .starts_with(&format!("the map sends column \"x\" to {cut}, which is not a record key; ")));
    assert!(refused(json!({ "id": "id", "at": { "key": "created_at", "transform": big } }))
        .starts_with(&format!("the map names transform {cut} for column \"at\"; the transforms are ")));
    assert_eq!(
        refused(json!({ "id": "id", "at": "created_at", "x": { "key": "cost", big.clone(): 1 } })),
        format!("the map's entry for column \"x\" has {cut}; it may hold key and transform")
    );
    assert_eq!(
        refused(json!({ "id": "id", "at": "created_at", big.clone(): { "transform": "cents" } })),
        format!("the map's entry for column {cut} has no key")
    );
    assert_eq!(
        refused(json!({ "id": "id", "at": "created_at", big.clone(): "id" })),
        format!("the map sends both {cut} and \"id\" to id; one column per key")
    );
    let seventy_four = "9".repeat(74);
    assert_eq!(
        refused(json!({ "id": "id", "at": "created_at", "x": { "key": "cost", "transform": { "k": big } } })),
        format!("the transform for column \"x\" must be a string, and is {{\"k\":\"{seventy_four}… (7008 characters)")
    );
    assert_eq!(
        refused(json!({ "id": "id", "at": "created_at", "x": [big] })),
        format!(
            "the map's entry for column \"x\" must be a record key or {{\"key\": …, \"transform\": …}}, \
             and is [\"{}… (7004 characters)",
            "9".repeat(78)
        )
    );
}

/// The columns a map left out are part of what a CSV import reports, and they are the
/// file's words too.
#[test]
fn the_columns_a_map_left_out_are_reported_fifty_at_a_time() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Db::open(dir.path().join("graphify.db")).unwrap();
    db.create_org_as("sheet", "file").unwrap();
    let map = r#"{"id":"id","at":"created_at"}"#;
    let at = now();

    let others: Vec<String> = (0..60).map(|i| format!("c{i}")).collect();
    let sheet = format!("id,at,{}\na,{at}{}\n", others.join(","), ",".repeat(60));
    let report = csv::run(&mut db, "sheet", &sheet, map, false).unwrap();
    assert_eq!(report.unmapped.len(), 60);
    let listed: Vec<String> = others.iter().take(50).map(|c| format!("{c:?}")).collect();
    assert_eq!(
        report.to_string(),
        format!(
            "not in the map, not stored: {} and 10 more\norg sheet: imported 1, 1 total, purged 0",
            listed.join(", ")
        )
    );

    // Fifty or fewer are all named, as they were; a long one is cut.
    let sheet = format!("id,at,{},note\nb,{at},,\n", nines());
    let report = csv::run(&mut db, "sheet", &sheet, map, false).unwrap();
    assert_eq!(
        report.to_string(),
        format!(
            "not in the map, not stored: \"{}\"… (7000 characters), \"note\"\norg sheet: imported 1, 2 total, purged 0",
            eighty()
        )
    );
}

/// The review's requests, through the route. Each was answered with about as much as it
/// was sent — or, for the commas, six times as much.
#[tokio::test]
async fn no_answer_to_an_upload_is_as_long_as_the_upload() {
    let s = serve().await;
    let seven_megabytes = "9".repeat(7_000_000);

    // A value in a record.
    let file = json!([{ "id": "a", "created_at": seven_megabytes }]).to_string();
    let (status, answer) = upload(&s, &json!({ "format": "json", "file": file })).await;
    assert_eq!(status, 400);
    assert!(answer.len() < 400, "an answer of {} bytes", answer.len());
    assert_eq!(
        error(&answer),
        format!("record 1: created_at is \"{}\"… (7000000 characters), which is not an RFC 3339 instant", eighty())
    );

    // A number sent as an object.
    let file = json!([{ "id": "a", "created_at": now(), "duration_s": { "k": seven_megabytes } }]).to_string();
    let (status, answer) = upload(&s, &json!({ "format": "json", "file": file })).await;
    assert_eq!(status, 400);
    assert!(answer.len() < 400, "an answer of {} bytes", answer.len());

    // A body the framework cannot read. The words are its own, and they quote the value;
    // what comes back is their beginning and their end.
    let (status, answer) =
        upload(&s, &json!({ "format": "json", "file": "[]", "dry_run": seven_megabytes })).await;
    assert_eq!(status, 422);
    let said = error(&answer);
    assert!(said.chars().count() <= MAX_ERROR + 40, "an error of {} characters", said.chars().count());
    assert!(
        said.starts_with("Failed to deserialize the JSON body into the target type: dry_run: invalid type: string \"9999"),
        "was: {}", &said[..said.len().min(200)]
    );
    assert!(said.contains(" characters in all) … "), "was: {}", &said[1400..1600]);
    assert!(said.contains("expected a boolean at line 1 column "), "was: {}", &said[said.len() - 200..]);

    // The commas.
    let commas = format!("{}\n", ",".repeat(8 * 1024 * 1024 - 1));
    let body = json!({ "format": "csv", "file": commas, "map": r#"{"id":"id","at":"created_at"}"# });
    let (status, answer) = upload(&s, &body).await;
    assert_eq!(status, 400);
    assert_eq!(error(&answer), "CSV row 1 has more than 1000 columns, the most a CSV here may have");

    // A thousand long headers, none of them the one the map names.
    let headers = vec!["h".repeat(8_000); 1_000].join(",");
    let body = json!({ "format": "csv", "file": headers, "map": r#"{"id":"id","at":"created_at"}"# });
    let (status, answer) = upload(&s, &body).await;
    assert_eq!(status, 400);
    assert!(answer.len() < 8_000, "an answer of {} bytes", answer.len());
    assert!(error(&answer).ends_with(" and 950 more"), "was: …{}", &answer[answer.len() - 100..]);

    assert_eq!(s.count("SELECT count(*) FROM calls"), 0);
}

/// The limit on an API error is on every one of them, not only this route's. A regular
/// expression that does not compile is said back by the library that refused it, twice
/// over and with a diagram; a long one is a long refusal.
#[tokio::test]
async fn an_api_error_keeps_its_beginning_and_its_end() {
    assert_eq!(MAX_ERROR, 2_000);
    let s = serve().await;
    let unclosed = format!("({}", "a".repeat(9_999));

    let (status, answer) = send(
        reqwest::Client::new()
            .put(s.url("/api/patterns/1"))
            .json(&json!({ "rule": { "regex": [unclosed] }, "mode": "free", "daily_cap_usd": 1.0 })),
    )
    .await;

    assert_eq!(status, 400);
    let said = error(&answer);
    let length = said.chars().count();
    assert!(length <= MAX_ERROR + 40, "an error of {length} characters");
    assert!(said.starts_with("pattern 1: bad regex \"(aaaa"), "was: {}", &said[..100]);
    assert!(said.ends_with("unclosed group"), "was: …{}", &said[said.len() - 100..]);
    assert!(said.contains(" characters in all) … "));

    // One inside the limit is what it always was.
    let (status, answer) = send(
        reqwest::Client::new()
            .put(s.url("/api/patterns/1"))
            .json(&json!({ "rule": { "regex": ["("] }, "mode": "free", "daily_cap_usd": 1.0 })),
    )
    .await;
    assert_eq!(status, 400);
    let said = error(&answer);
    assert!(said.starts_with("pattern 1: bad regex \"(\""), "was: {said}");
    assert!(!said.contains("characters in all"), "was: {said}");
}
