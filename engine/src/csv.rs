//! `graphify import --csv PATH --map MAP`: calls from a spreadsheet export (S-130).
//!
//! A CSV has its own column names and its own idea of a date, so it arrives with a
//! **map**, a JSON object a person wrote: which column is which record key, and — from a
//! closed list of five — how a column's cells are to be read. This file turns each row
//! into a call record, v1, and hands the records to `import`, so everything after that is
//! the import that already exists: strict, all or nothing, retention, the rules re-run.
//!
//! What this file will not do is guess. A column the map does not name is reported and
//! not stored, even when its header is spelled exactly like a record key; a header is
//! matched byte for byte; a cell that does not read as what its key holds is an error
//! naming the record and the column, never a best effort. Proposing a map is S-135's, and
//! that costs money and waits for a go.
//!
//! An empty cell is a value nobody reported: NULL, like a key a JSON record leaves out.
//! Never 0, never false, never "".

use crate::db::Db;
use crate::import::{self, KEYS};
use crate::{clipped, shown};
use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Map, Number, Value};
use std::fmt;

/// The most columns a CSV row may hold (S-184). A call record has some thirty-five keys;
/// a spreadsheet export has a few dozen columns more than it needs. A row is split into
/// its fields before anything is known about it, so without a limit a line of nothing
/// but commas became one allocation per comma.
pub const MAX_COLUMNS: usize = 1_000;

/// The most headers named in one sentence (S-184): the columns a file has, when the map
/// names one it does not; the columns the map left out, in what an import reports. The
/// rest are counted.
pub const LISTED: usize = 50;

/// The transforms a map may name. Closed: a map that names anything else is refused.
pub const TRANSFORMS: [&str; 5] = ["epoch_s", "epoch_ms", "rfc2822", "cents", "bool"];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Transform {
    EpochS,
    EpochMs,
    Rfc2822,
    Cents,
    Bool,
}

/// What a record key holds, which is what decides how a cell under it is read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// Kept as the cell spells it.
    Text,
    /// An instant: RFC 3339 as it stands, or one of the three time transforms.
    Instant,
    /// A decimal number.
    Number,
    /// A decimal number of dollars, or of cents with `cents`.
    Money,
    /// A whole number.
    Whole,
    /// `true` or `false` exactly, or the wider spellings `bool` reads.
    Flag,
    /// Text, or with `bool` a flag: the provider's own verdict on the call.
    Verdict,
    /// The key's own JSON, written in the cell.
    Json,
}

/// How a cell mapped to `key` is read, or `None` for a word that is not a record key.
pub fn kind(key: &str) -> Option<Kind> {
    Some(match key {
        "id" | "assistant_id" | "assistant_version" | "phone_number_id" | "call_type"
        | "status" | "ended_reason" | "ended_group" | "transfer_destination" | "summary"
        | "transcript" | "recording_url" | "schema" | "cost_currency" => Kind::Text,
        "created_at" | "started_at" | "ended_at" => Kind::Instant,
        "duration_s" => Kind::Number,
        "cost" | "cost_stt" | "cost_llm" | "cost_tts" | "cost_platform" | "cost_transport"
        | "cost_analysis" => Kind::Money,
        "llm_prompt_tokens" | "llm_completion_tokens" | "llm_cached_tokens"
        | "tts_characters" => Kind::Whole,
        "transferred" => Kind::Flag,
        "success_eval" => Kind::Verdict,
        "structured" | "turns" | "turn_latencies_ms" | "tool_calls" => Kind::Json,
        _ => return None,
    })
}

impl Transform {
    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "epoch_s" => Self::EpochS,
            "epoch_ms" => Self::EpochMs,
            "rfc2822" => Self::Rfc2822,
            "cents" => Self::Cents,
            "bool" => Self::Bool,
            _ => return None,
        })
    }

    /// A transform reads one kind of cell. Naming it over a key of another kind is a
    /// mistake in the map, found before any row is read.
    fn fits(self, kind: Kind) -> bool {
        match self {
            Self::EpochS | Self::EpochMs | Self::Rfc2822 => kind == Kind::Instant,
            Self::Cents => kind == Kind::Money,
            Self::Bool => matches!(kind, Kind::Flag | Kind::Verdict),
        }
    }
}

#[derive(Debug)]
struct Column {
    header: String,
    key: String,
    kind: Kind,
    transform: Option<Transform>,
}

/// A map, checked: every column it names goes to one record key no other column has.
#[derive(Debug)]
pub struct Mapping(Vec<Column>);

