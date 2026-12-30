//! Vapi as a [`Source`]: the read-only client in `vapi.rs`, the extractor in `extract.rs`
//! and the catalog mapping below, behind the seam.
//!
//! This is one of the files allowed to know Vapi's vocabulary. It makes no request of its
//! own — every one goes through `vapi.rs`, which is the file `engine/tests/outbound.rs`
//! holds to GET.

use crate::db::{Assistant, Db, Org, Tool};
use crate::extract::{at, extract, sha256_hex, str_at};
use crate::secrets::Secrets;
use crate::source::{Catalog, Checked, Field, Pending, Probe, Record, Scope, Source, Window};
use crate::vapi::{fetch_all_at, fetch_calls_at, FetchOpts, Retry, DEFAULT_BASE};
use anyhow::{bail, Result};
use serde_json::Value;

/// What `orgs.provider` holds, and the name the org's key is stored under.
pub const NAME: &str = "vapi";

/// One key per org, stored under the provider's own name.
pub const KIND: super::Kind = super::Kind {
    provider: NAME,
    secrets: &[NAME],
    reports: REPORTS,
    catalog: true,
    proven: true,
    per_turn: Some(crate::extract::per_turn),
    env: &[(NAME, "VAPI_API_KEY")],
};

/// Every column but one: the schema was drawn from this provider's payload. The one left
/// out is the normalised per-turn list (S-139). This provider's per-turn data goes into
/// `turn_latencies` in its own shape, and its average is the provider's own figure rather
/// than one worked out from a list, so a list written here could not be read back into
/// the same summary.
const REPORTS: &[Field] = &[
    Field::AssistantId,
    Field::AssistantVersion,
    Field::PhoneNumberId,
    Field::CallType,
    Field::Status,
    Field::CreatedAt,
    Field::StartedAt,
    Field::EndedAt,
    Field::DurationS,
    Field::WhyEnded,
    Field::EndedGroup,
    Field::Cost,
    Field::CostStt,
    Field::CostLlm,
    Field::CostTts,
    Field::CostPlatform,
    Field::CostTransport,
    Field::CostAnalysis,
    Field::LlmPromptTokens,
    Field::LlmCompletionTokens,
    Field::LlmCachedTokens,
    Field::TtsCharacters,
    Field::Transferred,
    Field::TransferDestination,
    Field::ToolCalls,
    Field::ToolFailures,
    Field::Turns,
    Field::LatTurnAvgMs,
    Field::LatTurnP50Ms,
    Field::LatTurnP95Ms,
    Field::LatModelAvgMs,
    Field::LatVoiceAvgMs,
    Field::LatTranscriberAvgMs,
    Field::LatEndpointingAvgMs,
    Field::TurnLatencies,
    Field::SuccessEval,
    Field::Summary,
    Field::Structured,
    Field::Transcript,
    Field::RecordingUrl,
    Field::Slim,
    // Skipping `TurnLatenciesMs` (S-139), which is not this source's to fill.
    Field::CostCurrency,
];

pub struct Vapi {
    base: String,
    key: String,
    retry: Retry,
}

impl Vapi {
    /// Against an explicit base, so a test can point at a mock.
    pub fn at(base: impl Into<String>, key: impl Into<String>) -> Self {
        Vapi {
            base: base.into(),
            key: key.into(),
            retry: Retry::default(),
        }
    }

    /// Against the real API with the org's own key: the environment first, then the
    /// encrypted store. The key is exposed once, into this struct, and is never returned.
    pub fn stored(db: &Db, secrets: &Secrets, org: &Org) -> Result<Self> {
        Vapi::stored_at(db, secrets, org, DEFAULT_BASE)
    }

    /// The same, against an explicit base: the org's real key, somewhere other than the
    /// real API. What lets a test of the whole path aim at a mock.
    pub fn stored_at(db: &Db, secrets: &Secrets, org: &Org, base: &str) -> Result<Self> {
        match secrets.get(db, Some(org.id), NAME)? {
            Some(key) => Ok(Vapi::at(base, key.expose())),
            None => bail!(
                "no Vapi key for org {}: set VAPI_API_KEY or store one via the API",
                org.name
            ),
        }
    }
}

