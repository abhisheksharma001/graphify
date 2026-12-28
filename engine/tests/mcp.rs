//! S-170: `graphify mcp`, a read-only MCP server over the stored calls. What it answers,
//! and the four things it must never do, each held here: write, show a key or any part
//! of one, send anything anywhere, and turn a missing value or two units into a number.

use assert_cmd::Command;
use graphify::db::{Call, Db};
use graphify::secrets::Secrets;
use graphify::{demo, mcp};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tempfile::TempDir;
use wiremock::matchers::any;
use wiremock::{Mock, MockServer, ResponseTemplate};

/// A key unlike anything a tool could return by accident. Every four-character window of
/// it is checked for, so its tail — the `last4` the store keeps — is covered too.
const SENTINEL: &str = "Zq7#Xw9!Lm2$Vb5%Kj8&";

/// The tools there are. A fifth is a decision, and this is where it gets noticed.
const TOOLS: [&str; 4] = ["list_orgs", "list_calls", "stats", "pattern_counts"];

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

fn call(id: &str, org_id: i64) -> Call {
    Call {
        id: id.into(),
        org_id,
        created_at: Some(graphify::now()),
        ..Call::default()
    }
}

fn priced(id: &str, org_id: i64, cost: f64, unit: &str) -> Call {
    Call {
        cost: Some(cost),
        cost_currency: Some(unit.into()),
        ..call(id, org_id)
    }
}

/// One request, answered in this process.
#[track_caller]
fn ask(path: &Path, method: &str, params: Value) -> Value {
    let line = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    mcp::answer(path, &line.to_string()).expect("a request is owed an answer")
}

/// A tool call's result object: `content`, `structuredContent`, `isError`.
#[track_caller]
fn tool(path: &Path, name: &str, arguments: Value) -> Value {
    let reply = ask(path, "tools/call", json!({ "name": name, "arguments": arguments }));
    assert!(reply.get("error").is_none(), "{name} was a protocol error: {reply}");
    reply["result"].clone()
}

/// A tool call that worked, as the object it returned.
#[track_caller]
fn found(path: &Path, name: &str, arguments: Value) -> Value {
    let result = tool(path, name, arguments);
    assert_eq!(result["isError"], false, "{name} failed: {result}");
    // The text is the same answer as the object, for a client that reads only text.
    let text: Value = serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(text, result["structuredContent"]);
    result["structuredContent"].clone()
}

/// A tool call that was refused, as the reason it gave.
#[track_caller]
fn refused(path: &Path, name: &str, arguments: Value) -> String {
    let result = tool(path, name, arguments);
    assert_eq!(result["isError"], true, "{name} was not refused: {result}");
    assert!(result.get("structuredContent").is_none());
    result["content"][0]["text"].as_str().unwrap().to_string()
}

/// A whole session with the real binary: `initialize`, `tools/list`, then every tool,
/// with and without arguments, and one call that is refused.
fn session() -> String {
    let mut lines = vec![
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": { "protocolVersion": mcp::PROTOCOL, "capabilities": {},
                            "clientInfo": { "name": "test", "version": "0" } } }),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
    ];
    for (n, name) in TOOLS.iter().enumerate() {
        let arguments = if *name == "list_orgs" { json!({}) } else { json!({ "org": 1 }) };
        lines.push(json!({ "jsonrpc": "2.0", "id": 10 + n, "method": "tools/call",
                           "params": { "name": name, "arguments": arguments } }));
    }
    lines.push(json!({ "jsonrpc": "2.0", "id": 20, "method": "tools/call",
                       "params": { "name": "list_calls", "arguments": { "org": 404 } } }));
    lines.iter().map(|l| format!("{l}\n")).collect()
}

/// The binary, pointed at a database, with nothing in the environment that could supply
/// a key or a secret unless the test puts it there.
fn graphify(path: &Path) -> Command {
    let mut cmd = Command::cargo_bin("graphify").unwrap();
    cmd.env("GRAPHIFY_DB", path)
        .env_remove("VAPI_API_KEY")
        .env_remove("GRAPHIFY_SECRET")
        .arg("mcp")
        .write_stdin(session());
    cmd
}

