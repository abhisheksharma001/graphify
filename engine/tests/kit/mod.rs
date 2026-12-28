//! The conformance kit (S-161): what every [`Source`] owes the seam, as checks a new
//! connector's test file runs against its own fixture.
//!
//! Use it from a test file with `mod kit;` and
//! `assert_eq!(kit::check(&source, &window, &scope).await, Vec::<String>::new())`.
//! `docs/connectors.md` says where that goes.
//!
//! It checks the *shape* of what a source hands over — the rules in "The normalised call
//! record" in `docs/spec.md` that hold for every source, whatever it reads. It cannot
//! check that a number is the right number, that a reason was put in the right group, or
//! that a value the platform did not send came out as `None` rather than as a default:
//! those need the platform's own fixture and are the connector's own tests. And it does
//! not know which columns a source claims to fill; that list is S-108 and is not built.
//!
//! Every check has a test in `engine/tests/conformance.rs` that hands it a record made to
//! break it. A check that has only ever seen conforming sources has never been seen to
//! fail.

use chrono::DateTime;
use graphify::db::Call;
use graphify::source::{Catalog, Record, Scope, Source, Speaker, Window, ENDED_GROUPS};
use std::collections::HashSet;

/// Ask `source` for its catalog and its calls, and say everything that is wrong with
/// either. Empty means it conforms. A source that returns an error is itself a fault here:
/// the kit is run against a fixture, and a fixture is expected to parse.
pub async fn check(source: &dyn Source, window: &Window, scope: &Scope<'_>) -> Vec<String> {
    let mut out = Vec::new();
    match source.catalog(scope.org_id).await {
        Ok(catalog) => out.extend(catalog_faults(&catalog, scope.org_id)),
        Err(e) => out.push(format!("catalog failed: {e:#}")),
    }
    match source.calls(window, scope).await {
        Ok(records) => out.extend(record_faults(&records, window, scope)),
        Err(e) => out.push(format!("calls failed: {e:#}")),
    }
    out
}

/// What is wrong with a page of records, given what was asked for.
pub fn record_faults(records: &[Record], window: &Window, scope: &Scope<'_>) -> Vec<String> {
    let mut out = Vec::new();

    if records.len() > window.last {
        out.push(format!(
            "{} records came back for a window of {}",
            records.len(),
            window.last
        ));
    }

    let mut ids = HashSet::new();
    let mut previous: Option<&str> = None;
    for Record { call, tools } in records {
        let mut say = |what: String| out.push(format!("call {:?}: {what}", call.id));

        if call.id.trim().is_empty() {
            say("has no id".into());
        }
        if !ids.insert(call.id.as_str()) {
            say("appears twice in one page".into());
        }
        if call.org_id != scope.org_id {
            say(format!("is stamped org {}, not the scope's {}", call.org_id, scope.org_id));
        }
        // The caller owns the clock: `sync::store` stamps this once for the whole page.
        if call.synced_at.is_some() {
            say("has synced_at set; the source does not own the clock".into());
        }

        // Retention deletes by `created_at`, and a row without one is never deleted.
        match call.created_at.as_deref() {
            None => say("has no created_at, so retention could never remove it".into()),
            Some(at) => {
                if let Some(since) = window.since.as_deref() {
                    if at <= since {
                        say(format!("was created at {at}, not after the window's {since}"));
                    }
                }
                if previous.is_some_and(|newer| at > newer) {
                    say("is newer than the record before it; a page is newest first".into());
                }
                previous = Some(at);
            }
        }
        for (name, value) in [
            ("created_at", &call.created_at),
            ("started_at", &call.started_at),
            ("ended_at", &call.ended_at),
        ] {
            if let Some(at) = value.as_deref().filter(|at| !is_instant(at)) {
                say(format!("{name} is {at:?}, not a UTC instant like 2026-01-02T03:04:05.678Z"));
            }
        }

        match (call.ended_reason.as_deref(), call.ended_group.as_deref()) {
            (_, Some(group)) if !ENDED_GROUPS.contains(&group) => {
                say(format!("ended_group is {group:?}, which is not one of the eleven"));
            }
            (Some(reason), None) => {
                say(format!("has ended_reason {reason:?} and no ended_group; unmapped is `other`"));
            }
            _ => {}
        }

        if let Some(url) = call.recording_url.as_deref() {
            if !(url.starts_with("https://") || url.starts_with("http://")) {
                say("recording_url is not an http(s) URL; audio itself is never stored".into());
            }
        }

        for (name, value) in amounts(call) {
            if value.is_some_and(|v| !v.is_finite() || v < 0.0) {
                say(format!("{name} is {value:?}; an amount is finite and not negative, or NULL"));
            }
        }

        match call.tool_calls {
            Some(n) if n != tools.len() as i64 => {
                say(format!("tool_calls says {n} and {} tool rows came with it", tools.len()));
            }
            None if !tools.is_empty() => {
                say(format!("has {} tool rows and a NULL tool_calls count", tools.len()));
            }
            _ => {}
        }
        if let (Some(failed), Some(n)) = (call.tool_failures, call.tool_calls) {
            if failed > n {
                say(format!("tool_failures is {failed}, more than its {n} tool calls"));
            }
        }

        // S-154: the speakers are ours. A transcript in which nobody is `User`, `AI` or
        // `System` is one the rule engine reads as a single turn nobody claimed, so every
        // rule that asks who said a thing answers "no" on it without complaint.
        if let Some(text) = call.transcript.as_deref().filter(|t| !t.trim().is_empty()) {
            let labelled = text.lines().any(|row| {
                row.split_once(':').is_some_and(|(head, _)| Speaker::of_label(head).is_some())
            });
            if !labelled {
                say("has a transcript with no `User:`, `AI:` or `System:` line".into());
            }
        }

        for (name, value) in [("structured", &call.structured), ("slim", &call.slim)] {
            if let Some(text) = value.as_deref() {
                if serde_json::from_str::<serde_json::Value>(text).is_err() {
                    say(format!("{name} is not JSON"));
                }
            }
        }
    }
    out
}

