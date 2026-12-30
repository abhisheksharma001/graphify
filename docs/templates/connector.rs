//! A connector template (S-161). Copy it to `engine/src/sources/<provider>.rs`, replace
//! `graphify::` with `crate::`, and replace everything "Example" with the platform.
//!
//! **"Example" is not a platform.** Its JSON keys, its hangup codes and its epoch-second
//! timestamps are made up, chosen to be unlike any real vendor's, so that this file shows
//! the *work* a source does without being a claim about anybody's API. Every key a real
//! connector reads comes from a recorded response of a real account (the probe), never
//! from memory and never from this file.
//!
//! This is the half of a connector that is a [`Source`]: raw calls in, normalised
//! [`Record`]s out. It makes no request. The other half is the client — the one file that
//! names an HTTP client — and it is a separate file so that `engine/tests/outbound.rs` can
//! hold that file, by path, to GET. Here the client is stood in for by `raw`, a list of
//! calls as the platform would have returned them; in a real connector `calls` awaits the
//! client instead, the way `engine/src/sources/vapi.rs` awaits `engine/src/vapi.rs`.
//!
//! This file is compiled and run through the conformance kit by
//! `engine/tests/conformance.rs`, so it cannot rot into something that no longer builds.

use anyhow::{Context, Result};
use chrono::{DateTime, SecondsFormat};
use graphify::db::{Call, ToolCall};
use graphify::source::{
    self, Catalog, Checked, Field, Pending, Probe, Record, Scope, Source, Speaker, Window,
};
use serde_json::Value;

/// What `orgs.provider` holds for an org on this platform, and (once S-103 lands) the name
/// its key is stored under. One lowercase word. It goes on `sources::PROVIDERS`.
pub const NAME: &str = "example";

/// What this platform can fill (S-108): exactly the columns `record` below ever sets. A
/// column missing from this list is NULL on every call from the platform, and the
/// dashboard says "not reported by this source" for it instead of drawing an empty chart.
/// Keep the two in step: a field set below and not listed here is a conformance fault.
pub const REPORTS: &[Field] = &[
    Field::CreatedAt,
    Field::StartedAt,
    Field::EndedAt,
    Field::DurationS,
    Field::WhyEnded,
    Field::EndedGroup,
    Field::Cost,
    Field::CostCurrency,
    Field::Transferred,
    Field::ToolCalls,
    Field::ToolFailures,
    Field::Transcript,
    Field::RecordingUrl,
];

pub struct Example {
    /// Stand-in for the client. A real connector holds `base`, `key` and a retry policy
    /// here, and nothing else: no database handle, no clock.
    pub raw: Vec<Value>,
}

impl Source for Example {
    fn provider(&self) -> &'static str {
        NAME
    }

    fn reports(&self) -> &'static [Field] {
        REPORTS
    }

    /// "Is this key any good" (S-109): one cheap GET of the account, tried once. Never a
    /// write, never a billed request. This stand-in has no account to ask, so it says so
    /// as an error rather than as a success that proved nothing.
    fn check(&self) -> Probe {
        Box::pin(async {
            let checked: Result<Checked> =
                Err(anyhow::anyhow!("the example source has no account to test a connection against"));
            checked
        })
    }

    /// A platform with no notion of assistants or tools returns an empty catalog. One that
    /// has them maps them here, leaving `fetched_at` as `None`: the caller owns the clock.
    fn catalog(&self, _org_id: i64) -> Pending<'_, Catalog> {
        Box::pin(async { Ok(Catalog::default()) })
    }

    fn calls<'a>(&'a self, window: &'a Window, scope: &'a Scope<'a>) -> Pending<'a, Vec<Record>> {
        Box::pin(async move {
            // A real client sends `window.since` and `window.last` to the platform as its
            // own paging parameters. However it is done, what comes back from here is:
            // only calls created strictly after `since`, newest first, at most `last`.
            let mut records = self
                .raw
                .iter()
                .map(|raw| record(raw, scope))
                .collect::<Result<Vec<_>>>()?;
            if let Some(since) = window.since.as_deref() {
                records.retain(|r| r.call.created_at.as_deref().is_some_and(|at| at > since));
            }
            records.sort_by(|a, b| b.call.created_at.cmp(&a.call.created_at));
            records.truncate(window.last);
            Ok(records)
        })
    }
}

