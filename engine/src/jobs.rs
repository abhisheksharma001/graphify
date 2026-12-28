//! Running the brain. One brain function, one subprocess, one `jobs` row.
//!
//! The contract is the one in `docs/spec.md`: `graphify-brain <fn> --db PATH` reads JSON
//! on stdin, writes JSON on stdout, exits 0 or 1, and reports progress on stderr as
//! `PROGRESS n/m`. This module is the only thing in the engine that starts a process, and
//! three rules shape it.
//!
//! **Keys go in the environment, never in an argument.** An argv is readable by every
//! process on the box; an environment is the child's own. `Secret::expose` appears once in
//! this file, on the line that sets the variable, and nowhere else.
//!
//! **Nothing is spent until somebody says so.** A labelling job prints its price and then
//! blocks on `GO`. The engine parks the child there — alive, with its stdin still open,
//! having read nothing — and the only thing that writes `GO` into it is a
//! `POST /api/jobs/{id}/go`. The engine never passes `--yes`: the word that starts the
//! spending travels from the click to the child's stdin, and can be followed by hand.
//!
//! **What the brain printed is what gets stored** — with one exception. The output column
//! holds the line the brain wrote and the log holds its stderr as it arrived, except that
//! any key this module handed the child is replaced by `***` on the way in. A job's log is
//! read back by the browser, and a traceback out of an HTTP library is a plausible way for
//! a key to end up in one. The engine knows exactly which strings it passed, so it does not
//! have to guess at what a key looks like.
//!
//! One kind of job is started for something the engine knows about, and finishes it. A
//! *check* is a labelling job that `start_check` began for one pattern: when it ends `done`
//! it writes that pattern's agreement in the transaction that closes its row (S-155). The
//! measuring is `copy`'s; what is here is that it happens at the ending, once, and never
//! at the cost of the ending.

use crate::copy;
use crate::db::{Db, Ending};
use crate::notices::Notices;
use crate::secrets::{self, Secret, Secrets};
use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

/// The job is alive and its subprocess is working.
pub const RUNNING: &str = "running";
/// The price has been printed and the child is blocked on its `GO`. Nothing has been read
/// and nothing has been spent.
pub const WAITING: &str = "waiting";
pub const DONE: &str = "done";
pub const FAILED: &str = "failed";
/// Nobody approved the price in time, so the child was killed unspent. Not a failure:
/// there is nothing wrong with walking away from a quote.
pub const EXPIRED: &str = "expired";
/// Somebody stopped it while it was working. A status of its own and not one of the two
/// above: `expired` means killed *unspent*, and this one has spent — `cost_usd` says how
/// much and the day's ledger has been told. Not `failed` either. Nothing went wrong; a
/// person who had approved a price changed their mind about it, which the product is
/// supposed to let them do.
pub const STOPPED: &str = "stopped";
/// The process watching it died, and this is what the next boot makes of the row it left.
///
/// A fourth word and not one of the three above, because none of them is what happened.
/// `expired` is killed *unspent* at a deadline; `stopped` is a person who changed their
/// mind; `failed` is something that went wrong. Here the engine itself went — Ctrl-C, a
/// container stopped, an out-of-memory kill, a power cut — and nobody knows how the run
/// would have ended. What is known is what it had announced spending by then, which the
/// sweep reads back out of the log and books; `cost_usd` says how much.
pub const ABANDONED: &str = "abandoned";

/// The brain binary when `GRAPHIFY_BRAIN` does not name one. Found on `PATH`, which is
/// where `uv sync` and `pip install` both put it.
pub const DEFAULT_BIN: &str = "graphify-brain";

/// Which brain to spawn, as the environment names it. Both callers read it once and keep
/// the answer — the server at boot, `sync` at the top of a run — so a variable that
/// changes under a running process cannot point half its children somewhere else.
pub fn binary_from_env() -> String {
    std::env::var("GRAPHIFY_BRAIN")
        .ok()
        .filter(|b| !b.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_BIN.to_string())
}

/// How long a job may sit at its price before the child is killed. Long enough for an
/// analyst to read a plan table and think about it; short enough that a wizard abandoned
/// at lunchtime is not still holding an interpreter at five.
const GO_WAIT: Duration = Duration::from_secs(30 * 60);

/// How long a child may say nothing before it is killed.
///
/// Silence and not total runtime. A labelling run over a fortnight of a busy org is
/// legitimately long, and a ceiling big enough never to cut one short is no ceiling at all.
/// What a working brain does every wave is say something — `PROGRESS` on stderr, a result or
/// a quote on stdout — and `drain` was already reading every line of it without ever taking
/// one as a sign of life. Ten minutes is far above one model call and the few short retries
/// `baml_src/clients.baml` allows it, and far below for ever.
const RUN_LIMIT: Duration = Duration::from_secs(10 * 60);

/// How often the watchdog looks at the clock. Small enough that a test need not sit through
/// a whole tick after the limit it wound down, large enough that a thread per live job is
/// not doing anything measurable.
const WATCH_TICK: Duration = Duration::from_millis(50);

/// How many jobs may hold a subprocess at once. A waiting job holds a parked interpreter,
/// so a button pressed ten times is refused rather than answered with ten of them.
pub const MAX_LIVE: i64 = 4;

/// Ceiling on one job's log. A traceback is worth keeping; a child looping on stderr is
/// not worth the disk. Past this the pipe is still drained — a child blocked on a full
/// stderr is a child that never exits — and the lines are dropped instead of stored.
const LOG_BYTES: usize = 64 * 1024;

/// Ceiling on one line of it, so a single enormous line cannot get past the one above.
const LOG_LINE_CHARS: usize = 4_000;

const ESTIMATE: &str = "ESTIMATE ";
const PROGRESS: &str = "PROGRESS ";
/// `cost.announce` in the brain writes the other half of this.
const SPENT: &str = "SPENT ";

/// The brain functions the API can start. The name is the subcommand, and it is also what
/// lands in `jobs.kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Plan,
    Clarify,
    Label,
    Synthesize,
    /// The one function nobody starts by clicking. `sync` runs it, and D-8's two caps
    /// stand where the click stands everywhere else.
    Daily,
    /// One free-form question. Started by a click like the rest, but with the price
    /// already agreed: `ask::quote` shows it without spawning anything, so the approval
    /// happens before this row exists rather than against a parked child.
    Ask,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Plan => "plan",
            Kind::Clarify => "clarify",
            Kind::Label => "label",
            Kind::Synthesize => "synthesize",
            Kind::Daily => "daily",
            Kind::Ask => "ask",
        }
    }

    /// Only labelling parks. `synthesize` prints a price too, but it is one call over
    /// quotes already paid for, following a click the analyst has already made.
    fn waits_for_go(self) -> bool {
        self == Kind::Label
    }

    /// The kinds whose request names calls by id and comes from the browser. An id is a
    /// call only inside an org (S-104), so the server stamps the request's org on these.
    pub fn reads_calls_by_id(self) -> bool {
        matches!(self, Kind::Label | Kind::Synthesize)
    }
}

/// What a parked job was told. There are two ways for a person to answer a price, and
/// the engine has always carried only one of them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Verdict {
    /// Go. Read the calls.
    Go,
    /// No. Nothing has been read, and nothing will be.
    No,
}

