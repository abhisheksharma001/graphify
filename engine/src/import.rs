//! `graphify import`: calls from a file, for anybody whose calls are not behind a
//! connector — a framework with no call log, a platform nobody has written a source for,
//! an export from last week.
//!
//! The file holds **call records, v1**: one JSON object per call, as a JSON array or as
//! JSON Lines. The keys are the normalised column names (`docs/spec.md`, S-102), so this
//! file knows no platform's vocabulary and has nothing to translate.
//!
//! Three rules, all of them the same rule as everywhere else:
//! - **Strict.** A key nobody named is an error, not a thing quietly dropped: a
//!   `total_cost` that vanished would be a NULL the sender believes is a number.
//! - **All or nothing.** Every record is checked before any is written.
//! - **Absent is NULL.** No key is given a default. Not 0, not false, not "".

use crate::db::{Call, Db, Org, Purged, ToolCall};
use crate::jobs;
use crate::rules;
use crate::source::{self, Record, Speaker, ENDED_GROUPS};
use crate::sources::{self, file};
use crate::sync::{self, MAX_KEEP_DAYS};
use crate::{clipped, shown};
use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Datelike, SecondsFormat, Timelike, Utc};
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::fmt;

/// Longest tool `result` kept on a row, the same length a pulled call's is cut to.
const RESULT_EXCERPT: usize = 500;

/// Every key a record may carry. Anything else is refused by name.
pub const KEYS: [&str; 35] = [
    "id",
    "created_at",
    "started_at",
    "ended_at",
    "duration_s",
    "assistant_id",
    "assistant_version",
    "phone_number_id",
    "call_type",
    "status",
    "ended_reason",
    "ended_group",
    "cost",
    "cost_stt",
    "cost_llm",
    "cost_tts",
    "cost_platform",
    "cost_transport",
    "cost_analysis",
    "cost_currency",
    "llm_prompt_tokens",
    "llm_completion_tokens",
    "llm_cached_tokens",
    "tts_characters",
    "transferred",
    "transfer_destination",
    "success_eval",
    "summary",
    "structured",
    "transcript",
    "turns",
    "turn_latencies_ms",
    "recording_url",
    "tool_calls",
    "schema",
];

/// What one import did.
#[derive(Debug)]
pub struct Report {
    pub org: String,
    pub imported: usize,
    pub total: i64,
    pub purged: usize,
    /// How many of `purged` went because their stored `created_at` is not a date the
    /// database can read (S-180): rows a build from before that rule left behind.
    pub purged_unreadable: usize,
    pub created: bool,
    /// Every pattern whose rule was re-run over the org afterwards. Free in every mode:
    /// this is the rule half only, and an import never starts a model.
    pub applied: Vec<rules::Applied>,
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.created {
            writeln!(f, "created org {} ({})", self.org, file::NAME)?;
        }
        write!(
            f,
            "org {}: imported {}, {} total, purged {}",
            self.org,
            self.imported,
            self.total,
            Purged { calls: self.purged, unreadable: self.purged_unreadable }
        )?;
        for row in &self.applied {
            write!(f, "\n{}: {} of {} calls", row.name, row.matched, row.of)?;
        }
        Ok(())
    }
}

/// Import `text` into the org called `org`. With `create`, an org that does not exist yet
/// is made as a `file` org; without it, a missing org is an error.
pub fn run(db: &mut Db, org: &str, text: &str, create: bool) -> Result<Report> {
    run_values(db, org, &parse(text)?, create)
}

/// Import records that are already JSON values: what [`run`] does once the file is read,
/// and where a file in another shape (S-130's CSV) joins the same path — the same checks,
/// the same all-or-nothing, the same retention — rather than growing one of its own.
///
/// Three parts, in this order, and each is public because the API runs the same three
/// with the database let go of in between (S-131): [`target`] decides whether the org can
/// take a file, [`check`] finds everything that can be wrong with the file and touches no
/// database, and [`land`] writes.
pub fn run_values(db: &mut Db, org: &str, values: &[Value], create: bool) -> Result<Report> {
    // Everything that can be wrong with the file is found before the database is written
    // to — and that includes the org `--create` would make, which is the last thing done
    // before the rows and not the first.
    target(db, org, create)?;
    let records = check(values)?;
    land(db, org, records, create)
}

