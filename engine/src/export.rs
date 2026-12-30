//! `graphify export --org NAME`: an org's calls as call records, v1, one per line (S-136).
//!
//! The mirror of `import`, held to it: every line this writes is checked with
//! `import::record` before any line is written, so an export is a file the import
//! accepts, or it is an error and no file at all.
//!
//! The same rules run the other way:
//! - **Absent is NULL.** A column that is NULL is a key that is not written. No `null`,
//!   no 0, no "".
//! - **Nothing that record v1 cannot say is approximated.** Where a stored value has no
//!   key — the component latencies, `slim` — or no legal spelling in one, it is left out
//!   and the report counts it. A lossy export that says nothing is a NULL the reader
//!   believes was never there.
//! - **Latency is the list that was received, or nothing** (S-139). The format's one
//!   latency key is the per-turn list. A call stored with that list gets it back exactly;
//!   a call stored with only a summary gets no list made up from the summary.
//! - **Retention.** A call older than the org keeps is not exported, whether or not the
//!   purge has run yet: D-5 says it is gone. Nor is a call whose `created_at` is not a
//!   date the database can read (S-180): nobody can say it is inside the window, the next
//!   purge removes it, and one such row is not a reason to refuse every other call.
//!
//! No request, no model, no key: this file reads `calls` and `tool_calls` and nothing
//! else, and writes to the writer it is handed.

use crate::db::Db;
use crate::import;
use crate::sync::MAX_KEEP_DAYS;
use anyhow::{bail, Context, Result};
use rusqlite::{params, Row};
use serde_json::{json, Map, Number, Value};
use std::fmt;
use std::io::Write;

/// The format every line declares.
pub const SCHEMA: &str = "graphify.call/v1";

#[derive(Clone, Copy)]
enum Col {
    Text,
    Real,
    Whole,
    Flag,
}

/// The record keys that are one column each: the key, the column it is read from, and
/// what it holds. The one place this file names a column, and the one row where key and
/// column differ is the platform's own fee, whose column S-105 renames.
const COLUMNS: [(&str, &str, Col); 28] = [
    ("id", "id", Col::Text),
    ("created_at", "created_at", Col::Text),
    ("started_at", "started_at", Col::Text),
    ("ended_at", "ended_at", Col::Text),
    ("duration_s", "duration_s", Col::Real),
    ("assistant_id", "assistant_id", Col::Text),
    ("assistant_version", "assistant_version", Col::Text),
    ("phone_number_id", "phone_number_id", Col::Text),
    ("call_type", "call_type", Col::Text),
    ("status", "status", Col::Text),
    ("ended_reason", "ended_reason", Col::Text),
    ("ended_group", "ended_group", Col::Text),
    ("cost", "cost", Col::Real),
    ("cost_stt", "cost_stt", Col::Real),
    ("cost_llm", "cost_llm", Col::Real),
    ("cost_tts", "cost_tts", Col::Real),
    ("cost_platform", "cost_platform", Col::Real),
    ("cost_transport", "cost_transport", Col::Real),
    ("cost_analysis", "cost_analysis", Col::Real),
    ("cost_currency", "cost_currency", Col::Text),
    ("llm_prompt_tokens", "llm_prompt_tokens", Col::Whole),
    ("llm_completion_tokens", "llm_completion_tokens", Col::Whole),
    ("llm_cached_tokens", "llm_cached_tokens", Col::Whole),
    ("tts_characters", "tts_characters", Col::Whole),
    ("transferred", "transferred", Col::Flag),
    ("transfer_destination", "transfer_destination", Col::Text),
    ("success_eval", "success_eval", Col::Text),
    ("summary", "summary", Col::Text),
];

/// Read after `COLUMNS`, in this order: the three values that need a second look, then
/// whether the call has a tool count at all, then the per-turn list as it was received,
/// whether any of the latency summary is stored, and whether any component latency is.
const EXTRA: &str = "transcript, structured, recording_url, tool_calls IS NOT NULL, \
     turn_latencies_ms, \
     turns IS NOT NULL OR lat_turn_avg_ms IS NOT NULL OR lat_turn_p50_ms IS NOT NULL \
     OR lat_turn_p95_ms IS NOT NULL, \
     lat_model_avg_ms IS NOT NULL OR lat_voice_avg_ms IS NOT NULL \
     OR lat_transcriber_avg_ms IS NOT NULL OR lat_endpointing_avg_ms IS NOT NULL";

