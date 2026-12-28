//! `graphify sync`: pull calls from the org's source, write them, drop what retention no
//! longer covers. Which source that is, is not this file's business (`source.rs`, S-101).
//!
//! Two bounds decide what gets fetched, and they mean different things. `--last N` is a
//! target size for the org, so rows already stored count against it. `--since DATE` is a
//! range, so it does not. With neither, `since` defaults to the newest `created_at`
//! already stored, which is what makes a re-run cheap.

use crate::assistants;
use crate::db::{Db, Purged};
use crate::jobs;
use crate::now;
use crate::rules;
use crate::secrets::Secrets;
use crate::source::{Record, Scope, Source, Window};
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Duration, Utc};
use serde_json::json;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};

/// D-5: retention can be shortened, never lengthened past this.
pub const MAX_KEEP_DAYS: i64 = 14;

/// How far ahead of this machine's clock a call's `created_at` may be and still be stored
/// (S-138). Five minutes: enough for two clocks that disagree, and nothing like enough to
/// matter to a 14-day window. Past it the date is not a slow clock, it is a wrong date —
/// and a call dated after now is one retention never reaches, since `purge_calls` removes
/// what is *older* than the cutoff.
pub const MAX_CLOCK_SKEW_S: i64 = 300;

/// Target call count when `--last` is not given.
pub const DEFAULT_LAST: usize = 250;

pub struct Opts {
    pub org: String,
    pub last: usize,
    pub since: Option<String>,
}

/// What one sync did, in the shape the spec prints it.
#[derive(Debug)]
pub struct Report {
    pub org: String,
    pub new: i64,
    pub total: i64,
    pub purged: usize,
    /// How many of `purged` went because their stored `created_at` is not a date the
    /// database can read (S-180), not because of their age or the org's `max_calls`.
    pub purged_unreadable: usize,
    /// Calls the source handed over that were not stored, because they were dated further
    /// ahead of the clock than [`MAX_CLOCK_SKEW_S`] allows.
    pub refused: usize,
    /// Calls the source handed over that were not stored, because their `created_at` is
    /// not an instant that can be read back (S-180).
    pub unreadable: usize,
    /// Assistants and tools the source listed that were not stored, because another org
    /// already holds a row with the same id (S-183).
    pub assistants_elsewhere: usize,
    pub tools_elsewhere: usize,
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "org {}: synced {} new, {} total, purged {}",
            self.org,
            self.new,
            self.total,
            Purged { calls: self.purged, unreadable: self.purged_unreadable }
        )?;
        let s = |n: usize| if n == 1 { "" } else { "s" };
        if self.refused > 0 {
            write!(
                f,
                "\nnot stored: {} call{} dated more than {} in the future",
                self.refused,
                s(self.refused),
                skew_in_words()
            )?;
        }
        if self.unreadable > 0 {
            write!(
                f,
                "\nnot stored: {} call{} whose created_at cannot be read as a date",
                self.unreadable,
                s(self.unreadable)
            )?;
        }
        if let Some(held) =
            assistants::held_elsewhere(self.assistants_elsewhere, self.tools_elsewhere)
        {
            write!(f, "\n{held}")?;
        }
        Ok(())
    }
}

/// [`MAX_CLOCK_SKEW_S`] as a person would say it.
pub fn skew_in_words() -> String {
    match (MAX_CLOCK_SKEW_S / 60, MAX_CLOCK_SKEW_S % 60) {
        (1, 0) => "1 minute".to_string(),
        (m, 0) => format!("{m} minutes"),
        _ => format!("{MAX_CLOCK_SKEW_S} seconds"),
    }
}

/// The latest `created_at` a call may carry and still be stored, read off the clock now.
pub fn latest_allowed() -> DateTime<Utc> {
    Utc::now() + Duration::seconds(MAX_CLOCK_SKEW_S)
}

/// Whether a call's `created_at` is after `limit`. A call with no date, or one that is not
/// an instant, is not *ahead* of anything: what to do with those is not this rule's.
pub fn dated_ahead(created_at: Option<&str>, limit: DateTime<Utc>) -> bool {
    created_at
        .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
        .is_some_and(|at| at.with_timezone(&Utc) > limit)
}

