//! Twilio Voice HTTP client (S-121). Read-only by construction: this file may only ever
//! send a GET, and `engine/tests/outbound.rs` holds it to that by name. The same paths
//! take a POST that places a call and a DELETE that removes one; neither can be written
//! here.
//!
//! **Never run against the live service.** There was no account to probe and no key was
//! asked for, so every path, parameter and key below was read from what the vendor
//! publishes, and nothing here has been seen in a real response:
//!
//! - `twilio/twilio-oai` at commit `a3e1143` (tagged `2.13.0`; the newest entry in its own
//!   changelog is 2.12.1), `spec/json/twilio_api_v2010.json`: the `ListCall` operation —
//!   the path, HTTP Basic, `PageSize` (1 to 1000, default 50), `StartTime>` and how it is
//!   spelled on the wire, the envelope of `calls` and `next_page_uri` — and the
//!   `api.v2010.account.call` schema.
//! - `twilio` 9.14.1 on PyPI, the vendor's Python helper: `twilio/base/page.py` and
//!   `twilio/base/domain.py` (`next_page_uri` is a path on the API's own host, and the
//!   next page is a GET of it), `twilio/base/client_base.py` (the pair travels as HTTP
//!   Basic; redirects are not followed).
//!
//! What those do not say, and what is done about each:
//!
//! - **The order of the list.** Both worked examples are newest first and nothing states
//!   it. A read with no cut — a first sync — takes `last` calls from the front of the list
//!   on that assumption. A read with a cut takes its whole range and assumes nothing.
//!   What is returned is sorted here either way.
//! - **How fine `StartTime>` goes.** The document says a day, `YYYY-MM-DD` in UTC; the
//!   helper sends an instant. The day is sent, which is right under both, and the page is
//!   cut to the instant here.
//! - **Whether a call that has not been dialled yet is listed under `StartTime>`.** If it
//!   is not, a sync that sends the filter does not see that call.
//! - **That a call never starts before the day it was created.** The filter is on when a
//!   call started and a sync's cut is on when it was created. Both examples have creation
//!   first, and the schema has a call exist before it is dialled; nothing says it outright.
//!
//! The account identifier is part of every path, because the API puts it there. It is
//! kept out of every error all the same: an error names the request by what it was for,
//! never by its URL. The token travels in the `Authorization` header and nowhere else.

use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, NaiveDate, Utc};
use serde_json::Value;
use std::collections::HashSet;
use std::time::Duration;

pub const DEFAULT_BASE: &str = "https://api.twilio.com";

/// `PageSize` is at most 1000 and defaults to 50 (the `ListCall` parameters).
const PAGE: usize = 1000;

/// A walk that has not ended after this many pages is not going to: it is stopped with an
/// error rather than left to follow a `next_page_uri` that never runs out.
const MAX_PAGES: usize = 500;

/// Who is asking. Both halves are stored as secrets; neither is ever formatted, which is
/// why this has no `Debug`.
#[derive(Clone)]
pub struct Auth {
    /// The account identifier: `AC` and 32 hexadecimal characters.
    pub account: String,
    /// The account's token.
    pub token: String,
}

/// Which calls to fetch.
#[derive(Debug, Default)]
pub struct FetchOpts {
    /// Stop once this many calls have been collected.
    pub last: usize,
    /// Only calls created strictly after this instant: RFC 3339, or a bare `YYYY-MM-DD`,
    /// which is that day's first instant in UTC.
    pub since: Option<String>,
}

/// How hard to retry a page that came back 429 or 5xx.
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

