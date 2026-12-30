//! The HTTP API. The routes over the local database, plus a login when a password is
//! configured, plus the dashboard itself on everything left over. Everything here is
//! read-only against a provider and write-only against SQLite: the only outbound request the
//! whole file can make is the connectivity test, and that one is a `GET`.
//!
//! The pattern routes start a brain subprocess and read its row back; the spawning itself
//! is `jobs`'.
//!
//! Bound to loopback unless told otherwise. A dashboard that reaches a provider's key is not
//! something to put on `0.0.0.0` because a default said so.

use crate::ask;
use crate::auth::{self, Auth};
use crate::compare;
use crate::copy;
use crate::csv;
use crate::db::{Db, Org};
use crate::import;
use crate::jobs::{self, Jobs, Kind};
use crate::notices::Notices;
use crate::origin::{self, Hosts};
use crate::queries::{self, Filters};
use crate::rules;
use crate::secrets::{self, Secrets};
use crate::sources;
use crate::ui;
use crate::sync;
use anyhow::Result;
use axum::extract::rejection::JsonRejection;
use axum::extract::{DefaultBodyLimit, Path, RawQuery, Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard};

/// Loopback, always, unless `GRAPHIFY_BIND` says otherwise.
pub const DEFAULT_BIND: &str = "127.0.0.1:3737";

/// Everything a handler needs. `Db` holds a `rusqlite::Connection`, which is not `Sync`,
/// so it lives behind a mutex; the critical sections are single statements and the one
/// handler that waits on the network takes what it needs and lets go first.
#[derive(Clone)]
pub struct App {
    db: Arc<Mutex<Db>>,
    secrets: Arc<Secrets>,
    auth: Arc<Auth>,
    /// Where a source is opened instead of its own address. `None` everywhere but in the
    /// tests, which aim the connectivity test at a mock.
    source_base: Option<String>,
    /// The brain jobs that are parked on their go. Shared, because the thread holding a
    /// child and the handler that wakes it are on opposite sides of the process.
    jobs: Arc<Jobs>,
    /// What has gone wrong that nobody would otherwise see. Held here rather than in the
    /// database because both things that push to it are the database refusing a write.
    notices: Arc<Notices>,
    /// The brain binary to spawn. Read from the environment once here rather than at each
    /// spawn, so a test can point one server at a fake without touching the environment
    /// every other test in the process is also reading.
    brain: String,
    /// The hosts a request may be addressed to (S-181). Loopback until `serve` reads the
    /// bind address and `GRAPHIFY_ALLOWED_HOSTS`: an `App` nobody configured answers to
    /// nothing but this machine's own names for itself.
    hosts: Arc<Hosts>,
    /// The turn to have a file read (S-184): one upload is read, checked and written at a
    /// time, and the route answers 429 to one that arrives meanwhile.
    uploads: Arc<tokio::sync::Semaphore>,
}

/// Close out whatever the last process left live, and hand back what the operator has to
/// be told if it could not be done.
///
/// Returns the sentence rather than a `Result` because the sentence is the part worth
/// proving. That SQLite can refuse a statement is not in doubt; what matters is that the
/// person running this finds out the queue has been disabled, and finds it out in words
/// that say so rather than in a rusqlite error about a statement they did not write.
///
/// The closing itself is `jobs::abandon`, which is where the statuses and the money live.
/// Since S-64 that is a booking and not a relabel: a run the last process died on had
/// usually spent something, and this is the only chance anything has to write it down.
///
/// Nothing here is scrubbed and nothing needs to be, on S-37's rule: this error comes from
/// SQLite about the engine's own statement, and carries no key, no brain output and no
/// operator text.
pub fn sweep_abandoned(db: &Db) -> Option<String> {
    match jobs::abandon(db, &crate::now()) {
        Ok(_) => None,
        Err(e) => Some(format!(
            "could not clear the jobs left behind by the last run: {e:#}. They still count \
             against the limit of {}, so new jobs may be refused until this database is \
             writable and graphify is started again.",
            jobs::MAX_LIVE
        )),
    }
}

impl App {
    pub fn new(db: Db, secrets: Secrets, auth: Auth) -> Self {
        // Whatever was running or waiting belonged to a process that is gone. Its children
        // went with it, near enough — they hold the pipes it held, and a child that writes
        // to a closed one does not last long — but the money is the part that does not take
        // care of itself, and since S-64 that is what this is mostly for. Left alone, four
        // abandoned `waiting` rows would also count against the live cap for ever and no job
        // would ever start again: `live_jobs` counts rows and not children, and the next
        // boot runs this same sweep against the same database, so a failure here does not
        // heal on a restart.
        //
        // Said and not obeyed: serving is still right, because what is lost is the job
        // queue and not the product — charts, sync, patterns and settings read other
        // tables and are unharmed — and refusing to boot would turn one feature's outage
        // into all of them on the evidence of one refused statement. The rows it could not
        // touch stay readable through the API, which is the one thing that keeps this
        // honest rather than merely quiet.
        //
        // Both channels, and neither is redundant: stderr is where an operator running this
        // in a terminal is already looking, and the board is the only one that reaches the
        // person who has a browser open and no terminal at all.
        let notices = Arc::new(Notices::new());
        if let Some(said) = sweep_abandoned(&db) {
            eprintln!("{said}");
            notices.push(said);
        }
        App {
            db: Arc::new(Mutex::new(db)),
            secrets: Arc::new(secrets),
            auth: Arc::new(auth),
            source_base: None,
            jobs: Arc::new(Jobs::new()),
            notices,
            brain: jobs::binary_from_env(),
            hosts: Arc::new(Hosts::loopback()),
            uploads: Arc::new(tokio::sync::Semaphore::new(1)),
        }
    }

    /// Which hosts a request may be addressed to. `serve` sets this from the address it
    /// binds and the environment; a test sets it to stand in for either.
    pub fn answering_to(mut self, hosts: Hosts) -> Self {
        self.hosts = Arc::new(hosts);
        self
    }

    /// Whether the import route is reading or writing a file right now (S-184). Nothing
    /// in the product asks; the tests do, to know when a second file will be turned away.
    pub fn importing(&self) -> bool {
        self.uploads.available_permits() == 0
    }

    pub fn with_brain(mut self, binary: impl Into<String>) -> Self {
        self.brain = binary.into();
        self
    }

    /// How long a job parked on its go waits before it is killed unspent. Only the tests
    /// set this; everything else takes the half-hour `jobs` chose.
    pub fn with_go_wait(mut self, wait: std::time::Duration) -> Self {
        self.jobs = Arc::new(Jobs::waiting_for(wait));
        self
    }

    /// Both of a job's clocks at once: how long it may sit at its price, and how long it
    /// may say nothing. Only the tests set these; everything else takes what `jobs` chose.
    pub fn with_job_clocks(
        mut self,
        wait: std::time::Duration,
        limit: std::time::Duration,
    ) -> Self {
        self.jobs = Arc::new(Jobs::bounded_by(wait, limit));
        self
    }

    pub fn with_source_base(mut self, base: impl Into<String>) -> Self {
        self.source_base = Some(base.into());
        self
    }

