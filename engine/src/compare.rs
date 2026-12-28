//! Orgs side by side (S-141) and all at once (S-143): the same few numbers for every org,
//! over one window, and each org's calls along one time axis.
//!
//! Each org is summarised on its own and nothing here is taken across orgs. That is the
//! point of the file rather than a limit of it: two orgs can be on two sources, and a
//! source that does not report a column has no number for it — so a figure over both
//! would be a figure over one, wearing the other's name. Whoever draws this decides what
//! may stand beside what; this only says what each org's calls said.
//!
//! Normalised columns only. No source's word appears here, and what a source can report
//! is not asked here either: a column nobody filled comes out NULL whichever reason it was
//! empty for, and `/api/sources` is where the reason lives.

use crate::db::Db;
use crate::queries::{self, Filters};
use crate::source::USD;
use crate::sources;
use anyhow::Result;
use chrono::{DateTime, Utc};
use rusqlite::params_from_iter;
use serde::Serialize;
use std::collections::BTreeMap;

/// One org's calls in the window, summarised.
///
/// Every figure that is not a count is `None` until some call contributes to it. A rate
/// carries the count it was taken over beside it, because "40% transferred" over five
/// calls and over five thousand are different claims and only the denominator says which.
#[derive(Debug, Serialize)]
pub struct OrgSummary {
    pub org_id: i64,
    pub name: String,
    pub provider: String,
    /// Calls in the window. A count: zero is an answer.
    pub calls: i64,
    /// Calls by the group their ending was folded into. Counts, so an org with no calls
    /// has an empty map, not a map of zeroes.
    pub by_ended_group: BTreeMap<String, i64>,
    /// Percentiles over the calls that reported a turn latency — `queries::stats`' own
    /// figures, by its own rule.
    pub latency_p50: Option<f64>,
    pub latency_p95: Option<f64>,
    /// Everything the window's calls were priced at, in US dollars. A call priced in
    /// anything else is not in this, nor in the rate below: see `cost_other` (S-144).
    pub cost: Option<f64>,
    /// Cost per minute of call, over the calls that reported both a cost and a duration
    /// and over no others: a priced call of unknown length adds money and no minutes, and
    /// an unpriced call adds minutes and no money, and either would bend the rate.
    pub cost_per_minute: Option<f64>,
    /// How many calls that rate was taken over, and how many minutes they ran.
    pub priced_calls: i64,
    pub priced_minutes: Option<f64>,
    /// The same three figures for each unit that is not US dollars, one entry per unit,
    /// each in its own unit. Never converted and never added to the dollar figures or to
    /// each other: there is no rate here to convert with, and a euro is not a dollar.
    pub cost_other: Vec<UnitCost>,
    /// Calls that were handed to somebody else, among the calls whose source could tell.
    pub transfers: Option<i64>,
    /// Calls that said either way. A call with NULL here is one whose source could not
    /// tell, which is neither a transfer nor the absence of one.
    pub transfer_known: i64,
    /// `transfers / transfer_known`. `None` when no call said either way.
    pub transfer_rate: Option<f64>,
    /// When the org's newest stored call was created — of everything stored, not of the
    /// window. It is what says an org has gone quiet, which a window with no calls in it
    /// cannot: that is equally what a window too narrow looks like.
    pub newest_call: Option<String>,
    /// Calls per bucket across the window (S-143), on the axis `queries::stats` draws for
    /// this org. Empty for an org with no dated call in the window. Every org is asked
    /// with the same window, so the buckets are the same size and start on the same
    /// instants; an org whose axis is shorter simply has no entry for a bucket, and a
    /// count with no entry is none.
    pub per_bucket: Vec<CallsIn>,
}

/// What an org's calls cost in one unit that is not US dollars.
#[derive(Debug, Serialize)]
pub struct UnitCost {
    /// An ISO 4217 code or `credits`. `None` is a cost stored with no unit.
    pub currency: Option<String>,
    /// Calls priced in this unit.
    pub calls: i64,
    /// Their cost, in this unit. `None` for the unit-less: they cannot be added.
    pub cost: Option<f64>,
    /// Cost per minute, in this unit per minute, over the calls that also had a duration.
    pub cost_per_minute: Option<f64>,
    pub priced_calls: i64,
    pub priced_minutes: Option<f64>,
}

/// How many calls an org had in one bucket.
#[derive(Debug, Serialize)]
pub struct CallsIn {
    /// The instant the bucket starts, UTC.
    pub bucket: String,
    pub calls: i64,
}

#[derive(Debug, Serialize)]
pub struct Comparison {
    /// `1h` or `1d`: the size of every org's buckets.
    pub bucket_size: String,
    pub orgs: Vec<OrgSummary>,
}

/// Why a filter set cannot be compared over, or `None` when it can.
///
/// The comparison is over a window and, optionally, the orgs on one source. A filter that
/// names one org, one assistant or one call is a question about that org — and `last` is
/// a page of one selection, which a list of selections does not have. Refused by name, for
/// the reason `Filters::from_query` refuses a key it does not know.
pub fn refusal(f: &Filters) -> Option<&'static str> {
    let narrowed = f.org.is_some()
        || !f.assistant_ids.is_empty()
        || f.last.is_some()
        || f.ended_group.is_some()
        || f.call_id.is_some()
        || f.tool_failed.is_some()
        || f.transferred.is_some()
        || f.pattern.is_some();
    narrowed.then_some("a comparison is over every org: it takes window, since, until and provider")
}

