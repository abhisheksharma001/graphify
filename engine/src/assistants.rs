//! `graphify assistants`: the org's tools and assistants, slimmed on the way in.
//!
//! A live assistant is ~49 KB of JSON, most of it prompt text and plan boilerplate that no
//! chart reads. What lands is the handful of columns the dashboard draws, the system
//! prompt with its hash, and the structured-data schema — the schema being the contract
//! the brain (S-19) later extracts against.
//!
//! Tools are written first because `is_transfer` is what lets a source recognise a
//! transfer that the call's own ending would not name.
//!
//! Where the rows come from is the source's business (`source.rs`); this file stamps them
//! and decides which are worth writing.

use crate::db::Db;
use crate::now;
use crate::source::Source;
use anyhow::{bail, Result};
use std::fmt;

#[derive(Debug)]
pub struct Report {
    pub org: String,
    /// Tools written: new, or rewritten over the org's own row.
    pub tools: usize,
    pub written: usize,
    pub unchanged: usize,
    /// What the source listed and this did not store, because a row with the same id is
    /// another org's (S-183). See [`held_elsewhere`].
    pub tools_elsewhere: usize,
    pub assistants_elsewhere: usize,
    /// Every assistant the org has, in the order the source listed them. An assistant with no
    /// name is listed by id: that is its real identity, not a stand-in for a missing one.
    pub names: Vec<String>,
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "org {}: {} tools, {} assistants written, {} unchanged",
            self.org, self.tools, self.written, self.unchanged
        )?;
        match held_elsewhere(self.assistants_elsewhere, self.tools_elsewhere) {
            Some(held) => write!(f, "; {held}"),
            None => Ok(()),
        }
    }
}

/// "1 assistant and 2 tools not stored, because another org already holds those ids", or
/// `None` when there were none.
///
/// The `assistants` and `tools` tables have room for one row per id, whichever org it
/// belongs to. Two orgs list the same id when one account is connected under two names;
/// the first to sync holds the rows and the second is told here that it does not. Its
/// calls then show no assistant name ("—"), which is true: nothing is stored for it.
pub fn held_elsewhere(assistants: usize, tools: usize) -> Option<String> {
    let counted = |n: usize, what: &str| match n {
        0 => None,
        1 => Some(format!("1 {what}")),
        n => Some(format!("{n} {what}s")),
    };
    let held: Vec<String> =
        [counted(assistants, "assistant"), counted(tools, "tool")].into_iter().flatten().collect();
    if held.is_empty() {
        return None;
    }
    let ids = if assistants + tools == 1 { "that id" } else { "those ids" };
    Some(format!(
        "{} not stored, because another org already holds {ids}",
        held.join(" and ")
    ))
}

pub async fn run(db: &Db, org: &str, source: &dyn Source) -> Result<Report> {
    let Some(org) = db.org_by_name(org)? else {
        bail!("no org named {org}");
    };
    let fetched_at = now();
    let catalog = source.catalog(org.id).await?;

    let (mut tools, mut tools_elsewhere) = (0, 0);
    for mut row in catalog.tools {
        row.fetched_at = Some(fetched_at.clone());
        match db.upsert_tool(&row)? {
            true => tools += 1,
            false => tools_elsewhere += 1,
        }
    }

    let (mut written, mut unchanged, mut assistants_elsewhere) = (0, 0, 0);
    let mut names = Vec::new();
    for mut row in catalog.assistants {
        names.push(row.name.clone().unwrap_or_else(|| row.id.clone()));
        // A provider versions an assistant on every edit, and the prompt is the part that
        // changes what the brain sees, so those two together decide staleness. Asked of
        // this org's own row: another org's copy of the id is not this org's current one.
        if db.assistant_fingerprint(org.id, &row.id)?
            == Some((row.version.clone(), row.prompt_sha256.clone()))
        {
            unchanged += 1;
            continue;
        }
        row.fetched_at = Some(fetched_at.clone());
        match db.upsert_assistant(&row)? {
            true => written += 1,
            false => assistants_elsewhere += 1,
        }
    }

    Ok(Report {
        org: org.name,
        tools,
        written,
        unchanged,
        tools_elsewhere,
        assistants_elsewhere,
        names,
    })
}