/// Whether a `created_at` is one that may be stored (S-180). Two readers have to be able
/// to read it, and both are asked rather than reasoned about:
///
/// - **this build**, which parses it as an RFC 3339 instant everywhere a date is compared
///   or drawn — [`dated_ahead`] above, the buckets of every chart, both exports;
/// - **SQLite**, because retention is a comparison SQLite makes. For a date it cannot read
///   `julianday()` is NULL, the comparison is never true, and the call is kept for ever.
///
/// The two do not agree about everything. RFC 3339 has a sixtieth second and offsets up to
/// 23:59; SQLite has neither. SQLite reads a bare date and a year with a minus sign; an
/// RFC 3339 parser reads neither. A date only one of them reads is refused.
pub fn readable(db: &Db, created_at: &str) -> Result<bool> {
    Ok(DateTime::parse_from_rfc3339(created_at).is_ok() && db.reads_as_date(created_at)?)
}

/// What [`store`] was handed and did not write, by reason. The caller's to report.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct NotStored {
    /// Dated further ahead of the clock than [`MAX_CLOCK_SKEW_S`] allows (S-138).
    pub ahead: usize,
    /// Carrying a `created_at` that is not [`readable`] (S-180).
    pub unreadable: usize,
}

impl NotStored {
    pub fn any(&self) -> bool {
        self.ahead + self.unreadable > 0
    }
}

pub async fn run(db: &mut Db, opts: &Opts, source: &dyn Source) -> Result<Report> {
    let Some(org) = db.org_by_name(&opts.org)? else {
        bail!("no org named {}", opts.org);
    };

    // Checked before anything is fetched: a bad retention setting must not cost a request,
    // and must never reach the DELETE below.
    let keep_days = org.keep_days.unwrap_or(MAX_KEEP_DAYS);
    if keep_days > MAX_KEEP_DAYS {
        bail!(
            "org {} has keep_days = {keep_days}, above the {MAX_KEEP_DAYS}-day retention cap",
            org.name
        );
    }

    // Tools and assistants first, always. `tools.is_transfer` is what lets the extractor
    // recognise a transfer that the call's own ended reason does not name, so a stale tools table
    // silently under-counts transfers on every call written below. The counts are dropped
    // on purpose: this is a precondition of extracting, not something `sync` was asked for.
    // What it could not store is kept, because that is something the operator has to hear.
    let catalog = assistants::run(db, &opts.org, source).await?;

    let stored = db.count_calls(org.id)?;
    let mut left = NotStored::default();
    let budget = match opts.since {
        Some(_) => opts.last,
        None => opts.last.saturating_sub(stored as usize),
    };
    let since = match &opts.since {
        Some(s) => Some(s.clone()),
        // `max()` over TEXT is lexicographic, which is chronological for the fixed-width
        // UTC instants every source returns — the property a source's own cursor rests on.
        None => db.newest_call_created_at(org.id)?,
    };

    if budget > 0 {
        let window = Window {
            last: budget,
            since,
        };
        let transfer_tools = db.transfer_tool_names(org.id)?;
        let scope = Scope {
            org_id: org.id,
            transfer_tools: &transfer_tools,
        };
        let records = source.calls(&window, &scope).await?;
        left = store(db, records)?;
    }

    // Counted, not assumed: a call that was already stored adds nothing to `new`, however
    // it got here.
    let new = db.count_calls(org.id)? - stored;
    let purged = db.purge_calls(org.id, keep_days, org.max_calls)?;
    // The same retention over the jobs that were run against those calls: they hold the
    // call's words with no `call_id` on them, so `purge_calls` cannot see them. The count
    // is dropped rather than added to the one below — `purged` is a number of calls, and a
    // labelling job is not a call.
    db.purge_jobs(org.id, keep_days, jobs::RUNNING, jobs::WAITING)?;

    Ok(Report {
        org: org.name,
        new,
        total: db.count_calls(org.id)?,
        purged: purged.calls,
        purged_unreadable: purged.unreadable,
        refused: left.ahead,
        unreadable: left.unreadable,
        assistants_elsewhere: catalog.assistants_elsewhere,
        tools_elsewhere: catalog.tools_elsewhere,
    })
}

