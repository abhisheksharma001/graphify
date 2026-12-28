//! `graphify demo`: a dashboard to look at before there is a key or a file to give it.
//!
//! It writes one `file` org, called `demo`, holding calls that **never happened**. Every
//! one is made up by the code below — no call, no person, no platform, no recording — and
//! says so four times over: its id starts `synthetic-`, its assistant is `synthetic-…`,
//! its summary opens "Synthetic call", and its `structured` data carries
//! `"synthetic": true`. A demo that could be mistaken for somebody's Tuesday would be
//! worse than no demo.
//!
//! The calls go in through `import::run`, the same door a real file uses, so this file
//! owns no way of writing a row and inherits every refusal the import has: no request, no
//! key, no model, the same retention. That last one means the demo ages out like anything
//! else; running the command again replaces all of it with calls dated from now.
//!
//! What the data is *for* is the rule the whole dashboard rests on: a value a source did
//! not report is "—" and never 0. So the calls are not uniformly complete. One of the two
//! made-up assistants reports almost nothing — no cost, no latency, no tool calls — the
//! way a thin source would, and nothing below ever stands a zero in for a number it chose
//! not to give. `engine/tests/demo.rs` holds it to that.

use crate::db::Db;
use crate::import;
use anyhow::{bail, Result};
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde_json::{json, Map, Value};
use std::fmt;

/// The org the demo lives in.
pub const ORG: &str = "demo";

/// What every demo call's id starts with — and what lets this file tell its own calls
/// from anybody else's before it writes over an org.
pub const ID_PREFIX: &str = "synthetic-";

/// How many calls: just under the 250 a first sync asks for.
pub const CALLS: usize = 240;

/// How far back the oldest one is dated. Inside the 14-day retention cap with room to
/// spare, so the import that writes them does not also purge them.
const SPAN_DAYS: i64 = 12;

/// The assistant that reports everything, and the one that reports almost nothing.
const FULL: &str = "synthetic-front-desk";
const THIN: &str = "synthetic-after-hours";

/// What one run did.
#[derive(Debug)]
pub struct Report {
    pub import: import::Report,
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "{}", self.import)?;
        writeln!(
            f,
            "These {} calls are synthetic: made up by graphify, about no real call and no \
             real person. Every id starts `{ID_PREFIX}`.",
            self.import.imported
        )?;
        writeln!(
            f,
            "Some values are left out on purpose, so you can see how a value nobody \
             reported reads: as \"—\", never as 0."
        )?;
        write!(
            f,
            "Run `graphify serve` and choose the org `{ORG}`. The calls age out under the \
             same retention as real ones; run `graphify demo` again to refresh them."
        )
    }
}

/// Write the demo org, dated back from `now`.
///
/// Refuses an org called `demo` that holds any call this file did not make: re-running
/// replaces the demo's own rows, and must not be a way to pour made-up calls in among
/// real ones.
pub fn run(db: &mut Db, now: DateTime<Utc>) -> Result<Report> {
    if let Some(org) = db.org_by_name(ORG)? {
        let foreign: i64 = db.conn().query_row(
            "SELECT count(*) FROM calls WHERE org_id = ?1 AND substr(id, 1, ?2) != ?3",
            rusqlite::params![org.id, ID_PREFIX.len() as i64, ID_PREFIX],
            |r| r.get(0),
        )?;
        if foreign > 0 {
            bail!(
                "org {ORG} already holds {foreign} calls that `graphify demo` did not make, \
                 and synthetic calls are never mixed in with real ones; nothing was written"
            );
        }
    }
    let text = Value::Array(dataset(now)).to_string();
    Ok(Report {
        import: import::run(db, ORG, &text, true)?,
    })
}

