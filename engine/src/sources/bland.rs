//! Bland as a [`Source`]: the read-only client in `bland.rs`, and the mapping below.
//!
//! This is one of the two files allowed to know Bland's vocabulary. It makes no request
//! of its own — every one goes through the client, which is the file
//! `engine/tests/outbound.rs` holds to GET.
//!
//! **Never run against the live service**, and built without the probe a connector is
//! owed: the keys read below come from Bland's published API reference
//! (`github.com/CINTELLILABS/docs` @ `42a82fc`, `api-v1/get/calls-id.mdx`) and the
//! fixtures under `engine/tests/fixtures/` are written by hand from it and say so. What a
//! real response does that the reference does not say is not known here.
//!
//! What the reference does not give is not made up. The call it documents carries no tool
//! calls, no latency and no token counts, so none of those is declared, and each reads
//! "not reported by this source". Nor is the time a call ended: the reference describes
//! `end_at` as the instant a call *would* be cut off and then shows an example in which it
//! is the instant the call ended, and a column is not filled from a key that may be either.

use crate::bland::{account_at, call_id, fetch_calls_at, instant, FetchOpts, Retry, DEFAULT_BASE};
use crate::db::{Call, Db, Org};
use crate::secrets::Secrets;
use crate::source::{
    self, Catalog, Checked, Field, Pending, Probe, Record, Scope, Source, Speaker, Window,
};
use crate::timeline::{self, Event, Role};
use anyhow::{bail, Context, Result};
use chrono::DateTime;
use serde_json::Value;

/// What `orgs.provider` holds, and the name the org's key is stored under.
pub const NAME: &str = "bland";

/// One key per org, stored under the provider's own name. The variable is the one the
/// vendor's own tools read.
pub const KIND: super::Kind = super::Kind {
    provider: NAME,
    secrets: &[NAME],
    reports: REPORTS,
    // A call names the pathway it ran on and nothing is listed behind that name here: no
    // prompt, no tools.
    catalog: false,
    proven: false,
    per_turn: None,
    env: &[(NAME, "BLAND_API_KEY")],
};

/// Exactly the columns [`record`] ever sets, which is every one the reference documents a
/// key for. Not here, because the payload has nothing to fill them from: the phone
/// number's id, when the call ended, the cost's parts, tokens, tool calls, turns, latency
/// and a success verdict.
const REPORTS: &[Field] = &[
    Field::AssistantId,
    Field::AssistantVersion,
    Field::CallType,
    Field::Status,
    Field::CreatedAt,
    Field::StartedAt,
    Field::DurationS,
    Field::WhyEnded,
    Field::EndedGroup,
    Field::Cost,
    Field::Transferred,
    Field::TransferDestination,
    Field::Summary,
    Field::Structured,
    Field::Transcript,
    Field::RecordingUrl,
    Field::Slim,
    Field::CostCurrency,
];

/// The longest line kept from a row that is neither side's speech. What such a row holds
/// is the one thing here the reference does not describe, so it is kept short.
const NOTICE_EXCERPT: usize = 500;

pub struct Bland {
    base: String,
    key: String,
    retry: Retry,
}

impl Bland {
    /// Against an explicit base, so a test can point at a mock.
    pub fn at(base: impl Into<String>, key: impl Into<String>) -> Self {
        Bland {
            base: base.into(),
            key: key.into(),
            retry: Retry::default(),
        }
    }

    /// With the org's own key: the environment first, then the encrypted store. `base` is
    /// `None` for the real API. The key is exposed once, into this struct, and is never
    /// returned.
    pub fn stored(db: &Db, secrets: &Secrets, org: &Org, base: Option<&str>) -> Result<Self> {
        match secrets.get(db, Some(org.id), NAME)? {
            Some(key) => Ok(Bland::at(base.unwrap_or(DEFAULT_BASE), key.expose())),
            None => bail!(
                "no Bland key for org {}: set BLAND_API_KEY or store one via the API",
                org.name
            ),
        }
    }
}

