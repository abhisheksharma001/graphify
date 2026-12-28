//! S-164: `graphify doctor`. It says what is stored, and three things it must never do
//! are each held here: show a key or any part of one, send anything anywhere, write.

use assert_cmd::Command;
use graphify::db::{Call, Db};
use graphify::doctor::{self, Key};
use graphify::secrets::Secrets;
use graphify::{demo, sources};
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use tempfile::TempDir;
use wiremock::matchers::any;
use wiremock::{Mock, MockServer, ResponseTemplate};

/// A key unlike anything `doctor` could print by accident. Every four-character window
/// of it is checked for, so its tail — the `last4` the store keeps — is covered too.
const SENTINEL: &str = "Zq7#Xw9!Lm2$Vb5%Kj8&";

struct Fixture {
    dir: TempDir,
    path: PathBuf,
    db: Db,
}

fn fixture() -> Fixture {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("graphify.db");
    let db = Db::open(&path).unwrap();
    Fixture { dir, path, db }
}

/// The binary, pointed at a database, with nothing in the environment that could supply
/// a key or a secret unless the test puts it there.
fn graphify(path: &Path) -> Command {
    let mut cmd = Command::cargo_bin("graphify").unwrap();
    cmd.env("GRAPHIFY_DB", path)
        .env_remove("VAPI_API_KEY")
        .env_remove("GRAPHIFY_SECRET");
    cmd
}

/// Everything the command printed, both streams.
fn said(cmd: &mut Command) -> String {
    let output = cmd.arg("doctor").assert().success();
    let out = output.get_output();
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[track_caller]
fn no_part_of_the_key(text: &str) {
    let chars: Vec<char> = SENTINEL.chars().collect();
    for window in chars.windows(4) {
        let part: String = window.iter().collect();
        assert!(!text.contains(&part), "the output contains {part:?}, a piece of the key:\n{text}");
    }
}

fn call(id: &str, org_id: i64) -> Call {
    Call {
        id: id.into(),
        org_id,
        created_at: Some(graphify::now()),
        ..Call::default()
    }
}

/// Every file in the database's directory, with its bytes.
fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<(String, Vec<u8>)> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            (
                entry.file_name().to_string_lossy().to_string(),
                std::fs::read(entry.path()).unwrap(),
            )
        })
        .collect();
    files.sort();
    files
}

// ---------------------------------------------------------------------------
// What it says.
// ---------------------------------------------------------------------------

#[test]
fn it_reports_each_org_as_stored() {
    let mut f = fixture();
    let acme = f.db.create_org("acme").unwrap();
    demo::run(&mut f.db, chrono::Utc::now()).unwrap();
    graphify::sync::store(
        &mut f.db,
        vec![graphify::source::Record {
            call: Call {
                cost: Some(0.5),
                cost_currency: Some("USD".into()),
                duration_s: Some(0.0),
                ..call("c1", acme)
            },
            tools: Vec::new(),
        }],
    )
    .unwrap();
    drop(f.db);

    let report = doctor::run(&f.path).unwrap();
    let orgs = report.orgs.unwrap();
    let names: Vec<&str> = orgs.iter().map(|o| o.name.as_str()).collect();
    assert_eq!(names, ["acme", "demo"]);

    let acme = &orgs[0];
    assert_eq!(acme.provider, "vapi");
    assert!(acme.known);
    assert_eq!(acme.calls, 1);
    assert!(acme.newest.is_some());
    assert!(acme.last_written.is_some(), "the call was stored, which stamps synced_at");
    // Reported: cost and duration — a stored 0 is a value, not an absence.
    assert!(!acme.unreported.iter().any(|c| c == "cost" || c == "duration_s"));
    assert!(!acme.unreported.iter().any(|c| c == "created_at"));
    assert!(acme.unreported.iter().any(|c| c == "transcript"));
    assert!(acme.unreported.iter().any(|c| c == "tool_calls"));
    // Bookkeeping is not something a source reports, so it is never on the list.
    for own in ["id", "org_id", "synced_at"] {
        assert!(!acme.unreported.iter().any(|c| c == own), "{own} is listed");
    }
    // The platform's fee goes by its normalised name, whatever the table calls it.
    assert!(acme.unreported.iter().any(|c| c == "cost_platform"));
    assert!(!acme.unreported.iter().any(|c| c.contains("vapi")));

    let demo = &orgs[1];
    assert_eq!(demo.provider, "file");
    assert_eq!(demo.key, Key::NotNeeded);
    assert_eq!(demo.calls, demo::CALLS as i64);
    // Some demo calls carry a cost and a transcript, so neither is "not reported"; no
    // demo call carries a recording.
    assert!(!demo.unreported.iter().any(|c| c == "cost" || c == "transcript"));
    assert!(demo.unreported.iter().any(|c| c == "recording_url"));
}

