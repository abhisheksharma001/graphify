//! `graphify doctor`: what this install holds, org by org, without changing any of it.
//!
//! For each org: which provider it is on, whether a key for it is present, how many calls
//! are stored and when the last ones arrived, and which columns hold nothing on any of
//! them. It answers "why is this chart empty" before anybody opens the dashboard.
//!
//! Three things it does not do, each on purpose and each held by `engine/tests/doctor.rs`:
//!
//! - **It makes no request.** Not a read, not a "test connection". Whether a key *works*
//!   is a question for the provider; whether one is *present* can be answered from here,
//!   and that is the only one this asks. This file names no client and opens no source.
//! - **It never has a key in its hands.** Presence is read as "is the variable set" and
//!   "is there a row" — the variable's value is looked at only to see that it is not
//!   blank, and the row's ciphertext and tail are never selected. There is nothing here
//!   that could be printed, which is a stronger thing than taking care not to print it.
//! - **It writes nothing.** The database is opened read-only, is not created if it is
//!   missing, and is not migrated; no key file is made beside it.

use crate::secrets;
use crate::sources::{self, file};
use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::fmt;
use std::path::{Path, PathBuf};

/// Columns of `calls` that are graphify's own bookkeeping, not something a source
/// reports. Everything else on the table is a thing a source either said or did not.
const BOOKKEEPING: [&str; 3] = ["id", "org_id", "synced_at"];

/// What `doctor` found.
#[derive(Debug)]
pub struct Report {
    pub path: PathBuf,
    /// `None` when there is no database file at `path` yet.
    pub orgs: Option<Vec<Org>>,
}

/// One org, as stored.
#[derive(Debug)]
pub struct Org {
    pub name: String,
    pub provider: String,
    /// Whether this build has a source for that provider.
    pub known: bool,
    pub key: Key,
    pub calls: i64,
    /// `created_at` of the newest call stored.
    pub newest: Option<String>,
    /// When calls were last written for this org, by a sync or an import.
    pub last_written: Option<String>,
    /// Columns that are NULL on every stored call, in the table's own order. Empty when
    /// no call is stored: with nothing to read, nothing can be said.
    pub unreported: Vec<String>,
}

/// Whether the org's key is there. Never the key, and never any part of it.
#[derive(Debug, PartialEq, Eq)]
pub enum Key {
    /// The provider takes no key.
    NotNeeded,
    /// Set in the environment, under this variable. The environment wins over the store.
    Environment(&'static str),
    /// A row in the encrypted store. Not decrypted here, so this says it is present and
    /// does not say it is readable under the current `GRAPHIFY_SECRET`, or valid.
    Stored,
    /// Neither. Carries the variable that would supply one, where the provider has one.
    Missing(Option<&'static str>),
}

/// Read the database at `path` and report on every org in it.
pub fn run(path: &Path) -> Result<Report> {
    if !path.exists() {
        return Ok(Report {
            path: path.to_path_buf(),
            orgs: None,
        });
    }
    // Read-only, and so not through `Db::open`, which creates and migrates. A doctor that
    // alters the patient to examine it has examined something else.
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("opening {} read-only", path.display()))?;

    let columns = reported_columns(&conn)?;
    let mut orgs = Vec::new();
    let mut rows = conn.prepare("SELECT id, name, provider FROM orgs ORDER BY name")?;
    let found = rows.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
        ))
    })?;
    for row in found {
        let (id, name, provider) = row?;
        // A NULL provider predates the column meaning anything, and has always meant the
        // first one. `sources::provider_of` says the same; this reads it off the list.
        let provider = provider.unwrap_or_else(|| sources::PROVIDERS[0].to_string());
        let (calls, newest, last_written) = conn.query_row(
            "SELECT count(*), max(created_at), max(synced_at) FROM calls WHERE org_id = ?1",
            [id],
            |r| Ok((r.get::<_, i64>(0)?, r.get(1)?, r.get(2)?)),
        )?;
        orgs.push(Org {
            known: sources::PROVIDERS.contains(&provider.as_str()),
            key: key(&conn, id, &provider)?,
            unreported: if calls == 0 {
                Vec::new()
            } else {
                unreported(&conn, id, &columns)?
            },
            name,
            provider,
            calls,
            newest,
            last_written,
        });
    }
    Ok(Report {
        path: path.to_path_buf(),
        orgs: Some(orgs),
    })
}

