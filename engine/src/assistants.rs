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
    pub tools: usize,
    pub written: usize,
    pub unchanged: usize,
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
        )
    }
}

pub async fn run(db: &Db, org: &str, source: &dyn Source) -> Result<Report> {
    let Some(org) = db.org_by_name(org)? else {
        bail!("no org named {org}");
    };
    let fetched_at = now();
    let catalog = source.catalog(org.id).await?;

    let mut tools = 0;
    for mut row in catalog.tools {
        row.fetched_at = Some(fetched_at.clone());
        db.upsert_tool(&row)?;
        tools += 1;
    }

    let (mut written, mut unchanged) = (0, 0);
    let mut names = Vec::new();
    for mut row in catalog.assistants {
        names.push(row.name.clone().unwrap_or_else(|| row.id.clone()));
        // A provider versions an assistant on every edit, and the prompt is the part that
        // changes what the brain sees, so those two together decide staleness.
        if db.assistant_fingerprint(&row.id)?
            == Some((row.version.clone(), row.prompt_sha256.clone()))
        {
            unchanged += 1;
            continue;
        }
        row.fetched_at = Some(fetched_at.clone());
        db.upsert_assistant(&row)?;
        written += 1;
    }

    Ok(Report {
        org: org.name,
        tools,
        written,
        unchanged,
        names,
    })
}