    /// The two places a job's ending goes. Handed out as one because `jobs` takes them as
    /// one, for the reason written there.
    fn records(&self) -> jobs::Records<'_> {
        jobs::Records {
            db: &self.db,
            notices: &self.notices,
        }
    }

    /// A poisoned lock means some other handler panicked mid-statement. The database is
    /// still consistent — SQLite saw either a whole statement or none of it — so recover
    /// rather than poison every later request too.
    fn db(&self) -> MutexGuard<'_, Db> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub fn bind_addr() -> String {
    std::env::var("GRAPHIFY_BIND")
        .ok()
        .filter(|b| !b.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_BIND.to_string())
}

/// Serve until the process is stopped, printing the address actually bound.
pub async fn serve(app: App, addr: &str, open: bool) -> Result<()> {
    // Before the port is taken: a list of hosts that cannot be read is a reason not to
    // start, and it should not cost a bind to find out.
    let app = app.answering_to(Hosts::from_env(addr)?);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let bound = listener.local_addr()?;
    // Asked of the address the system gave, not of the setting: `GRAPHIFY_BIND` may be a
    // name. The port is held for this moment and nothing on it is answered (S-187).
    if let Some(why) = origin::exposed(bound.ip(), app.auth.required()) {
        return Err(anyhow::anyhow!(why));
    }
    let url = format!("http://{bound}");
    println!("graphify listening on {url}");
    // After the bind, so the tab that opens finds something listening.
    if open {
        open_browser(&url);
    }
    axum::serve(listener, router(app)).await?;
    Ok(())
}

/// Best effort, and deliberately so: a container or a headless box has no browser to open,
/// and that is not a reason to refuse to serve. The address went to stdout either way.
fn open_browser(url: &str) {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "explorer"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(opener).arg(url).spawn();
}

pub fn router(app: App) -> Router {
    // The gate goes on this router and not on the login, which is the one route a caller
    // with no session has to be able to reach.
    let guarded = Router::new()
        .route("/api/orgs", get(list_orgs).post(create_org))
        .route("/api/sources", get(list_sources))
        .route("/api/orgs/{id}", put(set_limits))
        .route("/api/orgs/{id}/secrets", get(list_secrets))
        .route("/api/orgs/{id}/secrets/{name}", put(set_secret))
        .route("/api/orgs/{id}/test", post(test_key))
        // Our own server taking a POST is not an outbound request. The body limit is this
        // route's alone: every other route keeps the framework's smaller default.
        .route(
            "/api/orgs/{id}/import",
            post(import_file).layer(DefaultBodyLimit::max(MAX_UPLOAD_BODY)),
        )
        .route("/api/secrets", get(list_global_secrets))
        .route("/api/secrets/{name}", put(set_global_secret))
        .route("/api/assistants", get(list_assistants))
        .route("/api/assistants/{id}/prompt", get(get_assistant_prompt))
        .route("/api/calls", get(list_calls))
        .route("/api/calls/{id}", get(get_call))
        .route("/api/stats", get(get_stats))
        .route("/api/compare", get(get_compare))
        .route("/api/dashboard", get(get_dashboard).put(put_dashboard))
        // The four brain functions get a route each rather than one route over a captured
        // name: which functions the API can start is a decision, and a list of four is the
        // place to read it.
        .route("/api/patterns/plan", post(start_plan))
        .route("/api/patterns/clarify", post(start_clarify))
        .route("/api/patterns/label", post(start_label))
        .route("/api/patterns/synthesize", post(start_synthesize))
        // The ask box is two routes because of one rule: a price somebody walks away from
        // must leave nothing behind. `quote` starts no process and writes no row, so
        // cancelling costs a round trip; `ask` is the click, and by then the figure has
        // already been agreed.
        .route("/api/ask/quote", post(quote_ask))
        .route("/api/ask", post(start_ask))
        .route("/api/patterns", get(list_patterns))
        .route("/api/patterns/{id}", put(update_pattern))
        .route("/api/patterns/{id}/apply", post(apply_pattern))
        // S-152. `copy` is free. `check` starts a labelling job, which parks on its price
        // like any other and is answered through `/api/jobs/{id}/go`; `agreement` writes
        // down what a finished one measured, and is free again.
        .route("/api/patterns/{id}/copy", post(copy_pattern))
        .route("/api/patterns/{id}/check", post(check_pattern))
        .route("/api/patterns/{id}/agreement", post(record_agreement))
        // Not a job route, though both of the things that push to it are job failures:
        // this is the whole product's "something went wrong where you could not see it",
        // and the banner that reads it is on every screen.
        .route("/api/notices", get(list_notices))
        .route("/api/jobs/{id}", get(get_job))
        .route("/api/jobs/{id}/go", post(go_job))
        .route("/api/jobs/{id}/stop", post(stop_job))
        .layer(middleware::from_fn_with_state(app.clone(), gate));

    Router::new()
        .route("/api/login", post(login))
        .merge(guarded)
        // Outside the gate: the login form has to render before there is a session.
        .fallback(ui::handler)
        // Around everything, the login and the dashboard's own files included (S-181):
        // whether a request is this dashboard's own is asked before anything else is.
        .layer(middleware::from_fn_with_state(app.clone(), own_requests_only))
        .with_state(app)
}

/// S-181. Every request, before the session check and before any handler: addressed to a
/// host this server answers to, and — if it can change anything — sent from the
/// dashboard's own origin as JSON. The rules and their reasons are `origin`'s.
async fn own_requests_only(
    State(app): State<App>,
    req: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let target = req.uri().authority().map(|a| a.as_str());
    origin::check(&app.hosts, req.method(), target, req.headers())
        .map_err(|refused| ApiError::new(refused.status, refused.message))?;
    Ok(next.run(req).await)
}

async fn gate(State(app): State<App>, req: Request, next: Next) -> Result<Response, ApiError> {
    let cookie = req
        .headers()
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    if !app.auth.allows(cookie.as_deref()) {
        return Err(ApiError::new(StatusCode::UNAUTHORIZED, "not signed in"));
    }
    Ok(next.run(req).await)
}

#[derive(Deserialize)]
struct LoginBody {
    password: String,
}

async fn login(State(app): State<App>, Json(body): Json<LoginBody>) -> Result<Response, ApiError> {
    if !app.auth.required() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "no password is configured, so there is nothing to sign in to",
        ));
    }
    let Some(token) = app.auth.login(&body.password) else {
        // One message for a wrong password, whatever was wrong with it.
        return Err(ApiError::new(StatusCode::UNAUTHORIZED, "wrong password"));
    };
    Ok((
        [(header::SET_COOKIE, auth::set_cookie(&token))],
        Json(json!({ "ok": true })),
    )
        .into_response())
}

/// What has gone wrong that stderr alone would have kept from the person at the browser.
///
/// `dropped` is not decoration. The board is bounded, and a database refusing every write
/// fails every close, so a response that showed twenty notices and said nothing about the
/// twenty-first would be doing the small quiet lie this whole run of steps has been about.
async fn list_notices(State(app): State<App>) -> Result<Response, ApiError> {
    let (notices, dropped) = app.notices.all();
    Ok(Json(json!({ "notices": notices, "dropped": dropped })).into_response())
}

/// Every org, each saying which source it is on (S-140). A row from before the column
/// meant anything holds NULL there; what goes out is what that NULL means, so no reader
/// of this list has to know the rule.
async fn list_orgs(State(app): State<App>) -> Result<Response, ApiError> {
    let mut orgs = app.db().list_orgs()?;
    for org in &mut orgs {
        org.provider = Some(sources::provider_of(org).to_string());
    }
    Ok(Json(orgs).into_response())
}