/// The org a file is headed for: it must be a `file` org, or — with `create` — not exist
/// yet. Reads, and writes nothing: the org `create` allows is made by [`land`].
pub fn target(db: &Db, org: &str, create: bool) -> Result<Option<Org>> {
    let existing = db.org_by_name(org)?;
    if let Some(row) = &existing {
        let provider = sources::provider_of(row);
        if provider != file::NAME {
            bail!(
                "org {org} is a {provider} org and is filled by `graphify sync`; \
                 import into a {} org instead",
                file::NAME
            );
        }
    } else if !create {
        bail!("no org named {org}; pass --create to make it as a {} org", file::NAME);
    }
    Ok(existing)
}

/// Every record, checked and normalised, or the first thing wrong with the file. No
/// database: this is the slow part of an import, and it holds nothing while it runs.
pub fn check(values: &[Value]) -> Result<Vec<Record>> {
    let mut records = Vec::with_capacity(values.len());
    let mut seen = HashSet::new();
    // One reading of the clock for the whole file. `record` stays pure; the one check that
    // needs to know what time it is, is made here (S-138).
    let limit = sync::latest_allowed();
    for (n, value) in values.iter().enumerate() {
        let n = n + 1;
        // The org is stamped by `land`, once it is certain there is going to be one.
        let rec = record(value, 0).with_context(|| format!("record {n}"))?;
        // Retention removes what is older than the cutoff, so a call dated after now would
        // be kept for ever. A file is all or nothing, and this is one more way to be wrong.
        if sync::dated_ahead(rec.call.created_at.as_deref(), limit) {
            bail!(
                "record {n}: created_at is {}, which is more than {} in the future; \
                 a call dated after now would never age out",
                rec.call.created_at.as_deref().unwrap_or_default(),
                sync::skew_in_words()
            );
        }
        if !seen.insert(rec.call.id.clone()) {
            bail!("record {n}: id {} appears twice in this file", shown(&rec.call.id));
        }
        records.push(rec);
    }
    Ok(records)
}

/// Write records [`check`] has passed into the org, then do what every import does after:
/// retention, and the rules re-run. The org is looked up again here rather than handed
/// in, so what [`target`] said is still true at the moment of writing.
pub fn land(db: &mut Db, org: &str, mut records: Vec<Record>, create: bool) -> Result<Report> {
    // Asked of the database itself, before anything is written and before the org `create`
    // allows is made (S-180). `record` refuses every date known to be unreadable; this puts
    // the same question to the reader retention actually uses, so that a file stays all or
    // nothing even if the two ever disagree — `store` below would skip such a record after
    // writing the ones before it.
    for (n, rec) in records.iter().enumerate() {
        if let Some(at) = rec.call.created_at.as_deref() {
            if !sync::readable(db, at)? {
                bail!(
                    "record {}: created_at would be stored as {at}, which the database cannot \
                     read as a date; a call it cannot date would never age out",
                    n + 1
                );
            }
        }
    }
    let (row, created) = match target(db, org, create)? {
        Some(row) => (row, false),
        None => {
            let id = db.create_org_as(org, file::NAME)?;
            let row = db.org_by_id(id)?.context("the org just created is gone")?;
            (row, true)
        }
    };
    let keep_days = row.keep_days.unwrap_or(MAX_KEEP_DAYS);
    if keep_days > MAX_KEEP_DAYS {
        bail!("org {org} has keep_days = {keep_days}, above the {MAX_KEEP_DAYS}-day retention cap");
    }
    for rec in &mut records {
        rec.call.org_id = row.id;
    }

    let imported = records.len();
    // `store` applies the same two rules again, to every source. Nothing here can trip
    // them: the clock only moved forward since `check`, and every date was put to the
    // database above.
    let left = sync::store(db, records)?;
    if left.any() {
        bail!(
            "{} of the {imported} records were not stored: {} dated in the future, {} with \
             a created_at that cannot be read as a date",
            left.ahead + left.unreadable,
            left.ahead,
            left.unreadable
        );
    }
    let purged = db.purge_calls(row.id, keep_days, row.max_calls)?;
    db.purge_jobs(row.id, keep_days, jobs::RUNNING, jobs::WAITING)?;
    let applied = rules::apply_org(db, row.id)?;

    Ok(Report {
        org: row.name,
        imported,
        total: db.count_calls(row.id)?,
        purged: purged.calls,
        purged_unreadable: purged.unreadable,
        created,
        applied,
    })
}