/// The account's calls, newest first, as the API returned them: at most `opts.last`, and
/// only those created strictly after `opts.since`.
///
/// `since` is sent as the day it falls on and the range that comes back is narrowed here
/// to the instant. The filter is on when a call started and the cut is on when it was
/// created. The schema has a call exist before it is dialled (its start is "empty if the
/// call has not yet been dialed"), and on that reading the range sent is never narrower
/// than the one wanted. The whole range is read, in the largest pages there are, and the
/// newest `last` of what passed the cut are kept: which calls those are does not depend
/// on the order the list came in.
///
/// With no `since` there is no range to read to the end of, so the walk stops once `last`
/// calls are in hand. Those are the newest only if the list is newest first.
pub async fn fetch_calls_at(
    base: &str,
    auth: &Auth,
    opts: &FetchOpts,
    retry: Retry,
) -> Result<Vec<Value>> {
    let first = list_url(base, auth)?;
    let since = opts.since.as_deref().map(cut).transpose()?;
    if opts.last == 0 {
        // Nothing was asked for, so nothing is.
        return Ok(Vec::new());
    }
    let http = client()?;

    let size = match since {
        Some(_) => PAGE,
        None => PAGE.min(opts.last).max(1),
    };
    let mut query = vec![("PageSize", size.to_string())];
    if let Some(since) = since {
        query.push(("StartTime>", since.format("%Y-%m-%d").to_string()));
    }

    let mut out: Vec<Value> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut next: Option<String> = None;
    let mut ended = false;
    for _ in 0..MAX_PAGES {
        let body = match &next {
            None => get_json(&http, &first, &query, auth, retry).await?,
            // The page the API named, on the host this walk started on. It already
            // carries its own query, so nothing is added to it.
            Some(uri) => {
                let url = format!("{}{uri}", base.trim_end_matches('/'));
                get_json(&http, &url, &[], auth, retry).await?
            }
        };
        for call in calls_of(&body)? {
            // A call with no date to hold against the cut is kept, for the mapping to
            // refuse.
            if let (Some(since), Some(at)) = (since, created(call)) {
                if at <= since {
                    continue;
                }
            }
            // One page overlapping the next is one call, not two.
            if let Some(sid) = call.get("sid").and_then(Value::as_str) {
                if !seen.insert(sid.to_string()) {
                    continue;
                }
            }
            out.push(call.clone());
        }
        // A range is read to its end and only the newest `last` of it are wanted, so the
        // rest are let go page by page: what is held does not grow with the range.
        if out.len() > opts.last {
            newest(&mut out, opts.last);
        }

        let following = next_uri(&body, auth)?;
        let enough = since.is_none() && out.len() >= opts.last;
        if enough || following.is_none() || following == next {
            ended = true;
            break;
        }
        next = following;
    }
    if !ended {
        bail!("GET Calls was still naming a next page after {MAX_PAGES} pages; stopped");
    }

    // Sorted here rather than trusted: what leaves is newest first whatever arrived.
    newest(&mut out, opts.last);
    Ok(out)
}

/// The newest `last` of `calls`, newest first. A call with no readable date goes to the
/// front, so it is never the one let go: the mapping then refuses it by name, which is
/// better than its going missing here.
fn newest(calls: &mut Vec<Value>, last: usize) {
    calls.sort_by_cached_key(|call| {
        let at = created(call);
        (at.is_some(), std::cmp::Reverse(at))
    });
    calls.truncate(last);
}

/// "Is this account readable with this token": the smallest read there is, one call's
/// worth of the list, tried once. Not the account resource itself — that one answers
/// with the account's token in its body, and a body that holds a secret is not fetched.
pub async fn probe_at(base: &str, auth: &Auth) -> Result<()> {
    let url = list_url(base, auth)?;
    let once = Retry { max: 0, base_ms: 0 };
    let body = get_json(&client()?, &url, &[("PageSize", "1".to_string())], auth, once).await?;
    calls_of(&body)?;
    Ok(())
}

/// The calls on a page. An answer that is well formed and holds no list of them is not
/// this API answering, whatever its status said, and is not read as an empty account.
fn calls_of(body: &Value) -> Result<&Vec<Value>> {
    body.get("calls")
        .and_then(Value::as_array)
        .context("GET Calls answered without a `calls` list")
}

/// An RFC 2822 date, which is what every date on a call is, as an instant.
pub fn instant(text: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc2822(text.trim()).ok().map(|at| at.with_timezone(&Utc))
}

