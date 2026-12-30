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
        .env_remove("TWILIO_ACCOUNT_SID")
        .env_remove("TWILIO_AUTH_TOKEN")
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

// ---------------------------------------------------------------------------
// S-165: what the source declares, and what the stored calls show. Two lists.
// ---------------------------------------------------------------------------

/// The line of the report that starts with `label`, for the org called `org`.
fn line<'a>(text: &'a str, org: &str, label: &str) -> &'a str {
    let from = text.find(&format!("org {org}\n")).unwrap_or_else(|| panic!("no org {org}: {text}"));
    text[from..]
        .lines()
        .skip(1)
        .take_while(|l| l.starts_with("  "))
        .find(|l| l.trim_start().starts_with(label))
        .unwrap_or_else(|| panic!("org {org} has no {label:?} line: {text}"))
}

#[test]
fn what_a_source_declares_and_what_the_calls_show_are_two_lists() {
    let mut f = fixture();
    let acme = f.db.create_org("acme").unwrap();
    demo::run(&mut f.db, chrono::Utc::now()).unwrap();
    f.db.upsert_call(&Call { cost: Some(0.5), ..call("c1", acme) }).unwrap();
    drop(f.db);

    let orgs = doctor::run(&f.path).unwrap().orgs.unwrap();
    let (acme, demo) = (&orgs[0], &orgs[1]);

    // Declared: a file has no key for a component latency, on any call there will ever be.
    let never = demo.never.as_ref().expect("the file source declares what it reports");
    assert!(never.iter().any(|c| c == "lat_model_avg_ms"), "{never:?}");
    assert!(!never.iter().any(|c| c == "recording_url" || c == "cost"), "{never:?}");
    // Measured: a file can carry a recording URL, and no demo call does.
    let silent = demo.silent();
    assert!(silent.contains(&"recording_url"), "{silent:?}");
    // And the two do not overlap: a column the source cannot fill is not "could have".
    assert!(!silent.iter().any(|c| never.iter().any(|n| n == c)), "{silent:?} / {never:?}");
    assert!(demo.contradicted.is_empty(), "{:?}", demo.contradicted);

    // The other source declares all but one column — the normalised per-turn list, which
    // only a file fills (S-139) — and everything else empty is something it could have said.
    assert_eq!(acme.never.as_deref(), Some(&["turn_latencies_ms".to_string()][..]));
    assert!(!acme.silent().contains(&"turn_latencies_ms"));
    assert!(acme.silent().contains(&"transcript"));

    let text = said(&mut graphify(&f.path));
    let declared = line(&text, "demo", "never reports");
    assert!(declared.contains("lat_model_avg_ms"), "{declared}");
    assert!(declared.contains("file") && declared.contains("declares"), "{declared}");
    assert!(!declared.contains("recording_url"), "{declared}");
    let measured = line(&text, "demo", "not reported");
    assert!(measured.contains("recording_url"), "{measured}");
    assert!(!measured.contains("lat_model_avg_ms"), "{measured}");
    assert!(measured.contains(&format!("on any of the {} stored calls", demo::CALLS)), "{measured}");
    assert!(line(&text, "acme", "never reports").ends_with("cannot report: turn_latencies_ms"), "{text}");

    // The closing sentence says which list is which, and no longer says there is no
    // declared one.
    assert!(!text.contains("It is not a list the source declares"), "{text}");
    assert!(text.contains("\"Never reports\" is what the source declares"), "{text}");
    assert!(text.contains("\"Not reported\" is read off the calls stored"), "{text}");
}

/// A declaration is about the source, so it does not wait for a call to arrive. The
/// measurement does.
#[test]
fn the_declared_list_is_shown_before_any_call_is_stored() {
    let f = fixture();
    f.db.create_org_as("sheet", "file").unwrap();
    drop(f.db);

    let text = said(&mut graphify(&f.path));
    assert!(line(&text, "sheet", "never reports").contains("lat_model_avg_ms"), "{text}");
    assert!(line(&text, "sheet", "not reported").contains("nothing is stored yet"), "{text}");
}

/// A provider this build has no source for has declared nothing, which is not the same as
/// declaring that it reports everything.
#[test]
fn a_provider_with_no_source_has_no_declaration_and_is_not_given_one() {
    let f = fixture();
    let later = f.db.create_org_as("later", "somewhere-else").unwrap();
    f.db.upsert_call(&Call { cost: Some(1.0), ..call("a", later) }).unwrap();
    drop(f.db);

    let orgs = doctor::run(&f.path).unwrap().orgs.unwrap();
    assert_eq!(orgs[0].never, None);
    // With nothing declared, everything empty is still listed as measured.
    assert!(orgs[0].silent().contains(&"transcript"));

    let text = said(&mut graphify(&f.path));
    assert!(line(&text, "later", "never reports").contains("no declaration"), "{text}");
}