/// What one export wrote, and what it could not.
#[derive(Debug, Default, PartialEq)]
pub struct Report {
    pub org: String,
    pub exported: usize,
    /// Calls with a latency summary stored and no per-turn list that can be written: the
    /// list was never received (or never kept), and record v1 carries nothing else.
    pub latency: usize,
    /// Calls with a component latency stored (model, voice, transcriber, endpointing),
    /// which record v1 has no key for.
    pub components: usize,
    /// Calls whose stored `structured` is not a JSON object, which is all the key takes.
    pub structured: usize,
    /// Calls whose stored `recording_url` is not an http(s) URL.
    pub recording_url: usize,
    /// Calls older than the org keeps, not yet purged. Not exported.
    pub expired: usize,
    /// Calls with no `created_at`, which a record cannot be without. Not exported.
    pub undated: usize,
    /// Calls whose `created_at` is not a date the database can read (S-180): stored
    /// before that was refused, and removed by the next purge. Not exported.
    pub unreadable: usize,
    pub keep_days: i64,
}

/// What the calls query says about a row's age, in its last column. SQLite decides, in
/// one expression, so that the export and the purge cannot disagree about a date.
pub(crate) const AGE_SQL: &str = "CASE WHEN created_at IS NULL THEN 0 \
     WHEN julianday(created_at) IS NULL THEN 2 \
     WHEN julianday(created_at) < julianday('now', ?2) THEN 1 ELSE 0 END";

/// [`AGE_SQL`]'s three answers.
pub(crate) const PAST_RETENTION: i64 = 1;
pub(crate) const UNREADABLE: i64 = 2;

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = if self.exported == 1 { "" } else { "s" };
        write!(f, "org {}: exported {} call{s}", self.org, self.exported)?;
        let lines = [
            (self.latency, "latency on", if self.latency == 1 {
                "only its summary is stored: no per-turn list was received, and record v1 carries nothing else".to_string()
            } else {
                "only their summary is stored: no per-turn list was received, and record v1 carries nothing else".to_string()
            }),
            (self.components, "component latency on", "record v1 has no key for it".to_string()),
            (self.structured, "structured on", "it is not a JSON object".to_string()),
            (self.recording_url, "recording_url on", "it is not an http(s) URL".to_string()),
            (self.expired, "", format!("older than the {} days this org keeps", self.keep_days)),
            (self.undated, "", "no created_at, which a record needs".to_string()),
            (self.unreadable, "", format!(
                "created_at is not a date the database can read; the next sync or import removes {}",
                if self.unreadable == 1 { "it" } else { "them" }
            )),
        ];
        for (n, what, why) in lines {
            if n > 0 {
                let space = if what.is_empty() { "" } else { " " };
                write!(f, "\nnot exported: {what}{space}{n} call{} ({why})", if n == 1 { "" } else { "s" })?;
            }
        }
        Ok(())
    }
}

