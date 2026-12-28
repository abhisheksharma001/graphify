//! LiveKit Cloud's Public API, read-only: every request this build sends to it (S-125).
//!
//! A data connector: this file is on `DATA_CONNECTORS` in `engine/tests/outbound.rs`,
//! which holds it to GET, forever. The API it reads also has operations that create,
//! change and remove things. None of them is named here and none may be.
//!
//! **Where the shape comes from.** Not from documentation, and not from an account: from
//! the vendor's own command-line client, `livekit/livekit-cli` at tag `v3.0.2`
//! (`b4fd651`). It carries a client generated from the API's OpenAPI description
//! (`pkg/public/oapi/oapi.gen.go`) and hand-written wrappers that say how the API behaves
//! (`pkg/public/client.go`, `analytics.go`, `observability.go`). Each fact below names
//! the file it was read in. **Nothing here has been run against the live service.**
//!
//! Two reads, and no third:
//!
//! - `GET /v0/projects/{projectId}/sessions` — the project's sessions, newest first
//!   (`NewAnalyticsServiceListProjectSessionsRequest`). Asked with `page.pageSize`,
//!   `page.cursor` and `filter.range.startTime`; answered with `items` and a `pageInfo`
//!   that carries `nextCursor`.
//! - `GET /v0/projects/{projectId}/sessions/{sessionId}/transcript` — what was said in one
//!   of them, oldest first (`NewObservabilityServiceGetSessionTranscriptRequest`), with a
//!   `dataStatus` saying whether more of it can still arrive.
//!
//! The same API signs a short-lived address for a session's recording. That read is not
//! made: audio is never fetched, and an address that expires in minutes is not one to
//! store. `engine/tests/livekit.rs` asserts the paths that left.
//!
//! **The credential** is a user's session token, sent as `Authorization: Bearer` and
//! nowhere else (`bearerAuth` in `pkg/public/client.go`). It is what LiveKit's CLI stores
//! after its browser sign-in; the API-key path these reads once had is gone from that
//! client (`cmd/lk/utils.go`). There is no read that renews one, so this file cannot, and
//! the vendor's `README.md` says of that sign-in: "A session lasts 30 days."

use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;
use std::time::Duration;

/// `DefaultBaseURL` in `pkg/public/client.go`.
pub const DEFAULT_BASE: &str = "https://api.livekit.cloud";

/// "The server caps pages at 100" (`SessionListOptions.Limit`, `pkg/public/analytics.go`).
const PAGE: usize = 100;

/// The `@type` of the detail an answer carries when it found nothing because the project
/// does not record what its users say (`ObservabilityDisabled`, `pkg/public/observability.go`).
const NOT_RECORDED: &str = "livekit.publicapi.observability.v1.ObservabilityDisabled";

/// As much of an answer that is not JSON as an error repeats.
const QUOTED: usize = 300;

/// What a refused list is told when it was asked for a range: "the API refuses a window
/// longer than 60 days measured to its own now" (`sessionWindow`, `cmd/lk/analytics.go`).
/// This client has no clock to check a range against, so it can only say what to try.
const TOO_FAR_BACK: &str = ". If the range asked for starts more than 60 days back, that is \
                            why: LiveKit refuses one, so sync again with a later --since";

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

/// Whose sessions, and as whom. Deliberately not `Debug`: the token is in it, and a
/// `{:?}` in a log line is how one gets out.
#[derive(Clone)]
pub struct Account {
    pub base: String,
    pub token: String,
    pub project: String,
}

/// What reading a session's transcript found.
#[derive(Debug, PartialEq)]
pub enum Transcript {
    /// The items recorded, oldest first, and what the first page said about whether more
    /// can still arrive: the API's own word for it, or `None` when it sent none.
    Items {
        items: Vec<Value>,
        state: Option<String>,
    },
    /// The project does not record what its users say, so nothing was captured.
    NotRecorded,
    /// The API says it knows no such session.
    Unknown,
}