/// One org's empty columns are that org's: another org's filled ones do not cover for it.
#[test]
fn what_is_not_reported_is_counted_per_org() {
    let f = fixture();
    let one = f.db.create_org("one").unwrap();
    let two = f.db.create_org("two").unwrap();
    f.db.upsert_call(&Call {
        cost: Some(1.0),
        ..call("a", one)
    })
    .unwrap();
    f.db.upsert_call(&call("b", two)).unwrap();
    drop(f.db);

    let orgs = doctor::run(&f.path).unwrap().orgs.unwrap();
    assert!(!orgs[0].unreported.iter().any(|c| c == "cost"));
    assert!(orgs[1].unreported.iter().any(|c| c == "cost"));
}

#[test]
fn an_org_with_no_calls_says_nothing_about_what_is_reported() {
    let f = fixture();
    f.db.create_org("acme").unwrap();
    let text = said(&mut graphify(&f.path));

    assert!(text.contains("org acme"), "{text}");
    assert!(text.contains("calls         0"), "{text}");
    assert!(text.contains("last sync     never"), "{text}");
    assert!(text.contains("nothing is stored yet"), "{text}");
    // An empty table is not evidence that a source reports nothing.
    assert!(!text.contains("on any of the 0"), "{text}");
    let orgs = doctor::run(&f.path).unwrap().orgs.unwrap();
    assert!(orgs[0].unreported.is_empty());
}

#[test]
fn an_org_on_a_provider_this_build_does_not_know_is_said_so() {
    let f = fixture();
    f.db.create_org_as("later", "somewhere-else").unwrap();
    // And a NULL provider is the first provider, as `sources::provider_of` has it.
    f.db.create_org("old").unwrap();
    f.db.conn().execute("UPDATE orgs SET provider = NULL WHERE name = 'old'", []).unwrap();
    let expected = sources::provider_of(&f.db.org_by_name("old").unwrap().unwrap()).to_string();

    let orgs = doctor::run(&f.path).unwrap().orgs.unwrap();
    assert_eq!(orgs[0].provider, "somewhere-else");
    assert!(!orgs[0].known);
    assert_eq!(orgs[1].provider, expected);
    assert!(orgs[1].known);

    let text = said(&mut graphify(&f.path));
    assert!(text.contains("not one this build knows (vapi, file)"), "{text}");
}

// ---------------------------------------------------------------------------
// A key is present or it is not. That is all that is ever said about it.
// ---------------------------------------------------------------------------

#[test]
fn a_key_is_missing_stored_or_in_the_environment() {
    let f = fixture();
    let org = f.db.create_org("acme").unwrap();

    let key = |path: &Path| doctor::run(path).unwrap().orgs.unwrap().remove(0).key;
    // `doctor::run` reads the real environment, so this test only asserts on the store;
    // the environment's turn is the command-level test below, which controls it.
    if std::env::var("VAPI_API_KEY").is_ok_and(|v| !v.trim().is_empty()) {
        return;
    }
    assert_eq!(key(&f.path), Key::Missing(Some("VAPI_API_KEY")));

    let secrets = Secrets::open(f.dir.path().join(".secret")).unwrap();
    secrets.set(&f.db, Some(org), "vapi", SENTINEL).unwrap();
    assert_eq!(key(&f.path), Key::Stored);

    // Another org's key is not this org's.
    f.db.create_org("globex").unwrap();
    let orgs = doctor::run(&f.path).unwrap().orgs.unwrap();
    assert_eq!(orgs[1].name, "globex");
    assert_eq!(orgs[1].key, Key::Missing(Some("VAPI_API_KEY")));
}

#[test]
fn a_stored_key_is_reported_present_and_no_part_of_it_is_printed() {
    let f = fixture();
    let org = f.db.create_org("acme").unwrap();
    Secrets::open(f.dir.path().join(".secret"))
        .unwrap()
        .set(&f.db, Some(org), "vapi", SENTINEL)
        .unwrap();
    // The store keeps the key's last four characters for the Settings page. They are a
    // part of the key, and this is the row that would leak them.
    let tail: String =
        f.db.conn().query_row("SELECT last4 FROM secrets", [], |r| r.get(0)).unwrap();
    assert!(SENTINEL.ends_with(&tail) && tail.len() == 4, "the fixture stores no tail");
    drop(f.db);

    let text = said(&mut graphify(&f.path));
    assert!(text.contains("present, in the encrypted store"), "{text}");
    no_part_of_the_key(&text);
}

