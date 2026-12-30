//! LiveKit Cloud sessions as a [`Source`] (S-125): the two reads in `engine/src/livekit.rs`
//! and, below, the mapping from what they return onto the normalised record.
//!
//! This is one of the files allowed to know LiveKit's vocabulary. It makes no request of
//! its own — every one goes through that client, which is the file
//! `engine/tests/outbound.rs` holds to GET.
//!
//! A *session* is one run of a room. With a voice agent in it, that is a call: the list
//! gives its id and when it started and ended, and its transcript gives what was said,
//! which tools the agent called, and how long the caller waited for each reply.
//!
//! **Read from the vendor's published source and never run against the live service.**
//! Every key named below is one `livekit/livekit-cli` at tag `v3.0.2` (`b4fd651`) reads in
//! `pkg/public/oapi/oapi.gen.go`; the fixture in `engine/tests/fixtures/` is hand-written
//! from the same file. What a real account sends has not been seen.
//!
//! **What it cannot fill, because the two reads do not carry it:** a cost, why a call
//! ended, which agent took it, whether it was transferred, a summary. Those columns stay
//! NULL and `REPORTS` does not list them. A recording is never asked for.

use crate::db::{Call, Db, Org, ToolCall};
use crate::latency::Turn;
use crate::livekit::{self as client, Account, Retry, Transcript, DEFAULT_BASE};
use crate::secrets::Secrets;
use crate::source::{
    self, Catalog, Checked, Field, Pending, Probe, Record, Scope, Source, Speaker, Window,
};
use crate::timeline::{self, Event, Role, ToolRow};
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Duration, NaiveDate, SecondsFormat, Utc};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};

/// What `orgs.provider` holds, and the name the org's session token is stored under.
pub const NAME: &str = "livekit";

/// The name the org's project id is stored under. An id is not a secret, and it is kept as
/// one anyway so that neither of the two things an org on this provider holds is a special
/// case (spec, "Must never, per provider": an account SID beside its token).
pub const PROJECT: &str = "livekit_project";

/// A token and the project it reads. The variables are graphify's own names: the vendor's
/// client reads neither from the environment.
pub const KIND: super::Kind = super::Kind {
    provider: NAME,
    secrets: &[NAME, PROJECT],
    reports: REPORTS,
    // The list of sessions names no agent, so there is none to list or read a prompt of.
    catalog: false,
    proven: false,
    per_turn: Some(per_turn),
    env: &[
        (NAME, "LIVEKIT_SESSION_TOKEN"),
        (PROJECT, "LIVEKIT_PROJECT_ID"),
    ],
};

/// What a session and its transcript carry, and nothing they do not.
///
/// Not here, though a transcript has numbers for them: the transcriber and endpointing
/// components. Both are recorded on the caller's message and both are measured from the
/// end of the caller's speech (`transcriptionDelayMs`, `endOfTurnDelayMs`), so they
/// overlap where the dashboard stacks components end to end, and putting either beside a
/// reply would mean deciding which reply a caller's message belongs to. The payload does
/// not say, so neither is mapped.
const REPORTS: &[Field] = &[
    Field::Status,
    Field::CreatedAt,
    Field::StartedAt,
    Field::EndedAt,
    Field::DurationS,
    Field::ToolCalls,
    Field::ToolFailures,
    Field::Turns,
    Field::LatTurnAvgMs,
    Field::LatTurnP50Ms,
    Field::LatTurnP95Ms,
    Field::LatModelAvgMs,
    Field::LatVoiceAvgMs,
    Field::TurnLatencies,
    Field::Transcript,
    Field::Slim,
];

/// The first characters of a tool's answer that are kept, the same as every other source.
const RESULT_EXCERPT: usize = 500;

/// How long a session that is still being written is waited for, measured from when it
/// started to when the newest session listed beside it started. See [`Source::calls`].
const PATIENCE_HOURS: i64 = 24;

/// The two states of a transcript in which more of it can still arrive: the session is
/// still running, or it has just ended. What the vendor's own client calls pending
/// (`DataPending`, `pkg/public/render/analytics.go`); in any other state, or with none
/// sent, it reads the data as settled.
const UNSETTLED: [&str; 2] = ["DATA_STATE_SESSION_ACTIVE", "DATA_STATE_SETTLING"];

/// The three numbers an agent's message carries about the wait before it, in the API's own
/// spelling: the whole wait, from the caller falling silent to the agent starting to
/// answer; the model's time to its first token; the voice's time to its first audio.
const WAIT: &str = "e2eLatencyMs";
const MODEL: &str = "llmTtftMs";
const VOICE: &str = "ttsTtfbMs";

