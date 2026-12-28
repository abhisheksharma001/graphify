//! Engine internals. Lives in a library target so `engine/tests/` can reach it;
//! `main.rs` is the thin CLI shell on top.

pub mod ask;
pub mod assistants;
pub mod auth;
pub mod bland;
pub mod compare;
pub mod copy;
pub mod csv;
pub mod db;
pub mod decide;
pub mod demo;
pub mod doctor;
pub mod ended_reason;
pub mod export;
pub mod extract;
pub mod import;
pub mod jev;
pub mod jobs;
pub mod latency;
pub mod livekit;
pub mod mcp;
pub mod notices;
pub mod origin;
pub mod queries;
pub mod regression;
pub mod rules;
pub mod schedule;
pub mod secrets;
pub mod server;
pub mod source;
pub mod sources;
pub mod sync;
pub mod timeline;
pub mod twilio;
pub mod ui;
pub mod vapi;

/// The clock, in one place, so the modules that stamp rows do not each own one and the
/// pure ones (`extract`) can go on owning none. Same shape as a normalised call's own timestamps, so a
/// `synced_at` or a `fetched_at` compares directly against a `created_at`.
pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// The longest piece of what a caller sent that is said back to them, in characters
/// (S-181, S-184). A refusal quotes what it refused so the person can see which value was
/// meant; it does not repeat a megabyte of it. One number for every refusal: a header the
/// API would not answer, a cell or a key in a file it would not import.
pub const SHOWN: usize = 80;

/// A piece of a request or a file quoted back in a refusal: at most [`SHOWN`] characters
/// and then how long the whole was, with anything that is not printable escaped. What was
/// sent is the sender's; how much of it is repeated is not.
pub fn shown(text: &str) -> String {
    match cut(text) {
        Some((head, length)) => format!("{head:?}… ({length} characters)"),
        None => format!("{text:?}"),
    }
}

/// [`shown`] for text that is already written the way it should be read — a value as the
/// JSON it was sent as, a number as its digits — and so is cut and not quoted again.
pub fn clipped(text: &str) -> String {
    match cut(text) {
        Some((head, length)) => format!("{head}… ({length} characters)"),
        None => text.to_string(),
    }
}

/// The first [`SHOWN`] characters of a text longer than that, and how many it has.
fn cut(text: &str) -> Option<(&str, usize)> {
    let (end, _) = text.char_indices().nth(SHOWN)?;
    Some((&text[..end], text.chars().count()))
}

/// `text` if it is at most `most` characters long. A longer one keeps its first three
/// quarters and its last quarter of that, with how long the whole was in between: for a
/// sentence that quotes something at length, the beginning says what it is about and the
/// end what was wrong.
pub fn shortened(text: &str, most: usize) -> String {
    let Some((head_end, _)) = text.char_indices().nth(most) else {
        return text.to_string();
    };
    let (keep_head, keep_tail) = (most - most / 4, most / 4);
    let head_end = text.char_indices().nth(keep_head).map_or(head_end, |(at, _)| at);
    let tail_start = match keep_tail {
        0 => text.len(),
        n => text.char_indices().rev().nth(n - 1).map_or(text.len(), |(at, _)| at),
    };
    format!(
        "{} … ({} characters in all) … {}",
        &text[..head_end],
        text.chars().count(),
        &text[tail_start..]
    )
}