/// The project's sessions as the API lists them — newest first — and at most `want`.
///
/// `start` is the earliest start time to list, included. With none the API picks the range
/// itself: "with neither set it lists the last 24 hours, with only Start it lists up to
/// now" (`SessionListOptions`, `pkg/public/analytics.go`).
pub async fn sessions(
    account: &Account,
    start: Option<&str>,
    want: usize,
    retry: Retry,
) -> Result<Vec<Value>> {
    let http = client()?;
    let url = format!("{}/sessions", project(account)?);
    let what = "sessions";

    let mut out: Vec<Value> = Vec::new();
    let mut walked: Vec<String> = Vec::new();
    while out.len() < want {
        let mut query = vec![("page.pageSize", PAGE.min(want - out.len()).to_string())];
        if let Some(start) = start {
            query.push(("filter.range.startTime", start.to_string()));
        }
        if let Some(at) = walked.last() {
            query.push(("page.cursor", at.clone()));
        }
        let page = match get(&http, account, &url, what, &query, retry).await? {
            Answer::Yes(page) => page,
            Answer::No { status, body } => {
                let hint = if start.is_some() && status.as_u16() == 400 {
                    TOO_FAR_BACK
                } else {
                    ""
                };
                return Err(refusal(account, what, status, &body, hint));
            }
        };
        out.extend(items(&page));
        match next(&page, &walked, what)? {
            Some(at) => walked.push(at),
            None => break,
        }
    }
    out.truncate(want);
    Ok(out)
}

/// Everything recorded of one session's conversation, every page of it.
///
/// The state kept is the first page's, as the vendor's own client keeps it: "the state
/// only moves forward, and an item that lands between page reads can sort before the
/// cursor and be missing, so the earliest status is the one true of the whole read"
/// (`fetchSessionTranscript`, `cmd/lk/analytics.go`).
pub async fn transcript(account: &Account, session: &str, retry: Retry) -> Result<Transcript> {
    let http = client()?;
    let url = format!(
        "{}/sessions/{}/transcript",
        project(account)?,
        segment(session)?
    );
    let what = "a session's transcript";

    let mut out: Vec<Value> = Vec::new();
    let mut state: Option<String> = None;
    let mut walked: Vec<String> = Vec::new();
    loop {
        let first = walked.is_empty();
        let query: Vec<(&str, String)> = walked
            .last()
            .map(|at| ("page.cursor", at.clone()))
            .into_iter()
            .collect();
        let page = match get(&http, account, &url, what, &query, retry).await? {
            Answer::Yes(page) => page,
            // Only the first page can say there is nothing to read. Later, the same answer
            // is a transcript that went away half-way through, which is an error.
            Answer::No { body, .. } if first && not_recorded(&body) => {
                return Ok(Transcript::NotRecorded)
            }
            Answer::No { status, .. } if first && status.as_u16() == 404 => {
                return Ok(Transcript::Unknown)
            }
            Answer::No { status, body } => return Err(refusal(account, what, status, &body, "")),
        };
        if first {
            state = page
                .get("dataStatus")
                .and_then(|s| s.get("state"))
                .and_then(Value::as_str)
                .map(str::to_string);
        }
        out.extend(items(&page));
        match next(&page, &walked, what)? {
            Some(at) => walked.push(at),
            None => break,
        }
    }
    Ok(Transcript::Items { items: out, state })
}

/// One small read, tried once: the first of the two reads a sync makes, asked for a single
/// row. It proves the token opens the project, and it is the cheapest thing that does.
pub async fn probe(account: &Account) -> Result<()> {
    let http = client()?;
    let url = format!("{}/sessions", project(account)?);
    let what = "sessions";
    let query = [("page.pageSize", "1".to_string())];
    match get(
        &http,
        account,
        &url,
        what,
        &query,
        Retry { max: 0, base_ms: 0 },
    )
    .await?
    {
        Answer::Yes(_) => Ok(()),
        Answer::No { status, body } => Err(refusal(account, what, status, &body, "")),
    }
}

fn client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        // A redirect is a request nobody here named. The two reads above are the whole of
        // what leaves, so an answer that points somewhere else is an error, not a hop.
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .context("building the HTTP client")
}

/// `{base}/v0/projects/{projectId}`, which both reads start with.
fn project(account: &Account) -> Result<String> {
    Ok(format!(
        "{}/v0/projects/{}",
        account.base.trim_end_matches('/'),
        segment(&account.project)?
    ))
}