#[derive(Deserialize)]
struct NewOrg {
    name: String,
    /// Where this org's calls come from. Absent means the first provider there was, which
    /// is what the column's default has always said and what every client that predates
    /// the field sends.
    provider: Option<String>,
}

/// The providers this build can read, and the secrets an org on each one holds. What the
/// settings screen builds its picker and its key fields from, so neither is a list kept in
/// the browser.
async fn list_sources() -> Response {
    Json(sources::KINDS).into_response()
}

async fn create_org(
    State(app): State<App>,
    Json(body): Json<NewOrg>,
) -> Result<Response, ApiError> {
    let name = body.name.trim().to_string();
    if name.is_empty() {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "an org needs a name"));
    }
    let db = app.db();
    // Checked rather than caught: a UNIQUE violation surfacing as a 500 would tell the
    // person typing the name nothing about what to do next.
    if db.org_by_name(&name)?.is_some() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            format!("an org named {name} already exists"),
        ));
    }
    // Said once, at creation, and never again: there is no route that changes it. An org's
    // calls, its catalog and its key are all in one provider's shape.
    let provider = body.provider.as_deref().map_or(sources::PROVIDERS[0], str::trim);
    if !sources::PROVIDERS.contains(&provider) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            format!(
                "unknown provider {provider}; this build knows {}",
                sources::PROVIDERS.join(", ")
            ),
        ));
    }
    let id = db.create_org_as(&name, provider)?;
    // The stored row, not an echo of the request: the caller gets the retention defaults
    // it did not send, and the settings screen gets the same shape `/api/orgs` returns.
    Ok((StatusCode::CREATED, Json(db.org_by_id(id)?)).into_response())
}

// --- import in the browser (S-131) ------------------------------------------------------

/// The largest file an upload may carry, in bytes of its text. A bigger one goes through
/// `graphify import`, which reads it from where it already is.
pub const MAX_UPLOAD_BYTES: usize = 8 * 1024 * 1024;

/// The longest message an API error carries, in characters (S-184). The refusals that
/// quote a value shorten it themselves ([`crate::shown`]); this is for the ones nobody
/// listed — a parser that repeats what it could not read — so that no answer is as long
/// as the request that caused it. A longer message keeps its beginning and its end,
/// which is where a parser says what it was reading and what it wanted instead.
pub const MAX_ERROR: usize = 2_000;

/// The largest map a CSV upload may carry. A map is a few lines of JSON.
const MAX_MAP_BYTES: usize = 64 * 1024;

/// What the route will read off the wire before it gives up: the file, twice over for
/// what JSON escaping can add to it, and the map. Past this the body is not read at all.
const MAX_UPLOAD_BODY: usize = 2 * MAX_UPLOAD_BYTES + 2 * MAX_MAP_BYTES + 4096;

/// A file of calls, as the browser sends it: the file's text, and what it is. Nothing
/// else — in particular no path, because nothing here reads or writes a file.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Upload {
    /// `json` (a JSON array or JSON Lines of call records) or `csv` (with `map`).
    format: String,
    file: String,
    /// The CSV's map, as text. Required with `csv`, refused with `json`.
    map: Option<String>,
    /// Check the file and say what would happen; write nothing.
    #[serde(default)]
    dry_run: bool,
}

fn too_big() -> ApiError {
    ApiError::new(
        StatusCode::PAYLOAD_TOO_LARGE,
        format!(
            "an upload is at most {} MiB; import a bigger file with `graphify import`",
            MAX_UPLOAD_BYTES / (1024 * 1024)
        ),
    )
}

/// The file was wrong, or the org cannot take one: the import's own sentence, whole.
fn refused(e: anyhow::Error) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, format!("{e:#}"))
}

/// `graphify import`, reached from the Settings page. The same three steps the command
/// runs — `import::target`, `import::check`, `import::land` — so the strictness, the
/// all-or-nothing, the retention and the words that come back are the command's, not a
/// copy of them.
///
/// What the route adds is where the database is held. Reading and checking a file is the
/// slow part and touches no row, so it runs with the lock released and off the request
/// threads; the lock is taken once before it, to ask which org this is, and once after,
/// to write.
///
/// The upload is text in this request's memory and nothing else. It is never a file: not
/// under the database's directory, not in a temporary one.
async fn import_file(
    State(app): State<App>,
    Path(id): Path<i64>,
    body: Result<Json<Upload>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(upload) = body.map_err(|e| {
        if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
            too_big()
        } else {
            ApiError::new(e.status(), e.body_text())
        }
    })?;
    if upload.file.len() > MAX_UPLOAD_BYTES {
        return Err(too_big());
    }
    if upload.map.as_ref().is_some_and(|m| m.len() > MAX_MAP_BYTES) {
        return Err(ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("a map is at most {} KiB", MAX_MAP_BYTES / 1024),
        ));
    }
    let csv_map = match (upload.format.as_str(), upload.map) {
        ("json", None) => None,
        ("csv", Some(map)) => Some(map),
        ("json", Some(_)) => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "a map goes with a CSV; a file of call records takes none",
            ))
        }
        ("csv", None) => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "a CSV needs a map saying which column is which record key",
            ))
        }
        (other, _) => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                format!("unknown format {other}; send json or csv"),
            ))
        }
    };

    let name = {
        let db = app.db();
        let org = known_org(&db, id)?;
        import::target(&db, &org.name, false).map_err(refused)?;
        org.name
    };

    // One file at a time (S-184). Reading a file is what an upload costs — its records
    // are in memory from here until they are written or refused — so a second one is
    // turned away rather than read beside the first, and is not queued: a queue of files
    // is the memory this is here to bound. The limits in bytes above are on one file;
    // this is what makes them limits on the server.
    let Ok(turn) = app.uploads.clone().try_acquire_owned() else {
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "another file is being imported; one is read at a time, so send this one again \
             when that has finished",
        ));
    };

    // No lock from here until the file has been read and every record checked.
    let file = upload.file;
    let read = tokio::task::spawn_blocking(move || {
        let checked = (|| -> Result<_> {
            let (values, unmapped) = match csv_map {
                None => (import::parse_at_most(&file, import::MAX_RECORDS)?, Vec::new()),
                Some(map) => {
                    csv::records_at_most(&file, &csv::mapping(&map)?, import::MAX_RECORDS)?
                }
            };
            Ok((import::check(&values)?, unmapped))
        })();
        // The turn goes in and comes back out with the answer. A caller that hangs up
        // while this runs drops the request and not this: the turn is held until the
        // reading has really stopped, and then until the request that has it ends.
        (turn, checked)
    })
    .await
    .map_err(|e| anyhow::anyhow!("the import stopped before it finished: {e}"))?;
    let (_turn, checked) = read;
    let (records, unmapped) = checked.map_err(refused)?;

    if upload.dry_run {
        let preview = import::preview(&app.db(), &name, &records).map_err(refused)?;
        return Ok(Json(json!({
            "dry_run": true,
            "report": preview.to_string(),
            "records": preview.records,
            "new": preview.new,
            "replacing": preview.replacing,
            "past_retention": preview.past_retention,
        }))
        .into_response());
    }

    let report = import::land(&mut app.db(), &name, records, false)?;
    let (imported, total, purged) = (report.imported, report.total, report.purged);
    let purged_unreadable = report.purged_unreadable;
    // The text is the command's own: a CSV's adds the columns its map left out.
    let text = csv::Report { import: report, unmapped }.to_string();
    Ok(Json(json!({
        "dry_run": false,
        "report": text,
        "imported": imported,
        "total": total,
        "purged": purged,
        // How many of `purged` had a date the database cannot read (S-180).
        "purged_unreadable": purged_unreadable,
    }))
    .into_response())
}

