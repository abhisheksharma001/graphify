//! SQLite storage. Opens the file, runs migrations, and writes the two row
//! shapes the sync path produces. No ORM: plain SQL, one statement per helper.

use anyhow::{bail, Context, Result};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Row};
use rusqlite_migration::{Migrations, M};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

const INIT: &str = include_str!("../migrations/0001_init.sql");
const GLOBAL_SECRETS: &str = include_str!("../migrations/0002_global_secrets.sql");
const JOBS_ORG: &str = include_str!("../migrations/0003_jobs_org.sql");
const JOBS_NOTE: &str = include_str!("../migrations/0004_jobs_note.sql");
const CALL_ORG_KEY: &str = include_str!("../migrations/0005_call_org_key.sql");
const COST_PLATFORM: &str = include_str!("../migrations/0006_cost_platform.sql");
const TURN_LATENCIES_MS: &str = include_str!("../migrations/0007_turn_latencies_ms.sql");
const COST_CURRENCY: &str = include_str!("../migrations/0008_cost_currency.sql");

/// How long an open connection waits for another one to let go before giving up. Long
/// enough to cover any statement this file runs; short enough that a genuinely stuck
/// writer is reported as an error rather than as a request that never returns.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// Where the DB lives when the caller does not say: `$GRAPHIFY_DB`, else `data/graphify.db`.
pub fn default_path() -> PathBuf {
    match std::env::var_os("GRAPHIFY_DB") {
        Some(p) => PathBuf::from(p),
        None => PathBuf::from("data/graphify.db"),
    }
}

/// One org row, as `list_orgs` returns it. Serialised straight to the API: an org holds
/// no secret, only the name and the retention settings.
#[derive(Debug, serde::Serialize)]
pub struct Org {
    pub id: i64,
    pub name: String,
    pub provider: Option<String>,
    pub keep_days: Option<i64>,
    pub max_calls: Option<i64>,
    pub created_at: Option<String>,
}

/// A `jobs` row, as the API reports one.
///
/// `input`, `output` and `log` stay as the text they were written as. What the brain
/// printed is stored unedited, so a row read back months later says what the brain
/// answered rather than what today's engine would make of it.
#[derive(Debug)]
pub struct Job {
    pub id: i64,
    pub kind: String,
    pub status: String,
    pub input: Option<String>,
    pub output: Option<String>,
    pub cost_usd: f64,
    pub log: String,
    /// What the engine said about this ending, if it said anything.
    ///
    /// `None` while the job runs, and `None` for an ending the engine had nothing to add
    /// to — a brain that raised, said what it had spent and exited on its own. That
    /// silence is the point and not a spare value: it is what leaves the brain's own
    /// complaint as the thing to show. Everything else here is the brain's words; this is
    /// the one column that is the engine's.
    pub note: Option<String>,
    pub created_at: Option<String>,
    pub finished_at: Option<String>,
}

/// How a job ended: everything `finish_job` writes in the one transaction that closes it.
///
/// A struct and not six more arguments, for one reason that is not tidiness. `output` and
/// `note` are both `Option<&str>` and sit either side of two numbers; positionally they are
/// interchangeable and the compiler would accept them swapped, which would put the brain's
/// result where the engine's sentence goes and show one as the other. Named fields make
/// that transposition impossible to write.
#[derive(Debug)]
pub struct Ending<'a> {
    pub status: &'a str,
    /// The brain's last line, as it printed it. `None` when there was not one.
    pub output: Option<&'a str>,
    pub cost_usd: f64,
    pub org_id: i64,
    /// The engine's sentence about this ending. `None` when the engine has nothing to add.
    pub note: Option<&'a str>,
    pub finished_at: &'a str,
}

/// A job whose process died while it was still live, as the boot sweep needs to see it.
#[derive(Debug)]
pub struct LeftBehind {
    pub id: i64,
    /// `None` for a row written before the column existed, or by a path that did not set
    /// it. Money cannot be booked against nobody, so the sweep closes one of these at zero.
    pub org_id: Option<i64>,
    pub log: String,
}

/// A `patterns` row. The four JSON columns come back as the text they were stored as;
/// parsing them is the API's, which is where a column that will not parse can be dropped
/// without taking the row with it.
#[derive(Debug)]
pub struct Pattern {
    pub id: i64,
    pub org_id: Option<i64>,
    pub name: Option<String>,
    pub criterion: Option<String>,
    pub assistant_ids: Option<String>,
    pub plan: Option<String>,
    pub rule: Option<String>,
    pub chart: Option<String>,
    pub model: Option<String>,
    pub mode: Option<String>,
    pub daily_cap_usd: Option<f64>,
    pub sample_size: Option<i64>,
    pub agreement: Option<f64>,
    pub created_at: Option<String>,
}

/// One labelled call as a check measured it: what the model said, what the rule said.
#[derive(Debug)]
pub struct CheckedLabel<'a> {
    pub call_id: &'a str,
    pub llm_match: bool,
    pub rule_match: bool,
    pub evidence: Option<&'a str>,
}

/// What a check measured, whole: the label rows, and the figure they add up to. One value
/// because the two are written together or not at all — on their own by
/// `record_agreement`, and by `finish_check` in the transaction that closes the job which
/// bought them (S-155).
#[derive(Debug)]
pub struct Agreement<'a> {
    pub pattern_id: i64,
    /// The pattern's own org, which is whose calls these are.
    pub org_id: i64,
    pub labels: Vec<CheckedLabel<'a>>,
    /// The fraction of `labels` the rule and the model agree about.
    pub agreement: f64,
}

/// What one purge removed (`purge_calls`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Purged {
    /// Every `calls` row that went, whatever the reason.
    pub calls: usize,
    /// How many of them went because their `created_at` is not a date SQLite can read
    /// (S-180), rather than because of how old or how many they were.
    pub unreadable: usize,
}

/// As a report line says it: the count, and — only when there were any — how many of
/// them were the kind nothing else explains. A purge that found none reads as it always did.
impl std::fmt::Display for Purged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.calls)?;
        if self.unreadable > 0 {
            write!(f, " ({} of them had a date the database cannot read)", self.unreadable)?;
        }
        Ok(())
    }
}