pub struct Livekit {
    account: Account,
    retry: Retry,
}

impl Livekit {
    /// Against an explicit base, so a test can point at a mock.
    pub fn at(
        base: impl Into<String>,
        token: impl Into<String>,
        project: impl Into<String>,
    ) -> Self {
        Livekit {
            account: Account {
                base: base.into(),
                token: token.into(),
                project: project.into(),
            },
            retry: Retry::default(),
        }
    }

    /// The same source with another retry policy: what lets a test fail without waiting.
    pub fn retrying(mut self, retry: Retry) -> Self {
        self.retry = retry;
        self
    }

    /// With the org's own token and project: the environment first, then the encrypted
    /// store. The token is exposed once, into this struct, and is never returned.
    ///
    /// `base` is `None` for the real API. A test of the whole path names a mock instead,
    /// and reads it with the org's real token.
    pub fn stored(db: &Db, secrets: &Secrets, org: &Org, base: Option<&str>) -> Result<Self> {
        let Some(token) = secrets.get(db, Some(org.id), NAME)? else {
            bail!(
                "no LiveKit session token for org {}: set LIVEKIT_SESSION_TOKEN or store one \
                 via the API. It is the `session_token` LiveKit's CLI keeps after `lk cloud auth`",
                org.name
            );
        };
        let Some(project) = secrets.get(db, Some(org.id), PROJECT)? else {
            bail!(
                "no LiveKit project id for org {}: set LIVEKIT_PROJECT_ID or store one via the API",
                org.name
            );
        };
        Ok(Livekit::at(
            base.unwrap_or(DEFAULT_BASE),
            token.expose(),
            project.expose(),
        ))
    }
}

impl Source for Livekit {
    fn provider(&self) -> &'static str {
        NAME
    }

    fn reports(&self) -> &'static [Field] {
        KIND.reports
    }

    /// One row of the session list, asked for once. The list says nothing of agents, so
    /// the count is the zero the seam asks of a source with no such notion.
    fn check(&self) -> Probe {
        let account = self.account.clone();
        Box::pin(async move {
            client::probe(&account).await?;
            Ok(Checked { assistants: 0 })
        })
    }

    fn catalog(&self, _org_id: i64) -> Pending<'_, Catalog> {
        Box::pin(async { Ok(Catalog::default()) })
    }

    /// The sessions in `window`, newest first, each with its transcript read.
    ///
    /// **A session still being written is left for the next sync, and so is everything
    /// newer than it.** `sync` asks for what started after the newest call it holds and
    /// never asks again for what came before, so a session handed over while it is still
    /// running — or in the minute or two after it ends, before its agent has exported the
    /// transcript — would be stored without its transcript for good. Handing over nothing
    /// at or after the first such session keeps `sync`'s cursor behind it, and the next
    /// sync reads it whole.
    ///
    /// That wait is bounded. A session that started more than [`PATIENCE_HOURS`] before
    /// the newest one listed is handed over as it stands — one that never closes would
    /// otherwise hold back every call after it. The bound is measured between two start
    /// times the API sent, because a source does not read the clock.
    ///
    /// With no `since` the API is asked for no range and picks its own, which is the last
    /// 24 hours. That is what a first sync gets; a `since` reaches further back. It is
    /// also a list too short for the bound above to be reached in: an org that holds no
    /// call yet waits for an unfinished session until it leaves that list, and a session
    /// that stays unfinished for the whole of those 24 hours is then never stored.
    fn calls<'a>(&'a self, window: &'a Window, scope: &'a Scope<'a>) -> Pending<'a, Vec<Record>> {
        Box::pin(async move {
            let since = window.since.as_deref().map(bound).transpose()?.map(stamp);
            let listed =
                client::sessions(&self.account, since.as_deref(), window.last, self.retry).await?;

            let mut seen = HashSet::new();
            let mut rows = Vec::new();
            for raw in &listed {
                let row = Listed::read(raw)?;
                // The range the API is asked for includes its first instant; a window does not.
                let wanted = since
                    .as_deref()
                    .is_none_or(|since| row.created_at.as_str() > since);
                if wanted && seen.insert(row.id.clone()) {
                    rows.push(row);
                }
            }
            rows.sort_by(|a, b| b.created_at.cmp(&a.created_at));
            let Some(newest) = rows.first().map(|row| row.started) else {
                return Ok(Vec::new());
            };

            // Oldest first, stopping at the first session that is not yet whole.
            let mut out = Vec::new();
            let mut held: Option<&str> = None;
            for row in rows.iter().rev() {
                let waited_out = newest - row.started > Duration::hours(PATIENCE_HOURS);
                if row.live && !waited_out {
                    held = Some(&row.created_at);
                    break;
                }
                let heard = match client::transcript(&self.account, &row.id, self.retry).await? {
                    Transcript::Items { state, .. }
                        if !waited_out
                            && state.as_deref().is_some_and(|s| UNSETTLED.contains(&s)) =>
                    {
                        held = Some(&row.created_at);
                        break;
                    }
                    // A session the list knows and the transcript read does not is one the
                    // second has not caught up on. That is waited for like any other.
                    Transcript::Unknown if !waited_out => {
                        held = Some(&row.created_at);
                        break;
                    }
                    Transcript::Items { items, .. } => Some(items),
                    Transcript::NotRecorded | Transcript::Unknown => None,
                };
                out.push(record(row.raw, heard.as_deref(), scope.org_id)?);
            }
            // Two sessions can start in one millisecond, which is one `created_at`. The
            // cursor cannot stop between them, so neither is handed over while one waits.
            if let Some(held) = held {
                out.retain(|r: &Record| r.call.created_at.as_deref().is_some_and(|at| at < held));
            }
            out.reverse();
            Ok(out)
        })
    }
}

