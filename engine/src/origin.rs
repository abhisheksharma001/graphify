//! Which requests are the dashboard's own (S-181).
//!
//! With no password set — the default, D-9's "localhost only" — the API trusts whoever can
//! reach its port. On a loopback port that is not only the person at the keyboard: it is
//! every web page open in a browser on the same machine. Two ways in, both closed here, on
//! every request, before the session check and before any handler:
//!
//! - **A page on another site submits a form** to `http://127.0.0.1:3737/api/jobs/7/go`.
//!   The browser sends it. The page cannot read the answer and does not need to: a job
//!   parked on its price has been approved, which is a model call without the operator's
//!   go.
//! - **DNS rebinding.** A page on a name its author controls re-points that name at
//!   127.0.0.1. To the browser the dashboard is now that page's own origin, and the whole
//!   API can be read and written from it.
//!
//! So a request has to be three things:
//!
//! 1. **Addressed to this server.** Its `Host` is a loopback name or address, the host
//!    `serve` was told to bind, or one named in `GRAPHIFY_ALLOWED_HOSTS`. A rebound
//!    request necessarily arrives under the attacker's name. This holds for every path,
//!    the dashboard's own files included.
//! 2. **If it can change anything, from this origin.** Every method but `GET`, `HEAD` and
//!    `OPTIONS`: an `Origin`, when there is one, names the request's own host and port,
//!    and a `Sec-Fetch-Site`, when there is one, is `same-origin` or `none`.
//! 3. **If it can change anything, JSON.** `Content-Type: application/json`, body or no
//!    body. An HTML form cannot send that, and a script on another origin cannot without
//!    a preflight — which this server never answers, since it sends no CORS header at all.
//!
//! A session does not excuse a request from any of it: with a password set, the same three
//! hold first, and the cookie is checked after.
//!
//! Nothing here reads a forwarded-host header. A proxy in front has to pass the `Host` it
//! was asked for, and that name has to be in the list.

use anyhow::{bail, Result};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Host names this server answers to besides loopback and the host it was bound to:
/// comma-separated, no scheme, no port, no wildcard. Empty by default.
pub const ALLOWED_HOSTS_VAR: &str = "GRAPHIFY_ALLOWED_HOSTS";

/// The longest piece of a refused header that is said back. A refusal quotes what it
/// refused so the person can see it; it does not repeat a megabyte of it.
pub const SHOWN: usize = 80;

/// The hosts this server answers to. Loopback always; the rest by name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hosts {
    /// Lower-case names and addresses, an IPv6 address in its brackets. No ports: which
    /// port a request arrived on is the publisher's business (`-p 8080:3737`), and a name
    /// is this server's or it is not.
    named: Vec<String>,
}

impl Hosts {
    /// Loopback and nothing else: `localhost`, 127.0.0.0/8, `[::1]`. What every `App` has
    /// until `serve` says otherwise.
    pub fn loopback() -> Self {
        Hosts::default()
    }

    /// Loopback, the host of the address `serve` was told to bind, and whatever the
    /// operator listed. `bind` is `GRAPHIFY_BIND` as written (`0.0.0.0:3737`); `allowed`
    /// is `GRAPHIFY_ALLOWED_HOSTS` as written, or `None` when it is not set.
    ///
    /// A list that cannot be read is an error and not an empty list: somebody who wrote
    /// `https://calls.example.com` meant to allow a host, and starting without it would
    /// answer their own dashboard with a refusal they cannot explain.
    pub fn configured(bind: &str, allowed: Option<&str>) -> Result<Self> {
        let mut named = Vec::new();
        // A bind address this cannot read adds nothing, which is the closed direction.
        if let Some(own) = Authority::parse(bind) {
            named.push(own.host);
        }
        for entry in allowed.unwrap_or_default().split(',') {
            let entry = entry.trim();
            if entry.is_empty() {
                continue;
            }
            match Authority::parse(entry) {
                Some(a) if a.port.is_none() => named.push(a.host),
                _ => bail!(
                    "{ALLOWED_HOSTS_VAR} has an entry that is not a host: {}. Write host \
                     names or addresses separated by commas, with no scheme, no port and \
                     no wildcard, like calls.example.com,192.168.1.20",
                    shown(entry)
                ),
            }
        }
        named.sort();
        named.dedup();
        Ok(Hosts { named })
    }

