//! S-181: the API answers only its own dashboard.
//!
//! With no password the API trusts whoever can reach its port, and on a loopback port
//! that includes every page open in a browser on the same machine. What is held here:
//! a request addressed to a name that is not this server's is refused, whatever it asks
//! for; a request that can change anything is refused unless it comes from the
//! dashboard's own origin and is sent as JSON; and everything the dashboard itself, a
//! script on the same machine, a container reached through `localhost` and the dev
//! proxy send is still answered.
//!
//! Every request is sent over a real socket to the real router. The brain is a shell
//! script; nothing here can reach a model.

use graphify::auth::Auth;
use graphify::db::Db;
use graphify::origin::{self, Hosts};
use graphify::secrets::Secrets;
use graphify::server::{router, App};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::Method;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::Duration;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const JSON: (&str, &str) = ("content-type", "application/json");

struct Server {
    dir: TempDir,
    port: u16,
}

impl Server {
    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    /// The origin a browser showing this dashboard would send.
    fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn db(&self) -> PathBuf {
        self.dir.path().join("graphify.db")
    }

    fn count(&self, sql: &str) -> i64 {
        Connection::open(self.db()).unwrap().query_row(sql, [], |r| r.get(0)).unwrap()
    }
}

/// A brain that prices a job and waits to be told to go, writing down whether it was.
const PARKS: &str = r#"#!/bin/sh
here=$(dirname "$0")
read -r request
echo "ESTIMATE 0.0428"
read -r go
echo "$go" > "$here/told.txt"
echo '{"labels":[],"usd":0.0}'
"#;

/// A live server over a fresh database holding one `file` org. `configure` is where a
/// test says which hosts it answers to; left alone, an `App` answers to loopback only.
async fn serve_as(password: Option<&str>, configure: impl FnOnce(App) -> App) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("graphify.db")).unwrap();
    db.create_org_as("acme", "file").unwrap();
    let brain = dir.path().join("brain.sh");
    std::fs::write(&brain, PARKS).unwrap();
    std::fs::set_permissions(&brain, std::fs::Permissions::from_mode(0o755)).unwrap();

    let store = Secrets::open(dir.path().join(".secret")).unwrap();
    let app = App::new(db, store, Auth::new(password.map(str::to_string)))
        .with_brain(brain.to_string_lossy())
        .with_go_wait(Duration::from_secs(600));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = configure(app);
    tokio::spawn(async move { axum::serve(listener, router(app)).await.unwrap() });
    Server { dir, port }
}

async fn serve() -> Server {
    serve_as(None, |app| app).await
}

/// One request carrying exactly these headers — a `Host` among them replaces the one the
/// client would have written — and the answer's status, body and headers.
async fn ask(
    s: &Server,
    method: Method,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> (u16, Value, HeaderMap) {
    let mut map = HeaderMap::new();
    for (name, value) in headers {
        map.append(
            HeaderName::from_bytes(name.as_bytes()).unwrap(),
            HeaderValue::from_str(value).unwrap(),
        );
    }
    let mut req = reqwest::Client::new().request(method, s.url(path)).headers(map);
    if let Some(body) = body {
        req = req.body(body.to_string());
    }
    let res = req.send().await.unwrap();
    let status = res.status().as_u16();
    let answered = res.headers().clone();
    let text = res.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)), answered)
}

async fn get(s: &Server, path: &str, headers: &[(&str, &str)]) -> (u16, Value) {
    let (status, body, _) = ask(s, Method::GET, path, headers, None).await;
    (status, body)
}

async fn post(s: &Server, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, Value) {
    let (status, body, _) = ask(s, Method::POST, path, headers, Some(body)).await;
    (status, body)
}

/// Bytes on a socket, for the requests no client library will write: no `Host` at all,
/// two of them, or a request line that names a host of its own.
async fn raw(s: &Server, request: &str) -> String {
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", s.port)).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).await.unwrap();
    String::from_utf8_lossy(&answer).into_owned()
}

const NEW_ORG: &str = r#"{"name":"planted","provider":"file"}"#;

/// What `POST /api/jobs/9/stop` answers once a request is through the gate: the handler's
/// own "job 9 is not running", which only the handler can say.
const REACHED: u16 = 409;