/// One row of the session list, read as far as deciding what to do with it needs.
struct Listed<'a> {
    raw: &'a Value,
    id: String,
    started: DateTime<Utc>,
    created_at: String,
    /// "Unset while the session is live" (`endedAt`, `LivekitPublicapiAnalyticsV1Session`).
    live: bool,
}

impl<'a> Listed<'a> {
    fn read(raw: &'a Value) -> Result<Self> {
        let (id, started) = identity(raw)?;
        Ok(Listed {
            raw,
            created_at: stamp(started),
            live: instant(raw, "endedAt")
                .with_context(|| format!("session {id}"))?
                .is_none(),
            id,
            started,
        })
    }
}

/// What every row needs: an id to be stored under and a date to be aged out by. A session
/// that came back without either is an error. A row with no `created_at` is never removed
/// by retention.
fn identity(session: &Value) -> Result<(String, DateTime<Utc>)> {
    let id = text(session, "sessionId").context("a session came back with no sessionId")?;
    let started = instant(session, "startedAt")
        .with_context(|| format!("session {id}"))?
        .with_context(|| format!("session {id} came back with no startedAt"))?;
    Ok((id.to_string(), started))
}

/// One session and the transcript read for it, as a record. Pure: no clock, no database,
/// no request.
///
/// `heard` is the transcript's items, oldest first, or `None` when there was none to
/// read. A session with nothing recorded says nothing about what was said or done in it:
/// every column the transcript fills is then `None`, never an empty string or a zero.
pub fn record(session: &Value, heard: Option<&[Value]>, org_id: i64) -> Result<Record> {
    let (id, started) = identity(session)?;
    let ended = instant(session, "endedAt").with_context(|| format!("session {id}"))?;
    let heard = heard
        .filter(|items| !items.is_empty())
        .map(|items| listen(items, started));
    let read = heard.is_some();
    let Heard {
        lines,
        events,
        tools,
        turns,
    } = heard.unwrap_or_default();

    let waits = numbers(&turns, WAIT);
    let mut sorted = waits.clone();
    sorted.sort_by(f64::total_cmp);

    let call = Call {
        id,
        org_id,
        // "It is `ACTIVE` until LiveKit records that the session closed": the API's own
        // word, kept as it was sent. The one that means "not said" is not a status.
        status: text(session, "status")
            .filter(|s| *s != "SESSION_STATUS_UNSPECIFIED")
            .map(str::to_string),
        // A session has no creation time apart from its start, and the list is ordered by
        // that start, so it is the instant `sync`'s cursor moves along.
        created_at: Some(stamp(started)),
        started_at: Some(stamp(started)),
        ended_at: ended.map(stamp),
        // The list has no duration of its own. An end before a start is not a length.
        duration_s: ended
            .map(|ended| (ended - started).num_milliseconds() as f64 / 1000.0)
            .filter(|seconds| *seconds >= 0.0),

        // A transcript with no tool call in it says there were none. No transcript says
        // nothing either way.
        tool_calls: read.then_some(tools.len() as i64),
        // A result says whether its call failed; a call that never got one does not.
        tool_failures: (read && (tools.is_empty() || tools.iter().any(|t| t.failed.is_some())))
            .then(|| tools.iter().filter(|t| t.failed == Some(true)).count() as i64),

        turns: (!turns.is_empty()).then_some(turns.len() as i64),
        lat_turn_avg_ms: mean(&waits),
        lat_turn_p50_ms: percentile(&sorted, 0.50),
        lat_turn_p95_ms: percentile(&sorted, 0.95),
        lat_model_avg_ms: mean(&numbers(&turns, MODEL)),
        lat_voice_avg_ms: mean(&numbers(&turns, VOICE)),
        turn_latencies: (!turns.is_empty()).then(|| Value::Array(turns).to_string()),

        transcript: (!lines.is_empty()).then(|| lines.join("\n")),
        slim: (!events.is_empty()).then(|| timeline::slim(events)),
        ..Call::default()
    };
    Ok(Record { call, tools })
}