    /// [`Hosts::configured`] with the list read from the environment.
    pub fn from_env(bind: &str) -> Result<Self> {
        match std::env::var(ALLOWED_HOSTS_VAR) {
            Ok(list) => Self::configured(bind, Some(&list)),
            Err(std::env::VarError::NotPresent) => Self::configured(bind, None),
            Err(std::env::VarError::NotUnicode(_)) => {
                bail!("{ALLOWED_HOSTS_VAR} is not text")
            }
        }
    }

    /// Whether a request addressed to `host` — already parsed, lower-case, no port — is
    /// one for this server.
    pub fn allows(&self, host: &str) -> bool {
        is_loopback(host) || self.named.iter().any(|n| n == host)
    }

    /// The names beyond loopback, for a line at start-up.
    pub fn named(&self) -> &[String] {
        &self.named
    }
}

/// `localhost`, anything in 127.0.0.0/8, or `[::1]`. Not a name that merely ends or begins
/// that way: `localhost.attacker.example` is the attacker's.
fn is_loopback(host: &str) -> bool {
    if host == "localhost" {
        return true;
    }
    if let Ok(v4) = host.parse::<Ipv4Addr>() {
        return v4.is_loopback();
    }
    host == "[::1]"
}

/// A `Host`: a name or an address, and the port if one was written.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Authority {
    host: String,
    port: Option<u16>,
}

impl Authority {
    /// `host`, `host:port`, `[v6]` or `[v6]:port`, and nothing else: no user, no path, no
    /// space, no trailing dot. Lower-cased, and an IPv6 address rewritten the one way, so
    /// two spellings of one host compare equal and anything unusual is simply not a host.
    fn parse(text: &str) -> Option<Authority> {
        if text.is_empty() || text.len() > 300 {
            return None;
        }
        if let Some(rest) = text.strip_prefix('[') {
            let (addr, tail) = rest.split_once(']')?;
            let port = match tail {
                "" => None,
                _ => Some(port(tail.strip_prefix(':')?)?),
            };
            let v6: Ipv6Addr = addr.parse().ok()?;
            return Some(Authority { host: format!("[{v6}]"), port });
        }
        let (host, port) = match text.rsplit_once(':') {
            Some((host, digits)) => (host, Some(port(digits)?)),
            None => (text, None),
        };
        let name = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_');
        if host.is_empty() || host.ends_with('.') || !host.bytes().all(name) {
            return None;
        }
        Some(Authority { host: host.to_ascii_lowercase(), port })
    }
}

fn port(digits: &str) -> Option<u16> {
    if digits.is_empty() || digits.len() > 5 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// Why a request was turned away: the status, and a sentence for whoever sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub status: StatusCode,
    pub message: String,
}

fn refuse(status: StatusCode, message: String) -> Refusal {
    Refusal { status, message }
}

/// Whether this request is one the dashboard itself would send to this server.
/// `target` is the authority in the request line, when the request line carries one.
pub fn check(
    hosts: &Hosts,
    method: &Method,
    target: Option<&str>,
    headers: &HeaderMap,
) -> Result<(), Refusal> {
    let own = addressed_to(hosts, target, headers)?;
    if matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS) {
        return Ok(());
    }
    from_here(&own, headers)?;
    as_json(headers)
}

/// Rule 1. The host the request names — in its `Host` header, in its request line, or in
/// both, and then they must agree — is one this server answers to.
fn addressed_to(
    hosts: &Hosts,
    target: Option<&str>,
    headers: &HeaderMap,
) -> Result<Authority, Refusal> {
    let forbidden = |message: String| refuse(StatusCode::FORBIDDEN, message);
    let mut named = headers.get_all(header::HOST).iter();
    let header = match (named.next(), named.next()) {
        (first, None) => first,
        (_, Some(_)) => {
            return Err(forbidden(
                "this request names more than one host, so it is refused".to_string(),
            ))
        }
    };
    let mut own: Option<Authority> = None;
    for text in [header.map(said), target.map(str::to_string)].into_iter().flatten() {
        let Some(authority) = Authority::parse(&text) else {
            return Err(forbidden(format!(
                "this request is addressed to {}, which is not a host name, so it is refused",
                shown(&text)
            )));
        };
        if !hosts.allows(&authority.host) {
            return Err(forbidden(format!(
                "this server does not answer to the host {}. It answers to localhost and \
                 to the address it was started on; to reach it under another name, start \
                 it with {ALLOWED_HOSTS_VAR} set to that name",
                shown(&authority.host)
            )));
        }
        match &own {
            Some(first) if *first != authority => {
                return Err(forbidden(
                    "this request names two different hosts, so it is refused".to_string(),
                ))
            }
            Some(_) => {}
            None => own = Some(authority),
        }
    }
    own.ok_or_else(|| {
        forbidden("this request does not say which host it is for, so it is refused".to_string())
    })
}

