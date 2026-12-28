//! Bland HTTP client. Read-only by construction: this file is named on `DATA_CONNECTORS`
//! in `engine/tests/outbound.rs`, which holds it to `reqwest::Client::get` and no other
//! verb, and `engine/tests/bland.rs` watches what actually leaves.
//!
//! **Never run against the live service.** Nothing here was read off a recorded response:
//! there is no key on the build machine and no probe has been run. Every path, parameter
//! and key below was read in Bland's own published artifacts instead (S-123 in
//! `docs/spec.md` says which file backs which fact):
//!
//! - `github.com/CINTELLILABS/docs` @ `42a82fc`, the source of the API reference:
//!   `api-v1/get/calls.mdx`, `api-v1/get/calls-id.mdx`, `api-v1/get/me.mdx`;
//! - npm `bland-cli` 0.10.1, the vendor's own client (`dist/lib/api.js`,
//!   `dist/commands/call.js`);
//! - npm `@blandsdk/n8n-nodes-bland` 0.3.0, the vendor's own n8n node.
//!
//! Three requests exist, all GET: the account (`/v1/me`), the list of calls (`/v1/calls`)
//! and one call (`/v1/calls/{call_id}`). The list carries no transcript — the reference
//! says so — which is why each call is read again on its own.
//!
//! The same artifacts document two ways to download a call's audio. Neither path is
//! written in this file, neither is requested, and neither ever will be: `recording_url`
//! is a URL the call carries, and that is all this program keeps. (S-123 names both, so
//! that a reviewer knows what to look for.)

use anyhow::{bail, Context, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use reqwest::header::{HeaderValue, AUTHORIZATION};
use serde_json::Value;
use std::collections::HashSet;
use std::time::Duration;

/// The host the reference gives "for most accounts". It pairs its EU, Canada and Asia
/// dashboards with hosts of their own, and there is no setting for one of those here
/// yet (S-123, "Not done").
pub const DEFAULT_BASE: &str = "https://api.bland.ai";

/// Rows asked for per list request. The reference gives `limit` a default of 1000 and the
/// vendor's n8n node refuses more than 1000; a hundred is inside both and keeps a page
/// small. Not a documented cap — a choice.
const PAGE: usize = 100;

/// Which calls to fetch. `last` is the hard stop.
#[derive(Debug, Default)]
pub struct FetchOpts {
    /// Stop once this many calls have been collected.
    pub last: usize,
    /// Leave out every call created at or before this instant, and stop paging at the
    /// first page that holds one. Fixed-width UTC as `sync` hands it over, or any RFC 3339
    /// instant.
    pub since: Option<String>,
}

/// How hard to retry a request that came back 429 or 5xx.
#[derive(Debug, Clone, Copy)]
pub struct Retry {
    /// Attempts after the first one.
    pub max: u32,
    /// Delay before the first retry; doubles each time.
    pub base_ms: u64,
}

impl Default for Retry {
    fn default() -> Self {
        Retry {
            max: 5,
            base_ms: 500,
        }
    }
}

/// One read of the account, which is what the vendor's own tools use to try a key.
/// Nothing in the answer is kept: that it came back at all is the answer.
pub async fn account_at(base: &str, key: &str, retry: Retry) -> Result<()> {
    let http = client()?;
    get_json(&http, base, "/v1/me", key, &[], retry).await.map(|_| ())
}

/// The newest calls, each as its own detail object, newest first.
///
/// Two steps. The list is walked from the top — it is newest first unless asked otherwise,
/// and this never asks otherwise — by `from`, the index of the first row wanted, until
/// there are `last` calls, the list has no more, or a page holds a call at or before
/// `since`. Then each call kept is read once by id, because the list has no transcript.
///
/// "No more" is the list's own `total_count` when it states one, and a page that came
/// back short only when it does not: a service that hands over fewer rows than it was
/// asked for is then read to the end, rather than stopped at its first page with the rest
/// never synced and nothing said.
///
/// The walk does not trust the paging it has never seen run. An id that comes back twice
/// is taken once, and a page with nothing new on it ends the walk whatever the total
/// says; a service that ignored `from` would otherwise be asked for the same page for
/// ever. Every round that does not end the walk adds a call, so there are at most `last`.
pub async fn fetch_calls_at(
    base: &str,
    key: &str,
    opts: &FetchOpts,
    retry: Retry,
) -> Result<Vec<Value>> {
    let http = client()?;

    // `sync` hands this over in the fixed-width form already. A person may have typed it
    // with an offset, so it is read as the instant it names: what follows compares times,
    // not spellings.
    let since = opts.since.as_deref().map(|s| instant(s).unwrap_or_else(|| s.to_string()));

    let mut kept: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut from = 0usize;

    while kept.len() < opts.last {
        let want = PAGE.min(opts.last - kept.len());
        let query = [("from", from.to_string()), ("limit", want.to_string())];
        let page = get_json(&http, base, "/v1/calls", key, &query, retry).await?;
        let Some(rows) = page.get("calls").and_then(Value::as_array) else {
            // Not "no calls": an answer in a shape nobody has seen is not an empty account.
            bail!("GET /v1/calls answered without a list of calls");
        };

        let mut fresh = 0usize;
        let mut hit_since = false;
        for row in rows {
            let Some(id) = call_id(row) else {
                bail!("GET /v1/calls listed a call with no call_id");
            };
            // The one id escaping cannot make into a segment: a URL reads a lone `.` or
            // `..` as "here" or "up", and the request would leave for some other path.
            if matches!(id.as_str(), "." | "..") {
                bail!("GET /v1/calls listed a call whose call_id is not an id");
            }
            if !seen.insert(id.clone()) {
                continue;
            }
            fresh += 1;
            let created = row.get("created_at").and_then(Value::as_str).and_then(instant);
            if let (Some(since), Some(at)) = (since.as_deref(), created.as_deref()) {
                if at <= since {
                    // The rest of the page is read all the same: the order is the
                    // provider's, and one old row is no reason to drop a newer one that
                    // happens to follow it.
                    hit_since = true;
                    continue;
                }
            }
            kept.push(id);
        }

        from += rows.len();
        let more = match page.get("total_count").and_then(Value::as_u64) {
            Some(total) => (from as u64) < total,
            None => rows.len() >= want,
        };
        if hit_since || fresh == 0 || !more {
            break;
        }
    }
    kept.truncate(opts.last);

    let mut out = Vec::with_capacity(kept.len());
    for id in &kept {
        let path = format!("/v1/calls/{}", segment(id));
        out.push(get_json(&http, base, &path, key, &[], retry).await?);
    }
    Ok(out)
}

/// An instant as Bland writes one — RFC 3339 with an offset, to the second or to the
/// microsecond — in the one shape every instant has past the seam: UTC, milliseconds,
/// fixed width, so that string order is time order. `None` for anything else.
pub fn instant(raw: &str) -> Option<String> {
    DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|at| at.with_timezone(&Utc).to_rfc3339_opts(SecondsFormat::Millis, true))
}