impl Source for Bland {
    fn provider(&self) -> &'static str {
        NAME
    }

    fn reports(&self) -> &'static [Field] {
        KIND.reports
    }

    /// One `GET /v1/me`, tried once: the read the vendor's own tools try a key with. An
    /// account has no assistants to count, so the count is zero.
    fn check(&self) -> Probe {
        let (base, key) = (self.base.clone(), self.key.clone());
        Box::pin(async move {
            account_at(&base, &key, Retry { max: 0, base_ms: 0 }).await?;
            Ok(Checked { assistants: 0 })
        })
    }

    fn catalog(&self, _org_id: i64) -> Pending<'_, Catalog> {
        Box::pin(async { Ok(Catalog::default()) })
    }

    fn calls<'a>(&'a self, window: &'a Window, scope: &'a Scope<'a>) -> Pending<'a, Vec<Record>> {
        Box::pin(async move {
            let fetch = FetchOpts {
                last: window.last,
                since: window.since.clone(),
            };
            let mut records = fetch_calls_at(&self.base, &self.key, &fetch, self.retry)
                .await?
                .iter()
                .map(|raw| record(raw, scope.org_id))
                .collect::<Result<Vec<_>>>()?;
            // The client narrowed by the dates on the list. What is stored is the date on
            // the call itself, so the window is held again on that, and the order with it.
            if let Some(since) = window.since.as_deref() {
                let since = instant(since).unwrap_or_else(|| since.to_string());
                records.retain(|r| r.call.created_at.as_deref().is_some_and(|at| at > since.as_str()));
            }
            records.sort_by(|a, b| b.call.created_at.cmp(&a.call.created_at));
            records.truncate(window.last);
            Ok(records)
        })
    }
}

/// One call, as `GET /v1/calls/{call_id}` hands it over → one record. Pure: no clock, no
/// database, no request.
///
/// A value the call does not carry is `None`. Not 0, not `false`, not `""`.
pub fn record(raw: &Value, org_id: i64) -> Result<Record> {
    // A call that cannot be keyed is an error, not a row stored under a made-up id.
    let id = call_id(raw).context("a call came back with no call_id")?;
    // Nor is one that cannot be dated: retention deletes by this, and never reaches a row
    // without it.
    let created_at = text(raw, "created_at")
        .and_then(|at| instant(&at))
        .with_context(|| format!("call {id} came back with no created_at that reads as an instant"))?;
    let started_at = text(raw, "started_at").and_then(|at| instant(&at));

    let ended_reason = why_ended(raw);
    let ended_group = ended_reason.as_deref().map(|code| group(code).to_string());

    let price = amount(raw.get("price"));
    let destination = text(raw, "transferred_to");
    let rows = raw.get("transcripts").and_then(Value::as_array);

    let call = Call {
        id,
        org_id,
        // The pathway is the agent a call ran on, and the only one it names. A call sent
        // with a prompt of its own has none.
        assistant_id: text(raw, "pathway_id"),
        assistant_version: version(raw.get("pathway_version")),
        call_type: raw
            .get("inbound")
            .and_then(Value::as_bool)
            .map(|inbound| if inbound { "inbound" } else { "outbound" }.to_string()),
        status: text(raw, "status"),
        created_at: Some(created_at),
        duration_s: duration_s(raw),
        ended_reason,
        ended_group,
        // "The cost of the call in USD", in the reference's words: the unit is the
        // provider's statement, written beside the amount and only beside one.
        cost: price,
        cost_currency: price.map(|_| source::USD.to_string()),
        // A number the caller was handed to is a transfer. Nothing here is ever a "no":
        // the call has no key that says one, and an empty `transferred_to` is not it.
        transferred: destination.as_ref().map(|_| true),
        transfer_destination: destination,
        summary: text(raw, "summary"),
        structured: raw.get("analysis").filter(|a| !a.is_null()).map(Value::to_string),
        transcript: transcript(raw, rows),
        // A URL, stored as a URL. Nothing here or in the client ever requests it.
        recording_url: text(raw, "recording_url")
            .filter(|url| url.starts_with("https://") || url.starts_with("http://")),
        // No rows reported is no timeline — NULL — and not an empty one.
        slim: rows.map(|rows| timeline::slim(events(rows, started_at.as_deref()))),
        started_at,
        // Everything not named stays `None` — including `synced_at`, which is the caller's.
        ..Call::default()
    };

    Ok(Record {
        call,
        tools: Vec::new(),
    })
}

/// Why the call ended, in Bland's own word. Two keys can say: `call_ended_by` names the
/// side that hung up, and when it is silent `status` names an outcome that is not a
/// finished conversation. `completed` and `unknown` are statuses, not reasons, so a call
/// with only those has no reason at all.
fn why_ended(raw: &Value) -> Option<String> {
    text(raw, "call_ended_by").or_else(|| {
        text(raw, "status").filter(|s| ["failed", "busy", "no-answer", "canceled"].contains(&s.as_str()))
    })
}

