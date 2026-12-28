//! Every read the API makes, and the filter set they all share. No ORM: plain SQL, one
//! statement per helper, exactly as `db.rs` does it.
//!
//! Two rules run through this file. A missing number stays missing — a bucket with no
//! priced call reports a NULL cost, never a zero, because 0 and "we don't know" are
//! different answers to "what did this hour cost". And an unknown filter key is an error,
//! not a shrug: a typo in `assistant_id` that silently returned the whole org would be a
//! wrong chart nobody could spot.

use crate::db::Db;
use crate::latency;
use crate::source::USD;
use crate::sources;
use crate::timeline;
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Datelike, Duration, TimeZone, Timelike, Utc};
use rusqlite::types::Value as Sql;
use rusqlite::{params_from_iter, Row};
use serde::Serialize;
use std::collections::BTreeMap;

/// How many calls `/api/calls` returns when the caller names no `last`. A page, not the
/// whole retention window: the list is something a person scrolls.
pub const DEFAULT_CALL_LIMIT: usize = 200;

/// The most calls `last` may select (S-182).
///
/// `last` is how many of the newest calls to take, and it becomes a `LIMIT`. It was read
/// as a `usize` and cast to SQLite's `i64`, so 18446744073709551615 arrived as -1 — which
/// is SQLite for "no limit". A count somebody sends has a ceiling; "every call of the
/// selection" is a different question, asked by leaving `last` out where a reader allows.
///
/// Held twice: the parser refuses a larger one in words, and [`page`] is what a filter
/// built in code goes through.
pub const MAX_LAST: usize = 100_000;

/// The longest `window`: a century (S-182). Nothing stored is older than retention allows,
/// so this refuses no honest question. What it refuses is a number large enough to carry
/// "now minus the window" off the calendar, which used to be a panic.
const MAX_WINDOW: Duration = Duration::days(36_525);

/// Longest span that still gets hourly buckets. Above it the chart would be unreadable
/// and the query pointlessly wide.
const HOURLY_MAX: Duration = Duration::days(2);

/// The most buckets one chart may have. A decade of daily buckets fits under it and the
/// widest hourly axis `HOURLY_MAX` allows is fifty, so no honest request comes near it.
///
/// It is a memory ceiling before it is a legibility one. The axis is built a `Bucket` at a
/// time before anything is drawn, so the width of the range asked for *is* the size of the
/// allocation: without this, `?window=1h&until=` fifty years out answers 200 after building
/// 438,002 buckets at two gigabytes, and the engine is the one process serving the API, the
/// UI and the sync.
const MAX_BUCKETS: i64 = 5_000;

/// The filters every endpoint accepts. All optional: with none of them set the answer is
/// the whole database, which is the honest default for a single-tenant local dashboard.
#[derive(Debug, Default, PartialEq)]
pub struct Filters {
    pub org: Option<i64>,
    /// Only the calls of orgs on this source (S-140). The word is what an org's `provider`
    /// holds; one this build does not know is refused when the query is read, because a
    /// typo that matched no org would answer "no calls" and be believed.
    pub provider: Option<String>,
    /// Repeatable. Several ids mean "any of these", not "all of these".
    pub assistant_ids: Vec<String>,
    pub since: Option<String>,
    pub until: Option<String>,
    pub window: Option<String>,
    pub last: Option<usize>,
    pub ended_group: Option<String>,
    pub call_id: Option<String>,
    pub tool_failed: Option<bool>,
    pub transferred: Option<bool>,
    /// One saved pattern's matches. Not a column on `calls` like the rest of these, and
    /// not applied where they are — see `selection`.
    pub pattern: Option<i64>,
}

impl Filters {
    /// Parse a raw query string. Unknown keys are rejected rather than ignored.
    pub fn from_query(query: &str) -> Result<Self> {
        let mut f = Filters::default();
        for (k, v) in form_urlencoded::parse(query.as_bytes()) {
            let v = v.trim().to_string();
            if v.is_empty() {
                // `?org=` is how a browser sends "no choice made". Treat it as absent
                // rather than as an org named the empty string.
                continue;
            }
            match k.as_ref() {
                "org" => f.org = Some(v.parse().context("org must be an org id")?),
                "provider" => {
                    if !sources::PROVIDERS.contains(&v.as_str()) {
                        bail!(
                            "unknown provider {v}; this build knows {}",
                            sources::PROVIDERS.join(", ")
                        );
                    }
                    f.provider = Some(v);
                }
                "assistant_id" => f.assistant_ids.push(v),
                "since" => f.since = Some(instant(&v)?),
                "until" => f.until = Some(instant(&v)?),
                "window" => f.window = Some(v),
                "last" => f.last = Some(count(&v)?),
                "ended_group" => f.ended_group = Some(v),
                "call_id" => f.call_id = Some(v),
                "tool_failed" => f.tool_failed = Some(flag(&v)?),
                "transferred" => f.transferred = Some(flag(&v)?),
                "pattern" => f.pattern = Some(v.parse().context("pattern must be a pattern id")?),
                other => bail!("unknown filter {other}"),
            }
        }
        // Parsed here so a bad window is a 400 on the filter, not a surprise mid-query.
        // The bucket ceiling is not checked here: every endpoint shares this parser and
        // only `stats` builds an axis, so a wide range on `/api/calls` is a fine question.
        f.span()?;
        Ok(f)
    }

    /// The axis this request asks for. Whether its buckets are hourly and where it ends are
    /// known from the request alone; where it starts is only known when the request named a
    /// lower bound, and otherwise the oldest call supplies it, which `bucketed` is where to
    /// find out.
    ///
    /// One place, because the step and the length have to come out of the same interval.
    /// They did not: `hourly` was taken from `span`, which is the `window` when there is
    /// one and does not look at `until` at all, while the axis ran from the floor to
    /// `until` — so `?window=1h&until=` a year out meant "the last hour" to the bucket size
    /// and "a year" to the axis, and answered with 9,602 hourly buckets.
    fn asked(&self, now: DateTime<Utc>) -> Result<Axis> {
        let start = self.floor(now)?.as_deref().and_then(parse_instant);
        let end = self.until.as_deref().and_then(parse_instant).unwrap_or(now);
        let span = match self.span()? {
            Some(d) => Some(d),
            None => start.map(|s| end - s),
        };
        Ok(Axis {
            hourly: span.is_some_and(|d| d <= HOURLY_MAX),
            start,
            end,
        })
    }

    /// The window as a duration, if one was given.
    fn span(&self) -> Result<Option<Duration>> {
        self.window.as_deref().map(parse_window).transpose()
    }

    /// The lower bound actually applied: an explicit `since` if there is one, else the
    /// start of the window. Both may be set; the explicit instant is the more specific
    /// answer, so it wins.
    fn floor(&self, now: DateTime<Utc>) -> Result<Option<String>> {
        if self.since.is_some() {
            return Ok(self.since.clone());
        }
        let Some(span) = self.span()? else {
            return Ok(None);
        };
        // `now - span` panics when the answer is not a date. `parse_window` holds a window
        // to a century, so this is the second lock on that door and not the first.
        let start = now
            .checked_sub_signed(span)
            .context("that window starts before any date there is")?;
        Ok(Some(stamp(start)))
    }
}