/// The retention settings, and only those: a name is what an org is known by elsewhere,
/// so renaming one is not something the settings screen does by accident.
#[derive(Deserialize)]
struct Limits {
    keep_days: Option<i64>,
    max_calls: Option<i64>,
    /// Not a setting. Read only so that a request trying to change it is refused out loud
    /// rather than answered with a 200 that ignored half of what it asked.
    provider: Option<String>,
}

async fn set_limits(
    State(app): State<App>,
    Path(id): Path<i64>,
    Json(body): Json<Limits>,
) -> Result<Response, ApiError> {
    // D-5 is a cap, not a default: an org may keep less, never more. Refused here as well
    // as in `sync`, so the number is rejected while someone is looking at it rather than
    // at the next unattended run.
    if body
        .keep_days
        .is_some_and(|d| !(1..=sync::MAX_KEEP_DAYS).contains(&d))
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            format!("keep_days must be between 1 and {}", sync::MAX_KEEP_DAYS),
        ));
    }
    if body.max_calls.is_some_and(|n| n < 1) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "max_calls must be at least 1, or absent for no limit",
        ));
    }
    let db = app.db();
    let org = known_org(&db, id)?;
    if body
        .provider
        .as_deref()
        .is_some_and(|p| p != sources::provider_of(&org))
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "an org's provider is fixed when it is created; make a new org instead",
        ));
    }
    db.set_org_limits(id, body.keep_days, body.max_calls)?;
    // The stored row, so the caller never has to assume what landed.
    Ok(Json(db.org_by_id(id)?).into_response())
}

/// Which secrets this org has, and their last four characters. Never their values.
async fn list_secrets(State(app): State<App>, Path(id): Path<i64>) -> Result<Response, ApiError> {
    let db = app.db();
    known_org(&db, id)?;
    Ok(Json(app.secrets.status(&db, Some(id))?).into_response())
}

#[derive(Deserialize)]
struct NewSecret {
    value: String,
}

async fn set_secret(
    State(app): State<App>,
    Path((id, name)): Path<(i64, String)>,
    Json(body): Json<NewSecret>,
) -> Result<Response, ApiError> {
    let db = app.db();
    let org = known_org(&db, id)?;
    let value = named(secrets::org_names(sources::provider_of(&org)), &name, &body)?;
    app.secrets.set(&db, Some(id), &name, value)?;
    // The new status, not the value: this response goes straight back to a browser.
    Ok(Json(app.secrets.status(&db, Some(id))?).into_response())
}

/// The install's own keys — the model providers — which no org owns.
async fn list_global_secrets(State(app): State<App>) -> Result<Response, ApiError> {
    let db = app.db();
    Ok(Json(app.secrets.status(&db, None)?).into_response())
}

async fn set_global_secret(
    State(app): State<App>,
    Path(name): Path<String>,
    Json(body): Json<NewSecret>,
) -> Result<Response, ApiError> {
    let value = named(&secrets::GLOBAL_NAMES, &name, &body)?;
    let db = app.db();
    app.secrets.set(&db, None, &name, value)?;
    Ok(Json(app.secrets.status(&db, None)?).into_response())
}

/// The two checks both secret routes owe: that the name belongs at this scope, and that
/// the value is not blank. Returns the trimmed value, which is what gets stored.
fn named<'a>(allowed: &[&str], name: &str, body: &'a NewSecret) -> Result<&'a str, ApiError> {
    if !allowed.contains(&name) {
        // Named against this scope, not against every secret there is: "anthropic" is a
        // real key and putting it on an org is still the wrong place for it.
        let expected = if allowed.is_empty() {
            "this org's source takes no key".to_string()
        } else {
            format!("expected one of {}", allowed.join(", "))
        };
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            format!("unknown secret {name} here; {expected}"),
        ));
    }
    let value = body.value.trim();
    if value.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "a secret needs a value",
        ));
    }
    Ok(value)
}

/// "Is this key any good": one cheap read of the org's account, through its source.
///
/// Which provider that is, what the read is, and what its key is called are the source's
/// to know (S-109). This handler knows there is an org, that it has a source, and that the
/// answer is a number of assistants or a reason.
async fn test_key(State(app): State<App>, Path(id): Path<i64>) -> Result<Response, ApiError> {
    // The lock is taken and dropped before the request goes out: no handler waits on the
    // network while holding the database. The source is opened — which is where the key
    // is read — and asked for its question under the lock; the question is awaited after.
    let probe = {
        let db = app.db();
        let org = known_org(&db, id)?;
        // An org whose source holds no key has no connection to test, and must not borrow
        // one from the environment that was set for some other org's provider.
        if secrets::org_names(sources::provider_of(&org)).is_empty() {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "this org's source takes no key, so there is no connection to test",
            ));
        }
        // A source that cannot be opened is a request that cannot be made: no key stored,
        // or a provider this build does not know. The source's own sentence says which.
        sources::open_at(&db, &app.secrets, &org, app.source_base.as_deref())
            .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, e.to_string()))?
            .check()
    };

    // A failure is an answer, not an error: "your key does not work" is what was asked.
    // The provider's own message is safe to pass on — the key travels in a header, never
    // in the URL or the body that a message could quote back.
    Ok(match probe.await {
        Ok(found) => Json(json!({ "ok": true, "assistants": found.assistants })),
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
    .into_response())
}

async fn list_assistants(
    State(app): State<App>,
    RawQuery(query): RawQuery,
) -> Result<Response, ApiError> {
    let filters = filters(query.as_deref())?;
    Ok(Json(queries::assistants(&app.db(), filters.org)?).into_response())
}

/// One assistant's system prompt, asked for by name.
///
/// Not a field of the list above: the list is a picker and these prompts run to tens of
/// kilobytes each. The pattern wizard reads one, once, and only when the analyst has
/// ticked "read the agent's prompt" — so the prompt reaches the browser on a request that
/// says out loud that it wants it.
///
/// `org` is required and is part of the lookup, not a filter applied afterwards: an
/// assistant id from one client must not read a prompt out of another's.
async fn get_assistant_prompt(
    State(app): State<App>,
    Path(id): Path<String>,
    RawQuery(query): RawQuery,
) -> Result<Response, ApiError> {
    let org = org_param(query.as_deref())?;
    let db = app.db();
    known_org(&db, org)?;
    match db.assistant_prompt(org, &id)? {
        Some(prompt) => Ok(Json(json!({ "id": id, "system_prompt": prompt })).into_response()),
        None => Err(ApiError::new(
            StatusCode::NOT_FOUND,
            format!("no assistant {id}"),
        )),
    }
}

async fn list_calls(
    State(app): State<App>,
    RawQuery(query): RawQuery,
) -> Result<Response, ApiError> {
    let filters = filters(query.as_deref())?;
    Ok(Json(queries::calls(&app.db(), &filters)?).into_response())
}

