//! S-108: what a source says it can report, held against what it does report.
//!
//! A source declares the normalised columns it can fill. The declaration is checked in
//! both directions, per source, against that source's own fixture:
//!
//! - **it never fills a column it did not declare** — an undeclared column is one a screen
//!   is entitled to call "not reported by this source", and a value turning up in it would
//!   make that a lie on exactly the calls somebody is looking at;
//! - **every column it declares is filled somewhere in its fixture** — a declaration with
//!   no fixture behind it is a guess, and the list is how the next reader learns what the
//!   provider sends.
//!
//! Neither says a declared column is filled on *every* call. A capability is a fact about
//! a source; a NULL is a fact about a call. `a_declared_column_may_still_be_null_on_a_call`
//! is that sentence as a test, because the Must-not is about exactly that confusion.
//!
//! Nothing here opens a socket. Each source's records are built from text by the same
//! function the source itself uses.

use graphify::db::Call;
use graphify::extract::extract;
use graphify::import;
use graphify::source::{Field, Scope, Source};
use graphify::sources::{self, elevenlabs, file::File, twilio::Twilio, vapi::Vapi};
use serde_json::{json, Value};
use std::collections::HashSet;

/// One provider's fixture: the calls its own code makes of its own sample data.
struct Sample {
    provider: &'static str,
    reports: &'static [Field],
    calls: Vec<Call>,
}

const VAPI_CALL: &str = include_str!("fixtures/call_ended_transfer.json");

/// The fixture call S-8 was built on: a real call, scrubbed, that ended in a transfer. It
/// fills every column there is, which is why this provider declares every column.
fn vapi() -> Sample {
    let raw: Value = serde_json::from_str(VAPI_CALL).unwrap();
    let call = extract(&raw, 1, &HashSet::new()).unwrap().0;
    Sample {
        provider: "vapi",
        reports: Vapi::at("http://unused.invalid", "k").reports(),
        calls: vec![call],
    }
}

/// A `graphify.call/v1` record that says everything the format has a key for.
fn file() -> Sample {
    let full = json!({
        "schema": "graphify.call/v1",
        "id": "full-1",
        "created_at": graphify::now(),
        "started_at": "2026-12-27T10:00:00+05:30",
        "ended_at": "2026-12-27T10:01:30.500+05:30",
        "duration_s": 90.5,
        "assistant_id": "front-desk",
        "assistant_version": "7",
        "phone_number_id": "line-2",
        "call_type": "inbound",
        "status": "ended",
        "ended_reason": "caller_hung_up",
        "ended_group": "customer",
        "cost": 0.42,
        "cost_stt": 0.03,
        "cost_llm": 0.10,
        "cost_tts": 0.12,
        "cost_platform": 0.05,
        "cost_transport": 0.10,
        "cost_analysis": 0.02,
        "llm_prompt_tokens": 1200,
        "llm_completion_tokens": 300,
        "llm_cached_tokens": 100,
        "tts_characters": 800,
        "transferred": true,
        "transfer_destination": "+15550100",
        "success_eval": true,
        "summary": "Asked to move an appointment.",
        "structured": { "intent": "reschedule" },
        "turns": [
            { "role": "agent", "text": "Thanks for calling. How can I help?" },
            { "role": "user", "text": "I need to speak to a person about my booking." }
        ],
        "turn_latencies_ms": [900, 700, 1500, 800],
        "recording_url": "https://recordings.example.test/full-1.wav",
        "tool_calls": [
            { "name": "lookupBooking", "seconds_from_start": 12.5, "failed": false },
            { "name": "moveBooking", "failed": true, "result": "error: slot taken" }
        ]
    });
    let bare = json!({ "id": "bare-1", "created_at": graphify::now() });

    let calls = [full, bare].iter().map(|v| import::record(v, 1).unwrap().call).collect();
    Sample { provider: "file", reports: File.reports(), calls }
}

/// S-120. Unlike the two above, this fixture is not a recording and not graphify's own
/// format: it was written by hand from the types in the vendor's SDK and has never been
/// seen from the live service. It shows the declaration and the mapping agree with each
/// other; it cannot show that either agrees with a real account.
fn elevenlabs() -> Sample {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/elevenlabs_synthetic.json")).unwrap();
    let transfer_tools = HashSet::new();
    let scope = Scope { org_id: 1, transfer_tools: &transfer_tools };
    let calls = fixture["conversations"]
        .as_object()
        .unwrap()
        .values()
        .map(|raw| elevenlabs::record::record(raw, &scope).unwrap().call)
        .collect();
    Sample {
        provider: elevenlabs::NAME,
        reports: elevenlabs::ElevenLabs::at("http://unused.invalid", "k").reports(),
        calls,
    }
}

