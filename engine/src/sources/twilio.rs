//! Twilio Voice as a [`Source`] (S-121): the read-only client in `twilio.rs` and the
//! mapping below, behind the seam.
//!
//! **A telephony leg, not an agent.** A call here is one connection between a telephone
//! and the carrier. The resource has no transcript, no turns, no tool calls, no latency,
//! no analysis and no agent, so none of those is declared and every one of them is NULL
//! on every call from this source.
//!
//! **Never run against the live service.** Every key read below is from the
//! `api.v2010.account.call` schema in `twilio/twilio-oai` at commit `a3e1143` (tagged
//! `2.13.0`; its own changelog's newest entry is 2.12.1), `spec/json/twilio_api_v2010.json`.
//! None has been seen in a real response. That document names a call's statuses and does
//! not define them, and it shows the sign of a price only in its examples; what was made
//! of each is said where it is used.
//!
//! This file makes no request of its own. Every one goes through `twilio.rs`, which is
//! the file `engine/tests/outbound.rs` holds to GET.

use crate::db::{Call, Db, Org};
use crate::secrets::Secrets;
use crate::source::{self, Catalog, Checked, Field, Pending, Probe, Record, Scope, Source, Window};
use crate::twilio::{fetch_calls_at, instant, probe_at, Auth, FetchOpts, Retry, DEFAULT_BASE};
use anyhow::{bail, Context, Result};
use chrono::SecondsFormat;
use serde_json::Value;

/// What `orgs.provider` holds, and the name the account's token is stored under.
pub const NAME: &str = "twilio";

/// The name the account identifier is stored under. Not a password, and stored as one
/// anyway, so that neither half of the pair is a special case anywhere.
pub const ACCOUNT: &str = "twilio_account_sid";

/// Two secrets per org, in the order a person is asked for them. The variables are the
/// ones the vendor's own helper library reads (`twilio` 9.14.1, `base/client_base.py`).
pub const KIND: super::Kind = super::Kind {
    provider: NAME,
    secrets: &[ACCOUNT, NAME],
    reports: REPORTS,
    // A carrier account has calls and no agents: nothing to list, no prompt to read.
    catalog: false,
    proven: false,
    per_turn: None,
    env: &[(ACCOUNT, "TWILIO_ACCOUNT_SID"), (NAME, "TWILIO_AUTH_TOKEN")],
};

/// What a call resource can fill: when, how long, how it ended, which number, which way,
/// and what the connection cost. Everything about what was *said* is absent, and so is
/// everything that needs a second request (a recording is a sub-resource; it is never
/// asked for).
const REPORTS: &[Field] = &[
    Field::PhoneNumberId,
    Field::CallType,
    Field::Status,
    Field::CreatedAt,
    Field::StartedAt,
    Field::EndedAt,
    Field::DurationS,
    Field::WhyEnded,
    Field::EndedGroup,
    Field::Cost,
    Field::CostTransport,
    Field::CostCurrency,
];

pub struct Twilio {
    base: String,
    auth: Auth,
    retry: Retry,
}

impl Twilio {
    /// Against an explicit base, so a test can point at a mock.
    pub fn at(base: impl Into<String>, account: impl Into<String>, token: impl Into<String>) -> Self {
        Twilio {
            base: base.into(),
            auth: Auth {
                account: account.into(),
                token: token.into(),
            },
            retry: Retry::default(),
        }
    }

    /// The same, with a retry policy a test does not have to sleep through.
    pub fn retrying(mut self, retry: Retry) -> Self {
        self.retry = retry;
        self
    }

    /// With the org's own pair: the environment first, then the encrypted store. `base`
    /// is `None` for the real API; a test of the whole path passes a mock's address.
    /// Each value is exposed once, into this struct, and is never returned.
    pub fn open(db: &Db, secrets: &Secrets, org: &Org, base: Option<&str>) -> Result<Self> {
        let account = secrets.get(db, Some(org.id), ACCOUNT)?;
        let token = secrets.get(db, Some(org.id), NAME)?;
        match (account, token) {
            (Some(account), Some(token)) => Ok(Twilio::at(
                base.unwrap_or(DEFAULT_BASE),
                account.expose(),
                token.expose(),
            )),
            (None, _) => bail!(
                "no Twilio account SID for org {}: set TWILIO_ACCOUNT_SID or store one via the API",
                org.name
            ),
            (_, None) => bail!(
                "no Twilio auth token for org {}: set TWILIO_AUTH_TOKEN or store one via the API",
                org.name
            ),
        }
    }
}

impl Source for Twilio {
    fn provider(&self) -> &'static str {
        NAME
    }

    fn reports(&self) -> &'static [Field] {
        KIND.reports
    }

    /// One GET of one call's worth of the list, tried once. There are no assistants on a
    /// carrier account, so the answer to "how many" is none.
    fn check(&self) -> Probe {
        let (base, auth) = (self.base.clone(), self.auth.clone());
        Box::pin(async move {
            probe_at(&base, &auth).await?;
            Ok(Checked { assistants: 0 })
        })
    }

    fn catalog(&self, _org_id: i64) -> Pending<'_, Catalog> {
        Box::pin(async { Ok(Catalog::default()) })
    }

    fn calls<'a>(&'a self, window: &'a Window, scope: &'a Scope<'a>) -> Pending<'a, Vec<Record>> {
        Box::pin(async move {
            let fetch = FetchOpts {
                last: window.last,
                since: window.since.clone(),
            };
            fetch_calls_at(&self.base, &self.auth, &fetch, self.retry)
                .await?
                .iter()
                .map(|raw| record(raw, scope.org_id))
                .collect()
        })
    }
}