/// What the server wrote: standard output, and both streams together.
fn said(cmd: &mut Command) -> (String, String) {
    let output = cmd.assert().success();
    let out = output.get_output();
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let both = format!("{stdout}{}", String::from_utf8_lossy(&out.stderr));
    (stdout, both)
}

/// Standard output as the messages on it, one per line.
#[track_caller]
fn messages(stdout: &str) -> Vec<Value> {
    stdout
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("not a message: {l}: {e}")))
        .collect()
}

#[track_caller]
fn no_part_of_the_key(text: &str) {
    let chars: Vec<char> = SENTINEL.chars().collect();
    for window in chars.windows(4) {
        let part: String = window.iter().collect();
        assert!(!text.contains(&part), "the output contains {part:?}, a piece of the key:\n{text}");
    }
}

/// Every file in the database's directory, with its bytes.
fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<(String, Vec<u8>)> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            (
                entry.file_name().to_string_lossy().to_string(),
                std::fs::read(entry.path()).unwrap(),
            )
        })
        .collect();
    files.sort();
    files
}

// ---------------------------------------------------------------------------
// The protocol.
// ---------------------------------------------------------------------------

#[test]
fn it_answers_initialize_with_a_revision_it_speaks() {
    let f = fixture();
    let version = |asked: &str| {
        ask(&f.path, "initialize", json!({ "protocolVersion": asked }))["result"]["protocolVersion"].clone()
    };
    assert_eq!(mcp::PROTOCOL, "2025-11-25");
    assert_eq!(version("2025-11-25"), "2025-11-25");
    assert_eq!(version("2025-06-18"), "2025-06-18");
    // One it does not know is answered with its own, never echoed back.
    assert_eq!(version("1999-01-01"), "2025-11-25");

    let result = ask(&f.path, "initialize", json!({}))["result"].clone();
    assert_eq!(result["serverInfo"]["name"], "graphify");
    // Tools and nothing else: no resources, no prompts, and the list never changes.
    assert_eq!(result["capabilities"], json!({ "tools": {} }));
    assert_eq!(ask(&f.path, "ping", Value::Null)["result"], json!({}));
}