/// Read and check a map. Pure, and done before the CSV is looked at.
pub fn mapping(text: &str) -> Result<Mapping> {
    let value: Value = serde_json::from_str(text).context("the map is not JSON")?;
    let Some(entries) = value.as_object() else {
        bail!("the map must be a JSON object of column names to record keys");
    };
    let mut columns: Vec<Column> = Vec::with_capacity(entries.len());
    for (header, entry) in entries {
        let (key, transform) = match entry {
            Value::String(key) => (key.as_str(), None),
            Value::Object(parts) => {
                for part in parts.keys() {
                    if part != "key" && part != "transform" {
                        bail!(
                            "the map's entry for column {} has {}; it may hold key and transform",
                            shown(header),
                            shown(part)
                        );
                    }
                }
                let key = parts
                    .get("key")
                    .and_then(Value::as_str)
                    .with_context(|| format!("the map's entry for column {} has no key", shown(header)))?;
                let transform = match parts.get("transform") {
                    None => None,
                    Some(Value::String(name)) => Some(name.as_str()),
                    Some(other) => bail!(
                        "the transform for column {} must be a string, and is {}",
                        shown(header),
                        clipped(&other.to_string())
                    ),
                };
                (key, transform)
            }
            other => bail!(
                "the map's entry for column {} must be a record key or {{\"key\": …, \"transform\": …}}, and is {}",
                shown(header),
                clipped(&other.to_string())
            ),
        };
        let Some(kind) = kind(key) else {
            bail!(
                "the map sends column {} to {}, which is not a record key; the keys are {}",
                shown(header),
                shown(key),
                KEYS.join(", ")
            );
        };
        let transform = match transform {
            None => None,
            Some(name) => {
                let Some(t) = Transform::named(name) else {
                    bail!(
                        "the map names transform {} for column {}; the transforms are {}",
                        shown(name),
                        shown(header),
                        TRANSFORMS.join(", ")
                    );
                };
                if !t.fits(kind) {
                    bail!(
                        "the map names transform {name} for column {}, and {key} is not a key {name} can fill",
                        shown(header)
                    );
                }
                Some(t)
            }
        };
        if let Some(first) = columns.iter().find(|c| c.key == key) {
            bail!(
                "the map sends both {} and {} to {key}; one column per key",
                shown(&first.header),
                shown(header)
            );
        }
        columns.push(Column {
            header: header.clone(),
            key: key.to_string(),
            kind,
            transform,
        });
    }
    // The two keys a record cannot be without. Said here, once, rather than as "record 1
    // has no id" about a file whose every row has one in a column nobody mapped.
    for needed in ["id", "created_at"] {
        if !columns.iter().any(|c| c.key == needed) {
            bail!("the map sends no column to {needed}, which every call record needs");
        }
    }
    Ok(Mapping(columns))
}

/// The CSV as call records, and the headers the map did not name. Pure: no database.
pub fn records(csv: &str, map: &Mapping) -> Result<(Vec<Value>, Vec<String>)> {
    records_at_most(csv, map, usize::MAX)
}

/// [`records`], for a CSV that may hold at most `most` of them (S-184).
///
/// A row is read, turned into its record and let go before the next is read, so what is
/// held is the records and one row — never the file split into every cell it has. The
/// count is made as the rows are read: the reading stops at the first one past the limit.
pub fn records_at_most(csv: &str, map: &Mapping, most: usize) -> Result<(Vec<Value>, Vec<String>)> {
    let mut rows = Rows::over(csv);
    let header = rows.next()?.context("the CSV is empty; it needs a header row")?;

    let mut at = Vec::with_capacity(map.0.len());
    for col in &map.0 {
        let mut found = header.iter().enumerate().filter(|(_, h)| **h == col.header);
        let Some((i, _)) = found.next() else {
            bail!(
                "the map names column {}, which the CSV does not have; its columns are {}",
                shown(&col.header),
                quoted(&header)
            );
        };
        if found.next().is_some() {
            bail!(
                "the CSV has more than one column named {}; the map cannot say which",
                shown(&col.header)
            );
        }
        at.push(i);
    }
    let unmapped: Vec<String> = header
        .iter()
        .filter(|h| !map.0.iter().any(|c| c.header == **h))
        .cloned()
        .collect();

    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        if out.len() == most {
            return Err(import::too_many(most));
        }
        let n = out.len() + 1;
        if row.len() != header.len() {
            bail!("record {n} has {} fields and the header has {}", row.len(), header.len());
        }
        let mut record = Map::new();
        for (col, &i) in map.0.iter().zip(&at) {
            let value = cell(col, &row[i])
                .with_context(|| format!("record {n}, column {}", shown(&col.header)))?;
            if let Some(value) = value {
                record.insert(col.key.clone(), value);
            }
        }
        out.push(Value::Object(record));
    }
    if out.is_empty() {
        bail!("the CSV holds a header row and no call records");
    }
    Ok((out, unmapped))
}

