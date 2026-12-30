//! ElevenLabs Agents HTTP client (S-120). Read-only by construction: this file is on
//! `DATA_CONNECTORS` in `engine/tests/outbound.rs`, which holds it to `reqwest`'s `get`
//! and to nothing else, forever.
//!
//! **Never run against the live service.** Every path, parameter and key below was read
//! in what the vendor publishes, and none of them has been seen in a real response: the
//! Python SDK `elevenlabs` 2.86.0 from PyPI (the same tree as `elevenlabs/elevenlabs-python`
//! at `dd5a38b`), checked against the OpenAPI document in `elevenlabs/cli` at `ccbc3dd`.
//! Where each comes from, in the SDK:
//!
//! - the host: `environment.py` (`PRODUCTION`);
//! - the key's header: `core/client_wrapper.py`;
//! - the list, its parameters, its newest-first order and its cap of 100 a page:
//!   `conversational_ai/conversations/raw_client.py`, `list`;
//! - one conversation: the same file, `get`;
//! - the page's shape: `types/get_conversations_page_response_model.py`;
//! - the agents list: `conversational_ai/agents/raw_client.py`, `list`, and
//!   `types/get_agents_page_response_model.py`.
//!
//! The same SDK has a write and a removal on these very paths, and a path under each
//! conversation that returns its recording. None of the three is named here, and
//! `engine/tests/elevenlabs.rs` asserts the paths that actually left.
//!
//! The SDK also lists four other hosts, one per region, three of them named for data
//! residency. This client knows the default host only, and there is nowhere to tell it
//! another: an account that lives on one of those is not reachable from here.

use anyhow::{anyhow, bail, Context, Result};
use reqwest::header::HeaderValue;
use serde_json::Value;
use std::time::Duration;

pub const DEFAULT_BASE: &str = "https://api.elevenlabs.io";

/// The header the key travels in, and the only place it goes.
const KEY_HEADER: &str = "xi-api-key";

/// "Can not exceed 100, defaults to 30", on both lists.
const PAGE: usize = 100;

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

/// One account, ready to be read: where it is, the key in the only shape it is ever used
/// in, and how hard to try. Not `Debug`, so that nothing can print it by accident.
pub struct Api {
    http: reqwest::Client,
    base: reqwest::Url,
    key: HeaderValue,
    retry: Retry,
}

impl Api {
    pub fn open(base: &str, key: &str, retry: Retry) -> Result<Api> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            // The key rides in a header of the platform's own, which a redirect would
            // carry along to wherever it pointed. So none is followed: an answer that
            // sends the request elsewhere is an error, and the key stays with the one
            // host it was given for.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .context("building the HTTP client")?;
        let base = reqwest::Url::parse(base)
            .ok()
            .filter(|url| !url.cannot_be_a_base())
            .context("the address to read from is not a URL a path can be added to")?;
        // Said without the key, and without the parser's own words about it.
        let mut key = HeaderValue::from_str(key).map_err(|_| {
            anyhow!("the key holds a character a header cannot carry, such as a line break")
        })?;
        // A header marked this way is left out of anything that prints a request.
        key.set_sensitive(true);
        Ok(Api { http, base, key, retry })
    }

    /// The summaries of the newest conversations, at most `last` of them, in the order
    /// the list returns them — which the SDK documents as newest first by start time.
    ///
    /// `after_unix` is sent as `call_start_after_unix`. Whether the service treats that
    /// bound as inclusive is not something the SDK says, so the caller filters again by
    /// its own rule.
    pub async fn conversations(&self, last: usize, after_unix: Option<i64>) -> Result<Vec<Value>> {
        let url = self.endpoint(&["v1", "convai", "conversations"]);

        let mut out: Vec<Value> = Vec::new();
        let mut cursor: Option<String> = None;

        while out.len() < last {
            let want = PAGE.min(last - out.len());
            let mut query: Vec<(&str, String)> = vec![("page_size", want.to_string())];
            if let Some(after) = after_unix {
                query.push(("call_start_after_unix", after.to_string()));
            }
            if let Some(at) = &cursor {
                query.push(("cursor", at.clone()));
            }

            let page = self.get_json(&url, &query).await?;
            let Some(rows) = page.get("conversations").and_then(Value::as_array) else {
                bail!("GET {} answered without a conversations list", url.path());
            };
            let empty = rows.is_empty();
            out.extend(rows.iter().cloned());

            // A page that says there is more and hands over no cursor, or the cursor it
            // was just asked with, would be asked for again for ever. So would an empty
            // one.
            let more = page.get("has_more").and_then(Value::as_bool) == Some(true);
            let next = page.get("next_cursor").and_then(Value::as_str).map(str::to_string);
            if !more || empty || next.is_none() || next == cursor {
                break;
            }
            cursor = next;
        }

        out.truncate(last);
        Ok(out)
    }

    /// One conversation in full: its transcript, its metadata and its analysis.
    ///
    /// The id is a path segment and is written as one: whatever it holds is
    /// percent-encoded, so an id cannot turn this request into a request for some other
    /// path. The three ids that are not a segment at all are refused before anything is
    /// sent.
    pub async fn conversation(&self, id: &str) -> Result<Value> {
        if id.is_empty() || id == "." || id == ".." {
            bail!("{id:?} is not a conversation id that can be asked for");
        }
        let url = self.endpoint(&["v1", "convai", "conversations", id]);
        self.get_json(&url, &[]).await
    }

    /// The first page of the account's agents: the one small read a connection test makes.
    pub async fn agents_page(&self) -> Result<Vec<Value>> {
        let url = self.endpoint(&["v1", "convai", "agents"]);
        let page = self.get_json(&url, &[("page_size", PAGE.to_string())]).await?;
        match page.get("agents").and_then(Value::as_array) {
            Some(rows) => Ok(rows.clone()),
            None => bail!("GET {} answered without an agents list", url.path()),
        }
    }

    /// The base with these path segments after whatever path it already has.
    fn endpoint(&self, segments: &[&str]) -> reqwest::Url {
        let mut url = self.base.clone();
        url.path_segments_mut()
            .expect("checked when the base was parsed")
            .pop_if_empty()
            .extend(segments);
        url
    }

    /// One GET, retried on 429/5xx with doubling backoff. An error names the path, the
    /// status and what the transport said went wrong — never the address in full, whose
    /// query is the caller's business, and never the key, which is in a header and is
    /// not formatted into anything.
    async fn get_json(&self, url: &reqwest::Url, query: &[(&str, String)]) -> Result<Value> {
        let path = url.path();
        let mut attempt = 0;
        loop {
            let res = self
                .http
                .get(url.clone())
                .header(KEY_HEADER, self.key.clone())
                .query(query)
                .send()
                .await
                .map_err(|e| anyhow!(e.without_url()).context(format!("GET {path} failed")))?;
            let status = res.status();

            if status.is_success() {
                return res.json::<Value>().await.map_err(|e| {
                    anyhow!(e.without_url())
                        .context(format!("GET {path} answered with something that is not JSON"))
                });
            }
            // Anything else is the caller's problem: a bad key, a bad filter. Do not retry.
            if status.as_u16() != 429 && !status.is_server_error() {
                bail!("GET {path} returned {status}");
            }
            if attempt == self.retry.max {
                bail!(
                    "GET {path} kept failing after {} retries; the last answer was {status}",
                    self.retry.max
                );
            }
            tokio::time::sleep(Duration::from_millis(self.retry.base_ms << attempt)).await;
            attempt += 1;
        }
    }
}
