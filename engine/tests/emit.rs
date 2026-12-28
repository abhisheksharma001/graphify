//! S-137: the emit helpers in `docs/emit/`. They are examples, not a dependency — and an
//! example that writes a line the import refuses is worse than no example, so what they
//! write is imported here, by the import itself.
//!
//! Needs `python3` on the PATH (3.9 or later, standard library only). The helpers are
//! driven by stand-ins for each framework (`docs/emit/selftest.py`); no framework is
//! installed and nothing leaves the machine.

use graphify::db::Db;
use graphify::import;
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

fn emit_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/emit")
}

const HELPERS: [&str; 3] = ["pipecat_emit.py", "livekit_emit.py", "openai_realtime_emit.py"];

/// What the helpers wrote for the calls `selftest.py` stages.
fn emitted() -> String {
    let out = Command::new("python3")
        .arg(emit_dir().join("selftest.py"))
        .output()
        .expect("python3 is not on the PATH; the emit helpers' test needs it");
    assert!(
        out.status.success(),
        "docs/emit/selftest.py failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

struct Imported {
    _dir: TempDir,
    path: PathBuf,
}

fn imported() -> Imported {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("graphify.db");
    let mut db = Db::open(&path).unwrap();
    let text = emitted();
    import::run(&mut db, "emit", &text, true)
        .unwrap_or_else(|e| panic!("the import refused what a helper wrote: {e:#}\n{text}"));
    Imported { _dir: dir, path }
}

impl Imported {
    fn one<T: rusqlite::types::FromSql>(&self, sql: &str) -> T {
        Connection::open(&self.path).unwrap().query_row(sql, [], |r| r.get(0)).unwrap()
    }
}

/// Every line each helper writes is a line the import takes, and what a framework said
/// lands where the dashboard reads it.
#[test]
fn what_the_helpers_write_is_what_the_import_reads() {
    let db = imported();

    assert_eq!(db.one::<i64>("SELECT count(*) FROM calls"), 4);
    for id in ["pipecat-1", "livekit-1"] {
        assert_eq!(
            db.one::<String>(&format!("SELECT transcript FROM calls WHERE id = '{id}'")),
            "User: I need to speak to a person.\nAI: Putting you through.",
            "{id}"
        );
    }
    assert_eq!(
        db.one::<String>("SELECT transcript FROM calls WHERE id = 'realtime-1'"),
        "AI: How can I help?\nUser: I need to speak to a person."
    );
    assert_eq!(db.one::<i64>("SELECT CAST(lat_turn_avg_ms AS INTEGER) FROM calls WHERE id = 'pipecat-1'"), 750);
    assert_eq!(db.one::<i64>("SELECT CAST(lat_turn_avg_ms AS INTEGER) FROM calls WHERE id = 'livekit-1'"), 900);
    // One latency for one answer: the greeting nobody was waiting for, and the second
    // chunk of the same answer, are not turns.
    assert_eq!(db.one::<i64>("SELECT turns FROM calls WHERE id = 'realtime-1'"), 1);
    assert_eq!(db.one::<String>("SELECT ended_group FROM calls WHERE id = 'pipecat-1'"), "customer");
    assert_eq!(db.one::<String>("SELECT ended_reason FROM calls WHERE id = 'livekit-1'"), "participant_disconnected");
    assert_eq!(db.one::<String>("SELECT ended_group FROM calls WHERE id = 'livekit-1'"), "other");
    assert_eq!(db.one::<i64>("SELECT count(*) FROM calls WHERE duration_s IS NOT NULL AND ended_at >= started_at"), 4);
    assert_eq!(
        db.one::<String>("SELECT result_excerpt FROM tool_calls WHERE call_id = 'pipecat-1' AND failed = 0"),
        r#"{"found": true}"#
    );
    assert_eq!(
        db.one::<String>("SELECT arguments FROM tool_calls WHERE call_id = 'pipecat-1' AND failed = 1"),
        r#"{"ref":"B2"}"#
    );
}

/// Must-never #5, at the far end: what the app that held the session did not know is not
/// in the line, so it is NULL in the row. A helper that fills a gap with 0, `false` or an
/// empty list would put a number on a chart that nobody measured.
#[test]
fn what_a_helper_did_not_see_is_null_and_never_zero() {
    let db = imported();
    let null = |id: &str, column: &str| {
        db.one::<i64>(&format!("SELECT {column} IS NULL FROM calls WHERE id = '{id}'")) == 1
    };

    // No framework reports a price, and the helpers do not wire up token counts.
    for column in ["cost", "cost_llm", "llm_prompt_tokens", "transferred", "success_eval", "recording_url"] {
        assert_eq!(db.one::<i64>(&format!("SELECT count(*) FROM calls WHERE {column} IS NOT NULL")), 0, "{column}");
    }
    // A call nobody spoke on: no transcript and no latency — not "" and not zero turns.
    for column in ["transcript", "turns", "lat_turn_avg_ms", "ended_reason", "ended_group"] {
        assert!(null("realtime-silent", column), "{column} was made up for a silent call");
    }
    // …and no tools used is something the app does know, so that one is a 0.
    assert_eq!(db.one::<i64>("SELECT tool_calls FROM calls WHERE id = 'realtime-silent'"), 0);
    assert_eq!(db.one::<i64>("SELECT tool_failures FROM calls WHERE id = 'realtime-silent'"), 0);

    // The model asked for a tool and the helper never saw how it went: unknown, not fine.
    assert!(null("realtime-1", "tool_failures"));
    assert_eq!(db.one::<i64>("SELECT failed IS NULL FROM tool_calls WHERE call_id = 'realtime-1'"), 1);
    // Three tool calls: one worked, one failed, one was cancelled and is neither.
    assert_eq!(db.one::<i64>("SELECT tool_calls FROM calls WHERE id = 'pipecat-1'"), 3);
    assert_eq!(db.one::<i64>("SELECT tool_failures FROM calls WHERE id = 'pipecat-1'"), 1);
    assert_eq!(db.one::<i64>("SELECT count(*) FROM tool_calls WHERE call_id = 'pipecat-1' AND failed IS NULL"), 1);
    assert_eq!(db.one::<i64>("SELECT tool_failures FROM calls WHERE id = 'livekit-1'"), 1);
}

/// "Docs and examples, not a dependency": a helper imports the standard library at the
/// top and its framework only inside the function that wires it, opens no connection, and
/// reads no key. It writes one local file.
#[test]
fn a_helper_is_one_file_that_needs_only_its_framework_and_talks_to_nobody() {
    for name in HELPERS {
        let text = std::fs::read_to_string(emit_dir().join(name)).unwrap();
        let top: Vec<&str> = text
            .lines()
            .filter(|l| l.starts_with("import ") || l.starts_with("from "))
            .collect();
        assert_eq!(
            top,
            ["import json", "import time", "from datetime import datetime, timezone"],
            "{name} imports something at the top that is not the standard library"
        );
        // Inside a function, only the framework the helper is for.
        for line in text.lines().map(str::trim_start) {
            if (line.starts_with("import ") || line.starts_with("from ")) && !top.contains(&line) {
                assert!(line.starts_with("from pipecat."), "{name} imports: {line}");
            }
        }
        for word in ["http", "urllib", "requests", "environ", "getenv", "api_key", "subprocess"] {
            assert!(!text.to_lowercase().contains(word), "{name} names {word:?}");
        }
        assert!(text.contains("graphify.call/v1"), "{name} does not declare the format");
    }
}
