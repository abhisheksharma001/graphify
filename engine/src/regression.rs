//! `graphify export --org NAME --pattern PATTERN`: the calls a pattern matched, as test
//! cases, one per line (S-172).
//!
//! A pattern is a failure somebody put into words; the calls it matched are that failure
//! happening. A simulator that replays callers against an agent wants exactly those: what
//! the caller said, in order, and what the agent did about it. This writes them as a file
//! and does nothing else with them.
//!
//! - **A file; nothing is sent.** No request, no model, no key. This reads `patterns`,
//!   `pattern_matches`, `calls` and `tool_calls`, and writes to the writer it is handed.
//!   It writes nothing to the database, so it does not re-run the rule either: the set is
//!   the matches as they were last counted (`graphify apply`, or the last sync).
//! - **The set stays with its org.** The pattern is looked up inside the org that was
//!   named, a match is read only with that org's calls, and every line says which org and
//!   which pattern it is from. A case is not a call record — it declares its own schema —
//!   so `graphify import` refuses the file: a regression set cannot be re-read as
//!   another org's calls.
//! - **Retention applies on the way out, and out loud.** A matched call older than the org
//!   keeps is not written, whether or not the purge has run yet, and the report names it.
//!   Every line carries `keep_until`, the instant its call ages out of the org, so the
//!   file itself says when each case should be gone. It cannot delete itself.
//! - **Absent is NULL.** What a call did not report is a key the line does not have.
//!
//! The format is graphify's own (`graphify.case/v1`): no simulator's vocabulary is in it.

use crate::db::Db;
use crate::export;
use crate::sync::MAX_KEEP_DAYS;
use crate::timeline::{self, Role, ToolRow};
use anyhow::{bail, Result};
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use rusqlite::params;
use serde_json::{json, Map, Value};
use std::fmt;
use std::io::Write;

/// The format every line declares.
pub const SCHEMA: &str = "graphify.case/v1";

/// How many aged-out call ids the report spells out before it counts the rest.
const NAMED: usize = 10;

/// What one export wrote, and what it did not.
#[derive(Debug, Default, PartialEq)]
pub struct Report {
    pub org: String,
    pub pattern: String,
    pub exported: usize,
    /// Cases written with no `turns`: the call reported nothing that was said.
    pub silent: usize,
    /// Matched calls older than the org keeps, not yet purged. Not exported; by id.
    pub aged_out: Vec<String>,
    /// Matches whose call is no longer stored in this org at all.
    pub gone: usize,
    /// Matched calls with no `created_at`: no way to say when they age out. Not exported.
    pub undated: usize,
    /// Matched calls whose `created_at` is not a date the database can read (S-180):
    /// stored before that was refused, and removed by the next purge. Not exported.
    pub unreadable: usize,
    pub keep_days: i64,
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = |n: usize| if n == 1 { "" } else { "s" };
        write!(
            f,
            "org {}, pattern {}: exported {} case{}",
            self.org,
            self.pattern,
            self.exported,
            s(self.exported)
        )?;
        if self.silent > 0 {
            write!(
                f,
                "\n{} case{} without turns (no transcript was reported for the call)",
                self.silent,
                s(self.silent)
            )?;
        }
        let n = self.aged_out.len();
        if n > 0 {
            let named: Vec<&str> = self.aged_out.iter().take(NAMED).map(String::as_str).collect();
            let more = match n.saturating_sub(NAMED) {
                0 => String::new(),
                rest => format!(" and {rest} more"),
            };
            write!(
                f,
                "\nnot exported: {n} matched call{} (older than the {} days this org keeps): {}{more}",
                s(n),
                self.keep_days,
                named.join(", ")
            )?;
        }
        if self.gone > 0 {
            write!(
                f,
                "\nnot exported: {} matched call{} (no longer stored)",
                self.gone,
                s(self.gone)
            )?;
        }
        if self.undated > 0 {
            write!(
                f,
                "\nnot exported: {} matched call{} (no created_at, so no date it ages out on)",
                self.undated,
                s(self.undated)
            )?;
        }
        if self.unreadable > 0 {
            write!(
                f,
                "\nnot exported: {} matched call{} (created_at is not a date the database can \
                 read; the next sync or import removes {})",
                self.unreadable,
                s(self.unreadable),
                if self.unreadable == 1 { "it" } else { "them" }
            )?;
        }
        Ok(())
    }
}