/// One call, by org and id. `?org=` says which org; without it the id has to belong to
/// exactly one, because since S-104 an id alone does not name a call, and guessing between
/// two orgs' calls would be showing one client another's transcript.
async fn get_call(
    State(app): State<App>,
    Path(id): Path<String>,
    RawQuery(query): RawQuery,
) -> Result<Response, ApiError> {
    let db = app.db();
    let org = match filters(query.as_deref())?.org {
        Some(org) => Some(org),
        None => match queries::orgs_holding(&db, &id)?.as_slice() {
            [] => None,
            [only] => Some(*only),
            several => {
                return Err(ApiError::new(
                    StatusCode::BAD_REQUEST,
                    format!(
                        "{} orgs hold a call with id {id}; say which with ?org=",
                        several.len()
                    ),
                ))
            }
        },
    };
    let found = match org {
        Some(org) => queries::call(&db, org, &id)?,
        None => None,
    };
    match found {
        Some(call) => Ok(Json(call).into_response()),
        None => Err(ApiError::new(
            StatusCode::NOT_FOUND,
            format!("no call {id}"),
        )),
    }
}

async fn get_stats(
    State(app): State<App>,
    RawQuery(query): RawQuery,
) -> Result<Response, ApiError> {
    let filters = filters(query.as_deref())?;
    let stats = queries::stats(&app.db(), &filters).map_err(too_wide)?;
    Ok(Json(stats).into_response())
}

/// Every org's own summary over one window (S-141). The same filter parser as everything
/// else, so a typo is a 400 here too — and the filters that would narrow it to one org
/// are refused by name rather than ignored.
async fn get_compare(
    State(app): State<App>,
    RawQuery(query): RawQuery,
) -> Result<Response, ApiError> {
    let filters = filters(query.as_deref())?;
    if let Some(why) = compare::refusal(&filters) {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, why));
    }
    let compared = compare::compare(&app.db(), &filters).map_err(too_wide)?;
    Ok(Json(compared).into_response())
}

/// A range too wide to chart is the caller's mistake wherever it is caught. The filter
/// catches the ones it can measure without the data; this recovers the rest from the error
/// chain, so an axis nobody can draw is a 400 saying how wide it was rather than a 500
/// saying the engine failed.
fn too_wide(e: anyhow::Error) -> ApiError {
    match e.downcast_ref::<queries::TooWide>() {
        Some(w) => ApiError::new(StatusCode::BAD_REQUEST, w.to_string()),
        None => ApiError::from(e),
    }
}

/// One chart of the dashboard, and whether it is drawn. The order of the list is the order
/// the charts appear in.
///
/// The ids belong to the dashboard, not to the engine. Most of them name a chart that has
/// existed since it was compiled, but a structured key becomes a chart the moment a call
/// carries it, so there is no closed set of them to check against. The engine stores the
/// list it is handed and checks its shape rather than its contents.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ChartPref {
    pub id: String,
    pub on: bool,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub charts: Vec<ChartPref>,
}

impl Layout {
    /// What an org with nothing saved gets back. Read by the dashboard as "no choice has
    /// been made", so it draws every chart it has — not as "draw nothing".
    fn none() -> Self {
        Layout { charts: Vec::new() }
    }
}

/// A layout is a preference, not somewhere to put data. Room for every chart the dashboard
/// draws plus every structured key an org could plausibly be collecting.
const MAX_CHARTS: usize = 200;
const MAX_ID: usize = 200;

/// The saved layout for one org, or an empty one.
async fn get_dashboard(
    State(app): State<App>,
    RawQuery(query): RawQuery,
) -> Result<Response, ApiError> {
    let org = org_param(query.as_deref())?;
    let db = app.db();
    known_org(&db, org)?;
    let layout = match db.dashboard(org)? {
        // A layout that will not parse is a preference that cannot be honoured, and the
        // answer to that is the default dashboard — not a 500 that takes every chart down
        // with it because of a row nobody can see.
        Some(json) => serde_json::from_str(&json).unwrap_or_else(|_| Layout::none()),
        None => Layout::none(),
    };
    Ok(Json(layout).into_response())
}

async fn put_dashboard(
    State(app): State<App>,
    RawQuery(query): RawQuery,
    Json(layout): Json<Layout>,
) -> Result<Response, ApiError> {
    let org = org_param(query.as_deref())?;
    check(&layout)?;
    let db = app.db();
    known_org(&db, org)?;
    let json = serde_json::to_string(&layout).map_err(anyhow::Error::from)?;
    db.set_dashboard(org, &json)?;
    // Back comes what was stored, so a caller never has to assume it landed.
    Ok(Json(layout).into_response())
}

/// Shape, not contents. A duplicate id is the one thing worth refusing outright: the
/// dashboard keys its charts by id, so two rows claiming the same one leave the order of
/// the page undefined.
fn check(layout: &Layout) -> Result<(), ApiError> {
    if layout.charts.len() > MAX_CHARTS {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            format!("a layout holds at most {MAX_CHARTS} charts"),
        ));
    }
    let mut seen = HashSet::new();
    for chart in &layout.charts {
        if chart.id.trim().is_empty() {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "a chart in the layout needs an id",
            ));
        }
        if chart.id.len() > MAX_ID {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                format!("chart ids are at most {MAX_ID} characters"),
            ));
        }
        if !seen.insert(chart.id.as_str()) {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                format!("chart {} is in the layout twice", chart.id),
            ));
        }
    }
    Ok(())
}

/// The org a layout belongs to, read by hand rather than through `Filters`. A layout
/// belongs to an org and not to a selection: accepting `?window=7h` here would say it
/// could differ per range, which it cannot.
fn org_param(query: Option<&str>) -> Result<i64, ApiError> {
    let mut org = None;
    for (k, v) in form_urlencoded::parse(query.unwrap_or_default().as_bytes()) {
        match k.as_ref() {
            "org" => {
                org = Some(v.parse::<i64>().map_err(|_| {
                    ApiError::new(StatusCode::BAD_REQUEST, "org must be an org id")
                })?)
            }
            other => {
                return Err(ApiError::new(
                    StatusCode::BAD_REQUEST,
                    format!("unknown parameter {other}"),
                ))
            }
        }
    }
    org.ok_or_else(|| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "a dashboard layout belongs to an org, so ?org= is required",
        )
    })
}

/// A bad filter is the caller's mistake, so it is a 400 carrying the reason — a typo in a
/// filter name must not come back as an unexplained 500.
fn filters(query: Option<&str>) -> Result<Filters, ApiError> {
    Filters::from_query(query.unwrap_or_default())
        .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, e.to_string()))
}

impl From<ask::Error> for ApiError {
    /// A refusal is something the caller can act on — an empty question, a model nobody
    /// prices, a window whose statistics do not fit — so it goes back with its own words
    /// and a 400. Anything else is the engine failing to read its own database.
    fn from(e: ask::Error) -> Self {
        match e {
            ask::Error::Refused(why) => ApiError::new(StatusCode::BAD_REQUEST, why),
            ask::Error::Failed(e) => ApiError::from(e),
        }
    }
}