/// What one CSV import did: the import, and the columns that were left out of it.
#[derive(Debug)]
pub struct Report {
    pub import: import::Report,
    /// Headers the map did not name, in the file's order. Reported, never stored.
    pub unmapped: Vec<String>,
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.unmapped.is_empty() {
            writeln!(f, "not in the map, not stored: {}", quoted(&self.unmapped))?;
        }
        write!(f, "{}", self.import)
    }
}

/// Import a CSV through a map. Everything wrong with either is found before the database
/// is written to, and from the records on this is `import::run_values`.
pub fn run(db: &mut Db, org: &str, csv: &str, map: &str, create: bool) -> Result<Report> {
    let map = mapping(map)?;
    let (values, unmapped) = records(csv, &map)?;
    let import = import::run_values(db, org, &values, create)?;
    Ok(Report { import, unmapped })
}

/// Headers, as a sentence names them: each one quoted and cut like any other value said
/// back, and the first [`LISTED`] of them, with how many more there were.
fn quoted(names: &[String]) -> String {
    let listed = names.iter().take(LISTED).map(|n| shown(n)).collect::<Vec<_>>().join(", ");
    match names.len().saturating_sub(LISTED) {
        0 => listed,
        more => format!("{listed} and {more} more"),
    }
}

/// One cell, read as its key's kind. `None` is an empty cell: not reported.
fn cell(col: &Column, raw: &str) -> Result<Option<Value>> {
    let text = raw.trim();
    if text.is_empty() {
        return Ok(None);
    }
    Ok(Some(match (col.kind, col.transform) {
        (Kind::Text, None) | (Kind::Verdict, None) => Value::String(raw.to_string()),
        // Left as written: `import` checks it is RFC 3339 and rewrites it as UTC.
        (Kind::Instant, None) => Value::String(text.to_string()),
        (Kind::Instant, Some(Transform::EpochS)) => {
            let s = decimal(text)?;
            // The unit is the map's to state, and the commonest way to state it wrongly
            // lands every call tens of thousands of years from now — where retention,
            // which only ever looks backwards, would never find it.
            if !(0.0..1e11).contains(&s) {
                bail!(
                    "{} is not seconds since 1970; if it is milliseconds, the transform is epoch_ms",
                    clipped(text)
                );
            }
            Value::String(instant((s * 1000.0).round() as i64)?)
        }
        (Kind::Instant, Some(Transform::EpochMs)) => {
            let ms = decimal(text)?;
            if !(1e11..1e14).contains(&ms) {
                bail!(
                    "{} is not milliseconds since 1970; if it is seconds, the transform is epoch_s",
                    clipped(text)
                );
            }
            Value::String(instant(ms.round() as i64)?)
        }
        (Kind::Instant, Some(Transform::Rfc2822)) => {
            let at = DateTime::parse_from_rfc2822(text)
                .map_err(|_| anyhow!("{} is not an RFC 2822 date", shown(text)))?;
            Value::String(at.with_timezone(&Utc).to_rfc3339_opts(SecondsFormat::Millis, true))
        }
        (Kind::Number, None) | (Kind::Money, None) => number(decimal(text)?)?,
        (Kind::Money, Some(Transform::Cents)) => number(decimal(text)? / 100.0)?,
        (Kind::Whole, None) => Value::from(
            text.parse::<i64>().map_err(|_| anyhow!("{} is not a whole number", shown(text)))?,
        ),
        (Kind::Flag, None) => match text {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ => bail!(
                "{} is not true or false; the bool transform reads yes/no, y/n, t/f and 1/0 as well",
                shown(text)
            ),
        },
        (Kind::Flag | Kind::Verdict, Some(Transform::Bool)) => Value::Bool(flag(text)?),
        (Kind::Json, None) => serde_json::from_str(text)
            .map_err(|_| anyhow!("the cell is not JSON, and {} is a key that holds JSON", col.key))?,
        (kind, Some(t)) => bail!("{t:?} cannot fill a {kind:?} key"),
    }))
}