/// `last`: a whole number of calls, at most [`MAX_LAST`].
fn count(v: &str) -> Result<usize> {
    let too_many = || {
        anyhow::anyhow!(
            "last may be at most {MAX_LAST}: it is how many of the newest calls to take, \
             not a way to ask for all of them"
        )
    };
    match v.parse::<usize>() {
        Ok(n) if n <= MAX_LAST => Ok(n),
        Ok(_) => Err(too_many()),
        // Digits that do not fit the type are still a number, and what is wrong with it
        // is its size.
        Err(_) if !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()) => Err(too_many()),
        Err(e) => Err(anyhow::Error::new(e).context("last must be a whole number")),
    }
}

/// `last` as the `LIMIT` it becomes: never more than [`MAX_LAST`], whoever built the
/// filter. A cast alone is not that — `usize::MAX as i64` is -1, and `LIMIT -1` is every
/// row there is.
fn page(last: usize) -> i64 {
    last.min(MAX_LAST) as i64
}

/// `1`, `true` and `yes` are true; `0`, `false` and `no` are false. Nothing else, so a
/// `tool_failed=maybe` fails loudly instead of quietly meaning false.
fn flag(v: &str) -> Result<bool> {
    match v.to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" => Ok(true),
        "0" | "false" | "no" => Ok(false),
        other => bail!("expected true or false, got {other}"),
    }
}

/// An instant, normalised to UTC.
///
/// Parsed for the same reason `window` is, and refused for the same reason an unknown key
/// is: `?since=not-a-date` reached SQL as text, where `'n'` sorts above `'2'`, so every row
/// failed `created_at >= ?` and the answer was a 200 saying the analyst had no calls.
///
/// Normalised because the comparison it feeds is chronological only while every stamp on
/// both sides is written the same way — the property `extract` relies on. Left as text,
/// `2026-09-07T00:00:00+02:00` filters two hours wrong; parsed, it is the instant it names.
fn instant(v: &str) -> Result<String> {
    let t = parse_instant(v).with_context(|| format!("{v} is not an RFC 3339 instant"))?;
    // Asked in UTC, because that is how it is written and compared. An instant just inside
    // year 9999 with an offset is year 10000 there, and `stamp` writes that with a sign:
    // text that sorts below every stored date — so "since year 10000" matched every call —
    // and that `parse_instant` cannot read back. S-180 refuses the same instants on their
    // way into the database.
    if !(0..=9999).contains(&t.year()) {
        bail!("{v} is year {} in UTC; an instant has a year from 0000 to 9999", t.year());
    }
    Ok(stamp(t))
}

/// A range too wide to draw. Its own type, and public, because of where it can be raised:
/// the ceiling is checked once at the filter, where a failure is plainly a 400, and once
/// more inside `bucketed` after the data has supplied a bound the request left open. The
/// second one is still the caller's mistake and still has to read as a 400 — an axis nobody
/// can chart is not the engine failing to read its own database. `server.rs` recovers it
/// from the error chain and says so; the same split `ask::Error` makes for the same reason.
#[derive(Debug)]
pub struct TooWide(pub String);

impl std::fmt::Display for TooWide {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for TooWide {}

/// The shape of a time axis: how big its buckets are, and the two instants it runs between.
struct Axis {
    hourly: bool,
    /// `None` when the request named no lower bound, in which case the data supplies one.
    start: Option<DateTime<Utc>>,
    end: DateTime<Utc>,
}

impl Axis {
    /// How many buckets this axis takes, both ends included. Arithmetic rather than a
    /// count, so the ceiling can be tested before a single bucket exists.
    fn width(&self, start: DateTime<Utc>) -> i64 {
        let step = if self.hourly {
            Duration::hours(1)
        } else {
            Duration::days(1)
        };
        let from = truncate_dt(start, self.hourly);
        let to = truncate_dt(self.end, self.hourly);
        (to - from).num_seconds() / step.num_seconds() + 1
    }

    /// Refuse a range too wide to draw, saying how wide it was and what the ceiling is.
    /// Called before the selection is read, so the refusal costs a subtraction. A request
    /// that named no lower bound is not refused here — there is nothing yet to measure —
    /// and is caught in `bucketed` once the data has supplied one.
    fn check(&self) -> Result<()> {
        let Some(start) = self.start else {
            return Ok(());
        };
        self.fits(start)
    }