/// Checked before a secret is written or read, so a typo'd org id is a 404 rather than a
/// secret quietly filed under an org that does not exist.
fn known_org(db: &Db, id: i64) -> Result<Org, ApiError> {
    match db.org_by_id(id)? {
        Some(org) => Ok(org),
        None => Err(ApiError::new(
            StatusCode::NOT_FOUND,
            format!("no org {id}"),
        )),
    }
}

// --- brain jobs -----------------------------------------------------------------------

async fn start_plan(app: State<App>, q: RawQuery, body: Json<Value>) -> Result<Response, ApiError> {
    start(Kind::Plan, app, q, body)
}

async fn start_clarify(
    app: State<App>,
    q: RawQuery,
    body: Json<Value>,
) -> Result<Response, ApiError> {
    start(Kind::Clarify, app, q, body)
}

async fn start_label(
    app: State<App>,
    q: RawQuery,
    body: Json<Value>,
) -> Result<Response, ApiError> {
    start(Kind::Label, app, q, body)
}

async fn start_synthesize(
    app: State<App>,
    q: RawQuery,
    body: Json<Value>,
) -> Result<Response, ApiError> {
    start(Kind::Synthesize, app, q, body)
}

/// Spawn one brain function and hand back the job id to watch it by.
///
/// The body is forwarded to the brain exactly as it arrived. The engine does not know what
/// a plan or a label request looks like and has no business editing one: the brain names
/// the key it did not expect, in its own words, and that message reaches the log.
///
/// The org rides in the query string rather than the body for the same reason. It is the
/// engine's own bookkeeping — `jobs` has no org column and the spend does — and putting it
/// in the body would mean adding a key the brain would then refuse.
fn start(
    kind: Kind,
    State(app): State<App>,
    RawQuery(query): RawQuery,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let org = org_param(query.as_deref())?;
    let Value::Object(mut body) = body else {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "a brain request is a JSON object",
        ));
    };
    // The two kinds that read calls by id are told whose calls they are (S-104): an id is
    // only a call inside an org. It is the org of the request and not a field the browser
    // chose, so a body cannot ask for one org's calls under another org's URL.
    if kind.reads_calls_by_id() {
        body.insert("org_id".into(), json!(org));
    }
    // And a pattern it names is that org's too (S-183), before anything is started.
    {
        let db = app.db();
        known_org(&db, org)?;
        own_pattern(&db, org, &body)?;
    }
    spawn(&app, kind, org, &Value::Object(body))
}

/// Refuse a brain request whose `pattern_id` is not a pattern of `org` (S-183).
///
/// What a labelling job buys is stored against the pattern it names and under the org it
/// was asked for, and everything that reads those rows takes the two to agree: "this
/// pattern said no about call X" means the pattern's own org's call X. A request that
/// named org A in its URL and org B's pattern in its body put A's verdicts where B's
/// counts read them. The org is the engine's to say and the pattern is the browser's, so
/// this is where the two are held together — before a process is started or a price shown.
///
/// No `pattern_id`, or a null one, is nothing to check: the wizard's first labelling has
/// no pattern yet. Another org's pattern and one that does not exist get one answer,
/// because they are the same fact about this org.
fn own_pattern(db: &Db, org: i64, body: &serde_json::Map<String, Value>) -> Result<(), ApiError> {
    let id = match body.get("pattern_id") {
        None | Some(Value::Null) => return Ok(()),
        Some(named) => named.as_i64().ok_or_else(|| {
            ApiError::new(StatusCode::BAD_REQUEST, "pattern_id must be a whole number")
        })?,
    };
    match db.pattern(id)? {
        Some(pattern) if pattern.org_id == Some(org) => Ok(()),
        _ => Err(ApiError::new(
            StatusCode::NOT_FOUND,
            format!("org {org} has no pattern {id}"),
        )),
    }
}

/// Check there is room for another child, then start one. Split out of `start` because the
/// ask box does not forward a body: the engine builds that request itself, out of the
/// statistics and the sample it just priced.
fn spawn(app: &App, kind: Kind, org: i64, body: &Value) -> Result<Response, ApiError> {
    room_for_a_job(app, org)?;
    let id = jobs::start(
        &app.jobs,
        app.records(),
        &app.secrets,
        &app.brain,
        kind,
        org,
        body,
    )?;
    // 202: the row exists and the child is starting. Everything after this is read through
    // `GET /api/jobs/{id}`.
    Ok((StatusCode::ACCEPTED, Json(json!({ "id": id, "status": jobs::RUNNING }))).into_response())
}

/// The two things every start is refused for before a child exists: an org that is not
/// there, and a queue with no slot left in it.
fn room_for_a_job(app: &App, org: i64) -> Result<(), ApiError> {
    let db = app.db();
    known_org(&db, org)?;
    if db.live_jobs(jobs::RUNNING, jobs::WAITING)? >= jobs::MAX_LIVE {
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            format!(
                "{} jobs are already running or waiting for a go; finish or abandon one first",
                jobs::MAX_LIVE
            ),
        ));
    }
    Ok(())
}

// --- the ask box ----------------------------------------------------------------------

/// What a question would cost. Deliberately not enough to ask one: `max_usd` is missing,
/// because a quote is a question about a price and not an approval of it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AskQuote {
    question: String,
    model: String,
}

/// The same, plus the figure the person actually agreed to.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AskRequest {
    question: String,
    model: String,
    /// What the quote said when it was shown. Not what the engine thinks it costs now:
    /// this is the number a person looked at, so it is the number the run may not exceed.
    max_usd: f64,
}

/// Price a question. Starts nothing, writes nothing, and holds nothing afterwards.
///
/// This route is the step's acceptance. Everywhere else the price comes from the brain,
/// which means a `jobs` row and a parked interpreter before anyone has seen a figure —
/// and four abandoned quotes would be the engine's whole job budget held by questions
/// nobody asked. Here, walking away costs one round trip and leaves no trace.
async fn quote_ask(
    State(app): State<App>,
    RawQuery(query): RawQuery,
    Json(body): Json<AskQuote>,
) -> Result<Response, ApiError> {
    let filters = filters(query.as_deref())?;
    let db = app.db();
    // A quote spends nothing, but a price for an org that does not exist is a price for
    // nothing at all — and it would come back as a plausible-looking figure rather than as
    // the typo it is.
    known_org(&db, asking_org(&filters)?)?;
    let quote = ask::quote(&db, &filters, &body.question, &body.model)?;
    Ok(Json(quote).into_response())
}

/// Which org a question is about. Required even for a quote, which spends nothing: a
/// question over every org at once is not something this dashboard shows, so a missing
/// `?org=` is a mistake to name rather than a selection to price.
fn asking_org(f: &Filters) -> Result<i64, ApiError> {
    f.org.ok_or_else(|| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "a question is about one org's calls, so ?org= is required",
        )
    })
}