/// Write what a source handed over, stamped with one reading of the clock. The one way a
/// call reaches the database, whichever source it came from — and so the one place the
/// two rules about a call's date have to be for no source to be able to step around
/// them: a call dated in the future (S-138), and a call whose date cannot be read at all
/// (S-180, [`readable`]). Retention reaches neither, so neither is written, nor are its
/// tool rows; how many were left out, and why, is returned and is the caller's to report.
///
/// A call with no `created_at` at all is neither: it is stored as it always was, and
/// `Db::purge_calls` says what retention does about it.
///
/// It is also the one place the unit of a cost is checked (S-144). An amount with no unit,
/// or with a unit spelled some way of its own, could not be added to anything afterwards;
/// it is a fault in the source, and it is refused here before any row of the batch is written.
pub fn store(db: &mut Db, records: Vec<Record>) -> Result<NotStored> {
    for Record { call, .. } in &records {
        match call.cost_currency.as_deref() {
            Some(unit) if !crate::source::is_unit(unit) => anyhow::bail!(
                "call {}: cost_currency is {unit:?}; it must be an ISO 4217 code in \
                 capitals or the word credits",
                call.id
            ),
            None if call.has_cost() => anyhow::bail!(
                "call {} has a cost and no cost_currency; a source says what unit its \
                 costs are in",
                call.id
            ),
            _ => {}
        }
    }
    let synced_at = now();
    let limit = latest_allowed();
    let mut left = NotStored::default();
    for Record { mut call, tools } in records {
        if let Some(at) = call.created_at.as_deref() {
            if !readable(db, at)? {
                left.unreadable += 1;
                continue;
            }
        }
        if dated_ahead(call.created_at.as_deref(), limit) {
            left.ahead += 1;
            continue;
        }
        call.synced_at = Some(synced_at.clone());
        db.upsert_call(&call)?;
        db.replace_tool_calls(call.org_id, &call.id, &tools)?;
    }
    Ok(left)
}

// ---------------------------------------------------------------------------
// The daily run. Everything above this line is the pull; this is what happens to
// what was pulled.
// ---------------------------------------------------------------------------

/// The default ceiling on what one org's daily runs may spend in a day, in USD. D-8's
/// number, and the one `GRAPHIFY_DAILY_CAP_USD` overrides.
pub const DEFAULT_DAILY_CAP_USD: f64 = 5.0;

/// The environment variable that moves it.
pub const DAILY_CAP_VAR: &str = "GRAPHIFY_DAILY_CAP_USD";

/// What the environment says a day may cost, or [`DEFAULT_DAILY_CAP_USD`].
///
/// A value that will not parse is an error and not a fall back to the default: somebody
/// who wrote `GRAPHIFY_DAILY_CAP_USD=2,50` meant to set a cap, and quietly giving them
/// five dollars instead is the one mistake this number exists to prevent. Zero is allowed
/// and means zero — it is how the daily modes are turned off for a machine without editing
/// every pattern on it.
pub fn daily_cap_from_env() -> Result<f64> {
    let Ok(text) = std::env::var(DAILY_CAP_VAR) else {
        return Ok(DEFAULT_DAILY_CAP_USD);
    };
    let cap: f64 = text
        .trim()
        .parse()
        .with_context(|| format!("{DAILY_CAP_VAR} is {text:?}, which is not a number of dollars"))?;
    if cap < 0.0 || !cap.is_finite() {
        bail!("{DAILY_CAP_VAR} is {text:?}; a daily cap cannot be negative");
    }
    Ok(cap)
}

pub struct DailyOpts {
    pub org: String,
    /// The brain to spawn, as [`jobs::binary_from_env`] found it.
    pub brain: String,
    /// The org's ceiling for the whole day, not for this run. What has already been spent
    /// today comes off it before the brain is told what is left.
    pub cap_usd: f64,
}

/// What one daily run did.
#[derive(Debug)]
pub struct Daily {
    pub org: String,
    /// How many patterns had their rule re-run. Every mode, and free of charge.
    pub applied: usize,
    /// The `jobs` row, when a brain was started. `None` when nothing needed one, which is
    /// the ordinary case for an org that uses free patterns only.
    pub job: Option<i64>,
    /// How that job ended. Printed rather than swallowed: a brain that is not installed
    /// costs nothing, and a line saying it spent nothing would be true and useless.
    pub status: String,
    pub usd: f64,
    /// Why there was nothing to do, when there was nothing to do.
    pub note: Option<String>,
}

impl fmt::Display for Daily {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "org {}: applied {} rules", self.org, self.applied)?;
        match (&self.note, self.job) {
            (Some(note), _) => write!(f, ", no daily run: {note}"),
            (None, Some(id)) => write!(
                f,
                ", daily job {id} {} having spent ${:.4}",
                self.status, self.usd
            ),
            (None, None) => Ok(()),
        }
    }
}