/// The calls, as call records v1 (`docs/spec.md`, S-102). The same `now` gives the same
/// calls: there is no randomness here, only a fixed sequence.
pub fn dataset(now: DateTime<Utc>) -> Vec<Value> {
    let mut dice = Dice(0x5EED_CA11);

    // Uneven gaps between calls, in busy stretches and quiet ones, then squeezed to fit
    // the span: a flat twenty a day is a chart of nothing.
    let mut pace = 1;
    let gaps: Vec<i64> = (0..CALLS)
        .map(|i| {
            if i % 12 == 0 {
                pace = 1 + dice.below(4) as i64;
            }
            pace * (20 + dice.below(110) as i64)
        })
        .collect();
    let total: i64 = gaps.iter().sum();
    let span = Duration::days(SPAN_DAYS).num_seconds() - 30 * 60;

    let mut out = Vec::with_capacity(CALLS);
    let mut walked = 0;
    for (i, gap) in gaps.iter().enumerate() {
        walked += gap;
        let ago = 30 * 60 + walked * span / total;
        out.push(call(i + 1, now - Duration::seconds(ago), &mut dice));
    }
    out
}

/// How a made-up call went. The reasons are this file's own words, not any platform's.
struct Story {
    reason: Option<(&'static str, &'static str)>,
    seconds: (u64, u64),
    said: &'static [(&'static str, &'static str)],
    /// `(name, failed)`. `None` is "the source did not report tool calls"; `Some(&[])` is
    /// "it reported that there were none", which is a different thing and is a 0.
    tools: Option<&'static [(&'static str, bool)]>,
    transferred: Option<bool>,
    succeeded: Option<bool>,
    intent: &'static str,
    what: &'static str,
}

const BOOKED: Story = Story {
    reason: Some(("agent_ended", "assistant")),
    seconds: (95, 260),
    said: &[
        ("agent", "Thanks for calling the demo clinic. How can I help?"),
        ("user", "I'd like to book an appointment for next week."),
        ("agent", "I can do that. Is Tuesday at ten all right?"),
        ("user", "Tuesday at ten works."),
        ("agent", "You're booked for Tuesday at ten. Anything else?"),
        ("user", "No, that's all. Thank you."),
    ],
    tools: Some(&[("lookupBooking", false), ("bookAppointment", false)]),
    transferred: Some(false),
    succeeded: Some(true),
    intent: "book",
    what: "the caller booked an appointment",
};

const HANDED_OVER: Story = Story {
    reason: Some(("handed_to_human", "assistant")),
    seconds: (40, 120),
    said: &[
        ("agent", "Thanks for calling the demo clinic. How can I help?"),
        ("user", "I need to speak to a person, please."),
        ("agent", "Of course. I'll put you through to the front desk now."),
    ],
    tools: Some(&[("transferToHuman", false)]),
    transferred: Some(true),
    succeeded: Some(true),
    intent: "human",
    what: "the caller asked for a person and was put through",
};

const HANDOVER_FAILED: Story = Story {
    reason: Some(("transfer_failed", "transfer-error")),
    seconds: (45, 150),
    said: &[
        ("agent", "Thanks for calling the demo clinic. How can I help?"),
        ("user", "Can I talk to a human?"),
        ("agent", "Let me transfer you. One moment."),
        ("agent", "I'm sorry, I couldn't reach the front desk."),
        ("user", "This is the second time. Forget it."),
    ],
    tools: Some(&[("transferToHuman", true)]),
    transferred: Some(false),
    succeeded: Some(false),
    intent: "human",
    what: "the caller asked for a person and the transfer failed",
};

const COULD_NOT_BOOK: Story = Story {
    reason: Some(("caller_hung_up", "customer")),
    seconds: (80, 210),
    said: &[
        ("agent", "Thanks for calling the demo clinic. How can I help?"),
        ("user", "I want to book an appointment."),
        ("agent", "Sure. What day suits you?"),
        ("user", "Friday morning."),
        ("agent", "I'm having trouble reaching the calendar. Could you try again later?"),
        ("user", "I just want to book. Never mind."),
    ],
    tools: Some(&[("lookupBooking", false), ("bookAppointment", true)]),
    transferred: Some(false),
    succeeded: Some(false),
    intent: "book",
    what: "the caller tried to book and the booking tool failed",
};