/// Ask it. The click, and the only thing here that spends.
///
/// The question is priced again rather than trusting a set of ids that went to a browser
/// and came back, so what the answer is built from is what the engine chose. If the
/// selection moved in between — a sync landed, retention ran — the new price is compared
/// against the one the person approved, and a higher one stops here instead of being
/// quietly charged.
async fn start_ask(
    State(app): State<App>,
    RawQuery(query): RawQuery,
    Json(body): Json<AskRequest>,
) -> Result<Response, ApiError> {
    // The org comes out of the filter set rather than from `org_param`, which refuses any
    // key but `org`. A question arrives with the whole filter bar on it — that is what
    // says which calls it is about — so reading the org twice would mean refusing every
    // question asked over a window.
    let filters = filters(query.as_deref())?;
    let org = asking_org(&filters)?;
    // NaN fails this, which is why it is written out rather than as one comparison: a cap
    // that nothing is greater than is not a cap.
    if !body.max_usd.is_finite() || body.max_usd <= 0.0 {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "max_usd is the price that was approved, so it has to be a positive number",
        ));
    }
    let quote = {
        let db = app.db();
        known_org(&db, org)?;
        ask::quote(&db, &filters, &body.question, &body.model)?
    };
    if quote.usd > body.max_usd {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            format!(
                "this question now prices at ${:.4}, over the ${:.4} that was quoted; \
                 the calls it would read have changed, so ask for the price again",
                quote.usd, body.max_usd
            ),
        ));
    }
    // The brain is handed the statistics as the string that was priced, not a re-serialised
    // copy of them: the characters it is shown are the characters somebody paid for.
    let request = json!({
        "question": quote.question,
        "stats": quote.stats,
        "model": quote.model,
        "call_ids": quote.call_ids,
        "max_usd": body.max_usd,
        // Whose calls those ids are (S-104).
        "org_id": org,
    });
    spawn(&app, Kind::Ask, org, &request)
}

/// One job: where it has got to, what it quoted, and what it has cost.
///
/// The progress and the price are read back out of the log the brain wrote rather than
/// kept in columns beside it, so there is one account of what the job said and nothing to
/// fall out of step with it.
///
/// `note` is the exception and is not one, because it is not something the job said. Four
/// of the five endings are the engine's — a quote nobody approved, a child the watchdog
/// stopped, a run the engine died under, a last line that would not parse — and for three
/// of those the engine's sentence is the only one naming money it has just booked. Reading
/// that back out of the same log would be reading the engine's words out of the child's
/// stderr, where the browser's guess at which line matters has a traceback from a pattern
/// that already recovered to lose to.
async fn get_job(State(app): State<App>, Path(id): Path<i64>) -> Result<Response, ApiError> {
    let Some(job) = app.db().job(id)? else {
        return Err(ApiError::new(StatusCode::NOT_FOUND, format!("no job {id}")));
    };
    let progress = jobs::progress(&job.log).map(|(done, of)| json!({ "done": done, "of": of }));
    Ok(Json(json!({
        "id": job.id,
        "kind": job.kind,
        "status": job.status,
        "progress": progress,
        "estimate_usd": jobs::estimate(&job.log),
        "cost_usd": job.cost_usd,
        "note": job.note,
        "output": job.output.as_deref().and_then(|t| serde_json::from_str::<Value>(t).ok()),
        "log": job.log,
        "created_at": job.created_at,
        "finished_at": job.finished_at,
    }))
    .into_response())
}

/// Approve the price. This is the click, and it is the only thing in the engine that lets
/// a labelling job read a call.
async fn go_job(State(app): State<App>, Path(id): Path<i64>) -> Result<Response, ApiError> {
    if !app.jobs.go(id) {
        // Not 404: the row may well exist. What it is not is parked on a go — it finished,
        // it expired, it was already gone, or it is a kind that never waits for one.
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            format!("job {id} is not waiting for a go"),
        ));
    }
    Ok(Json(json!({ "id": id, "status": jobs::RUNNING })).into_response())
}

/// Turn this job off, wherever it has got to. One button and one meaning; which of the two
/// things it does depends on whether the job has been told to go yet.
///
/// **Parked** (S-38): the price is turned down. The other answer to the same question, and
/// the one the 429 above has always told people to give without giving them anywhere to give
/// it. The child is killed with its stdin still open, having read nothing, so this costs what
/// walking away from a quote costs.
///
/// **Running** (S-63): the child is stopped where it is. That used to be refused here on the
/// grounds that the job had spent and stopping it would be a refund the engine cannot give —
/// which was not the real objection. The real one was that a killed child booked nothing, so
/// a stop would have left the day's ledger short by whatever the run had got through. S-62
/// fixed that: the brain says its running total as it goes and the engine books the last
/// figure it heard. So this is not a refund and never claimed to be. It is a stop, and the
/// row afterwards says `stopped` and carries what it cost.
///
/// The parked map is asked first, because a job in it has spent nothing and turning its price
/// down is the cheaper of the two answers to the same click. Refusing is what is left when
/// neither map holds the job: it has finished, it expired, it was already stopped, or this is
/// the second of two clicks.
async fn stop_job(State(app): State<App>, Path(id): Path<i64>) -> Result<Response, ApiError> {
    // `expired` and `stopped` are what the rows will say, and neither is written here: the
    // supervisor owns that write and has a child to kill first. What is true the moment this
    // returns is that the job cannot now finish on its own, and the slot it was holding is
    // nobody's.
    if app.jobs.stop(id) {
        return Ok(Json(json!({ "id": id, "status": jobs::EXPIRED })).into_response());
    }
    if app.jobs.cancel(id) {
        return Ok(Json(json!({ "id": id, "status": jobs::STOPPED })).into_response());
    }
    Err(ApiError::new(
        StatusCode::CONFLICT,
        format!("job {id} is not running and is not waiting for an answer"),
    ))
}

// --- patterns -------------------------------------------------------------------------

/// The org's patterns, each with how many calls of the current selection it matched.
///
/// The whole filter set and not just the org, because the count beside a pattern's name has
/// to be a count of the calls on screen. The list itself is never filtered: every pattern
/// the org has is in it, and one this window holds nothing for reports 0 rather than
/// vanishing — a pattern that disappears when you narrow the range looks deleted.
async fn list_patterns(
    State(app): State<App>,
    RawQuery(query): RawQuery,
) -> Result<Response, ApiError> {
    let filters = filters(query.as_deref())?;
    let org = filters.org.ok_or_else(|| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "a pattern belongs to an org, so ?org= is required",
        )
    })?;
    let db = app.db();
    known_org(&db, org)?;
    let counts = queries::pattern_counts(&db, &filters)?;
    let rows: Vec<Value> = db
        .list_patterns(org)?
        .iter()
        .map(|p| pattern_json(p, Some(counts.get(&p.id).copied().unwrap_or(0))))
        .collect();
    Ok(Json(rows).into_response())
}

/// One pattern as the browser reads it. The four JSON columns are parsed on the way out;
/// one that will not parse comes back as `null` rather than taking the row with it.
///
/// `matched` is a count *of a selection*, so it is `None` — and null on the wire — wherever
/// there is no selection to count. A pattern that was just edited has not been counted
/// against anything, and saying 0 there would be a number the analyst could believe.
fn pattern_json(p: &crate::db::Pattern, matched: Option<i64>) -> Value {
    let parse = |raw: &Option<String>| -> Value {
        raw.as_deref()
            .and_then(|t| serde_json::from_str::<Value>(t).ok())
            .unwrap_or(Value::Null)
    };
    json!({
        "id": p.id,
        "org_id": p.org_id,
        "matched": matched,
        "name": p.name,
        "criterion": p.criterion,
        "assistant_ids": parse(&p.assistant_ids),
        "plan": parse(&p.plan),
        "rule": parse(&p.rule),
        "chart": parse(&p.chart),
        "model": p.model,
        "mode": p.mode,
        "daily_cap_usd": p.daily_cap_usd,
        "sample_size": p.sample_size,
        "agreement": p.agreement,
        "created_at": p.created_at,
    })
}

