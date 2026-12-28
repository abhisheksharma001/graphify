//! A pattern, taken to another org (S-152).
//!
//! Three things, and the order matters because only the middle one can cost anything:
//!
//! 1. [`copy`] — the pattern's *definition* is written as a new row in the other org. Free.
//! 2. [`check`] — a sample of **that org's own** calls, to be labelled against the
//!    pattern's criterion. This only builds the request; the caller starts it as an
//!    ordinary labelling job, which parks on its price and reads nothing until a go.
//! 3. [`record`] — the rule is run over the calls that were labelled and the agreement
//!    is written on the pattern. Free: the labels were bought in step 2.
//!
//! **What crosses and what does not.** A copy carries what the pattern *is*: its name,
//! its criterion, its plan, its rule, its chart, the model that learned it. It carries
//! nothing the pattern *found*: no label, no match, no evidence, no call id, no
//! assistant selection, and neither `agreement` nor `sample_size` — those two are a
//! measurement of the rule against the first org's calls, and a number measured
//! somewhere else, shown here, would be a claim nobody checked. They are NULL on a copy
//! until step 3 measures them on this org's calls.
//!
//! **A copy never spends.** It is always `free` mode whatever the original was: a
//! model-backed mode on the copy would be a daily spend in an org where nobody clicked.
//!
//! This file names no provider. It reads which one each org is on and hands the two words
//! to `rules::portability`.

use crate::db::{CheckedLabel, Db, Job, Pattern};
use crate::rules;
use crate::sources;
use anyhow::{anyhow, Context, Result};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

/// The most calls one check will label. A ceiling on what a single click can be asked
/// to price; the price itself is still shown and still needs its go.
pub const MAX_SAMPLE: usize = 200;

/// How many calls a check reads when nobody said. The wizard's own default.
pub const DEFAULT_SAMPLE: usize = 25;

/// Why a request was turned down, by whose fault it was.
#[derive(Debug)]
pub enum Refused {
    /// There is no such pattern, org or job.
    Missing(String),
    /// The request is wrong in itself.
    Bad(String),
    /// The request is fine and the state of things does not allow it.
    Conflict(String),
    /// Something broke.
    Failed(anyhow::Error),
}

impl From<anyhow::Error> for Refused {
    fn from(e: anyhow::Error) -> Self {
        Refused::Failed(e)
    }
}

impl From<rusqlite::Error> for Refused {
    fn from(e: rusqlite::Error) -> Self {
        Refused::Failed(e.into())
    }
}

/// What a copy made.
#[derive(Debug)]
pub struct Copied {
    /// The new pattern's id, in the other org.
    pub id: i64,
    /// How many of that org's calls the rule matched, of how many it has. Counted there,
    /// by the rule, just now — never carried over.
    pub matched: usize,
    pub of: usize,
    /// What will not mean in that org what it meant in this one.
    pub warnings: Vec<String>,
}

fn pattern(db: &Db, id: i64) -> Result<(Pattern, i64), Refused> {
    let found = db.pattern(id)?.ok_or_else(|| Refused::Missing(format!("no pattern {id}")))?;
    let org = found
        .org_id
        .ok_or_else(|| Refused::Conflict(format!("pattern {id} belongs to no org")))?;
    Ok((found, org))
}

/// Write `pattern_id`'s definition as a new pattern in `to_org`, and count it there.
pub fn copy(db: &mut Db, pattern_id: i64, to_org: i64) -> Result<Copied, Refused> {
    let (original, from_org) = pattern(db, pattern_id)?;
    if from_org == to_org {
        return Err(Refused::Bad(format!(
            "pattern {pattern_id} is already in that org; a copy goes to another one"
        )));
    }
    let from = db.org_by_id(from_org)?.ok_or_else(|| Refused::Missing(format!("no org {from_org}")))?;
    let to = db.org_by_id(to_org)?.ok_or_else(|| Refused::Missing(format!("no org {to_org}")))?;
    let Some(rule_text) = original.rule.as_deref() else {
        return Err(Refused::Conflict(format!(
            "pattern {pattern_id} has no rule yet, so there is nothing to run anywhere else"
        )));
    };
    let name = original.name.clone().unwrap_or_else(|| format!("#{pattern_id}"));
    let rule = rules::validate(rule_text, &name).map_err(|e| Refused::Conflict(format!("{e:#}")))?;

    let mut warnings = Vec::new();
    if let Some(said) =
        rules::portability(&rule, sources::provider_of(&from), sources::provider_of(&to))
    {
        warnings.push(said);
    }
    let known = tool_names(db, to_org)?;
    let unknown: Vec<&str> = rule
        .tool_names()
        .into_iter()
        .filter(|name| !known.contains(&name.to_lowercase()))
        .collect();
    if !unknown.is_empty() {
        warnings.push(format!(
            "The rule asks about tools {unknown:?}, which no agent and no call in {} has. \
             There, a tool_called condition on one of them never holds and a \
             tool_not_called condition always does.",
            to.name
        ));
    }

    // One row, and `Db::copy_pattern` lists the columns that cross.
    let id = db.copy_pattern(&original, to_org, &crate::now())?;

    // The rule half over the other org's own calls. Arithmetic, in every mode.
    let applied = rules::apply_one(db, id)
        .map_err(Refused::Failed)?
        .ok_or_else(|| Refused::Failed(anyhow!("the copy has no rule to run")))?;

    Ok(Copied { id, matched: applied.matched, of: applied.of, warnings })
}

