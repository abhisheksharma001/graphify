//! S-180: a date nobody can read.
//!
//! Retention asks SQLite how old a call is (`julianday(created_at)`), and SQLite answers
//! NULL for a date it cannot read. A NULL is not older than anything, so such a row was
//! never purged, and the same NULL stopped both exports. Two ways in were open: a leap
//! second, and an instant whose year leaves 0000–9999 once it is written in UTC.
//!
//! What is held here: no source can store such a date, a file carrying one is refused
//! whole, a row stored before the rule existed goes at the next purge and is counted, and
//! neither export fails on one in the meantime.

use graphify::db::{Call, Db};
use graphify::source::{Catalog, Checked, Field, Pending, Probe, Record, Scope, Source, Window};
use graphify::sync::{self, Opts};
use graphify::{export, import, regression};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::path::PathBuf;
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    path: PathBuf,
    db: Db,
}

fn fixture() -> Fixture {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("graphify.db");
    let db = Db::open(&path).unwrap();
    Fixture { _dir: dir, path, db }
}

impl Fixture {
    fn conn(&self) -> Connection {
        Connection::open(&self.path).unwrap()
    }

    fn count(&self, sql: &str) -> i64 {
        self.conn().query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn ids(&self) -> Vec<String> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT id FROM calls ORDER BY id").unwrap();
        let rows = stmt.query_map([], |r| r.get::<_, String>(0)).unwrap();
        rows.map(Result::unwrap).collect()
    }

    /// Whether the engine's own SQLite can read `text` as a date: the question retention
    /// asks of every stored `created_at`.
    fn reads(&self, text: &str) -> bool {
        self.conn()
            .query_row("SELECT julianday(?1) IS NOT NULL", [text], |r| r.get(0))
            .unwrap()
    }

    /// A row as a build from before this step could have left it: written straight into
    /// the table, with its children, so the purge has something stored to reach.
    fn stored_before(&self, org: i64, id: &str, created_at: Option<&str>) {
        let conn = self.conn();
        conn.execute(
            "INSERT INTO calls (org_id, id, created_at, transcript) VALUES (?1, ?2, ?3, 'User: hi')",
            rusqlite::params![org, id, created_at],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tool_calls (org_id, call_id, name) VALUES (?1, ?2, 'lookup')",
            rusqlite::params![org, id],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO pattern_labels (pattern_id, org_id, call_id, llm_match, evidence)
             VALUES (1, ?1, ?2, 1, 'hi')",
            rusqlite::params![org, id],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO pattern_matches (pattern_id, org_id, call_id, source)
             VALUES (1, ?1, ?2, 'rule')",
            rusqlite::params![org, id],
        )
        .unwrap();
    }
}

fn now() -> String {
    graphify::now()
}

fn lines(records: &[Value]) -> String {
    records.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")
}

/// Instants chrono reads and SQLite does not, as a file may write them — and the words
/// the refusal must use for each.
const UNREADABLE: [(&str, &str); 6] = [
    // The review's own two.
    ("2020-01-01T00:00:60Z", "leap second"),
    ("2019-06-30T23:59:60+00:00", "leap second"),
    // The same second written in another offset, and with a fraction.
    ("2019-07-01T05:29:60+05:30", "leap second"),
    ("2026-06-30T23:59:60.999Z", "leap second"),
    // Year 10000 and year -1, once written in UTC.
    ("9999-12-31T23:59:59-23:59", "0000 to 9999"),
    ("0000-01-01T00:00:00+23:59", "0000 to 9999"),
];

// ---------------------------------------------------------------------------
// The door: an import.
// ---------------------------------------------------------------------------

/// A file is all or nothing, and a date retention could never age is one more way to be
/// wrong: nothing is written — not the good record before it, not the org.
#[test]
fn a_created_at_the_database_cannot_read_refuses_the_whole_file() {
    for (at, says) in UNREADABLE {
        let mut f = fixture();
        let file = lines(&[
            json!({ "id": "good", "created_at": now() }),
            json!({ "id": "bad", "created_at": at }),
        ]);

        let err = import::run(&mut f.db, "o", &file, true)
            .expect_err(&format!("a file with created_at {at} was imported"));

        let said = format!("{err:#}");
        assert_eq!(f.count("SELECT count(*) FROM calls"), 0, "{at} left rows behind");
        assert_eq!(f.count("SELECT count(*) FROM orgs"), 0, "{at} left an org behind");
        assert!(said.contains("record 2"), "{at}: the error names no record: {said}");
        assert!(said.contains("created_at"), "{at}: the error names no key: {said}");
        assert!(said.contains(says), "{at}: wanted {says:?} in: {said}");
    }
}

