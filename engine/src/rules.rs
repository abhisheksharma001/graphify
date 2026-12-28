//! The rule DSL: what a pattern is, and what running one over a call means.
//!
//! A rule is data — a JSON object with a fixed set of keys — and this module is the only
//! thing in the engine that reads one. Nothing here evaluates anything: the closest it
//! comes is a regular expression, and `regex` has no backreferences and no backtracking,
//! so a rule a model wrote cannot be made to run for ever.
//!
//! Two halves. Everything above `apply` is pure and has never heard of SQLite, which is
//! what lets a test state a rule, a transcript and the answer with no database in the way.
//! `apply` is the driver under the `graphify apply` subcommand, and owns the only SQL.

use crate::db::Db;
use crate::source::Speaker;
use anyhow::{bail, Context, Result};
use regex::{Regex, RegexBuilder};
use serde::Deserialize;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

/// Ceiling on one compiled regex. A model writes these, and a pathological pattern can
/// compile to an enormous automaton without ever looking wrong. 1 MB is far past anything
/// a phrase-matching rule needs.
const REGEX_BYTES: usize = 1 << 20;

/// The most regular expressions one rule may hold (S-184). Each is tried on every line of
/// every call the rule is run over, and a rule is run over a whole org with the database
/// held — so how many there may be is a limit on how long everything else waits. The
/// rules a model has written for this hold a handful.
pub const MAX_REGEXES: usize = 50;

/// The most entries any other list in a rule may hold (S-184): `any_phrases`,
/// `ended_reasons`, `ended_groups`, `tool_called`, `tool_not_called`. Every one is a list
/// of alternatives compared against each call.
pub const MAX_LISTED: usize = 200;

/// The most text the phrases and the regular expressions of one rule may add up to, in
/// bytes (S-184). [`REGEX_BYTES`] bounds what one expression compiles to; this bounds how
/// much there is to compile and to search for. The other lists hold names and codes that
/// are compared whole, and are counted and not weighed.
pub const MAX_PATTERN_BYTES: usize = 16 * 1024;

/// The DSL, exactly as `docs/spec.md` spells it and exactly as `SynthesizeRule` returns
/// it. Every field is optional; an empty rule matches every call.
///
/// **A list means "any of these".** `ended_reasons` holds alternatives, not requirements,
/// and so do `tool_called` and the rest — which makes `tool_not_called` the plain negation
/// of `tool_called` rather than a second thing to learn.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Rule {
    /// Case-insensitive substrings of one line of the transcript.
    pub any_phrases: Vec<String>,
    /// Regular expressions over the same lines. Compiled case-insensitively — a
    /// transcript is speech recognition output, and a rule written in lower case must not
    /// miss a capitalised sentence. `(?-i)` turns that back off for one pattern.
    pub regex: Vec<String>,
    /// `user`, `bot`, or `any`. Absent is `any`. Filters which lines the phrases and the
    /// regexes are allowed to look at, and nothing else.
    pub speaker: Option<String>,
    pub ended_reasons: Vec<String>,
    pub ended_groups: Vec<String>,
    pub tool_called: Vec<String>,
    pub tool_not_called: Vec<String>,
    /// `true`: at least one tool call failed. `false`: none did.
    pub tool_failed: Option<bool>,
    pub transferred: Option<bool>,
    pub min_duration_s: Option<f64>,
    pub max_duration_s: Option<f64>,
}

/// Everything a rule is allowed to look at, and the shape `rule-check --calls` reads.
///
/// Narrower than a `calls` row on purpose: a rule has no business seeing costs, latencies
/// or the slim payload, and `apply` should not drag them off disk to find that out.
///
/// Unknown keys are refused for the same reason they are in a rule: this file is a
/// contract with the brain, and a `transcripts` where `transcript` was meant would answer
/// every question about words with "no" and look like a rule that simply did not match.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Subject {
    pub id: String,
    pub transcript: Option<String>,
    pub ended_reason: Option<String>,
    pub ended_group: Option<String>,
    pub transferred: Option<bool>,
    pub duration_s: Option<f64>,
    pub tool_calls: Vec<Tool>,
}