/// Every tool name an org knows: what its catalog lists and what its calls invoked,
/// lower-cased, because a rule compares tool names without case.
fn tool_names(db: &Db, org_id: i64) -> Result<HashSet<String>> {
    let mut stmt = db.conn().prepare(
        "SELECT name FROM tools WHERE org_id = ?1 AND name IS NOT NULL
         UNION
         SELECT name FROM tool_calls WHERE org_id = ?1 AND name IS NOT NULL",
    )?;
    let rows = stmt.query_map([org_id], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?.iter().map(|n| n.trim().to_lowercase()).collect())
}

/// What to ask and how much it may cost, as the person chose them.
#[derive(Debug)]
pub struct Ask<'a> {
    pub model: &'a str,
    pub max_usd: f64,
    /// How many of the org's newest calls to read. `None` is [`DEFAULT_SAMPLE`].
    pub last: Option<usize>,
}

/// A labelling request for a sample of the pattern's own org, and whose org that is.
#[derive(Debug)]
pub struct Check {
    pub org_id: i64,
    /// The body of a `label` job, exactly as the brain reads one.
    pub body: Value,
    /// How many calls it names.
    pub calls: usize,
}

/// Build the request that checks a pattern against its own org's calls.
///
/// Builds, and nothing else: no process is started and no row is written. The caller
/// starts it as a labelling job, which is the kind that parks on its price.
///
/// The criterion and the plan are the pattern's own, read here from the row. A browser
/// does not get to say what question the labels answer: [`record`] writes them down as
/// this pattern's agreement, and they have to have been about this pattern.
pub fn check(db: &Db, pattern_id: i64, ask: &Ask<'_>) -> Result<Check, Refused> {
    let (found, org_id) = pattern(db, pattern_id)?;
    if !(ask.max_usd > 0.0 && ask.max_usd.is_finite()) {
        return Err(Refused::Bad("max_usd must be a positive number of dollars".into()));
    }
    let last = ask.last.unwrap_or(DEFAULT_SAMPLE);
    if last == 0 || last > MAX_SAMPLE {
        return Err(Refused::Bad(format!("last must be between 1 and {MAX_SAMPLE}")));
    }
    let criterion = found
        .criterion
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .ok_or_else(|| Refused::Conflict(format!("pattern {pattern_id} has no criterion to label against")))?;
    let plan: Value = found
        .plan
        .as_deref()
        .and_then(|p| serde_json::from_str(p).ok())
        .filter(Value::is_object)
        .ok_or_else(|| Refused::Conflict(format!("pattern {pattern_id} has no plan to label against")))?;
    if found.rule.is_none() {
        return Err(Refused::Conflict(format!("pattern {pattern_id} has no rule to check")));
    }

    // Newest first, and only calls with something to read: one with no transcript is not
    // sent to a model and would only shrink the sample the price was quoted for.
    let mut stmt = db.conn().prepare(
        "SELECT id FROM calls
          WHERE org_id = ?1 AND transcript IS NOT NULL AND trim(transcript) <> ''
          ORDER BY created_at DESC, id LIMIT ?2",
    )?;
    let ids: Vec<String> = stmt
        .query_map(params![org_id, last as i64], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    if ids.is_empty() {
        return Err(Refused::Conflict(
            "this org has no calls with a transcript, so there is nothing to check the rule against".into(),
        ));
    }

    Ok(Check {
        org_id,
        calls: ids.len(),
        body: json!({
            "criterion": criterion,
            "plan": plan,
            "call_ids": ids,
            "model": ask.model,
            "max_usd": ask.max_usd,
            // An id names a call only inside an org (S-104).
            "org_id": org_id,
        }),
    })
}

/// What a check found, as written on the pattern.
#[derive(Debug, PartialEq)]
pub struct Recorded {
    /// The fraction of the sample the rule and the labeller agree on — over every call
    /// in it, the way the wizard counts: a call both said no to is one they agree about.
    pub agreement: f64,
    pub agreed: usize,
    pub of: usize,
    pub matched_by_rule: usize,
    pub matched_by_model: usize,
    /// Labelled calls that are no longer stored (retention took them between the go and
    /// now). Left out of every figure above rather than counted either way.
    pub gone: usize,
}

struct Label {
    call_id: String,
    matched: bool,
    evidence: Option<String>,
}

/// Run the pattern's rule over the calls a finished labelling job read, and write the
/// agreement on the pattern.
///
/// Refuses any job that is not a finished labelling of **this pattern's org** asking
/// **this pattern's question**. That is the whole of what keeps one org's labels off
/// another org's pattern: the job row says whose calls it read and what it was asked,
/// and both have to be the pattern's.
///
/// Costs nothing and can be repeated: the same job recorded twice writes the same rows.
pub fn record(db: &mut Db, pattern_id: i64, job_id: i64) -> Result<Recorded, Refused> {
    let (found, org_id) = pattern(db, pattern_id)?;
    let job = db.job(job_id)?.ok_or_else(|| Refused::Missing(format!("no job {job_id}")))?;
    let labels = labels_for(&found, org_id, &job, db)?;

    let name = found.name.clone().unwrap_or_else(|| format!("#{pattern_id}"));
    let rule_text = found
        .rule
        .as_deref()
        .ok_or_else(|| Refused::Conflict(format!("pattern {pattern_id} has no rule to check")))?;
    let rule = rules::validate(rule_text, &name).map_err(|e| Refused::Conflict(format!("{e:#}")))?;

    let subjects: HashMap<String, rules::Subject> = rules::subjects(db, org_id)?
        .into_iter()
        .map(|s| (s.id.clone(), s))
        .collect();

    let mut rows = Vec::new();
    let (mut agreed, mut by_rule, mut by_model, mut gone) = (0, 0, 0, 0);
    for label in &labels {
        let Some(call) = subjects.get(&label.call_id) else {
            gone += 1;
            continue;
        };
        let hit = rules::matches(&rule, call);
        agreed += usize::from(hit == label.matched);
        by_rule += usize::from(hit);
        by_model += usize::from(label.matched);
        rows.push((label, hit));
    }
    if rows.is_empty() {
        return Err(Refused::Conflict(
            "none of the calls that job labelled is still stored, so there is nothing to measure".into(),
        ));
    }
    let agreement = agreed as f64 / rows.len() as f64;

    let checked: Vec<CheckedLabel<'_>> = rows
        .iter()
        .map(|(label, hit)| CheckedLabel {
            call_id: &label.call_id,
            llm_match: label.matched,
            rule_match: *hit,
            evidence: label.evidence.as_deref(),
        })
        .collect();
    db.record_agreement(pattern_id, org_id, &checked, agreement)?;

    Ok(Recorded {
        agreement,
        agreed,
        of: rows.len(),
        matched_by_rule: by_rule,
        matched_by_model: by_model,
        gone,
    })
}

/// The labels in `job`, once it has been shown to be a finished labelling of this
/// pattern's org on this pattern's question.
fn labels_for(found: &Pattern, org_id: i64, job: &Job, db: &Db) -> Result<Vec<Label>, Refused> {
    let id = job.id;
    if job.kind != crate::jobs::Kind::Label.as_str() {
        return Err(Refused::Bad(format!("job {id} is a {} job, not a labelling", job.kind)));
    }
    if job.status != crate::jobs::DONE {
        return Err(Refused::Conflict(format!(
            "job {id} is {}, and only a finished labelling has labels to measure against",
            job.status
        )));
    }
    let job_org: Option<i64> = db
        .conn()
        .query_row("SELECT org_id FROM jobs WHERE id = ?1", [id], |r| r.get(0))
        .optional()?
        .flatten();
    if job_org != Some(org_id) {
        return Err(Refused::Conflict(format!(
            "job {id} read another org's calls; a pattern is measured against its own org's"
        )));
    }

    let asked: Value = job
        .input
        .as_deref()
        .and_then(|t| serde_json::from_str(t).ok())
        .ok_or_else(|| Refused::Conflict(format!("job {id} did not keep what it was asked")))?;
    let asked = asked.get("body").unwrap_or(&asked);
    let same_question = asked.get("criterion").and_then(Value::as_str).map(str::trim)
        == found.criterion.as_deref().map(str::trim)
        && asked.get("plan")
            == found.plan.as_deref().and_then(|p| serde_json::from_str::<Value>(p).ok()).as_ref();
    if !same_question {
        return Err(Refused::Conflict(format!(
            "job {id} labelled calls against a different criterion or plan than this pattern's"
        )));
    }

    let output: Value = job
        .output
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .context("the job's output is not JSON")?
        .ok_or_else(|| Refused::Conflict(format!("job {id} returned nothing")))?;
    let list = output
        .get("labels")
        .and_then(Value::as_array)
        .ok_or_else(|| Refused::Conflict(format!("job {id} returned no labels")))?;
    let mut labels = Vec::with_capacity(list.len());
    for entry in list {
        let (Some(call_id), Some(matched)) = (
            entry.get("call_id").and_then(Value::as_str),
            entry.get("match").and_then(Value::as_bool),
        ) else {
            return Err(Refused::Conflict(format!("job {id} returned a label with no call or no verdict")));
        };
        labels.push(Label {
            call_id: call_id.to_string(),
            matched,
            evidence: entry.get("evidence").and_then(Value::as_str).map(str::to_string),
        });
    }
    if labels.is_empty() {
        return Err(Refused::Conflict(format!("job {id} labelled no calls")));
    }
    Ok(labels)
}