/// What a transcript says, in the four shapes the record wants it in.
#[derive(Default)]
struct Heard {
    /// The `transcript` column's rows.
    lines: Vec<String>,
    /// The timeline `slim` holds.
    events: Vec<Event>,
    tools: Vec<ToolCall>,
    /// One object per reply the caller waited for, in the API's own spelling.
    turns: Vec<Value>,
}

/// Read a transcript's items in the order the agent recorded them.
///
/// Each item is exactly one of five things. Three are read: something said, the agent
/// calling a tool, and what the tool answered. The other two — the session passing from
/// one agent to another, and a change to the agent's instructions or tools — have no
/// column to go in and are not stored. An item that is none of the five is one this build
/// does not know, and is skipped the same way.
fn listen(items: &[Value], started: DateTime<Utc>) -> Heard {
    let mut heard = Heard::default();
    // Where each tool call went, by the id its result will quote: (tool row, event).
    let mut calls: HashMap<String, (usize, usize)> = HashMap::new();

    for item in items {
        // "For a message, the time that its speaker started to speak"; otherwise when the
        // agent recorded the item. Before the session started is not a time in the call.
        let at_s = instant(item, "timestamp")
            .ok()
            .flatten()
            .map(|at| (at - started).num_milliseconds() as f64 / 1000.0)
            .filter(|seconds| *seconds >= 0.0);

        if let Some(message) = item.get("message") {
            let role = text(message, "role");
            if role == Some("ROLE_AGENT") {
                heard.turns.extend(turn(message));
            }
            // "When the agent recorded the text in several parts, newlines join the
            // parts." A transcript row is one turn, and a part that happened to begin
            // with a speaker's label would read as somebody else's, so they are joined
            // with a space instead.
            let said = text(message, "text")
                .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
                .filter(|t| !t.is_empty());
            let Some(said) = said else { continue };
            // `ROLE_SYSTEM` and `ROLE_DEVELOPER` are instructions, not speech by either
            // side, and a role this build does not know is a speaker nobody labelled. All
            // of them are `System`.
            let (speaker, who) = match role {
                Some("ROLE_USER") => (Speaker::User, Role::User),
                Some("ROLE_AGENT") => (Speaker::Agent, Role::Agent),
                _ => (Speaker::System, Role::System),
            };
            heard.lines.push(source::line(speaker, &said));
            heard.events.push(Event::said(who, at_s, said));
        } else if let Some(call) = item.get("toolCall") {
            let name = text(call, "name").map(str::to_string);
            let arguments = text(call, "arguments").map(str::to_string);
            if let Some(id) = text(call, "callId") {
                calls.insert(id.to_string(), (heard.tools.len(), heard.events.len()));
            }
            heard.events.push(Event {
                at_s,
                role: Role::ToolCall,
                text: arguments.clone(),
                name: name.clone(),
                // Not known until its result arrives, and `None` if none does.
                failed: None,
            });
            heard.tools.push(ToolCall {
                name,
                seconds_from_start: at_s,
                failed: None,
                arguments,
                result_excerpt: None,
            });
        } else if let Some(result) = item.get("toolResult") {
            // "When true, the tool failed". The key is left off a result that did not —
            // the vendor's own client reads an absent one as false — so a result is a
            // positive statement either way. A call with no result stays `None`.
            let failed = result
                .get("isError")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let output = text(result, "output").map(excerpt);
            let name = text(result, "name").map(str::to_string);
            match text(result, "callId").and_then(|id| calls.get(id)).copied() {
                Some((row, event)) => {
                    heard.tools[row].failed = Some(failed);
                    heard.tools[row].result_excerpt = output.clone();
                    heard.events[event].failed = Some(failed);
                    let name = name.or_else(|| heard.tools[row].name.clone());
                    heard.events.push(Event {
                        at_s,
                        role: Role::ToolResult,
                        text: output,
                        name,
                        failed: Some(failed),
                    });
                }
                // A result whose call is not in the transcript is still a tool that ran:
                // it gets a row of its own, with no time, because when it was called is
                // the one thing a result does not say.
                None => {
                    heard.events.extend(timeline::tool_events(
                        ToolRow {
                            name: name.as_deref(),
                            seconds_from_start: None,
                            failed: Some(failed),
                            arguments: None,
                            result_excerpt: output.as_deref(),
                        },
                        at_s,
                    ));
                    heard.tools.push(ToolCall {
                        name,
                        seconds_from_start: None,
                        failed: Some(failed),
                        arguments: None,
                        result_excerpt: output,
                    });
                }
            }
        }
    }
    heard
}

