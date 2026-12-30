//! What graphify says it is (S-160), held to what this build can do.
//!
//! Four places say it — the README, the package description, `graphify --help`, and the
//! first paragraph of `.claude/CLAUDE.md` — and all four are prose, which nothing compiles.
//! These tests are the compiler: a source the build knows must be named, a platform it
//! does not read may be named only where the same paragraph says it is not built, a
//! connector that was written from what a vendor publishes and has never read a real
//! account may be named only where the same paragraph says that — and, in a table or a
//! list, the same row or item — and the platforms and products the spec's research table
//! only reached through a search engine are not named at all.

use assert_cmd::Command;
use graphify::sources::{KINDS, PROVIDERS};
use std::path::Path;

/// Platforms the spec plans a connector for and has read from the vendor's own published
/// artifact. Saying they are planned is true; saying anything that reads as "supported"
/// is not, so each may appear only in a paragraph that also says [`NOT_BUILT`].
const PLANNED: [&str; 1] = ["retell"];

/// The words a paragraph naming a planned platform must carry.
const NOT_BUILT: &str = "not built";

/// Connectors this build has that no real account has ever been read with (S-120,
/// S-123, S-121, S-125). Built is true of them; anything that reads as "works" is not known, so
/// each may appear only in a paragraph that also says [`NEVER_RUN`] — and, where the
/// paragraph is a table or a list, only in a row or item that says it itself. A name
/// leaves this list when a recorded read of a real account (the probe in
/// `docs/connectors.md`) is its fixture, not before.
const UNPROVEN: [&str; 4] = ["elevenlabs", "bland", "twilio", "livekit"];

/// The words a paragraph naming an unproven connector must carry.
const NEVER_RUN: &str = "never been run against the live service";

/// Platforms and products the research table marks search-level: a search engine quoted a
/// page nobody here opened. Nothing user-facing makes a claim about any of them, and the
/// only way to be sure of that is for none of them to be named.
const SEARCH_LEVEL: [&str; 13] = [
    "synthflow",
    // Narrowed by S-125, not dropped. LiveKit Cloud's session API has been read in the
    // vendor's own published client and has a source, so the name alone is no longer a
    // claim about something unread. Its agent framework has no source and stays here.
    "livekit agents",
    "pipecat",
    "openai realtime",
    "roark",
    "hamming",
    "coval",
    "cekura",
    "langfuse",
    "langsmith",
    "dograh",
    "finchvox",
    "tuner",
];

fn repo() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
}

fn read(relative: &str) -> String {
    std::fs::read_to_string(repo().join(relative))
        .unwrap_or_else(|e| panic!("reading {relative}: {e}"))
}

/// The first paragraph under the title of `.claude/CLAUDE.md`: the one S-160 owns.
fn conventions_opening() -> String {
    let text = read(".claude/CLAUDE.md");
    text.split("\n\n")
        .find(|p| !p.trim().is_empty() && !p.trim_start().starts_with('#'))
        .expect(".claude/CLAUDE.md has no paragraph")
        .to_string()
}

/// Every piece of positioning prose, by name.
fn statements() -> Vec<(&'static str, String)> {
    vec![
        ("README.md", read("README.md")),
        ("Cargo.toml description", env!("CARGO_PKG_DESCRIPTION").to_string()),
        (".claude/CLAUDE.md, first paragraph", conventions_opening()),
        ("docs/connectors.md", read("docs/connectors.md")),
    ]
}

/// What is wrong with one piece of prose, as sentences. Empty when nothing is.
fn faults(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for paragraph in text.split("\n\n") {
        let lower = paragraph.to_lowercase();
        for name in SEARCH_LEVEL {
            if lower.contains(name) {
                out.push(format!("names {name}, which the research only reached by search"));
            }
        }
        for name in PLANNED {
            if lower.contains(name) && !lower.contains(NOT_BUILT) {
                out.push(format!(
                    "names {name} in a paragraph that does not say it is {NOT_BUILT}"
                ));
            }
        }
        for name in UNPROVEN {
            if !lower.contains(name) {
                continue;
            }
            if !lower.contains(NEVER_RUN) {
                out.push(format!(
                    "names {name} in a paragraph that does not say it has {NEVER_RUN}"
                ));
                continue;
            }
            // The paragraph says it somewhere. In a table or a list that is not enough:
            // each row or item is a claim of its own, and with two such connectors listed
            // one under the other, the sentence beside the first would otherwise stand in
            // for the second (S-121).
            for item in items(paragraph) {
                let item = item.to_lowercase();
                if item.contains(name) && !item.contains(NEVER_RUN) {
                    out.push(format!(
                        "names {name} in a row or list item that does not itself say it has {NEVER_RUN}"
                    ));
                }
            }
        }
    }
    out
}

/// The table rows and list items of a paragraph, each whole. A row is one line; an item
/// runs from the line that opens it to the line before the next one opens. A paragraph of
/// plain prose has none.
fn items(paragraph: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut open = false;
    for line in paragraph.lines() {
        let start = line.trim_start();
        if start.starts_with('|') {
            out.push(line.to_string());
            open = false;
        } else if start.starts_with("- ") {
            out.push(line.to_string());
            open = true;
        } else if open {
            let item = out.last_mut().expect("an item is open");
            item.push('\n');
            item.push_str(line);
        }
    }
    out
}

#[test]
fn nothing_claims_a_platform_this_build_cannot_read() {
    for (name, text) in statements() {
        assert!(text.len() > 40, "{name} is nearly empty, so nothing was checked");
        let found = faults(&text);
        assert!(found.is_empty(), "{name}: {}", found.join("; "));
    }
}

