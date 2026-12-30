use axum::serve;
use chrono::{DateTime, FixedOffset, SecondsFormat, TimeDelta, Utc};
use graphify::auth::Auth;
use graphify::db::{Call, Db, ToolCall};
use graphify::secrets::Secrets;
use graphify::server::{router, App};
use regex::Regex;
use reqwest::Method;
use serde_json::{json, Value};
use std::sync::OnceLock;
use std::time::Duration;
use tokio::sync::{Mutex, MutexGuard};
use tempfile::TempDir;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// `Secrets` reads `GRAPHIFY_SECRET` and every key lookup reads `VAPI_API_KEY`, and the
/// suite runs its tests in parallel threads that share one process environment. Anything
/// that touches a secret takes this first.
///
/// Async, and deliberately so: the environment is read inside the request handler, which
/// is on the far side of an `await`, so the lock has to survive one.
async fn env_lock() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(())).lock().await
}

fn clear_env() {
    for var in [
        "VAPI_API_KEY",
        "ANTHROPIC_API_KEY",
        "OPENAI_API_KEY",
        "TYPESAFE_API_KEY",
        "GRAPHIFY_SECRET",
    ] {
        std::env::remove_var(var);
    }
}

fn stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn minutes_ago(n: i64) -> String {
    stamp(Utc::now() - TimeDelta::minutes(n))
}

/// A live server, its base URL, and the temp dir holding the database it reads.
struct Server {
    _dir: TempDir,
    base: String,
}

impl Server {
    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }
}

/// Build a database in a temp dir, seed it with `fill`, and serve it.
async fn serve_with(
    password: Option<&str>,
    vapi_base: Option<String>,
    fill: impl FnOnce(&mut Db, i64),
) -> Server {
    serve_auth(Auth::new(password.map(str::to_string)), vapi_base, fill).await
}

/// The same, for a test that needs the gate built a particular way rather than merely
/// handed a password.
async fn serve_auth(
    auth: Auth,
    vapi_base: Option<String>,
    fill: impl FnOnce(&mut Db, i64),
) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let mut db = Db::open(dir.path().join("graphify.db")).unwrap();
    let org = db.create_org("acme").unwrap();
    fill(&mut db, org);

    let store = Secrets::open(dir.path().join(".secret")).unwrap();
    let mut app = App::new(db, store, auth);
    if let Some(base) = vapi_base {
        app = app.with_source_base(base);
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { serve(listener, router(app)).await.unwrap() });
    Server {
        _dir: dir,
        base: format!("http://{addr}"),
    }
}

async fn plain(fill: impl FnOnce(&mut Db, i64)) -> Server {
    serve_with(None, None, fill).await
}

async fn get(url: &str) -> (u16, Value) {
    let res = reqwest::get(url).await.unwrap();
    let status = res.status().as_u16();
    (status, res.json().await.unwrap_or(Value::Null))
}

/// Ten calls in the last hour, three of them in `transfer-error`. The spec's fixture.
fn ten_calls(db: &mut Db, org: i64) {
    for i in 0..10 {
        let transfer = i < 3;
        db.upsert_call(&Call {
            id: format!("call-{i}"),
            org_id: org,
            assistant_id: Some(if i % 2 == 0 { "a-1".into() } else { "a-2".into() }),
            created_at: Some(minutes_ago(i64::from(i))),
            duration_s: Some(f64::from(i) + 1.0),
            cost: Some(0.10),
            ended_reason: Some(if transfer {
                "assistant-forwarded-call-failed".into()
            } else {
                "customer-ended-call".into()
            }),
            ended_group: Some(if transfer { "transfer-error" } else { "customer" }.into()),
            transferred: Some(transfer),
            tool_failures: Some(i64::from(i % 2)),
            lat_turn_p50_ms: Some(f64::from(100 + i)),
            lat_turn_p95_ms: Some(f64::from(200 + i)),
            ..Call::default()
        })
        .unwrap();
    }
}

/// The spec's first acceptance case.
#[tokio::test]
async fn stats_report_the_transfer_error_group() {
    let s = plain(ten_calls).await;

    let (status, body) = get(&s.url("/api/stats?window=1d")).await;

    assert_eq!(status, 200);
    assert_eq!(body["by_ended_group"]["transfer-error"], 3);
    assert_eq!(body["by_ended_group"]["customer"], 7);
    assert_eq!(body["totals"]["calls"], 10);
    assert_eq!(body["totals"]["transfers"], 3);
}

/// The spec's second acceptance case.
#[tokio::test]
async fn a_password_locks_the_api_until_a_session_exists() {
    let s = serve_with(Some("hunter2"), None, ten_calls).await;
    let http = reqwest::Client::new();

    let (status, _) = get(&s.url("/api/stats?window=1d")).await;
    assert_eq!(status, 401, "no session, no stats");

    let wrong = http
        .post(s.url("/api/login"))
        .json(&json!({ "password": "hunter3" }))
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status().as_u16(), 401);
    assert!(
        wrong.headers().get("set-cookie").is_none(),
        "a failed login must not hand out a session"
    );

    let right = http
        .post(s.url("/api/login"))
        .json(&json!({ "password": "hunter2" }))
        .send()
        .await
        .unwrap();
    assert_eq!(right.status().as_u16(), 200);
    let cookie = right
        .headers()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(cookie.contains("HttpOnly"), "cookie was: {cookie}");
    assert!(cookie.contains("SameSite=Strict"), "cookie was: {cookie}");

    let session = cookie.split(';').next().unwrap().to_string();
    let allowed = http
        .get(s.url("/api/stats?window=1d"))
        .header("cookie", session)
        .send()
        .await
        .unwrap();
    assert_eq!(allowed.status().as_u16(), 200);
}

#[tokio::test]
async fn a_session_from_one_server_does_not_open_another() {
    let a = serve_with(Some("hunter2"), None, ten_calls).await;
    let b = serve_with(Some("hunter2"), None, ten_calls).await;
    let http = reqwest::Client::new();

    let login = http
        .post(a.url("/api/login"))
        .json(&json!({ "password": "hunter2" }))
        .send()
        .await
        .unwrap();
    let session = login
        .headers()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    let other = http
        .get(b.url("/api/stats"))
        .header("cookie", session)
        .send()
        .await
        .unwrap();
    assert_eq!(other.status().as_u16(), 401, "sessions are per process");
}

#[tokio::test]
async fn logging_in_with_no_password_configured_is_refused() {
    let s = plain(ten_calls).await;

    let res = reqwest::Client::new()
        .post(s.url("/api/login"))
        .json(&json!({ "password": "anything" }))
        .send()
        .await
        .unwrap();

    assert_eq!(res.status().as_u16(), 400);
}

/// `auth.rs` lets go of a session after `SESSION_TTL`, and its own tests prove that `allows`
/// does. This proves the gate in front of the API is the thing calling it, and that what a
/// person meets on the far side is the ordinary 401 — the same status the UI already answers
/// by showing the login form, which is why an expiring session needs no new UI.
#[tokio::test]
async fn a_session_expires_out_from_under_a_real_request() {
    let ttl = Duration::from_millis(200);
    let s = serve_auth(Auth::new(Some("hunter2".into())).with_ttl(ttl), None, ten_calls).await;
    let http = reqwest::Client::new();
    let session = sign_in(&http, &s, "hunter2").await;

    assert_eq!(ask(&http, &s, "GET", "/api/stats", Some(&session)).await, 200);
    tokio::time::sleep(ttl * 2).await;

    assert_eq!(
        ask(&http, &s, "GET", "/api/stats", Some(&session)).await,
        401,
        "an expired session still opened the API"
    );
}

#[tokio::test]
async fn orgs_are_listed_and_created_but_never_twice() {
    let s = plain(|_, _| {}).await;
    let http = reqwest::Client::new();

    let (_, listed) = get(&s.url("/api/orgs")).await;
    assert_eq!(listed[0]["name"], "acme");

    let made = http
        .post(s.url("/api/orgs"))
        .json(&json!({ "name": "globex" }))
        .send()
        .await
        .unwrap();
    assert_eq!(made.status().as_u16(), 201);

    let again = http
        .post(s.url("/api/orgs"))
        .json(&json!({ "name": "globex" }))
        .send()
        .await
        .unwrap();
    assert_eq!(again.status().as_u16(), 409);
}

