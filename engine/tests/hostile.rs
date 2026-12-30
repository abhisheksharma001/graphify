//! S-182: a hostile argument gets an answer, not a crash.
//!
//! The filters every reader shares are read in one place, `Filters::from_query`, and three
//! things there could be made to panic by a value any caller can send: a `window` ending
//! in a multi-byte character, one too large to be a duration, and one large enough to carry
//! "now minus the window" off the calendar. Over HTTP a panic dropped the connection. In
//! `graphify mcp` it ended the server — and so did one line that was not UTF-8. A `last`
//! too large for SQLite's integer wrapped to -1, which SQLite reads as "no limit".
//!
//! What is held here: each of those is refused in words, by the HTTP API and by every MCP
//! tool; the MCP server answers the next line whatever the last one was; a line has a
//! longest length; and `last` has a largest value, whoever built the filter.

use assert_cmd::Command;
use graphify::auth::Auth;
use graphify::db::{Call, Db};
use graphify::queries::{self, Filters};
use graphify::secrets::Secrets;
use graphify::server::{router, App};
use graphify::mcp;
use serde_json::{json, Value};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

/// Windows nobody can mean. The first five are the ones that panicked; the rest were
/// already refused, or are refused now because a window has a longest length.
const HOSTILE_WINDOWS: [&str; 19] = [
    "é",
    "1é",
    "9223372036854775807d",
    "9223372036854775807h",
    "300000000d",
    "é1d",
    "36526d",
    "876601h",
    "d",
    "h",
    "0d",
    "-5h",
    "1.5d",
    "7",
    "1D",
    "1 d",
    "１d",
    "1dd",
    "\u{1F600}",
];

/// And ones somebody can: the shortest, the usual, and the longest there is.
const HONEST_WINDOWS: [&str; 5] = ["1h", "36h", "7d", "36525d", "876600h"];

struct Fixture {
    _dir: TempDir,
    path: PathBuf,
    db: Db,
    org: i64,
}

/// A database with one org and `calls` calls dated now, written in one statement.
fn fixture(calls: usize) -> Fixture {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("graphify.db");
    let db = Db::open(&path).unwrap();
    let org = db.create_org("acme").unwrap();
    db.upsert_call(&Call {
        id: "c-0000000".into(),
        org_id: org,
        created_at: Some(graphify::now()),
        ..Call::default()
    })
    .unwrap();
    if calls > 1 {
        db.conn()
            .execute(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?1)
                 INSERT INTO calls (id, org_id, created_at)
                 SELECT printf('c-%07d', i), ?2, ?3 FROM n",
                rusqlite::params![calls as i64 - 1, org, graphify::now()],
            )
            .unwrap();
    }
    Fixture { _dir: dir, path, db, org }
}

// ---------------------------------------------------------------------------
// The MCP tools, asked in this process.
// ---------------------------------------------------------------------------

/// One tool call's result object. A panic inside the tool is a panic in this test.
#[track_caller]
fn tool(path: &Path, name: &str, arguments: Value) -> Value {
    let line = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                       "params": { "name": name, "arguments": arguments } });
    let reply = mcp::answer(path, &line.to_string()).expect("a request is owed an answer");
    assert!(reply.get("error").is_none(), "{name} was a protocol error: {reply}");
    reply["result"].clone()
}

#[track_caller]
fn refused(path: &Path, name: &str, arguments: Value) -> String {
    let result = tool(path, name, arguments.clone());
    assert_eq!(result["isError"], true, "{name} {arguments} was not refused: {result}");
    result["content"][0]["text"].as_str().unwrap().to_string()
}

#[track_caller]
fn found(path: &Path, name: &str, arguments: Value) -> Value {
    let result = tool(path, name, arguments.clone());
    assert_eq!(result["isError"], false, "{name} {arguments} failed: {result}");
    result["structuredContent"].clone()
}