/// What an import of these records would do, worked out and not done (S-131's dry run).
#[derive(Debug, PartialEq)]
pub struct Preview {
    pub org: String,
    /// Records in the file, all of which passed [`check`].
    pub records: usize,
    /// How many of them the org does not hold yet.
    pub new: usize,
    /// How many carry an id the org already holds, and would replace that call.
    pub replacing: usize,
    /// How many are older than the org keeps, and would be purged by the same import.
    /// Only the file's own records, by age: what `max_calls` would also remove depends
    /// on the rows as they stand after the write, and is not guessed at here.
    pub past_retention: usize,
    pub keep_days: i64,
}

impl fmt::Display for Preview {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "org {}: would import {} ({} new, {} replacing a stored call); {} older than the \
             {} days this org keeps would be purged at once\nnothing was written",
            self.org, self.records, self.new, self.replacing, self.past_retention, self.keep_days
        )
    }
}

/// [`land`] without the writing: reads the org and which ids it holds, and nothing else.
pub fn preview(db: &Db, org: &str, records: &[Record]) -> Result<Preview> {
    let row = target(db, org, false)?.context("the org is gone")?;
    let keep_days = row.keep_days.unwrap_or(MAX_KEEP_DAYS);
    if keep_days > MAX_KEEP_DAYS {
        bail!("org {org} has keep_days = {keep_days}, above the {MAX_KEEP_DAYS}-day retention cap");
    }
    let cutoff = Utc::now() - chrono::Duration::days(keep_days);
    let mut held = db.conn().prepare("SELECT 1 FROM calls WHERE org_id = ?1 AND id = ?2")?;
    let (mut replacing, mut past_retention) = (0, 0);
    for rec in records {
        if held.exists(rusqlite::params![row.id, rec.call.id])? {
            replacing += 1;
        }
        let old = rec
            .call
            .created_at
            .as_deref()
            .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
            .is_some_and(|at| at.with_timezone(&Utc) < cutoff);
        if old {
            past_retention += 1;
        }
    }
    Ok(Preview {
        org: row.name,
        records: records.len(),
        new: records.len() - replacing,
        replacing,
        past_retention,
        keep_days,
    })
}

/// The most call records one upload may hold (S-184): a JSON array's elements, a JSON
/// Lines file's lines, a CSV's rows. The same number as the most calls a reader will take
/// at once (`queries::MAX_LAST`). A file is read into memory record by record and every
/// record is checked before one is written, so without a limit a few megabytes of the
/// smallest possible records became hundreds of megabytes of them, inside a server.
///
/// The upload route's limit and not the command's: `graphify import` reads a file from
/// the disk of whoever ran it, through [`parse`] and `csv::records`, which count nothing.
pub const MAX_RECORDS: usize = 100_000;

/// What a file with more than `most` records is told. One sentence for the three shapes
/// a file comes in, said by whichever reader was counting.
pub fn too_many(most: usize) -> anyhow::Error {
    anyhow!(
        "the file holds more than {most} call records, the most an upload may hold; import \
         a bigger file with `graphify import`"
    )
}

/// The file as a list of JSON values: a JSON array, or one object per line.
pub fn parse(text: &str) -> Result<Vec<Value>> {
    parse_at_most(text, usize::MAX)
}

/// [`parse`], for a file that may hold at most `most` records (S-184). The count is made
/// as the records are read: the reading stops at the first one past the limit, and what
/// follows it is never looked at.
pub fn parse_at_most(text: &str, most: usize) -> Result<Vec<Value>> {
    let trimmed = text.trim_start();
    let values: Vec<Value> = if trimmed.starts_with('[') {
        let reader = AtMost { most, over: std::cell::Cell::new(false) };
        let mut json = serde_json::Deserializer::from_str(trimmed);
        // `end` is what `serde_json::from_str` does after the value: nothing but white
        // space may follow the array.
        let read = serde::de::DeserializeSeed::deserialize(&reader, &mut json)
            .and_then(|values| json.end().map(|()| values));
        if reader.over.get() {
            return Err(too_many(most));
        }
        read.context("the file starts with `[` but is not a JSON array")?
    } else {
        let mut out = Vec::new();
        for (n, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            if out.len() == most {
                return Err(too_many(most));
            }
            out.push(
                serde_json::from_str(line)
                    .with_context(|| format!("line {} is not a JSON object", n + 1))?,
            );
        }
        out
    };
    if values.is_empty() {
        bail!("the file holds no call records");
    }
    Ok(values)
}

