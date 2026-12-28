//! S-154: speakers are normalised at the seam.
//!
//! Before this step the rule engine read `Bot:`, `Assistant:` and `Human:` as speakers, in
//! any case, on behalf of whichever source had written them. That put every platform's
//! role names in `rules.rs`, one synonym at a time, and it let a sentence that happens to
//! open with one of those words start a turn. Now a source writes `User`, `AI` or `System`
//! through `source::Speaker`, and those three spellings are all `rules.rs` knows.

use graphify::extract::extract;
use graphify::import::record;
use graphify::rules::{matches, validate, Subject};
use graphify::source::{self, Speaker};
use graphify::timeline::{self, Role};
use serde_json::json;
use std::collections::HashSet;

fn hit(rule: &str, transcript: &str) -> bool {
    let call = Subject {
        id: "c1".into(),
        transcript: Some(transcript.into()),
        ..Subject::default()
    };
    matches(&validate(rule, "test").unwrap(), &call)
}

const BOT: &str = r#"{"any_phrases": ["real human"], "speaker": "bot"}"#;
const USER: &str = r#"{"any_phrases": ["real human"], "speaker": "user"}"#;

/// The guard. Each of these was a speaker before the step; with the synonyms put back in
/// `rules::side` this test fails on its first line.
#[test]
fn the_rule_engine_reads_three_spellings_and_no_synonyms() {
    for head in ["Bot", "Assistant", "bot", "assistant", "ai", "Ai", "Agent"] {
        assert!(!hit(BOT, &format!("{head}: I can get you a real human")), "{head} is read as the agent");
    }
    for head in ["Human", "human", "user", "USER", "Caller"] {
        assert!(!hit(USER, &format!("{head}: get me a real human")), "{head} is read as the caller");
    }
    assert!(hit(BOT, "AI: I can get you a real human"));
    assert!(hit(USER, "User: get me a real human"));
    assert!(!hit(BOT, "System: offer a real human") && !hit(USER, "System: offer a real human"));
}

/// What the synonyms cost: a caller's sentence that opens with one of them was a new turn,
/// by the other side. It is now the rest of what the caller was saying.
#[test]
fn a_sentence_that_opens_with_an_old_synonym_stays_with_its_speaker() {
    let transcript = "User: two things.\nAssistant: that is who I asked for, a real human.";
    assert!(hit(USER, transcript));
    assert!(!hit(BOT, transcript));

    let events = timeline::from_columns(Some(transcript), &[]);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].role, Role::User);
}

/// A label is a spelling, in one case, and it reads back to the speaker that wrote it.
#[test]
fn a_label_reads_back_to_its_speaker_and_nothing_else_does() {
    for speaker in [Speaker::User, Speaker::Agent, Speaker::System] {
        assert_eq!(Speaker::of_label(speaker.label()), Some(speaker));
        assert_eq!(Speaker::of_label(&speaker.label().to_lowercase()), None);
        assert_eq!(Speaker::of_label(&format!(" {}", speaker.label())), None);
    }
    assert_eq!(source::line(Speaker::Agent, "hello"), "AI: hello");
}

/// The rewrite touches a head the source knows and nothing else: no line is dropped, a
/// continuation is left alone, and so is a colon in the middle of a sentence.
#[test]
fn a_sources_transcript_is_rewritten_line_by_line() {
    let who = |head: &str| match head {
        "caller" => Some(Speaker::User),
        "desk" => Some(Speaker::Agent),
        _ => None,
    };
    let raw = "desk:   How can I help?\ncaller: two things: a refund,\nand a person.\n\nDesk: not a head this source writes";
    assert_eq!(
        source::transcript(raw, who),
        "AI: How can I help?\nUser: two things: a refund,\nand a person.\n\nDesk: not a head this source writes"
    );
}

fn imported(transcript: &str) -> Option<String> {
    let value = json!({ "id": "a", "created_at": graphify::now(), "transcript": transcript });
    record(&value, 1).unwrap().call.transcript
}

/// A file's `transcript` text is somebody's own spelling. The file source maps it; what is
/// stored is ours, so a rule and the drawer read it.
#[test]
fn an_imported_transcript_is_stored_in_our_speakers() {
    assert_eq!(
        imported("bot: How can I help?\nHuman: a real human please\nSYSTEM: transferred").as_deref(),
        Some("AI: How can I help?\nUser: a real human please\nSystem: transferred")
    );
    assert_eq!(
        imported("Agent: hello\nassistant: still here\nUser: hi").as_deref(),
        Some("AI: hello\nAI: still here\nUser: hi")
    );
    // A head the file source does not know is not a speaker and is not made into one.
    assert_eq!(imported("Narrator: nobody").as_deref(), Some("Narrator: nobody"));

    assert!(hit(USER, &imported("human: a real human please").unwrap()));
}

/// The timeline an import stores is made from the transcript after the rewrite, so the
/// drawer shows the same speakers the rule read.
#[test]
fn an_imports_timeline_is_made_from_the_normalised_transcript() {
    let value = json!({ "id": "a", "created_at": graphify::now(), "transcript": "bot: hello\nhuman: hi" });
    let call = record(&value, 1).unwrap().call;
    let roles: Vec<Role> = timeline::stored(call.slim.as_deref()).unwrap().iter().map(|e| e.role).collect();
    assert_eq!(roles, [Role::Agent, Role::User]);
}

/// The pulled source maps its own spellings in its own file.
#[test]
fn a_pulled_transcript_is_stored_in_our_speakers() {
    let raw = json!({ "id": "c1", "transcript": "Assistant: hello\nuser: a real human\nAI: one moment" });
    let (call, _) = extract(&raw, 1, &HashSet::new()).unwrap();
    assert_eq!(call.transcript.as_deref(), Some("AI: hello\nUser: a real human\nAI: one moment"));

    let none = json!({ "id": "c2" });
    assert_eq!(extract(&none, 1, &HashSet::new()).unwrap().0.transcript, None);
}

/// `rules.rs` holds no list of speakers of its own: the spellings come from the seam.
#[test]
fn the_rule_engine_names_no_speaker_itself() {
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/rules.rs")).unwrap();
    for word in ["\"bot\" |", "\"assistant\"", "\"human\"", "\"ai\""] {
        assert!(!text.contains(word), "rules.rs spells a speaker itself: {word}");
    }
}
