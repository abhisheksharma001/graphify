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

/// What a source's methods return. Spelled out by hand for the reason `decide.rs` gives:
/// `async fn` in a trait is not `dyn`-compatible, and which source an org uses is decided
/// at run time. Not `Send`: `sync` runs a source on the thread that holds the database.
pub type Pending<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + 'a>>;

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

    /// Every tool and assistant the org has, in the order the source lists them. A source
    /// with no such notion returns an empty catalog, which is not an error.
    fn catalog(&self, org_id: i64) -> Pending<'_, Catalog>;

    /// The calls in `window`, newest first.
    fn calls<'a>(&'a self, window: &'a Window, scope: &'a Scope<'a>) -> Pending<'a, Vec<Record>>;
}