/// The whole point of the secrets routes: a value goes in and only a tail comes back.
#[tokio::test]
async fn a_stored_key_comes_back_as_a_tail_and_never_as_a_value() {
    let _guard = env_lock().await;
    clear_env();
    let s = plain(|_, _| {}).await;
    let http = reqwest::Client::new();
    let secret = "sk-must-never-be-returned-9911";

    let put = http
        .put(s.url("/api/orgs/1/secrets/vapi"))
        .json(&json!({ "value": secret }))
        .send()
        .await
        .unwrap();
    assert_eq!(put.status().as_u16(), 200);
    let put_body = put.text().await.unwrap();
    assert!(!put_body.contains(secret), "PUT echoed the value: {put_body}");

    let res = reqwest::get(s.url("/api/orgs/1/secrets")).await.unwrap();
    let body = res.text().await.unwrap();
    assert!(!body.contains(secret), "GET returned the value: {body}");

    let listed: Value = serde_json::from_str(&body).unwrap();
    let vapi = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "vapi")
        .unwrap();
    assert_eq!(vapi["set"], true);
    assert_eq!(vapi["last4"], "9911");
    // An org's status is about the org's own names. The model keys are the install's, so
    // they are not this org's business and are not in this list.
    assert_eq!(listed.as_array().unwrap().len(), 1);
}

/// The model keys are the install's, and the global routes are where they live.
#[tokio::test]
async fn a_global_key_is_stored_once_and_comes_back_as_a_tail() {
    let _guard = env_lock().await;
    clear_env();
    let s = plain(|_, _| {}).await;
    let http = reqwest::Client::new();
    let secret = "sk-ant-must-never-be-returned-4242";

    let put = http
        .put(s.url("/api/secrets/anthropic"))
        .json(&json!({ "value": secret }))
        .send()
        .await
        .unwrap();
    assert_eq!(put.status().as_u16(), 200);
    let put_body = put.text().await.unwrap();
    assert!(!put_body.contains(secret), "PUT echoed the value: {put_body}");

    let res = reqwest::get(s.url("/api/secrets")).await.unwrap();
    let body = res.text().await.unwrap();
    assert!(!body.contains(secret), "GET returned the value: {body}");

    let listed: Value = serde_json::from_str(&body).unwrap();
    let anthropic = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "anthropic")
        .unwrap();
    assert_eq!(anthropic["set"], true);
    assert_eq!(anthropic["last4"], "4242");
}

/// Each name has one scope. Putting a model key on an org, or a Vapi key on the install,
/// is refused rather than quietly stored where nothing will look for it.
#[tokio::test]
async fn a_secret_put_at_the_wrong_scope_is_refused() {
    let _guard = env_lock().await;
    clear_env();
    let s = plain(|_, _| {}).await;
    let http = reqwest::Client::new();

    for (url, name) in [
        ("/api/orgs/1/secrets/anthropic", "anthropic"),
        ("/api/secrets/vapi", "vapi"),
    ] {
        let res = http
            .put(s.url(url))
            .json(&json!({ "value": "sk-whatever-0001" }))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status().as_u16(), 400, "{name} at {url}");
    }
}

