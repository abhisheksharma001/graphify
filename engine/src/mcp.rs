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

/// The longest message read, in bytes, not counting the newline that ends it (S-182).
///
/// A megabyte. The largest thing a client has to say here is a tool call with a dozen
/// filters, so nothing honest is near it; a line with no end used to be held in memory
/// for as long as it kept arriving.
pub const MAX_LINE: usize = 1 << 20;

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
    ("last", r#"{"type":"integer","minimum":1,"maximum":100000,"description":"Only the newest this-many calls of the selection."}"#),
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

fn pattern_counts(db: &Db, f: Filters) -> Result<Value> {
    let org = f.org.context("a pattern belongs to an org, so `org` is required")?;
    // The dashboard's reader pages the selection before it counts, because its count sits
    // beside a page of calls. Nobody is looking at a page here, so a count that quietly
    // stopped at the newest 200 calls would be a number about something else: with no
    // `last`, this asks the reader that takes the whole selection, by name.
    let whole = f.last.is_none();
    let counts = queries::pattern_counts_whole(db, &f)?;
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

/// Run a tool, turning a panic inside it into an error its caller can read (S-182).
///
/// Nothing a client can send is known to cause one: the three values that did are refused
/// where they are parsed. This is for the next one. A tool that panicked used to take the
/// server with it, and every later call went unanswered until the client started another.
/// The database handle a tool reads through is opened inside the call and dropped as the
/// panic unwinds, so nothing half-done is left for the next call to find.
fn guarded(run: impl FnOnce() -> Result<Value>) -> Result<Value> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
        Ok(result) => result,
        Err(_) => bail!(
            "this tool stopped on an internal error and gave no answer; the server is \
             still running, and the error is on its standard error"
        ),
    }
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
    Ok(match guarded(|| call(path, tool, arguments)) {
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

/// One line of input.
enum Line {
    /// The input ended, and nothing came before the end.
    End,
    /// A line, without the newline that ended it.
    Bytes(Vec<u8>),
    /// A line longer than [`MAX_LINE`]. It was read past, and none of it was kept.
    TooLong,
}

/// Read up to the next newline, keeping at most [`MAX_LINE`] bytes of what is before it.
///
/// `BufRead::lines` does two things this server cannot afford. It grows the line without
/// limit for as long as no newline arrives. And it returns an error for a line that is
/// not UTF-8, which ended the server for every message after it; here the bytes are
/// handed back as they are and the caller decides what they mean.
fn read_line(input: &mut impl BufRead) -> std::io::Result<Line> {
    let mut line = Vec::new();
    let mut too_long = false;
    let mut any = false;
    loop {
        let buffered = match input.fill_buf() {
            Ok(buffered) => buffered,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if buffered.is_empty() {
            // The end of the input. What came before it with no newline is still a line.
            return Ok(match (any, too_long) {
                (false, _) => Line::End,
                (true, true) => Line::TooLong,
                (true, false) => Line::Bytes(line),
            });
        }
        any = true;
        let (taken, ended) = match buffered.iter().position(|b| *b == b'\n') {
            Some(at) => (at + 1, true),
            None => (buffered.len(), false),
        };
        let text = &buffered[..taken - usize::from(ended)];
        if !too_long {
            if line.len() + text.len() > MAX_LINE {
                too_long = true;
                // Given back now, not when the line finally ends.
                line = Vec::new();
            } else {
                line.extend_from_slice(text);
            }
        }
        input.consume(taken);
        if ended {
            return Ok(if too_long { Line::TooLong } else { Line::Bytes(line) });
        }
    }
}

/// Serve until the client closes its end: one message in per line, at most one out.
///
/// Each answer is one line and is flushed as it is written — a client waits on it — and
/// nothing but answers is ever written to `output`.
///
/// No line ends the server (S-182). One that is too long or is not UTF-8 is answered the
/// way JSON-RPC answers anything it cannot parse — `-32700`, with no id, there being none
/// to read — and the next line is read. Only the input itself failing does.
pub fn serve(path: &Path, mut input: impl BufRead, mut output: impl Write) -> Result<()> {
    loop {
        let reply = match read_line(&mut input).context("reading a message")? {
            Line::End => return Ok(()),
            Line::TooLong => Some(failure(
                Value::Null,
                PARSE_ERROR,
                format!(
                    "a message is one line of at most {MAX_LINE} bytes; this one was \
                     longer and was not read"
                ),
            )),
            Line::Bytes(bytes) => match std::str::from_utf8(&bytes) {
                Err(_) => Some(failure(
                    Value::Null,
                    PARSE_ERROR,
                    "a message is JSON in UTF-8, and this line is not UTF-8",
                )),
                Ok(line) if line.trim().is_empty() => None,
                Ok(line) => answer(path, line),
            },
        };
        if let Some(reply) = reply {
            // `to_string` on a `Value` never emits a raw newline, which is what keeps one
            // message on one line.
            writeln!(output, "{reply}").context("writing an answer")?;
            output.flush().context("writing an answer")?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No input is known to make a tool panic, so the guard is tried on one that is made
    /// to: it is an error the caller can read, and the call after it is served.
    #[test]
    fn a_tool_that_panics_is_an_error_and_not_the_end_of_the_server() {
        let quiet = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let stopped = guarded(|| panic!("a tool went wrong"));
        std::panic::set_hook(quiet);

        assert!(stopped.unwrap_err().to_string().contains("still running"));
        assert_eq!(guarded(|| Ok(json!({ "orgs": [] }))).unwrap(), json!({ "orgs": [] }));
        assert!(guarded(|| bail!("no org with id 404")).unwrap_err().to_string().contains("404"));
    }
}
