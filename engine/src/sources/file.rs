//! The `file` provider: an org whose calls arrive by `graphify import` rather than by a
//! pull. As a [`Source`] it has nothing to fetch — which is the point of making it one.
//! `sync` over a `file` org asks for nothing, writes nothing, and then does everything
//! else it does for any org: retention, and the rules re-run. An imported org therefore
//! ages out on the same schedule as a pulled one, without a second code path to forget.
//!
//! No key, no client, no request. `engine/tests/outbound.rs` treats this as an ordinary
//! file, and it is one.

use crate::source::{Catalog, Field, Pending, Probe, Record, Scope, Source, Window};

/// What `orgs.provider` holds for an org that is filled by import.
pub const NAME: &str = "file";

/// A file has no account to read, so an org filled from one holds no key.
pub const KIND: super::Kind = super::Kind {
    provider: NAME,
    secrets: &[],
    reports: REPORTS,
    // A file is calls and nothing else: no agent to list, no prompt to read.
    catalog: false,
    proven: true,
    // Its per-turn latency is the normalised list, which needs no reader of its own.
    per_turn: None,
    env: &[],
};

/// What a `graphify.call/v1` record can carry (S-102), `slim`, which is the call's
/// timeline and is made from the record's turns and tool calls (S-110), and the per-turn
/// latency list as the record sent it (S-139). Not here: the four component latencies and
/// the provider-shaped per-turn blob, which the format has no key for.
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
    Field::SuccessEval,
    Field::Summary,
    Field::Structured,
    Field::Transcript,
    Field::RecordingUrl,
    Field::Slim,
    Field::TurnLatenciesMs,
    Field::CostCurrency,
];

pub struct File;

impl Source for File {
    fn provider(&self) -> &'static str {
        NAME
    }

    fn reports(&self) -> &'static [Field] {
        KIND.reports
    }

    fn catalog(&self, _org_id: i64) -> Pending<'_, Catalog> {
        Box::pin(async { Ok(Catalog::default()) })
    }

    /// There is no account, so there is nothing to ask and no way for the answer to be
    /// "yes". Said as an error rather than as a success that proved nothing.
    fn check(&self) -> Probe {
        Box::pin(async {
            anyhow::bail!("this org's source takes no key, so there is no connection to test")
        })
    }

    fn calls<'a>(&'a self, _: &'a Window, _: &'a Scope<'a>) -> Pending<'a, Vec<Record>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}