const LEFT_EARLY: Story = Story {
    reason: Some(("caller_hung_up", "customer")),
    seconds: (6, 25),
    said: &[
        ("agent", "Thanks for calling the demo clinic. How can I help?"),
        ("user", "Sorry, wrong number."),
    ],
    tools: Some(&[]),
    transferred: Some(false),
    succeeded: Some(false),
    intent: "none",
    what: "the caller hung up straight away",
};

const WENT_QUIET: Story = Story {
    reason: Some(("silence_timeout", "timeout")),
    seconds: (30, 60),
    said: &[
        ("agent", "Thanks for calling the demo clinic. How can I help?"),
        ("agent", "Are you still there?"),
    ],
    tools: Some(&[]),
    transferred: Some(false),
    succeeded: Some(false),
    intent: "none",
    what: "nobody spoke and the call timed out",
};

const MODEL_FAILED: Story = Story {
    reason: Some(("model_error", "llm-error")),
    seconds: (8, 40),
    said: &[
        ("agent", "Thanks for calling the demo clinic. How can I help?"),
        ("user", "What are your opening hours?"),
    ],
    tools: Some(&[]),
    transferred: Some(false),
    succeeded: Some(false),
    intent: "question",
    what: "the model failed mid-call",
};

const LINE_DROPPED: Story = Story {
    reason: Some(("line_dropped", "transport")),
    seconds: (15, 90),
    said: &[
        ("agent", "Thanks for calling the demo clinic. How can I help?"),
        ("user", "Hi, I was calling about my"),
    ],
    tools: Some(&[("lookupBooking", false)]),
    transferred: Some(false),
    succeeded: Some(false),
    intent: "question",
    what: "the line dropped",
};

/// A call that ended and nobody recorded why. Both `ended_reason` and `ended_group` stay
/// out: no code is no group.
const ANSWERED: Story = Story {
    reason: None,
    seconds: (35, 110),
    said: &[
        ("agent", "Thanks for calling the demo clinic. How can I help?"),
        ("user", "What are your opening hours?"),
        ("agent", "We're open nine to five, Monday to Friday."),
        ("user", "Great, thanks."),
    ],
    tools: Some(&[]),
    transferred: Some(false),
    succeeded: Some(true),
    intent: "question",
    what: "the caller's question was answered",
};

/// Which story, out of a hundred.
fn story(roll: u64) -> &'static Story {
    match roll {
        0..=34 => &BOOKED,
        35..=49 => &HANDED_OVER,
        50..=57 => &HANDOVER_FAILED,
        58..=69 => &COULD_NOT_BOOK,
        70..=84 => &LEFT_EARLY,
        85..=89 => &WENT_QUIET,
        90..=93 => &MODEL_FAILED,
        94..=97 => &LINE_DROPPED,
        _ => &ANSWERED,
    }
}