/// The tables keyed to a call, which a purge takes with it. Named here rather than written
/// into one statement so there is a list to check: `engine/tests/db.rs` reads every
/// `call_id` column out of the schema and fails, naming the table, if one is missing from
/// this array. `calls` itself is not here — it is what the purge deletes first.
const CALL_CHILDREN: [&str; 3] = ["tool_calls", "pattern_labels", "pattern_matches"];

const PATTERN_COLUMNS: &str = "id, org_id, name, criterion, assistant_ids, plan, rule, chart,
     model, mode, daily_cap_usd, sample_size, agreement, created_at";

fn pattern_row(r: &Row) -> rusqlite::Result<Pattern> {
    Ok(Pattern {
        id: r.get(0)?,
        org_id: r.get(1)?,
        name: r.get(2)?,
        criterion: r.get(3)?,
        assistant_ids: r.get(4)?,
        plan: r.get(5)?,
        rule: r.get(6)?,
        chart: r.get(7)?,
        model: r.get(8)?,
        mode: r.get(9)?,
        daily_cap_usd: r.get(10)?,
        sample_size: r.get(11)?,
        agreement: r.get(12)?,
        created_at: r.get(13)?,
    })
}

/// A `calls` row. Every field a source may omit is an `Option`: missing stays NULL, never 0.
#[derive(Debug, Default)]
pub struct Call {
    pub id: String,
    pub org_id: i64,
    pub assistant_id: Option<String>,
    pub assistant_version: Option<String>,
    pub phone_number_id: Option<String>,
    pub call_type: Option<String>,
    pub status: Option<String>,
    pub created_at: Option<String>,
    pub started_at: Option<String>,
    pub ended_at: Option<String>,
    pub duration_s: Option<f64>,
    pub ended_reason: Option<String>,
    pub ended_group: Option<String>,
    pub cost: Option<f64>,
    pub cost_stt: Option<f64>,
    pub cost_llm: Option<f64>,
    pub cost_tts: Option<f64>,
    pub cost_platform: Option<f64>,
    pub cost_transport: Option<f64>,
    pub cost_analysis: Option<f64>,
    pub llm_prompt_tokens: Option<i64>,
    pub llm_completion_tokens: Option<i64>,
    pub llm_cached_tokens: Option<i64>,
    pub tts_characters: Option<i64>,
    pub transferred: Option<bool>,
    pub transfer_destination: Option<String>,
    pub tool_calls: Option<i64>,
    pub tool_failures: Option<i64>,
    pub turns: Option<i64>,
    pub lat_turn_avg_ms: Option<f64>,
    pub lat_turn_p50_ms: Option<f64>,
    pub lat_turn_p95_ms: Option<f64>,
    pub lat_model_avg_ms: Option<f64>,
    pub lat_voice_avg_ms: Option<f64>,
    pub lat_transcriber_avg_ms: Option<f64>,
    pub lat_endpointing_avg_ms: Option<f64>,
    pub turn_latencies: Option<String>,
    pub success_eval: Option<String>,
    pub summary: Option<String>,
    pub structured: Option<String>,
    pub transcript: Option<String>,
    pub recording_url: Option<String>,
    pub slim: Option<String>,
    pub synced_at: Option<String>,
    /// The per-turn latencies as the source sent them: a JSON array of milliseconds, in
    /// the order received (S-139). `None` when no such list arrived — never one made from
    /// the summary columns. Last, because the column was added last.
    pub turn_latencies_ms: Option<String>,
    /// The unit `cost` and its parts are in (S-144): an ISO 4217 code in capitals, or
    /// `credits`. `None` on a call with no cost; never `None` beside one. Last, because
    /// the column was added last and `source::Field` follows the table's order.
    pub cost_currency: Option<String>,
}

impl Call {
    /// Whether the row carries a cost of any kind — the total or any of its parts. What
    /// decides whether it needs a unit: an amount with no unit cannot be added to
    /// anything, and a unit with no amount is the unit of nothing.
    pub fn has_cost(&self) -> bool {
        [
            self.cost,
            self.cost_stt,
            self.cost_llm,
            self.cost_tts,
            self.cost_platform,
            self.cost_transport,
            self.cost_analysis,
        ]
        .iter()
        .any(Option::is_some)
    }
}

/// One `tool_calls` row. The owning call id is passed separately to `replace_tool_calls`.
#[derive(Debug, Default)]
pub struct ToolCall {
    pub name: Option<String>,
    pub seconds_from_start: Option<f64>,
    pub failed: Option<bool>,
    pub arguments: Option<String>,
    pub result_excerpt: Option<String>,
}

/// One `tools` row. `kind` is the column `type`, which is a Rust keyword.
#[derive(Debug, Default)]
pub struct Tool {
    pub id: String,
    pub org_id: i64,
    pub name: Option<String>,
    pub kind: Option<String>,
    pub is_transfer: bool,
    pub fetched_at: Option<String>,
}

/// One `assistants` row. The raw 49 KB assistant never lands; these columns and the
/// structured-data schema are everything the dashboard reads.
#[derive(Debug, Default)]
pub struct Assistant {
    pub id: String,
    pub org_id: i64,
    pub name: Option<String>,
    pub version: Option<String>,
    pub model_provider: Option<String>,
    pub model: Option<String>,
    pub voice_provider: Option<String>,
    pub transcriber_provider: Option<String>,
    pub transcriber_model: Option<String>,
    pub system_prompt: Option<String>,
    pub prompt_sha256: Option<String>,
    pub first_message: Option<String>,
    pub tool_ids: Option<String>,
    pub structured_schema: Option<String>,
    pub fetched_at: Option<String>,
}

/// The `orgs` columns every lookup selects, in the order `org_row` reads them.
const ORG_COLUMNS: &str = "id, name, provider, keep_days, max_calls, created_at";

fn org_row(r: &Row) -> rusqlite::Result<Org> {
    Ok(Org {
        id: r.get(0)?,
        name: r.get(1)?,
        provider: r.get(2)?,
        keep_days: r.get(3)?,
        max_calls: r.get(4)?,
        created_at: r.get(5)?,
    })
}

/// Every migration, in order. One list, so the connection that migrates and the one that
/// only checks it is not behind (`open_read_only`) cannot disagree about what is latest.
fn migrations() -> Migrations<'static> {
    Migrations::new(vec![
        M::up(INIT),
        M::up(GLOBAL_SECRETS),
        M::up(JOBS_ORG),
        M::up(JOBS_NOTE),
        M::up(CALL_ORG_KEY),
        M::up(COST_PLATFORM),
        M::up(TURN_LATENCIES_MS),
        M::up(COST_CURRENCY),
    ])
}