/// The jobs that are parked on their go, by id.
///
/// Only the live ones: a job's row says what happened to it, and this says which of them
/// a `POST /go` can still reach. Empty after a restart, which is correct — the children
/// died with the engine, and their rows are `waiting` against a process that is gone.
pub struct Jobs {
    waiting: Mutex<HashMap<i64, SyncSender<Verdict>>>,
    /// The jobs that are past their go and working, by id — each against the flag that
    /// stops it. The other map says which jobs a `POST /go` can still reach; this one says
    /// which a `POST /stop` can, and between them they are every job this process can still
    /// do anything to. Empty after a restart for the same reason: the children died with
    /// the engine.
    live: Mutex<HashMap<i64, Halt>>,
    /// How long a parked job waits. A field rather than a constant so a test can watch a
    /// job expire without sitting through half an hour of it.
    wait: Duration,
    /// How long a child may say nothing before it is killed, for the same reason.
    limit: Duration,
}

impl Default for Jobs {
    fn default() -> Self {
        Jobs {
            waiting: Mutex::new(HashMap::new()),
            live: Mutex::new(HashMap::new()),
            wait: GO_WAIT,
            limit: RUN_LIMIT,
        }
    }
}

impl Jobs {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn waiting_for(wait: Duration) -> Self {
        Jobs {
            wait,
            ..Self::default()
        }
    }

    /// Both clocks wound down together, for a test that wants to watch one of them run out
    /// without sitting through the other.
    pub fn bounded_by(wait: Duration, limit: Duration) -> Self {
        Jobs {
            wait,
            limit,
            ..Self::default()
        }
    }

    /// Send one job its go. `false` means nothing was parked under that id: a job that has
    /// finished, one that expired, one that was turned down, one of a kind that never
    /// waits, or the second of two clicks on the same button.
    pub fn go(&self, id: i64) -> bool {
        self.tell(id, Verdict::Go)
    }

    /// Turn one job's price down. Same `false` for the same reasons, and a job that has
    /// already been told to go is one of them: the go and the no are the same decision
    /// asked twice, so the second of them finds an empty map either way.
    pub fn stop(&self, id: i64) -> bool {
        self.tell(id, Verdict::No)
    }

    /// Stop one job that is already working. `false` means nothing live was under that id:
    /// a job that has finished, one that was never started, one still parked on its go —
    /// that one is `stop`'s, above — or the second of two clicks on the same button.
    ///
    /// This returns as soon as the flag is set, which is before the child is dead: the
    /// watchdog is the only thing that may touch a child while the conversation is still
    /// going (S-61), and it looks at this flag every `WATCH_TICK`. What is true the moment
    /// this answers is that the job will be stopped and cannot now finish normally, which
    /// is what the caller is entitled to be told.
    pub fn cancel(&self, id: i64) -> bool {
        lock(&self.live).get(&id).is_some_and(Halt::ask)
    }

    /// Put a running job where `cancel` can find it, and take it back out. Paired by
    /// `supervise` around the whole of the child's life: registered once the watchdog that
    /// would do the killing is running, removed before the row is written, so a job the map
    /// holds is one a stop can still do something about.
    fn live_from(&self, id: i64, halt: Halt) {
        lock(&self.live).insert(id, halt);
    }

    fn live_until(&self, id: i64) {
        lock(&self.live).remove(&id);
    }