/// Every org the filter leaves in, in the order `/api/orgs` lists them, each with its own
/// summary over the same window.
pub fn compare(db: &Db, f: &Filters) -> Result<Comparison> {
    // One reading of the clock for every org. "The last 7d" is measured back from now, and
    // orgs asked a millisecond apart either side of midnight would be on two axes.
    let now = Utc::now();
    let mut orgs = Vec::new();
    // The same for every org, because it is decided by the request and not by the calls:
    // an org with none still has to be asked.
    let mut bucket_size = None;
    for org in db.list_orgs()? {
        let provider = sources::provider_of(&org).to_string();
        if f.provider.as_ref().is_some_and(|p| *p != provider) {
            continue;
        }
        let own = Filters { org: Some(org.id), ..window_of(f) };
        let stats = queries::stats_at(db, &own, now)?;
        let rates = rates(db, &own, now)?;
        bucket_size.get_or_insert(stats.bucket_size);
        orgs.push(OrgSummary {
            org_id: org.id,
            name: org.name,
            provider,
            calls: stats.totals.calls,
            by_ended_group: stats.by_ended_group,
            latency_p50: stats.totals.latency_p50,
            latency_p95: stats.totals.latency_p95,
            cost: stats.totals.cost,
            cost_per_minute: rates.cost_per_minute(),
            priced_calls: rates.priced_calls,
            priced_minutes: rates.priced_seconds.map(|s| s / 60.0),
            cost_other: other_units(db, &own, now)?,
            transfers: rates.transfers,
            transfer_known: rates.transfer_known,
            transfer_rate: rates.transfer_rate(),
            newest_call: db.newest_call_created_at(org.id)?,
            per_bucket: stats
                .per_bucket
                .into_iter()
                .map(|b| CallsIn { bucket: b.bucket, calls: b.totals.calls })
                .collect(),
        });
    }
    let bucket_size = match bucket_size {
        Some(size) => size,
        // No org at all. The size is still the request's, so ask it of nobody.
        None => queries::stats_at(db, &Filters { org: Some(-1), ..window_of(f) }, now)?.bucket_size,
    };
    Ok(Comparison { bucket_size, orgs })
}

/// The window of a filter set and nothing else of it.
fn window_of(f: &Filters) -> Filters {
    Filters {
        since: f.since.clone(),
        until: f.until.clone(),
        window: f.window.clone(),
        ..Filters::default()
    }
}

/// The sums the two rates are made of. Kept apart from the rates so the division happens
/// once, here, with the denominator in hand.
struct Rates {
    transfers: Option<i64>,
    transfer_known: i64,
    priced_cost: Option<f64>,
    priced_seconds: Option<f64>,
    priced_calls: i64,
}

impl Rates {
    fn cost_per_minute(&self) -> Option<f64> {
        let (cost, seconds) = (self.priced_cost?, self.priced_seconds?);
        // No minutes is no rate. Dividing would be infinity, and writing 0 would be a
        // price nobody quoted.
        (seconds > 0.0).then_some(cost / (seconds / 60.0))
    }

    fn transfer_rate(&self) -> Option<f64> {
        let transfers = self.transfers?;
        (self.transfer_known > 0).then_some(transfers as f64 / self.transfer_known as f64)
    }
}

fn rates(db: &Db, f: &Filters, now: DateTime<Utc>) -> Result<Rates> {
    let (cte, params) = queries::selection_of(f, now)?;
    // In dollars, with a duration: the calls the dollar rate is about.
    let priced =
        format!("cost IS NOT NULL AND duration_s IS NOT NULL AND cost_currency = '{USD}'");
    // SQLite's `sum` over no rows, or over nothing but NULLs, is NULL — which is the
    // answer wanted: no call said, so there is no total. `count(x)` counts the rows where
    // `x` is not NULL, so each rate's denominator is exactly the calls in its numerator.
    let sql = format!(
        "{cte} SELECT sum(transferred), count(transferred),
                      sum(CASE WHEN {priced} THEN cost END),
                      sum(CASE WHEN {priced} THEN duration_s END),
                      count(CASE WHEN {priced} THEN 1 END)
                 FROM sel"
    );
    let conn = db.conn();
    Ok(conn.query_row(&sql, params_from_iter(params), |r| {
        Ok(Rates {
            transfers: r.get(0)?,
            transfer_known: r.get(1)?,
            priced_cost: r.get(2)?,
            priced_seconds: r.get(3)?,
            priced_calls: r.get(4)?,
        })
    })?)
}

/// The org's costs in every unit but dollars, each unit summed with itself only.
fn other_units(db: &Db, f: &Filters, now: DateTime<Utc>) -> Result<Vec<UnitCost>> {
    let (cte, params) = queries::selection_of(f, now)?;
    let sql = format!(
        "{cte} SELECT cost_currency, count(*), sum(cost),
                      sum(CASE WHEN duration_s IS NOT NULL THEN cost END),
                      sum(duration_s), count(duration_s)
                 FROM sel
                WHERE cost IS NOT NULL AND cost_currency IS NOT '{USD}'
                GROUP BY 1 ORDER BY 1"
    );
    let conn = db.conn();
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(params), |r| {
        let currency: Option<String> = r.get(0)?;
        // Amounts with no unit are not known to share one, so they are counted and not
        // summed — and a rate over a sum that cannot be taken is no rate.
        let known = currency.is_some();
        let cost: Option<f64> = r.get(2)?;
        let timed_cost: Option<f64> = r.get(3)?;
        let seconds: Option<f64> = r.get(4)?;
        let per_minute = match (timed_cost, seconds) {
            (Some(c), Some(s)) if known && s > 0.0 => Some(c / (s / 60.0)),
            _ => None,
        };
        Ok(UnitCost {
            calls: r.get(1)?,
            cost: if known { cost } else { None },
            cost_per_minute: per_minute,
            priced_calls: r.get(5)?,
            priced_minutes: seconds.map(|s| s / 60.0),
            currency,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}