/// The wait before one agent message, if the agent recorded it: the whole wait, and the
/// parts of it that sit on the same message. A message with no whole wait is not a reply
/// a caller waited for — a greeting has none — and is not a turn.
fn turn(message: &Value) -> Option<Value> {
    let mut out = Map::new();
    out.insert(WAIT.to_string(), latency(message, WAIT)?.into());
    for part in [MODEL, VOICE] {
        if let Some(ms) = latency(message, part) {
            out.insert(part.to_string(), ms.into());
        }
    }
    Some(Value::Object(out))
}

/// Milliseconds under `key`, if what is there is a length of time. A negative number or
/// one that is not finite is not, and is read as not reported.
fn latency(message: &Value, key: &str) -> Option<f64> {
    message
        .get(key)?
        .as_f64()
        .filter(|ms| ms.is_finite() && *ms >= 0.0)
}

/// The turns `turn_latencies` holds — the list this file wrote there, in LiveKit's
/// spelling — in the normalised shape (S-173). `None` when what is stored is not a list
/// of objects, which is "this is not what I wrote".
pub fn per_turn(stored: &str) -> Option<Vec<Turn>> {
    let list: Vec<Value> = serde_json::from_str(stored).ok()?;
    list.iter()
        .map(|t| {
            t.is_object().then(|| Turn {
                turn_ms: t.get(WAIT).and_then(Value::as_f64),
                model_ms: t.get(MODEL).and_then(Value::as_f64),
                voice_ms: t.get(VOICE).and_then(Value::as_f64),
                ..Turn::default()
            })
        })
        .collect()
}

/// Every turn's number under `key`, in order. A turn without one is left out, not zeroed.
fn numbers(turns: &[Value], key: &str) -> Vec<f64> {
    turns
        .iter()
        .filter_map(|t| t.get(key).and_then(Value::as_f64))
        .collect()
}

/// `None` for an empty list: the average of nothing is not zero.
fn mean(values: &[f64]) -> Option<f64> {
    (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
}

/// Nearest-rank percentile: the p95 of two turns is the slower turn, not a blend of both.
fn percentile(sorted: &[f64], p: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let rank = (p * sorted.len() as f64).ceil().max(1.0) as usize;
    sorted.get(rank - 1).copied()
}

fn excerpt(s: &str) -> String {
    match s.char_indices().nth(RESULT_EXCERPT) {
        Some((cut, _)) => s[..cut].to_string(),
        None => s.to_string(),
    }
}

/// A string under `key`. Absent, `null`, not a string and empty are all "not said".
fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key)?.as_str().filter(|s| !s.trim().is_empty())
}

/// An instant under `key`. The API writes them as RFC 3339 "with up to nanosecond
/// precision" (`GoogleProtobufTimestamp`); absent is `None`, and one that is there and
/// cannot be read is an error rather than a session with no date.
fn instant(v: &Value, key: &str) -> Result<Option<DateTime<Utc>>> {
    let Some(at) = text(v, key) else {
        return Ok(None);
    };
    DateTime::parse_from_rfc3339(at)
        .map(|at| Some(at.with_timezone(&Utc)))
        .with_context(|| format!("{key} is {at:?}, which is not an RFC 3339 instant"))
}

/// The form every source hands an instant over in: UTC, milliseconds, fixed width, so that
/// string order is time order.
fn stamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// A window's lower bound, as an instant the API can be asked for. `sync` passes the
/// newest `created_at` it holds, which is already one; a person may pass a bare date,
/// which is that day's first instant in UTC.
fn bound(since: &str) -> Result<DateTime<Utc>> {
    let since = since.trim();
    if let Ok(at) = DateTime::parse_from_rfc3339(since) {
        return Ok(at.with_timezone(&Utc));
    }
    if let Some(midnight) = NaiveDate::parse_from_str(since, "%Y-%m-%d")
        .ok()
        .and_then(|day| day.and_hms_opt(0, 0, 0))
    {
        return Ok(midnight.and_utc());
    }
    bail!(
        "{since:?} is not an instant LiveKit can be asked for sessions since: write it like \
         2026-12-01T00:00:00Z or 2026-12-01"
    )
}