/// The part of a `tool_calls` row a rule can see: which tool, and whether it failed.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Tool {
    pub name: Option<String>,
    pub failed: Option<bool>,
}

/// Which side of the conversation a line came from. `Other` is the system line and
/// anything else a transcript labels: a real speaker, so it starts a turn, but neither of the two
/// the DSL can ask for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Side {
    User,
    Bot,
    Other,
}

/// A rule that has been checked over: its regexes are compiled and its speaker is a word
/// this module knows.
///
/// [`matches`] takes one of these rather than a bare [`Rule`] so a rule that cannot work
/// fails once, loudly, where it was loaded — never as a quiet `false` on every call in the
/// org — and so `apply` compiles each regex once instead of once per call.
#[derive(Debug)]
pub struct Checked {
    rule: Rule,
    regexes: Vec<Regex>,
    /// `None` is `any`: no filter at all, rather than a third side.
    speaker: Option<Side>,
}

/// Parse a rule and compile it, or say what is wrong with it and name the pattern it
/// belongs to.
///
/// Unknown keys are an error rather than something to ignore. A model that invents
/// `min_turns` has to be told: a silently dropped condition leaves a rule that matches
/// calls it was never meant to, and the count it feeds looks perfectly reasonable.
///
/// `name` opens every message here and is used verbatim, so `apply` can say which pattern
/// and `rule-check` can name the file. The caller that hits this is `apply`, running
/// patterns it did not write, and "bad regex" with nothing attached is a search.
pub fn validate(json: &str, name: &str) -> Result<Checked> {
    let rule: Rule =
        serde_json::from_str(json).with_context(|| format!("{name}: not a valid rule"))?;

    // How much of it there is, before any of it is compiled (S-184). Counting costs
    // nothing; compiling twenty thousand expressions took seconds and running them took
    // the database away from everybody for as long as it lasted.
    if rule.regex.len() > MAX_REGEXES {
        bail!(
            "{name}: regex holds {} expressions, and a rule holds at most {MAX_REGEXES}",
            rule.regex.len()
        );
    }
    for (key, list) in [
        ("any_phrases", &rule.any_phrases),
        ("ended_reasons", &rule.ended_reasons),
        ("ended_groups", &rule.ended_groups),
        ("tool_called", &rule.tool_called),
        ("tool_not_called", &rule.tool_not_called),
    ] {
        if list.len() > MAX_LISTED {
            bail!(
                "{name}: {key} holds {} entries, and a list in a rule holds at most {MAX_LISTED}",
                list.len()
            );
        }
    }
    let bytes: usize = rule.any_phrases.iter().chain(&rule.regex).map(String::len).sum();
    if bytes > MAX_PATTERN_BYTES {
        bail!(
            "{name}: the phrases and regular expressions add up to {bytes} bytes, and a rule \
             holds at most {MAX_PATTERN_BYTES}"
        );
    }

    let speaker = match rule.speaker.as_deref().map(str::trim).map(str::to_lowercase) {
        None => None,
        Some(word) => match word.as_str() {
            "any" | "" => None,
            "user" => Some(Side::User),
            "bot" => Some(Side::Bot),
            other => bail!("{name}: speaker must be user, bot or any, not {other:?}"),
        },
    };

    // An empty phrase is a substring of every line, so a rule holding one matches the
    // whole org while looking like it selects something.
    if let Some(blank) = rule.any_phrases.iter().find(|p| p.trim().is_empty()) {
        bail!("{name}: an empty phrase would match every call: {blank:?}");
    }

    let mut regexes = Vec::with_capacity(rule.regex.len());
    for pattern in &rule.regex {
        regexes.push(
            RegexBuilder::new(pattern)
                .case_insensitive(true)
                .size_limit(REGEX_BYTES)
                .build()
                .with_context(|| format!("{name}: bad regex {pattern:?}"))?,
        );
    }

    Ok(Checked {
        rule,
        regexes,
        speaker,
    })
}

