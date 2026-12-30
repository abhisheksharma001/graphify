//! What each turn of a call waited on, in graphify's own words (S-173).
//!
//! A source may report latency per turn in one of two columns: `turn_latencies_ms`, the
//! list of turn totals as it was received (S-139), or `turn_latencies`, a provider's own
//! per-turn objects in that provider's spelling. This file turns whichever a call holds
//! into one shape, and it is the only reader either column has outside an export.
//!
//! **The declaration decides what is read, and nothing is filled in.** A column is read
//! only when the call's source declares it (S-108). A component is passed on only when the
//! source declares that component's column, and only on the turns that carry a number for
//! it. Everything else is `None` — written as `null`, drawn as nothing. A total is never
//! made by adding components up, and a component is never made by taking them from a
//! total: a turn says what its source said about it.
//!
//! This file names no provider. A provider's per-turn objects are read by a function in
//! that provider's own file, reached through its [`Kind`].

use crate::source::Field;
use crate::sources::Kind;
use serde::Serialize;
use serde_json::Value;

/// One turn: how long the caller waited for the agent, and what that wait was spent on.
/// All five keys are always written; `null` is "this source did not report it".
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Turn {
    /// The whole wait, as the source reported it.
    pub turn_ms: Option<f64>,
    pub transcriber_ms: Option<f64>,
    pub endpointing_ms: Option<f64>,
    pub model_ms: Option<f64>,
    pub voice_ms: Option<f64>,
}

/// A provider's own reader for what its calls store in `turn_latencies`. `None` from it
/// is "this is not what I wrote".
pub type Reader = fn(&str) -> Option<Vec<Turn>>;

/// A call's turns, from whichever per-turn column its source declares.
///
/// `None` is "no per-turn latency was reported for this call": the source is unknown, it
/// declares neither column, the column is NULL on this call, or what is stored there
/// cannot be read as what it should be. `Some(vec![])` is a list that was received and
/// was empty.
pub fn turns(kind: Option<&Kind>, list: Option<&str>, own: Option<&str>) -> Option<Vec<Turn>> {
    let kind = kind?;
    let declares = |field: Field| kind.reports.contains(&field);

    if declares(Field::TurnLatenciesMs) {
        if let Some(text) = list {
            // All of it or none of it: a list with something in it that is not a number
            // is not a list of latencies, and its other entries are not trusted either.
            let values: Vec<Value> = serde_json::from_str(text).ok()?;
            return values
                .iter()
                .map(|v| v.as_f64().map(|ms| Turn { turn_ms: Some(ms), ..Turn::default() }))
                .collect();
        }
    }
    if declares(Field::TurnLatencies) {
        let mut turns = (kind.per_turn?)(own?)?;
        for turn in &mut turns {
            for (field, value) in [
                (Field::LatTranscriberAvgMs, &mut turn.transcriber_ms),
                (Field::LatEndpointingAvgMs, &mut turn.endpointing_ms),
                (Field::LatModelAvgMs, &mut turn.model_ms),
                (Field::LatVoiceAvgMs, &mut turn.voice_ms),
            ] {
                if !declares(field) {
                    *value = None;
                }
            }
        }
        return Some(turns);
    }
    None
}