/// One call resource → one record. Pure: no clock, no database, no request.
///
/// A value the resource did not carry is `None`. The schema marks every property
/// nullable and describes several as "empty" rather than absent, so null, a missing key
/// and an empty string are all read as "not said".
pub fn record(raw: &Value, org_id: i64) -> Result<Record> {
    let id = text(raw, "sid").context("a call came back with no sid")?;

    // A row with no `created_at` is never removed by retention, so a call without a
    // readable one is refused rather than stored.
    let created_at = at(raw, "date_created")
        .with_context(|| format!("call {id} came back with no readable date_created"))?;

    // The status is the only thing the resource says about how a call ended, and only a
    // finished call has ended at all. Which way the call went decides what two of the
    // statuses can be said to mean.
    let status = text(raw, "status");
    let direction = text(raw, "direction");
    let ended_group = status.as_deref().and_then(|status| group(status, direction.as_deref()));
    let ended_reason = ended_group.and(status.clone());

    let charge = charge(raw);

    let call = Call {
        id,
        org_id,
        // The resource the number belongs to, never the number itself.
        phone_number_id: text(raw, "phone_number_sid"),
        // Which way the call went, in the resource's own words.
        call_type: direction,
        status,
        created_at: Some(created_at),
        started_at: at(raw, "start_time"),
        ended_at: at(raw, "end_time"),
        // A string of seconds, empty for a call that was busy, failed or never answered:
        // no duration, which is not a duration of zero.
        duration_s: text(raw, "duration")
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|s| s.is_finite() && *s >= 0.0),
        ended_reason,
        ended_group: ended_group.map(str::to_string),
        // The one charge the resource carries is for the connection, and it is all this
        // source knows the call cost: the total and its transport part are that figure.
        // What the vendor bills beside it (answering-machine detection, speech, a SIP
        // REFER) is not in the resource, so the total is a floor and not the bill.
        cost: charge.as_ref().map(|(amount, _)| *amount),
        cost_transport: charge.as_ref().map(|(amount, _)| *amount),
        cost_currency: charge.map(|(_, unit)| unit),
        // Everything not named stays `None`, `synced_at` included: that is the caller's.
        ..Call::default()
    };

    Ok(Record {
        call,
        tools: Vec::new(),
    })
}

/// What the call was charged and in what currency, or nothing.
///
/// `price` is "the charge for this call", a decimal in a string. Nothing the vendor
/// publishes says in words which sign a charge has. Every one of the eleven priced calls
/// in its document's examples is below zero (`"-0.200"`), so a charge is read as money
/// leaving the account: an amount at or below zero is stored as its size. An amount above
/// zero — which no example of a call shows, and whose meaning is therefore not known — is
/// not stored at all, so the worst a wrong reading of the sign can do is leave a cost
/// out. `price_unit` is the account's currency; without one in the shape a unit has, the
/// amount is an amount of nothing and is left out. Never converted, never assumed to be
/// dollars.
fn charge(raw: &Value) -> Option<(f64, String)> {
    let unit = text(raw, "price_unit").filter(|u| u != source::CREDITS && source::is_unit(u))?;
    let price = text(raw, "price")?.parse::<f64>().ok().filter(|p| p.is_finite())?;
    (price <= 0.0).then(|| (price.abs(), unit))
}

/// A call's status → one of the eleven groups in `source::ENDED_GROUPS`, or `None` for a
/// call that has not ended. The statuses are this platform's words and are spelled in
/// this file only.
///
/// The vendor's document lists these eight words and defines none of them, so each line
/// below is a reading of the word, held to what little the document does say (a call
/// that was "busy, failed, unanswered, or ongoing" has no duration), and not a fact about
/// the live service.
fn group(status: &str, direction: Option<&str>) -> Option<&'static str> {
    Some(match status {
        // Not over yet, so there is no way it ended.
        "queued" | "ringing" | "in-progress" => return None,
        // Answered and hung up. The resource does not say by whom.
        "completed" => "unknown",
        // Engaged, or left to ring. On a call this account placed, that is the far end:
        // the same thing the first provider's busy and did-not-answer reasons group as.
        // On a call that came in, or one whose direction is not said, the word does not
        // say which side declined, so nobody is named.
        "busy" | "no-answer" if placed(direction) => "customer",
        "busy" | "no-answer" => "other",
        // The carrier could not put the call through.
        "failed" => "transport",
        // `canceled`: stopped before it was answered, and by which side is not said. And
        // anything the list does not hold today: a code nobody has mapped.
        _ => "other",
    })
}

/// Whether the account placed the call, by the direction the resource states: through
/// the API, from a `<Dial>`, or out of its own trunk to the telephone network.
fn placed(direction: Option<&str>) -> bool {
    matches!(direction, Some("outbound-api" | "outbound-dial" | "trunking-terminating"))
}

/// An RFC 2822 date under `key` → the one shape every instant has at the seam.
fn at(raw: &Value, key: &str) -> Option<String> {
    instant(&text(raw, key)?).map(|at| at.to_rfc3339_opts(SecondsFormat::Millis, true))
}

/// A string under `key`, without the space around it, unless nothing is left.
fn text(raw: &Value, key: &str) -> Option<String> {
    raw.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}