fn created(call: &Value) -> Option<DateTime<Utc>> {
    instant(call.get("date_created")?.as_str()?)
}

/// The instant `since` names.
fn cut(since: &str) -> Result<DateTime<Utc>> {
    if let Ok(at) = DateTime::parse_from_rfc3339(since) {
        return Ok(at.with_timezone(&Utc));
    }
    NaiveDate::parse_from_str(since, "%Y-%m-%d")
        .ok()
        .and_then(|day| day.and_hms_opt(0, 0, 0))
        .map(|midnight| midnight.and_utc())
        .with_context(|| format!("since is {since:?}, which is not an instant or a YYYY-MM-DD date"))
}

/// The account's call list. The identifier is checked before it is put in a path: it is
/// typed by a person, and a path is not somewhere a stray `/` or `?` may land.
fn list_url(base: &str, auth: &Auth) -> Result<String> {
    let sid = auth.account.as_bytes();
    let shaped = sid.len() == 34
        && sid.starts_with(b"AC")
        && sid[2..].iter().all(u8::is_ascii_hexdigit);
    if !shaped {
        // Said without the value: it is stored as a secret and is treated as one.
        bail!("the account SID is not one: it is AC followed by 32 hexadecimal characters");
    }
    Ok(format!("{}{}", base.trim_end_matches('/'), list_path(auth)))
}

/// The two halves of the call list's path, either side of the account identifier.
const ACCOUNTS: &str = "/2010-04-01/Accounts/";
const CALLS: &str = "/Calls.json";

fn list_path(auth: &Auth) -> String {
    format!("{ACCOUNTS}{}{CALLS}", auth.account)
}

/// The next page, as a path on the API's own host — and only ever this account's call
/// list. Anything else in that field is refused, not followed: the next request carries
/// the account's credentials, and where they go is not for a response body to decide.
fn next_uri(body: &Value, auth: &Auth) -> Result<Option<String>> {
    let Some(uri) = body
        .get("next_page_uri")
        .and_then(Value::as_str)
        .filter(|uri| !uri.is_empty())
    else {
        return Ok(None);
    };
    // The identifier is hexadecimal and the schema takes it in either case, so the one in
    // the path is held to the one typed without regard to case. Everything else is exact.
    let ours = uri
        .strip_prefix(ACCOUNTS)
        .and_then(|rest| rest.split_once(CALLS))
        .is_some_and(|(account, query)| {
            account.eq_ignore_ascii_case(&auth.account) && query.starts_with('?')
        });
    if !ours {
        bail!("GET Calls named a next page that is not this account's call list; not followed");
    }
    Ok(Some(uri.to_string()))
}

fn client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        // A redirect is a second request to wherever the first one said. None is made.
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .context("building the HTTP client")
}

/// One page, retried on 429/5xx with doubling backoff.
async fn get_json(
    http: &reqwest::Client,
    url: &str,
    query: &[(&str, String)],
    auth: &Auth,
    retry: Retry,
) -> Result<Value> {
    for attempt in 0..=retry.max {
        let mut ask = http.get(url).basic_auth(&auth.account, Some(&auth.token));
        if !query.is_empty() {
            ask = ask.query(query);
        }
        // The client's own error names the URL, and the URL names the account.
        let res = ask
            .send()
            .await
            .map_err(|e| anyhow!(e.without_url()).context("GET Calls failed"))?;
        let status = res.status();

        if status.is_success() {
            return res
                .json::<Value>()
                .await
                .map_err(|e| anyhow!(e.without_url()).context("GET Calls body"));
        }
        // Anything else is the caller's problem: bad credentials, a bad filter, a
        // redirect that is not followed. Not retried, and the body is not quoted.
        if status.as_u16() != 429 && !status.is_server_error() {
            bail!("GET Calls returned {status}");
        }
        if attempt < retry.max {
            tokio::time::sleep(Duration::from_millis(retry.base_ms << attempt)).await;
        }
    }

    bail!("GET Calls kept failing after {} retries", retry.max)
}