// ---------------------------------------------------------------------------
// What still works.
// ---------------------------------------------------------------------------

/// The dashboard served from this origin: what a browser sends for its pages, its reads
/// and its writes. Nothing about the gate is visible from there.
#[tokio::test]
async fn the_dashboards_own_requests_are_answered() {
    let s = serve().await;
    let own = s.origin();
    let page: [(&str, &str); 2] = [("sec-fetch-site", "none"), ("sec-fetch-mode", "navigate")];
    let read: [(&str, &str); 1] = [("sec-fetch-site", "same-origin")];
    let write = [("origin", own.as_str()), ("sec-fetch-site", "same-origin"), JSON];

    let (status, _, headers) = ask(&s, Method::GET, "/", &page, None).await;
    assert_eq!(status, 200);
    assert!(headers["content-type"].to_str().unwrap().starts_with("text/html"));
    assert_eq!(get(&s, "/api/orgs", &read).await.0, 200);

    let (status, body) = post(&s, "/api/orgs", &write, r#"{"name":"second","provider":"file"}"#).await;
    assert_eq!(status, 201, "{body}");
    let (status, body, _) =
        ask(&s, Method::PUT, "/api/orgs/1", &write, Some(r#"{"keep_days":7,"max_calls":null}"#)).await;
    assert_eq!(status, 200, "{body}");
    // A POST with nothing to say still says what it is, the way the dashboard sends it.
    let (status, body) = post(&s, "/api/jobs/9/stop", &write, "").await;
    assert_eq!(status, REACHED, "{body}");
    assert_eq!(s.count("SELECT count(*) FROM orgs"), 2);
}

/// A script on the same machine — `curl`, a cron job — is not a browser and sends neither
/// `Origin` nor `Sec-Fetch-Site`. It is held to the host and to JSON, and that is all.
#[tokio::test]
async fn a_client_that_is_not_a_browser_is_answered() {
    let s = serve().await;

    assert_eq!(get(&s, "/api/orgs", &[]).await.0, 200);
    let (status, body) = post(&s, "/api/orgs", &[JSON], NEW_ORG).await;
    assert_eq!(status, 201, "{body}");
    for kind in ["application/json; charset=utf-8", "Application/JSON", "application/json;charset=UTF-8"] {
        let (status, body) = post(&s, "/api/jobs/9/stop", &[("content-type", kind)], "").await;
        assert_eq!(status, REACHED, "{kind} was not taken as JSON: {body}");
    }
}

/// Every way of writing this machine's own name for itself, on any port: the port a
/// request arrived on is the publisher's business, not the name's.
#[tokio::test]
async fn loopback_is_answered_under_every_name_it_has() {
    let s = serve().await;
    let port = s.port;
    for host in [
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        format!("LocalHost:{port}"),
        "localhost".to_string(),
        "127.0.0.1".to_string(),
        "127.9.8.7:8080".to_string(),
        format!("[::1]:{port}"),
        "[0:0:0:0:0:0:0:1]".to_string(),
    ] {
        let (status, body) = get(&s, "/api/orgs", &[("host", &host)]).await;
        assert_eq!(status, 200, "Host: {host} was refused: {body}");
        // And a write from that same origin, so the pair is held together.
        let from = format!("http://{}", host.to_lowercase());
        let (status, body) =
            post(&s, "/api/jobs/9/stop", &[("host", &host), ("origin", &from), JSON], "").await;
        assert_eq!(status, REACHED, "Host and Origin {host} were refused: {body}");
    }
}

/// The container: bound to every interface, reached through the port the host publishes
/// on its own loopback. And the bind address itself, whatever it is, on whatever port.
#[tokio::test]
async fn the_bind_host_is_answered_and_a_container_is_reached_through_localhost() {
    let every = Hosts::configured("0.0.0.0:3737", None).unwrap();
    let s = serve_as(None, |app| app.answering_to(every)).await;
    for host in ["localhost:3737", "127.0.0.1:3737", "0.0.0.0:3737", "localhost:8080"] {
        assert_eq!(get(&s, "/api/orgs", &[("host", host)]).await.0, 200, "Host: {host}");
    }
    // Every interface is not every name: the machine's address on the network was not
    // what was bound, and is allowed only by being listed.
    assert_eq!(get(&s, "/api/orgs", &[("host", "192.168.1.20:3737")]).await.0, 403);

    let one = Hosts::configured("192.168.1.20:3737", None).unwrap();
    let s = serve_as(None, |app| app.answering_to(one)).await;
    assert_eq!(get(&s, "/api/orgs", &[("host", "192.168.1.20:3737")]).await.0, 200);
    assert_eq!(get(&s, "/api/orgs", &[("host", "192.168.1.20:9000")]).await.0, 200);
    assert_eq!(get(&s, "/api/orgs", &[("host", "192.168.1.21:3737")]).await.0, 403);

    let v6 = Hosts::configured("[::]:3737", None).unwrap();
    let s = serve_as(None, |app| app.answering_to(v6)).await;
    assert_eq!(get(&s, "/api/orgs", &[("host", "[::]:3737")]).await.0, 200);
    assert_eq!(get(&s, "/api/orgs", &[("host", "[::1]:3737")]).await.0, 200);
    assert_eq!(get(&s, "/api/orgs", &[("host", "[fe80::1]:3737")]).await.0, 403);
}

/// The names an operator lists are answered, in any case, and only those.
#[tokio::test]
async fn a_listed_host_is_answered_and_its_neighbours_are_not() {
    let listed = Hosts::configured(
        "0.0.0.0:3737",
        Some("calls.example.com, Graphify.LAN,,192.168.1.20 , [fe80::1],my_box"),
    )
    .unwrap();
    let s = serve_as(None, |app| app.answering_to(listed)).await;

    for host in [
        "calls.example.com",
        "CALLS.example.com:443",
        "graphify.lan:3737",
        "192.168.1.20:3737",
        "[fe80::1]:3737",
        "[FE80:0:0:0:0:0:0:1]",
        "my_box:3737",
    ] {
        assert_eq!(get(&s, "/api/orgs", &[("host", host)]).await.0, 200, "Host: {host}");
    }
    for host in [
        "evil.calls.example.com",
        "calls.example.com.evil.example",
        "xcalls.example.com",
        "192.168.1.200",
        "[fe80::2]",
    ] {
        assert_eq!(get(&s, "/api/orgs", &[("host", host)]).await.0, 403, "Host: {host}");
    }
    // And a write from a listed name is that name's own origin.
    let (status, body) = post(
        &s,
        "/api/jobs/9/stop",
        &[("host", "calls.example.com"), ("origin", "https://calls.example.com"), JSON],
        "",
    )
    .await;
    assert_eq!(status, REACHED, "{body}");
}

/// The list is empty unless somebody writes one, and one that cannot be read stops the
/// server from starting rather than starting it without the name they meant.
#[test]
fn the_list_is_empty_by_default_and_a_bad_entry_is_an_error() {
    let none = Hosts::configured("127.0.0.1:3737", None).unwrap();
    for empty in ["", " ", ",", " , ,"] {
        assert_eq!(Hosts::configured("127.0.0.1:3737", Some(empty)).unwrap(), none, "{empty:?}");
    }
    assert!(!none.allows("calls.example.com"));
    assert!(Hosts::loopback().named().is_empty());

    for bad in [
        "https://calls.example.com",
        "calls.example.com:3737",
        "*.example.com",
        "calls.example.com/dash",
        "calls example.com",
        "calls.example.com.",
        "user@calls.example.com",
        "[fe80::1",
    ] {
        let err = Hosts::configured("127.0.0.1:3737", Some(&format!("ok.example.com,{bad}")))
            .expect_err(&format!("{bad} was taken as a host"));
        let said = format!("{err:#}");
        assert!(said.contains("GRAPHIFY_ALLOWED_HOSTS"), "{said}");
        assert!(said.contains("no scheme, no port and no wildcard"), "{said}");
    }
}

/// `pnpm dev`: the page and the proxied API are both `localhost:5173` to the browser, and
/// the proxy passes that `Host` on unchanged.
#[test]
fn the_dev_proxy_is_one_origin() {
    let mut headers = axum::http::HeaderMap::new();
    headers.insert("host", "localhost:5173".parse().unwrap());
    headers.insert("origin", "http://localhost:5173".parse().unwrap());
    headers.insert("sec-fetch-site", "same-origin".parse().unwrap());
    headers.insert("content-type", "application/json".parse().unwrap());

    let checked = origin::check(&Hosts::loopback(), &axum::http::Method::POST, None, &headers);

    assert_eq!(checked, Ok(()));
}

// ---------------------------------------------------------------------------
// Rule 1: addressed to this server.
// ---------------------------------------------------------------------------

/// DNS rebinding arrives under the attacker's name. Nothing is answered under it: not the
/// API, not a write, not even the dashboard's own files.
#[tokio::test]
async fn a_request_for_another_host_reaches_nothing() {
    let s = serve().await;
    let foreign = format!("attacker.example:{}", s.port);
    let host = [("host", foreign.as_str())];

    let (status, body) = get(&s, "/api/calls?org=1", &host).await;
    assert_eq!(status, 403, "{body}");
    let said = body["error"].as_str().unwrap();
    assert!(said.contains("does not answer to the host \"attacker.example\""), "{said}");
    assert!(said.contains("GRAPHIFY_ALLOWED_HOSTS"), "the refusal does not say what to set: {said}");

    for path in ["/", "/index.html", "/calls/abc", "/api/orgs", "/api/nope", "/api/login"] {
        assert_eq!(get(&s, path, &host).await.0, 403, "GET {path} was answered");
    }
    // A write that is otherwise exactly what the dashboard would send.
    let from = format!("http://{foreign}");
    let (status, body) =
        post(&s, "/api/orgs", &[("host", &foreign), ("origin", &from), JSON], NEW_ORG).await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(s.count("SELECT count(*) FROM orgs"), 1, "an org was made under a foreign Host");
}

/// Names that look like this machine's and are not, and things that are not names.
#[tokio::test]
async fn a_host_that_only_resembles_loopback_is_refused() {
    let s = serve().await;
    for host in [
        "localhost.attacker.example",
        "127.0.0.1.attacker.example",
        "attacker.example.localhost",
        "localhost.",
        "xlocalhost",
        "0.0.0.0",
        "128.0.0.1",
        "192.168.1.20",
        "[::ffff:127.0.0.1]",
        "[::2]",
        "localhost:99999",
        "localhost:",
        "localhost:80a",
        "user@localhost",
        "localhost/path",
        "localhost, attacker.example",
        "127.1",
        "2130706433",
    ] {
        let (status, body) = get(&s, "/api/orgs", &[("host", host)]).await;
        assert_eq!(status, 403, "Host: {host} was answered: {body}");
    }
}

/// The requests no browser writes: no `Host`, two of them, a request line with a host of
/// its own. None is answered, and none is guessed at.
#[tokio::test]
async fn a_request_that_names_no_host_or_two_is_refused() {
    let s = serve().await;

    let answer = raw(&s, "GET /api/orgs HTTP/1.0\r\n\r\n").await;
    assert!(answer.starts_with("HTTP/1.0 403") || answer.starts_with("HTTP/1.1 403"), "{answer}");
    assert!(answer.contains("does not say which host"), "{answer}");

    let two = "GET /api/orgs HTTP/1.1\r\nHost: localhost\r\nHost: attacker.example\r\nConnection: close\r\n\r\n";
    let answer = raw(&s, two).await;
    assert!(answer.starts_with("HTTP/1.1 403") || answer.starts_with("HTTP/1.1 400"), "{answer}");
    assert!(!answer.contains("acme"), "the org list was sent: {answer}");

    let line = "GET http://attacker.example/api/orgs HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
    let answer = raw(&s, line).await;
    assert!(answer.starts_with("HTTP/1.1 403") || answer.starts_with("HTTP/1.1 400"), "{answer}");
    assert!(!answer.contains("acme"), "the org list was sent: {answer}");

    // The control: the same bytes with one honest Host are answered.
    let answer = raw(&s, "GET /api/orgs HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert!(answer.contains("acme"), "{answer}");
}

// ---------------------------------------------------------------------------
// Rules 2 and 3: a request that can change anything.
// ---------------------------------------------------------------------------

/// The Must-never this step is about. A labelling job is parked on its price; a page on
/// another site submits a form to its `go`. The job is not approved, the brain is never
/// told to go, and the click from the dashboard itself still works afterwards.
#[tokio::test]
async fn a_parked_job_is_not_approved_from_another_site() {
    let s = serve().await;
    let own = s.origin();
    let write = [("origin", own.as_str()), ("sec-fetch-site", "same-origin"), JSON];
    let job = json!({ "criterion": "x", "plan": {}, "call_ids": ["a"], "model": "m", "max_usd": 1 });
    let (status, body) = post(&s, "/api/patterns/label?org=1", &write, &job.to_string()).await;
    assert_eq!(status, 202, "{body}");
    let id = body["id"].as_i64().unwrap();
    let waiting = || async {
        for _ in 0..500 {
            let (_, job) = get(&s, &format!("/api/jobs/{id}"), &[]).await;
            if job["status"] == "waiting" {
                return job;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("job {id} never parked");
    };
    assert_eq!(waiting().await["estimate_usd"], 0.0428);

    // What a browser sends when a page on evil.example submits a form to this address.
    let form = [
        ("origin", "https://evil.example"),
        ("sec-fetch-site", "cross-site"),
        ("content-type", "application/x-www-form-urlencoded"),
    ];
    let go = format!("/api/jobs/{id}/go");
    let (status, body) = post(&s, &go, &form, "").await;
    assert_eq!(status, 403, "the form was answered: {body}");
    // Each of the three headers alone is enough to refuse it.
    for one in &form {
        let mut headers = vec![*one];
        if one.0 != "content-type" {
            headers.push(JSON);
        }
        let (status, body) = post(&s, &go, &headers, "").await;
        assert!(status == 403 || status == 415, "{one:?} alone was answered {status}: {body}");
    }
    // A browser old enough to send neither header still cannot send JSON from a form.
    for kind in ["application/x-www-form-urlencoded", "multipart/form-data; boundary=x", "text/plain"] {
        let (status, body) = post(&s, &go, &[("content-type", kind)], "").await;
        assert_eq!(status, 415, "a {kind} form was answered: {body}");
    }
    let (status, body) = post(&s, &go, &[], "").await;
    assert_eq!(status, 415, "a POST that does not say what it is was answered: {body}");

    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(waiting().await["status"], "waiting", "the job left its price");
    assert!(!s.dir.path().join("told.txt").exists(), "the brain was told to go");

    // The operator's own click.
    let (status, body) = post(&s, &go, &write, "").await;
    assert_eq!(status, 200, "{body}");
    for _ in 0..500 {
        if s.dir.path().join("told.txt").exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(std::fs::read_to_string(s.dir.path().join("told.txt")).unwrap().trim(), "GO");
}

/// Every way a request that changes something can say it came from somewhere else. Each
/// is otherwise a well-formed request to make an org, and no org is made.
#[tokio::test]
async fn a_write_from_another_origin_is_refused_and_changes_nothing() {
    let s = serve().await;
    let port = s.port;
    let elsewhere: Vec<Vec<(&str, String)>> = vec![
        vec![("origin", "https://evil.example".into())],
        vec![("origin", "null".into())],
        vec![("origin", format!("http://127.0.0.1:{}", port.wrapping_add(1)))],
        // Another name for the same machine is another origin to a browser.
        vec![("origin", format!("http://localhost:{port}"))],
        vec![("origin", format!("http://127.0.0.1:{port}/"))],
        vec![("origin", format!("http://127.0.0.1:{port}.evil.example"))],
        vec![("origin", "http://127.0.0.1".into())],
        vec![("origin", format!("ftp://127.0.0.1:{port}"))],
        vec![("origin", format!("127.0.0.1:{port}"))],
        vec![("origin", s.origin()), ("origin", "https://evil.example".into())],
        vec![("sec-fetch-site", "cross-site".into())],
        vec![("sec-fetch-site", "same-site".into())],
        vec![("sec-fetch-site", "Same-Origin, cross-site".into())],
        vec![("sec-fetch-site", "".into())],
        vec![("sec-fetch-site", "same-origin".into()), ("sec-fetch-site", "cross-site".into())],
        // Right about one header and wrong about the other.
        vec![("origin", s.origin()), ("sec-fetch-site", "cross-site".into())],
        vec![("origin", "https://evil.example".into()), ("sec-fetch-site", "same-origin".into())],
    ];
    for headers in &elsewhere {
        let mut sent: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
        sent.push(JSON);
        for (method, path, body) in [
            (Method::POST, "/api/orgs", NEW_ORG),
            (Method::PUT, "/api/orgs/1", r#"{"keep_days":1,"max_calls":1}"#),
            (Method::POST, "/api/login", r#"{"password":"x"}"#),
            (Method::DELETE, "/api/orgs/1", ""),
            (Method::POST, "/", ""),
        ] {
            let (status, answer, _) = ask(&s, method.clone(), path, &sent, Some(body)).await;
            assert_eq!(status, 403, "{method} {path} with {headers:?} was answered: {answer}");
            assert!(
                answer["error"].as_str().unwrap().contains("has to come from the dashboard's own pages"),
                "{answer}"
            );
        }
    }
    assert_eq!(s.count("SELECT count(*) FROM orgs"), 1, "an org was made");
    assert_eq!(s.count("SELECT count(*) FROM orgs WHERE keep_days = 1"), 0, "retention was changed");
}

/// Rule 3 on its own, on every route that takes a write: whatever is not
/// `application/json` is refused before the handler reads a byte of it.
#[tokio::test]
async fn a_write_that_is_not_json_is_refused() {
    let s = serve().await;
    for kind in [
        Some("application/x-www-form-urlencoded"),
        Some("multipart/form-data; boundary=x"),
        Some("text/plain"),
        Some("text/plain; application/json"),
        Some("application/jsonx"),
        Some("text/json"),
        Some("application/json, text/plain"),
        Some(""),
        None,
    ] {
        let headers: Vec<(&str, &str)> = kind.iter().map(|k| ("content-type", *k)).collect();
        for (method, path) in [
            (Method::POST, "/api/orgs"),
            (Method::PUT, "/api/orgs/1"),
            (Method::POST, "/api/orgs/1/import"),
            (Method::POST, "/api/orgs/1/test"),
            (Method::POST, "/api/patterns/1/apply"),
            (Method::POST, "/api/jobs/1/go"),
            (Method::POST, "/api/jobs/1/stop"),
            (Method::PUT, "/api/dashboard?org=1"),
            (Method::POST, "/api/login"),
        ] {
            let (status, answer, _) = ask(&s, method.clone(), path, &headers, Some(NEW_ORG)).await;
            assert_eq!(status, 415, "{method} {path} as {kind:?} was answered: {answer}");
            assert!(answer["error"].as_str().unwrap().contains("application/json"), "{answer}");
        }
    }
    assert_eq!(s.count("SELECT count(*) FROM orgs"), 1);
}

/// A session is not an exemption. With a password set and a valid cookie, the same
/// request from another origin, to another host, or as a form is refused all the same —
/// and the login itself is held to the three rules too.
#[tokio::test]
async fn a_session_does_not_excuse_a_request() {
    let s = serve_as(Some("hunter2"), |app| app).await;
    let own = s.origin();
    let write = [("origin", own.as_str()), ("sec-fetch-site", "same-origin"), JSON];

    let (status, _) = post(&s, "/api/login", &[("origin", "https://evil.example"), JSON], r#"{"password":"hunter2"}"#).await;
    assert_eq!(status, 403);
    let form = [("content-type", "application/x-www-form-urlencoded")];
    assert_eq!(post(&s, "/api/login", &form, "password=hunter2").await.0, 415);

    let (status, body, headers) =
        ask(&s, Method::POST, "/api/login", &write, Some(r#"{"password":"hunter2"}"#)).await;
    assert_eq!(status, 200, "{body}");
    let cookie = headers["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
    let signed_in = ("cookie", cookie.as_str());

    // The control: the session works.
    assert_eq!(get(&s, "/api/orgs", &[signed_in]).await.0, 200);
    assert_eq!(get(&s, "/api/orgs", &[]).await.0, 401);

    let foreign = format!("attacker.example:{}", s.port);
    assert_eq!(get(&s, "/api/orgs", &[signed_in, ("host", &foreign)]).await.0, 403);
    let (status, _) =
        post(&s, "/api/orgs", &[signed_in, ("origin", "https://evil.example"), JSON], NEW_ORG).await;
    assert_eq!(status, 403);
    let (status, _) = post(&s, "/api/orgs", &[signed_in, ("sec-fetch-site", "cross-site"), JSON], NEW_ORG).await;
    assert_eq!(status, 403);
    // The one a `SameSite=Strict` cookie does not stop by itself: a page on another port
    // of this machine is the same site, so the browser sends it the session.
    let neighbour = format!("http://127.0.0.1:{}", s.port.wrapping_add(1));
    let same_site = [signed_in, ("origin", neighbour.as_str()), ("sec-fetch-site", "same-site"), JSON];
    assert_eq!(post(&s, "/api/orgs", &same_site, NEW_ORG).await.0, 403);
    assert_eq!(post(&s, "/api/orgs", &[signed_in, form[0]], NEW_ORG).await.0, 415);
    assert_eq!(s.count("SELECT count(*) FROM orgs"), 1);

    let mut ok = write.to_vec();
    ok.push(signed_in);
    let (status, body) = post(&s, "/api/orgs", &ok, NEW_ORG).await;
    assert_eq!(status, 201, "{body}");
}

/// What this step does not change, said as a test so it is not assumed: a read is held
/// to rule 1 only. A link on another site to the dashboard opens it, and a page elsewhere
/// that makes the browser fetch the API cannot read the answer, because no response ever
/// carries a header that would let it.
#[tokio::test]
async fn a_read_from_another_site_is_answered_and_is_never_made_readable_there() {
    let s = serve().await;
    let link = [("sec-fetch-site", "cross-site"), ("sec-fetch-mode", "navigate")];
    assert_eq!(get(&s, "/", &link).await.0, 200);

    let fetched = [("origin", "https://evil.example"), ("sec-fetch-site", "cross-site")];
    for (method, path) in [(Method::GET, "/api/orgs"), (Method::OPTIONS, "/api/orgs"), (Method::GET, "/")] {
        let (_, _, headers) = ask(&s, method.clone(), path, &fetched, None).await;
        for name in headers.keys() {
            assert!(
                !name.as_str().starts_with("access-control-"),
                "{method} {path} answered with {name}"
            );
        }
    }
    // The preflight a cross-origin JSON request needs is never granted.
    let preflight = [
        ("origin", "https://evil.example"),
        ("access-control-request-method", "POST"),
        ("access-control-request-headers", "content-type"),
    ];
    let (status, _, headers) = ask(&s, Method::OPTIONS, "/api/jobs/1/go", &preflight, None).await;
    assert!(status == 405 || status == 404, "the preflight was answered {status}");
    assert!(headers.get("access-control-allow-origin").is_none());
}

/// A refusal says what it refused, and not all of it: a megabyte of header is not said
/// back. (The stated length is `origin::SHOWN`.)
#[tokio::test]
async fn a_refusal_quotes_a_short_piece_of_what_it_refused() {
    let s = serve().await;
    let long = format!("https://{}.example", "a".repeat(4000));

    let (status, body) = post(&s, "/api/orgs", &[("origin", &long), JSON], NEW_ORG).await;

    assert_eq!(status, 403);
    let said = body["error"].as_str().unwrap();
    assert!(said.len() < 400, "{} characters were said back", said.len());
    assert!(said.contains("(4016 characters)"), "{said}");
    assert_eq!(origin::SHOWN, 80);
}

// ---------------------------------------------------------------------------
// At start-up.
// ---------------------------------------------------------------------------

/// Bound to more than loopback with no password: refused, in words, and only then.
#[test]
fn an_open_port_with_no_password_is_refused() {
    let ip = |text: &str| text.parse::<std::net::IpAddr>().unwrap();
    let open = ["0.0.0.0", "::", "192.168.1.20", "10.0.0.5", "fe80::1", "::ffff:192.168.1.20"];
    for open in open {
        let said = origin::exposed(ip(open), false).unwrap_or_else(|| panic!("{open} said nothing"));
        assert!(said.starts_with("graphify will not start on"), "{said}");
        assert!(said.contains("GRAPHIFY_PASSWORD") && said.contains("GRAPHIFY_BIND"), "{said}");
        assert_eq!(origin::exposed(ip(open), true), None, "{open} with a password");
    }
    // The last is loopback too: an IPv4 address as an IPv6 socket writes it.
    for own in ["127.0.0.1", "127.9.9.9", "::1", "::ffff:127.0.0.1"] {
        assert_eq!(origin::exposed(ip(own), false), None, "{own}");
    }
}

/// The binary, started where other machines can reach it (S-187). With no password it does
/// not start, and nothing is served; with one it serves, reached through `localhost`; on
/// loopback it needs none. A list of hosts it cannot read stops it before it binds.
#[test]
fn the_binary_does_not_start_exposed_without_a_password() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    /// Stopped however the test ends, so a failed assertion leaves no server behind.
    struct Running {
        child: Child,
        line: String,
        /// Held with the child, so nothing it prints later meets a closed pipe.
        _out: BufReader<std::process::ChildStdout>,
    }
    impl Drop for Running {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
    impl Running {
        fn ask(&self, host: &str) -> String {
            let port: u16 = self.line.trim().rsplit(':').next().unwrap().parse().unwrap();
            let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            write!(stream, "GET /api/orgs HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n")
                .unwrap();
            let mut answer = String::new();
            stream.read_to_string(&mut answer).unwrap();
            answer.lines().next().unwrap_or_default().to_string()
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let start = |env: &[(&str, &str)]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_graphify"));
        cmd.args(["serve", "--no-open"])
            .env("GRAPHIFY_DB", dir.path().join("graphify.db"))
            .env("GRAPHIFY_BIND", "0.0.0.0:0")
            .env_remove("GRAPHIFY_PASSWORD")
            .env_remove("GRAPHIFY_ALLOWED_HOSTS")
            .envs(env.iter().copied())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd.spawn().unwrap()
    };
    let serving = |env: &[(&str, &str)]| {
        let mut child = start(env);
        let mut out = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        assert!(line.starts_with("graphify listening on http://"), "{env:?}: {line}");
        Running { child, line, _out: out }
    };
    let refused = |env: &[(&str, &str)]| {
        let mut child = start(env);
        let until = Instant::now() + Duration::from_secs(20);
        while child.try_wait().unwrap().is_none() {
            if Instant::now() > until {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("{env:?}: it started");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let out = child.wait_with_output().unwrap();
        assert!(!out.status.success(), "{env:?}: it ended well");
        assert!(out.stdout.is_empty(), "{env:?}: it said it was listening");
        String::from_utf8_lossy(&out.stderr).to_string()
    };

    // No password, and what does not count as one.
    for env in [&[][..], &[("GRAPHIFY_PASSWORD", "")], &[("GRAPHIFY_PASSWORD", "  ")]] {
        let said = refused(env);
        assert!(said.contains("graphify will not start on 0.0.0.0"), "{env:?}: {said}");
        assert!(said.contains("Set GRAPHIFY_PASSWORD"), "{env:?}: {said}");
    }

    // With one it serves. 401 is the password gate, which is behind the host check.
    let server = serving(&[("GRAPHIFY_PASSWORD", "hunter2")]);
    assert!(server.ask("localhost").starts_with("HTTP/1.1 401"));
    assert!(server.ask("0.0.0.0").starts_with("HTTP/1.1 401"));
    assert!(server.ask("box.lan").starts_with("HTTP/1.1 403"));

    // On this machine alone it needs none.
    let server = serving(&[("GRAPHIFY_BIND", "127.0.0.1:0")]);
    assert!(server.ask("localhost").starts_with("HTTP/1.1 200"));

    // A list that cannot be read: it does not start, and says which variable and why.
    let list = "GRAPHIFY_ALLOWED_HOSTS";
    let said = refused(&[("GRAPHIFY_PASSWORD", "hunter2"), (list, "https://calls.example.com")]);
    assert!(said.contains(list) && said.contains("is not a host"), "{said}");

    // And one that can: the listed name is answered.
    let server = serving(&[("GRAPHIFY_PASSWORD", "hunter2"), (list, "box.lan")]);
    assert!(server.ask("box.lan").starts_with("HTTP/1.1 401"));
}
