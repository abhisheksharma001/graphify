//! `graphify mcp`: the stored calls, as tools an MCP client can call (S-170).
//!
//! The Model Context Protocol over its stdio transport is JSON-RPC 2.0, one message per
//! line: requests arrive on standard input, answers leave on standard output, and nothing
//! else may be written there. That is small enough to write against `serde_json` directly,
//! so this file is the whole server and adds no dependency. It speaks revision
//! [`PROTOCOL`]; `docs/spec.md`, S-170, says how that was checked.
//!
//! Four tools, each a reader `queries.rs` already had: the orgs, a list of calls, the
//! statistics the dashboard charts, and how many calls each saved pattern matched.
//!
//! What it does not do, each on purpose and each held by `engine/tests/mcp.rs`:
//!
//! - **It writes nothing.** Every call opens the database with `Db::open_read_only`, so
//!   the file is not created, not migrated, and SQLite refuses any statement that would
//!   change a row. A tool cannot write even by mistake; there is no tool that is meant to.
//! - **It never has a key in its hands.** This file does not open the key store, read a
//!   key variable or select a key row. There is nothing here that could be returned.
//! - **It asks nobody anything.** No source is opened, no request is made, no model is
//!   called and the brain is never started: a tool call costs nothing, so none shows a cost.
//! - **It makes no number up.** Results are the structs the HTTP API serialises, so a
//!   value nobody reported is `null`, and costs in different units are never added: the
//!   dollar sums and `cost_other`, one entry per other unit, stay apart.
//!
//! There is no password here because there is no listener: the process is started by a
//! user of this machine who can already read the database file, exactly as
//! `graphify export` is. `GRAPHIFY_PASSWORD` guards the HTTP API, and an MCP transport
//! that listens on a socket would have to sit behind it. None is built.

use crate::db::Db;
use crate::queries::{self, Filters};
use crate::sources;
use anyhow::{bail, Context, Result};
use serde_json::{json, Map, Value};
use std::io::{BufRead, Write};
use std::path::Path;

/// The protocol revision this server implements, and the one it offers a client that
/// asked for a revision it does not know.
pub const PROTOCOL: &str = "2025-11-25";

/// Earlier revisions answered as asked. Everything used here — `initialize`, `ping`,
/// `tools/list`, `tools/call`, text content beside `structuredContent` — is spelled the
/// same in each of them.
const ALSO_SPOKEN: [&str; 1] = ["2025-06-18"];

// JSON-RPC 2.0's own error codes.
const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

/// What `initialize` tells the client's model about this server.
const INSTRUCTIONS: &str = "Read-only access to the calls graphify has stored. Start with \
list_orgs: the other tools take an org id from it. Every tool only reads: nothing here \
changes, fetches or deletes anything, and none calls a model. A null is a value the \
source did not report, not a zero. Costs are summed in US dollars only; anything priced \
in another unit is listed apart under cost_other, one entry per unit, and must not be \
added to the dollar figures or to each other.";

/// One tool: what the client is told about it, and the reader behind it.
struct Tool {
    name: &'static str,
    title: &'static str,
    description: &'static str,
    /// Whether it takes the filter set, [`FILTERS`]. Any other argument is refused by name.
    filtered: bool,
    /// Arguments that must be present.
    required: &'static [&'static str],
    run: fn(&Db, Filters) -> Result<Value>,
}