impl Source for Vapi {
    fn provider(&self) -> &'static str {
        NAME
    }

    fn reports(&self) -> &'static [Field] {
        KIND.reports
    }

    /// One `GET /assistant`, tried once. The retry policy that serves a sync well would
    /// leave a settings screen spinning for fifteen seconds on a dead endpoint.
    fn check(&self) -> Probe {
        let (base, key) = (self.base.clone(), self.key.clone());
        Box::pin(async move {
            let once = Retry { max: 0, base_ms: 0 };
            let assistants = fetch_all_at(&base, &key, "assistant", once).await?.len();
            Ok(Checked { assistants })
        })
    }

    fn catalog(&self, org_id: i64) -> Pending<'_, Catalog> {
        Box::pin(async move {
            let (base, key, retry) = (&self.base, &self.key, self.retry);

            let tools = fetch_all_at(base, key, "tool", retry)
                .await?
                .iter()
                .filter_map(|raw| tool_row(raw, org_id))
                .collect();

            let mut raw = fetch_all_at(base, key, "assistant", retry).await?;
            raw.extend(squad_assistants(
                &fetch_all_at(base, key, "squad", retry).await?,
            ));
            let assistants = raw
                .iter()
                .filter_map(|one| assistant_row(one, org_id))
                .collect();

            Ok(Catalog { tools, assistants })
        })
    }

    fn calls<'a>(&'a self, window: &'a Window, scope: &'a Scope<'a>) -> Pending<'a, Vec<Record>> {
        Box::pin(async move {
            let fetch = FetchOpts {
                last: window.last,
                since: window.since.clone(),
                ..FetchOpts::default()
            };
            fetch_calls_at(&self.base, &self.key, &fetch, self.retry)
                .await?
                .iter()
                .map(|raw| {
                    let (call, tools) = extract(raw, scope.org_id, scope.transfer_tools)?;
                    Ok(Record { call, tools })
                })
                .collect()
        })
    }
}

/// A tool without an id cannot be keyed on, and an assistant's `toolIds` could never
/// point at it, so it is dropped rather than stored under a made-up key.
fn tool_row(raw: &Value, org_id: i64) -> Option<Tool> {
    let kind = str_at(raw, &["type"]);
    Some(Tool {
        id: str_at(raw, &["id"])?,
        org_id,
        name: str_at(raw, &["function", "name"]),
        is_transfer: kind.as_deref() == Some("transferCall"),
        kind,
        // The caller owns the clock.
        fetched_at: None,
    })
}

fn assistant_row(raw: &Value, org_id: i64) -> Option<Assistant> {
    let system_prompt = system_prompt(raw);
    Some(Assistant {
        id: str_at(raw, &["id"])?,
        org_id,
        name: str_at(raw, &["name"]),
        version: str_at(raw, &["latestVersion"]),
        model_provider: str_at(raw, &["model", "provider"]),
        model: str_at(raw, &["model", "model"]),
        voice_provider: str_at(raw, &["voice", "provider"]),
        transcriber_provider: str_at(raw, &["transcriber", "provider"]),
        transcriber_model: str_at(raw, &["transcriber", "model"]),
        // An assistant with no system prompt has no hash either. Hashing the empty string
        // would give every prompt-less assistant the same fingerprint.
        prompt_sha256: system_prompt.as_deref().map(sha256_hex),
        system_prompt,
        first_message: str_at(raw, &["firstMessage"]),
        tool_ids: json_at(raw, &["model", "toolIds"]),
        structured_schema: structured_schema(raw),
        // The caller owns the clock.
        fetched_at: None,
    })
}

/// The first `system` message on the model. Vapi allows several, but only the first one
/// is the assistant's instructions; the rest are few-shot turns.
fn system_prompt(raw: &Value) -> Option<String> {
    at(raw, &["model", "messages"])?
        .as_array()?
        .iter()
        .find(|m| str_at(m, &["role"]).as_deref() == Some("system"))
        .and_then(|m| str_at(m, &["content"]))
}

/// The structured-data schema, or NULL when the plan is switched off. A disabled plan can
/// still carry a leftover schema, and storing it would promise columns nothing fills.
fn structured_schema(raw: &Value) -> Option<String> {
    let plan = at(raw, &["analysisPlan", "structuredDataPlan"])?;
    if plan.get("enabled").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    json_at(plan, &["schema"])
}

/// Squad members can carry a whole assistant inline instead of referring to one by id.
/// Only the ones that came with an id are storable — an inline-only assistant has nothing
/// to key a row on, and no call ever names it either.
fn squad_assistants(squads: &[Value]) -> Vec<Value> {
    squads
        .iter()
        .filter_map(|s| at(s, &["members"])?.as_array())
        .flatten()
        .filter(|m| str_at(m, &["assistant", "id"]).is_some())
        .filter_map(|m| m.get("assistant").cloned())
        .collect()
}

fn json_at(v: &Value, path: &[&str]) -> Option<String> {
    Some(at(v, path)?.to_string())
}