#[test]
fn a_key_in_the_environment_is_reported_present_and_no_part_of_it_is_printed() {
    let f = fixture();
    f.db.create_org("acme").unwrap();
    drop(f.db);

    let text = said(graphify(&f.path).env("VAPI_API_KEY", SENTINEL));
    assert!(text.contains("present, from the environment (VAPI_API_KEY)"), "{text}");
    no_part_of_the_key(&text);

    // Set to nothing is not set: the same reading `secrets` gives it.
    let text = said(graphify(&f.path).env("VAPI_API_KEY", "  "));
    assert!(text.contains("missing — set VAPI_API_KEY"), "{text}");
}

/// The text guard beside the wire one. `doctor.rs` cannot print what it never holds: it
/// does not open the secret store, does not ask for a value, and selects neither the
/// ciphertext nor the tail. Comments may talk about all of these; code may not name them.
#[test]
fn the_doctor_never_has_a_key_in_its_hands() {
    let text = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/doctor.rs"),
    )
    .unwrap();
    assert!(text.len() > 2000, "doctor.rs is nearly empty, so nothing was checked");
    let code: String = text
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    for word in ["Secrets", ".expose(", "last4", "ciphertext", "secrets.get", "SELECT *"] {
        assert!(!code.contains(word), "doctor.rs names {word}");
    }
    // Nor a way out: no source is opened, so no connector is ever constructed.
    for word in ["sources::open", "Source", "reqwest", "vapi::", "tokio", ".await"] {
        assert!(!code.contains(word), "doctor.rs names {word}");
    }
}

// ---------------------------------------------------------------------------
// Nothing leaves, and nothing is written.
// ---------------------------------------------------------------------------

/// With a key present, an org to check and every request the process could make routed
/// to a mock, nothing arrives. The proxy variables are how the mock sees an HTTPS request
/// to a host it is not: the engine's client honours them, so a "test connection" added
/// to `doctor` would land here as a CONNECT.
#[tokio::test]
async fn doctor_sends_nothing_to_anyone() {
    let server = MockServer::start().await;
    Mock::given(any()).respond_with(ResponseTemplate::new(200)).mount(&server).await;

    let f = fixture();
    f.db.create_org("acme").unwrap();
    drop(f.db);
    let path = f.path.clone();
    let proxy = server.uri();

    let text = tokio::task::spawn_blocking(move || {
        said(graphify(&path)
            .env("VAPI_API_KEY", SENTINEL)
            .env("HTTPS_PROXY", &proxy)
            .env("HTTP_PROXY", &proxy)
            .env("ALL_PROXY", &proxy)
            .env_remove("NO_PROXY")
            .env_remove("no_proxy"))
    })
    .await
    .unwrap();

    assert!(text.contains("org acme"), "{text}");
    let sent = server.received_requests().await.unwrap();
    assert!(sent.is_empty(), "doctor sent {} request(s): {:?}", sent.len(), sent[0].url);
}

#[test]
fn doctor_changes_no_file() {
    let mut f = fixture();
    f.db.create_org("acme").unwrap();
    demo::run(&mut f.db, chrono::Utc::now()).unwrap();
    drop(f.db);
    let before = snapshot(f.dir.path());

    let text = said(&mut graphify(&f.path));
    assert!(text.contains("org demo"), "{text}");

    // Same files, same bytes: no row touched, no migration run, no key file made beside
    // the database, no journal left behind.
    let after = snapshot(f.dir.path());
    let names = |files: &[(String, Vec<u8>)]| files.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
    assert_eq!(names(&before), names(&after));
    assert!(before == after, "doctor changed the contents of a file");
}

#[test]
fn doctor_does_not_create_a_database_to_examine() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("data").join("graphify.db");

    let text = said(&mut graphify(&path));
    assert!(text.contains("not there yet"), "{text}");
    assert!(!path.exists(), "doctor created the database");
    assert!(!path.parent().unwrap().exists(), "doctor created the data directory");
    assert!(doctor::run(&path).unwrap().orgs.is_none());
}

/// A database from before the newest migration is read as it is, and left as it is.
#[test]
fn doctor_does_not_migrate() {
    let f = fixture();
    f.db.create_org("acme").unwrap();
    drop(f.db);
    let version = |path: &Path| -> i64 {
        Connection::open(path).unwrap().query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap()
    };
    Connection::open(&f.path).unwrap().pragma_update(None, "user_version", 1).unwrap();

    let text = said(&mut graphify(&f.path));
    assert!(text.contains("org acme"), "{text}");
    assert_eq!(version(&f.path), 1, "doctor ran the migrations");
}