/// The other direction: a source `sources::open` can build is one a reader is told about.
/// The day a connector lands on `PROVIDERS`, this is what makes the README say so.
#[test]
fn every_source_this_build_knows_is_named() {
    for (name, text) in statements() {
        let lower = text.to_lowercase();
        for provider in PROVIDERS {
            assert!(lower.contains(provider), "{name} does not mention the {provider} source");
        }
    }
}

/// `--help` and the manifest are one sentence, because the first is read from the second.
/// An `about = "…"` on `Cli` would quietly replace it, and this is what would notice.
#[test]
fn help_says_what_the_manifest_says() {
    let output = Command::cargo_bin("graphify").unwrap().arg("--help").assert().success();
    let stdout = String::from_utf8_lossy(&output.get_output().stdout).to_string();
    let first = stdout.lines().next().unwrap_or_default();
    assert_eq!(first, env!("CARGO_PKG_DESCRIPTION"), "help was: {stdout}");
}

/// The rule itself, on text made for it — so a README that happens to be clean today is
/// not the only evidence the rule works (S-72's lesson).
#[test]
fn the_rule_catches_what_it_is_for() {
    assert!(faults("Pulls calls from Vapi, or imports a file.").is_empty());
    assert!(faults("Planned, not built: a connector for Retell.").is_empty());

    assert_eq!(faults("Works with Vapi and Retell.").len(), 1);
    // The disclaimer has to be in the same paragraph as the name, not somewhere above it.
    assert_eq!(faults("Not built yet.\n\nWorks with Retell.").len(), 1);
    assert_eq!(faults("Unlike Roark, this is self-hosted.").len(), 1);
    // Two faults in one name (S-125): the agent framework is search-level, and the word in
    // it is an unproven connector's, named here with nothing said about that.
    assert_eq!(faults("Use it with LiveKit agents (not built).").len(), 2);

    // A connector nobody has run on a real account is named with that said beside it.
    assert_eq!(faults("Pulls calls from Vapi or ElevenLabs.").len(), 1);
    assert_eq!(faults("Set ELEVENLABS_API_KEY and run a sync.").len(), 1);
    assert!(faults(
        "Pulls calls from ElevenLabs; that connector has never been run against the live service."
    )
    .is_empty());
    // In the same paragraph, as for a planned one; and "not built" is not the sentence.
    assert_eq!(faults("Never been run against the live service.\n\nPulls from ElevenLabs.").len(), 1);
    assert_eq!(faults("ElevenLabs Agents: not built.").len(), 1);
    // And the same for the second of them (S-121), which is held to the same sentence.
    assert_eq!(faults("Reads Twilio Voice call records.").len(), 1);
    assert_eq!(faults("Twilio Voice (not built).").len(), 1);
    assert!(faults(
        "Reads Twilio Voice call records; that connector has never been run against the live service."
    )
    .is_empty());

    // A table row and a list item are each a claim of their own: the sentence beside one
    // connector does not cover the one listed under it.
    let said = "has never been run against the live service";
    let count = |text: String| faults(&text).len();
    assert_eq!(count(format!("| ElevenLabs | {said} |\n| Twilio Voice | pulls call records |")), 1);
    assert_eq!(count(format!("| ElevenLabs | reads conversations |\n| Twilio Voice | {said} |")), 1);
    assert_eq!(count(format!("- ElevenLabs: {said}.\n- Twilio Voice: pulls records,\n  by page.")), 1);
    // An item that runs over several lines is read whole, and a row that says it is fine.
    assert_eq!(count(format!("- ElevenLabs: {said}.\n- Twilio Voice: pulls records, and\n  {said}.")), 0);
    assert_eq!(count(format!("| ElevenLabs | {said} |\n| Twilio Voice | {said} |")), 0);
    // Still one fault, not two, for a paragraph that never says it at all.
    assert_eq!(faults("- Twilio Voice: pulls call records.").len(), 1);

    // And for the connector S-125 added, held to the same sentence.
    assert_eq!(faults("Pulls sessions from Vapi or LiveKit Cloud.").len(), 1);
    assert_eq!(faults("Set LIVEKIT_SESSION_TOKEN and run a sync.").len(), 1);
    assert!(faults(
        "Pulls sessions from LiveKit Cloud; that connector has never been run against the live service."
    )
    .is_empty());
    assert_eq!(faults("Never been run against the live service.\n\nPulls from LiveKit Cloud.").len(), 1);
    assert_eq!(faults("LiveKit Cloud: not built.").len(), 1);
    // Saying so does not make the agent framework nameable: that is still search-level.
    assert_eq!(
        faults("LiveKit agents: its connector has never been run against the live service.").len(),
        1
    );
}

/// The two lists are two different claims. A name on both would have to be called built
/// and not built in one paragraph, and a name on the unproven list that this build cannot
/// open is not a connector at all.
#[test]
fn an_unproven_connector_is_one_this_build_has() {
    for name in UNPROVEN {
        assert!(PROVIDERS.contains(&name), "{name} is called unproven and is not a provider");
        assert!(!PLANNED.contains(&name), "{name} is on both the planned and the unproven list");
    }
    // What the prose says and what the screens say come from one fact: the flag the
    // Settings page reads (S-169) is off for exactly the names on this list.
    for kind in KINDS {
        assert_eq!(
            !kind.proven,
            UNPROVEN.contains(&kind.provider),
            "{}: `proven` in its KIND and the unproven list here disagree",
            kind.provider
        );
    }
    for name in PLANNED {
        assert!(!PROVIDERS.contains(&name), "{name} is built and is still called planned");
    }
}