impl Checked {
    /// The words in this rule that belong to one provider (S-151): the raw codes in
    /// `ended_reasons`, as written, blanks left out.
    ///
    /// Everything else a rule can say is graphify's own. A phrase is what a person said.
    /// `ended_groups` are the same eleven for every source, `transferred` and the
    /// durations are normalised columns, and `speaker` is one of three words the seam
    /// writes. A raw reason is the one condition whose meaning stops at the provider it
    /// was read from: the same call, ended the same way, carries a different code on
    /// another platform, so the condition does not fail there — it silently never holds.
    pub fn provider_codes(&self) -> Vec<&str> {
        self.rule
            .ended_reasons
            .iter()
            .map(|code| code.trim())
            .filter(|code| !code.is_empty())
            .collect()
    }

    /// The tool names this rule asks about, in `tool_called` and `tool_not_called`. They
    /// are an org's own words rather than a provider's — whoever built the agent named
    /// them — so they travel between two orgs only when both agents have the tool.
    pub fn tool_names(&self) -> Vec<&str> {
        self.rule
            .tool_called
            .iter()
            .chain(&self.rule.tool_not_called)
            .map(|name| name.trim())
            .filter(|name| !name.is_empty())
            .collect()
    }
}

/// What to tell somebody who is about to run a rule written on one provider's calls over
/// another's, or `None` when there is nothing to tell: the providers are the same, or the
/// rule uses no provider's codes and so means the same everywhere.
///
/// A warning and not a refusal. Two providers may well share a code, and a file of calls
/// is free to use whatever codes its author likes; the rule is still a valid rule and
/// still runs. What must not happen is that it runs, matches nothing, and looks like a
/// pattern that simply did not occur.
///
/// The providers are passed in as the words `orgs.provider` holds. This module knows
/// none of them.
pub fn portability(rule: &Checked, written_on: &str, applied_to: &str) -> Option<String> {
    let codes = rule.provider_codes();
    if codes.is_empty() || written_on.trim().eq_ignore_ascii_case(applied_to.trim()) {
        return None;
    }
    Some(format!(
        "ended_reasons {codes:?} are {written_on}'s own codes for how a call ended. On \
         {applied_to} calls that condition holds only where {applied_to} happens to use the \
         same code, and otherwise matches nothing without saying so. ended_groups mean the \
         same on every source: use them where they are narrow enough."
    ))
}

/// Does this call match this rule?
///
/// The text half and the structural half, both of which must hold. Spelled out in the
/// spec as: any phrase or any regex on lines from `speaker` (both empty = true), AND every
/// non-null, non-empty structural condition.
pub fn matches(rule: &Checked, call: &Subject) -> bool {
    text_hit(rule, call) && structure_holds(rule, call)
}

fn text_hit(rule: &Checked, call: &Subject) -> bool {
    if rule.rule.any_phrases.is_empty() && rule.regexes.is_empty() {
        return true;
    }
    // A rule that asks about words cannot be answered about a call with no transcript.
    // Unknown is not "no match" for a good reason, but a count has to put it somewhere,
    // and counting it as a match would invent the evidence.
    let Some(transcript) = call.transcript.as_deref() else {
        return false;
    };
    let phrases: Vec<String> = rule
        .rule
        .any_phrases
        .iter()
        .map(|p| p.trim().to_lowercase())
        .collect();

    turns(transcript)
        .iter()
        .filter(|(side, _)| rule.speaker.is_none_or(|want| *side == want))
        .any(|(_, text)| {
            let lower = text.to_lowercase();
            phrases.iter().any(|p| lower.contains(p))
                || rule.regexes.iter().any(|r| r.is_match(text))
        })
}

fn structure_holds(checked: &Checked, call: &Subject) -> bool {
    let rule = &checked.rule;

    if !rule.ended_reasons.is_empty() && !listed(&rule.ended_reasons, call.ended_reason.as_deref())
    {
        return false;
    }
    if !rule.ended_groups.is_empty() && !listed(&rule.ended_groups, call.ended_group.as_deref()) {
        return false;
    }
    if !rule.tool_called.is_empty() && !called(call, &rule.tool_called) {
        return false;
    }
    if !rule.tool_not_called.is_empty() && called(call, &rule.tool_not_called) {
        return false;
    }
    if let Some(want) = rule.tool_failed {
        let failed = call.tool_calls.iter().any(|t| t.failed == Some(true));
        if failed != want {
            return false;
        }
    }
    // `Some(want)`, not `unwrap_or(false)`: a call whose `transferred` is NULL is a call
    // nobody knows about, and it must not answer either question. Same rule as the UI's
    // NULL → "—".
    if let Some(want) = rule.transferred {
        if call.transferred != Some(want) {
            return false;
        }
    }
    if let Some(min) = rule.min_duration_s {
        if !call.duration_s.is_some_and(|d| d >= min) {
            return false;
        }
    }
    if let Some(max) = rule.max_duration_s {
        if !call.duration_s.is_some_and(|d| d <= max) {
            return false;
        }
    }
    true
}