/// The review's three arguments and the rest of the list, to every tool that takes
/// filters. Each is refused with a sentence about the window, and the tool is still
/// there afterwards.
#[test]
fn a_window_nobody_can_mean_is_refused_by_every_tool() {
    let f = fixture(3);
    for name in ["list_calls", "stats", "pattern_counts"] {
        for window in HOSTILE_WINDOWS {
            let why = refused(&f.path, name, json!({ "org": f.org, "window": window }));
            assert!(why.contains("window"), "{name} window={window:?} said: {why}");
        }
        // Still answering.
        assert!(found(&f.path, name, json!({ "org": f.org, "window": "1d" })).is_object());
    }
    // The ones a person can mean are still taken. `list_calls` builds no chart, so the
    // longest window is a fine question to it.
    for window in HONEST_WINDOWS {
        let calls = found(&f.path, "list_calls", json!({ "org": f.org, "window": window }));
        assert_eq!(calls["returned"], 3, "window={window}");
    }
}

/// `last` is a count of calls, and the largest it may be is `MAX_LAST`. Above it the
/// request is refused in words rather than answered about some other number of calls —
/// and above what SQLite's integer holds it used to mean "all of them".
#[test]
fn a_last_too_large_is_refused_and_never_means_everything() {
    let f = fixture(205);
    let max = queries::MAX_LAST;
    assert_eq!(max, 100_000);

    // The control: with no `last` the page is 200, so 205 back means the limit was lost.
    assert_eq!(found(&f.path, "list_calls", json!({ "org": f.org }))["returned"], 200);

    for too_many in [json!(18446744073709551615u64), json!(9223372036854775808u64), json!(max + 1), json!("99999999999999999999999999")] {
        for name in ["list_calls", "stats", "pattern_counts"] {
            let why = refused(&f.path, name, json!({ "org": f.org, "last": too_many }));
            assert!(why.contains("at most 100000"), "{name} last={too_many} said: {why}");
        }
    }
    for not_a_count in [json!(-1), json!(1.5), json!("many")] {
        let why = refused(&f.path, "list_calls", json!({ "org": f.org, "last": not_a_count }));
        assert!(why.contains("whole number"), "last={not_a_count} said: {why}");
    }

    let all = found(&f.path, "list_calls", json!({ "org": f.org, "last": max }));
    assert_eq!((all["returned"].clone(), all["limit"].clone()), (json!(205), json!(max)));
    assert_eq!(found(&f.path, "list_calls", json!({ "org": f.org, "last": 3 }))["returned"], 3);
    assert_eq!(found(&f.path, "stats", json!({ "org": f.org, "last": 7 }))["totals"]["calls"], 7);
}

/// What a client is told before it calls: the schema carries the same maximum.
#[test]
fn the_schema_says_how_large_last_may_be() {
    let f = fixture(1);
    let line = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    let reply = mcp::answer(&f.path, &line.to_string()).unwrap();
    let tools = reply["result"]["tools"].as_array().unwrap();
    let mut seen = 0;
    for t in tools.iter().filter(|t| t["name"] != "list_orgs") {
        seen += 1;
        let last = &t["inputSchema"]["properties"]["last"];
        assert_eq!(last["maximum"], queries::MAX_LAST, "{}: {last}", t["name"]);
        assert_eq!(last["minimum"], 1);
    }
    assert_eq!(seen, 3);
}

/// The limit is not only the parser's. A filter built in code — which is how the engine's
/// own callers make one — with a `last` no parser would have let through still selects at
/// most `MAX_LAST` calls. `usize::MAX as i64` is -1, and `LIMIT -1` is every row.
#[test]
fn a_filter_built_in_code_cannot_ask_for_everything_either() {
    let f = fixture(queries::MAX_LAST + 1);
    let stored: i64 = f.db.conn().query_row("SELECT count(*) FROM calls", [], |r| r.get(0)).unwrap();
    assert_eq!(stored as usize, queries::MAX_LAST + 1);

    for last in [usize::MAX, i64::MAX as usize, i64::MAX as usize + 1, queries::MAX_LAST + 1] {
        let filters = Filters { org: Some(f.org), last: Some(last), ..Filters::default() };
        assert_eq!(queries::calls(&f.db, &filters).unwrap().len(), queries::MAX_LAST, "last={last}");
        assert_eq!(
            queries::stats(&f.db, &filters).unwrap().totals.calls,
            queries::MAX_LAST as i64,
            "last={last}"
        );
    }
    // And with no `last` at all the statistics are still about every call, as they were:
    // the cap is on a number somebody sent, not on the selection.
    let whole = Filters { org: Some(f.org), ..Filters::default() };
    assert_eq!(queries::stats(&f.db, &whole).unwrap().totals.calls as usize, queries::MAX_LAST + 1);
}

