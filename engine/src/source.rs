//! The seam between where calls come from and everything that reads them (D-14).
//!
//! A source hands back rows that are already normalised — the `calls` row, its
//! `tool_calls` rows, the catalog of assistants and tools — and nothing else. It does not
//! hold the database, read the clock, or know what retention is: `sync` owns all three, so
//! the `--last` / `--since` arithmetic, `synced_at` and the purge are written once and
//! every source inherits them without being able to get them wrong.
//!
//! This file names no platform and no HTTP client, and `engine/tests/source.rs` holds it
//! to that. A platform's words belong in that platform's own files under `sources/`.

use crate::db::{Assistant, Call, Tool, ToolCall};
use anyhow::Result;
use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;

/// The groups every source's own reason for a call ending is folded into (D-11). A source
/// maps its codes to these in its own file; nothing downstream sees the codes' meaning.
pub const ENDED_GROUPS: [&str; 11] = [
    "customer",
    "assistant",
    "llm-error",
    "tts-error",
    "stt-error",
    "transfer-error",
    "transport",
    "timeout",
    "start-error",
    "other",
    "unknown",
];

/// The unit of a cost that is in US dollars: what `cost_currency` holds for one.
pub const USD: &str = "USD";

/// The unit of a cost that is not money at all — a platform's own credits.
pub const CREDITS: &str = "credits";

/// Whether `unit` is something `cost_currency` may hold (S-144): an ISO 4217 code, which
/// is three capitals, or [`CREDITS`]. Not a list of currencies — a source bills in what it
/// bills in — only the shape, so `usd`, `$` and `US dollars` are refused rather than
/// stored as three more units that never add up with `USD`.
pub fn is_unit(unit: &str) -> bool {
    unit == CREDITS || (unit.len() == 3 && unit.bytes().all(|b| b.is_ascii_uppercase()))
}

/// Declares [`Field`]: one variant per column of `calls` that a source may fill, the
/// column's name, and how to ask a row whether it has one.
macro_rules! fields {
    ($($variant:ident => $column:ident,)+) => {
        /// A normalised column a source may or may not be able to report (S-108).
        ///
        /// Everything on a `calls` row except what is not the source's to say: the id and
        /// the org, which every row has, and `synced_at`, which is the caller's clock.
        ///
        /// A source declares the fields it *can* fill. That is a statement about the
        /// source, not about a call: a declared field is still `None` on a call the
        /// provider had nothing to say about, and an undeclared one is `None` on every
        /// call there will ever be. The second is what lets a screen say "this source
        /// does not report cost" instead of drawing an empty chart and leaving a reader
        /// to wonder whether the calls were free.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Field {
            $($variant,)+
        }

        impl Field {
            /// Every field there is, in the order the columns are declared.
            pub const ALL: &'static [Field] = &[$(Field::$variant,)+];

            /// The `calls` column this field is.
            pub fn column(self) -> &'static str {
                match self {
                    $(Field::$variant => stringify!($column),)+
                }
            }

            /// Whether this row has a value for the field. `Some(0.0)` is a value; `None`
            /// is the only thing that is not.
            pub fn is_filled(self, call: &Call) -> bool {
                match self {
                    $(Field::$variant => call.$column.is_some(),)+
                }
            }
        }
    };
}

/// A field goes over the API as the name of its column, which is the name everything
/// else in the API already uses for it.
impl serde::Serialize for Field {
    fn serialize<S: serde::Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(self.column())
    }
}

fields! {
    AssistantId => assistant_id,
    AssistantVersion => assistant_version,
    PhoneNumberId => phone_number_id,
    CallType => call_type,
    Status => status,
    CreatedAt => created_at,
    StartedAt => started_at,
    EndedAt => ended_at,
    DurationS => duration_s,
    // Named for what it holds rather than after the column: the column's name in camel
    // case is one provider's key, and `tests/source.rs` refuses it in this file.
    WhyEnded => ended_reason,
    EndedGroup => ended_group,
    Cost => cost,
    CostStt => cost_stt,
    CostLlm => cost_llm,
    CostTts => cost_tts,
    CostPlatform => cost_platform,
    CostTransport => cost_transport,
    CostAnalysis => cost_analysis,
    LlmPromptTokens => llm_prompt_tokens,
    LlmCompletionTokens => llm_completion_tokens,
    LlmCachedTokens => llm_cached_tokens,
    TtsCharacters => tts_characters,
    Transferred => transferred,
    TransferDestination => transfer_destination,
    ToolCalls => tool_calls,
    ToolFailures => tool_failures,
    Turns => turns,
    LatTurnAvgMs => lat_turn_avg_ms,
    LatTurnP50Ms => lat_turn_p50_ms,
    LatTurnP95Ms => lat_turn_p95_ms,
    LatModelAvgMs => lat_model_avg_ms,
    LatVoiceAvgMs => lat_voice_avg_ms,
    LatTranscriberAvgMs => lat_transcriber_avg_ms,
    LatEndpointingAvgMs => lat_endpointing_avg_ms,
    TurnLatencies => turn_latencies,
    SuccessEval => success_eval,
    Summary => summary,
    Structured => structured,
    Transcript => transcript,
    RecordingUrl => recording_url,
    Slim => slim,
    // Last, as the column is: a migration appended it (S-139).
    TurnLatenciesMs => turn_latencies_ms,
    CostCurrency => cost_currency,
}

