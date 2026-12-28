use graphify::db::Db;
use graphify::secrets::{org_names, Secrets, Status, BRAIN_NAMES, GLOBAL_NAMES};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock};
use tempfile::TempDir;

/// A distinctive value, so grepping the database file for it means something.
const PLAIN: &str = "sk-plaintext-must-never-land-0001";

/// `get` and `status` read the process environment, which every test shares. Anything
/// that touches an override takes this first so the tests do not race each other.
fn env_lock() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

fn clear_env() {
    for var in [
        "VAPI_API_KEY",
        "ANTHROPIC_API_KEY",
        "OPENAI_API_KEY",
        "TYPESAFE_API_KEY",
        "GRAPHIFY_SECRET",
    ] {
        std::env::remove_var(var);
    }
}

struct Fixture {
    _dir: TempDir,
    db_path: PathBuf,
    key_path: PathBuf,
    db: Db,
    secrets: Secrets,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("graphify.db");
    let key_path = dir.path().join(".secret");
    let db = Db::open(&db_path).unwrap();
    db.create_org("acme").unwrap();
    let secrets = Secrets::open(&key_path).unwrap();
    Fixture {
        _dir: dir,
        db_path,
        key_path,
        db,
        secrets,
    }
}

impl Fixture {
    fn db_bytes(&self) -> Vec<u8> {
        std::fs::read(&self.db_path).unwrap()
    }
}