/// An instant that leaves the years a stored date can have, once it is written in UTC,
/// used to be written with a sign and compared as text — where `+` sorts below every
/// digit, so "since the year 10000" answered with every call there is.
#[test]
fn a_since_or_until_outside_the_calendar_is_refused() {
    let f = fixture(3);
    for (key, value) in [
        ("since", "9999-12-31T23:59:59-23:59"),
        ("until", "9999-12-31T23:59:59-00:01"),
        ("since", "0000-01-01T00:00:00+00:01"),
    ] {
        let why = refused(&f.path, "list_calls", json!({ "org": f.org, key: value }));
        assert!(why.contains("0000 to 9999"), "{key}={value} said: {why}");
    }
    // The last instant there is, and the first, are still instants.
    for (key, value, want) in [("until", "9999-12-31T23:59:59Z", 3), ("since", "0000-01-01T00:00:00Z", 3)] {
        assert_eq!(found(&f.path, "list_calls", json!({ "org": f.org, key: value }))["returned"], want);
    }
}

// ---------------------------------------------------------------------------
// The MCP loop: every line is answered or skipped, and the next one is read.
// ---------------------------------------------------------------------------

const PING: &str = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;

/// Everything the server wrote for these bytes, one message per line.
#[track_caller]
fn served(path: &Path, input: Vec<u8>) -> Vec<Value> {
    let mut out = Vec::new();
    mcp::serve(path, Cursor::new(input), &mut out).expect("the server ended with an error");
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("not a message: {l}: {e}")))
        .collect()
}

/// A line that is not text is answered as JSON-RPC answers anything it cannot parse —
/// -32700, with no id, because there is none to read — and the line after it is read.
#[test]
fn a_line_that_is_not_utf8_is_answered_and_the_next_one_is_read() {
    let f = fixture(1);
    let mut input = b"\xff\xfe\n".to_vec();
    input.extend_from_slice(format!("{PING}\n").as_bytes());
    input.extend_from_slice(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"pi\xc3\x28ng\"}\n");
    input.extend_from_slice(format!("{}\n", PING.replace("\"id\":1", "\"id\":3")).as_bytes());

    let replies = served(&f.path, input);

    let got: Vec<(Value, Value)> = replies.iter().map(|r| (r["id"].clone(), r["error"]["code"].clone())).collect();
    assert_eq!(
        got,
        [(Value::Null, json!(-32700)), (json!(1), Value::Null), (Value::Null, json!(-32700)), (json!(3), Value::Null)]
    );
    assert!(replies[0]["error"]["message"].as_str().unwrap().contains("UTF-8"), "{}", replies[0]);
}