const BLAND_CALLS: &str = include_str!("fixtures/bland_calls.json");

/// The calls of the fixture S-123 was built on. It is hand-written from the provider's
/// published reference, not recorded — the file says so itself — so what this holds is the
/// declaration and the mapping to each other, not either of them to the live service.
fn bland() -> Sample {
    let fixture: Value = serde_json::from_str(BLAND_CALLS).unwrap();
    let calls = fixture["details"]
        .as_array()
        .unwrap()
        .iter()
        .map(|raw| sources::bland::record(raw, 1).unwrap().call)
        .collect();
    Sample {
        provider: "bland",
        reports: sources::bland::Bland::at("http://unused.invalid", "k").reports(),
        calls,
    }
}

const TWILIO_PAGES: [&str; 2] = [
    include_str!("fixtures/twilio_calls_page_1.json"),
    include_str!("fixtures/twilio_calls_page_2.json"),
];

/// Two pages of a telephony account's calls. Synthetic, as each file says: written from
/// the vendor's published API description and never seen from the live service. One call
/// is finished and priced and fills every column this source declares; one is an id, a
/// date and a status, and fills almost none of them.
fn twilio() -> Sample {
    let calls = TWILIO_PAGES
        .iter()
        .flat_map(|page| serde_json::from_str::<Value>(page).unwrap()["calls"].as_array().unwrap().clone())
        .map(|raw| sources::twilio::record(&raw, 1).unwrap().call)
        .collect();
    Sample {
        provider: "twilio",
        reports: Twilio::at("http://unused.invalid", "a", "t").reports(),
        calls,
    }
}

/// The three sessions in `fixtures/livekit_sessions.json`, the first with the transcript
/// in `fixtures/livekit_transcript.json` beside it. Both are hand-written from the
/// vendor's published client and no account was read to make them (S-125): this holds the
/// mapping to its declaration, and says nothing about what the live service sends.
fn livekit() -> Sample {
    let read = |text: &str| -> Vec<Value> {
        serde_json::from_str::<Value>(text).unwrap()["items"].as_array().unwrap().clone()
    };
    let sessions = read(include_str!("fixtures/livekit_sessions.json"));
    let heard = read(include_str!("fixtures/livekit_transcript.json"));
    let calls = sessions
        .iter()
        .map(|session| {
            let heard = (session["sessionId"] == "RM_synthFull01").then_some(heard.as_slice());
            sources::livekit::record(session, heard, 1).unwrap().call
        })
        .collect();
    Sample {
        provider: "livekit",
        reports: sources::livekit::Livekit::at("http://unused.invalid", "t", "p").reports(),
        calls,
    }
}

fn samples() -> Vec<Sample> {
    vec![vapi(), file(), elevenlabs(), bland(), twilio(), livekit()]
}

fn names(fields: impl IntoIterator<Item = Field>) -> Vec<&'static str> {
    fields.into_iter().map(Field::column).collect()
}

/// The rule in one direction: what was filled and never declared.
fn undeclared(reports: &[Field], calls: &[Call]) -> Vec<Field> {
    Field::ALL
        .iter()
        .copied()
        .filter(|f| !reports.contains(f) && calls.iter().any(|c| f.is_filled(c)))
        .collect()
}

/// And in the other: what was declared and never filled.
fn unproven(reports: &[Field], calls: &[Call]) -> Vec<Field> {
    reports
        .iter()
        .copied()
        .filter(|f| !calls.iter().any(|c| f.is_filled(c)))
        .collect()
}

// --- every source, against its own fixture -----------------------------------------------

#[test]
fn no_source_fills_a_column_it_did_not_declare() {
    for s in samples() {
        let extra = undeclared(s.reports, &s.calls);
        assert!(
            extra.is_empty(),
            "{} filled columns it does not declare: {:?}. Declare them in its `reports`, or \
             stop filling them.",
            s.provider,
            names(extra)
        );
    }
}

