//! S-150: a provider says whether it has a catalog, so a screen can ask before it offers.
//!
//! The wizard used to offer "read the agent's prompt" to every org. For an org filled from
//! a file there is no agent to read: the offer was a checkbox that could never be ticked,
//! under a hint telling the reader to select an assistant that did not exist.

use graphify::db::{Db, Org};
use graphify::secrets::Secrets;
use graphify::sources::{self, file, livekit, twilio, vapi};
use tempfile::TempDir;

#[test]
fn each_provider_says_whether_it_has_a_catalog() {
    let says = |provider: &str| sources::kind(provider).unwrap().catalog;
    assert!(says(vapi::NAME));
    assert!(!says(file::NAME));
    // A carrier account has calls and no agents: there is no prompt to offer to read.
    assert!(!says(twilio::NAME));
    assert!(!says(livekit::NAME));
}

/// What goes to the browser: a plain boolean beside the provider's name, on every entry.
#[test]
fn the_flag_is_part_of_what_a_source_says_about_itself() {
    let said = serde_json::to_value(sources::KINDS).unwrap();
    for (kind, json) in sources::KINDS.iter().zip(said.as_array().unwrap()) {
        assert_eq!(json["catalog"], serde_json::json!(kind.catalog), "{}", kind.provider);
    }
}

/// The flag is a promise about `Source::catalog`, held from the side that can be checked
/// without an account: a provider that says it has none hands back none. With `catalog:
/// true` written on the file provider this fails.
#[tokio::test]
async fn a_provider_with_no_catalog_lists_nothing() {
    let dir = TempDir::new().unwrap();
    let db = Db::open(dir.path().join("graphify.db")).unwrap();
    let secrets = Secrets::open(dir.path().join("key")).unwrap();

    for kind in sources::KINDS.iter().filter(|k| !k.catalog) {
        let org = Org {
            id: 1,
            name: "o".into(),
            provider: Some(kind.provider.into()),
            keep_days: None,
            max_calls: None,
            created_at: None,
        };
        // A provider that holds a key is opened with one. It is not a key, and the source
        // is aimed at an address nothing listens on: the promise is that nothing is asked.
        for name in kind.secrets {
            secrets.set(&db, Some(org.id), name, "not-a-key").unwrap();
        }
        let source = sources::open_at(&db, &secrets, &org, Some("http://127.0.0.1:1")).unwrap();
        let catalog = source.catalog(1).await.unwrap();
        assert!(
            catalog.assistants.is_empty() && catalog.tools.is_empty(),
            "{} says it has no catalog and listed one",
            kind.provider
        );
    }
    assert!(sources::KINDS.iter().any(|k| !k.catalog), "nothing was checked");
}