/// The year rule is every instant's, not `created_at`'s alone: an instant written back as
/// `+10000-…` is one this build's own parser refuses, and an export checks every line it
/// writes with that parser — so one such `started_at` stopped the whole org's export.
#[test]
fn an_instant_that_cannot_be_read_back_is_refused_on_every_key() {
    for key in ["started_at", "ended_at"] {
        for at in ["9999-12-31T23:59:59-23:59", "0000-01-01T00:00:00+23:59"] {
            let mut f = fixture();
            let file = lines(&[json!({ "id": "x", "created_at": now(), key: at })]);

            let err = import::run(&mut f.db, "o", &file, true)
                .expect_err(&format!("a file with {key} {at} was imported"));

            let said = format!("{err:#}");
            assert!(said.contains(key) && said.contains("0000 to 9999"), "{said}");
            assert_eq!(f.count("SELECT count(*) FROM calls"), 0);
        }
    }
}

/// `land` is public — the upload route calls it once `check` has passed, with the
/// database let go of in between — so it cannot rest on `check` having been the one to
/// hand it its records. Given one `check` never saw, it writes nothing: not the good
/// record before it, and not the org `create` allows.
#[test]
fn land_asks_the_database_before_it_writes_anything() {
    let mut f = fixture();
    let good = import::record(&json!({ "id": "good", "created_at": now() }), 0).unwrap();
    let mut bad = import::record(&json!({ "id": "bad", "created_at": now() }), 0).unwrap();
    bad.call.created_at = Some("2020-01-01T00:00:60.000Z".into());

    let err = import::land(&mut f.db, "o", vec![good, bad], true)
        .expect_err("a record the database cannot date was landed");

    let said = format!("{err:#}");
    assert!(said.contains("record 2") && said.contains("cannot read as a date"), "{said}");
    assert_eq!(f.count("SELECT count(*) FROM calls"), 0, "the record before it was written");
    assert_eq!(f.count("SELECT count(*) FROM orgs"), 0, "the org was made");
}

/// The claim the rule rests on, asked of SQLite itself rather than argued: whatever the
/// import accepts, it stores a `created_at` that SQLite reads as a date and that this
/// build reads back as the same instant. A candidate may be refused; it may not be
/// stored unreadable.
#[test]
fn whatever_an_import_accepts_is_a_date_sqlite_reads() {
    let f = fixture();
    let mut candidates: Vec<String> = [
        // The edges of what a stored instant may be.
        "0000-01-01T00:00:00Z",
        "0000-01-01T00:00:00.000+00:00",
        "9999-12-31T23:59:59.999Z",
        "9999-12-31T23:59:59.999999999Z",
        "0000-12-31T23:59:59-23:59",
        "9999-01-01T00:00:00+23:59",
        // Offsets SQLite will not read verbatim, which are fine once written in UTC.
        "2026-12-27T10:00:00+15:00",
        "2026-12-27T10:00:00-23:59",
        "2026-12-27T10:00:00+23:59",
        // Spellings RFC 3339 allows and SQLite does not.
        "2026-12-27t10:00:00z",
        "2026-12-27T10:00:00.123456789123Z",
        "2026-12-27T10:00:00-00:00",
        // The last second of a day, a month, a year; a leap day.
        "2026-12-31T23:59:59Z",
        "2024-02-29T23:59:59.999Z",
        "1970-01-01T00:00:00Z",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    candidates.extend(UNREADABLE.iter().map(|(at, _)| at.to_string()));
    // Every minute of one hour at second 59 and 60, in three offsets: the sixtieth second
    // is refused wherever it falls, and the fifty-ninth is always readable.
    for minute in [0, 29, 59] {
        for second in [59, 60] {
            for offset in ["Z", "+05:30", "-08:00"] {
                candidates.push(format!("2016-12-31T23:{minute:02}:{second}{offset}"));
            }
        }
    }

    let mut accepted = 0;
    for at in &candidates {
        let value = json!({ "id": "x", "created_at": at, "started_at": at, "ended_at": at });
        let Ok(rec) = import::record(&value, 1) else {
            continue;
        };
        accepted += 1;
        let stored = rec.call.created_at.clone().unwrap();
        assert!(f.reads(&stored), "{at} was accepted and stored as {stored}, which SQLite cannot read");
        let again = chrono::DateTime::parse_from_rfc3339(&stored)
            .unwrap_or_else(|_| panic!("{at} was stored as {stored}, which does not parse again"));
        let sent = chrono::DateTime::parse_from_rfc3339(at).unwrap();
        // To the millisecond, which is the width that is stored.
        assert_eq!(again.timestamp_millis(), sent.timestamp_millis(), "{at} changed to {stored}");
        for other in [&rec.call.started_at, &rec.call.ended_at] {
            let other = other.as_deref().unwrap();
            assert!(
                chrono::DateTime::parse_from_rfc3339(other).is_ok(),
                "{at} was stored as {other}, which does not parse again"
            );
        }
    }
    // And the rule did not get there by refusing everything.
    assert!(accepted >= 15, "only {accepted} of {} candidates were accepted", candidates.len());
    assert!(import::record(&json!({ "id": "x", "created_at": "2016-12-31T23:59:59Z" }), 1).is_ok());
}

// ---------------------------------------------------------------------------
// The door: every other source.
// ---------------------------------------------------------------------------

/// A source that hands over whatever dates a test gives it, verbatim — which is how a
/// pulled call's `created_at` reaches `store`.
struct Dated(Vec<(&'static str, Option<String>)>);

impl Source for Dated {
    fn provider(&self) -> &'static str {
        "fake"
    }

    fn reports(&self) -> &'static [Field] {
        Field::ALL
    }

    fn check(&self) -> Probe {
        Box::pin(async { Ok(Checked { assistants: 0 }) })
    }

    fn catalog(&self, _org_id: i64) -> Pending<'_, Catalog> {
        Box::pin(async { Ok(Catalog { tools: Vec::new(), assistants: Vec::new() }) })
    }

    fn calls<'a>(&'a self, _window: &'a Window, scope: &'a Scope<'a>) -> Pending<'a, Vec<Record>> {
        Box::pin(async move {
            Ok(self
                .0
                .iter()
                .map(|(id, created_at)| Record {
                    call: Call {
                        id: id.to_string(),
                        org_id: scope.org_id,
                        created_at: created_at.clone(),
                        ..Call::default()
                    },
                    tools: vec![graphify::db::ToolCall {
                        name: Some("lookup".into()),
                        ..Default::default()
                    }],
                })
                .collect())
        })
    }
}