    fn tell(&self, id: i64, verdict: Verdict) -> bool {
        // The removal and the send are the same decision, and one guard is what makes them
        // one: whoever takes the sender out of the map is the one call that gets to answer
        // this job, so a second click finds nothing rather than a second answer, and
        // `park`'s salvage cannot look into the gap between the two and find neither. The
        // send cannot block under this lock — the channel holds one and takes at most one,
        // because the sender is removed by whoever sends and there is no second sender to
        // fill it.
        let mut waiting = self.lock();
        waiting.remove(&id).is_some_and(|tx| tx.send(verdict).is_ok())
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<i64, SyncSender<Verdict>>> {
        self.waiting.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Everything one child needs, gathered before the thread starts so nothing it does
/// depends on a lock the caller is still holding.
struct Spawn {
    kind: Kind,
    binary: String,
    db_path: PathBuf,
    /// `(variable, key)`, ready to set on the child. Still `Secret`s: the value is exposed
    /// on one line of `command`, and on no other line in the engine.
    keys: Vec<(&'static str, Secret)>,
    /// The request, as one line of JSON. Forwarded to the brain unchanged: the engine does
    /// not know what a `plan` looks like and has no business editing one.
    body: String,
    /// Which org pays for this. `jobs` has no org column, so it also goes into `input`.
    org: i64,
    /// The pattern this labelling is a check of, when it is one (S-155). `None` for every
    /// other job, the wizard's own labelling included: that one asks the same kind of
    /// question and is somebody's draft, which nobody said to write on a pattern.
    checks: Option<i64>,
    redact: Redact,
}

/// The exact key strings that went into the child's environment, so that nothing coming
/// back out can carry one into the log or the browser.
///
/// Exact values rather than a pattern for what a key looks like: a guess at the shape of
/// an API key is a guess, and provider prefixes change. What the engine passed in it can
/// recognise on the way out with certainty.
#[derive(Clone, Default)]
struct Redact(Vec<String>);

impl Redact {
    /// Values short enough that replacing them would mangle ordinary text are left alone.
    /// A key that short is not a key.
    const SHORTEST: usize = 8;

    fn new(keys: &[(&'static str, Secret)]) -> Self {
        Redact(
            keys.iter()
                .map(|(_, key)| key.expose().to_string())
                .filter(|k| k.len() >= Self::SHORTEST)
                .collect(),
        )
    }

    fn scrub(&self, text: &str) -> String {
        let mut out = text.to_string();
        for key in &self.0 {
            if out.contains(key.as_str()) {
                out = out.replace(key.as_str(), "***");
            }
        }
        out
    }
}

/// The two places a job's ending is written down: the row, and — for the case where the
/// row cannot be written — the board that says so.
///
/// One argument rather than two because they are one idea and because they travel
/// together through every layer of this file. `run_blocking` is the only caller that
/// supplies a board nobody will read, and it says why.
#[derive(Clone, Copy)]
pub struct Records<'a> {
    pub db: &'a Arc<Mutex<Db>>,
    pub notices: &'a Arc<Notices>,
}

/// Start one brain function and return the new job's id. Returns as soon as the row is
/// written; the work happens on a thread of its own.
pub fn start(
    jobs: &Arc<Jobs>,
    records: Records,
    secrets: &Secrets,
    binary: &str,
    kind: Kind,
    org: i64,
    request: &Value,
) -> Result<i64> {
    let (id, spawn) = begin(records.db, secrets, binary, kind, org, request, None)?;
    Ok(launch(jobs, records, id, spawn))
}

/// Start the labelling job that checks one pattern against its own org's calls (S-155).
///
/// To anyone watching it this is `start` with `Kind::Label`: it quotes, it parks, and it
/// reads nothing until its go. The difference is at the far end. This job knows which
/// pattern it was started for, and if it ends `done` it writes that pattern's agreement as
/// it closes — so the go is the last thing anybody has to send, and a browser that goes
/// away after it has lost nothing.
///
/// Its own entry point rather than an eighth argument to `start`, and deliberately not a
/// field of the request: the request is forwarded to the brain as it stands, and the
/// brain is not what writes the agreement.
pub fn start_check(
    jobs: &Arc<Jobs>,
    records: Records,
    secrets: &Secrets,
    binary: &str,
    org: i64,
    pattern: i64,
    request: &Value,
) -> Result<i64> {
    let (id, spawn) = begin(records.db, secrets, binary, Kind::Label, org, request, Some(pattern))?;
    Ok(launch(jobs, records, id, spawn))
}

/// Hand a job that has its row to a thread of its own, and answer with its id.
fn launch(jobs: &Arc<Jobs>, records: Records, id: i64, spawn: Spawn) -> i64 {
    let jobs = Arc::clone(jobs);
    let notices = Arc::clone(records.notices);
    let db = Arc::clone(records.db);
    thread::spawn(move || {
        supervise(
            &jobs,
            Records {
                db: &db,
                notices: &notices,
            },
            id,
            spawn,
        )
    });
    id
}

/// Run one brain function on this thread, and return its id once the row is closed out.
///
/// `start` is for the server, where an HTTP request has to be answered while the child is
/// still working. A `sync` at six in the morning has nobody waiting on an answer, and a
/// command that returned before its child had read anything would exit and take the child
/// down with it.
///
/// No `Jobs` map: this is only ever used for a kind that does not park, so there is
/// nothing for a `POST /go` to reach and nothing to put in one. No notice board either,
/// and for a plainer reason: this is `graphify sync` on a schedule, there is no browser
/// attached to the process, and a board it takes with it when it exits is one nobody could
/// ever read. What that operator sees is stderr, which `cli` already prints.
pub fn run_blocking(
    db: &Arc<Mutex<Db>>,
    secrets: &Secrets,
    binary: &str,
    kind: Kind,
    org: i64,
    request: &Value,
) -> Result<i64> {
    let (id, spawn) = begin(db, secrets, binary, kind, org, request, None)?;
    let notices = Arc::new(Notices::new());
    supervise(
        &Jobs::new(),
        Records {
            db,
            notices: &notices,
        },
        id,
        spawn,
    );
    Ok(id)
}

/// Check the request, gather the keys, and write the `jobs` row. Everything both callers
/// do before they differ over which thread the child runs on.
fn begin(
    db: &Arc<Mutex<Db>>,
    secrets: &Secrets,
    binary: &str,
    kind: Kind,
    org: i64,
    request: &Value,
    checks: Option<i64>,
) -> Result<(i64, Spawn)> {
    let body = serde_json::to_string(request)?;
    if body.contains('\n') {
        // The brain reads its request as one line. Serialising a `Value` never produces a
        // newline, so this is a guard on a thing that cannot happen rather than a check on
        // the caller — and if it ever does, a truncated request is worth refusing.
        bail!("a job request has to be one line of JSON");
    }

    let db = lock(db);
    let mut keys = Vec::new();
    // `BRAIN_NAMES`, not `GLOBAL_NAMES`: the install holds a TypeSafe key too and the
    // brain has no use for it, so it does not reach this environment (S-74).
    for name in secrets::BRAIN_NAMES {
        let var = secrets::env_var(name)
            .ok_or_else(|| anyhow!("no environment variable is defined for {name}"))?;
        if let Some(key) = secrets.get(&db, None, name)? {
            keys.push((var, key));
        }
    }
    let mut input = serde_json::json!({ "org": org, "body": request });
    if let Some(pattern) = checks {
        // Beside the request, where the org is, and not inside it: `body` is what the
        // brain is handed. The row says what the job was for; the job itself reads it
        // from `Spawn`, not from here.
        input["pattern"] = serde_json::json!(pattern);
    }
    let id = db.create_job(kind.as_str(), RUNNING, org, &input.to_string(), &crate::now())?;
    let spawn = Spawn {
        kind,
        binary: binary.to_string(),
        db_path: db.path().to_path_buf(),
        redact: Redact::new(&keys),
        keys,
        body,
        org,
        checks,
    };
    Ok((id, spawn))
}

/// The last `PROGRESS n/m` the brain reported, read back out of the log.
///
/// Parsed rather than stored in a column of its own, so there is one place progress lives
/// and no second copy to fall out of step with the lines the job actually printed.
pub fn progress(log: &str) -> Option<(u64, u64)> {
    log.lines()
        .rev()
        .find_map(|line| line.trim().strip_prefix(PROGRESS).and_then(split_fraction))
}

fn split_fraction(rest: &str) -> Option<(u64, u64)> {
    let (done, of) = rest.trim().split_once('/')?;
    Some((done.trim().parse().ok()?, of.trim().parse().ok()?))
}

/// The price the brain quoted, read back the same way. `None` for a function that does not
/// quote one, for a job that died before it got that far, and for a line that begins like
/// a quote and does not carry one.
pub fn estimate(log: &str) -> Option<f64> {
    log.lines()
        .rev()
        .find_map(|line| price(line.trim().strip_prefix(ESTIMATE)?))
}

/// The last running total the brain announced, read back out of the log.
///
/// The in-memory `Tally` below is the copy the supervisor books from, and it is the better
/// copy for every reason given there. This is the copy for the case that outlives the
/// supervisor: the process died, the `Tally` went with it, and what is left is the lines
/// the engine had already written into the database, wave by wave. `None` for a run that
/// announced nothing — which is not zero, and the sweep says which.
pub fn spent_so_far(log: &str) -> Option<f64> {
    log.lines()
        .rev()
        .find_map(|line| price(line.trim().strip_prefix(SPENT)?))
}

/// What this org's unclosed jobs have said they have spent today.
///
/// The cap's blind spot, and the whole of S-66. `db.spend_on` answers what has been booked,
/// and nothing is booked until a job closes, so a daily run that starts beside a labelling
/// run already halfway through its calls is told the whole day is still there to spend. Four
/// jobs may be live at once and a cron `daily` overlapping a wizard's labelling run is an
/// ordinary morning, not a race.
///
/// `None` from `spent_so_far` is a job that has announced nothing — a run that has not
/// reached a model yet, or one parked on a quote nobody has approved — and it adds nothing
/// rather than being read as a zero somebody reported. Both are worth nothing to a sum; only
/// one of them would be worth printing, and this figure is not printed.
///
/// Read *before* the ledger, by the caller, and that order is load-bearing. The two cannot
/// be one statement and the callers are two processes, so a job that closes between the
/// reads is either counted twice or counted not at all. This one first makes it twice: the
/// cap comes out too small and the run reads fewer patterns today. The other way round is a
/// cap that was exceeded.
pub fn spend_in_flight(db: &Db, day: &str, org_id: i64) -> Result<f64> {
    Ok(db
        .live_job_logs(day, org_id, RUNNING, WAITING)?
        .iter()
        .filter_map(|log| spent_so_far(log))
        .sum())
}

/// The number on an `ESTIMATE` line, if it is one that can be shown to someone.
///
/// `f64` will read `nan` and `inf` out of a string quite happily, and serde_json writes
/// both as `null`, so a quote that parses is not yet a quote the browser can price. A
/// negative one is worse than either: it parses, it serialises, and it reaches the go
/// button looking like money. `money` below is the only place either question is asked, so
/// that what the supervisor parks on and what the API answers with are the same judgement.
fn price(rest: &str) -> Option<f64> {
    money(rest.trim().parse().ok()?)
}

/// A number that can stand for money: finite, and not negative.
///
/// Both halves of the engine's arithmetic go through this — the price the brain quotes on
/// its way in, and the cost it reports on its way out — so that `price`'s claim above is
/// true of the result as well as the quote. A quote it refuses parks nothing; a cost it
/// refuses is booked at the quote instead (S-57).
fn money(usd: f64) -> Option<f64> {
    (usd.is_finite() && usd >= 0.0).then_some(usd)
}

/// What a brain that failed says it was billed, off the last line it printed.
///
/// `None` is not zero here and the difference is the point: it means the brain never said,
/// which is what a process that was killed leaves behind. `Some(0.0)` means it said so, and
/// a brain that stopped before reaching a model does say so. Only the number is read — the
/// complaint that came with it is on stderr and already in the job's log, and an exception
/// message can carry the prompt and the model's raw reply into a column the browser reads.
fn spent(last: Option<&str>) -> Option<f64> {
    let value: Value = serde_json::from_str(last?).ok()?;
    money(value.get("usd").and_then(Value::as_f64)?)
}

// --- what it has spent so far -----------------------------------------------------------

/// The last running total the child announced, kept where the supervisor can reach it.
///
/// S-58 books a failed job at the last line it printed, and a killed one prints none — no
/// last line, no figure, and `sync.rs` works out the rest of the day's budget by subtracting
/// a ledger this job never reached. The brain says the same number on stderr as it goes
/// (`cost.announce`), and this is where the engine keeps it.
///
/// Held rather than read back out of the log for the reason `Outcome::Ran` carries its
/// quote: the line is parsed once, on its way past, and a second reading is a second copy
/// to fall out of step with the first. It is also the only copy that survives `LOG_BYTES` —
/// a child loud enough to fill its log still has its spend counted.
#[derive(Clone)]
struct Tally(Arc<Mutex<Option<f64>>>);

impl Tally {
    fn new() -> Self {
        Tally(Arc::new(Mutex::new(None)))
    }

    /// Take the figure off a line if it is one, and if it is money. `price` is the same
    /// check the quote goes through, so a `nan`, an `inf` or a negative total is no more
    /// bookable coming out than going in.
    fn heard(&self, line: &str) {
        if let Some(usd) = line.trim().strip_prefix(SPENT).and_then(price) {
            *lock(&self.0) = Some(usd);
        }
    }

    fn last(&self) -> Option<f64> {
        *lock(&self.0)
    }
}

/// What to book for a child that printed no last line, and what to say about it.
///
/// Three answers and they are three different claims, which is S-58's rule applied one
/// process-death further out: a figure the brain reported, a reported nothing, and no report
/// at all. Only the first is money; the other two are both zero and are not the same zero,
/// so the line says which.
fn announced(reported: Option<f64>) -> (f64, String) {
    match reported {
        Some(usd) if usd > 0.0 => (
            usd,
            format!(
                "the ${usd:.4} it had reported spending by then has been booked, and \
                 anything it spent after that is lost"
            ),
        ),
        Some(_) => (0.0, "it had reported spending nothing by then".to_string()),
        None => (
            0.0,
            "it reported nothing on the way either, so nothing could be booked for it"
                .to_string(),
        ),
    }
}

// --- what a dead engine left behind -----------------------------------------------------

/// Close out every job whose process died while it was still live, booking what each one
/// had said it spent.
///
/// Run once, at the boot of a server, against rows written by a process that is gone. Two
/// things are wrong with a row like that and only one of them was ever fixed: it holds one
/// of `MAX_LIVE` slots for ever, and — the S-64 defect — the money the run had already
/// spent was never written down. The supervisor that would have booked it is what died.
///
/// A boot and not a signal handler, deliberately. A handler covers only the deaths that are
/// polite, and the figure is already somewhere that survives all of them: the brain
/// announced it on stderr per wave (S-62) and the engine wrote it into the job's log, in
/// this database. Reading durable state back covers Ctrl-C, a `SIGKILL`, a stopped
/// container and a power cut with one mechanism, and promises nothing at exit.
///
/// Errors stop the sweep rather than being collected. Everything here is SQLite refusing a
/// statement against a database the caller is about to serve from, which will refuse the
/// next row for the same reason — and the caller's sentence about what an unswept queue
/// costs an operator is already the right thing to say about a sweep that stopped early.
pub fn abandon(db: &Db, now: &str) -> Result<usize> {
    let left = db.jobs_left_behind(RUNNING, WAITING)?;
    for job in &left {
        let (usd, said) = match (job.org_id, spent_so_far(&job.log)) {
            // Money is booked against an org, and a row with no org has nowhere to put it.
            // A cost written on a row that no ledger counted is this step's own defect one
            // layer in, so the figure is said and not booked.
            (None, Some(usd)) => (
                0.0,
                format!(
                    "the process running this job is gone. It had reported spending \
                     ${usd:.4}, and this row carries no org, so there is nowhere to book it"
                ),
            ),
            (_, reported) => {
                let (usd, said) = announced(reported);
                (usd, format!("the process running this job is gone; {said}"))
            }
        };
        // Into the log as well as onto the row, the way `finish` writes its note. The row
        // is the copy the browser headlines and the copy that lands or does not land with
        // the booking it describes; this one is the trail a person scrolls, where the
        // sentence belongs at the end of everything that led to it.
        let _ = db.append_job_log(job.id, &said);
        // The org the ledger is not written to when there is none: every arm above that
        // can reach a missing org books zero, and `finish_job` writes the ledger only for
        // a cost above zero, so this stands in for an org that is never asked for.
        db.finish_job(
            job.id,
            Ending {
                status: ABANDONED,
                output: None,
                cost_usd: usd,
                org_id: job.org_id.unwrap_or(0),
                note: Some(&said),
                finished_at: now,
            },
        )?;
    }
    Ok(left.len())
}

// --- the stop ---------------------------------------------------------------------------

/// Asked to stop, shared between whoever asked and the thread that can do it.
///
/// A flag and not a channel, for the reason the go is a channel and this is not: the go is
/// an answer the child is blocked waiting for and has to be handed to it, and this is a
/// decision about the child that the child is never told. The watchdog reads it on the tick
/// it already wakes for.
///
/// Set once and never cleared. A stop asked twice is asked once — the second `ask` finds it
/// already set and says so, which is what makes `cancel` answer `false` for the second click
/// the way `tell` does.
#[derive(Clone)]
struct Halt(Arc<Mutex<bool>>);

impl Halt {
    fn new() -> Self {
        Halt(Arc::new(Mutex::new(false)))
    }

    /// Ask for the stop. `false` if somebody already had.
    fn ask(&self) -> bool {
        let mut asked = lock(&self.0);
        !std::mem::replace(&mut *asked, true)
    }

    fn asked(&self) -> bool {
        *lock(&self.0)
    }
}

// --- the clock ------------------------------------------------------------------------

/// When the child has to have said something by, shared with everything that hears it.
///
/// `None` is the clock stopped, and there is exactly one interval it is stopped for: a
/// labelling job parked on its go, which `GO_WAIT` bounds already and where silence is the
/// analyst's, not the child's.
#[derive(Clone)]
struct Deadline {
    at: Arc<Mutex<Option<Instant>>>,
    limit: Duration,
}

impl Deadline {
    fn new(limit: Duration) -> Self {
        Deadline {
            at: Arc::new(Mutex::new(Some(Instant::now() + limit))),
            limit,
        }
    }

    /// The child said something, so it is alive and the clock starts again from here. Called
    /// for every line off either pipe, which is what makes this a bound on silence rather
    /// than on how much work a job is allowed to be.
    fn heard(&self) {
        *lock(&self.at) = Some(Instant::now() + self.limit);
    }

    /// Parked. Stop counting until there is something to count again.
    fn held(&self) {
        *lock(&self.at) = None;
    }

    fn passed(&self) -> bool {
        matches!(*lock(&self.at), Some(at) if Instant::now() >= at)
    }
}

// --- the supervisor -------------------------------------------------------------------

/// What came back from the conversation with the child, before its exit status is known.
enum Outcome {
    /// It ran to the end of its stdout. `last` is the last non-empty line, which is where
    /// the brain puts its result; `quote` is the price it put on an `ESTIMATE` line before
    /// it started, kept because `classify` books that when the result carries no price of
    /// its own. Carried rather than read back out of the log: `converse` has already parsed
    /// and checked this number, and a second reading is a second copy to fall out of step.
    Ran {
        last: Option<String>,
        quote: Option<f64>,
    },
    /// Nobody approved the price in time, so the child was killed.
    Expired,
    /// Somebody looked at the price and said no, so the child was killed. The same cost as
    /// `Expired` — nothing — reached faster and on purpose.
    Declined,
}

/// Own one child from spawn to row. Runs on its own thread; every failure here ends as a
/// `failed` job carrying the reason, because a thread has nowhere else to put one.
fn supervise(jobs: &Jobs, records: Records, id: i64, spawn: Spawn) {
    let db = records.db;
    let mut child = match command(&spawn).spawn() {
        Ok(child) => child,
        Err(e) => {
            // The common one, and worth naming precisely: the brain is not installed, or
            // `GRAPHIFY_BRAIN` points at something that is not there.
            let said = format!("could not start {}: {e}", spawn.binary);
            finish(records, id, FAILED, None, 0.0, spawn.org, &said);
            return;
        }
    };

    // Taken here rather than in `converse` so that what is left of the child is only the
    // handle to wait on and kill, which is what lets the watchdog hold it while the
    // conversation is still going on.
    let pipes = match take_pipes(&mut child) {
        Ok(pipes) => pipes,
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            finish(records, id, FAILED, None, 0.0, spawn.org, &format!("{e:#}"));
            return;
        }
    };

    let deadline = Deadline::new(jobs.limit);
    let tally = Tally::new();
    let halt = Halt::new();
    let child = Arc::new(Mutex::new(child));
    let watch = watchdog(Arc::clone(&child), deadline.clone(), halt.clone());
    // Registered once the thread that would act on a stop is running, and taken back out
    // below before the row is written. A job in this map is one a stop can still do
    // something about, which is the same claim the parked map makes about a go.
    jobs.live_from(id, halt);

    let outcome = converse(jobs, db, id, &spawn, pipes, &deadline, &tally);
    if outcome.is_err() {
        let _ = lock(&child).kill();
    }
    // Reaped whatever happened: a child nobody waits on is a zombie, including the one
    // just killed for expiring, for going quiet, or because somebody said stop.
    let status = reap(&child);
    let why = watch.stop();
    // Out of the map before the row is written, so a stop that arrives after this job is
    // finished is refused rather than answered for a child that is already gone.
    jobs.live_until(id);

    match outcome {
        // Somebody stopped it. Said before the plumbing's own account of what that did to
        // the pipes, and before the silence arm, because a child killed on purpose stops
        // saying things immediately afterwards and the reason it stopped is not that.
        _ if why == Some(Killed::Asked) => {
            let (usd, said) = announced(tally.last());
            let note = format!("this job was stopped while it was working; {said}");
            finish(records, id, STOPPED, None, usd, spawn.org, &note)
        }
        // A child killed for saying nothing reaches this through whichever end of the
        // conversation the kill broke, and the limit is why it ended either way. Said before
        // the plumbing's own account of it, which is a closed pipe and true but not the
        // reason anybody needs.
        _ if why == Some(Killed::Silence) => {
            let (usd, said) = announced(tally.last());
            let note =
                format!("the brain said nothing for {:?} and was stopped; {said}", jobs.limit);
            finish(records, id, FAILED, None, usd, spawn.org, &note)
        }
        Err(e) => {
            let (usd, said) = announced(tally.last());
            finish(records, id, FAILED, None, usd, spawn.org, &format!("{e:#}; {said}"))
        }
        Ok(Outcome::Expired) => finish(
            records,
            id,
            EXPIRED,
            None,
            0.0,
            spawn.org,
            "nobody approved the price in time, so this was stopped before it read anything",
        ),
        // `expired` and not a status of its own: the row already means killed unspent, and
        // a second word for that would differ only in how fast it arrived. The reason line
        // is where the difference belongs.
        Ok(Outcome::Declined) => finish(
            records,
            id,
            EXPIRED,
            None,
            0.0,
            spawn.org,
            "the price was turned down, so this was stopped before it read anything",
        ),
        Ok(Outcome::Ran { last, quote }) => {
            let ok = matches!(status, Ok(s) if s.success());
            classify(records, id, &spawn, ok, last.as_deref(), quote, tally.last())
        }
    }
}

fn command(spawn: &Spawn) -> Command {
    let mut cmd = Command::new(&spawn.binary);
    cmd.arg(spawn.kind.as_str())
        .arg("--db")
        .arg(&spawn.db_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (var, key) in &spawn.keys {
        // The one place a key leaves the store. It goes into the child's environment and
        // never onto the command line above: `ps` shows an argv to everyone on the box.
        cmd.env(var, key.expose());
    }
    cmd
}

/// Wait for the child to be gone, without holding the lock while doing it.
///
/// `Child::wait` blocks until the process dies, and the thread that would kill one that
/// never does needs the same handle to do it. Polling gives the lock back between looks, so
/// the watchdog can still fire on a child that closed its pipes and then hung about.
fn reap(child: &Mutex<Child>) -> std::io::Result<ExitStatus> {
    loop {
        match lock(child).try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => thread::sleep(WATCH_TICK),
            Err(e) => return Err(e),
        }
    }
}

/// The three pipes, off the child and into the conversation's hands.
struct Pipes {
    stdin: ChildStdin,
    stdout: ChildStdout,
    stderr: ChildStderr,
}

fn take_pipes(child: &mut Child) -> Result<Pipes> {
    Ok(Pipes {
        stdin: child.stdin.take().context("the child has no stdin")?,
        stdout: child.stdout.take().context("the child has no stdout")?,
        stderr: child.stderr.take().context("the child has no stderr")?,
    })
}

/// Why a child was killed. Two reasons, and the row's sentence is not the same for both: a
/// brain that went quiet was stopped *for* something, and one a person stopped was not.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Killed {
    /// It said nothing for `RUN_LIMIT` (S-61).
    Silence,
    /// Somebody asked it to stop (S-63).
    Asked,
}

/// A thread that kills the child once it has been quiet for too long, or once somebody has
/// asked for it to be stopped.
///
/// It is the only thing in this file that touches the child while the conversation is still
/// going: the reads block, so nothing on the supervisor's own thread can notice a silence it
/// is part of, and nothing on it can take an instruction while it is part of one either. The
/// kill closes both pipes, the blocked read sees end-of-file, and the supervisor unwinds
/// through the path it already has for a child that died.
///
/// The two reasons are one loop because they are one question asked on one tick — is there a
/// reason to kill this child yet — and a second thread asking the other half of it would be
/// a second thread racing for the same lock to do the same thing.
fn watchdog(child: Arc<Mutex<Child>>, deadline: Deadline, halt: Halt) -> Watch {
    let done = Arc::new(Mutex::new(false));
    let killed = Arc::new(Mutex::new(None));
    let (over, fired) = (Arc::clone(&done), Arc::clone(&killed));
    let handle = thread::spawn(move || {
        while !*lock(&over) {
            // Asked first. A run stopped on the same tick its silence ran out was stopped,
            // and the sentence a person reads about a button they pressed should be about
            // the button.
            let why = if halt.asked() {
                Some(Killed::Asked)
            } else if deadline.passed() {
                Some(Killed::Silence)
            } else {
                None
            };
            if let Some(why) = why {
                // Killed under the same lock that `supervise` waits under, so a child that
                // finished on its own between the two lines is reaped and not signalled.
                let mut child = lock(&child);
                if matches!(child.try_wait(), Ok(None)) {
                    let _ = child.kill();
                    *lock(&fired) = Some(why);
                }
                return;
            }
            thread::sleep(WATCH_TICK);
        }
    });
    Watch {
        done,
        killed,
        handle,
    }
}

/// The watchdog's end of things: told to stop, and asked what it did first.
struct Watch {
    done: Arc<Mutex<bool>>,
    killed: Arc<Mutex<Option<Killed>>>,
    handle: thread::JoinHandle<()>,
}

impl Watch {
    /// Wind the thread up and answer whether it killed the child, and why. Joined rather than
    /// left to finish on its own, so the answer is the whole answer: a watchdog still
    /// deciding is one whose verdict would arrive after the row was written.
    fn stop(self) -> Option<Killed> {
        *lock(&self.done) = true;
        let _ = self.handle.join();
        *lock(&self.killed)
    }
}

/// Write the request, read the answer, and stop at the price if this kind stops there.
fn converse(
    jobs: &Jobs,
    db: &Arc<Mutex<Db>>,
    id: i64,
    spawn: &Spawn,
    pipes: Pipes,
    deadline: &Deadline,
    tally: &Tally,
) -> Result<Outcome> {
    let Pipes {
        mut stdin,
        stdout,
        stderr,
    } = pipes;

    // stderr gets a thread of its own. `PROGRESS` lines and tracebacks both come down it,
    // and a supervisor blocked on stdout while the child fills its stderr pipe is a
    // deadlock with both sides politely waiting.
    let log = Arc::clone(db);
    let redact = spawn.redact.clone();
    let heard = deadline.clone();
    let told = tally.clone();
    let logger = thread::spawn(move || drain(&log, id, stderr, &redact, &heard, &told));

    writeln!(stdin, "{}", spawn.body).context("writing the request to the brain")?;
    stdin.flush()?;
    // Everything but a labelling job has said all it is going to say. Closing stdin is how
    // `plan` and `clarify`, which read to end-of-file, learn that.
    let mut stdin = spawn.kind.waits_for_go().then_some(stdin);

    let mut last = None;
    // The last quote seen, which is what `estimate` reads back out of the log for the
    // browser: one function printing two of these means the second one.
    let mut quote = None;
    for line in BufReader::new(stdout).lines() {
        let line = line.context("reading the brain's answer")?;
        deadline.heard();
        if let Some(rest) = line.strip_prefix(ESTIMATE) {
            // Read before anything is written or parked on. A quote nobody can read back
            // is not a shown cost, and the go is what it stands in front of.
            quote = Some(price(rest).with_context(|| {
                // Scrubbed and cut short, because this reason is appended to the job's log
                // by `finish` and the text it quotes was written by something holding the
                // keys. Whatever the brain printed here, it was not a price, so there is
                // no telling what it was.
                let said: String = spawn
                    .redact
                    .scrub(rest.trim())
                    .chars()
                    .take(LOG_LINE_CHARS)
                    .collect();
                format!("the brain quoted {said:?}, which is not a price")
            })?);
            // The price goes in the log rather than a column: it is something the brain
            // said, and `estimate` reads it back from there. Which is why this one write
            // is checked where `append` does not bother — if the quote is not on record,
            // the job that would park on it has nothing to show.
            lock(db)
                .append_job_log(id, &spawn.redact.scrub(&line))
                .context("writing the brain's quote to the job's log")?;
            if let Some(stdin) = stdin.take() {
                match park(jobs, db, id, deadline)? {
                    Some(Verdict::Go) => go(stdin)?,
                    // Both of these drop `stdin` unwritten and return, and `supervise`
                    // kills the child on the way out. It is holding a request it has read
                    // and a price it has quoted, and it has read no call to make either of
                    // them cost anything.
                    Some(Verdict::No) => return Ok(Outcome::Declined),
                    None => return Ok(Outcome::Expired),
                }
            }
            continue;
        }
        if !line.trim().is_empty() {
            last = Some(line);
        }
    }
    let _ = logger.join();
    Ok(Outcome::Ran { last, quote })
}

/// Block until this job is told to go, or until nobody has told it for [`GO_WAIT`].
fn park(jobs: &Jobs, db: &Arc<Mutex<Db>>, id: i64, deadline: &Deadline) -> Result<Option<Verdict>> {
    let (tx, rx) = sync_channel(1);
    jobs.lock().insert(id, tx);
    lock(db).set_job_status(id, WAITING)?;
    // The one silence that is not the child's. This interval is somebody reading a plan
    // table and thinking about it, `GO_WAIT` is what bounds it, and a second clock over the
    // same wait would only make the shorter of the two the real one.
    deadline.held();

    let mut said = rx.recv_timeout(jobs.wait).ok();
    if said.is_none() {
        // Take the sender back before giving up, then look once more. An answer that
        // arrived while the wait was timing out took the sender out of the map under that
        // lock and put its verdict in the channel, and it would be a strange thing to drop.
        // These two lines are exhaustive because `tell` holds one guard: either this wins
        // the lock and takes the sender, and every later click is refused, or the click
        // won it and the verdict is here to be read.
        jobs.lock().remove(&id);
        said = rx.try_recv().ok();
    }
    // Only a go changes the row. A no leaves it `waiting` for the moment it takes
    // `supervise` to write `expired` over it, which is the same moment a timeout takes.
    if said == Some(Verdict::Go) {
        lock(db).set_job_status(id, RUNNING)?;
    }
    // Started again whatever the answer: a no and a timeout both end in a kill, and the
    // clock costs nothing on the way there. What matters is that a go does not leave it off.
    deadline.heard();
    Ok(said)
}

/// Say the word, then close stdin so the child knows there is no more of it coming.
fn go(mut stdin: std::process::ChildStdin) -> Result<()> {
    writeln!(stdin, "GO").context("sending the go to the brain")?;
    stdin.flush()?;
    Ok(())
}

/// Copy the child's stderr into its log, line by line, while it is still running.
fn drain(
    db: &Arc<Mutex<Db>>,
    id: i64,
    stderr: ChildStderr,
    redact: &Redact,
    deadline: &Deadline,
    tally: &Tally,
) {
    let mut written = 0usize;
    for line in BufReader::new(stderr).lines() {
        let Ok(line) = line else { return };
        // Before the cap, and deliberately: a child looping on stderr has its lines dropped
        // but is plainly not the child this clock is for.
        deadline.heard();
        // Before the cap as well, and for a second reason: what the engine books for a
        // child that is killed must not depend on how much the child said first.
        tally.heard(&line);
        // Past the cap the pipe is still read and the line is dropped. Stopping the read
        // instead would fill the pipe and block the child for ever.
        if written >= LOG_BYTES {
            continue;
        }
        let line: String = redact.scrub(&line).chars().take(LOG_LINE_CHARS).collect();
        written += line.len() + 1;
        append(db, id, &line);
    }
}

/// Turn an exit status and a last line into a finished row.
///
/// `quote` is what the brain priced this job at before it started, and it is what a result
/// that carries no price of its own is booked at.
fn classify(
    records: Records,
    id: i64,
    spawn: &Spawn,
    ok: bool,
    last: Option<&str>,
    quote: Option<f64>,
    reported: Option<f64>,
) {
    // Scrubbed here as well as in the log: a result the brain printed goes into a column
    // the browser reads, and it was written by something that had the keys.
    let last = last.map(|text| spawn.redact.scrub(text));
    let last = last.as_deref();
    if !ok {
        // A brain that dies before it reaches a model has spent nothing, and that is nearly
        // every way one dies: no key, a bad request, a `--db` that is not there. The one
        // that happens afterwards is a model answer the brain cannot coerce, which is not a
        // retryable error — so the response the provider billed for is never sent again and
        // this is the only place it can be counted. `cli.run` prints what the process was
        // billed as its last line on the way out; the brain's own complaint is on stderr and
        // already in the log, so there is nothing to add to it but the money and the verdict.
        let (usd, note) = match spent(last) {
            Some(usd) if usd > 0.0 => (
                usd,
                format!("this job failed after spending ${usd:.4}, which has been booked"),
            ),
            // The brain said it spent nothing, and `db.rs`'s `add_spend` writing no ledger
            // row for that is right. Nothing to announce: a job that failed for free is what
            // a reader already assumes a failed job did.
            Some(_) => (0.0, String::new()),
            // It did not get far enough to say, which a killed process never does. Zero is
            // the only number available and it is not the same claim as the arm above, so
            // the log says which one this is (S-58).
            None => {
                let (usd, said) = announced(reported);
                (usd, format!("this job failed without saying what it had spent; {said}"))
            }
        };
        finish(records, id, FAILED, last, usd, spawn.org, &note);
        return;
    }
    let Some(text) = last else {
        finish(
            records,
            id,
            FAILED,
            None,
            0.0,
            spawn.org,
            "the brain exited cleanly and printed no result",
        );
        return;
    };
    match serde_json::from_str::<Value>(text) {
        // `usd` is what the brain says it spent, and all six functions report it. What is
        // booked when one of them does not is the price it quoted, because zero is not a
        // spare value: it is the right answer for a `daily` run in free mode and for a
        // labelling run the cap stopped, and `db.rs`'s `add_spend` writes no ledger row for
        // a job that cost nothing. Putting an unknown cost into that value is a model call
        // the day's ledger has no record of, which is the second Must-never — `sync.rs`
        // works out what is left of the day by subtracting that ledger from the cap.
        //
        // `serde_json` refuses `NaN`, `Infinity` and an out-of-range number at the parse
        // above, which is the arm below; so what `money` is left asking of a result is the
        // sign, and a negative one would otherwise be written into the row and shown to the
        // browser as what this job cost.
        Ok(value) => {
            let said = value.get("usd").and_then(Value::as_f64).and_then(money);
            let (usd, note) = match (said, quote) {
                (Some(usd), _) => (usd, String::new()),
                (None, Some(quote)) => (
                    quote,
                    format!(
                        "this job did not say what it cost, so it is booked at the \
                         ${quote:.4} it quoted"
                    ),
                ),
                // The one kind that quotes nothing is `daily`, which D-8 gives a cap
                // instead of a click. There is no number to fall back on, so the zero
                // stands and says so rather than passing for a job that was free.
                (None, None) => (
                    0.0,
                    "this job did not say what it cost and quoted no price either, so \
                     nothing could be booked for it"
                        .to_string(),
                ),
            };
            // Still `done`. The output parsed and the work is in it; failing a job that has
            // already been paid for loses the work without recovering the money.
            match spawn.checks {
                Some(pattern) => finish_check(records, id, spawn, pattern, text, usd, &note),
                None => finish(records, id, DONE, Some(text), usd, spawn.org, &note),
            }
        }
        Err(e) => finish(
            records,
            id,
            FAILED,
            Some(text),
            0.0,
            spawn.org,
            &format!("the brain exited cleanly and its last line was not JSON: {e}"),
        ),
    }
}

/// Close the row out and book what it cost, which is one write and not two: a job that
/// reads `done` is a job whose cost has already been counted against its org, and
/// `finish_job` holds that in a transaction rather than in the order of two statements.
///
/// A close that fails leaves the row untouched, which is to say `running`. That is the
/// truthful state for a job whose ending was never recorded, `abandon_live_jobs` sweeps it
/// at the next boot, and it is the one thing this must never be: a `done` row carrying a
/// cost that no ledger counted, which would raise the day's cap by exactly that much.
fn finish(
    records: Records,
    id: i64,
    status: &str,
    output: Option<&str>,
    usd: f64,
    org: i64,
    note: &str,
) {
    // One reading of the clock, not two. The ledger is keyed by the day and the row by the
    // instant, and taking them from separate calls is how a job that finishes at midnight
    // books its cost against one day and closes on another.
    let now = crate::now();
    let db = lock(records.db);
    // An empty note is not an empty sentence. `classify` leaves it empty for the one
    // ending the engine has nothing to add to — a brain that raised, said what it spent
    // and exited — and that silence is what leaves the brain's own complaint as the thing
    // the browser headlines. `None` on the row carries it; an empty string would not.
    let note = (!note.is_empty()).then_some(note);
    // Twice, on purpose, and from one variable so there is nothing to fall out of step
    // with. The row is what the browser reads and the only copy that lands in the same
    // transaction as the money it explains; the log is the chronological trail, where the
    // sentence reads in the order it happened and can be lost without costing the booking.
    if let Some(note) = note {
        let _ = db.append_job_log(id, note);
    }
    let end = Ending {
        status,
        output,
        cost_usd: usd,
        org_id: org,
        note,
        finished_at: &now,
    };
    if let Err(e) = db.finish_job(id, end) {
        unclosed(records, &db, id, &e);
    }
}

/// Close out a check that ran to its end: what `finish` does for a `done` row, and with
/// it the agreement the check was started to measure (S-155).
///
/// The record used to be a request the browser sent after this one was over — the third
/// of three, and the only one that could be lost with the money already spent. Here it is
/// part of the ending: measured under the lock that is about to write it, and written in
/// the transaction that closes the row, so there is no moment at which the job reads
/// `done` and its figure is still to come.
///
/// The measurement can be refused — the pattern lost its rule while the job ran, the cap
/// stopped the run before it labelled a call, retention took every call it read — and a
/// measurement can fail to land. Neither is allowed to cost the close. The row is then
/// closed the way any other `done` row is, with a sentence saying that nothing was written
/// and why; the labels stay in `output`, and `POST /api/patterns/{id}/agreement` still
/// takes them. A paid job left open because a figure would not write would be the one
/// thing `finish` exists to prevent, arrived at from a new direction.
fn finish_check(
    records: Records,
    id: i64,
    spawn: &Spawn,
    pattern: i64,
    output: &str,
    usd: f64,
    note: &str,
) {
    let now = crate::now();
    let db = lock(records.db);
    // The check's own clause opens the sentence, and what `classify` had to say about the
    // cost follows it. In that order because the opening is what tells a reader — the
    // screen among them — which of the two endings this was.
    let with_cost = |said: String| match note {
        "" => said,
        note => format!("{said}; {note}"),
    };
    let labelled = copy::Labelled {
        job: id,
        org: Some(spawn.org),
        asked: Some(&spawn.body),
        output: Some(output),
    };

    let why = match copy::measure(&db, pattern, &labelled) {
        Ok(measured) => {
            let said = with_cost(measured.said());
            let end = done(output, usd, spawn.org, &said, &now);
            match db.finish_check(id, end, &measured.agreement()) {
                Ok(()) => {
                    // After the commit and not before it, unlike `finish`: until then the
                    // sentence is a claim, and the log is not rolled back with the rest.
                    let _ = db.append_job_log(id, &said);
                    return;
                }
                Err(e) => format!("{e:#}"),
            }
        }
        Err(refused) => refused.to_string(),
    };

    let said = with_cost(copy::unwritten(pattern, &why));
    match db.finish_job(id, done(output, usd, spawn.org, &said, &now)) {
        // After the commit here too: "kept in this job" is only true of a row that closed.
        Ok(()) => {
            let _ = db.append_job_log(id, &said);
        }
        Err(e) => unclosed(records, &db, id, &e),
    }
}

/// The ending of a job that did its work: `done`, holding what it printed.
fn done<'a>(output: &'a str, usd: f64, org: i64, note: &'a str, at: &'a str) -> Ending<'a> {
    Ending {
        status: DONE,
        output: Some(output),
        cost_usd: usd,
        org_id: org,
        note: Some(note),
        finished_at: at,
    }
}

/// Say that a row could not be closed, everywhere that can still be told.
fn unclosed(records: Records, db: &Db, id: i64, e: &anyhow::Error) {
    // What it costs, and not only what failed. The row is still `running`, which is
    // truthful and is also one of the four live slots, and nothing frees it before the
    // next boot's sweep. S-40's lesson, applied where it is now due: this sentence is
    // read by a person on the notices board, and an operator told that a statement
    // failed has not been told that a slot is gone until a restart.
    let said = format!(
        "could not close this job out: {e:#}. It stays `running` and holds one of \
         the {MAX_LIVE} job slots until graphify is started again."
    );
    // The board is pushed with the database lock still held, which is safe in the one
    // direction it has to be: nothing anywhere takes the board first and the database
    // second, because the only other reader of the board is a handler that reads it
    // and nothing else.
    //
    // Three ways of saying so, and only the first is not best-effort. The board is in
    // memory, so it is the one that does not depend on the part that is broken; stderr
    // is where `cli` already sends what the operator has to see; the log lives in the
    // database that just refused a write. None is scrubbed and none needs to be: this
    // error comes from SQLite about its own statement, not from the brain about its
    // output, which is the difference S-37 had to learn the hard way.
    records.notices.push(format!("job {id}: {said}"));
    eprintln!("job {id}: {said}");
    let _ = db.append_job_log(id, &said);
}

fn append(db: &Arc<Mutex<Db>>, id: i64, line: &str) {
    let _ = lock(db).append_job_log(id, line);
}

/// A poisoned lock means another handler panicked mid-statement, which SQLite survives —
/// the same reasoning `server::App::db` gives.
fn lock<T>(held: &Mutex<T>) -> MutexGuard<'_, T> {
    held.lock().unwrap_or_else(|e| e.into_inner())
}