/// Is `value` one of `list`? Compared without case and without surrounding space: these
/// are identifiers a model copied out of a prompt, and a capital letter is not a different
/// tool. A missing value is in no list — NULL is not a member of anything.
fn listed(list: &[String], value: Option<&str>) -> bool {
    let Some(value) = value else {
        return false;
    };
    let value = value.trim();
    list.iter().any(|want| want.trim().eq_ignore_ascii_case(value))
}

fn called(call: &Subject, names: &[String]) -> bool {
    call.tool_calls
        .iter()
        .any(|t| listed(names, t.name.as_deref()))
}

/// Who a transcript puts in front of a line. Three spellings and no synonyms (S-154): a
/// source wrote this text through `source::Speaker`, so anything else before a colon is
/// part of a sentence. `timeline.rs` reads turns through this same parser, so the drawer a
/// reader checks a match against and the rule that produced it cannot disagree on who
/// said what.
fn side(head: &str) -> Option<Side> {
    Speaker::of_label(head).map(|speaker| match speaker {
        Speaker::User => Side::User,
        Speaker::Agent => Side::Bot,
        Speaker::System => Side::Other,
    })
}

/// The transcript as turns. It is one string of `Speaker: line` rows; a line whose
/// head is a known speaker starts a turn and **anything else continues the previous one**,
/// so a colon inside a sentence never invents a speaker and no line is ever dropped.
///
/// A transcript that opens with an unlabelled line has a turn nobody claimed. It is
/// `Other`, so a rule asking about the user or the bot passes over it rather than
/// guessing which of them it was.
pub(crate) fn turns(transcript: &str) -> Vec<(Side, String)> {
    let mut out: Vec<(Side, String)> = Vec::new();
    for line in transcript.lines() {
        if let Some(at) = line.find(':') {
            if let Some(side) = side(&line[..at]) {
                out.push((side, line[at + 1..].trim().to_string()));
                continue;
            }
        }
        let rest = line.trim();
        if rest.is_empty() {
            continue;
        }
        match out.last_mut() {
            Some((_, text)) => {
                text.push('\n');
                text.push_str(rest);
            }
            None => out.push((Side::Other, rest.to_string())),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// The driver. Everything above this line is pure.
// ---------------------------------------------------------------------------

/// What one pattern did, for the line `graphify apply` prints about it.
#[derive(Debug)]
pub struct Applied {
    pub name: String,
    pub matched: usize,
    pub of: usize,
}

/// The mode a rule alone decides. The other two have a model in the loop, and what that
/// changes for the rule half is spelled out on [`run_one`].
pub const FREE: &str = "free";

/// A `patterns` row as `apply` needs it.
struct Stored {
    id: i64,
    org_id: Option<i64>,
    name: String,
    rule: Option<String>,
    mode: String,
}

/// Re-run every free-mode pattern's rule over its org's calls, replacing that pattern's
/// `source='rule'` matches.
///
/// Only `mode='free'`. Those are the patterns a rule alone decides, so re-counting them is
/// arithmetic and costs nothing — which is the whole reason to have a rule engine. Hybrid
/// and full patterns have a model in the loop and a daily cap on it; re-running one is
/// spending money, and no plain `graphify apply` is going to do that.
///
/// A pattern with no rule yet, or with no org, is skipped rather than an error: it is a
/// row someone is halfway through creating, not a mistake. A pattern whose rule is broken
/// **is** an error, and it names the pattern.
pub fn apply(db: &mut Db) -> Result<Vec<Applied>> {
    let patterns = free_patterns(db)?;
    // One org's calls are read once however many of its patterns want them. The transcript
    // column is the biggest thing here, and reading it per pattern is the easy waste.
    let mut by_org: HashMap<i64, Vec<Subject>> = HashMap::new();
    let mut report = Vec::new();

    for pattern in patterns {
        let (Some(org_id), Some(json)) = (pattern.org_id, pattern.rule.as_deref()) else {
            continue;
        };
        if let Entry::Vacant(slot) = by_org.entry(org_id) {
            slot.insert(subjects(db, org_id)?);
        }
        report.push(run_one(
            db,
            pattern.id,
            org_id,
            &pattern.name,
            json,
            &by_org[&org_id],
            &pattern.mode,
        )?);
    }
    Ok(report)
}

/// Re-run the rule half of every pattern in one org, whatever mode each is in.
///
/// [`apply`] is the subcommand and stays free-only, because re-counting a model-backed
/// pattern from the outside is somebody asking for a number and getting a bill. This runs
/// inside `sync`, immediately before the daily run that reads what it selected — and in
/// hybrid the rule *is* the prefilter, so a prefilter that has not seen this morning's
/// calls is a model that reads none of them.
///
/// It still costs nothing: this is the rule half in every mode, the same arithmetic
/// `apply_one` does behind the Re-apply button.
pub fn apply_org(db: &mut Db, org_id: i64) -> Result<Vec<Applied>> {
    let patterns = org_patterns(db, org_id)?;
    let calls = subjects(db, org_id)?;
    let mut report = Vec::new();
    for pattern in patterns {
        let Some(json) = pattern.rule.as_deref() else {
            continue;
        };
        report.push(run_one(
            db,
            pattern.id,
            org_id,
            &pattern.name,
            json,
            &calls,
            &pattern.mode,
        )?);
    }
    Ok(report)
}

/// Re-run one pattern's rule, whatever mode it is in.
///
/// `apply` skips the modes with a model in the loop because re-counting one of those means
/// spending; this does not, because it is only ever the rule half. It replaces the same
/// `source='rule'` rows and leaves the model's answers where they are, so a hybrid pattern
/// asked to re-apply gets its rule re-run and nothing bought.
///
/// `None` for a pattern with no rule yet or no org: a row someone is halfway through
/// making is not an error.
pub fn apply_one(db: &mut Db, id: i64) -> Result<Option<Applied>> {
    let Some(pattern) = db.pattern(id)? else {
        return Ok(None);
    };
    let (Some(org_id), Some(json)) = (pattern.org_id, pattern.rule.as_deref()) else {
        return Ok(None);
    };
    let name = pattern.name.unwrap_or_else(|| format!("#{id}"));
    let mode = pattern.mode.clone().unwrap_or_else(|| FREE.to_string());
    let calls = subjects(db, org_id)?;
    Ok(Some(run_one(db, id, org_id, &name, json, &calls, &mode)?))
}

/// One pattern over one org's calls: validate, match, store, count.
///
/// In `free` the rule is the answer, so its hits are stored as they come. In the two modes
/// with a model in the loop the rule is a prefilter and the model is the answer, so a call
/// the model has read and rejected does not come back as a match when the rule is re-run.
/// Without that, pressing Re-apply on a hybrid pattern would quietly undo every
/// confirmation it had paid for, and the next daily run would not buy them back — those
/// calls have been read once, and a model is not asked the same question twice.
///
/// A free pattern's labels are left alone by this on purpose. The wizard's sample is
/// stored against every pattern, and a free pattern is one whose rule was chosen to
/// disagree with part of that sample by a measured amount — that is what `agreement` is.
fn run_one(
    db: &mut Db,
    id: i64,
    org_id: i64,
    name: &str,
    json: &str,
    calls: &[Subject],
    mode: &str,
) -> Result<Applied> {
    let rule = validate(json, &format!("pattern {name}"))?;
    let mut hits: Vec<String> = calls
        .iter()
        .filter(|c| matches(&rule, c))
        .map(|c| c.id.clone())
        .collect();
    if mode != FREE {
        let rejected = rejected(db, id, org_id)?;
        hits.retain(|call| !rejected.contains(call));
    }
    db.replace_rule_matches(id, &hits)?;
    Ok(Applied {
        name: name.to_string(),
        matched: hits.len(),
        of: calls.len(),
    })
}

fn free_patterns(db: &Db) -> Result<Vec<Stored>> {
    let conn = db.conn();
    let mut stmt = conn.prepare(&format!(
        "SELECT {STORED_COLUMNS} FROM patterns WHERE mode = '{FREE}' ORDER BY id"
    ))?;
    let rows = stmt.query_map([], stored_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn org_patterns(db: &Db, org_id: i64) -> Result<Vec<Stored>> {
    let conn = db.conn();
    let mut stmt = conn.prepare(&format!(
        "SELECT {STORED_COLUMNS} FROM patterns WHERE org_id = ?1 ORDER BY id"
    ))?;
    let rows = stmt.query_map([org_id], stored_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

const STORED_COLUMNS: &str = "id, org_id, name, rule, mode";

fn stored_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Stored> {
    let id: i64 = r.get(0)?;
    Ok(Stored {
        id,
        org_id: r.get(1)?,
        // A pattern need not be named yet, and an error still has to point at it.
        name: r
            .get::<_, Option<String>>(2)?
            .unwrap_or_else(|| format!("#{id}")),
        rule: r.get(3)?,
        // A row with no mode is a free one: that is what the column defaults to, and a
        // pattern nobody has put a model behind is not one this may start spending on.
        mode: r.get::<_, Option<String>>(4)?.unwrap_or_else(|| FREE.to_string()),
    })
}

/// The calls of the pattern's org that a model has read for this pattern and said no about.
///
/// `pattern_labels` is where a verdict lives, so this is a read of what was already paid
/// for rather than a second record of it that could fall out of step.
///
/// By pattern *and* org (S-183). What comes back is a set of bare call ids, laid over the
/// org's calls by the caller, and an id names a call only inside an org: a no stored under
/// this pattern about another org's call of the same id is not a no about this one.
fn rejected(db: &Db, pattern_id: i64, org_id: i64) -> Result<HashSet<String>> {
    let conn = db.conn();
    let mut stmt = conn.prepare(
        "SELECT call_id FROM pattern_labels
          WHERE pattern_id = ?1 AND org_id = ?2 AND llm_match = 0",
    )?;
    let rows = stmt.query_map([pattern_id, org_id], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<HashSet<_>>>()?)
}

/// Every call in the org, with the six columns a rule can read and its tool calls.
pub(crate) fn subjects(db: &Db, org_id: i64) -> Result<Vec<Subject>> {
    let conn = db.conn();
    let mut stmt = conn.prepare(
        "SELECT id, transcript, ended_reason, ended_group, transferred, duration_s
           FROM calls WHERE org_id = ?1",
    )?;
    let mut calls: Vec<Subject> = stmt
        .query_map([org_id], |r| {
            Ok(Subject {
                id: r.get(0)?,
                transcript: r.get(1)?,
                ended_reason: r.get(2)?,
                ended_group: r.get(3)?,
                transferred: r.get(4)?,
                duration_s: r.get(5)?,
                tool_calls: Vec::new(),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    // Every tool call in the org in one query, not one query per call: a thousand calls is
    // otherwise a thousand round trips to answer a question about a handful of them.
    let mut stmt = conn.prepare(
        "SELECT t.call_id, t.name, t.failed
           FROM tool_calls t JOIN calls c ON c.org_id = t.org_id AND c.id = t.call_id
          WHERE c.org_id = ?1",
    )?;
    let rows = stmt.query_map([org_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            Tool {
                name: r.get(1)?,
                failed: r.get(2)?,
            },
        ))
    })?;
    let mut tools: HashMap<String, Vec<Tool>> = HashMap::new();
    for row in rows {
        let (call_id, tool) = row?;
        tools.entry(call_id).or_default().push(tool);
    }
    for call in &mut calls {
        if let Some(rows) = tools.remove(&call.id) {
            call.tool_calls = rows;
        }
    }
    Ok(calls)
}