fn opts() -> Opts {
    Opts { org: "acme".into(), last: 250, since: None }
}

/// `store` is the one way a call reaches the database, so it is where the rule has to be
/// for no source to step around it. A pull is not failed by one bad row: the rest lands,
/// and the report says how many did not.
#[tokio::test]
async fn a_pulled_call_whose_date_cannot_be_read_is_reported_and_not_stored() {
    let mut f = fixture();
    f.db.create_org("acme").unwrap();
    let source = Dated(vec![
        ("leap", Some("2026-06-30T23:59:60.000Z".into())),
        ("year-10000", Some("+10000-01-01T23:58:59.000Z".into())),
        // An offset past the fourteen hours SQLite reads.
        ("offset", Some("2026-12-27T10:00:00+15:00".into())),
        ("words", Some("yesterday".into())),
        // SQLite reads this one and nothing else here does: no chart can place it.
        ("date-only", Some("2026-12-27".into())),
        ("fine", Some(now())),
        // No date at all is not this rule's: it is stored as it always was.
        ("undated", None),
    ]);

    let report = sync::run(&mut f.db, &opts(), &source).await.unwrap();

    assert_eq!(f.ids(), ["fine", "undated"]);
    assert_eq!(
        f.count("SELECT count(*) FROM tool_calls"),
        2,
        "a refused call's tool rows were written without it"
    );
    assert_eq!(
        report.to_string(),
        "org acme: synced 2 new, 2 total, purged 0\n\
         not stored: 5 calls whose created_at cannot be read as a date"
    );
}

/// One, said as one.
#[tokio::test]
async fn one_unreadable_date_is_said_in_the_singular() {
    let mut f = fixture();
    f.db.create_org("acme").unwrap();
    let source = Dated(vec![("leap", Some("2020-01-01T00:00:60Z".into()))]);

    let report = sync::run(&mut f.db, &opts(), &source).await.unwrap();

    assert_eq!(
        report.to_string(),
        "org acme: synced 0 new, 0 total, purged 0\n\
         not stored: 1 call whose created_at cannot be read as a date"
    );
}

// ---------------------------------------------------------------------------
// What was stored before the rule.
// ---------------------------------------------------------------------------