/// A decimal number and nothing else: no currency sign, no thousands separator, and not
/// the `inf` and `NaN` a float parser would otherwise take.
fn decimal(text: &str) -> Result<f64> {
    match text.parse::<f64>() {
        Ok(n) if n.is_finite() => Ok(n),
        _ => bail!("{} is not a number", shown(text)),
    }
}

fn number(n: f64) -> Result<Value> {
    Number::from_f64(n).map(Value::Number).context("is not a number")
}

fn instant(ms: i64) -> Result<String> {
    let at = DateTime::<Utc>::from_timestamp_millis(ms).context("is outside the calendar")?;
    Ok(at.to_rfc3339_opts(SecondsFormat::Millis, true))
}

/// The spellings `bool` reads, either case. A closed list: anything else is an error, so
/// "n/a" is never quietly false.
fn flag(text: &str) -> Result<bool> {
    match text.to_ascii_lowercase().as_str() {
        "true" | "t" | "yes" | "y" | "1" => Ok(true),
        "false" | "f" | "no" | "n" | "0" => Ok(false),
        _ => bail!("{} is not one of true/false, yes/no, y/n, t/f, 1/0", shown(text)),
    }
}

/// RFC 4180, strictly: comma-separated, a field quoted whole or not at all, `""` for a
/// quote inside one, LF or CRLF between rows. Lines that are entirely empty are skipped.
/// A quote where the format has no place for one is an error rather than a character, so
/// a file cut off mid-field cannot arrive as a short, plausible table.
///
/// One row at a time (S-184): the caller takes a row, uses it and asks for the next, so a
/// file is never held as every field of every row. A row itself stops at
/// [`MAX_COLUMNS`] fields.
struct Rows<'a> {
    chars: std::iter::Peekable<std::str::Chars<'a>>,
    /// Rows handed out so far. An error names the row it is in, which is the next one.
    read: usize,
}

impl<'a> Rows<'a> {
    fn over(text: &'a str) -> Self {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        Rows { chars: text.chars().peekable(), read: 0 }
    }

    /// The next row that is not an entirely empty line, or `None` at the end of the text.
    fn next(&mut self) -> Result<Option<Vec<String>>> {
        let n = self.read + 1;
        let mut row: Vec<String> = Vec::new();
        let mut field = String::new();
        let mut quoted = false;
        let mut was_quoted = false;
        // A field joins its row here and nowhere else, which is what makes this the one
        // place the width of a row is decided.
        let end_field = |row: &mut Vec<String>, field: &mut String| -> Result<()> {
            if row.len() == MAX_COLUMNS {
                bail!("CSV row {n} has more than {MAX_COLUMNS} columns, the most a CSV here may have");
            }
            row.push(std::mem::take(field));
            Ok(())
        };
        while let Some(c) = self.chars.next() {
            if quoted {
                match c {
                    '"' if self.chars.peek() == Some(&'"') => {
                        self.chars.next();
                        field.push('"');
                    }
                    '"' => {
                        quoted = false;
                        if !matches!(self.chars.peek(), None | Some(',' | '\n' | '\r')) {
                            bail!("CSV row {n}: a closing quote is followed by more of the field");
                        }
                    }
                    _ => field.push(c),
                }
                continue;
            }
            match c {
                '"' if field.is_empty() && !was_quoted => {
                    quoted = true;
                    was_quoted = true;
                }
                '"' => bail!("CSV row {n}: a quote inside a field that is not quoted"),
                ',' => {
                    end_field(&mut row, &mut field)?;
                    was_quoted = false;
                }
                '\r' if self.chars.peek() == Some(&'\n') => {}
                '\n' => {
                    end_field(&mut row, &mut field)?;
                    // An entirely empty line: one field, nothing in it, and no quotes
                    // around the nothing.
                    let blank = row.len() == 1 && row[0].is_empty() && !was_quoted;
                    was_quoted = false;
                    if blank {
                        row.clear();
                        continue;
                    }
                    self.read += 1;
                    return Ok(Some(row));
                }
                _ => field.push(c),
            }
        }
        if quoted {
            bail!("CSV row {n}: a quoted field is never closed");
        }
        // The text ended without a line break: what was being read is the last row,
        // unless nothing was.
        if row.is_empty() && field.is_empty() && !was_quoted {
            return Ok(None);
        }
        end_field(&mut row, &mut field)?;
        self.read += 1;
        Ok(Some(row))
    }
}
