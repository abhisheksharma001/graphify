//! ElevenLabs Agents as a [`Source`] (S-120): the read-only client in `client.rs` and the
//! mapping in `record.rs`, behind the seam.
//!
//! **This connector has never been run against the live service.** It was written from
//! what the vendor publishes — its own Python SDK (`elevenlabs` 2.86.0 from PyPI) — and
//! not from a recorded response: no key was available and no request was made. The
//! fixture its tests serve is hand-written from the SDK's types. The first sync of a real
//! account is therefore also its first test, and what that sync finds wrong is a bug in
//! this directory.
//!
//! These three files are the only ones allowed to know this platform's vocabulary. This
//! one makes no request of its own — every one goes through `client.rs`, which is the
//! file `engine/tests/outbound.rs` holds to GET.

pub mod client;
pub mod record;

use crate::db::{Db, Org};
use crate::secrets::Secrets;
use crate::source::{Catalog, Checked, Field, Pending, Probe, Record, Scope, Source, Window};
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use client::{Api, Retry, DEFAULT_BASE};
use serde_json::Value;
use std::collections::HashSet;

/// What `orgs.provider` holds, and the name the org's key is stored under.
pub const NAME: &str = "elevenlabs";

/// One key per org, stored under the provider's own name.
pub const KIND: super::Kind = super::Kind {
    provider: NAME,
    secrets: &[NAME],
    reports: REPORTS,
    // The platform has agents, with prompts and tools. Reading them is not part of this
    // step, so nothing is listed and nothing here offers to.
    catalog: false,
    proven: false,
    // Its per-turn metrics are a map whose keys the SDK does not name; none is stored.
    per_turn: None,
    // The variable the vendor's own SDK reads (`base_client.py`).
    env: &[(NAME, "ELEVENLABS_API_KEY")],
};

/// Exactly the columns `record.rs` ever sets, each from a key the vendor's SDK types.
///
/// Not here, and why:
/// - `ended_at`: the platform gives a start and a duration and says queue time is in
///   neither, so an end would be arithmetic on an assumption;
/// - `recording_url`: the platform says whether audio exists and offers it only as a
///   download, which is never made;
/// - `turns`, every `lat_*` column and both per-turn lists: a turn's metrics are a map of
///   name → elapsed time, and the SDK names none of the keys;
/// - the six parts of `cost`: the SDK types a charging block in two units, and describes
///   the model's share of it and not the rest. One slice of a stack is not a breakdown;
/// - the three token counts and `tts_characters`: the SDK types them per model and per
///   kind of token, each defaulting to 0, so a zero there cannot be told from "not
///   measured" and the sum would be this file's arithmetic, not the platform's figure.
const REPORTS: &[Field] = &[
    Field::AssistantId,
    Field::AssistantVersion,
    Field::PhoneNumberId,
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
    Field::ToolCalls,
    Field::ToolFailures,
    Field::SuccessEval,
    Field::Summary,
    Field::Structured,
    Field::Transcript,
    Field::Slim,
    Field::CostCurrency,
];

pub struct ElevenLabs {
    base: String,
    key: String,
    retry: Retry,
}

impl ElevenLabs {
    /// Against an explicit base, so a test can point at a mock.
    pub fn at(base: impl Into<String>, key: impl Into<String>) -> Self {
        ElevenLabs {
            base: base.into(),
            key: key.into(),
            retry: Retry::default(),
        }
    }

    /// The same, with a retry policy of the caller's: a test does not sleep for seconds.
    pub fn with_retry(mut self, retry: Retry) -> Self {
        self.retry = retry;
        self
    }

    /// With the org's own key — the environment first, then the encrypted store — against
    /// the real API, or against `base` when the registry was handed one, which only a
    /// test does. Nothing a person can type reaches that argument. The key is exposed
    /// once, into this struct, and is never returned.
    pub fn open(db: &Db, secrets: &Secrets, org: &Org, base: Option<&str>) -> Result<Self> {
        match secrets.get(db, Some(org.id), NAME)? {
            Some(key) => Ok(ElevenLabs::at(base.unwrap_or(DEFAULT_BASE), key.expose())),
            None => bail!(
                "no ElevenLabs key for org {}: set ELEVENLABS_API_KEY or store one via the API",
                org.name
            ),
        }
    }
}

impl Source for ElevenLabs {
    fn provider(&self) -> &'static str {
        NAME
    }

    fn reports(&self) -> &'static [Field] {
        KIND.reports
    }

    /// One GET of the first page of agents, tried once. The number is how many agents
    /// that page held, so an account with more than a page of them reads as a full page.
    fn check(&self) -> Probe {
        let (base, key) = (self.base.clone(), self.key.clone());
        Box::pin(async move {
            let once = Retry { max: 0, base_ms: 0 };
            let assistants = Api::open(&base, &key, once)?.agents_page().await?.len();
            Ok(Checked { assistants })
        })
    }

    /// Nothing, as `KIND.catalog` says. Not an empty account: a list this step does not
    /// read.
    fn catalog(&self, _org_id: i64) -> Pending<'_, Catalog> {
        Box::pin(async { Ok(Catalog::default()) })
    }

    /// The list for ids, newest first, then one GET per conversation that is new: the
    /// list's rows are summaries and hold no transcript.
    fn calls<'a>(&'a self, window: &'a Window, scope: &'a Scope<'a>) -> Pending<'a, Vec<Record>> {
        Box::pin(async move {
            let since = window.since.as_deref().map(parse).transpose()?;
            let api = Api::open(&self.base, &self.key, self.retry)?;
            let listed = api.conversations(window.last, since.map(|at| at.timestamp())).await?;

            let mut records = Vec::new();
            let mut asked = HashSet::new();
            for summary in &listed {
                // Strictly after, decided here: the platform's own bound is not known to
                // be. A summary at or before the cursor costs no second request.
                if let (Some(since), Some(started)) = (since, started(summary)) {
                    if started <= since {
                        continue;
                    }
                }
                let id = summary
                    .get("conversation_id")
                    .and_then(Value::as_str)
                    .context("the conversations list held a row with no conversation_id")?;
                // A list that names one conversation twice is asked about it once.
                if !asked.insert(id) {
                    continue;
                }
                let record = record::record(&api.conversation(id).await?, scope)?;
                // A row is stored under the id it was listed under, or not at all.
                if record.call.id != id {
                    bail!("asked for conversation {id:?} and was handed {:?}", record.call.id);
                }
                records.push(record);
            }

            // The detail is what is stored, so the detail is what the window is held to.
            if let Some(since) = since {
                records.retain(|r| r.call.created_at.as_deref().is_some_and(|at| after(at, since)));
            }
            records.sort_by(|a, b| b.call.created_at.cmp(&a.call.created_at));
            records.truncate(window.last);
            Ok(records)
        })
    }
}

fn parse(since: &str) -> Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(since)
        .map(|at| at.with_timezone(&Utc))
        .with_context(|| format!("the window's since, {since:?}, is not an instant"))
}

fn started(summary: &Value) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp(summary.get("start_time_unix_secs")?.as_i64()?, 0)
}

fn after(at: &str, since: DateTime<Utc>) -> bool {
    DateTime::parse_from_rfc3339(at).is_ok_and(|at| at.with_timezone(&Utc) > since)
}