/// How many links a database path may lead through before it reaches a file. The
/// operating system gives up at forty; nobody's `data/graphify.db` is behind more than
/// one or two, and a path that is still a link after this many is going round in a circle.
const MAX_LINKS: usize = 16;

/// Make the database file, if there is none, readable and writable by its owner and by
/// nobody else (S-186), before SQLite opens it. SQLite would make it 0644 less the umask
/// — readable by every account on an ordinary machine — and it holds every transcript of
/// every org. The journal SQLite keeps beside it takes the database's mode, so this is
/// the one place the mode of either is decided.
///
/// At creation and not by `chmod` afterwards, for the reason `.secret` is: whoever opens
/// a file in the instant it is readable keeps what they opened.
///
/// And only ever by *creating*. `create_new` makes a file that was not there or touches
/// nothing; it never opens one that is. That matters more than it looks: closing any
/// descriptor on a file gives up every lock this process holds on that file, SQLite's
/// included, so opening a live database "just to look" and letting the handle go is how
/// a database is corrupted. A file that is already there is left exactly as it is — its
/// mode too, which was somebody's choice or an earlier graphify's, and is not this
/// function's to change in passing.
fn create_private(path: &Path) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt as _;

    // Two names SQLite does not take for a file at that path — a database in memory and
    // a temporary one. Nothing to make, and making one would leave a file called
    // `:memory:` behind. (The third such name, an address, never gets here: `Db::open`.)
    let name = path.as_os_str().to_string_lossy();
    if name.is_empty() || name == ":memory:" {
        return Ok(());
    }

    let mut at = path.to_path_buf();
    for _ in 0..=MAX_LINKS {
        match std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&at) {
            Ok(_) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e).with_context(|| format!("creating {}", at.display())),
        }
        // Something has this name already. A file, or a link that reaches one: nothing
        // to make.
        if at.exists() {
            return Ok(());
        }
        // A link that reaches nothing yet. SQLite follows it and makes the file at the
        // far end, so that is the file to make first: one step along, and round again.
        let next = std::fs::read_link(&at)
            .with_context(|| format!("reading where {} leads", at.display()))?;
        at = match at.parent() {
            Some(dir) => dir.join(next),
            None => next,
        };
    }
    bail!(
        "{} leads through more than {MAX_LINKS} links without reaching a file",
        path.display()
    )
}

/// Whether a database is named by an address (`file:…`) and not by a path. SQLite reads
/// an address for itself — which file, and with what parameters — so the file behind one
/// is not a file `create_private` can find and make first.
fn is_address(path: &Path) -> bool {
    path.as_os_str().to_string_lossy().starts_with("file:")
}

pub struct Db {
    conn: Connection,
    /// The file this connection was opened on. Kept because the engine spawns the brain
    /// with `--db PATH`, and a path carried alongside the handle rather than taken from it
    /// is a path that can point somewhere else.
    path: PathBuf,
}

