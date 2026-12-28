//! The sources this build knows, and the one place a provider's name becomes one.

pub mod file;
pub mod vapi;

use crate::db::{Db, Org};
use crate::secrets::Secrets;
use crate::source::Source;
use anyhow::{bail, Result};

/// What `orgs.provider` may hold.
pub const PROVIDERS: [&str; 2] = [vapi::NAME, file::NAME];

/// The provider an org row means. The column defaults to the first provider there ever
/// was, and a NULL in it predates the column meaning anything.
pub fn provider_of(org: &Org) -> &str {
    org.provider.as_deref().unwrap_or(vapi::NAME)
}

/// The source for an org, holding whatever it needs to read that org's account.
///
/// The key comes from the environment first and the encrypted store second, as it always
/// has, and goes nowhere but into the source.
pub fn open(db: &Db, secrets: &Secrets, org: &Org) -> Result<Box<dyn Source>> {
    match provider_of(org) {
        vapi::NAME => Ok(Box::new(vapi::Vapi::stored(db, secrets, org)?)),
        file::NAME => Ok(Box::new(file::File)),
        other => bail!(
            "org {} has provider {other:?}, which this build does not know; it knows {}",
            org.name,
            PROVIDERS.join(", ")
        ),
    }
}