    fn fits(&self, start: DateTime<Utc>) -> Result<()> {
        let n = self.width(start);
        if n > MAX_BUCKETS {
            let size = if self.hourly { "hourly" } else { "daily" };
            return Err(TooWide(format!(
                "that range is {n} {size} buckets wide and a chart may have                  {MAX_BUCKETS}; narrow it with since and until"
            ))
            .into());
        }
        Ok(())
    }
}

/// `5h`, `7d`, `36h`. A bare number is not accepted: the unit is the whole point.
///
/// Every way this can fail is an error and none is a panic (S-182). It used to cut the
/// last *byte* off as the unit, which is not a character boundary when the value ends in
/// `é`, and to build the duration with constructors that panic when the number is too
/// large to be one.
fn parse_window(w: &str) -> Result<Duration> {
    let (n, hours) = match (w.strip_suffix('h'), w.strip_suffix('d')) {
        (Some(n), _) => (n, true),
        (_, Some(n)) => (n, false),
        _ => bail!("window {w} must end in h or d"),
    };
    let n: i64 = n.parse().with_context(|| format!("bad window {w}"))?;
    if n <= 0 {
        bail!("window {w} must be positive");
    }
    let span = if hours {
        Duration::try_hours(n)
    } else {
        Duration::try_days(n)
    };
    match span {
        Some(span) if span <= MAX_WINDOW => Ok(span),
        _ => bail!(
            "window {w} is longer than a window may be, which is {} days",
            MAX_WINDOW.num_days()
        ),
    }
}

fn stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// The `WHERE` for the filter set, plus its parameters in order.
struct Cond {
    sql: String,
    params: Vec<Sql>,
}

fn conditions(f: &Filters, floor: Option<&str>) -> Cond {
    let mut parts: Vec<String> = Vec::new();
    let mut params: Vec<Sql> = Vec::new();

    if let Some(org) = f.org {
        parts.push("org_id = ?".into());
        params.push(Sql::Integer(org));
    }
    if let Some(provider) = &f.provider {
        // The org says which source it is on; a call does not. An org row that predates
        // the column meaning anything holds NULL, and means what `sources::provider_of`
        // says it means.
        parts.push("org_id IN (SELECT id FROM orgs WHERE coalesce(provider, ?) = ?)".into());
        params.push(Sql::Text(sources::DEFAULT.to_string()));
        params.push(Sql::Text(provider.clone()));
    }
    if !f.assistant_ids.is_empty() {
        let holes = vec!["?"; f.assistant_ids.len()].join(", ");
        parts.push(format!("assistant_id IN ({holes})"));
        params.extend(f.assistant_ids.iter().map(|s| Sql::Text(s.clone())));
    }
    // String comparison is chronological for the fixed-width UTC instants every source hands over,
    // the same property the sync cursor rests on.
    if let Some(since) = floor {
        parts.push("created_at >= ?".into());
        params.push(Sql::Text(since.to_string()));
    }
    if let Some(until) = &f.until {
        parts.push("created_at < ?".into());
        params.push(Sql::Text(until.clone()));
    }
    if let Some(group) = &f.ended_group {
        parts.push("ended_group = ?".into());
        params.push(Sql::Text(group.clone()));
    }
    if let Some(id) = &f.call_id {
        parts.push("id = ?".into());
        params.push(Sql::Text(id.clone()));
    }
    if let Some(failed) = f.tool_failed {
        // A call with no tool calls has NULL failures, which is neither "had one" nor
        // "had none" — leave it out of both answers rather than count it as zero.
        parts.push(if failed { "tool_failures > 0" } else { "tool_failures = 0" }.into());
    }
    if let Some(t) = f.transferred {
        parts.push("transferred = ?".into());
        params.push(Sql::Integer(i64::from(t)));
    }

    let sql = if parts.is_empty() {
        "1 = 1".to_string()
    } else {
        parts.join(" AND ")
    };
    Cond { sql, params }
}

/// The filtered call set, newest first, as a CTE the aggregates below select from.
/// `LIMIT -1` is SQLite for "no limit", so `last` and its absence take the same path.
///
/// A pattern is applied to the page, not inside it. `last` says how many of the newest
/// calls the whole screen is about, and a pattern's chart, the table under it and the count
/// beside its name have to be three answers about that one set of calls. Folding the
/// pattern into the `WHERE` would page the matches instead: 250 matched calls drawn from a
/// span the count next to them was never taken over.
fn selection(f: &Filters, floor: Option<&str>, limit: i64) -> (String, Vec<Sql>) {
    let cond = conditions(f, floor);
    let mut params = cond.params;
    params.push(Sql::Integer(limit));
    let matched = match f.pattern {
        Some(id) => {
            params.push(Sql::Integer(id));
            // The pair, not the id: a selection with no org filter spans orgs, and another
            // org's call with a matched call's id is not a match (S-104).
            " WHERE (org_id, id) IN
                    (SELECT org_id, call_id FROM pattern_matches WHERE pattern_id = ?)"
        }
        None => "",
    };
    let sql = format!(
        "WITH page AS (SELECT * FROM calls WHERE {} ORDER BY created_at DESC LIMIT ?),
              sel AS (SELECT * FROM page{matched})",
        cond.sql
    );
    (sql, params)
}

/// The whole filtered selection as the `sel` CTE and its parameters, for a reader in
/// another file that needs a sum this one does not take (`compare.rs`). The same floor and
/// the same "no `last` is no limit" that `stats_at` uses, so a figure taken over it at the
/// same `now` is about the calls `stats_at` counted.
pub(crate) fn selection_of(f: &Filters, now: DateTime<Utc>) -> Result<(String, Vec<Sql>)> {
    let floor = f.floor(now)?;
    Ok(selection(f, floor.as_deref(), f.last.map_or(-1, page)))
}

/// One row of `/api/calls`: enough for the table, without the transcript or the slim blob.
#[derive(Debug, Serialize)]
pub struct CallRow {
    pub id: String,
    pub org_id: Option<i64>,
    /// Which source the call's org is on (S-140). The org's fact, repeated on the row so a
    /// list that spans orgs can say where each call came from. NULL only for a row whose
    /// org is gone.
    pub provider: Option<String>,
    pub assistant_id: Option<String>,
    pub assistant_name: Option<String>,
    pub created_at: Option<String>,
    pub duration_s: Option<f64>,
    pub ended_reason: Option<String>,
    pub ended_group: Option<String>,
    pub cost: Option<f64>,
    /// The unit `cost` is in (S-144): an ISO 4217 code or `credits`. A row is one call,
    /// so its amount is shown as it was given, in its own unit, whatever that is.
    pub cost_currency: Option<String>,
    pub transferred: Option<bool>,
    pub tool_calls: Option<i64>,
    pub tool_failures: Option<i64>,
    pub turns: Option<i64>,
    pub lat_turn_p50_ms: Option<f64>,
    pub lat_turn_p95_ms: Option<f64>,
    pub success_eval: Option<String>,
    pub summary: Option<String>,
    /// Why a model said this call is one of the pattern's, in its own words. Only ever
    /// present when the request named a pattern, and NULL even then for a call the model
    /// never read — a rule can match thousands, and only the sample was ever labelled.
    ///
    /// Belongs to the pair and not to the call: the same call carries a different reason
    /// under a different pattern, so there is no such thing as "the evidence for c1".
    pub evidence: Option<String>,
}

const CALL_COLUMNS: &str = "sel.id, sel.org_id, sel.assistant_id, a.name, sel.created_at,
    sel.duration_s, sel.ended_reason, sel.ended_group, sel.cost, sel.transferred,
    sel.tool_calls, sel.tool_failures, sel.turns, sel.lat_turn_p50_ms, sel.lat_turn_p95_ms,
    sel.success_eval, sel.summary, sel.cost_currency";

/// The eighteen columns of `CALL_COLUMNS`, in order. `evidence` is not among them — it
/// is not a column of `calls` at all — so it is left empty here and filled in by the one
/// caller that selects it. Nor is `provider`, which is the org's: see `providers`.
fn call_row(r: &Row) -> rusqlite::Result<CallRow> {
    Ok(CallRow {
        id: r.get(0)?,
        org_id: r.get(1)?,
        provider: None,
        assistant_id: r.get(2)?,
        assistant_name: r.get(3)?,
        created_at: r.get(4)?,
        duration_s: r.get(5)?,
        ended_reason: r.get(6)?,
        ended_group: r.get(7)?,
        cost: r.get(8)?,
        cost_currency: r.get(17)?,
        transferred: r.get(9)?,
        tool_calls: r.get(10)?,
        tool_failures: r.get(11)?,
        turns: r.get(12)?,
        lat_turn_p50_ms: r.get(13)?,
        lat_turn_p95_ms: r.get(14)?,
        success_eval: r.get(15)?,
        summary: r.get(16)?,
        evidence: None,
    })
}

pub fn calls(db: &Db, f: &Filters) -> Result<Vec<CallRow>> {
    let floor = f.floor(Utc::now())?;
    let limit = page(f.last.unwrap_or(DEFAULT_CALL_LIMIT));
    let (cte, mut params) = selection(f, floor.as_deref(), limit);
    // The reason a model gave, joined in only when the request named the pattern it was
    // given for. Without one there is nothing to join on — a call can be labelled under
    // several patterns, and picking one of them arbitrarily would be inventing an answer.
    let evidence = match f.pattern {
        Some(id) => {
            params.push(Sql::Integer(id));
            "LEFT JOIN pattern_labels l
                    ON l.org_id = sel.org_id AND l.call_id = sel.id AND l.pattern_id = ?"
        }
        None => "",
    };
    let column = if f.pattern.is_some() { "l.evidence" } else { "NULL" };
    let sql = format!(
        "{cte} SELECT {CALL_COLUMNS}, {column} FROM sel
           LEFT JOIN assistants a ON a.org_id = sel.org_id AND a.id = sel.assistant_id
           {evidence}
          ORDER BY sel.created_at DESC"
    );
    let conn = db.conn();
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(params), |r| {
        Ok(CallRow { evidence: r.get(18)?, ..call_row(r)? })
    })?;
    let mut rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let by_org = providers(db)?;
    for row in &mut rows {
        row.provider = row.org_id.and_then(|org| by_org.get(&org).cloned());
    }
    Ok(rows)
}