/// One call record. A key is either given a value that means something or not written at
/// all — there is no branch below that writes a 0 because it had nothing to say.
fn call(n: usize, created: DateTime<Utc>, dice: &mut Dice) -> Value {
    let story = story(dice.below(100));
    let thin = dice.below(100) < 30;
    let seconds = story.seconds.0 + dice.below(story.seconds.1 - story.seconds.0 + 1);
    let started = created + Duration::seconds(1 + dice.below(4) as i64);
    let ended = started + Duration::seconds(seconds as i64);
    let stamp = |at: DateTime<Utc>| at.to_rfc3339_opts(SecondsFormat::Millis, true);

    let mut c = Map::new();
    put(&mut c, "schema", json!("graphify.call/v1"));
    put(&mut c, "id", json!(format!("{ID_PREFIX}{n:04}")));
    put(&mut c, "created_at", json!(stamp(created)));
    put(&mut c, "started_at", json!(stamp(started)));
    put(&mut c, "ended_at", json!(stamp(ended)));
    put(&mut c, "duration_s", json!(seconds as f64));
    put(&mut c, "assistant_id", json!(if thin { THIN } else { FULL }));
    put(&mut c, "status", json!("ended"));
    put(&mut c, "summary", json!(format!("Synthetic call (graphify demo): {}.", story.what)));
    put(&mut c, "structured", json!({ "synthetic": true, "intent": story.intent }));
    put(&mut c, "turns",
        Value::Array(
            story
                .said
                .iter()
                .map(|(role, text)| json!({ "role": role, "text": text }))
                .collect(),
        ),
    );
    if let Some((reason, group)) = story.reason {
        put(&mut c, "ended_reason", json!(reason));
        put(&mut c, "ended_group", json!(group));
    }

    // The thin assistant stops here. It is a source that says when a call was, how it
    // ended and what was said, and nothing about cost, latency, tools or outcome — so on
    // every one of those charts its calls are "—".
    if thin {
        return Value::Object(c);
    }

    put(&mut c, "call_type", json!("inbound"));
    put(&mut c, "phone_number_id", json!("synthetic-line-1"));
    if let Some(flag) = story.transferred {
        put(&mut c, "transferred", json!(flag));
        if flag {
            put(&mut c, "transfer_destination", json!("synthetic-front-desk-phone"));
        }
    }
    if let Some(ok) = story.succeeded {
        put(&mut c, "success_eval", json!(ok));
    }
    if let Some(tools) = story.tools {
        let mut at = 4.0;
        let list: Vec<Value> = tools
            .iter()
            .map(|(name, failed)| {
                at += 6.0 + dice.below(12) as f64;
                json!({ "name": name, "seconds_from_start": at, "failed": failed })
            })
            .collect();
        put(&mut c, "tool_calls", Value::Array(list));
    }

    // One latency per thing the agent said. Every story has the agent speak at least
    // once, so this list is never empty.
    let slow = if story.intent == "question" { 400 } else { 0 };
    let latencies: Vec<Value> = story
        .said
        .iter()
        .filter(|(role, _)| *role == "agent")
        .map(|_| json!((650 + slow + dice.below(1400)) as f64))
        .collect();
    put(&mut c, "turn_latencies_ms", Value::Array(latencies));

    // Cost, from the length of the call. About one full call in eight has none: the bill
    // had not arrived when the record was written, which is a NULL and not a free call.
    if dice.below(8) != 0 {
        // Counted in hundredths of a cent so the parts add up to the total exactly.
        let minutes = seconds as f64 / 60.0;
        let pips = |cents_per_minute: f64| ((minutes * cents_per_minute * 100.0).round() as u64).max(1);
        let usd = |pips: u64| pips as f64 / 10_000.0;
        let parts = [
            ("cost_stt", pips(1.0)),
            ("cost_llm", pips(3.0 + dice.below(3) as f64)),
            ("cost_tts", pips(2.0)),
            ("cost_platform", pips(5.0)),
            ("cost_transport", pips(1.0)),
        ];
        for (key, part) in parts {
            put(&mut c, key, json!(usd(part)));
        }
        put(&mut c, "cost", json!(usd(parts.iter().map(|(_, part)| part).sum())));

        let said = story.said.len() as u64;
        put(&mut c, "llm_prompt_tokens", json!(900 + said * (300 + dice.below(200))));
        put(&mut c, "llm_completion_tokens", json!(said * (25 + dice.below(40))));
        put(&mut c, "tts_characters", json!(said * (40 + dice.below(60))));
    }

    Value::Object(c)
}

fn put(c: &mut Map<String, Value>, key: &str, value: Value) {
    c.insert(key.to_string(), value);
}

/// A fixed sequence of numbers that looks uneven. Not randomness, and not meant to be:
/// the demo is the same demo every time, so a screenshot of it is reproducible.
struct Dice(u64);

impl Dice {
    /// The next number, in `0..n`.
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % n
    }
}