/// One path segment, whatever is in it. An id is the API's to choose, and one with a `/`
/// or a `?` in it must stay an id rather than become a different address.
fn segment(id: &str) -> Result<String> {
    // `.` and `..` survive encoding and are dropped or climbed by whatever resolves the
    // address, so they are refused rather than sent.
    if id.is_empty() || id == "." || id == ".." {
        bail!("{id:?} is not an id this client can put in an address");
    }
    let mut out = String::with_capacity(id.len());
    for byte in id.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(byte as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    Ok(out)
}

enum Answer {
    Yes(Value),
    /// Refused, and not for a reason another try would change.
    No {
        status: reqwest::StatusCode,
        body: String,
    },
}

async fn get(
    http: &reqwest::Client,
    account: &Account,
    url: &str,
    what: &str,
    query: &[(&str, String)],
    retry: Retry,
) -> Result<Answer> {
    for attempt in 0..=retry.max {
        let res = http
            .get(url)
            .bearer_auth(&account.token)
            .query(query)
            .send()
            .await
            .with_context(|| format!("GET {what} failed"))?;
        let status = res.status();

        if status.is_success() {
            return res
                .json::<Value>()
                .await
                .map(Answer::Yes)
                .with_context(|| format!("GET {what} body"));
        }
        // Anything else is the caller's to read: a bad token, a project that is not
        // theirs, a session with nothing recorded. Do not retry.
        if status.as_u16() != 429 && !status.is_server_error() {
            let body = res.text().await.unwrap_or_default();
            return Ok(Answer::No { status, body });
        }
        if attempt < retry.max {
            tokio::time::sleep(Duration::from_millis(retry.base_ms << attempt)).await;
        }
    }

    bail!("GET {what} kept failing after {} retries", retry.max)
}

/// A page's rows. A page with no `items` key is a page with none.
fn items(page: &Value) -> Vec<Value> {
    page.get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// Where the page after this one starts, or `None` when this was the last: the rule the
/// vendor's own client pages by (`allPages`, `pkg/public/client.go`). `walked` is every
/// cursor already sent.
fn next(page: &Value, walked: &[String], what: &str) -> Result<Option<String>> {
    let info = page.get("pageInfo");
    let more = info
        .and_then(|i| i.get("hasMore"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let cursor = info
        .and_then(|i| i.get("nextCursor"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if !more || cursor.is_empty() {
        return Ok(None);
    }
    // A cursor that leads back to a page already read would read it until something gave
    // out. That client refuses one that did not move; this refuses any it has seen.
    if walked.iter().any(|seen| seen == cursor) {
        bail!(
            "GET {what} was handed a page cursor it had already followed, so its pages \
             cannot be walked"
        );
    }
    Ok(Some(cursor.to_string()))
}

/// Whether a refusal says the project does not record. It is told by the typed detail the
/// answer carries and not by its status: other refusals share the status and the code
/// (`errorDetail`, `pkg/public/client.go`).
fn not_recorded(body: &str) -> bool {
    let Ok(answer) = serde_json::from_str::<Value>(body) else {
        return false;
    };
    answer
        .get("details")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|detail| detail.get("@type").and_then(Value::as_str))
        .any(|kind| kind.rsplit('/').next() == Some(NOT_RECORDED))
}

/// A refusal as a sentence: the status, what the API said about it, what to do about the
/// two refusals a person can act on, and whatever `hint` the caller has for this one.
fn refusal(
    account: &Account,
    what: &str,
    status: reqwest::StatusCode,
    body: &str,
    hint: &str,
) -> anyhow::Error {
    // Out of the answer before any of it is quoted: a quotation is cut to a length, and a
    // token cut in two would no longer match below.
    let body = match account.token.as_str() {
        "" => body.to_string(),
        token => body.replace(token, "[token]"),
    };
    let mut text = format!("GET {what} returned {status}");
    if let Some(said) = said(&body) {
        text.push_str(": ");
        text.push_str(&said);
    }
    text.push_str(hint);
    match status.as_u16() {
        401 => text.push_str(
            ". LiveKit refused the session token: sign in again with its CLI (`lk cloud auth`) \
             and store the new token. graphify cannot renew one, and LiveKit says a sign-in \
             lasts 30 days",
        ),
        403 => text.push_str(
            ". The token's user needs access to the project, and reading a session's \
             transcript requires being a project admin",
        ),
        _ => {}
    }
    // The token travels in a header, so nothing above can hold it — unless the far end
    // quoted it back. It is taken out rather than trusted not to be there.
    if !account.token.is_empty() {
        text = text.replace(&account.token, "[token]");
    }
    anyhow!(text)
}

/// What the API said about a refusal: its error envelope's `message`, or the one inside
/// `error` that its sign-in layer answers with (`responseError`, `pkg/public/client.go`),
/// or the start of whatever came back instead.
fn said(body: &str) -> Option<String> {
    if let Ok(answer) = serde_json::from_str::<Value>(body) {
        let message = answer
            .get("message")
            .and_then(Value::as_str)
            .or_else(|| {
                answer
                    .get("error")
                    .and_then(|e| e.get("message"))
                    .and_then(Value::as_str)
            })
            .filter(|m| !m.trim().is_empty());
        if let Some(message) = message {
            return Some(message.trim().to_string());
        }
    }
    let raw = body.trim();
    (!raw.is_empty()).then(|| match raw.char_indices().nth(QUOTED) {
        Some((cut, _)) => format!("{}…", &raw[..cut]),
        None => raw.to_string(),
    })
}