/// The two lists disagreeing is what a doctor is for: a stored call that fills a column
/// its source says it never reports is said out loud, not folded into either list.
#[test]
fn a_stored_value_the_source_says_it_never_reports_is_called_out() {
    let f = fixture();
    let sheet = f.db.create_org_as("sheet", "file").unwrap();
    f.db.upsert_call(&Call { lat_model_avg_ms: Some(120.0), ..call("a", sheet) }).unwrap();
    f.db.upsert_call(&call("b", sheet)).unwrap();
    drop(f.db);

    let orgs = doctor::run(&f.path).unwrap().orgs.unwrap();
    assert_eq!(orgs[0].contradicted, ["lat_model_avg_ms"]);

    let text = said(&mut graphify(&f.path));
    let odd = line(&text, "sheet", "unexpected");
    assert!(odd.contains("lat_model_avg_ms"), "{odd}");
    assert!(!said(&mut graphify(&fixture().path)).contains("unexpected"));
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
    // Whatever the build knows, in the registry's own order: a connector that lands is
    // listed here without this line being told.
    let known = format!("not one this build knows ({})", sources::PROVIDERS.join(", "));
    assert!(known.contains("(vapi, file"), "{known}");
    assert!(text.contains(&known), "{text}");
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

// --- a provider that takes two secrets (S-121) ------------------------------------------

/// An account identifier unlike anything `doctor` could print by accident: the other half
/// of a pair, stored as a secret beside the token and treated as one.
const ACCOUNT_SENTINEL: &str = "ACcccccccccccccccccccccccccccccccc";

#[track_caller]
fn no_part_of_the_account(text: &str) {
    for window in ACCOUNT_SENTINEL.as_bytes().windows(6) {
        let part = std::str::from_utf8(window).unwrap();
        assert!(!text.contains(part), "the output contains {part:?}, a piece of the account:\n{text}");
    }
}

/// A provider that authenticates with a pair has a key when it has both halves. One half
/// is not "present": the org cannot be read with it, and the half that is missing is the
/// one named.
#[test]
fn a_provider_with_two_secrets_is_missing_until_it_has_both() {
    use sources::twilio::{ACCOUNT, NAME};
    let f = fixture();
    let org = f.db.create_org_as("carrier", NAME).unwrap();
    assert_eq!(sources::secret_names(NAME), [ACCOUNT, NAME]);

    let key = |path: &Path| doctor::run(path).unwrap().orgs.unwrap().remove(0).key;
    // As above: `doctor::run` reads the real environment, so the store is all this
    // asserts on; the command-level test below controls the environment.
    if ["TWILIO_ACCOUNT_SID", "TWILIO_AUTH_TOKEN"]
        .iter()
        .any(|var| std::env::var(var).is_ok_and(|v| !v.trim().is_empty()))
    {
        return;
    }
    assert_eq!(key(&f.path), Key::Missing(Some("TWILIO_ACCOUNT_SID")));

    let secrets = Secrets::open(f.dir.path().join(".secret")).unwrap();
    secrets.set(&f.db, Some(org), ACCOUNT, ACCOUNT_SENTINEL).unwrap();
    assert_eq!(key(&f.path), Key::Missing(Some("TWILIO_AUTH_TOKEN")));

    // The token alone is not a key either, and what is missing is the identifier.
    f.db.conn().execute("DELETE FROM secrets", []).unwrap();
    secrets.set(&f.db, Some(org), NAME, SENTINEL).unwrap();
    assert_eq!(key(&f.path), Key::Missing(Some("TWILIO_ACCOUNT_SID")));

    secrets.set(&f.db, Some(org), ACCOUNT, ACCOUNT_SENTINEL).unwrap();
    assert_eq!(key(&f.path), Key::Stored);

    let text = said(&mut graphify(&f.path));
    assert!(text.contains("present, in the encrypted store"), "{text}");
    no_part_of_the_key(&text);
    no_part_of_the_account(&text);
}

#[test]
fn a_pair_in_the_environment_is_named_by_both_variables_and_neither_half_is_printed() {
    let f = fixture();
    let org = f.db.create_org_as("carrier", sources::twilio::NAME).unwrap();

    // One variable is half a key: the other half is what is missing.
    let text = said(graphify(&f.path).env("TWILIO_ACCOUNT_SID", ACCOUNT_SENTINEL));
    assert!(text.contains("missing — set TWILIO_AUTH_TOKEN"), "{text}");
    no_part_of_the_account(&text);

    let text = said(graphify(&f.path)
        .env("TWILIO_ACCOUNT_SID", ACCOUNT_SENTINEL)
        .env("TWILIO_AUTH_TOKEN", SENTINEL));
    assert!(
        text.contains("present, from the environment (TWILIO_ACCOUNT_SID, TWILIO_AUTH_TOKEN)"),
        "{text}"
    );
    no_part_of_the_key(&text);
    no_part_of_the_account(&text);

    // One half from a variable and one from the store is a whole key, and a stored row
    // is part of it: it is not called an environment key.
    Secrets::open(f.dir.path().join(".secret"))
        .unwrap()
        .set(&f.db, Some(org), sources::twilio::NAME, SENTINEL)
        .unwrap();
    let text = said(graphify(&f.path).env("TWILIO_ACCOUNT_SID", ACCOUNT_SENTINEL));
    assert!(text.contains("present, in the encrypted store"), "{text}");
    no_part_of_the_key(&text);
    no_part_of_the_account(&text);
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
    for word in ["sources::open", "Source", "reqwest", "vapi::", "twilio::", "tokio", ".await"] {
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