/// Every filter a tool may take: the key, and its JSON Schema. The keys are the HTTP
/// API's query keys and are read by the same parser (`Filters::from_query`), so a filter
/// means the same thing in a chart and in a tool call.
const FILTERS: [(&str, &str); 12] = [
    ("org", r#"{"type":"integer","description":"An org id, from list_orgs."}"#),
    ("provider", r#"{"type":"string","description":"Only calls of orgs on this source, as list_orgs spells it."}"#),
    ("assistant_id", r#"{"type":"array","items":{"type":"string"},"description":"Only calls handled by any of these assistant ids."}"#),
    ("since", r#"{"type":"string","description":"Only calls created at or after this RFC 3339 instant."}"#),
    ("until", r#"{"type":"string","description":"Only calls created before this RFC 3339 instant."}"#),
    ("window", r#"{"type":"string","description":"Only calls created in the last stretch of time, such as 24h or 7d. `since` wins when both are given."}"#),
    ("last", r#"{"type":"integer","minimum":1,"description":"Only the newest this-many calls of the selection."}"#),
    ("ended_group", r#"{"type":"string","description":"Only calls that ended this way, as a key of by_ended_group in stats."}"#),
    ("call_id", r#"{"type":"string","description":"Only the call with this id."}"#),
    ("tool_failed", r#"{"type":"boolean","description":"Only calls where a tool call failed (true), or where none did (false)."}"#),
    ("transferred", r#"{"type":"boolean","description":"Only calls that were transferred (true), or were not (false)."}"#),
    ("pattern", r#"{"type":"integer","description":"Only calls this saved pattern matched; a pattern id from pattern_counts."}"#),
];

/// The whole surface. A tool that is not here cannot be called.
const TOOLS: [Tool; 4] = [
    Tool {
        name: "list_orgs",
        title: "List orgs",
        description: "The orgs graphify holds calls for: id, name, which source the calls \
come from, how many calls are stored and when the newest was created. Takes no arguments. \
Reads only.",
        filtered: false,
        required: &[],
        run: list_orgs,
    },
    Tool {
        name: "list_calls",
        title: "List calls",
        description: "Stored calls, newest first, one row each: when, how long, how it \
ended, cost and the unit that cost is in, transfers, tool calls and failures, turn \
latency, summary. No transcript. Returns the newest 200 of the selection unless `last` \
says otherwise; `limit` in the result is what was applied. A null field is a value the \
source did not report, never a zero. Reads only.",
        filtered: true,
        required: &[],
        run: list_calls,
    },
    Tool {
        name: "stats",
        title: "Call statistics",
        description: "What the dashboard charts for a selection of calls: totals, a time \
series per hour or day, counts by how calls ended, failures by tool name, a row per \
assistant. Over the whole selection unless `last` is given. Cost figures are US dollars \
only; calls priced in any other unit are in `cost_other`, one entry per unit, and are in \
no sum. A null figure means nothing was reported, never zero. Reads only.",
        filtered: true,
        required: &[],
        run: stats,
    },
    Tool {
        name: "pattern_counts",
        title: "Pattern counts",
        description: "One org's saved patterns, each with how many calls of the \
selection it matched as last counted. Counted over the whole selection unless `last` is \
given. Nothing is re-counted and no model is called: these are the matches already \
stored. Reads only.",
        filtered: true,
        required: &["org"],
        run: pattern_counts,
    },
];

// --- the tools --------------------------------------------------------------------------

fn list_orgs(db: &Db, _: Filters) -> Result<Value> {
    let mut orgs = Vec::new();
    for org in db.list_orgs()? {
        orgs.push(json!({
            "id": org.id,
            "name": org.name,
            "provider": sources::provider_of(&org),
            "calls": db.count_calls(org.id)?,
            "newest_call_created_at": db.newest_call_created_at(org.id)?,
            "keep_days": org.keep_days,
            "max_calls": org.max_calls,
        }));
    }
    Ok(json!({ "orgs": orgs }))
}

fn list_calls(db: &Db, f: Filters) -> Result<Value> {
    let rows = queries::calls(db, &f)?;
    Ok(json!({
        "returned": rows.len(),
        // Asked of the reader rather than repeated here: a page of exactly this many rows
        // is how a caller knows there may be older calls it was not shown.
        "limit": f.last.unwrap_or(queries::DEFAULT_CALL_LIMIT),
        "calls": rows,
    }))
}

fn stats(db: &Db, f: Filters) -> Result<Value> {
    Ok(serde_json::to_value(queries::stats(db, &f)?)?)
}

fn pattern_counts(db: &Db, mut f: Filters) -> Result<Value> {
    let org = f.org.context("a pattern belongs to an org, so `org` is required")?;
    // The reader pages the selection before it counts, because the dashboard's count sits
    // beside a page of calls. Nobody is looking at a page here, so a count that quietly
    // stopped at the newest 200 calls would be a number about something else.
    let whole = f.last.is_none();
    if whole {
        f.last = Some(i64::MAX as usize);
    }
    let counts = queries::pattern_counts(db, &f)?;
    let patterns: Vec<Value> = db
        .list_patterns(org)?
        .iter()
        .map(|p| {
            json!({
                "id": p.id,
                "name": p.name,
                "criterion": p.criterion,
                "mode": p.mode,
                // A pattern the selection holds nothing for is a count of none, which is
                // a real answer; it stays in the list rather than looking deleted.
                "matched": counts.get(&p.id).copied().unwrap_or(0),
            })
        })
        .collect();
    Ok(json!({
        "org": org,
        "counted_over": if whole { Value::from("every call of the selection") } else { json!({ "last": f.last }) },
        "patterns": patterns,
    }))
}

// --- arguments ----------------------------------------------------------------------------

/// A tool's arguments as the filter set every reader shares.
///
/// Spelled back into a query string and handed to the HTTP API's own parser, on purpose:
/// what an instant, a window or a provider may look like is decided in one place, and a
/// bad one is refused here with the words a bad `?since=` is refused with.
fn filters(tool: &Tool, arguments: &Map<String, Value>) -> Result<Filters> {
    let mut query = form_urlencoded::Serializer::new(String::new());
    for (key, value) in arguments {
        if !tool.filtered {
            bail!("{} takes no arguments, and was given `{key}`", tool.name);
        }
        if !FILTERS.iter().any(|(name, _)| name == key) {
            let known: Vec<&str> = FILTERS.iter().map(|(name, _)| *name).collect();
            bail!("{} has no argument `{key}`; it takes {}", tool.name, known.join(", "));
        }
        match value {
            // An argument sent as null is one not given.
            Value::Null => {}
            Value::Array(items) if key == "assistant_id" => {
                for item in items {
                    query.append_pair(key, &scalar(key, item)?);
                }
            }
            other => {
                query.append_pair(key, &scalar(key, other)?);
            }
        }
    }
    let f = Filters::from_query(&query.finish())?;
    for name in tool.required {
        if !arguments.get(*name).is_some_and(|v| !v.is_null()) {
            bail!("{} needs `{name}`", tool.name);
        }
    }
    Ok(f)
}

/// One argument value as the text the filter parser reads. Whether that text is a whole
/// number, an instant or a flag is the parser's to say; what is settled here is only that
/// a list or an object is not one value.
fn scalar(key: &str, value: &Value) -> Result<String> {
    match value {
        Value::String(s) => Ok(s.clone()),
        Value::Number(n) => Ok(n.to_string()),
        Value::Bool(b) => Ok(b.to_string()),
        _ => bail!("`{key}` must be a single value, not {value}"),
    }
}

/// The JSON Schema of one tool's arguments. Closed, so a client can see before it calls
/// that a misspelt key will be refused rather than ignored.
fn input_schema(tool: &Tool) -> Value {
    let mut properties = Map::new();
    if tool.filtered {
        for (key, schema) in FILTERS {
            let schema: Value = serde_json::from_str(schema).expect("a filter schema is JSON");
            properties.insert(key.to_string(), schema);
        }
    }
    json!({
        "type": "object",
        "properties": properties,
        "required": tool.required,
        "additionalProperties": false,
    })
}

fn describe(tool: &Tool) -> Value {
    json!({
        "name": tool.name,
        "title": tool.title,
        "description": tool.description,
        "inputSchema": input_schema(tool),
        // Hints, which a client is told not to trust; what makes them true is the
        // read-only connection, not this line.
        "annotations": {
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false,
        },
    })
}

// --- the protocol -------------------------------------------------------------------------

/// Run one tool against the database at `path`, opened for reading only and closed again
/// before the answer leaves: the server may have been started before there was a database,
/// and may outlive a migration.
fn call(path: &Path, tool: &Tool, arguments: &Map<String, Value>) -> Result<Value> {
    let f = filters(tool, arguments)?;
    let db = Db::open_read_only(path)?;
    if let Some(org) = f.org {
        // An org nobody has would otherwise answer "no calls", and be believed.
        if db.org_by_id(org)?.is_none() {
            bail!("there is no org with id {org}; list_orgs says which there are");
        }
    }
    (tool.run)(&db, f)
}

/// The answer to `tools/call`. A tool that could not do what was asked answers with
/// `isError`, where the model that asked can read why and try again; only a tool that
/// does not exist is a protocol error.
fn tools_call(path: &Path, params: &Value) -> Result<Value, (i64, String)> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or((INVALID_PARAMS, "tools/call needs a tool `name`".to_string()))?;
    let tool = TOOLS
        .iter()
        .find(|t| t.name == name)
        .ok_or((INVALID_PARAMS, format!("Unknown tool: {name}")))?;
    let none = Map::new();
    let arguments = match params.get("arguments") {
        None | Some(Value::Null) => &none,
        Some(Value::Object(map)) => map,
        Some(_) => return Err((INVALID_PARAMS, "`arguments` must be an object".to_string())),
    };
    Ok(match call(path, tool, arguments) {
        Ok(found) => json!({
            // The same answer twice: once as an object for a client that reads
            // structured results, once as text for one that does not.
            "content": [{ "type": "text", "text": found.to_string() }],
            "structuredContent": found,
            "isError": false,
        }),
        Err(e) => json!({
            "content": [{ "type": "text", "text": format!("{e:#}") }],
            "isError": true,
        }),
    })
}

fn initialize(params: &Value) -> Value {
    let asked = params.get("protocolVersion").and_then(Value::as_str);
    // The revision asked for when it is one spoken here, else this server's own; a
    // client that cannot speak that one disconnects, which is the protocol's rule.
    let version = asked
        .filter(|v| *v == PROTOCOL || ALSO_SPOKEN.contains(v))
        .unwrap_or(PROTOCOL);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": {} },
        "serverInfo": {
            "name": env!("CARGO_PKG_NAME"),
            "title": "graphify (read-only)",
            "version": env!("CARGO_PKG_VERSION"),
        },
        "instructions": INSTRUCTIONS,
    })
}

fn failure(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message.into() } })
}

/// The answer to one line from the client, or `None` when it is owed none: a
/// notification, or a response to a request this server never made.
pub fn answer(path: &Path, line: &str) -> Option<Value> {
    let message: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => return Some(failure(Value::Null, PARSE_ERROR, format!("not JSON: {e}"))),
    };
    let Some(object) = message.as_object() else {
        // Batches left the protocol in 2025-06-18; one message is one object.
        return Some(failure(Value::Null, INVALID_REQUEST, "a message is one JSON object"));
    };
    let Some(method) = object.get("method").and_then(Value::as_str) else {
        if object.contains_key("result") || object.contains_key("error") {
            return None;
        }
        let id = object.get("id").cloned().unwrap_or(Value::Null);
        return Some(failure(id, INVALID_REQUEST, "a request names a `method`"));
    };
    // No id is a notification, and a notification is never answered — not even one
    // naming a method nobody knows.
    let id = object.get("id").filter(|id| !id.is_null())?.clone();
    let null = Value::Null;
    let params = object.get("params").unwrap_or(&null);
    let result = match method {
        "initialize" => Ok(initialize(params)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": TOOLS.iter().map(describe).collect::<Vec<_>>() })),
        "tools/call" => tools_call(path, params),
        other => Err((METHOD_NOT_FOUND, format!("Method not found: {other}"))),
    };
    Some(match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, text)) => failure(id, code, text),
    })
}

/// Serve until the client closes its end: one message in per line, at most one out.
///
/// Each answer is one line and is flushed as it is written — a client waits on it — and
/// nothing but answers is ever written to `output`.
pub fn serve(path: &Path, input: impl BufRead, mut output: impl Write) -> Result<()> {
    for line in input.lines() {
        let line = line.context("reading a message")?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = answer(path, &line) {
            // `to_string` on a `Value` never emits a raw newline, which is what keeps one
            // message on one line.
            writeln!(output, "{reply}").context("writing an answer")?;
            output.flush().context("writing an answer")?;
        }
    }
    Ok(())
}