/// A JSON array read one element at a time, and given up at the first element past
/// `most`. That element is stepped over and not built, so the largest thing this holds is
/// `most` records and never the file.
struct AtMost {
    most: usize,
    /// Set when the array turned out to be longer: the reader's own error is a sentence
    /// about JSON, and this is not a fault in the JSON.
    over: std::cell::Cell<bool>,
}

impl<'de> serde::de::DeserializeSeed<'de> for &AtMost {
    type Value = Vec<Value>;

    fn deserialize<D: serde::Deserializer<'de>>(self, from: D) -> Result<Vec<Value>, D::Error> {
        from.deserialize_seq(self)
    }
}

impl<'de> serde::de::Visitor<'de> for &AtMost {
    type Value = Vec<Value>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON array of call records")
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut array: A) -> Result<Vec<Value>, A::Error> {
        let mut out = Vec::new();
        loop {
            if out.len() == self.most {
                if array.next_element::<serde::de::IgnoredAny>()?.is_some() {
                    self.over.set(true);
                    return Err(serde::de::Error::custom("more records than the limit"));
                }
                return Ok(out);
            }
            match array.next_element::<Value>()? {
                Some(value) => out.push(value),
                None => return Ok(out),
            }
        }
    }
}

/// One record, checked and normalised. Pure: no database, no clock.
pub fn record(value: &Value, org_id: i64) -> Result<Record> {
    let Some(map) = value.as_object() else {
        bail!("is not a JSON object");
    };
    for key in map.keys() {
        if !KEYS.contains(&key.as_str()) {
            bail!("has a key this format does not know: {}", shown(key));
        }
    }
    let r = Reader(map);

    if let Some(schema) = r.text("schema")? {
        if schema != "graphify.call/v1" {
            bail!("schema is {}; this build reads graphify.call/v1", shown(&schema));
        }
    }
    let id = r.text("id")?.filter(|s| !s.trim().is_empty()).context("has no id")?;
    // Required, unlike everything below it: a call with no date never ages, and retention
    // (D-5) is not something a file gets to opt out of by leaving a key off.
    let created_at = r.instant("created_at")?.context("has no created_at")?;
    let started_at = r.instant("started_at")?;
    let ended_at = r.instant("ended_at")?;

    let ended_reason = r.text("ended_reason")?;
    let ended_group = match r.text("ended_group")? {
        Some(g) if ENDED_GROUPS.contains(&g.as_str()) => Some(g),
        Some(g) => {
            bail!("ended_group is {}; it must be one of {}", shown(&g), ENDED_GROUPS.join(", "))
        }
        // A reason nobody mapped is `other`, as it is for a pulled call. No reason at all
        // is no group at all.
        None => ended_reason.as_ref().map(|_| "other".to_string()),
    };

    let transcript = match (r.text("transcript")?, r.turns()?) {
        (Some(_), Some(_)) => bail!("has both transcript and turns; send one"),
        (text, None) => text.map(|t| source::transcript(&t, written_speaker)),
        (None, turns) => turns,
    };

    let recording_url = r.text("recording_url")?;
    if let Some(url) = &recording_url {
        // A URL and nothing else. Audio is never stored, and a `data:` URI is audio.
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            bail!("recording_url must be an http(s) URL; audio itself is never imported");
        }
    }

    let tools = r.tool_calls()?;
    let mut turn_ms = r.numbers("turn_latencies_ms")?;
    // The list as it arrived, before it is sorted for the percentiles: the order, and a
    // whole number still written as one (S-139). It is what an export writes back, so it
    // is kept only when a list was sent and is never made from the summary below.
    let turn_latencies_ms = turn_ms.as_ref().and(r.get("turn_latencies_ms")).map(Value::to_string);
    if let Some(ms) = turn_ms.as_mut() {
        ms.sort_by(f64::total_cmp);
    }

    let cost_currency = match r.text("cost_currency")? {
        Some(unit) if crate::source::is_unit(&unit) => Some(unit),
        Some(unit) => bail!(
            "cost_currency is {}; it must be an ISO 4217 code in capitals, like USD \
             or EUR, or the word credits",
            shown(&unit)
        ),
        None => None,
    };

    let mut call = Call {
        id,
        org_id,
        assistant_id: r.text("assistant_id")?,
        assistant_version: r.text("assistant_version")?,
        phone_number_id: r.text("phone_number_id")?,
        call_type: r.text("call_type")?,
        status: r.text("status")?,
        created_at: Some(created_at),
        duration_s: match r.number("duration_s")? {
            Some(d) => Some(d),
            None => seconds_between(started_at.as_deref(), ended_at.as_deref()),
        },
        started_at,
        ended_at,
        ended_reason,
        ended_group,

        cost: r.number("cost")?,
        cost_stt: r.number("cost_stt")?,
        cost_llm: r.number("cost_llm")?,
        cost_tts: r.number("cost_tts")?,
        cost_platform: r.number("cost_platform")?,
        cost_transport: r.number("cost_transport")?,
        cost_analysis: r.number("cost_analysis")?,
        llm_prompt_tokens: r.integer("llm_prompt_tokens")?,
        llm_completion_tokens: r.integer("llm_completion_tokens")?,
        llm_cached_tokens: r.integer("llm_cached_tokens")?,
        tts_characters: r.integer("tts_characters")?,

        transferred: r.flag("transferred")?,
        transfer_destination: r.text("transfer_destination")?,
        tool_calls: tools.as_ref().map(|t| t.len() as i64),
        // How many failed is only known if the file said, for at least one of them,
        // whether it did. A list of tool calls with no `failed` on any is "not reported".
        tool_failures: tools.as_ref().and_then(|t| {
            (t.is_empty() || t.iter().any(|c| c.failed.is_some()))
                .then(|| t.iter().filter(|c| c.failed == Some(true)).count() as i64)
        }),
        turns: turn_ms.as_ref().map(|ms| ms.len() as i64),
        lat_turn_avg_ms: turn_ms
            .as_ref()
            .filter(|ms| !ms.is_empty())
            .map(|ms| ms.iter().sum::<f64>() / ms.len() as f64),
        lat_turn_p50_ms: turn_ms.as_ref().and_then(|ms| percentile(ms, 0.50)),
        lat_turn_p95_ms: turn_ms.as_ref().and_then(|ms| percentile(ms, 0.95)),

        success_eval: r.success_eval()?,
        summary: r.text("summary")?,
        structured: r.structured()?,
        // The timeline every source writes (S-110). A record is already the columns, so
        // this one is made from them. A record that said nothing of what happened has
        // no timeline, which is NULL and not an empty list.
        slim: (transcript.is_some() || tools.is_some()).then(|| {
            crate::timeline::slim(crate::timeline::from_columns(
                transcript.as_deref(),
                &tools
                    .iter()
                    .flatten()
                    .map(|t| crate::timeline::ToolRow {
                        name: t.name.as_deref(),
                        seconds_from_start: t.seconds_from_start,
                        failed: t.failed,
                        arguments: t.arguments.as_deref(),
                        result_excerpt: t.result_excerpt.as_deref(),
                    })
                    .collect::<Vec<_>>(),
            ))
        }),
        transcript,
        recording_url,
        turn_latencies_ms,
        cost_currency,
        ..Call::default()
    };
    // The one key with a meaning when it is absent. `cost` in a call record is US dollars
    // and always has been — that is the format, not a guess — so a record that gives an
    // amount and no unit is in the format's unit, and the row says so in words instead of
    // leaving a NULL for a reader to assume about. A record in anything else must say:
    // nothing here converts, and nothing downstream adds two units together.
    if call.cost_currency.is_none() && call.has_cost() {
        call.cost_currency = Some(crate::source::USD.to_string());
    }

    Ok(Record {
        call,
        tools: tools.unwrap_or_default(),
    })
}