/// A message has a longest length, `mcp::MAX_LINE`, and one longer than that is not held
/// in memory to find out what it says: it is answered -32700 and the line after is read.
#[test]
fn a_line_longer_than_the_limit_is_refused_and_not_kept() {
    let f = fixture(1);
    assert_eq!(mcp::MAX_LINE, 1 << 20);
    // A ping padded to exactly the limit, and one byte over it.
    let padded = |len: usize, id: u32| {
        let shell = format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"ping","params":{{"pad":""}}}}"#);
        let line = shell.replace(r#""pad":"""#, &format!(r#""pad":"{}""#, "a".repeat(len - shell.len())));
        assert_eq!(line.len(), len);
        line
    };
    let mut input = Vec::new();
    for line in [padded(mcp::MAX_LINE, 5), padded(mcp::MAX_LINE + 1, 6), PING.to_string()] {
        input.extend_from_slice(line.as_bytes());
        input.push(b'\n');
    }
    // Three megabytes of nothing with no newline in it, then the end of the line.
    input.extend_from_slice(&vec![0xff; 3 * mcp::MAX_LINE]);
    input.push(b'\n');
    // The last line, and it has no newline after it.
    input.extend_from_slice(PING.replace("\"id\":1", "\"id\":9").as_bytes());

    let replies = served(&f.path, input);

    let got: Vec<(Value, Value)> = replies.iter().map(|r| (r["id"].clone(), r["error"]["code"].clone())).collect();
    assert_eq!(
        got,
        [
            (json!(5), Value::Null),
            (Value::Null, json!(-32700)),
            (json!(1), Value::Null),
            (Value::Null, json!(-32700)),
            (json!(9), Value::Null),
        ]
    );
    let why = replies[1]["error"]["message"].as_str().unwrap();
    assert!(why.contains("1048576"), "the refusal does not say the limit: {why}");
    assert!(why.len() < 300, "the refusal is {} bytes long", why.len());
}

/// A line that is too long and has no end is one refusal, not one per buffer, and the
/// server ends when the input does.
#[test]
fn a_line_with_no_end_is_one_refusal() {
    let f = fixture(1);
    let replies = served(&f.path, vec![b'a'; 2 * mcp::MAX_LINE + 17]);
    assert_eq!(replies.len(), 1, "{replies:?}");
    assert_eq!(replies[0]["error"]["code"], -32700);
    // Refused for its length, which is not the same as read to the end and found wanting.
    assert!(replies[0]["error"]["message"].as_str().unwrap().contains("1048576"), "{}", replies[0]);
    // And blank lines, with either line ending, are not messages.
    assert_eq!(served(&f.path, format!("\n\r\n   \n{PING}\r\n").into_bytes()).len(), 1);
    assert!(served(&f.path, Vec::new()).is_empty());
}

/// The real binary, given what the review gave it: the three arguments, a line that is
/// not text, and then a ping. Every one is answered, the last one too, and the process
/// ends because its input did.
#[test]
fn the_binary_outlives_every_line_the_review_sent_it() {
    let f = fixture(3);
    let org = f.org;
    drop(f.db);
    let call = |id: u32, name: &str, window: &str| {
        json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call",
                "params": { "name": name, "arguments": { "org": org, "window": window } } })
        .to_string()
    };
    let mut input = Vec::new();
    for line in [
        call(2, "stats", "é"),
        call(3, "list_calls", "9223372036854775807d"),
        call(4, "pattern_counts", "300000000d"),
    ] {
        input.extend_from_slice(line.as_bytes());
        input.push(b'\n');
    }
    input.extend_from_slice(b"\xff\xfe\n");
    input.extend_from_slice(json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call",
        "params": { "name": "list_calls", "arguments": { "org": org, "last": 18446744073709551615u64 } } })
        .to_string()
        .as_bytes());
    input.push(b'\n');
    input.extend_from_slice(format!("{PING}\n").as_bytes());

    let output = Command::cargo_bin("graphify")
        .unwrap()
        .env("GRAPHIFY_DB", &f.path)
        .arg("mcp")
        .write_stdin(input)
        .assert()
        .success();
    let out = output.get_output();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains("panicked"), "the server panicked:\n{stderr}");
    let replies: Vec<Value> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();

    let ids: Vec<&Value> = replies.iter().map(|r| &r["id"]).collect();
    assert_eq!(ids, [&json!(2), &json!(3), &json!(4), &Value::Null, &json!(5), &json!(1)]);
    for refused in &replies[..3] {
        assert_eq!(refused["result"]["isError"], true, "{refused}");
        assert!(refused["result"]["content"][0]["text"].as_str().unwrap().contains("window"), "{refused}");
    }
    assert_eq!(replies[3]["error"]["code"], -32700);
    assert!(replies[4]["result"]["content"][0]["text"].as_str().unwrap().contains("at most 100000"), "{}", replies[4]);
    assert_eq!(replies[5]["result"], json!({}));
}