/// One raw call → one record. Pure: no clock, no database, no request.
///
/// The rule for every line below: a value the platform did not send is `None`. Not 0, not
/// `false`, not `""`. `unwrap_or(0.0)` on a missing price is a call that cost nothing on
/// the cost chart, and nobody downstream can tell it from a real zero.
fn record(raw: &Value, scope: &Scope<'_>) -> Result<Record> {
    // The one field that is required. A call that cannot be keyed is an error, not a row
    // stored under a made-up id.
    let id = text(raw, "call_id").context("a call came back with no call_id")?;

    let started_at = raw.get("started").and_then(Value::as_i64).and_then(instant);
    let ended_at = raw.get("ended").and_then(Value::as_i64).and_then(instant);

    // The platform's own code, verbatim, beside the group it folds into. No code at all
    // is no group at all; a code nobody has mapped is `other` — never a guess.
    let ended_reason = text(raw, "hangup");
    let ended_group = ended_reason.as_deref().map(|code| group(code).to_string());

    let tools: Option<Vec<ToolCall>> = raw.get("tools").and_then(Value::as_array).map(|list| {
        list.iter()
            .map(|t| ToolCall {
                name: text(t, "tool"),
                // `ok` absent is "not reported", which is not the same as "did not fail".
                failed: t.get("ok").and_then(Value::as_bool).map(|ok| !ok),
                ..ToolCall::default()
            })
            .collect()
    });

    let call = Call {
        id,
        org_id: scope.org_id,
        // This platform reports no separate creation time, so the start is the nearest
        // true thing it has. A call with neither is refused: a row with no `created_at`
        // is never removed by retention.
        created_at: Some(started_at.clone().context("a call came back with no start time")?),
        duration_s: match (
            raw.get("started").and_then(Value::as_i64),
            raw.get("ended").and_then(Value::as_i64),
        ) {
            (Some(from), Some(to)) => Some((to - from) as f64),
            _ => None,
        },
        started_at,
        ended_at,
        ended_reason,
        ended_group,
        // Dollars, because this platform says dollars — and the unit is written beside
        // the amount, only when there is an amount. A platform that bills in euros or in
        // credits stores what it charged with `EUR` or `credits` here; it never converts.
        // A cost with no unit is refused when the record is stored.
        cost: raw.get("price_usd").and_then(Value::as_f64),
        cost_currency: raw
            .get("price_usd")
            .and_then(Value::as_f64)
            .map(|_| graphify::source::USD.to_string()),
        // `Some(false)` only when the platform positively says so.
        transferred: raw.get("handed_off").and_then(Value::as_bool),
        // Counts come from the list when there is one. No list is "not reported" (NULL);
        // an empty list is a statement, and is 0.
        tool_calls: tools.as_ref().map(|t| t.len() as i64),
        tool_failures: tools.as_ref().and_then(|t| {
            (t.is_empty() || t.iter().any(|c| c.failed.is_some()))
                .then(|| t.iter().filter(|c| c.failed == Some(true)).count() as i64)
        }),
        // One string of `User: …` / `AI: …` rows, which is what the rule engine reads —
        // and all it reads (S-154). The platform's own role names are translated here and
        // nowhere else, into `source::Speaker`, never into a string typed by hand.
        transcript: raw.get("messages").and_then(Value::as_array).map(|turns| {
            turns
                .iter()
                .filter_map(|t| {
                    let speaker = match t.get("who").and_then(Value::as_str)? {
                        "caller" => Speaker::User,
                        "agent" => Speaker::Agent,
                        _ => return None,
                    };
                    Some(source::line(speaker, t.get("said").and_then(Value::as_str)?))
                })
                .collect::<Vec<_>>()
                .join("\n")
        }),
        // A URL, stored as a URL. Nothing here or in the client ever requests it.
        recording_url: text(raw, "recording").filter(|url| url.starts_with("https://")),
        // Everything not named stays `None` — including `synced_at`, which is the caller's.
        ..Call::default()
    };

    Ok(Record {
        call,
        tools: tools.unwrap_or_default(),
    })
}

/// This platform's hangup codes → the eleven groups in `source::ENDED_GROUPS`. The codes
/// are this platform's words and appear in this file only.
fn group(code: &str) -> &'static str {
    match code {
        "caller_left" => "customer",
        "agent_done" => "assistant",
        "ring_out" => "timeout",
        "carrier_drop" => "transport",
        _ => "other",
    }
}

/// Epoch seconds → the one shape every instant has at the seam: UTC, milliseconds, fixed
/// width, so that string order is time order.
fn instant(epoch_s: i64) -> Option<String> {
    DateTime::from_timestamp(epoch_s, 0).map(|at| at.to_rfc3339_opts(SecondsFormat::Millis, true))
}

fn text(raw: &Value, key: &str) -> Option<String> {
    raw.get(key).and_then(Value::as_str).map(str::to_string)
}