/// One record's keys, read by type. A key that is absent and a key that is `null` are
/// the same thing: not reported.
struct Reader<'a>(&'a Map<String, Value>);

impl Reader<'_> {
    fn get(&self, key: &str) -> Option<&Value> {
        self.0.get(key).filter(|v| !v.is_null())
    }

    fn text(&self, key: &str) -> Result<Option<String>> {
        match self.get(key) {
            None => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.clone())),
            Some(other) => Err(wrong(key, "a string", other)),
        }
    }

    fn number(&self, key: &str) -> Result<Option<f64>> {
        match self.get(key) {
            None => Ok(None),
            Some(v) => v.as_f64().map(Some).ok_or_else(|| wrong(key, "a number", v)),
        }
    }

    fn integer(&self, key: &str) -> Result<Option<i64>> {
        match self.get(key) {
            None => Ok(None),
            Some(v) => v.as_i64().map(Some).ok_or_else(|| wrong(key, "a whole number", v)),
        }
    }

    fn flag(&self, key: &str) -> Result<Option<bool>> {
        match self.get(key) {
            None => Ok(None),
            Some(v) => v.as_bool().map(Some).ok_or_else(|| wrong(key, "true or false", v)),
        }
    }

    /// An RFC 3339 instant, rewritten as UTC to the millisecond. Every stored instant has
    /// that one width, which is what lets retention and `since` compare them as text.
    ///
    /// Two instants RFC 3339 can spell are refused (S-180), because what would be written
    /// for them cannot be read again:
    /// - **One whose year leaves 0000–9999 once it is written in UTC.**
    ///   `9999-12-31T23:59:59-23:59` is year 10000 in UTC and is written `+10000-…`, which
    ///   this build's own parser refuses and SQLite reads as no date at all. On any key:
    ///   an export checks every line it writes with this parser, so one such `started_at`
    ///   stopped the whole org's export.
    /// - **For `created_at`, a leap second.** `…T23:59:60Z` is a second SQLite's dates do
    ///   not have. Retention is `julianday(created_at)`, so a call created on one could
    ///   never age out. `started_at` and `ended_at` are not what retention reads, and a
    ///   sixtieth second there is kept as it was sent.
    ///
    /// `sync::store` asks SQLite itself about every `created_at`, whatever the source;
    /// this is where a file is told which record and why.
    fn instant(&self, key: &str) -> Result<Option<String>> {
        let Some(text) = self.text(key)? else {
            return Ok(None);
        };
        let at = DateTime::parse_from_rfc3339(&text)
            .map_err(|_| anyhow!("{key} is {}, which is not an RFC 3339 instant", shown(&text)))?
            .with_timezone(&Utc);
        if !(0..=9999).contains(&at.year()) {
            bail!(
                "{key} is {}, which is year {} in UTC; a stored instant has a year \
                 from 0000 to 9999",
                shown(&text),
                at.year()
            );
        }
        // How chrono holds a sixtieth second: the fifty-ninth, with a second's worth of
        // nanoseconds on top.
        if key == "created_at" && at.nanosecond() >= 1_000_000_000 {
            bail!(
                "created_at is {}, a leap second (:60), which the database cannot \
                 read as a date; a call it cannot date would never age out",
                shown(&text)
            );
        }
        Ok(Some(at.to_rfc3339_opts(SecondsFormat::Millis, true)))
    }

    fn numbers(&self, key: &str) -> Result<Option<Vec<f64>>> {
        let Some(v) = self.get(key) else {
            return Ok(None);
        };
        let list = v.as_array().ok_or_else(|| wrong(key, "a list of numbers", v))?;
        list.iter()
            .map(|n| n.as_f64().ok_or_else(|| wrong(key, "a list of numbers", n)))
            .collect::<Result<Vec<f64>>>()
            .map(Some)
    }

    /// `"true"` / `"false"` as text, which is what the column has always held; a JSON
    /// boolean is accepted and written the same way.
    fn success_eval(&self) -> Result<Option<String>> {
        match self.get("success_eval") {
            None => Ok(None),
            Some(Value::Bool(b)) => Ok(Some(b.to_string())),
            Some(Value::String(s)) => Ok(Some(s.clone())),
            Some(other) => Err(wrong("success_eval", "a string or true/false", other)),
        }
    }

    fn structured(&self) -> Result<Option<String>> {
        match self.get("structured") {
            None => Ok(None),
            Some(v) if v.is_object() => Ok(Some(v.to_string())),
            Some(other) => Err(wrong("structured", "an object", other)),
        }
    }

    /// `turns` as the one transcript string the rule engine reads: `User: …` / `AI: …`.
    fn turns(&self) -> Result<Option<String>> {
        let Some(v) = self.get("turns") else {
            return Ok(None);
        };
        let list = v.as_array().ok_or_else(|| wrong("turns", "a list", v))?;
        let mut lines = Vec::with_capacity(list.len());
        for (i, turn) in list.iter().enumerate() {
            let at = format!("turns[{i}]");
            let map = turn.as_object().ok_or_else(|| wrong(&at, "an object", turn))?;
            for key in map.keys() {
                if key != "role" && key != "text" {
                    bail!("{at} has a key this format does not know: {}", shown(key));
                }
            }
            let speaker = match map.get("role").and_then(Value::as_str) {
                Some("user") => Speaker::User,
                Some("agent") => Speaker::Agent,
                Some("system") => Speaker::System,
                Some(other) => {
                    bail!("{at}.role is {}; it must be user, agent or system", shown(other))
                }
                None => bail!("{at}.role must be user, agent or system"),
            };
            let Some(text) = map.get("text").and_then(Value::as_str) else {
                bail!("{at}.text must be a string");
            };
            lines.push(source::line(speaker, text));
        }
        Ok(Some(lines.join("\n")))
    }

    fn tool_calls(&self) -> Result<Option<Vec<ToolCall>>> {
        let Some(v) = self.get("tool_calls") else {
            return Ok(None);
        };
        let list = v.as_array().ok_or_else(|| wrong("tool_calls", "a list", v))?;
        let mut out = Vec::with_capacity(list.len());
        for (i, call) in list.iter().enumerate() {
            let at = format!("tool_calls[{i}]");
            let map = call.as_object().ok_or_else(|| wrong(&at, "an object", call))?;
            const TOOL_KEYS: [&str; 5] =
                ["name", "seconds_from_start", "failed", "arguments", "result"];
            for key in map.keys() {
                if !TOOL_KEYS.contains(&key.as_str()) {
                    bail!("{at} has a key this format does not know: {}", shown(key));
                }
            }
            let r = Reader(map);
            let ctx = |e: anyhow::Error| anyhow!("{at}.{e}");
            out.push(ToolCall {
                name: r.text("name").map_err(ctx)?,
                seconds_from_start: r.number("seconds_from_start").map_err(ctx)?,
                failed: r.flag("failed").map_err(ctx)?,
                // Arguments are text on the row. An object is written as its JSON.
                arguments: match r.get("arguments") {
                    None => None,
                    Some(Value::String(s)) => Some(s.clone()),
                    Some(other) => Some(other.to_string()),
                },
                result_excerpt: r.text("result").map_err(ctx)?.map(|s| excerpt(&s)),
            });
        }
        Ok(Some(out))
    }
}