#[test]
fn every_column_a_source_declares_is_filled_on_its_fixture() {
    for s in samples() {
        let missing = unproven(s.reports, &s.calls);
        assert!(
            missing.is_empty(),
            "{} declares columns its fixture never fills: {:?}. A declaration needs a \
             fixture call that shows it, or it is a guess.",
            s.provider,
            names(missing)
        );
    }
}

/// The Must-not. The file fixture holds a call that says nothing but its id and its date.
/// Everything else its source declares is `None` on it — not a zero the declaration
/// "promised".
#[test]
fn a_declared_column_may_still_be_null_on_a_call() {
    let file = file();
    let bare = file.calls.iter().find(|c| c.id == "bare-1").unwrap();

    for field in [Field::Cost, Field::DurationS, Field::Transcript, Field::ToolCalls, Field::Transferred] {
        assert!(file.reports.contains(&field));
        assert!(
            !field.is_filled(bare),
            "{} was declared, so a call that never reported it was handed a value",
            field.column()
        );
    }
    assert_eq!(bare.cost, None);
    assert_eq!(bare.tool_calls, None);
}

/// A sample that proves nothing passes everything. Every provider this build knows has
/// one, with calls in it, and what the sample was checked against is what the registry
/// and the API hand out for that provider — not a second list that happens to agree.
#[test]
fn every_provider_this_build_knows_has_a_fixture_behind_its_declaration() {
    let samples = samples();

    for provider in sources::PROVIDERS {
        let sample = samples
            .iter()
            .find(|s| s.provider == provider)
            .unwrap_or_else(|| panic!("{provider} has no conformance fixture in tests/reports.rs"));
        assert!(!sample.calls.is_empty());
        assert_eq!(
            names(sample.reports.iter().copied()),
            names(sources::kind(provider).unwrap().reports.iter().copied()),
            "{provider}: the source and the registry disagree about what it reports"
        );
    }
}

#[test]
fn a_declaration_lists_each_column_once_and_in_schema_order() {
    for kind in sources::KINDS {
        let listed = names(kind.reports.iter().copied());
        let in_order: Vec<&str> = names(Field::ALL.iter().copied())
            .into_iter()
            .filter(|c| listed.contains(c))
            .collect();
        assert_eq!(listed, in_order, "{}", kind.provider);
    }
}

// --- the fields themselves ----------------------------------------------------------------

/// `Field` is a hand-written list beside a hand-written struct. This holds the list to the
/// table: every field is a real column of `calls`, and every column of `calls` is a field
/// except the three that are not a source's to report.
#[test]
fn the_fields_are_the_columns_of_calls() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("graphify.db");
    graphify::db::Db::open(&path).unwrap();
    let conn = rusqlite::Connection::open(&path).unwrap();
    let mut columns: Vec<String> = conn
        .prepare("SELECT name FROM pragma_table_info('calls')")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    // Every row has these two, and the third is the caller's clock (`source.rs`).
    columns.retain(|c| !["id", "org_id", "synced_at"].contains(&c.as_str()));

    assert_eq!(names(Field::ALL.iter().copied()), columns);
}

#[test]
fn a_zero_is_a_value_and_only_none_is_not() {
    let priced = Call { cost: Some(0.0), ..Call::default() };

    assert!(Field::Cost.is_filled(&priced));
    assert!(!Field::Cost.is_filled(&Call::default()));
}

// --- the rule, on sources that do not exist ------------------------------------------------

/// The acceptance, before there is a Twilio: a telephony leg declares no transcript, and a
/// transcript turning up from it is caught.
#[test]
fn a_source_that_declares_no_transcript_is_caught_handing_one_over() {
    let telephony: &[Field] = &[Field::CreatedAt, Field::DurationS, Field::CostTransport];
    let honest = Call {
        created_at: Some("2026-12-27T10:00:00.000Z".into()),
        duration_s: Some(61.0),
        cost_transport: Some(0.013),
        ..Call::default()
    };
    let leaky = Call { transcript: Some("User: hello".into()), ..Call::default() };

    assert_eq!(undeclared(telephony, std::slice::from_ref(&honest)), vec![]);
    assert_eq!(undeclared(telephony, &[honest, leaky]), vec![Field::Transcript]);
}

#[test]
fn a_declaration_nothing_in_the_fixture_backs_is_caught() {
    let claims: &[Field] = &[Field::CreatedAt, Field::Summary];
    let call = Call { created_at: Some("2026-12-27T10:00:00.000Z".into()), ..Call::default() };

    assert_eq!(unproven(claims, &[call]), vec![Field::Summary]);
}