// ---------------------------------------------------------------------------
// The same values over HTTP: a 400 in words, where a connection was dropped.
// ---------------------------------------------------------------------------

async fn serve(f: Fixture) -> (TempDir, String) {
    let Fixture { _dir: dir, db, .. } = f;
    let store = Secrets::open(dir.path().join(".secret")).unwrap();
    let app = App::new(db, store, Auth::new(None));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router(app)).await.unwrap() });
    (dir, base)
}

/// The status and the body of one GET, or a failed test that says the request was not
/// answered at all — which is what a panic in a handler looks like from outside.
async fn get(base: &str, path: &str, query: &[(&str, &str)]) -> (u16, Value) {
    let res = reqwest::Client::new()
        .get(format!("{base}{path}"))
        .query(query)
        .send()
        .await
        .unwrap_or_else(|e| panic!("GET {path} {query:?} was not answered: {e}"));
    let status = res.status().as_u16();
    (status, res.json().await.unwrap_or(Value::Null))
}

#[tokio::test]
async fn a_window_nobody_can_mean_is_a_400_on_every_route_that_takes_one() {
    let (_dir, base) = serve(fixture(3)).await;
    // `compare` is about every org and refuses an `org` of its own accord, so it is asked
    // without one: the refusal has to be the window's.
    for (path, org) in [("/api/stats", "1"), ("/api/calls", "1"), ("/api/compare", ""), ("/api/patterns", "1")] {
        for window in HOSTILE_WINDOWS {
            let (status, body) = get(&base, path, &[("org", org), ("window", window)]).await;
            assert_eq!(status, 400, "GET {path} window={window:?} answered {body}");
            let why = body["error"].as_str().unwrap();
            assert!(why.contains("window") && !why.contains("comparison"), "{path} window={window:?}: {body}");
        }
    }
    assert_eq!(get(&base, "/api/compare", &[("window", "7d")]).await.0, 200);
    // The server is the same server afterwards, and an honest window is still one.
    for window in HONEST_WINDOWS {
        let (status, body) = get(&base, "/api/calls", &[("org", "1"), ("window", window)]).await;
        assert_eq!((status, body.as_array().map(Vec::len)), (200, Some(3)), "window={window}");
    }
    assert_eq!(get(&base, "/api/stats", &[("org", "1"), ("window", "7d")]).await.0, 200);
}

#[tokio::test]
async fn a_last_too_large_is_a_400_and_never_every_call() {
    let (_dir, base) = serve(fixture(205)).await;

    let (status, body) = get(&base, "/api/calls", &[("org", "1")]).await;
    assert_eq!((status, body.as_array().map(Vec::len)), (200, Some(200)));

    for too_many in ["18446744073709551615", "9223372036854775808", "100001", "99999999999999999999999999"] {
        for path in ["/api/calls", "/api/stats", "/api/patterns", "/api/compare"] {
            let (status, body) = get(&base, path, &[("org", "1"), ("last", too_many)]).await;
            assert_eq!(status, 400, "GET {path} last={too_many} answered {body}");
            assert!(body["error"].as_str().unwrap().contains("at most 100000"), "{path}: {body}");
        }
    }
    let (status, body) = get(&base, "/api/calls", &[("org", "1"), ("last", "100000")]).await;
    assert_eq!((status, body.as_array().map(Vec::len)), (200, Some(205)));
    let (status, body) = get(&base, "/api/calls", &[("org", "1"), ("last", "-1")]).await;
    assert_eq!(status, 400);
    assert!(body["error"].as_str().unwrap().contains("whole number"), "{body}");
}

#[tokio::test]
async fn a_since_outside_the_calendar_is_a_400_and_not_every_call() {
    let (_dir, base) = serve(fixture(3)).await;
    let (status, body) = get(&base, "/api/calls", &[("org", "1"), ("since", "9999-12-31T23:59:59-23:59")]).await;
    assert_eq!(status, 400, "{body}");
    assert!(body["error"].as_str().unwrap().contains("0000 to 9999"), "{body}");
}