/// Bland's words for how a call ended → the eleven groups in `source::ENDED_GROUPS`.
/// `failed` and `canceled` say that a call did not happen and not whose doing it was, so
/// they are `other`, like any word nobody has mapped — never a guess.
fn group(code: &str) -> &'static str {
    match code.to_ascii_lowercase().as_str() {
        "assistant" => "assistant",
        "user" | "busy" | "no-answer" => "customer",
        _ => "other",
    }
}

/// How long the call lasted, in seconds. `corrected_duration` is seconds and is, in the
/// reference's words, "the actual length of the call"; `call_length` is the same thing in
/// minutes and is what a call has when it has no corrected one.
fn duration_s(raw: &Value) -> Option<f64> {
    amount(raw.get("corrected_duration"))
        .or_else(|| amount(raw.get("call_length")).map(|minutes| minutes * 60.0))
}

/// An amount: a number, or a number written as a string, which is how the reference
/// types `corrected_duration`. Anything that is not a finite amount of zero or more is
/// not an amount, and is `None` rather than a row no chart can add up.
fn amount(value: Option<&Value>) -> Option<f64> {
    let n = match value? {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => s.trim().parse::<f64>().ok()?,
        _ => return None,
    };
    (n.is_finite() && n >= 0.0).then_some(n)
}

/// A pathway's version, which the reference types as a number.
fn version(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::Number(n) => Some(n.to_string()),
        Value::String(s) if !s.trim().is_empty() => Some(s.clone()),
        _ => None,
    }
}

/// Who a row of `transcripts` belongs to, if it is somebody's speech.
fn speaker(who: &str) -> Option<Speaker> {
    match who {
        "user" => Some(Speaker::User),
        "assistant" => Some(Speaker::Agent),
        _ => None,
    }
}

/// What the two sides said, one `User: …` / `AI: …` row each, which is all the rule
/// engine reads. Rows that are neither side's are left out, as Bland leaves them out of
/// its own single-string transcript; the timeline keeps them.
///
/// A call whose rows hold no speech — or that came with no rows at all — may still carry
/// that single string, and then it is read instead: but only if it names a speaker
/// somewhere, because text nobody can be credited with is a transcript no rule can ask a
/// question of.
fn transcript(raw: &Value, rows: Option<&Vec<Value>>) -> Option<String> {
    let lines: Vec<String> = rows
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let who = speaker(row.get("user").and_then(Value::as_str)?)?;
            Some(source::line(who, &text(row, "text")?))
        })
        .collect();
    if !lines.is_empty() {
        return Some(lines.join("\n"));
    }

    let whole = text(raw, "concatenated_transcript")?;
    let named = whole
        .lines()
        .any(|l| l.split_once(':').is_some_and(|(head, _)| speaker(head.trim()).is_some()));
    named.then(|| source::transcript(&whole, speaker))
}

/// The call as a timeline: `timeline.rs`'s five keys and nothing of this provider's
/// shape. An allowlist — a row whose `user` is not one of the four words the reference
/// lists is not stored. `robot` and `agent-action` are neither side speaking, so they are
/// system lines, and cut short.
///
/// A row's time is seconds after the call connected, when both instants are there and the
/// row does not come out before the call: `started_at` is written to the second, so a row
/// in the same second can.
fn events(rows: &[Value], started_at: Option<&str>) -> Vec<Event> {
    let zero = started_at.and_then(|at| DateTime::parse_from_rfc3339(at).ok());
    rows.iter()
        .filter_map(|row| {
            let role = match row.get("user").and_then(Value::as_str)? {
                "user" => Role::User,
                "assistant" => Role::Agent,
                "robot" | "agent-action" => Role::System,
                _ => return None,
            };
            let said = text(row, "text")?;
            let said = if role == Role::System { excerpt(&said) } else { said };
            let at_s = zero.and_then(|zero| {
                let at = DateTime::parse_from_rfc3339(row.get("created_at")?.as_str()?.trim()).ok()?;
                let seconds = (at - zero).num_milliseconds() as f64 / 1000.0;
                (seconds >= 0.0).then_some(seconds)
            });
            Some(Event::said(role, at_s, said))
        })
        .collect()
}

fn excerpt(s: &str) -> String {
    match s.char_indices().nth(NOTICE_EXCERPT) {
        Some((cut, _)) => s[..cut].to_string(),
        None => s.to_string(),
    }
}

/// A string that says something, without the space around it. An empty one says nothing,
/// and is not a value.
fn text(raw: &Value, key: &str) -> Option<String> {
    raw.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}