/// Rows a build from before this step left behind cannot outlive retention either: the
/// purge removes every call whose date SQLite cannot read, with everything keyed to it,
/// and the report line says how many of the purged calls those were.
#[test]
fn the_purge_removes_stored_rows_whose_date_cannot_be_read_and_says_how_many() {
    let mut f = fixture();
    import::run(&mut f.db, "o", &lines(&[json!({ "id": "seed", "created_at": now() })]), true).unwrap();
    let other = f.db.create_org_as("other", "file").unwrap();
    f.stored_before(1, "leap", Some("2020-01-01T00:00:60.000Z"));
    f.stored_before(1, "year-10000", Some("+10000-01-01T23:58:59.000Z"));
    f.stored_before(1, "old", Some("2020-01-01T00:00:00.000Z"));
    f.stored_before(1, "undated", None);
    // Another org's unreadable row is that org's purge's to remove, not this one's.
    f.stored_before(other, "leap", Some("2020-01-01T00:00:60.000Z"));

    let file = lines(&[json!({ "id": "new", "created_at": now() })]);
    let report = import::run(&mut f.db, "o", &file, false).unwrap();

    assert_eq!(
        report.to_string(),
        "org o: imported 1, 3 total, purged 3 (2 of them had a date the database cannot read)"
    );
    assert_eq!(f.ids(), ["leap", "new", "seed", "undated"]);
    assert_eq!(f.count("SELECT count(*) FROM calls WHERE org_id = 1 AND id = 'leap'"), 0);
    for table in ["tool_calls", "pattern_labels", "pattern_matches"] {
        assert_eq!(
            f.count(&format!("SELECT count(*) FROM {table} WHERE org_id = 1")),
            1,
            "{table} kept a row for a purged call, or lost the undated call's"
        );
        assert_eq!(
            f.count(&format!("SELECT count(*) FROM {table} WHERE org_id = {other}")),
            1,
            "{table} lost another org's row"
        );
    }
}

/// The same through a sync, which is the other place retention runs — and with nothing
/// unreadable to remove, the line reads exactly as it always did.
#[tokio::test]
async fn a_sync_purges_them_too_and_an_ordinary_purge_reads_as_before() {
    let mut f = fixture();
    let org = f.db.create_org("acme").unwrap();
    f.stored_before(org, "leap", Some("2019-06-30T23:59:60.000Z"));
    f.stored_before(org, "old", Some("2020-01-01T00:00:00.000Z"));

    let report = sync::run(&mut f.db, &opts(), &Dated(Vec::new())).await.unwrap();

    assert_eq!(
        report.to_string(),
        "org acme: synced 0 new, 0 total, purged 2 (1 of them had a date the database cannot read)"
    );
    assert_eq!(f.count("SELECT count(*) FROM calls"), 0);

    f.stored_before(org, "old", Some("2020-01-01T00:00:00.000Z"));
    let report = sync::run(&mut f.db, &opts(), &Dated(Vec::new())).await.unwrap();
    assert_eq!(report.to_string(), "org acme: synced 0 new, 0 total, purged 1");
}

// ---------------------------------------------------------------------------
// Until the purge has run: the exports.
// ---------------------------------------------------------------------------

/// The purge runs inside a sync or an import, so between the upgrade and the next one of
/// those such a row is still stored. It must not stop the export of every other call: it
/// is left out — a call nobody can age is not one D-5 lets out — and counted.
#[test]
fn an_export_leaves_out_a_call_it_cannot_date_and_does_not_fail() {
    let mut f = fixture();
    import::run(&mut f.db, "o", &lines(&[json!({ "id": "fine", "created_at": now() })]), true).unwrap();
    f.stored_before(1, "leap", Some("2020-01-01T00:00:60.000Z"));
    f.stored_before(1, "year-10000", Some("+10000-01-01T23:58:59.000Z"));

    let mut out = Vec::new();
    let report = export::run(&f.db, "o", &mut out).expect("one unreadable date stopped the export");

    let written = String::from_utf8(out).unwrap();
    assert_eq!(written.lines().count(), 1, "{written}");
    assert!(written.contains("\"fine\""), "{written}");
    assert_eq!(
        report.to_string(),
        "org o: exported 1 call\n\
         not exported: 2 calls (created_at is not a date the database can read; the next sync or import removes them)"
    );
}

#[test]
fn a_regression_set_leaves_out_a_call_it_cannot_date_and_does_not_fail() {
    let mut f = fixture();
    import::run(
        &mut f.db,
        "o",
        &lines(&[json!({ "id": "fine", "created_at": now(), "transcript": "User: hi" })]),
        true,
    )
    .unwrap();
    f.stored_before(1, "leap", Some("2020-01-01T00:00:60.000Z"));
    let conn = f.conn();
    conn.execute(
        "INSERT INTO patterns (id, org_id, name, criterion, rule, mode)
         VALUES (1, 1, 'greets', 'says hi', '{\"any_phrases\":[\"hi\"]}', 'free')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO pattern_matches (pattern_id, org_id, call_id, source) VALUES (1, 1, 'fine', 'rule')",
        [],
    )
    .unwrap();

    let mut out = Vec::new();
    let report = regression::run(&f.db, "o", "greets", &mut out)
        .expect("one unreadable date stopped the regression set");

    let written = String::from_utf8(out).unwrap();
    assert_eq!(written.lines().count(), 1, "{written}");
    assert!(written.contains("\"call_id\":\"fine\""), "{written}");
    assert_eq!(
        report.to_string(),
        "org o, pattern greets: exported 1 case\n\
         not exported: 1 matched call (created_at is not a date the database can read; the next sync or import removes it)"
    );
}