/// Write the org's calls to `out`, oldest first. Nothing is written unless every line is
/// one `import` would take.
pub fn run(db: &Db, org: &str, out: &mut impl Write) -> Result<Report> {
    let Some(row) = db.org_by_name(org)? else {
        bail!("no org named {org}");
    };
    let keep_days = row.keep_days.unwrap_or(MAX_KEEP_DAYS).min(MAX_KEEP_DAYS);
    let mut report = Report {
        org: row.name.clone(),
        keep_days,
        ..Report::default()
    };

    let columns: Vec<&str> = COLUMNS.iter().map(|(_, column, _)| *column).collect();
    let sql = format!(
        "SELECT {}, {EXTRA}, {AGE_SQL}
           FROM calls WHERE org_id = ?1 ORDER BY created_at, id",
        columns.join(", ")
    );
    let conn = db.conn();
    let mut calls = conn.prepare(&sql)?;
    let mut tools = conn.prepare(
        "SELECT name, seconds_from_start, failed, arguments, result_excerpt
           FROM tool_calls WHERE call_id = ?1 AND org_id = ?2 ORDER BY rowid",
    )?;

    let mut lines = Vec::new();
    let mut rows = calls.query(params![row.id, format!("-{keep_days} days")])?;
    while let Some(r) = rows.next()? {
        let n = COLUMNS.len();
        match r.get::<_, i64>(n + 7)? {
            PAST_RETENTION => {
                report.expired += 1;
                continue;
            }
            UNREADABLE => {
                report.unreadable += 1;
                continue;
            }
            _ => {}
        }
        let mut rec = Map::new();
        for (i, (key, _, col)) in COLUMNS.iter().enumerate() {
            if let Some(value) = read(r, i, *col)? {
                rec.insert(key.to_string(), value);
            }
        }
        let id = rec.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
        if !rec.contains_key("created_at") {
            report.undated += 1;
            continue;
        }
        rec.insert("schema".into(), SCHEMA.into());

        if let Some(transcript) = r.get::<_, Option<String>>(n)? {
            rec.insert("transcript".into(), transcript.into());
        }
        if let Some(text) = r.get::<_, Option<String>>(n + 1)? {
            // The key takes an object. A source may have stored a string or a list there,
            // and wrapping it in one would be a shape nobody sent.
            match serde_json::from_str::<Value>(&text) {
                Ok(v) if v.is_object() => {
                    rec.insert("structured".into(), v);
                }
                _ => report.structured += 1,
            }
        }
        if let Some(url) = r.get::<_, Option<String>>(n + 2)? {
            if url.starts_with("https://") || url.starts_with("http://") {
                rec.insert("recording_url".into(), url.into());
            } else {
                report.recording_url += 1;
            }
        }
        // A NULL count is "this source has no tool data" and stays unsaid. A count, even
        // of zero, is a list — an empty one is a statement, and it round-trips as one.
        if r.get::<_, bool>(n + 3)? {
            let list = tools
                .query_map(params![id, row.id], tool)?
                .collect::<rusqlite::Result<Vec<Value>>>()?;
            rec.insert("tool_calls".into(), Value::Array(list));
        }
        // The list that arrived, written back as it is stored: the same numbers in the
        // same order. Anything else in that column is not a list and is not passed on as
        // one; `import::record` below still checks that what it holds are numbers.
        let list = r
            .get::<_, Option<String>>(n + 4)?
            .map(|text| serde_json::from_str::<Value>(&text).ok().filter(Value::is_array));
        match list {
            Some(Some(ms)) => {
                rec.insert("turn_latencies_ms".into(), ms);
            }
            // A list is stored and cannot be read as one.
            Some(None) => report.latency += 1,
            // No list was received. A summary alone is not turned back into one.
            None if r.get::<_, bool>(n + 5)? => report.latency += 1,
            None => {}
        }
        if r.get::<_, bool>(n + 6)? {
            report.components += 1;
        }

        let value = Value::Object(rec);
        import::record(&value, 0)
            .with_context(|| format!("call {id:?} is stored in a way record v1 cannot hold; nothing was exported"))?;
        lines.push(value.to_string());
    }

    report.exported = lines.len();
    for line in &lines {
        writeln!(out, "{line}")?;
    }
    out.flush()?;
    Ok(report)
}

fn read(r: &Row, i: usize, col: Col) -> Result<Option<Value>> {
    Ok(match col {
        Col::Text => r.get::<_, Option<String>>(i)?.map(Value::String),
        Col::Real => match r.get::<_, Option<f64>>(i)? {
            Some(n) => Some(Value::Number(
                Number::from_f64(n).context("a stored number is not finite")?,
            )),
            None => None,
        },
        Col::Whole => r.get::<_, Option<i64>>(i)?.map(Value::from),
        Col::Flag => r.get::<_, Option<bool>>(i)?.map(Value::Bool),
    })
}

/// One `tool_calls` row as a record spells it. Shared with the regression set (S-172),
/// so a tool call reads the same in a call record and in a test case.
pub(crate) fn tool(r: &Row) -> rusqlite::Result<Value> {
    let mut call = Map::new();
    if let Some(name) = r.get::<_, Option<String>>(0)? {
        call.insert("name".into(), name.into());
    }
    if let Some(at) = r.get::<_, Option<f64>>(1)? {
        call.insert("seconds_from_start".into(), json!(at));
    }
    if let Some(failed) = r.get::<_, Option<bool>>(2)? {
        call.insert("failed".into(), failed.into());
    }
    if let Some(arguments) = r.get::<_, Option<String>>(3)? {
        call.insert("arguments".into(), arguments.into());
    }
    if let Some(result) = r.get::<_, Option<String>>(4)? {
        call.insert("result".into(), result.into());
    }
    Ok(Value::Object(call))
}