/// What is wrong with a catalog.
pub fn catalog_faults(catalog: &Catalog, org_id: i64) -> Vec<String> {
    let mut out = Vec::new();
    let rows = catalog
        .tools
        .iter()
        .map(|t| ("tool", &t.id, t.org_id, &t.fetched_at))
        .chain(
            catalog
                .assistants
                .iter()
                .map(|a| ("assistant", &a.id, a.org_id, &a.fetched_at)),
        );
    for (kind, id, org, fetched_at) in rows {
        if id.trim().is_empty() {
            out.push(format!("a {kind} has no id"));
        }
        if org != org_id {
            out.push(format!("{kind} {id:?} is stamped org {org}, not {org_id}"));
        }
        if fetched_at.is_some() {
            out.push(format!("{kind} {id:?} has fetched_at set; the source does not own the clock"));
        }
    }
    out
}

/// Fixed width, UTC, milliseconds: `2026-01-02T03:04:05.678Z`. String order is then time
/// order, which `sync`'s cursor and every `ORDER BY created_at` rest on.
fn is_instant(at: &str) -> bool {
    // `T` is checked by hand: the parser below also takes a space there, and a string
    // with a space sorts before every string with a `T`, whatever the two times are.
    at.len() == 24
        && at.ends_with('Z')
        && at.as_bytes()[10] == b'T'
        && at.as_bytes()[19] == b'.'
        && DateTime::parse_from_rfc3339(at).is_ok()
}

/// Every column that is an amount of something: seconds, dollars, tokens, milliseconds, a
/// count. None of them can be negative, and none can be NaN.
fn amounts(c: &Call) -> Vec<(&'static str, Option<f64>)> {
    let int = |v: Option<i64>| v.map(|n| n as f64);
    vec![
        ("duration_s", c.duration_s),
        ("cost", c.cost),
        ("cost_stt", c.cost_stt),
        ("cost_llm", c.cost_llm),
        ("cost_tts", c.cost_tts),
        ("cost_platform", c.cost_platform),
        ("cost_transport", c.cost_transport),
        ("cost_analysis", c.cost_analysis),
        ("llm_prompt_tokens", int(c.llm_prompt_tokens)),
        ("llm_completion_tokens", int(c.llm_completion_tokens)),
        ("llm_cached_tokens", int(c.llm_cached_tokens)),
        ("tts_characters", int(c.tts_characters)),
        ("tool_calls", int(c.tool_calls)),
        ("tool_failures", int(c.tool_failures)),
        ("turns", int(c.turns)),
        ("lat_turn_avg_ms", c.lat_turn_avg_ms),
        ("lat_turn_p50_ms", c.lat_turn_p50_ms),
        ("lat_turn_p95_ms", c.lat_turn_p95_ms),
        ("lat_model_avg_ms", c.lat_model_avg_ms),
        ("lat_voice_avg_ms", c.lat_voice_avg_ms),
        ("lat_transcriber_avg_ms", c.lat_transcriber_avg_ms),
        ("lat_endpointing_avg_ms", c.lat_endpointing_avg_ms),
    ]
}