/// Which source each org is on, by org id. Asked of the org rows through
/// `sources::provider_of`, so a row and `/api/orgs` cannot disagree about what a NULL in
/// that column means.
fn providers(db: &Db) -> Result<BTreeMap<i64, String>> {
    Ok(db
        .list_orgs()?
        .iter()
        .map(|org| (org.id, sources::provider_of(org).to_string()))
        .collect())
}

/// How many calls of this selection each pattern matched, by pattern id. A pattern with
/// nothing in this window is absent rather than zero — the caller knows which patterns it
/// asked about, and a row here means a count was taken.
///
/// One statement for every pattern rather than one request per pattern: the list beside the
/// chart is a list, and counts that arrive one at a time are a list that fills in.
///
/// `DISTINCT`, because a hybrid pattern can have matched the same call twice — once by its
/// rule and once by the model — and that is one call, not two.
pub fn pattern_counts(db: &Db, f: &Filters) -> Result<BTreeMap<i64, i64>> {
    counts_over(db, f, page(f.last.unwrap_or(DEFAULT_CALL_LIMIT)))
}

/// [`pattern_counts`] for a reader with no page of calls beside it (the MCP tool): with
/// no `last`, over every call of the selection and not its newest 200. Said by name, so
/// "the whole selection" is not a very large number passed in as `last`.
pub fn pattern_counts_whole(db: &Db, f: &Filters) -> Result<BTreeMap<i64, i64>> {
    counts_over(db, f, f.last.map_or(-1, page))
}

fn counts_over(db: &Db, f: &Filters, limit: i64) -> Result<BTreeMap<i64, i64>> {
    let floor = f.floor(Utc::now())?;
    let (cte, params) = selection(f, floor.as_deref(), limit);
    let sql = format!(
        "{cte} SELECT m.pattern_id, count(DISTINCT m.call_id)
           FROM pattern_matches m JOIN sel ON sel.org_id = m.org_id AND sel.id = m.call_id
          GROUP BY m.pattern_id"
    );
    let conn = db.conn();
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(params), |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<BTreeMap<_, _>>>()?)
}

/// One call of a selection that has something to read, and how long it is.
#[derive(Debug, Serialize)]
pub struct Sample {
    pub id: String,
    /// Characters of transcript. SQLite's `length()` counts characters on text, which is
    /// what the brain's `len()` counts too, so the two sides agree about the size of the
    /// same call without either of them sending the text to find out.
    pub chars: usize,
}