/// The three modes of D-8. `free` costs nothing; the other two put a model in the loop and
/// are the reason the cap below is required rather than optional.
const MODES: [&str; 3] = ["free", "hybrid", "full"];

/// What the analyst owns on a saved pattern: what it matches, whether a model helps, and
/// how much that model may spend in a day. All three are sent every time, so "leave this
/// alone" and "clear this" are not the same request.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PatternEdit {
    /// The rule, as the DSL spells it. `null` clears it, which is what a pattern being
    /// re-learned looks like between the two halves of the wizard.
    rule: Option<Value>,
    mode: String,
    daily_cap_usd: f64,
}

async fn update_pattern(
    State(app): State<App>,
    Path(id): Path<i64>,
    Json(body): Json<PatternEdit>,
) -> Result<Response, ApiError> {
    if !MODES.contains(&body.mode.as_str()) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            format!("mode must be one of {}", MODES.join(", ")),
        ));
    }
    if !(body.daily_cap_usd > 0.0 && body.daily_cap_usd.is_finite()) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "daily_cap_usd must be a positive number of dollars",
        ));
    }
    // Checked here, in the engine, and refused while the analyst is looking at it. A rule
    // stored unchecked is a rule that fails at the next unattended `apply`, naming a
    // pattern nobody is in front of any more.
    let rule = match &body.rule {
        Some(Value::Null) | None => None,
        Some(value) => {
            let text = serde_json::to_string(value).map_err(anyhow::Error::from)?;
            rules::validate(&text, &format!("pattern {id}"))
                .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, format!("{e:#}")))?;
            Some(text)
        }
    };

    let db = app.db();
    known_pattern(&db, id)?;
    db.set_pattern_rule(id, rule.as_deref(), &body.mode, body.daily_cap_usd)?;
    // The stored row, so the caller never has to assume what landed.
    Ok(Json(db.pattern(id)?.as_ref().map(|p| pattern_json(p, None))).into_response())
}

/// Re-run one pattern's rule over its org's calls. Costs nothing in any mode: this is the
/// rule half, and the rule half is arithmetic.
async fn apply_pattern(State(app): State<App>, Path(id): Path<i64>) -> Result<Response, ApiError> {
    let mut db = app.db();
    known_pattern(&db, id)?;
    // A rule this refuses is very nearly always the reason it failed, and `validate` names
    // the key it choked on. A 500 would tell the analyst it was the server's fault.
    let applied = rules::apply_one(&mut db, id)
        .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, format!("{e:#}")))?;
    match applied {
        Some(applied) => {
            Ok(Json(json!({ "matched": applied.matched, "of": applied.of })).into_response())
        }
        None => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            format!("pattern {id} has no rule to run yet"),
        )),
    }
}

// --- a pattern in another org (S-152) --------------------------------------------------

impl From<copy::Refused> for ApiError {
    fn from(e: copy::Refused) -> Self {
        match e {
            copy::Refused::Missing(m) => ApiError::new(StatusCode::NOT_FOUND, m),
            copy::Refused::Bad(m) => ApiError::new(StatusCode::BAD_REQUEST, m),
            copy::Refused::Conflict(m) => ApiError::new(StatusCode::CONFLICT, m),
            copy::Refused::Failed(e) => e.into(),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CopyTo {
    /// The org the copy is for.
    org: i64,
}

/// Write a pattern's definition into another org and count it there. Free, and it starts
/// nothing: the copy's agreement is unmeasured until somebody asks for a check.
async fn copy_pattern(
    State(app): State<App>,
    Path(id): Path<i64>,
    Json(body): Json<CopyTo>,
) -> Result<Response, ApiError> {
    let mut db = app.db();
    let made = copy::copy(&mut db, id, body.org)?;
    let pattern = db.pattern(made.id)?.as_ref().map(|p| pattern_json(p, None));
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "pattern": pattern,
            "matched": made.matched,
            "of": made.of,
            "warnings": made.warnings,
        })),
    )
        .into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckRequest {
    model: String,
    max_usd: f64,
    /// How many of the org's newest calls to read.
    last: Option<usize>,
}

/// Start a check of a pattern's rule against its own org's calls.
///
/// This is a labelling job: the engine builds the request from the pattern's own
/// criterion and plan, and the job parks on its price exactly as the wizard's does.
/// Nothing is read until `POST /api/jobs/{id}/go`.
///
/// It differs from the wizard's in one thing, at the far end (S-155): it is started as a
/// check of this pattern, so when it ends `done` it writes the pattern's agreement itself,
/// as it closes. The go is the last request this needs.
async fn check_pattern(
    State(app): State<App>,
    Path(id): Path<i64>,
    Json(body): Json<CheckRequest>,
) -> Result<Response, ApiError> {
    let check = {
        let db = app.db();
        copy::check(&db, id, &copy::Ask { model: &body.model, max_usd: body.max_usd, last: body.last })?
    };
    room_for_a_job(&app, check.org_id)?;
    let job = jobs::start_check(
        &app.jobs,
        app.records(),
        &app.secrets,
        &app.brain,
        check.org_id,
        id,
        &check.body,
    )?;
    // The number of calls the price is for goes beside the job, because the button that
    // carries the price says how many it will read.
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({ "id": job, "status": jobs::RUNNING, "calls": check.calls })),
    )
        .into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Measured {
    /// The finished labelling job to measure against.
    job: i64,
}

/// Write down what a finished labelling measured: the rule against the labels, on this
/// org's calls. Free; the labels were paid for by the go.
///
/// A check does this for itself as it closes (S-155), so nothing the engine ships sends
/// this any more. It stays for a client that still does — recording a job again writes the
/// same rows and the same figure — and for a labelling that was not started as a check.
async fn record_agreement(
    State(app): State<App>,
    Path(id): Path<i64>,
    Json(body): Json<Measured>,
) -> Result<Response, ApiError> {
    let mut db = app.db();
    let r = copy::record(&mut db, id, body.job)?;
    let pattern = db.pattern(id)?.as_ref().map(|p| pattern_json(p, None));
    Ok(Json(json!({
        "agreement": r.agreement,
        "agreed": r.agreed,
        "of": r.of,
        "matched_by_rule": r.matched_by_rule,
        "matched_by_model": r.matched_by_model,
        "gone": r.gone,
        "pattern": pattern,
    }))
    .into_response())
}

fn known_pattern(db: &Db, id: i64) -> Result<(), ApiError> {
    match db.pattern(id)? {
        Some(_) => Ok(()),
        None => Err(ApiError::new(
            StatusCode::NOT_FOUND,
            format!("no pattern {id}"),
        )),
    }
}

/// Every failure the API can return, as one status and one message.
#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    /// At most [`MAX_ERROR`] characters of the message are kept, whoever wrote it (S-184).
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        let mut message: String = message.into();
        // Nearly every message is far inside the limit, and is kept as it came.
        if message.len() > MAX_ERROR {
            message = crate::shortened(&message, MAX_ERROR);
        }
        ApiError { status, message }
    }
}

/// Anything that got this far without being classified is the server's fault.
impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({ "error": self.message }))).into_response()
    }
}