/// Re-run every rule in the org, then let the model-backed patterns read what is new.
///
/// The order is the whole of it. In hybrid the rule chooses which calls a model is paid to
/// read, so the rule has to have seen this morning's calls before the reading starts —
/// which is why this runs the rule half itself rather than leaving it to a separate
/// `graphify apply`, and why `sync` is where it lives.
///
/// Three things can stop it before a process is started, and each of them is cheaper than
/// starting one: no cap left for today, no cap at all, and no pattern that would spend.
pub fn daily(db: &Arc<Mutex<Db>>, secrets: &Secrets, opts: &DailyOpts) -> Result<Daily> {
    if opts.cap_usd < 0.0 {
        bail!("a daily cap cannot be negative, and ${:.2} is", opts.cap_usd);
    }

    let (org_id, org_name, applied, wanted, left, booked, flight) = {
        let mut db = lock(db);
        let Some(org) = db.org_by_name(&opts.org)? else {
            bail!("no org named {}", opts.org);
        };
        let applied = rules::apply_org(&mut db, org.id)?.len();
        let wanted = model_backed(&db, org.id)?;
        // One reading of the clock for both halves, the way `jobs::finish` takes one for
        // the ledger and the row: a run started in the last millisecond of a day must not
        // subtract one day's bookings from another day's live jobs.
        let today = now();
        let day = &today[..10];
        // In the air first, booked second, and the order is the safe one. They cannot be a
        // single statement, and cron's `graphify daily` and the server are two processes,
        // so a job that closes between the two reads is counted twice or missed entirely.
        // This way it is twice: the cap comes out too small. The other way it is a cap
        // that was exceeded, which is the Must-never.
        let flight = jobs::spend_in_flight(&db, day, org.id)?;
        let booked = db.spend_on(day, org.id)?;
        let left = opts.cap_usd - booked - flight;
        (org.id, org.name, applied, wanted, left, booked, flight)
    };

    let stop = |note: &str| {
        Ok(Daily {
            org: org_name.clone(),
            applied,
            job: None,
            status: String::new(),
            usd: 0.0,
            note: Some(note.to_string()),
        })
    };
    if wanted == 0 {
        return stop("no pattern in this org has a model in the loop");
    }
    if left <= 0.0 {
        // Which of the two it is, when part of it is neither spent nor safe. Money in the
        // air belongs to jobs that have not closed: it may yet be booked, and a run that
        // fails before it books leaves the day with room the operator was told it did not
        // have. Saying "already spent" of that is a figure the ledger cannot be checked
        // against.
        return stop(&if flight > 0.0 {
            format!(
                "the ${:.2} cap for today is accounted for: ${booked:.4} booked and \
                 ${flight:.4} on jobs that have not closed",
                opts.cap_usd
            )
        } else {
            format!("the ${:.2} cap for today is already spent", opts.cap_usd)
        });
    }

    // What is left of the day, not the whole cap: two runs on one morning must not be two
    // caps, and that is true of two runs that overlap as well (S-66) — what an unclosed job
    // has announced spending comes off alongside what the ledger holds. The brain takes each
    // pattern's own `daily_cap_usd` off this in turn.
    let request = json!({ "org": org_id, "max_usd": left });
    let id = jobs::run_blocking(db, secrets, &opts.brain, jobs::Kind::Daily, org_id, &request)?;
    // The job is finished by the time `run_blocking` returns, so this is the row as it
    // will stay. A failure is reported and not raised: the pull worked, and a cron that
    // treated a provider being down as a failed sync would re-pull the whole org tomorrow.
    let done = lock(db).job(id)?;
    Ok(Daily {
        org: org_name,
        applied,
        job: Some(id),
        status: done
            .as_ref()
            .map_or_else(|| "vanished".to_string(), |j| j.status.clone()),
        usd: done.map_or(0.0, |j| j.cost_usd),
        note: None,
    })
}

/// How many of this org's patterns would spend if a daily run started.
fn model_backed(db: &Db, org_id: i64) -> Result<i64> {
    Ok(db.conn().query_row(
        "SELECT COUNT(*) FROM patterns WHERE org_id = ?1 AND mode IN ('hybrid', 'full')",
        [org_id],
        |r| r.get(0),
    )?)
}

/// The same reasoning `jobs::lock` gives: a poisoned lock means another thread panicked
/// mid-statement, which SQLite survives.
fn lock(db: &Mutex<Db>) -> MutexGuard<'_, Db> {
    db.lock().unwrap_or_else(|e| e.into_inner())
}