/// What a file's `transcript` text may put before a colon, in any case, and who that is
/// (S-154). A file is written by hand or by somebody's script, so the usual words for
/// each side are accepted here — and only here: the row that is stored says `User`, `AI`
/// or `System`, and the rule engine reads nothing else. `turns` needs none of this; its
/// roles are the format's own three.
fn written_speaker(head: &str) -> Option<Speaker> {
    match head.to_ascii_lowercase().as_str() {
        "user" | "human" => Some(Speaker::User),
        "ai" | "agent" | "bot" | "assistant" => Some(Speaker::Agent),
        "system" => Some(Speaker::System),
        _ => None,
    }
}

/// The value is said back as the JSON it was, and no more of it than any other value a
/// refusal quotes (S-184).
fn wrong(key: &str, wanted: &str, got: &Value) -> anyhow::Error {
    anyhow!("{key} must be {wanted}, and is {}", clipped(&got.to_string()))
}

fn excerpt(s: &str) -> String {
    match s.char_indices().nth(RESULT_EXCERPT) {
        Some((cut, _)) => s[..cut].to_string(),
        None => s.to_string(),
    }
}

/// Nearest-rank, the same definition a pulled call's percentiles use.
fn percentile(sorted: &[f64], p: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let rank = (p * sorted.len() as f64).ceil().max(1.0) as usize;
    sorted.get(rank - 1).copied()
}

fn seconds_between(from: Option<&str>, to: Option<&str>) -> Option<f64> {
    let from = DateTime::parse_from_rfc3339(from?).ok()?;
    let to = DateTime::parse_from_rfc3339(to?).ok()?;
    Some((to - from).num_milliseconds() as f64 / 1000.0)
}