impl Db {
    /// Open (creating parent dirs and the file if needed) and migrate to the latest schema.
    /// Safe to call on an existing file: migrations are tracked in `user_version`. A file
    /// made here is mode 0600 (S-186); one that is already there keeps its mode; and a
    /// database named by a `file:` address is opened and never made.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let mut conn = if is_address(path) {
            // An address is opened if its database is there, and never made (S-186): what
            // SQLite makes it makes 0644, and this cannot make the file first because
            // only SQLite knows which file it is. So no CREATE flag — which a `mode=rwc`
            // in the address cannot add back — and no folder made from the address's text.
            let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX
                | OpenFlags::SQLITE_OPEN_URI;
            Connection::open_with_flags(path, flags).with_context(|| {
                format!(
                    "opening {}: a database named by a `file:` address is opened if it is \
                     there and never made, because it could not be made private; name a \
                     new database by its path",
                    path.display()
                )
            })?
        } else {
            if let Some(dir) = path.parent() {
                if !dir.as_os_str().is_empty() {
                    std::fs::create_dir_all(dir)
                        .with_context(|| format!("creating {}", dir.display()))?;
                }
            }
            create_private(path)?;
            Connection::open(path).with_context(|| format!("opening {}", path.display()))?
        };
        // Two processes share this file the moment anything schedules a sync: the server
        // holds it open all day, and at six the sync opens it again. SQLite's default for
        // a caller that finds the file locked is to fail it immediately with "database is
        // locked" rather than wait, and every write here is one short statement or one
        // short transaction — so waiting is the whole fix.
        conn.busy_timeout(BUSY_TIMEOUT)
            .context("setting the busy timeout")?;
        migrations()
            .to_latest(&mut conn)
            .context("running migrations")?;
        Ok(Self {
            conn,
            path: path.to_path_buf(),
        })
    }

    /// Open a database that is already there, for reading only (S-170). Nothing is
    /// created and nothing is migrated, and SQLite itself refuses every statement that
    /// would change a row — so a caller holding this cannot write, whichever helper below
    /// it reaches for. The price is that the file has to be at this build's schema
    /// already: the readers in `queries` name today's columns, and bringing an older file
    /// up to date is a write.
    pub fn open_read_only(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        if !path.exists() {
            bail!(
                "there is no database at {} yet; `graphify demo`, `sync` or `import` makes one",
                path.display()
            );
        }
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .with_context(|| format!("opening {} read-only", path.display()))?;
        conn.busy_timeout(BUSY_TIMEOUT)
            .context("setting the busy timeout")?;
        let pending = migrations()
            .pending_migrations(&conn)
            .with_context(|| format!("reading the schema version of {}", path.display()))?;
        if pending > 0 {
            bail!(
                "{} is {pending} migration(s) behind this build, and a read-only open does \
                 not bring it up to date; run `graphify serve` once, which does",
                path.display()
            );
        }
        if pending < 0 {
            bail!(
                "{} was written by a newer graphify than this one",
                path.display()
            );
        }
        Ok(Self {
            conn,
            path: path.to_path_buf(),
        })
    }

    /// The database file, which is what a spawned brain is handed as `--db`.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The open connection, for `queries`, which is read-only. Writes keep going through
    /// the helpers below so every statement that changes a row is spelled out in one file.
    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    pub fn create_org(&self, name: &str) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO orgs (name, created_at) VALUES (?1, datetime('now'))",
            params![name],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// An org on a named provider. `create_org` leaves the column to its default.
    pub fn create_org_as(&self, name: &str, provider: &str) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO orgs (name, provider, created_at) VALUES (?1, ?2, datetime('now'))",
            params![name, provider],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn list_orgs(&self) -> Result<Vec<Org>> {
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT {ORG_COLUMNS} FROM orgs ORDER BY id"))?;
        let rows = stmt.query_map([], org_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Insert the call, or overwrite it wholesale if this org already stores the id.
    /// `INSERT OR REPLACE` is safe here because nothing references `calls` by foreign key,
    /// and since S-104 the key it replaces on is `(org_id, id)`: another org's call with the
    /// same id is another row and is left exactly as it was.
    pub fn upsert_call(&self, c: &Call) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO calls (
                id, org_id, assistant_id, assistant_version, phone_number_id, call_type, status,
                created_at, started_at, ended_at, duration_s, ended_reason, ended_group,
                cost, cost_stt, cost_llm, cost_tts, cost_platform, cost_transport, cost_analysis,
                llm_prompt_tokens, llm_completion_tokens, llm_cached_tokens, tts_characters,
                transferred, transfer_destination, tool_calls, tool_failures, turns,
                lat_turn_avg_ms, lat_turn_p50_ms, lat_turn_p95_ms, lat_model_avg_ms,
                lat_voice_avg_ms, lat_transcriber_avg_ms, lat_endpointing_avg_ms, turn_latencies,
                success_eval, summary, structured, transcript, recording_url, slim, synced_at,
                turn_latencies_ms, cost_currency
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                ?8, ?9, ?10, ?11, ?12, ?13,
                ?14, ?15, ?16, ?17, ?18, ?19, ?20,
                ?21, ?22, ?23, ?24,
                ?25, ?26, ?27, ?28, ?29,
                ?30, ?31, ?32, ?33,
                ?34, ?35, ?36, ?37,
                ?38, ?39, ?40, ?41, ?42, ?43, ?44,
                ?45, ?46
            )",
            params![
                c.id,
                c.org_id,
                c.assistant_id,
                c.assistant_version,
                c.phone_number_id,
                c.call_type,
                c.status,
                c.created_at,
                c.started_at,
                c.ended_at,
                c.duration_s,
                c.ended_reason,
                c.ended_group,
                c.cost,
                c.cost_stt,
                c.cost_llm,
                c.cost_tts,
                c.cost_platform,
                c.cost_transport,
                c.cost_analysis,
                c.llm_prompt_tokens,
                c.llm_completion_tokens,
                c.llm_cached_tokens,
                c.tts_characters,
                c.transferred,
                c.transfer_destination,
                c.tool_calls,
                c.tool_failures,
                c.turns,
                c.lat_turn_avg_ms,
                c.lat_turn_p50_ms,
                c.lat_turn_p95_ms,
                c.lat_model_avg_ms,
                c.lat_voice_avg_ms,
                c.lat_transcriber_avg_ms,
                c.lat_endpointing_avg_ms,
                c.turn_latencies,
                c.success_eval,
                c.summary,
                c.structured,
                c.transcript,
                c.recording_url,
                c.slim,
                c.synced_at,
                c.turn_latencies_ms,
                c.cost_currency,
            ],
        )?;
        Ok(())
    }

    /// Swap a call's tool rows for `rows`, atomically. A re-sync must not double them up.
    /// The call is named by its org and its id, which is what it takes to name one (S-104).
    pub fn replace_tool_calls(
        &mut self,
        org_id: i64,
        call_id: &str,
        rows: &[ToolCall],
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM tool_calls WHERE org_id = ?1 AND call_id = ?2",
            params![org_id, call_id],
        )?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO tool_calls
                    (org_id, call_id, name, seconds_from_start, failed, arguments, result_excerpt)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?;
            for t in rows {
                stmt.execute(params![
                    org_id,
                    call_id,
                    t.name,
                    t.seconds_from_start,
                    t.failed,
                    t.arguments,
                    t.result_excerpt,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn org_by_name(&self, name: &str) -> Result<Option<Org>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {ORG_COLUMNS} FROM orgs WHERE name = ?1"),
                params![name],
                org_row,
            )
            .optional()?)
    }

    pub fn org_by_id(&self, id: i64) -> Result<Option<Org>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {ORG_COLUMNS} FROM orgs WHERE id = ?1"),
                params![id],
                org_row,
            )
            .optional()?)
    }

    pub fn count_calls(&self, org_id: i64) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT count(*) FROM calls WHERE org_id = ?1",
            params![org_id],
            |r| r.get(0),
        )?)
    }

    /// Newest `created_at` stored for the org, or NULL if it has no calls yet. Used as the
    /// incremental cutoff, so it must be the string as stored, not a reformatted one.
    pub fn newest_call_created_at(&self, org_id: i64) -> Result<Option<String>> {
        Ok(self.conn.query_row(
            "SELECT max(created_at) FROM calls WHERE org_id = ?1",
            params![org_id],
            |r| r.get(0),
        )?)
    }

    /// Names of the org's tools the catalog marked as transfers. Empty until S-10 fills
    /// `tools`, which only means transfers get spotted by ended reason and destination.
    pub fn transfer_tool_names(&self, org_id: i64) -> Result<HashSet<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT name FROM tools
              WHERE org_id = ?1 AND is_transfer = 1 AND name IS NOT NULL",
        )?;
        let rows = stmt.query_map(params![org_id], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<rusqlite::Result<HashSet<_>>>()?)
    }

    /// Write one tool of an org's catalog. `false` means it was not written, because the
    /// row with this id is another org's (S-183).
    ///
    /// `tools.id` is a key by itself (`0001_init.sql`), so there is room for one row per
    /// id in the whole database. This used to be `INSERT OR REPLACE`, which made an org's
    /// sync the owner of any id it listed: a tool another org had stored went to the
    /// syncing org, and with it whether that org's calls count as transferred. An org now
    /// writes a new row or rewrites its own, and leaves anybody else's exactly as it is.
    pub fn upsert_tool(&self, t: &Tool) -> Result<bool> {
        let written = self.conn.execute(
            "INSERT INTO tools (id, org_id, name, type, is_transfer, fetched_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name, type = excluded.type,
                is_transfer = excluded.is_transfer, fetched_at = excluded.fetched_at
              WHERE tools.org_id = excluded.org_id",
            params![t.id, t.org_id, t.name, t.kind, t.is_transfer, t.fetched_at],
        )?;
        Ok(written > 0)
    }

    /// Write one assistant of an org's catalog. `false` means it was not written, because
    /// the row with this id is another org's (S-183) — for the reason on [`Db::upsert_tool`],
    /// and here the row carries a system prompt.
    pub fn upsert_assistant(&self, a: &Assistant) -> Result<bool> {
        let written = self.conn.execute(
            "INSERT INTO assistants (
                id, org_id, name, version, model_provider, model, voice_provider,
                transcriber_provider, transcriber_model, system_prompt, prompt_sha256,
                first_message, tool_ids, structured_schema, fetched_at
             ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                ?8, ?9, ?10, ?11,
                ?12, ?13, ?14, ?15
             )
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name, version = excluded.version,
                model_provider = excluded.model_provider, model = excluded.model,
                voice_provider = excluded.voice_provider,
                transcriber_provider = excluded.transcriber_provider,
                transcriber_model = excluded.transcriber_model,
                system_prompt = excluded.system_prompt,
                prompt_sha256 = excluded.prompt_sha256,
                first_message = excluded.first_message, tool_ids = excluded.tool_ids,
                structured_schema = excluded.structured_schema,
                fetched_at = excluded.fetched_at
              WHERE assistants.org_id = excluded.org_id",
            params![
                a.id,
                a.org_id,
                a.name,
                a.version,
                a.model_provider,
                a.model,
                a.voice_provider,
                a.transcriber_provider,
                a.transcriber_model,
                a.system_prompt,
                a.prompt_sha256,
                a.first_message,
                a.tool_ids,
                a.structured_schema,
                a.fetched_at,
            ],
        )?;
        Ok(written > 0)
    }

    /// The pair that decides whether an org's stored assistant is still current: its
    /// version and the hash of its system prompt. `None` means that org has not stored it
    /// — whether or not another org holds a row with the same id (S-183).
    pub fn assistant_fingerprint(
        &self,
        org_id: i64,
        id: &str,
    ) -> Result<Option<(Option<String>, Option<String>)>> {
        Ok(self
            .conn
            .query_row(
                "SELECT version, prompt_sha256 FROM assistants WHERE org_id = ?1 AND id = ?2",
                params![org_id, id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    /// One assistant's system prompt, for the org that owns it. `None` means no such
    /// assistant under that org; a stored assistant with no prompt is `Some(None)`.
    ///
    /// Its own helper rather than a column on `queries::assistants`, because that list is
    /// a picker and these prompts run to tens of kilobytes each. The pattern wizard asks
    /// for exactly the one it is about to plan against, and only when told to.
    pub fn assistant_prompt(&self, org_id: i64, id: &str) -> Result<Option<Option<String>>> {
        Ok(self
            .conn
            .query_row(
                "SELECT system_prompt FROM assistants WHERE id = ?1 AND org_id = ?2",
                params![id, org_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Store a secret's ciphertext. `last4` is the only part of the value that lands in
    /// clear, and it is `None` for a value too short to give a tail away safely.
    /// `org_id` is `None` for a key that belongs to the whole install rather than to one
    /// client — the model keys are one account's, not one org's.
    pub fn upsert_secret(
        &self,
        org_id: Option<i64>,
        name: &str,
        ciphertext: &[u8],
        last4: Option<&str>,
        updated_at: &str,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO secrets (org_id, name, ciphertext, last4, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![org_id, name, ciphertext, last4, updated_at],
        )?;
        Ok(())
    }

    /// A secret's ciphertext and its stored tail, or `None` if it was never set.
    ///
    /// `IS`, not `=`: `org_id = NULL` is NULL rather than true, so the global row would
    /// never be found by the query that stored it.
    pub fn secret(
        &self,
        org_id: Option<i64>,
        name: &str,
    ) -> Result<Option<(Vec<u8>, Option<String>)>> {
        Ok(self
            .conn
            .query_row(
                "SELECT ciphertext, last4 FROM secrets WHERE org_id IS ?1 AND name = ?2",
                params![org_id, name],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    /// The org's retention settings. Both are written every time, because both are
    /// nullable and "leave this one alone" and "clear this one" would otherwise be the
    /// same request.
    pub fn set_org_limits(
        &self,
        id: i64,
        keep_days: Option<i64>,
        max_calls: Option<i64>,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE orgs SET keep_days = ?2, max_calls = ?3 WHERE id = ?1",
            params![id, keep_days, max_calls],
        )?;
        Ok(())
    }

    /// The saved dashboard layout for this org, as the JSON it was written as. NULL when
    /// nothing has been saved, which is not the same thing as a layout with no charts in
    /// it: the first says "the reader has never chosen", the second says "the reader chose
    /// none of them".
    pub fn dashboard(&self, org_id: i64) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT config FROM dashboard WHERE org_id = ?1",
                params![org_id],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten())
    }

    /// Replaces the layout outright. It is one preference, not a set of them, so there is
    /// nothing here to merge.
    pub fn set_dashboard(&self, org_id: i64, config: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO dashboard (org_id, config) VALUES (?1, ?2)
               ON CONFLICT(org_id) DO UPDATE SET config = excluded.config",
            params![org_id, config],
        )?;
        Ok(())
    }

    /// Whether SQLite reads `text` as a date — asked of SQLite, not worked out beside it.
    /// Retention is `julianday(created_at) < julianday('now', …)`, and for a date SQLite
    /// cannot read that comparison is NULL, which is never true: a call stored with one
    /// would be kept for ever. So this is the question to ask of a `created_at` before it
    /// is stored (S-180), and the answer is the engine's own, whatever version it is.
    pub fn reads_as_date(&self, text: &str) -> Result<bool> {
        Ok(self
            .conn
            .prepare_cached("SELECT julianday(?1) IS NOT NULL")?
            .query_row(params![text], |r| r.get(0))?)
    }

    /// Enforce retention: drop calls older than `keep_days`, then drop everything past the
    /// newest `max_calls`. Returns how many `calls` rows went — the child rows that follow
    /// them are not a second number the caller has to explain.
    ///
    /// A call with no `created_at` has an unknown age, so the age sweep leaves it alone
    /// rather than guess it is old. The `max_calls` sweep sorts it last, since unknown
    /// recency is not recency.
    ///
    /// A call whose `created_at` is there and is not a date SQLite can read is a different
    /// thing (S-180), and it goes, whatever date it claims: the age sweep below can never
    /// reach it, so leaving it is keeping it for ever, which D-5 does not allow anybody.
    /// Nothing stores such a date any more (`sync::store`); this is for the rows a build
    /// from before that left behind, and they are counted apart so the report can say so.
    ///
    /// A purge takes the call and everything keyed to it. Three tables hold a `call_id`
    /// and only `tool_calls` used to be swept, so a purged call left its `pattern_labels`
    /// row behind — and `evidence` on that row is the line the model quoted out of the
    /// transcript. Deleting the call and keeping a sentence the caller said is not
    /// retention. The schema is the list: `engine/tests/db.rs` reads the `call_id` columns
    /// back out of it and fails naming any table this does not sweep.
    ///
    /// Swept by orphan rather than by the ids just removed, so a database that already
    /// carries orphans is cleaned by the next sync instead of needing a migration.
    pub fn purge_calls(
        &mut self,
        org_id: i64,
        keep_days: i64,
        max_calls: Option<i64>,
    ) -> Result<Purged> {
        let tx = self.conn.transaction()?;
        let unreadable = tx.execute(
            "DELETE FROM calls
              WHERE org_id = ?1 AND created_at IS NOT NULL
                AND julianday(created_at) IS NULL",
            params![org_id],
        )?;
        let mut gone = unreadable;
        gone += tx.execute(
            "DELETE FROM calls
              WHERE org_id = ?1 AND created_at IS NOT NULL
                AND julianday(created_at) < julianday('now', ?2)",
            params![org_id, format!("-{keep_days} days")],
        )?;
        if let Some(max) = max_calls {
            gone += tx.execute(
                "DELETE FROM calls
                  WHERE org_id = ?1 AND id NOT IN (
                        SELECT id FROM calls WHERE org_id = ?1
                         ORDER BY created_at DESC LIMIT ?2)",
                params![org_id, max],
            )?;
        }
        // An orphan is a row whose own org no longer holds its call (S-104). Matching on
        // the id alone would let another org's call with the same id keep this one's words
        // alive. `NOT EXISTS`, so a row with no org at all — one that predates the column
        // and had no call to take an org from — matches nothing and goes too.
        for table in CALL_CHILDREN {
            tx.execute(
                &format!(
                    "DELETE FROM {table}
                      WHERE NOT EXISTS (SELECT 1 FROM calls c
                                         WHERE c.org_id = {table}.org_id
                                           AND c.id = {table}.call_id)"
                ),
                [],
            )?;
        }
        tx.commit()?;
        Ok(Purged { calls: gone, unreadable })
    }

    /// The other half of an org's retention. `purge_calls` takes the call and every row
    /// keyed to it; this takes the jobs that were run over those calls, which hold the same
    /// words and no `call_id` to be found by — the request naming the call, the verdicts
    /// with the sentence the model quoted out of the transcript, and every line the brain
    /// printed. A row with no `created_at` is not old, the same way it is not old in
    /// `purge_calls`.
    ///
    /// The two statuses that mean a subprocess is alive are the caller's to name, the way
    /// `live_jobs` and `abandon_live_jobs` already have them named: which statuses those
    /// are is `jobs`' business and not this file's. They are excluded rather than the
    /// finished ones being listed, so a status added later is purged by default — for a
    /// table whose defect is rows that never leave, out is the safe direction for the case
    /// nobody has considered yet. And a row a subprocess is still writing to is also one of
    /// `MAX_LIVE` slots: deleting it frees a slot that is not free.
    pub fn purge_jobs(
        &self,
        org_id: i64,
        keep_days: i64,
        running: &str,
        waiting: &str,
    ) -> Result<usize> {
        Ok(self.conn.execute(
            "DELETE FROM jobs
              WHERE org_id = ?1 AND status <> ?3 AND status <> ?4
                AND created_at IS NOT NULL
                AND julianday(created_at) < julianday('now', ?2)",
            params![org_id, format!("-{keep_days} days"), running, waiting],
        )?)
    }

    /// Start a job, in whatever state its kind begins in. Returns the new id.
    ///
    /// The org goes in a column, and stays inside `input` as well. `input` is the request
    /// as the brain will be handed it and the org is part of that request; the column is
    /// what retention needs, because a purge has to be a `WHERE` and not a parse.
    pub fn create_job(
        &self,
        kind: &str,
        status: &str,
        org_id: i64,
        input: &str,
        created_at: &str,
    ) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO jobs (kind, status, org_id, input, cost_usd, log, created_at)
             VALUES (?1, ?2, ?3, ?4, 0, '', ?5)",
            params![kind, status, org_id, input, created_at],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn job(&self, id: i64) -> Result<Option<Job>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, kind, status, input, output, cost_usd, log, note, created_at,
                        finished_at
                   FROM jobs WHERE id = ?1",
                params![id],
                |r| {
                    Ok(Job {
                        id: r.get(0)?,
                        kind: r.get(1)?,
                        status: r.get(2)?,
                        input: r.get(3)?,
                        output: r.get(4)?,
                        cost_usd: r.get::<_, Option<f64>>(5)?.unwrap_or(0.0),
                        log: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
                        note: r.get(7)?,
                        created_at: r.get(8)?,
                        finished_at: r.get(9)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn set_job_status(&self, id: i64, status: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE jobs SET status = ?2 WHERE id = ?1",
            params![id, status],
        )?;
        Ok(())
    }

    /// Append one line to a job's log, as it arrives. A job that is still running is a job
    /// somebody is watching, and a log written only at the end is no use to them.
    pub fn append_job_log(&self, id: i64, line: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE jobs SET log = COALESCE(log, '') || ?2 WHERE id = ?1",
            params![id, format!("{line}\n")],
        )?;
        Ok(())
    }

    /// Close a job out and book what it cost, in one transaction.
    ///
    /// The two statements are one fact. A job that reads `done` with a cost on it is a
    /// claim that the org's ledger has already counted that money, and `sync` sizes the
    /// day's remaining budget by subtracting that ledger from the cap — so a row that
    /// closes without its spend landing is a hard cap quietly raised by the amount that
    /// went missing. Ordering the writes was not enough, because the first of them can
    /// fail and the second still run. Inside a transaction they move together or not at
    /// all, and the invariant holds without anyone having to remember it.
    ///
    /// `note` joins them for the same reason, one step out. It is the engine's sentence
    /// about this ending, and for three of the four endings the engine writes it is the
    /// only sentence naming the money being booked on the line above. A row that closed
    /// with a cost and without the sentence explaining it is not a wrong number, but it is
    /// a number nobody was told about. So it is written here, with the cost, and not
    /// afterwards: `jobs::finish` also appends it to the log, and that copy is best-effort
    /// and can be lost without costing the booking. This one cannot be.
    ///
    /// `None` for an ending the engine has nothing to add to, which is `classify`'s brain
    /// that raised and said what it spent: the complaint is already on stderr and in the
    /// log, and adding to it there would only push it further from the top.
    ///
    /// The statements themselves are `close_job`, at the foot of this file, so that
    /// `finish_check` below can run the same ones with one more fact beside them.
    pub fn finish_job(&self, id: i64, end: Ending<'_>) -> Result<()> {
        // Unchecked because the borrow checker cannot see what is true here: every caller
        // holds the `Db` behind a mutex and nothing else in the tree opens a transaction,
        // so there is no nesting for the checked form to prevent.
        let tx = self.conn.unchecked_transaction()?;
        close_job(&tx, id, &end)?;
        tx.commit()?;
        Ok(())
    }

    /// Close a check out, book what it cost and write what it measured, in one
    /// transaction (S-155).
    ///
    /// `finish_job`'s reasoning, one fact further out. A check is a labelling run somebody
    /// paid for in order to put a figure on a pattern, and the figure used to be written
    /// by a later request the browser might never send: labels bought, a row reading
    /// `done`, and a dash on the pattern. Ordering the two writes would only move that gap
    /// to the instant between them. Inside one transaction a check that reads `done` has
    /// its agreement on the pattern, and a figure is never on a pattern beside a job that
    /// does not read `done` — which is the proof `copy::record` has always asked a job for.
    ///
    /// The close goes first so that a failure names the more serious thing. Either way
    /// nothing is written: the caller closes the job without the measurement, because a
    /// figure that will not land must not be what keeps a cost from being booked.
    pub fn finish_check(&self, id: i64, end: Ending<'_>, measured: &Agreement<'_>) -> Result<()> {
        // Unchecked for the reason `finish_job` gives.
        let tx = self.conn.unchecked_transaction()?;
        close_job(&tx, id, &end)?;
        write_agreement(&tx, measured)?;
        tx.commit()?;
        Ok(())
    }

    /// How many jobs are still holding a subprocess. Counted before another is started:
    /// a job waiting for its go holds a parked interpreter, and a wizard clicked ten times
    /// should be refused rather than answered with ten of them.
    /// The two statuses are the caller's to name: which of them mean a process is still
    /// alive is `jobs`', not this file's.
    pub fn live_jobs(&self, running: &str, waiting: &str) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM jobs WHERE status = ?1 OR status = ?2",
            params![running, waiting],
            |r| r.get(0),
        )?)
    }

    /// Every job a dead process left mid-flight, with what it needs to be closed out.
    ///
    /// Called once at startup, where a row still claiming to be running is a row about a
    /// process that no longer exists. It reads rather than writes, which is the S-64
    /// change: closing one of these is booking what it spent as well as restating its
    /// status, and those two are one transaction that `finish_job` already owns.
    ///
    /// Three columns and not a whole `Job`: the id to close, the org to book against, and
    /// the log, which is where the figure it announced survived the process that heard it.
    pub fn jobs_left_behind(&self, running: &str, waiting: &str) -> Result<Vec<LeftBehind>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, org_id, log FROM jobs WHERE status = ?1 OR status = ?2 ORDER BY id",
        )?;
        let rows = stmt.query_map(params![running, waiting], |r| {
            Ok(LeftBehind {
                id: r.get(0)?,
                org_id: r.get(1)?,
                log: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Book money against an org on a day, added to whatever is already there: the cap in
    /// D-8 is a day's total, not a job's. A job's own cost does not come through here —
    /// `finish_job` books it in the same transaction that closes the row, because the two
    /// are one fact. This is the plain entry point, for a ledger written on its own.
    pub fn add_spend(&self, day: &str, org_id: i64, usd: f64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO spend (day, org_id, usd) VALUES (?1, ?2, ?3)
               ON CONFLICT(day, org_id) DO UPDATE SET usd = usd + excluded.usd",
            params![day, org_id, usd],
        )?;
        Ok(())
    }

    /// What has been *booked* against this org today, for the cap and for the wizard.
    ///
    /// Half of what the cap has to subtract, and the half that is finished. A cost only
    /// reaches this table when its job closes — `finish_job` writes it in the transaction
    /// that writes the status — so a job still running has spent money this figure does
    /// not include. `live_job_logs` below is the other half.
    pub fn spend_on(&self, day: &str, org_id: i64) -> Result<f64> {
        Ok(self
            .conn
            .query_row(
                "SELECT usd FROM spend WHERE day = ?1 AND org_id = ?2",
                params![day, org_id],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0.0))
    }

    /// The logs of this org's jobs that have not closed today.
    ///
    /// The other half of the cap's question. A job's cost is in exactly one of two places
    /// and never in both: the ledger once it has closed, and until then the last `SPENT`
    /// line the brain announced, which the engine wrote into the log wave by wave (S-62).
    /// So the caller gets the text and reads the figure out of it — what a `SPENT` line
    /// looks like is `jobs`', the way it is for `jobs_left_behind`.
    ///
    /// Today's rows only, and that is the one thing this bounds that the status does not.
    /// A `running` row older than `RUN_LIMIT` is a corpse of a process that died, and its
    /// money was spent on a day this cap does not govern; counted here it would shrink
    /// every cap from now until a server boots and sweeps it. `day` is the same key the
    /// ledger uses, and `created_at` is an RFC 3339 instant, so the prefix compares
    /// straight and the `(org_id, created_at)` index carries the range.
    pub fn live_job_logs(
        &self,
        day: &str,
        org_id: i64,
        running: &str,
        waiting: &str,
    ) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT log FROM jobs
              WHERE org_id = ?1 AND created_at >= ?2 AND (status = ?3 OR status = ?4)
              ORDER BY id",
        )?;
        let rows = stmt.query_map(params![org_id, day, running, waiting], |r| {
            Ok(r.get::<_, Option<String>>(0)?.unwrap_or_default())
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn list_patterns(&self, org_id: i64) -> Result<Vec<Pattern>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {PATTERN_COLUMNS} FROM patterns WHERE org_id = ?1 ORDER BY id"
        ))?;
        let rows = stmt.query_map(params![org_id], pattern_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn pattern(&self, id: i64) -> Result<Option<Pattern>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {PATTERN_COLUMNS} FROM patterns WHERE id = ?1"),
                params![id],
                pattern_row,
            )
            .optional()?)
    }

    /// The three settings the analyst owns: what the pattern matches, whether a model is
    /// in the loop, and how much that model may spend in a day. All three are written every
    /// time, for the reason `set_org_limits` gives — with nullable columns, "leave this one
    /// alone" and "clear this one" are otherwise the same request.
    pub fn set_pattern_rule(
        &self,
        id: i64,
        rule: Option<&str>,
        mode: &str,
        daily_cap_usd: f64,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE patterns SET rule = ?2, mode = ?3, daily_cap_usd = ?4 WHERE id = ?1",
            params![id, rule, mode, daily_cap_usd],
        )?;
        Ok(())
    }

    /// A pattern's definition, written as a new pattern in another org (S-152). Returns
    /// the new id.
    ///
    /// The column list is the whole of what crosses. `assistant_ids` is the first org's
    /// agents and means nothing in another, so the copy is for every agent; `mode` is
    /// always free, so a copy cannot start a daily spend nobody clicked; `daily_cap_usd`
    /// is the schema's default. `sample_size` and `agreement` are left NULL: they measure
    /// the rule against the first org's calls, and here nothing has been measured yet —
    /// which is not zero. No label and no match is touched: this writes one row.
    ///
    /// `created_at` is the original's when it has one: the screen calls that column
    /// "learned on", and the copy was learned when the original was. `now` is only for an
    /// original that never said.
    pub fn copy_pattern(&self, original: &Pattern, to_org: i64, now: &str) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO patterns (org_id, name, criterion, assistant_ids, plan, rule, chart,
                                   model, mode, created_at)
             VALUES (?1, ?2, ?3, '[]', ?4, ?5, ?6, ?7, 'free', ?8)",
            params![
                to_org,
                original.name,
                original.criterion,
                original.plan,
                original.rule,
                original.chart,
                original.model,
                original.created_at.as_deref().unwrap_or(now),
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Write what a check measured (S-152): one label row per call, with what the model
    /// said and what the rule said, and the agreement between them on the pattern.
    ///
    /// One row per call per pattern. A call labelled before — by an earlier check, or by
    /// the same job recorded twice — is replaced, not doubled. Labels of calls not named
    /// here are left alone: in the modes with a model in the loop they are what stops a
    /// call being read twice.
    pub fn record_agreement(&mut self, measured: &Agreement<'_>) -> Result<()> {
        let tx = self.conn.transaction()?;
        write_agreement(&tx, measured)?;
        tx.commit()?;
        Ok(())
    }

    /// Replace one pattern's rule-sourced matches.
    ///
    /// `source='rule'` rows are derived: they are whatever the rule says today, so a
    /// re-run replaces them outright rather than merging. `source='llm'` rows are a
    /// model's answers, paid for once, and this never touches them.
    pub fn replace_rule_matches(&mut self, pattern_id: i64, call_ids: &[String]) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM pattern_matches WHERE pattern_id = ?1 AND source = 'rule'",
            params![pattern_id],
        )?;
        {
            // The org is the pattern's own: a pattern only ever matches its org's calls.
            let mut stmt = tx.prepare(
                "INSERT INTO pattern_matches (pattern_id, org_id, call_id, source)
                 VALUES (?1, (SELECT org_id FROM patterns WHERE id = ?1), ?2, 'rule')",
            )?;
            for id in call_ids {
                stmt.execute(params![pattern_id, id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}

/// The statements that close a job: what it cost into the day's ledger, and its ending
/// onto the row. Always inside a transaction — `Db::finish_job` says why they are one fact.
fn close_job(tx: &Connection, id: i64, end: &Ending<'_>) -> rusqlite::Result<()> {
    // The ledger is keyed by day and the row by the instant, and they are the same
    // moment: taking the date off the timestamp is what keeps them from being two.
    let day = end.finished_at.get(..10).unwrap_or(end.finished_at);
    if end.cost_usd > 0.0 {
        tx.execute(
            "INSERT INTO spend (day, org_id, usd) VALUES (?1, ?2, ?3)
               ON CONFLICT(day, org_id) DO UPDATE SET usd = usd + excluded.usd",
            params![day, end.org_id, end.cost_usd],
        )?;
    }
    tx.execute(
        "UPDATE jobs SET status = ?2, output = ?3, cost_usd = ?4, note = ?5,
                finished_at = ?6
          WHERE id = ?1",
        params![id, end.status, end.output, end.cost_usd, end.note, end.finished_at],
    )?;
    Ok(())
}

/// The statements that write what a check measured: the label rows, then the figure.
/// Always inside a transaction, so a figure is never on a pattern without the rows it
/// was counted from.
fn write_agreement(tx: &Connection, measured: &Agreement<'_>) -> rusqlite::Result<()> {
    let Agreement {
        pattern_id,
        org_id,
        labels,
        agreement,
    } = measured;
    for label in labels {
        tx.execute(
            "DELETE FROM pattern_labels
              WHERE pattern_id = ?1 AND org_id = ?2 AND call_id = ?3",
            params![pattern_id, org_id, label.call_id],
        )?;
        tx.execute(
            "INSERT INTO pattern_labels
                    (pattern_id, org_id, call_id, llm_match, rule_match, evidence)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                pattern_id,
                org_id,
                label.call_id,
                label.llm_match,
                label.rule_match,
                label.evidence
            ],
        )?;
    }
    tx.execute(
        "UPDATE patterns SET agreement = ?2, sample_size = ?3 WHERE id = ?1",
        params![pattern_id, agreement, labels.len() as i64],
    )?;
    Ok(())
}