/// Is a key for this org present? Decided without reading one.
fn key(conn: &Connection, org_id: i64, provider: &str) -> Result<Key> {
    if provider == file::NAME {
        return Ok(Key::NotNeeded);
    }
    // A provider's key is stored under the provider's own name.
    let variable = secrets::env_var(provider);
    if let Some(var) = variable {
        // The same test `secrets` applies: a variable set to nothing is not an override.
        if std::env::var(var).is_ok_and(|v| !v.trim().is_empty()) {
            return Ok(Key::Environment(var));
        }
    }
    // `SELECT 1`: that there is a row is the whole question. The row's other columns are
    // the sealed key and its last four characters, and neither is asked for.
    let stored = conn
        .query_row(
            "SELECT 1 FROM secrets WHERE org_id = ?1 AND name = ?2",
            rusqlite::params![org_id, provider],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    Ok(if stored {
        Key::Stored
    } else {
        Key::Missing(variable)
    })
}

/// The columns of `calls` a source could have filled, read from the table itself so that
/// a column added or renamed by a later migration is reported under its own name without
/// this file being told.
fn reported_columns(conn: &Connection) -> Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT name FROM pragma_table_info('calls')")?;
    let names = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(names
        .into_iter()
        .filter(|name| !BOOKKEEPING.contains(&name.as_str()))
        .collect())
}

/// Which of `columns` hold NULL on every one of the org's calls. One pass over the rows:
/// `count(col)` counts the rows where it is not NULL.
fn unreported(conn: &Connection, org_id: i64, columns: &[String]) -> Result<Vec<String>> {
    // Column names cannot be bound, so they are written into the statement — quoted, and
    // they came from `pragma_table_info`, not from anybody's input.
    let counts: Vec<String> = columns
        .iter()
        .map(|c| format!("count(\"{}\")", c.replace('"', "\"\"")))
        .collect();
    let sql = format!("SELECT {} FROM calls WHERE org_id = ?1", counts.join(", "));
    conn.query_row(&sql, [org_id], |r| {
        let mut out = Vec::new();
        for (i, column) in columns.iter().enumerate() {
            if r.get::<_, i64>(i)? == 0 {
                out.push(display_name(column).to_string());
            }
        }
        Ok(out)
    })
    .context("reading which columns the stored calls fill")
}

/// The name a column goes by outside the table. One differs: the platform's own fee is
/// stored under the first platform's name until S-105 renames it, and is `cost_platform`
/// everywhere a person reads or writes it.
fn display_name(column: &str) -> &str {
    match column {
        "cost_vapi" => "cost_platform",
        other => other,
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "graphify {}", env!("CARGO_PKG_VERSION"))?;
        let Some(orgs) = &self.orgs else {
            writeln!(f, "database   {} (not there yet)", self.path.display())?;
            return write!(
                f,
                "Nothing is stored. `graphify demo` makes a synthetic org to look at; \
                 `graphify serve` opens Settings, where an org and its key are added."
            );
        };
        writeln!(f, "database   {}", self.path.display())?;
        writeln!(f, "orgs       {}", orgs.len())?;
        for org in orgs {
            write!(f, "\n{org}")?;
        }
        if orgs.iter().any(|o| o.calls > 0) {
            write!(
                f,
                "\n\"Not reported\" is read off the calls stored: a column that is empty on \
                 every one of them. It is not a list the source declares, and a chart over \
                 such a column shows \"—\"."
            )?;
        }
        Ok(())
    }
}

impl fmt::Display for Org {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let imported = self.provider == file::NAME;
        writeln!(f, "org {}", self.name)?;
        if self.known {
            writeln!(f, "  provider      {}", self.provider)?;
        } else {
            writeln!(
                f,
                "  provider      {} — not one this build knows ({}); it cannot be synced",
                self.provider,
                sources::PROVIDERS.join(", ")
            )?;
        }
        writeln!(f, "  key           {}", self.key)?;
        match &self.newest {
            Some(at) => writeln!(f, "  calls         {}, newest created {at}", self.calls)?,
            None => writeln!(f, "  calls         {}", self.calls)?,
        }
        writeln!(
            f,
            "  last {}   {}",
            if imported { "import" } else { "sync  " },
            self.last_written.as_deref().unwrap_or("never")
        )?;
        if self.calls == 0 {
            writeln!(f, "  not reported  nothing is stored yet, so nothing can be said")
        } else if self.unreported.is_empty() {
            writeln!(f, "  not reported  nothing: every column is filled on at least one call")
        } else {
            writeln!(
                f,
                "  not reported  on any of the {} stored calls: {}",
                self.calls,
                self.unreported.join(", ")
            )
        }
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Key::NotNeeded => f.write_str("not needed"),
            Key::Environment(var) => write!(f, "present, from the environment ({var})"),
            Key::Stored => f.write_str("present, in the encrypted store (not decrypted or tested here)"),
            Key::Missing(Some(var)) => {
                write!(f, "missing — set {var}, or add one on the Settings page")
            }
            Key::Missing(None) => f.write_str("missing"),
        }
    }
}