#[tokio::test]
async fn an_unknown_secret_name_is_refused_and_an_unknown_org_is_missing() {
    let _guard = env_lock().await;
    clear_env();
    let s = plain(|_, _| {}).await;
    let http = reqwest::Client::new();

    let bad_name = http
        .put(s.url("/api/orgs/1/secrets/stripe"))
        .json(&json!({ "value": "sk-whatever-0001" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_name.status().as_u16(), 400);

    let bad_org = http
        .put(s.url("/api/orgs/77/secrets/vapi"))
        .json(&json!({ "value": "sk-whatever-0001" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_org.status().as_u16(), 404);

    let (status, _) = get(&s.url("/api/orgs/77/secrets")).await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn the_key_test_answers_ok_for_a_working_key() {
    let _guard = env_lock().await;
    clear_env();
    let vapi = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/assistant"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{ "id": "a-1" }])))
        .mount(&vapi)
        .await;
    let s = serve_with(None, Some(vapi.uri()), |_, _| {}).await;
    let http = reqwest::Client::new();

    http.put(s.url("/api/orgs/1/secrets/vapi"))
        .json(&json!({ "value": "sk-good-key-0001" }))
        .send()
        .await
        .unwrap();
    let (status, body) = post_empty(&http, &s.url("/api/orgs/1/test")).await;

    assert_eq!(status, 200);
    assert_eq!(body["ok"], true);
    assert_eq!(body["assistants"], 1);
}

/// A rejected key is an answer, not a server error: the settings screen has to show it.
#[tokio::test]
async fn the_key_test_reports_a_rejected_key_without_failing() {
    let _guard = env_lock().await;
    clear_env();
    let vapi = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/assistant"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&vapi)
        .await;
    let s = serve_with(None, Some(vapi.uri()), |_, _| {}).await;
    let http = reqwest::Client::new();

    http.put(s.url("/api/orgs/1/secrets/vapi"))
        .json(&json!({ "value": "sk-bad-key-0002" }))
        .send()
        .await
        .unwrap();
    let (status, body) = post_empty(&http, &s.url("/api/orgs/1/test")).await;

    assert_eq!(status, 200);
    assert_eq!(body["ok"], false);
    let message = body["error"].as_str().unwrap();
    assert!(message.contains("401"), "was: {message}");
    assert!(!message.contains("sk-bad-key"), "the key leaked: {message}");
}

#[tokio::test]
async fn testing_an_org_with_no_key_says_so() {
    let _guard = env_lock().await;
    clear_env();
    let s = plain(|_, _| {}).await;

    let (status, body) =
        post_empty(&reqwest::Client::new(), &s.url("/api/orgs/1/test")).await;

    assert_eq!(status, 400);
    assert!(body["error"].as_str().unwrap().contains("no Vapi key"));
}

// --- a call id belongs to its org (S-104) ----------------------------------------------

/// Two orgs, each holding a call with the id `shared`, each with its own tool failure, its
/// own match under its own pattern and its own quoted evidence. Org 1 is `acme`, the one
/// every server here starts with; org 2 is `globex`.
fn the_same_id_in_two_orgs(db: &mut Db, acme: i64) {
    let globex = db.create_org("globex").unwrap();
    for (org, summary, tool) in [(acme, "acme's call", "book"), (globex, "globex's call", "refund")] {
        db.upsert_call(&Call {
            id: "shared".into(),
            org_id: org,
            created_at: Some(minutes_ago(1)),
            summary: Some(summary.into()),
            tool_failures: Some(1),
            ..Call::default()
        })
        .unwrap();
        db.replace_tool_calls(
            org,
            "shared",
            &[ToolCall { name: Some(tool.into()), failed: Some(true), ..ToolCall::default() }],
        )
        .unwrap();
        db.conn()
            .execute_batch(&format!(
                "INSERT INTO patterns (id, org_id, name) VALUES ({org}, {org}, 'p{org}');
                 INSERT INTO pattern_matches (pattern_id, org_id, call_id, source)
                   VALUES ({org}, {org}, 'shared', 'llm');
                 INSERT INTO pattern_labels (pattern_id, org_id, call_id, llm_match, evidence)
                   VALUES ({org}, {org}, 'shared', 1, 'said in org {org}');"
            ))
            .unwrap();
    }
}

/// The acceptance sentence, at the API: neither org's query sees the other's call.
#[tokio::test]
async fn neither_org_sees_the_others_call_of_the_same_id() {
    let s = plain(the_same_id_in_two_orgs).await;

    for (org, summary, tool, other_tool) in
        [(1, "acme's call", "book", "refund"), (2, "globex's call", "refund", "book")]
    {
        let (_, list) = get(&s.url(&format!("/api/calls?org={org}"))).await;
        let list = list.as_array().unwrap();
        assert_eq!(list.len(), 1, "org {org} lists one call");
        assert_eq!(list[0]["summary"], summary);

        let (status, one) = get(&s.url(&format!("/api/calls/shared?org={org}"))).await;
        assert_eq!(status, 200);
        assert_eq!(one["summary"], summary);
        let tools: Vec<&str> = one["tool_call_rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(tools, vec![tool], "org {org}'s drawer shows org {org}'s tool calls");

        let (_, stats) = get(&s.url(&format!("/api/stats?org={org}"))).await;
        assert_eq!(stats["totals"]["calls"], 1);
        assert_eq!(stats["tool_failures_by_name"][tool], 1);
        assert_eq!(stats["tool_failures_by_name"][other_tool], Value::Null);

        // The other org's pattern matched a call with this id. It did not match this call.
        let other = 3 - org;
        let (_, matched) = get(&s.url(&format!("/api/calls?org={org}&pattern={other}"))).await;
        assert_eq!(matched.as_array().unwrap().len(), 0, "org {org} under pattern {other}");
        let (_, own) = get(&s.url(&format!("/api/calls?org={org}&pattern={org}"))).await;
        assert_eq!(own[0]["evidence"], format!("said in org {org}"));
    }
}

/// With no org named, the selection spans both — and a pattern still matches only the call
/// it matched, not every call that happens to share the id.
#[tokio::test]
async fn a_pattern_matches_its_own_orgs_call_even_when_the_selection_spans_orgs() {
    let s = plain(the_same_id_in_two_orgs).await;

    let (_, all) = get(&s.url("/api/calls")).await;
    let (_, matched) = get(&s.url("/api/calls?pattern=1")).await;

    assert_eq!(all.as_array().unwrap().len(), 2);
    let matched = matched.as_array().unwrap();
    assert_eq!(matched.len(), 1, "pattern 1 matched one call, in org 1");
    assert_eq!(matched[0]["summary"], "acme's call");
    assert_eq!(matched[0]["evidence"], "said in org 1");
}

/// An id alone names a call only while one org holds it. When two do, the drawer's route
/// asks which rather than picking one: the wrong pick is another client's transcript.
#[tokio::test]
async fn one_call_by_id_alone_is_answered_only_when_one_org_holds_it() {
    let s = plain(|db, org| {
        the_same_id_in_two_orgs(db, org);
        db.upsert_call(&Call {
            id: "only-acme".into(),
            org_id: org,
            summary: Some("unambiguous".into()),
            ..Call::default()
        })
        .unwrap();
    })
    .await;

    let (status, body) = get(&s.url("/api/calls/shared")).await;
    assert_eq!(status, 400);
    let why = body["error"].as_str().unwrap();
    assert!(why.contains("2 orgs") && why.contains("?org="), "{why}");

    let (status, body) = get(&s.url("/api/calls/only-acme")).await;
    assert_eq!((status, &body["summary"]), (200, &json!("unambiguous")));

    let (status, _) = get(&s.url("/api/calls/only-acme?org=2")).await;
    assert_eq!(status, 404, "the id exists, and not in the org that was asked about");
}

// --- an org says which provider it is (S-103) -----------------------------------------

async fn send_json(http: &reqwest::Client, verb: Method, url: &str, body: Value) -> (u16, Value) {
    let res = http.request(verb, url).json(&body).send().await.unwrap();
    let status = res.status().as_u16();
    (status, res.json().await.unwrap_or(Value::Null))
}

/// The provider is said when the org is made and checked against what this build can read.
/// A word it does not know is refused by name, with the words it does know, and no org is
/// left behind by the attempt.
#[tokio::test]
async fn an_org_is_created_on_a_provider_this_build_knows_or_not_at_all() {
    let s = plain(|_, _| {}).await;
    let http = reqwest::Client::new();
    let orgs = s.url("/api/orgs");

    let (status, body) = send_json(
        &http,
        Method::POST,
        &orgs,
        json!({ "name": "pigeons", "provider": "carrier-pigeon" }),
    )
    .await;
    assert_eq!(status, 400);
    let why = body["error"].as_str().unwrap();
    assert!(why.contains("carrier-pigeon"), "{why}");
    for known in graphify::sources::PROVIDERS {
        assert!(why.contains(known), "the refusal names {known}: {why}");
    }
    let (_, listed) = get(&orgs).await;
    assert_eq!(listed.as_array().unwrap().len(), 1, "nothing was created");

    let (status, made) =
        send_json(&http, Method::POST, &orgs, json!({ "name": "imports", "provider": "file" })).await;
    assert_eq!(status, 201);
    assert_eq!(made["provider"], "file");

    // A client that predates the field says nothing, and gets what the column always said.
    let (status, made) = send_json(&http, Method::POST, &orgs, json!({ "name": "legacy" })).await;
    assert_eq!(status, 201);
    assert_eq!(made["provider"], "vapi");
}

/// An org holds its own provider's key and no other. A `file` org has no key at all: it
/// lists none, takes none, and has no connection to test — not even with a provider key
/// sitting in the environment for some other org's benefit.
#[tokio::test]
async fn a_file_org_holds_no_key_and_borrows_none() {
    let _guard = env_lock().await;
    clear_env();
    let s = plain(|db, _| {
        db.create_org_as("imports", "file").unwrap();
    })
    .await;
    let http = reqwest::Client::new();

    let (status, listed) = get(&s.url("/api/orgs/2/secrets")).await;
    assert_eq!((status, listed), (200, json!([])));

    let (status, body) = send_json(
        &http,
        Method::PUT,
        &s.url("/api/orgs/2/secrets/vapi"),
        json!({ "value": "sk-whatever-0001" }),
    )
    .await;
    assert_eq!(status, 400, "a file org was handed a provider key");
    assert!(body["error"].as_str().unwrap().contains("takes no key"), "{body}");

    // The same name on the org whose provider it is, is still welcome.
    let (status, _) = send_json(
        &http,
        Method::PUT,
        &s.url("/api/orgs/1/secrets/vapi"),
        json!({ "value": "sk-whatever-0001" }),
    )
    .await;
    assert_eq!(status, 200);

    std::env::set_var("VAPI_API_KEY", "sk-from-the-environment-0002");
    let (status, body) = post_empty(&http, &s.url("/api/orgs/2/test")).await;
    let (_, listed) = get(&s.url("/api/orgs/2/secrets")).await;
    clear_env();
    assert_eq!(status, 400, "{body}");
    assert!(body["error"].as_str().unwrap().contains("no connection to test"), "{body}");
    assert_eq!(listed, json!([]), "an environment key is not this org's either");
}

/// There is no route that changes a provider, and a request that tries is told so rather
/// than answered with a 200 that ignored it. Saying the provider the org already has is
/// not a change.
#[tokio::test]
async fn a_provider_is_fixed_once_the_org_exists() {
    let s = plain(ten_calls).await;
    let http = reqwest::Client::new();
    let org = s.url("/api/orgs/1");

    let (status, body) = send_json(
        &http,
        Method::PUT,
        &org,
        json!({ "keep_days": 7, "max_calls": null, "provider": "file" }),
    )
    .await;
    assert_eq!(status, 400);
    assert!(body["error"].as_str().unwrap().contains("fixed"), "{body}");
    let (_, listed) = get(&s.url("/api/orgs")).await;
    assert_eq!(listed[0]["provider"], "vapi");
    assert_eq!(listed[0]["keep_days"], 14, "and the rest of the refused request did not land");

    let (status, saved) = send_json(
        &http,
        Method::PUT,
        &org,
        json!({ "keep_days": 7, "max_calls": null, "provider": "vapi" }),
    )
    .await;
    assert_eq!((status, &saved["keep_days"]), (200, &json!(7)));
}

/// What the settings screen builds its picker from: every provider, and the secrets an org
/// on it holds. Names only — there is nothing here a key could ride on.
#[tokio::test]
async fn the_sources_are_listed_with_the_secrets_each_one_needs() {
    let s = plain(|_, _| {}).await;

    let (status, body) = get(&s.url("/api/sources")).await;

    assert_eq!(status, 200);
    let listed: Vec<&str> =
        body.as_array().unwrap().iter().map(|k| k["provider"].as_str().unwrap()).collect();
    assert_eq!(listed, graphify::sources::PROVIDERS);
    let secrets = |p: &str| {
        body.as_array().unwrap().iter().find(|k| k["provider"] == p).unwrap()["secrets"].clone()
    };
    assert_eq!(secrets("vapi"), json!(["vapi"]));
    assert_eq!(secrets("file"), json!([]));
    assert!(body[0].get("env").is_none(), "a variable's name is no business of a browser's");
}

/// S-108: the API says what each source can report, by column name, before any call from
/// it exists. A file of calls has no component latencies, and says so; it does have a
/// transcript, and says that too.
#[tokio::test]
async fn the_sources_say_which_columns_each_one_can_report() {
    let s = plain(|_, _| {}).await;

    let (_, body) = get(&s.url("/api/sources")).await;

    let reports = |p: &str| -> Vec<String> {
        body.as_array().unwrap().iter().find(|k| k["provider"] == p).unwrap()["reports"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c.as_str().unwrap().to_string())
            .collect()
    };
    let file = reports("file");
    assert!(file.contains(&"transcript".to_string()));
    assert!(file.contains(&"cost_platform".to_string()));
    // `slim` is the call's timeline since S-110, and a file writes one.
    assert!(file.contains(&"slim".to_string()));
    for absent in ["lat_model_avg_ms", "turn_latencies"] {
        assert!(!file.contains(&absent.to_string()), "file claims to report {absent}");
    }
    assert!(reports("vapi").contains(&"lat_model_avg_ms".to_string()));
    // Column names, which is what every other route calls them: never a variant's name.
    assert!(reports("vapi").iter().all(|c| c.chars().all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_')));
}

/// A POST with nothing to say, the way the dashboard sends one: it still says it is JSON,
/// which is what a request that changes anything has to be (S-181).
async fn post_empty(http: &reqwest::Client, url: &str) -> (u16, Value) {
    let res = http
        .post(url)
        .header("content-type", "application/json")
        .send()
        .await
        .unwrap();
    let status = res.status().as_u16();
    (status, res.json().await.unwrap_or(Value::Null))
}

/// A typo in a filter name must not quietly answer with the unfiltered set.
#[tokio::test]
async fn an_unknown_filter_is_refused_by_name() {
    let s = plain(ten_calls).await;

    let (status, body) = get(&s.url("/api/stats?assistantid=a-1")).await;

    assert_eq!(status, 400);
    assert!(body["error"].as_str().unwrap().contains("assistantid"));
}

#[tokio::test]
async fn assistant_id_is_repeatable_and_means_any_of_them() {
    let s = plain(ten_calls).await;

    let (_, one) = get(&s.url("/api/calls?assistant_id=a-1")).await;
    let (_, both) = get(&s.url("/api/calls?assistant_id=a-1&assistant_id=a-2")).await;

    assert_eq!(one.as_array().unwrap().len(), 5);
    assert_eq!(both.as_array().unwrap().len(), 10);
}

#[tokio::test]
async fn the_bucket_follows_the_window() {
    let s = plain(ten_calls).await;

    let (_, day) = get(&s.url("/api/stats?window=1d")).await;
    let (_, week) = get(&s.url("/api/stats?window=7d")).await;

    assert_eq!(day["bucket_size"], "1h");
    assert_eq!(week["bucket_size"], "1d");
    assert_eq!(
        day["per_bucket"].as_array().unwrap().len(),
        25,
        "a 24-hour window covers 25 hourly buckets once both ends are included"
    );
}

/// A bucket the calls did not reach is a real gap in the chart, and an empty one costs
/// nothing rather than costing zero.
#[tokio::test]
async fn an_empty_bucket_reports_no_cost_rather_than_a_cost_of_zero() {
    let s = plain(ten_calls).await;

    let (_, body) = get(&s.url("/api/stats?window=1d")).await;
    let buckets = body["per_bucket"].as_array().unwrap();
    let empty = buckets.iter().find(|b| b["calls"] == 0).unwrap();

    assert_eq!(empty["cost"], Value::Null);
    assert_eq!(empty["duration_avg"], Value::Null);
    assert_eq!(empty["latency_p50"], Value::Null);
    // Which bucket they land in depends on where in the hour the test runs; that they are
    // all somewhere on the axis does not.
    let charted: i64 = buckets.iter().map(|b| b["calls"].as_i64().unwrap()).sum();
    assert_eq!(charted, 10);
}

/// `sum()` over no priced call is NULL in SQL and stays NULL through the API.
#[tokio::test]
async fn a_call_with_no_cost_leaves_the_total_unpriced() {
    let s = plain(|db, org| {
        db.upsert_call(&Call {
            id: "unpriced".into(),
            org_id: org,
            created_at: Some(minutes_ago(5)),
            ..Call::default()
        })
        .unwrap();
    })
    .await;

    let (_, body) = get(&s.url("/api/stats")).await;

    assert_eq!(body["totals"]["calls"], 1);
    assert_eq!(body["totals"]["cost"], Value::Null);
    assert_eq!(body["totals"]["duration_avg"], Value::Null);
}

#[tokio::test]
async fn tool_failures_are_counted_by_name_and_only_when_they_failed() {
    let s = plain(|db, org| {
        db.upsert_call(&Call {
            id: "c-1".into(),
            org_id: org,
            created_at: Some(minutes_ago(5)),
            ..Call::default()
        })
        .unwrap();
        db.replace_tool_calls(
            org,
            "c-1",
            &[
                ToolCall {
                    name: Some("lookup".into()),
                    failed: Some(true),
                    ..ToolCall::default()
                },
                ToolCall {
                    name: Some("lookup".into()),
                    failed: Some(true),
                    ..ToolCall::default()
                },
                ToolCall {
                    name: Some("book".into()),
                    failed: Some(false),
                    ..ToolCall::default()
                },
            ],
        )
        .unwrap();
    })
    .await;

    let (_, body) = get(&s.url("/api/stats")).await;

    assert_eq!(body["tool_failures_by_name"]["lookup"], 2);
    assert_eq!(body["tool_failures_by_name"]["book"], Value::Null);
}

/// The cost stack has to add up to the cost bar above it, and tokens are counts, so they
/// sum. Both are what the cost and token charts are drawn from.
#[tokio::test]
async fn the_cost_breakdown_and_the_tokens_sum_across_the_selection() {
    let s = plain(|db, org| {
        for i in 0..2 {
            db.upsert_call(&Call {
                id: format!("c-{i}"),
                org_id: org,
                created_at: Some(minutes_ago(5)),
                cost: Some(0.30),
                cost_currency: Some("USD".into()),
                cost_stt: Some(0.01),
                cost_llm: Some(0.02),
                cost_tts: Some(0.03),
                cost_platform: Some(0.04),
                cost_transport: Some(0.05),
                cost_analysis: Some(0.15),
                llm_prompt_tokens: Some(1000),
                llm_completion_tokens: Some(200),
                llm_cached_tokens: Some(50),
                ..Call::default()
            })
            .unwrap();
        }
    })
    .await;

    let (_, body) = get(&s.url("/api/stats")).await;
    let t = &body["totals"];

    assert_eq!(t["prompt_tokens"], 2000);
    assert_eq!(t["completion_tokens"], 400);
    assert_eq!(t["cached_tokens"], 100);
    let part = |k: &str| t[k].as_f64().unwrap();
    let stack = part("cost_stt")
        + part("cost_llm")
        + part("cost_tts")
        + part("cost_platform")
        + part("cost_transport")
        + part("cost_analysis");
    assert!(
        (stack - t["cost"].as_f64().unwrap()).abs() < 1e-9,
        "the stack was {stack} against a cost of {}",
        t["cost"]
    );
}

/// A latency Vapi did not report is not a latency of zero. Averaging it in as one would
/// drag every component towards a number nothing measured, and the component charts would
/// read low for exactly the calls that went wrong.
#[tokio::test]
async fn a_latency_component_is_averaged_over_the_calls_that_reported_it() {
    let s = plain(|db, org| {
        db.upsert_call(&Call {
            id: "measured".into(),
            org_id: org,
            created_at: Some(minutes_ago(5)),
            lat_turn_avg_ms: Some(800.0),
            lat_model_avg_ms: Some(400.0),
            ..Call::default()
        })
        .unwrap();
        db.upsert_call(&Call {
            id: "silent".into(),
            org_id: org,
            created_at: Some(minutes_ago(5)),
            ..Call::default()
        })
        .unwrap();
    })
    .await;

    let (_, body) = get(&s.url("/api/stats")).await;
    let t = &body["totals"];

    assert_eq!(t["calls"], 2);
    assert_eq!(t["latency_avg"], 800.0, "one call reported 800, not two");
    assert_eq!(t["latency_model"], 400.0);
    // Nothing reported these at all, so there is no average to report.
    assert_eq!(t["latency_voice"], Value::Null);
    assert_eq!(t["latency_transcriber"], Value::Null);
    assert_eq!(t["latency_endpointing"], Value::Null);
}

/// Seed one call per structured blob, newest first, so every one of them lands in the
/// selection with a `created_at` the buckets can place.
async fn structured(blobs: &[&str]) -> Server {
    let owned: Vec<String> = blobs.iter().map(|b| (*b).to_string()).collect();
    plain(move |db, org| {
        for (i, blob) in owned.iter().enumerate() {
            db.upsert_call(&Call {
                id: format!("c-{i}"),
                org_id: org,
                created_at: Some(minutes_ago(i as i64 + 1)),
                structured: Some(blob.clone()),
                ..Call::default()
            })
            .unwrap();
        }
    })
    .await
}

/// The one field, found by name. The list is in name order, not count order.
fn field<'a>(body: &'a Value, key: &str) -> &'a Value {
    body["structured_fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["key"] == key)
        .unwrap_or_else(|| panic!("no structured field {key} in {body}"))
}

/// A structured key the assistant was asked for and left null is not a column to offer.
#[tokio::test]
async fn structured_keys_skip_the_ones_that_came_back_null() {
    let s = structured(&[
        r#"{"call_intent": "transfer_request", "part_number": null}"#,
        r#"{"call_intent": "price_check"}"#,
    ])
    .await;

    let (_, body) = get(&s.url("/api/stats")).await;

    assert_eq!(field(&body, "call_intent")["calls"], 2);
    assert!(
        body["structured_fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["key"] != "part_number"),
        "a key that came back null is not a key: {body}"
    );
}

/// The acceptance: five calls carrying `intent` give a chart of what they said.
#[tokio::test]
async fn a_text_key_is_counted_by_value() {
    let s = structured(&[
        r#"{"intent": "refund"}"#,
        r#"{"intent": "refund"}"#,
        r#"{"intent": "price_check"}"#,
        r#"{"intent": "refund"}"#,
        r#"{"intent": "transfer"}"#,
    ])
    .await;

    let (_, body) = get(&s.url("/api/stats")).await;
    let f = field(&body, "intent");

    assert_eq!(f["kind"], "text");
    assert_eq!(f["calls"], 5);
    assert_eq!(f["counts"]["refund"], 3);
    assert_eq!(f["counts"]["price_check"], 1);
    assert_eq!(f["counts"]["transfer"], 1);
    assert_eq!(f["tail"], Value::Null, "nothing was folded away");
}

/// A key of numbers is a series, not a set of one-call categories.
#[tokio::test]
async fn a_number_key_is_averaged_over_the_calls_that_carried_it() {
    let s = structured(&[
        r#"{"score": 4}"#,
        r#"{"score": 6}"#,
        // No `score` at all. It must not be averaged in as a zero.
        r#"{"intent": "refund"}"#,
    ])
    .await;

    let (_, body) = get(&s.url("/api/stats")).await;
    let f = field(&body, "score");

    assert_eq!(f["kind"], "number");
    assert_eq!(f["calls"], 2);
    assert_eq!(f["counts"], serde_json::json!({}), "a number is not a count");
    let buckets = f["per_bucket"].as_array().unwrap();
    assert_eq!(
        buckets.len(),
        body["per_bucket"].as_array().unwrap().len(),
        "a numeric key rides the same axis as everything else"
    );
    let averages: Vec<&Value> = buckets
        .iter()
        .map(|b| &b["avg"])
        .filter(|a| !a.is_null())
        .collect();
    assert_eq!(averages, vec![&Value::from(5.0)]);
}

/// One string among the numbers and the average would be over some of the calls, which is
/// not the average of anything. Counting them is still honest.
#[tokio::test]
async fn a_key_of_mixed_types_is_counted_rather_than_averaged() {
    let s = structured(&[r#"{"score": 4}"#, r#"{"score": "high"}"#]).await;

    let (_, body) = get(&s.url("/api/stats")).await;
    let f = field(&body, "score");

    assert_eq!(f["kind"], "text");
    assert_eq!(f["counts"]["4"], 1);
    assert_eq!(f["counts"]["high"], 1);
}

/// Values past the cap are summed, not dropped: the rows still add up to the calls.
#[tokio::test]
async fn a_key_with_more_values_than_the_chart_shows_folds_the_rest() {
    let blobs: Vec<String> = (0..15)
        .map(|i| format!(r#"{{"caller": "person-{i:02}"}}"#))
        .collect();
    let refs: Vec<&str> = blobs.iter().map(String::as_str).collect();
    let s = structured(&refs).await;

    let (_, body) = get(&s.url("/api/stats")).await;
    let f = field(&body, "caller");

    assert_eq!(f["calls"], 15);
    let shown = f["counts"].as_object().unwrap();
    assert_eq!(shown.len(), 10);
    assert_eq!(f["tail"]["values"], 5);
    assert_eq!(f["tail"]["calls"], 5);
    let drawn: i64 = shown.values().map(|v| v.as_i64().unwrap()).sum();
    assert_eq!(
        drawn + f["tail"]["calls"].as_i64().unwrap(),
        15,
        "the fold is the remainder, not the part that fitted"
    );
}

/// A key whose values are objects has no count and no average. It is still reported, so
/// the dashboard can say the data is there rather than pretend the key does not exist.
#[tokio::test]
async fn a_key_of_objects_is_reported_as_neither() {
    let s = structured(&[r#"{"items": [{"sku": "a"}]}"#]).await;

    let (_, body) = get(&s.url("/api/stats")).await;
    let f = field(&body, "items");

    assert_eq!(f["kind"], "other");
    assert_eq!(f["calls"], 1);
    assert_eq!(f["counts"], serde_json::json!({}));
    assert_eq!(f["per_bucket"], serde_json::json!([]));
}

#[tokio::test]
async fn a_call_carries_its_tool_rows_and_the_recording_url_but_no_audio() {
    let s = plain(|db, org| {
        db.upsert_call(&Call {
            id: "c-1".into(),
            org_id: org,
            created_at: Some(minutes_ago(5)),
            recording_url: Some("https://storage.vapi.ai/c-1.wav".into()),
            transcript: Some("AI: hello".into()),
            // What a row synced before S-110 holds: one provider's payload, trimmed.
            slim: Some(r#"{"artifact":{"messages":[{"role":"bot","message":"old shape"}]},"analysis":{}}"#.into()),
            ..Call::default()
        })
        .unwrap();
        db.replace_tool_calls(
            org,
            "c-1",
            &[ToolCall {
                name: Some("lookup".into()),
                seconds_from_start: Some(4.0),
                failed: Some(false),
                ..ToolCall::default()
            }],
        )
        .unwrap();
    })
    .await;

    let (status, body) = get(&s.url("/api/calls/c-1")).await;

    assert_eq!(status, 200);
    assert_eq!(body["recording_url"], "https://storage.vapi.ai/c-1.wav");
    assert_eq!(body["tool_call_rows"][0]["name"], "lookup");
    // The stored blob is never passed through. A row from before timelines were stored
    // gets one made from its own columns: what was said, then the tools.
    assert!(body.get("slim").is_none(), "the stored blob was served: {body}");
    assert!(!body.to_string().contains("old shape"));
    let roles: Vec<&str> =
        body["timeline"].as_array().unwrap().iter().map(|e| e["role"].as_str().unwrap()).collect();
    assert_eq!(roles, ["agent", "tool_call"]);
    assert_eq!(body["timeline"][0]["text"], "hello");
    assert_eq!(body["timeline"][0]["at_s"], Value::Null);
    assert_eq!(body["timeline"][1]["name"], "lookup");
    assert_eq!(body["timeline"][1]["at_s"], 4.0);
}

/// A row that holds a timeline is served that timeline, as it was stored — with the times
/// and the order the columns alone could not give.
#[tokio::test]
async fn a_stored_timeline_is_served_as_it_was_written() {
    use graphify::timeline::{self, Event, Role};
    let s = plain(|db, org| {
        db.upsert_call(&Call {
            id: "c-2".into(),
            org_id: org,
            created_at: Some(minutes_ago(5)),
            transcript: Some("AI: from the transcript column".into()),
            slim: Some(timeline::slim(vec![
                Event::said(Role::Agent, Some(0.5), "How can I help?"),
                Event {
                    at_s: Some(3.0),
                    role: Role::ToolCall,
                    text: Some("{}".into()),
                    name: Some("lookup".into()),
                    failed: None,
                },
                Event::said(Role::User, Some(6.25), "Never mind."),
            ])),
            ..Call::default()
        })
        .unwrap();
    })
    .await;

    let (status, body) = get(&s.url("/api/calls/c-2")).await;

    assert_eq!(status, 200);
    let t = body["timeline"].as_array().unwrap();
    let roles: Vec<&str> = t.iter().map(|e| e["role"].as_str().unwrap()).collect();
    assert_eq!(roles, ["agent", "tool_call", "user"]);
    assert_eq!(t[2]["at_s"], 6.25);
    assert_eq!(t[1]["failed"], Value::Null, "an outcome nobody reported became a value");
    assert!(!body["timeline"].to_string().contains("from the transcript column"));
}

#[tokio::test]
async fn a_missing_call_is_a_404() {
    let s = plain(ten_calls).await;

    let (status, body) = get(&s.url("/api/calls/nope")).await;

    assert_eq!(status, 404);
    assert!(body["error"].as_str().unwrap().contains("nope"));
}

#[tokio::test]
async fn assistants_list_for_the_org_and_leave_the_prompt_behind() {
    let s = plain(|db, org| {
        db.upsert_assistant(&graphify::db::Assistant {
            id: "a-1".into(),
            org_id: org,
            name: Some("Service Desk".into()),
            model: Some("gpt-4.1".into()),
            system_prompt: Some("You are a service-desk agent".into()),
            structured_schema: Some(r#"{"type":"object"}"#.into()),
            ..graphify::db::Assistant::default()
        })
        .unwrap();
    })
    .await;

    let res = reqwest::get(s.url("/api/assistants?org=1")).await.unwrap();
    let body = res.text().await.unwrap();

    assert!(
        !body.contains("service-desk agent"),
        "the picker must not carry every prompt: {body}"
    );
    let listed: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(listed[0]["name"], "Service Desk");
    assert_eq!(listed[0]["model"], "gpt-4.1");
    assert_eq!(listed[0]["structured_schema"]["type"], "object");
}

/// The other half of the rule above: the prompt is not in the picker, so there has to be
/// somewhere to go and read one. The wizard reads exactly the assistant it names.
#[tokio::test]
async fn one_assistants_prompt_is_readable_by_name() {
    let s = plain(with_prompt).await;

    let (status, body) = get(&s.url("/api/assistants/a-1/prompt?org=1")).await;

    assert_eq!(status, 200);
    assert_eq!(body["id"], "a-1");
    assert_eq!(body["system_prompt"], "You are a service-desk agent");
}

/// An assistant with no prompt at Vapi has no prompt here, and that is an answer. Reading
/// it as an empty string would send the model a heading with nothing under it.
#[tokio::test]
async fn an_assistant_without_a_prompt_answers_null_rather_than_empty() {
    let s = plain(|db, org| {
        db.upsert_assistant(&graphify::db::Assistant {
            id: "a-2".into(),
            org_id: org,
            ..graphify::db::Assistant::default()
        })
        .unwrap();
    })
    .await;

    let (status, body) = get(&s.url("/api/assistants/a-2/prompt?org=1")).await;

    assert_eq!(status, 200);
    assert!(body["system_prompt"].is_null(), "was: {body}");
}

/// The org is part of the lookup, not a filter applied to the answer. One client's
/// assistant id must never read another client's prompt.
#[tokio::test]
async fn a_prompt_is_not_readable_through_another_orgs_id() {
    let s = plain(|db, org| {
        with_prompt(db, org);
        db.create_org("other").unwrap();
    })
    .await;

    let (status, body) = get(&s.url("/api/assistants/a-1/prompt?org=2")).await;

    assert_eq!(status, 404);
    assert!(body["error"].as_str().unwrap().contains("a-1"));
}

fn with_prompt(db: &mut Db, org: i64) {
    db.upsert_assistant(&graphify::db::Assistant {
        id: "a-1".into(),
        org_id: org,
        name: Some("Service Desk".into()),
        system_prompt: Some("You are a service-desk agent".into()),
        ..graphify::db::Assistant::default()
    })
    .unwrap();
}

#[tokio::test]
async fn an_org_filter_that_matches_nothing_returns_nothing() {
    let s = plain(ten_calls).await;

    let (status, body) = get(&s.url("/api/calls?org=99")).await;

    assert_eq!(status, 200);
    assert!(body.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn a_window_without_a_unit_is_refused() {
    let s = plain(ten_calls).await;

    let (status, body) = get(&s.url("/api/stats?window=7")).await;

    assert_eq!(status, 400);
    assert!(body["error"].as_str().unwrap().contains("window"));
}

/// Bucket size follows the span asked for, not the spelling of the ask: an explicit
/// `since` two hours back is as hourly as `window=2h`.
#[tokio::test]
async fn a_short_since_gets_hourly_buckets_without_a_window() {
    let s = plain(ten_calls).await;
    let since = stamp(Utc::now() - TimeDelta::hours(2));

    let (_, body) = get(&s.url(&format!("/api/stats?since={since}"))).await;

    assert_eq!(body["bucket_size"], "1h");
    assert_eq!(body["totals"]["calls"], 10);
}

/// The retention settings are editable, and the response is the stored row.
#[tokio::test]
async fn retention_settings_are_saved_and_read_back() {
    let s = plain(|_, _| {}).await;
    let http = reqwest::Client::new();

    let saved = http
        .put(s.url("/api/orgs/1"))
        .json(&json!({ "keep_days": 7, "max_calls": 500 }))
        .send()
        .await
        .unwrap();
    assert_eq!(saved.status().as_u16(), 200);
    let body: Value = saved.json().await.unwrap();
    assert_eq!(body["keep_days"], 7);
    assert_eq!(body["max_calls"], 500);

    // Absent means no limit, and has to be storable — otherwise a cap could be set and
    // never lifted.
    let cleared = http
        .put(s.url("/api/orgs/1"))
        .json(&json!({ "keep_days": 14, "max_calls": null }))
        .send()
        .await
        .unwrap();
    let body: Value = cleared.json().await.unwrap();
    assert_eq!(body["max_calls"], Value::Null);

    let (_, listed) = get(&s.url("/api/orgs")).await;
    assert_eq!(listed[0]["keep_days"], 14);
}

/// D-5 is a cap. An org may keep less than fourteen days, never more, and the refusal
/// arrives while someone is looking at the form rather than at the next unattended sync.
#[tokio::test]
async fn a_keep_days_above_the_cap_is_refused() {
    let s = plain(|_, _| {}).await;
    let http = reqwest::Client::new();

    for bad in [json!({ "keep_days": 30 }), json!({ "keep_days": 0 })] {
        let res = http.put(s.url("/api/orgs/1")).json(&bad).send().await.unwrap();
        assert_eq!(res.status().as_u16(), 400, "accepted {bad}");
    }

    let missing = http
        .put(s.url("/api/orgs/77"))
        .json(&json!({ "keep_days": 7 }))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status().as_u16(), 404);
}

/// The router's own list of `/api` routes, read out of the source rather than written down
/// here. A list in this file would be the list `router` already keeps, kept twice — and
/// forgetting to put a route behind the gate and forgetting to add it to a test are not two
/// mistakes, they are one mistake made once. `tests/vapi.rs` reads a source file to hold a
/// Must-never in place for the same reason.
const SERVER_RS: &str = include_str!("../src/server.rs");

/// Every `(method, path)` the router declares under `/api`, with the login left out: it is
/// the one route a caller with no session has to be able to reach, and a gate in front of
/// it would lock everyone out for good. A path parameter becomes an ordinary segment — what
/// is being asked is which builder a route went into, and no handler is reached to care what
/// the segment says.
fn declared_api_routes() -> Vec<(String, String)> {
    let line = Regex::new(r#"(?m)^\s*\.route\("(/api[^"]*)",(.*)$"#).unwrap();
    let verb = Regex::new(r"\b(get|post|put|patch|delete)\(").unwrap();
    let param = Regex::new(r"\{[^}]+\}").unwrap();

    let mut routes = Vec::new();
    for route in line.captures_iter(SERVER_RS) {
        if &route[1] == "/api/login" {
            continue;
        }
        let path = param.replace_all(&route[1], "1").into_owned();
        for method in verb.captures_iter(&route[2]) {
            routes.push((method[1].to_uppercase(), path.clone()));
        }
    }
    routes
}

async fn ask(
    http: &reqwest::Client,
    s: &Server,
    verb: &str,
    path: &str,
    session: Option<&str>,
) -> u16 {
    // Said to be JSON, as everything the dashboard sends is: a write that does not say so
    // is refused before the session is looked at (S-181), and this test is about the
    // session.
    let mut req = http
        .request(Method::from_bytes(verb.as_bytes()).unwrap(), s.url(path))
        .header("content-type", "application/json");
    if let Some(cookie) = session {
        req = req.header("cookie", cookie);
    }
    req.send().await.unwrap().status().as_u16()
}

/// The session cookie a correct password hands out, ready to be sent back.
async fn sign_in(http: &reqwest::Client, s: &Server, password: &str) -> String {
    let res = http
        .post(s.url("/api/login"))
        .json(&json!({ "password": password }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200, "the password was refused");
    res.headers()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

/// `auth.rs` says every `/api/*` route but the login needs a session cookie, and the only
/// thing making that so is that each `.route(...)` was written into `guarded` rather than
/// into the router the login sits on — two builders in one function, one indent apart. This
/// is the thing that notices when a route goes into the wrong one.
///
/// The routes that would cost most are not the ones anybody thinks to test:
/// `PUT /api/orgs/1/secrets/1` stores a provider key, and `POST /api/ask` and
/// `POST /api/jobs/1/go` are the two clicks in this product that spend money.
///
/// No request here carries a body, so every write is turned away by its `Json` extractor
/// before the handler behind it runs. This walks the whole API surface and starts nothing.
#[tokio::test]
async fn every_api_route_is_behind_the_gate() {
    let s = serve_with(Some("hunter2"), None, ten_calls).await;
    let http = reqwest::Client::new();

    for (verb, path) in declared_api_routes() {
        let status = ask(&http, &s, &verb, &path, None).await;
        assert_eq!(status, 401, "{verb} {path} answered without a session");
    }
}

/// What the test above is worth rests entirely on the harvest, and a regex that matched
/// nothing would pass it perfectly. So the same list again, with a session, answering
/// anything but 401 — which says those 401s came from the gate and not from the routes
/// being absent — and a count and four names, which say the harvest read the router rather
/// than a comment about it. The four are not the coverage; the harvest is. They are here so
/// that a pattern which quietly stopped matching `post` or path parameters is a failure
/// rather than a shorter list nobody counted.
#[tokio::test]
async fn the_harvest_finds_the_router_and_a_session_opens_it() {
    let routes = declared_api_routes();

    assert!(
        routes.len() >= 26,
        "harvested {} routes, which is fewer than the router had when this was written",
        routes.len()
    );
    for wanted in [
        ("GET", "/api/stats"),
        ("POST", "/api/ask"),
        ("POST", "/api/jobs/1/go"),
        ("PUT", "/api/orgs/1/secrets/1"),
    ] {
        assert!(
            routes.iter().any(|(v, p)| (v.as_str(), p.as_str()) == wanted),
            "the harvest missed {wanted:?}"
        );
    }
    assert!(
        !routes.iter().any(|(_, p)| p == "/api/login"),
        "the login was harvested, and a gate in front of it locks everyone out for good"
    );

    // `secrets.status` reads the environment for a key that may be set there rather than
    // stored, and the suite shares one.
    let _env = env_lock().await;
    clear_env();
    let s = serve_with(Some("hunter2"), None, ten_calls).await;
    let http = reqwest::Client::new();
    let session = sign_in(&http, &s, "hunter2").await;

    for (verb, path) in routes {
        let status = ask(&http, &s, &verb, &path, Some(&session)).await;
        assert_ne!(status, 401, "{verb} {path} refused a session the gate had issued");
    }
}

// ---------------------------------------------------------------------------------------
// S-50: the time axis. `since` and `until` were the only filter values that reached SQL
// without being parsed, and the axis they built had no ceiling.
// ---------------------------------------------------------------------------------------

/// `?since=not-a-date` used to answer 200 with `"calls": 0` — the string went into
/// `created_at >= ?`, where `'n'` sorts above `'2'`, so every row was excluded and the
/// analyst was told they had no calls. A filter that is not understood is a 400, the same
/// as `window=7` and the same as a filter key nobody recognises.
#[tokio::test]
async fn a_since_that_is_not_an_instant_is_refused() {
    let s = plain(ten_calls).await;

    let (status, body) = get(&s.url("/api/stats?since=not-a-date")).await;

    assert_eq!(status, 400);
    let why = body["error"].as_str().unwrap();
    assert!(why.contains("not-a-date"), "the refusal names the value: {why}");
}

/// The other half. `?until=banana` answered 200 with every call in it: `'b'` sorts above
/// `'2'`, so `created_at < ?` excluded nothing and the upper bound the caller asked for was
/// silently not applied.
#[tokio::test]
async fn an_until_that_is_not_an_instant_is_refused() {
    let s = plain(ten_calls).await;

    let (status, body) = get(&s.url("/api/stats?until=banana")).await;

    assert_eq!(status, 400);
    assert!(body["error"].as_str().unwrap().contains("banana"));
}

/// The bucket size came from the window and the axis came from `until`, so this request
/// meant "the last hour" to one and "fifty years" to the other, and was answered — 200,
/// after building 438,002 hourly buckets in 13.4 seconds at two gigabytes resident. The
/// refusal has to arrive without any of that being built, so the count in its message is
/// arithmetic on two instants and not a length.
#[tokio::test]
async fn a_range_wider_than_a_chart_is_refused_before_it_is_built() {
    let s = plain(ten_calls).await;
    let until = stamp(Utc::now() + TimeDelta::days(365 * 50));

    let (status, body) = get(&s.url(&format!("/api/stats?window=1h&until={until}"))).await;

    assert_eq!(status, 400);
    let why = body["error"].as_str().unwrap();
    assert!(why.contains("438"), "the refusal says how wide the range was: {why}");
    assert!(why.contains("5000"), "and what the ceiling is: {why}");
}

/// Daily buckets are not a way around it. `since=1990&until=2400` needs no window at all
/// and used to answer 200 with 149,750 of them.
#[tokio::test]
async fn a_wide_range_of_daily_buckets_is_refused_too() {
    let s = plain(ten_calls).await;

    let (status, body) = get(
        &s.url("/api/stats?since=1990-01-01T00:00:00Z&until=2400-01-01T00:00:00Z"),
    )
    .await;

    assert_eq!(status, 400);
    assert!(body["error"].as_str().unwrap().contains("daily"));
}

/// A range a chart can hold is still answered, and answered the same way it always was.
#[tokio::test]
async fn a_range_that_fits_is_still_drawn() {
    let s = plain(ten_calls).await;
    let until = stamp(Utc::now() + TimeDelta::hours(1));

    let (status, body) = get(&s.url(&format!("/api/stats?window=1h&until={until}"))).await;

    assert_eq!(status, 200);
    assert_eq!(body["bucket_size"], "1h");
    assert_eq!(body["totals"]["calls"], 10);
}

/// A call dated after the range is in the same position as a call with no date at all: it
/// counts, and it is not anywhere in particular. The axis used to be stretched to reach it,
/// so one call with a `createdAt` in the future — which `keep_days` never purges, because
/// it is not old — pulled every chart out to that instant.
#[tokio::test]
async fn a_call_dated_after_the_range_counts_without_a_bucket() {
    let s = plain(|db, org| {
        ten_calls(db, org);
        db.upsert_call(&Call {
            id: "call-from-the-future".into(),
            org_id: org,
            created_at: Some(stamp(Utc::now() + TimeDelta::days(400))),
            cost: Some(0.10),
            ..Call::default()
        })
        .unwrap();
    })
    .await;

    let (status, body) = get(&s.url("/api/stats?window=1d")).await;

    assert_eq!(status, 200);
    assert_eq!(body["totals"]["calls"], 11, "it counts");
    let buckets = body["per_bucket"].as_array().unwrap();
    assert_eq!(buckets.len(), 25, "and the axis is still the day that was asked for");
    let charted: i64 = buckets.iter().map(|b| b["calls"].as_i64().unwrap()).sum();
    assert_eq!(charted, 10, "but it is on no bucket");
}

/// The ceiling belongs to the chart, not to the filter. `/api/calls` shares the same parser
/// and builds no axis at all, so a range too wide to draw is still a fine question to ask of
/// the call list — and answering it costs one bounded query, not four hundred thousand
/// buckets.
#[tokio::test]
async fn a_wide_range_is_still_a_fine_question_for_the_call_list() {
    let s = plain(ten_calls).await;

    let (status, body) = get(
        &s.url("/api/calls?since=1990-01-01T00:00:00Z&until=2400-01-01T00:00:00Z"),
    )
    .await;

    assert_eq!(status, 200);
    assert_eq!(body.as_array().unwrap().len(), 10);
}

/// The ceiling has to hold where the request named only one end, and the data supplied the
/// other — the case the filter cannot measure, because at filter time there is no data. It
/// is caught inside `bucketed`, and it is still the caller's mistake, so it still reads as a
/// 400 rather than as the engine failing to read its own database.
///
/// The width it names is the one the rows imply, worked out here from the rows as they were
/// stored (S-111). It used to be the literal `18251` — fifty years of days and one — which
/// is the answer only while the oldest row and "now" fall on the same UTC day: `ten_calls`
/// stamps its rows up to nine minutes back, so for nine minutes after every midnight the
/// program said `18252`, correctly, and the test said it was wrong.
#[tokio::test]
async fn a_range_left_open_at_one_end_is_refused_by_the_backstop() {
    let s = plain(ten_calls).await;
    let until = Utc::now() + TimeDelta::days(365 * 50);

    let (status, body) = get(&s.url(&format!("/api/stats?until={}", stamp(until)))).await;

    assert_eq!(status, 400, "not a 500: nothing about the engine failed");
    let why = body["error"].as_str().unwrap();
    let days = days_spanned(&s, until).await;
    assert!(
        (18251..=18252).contains(&days),
        "fifty years, and one more day only when the rows straddle midnight: {days}"
    );
    assert!(
        why.contains(&format!("is {days} daily buckets wide")),
        "measured, not counted: {why}"
    );
}

/// The same refusal with the rows deliberately on both sides of a UTC midnight, so the case
/// that was red for nine minutes a day is exercised on every run and not only on the runs
/// that happen to start just after 00:00. One call a minute before the last midnight, one
/// now: the axis starts a day earlier than "today" and the number has to say so.
#[tokio::test]
async fn the_backstop_measures_from_the_oldest_row_across_a_midnight() {
    let today = Utc::now().date_naive().and_hms_opt(0, 0, 0).unwrap().and_utc();
    let s = plain(move |db, org| {
        for (id, at) in [("yesterday", today - TimeDelta::minutes(1)), ("today", Utc::now())] {
            db.upsert_call(&Call {
                id: id.into(),
                org_id: org,
                created_at: Some(stamp(at)),
                ..Call::default()
            })
            .unwrap();
        }
    })
    .await;
    let until = today + TimeDelta::days(365 * 50);

    let (status, body) = get(&s.url(&format!("/api/stats?until={}", stamp(until)))).await;

    assert_eq!(status, 400);
    let why = body["error"].as_str().unwrap();
    assert_eq!(days_spanned(&s, until).await, 18252, "yesterday is one more day");
    assert!(why.contains("is 18252 daily buckets wide"), "{why}");
}

/// How many UTC days lie between the oldest stored call and `until`, both ends included:
/// what a daily axis over this server's rows has to be, read from the rows themselves
/// rather than from the clock the test happens to be running under.
async fn days_spanned(s: &Server, until: DateTime<Utc>) -> i64 {
    let (_, calls) = get(&s.url("/api/calls")).await;
    let oldest = calls
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["created_at"].as_str().unwrap())
        .min()
        .unwrap()
        .parse::<DateTime<Utc>>()
        .unwrap();
    (until.date_naive() - oldest.date_naive()).num_days() + 1
}

/// The SQL compares these as text, which is chronological only while both sides are
/// written the same way. Half an hour back, spelled in +05:30, sorts above every stored
/// stamp as text and would have excluded all ten calls; as the instant it names it excludes
/// none of them.
#[tokio::test]
async fn an_instant_with_an_offset_filters_as_the_instant_it_names() {
    let s = plain(ten_calls).await;
    let offset = FixedOffset::east_opt(5 * 3600 + 1800).unwrap();
    let since = (Utc::now() - TimeDelta::minutes(30))
        .with_timezone(&offset)
        .to_rfc3339();
    assert!(since.ends_with("+05:30"), "the test is about the offset: {since}");

    let (status, body) = get(&s.url(&format!("/api/stats?since={}", urlencode(&since)))).await;

    assert_eq!(status, 200);
    assert_eq!(body["totals"]["calls"], 10);
}

/// `+` is a space in a query string, so an offset has to be escaped to survive the trip.
fn urlencode(v: &str) -> String {
    v.replace('+', "%2B").replace(':', "%3A")
}

// --- "test connection" goes through the seam (S-109) -------------------------------------

/// The route asks the org's source and no particular provider. An org on a provider this
/// build does not know has no source to ask, and is told so — it is not handed the first
/// provider's check with whatever key the environment holds.
#[tokio::test]
async fn testing_an_org_whose_provider_nobody_knows_asks_no_one() {
    let _guard = env_lock().await;
    clear_env();
    let somewhere = MockServer::start().await;
    Mock::given(wiremock::matchers::any())
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&somewhere)
        .await;
    let s = serve_with(None, Some(somewhere.uri()), |db, _| {
        db.create_org_as("pigeons", "carrier-pigeon").unwrap();
    })
    .await;
    std::env::set_var("VAPI_API_KEY", "sk-from-the-environment-0003");

    let (status, body) = post_empty(&reqwest::Client::new(), &s.url("/api/orgs/2/test")).await;
    clear_env();

    assert_eq!(status, 400, "{body}");
    assert!(somewhere.received_requests().await.unwrap().is_empty(), "something was asked");
}

/// The whole of what the route sends to a provider, seen from the provider's side: one
/// GET. Nothing that is billed, nothing with a body, nothing to a model (S-74 #7).
#[tokio::test]
async fn the_key_test_sends_one_read_and_nothing_else() {
    let _guard = env_lock().await;
    clear_env();
    let provider = MockServer::start().await;
    Mock::given(wiremock::matchers::any())
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{ "id": "a-1" }])))
        .mount(&provider)
        .await;
    let s = serve_with(None, Some(provider.uri()), |_, _| {}).await;
    let http = reqwest::Client::new();
    http.put(s.url("/api/orgs/1/secrets/vapi"))
        .json(&json!({ "value": "sk-good-key-0004" }))
        .send()
        .await
        .unwrap();

    let (status, body) = post_empty(&http, &s.url("/api/orgs/1/test")).await;

    assert_eq!((status, &body["ok"], &body["assistants"]), (200, &json!(true), &json!(1)));
    let sent = provider.received_requests().await.unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].method.to_string(), "GET");
    assert!(sent[0].body.is_empty());
    assert!(!body.to_string().contains("sk-good-key"), "the key came back: {body}");
}
