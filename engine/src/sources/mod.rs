//! The sources this build knows, and the one place a provider's name becomes one.

pub mod elevenlabs;
pub mod bland;
pub mod file;
pub mod livekit;
pub mod twilio;
pub mod vapi;

use crate::db::{Db, Org};
use crate::secrets::Secrets;
use crate::source::{Field, Source};
use anyhow::{bail, Result};

/// What `orgs.provider` may hold.
pub const PROVIDERS: [&str; 6] =
    [vapi::NAME, file::NAME, elevenlabs::NAME, bland::NAME, twilio::NAME, livekit::NAME];

/// What an org row with no provider in it means: the first provider there was, which is
/// what the column's default has always said.
pub const DEFAULT: &str = PROVIDERS[0];

/// What there is to know about a provider before any org uses it: the word for it, and
/// the names of the secrets an org on it holds (S-103). A provider with no key has none,
/// and an org on it can therefore be handed none.
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct Kind {
    pub provider: &'static str,
    pub secrets: &'static [&'static str],
    /// The normalised columns this provider can fill (S-108). One not listed here is NULL
    /// on every call from it, which is a different fact from NULL on one call, and the
    /// only one a screen can act on before any call has arrived.
    pub reports: &'static [Field],
    /// Whether an org on this provider has a catalog: agents with a prompt and tools of
    /// their own, which [`Source::catalog`] can list (S-150). `false` is a source whose
    /// calls arrive with nothing behind them — a file — and a screen that offers to read
    /// the agent's prompt has to know that before it offers, not after it finds nothing.
    pub catalog: bool,
    /// Whether a real account has ever been read with this source (S-169). `false` is a
    /// connector written from what a vendor publishes that has only answered a mock, and
    /// a screen that offers one has to say so before a key is typed into it. It turns
    /// true when a recorded read of a real account is its fixture (the probe in
    /// `docs/connectors.md`), and not before.
    pub proven: bool,
    /// The reader for this provider's own per-turn latency objects, as its calls store
    /// them in `turn_latencies` (S-173). `None` for a provider that stores none there.
    /// The function lives in the provider's own file; `latency.rs` calls it and never
    /// learns the shape. `None` from it is "this is not what I wrote".
    #[serde(skip)]
    pub per_turn: Option<crate::latency::Reader>,
    /// The environment variable that overrides each secret, by secret name. Not part of
    /// what `/api/sources` says: a browser has no use for the name of a variable.
    #[serde(skip)]
    pub env: &'static [(&'static str, &'static str)],
}

/// One per entry of [`PROVIDERS`], in the same order; a test holds the two together.
pub const KINDS: [Kind; 6] =
    [vapi::KIND, file::KIND, elevenlabs::KIND, bland::KIND, twilio::KIND, livekit::KIND];

/// The provider's description, or `None` for a word this build does not know.
pub fn kind(provider: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|k| k.provider == provider)
}

/// The environment variable that overrides an org secret of this name, whichever provider
/// declares it.
pub fn env_var(secret: &str) -> Option<&'static str> {
    KINDS
        .iter()
        .flat_map(|k| k.env)
        .find(|(name, _)| *name == secret)
        .map(|(_, var)| *var)
}

/// The secrets an org on this provider may hold. Empty for a provider this build does not
/// know: an org it cannot read is not one it should be storing keys for.
pub fn secret_names(provider: &str) -> &'static [&'static str] {
    kind(provider).map_or(&[], |k| k.secrets)
}

/// The provider an org row means. The column defaults to the first provider there ever
/// was, and a NULL in it predates the column meaning anything.
pub fn provider_of(org: &Org) -> &str {
    org.provider.as_deref().unwrap_or(DEFAULT)
}

/// The source for an org, holding whatever it needs to read that org's account.
///
/// The key comes from the environment first and the encrypted store second, as it always
/// has, and goes nowhere but into the source.
pub fn open(db: &Db, secrets: &Secrets, org: &Org) -> Result<Box<dyn Source>> {
    open_at(db, secrets, org, None)
}

/// [`open`], with every source that has an address pointed at `base` instead of its own.
/// `None` is the real thing. The API's tests are the only caller that passes one: it is
/// how the whole path from a route to a provider is run against a mock.
pub fn open_at(
    db: &Db,
    secrets: &Secrets,
    org: &Org,
    base: Option<&str>,
) -> Result<Box<dyn Source>> {
    match provider_of(org) {
        vapi::NAME => Ok(Box::new(match base {
            Some(base) => vapi::Vapi::stored_at(db, secrets, org, base)?,
            None => vapi::Vapi::stored(db, secrets, org)?,
        })),
        file::NAME => Ok(Box::new(file::File)),
        elevenlabs::NAME => Ok(Box::new(elevenlabs::ElevenLabs::open(db, secrets, org, base)?)),
        bland::NAME => Ok(Box::new(bland::Bland::stored(db, secrets, org, base)?)),
        twilio::NAME => Ok(Box::new(twilio::Twilio::open(db, secrets, org, base)?)),
        livekit::NAME => Ok(Box::new(livekit::Livekit::stored(db, secrets, org, base)?)),
        other => bail!(
            "org {} has provider {other:?}, which this build does not know; it knows {}",
            org.name,
            PROVIDERS.join(", ")
        ),
    }
}