fn mode_of(path: &std::path::Path) -> u32 {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn chmod(path: &std::path::Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// The spec's acceptance case, both halves.
#[test]
fn a_stored_key_is_absent_from_the_database_file_and_shows_only_its_tail() {
    let _guard = env_lock();
    clear_env();
    let f = fixture();

    f.secrets.set(&f.db, Some(1), "vapi", PLAIN).unwrap();

    let bytes = f.db_bytes();
    assert!(
        !bytes
            .windows(PLAIN.len())
            .any(|w| w == PLAIN.as_bytes()),
        "the plaintext key is sitting in the database file"
    );

    let status = f.secrets.status(&f.db, Some(1)).unwrap();
    assert_eq!(
        status[0],
        Status {
            name: "vapi".into(),
            set: true,
            last4: Some("0001".into()),
        }
    );
}

#[test]
fn a_value_comes_back_out_unchanged() {
    let _guard = env_lock();
    clear_env();
    let f = fixture();

    f.secrets.set(&f.db, Some(1), "vapi", PLAIN).unwrap();

    assert_eq!(
        f.secrets.get(&f.db, Some(1), "vapi").unwrap().unwrap().expose(),
        PLAIN
    );
}

#[test]
fn an_unset_secret_is_none_and_reports_unset() {
    let _guard = env_lock();
    clear_env();
    let f = fixture();

    assert!(f.secrets.get(&f.db, Some(1), "vapi").unwrap().is_none());
    let status = f.secrets.status(&f.db, Some(1)).unwrap();
    assert_eq!(status.len(), org_names("vapi").len());
    assert!(status.iter().all(|s| !s.set && s.last4.is_none()));
}

#[test]
fn setting_a_name_twice_replaces_it() {
    let _guard = env_lock();
    clear_env();
    let f = fixture();

    f.secrets.set(&f.db, Some(1), "vapi", PLAIN).unwrap();
    f.secrets.set(&f.db, Some(1), "vapi", "sk-the-second-one-9999").unwrap();

    assert_eq!(
        f.secrets.get(&f.db, Some(1), "vapi").unwrap().unwrap().expose(),
        "sk-the-second-one-9999"
    );
    assert_eq!(f.secrets.status(&f.db, Some(1)).unwrap()[0].last4.as_deref(), Some("9999"));
}

/// The environment wins, and a variable set to nothing is not an override — an empty
/// `VAPI_API_KEY=` in a compose file must not mask a perfectly good stored key.
#[test]
fn the_environment_overrides_the_store_unless_it_is_empty() {
    let _guard = env_lock();
    clear_env();
    let f = fixture();
    f.secrets.set(&f.db, Some(1), "vapi", PLAIN).unwrap();

    std::env::set_var("VAPI_API_KEY", "sk-from-the-environment-7777");
    assert_eq!(
        f.secrets.get(&f.db, Some(1), "vapi").unwrap().unwrap().expose(),
        "sk-from-the-environment-7777"
    );
    assert_eq!(f.secrets.status(&f.db, Some(1)).unwrap()[0].last4.as_deref(), Some("7777"));

    std::env::set_var("VAPI_API_KEY", "   ");
    assert_eq!(
        f.secrets.get(&f.db, Some(1), "vapi").unwrap().unwrap().expose(),
        PLAIN,
        "an empty variable must fall through to the store"
    );

    clear_env();
    assert_eq!(
        f.secrets.get(&f.db, Some(1), "vapi").unwrap().unwrap().expose(),
        PLAIN
    );
}

/// A key supplied only by the environment is still a key the install has.
#[test]
fn an_environment_only_secret_reads_as_set() {
    let _guard = env_lock();
    clear_env();
    let f = fixture();

    std::env::set_var("ANTHROPIC_API_KEY", "sk-ant-env-only-4242");
    let status = f.secrets.status(&f.db, None).unwrap();
    clear_env();

    let anthropic = status.iter().find(|s| s.name == "anthropic").unwrap();
    assert!(anthropic.set);
    assert_eq!(anthropic.last4.as_deref(), Some("4242"));
}

/// The model keys belong to the install, so they are stored once, under no org.
#[test]
fn a_global_secret_round_trips_and_is_not_an_orgs() {
    let _guard = env_lock();
    clear_env();
    let f = fixture();

    f.secrets.set(&f.db, None, "anthropic", PLAIN).unwrap();

    assert_eq!(
        f.secrets
            .get(&f.db, None, "anthropic")
            .unwrap()
            .unwrap()
            .expose(),
        PLAIN
    );
    // Same name, an org's scope: a different row, and an unset one.
    assert!(f.secrets.get(&f.db, Some(1), "anthropic").unwrap().is_none());

    let global = f.secrets.status(&f.db, None).unwrap();
    assert_eq!(global.len(), GLOBAL_NAMES.len());
    assert_eq!(
        global[0],
        Status {
            name: "anthropic".into(),
            set: true,
            last4: Some("0001".into()),
        }
    );
    // And the org's own status is about the org's own names, so it never mentions it.
    let org = f.secrets.status(&f.db, Some(1)).unwrap();
    assert!(org.iter().all(|s| s.name != "anthropic"));
}

/// TypeSafe is the install's key too: one account is billed and every org's questions
/// spend it, so it lives where the model keys live and never on an org (S-74). The brain
/// is a separate question — `BRAIN_NAMES` answers that one, and this list does not.
#[test]
fn typesafe_is_an_installs_key_and_not_an_orgs() {
    let _guard = env_lock();
    clear_env();
    let f = fixture();

    assert!(
        GLOBAL_NAMES.contains(&"typesafe"),
        "typesafe is not a key this install stores, so Settings has no field for it: \
         {GLOBAL_NAMES:?}"
    );
    for provider in graphify::sources::PROVIDERS {
        let names = org_names(provider);
        assert!(
            !names.contains(&"typesafe"),
            "typesafe is on a {provider} org, which is one key per client for an account we \
             bill once: {names:?}"
        );
    }
    assert_eq!(graphify::secrets::env_var("typesafe"), Some("TYPESAFE_API_KEY"));

    // Unset, it still has a row on the install's status: the settings screen can only
    // offer a field for a name the engine lists.
    let before = f.secrets.status(&f.db, None).unwrap();
    assert_eq!(
        before.iter().find(|s| s.name == "typesafe"),
        Some(&Status {
            name: "typesafe".into(),
            set: false,
            last4: None,
        })
    );

    f.secrets.set(&f.db, None, "typesafe", PLAIN).unwrap();
    assert_eq!(
        f.secrets.get(&f.db, None, "typesafe").unwrap().unwrap().expose(),
        PLAIN
    );
    assert!(f.secrets.get(&f.db, Some(1), "typesafe").unwrap().is_none());

    // And the plaintext is not in the file, the same as every other key.
    assert!(
        !String::from_utf8_lossy(&f.db_bytes()).contains(PLAIN),
        "a plaintext TypeSafe key reached the database"
    );
}

/// The brain labels calls with a model. It has no Jev caller, so it is handed the model
/// keys and not the install's whole keyring — the list that says so is its own.
#[test]
fn the_brain_is_not_handed_the_typesafe_key() {
    assert!(
        !BRAIN_NAMES.contains(&"typesafe"),
        "the brain would be handed a key it has no caller for: {BRAIN_NAMES:?}"
    );
    for name in BRAIN_NAMES {
        assert!(
            GLOBAL_NAMES.contains(&name),
            "{name} is handed to the brain but is not a key this install stores"
        );
    }
}

/// `PRIMARY KEY (org_id, name)` does not constrain rows whose `org_id` is NULL — SQLite
/// counts those NULLs as distinct — so without the partial unique index, replacing a
/// global key would leave the old one behind and `get` could return either.
#[test]
fn setting_a_global_name_twice_replaces_it_rather_than_piling_up() {
    let _guard = env_lock();
    clear_env();
    let f = fixture();

    f.secrets.set(&f.db, None, "openai", PLAIN).unwrap();
    f.secrets
        .set(&f.db, None, "openai", "sk-the-second-one-9999")
        .unwrap();

    let rows: i64 = f
        .db
        .conn()
        .query_row(
            "SELECT count(*) FROM secrets WHERE org_id IS NULL AND name = 'openai'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(rows, 1, "a replaced global secret left its predecessor behind");
    assert_eq!(
        f.secrets
            .get(&f.db, None, "openai")
            .unwrap()
            .unwrap()
            .expose(),
        "sk-the-second-one-9999"
    );
}

/// The whole point of the wrapper: there is no formatting that prints the value.
#[test]
fn a_secret_never_formats_as_its_value() {
    let _guard = env_lock();
    clear_env();
    let f = fixture();
    f.secrets.set(&f.db, Some(1), "vapi", PLAIN).unwrap();

    let secret = f.secrets.get(&f.db, Some(1), "vapi").unwrap().unwrap();

    assert_eq!(format!("{secret:?}"), "***");
    assert_eq!(format!("{secret}"), "***");
}

/// The ciphertext is bound to its row, so lifting one into another name or another org
/// fails instead of handing back the wrong key.
#[test]
fn a_ciphertext_moved_to_another_row_will_not_decrypt() {
    let _guard = env_lock();
    clear_env();
    let f = fixture();
    f.secrets.set(&f.db, Some(1), "vapi", PLAIN).unwrap();
    let (blob, tail) = f.db.secret(Some(1), "vapi").unwrap().unwrap();

    f.db.upsert_secret(Some(1), "anthropic", &blob, tail.as_deref(), "now").unwrap();
    f.db.upsert_secret(Some(2), "vapi", &blob, tail.as_deref(), "now").unwrap();

    for (org, name) in [(Some(1), "anthropic"), (Some(2), "vapi")] {
        let err = f.secrets.get(&f.db, org, name).unwrap_err();
        assert!(err.to_string().contains("could not be decrypted"), "was: {err}");
        assert!(!err.to_string().contains(PLAIN));
    }
}

#[test]
fn a_different_key_cannot_read_the_store() {
    let _guard = env_lock();
    clear_env();
    let f = fixture();
    f.secrets.set(&f.db, Some(1), "vapi", PLAIN).unwrap();

    let other_dir = tempfile::tempdir().unwrap();
    let other = Secrets::open(other_dir.path().join(".secret")).unwrap();

    let err = other.get(&f.db, Some(1), "vapi").unwrap_err();
    assert!(err.to_string().contains("could not be decrypted"), "was: {err}");
}

/// A key file must never exist readable, not even for the instant before a chmod.
#[test]
fn the_key_file_is_created_private() {
    let _guard = env_lock();
    clear_env();
    let f = fixture();

    let mode = mode_of(&f.key_path);
    assert_eq!(mode, 0o600, "mode was {mode:o}");
}

/// Re-opening must reuse the same key, or every restart would orphan every secret.
#[test]
fn the_key_file_is_reused_so_a_restart_still_reads_the_store() {
    let _guard = env_lock();
    clear_env();
    let f = fixture();

    f.secrets.set(&f.db, Some(1), "vapi", PLAIN).unwrap();
    let again = Secrets::open(&f.key_path).unwrap();
    assert_eq!(
        again.get(&f.db, Some(1), "vapi").unwrap().unwrap().expose(),
        PLAIN
    );
}

/// Creating it private is half the job. Nothing graphify does loosens this file — 0600
/// survives any umask — so a loose one arrived from outside: a tar or zip that carried no
/// modes, a `docker cp`, a hand that ran `chmod -R`. Reading it anyway leaves "the mode is
/// the protection" true for one instant of the file's life and false for all the rest.
#[test]
fn a_key_file_anyone_else_can_touch_is_refused() {
    let _guard = env_lock();
    clear_env();
    let f = fixture();

    // Group-writable and other-executable are in this list beside the obvious 0644.
    // Whoever can rewrite the key can put in one they know and wait for the next key to be
    // typed into Settings, which is a compromise that reads no byte of the current store.
    for loose in [0o644, 0o640, 0o604, 0o620, 0o601, 0o666] {
        chmod(&f.key_path, loose);
        let err = Secrets::open(&f.key_path).unwrap_err();
        let msg = format!("{err:#}");
        assert!(msg.contains(&format!("{loose:03o}")), "mode {loose:o}: {msg}");
        assert!(msg.contains("chmod 600"), "mode {loose:o}: {msg}");
        assert!(msg.contains("rotate"), "mode {loose:o}: {msg}");
    }

    // The other side of the check, and not only the mode this file writes for itself: 0400
    // is an operator who went further than graphify did. A check spelled `mode != 0o600`
    // passes every case above and refuses that one.
    for tight in [0o600, 0o400] {
        chmod(&f.key_path, tight);
        assert!(
            Secrets::open(&f.key_path).is_ok(),
            "mode {tight:o} is private and was refused"
        );
    }
}

/// The environment path reads no file, so there is no mode to consult. A loose `.secret`
/// sitting beside the database must not stop a run that never opens it — that is the way
/// through for a filesystem which cannot hold a mode at all.
#[test]
fn graphify_secret_does_not_consult_the_file_at_all() {
    let _guard = env_lock();
    clear_env();
    let f = fixture();
    chmod(&f.key_path, 0o666);

    std::env::set_var("GRAPHIFY_SECRET", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=");
    let opened = Secrets::open(&f.key_path);
    std::env::remove_var("GRAPHIFY_SECRET");

    assert!(opened.is_ok(), "{:#}", opened.unwrap_err());
}

#[test]
fn a_graphify_secret_of_the_wrong_length_is_refused() {
    let _guard = env_lock();
    let dir = tempfile::tempdir().unwrap();

    std::env::set_var("GRAPHIFY_SECRET", "dG9vLXNob3J0");
    let err = Secrets::open(dir.path().join(".secret")).unwrap_err();
    std::env::remove_var("GRAPHIFY_SECRET");

    assert!(format!("{err:#}").contains("32 bytes"), "was: {err:#}");
    assert!(
        !dir.path().join(".secret").exists(),
        "a refused key must not leave a file behind"
    );
}

/// Four characters of a short secret is most of the secret.
#[test]
fn a_short_value_gets_no_tail() {
    let _guard = env_lock();
    clear_env();
    let f = fixture();

    f.secrets.set(&f.db, Some(1), "vapi", "abc123").unwrap();

    let status = f.secrets.status(&f.db, Some(1)).unwrap();
    assert!(status[0].set);
    assert_eq!(status[0].last4, None);
}

/// The documented primary path: an operator supplies the key, and nothing is written to
/// disk for an attacker to find.
#[test]
fn graphify_secret_supplies_the_key_and_writes_no_file() {
    let _guard = env_lock();
    clear_env();
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("graphify.db")).unwrap();
    db.create_org("acme").unwrap();
    let key_path = dir.path().join(".secret");

    // 32 zero bytes, base64. A real deployment generates its own.
    std::env::set_var("GRAPHIFY_SECRET", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=");
    let secrets = Secrets::open(&key_path).unwrap();
    secrets.set(&db, Some(1), "vapi", PLAIN).unwrap();
    let reopened = Secrets::open(&key_path).unwrap();
    let got = reopened.get(&db, Some(1), "vapi").unwrap().unwrap().expose().to_string();
    clear_env();

    assert_eq!(got, PLAIN);
    assert!(!key_path.exists(), "the env key must not be written to disk");
}