/// The selection's calls that have a transcript, shortest first.
///
/// Shortest first is the ask box's rule, and it is a trade made with its eyes open. It
/// fits the most calls it can under one token cap, which is what a question like "what do
/// people ask about" needs; it also makes the sample skewed in the one dimension people
/// most want to generalise along, which is why `ask.baml` tells the model how these were
/// picked. Ties break on id so the same selection always yields the same sample.
///
/// Over the same set the statistics describe — `last` pages the selection, not this — so
/// an answer's numbers and its quotes are about one set of calls.
pub fn transcripts(db: &Db, f: &Filters, limit: usize) -> Result<Vec<Sample>> {
    let floor = f.floor(Utc::now())?;
    let (cte, mut params) = selection(f, floor.as_deref(), f.last.map_or(-1, page));
    params.push(Sql::Integer(i64::try_from(limit).unwrap_or(i64::MAX)));
    let sql = format!(
        "{cte} SELECT id, length(transcript) FROM sel
          WHERE transcript IS NOT NULL AND trim(transcript) != ''
          ORDER BY length(transcript) ASC, id ASC LIMIT ?"
    );
    let conn = db.conn();
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(params), |r| {
        Ok(Sample {
            id: r.get(0)?,
            chars: r.get::<_, i64>(1)?.max(0) as usize,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// One tool invocation on a call, for the drawer.
#[derive(Debug, Serialize)]
pub struct ToolCallRow {
    pub name: Option<String>,
    pub seconds_from_start: Option<f64>,
    pub failed: Option<bool>,
    pub arguments: Option<String>,
    pub result_excerpt: Option<String>,
}

/// Everything the call drawer draws. `timeline` is what happened on the call, in order
/// and in graphify's own shape (S-110): the one stored in `slim` when the row has one,
/// and otherwise one made from the row's transcript and tool calls. The stored blob is
/// never passed through as it is.
#[derive(Debug, Serialize)]
pub struct CallDetail {
    #[serde(flatten)]
    pub row: CallRow,
    pub status: Option<String>,
    pub call_type: Option<String>,
    pub started_at: Option<String>,
    pub ended_at: Option<String>,
    pub transfer_destination: Option<String>,
    pub cost_stt: Option<f64>,
    pub cost_llm: Option<f64>,
    pub cost_tts: Option<f64>,
    pub cost_platform: Option<f64>,
    pub cost_transport: Option<f64>,
    pub cost_analysis: Option<f64>,
    pub lat_turn_avg_ms: Option<f64>,
    pub transcript: Option<String>,
    /// The URL only. D-3: audio is never downloaded or stored.
    pub recording_url: Option<String>,
    pub structured: Option<serde_json::Value>,
    pub timeline: Vec<timeline::Event>,
    /// What each turn waited on (S-173), from the per-turn column the call's source
    /// declares. `None` — `null` — when none was reported for this call; never `[]` for
    /// that, and never a number the source did not send.
    pub turn_latency: Option<Vec<latency::Turn>>,
    pub tool_call_rows: Vec<ToolCallRow>,
}

/// How many orgs hold a call with this id. More than one is possible since S-104, and is
/// why one call is named by its org as well.
pub fn orgs_holding(db: &Db, id: &str) -> Result<Vec<i64>> {
    let mut stmt = db
        .conn()
        .prepare("SELECT org_id FROM calls WHERE id = ?1 ORDER BY org_id")?;
    let rows = stmt.query_map([id], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// One org's call. The id alone does not name a call (S-104): two orgs may hold the same
/// one, and the answer to "call X" must never be the other org's.
pub fn call(db: &Db, org_id: i64, id: &str) -> Result<Option<CallDetail>> {
    let conn = db.conn();
    let found = conn
        .query_row(
            &format!(
                "SELECT {CALL_COLUMNS}, sel.status, sel.call_type, sel.started_at, sel.ended_at,
                        sel.transfer_destination, sel.cost_stt, sel.cost_llm, sel.cost_tts,
                        sel.cost_platform, sel.cost_transport, sel.cost_analysis,
                        sel.lat_turn_avg_ms, sel.transcript, sel.recording_url,
                        sel.structured, sel.slim, sel.turn_latencies_ms, sel.turn_latencies
                   FROM calls sel
                   LEFT JOIN assistants a ON a.org_id = sel.org_id AND a.id = sel.assistant_id
                  WHERE sel.org_id = ?1 AND sel.id = ?2"
            ),
            rusqlite::params![org_id, id],
            |r| {
                let slim: Option<String> = r.get(33)?;
                let per_turn: (Option<String>, Option<String>) = (r.get(34)?, r.get(35)?);
                Ok((slim, per_turn, CallDetail {
                    row: call_row(r)?,
                    status: r.get(18)?,
                    call_type: r.get(19)?,
                    started_at: r.get(20)?,
                    ended_at: r.get(21)?,
                    transfer_destination: r.get(22)?,
                    cost_stt: r.get(23)?,
                    cost_llm: r.get(24)?,
                    cost_tts: r.get(25)?,
                    cost_platform: r.get(26)?,
                    cost_transport: r.get(27)?,
                    cost_analysis: r.get(28)?,
                    lat_turn_avg_ms: r.get(29)?,
                    transcript: r.get(30)?,
                    recording_url: r.get(31)?,
                    structured: json_column(r.get::<_, Option<String>>(32)?),
                    timeline: Vec::new(),
                    turn_latency: None,
                    tool_call_rows: Vec::new(),
                }))
            },
        )
        .optional_row()?;

    let Some((slim, (list, own), mut detail)) = found else {
        return Ok(None);
    };
    detail.row.provider = providers(db)?.remove(&org_id);
    detail.turn_latency = latency::turns(
        detail.row.provider.as_deref().and_then(sources::kind),
        list.as_deref(),
        own.as_deref(),
    );
    let mut stmt = conn.prepare(
        "SELECT name, seconds_from_start, failed, arguments, result_excerpt
           FROM tool_calls WHERE org_id = ?1 AND call_id = ?2 ORDER BY seconds_from_start",
    )?;
    let rows = stmt.query_map(rusqlite::params![org_id, id], |r| {
        Ok(ToolCallRow {
            name: r.get(0)?,
            seconds_from_start: r.get(1)?,
            failed: r.get(2)?,
            arguments: r.get(3)?,
            result_excerpt: r.get(4)?,
        })
    })?;
    detail.tool_call_rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    // A row written before timelines were stored — or by anything that stored something
    // else in the column — is drawn from its own columns, not left blank.
    detail.timeline = timeline::stored(slim.as_deref()).unwrap_or_else(|| {
        let tools: Vec<timeline::ToolRow<'_>> = detail
            .tool_call_rows
            .iter()
            .map(|t| timeline::ToolRow {
                name: t.name.as_deref(),
                seconds_from_start: t.seconds_from_start,
                failed: t.failed,
                arguments: t.arguments.as_deref(),
                result_excerpt: t.result_excerpt.as_deref(),
            })
            .collect();
        timeline::from_columns(detail.transcript.as_deref(), &tools)
    });
    Ok(Some(detail))
}

/// A stored JSON column, parsed. Unparseable text is dropped rather than passed on as a
/// string: the field is typed JSON, and half-JSON in a typed field is worse than nothing.
fn json_column(raw: Option<String>) -> Option<serde_json::Value> {
    serde_json::from_str(&raw?).ok()
}

/// One assistant, as `/api/assistants` lists them. The system prompt is deliberately not
/// here: the list is a picker, and the prompts run to tens of kilobytes each.
#[derive(Debug, Serialize)]
pub struct AssistantRow {
    pub id: String,
    pub org_id: Option<i64>,
    pub name: Option<String>,
    pub version: Option<String>,
    pub model_provider: Option<String>,
    pub model: Option<String>,
    pub voice_provider: Option<String>,
    pub transcriber_provider: Option<String>,
    pub transcriber_model: Option<String>,
    pub prompt_sha256: Option<String>,
    pub first_message: Option<String>,
    pub tool_ids: Option<serde_json::Value>,
    pub structured_schema: Option<serde_json::Value>,
    pub fetched_at: Option<String>,
}

pub fn assistants(db: &Db, org: Option<i64>) -> Result<Vec<AssistantRow>> {
    let conn = db.conn();
    let mut stmt = conn.prepare(
        "SELECT id, org_id, name, version, model_provider, model, voice_provider,
                transcriber_provider, transcriber_model, prompt_sha256, first_message,
                tool_ids, structured_schema, fetched_at
           FROM assistants
          WHERE (?1 IS NULL OR org_id = ?1)
          ORDER BY name IS NULL, name, id",
    )?;
    let rows = stmt.query_map([org], |r| {
        Ok(AssistantRow {
            id: r.get(0)?,
            org_id: r.get(1)?,
            name: r.get(2)?,
            version: r.get(3)?,
            model_provider: r.get(4)?,
            model: r.get(5)?,
            voice_provider: r.get(6)?,
            transcriber_provider: r.get(7)?,
            transcriber_model: r.get(8)?,
            prompt_sha256: r.get(9)?,
            first_message: r.get(10)?,
            tool_ids: json_column(r.get::<_, Option<String>>(11)?),
            structured_schema: json_column(r.get::<_, Option<String>>(12)?),
            fetched_at: r.get(13)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// The numbers a bucket, an assistant, or the whole selection carries. Counts are counts,
/// so zero is a real answer; every money, duration and latency figure is nullable, so an
/// hour that priced nothing reports nothing.
#[derive(Debug, Default, Serialize)]
pub struct Totals {
    pub calls: i64,
    pub tool_failures: Option<i64>,
    pub transfers: Option<i64>,
    pub cost: Option<f64>,
    /// What the cost was spent on. A provider bills these separately and they add up to `cost`,
    /// so a chart can stack them under it. Each stays NULL on its own: a selection the provider
    /// priced but did not break down has a cost and no breakdown, which is not a breakdown
    /// of zeroes.
    pub cost_stt: Option<f64>,
    pub cost_llm: Option<f64>,
    pub cost_tts: Option<f64>,
    pub cost_platform: Option<f64>,
    pub cost_transport: Option<f64>,
    pub cost_analysis: Option<f64>,
    pub prompt_tokens: Option<i64>,
    pub completion_tokens: Option<i64>,
    pub cached_tokens: Option<i64>,
    /// Turn latency, and what it was spent waiting on. A source reports each of these as a
    /// per-call average, so these are averages of averages over the calls that carried
    /// one — never over every call, which would average a missing number in as a zero.
    pub latency_avg: Option<f64>,
    pub latency_model: Option<f64>,
    pub latency_voice: Option<f64>,
    pub latency_transcriber: Option<f64>,
    pub latency_endpointing: Option<f64>,
    pub duration_avg: Option<f64>,
    pub latency_p50: Option<f64>,
    pub latency_p95: Option<f64>,
}

#[derive(Debug, Serialize)]
pub struct Bucket {
    /// The instant the bucket starts, UTC.
    pub bucket: String,
    #[serde(flatten)]
    pub totals: Totals,
}

#[derive(Debug, Serialize)]
pub struct ByAssistant {
    pub assistant_id: Option<String>,
    pub name: Option<String>,
    #[serde(flatten)]
    pub totals: Totals,
}

#[derive(Debug, Serialize)]
pub struct Stats {
    pub by_ended_group: BTreeMap<String, i64>,
    pub by_ended_reason: BTreeMap<String, i64>,
    /// One entry per bucket across the whole span, including the empty ones: a gap in a
    /// line chart has to be drawn as a gap, not skipped over.
    pub per_bucket: Vec<Bucket>,
    /// Bucket size, `1h` or `1d`, so the chart can label its axis without guessing.
    pub bucket_size: String,
    pub tool_failures_by_name: BTreeMap<String, i64>,
    pub by_assistant: Vec<ByAssistant>,
    pub success_eval_counts: BTreeMap<String, i64>,
    /// Every top-level key of the `structured` column the selection carried, in name
    /// order — never in count order, so a filter that changes the numbers never reorders
    /// the charts drawn from them.
    pub structured_fields: Vec<StructuredField>,
    pub totals: Totals,
    /// What the selection cost in anything but US dollars, one entry per unit (S-144).
    /// None of it is in `totals`, in a bucket or in `by_assistant`: every cost figure
    /// above is a sum, and a sum has one unit. Empty when every priced call was in
    /// dollars, which is the ordinary case.
    pub cost_other: Vec<OtherCost>,
}

/// The cost of the calls priced in one unit that is not US dollars.
#[derive(Debug, Serialize)]
pub struct OtherCost {
    /// An ISO 4217 code or `credits`. `None` is a cost stored with no unit at all — a
    /// row some writer got wrong, since every source is held to naming one.
    pub currency: Option<String>,
    /// Calls priced in this unit.
    pub calls: i64,
    /// What they cost, in this unit: amounts in one unit may be added to each other.
    /// `None` for the unit-less ones, which cannot be — two of them need not be the same
    /// unit, and a sum of unknowns is not a figure.
    pub cost: Option<f64>,
}

/// The selection's costs that are not in US dollars, by unit, in unit order.
///
/// `IS NOT`, not `!=`: a NULL unit beside a cost is not dollars either, and `!=` would
/// drop it from this list while the dollar sums also left it out — a cost on no chart
/// and in no note.
pub(crate) fn other_costs(
    conn: &rusqlite::Connection,
    cte: &str,
    params: &[Sql],
) -> Result<Vec<OtherCost>> {
    let sql = format!(
        "{cte} SELECT cost_currency, count(*), sum(cost) FROM sel
          WHERE cost IS NOT NULL AND cost_currency IS NOT '{USD}'
          GROUP BY 1 ORDER BY 1"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(params.iter().cloned()), |r| {
        let currency: Option<String> = r.get(0)?;
        let cost: Option<f64> = r.get(2)?;
        Ok(OtherCost {
            cost: currency.as_ref().and(cost),
            calls: r.get(1)?,
            currency,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// One structured key, and the only chart it can honestly carry.
#[derive(Debug, Serialize)]
pub struct StructuredField {
    pub key: String,
    /// `number` when every value the key carried was one, `text` when they were all
    /// scalars, `other` when any of them was an object or a list. Classified over the
    /// whole selection rather than per value: one string among the numbers means the
    /// average would be over some of the calls, which is not the average of anything.
    pub kind: &'static str,
    /// Calls that carried a non-null value for this key.
    pub calls: i64,
    /// `text` only: value -> calls, the `VALUES_SHOWN` commonest, in name order.
    pub counts: BTreeMap<String, i64>,
    /// `text` only: what `counts` left out. NULL when it left out nothing.
    pub tail: Option<Tail>,
    /// `number` only: the average per bucket, on the same axis as `per_bucket`.
    pub per_bucket: Vec<NumberBucket>,
}

/// The values past the cap, summed here rather than dropped. The chart draws them as one
/// row, so a key with two hundred distinct values still adds up to the calls that carried
/// it.
#[derive(Debug, Serialize)]
pub struct Tail {
    pub values: i64,
    pub calls: i64,
}

/// One bucket of a numeric structured key.
#[derive(Debug, Serialize)]
pub struct NumberBucket {
    pub bucket: String,
    /// Averaged over the calls in this bucket that carried the key. NULL when none did,
    /// which the chart draws as a gap and not as a zero.
    pub avg: Option<f64>,
}

/// How many values a count chart shows before the rest is folded into one row. The fold
/// happens here, over every value, so the row is the true remainder — a chart folding its
/// own tail could only ever sum the values it was sent.
const VALUES_SHOWN: usize = 10;

/// Everything seen for one structured key while the rows are read, before it is known
/// what kind of key it is.
#[derive(Default)]
struct Values {
    calls: i64,
    /// Every scalar value as it will be shown. Thrown away if the key turns out numeric.
    counts: BTreeMap<String, i64>,
    /// Bucket stamp -> mean of the numbers in it.
    numbers: BTreeMap<String, Mean>,
    /// A value that was not a number, and a value that was not a scalar at all.
    non_number: bool,
    nested: bool,
}

impl Values {
    fn add(&mut self, v: &serde_json::Value, bucket: Option<&str>) {
        self.calls += 1;
        match v {
            serde_json::Value::Number(n) => {
                match n.as_f64() {
                    // A call with no `created_at` still counts, it just is not anywhere in
                    // particular — the same rule the time axis itself uses.
                    Some(f) => {
                        if let Some(b) = bucket {
                            self.numbers.entry(b.to_string()).or_default().add(Some(f));
                        }
                    }
                    None => self.non_number = true,
                }
                *self.counts.entry(n.to_string()).or_default() += 1;
            }
            serde_json::Value::String(s) => {
                self.non_number = true;
                *self.counts.entry(s.clone()).or_default() += 1;
            }
            serde_json::Value::Bool(b) => {
                self.non_number = true;
                *self.counts.entry(b.to_string()).or_default() += 1;
            }
            // An object or a list is neither a count nor a number. Saying so is better
            // than counting `[object Object]` eleven times.
            _ => self.nested = true,
        }
    }

    fn finish(self, key: String, axis: &[Bucket]) -> StructuredField {
        let kind = if self.nested {
            "other"
        } else if self.non_number {
            "text"
        } else {
            "number"
        };
        let per_bucket = if kind == "number" {
            axis.iter()
                .map(|b| NumberBucket {
                    bucket: b.bucket.clone(),
                    avg: self.numbers.get(&b.bucket).and_then(Mean::value),
                })
                .collect()
        } else {
            Vec::new()
        };
        let (counts, tail) = if kind == "text" {
            fold(self.counts)
        } else {
            (BTreeMap::new(), None)
        };
        StructuredField {
            key,
            kind,
            calls: self.calls,
            counts,
            tail,
            per_bucket,
        }
    }
}

/// The commonest `VALUES_SHOWN` values, and one row for everything else.
///
/// Folding at exactly one more than the cap: with eleven values there is nothing to gain
/// by hiding one of them behind the word "other".
fn fold(counts: BTreeMap<String, i64>) -> (BTreeMap<String, i64>, Option<Tail>) {
    if counts.len() <= VALUES_SHOWN + 1 {
        return (counts, None);
    }
    let mut sorted: Vec<(String, i64)> = counts.into_iter().collect();
    // Commonest first, ties by name, so the same selection always folds the same way.
    sorted.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let rest = sorted.split_off(VALUES_SHOWN);
    let tail = Tail {
        values: rest.len() as i64,
        calls: rest.iter().map(|(_, n)| n).sum(),
    };
    (sorted.into_iter().collect(), Some(tail))
}

/// The per-call numbers the buckets are built from, before they are bucketed.
struct Point {
    created_at: Option<String>,
    duration_s: Option<f64>,
    cost: Option<f64>,
    cost_stt: Option<f64>,
    cost_llm: Option<f64>,
    cost_tts: Option<f64>,
    cost_platform: Option<f64>,
    cost_transport: Option<f64>,
    cost_analysis: Option<f64>,
    prompt_tokens: Option<i64>,
    completion_tokens: Option<i64>,
    cached_tokens: Option<i64>,
    tool_failures: Option<i64>,
    transferred: Option<bool>,
    turn_avg: Option<f64>,
    model_avg: Option<f64>,
    voice_avg: Option<f64>,
    transcriber_avg: Option<f64>,
    endpointing_avg: Option<f64>,
    p50: Option<f64>,
    p95: Option<f64>,
}

pub fn stats(db: &Db, f: &Filters) -> Result<Stats> {
    stats_at(db, f, Utc::now())
}

/// [`stats`] as of a given instant. For a caller that asks several times and needs every
/// answer to be about the same window on the same axis (`compare.rs`): "the last day" is
/// measured back from `now`, and two readings of the clock either side of an hour are two
/// different axes.
pub(crate) fn stats_at(db: &Db, f: &Filters, now: DateTime<Utc>) -> Result<Stats> {
    let floor = f.floor(now)?;
    // Before the selection is read, because the answer to a range too wide to chart does
    // not depend on what is in it.
    let axis = f.asked(now)?;
    axis.check()?;
    let limit = f.last.map_or(-1, page);
    let (cte, params) = selection(f, floor.as_deref(), limit);
    let conn = db.conn();

    // `skip_null` says what a NULL in this column means. For `ended_group` it means the
    // call has not ended, which `ended_reason::group(None)` already calls "unknown", so it
    // gets a bucket. For `success_eval` it means no evaluation ran, which is not a verdict
    // and must not sit beside the real ones as if it were.
    let counts = |column: &str, skip_null: bool| -> Result<BTreeMap<String, i64>> {
        let key = if skip_null {
            column.to_string()
        } else {
            format!("coalesce({column}, 'unknown')")
        };
        let filter = if skip_null {
            format!("WHERE {column} IS NOT NULL")
        } else {
            String::new()
        };
        let sql = format!("{cte} SELECT {key}, count(*) FROM sel {filter} GROUP BY 1");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(params.clone()), |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<BTreeMap<_, _>>>()?)
    };

    let by_ended_group = counts("ended_group", false)?;
    let by_ended_reason = counts("ended_reason", false)?;
    let success_eval_counts = counts("success_eval", true)?;

    let tool_failures_by_name = {
        let sql = format!(
            "{cte} SELECT t.name, count(*)
               FROM tool_calls t JOIN sel ON t.org_id = sel.org_id AND t.call_id = sel.id
              WHERE t.failed = 1 AND t.name IS NOT NULL GROUP BY 1"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(params.clone()), |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?;
        rows.collect::<rusqlite::Result<BTreeMap<_, _>>>()?
    };

    let by_assistant = {
        let sql = format!(
            "{cte} SELECT sel.assistant_id, a.name, count(*), sum(sel.tool_failures),
                          sum(sel.transferred),
                          sum(CASE WHEN sel.cost_currency = '{USD}' THEN sel.cost END),
                          avg(sel.duration_s)
               FROM sel LEFT JOIN assistants a ON a.org_id = sel.org_id AND a.id = sel.assistant_id
              GROUP BY 1, 2 ORDER BY 3 DESC"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(params.clone()), |r| {
            Ok(ByAssistant {
                assistant_id: r.get(0)?,
                name: r.get(1)?,
                totals: Totals {
                    calls: r.get(2)?,
                    tool_failures: r.get(3)?,
                    transfers: r.get(4)?,
                    cost: r.get(5)?,
                    duration_avg: r.get(6)?,
                    // Percentiles do not come out of a GROUP BY, and the breakdowns are
                    // not asked for per assistant. They stay NULL, which the charts render
                    // as "—" rather than as a zero — so a chart that starts reading one
                    // will show that nothing measured it, not that it measured nothing.
                    ..Default::default()
                },
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };

    let points = {
        // Every cost a chart sums is a dollar cost (S-144). A call priced in anything
        // else reaches the sums as NULL — not priced *in dollars* — and is counted, in
        // its own unit, in `cost_other`.
        let usd = |column: &str| format!("CASE WHEN cost_currency = '{USD}' THEN {column} END");
        let (usd_cost, usd_stt, usd_llm, usd_tts) =
            (usd("cost"), usd("cost_stt"), usd("cost_llm"), usd("cost_tts"));
        let (usd_platform, usd_transport, usd_analysis) =
            (usd("cost_platform"), usd("cost_transport"), usd("cost_analysis"));
        let sql = format!(
            "{cte} SELECT created_at, duration_s, {usd_cost}, {usd_stt}, {usd_llm}, {usd_tts},
                          {usd_platform}, {usd_transport}, {usd_analysis}, llm_prompt_tokens,
                          llm_completion_tokens, llm_cached_tokens, tool_failures,
                          transferred, lat_turn_avg_ms, lat_model_avg_ms, lat_voice_avg_ms,
                          lat_transcriber_avg_ms, lat_endpointing_avg_ms,
                          lat_turn_p50_ms, lat_turn_p95_ms FROM sel"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(params.clone()), |r| {
            Ok(Point {
                created_at: r.get(0)?,
                duration_s: r.get(1)?,
                cost: r.get(2)?,
                cost_stt: r.get(3)?,
                cost_llm: r.get(4)?,
                cost_tts: r.get(5)?,
                cost_platform: r.get(6)?,
                cost_transport: r.get(7)?,
                cost_analysis: r.get(8)?,
                prompt_tokens: r.get(9)?,
                completion_tokens: r.get(10)?,
                cached_tokens: r.get(11)?,
                tool_failures: r.get(12)?,
                transferred: r.get(13)?,
                turn_avg: r.get(14)?,
                model_avg: r.get(15)?,
                voice_avg: r.get(16)?,
                transcriber_avg: r.get(17)?,
                endpointing_avg: r.get(18)?,
                p50: r.get(19)?,
                p95: r.get(20)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };

    // The span the caller asked for, however they asked. A `since` two hours back
    // deserves hourly buckets just as much as `window=2h` does.
    let hourly = axis.hourly;
    let per_bucket = bucketed(&points, &axis)?;
    let totals = totals(points.iter());

    // Read after the axis exists, so a numeric key's series is built on the same buckets
    // as everything else on the page rather than on an axis of its own.
    let structured_fields = {
        let sql =
            format!("{cte} SELECT created_at, structured FROM sel WHERE structured IS NOT NULL");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(params.clone()), |r| {
            Ok((r.get::<_, Option<String>>(0)?, r.get::<_, String>(1)?))
        })?;
        let mut seen: BTreeMap<String, Values> = BTreeMap::new();
        for row in rows {
            let (created_at, raw) = row?;
            let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(&raw)
            else {
                continue;
            };
            let bucket = created_at
                .as_deref()
                .and_then(parse_instant)
                .map(|t| truncate(t, hourly));
            // A key present but null is a key the assistant was asked for and did not
            // fill. That is not a column worth offering, so it does not count.
            for (k, v) in map.iter().filter(|(_, v)| !v.is_null()) {
                seen.entry(k.clone())
                    .or_default()
                    .add(v, bucket.as_deref());
            }
        }
        seen.into_iter()
            .map(|(key, v)| v.finish(key, &per_bucket))
            .collect()
    };

    let cost_other = other_costs(conn, &cte, &params)?;

    Ok(Stats {
        cost_other,
        by_ended_group,
        by_ended_reason,
        per_bucket,
        bucket_size: if hourly { "1h" } else { "1d" }.to_string(),
        tool_failures_by_name,
        by_assistant,
        success_eval_counts,
        structured_fields,
        totals,
    })
}

/// Sum a set of calls. A total stays NULL until some call contributes to it, so an hour
/// in which nothing was priced reports no cost rather than a cost of zero. `calls` is the
/// exception: it is a count, and none is a number.
fn totals<'a>(points: impl Iterator<Item = &'a Point>) -> Totals {
    let mut t = Totals::default();
    let (mut p50, mut p95) = (Vec::new(), Vec::new());
    let mut duration = Mean::default();
    let (mut turn, mut model, mut voice) = (Mean::default(), Mean::default(), Mean::default());
    let (mut transcriber, mut endpointing) = (Mean::default(), Mean::default());

    for p in points {
        t.calls += 1;
        add_i64(&mut t.tool_failures, p.tool_failures);
        add_i64(&mut t.transfers, p.transferred.map(i64::from));
        add_f64(&mut t.cost, p.cost);
        add_f64(&mut t.cost_stt, p.cost_stt);
        add_f64(&mut t.cost_llm, p.cost_llm);
        add_f64(&mut t.cost_tts, p.cost_tts);
        add_f64(&mut t.cost_platform, p.cost_platform);
        add_f64(&mut t.cost_transport, p.cost_transport);
        add_f64(&mut t.cost_analysis, p.cost_analysis);
        add_i64(&mut t.prompt_tokens, p.prompt_tokens);
        add_i64(&mut t.completion_tokens, p.completion_tokens);
        add_i64(&mut t.cached_tokens, p.cached_tokens);
        duration.add(p.duration_s);
        turn.add(p.turn_avg);
        model.add(p.model_avg);
        voice.add(p.voice_avg);
        transcriber.add(p.transcriber_avg);
        endpointing.add(p.endpointing_avg);
        if let Some(v) = p.p50 {
            p50.push(v);
        }
        if let Some(v) = p.p95 {
            p95.push(v);
        }
    }

    t.duration_avg = duration.value();
    t.latency_avg = turn.value();
    t.latency_model = model.value();
    t.latency_voice = voice.value();
    t.latency_transcriber = transcriber.value();
    t.latency_endpointing = endpointing.value();
    p50.sort_by(f64::total_cmp);
    p95.sort_by(f64::total_cmp);
    t.latency_p50 = percentile(&p50, 0.50);
    t.latency_p95 = percentile(&p95, 0.95);
    t
}

/// A running mean that reports nothing until something contributes to it. Averaged over
/// the calls that carried the number, never over every call: a call still running has no
/// duration, and a call with no model latency reported must not be averaged in as a
/// zero — that would drag every average towards a number nothing measured.
#[derive(Default)]
struct Mean {
    sum: f64,
    n: u32,
}

impl Mean {
    fn add(&mut self, v: Option<f64>) {
        if let Some(v) = v {
            self.sum += v;
            self.n += 1;
        }
    }

    fn value(&self) -> Option<f64> {
        (self.n > 0).then(|| self.sum / f64::from(self.n))
    }
}

fn add_i64(acc: &mut Option<i64>, v: Option<i64>) {
    if let Some(v) = v {
        *acc = Some(acc.unwrap_or(0) + v);
    }
}

fn add_f64(acc: &mut Option<f64>, v: Option<f64>) {
    if let Some(v) = v {
        *acc = Some(acc.unwrap_or(0.0) + v);
    }
}

/// Nearest-rank, the same rule `extract` uses for a call's own turns.
///
/// These are percentiles over per-call percentiles, not over raw turns: the raw turn
/// latencies live in each call's `turn_latencies` blob, and re-parsing every one of them
/// on every dashboard refresh would cost far more than the precision is worth.
fn percentile(sorted: &[f64], p: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let rank = (p * sorted.len() as f64).ceil().max(1.0) as usize;
    sorted.get(rank - 1).copied()
}

/// Group the points into buckets and fill the gaps between them.
fn bucketed(points: &[Point], axis: &Axis) -> Result<Vec<Bucket>> {
    let hourly = axis.hourly;
    let mut by_key: BTreeMap<String, Vec<&Point>> = BTreeMap::new();
    let mut earliest: Option<DateTime<Utc>> = None;

    for p in points {
        // A call with no `created_at` cannot be placed on a time axis. It still counts in
        // `totals`; it just is not anywhere in particular.
        let Some(t) = p.created_at.as_deref().and_then(parse_instant) else {
            continue;
        };
        earliest = Some(earliest.map_or(t, |e| e.min(t)));
        by_key.entry(truncate(t, hourly)).or_default().push(p);
    }

    let Some(observed_start) = earliest else {
        // Nothing datable in the selection. An axis with no instants on it is not a range
        // of empty buckets, it is no chart at all.
        return Ok(Vec::new());
    };
    // The requested range wins where it is known, so two charts drawn with the same
    // `window` share an axis even when one of them has no calls near its start. Where it is
    // not, the data draws its own start.
    //
    // The end is the request's alone. It used to be stretched to `observed_end` so that a
    // call dated after the range still had a bucket, and one call with a `created_at` in
    // the future — provider data, which `keep_days` never purges because it is not old —
    // then dragged the axis out to that instant on every request, including ones that named
    // no range at all. A call dated after the range is in the same position as a call with
    // no date: it counts in `totals` and it is not anywhere in particular.
    let start = axis.start.unwrap_or(observed_start).min(observed_start);

    // The ceiling again, over the axis actually built. `check` could only measure the range
    // the request named; this catches the rest — a request that named no lower bound, and a
    // stored stamp malformed enough that string comparison let it past the floor.
    axis.fits(start)?;

    let step = if hourly {
        Duration::hours(1)
    } else {
        Duration::days(1)
    };
    let mut out = Vec::new();
    let mut at = truncate_dt(start, hourly);
    let last = truncate_dt(axis.end, hourly);
    while at <= last {
        let key = stamp_bucket(at);
        let empty: Vec<&Point> = Vec::new();
        let group = by_key.get(&key).unwrap_or(&empty);
        out.push(Bucket {
            bucket: key,
            totals: totals(group.iter().copied()),
        });
        at += step;
    }
    Ok(out)
}

fn parse_instant(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

fn truncate(t: DateTime<Utc>, hourly: bool) -> String {
    stamp_bucket(truncate_dt(t, hourly))
}

fn truncate_dt(t: DateTime<Utc>, hourly: bool) -> DateTime<Utc> {
    let hour = if hourly { t.hour() } else { 0 };
    Utc.with_ymd_and_hms(t.year(), t.month(), t.day(), hour, 0, 0)
        .single()
        .unwrap_or(t)
}

fn stamp_bucket(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// `query_row` returns `Err(QueryReturnedNoRows)` for a missing row; the API wants that as
/// a 404, which is an `Ok(None)` here.
trait OptionalRow<T> {
    fn optional_row(self) -> Result<Option<T>>;
}

impl<T> OptionalRow<T> for rusqlite::Result<T> {
    fn optional_row(self) -> Result<Option<T>> {
        match self {
            Ok(v) => Ok(Some(v)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
}