#[test]
fn a_notification_is_never_answered_and_a_bad_message_always_is() {
    let f = fixture();
    let said = |line: &str| mcp::answer(&f.path, line);
    assert!(said(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).is_none());
    assert!(said(r#"{"jsonrpc":"2.0","method":"no/such/thing"}"#).is_none());
    // A response to a request this server never made.
    assert!(said(r#"{"jsonrpc":"2.0","id":7,"result":{}}"#).is_none());

    let code = |line: &str| said(line).unwrap()["error"]["code"].clone();
    assert_eq!(code("{not json"), -32700);
    assert_eq!(code("[]"), -32600);
    assert_eq!(code(r#"{"jsonrpc":"2.0","id":1}"#), -32600);
    assert_eq!(code(r#"{"jsonrpc":"2.0","id":1,"method":"resources/list"}"#), -32601);
    assert_eq!(code(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"delete_calls"}}"#), -32602);
    // The id comes back as it was sent, a string as much as a number.
    let reply = said(r#"{"jsonrpc":"2.0","id":"a-1","method":"ping"}"#).unwrap();
    assert_eq!(reply["id"], "a-1");
}

#[test]
fn every_tool_listed_is_one_of_the_four_and_says_it_only_reads() {
    let f = fixture();
    let tools = ask(&f.path, "tools/list", Value::Null)["result"]["tools"].clone();
    let names: Vec<&str> = tools.as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, TOOLS);
    for t in tools.as_array().unwrap() {
        assert_eq!(t["annotations"]["readOnlyHint"], true, "{t}");
        assert_eq!(t["annotations"]["openWorldHint"], false, "{t}");
        assert_eq!(t["inputSchema"]["type"], "object", "{t}");
        assert_eq!(t["inputSchema"]["additionalProperties"], false, "{t}");
    }
    assert_eq!(tools[3]["inputSchema"]["required"], json!(["org"]));
}

// ---------------------------------------------------------------------------
// What the tools say.
// ---------------------------------------------------------------------------

#[test]
fn the_tools_read_what_is_stored() {
    let f = fixture();
    let acme = f.db.create_org("acme").unwrap();
    let files = f.db.create_org_as("paper", "file").unwrap();
    f.db.upsert_call(&Call { duration_s: Some(30.0), ended_group: Some("customer".into()), ..call("a-1", acme) }).unwrap();
    f.db.upsert_call(&call("a-2", acme)).unwrap();
    f.db.upsert_call(&call("p-1", files)).unwrap();

    let orgs = found(&f.path, "list_orgs", json!({}));
    assert_eq!(orgs["orgs"][0]["name"], "acme");
    assert_eq!(orgs["orgs"][0]["provider"], "vapi");
    assert_eq!(orgs["orgs"][0]["calls"], 2);
    assert_eq!(orgs["orgs"][1]["provider"], "file");

    let calls = found(&f.path, "list_calls", json!({ "org": acme }));
    assert_eq!(calls["returned"], 2);
    assert_eq!(calls["limit"], 200);
    let one = found(&f.path, "list_calls", json!({ "org": acme, "ended_group": "customer" }));
    assert_eq!(one["calls"][0]["id"], "a-1");
    assert_eq!(found(&f.path, "list_calls", json!({ "provider": "file" }))["calls"][0]["id"], "p-1");
    assert_eq!(found(&f.path, "list_calls", json!({ "last": 1 }))["limit"], 1);
    // No org named is every org, as it is for the API.
    assert_eq!(found(&f.path, "list_calls", json!({}))["returned"], 3);

    let stats = found(&f.path, "stats", json!({ "org": acme, "window": "24h" }));
    assert_eq!(stats["totals"]["calls"], 2);
    assert_eq!(stats["by_ended_group"]["customer"], 1);
}

/// The Must-never, on this surface: a value nobody reported is null in the object and in
/// the text, and no sum over calls that reported nothing comes out as 0.
#[test]
fn a_missing_value_is_null_and_never_zero() {
    let f = fixture();
    let org = f.db.create_org("acme").unwrap();
    f.db.upsert_call(&call("bare", org)).unwrap();

    let result = tool(&f.path, "list_calls", json!({ "org": org }));
    let row = &result["structuredContent"]["calls"][0];
    for column in ["cost", "cost_currency", "duration_s", "tool_calls", "tool_failures", "turns", "transferred", "lat_turn_p50_ms"] {
        assert!(row.as_object().unwrap().contains_key(column), "{column} was left out of {row}");
        assert!(row[column].is_null(), "{column} is {} on a call that reported nothing", row[column]);
    }
    let text = result["content"][0]["text"].as_str().unwrap();
    assert!(text.contains(r#""cost":null"#), "{text}");

    let totals = found(&f.path, "stats", json!({ "org": org }))["totals"].clone();
    assert_eq!(totals["calls"], 1);
    for figure in ["cost", "tool_failures", "transfers", "duration_avg", "latency_avg", "prompt_tokens"] {
        assert!(totals[figure].is_null(), "{figure} is {} with nothing reported", totals[figure]);
    }
}

/// Dollars are summed with dollars. Euros are counted beside them, and credits beside
/// those; no figure anywhere in the answer is the three added up.
#[test]
fn amounts_in_different_units_are_never_added() {
    let f = fixture();
    let org = f.db.create_org("acme").unwrap();
    f.db.upsert_call(&priced("usd-1", org, 1.25, "USD")).unwrap();
    f.db.upsert_call(&priced("usd-2", org, 0.25, "USD")).unwrap();
    f.db.upsert_call(&priced("eur-1", org, 4.0, "EUR")).unwrap();
    f.db.upsert_call(&priced("cr-1", org, 100.0, "credits")).unwrap();

    let stats = found(&f.path, "stats", json!({ "org": org }));
    assert_eq!(stats["totals"]["cost"], 1.5);
    assert_eq!(
        stats["cost_other"],
        json!([
            { "currency": "EUR", "calls": 1, "cost": 4.0 },
            { "currency": "credits", "calls": 1, "cost": 100.0 },
        ])
    );
    // 5.5 is dollars plus euros, 105.5 all three, 104 the two that are not dollars.
    let text = stats.to_string();
    for sum in ["5.5", "105.5", "104.0"] {
        assert!(!text.contains(sum), "the answer holds {sum}, which is units added together");
    }
    // A row is one call, so it says its amount in its own unit.
    let rows = found(&f.path, "list_calls", json!({ "org": org, "call_id": "eur-1" }));
    assert_eq!(rows["calls"][0]["cost"], 4.0);
    assert_eq!(rows["calls"][0]["cost_currency"], "EUR");
}

/// A pattern's count is over the whole selection, not over the page of 200 the
/// dashboard's list shows; one that matched nothing says 0 and stays in the list.
#[test]
fn pattern_counts_count_every_call_of_the_selection() {
    let mut f = fixture();
    let org = f.db.create_org("acme").unwrap();
    f.db.conn()
        .execute_batch(&format!(
            "INSERT INTO patterns (id, org_id, name, criterion, mode) VALUES
               (1, {org}, 'asked for a human', 'the caller asked for a person', 'free'),
               (2, {org}, 'never happens', 'nothing matches this', 'free');"
        ))
        .unwrap();
    let ids: Vec<String> = (0..250).map(|n| format!("c-{n:03}")).collect();
    for id in &ids {
        f.db.upsert_call(&call(id, org)).unwrap();
    }
    f.db.replace_rule_matches(1, &ids).unwrap();

    let counts = found(&f.path, "pattern_counts", json!({ "org": org }));
    assert_eq!(counts["counted_over"], "every call of the selection");
    assert_eq!(counts["patterns"][0]["name"], "asked for a human");
    assert_eq!(counts["patterns"][0]["matched"], 250);
    assert_eq!(counts["patterns"][1]["matched"], 0);

    let page = found(&f.path, "pattern_counts", json!({ "org": org, "last": 10 }));
    assert_eq!(page["counted_over"], json!({ "last": 10 }));
    assert_eq!(page["patterns"][0]["matched"], 10);
    // And the matches are a filter the other tools take.
    assert_eq!(found(&f.path, "stats", json!({ "org": org, "pattern": 1 }))["totals"]["calls"], 250);
}

/// A question the server cannot make sense of is refused in words, never answered with
/// an empty list that reads as "no calls".
#[test]
fn a_bad_argument_is_refused_by_name() {
    let f = fixture();
    let org = f.db.create_org("acme").unwrap();
    let no = |name: &str, arguments: Value| refused(&f.path, name, arguments);

    assert!(no("list_calls", json!({ "orgg": org })).contains("no argument `orgg`"));
    assert!(no("list_orgs", json!({ "org": org })).contains("takes no arguments"));
    assert!(no("list_calls", json!({ "org": 404 })).contains("no org with id 404"));
    assert!(no("list_calls", json!({ "since": "yesterday" })).contains("RFC 3339"));
    assert!(no("list_calls", json!({ "provider": "carrier-pigeon" })).contains("unknown provider"));
    assert!(no("list_calls", json!({ "last": 1.5 })).contains("whole number"));
    assert!(no("list_calls", json!({ "org": { "id": 1 } })).contains("single value"));
    assert!(no("pattern_counts", json!({})).contains("needs `org`"));
    assert!(no("stats", json!({ "window": "1h", "until": "2090-01-01T00:00:00Z" })).contains("bucket"));
}

// ---------------------------------------------------------------------------
// No key, in any answer.
// ---------------------------------------------------------------------------

#[test]
fn no_part_of_a_key_is_in_any_answer() {
    let mut f = fixture();
    demo::run(&mut f.db, chrono::Utc::now()).unwrap();
    let org = f.db.create_org("acme").unwrap();
    Secrets::open(f.dir.path().join(".secret"))
        .unwrap()
        .set(&f.db, Some(org), "vapi", SENTINEL)
        .unwrap();
    let tail: String =
        f.db.conn().query_row("SELECT last4 FROM secrets", [], |r| r.get(0)).unwrap();
    assert!(SENTINEL.ends_with(&tail) && tail.len() == 4, "the fixture stores no tail");
    drop(f.db);

    // In the store and in the environment at once: neither is anything a tool reads.
    let (stdout, both) = said(graphify(&f.path).env("VAPI_API_KEY", SENTINEL));
    assert!(stdout.contains("synthetic-0001"), "the session read no calls: {stdout}");
    no_part_of_the_key(&both);
}

/// The text guard beside the wire one. `mcp.rs` cannot return what it never holds, cannot
/// ask anybody anything with no client to ask through, and cannot write through a
/// connection it only ever opens read-only. Comments may talk about all of these; code
/// may not name them.
#[test]
fn no_tool_handler_can_reach_a_key_a_request_or_a_write() {
    let text = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/mcp.rs"),
    )
    .unwrap();
    assert!(text.len() > 2000, "mcp.rs is nearly empty, so nothing was checked");
    let code: String = text
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");

    // The only way in is the read-only one.
    assert!(code.contains("Db::open_read_only("), "mcp.rs no longer opens read-only");
    for word in ["Db::open(", ".conn()", "Connection", "rusqlite", "execute", "INSERT", "UPDATE ", "DELETE ", "std::fs", "File::"] {
        assert!(!code.contains(word), "mcp.rs names {word}");
    }
    // Every method it calls on the database is one of these readers.
    let allowed = ["list_orgs", "count_calls", "newest_call_created_at", "list_patterns", "org_by_id"];
    let called = regex::Regex::new(r"\bdb\s*\.\s*([a-z_0-9]+)\s*\(").unwrap();
    let mut seen = 0;
    for hit in called.captures_iter(&code) {
        seen += 1;
        assert!(allowed.contains(&&hit[1]), "mcp.rs calls db.{}(), which is not on the list of readers", &hit[1]);
    }
    assert!(seen >= 3, "found {seen} database calls, so the pattern no longer matches the code");
    // Of the engine it uses three modules, and none of the ones that write, fetch,
    // start the brain or hold a key.
    for line in code.lines().filter(|l| l.contains("crate::")) {
        assert!(
            ["use crate::db::Db;", "use crate::queries::{self, Filters};", "use crate::sources;"].contains(&line.trim()),
            "mcp.rs reaches into the engine with `{}`",
            line.trim()
        );
    }
    assert!(!code.contains("graphify::"), "mcp.rs names the crate by another path");
    for word in [
        "sources::open", "sources::kind", "Source", "Secrets", "secrets", ".expose(", "last4", "ciphertext",
        "reqwest", "tokio", ".await", "Command", "env::var", "sync::", "import::", "jobs::", "rules::",
        "demo::", "copy::", "csv::", "ask::", "decide::", "jev::", "vapi::", "schedule::", "assistants::",
    ] {
        assert!(!code.contains(word), "mcp.rs names {word}");
    }
}

// ---------------------------------------------------------------------------
// Nothing leaves, and nothing is written.
// ---------------------------------------------------------------------------

/// What the text guard rests on: the handle a tool is given refuses a write, whichever
/// helper is reached for. SQLite says no, not a convention.
#[test]
fn the_handle_a_tool_is_given_cannot_write() {
    let f = fixture();
    let org = f.db.create_org("acme").unwrap();
    drop(f.db);

    let mut db = Db::open_read_only(&f.path).unwrap();
    assert_eq!(db.count_calls(org).unwrap(), 0);
    assert!(db.create_org("intruder").is_err(), "an org was created through a read-only handle");
    assert!(db.upsert_call(&call("c-1", org)).is_err(), "a call was written through a read-only handle");
    assert!(db.replace_rule_matches(1, &["c-1".to_string()]).is_err());
    assert!(db.set_dashboard(org, "{}").is_err(), "a dashboard was saved through a read-only handle");
    let refused = db.conn().execute("DELETE FROM orgs", []).unwrap_err().to_string();
    assert!(refused.contains("readonly"), "{refused}");
    drop(db);
    assert_eq!(Db::open(&f.path).unwrap().list_orgs().unwrap().len(), 1);
}

#[test]
fn a_session_changes_no_file() {
    let mut f = fixture();
    demo::run(&mut f.db, chrono::Utc::now()).unwrap();
    f.db.conn()
        .execute("INSERT INTO patterns (id, org_id, name, mode) VALUES (1, 1, 'p', 'free')", [])
        .unwrap();
    drop(f.db);
    let before = snapshot(f.dir.path());

    let (stdout, _) = said(&mut graphify(&f.path));
    // Every tool ran and found something, so what follows is about a server that worked.
    let replies = messages(&stdout);
    assert_eq!(replies.len(), 2 + TOOLS.len() + 1, "{stdout}");
    for reply in &replies[2..2 + TOOLS.len()] {
        assert_eq!(reply["result"]["isError"], false, "{reply}");
    }
    assert_eq!(replies[3]["result"]["structuredContent"]["returned"], 200);
    assert_eq!(replies[6]["result"]["isError"], true);

    // Same files, same bytes: no row touched, no migration run, no key file made beside
    // the database, no journal left behind.
    let after = snapshot(f.dir.path());
    let names = |files: &[(String, Vec<u8>)]| files.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
    assert_eq!(names(&before), names(&after));
    assert!(before == after, "a session changed the contents of a file");
}

#[test]
fn it_does_not_create_a_database_to_read() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("data").join("graphify.db");

    let (stdout, _) = said(&mut graphify(&path));
    let replies = messages(&stdout);
    // The protocol still works, so a client connects and is told why there is nothing.
    assert_eq!(replies[1]["result"]["tools"].as_array().unwrap().len(), TOOLS.len());
    let why = replies[2]["result"]["content"][0]["text"].as_str().unwrap();
    assert_eq!(replies[2]["result"]["isError"], true);
    assert!(why.contains("no database at"), "{why}");
    assert!(!path.exists(), "the server created the database");
    assert!(!path.parent().unwrap().exists(), "the server created the data directory");
}

/// A database from before the newest migration is not read with today's queries, and is
/// left exactly as it is: bringing it up to date is a write.
#[test]
fn it_does_not_migrate() {
    let f = fixture();
    f.db.create_org("acme").unwrap();
    drop(f.db);
    let version = |path: &Path| -> i64 {
        Connection::open(path).unwrap().query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap()
    };
    let latest = version(&f.path);
    Connection::open(&f.path).unwrap().pragma_update(None, "user_version", latest - 1).unwrap();

    let why = refused(&f.path, "list_orgs", json!({}));
    assert!(why.contains("1 migration(s) behind"), "{why}");
    assert_eq!(version(&f.path), latest - 1, "the server ran the migrations");

    // And one from a newer build is refused rather than guessed at.
    Connection::open(&f.path).unwrap().pragma_update(None, "user_version", latest + 1).unwrap();
    assert!(refused(&f.path, "list_orgs", json!({})).contains("newer graphify"));
}

/// With a key present and every request the process could make routed to a mock, nothing
/// arrives: no tool fetches, and none starts anything that would.
#[tokio::test]
async fn a_session_sends_nothing_to_anyone() {
    let server = MockServer::start().await;
    Mock::given(any()).respond_with(ResponseTemplate::new(200)).mount(&server).await;

    let mut f = fixture();
    demo::run(&mut f.db, chrono::Utc::now()).unwrap();
    drop(f.db);
    let path = f.path.clone();
    let proxy = server.uri();

    let (stdout, _) = tokio::task::spawn_blocking(move || {
        said(graphify(&path)
            .env("VAPI_API_KEY", SENTINEL)
            .env("GRAPHIFY_BRAIN", "/nonexistent/graphify-brain")
            .env("HTTPS_PROXY", &proxy)
            .env("HTTP_PROXY", &proxy)
            .env("ALL_PROXY", &proxy)
            .env_remove("NO_PROXY")
            .env_remove("no_proxy"))
    })
    .await
    .unwrap();

    assert!(stdout.contains("synthetic-0001"), "{stdout}");
    let sent = server.received_requests().await.unwrap();
    assert!(sent.is_empty(), "the server sent {} request(s): {:?}", sent.len(), sent[0].url);
}

/// Standard output carries messages and nothing else — a stray line there is a broken
/// client — and each answer is one line.
#[test]
fn standard_output_is_one_message_per_line_and_nothing_else() {
    let mut f = fixture();
    demo::run(&mut f.db, chrono::Utc::now()).unwrap();
    drop(f.db);
    let (stdout, _) = said(&mut graphify(&f.path));
    let replies = messages(&stdout);
    let ids: Vec<&Value> = replies.iter().map(|r| &r["id"]).collect();
    // In the order asked, and the notification between the first two got no line.
    assert_eq!(ids, [&json!(1), &json!(2), &json!(10), &json!(11), &json!(12), &json!(13), &json!(20)]);
    assert!(replies.iter().all(|r| r["jsonrpc"] == "2.0"));
}
