//! S-151: a rule knows which of its words are portable.
//!
//! `ended_reasons` holds a provider's own codes. A rule that names one is a correct rule
//! on that provider's calls and a silent no-op on anybody else's: nothing errors, the
//! condition simply never holds, and the chart shows a pattern that stopped happening.

use assert_cmd::Command;
use graphify::rules::{portability, validate};
use std::fs;
use tempfile::tempdir;

const CODES: &str = r#"{"any_phrases": ["real human"], "ended_reasons": ["customer-ended-call", " "]}"#;
const GROUPS: &str = r#"{"any_phrases": ["real human"], "ended_groups": ["customer"], "transferred": true, "max_duration_s": 30}"#;

#[test]
fn a_rule_says_which_of_its_words_are_a_providers() {
    let rule = validate(CODES, "t").unwrap();
    assert_eq!(rule.provider_codes(), ["customer-ended-call"]);

    // Groups, phrases, the transfer flag and durations are ours on every source.
    assert!(validate(GROUPS, "t").unwrap().provider_codes().is_empty());
    assert!(validate("{}", "t").unwrap().provider_codes().is_empty());
}

#[test]
fn a_rule_says_which_tools_it_asks_about() {
    let rule = validate(r#"{"tool_called": ["book"], "tool_not_called": ["transfer", ""]}"#, "t").unwrap();
    assert_eq!(rule.tool_names(), ["book", "transfer"]);
    assert!(validate(GROUPS, "t").unwrap().tool_names().is_empty());
}

/// The guard. With the provider comparison taken out of `portability` the second
/// assertion fails; with the `codes.is_empty()` half taken out the third does.
#[test]
fn the_warning_is_for_a_providers_codes_on_another_providers_calls_and_nothing_else() {
    let codes = validate(CODES, "t").unwrap();
    let said = portability(&codes, "vapi", "file").expect("codes on another provider's calls");
    assert!(said.contains("customer-ended-call"), "{said}");
    assert!(said.contains("vapi's own codes"), "{said}");
    assert!(said.contains("On file calls"), "{said}");
    assert!(said.contains("ended_groups"), "{said}");

    assert_eq!(portability(&codes, "vapi", "vapi"), None);
    assert_eq!(portability(&codes, "vapi", " Vapi "), None);
    assert_eq!(portability(&validate(GROUPS, "t").unwrap(), "vapi", "file"), None);
}

/// The rule engine learns a provider's name from its caller and holds none itself.
#[test]
fn the_rule_engine_names_no_provider() {
    let text = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/rules.rs")).unwrap();
    for known in graphify::sources::PROVIDERS {
        assert!(!text.to_lowercase().contains(&format!("\"{known}\"")), "rules.rs names {known}");
    }
}

struct Files {
    _dir: tempfile::TempDir,
    rule: std::path::PathBuf,
    calls: std::path::PathBuf,
}

fn files(rule: &str) -> Files {
    let dir = tempdir().unwrap();
    let (r, c) = (dir.path().join("rule.json"), dir.path().join("calls.json"));
    fs::write(&r, rule).unwrap();
    fs::write(
        &c,
        r#"[{"id": "c1", "transcript": "User: a real human", "ended_reason": "customer-ended-call"},
            {"id": "c2", "transcript": "User: a real human", "ended_reason": "caller_hung_up"}]"#,
    )
    .unwrap();
    Files { _dir: dir, rule: r, calls: c }
}

fn check(f: &Files, extra: &[&str]) -> assert_cmd::assert::Assert {
    Command::cargo_bin("graphify")
        .unwrap()
        .args(["rule-check", "--rule"])
        .arg(&f.rule)
        .arg("--calls")
        .arg(&f.calls)
        .args(extra)
        .assert()
}

fn stderr(a: &assert_cmd::assert::Assert) -> String {
    String::from_utf8(a.get_output().stderr.clone()).unwrap()
}

/// The acceptance case. The ids are what they would have been — the brain reads stdout —
/// and the warning is on stderr.
#[test]
fn rule_check_warns_when_a_rule_with_codes_meets_another_providers_calls() {
    let f = files(CODES);
    let out = check(&f, &["--written-on", "vapi", "--applied-to", "file"]).success().stdout("c1\n");
    let said = stderr(&out);
    assert!(said.starts_with("warning: "), "{said}");
    assert!(said.contains("customer-ended-call") && said.contains("vapi's own codes"), "{said}");
}

#[test]
fn rule_check_is_quiet_when_there_is_nothing_to_say() {
    let f = files(CODES);
    for extra in [&[][..], &["--written-on", "vapi", "--applied-to", "vapi"][..]] {
        let out = check(&f, extra).success().stdout("c1\n");
        assert_eq!(stderr(&out), "", "{extra:?}");
    }
    let portable = files(GROUPS);
    let out = check(&portable, &["--written-on", "vapi", "--applied-to", "file"]).success();
    assert_eq!(stderr(&out), "");
}

/// Half the question is not a question, and a provider nobody knows would differ from
/// everything and warn about a typo.
#[test]
fn rule_check_refuses_half_a_question_and_a_provider_it_does_not_know() {
    let f = files(CODES);
    let half = check(&f, &["--written-on", "vapi"]).failure();
    assert!(stderr(&half).contains("--applied-to"), "{}", stderr(&half));

    let unknown = check(&f, &["--written-on", "vapi", "--applied-to", "carrier-pigeon"]).failure().stdout("");
    let said = stderr(&unknown);
    assert!(said.contains("carrier-pigeon") && said.contains("it knows vapi, file"), "{said}");
}