// --- the map and the channel, under one lock ------------------------------------------
//
// The first tests inside `engine/src`, and here rather than in `engine/tests/jobs.rs`
// because the thing they are about is a private map and a private channel that no server
// exposes. This is not the seam S-42 refused: nothing here is compiled into the binary and
// no production call grows a hook — the module is being asked about its own inside.

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    const ID: i64 = 7;

    /// How long to keep looking, once the click is known to have started. Spins, not
    /// milliseconds: what this waits for is a lock that is either taken or not, and a
    /// bound only so a mistake here fails the test instead of wedging CI.
    const LOOKS: usize = 5_000_000;

    /// The whole step in one probe. A channel that is already full makes `send` block, and
    /// a blocked send is the gap between the removal and the send held open for as long as
    /// the test likes — no clock, no race, no luck. Under one guard the click is blocked
    /// still holding the map, so nobody else can take it; under two it is blocked having
    /// let the map go, and `park`'s salvage would find neither a sender nor a verdict and
    /// expire a job that `/go` has already answered 200 for.
    #[test]
    fn a_click_that_cannot_finish_does_not_let_go_of_the_map() {
        let jobs = Arc::new(Jobs::new());
        let (tx, rx) = sync_channel(1);
        // The one place in the channel, taken. Nothing in the engine can do this — a job
        // has one sender and it is removed by whoever sends — which is the same fact that
        // makes a send under the lock safe there and makes this probe possible here.
        tx.send(Verdict::No).unwrap();
        jobs.lock().insert(ID, tx);

        let started = Arc::new(AtomicBool::new(false));
        let click = thread::spawn({
            let (jobs, started) = (Arc::clone(&jobs), Arc::clone(&started));
            move || {
                started.store(true, Ordering::Release);
                jobs.go(ID)
            }
        });

        while !started.load(Ordering::Acquire) {
            std::hint::spin_loop();
        }
        for _ in 0..LOOKS {
            if let Ok(waiting) = jobs.waiting.try_lock() {
                assert!(
                    waiting.contains_key(&ID),
                    "the map was let go of between the removal and the send"
                );
            }
            std::hint::spin_loop();
        }

        // Make room, and the click that has been blocked all this time finishes.
        assert_eq!(rx.recv(), Ok(Verdict::No));
        assert!(click.join().unwrap(), "the click did not answer the job");
        assert_eq!(rx.recv(), Ok(Verdict::Go));
    }

    /// The guard the probe above rests on: the removal really happens. A `tell` that only
    /// looked the sender up and never took it out would hold the map for the whole of its
    /// send and pass that test every time, having never let go of anything — so this is
    /// the test that says a job is answered once and then is nobody's.
    ///
    /// The channel is drained between the two clicks on purpose. A second answer has to be
    /// refused, not merely blocked: with the verdict still sitting in the buffer a `tell`
    /// that never removed would stall on a full channel instead of failing here, and a
    /// test that hangs says less than a test that fails.
    #[test]
    fn only_the_first_click_answers_a_job() {
        let jobs = Jobs::new();
        let (tx, rx) = sync_channel(1);
        jobs.lock().insert(ID, tx);

        assert!(jobs.go(ID));
        assert_eq!(rx.try_recv(), Ok(Verdict::Go));
        assert!(!jobs.go(ID), "a second click answered the job again");
        assert!(!jobs.stop(ID), "a no answered a job that had already gone");
        assert!(rx.try_recv().is_err(), "a job was answered twice");
    }

    /// A job nobody parked is nobody's to answer, which is the `false` `go_job` turns into
    /// its 409 and the same `false` `park` guarantees once it has taken its sender back.
    #[test]
    fn a_job_that_is_not_parked_is_refused() {
        let jobs = Jobs::new();
        assert!(!jobs.go(ID));
        assert!(!jobs.stop(ID));
    }
}