/// The org's pattern a person meant: its name, or `#12` for the one with that id.
///
/// Looked up inside the org and nowhere else. A pattern of another org under the same
/// name or id is not found, which is the answer: it is not this org's to export.
fn find(db: &Db, org_id: i64, org: &str, wanted: &str) -> Result<crate::db::Pattern> {
    let all = db.list_patterns(org_id)?;
    let by_id = wanted.strip_prefix('#').and_then(|n| n.parse::<i64>().ok());
    let mut found: Vec<crate::db::Pattern> = all
        .into_iter()
        .filter(|p| match by_id {
            Some(id) => p.id == id,
            None => p.name.as_deref() == Some(wanted),
        })
        .collect();
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => bail!("org {org} has no pattern {wanted:?}"),
        _ => bail!(
            "org {org} has {} patterns named {wanted:?}; name one by id: {}",
            found.len(),
            found.iter().map(|p| format!("#{}", p.id)).collect::<Vec<_>>().join(", ")
        ),
    }
}

/// Write the calls `pattern` matched in `org` to `out`, oldest first.
pub fn run(db: &Db, org: &str, pattern: &str, out: &mut impl Write) -> Result<Report> {
    let Some(row) = db.org_by_name(org)? else {
        bail!("no org named {org}");
    };
    let pattern = find(db, row.id, &row.name, pattern)?;
    let keep_days = row.keep_days.unwrap_or(MAX_KEEP_DAYS).min(MAX_KEEP_DAYS);
    let label = pattern.name.clone().unwrap_or_else(|| format!("#{}", pattern.id));
    let mut report = Report {
        org: row.name.clone(),
        pattern: label,
        keep_days,
        ..Report::default()
    };

    let mut about = Map::new();
    about.insert("id".into(), pattern.id.into());
    if let Some(name) = &pattern.name {
        about.insert("name".into(), name.as_str().into());
    }
    if let Some(criterion) = &pattern.criterion {
        about.insert("criterion".into(), criterion.as_str().into());
    }

    let conn = db.conn();
    // The org is in every join: a match row is read only beside a call of the org that
    // was named, so nothing another org holds can come out under this one's name.
    report.gone = conn.query_row(
        "SELECT count(DISTINCT m.call_id) FROM pattern_matches m
          WHERE m.pattern_id = ?1
            AND NOT EXISTS (SELECT 1 FROM calls c WHERE c.org_id = ?2 AND c.id = m.call_id
                                                    AND m.org_id = c.org_id)",
        params![pattern.id, row.id],
        |r| r.get::<_, i64>(0),
    )? as usize;

    let mut calls = conn.prepare(
        "SELECT c.id, c.created_at, c.assistant_id, c.assistant_version, c.ended_reason,
                c.ended_group, c.transferred, c.duration_s, c.transcript, c.slim,
                c.tool_calls IS NOT NULL,
                CASE WHEN c.created_at IS NULL THEN 0
                     WHEN julianday(c.created_at) IS NULL THEN 2
                     WHEN julianday(c.created_at) < julianday('now', ?3) THEN 1 ELSE 0 END
           FROM calls c
          WHERE c.org_id = ?2
            AND EXISTS (SELECT 1 FROM pattern_matches m
                         WHERE m.pattern_id = ?1 AND m.org_id = c.org_id AND m.call_id = c.id)
          ORDER BY c.created_at, c.id",
    )?;
    let mut sources = conn.prepare(
        "SELECT DISTINCT source FROM pattern_matches
          WHERE pattern_id = ?1 AND org_id = ?2 AND call_id = ?3 AND source IS NOT NULL
          ORDER BY source",
    )?;
    let mut tools = conn.prepare(
        "SELECT name, seconds_from_start, failed, arguments, result_excerpt
           FROM tool_calls WHERE call_id = ?1 AND org_id = ?2 ORDER BY rowid",
    )?;

    let mut lines = Vec::new();
    let mut rows = calls.query(params![pattern.id, row.id, format!("-{keep_days} days")])?;
    while let Some(r) = rows.next()? {
        let id: String = r.get(0)?;
        let Some(created_at) = r.get::<_, Option<String>>(1)? else {
            report.undated += 1;
            continue;
        };
        match r.get::<_, i64>(11)? {
            export::PAST_RETENTION => {
                report.aged_out.push(id);
                continue;
            }
            // A date the database cannot read is one retention cannot age (S-180). The
            // purge removes the call; until it has run, the call is not a case.
            export::UNREADABLE => {
                report.unreadable += 1;
                continue;
            }
            _ => {}
        }
        // A date this build cannot read is a date nobody can age: treated as no date at all.
        let Ok(created) = DateTime::parse_from_rfc3339(&created_at) else {
            report.undated += 1;
            continue;
        };
        let keep_until = (created.with_timezone(&Utc) + Duration::days(keep_days))
            .to_rfc3339_opts(SecondsFormat::Millis, true);

        let mut case = Map::new();
        case.insert("schema".into(), SCHEMA.into());
        case.insert("org".into(), row.name.as_str().into());
        case.insert("pattern".into(), Value::Object(about.clone()));
        case.insert("call_id".into(), id.as_str().into());
        case.insert("created_at".into(), created_at.into());
        case.insert("keep_until".into(), keep_until.into());
        let by = sources
            .query_map(params![pattern.id, row.id, id], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        case.insert("matched_by".into(), json!(by));
        for (key, i) in [("assistant_id", 2), ("assistant_version", 3)] {
            if let Some(text) = r.get::<_, Option<String>>(i)? {
                case.insert(key.into(), text.into());
            }
        }

        // What the simulator's caller says, and what the agent said back. The stored
        // timeline when there is one, so a line keeps the time it was said at; otherwise
        // the transcript's turns, which carry none.
        let transcript: Option<String> = r.get(8)?;
        let slim: Option<String> = r.get(9)?;
        let events = timeline::stored(slim.as_deref())
            .unwrap_or_else(|| timeline::from_columns(transcript.as_deref(), &[] as &[ToolRow<'_>]));
        let turns: Vec<Value> = events
            .iter()
            .filter_map(|e| {
                let role = match e.role {
                    Role::User => "user",
                    Role::Agent => "agent",
                    Role::System => "system",
                    Role::ToolCall | Role::ToolResult => return None,
                };
                let text = e.text.as_deref().filter(|t| !t.trim().is_empty())?;
                let mut turn = Map::new();
                turn.insert("role".into(), role.into());
                turn.insert("text".into(), text.into());
                if let Some(at) = e.at_s {
                    turn.insert("at_s".into(), json!(at));
                }
                Some(Value::Object(turn))
            })
            .collect();
        if turns.is_empty() {
            report.silent += 1;
        } else {
            case.insert("turns".into(), Value::Array(turns));
        }

        // The same three-way split a call record keeps: no key is "this source has no
        // tool data", `[]` is "it made none".
        if r.get::<_, bool>(10)? {
            let list = tools
                .query_map(params![id, row.id], export::tool)?
                .collect::<rusqlite::Result<Vec<Value>>>()?;
            case.insert("tool_calls".into(), Value::Array(list));
        }

        // How the call went, for whoever writes the assertion. Observed, not expected:
        // these calls are in the set because something about them was worth catching.
        let mut observed = Map::new();
        for (key, i) in [("ended_reason", 4), ("ended_group", 5)] {
            if let Some(text) = r.get::<_, Option<String>>(i)? {
                observed.insert(key.into(), text.into());
            }
        }
        if let Some(transferred) = r.get::<_, Option<bool>>(6)? {
            observed.insert("transferred".into(), transferred.into());
        }
        if let Some(duration) = r.get::<_, Option<f64>>(7)? {
            observed.insert("duration_s".into(), json!(duration));
        }
        if !observed.is_empty() {
            case.insert("observed".into(), Value::Object(observed));
        }

        lines.push(Value::Object(case).to_string());
    }

    report.exported = lines.len();
    for line in &lines {
        writeln!(out, "{line}")?;
    }
    out.flush()?;
    Ok(report)
}
