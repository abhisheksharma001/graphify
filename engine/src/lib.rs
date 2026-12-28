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