/// Who a line of a transcript belongs to, in the only three words anything past the seam
/// knows (S-154). A source's own role names — whatever its platform calls the caller and
/// the agent — are turned into these in that source's file, by [`transcript`] or by
/// writing [`Speaker::label`] itself, and the rule engine accepts no other spelling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Speaker {
    /// The caller.
    User,
    /// The voice agent.
    Agent,
    /// Neither side: a notice the platform put in the transcript.
    System,
}

impl Speaker {
    /// What goes in front of the colon. Exactly this, in exactly this case.
    pub fn label(self) -> &'static str {
        match self {
            Speaker::User => "User",
            Speaker::Agent => "AI",
            Speaker::System => "System",
        }
    }

    /// The speaker a normalised line's head names, or `None` for anything else —
    /// including a synonym, and including the right word in the wrong case.
    pub fn of_label(head: &str) -> Option<Speaker> {
        [Speaker::User, Speaker::Agent, Speaker::System].into_iter().find(|s| s.label() == head)
    }
}

/// One line a speaker said, as the `transcript` column holds it.
pub fn line(speaker: Speaker, text: &str) -> String {
    format!("{}: {text}", speaker.label())
}

/// A source's own `Speaker: line` text with every speaker rewritten to ours.
///
/// `who` is the source's mapping from what it writes before the colon to a [`Speaker`];
/// it is handed the head trimmed and nothing else is done to it, so case is the source's
/// to decide. A line whose head `who` does not know is left exactly as it is: it is a
/// sentence with a colon in it, or the rest of the turn above, and it belongs to whoever
/// was speaking. Nothing is dropped and nothing is guessed.
pub fn transcript(raw: &str, who: impl Fn(&str) -> Option<Speaker>) -> String {
    raw.lines()
        .map(|row| match row.split_once(':') {
            Some((head, rest)) => match who(head.trim()) {
                Some(speaker) => line(speaker, rest.trim()),
                None => row.to_string(),
            },
            None => row.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// What a source's methods return. Spelled out by hand for the reason `decide.rs` gives:
/// `async fn` in a trait is not `dyn`-compatible, and which source an org uses is decided
/// at run time. Not `Send`: `sync` runs a source on the thread that holds the database.
pub type Pending<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + 'a>>;

/// What [`Source::check`] returns. Unlike [`Pending`] it borrows nothing and is `Send`:
/// the API asks this from a handler, which builds the question while it holds the
/// database and waits for the answer after it has let go.
pub type Probe = Pin<Box<dyn Future<Output = Result<Checked>> + Send>>;

/// What one cheap read of an account proved (S-109): that the key opens it, and how many
/// assistants it could see there. A source with no such notion says zero.
#[derive(Debug, PartialEq, Eq)]
pub struct Checked {
    pub assistants: usize,
}

/// One call, normalised: the row and the tool invocations that belong to it.
///
/// A field the source did not report is `None`. Never 0, never an empty string standing
/// in for one — the row is written as it is handed over, so a default invented here is a
/// number on a chart.
#[derive(Debug)]
pub struct Record {
    pub call: Call,
    pub tools: Vec<ToolCall>,
}

/// Which calls are wanted. `sync` has already turned `--last` and `--since` into these.
#[derive(Debug, Default)]
pub struct Window {
    /// Stop once this many calls have been collected. Never zero: `sync` does not ask.
    pub last: usize,
    /// Only calls created strictly after this RFC 3339 instant.
    pub since: Option<String>,
}

/// What a source needs to know about the org it is reading for.
#[derive(Debug)]
pub struct Scope<'a> {
    /// Stamped on every row the source returns.
    pub org_id: i64,
    /// Names of the org's tools that hand a call to somebody else, as the stored catalog
    /// has them. A source whose own data says outright that a call was transferred can
    /// ignore this.
    pub transfer_tools: &'a HashSet<String>,
}

/// The org's tools and assistants, normalised. `fetched_at` is left `None`: the caller
/// owns the clock.
#[derive(Debug, Default)]
pub struct Catalog {
    pub tools: Vec<Tool>,
    pub assistants: Vec<Assistant>,
}

/// Somewhere calls come from.
pub trait Source {
    /// The word `orgs.provider` holds for an org that uses this source.
    fn provider(&self) -> &'static str;

    /// The fields this source can fill (S-108). Anything not listed is NULL on every call
    /// it will ever hand over, and `engine/tests/reports.rs` holds each source to its list
    /// in both directions.
    fn reports(&self) -> &'static [Field];

    /// Every tool and assistant the org has, in the order the source lists them. A source
    /// with no such notion returns an empty catalog, which is not an error.
    fn catalog(&self, org_id: i64) -> Pending<'_, Catalog>;

    /// "Is this key any good": one cheap read of the account, tried once (S-109).
    ///
    /// A read, and of something small. Never a write, never a request that is billed,
    /// never a model call — a button on a settings screen must not be able to spend
    /// money. An account that refuses the key is an `Err` carrying the provider's own
    /// words, which never include the key: it travels in a header.
    fn check(&self) -> Probe;

    /// The calls in `window`, newest first.
    fn calls<'a>(&'a self, window: &'a Window, scope: &'a Scope<'a>) -> Pending<'a, Vec<Record>>;
}