/// Rule 2. What the browser says about where the request came from, when it says anything.
/// A client that is not a browser sends neither header and is not held to them: it is not
/// what a page on another site can make a browser do, and rule 3 still applies to it.
fn from_here(own: &Authority, headers: &HeaderMap) -> Result<(), Refusal> {
    let forbidden = |message: String| refuse(StatusCode::FORBIDDEN, message);
    const WHY: &str = "a request that changes anything has to come from the dashboard's own pages";

    let mut origins = headers.get_all(header::ORIGIN).iter();
    if let Some(origin) = origins.next() {
        let text = said(origin);
        let same = origins.next().is_none()
            && text
                .strip_prefix("http://")
                .or_else(|| text.strip_prefix("https://"))
                .and_then(Authority::parse)
                .is_some_and(|from| from == *own);
        if !same {
            return Err(forbidden(format!(
                "this request comes from {}, which is not this dashboard; {WHY}",
                shown(&text)
            )));
        }
    }

    let mut sites = headers.get_all("sec-fetch-site").iter();
    if let Some(site) = sites.next() {
        let text = said(site);
        // `none` is a request the person made themselves — an address typed, a bookmark.
        // `same-site` is another port or another name under the same site, which for
        // `localhost` means any other program on this machine with a web page: not here.
        if sites.next().is_some() || !matches!(text.as_str(), "same-origin" | "none") {
            return Err(forbidden(format!(
                "the browser marked this request as {}; {WHY}",
                shown(&text)
            )));
        }
    }
    Ok(())
}

/// Rule 3. `application/json`, with or without parameters after it.
fn as_json(headers: &HeaderMap) -> Result<(), Refusal> {
    const WHY: &str = "a request that changes anything has to be sent as application/json";
    let mut types = headers.get_all(header::CONTENT_TYPE).iter();
    let Some(first) = types.next() else {
        return Err(refuse(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            format!("{WHY}, and this one has no Content-Type"),
        ));
    };
    let text = said(first);
    let essence = text.split(';').next().unwrap_or_default().trim();
    if types.next().is_some() || !essence.eq_ignore_ascii_case("application/json") {
        return Err(refuse(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            format!("{WHY}, and this one was sent as {}", shown(&text)),
        ));
    }
    Ok(())
}

/// A header as text. One that is not text is no value any of the rules accepts, so it is
/// turned into something that cannot be mistaken for one.
fn said(value: &HeaderValue) -> String {
    value.to_str().map_or_else(|_| "\u{fffd}".to_string(), str::to_string)
}

/// A piece of a request quoted back in a refusal: at most [`SHOWN`] characters, with
/// anything that is not printable escaped. What was sent is the sender's; how much of it
/// this server repeats is not.
pub fn shown(text: &str) -> String {
    let cut: String = text.chars().take(SHOWN).collect();
    if cut.len() < text.len() {
        format!("{cut:?}… ({} characters)", text.chars().count())
    } else {
        format!("{cut:?}")
    }
}

/// What to say at start-up when anyone who can reach the port can use it: bound to
/// something other than loopback, with no password. Said and not refused — a container
/// binds every interface by design, and which interface of the host that is published on
/// is decided outside this process.
pub fn exposed(bound: IpAddr, password: bool) -> Option<String> {
    if bound.is_loopback() || password {
        return None;
    }
    Some(format!(
        "warning: graphify is listening on {bound}, which other machines may be able to \
         reach, and no password is set.\n\
         Anyone who can reach this port can read every stored call and start jobs that \
         spend money.\n\
         Set GRAPHIFY_PASSWORD, or bind to 127.0.0.1 with GRAPHIFY_BIND."
    ))
}