/// A call's own id, as text. The reference's example is a string; its field table calls
/// it a number. Either is taken, and neither is changed.
pub fn call_id(row: &Value) -> Option<String> {
    match row.get("call_id")? {
        Value::String(id) if !id.trim().is_empty() => Some(id.clone()),
        Value::Number(id) => Some(id.to_string()),
        _ => None,
    }
}

fn client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .context("building the HTTP client")
}

/// An id as one segment of a path. Everything that is not a letter, a digit or one of
/// `-._~` is escaped, so an id can never add a segment of its own: whatever a list
/// returns, the path asked for is a call's and not something under it. (The caller has
/// already refused the two ids made only of dots, which no escaping helps.)
fn segment(id: &str) -> String {
    let mut out = String::with_capacity(id.len());
    for byte in id.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// One GET, retried on 429/5xx with doubling backoff, and its JSON with the envelope off.
///
/// The key goes into the `authorization` header and into nothing else: not the URL, not a
/// message. It is marked sensitive so that a debug print of the request does not carry it
/// either.
///
/// It is sent as `Bearer <key>`. The reference says to (`api-v1/post/calls.mdx`: "Send it
/// as `Bearer YOUR_API_KEY`. A bare `Authorization: YOUR_API_KEY` with no prefix is also
/// accepted, so older examples keep working"), and the vendor's own client sends that to
/// these three paths. The bare key is the older form, and the page for a call still shows
/// it; which of the two the service really takes on a read is for the probe.
async fn get_json(
    http: &reqwest::Client,
    base: &str,
    path: &str,
    key: &str,
    query: &[(&str, String)],
    retry: Retry,
) -> Result<Value> {
    let url = format!("{}{path}", base.trim_end_matches('/'));
    let Ok(mut auth) = HeaderValue::from_str(&format!("Bearer {key}")) else {
        // Said without the value: this is the one message written while holding it.
        bail!("the Bland key holds a character an HTTP header cannot carry");
    };
    auth.set_sensitive(true);

    for attempt in 0..=retry.max {
        let res = http
            .get(&url)
            .header(AUTHORIZATION, auth.clone())
            .query(query)
            .send()
            .await
            .with_context(|| format!("GET {path} failed"))?;
        let status = res.status();

        if status.is_success() {
            let body = res
                .json::<Value>()
                .await
                .with_context(|| format!("GET {path} body"))?;
            return unwrapped(body, path, key);
        }
        // Anything else is the caller's problem: a bad key, a bad id. Do not retry.
        if status.as_u16() != 429 && !status.is_server_error() {
            bail!("GET {path} returned {status}");
        }
        if attempt < retry.max {
            tokio::time::sleep(Duration::from_millis(retry.base_ms << attempt)).await;
        }
    }

    bail!("GET {path} kept failing after {} retries", retry.max)
}

/// The payload of an answer. The vendor's own client (`bland-cli`, `dist/lib/api.js`)
/// takes three shapes from this API and so does this: `{ "data": { … }, "errors": null }`
/// is unwrapped, a non-empty `errors` list is a failure whatever the status line said,
/// and anything else is already the payload. The reference shows that wrapping for its
/// newer endpoints (`api-v2/overview.mdx`) and an unwrapped object for a call; which one
/// a call really comes in is one of the things the probe is for.
///
/// An error's words are the provider's. They are passed on with the key struck out of
/// them, in case a service ever quotes back the header it refused.
fn unwrapped(mut body: Value, path: &str, key: &str) -> Result<Value> {
    if let Some(errors) = body.get("errors").and_then(Value::as_array).filter(|e| !e.is_empty()) {
        // An entry is "an `error` code and a `message`" in the reference: the message
        // when there is one, the code when there is not. Entries with neither are still a
        // failure, and the message says that much rather than trailing off.
        let said: Vec<String> = errors
            .iter()
            .filter_map(|e| ["message", "error"].iter().find_map(|k| e.get(*k)?.as_str()))
            .map(|message| if key.is_empty() { message.to_string() } else { message.replace(key, "***") })
            .collect();
        if said.is_empty() {
            bail!("GET {path} answered with an error it did not put into words");
        }
        bail!("GET {path} answered with an error: {}", said.join("; "));
    }
    match body.get_mut("data").map(Value::take) {
        Some(data) if !data.is_null() => Ok(data),
        _ => Ok(body),
    }
}
