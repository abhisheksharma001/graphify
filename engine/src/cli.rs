//! Argument parsing and dispatch. Every subcommand the engine grows lands here.

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use graphify::{assistants, auth, csv, db, demo, doctor, export, import, jobs, mcp, regression, rules, schedule, secrets, server, sources, sync};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

// A bare `about` is the package description in `Cargo.toml`, whatever a doc comment here
// says — so what `--help` says graphify is and what the manifest says are one sentence
// and cannot drift. `engine/tests/positioning.rs` holds both to the README.
#[derive(Parser)]
#[command(name = "graphify", version, about)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    /// Print the engine name and version.
    Version,
    /// Pull calls from Vapi, apply retention, re-run every rule, then let the patterns
    /// with a model in the loop read what is new — inside `GRAPHIFY_DAILY_CAP_USD`.
    Sync {
        /// Org to sync, by name, or `all` for every org stored. `all` is what a
        /// scheduled run uses: one org failing does not stop the others, and the
        /// command still exits non-zero so the morning's log says so.
        #[arg(long)]
        org: String,
        /// How many calls this org should end up holding. Rows already stored count
        /// against it, so a re-run fetches only the shortfall.
        #[arg(long, default_value_t = sync::DEFAULT_LAST)]
        last: usize,
        /// Fetch calls created after this ISO-8601 instant instead of after the newest
        /// one already stored. A range, so stored rows do not count against `--last`.
        #[arg(long)]
        since: Option<String>,
    },
    /// Import calls from a file of call records (JSON array or JSON Lines) into a `file`
    /// org. Makes no request and calls no model. Retention applies as it does to a sync.
    Import {
        /// The org to import into, by name. It must be a `file` org.
        #[arg(long)]
        org: String,
        /// The file to read. See `docs/spec.md`, S-102, for the record format.
        #[arg(long, required_unless_present = "csv", conflicts_with = "csv")]
        file: Option<PathBuf>,
        /// A CSV file to read instead, one call per row under a header row. Needs `--map`.
        #[arg(long, requires = "map")]
        csv: Option<PathBuf>,
        /// The mapping for `--csv`: a JSON object of `{column: record key}`, or
        /// `{column: {"key": …, "transform": …}}` with a transform from `epoch_s`,
        /// `epoch_ms`, `rfc2822`, `cents`, `bool`. A column it does not name is reported
        /// and not stored; nothing is guessed. See `docs/spec.md`, S-130.
        #[arg(long, requires = "csv")]
        map: Option<PathBuf>,
        /// Make the org, as a `file` org, if it does not exist yet.
        #[arg(long)]
        create: bool,
    },
    /// Write an org's calls to standard output as call records, one JSON object per
    /// line: the file `graphify import --file` reads. Makes no request and calls no model.
    /// What the format cannot carry is left out and counted on standard error.
    Export {
        /// The org to export, by name.
        #[arg(long)]
        org: String,
        /// Write the calls this pattern matched instead, as test cases for a simulator:
        /// what the caller said, in order, and what the agent did. A pattern's name, or
        /// `#12` for the one with that id; it must be this org's. Still only a file: a
        /// case is not a call record and `import` refuses it. See `docs/spec.md`, S-172.
        #[arg(long)]
        pattern: Option<String>,
    },
    /// Fill an org called `demo` with synthetic calls — made up, about nobody — so the
    /// dashboard can be seen with no key and no file. Makes no request and calls no model.
    Demo,
    /// Say what is stored, org by org: provider, whether a key is present, calls, last
    /// sync, and what no stored call reports. Reads only: no request, no write, no key shown.
    Doctor,
    /// Answer an MCP client on standard input and output with read-only tools over the
    /// stored calls: orgs, calls, statistics, pattern counts. No request, no write, no
    /// model call, no key shown.
    Mcp,
    /// Refresh the org's tools and assistants. `sync` does this first on its own.
    Assistants {
        /// Org to refresh, by name.
        #[arg(long)]
        org: String,
    },
    /// Serve the dashboard and its API on `GRAPHIFY_BIND`, or `127.0.0.1:3737`.
    Serve {
        /// Stay in the terminal instead of opening the dashboard in a browser.
        #[arg(long)]
        no_open: bool,
    },
    /// Re-run every free-mode pattern's rule over its org's calls. Costs nothing: a free
    /// pattern is decided by its rule alone, with no model in the loop.
    Apply,
    /// Run one rule over a file of calls and print the ids it matches, one per line.
    ///
    /// Reads no database and writes none. This is how the brain checks a rule it has just
    /// synthesised against the calls a model labelled, and the engine is the only thing
    /// that gets to say what a rule means.
    RuleCheck {
        /// A JSON rule, as `SynthesizeRule` returns it.
        #[arg(long)]
        rule: PathBuf,
        /// A JSON array of calls: `{id, transcript, ended_reason, ended_group,
        /// transferred, duration_s, tool_calls: [{name, failed}]}`. Only `id` is required.
        #[arg(long)]
        calls: PathBuf,
        /// The provider whose calls the rule was written from. With `--applied-to`,
        /// warns on stderr when the rule uses that provider's own codes and the calls
        /// are another's (S-151). The ids on stdout are the same either way.
        #[arg(long, requires = "applied_to")]
        written_on: Option<String>,
        /// The provider the calls in `--calls` came from.
        #[arg(long, requires = "written_on")]
        applied_to: Option<String>,
    },
    /// Print the crontab line and the launchd job that run the morning sync.
    Schedule {
        /// Print both and write nothing. What happens anyway with no flags.
        #[arg(long, conflicts_with = "install")]
        print: bool,
        /// Write the one this machine uses — launchd on macOS, cron on Linux — after
        /// showing it and asking. Never writes anything unless the answer is yes.
        #[arg(long)]
        install: bool,
        /// Which org the scheduled run syncs.
        #[arg(long, default_value = "all")]
        org: String,
        /// Local time of day to run, as `HH:MM`.
        #[arg(long, default_value = "06:00")]
        at: String,
    },
}

impl Cli {
    pub fn run(self) -> Result<()> {
        match self.command {
            Command::Version => {
                println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
                Ok(())
            }
            Command::Sync { org, last, since } => {
                let names = if org == ALL {
                    db::Db::open(db::default_path())?
                        .list_orgs()?
                        .into_iter()
                        .map(|o| o.name)
                        .collect()
                } else {
                    vec![org]
                };
                match names.as_slice() {
                    // One org named is the ordinary case, and its error is the command's
                    // error — unchanged, and unwrapped by anything reading stderr.
                    [one] => sync_org(one, last, since),
                    [] => {
                        println!("no orgs yet");
                        Ok(())
                    }
                    many => {
                        let mut failed = Vec::new();
                        for name in many {
                            println!("--- {name}");
                            if let Err(e) = sync_org(name, last, since.clone()) {
                                // Printed, not returned: a scheduled run that stops at the
                                // first org without a key syncs none of the ones after it.
                                eprintln!("{name}: {e:#}");
                                failed.push(name.clone());
                            }
                        }
                        if failed.is_empty() {
                            Ok(())
                        } else {
                            bail!(
                                "{} of {} orgs failed: {}",
                                failed.len(),
                                many.len(),
                                failed.join(", ")
                            )
                        }
                    }
                }
            }
            Command::Assistants { org } => {
                let db = db::Db::open(db::default_path())?;
                let source = source_for(&db, &org)?;
                let report = tokio::runtime::Runtime::new()?
                    .block_on(assistants::run(&db, &org, source.as_ref()))?;
                for name in &report.names {
                    println!("{name}");
                }
                println!("{report}");
                Ok(())
            }
            Command::Import { org, file, csv: table, map, create } => {
                let mut db = db::Db::open(db::default_path())?;
                // clap refuses the other combinations with a usage message; this is what
                // holds if its attributes are ever edited.
                match (file, table, map) {
                    (Some(file), None, None) => {
                        let report = import::run(&mut db, &org, &read(&file)?, create)
                            .with_context(|| format!("importing {}", file.display()))?;
                        println!("{report}");
                    }
                    (None, Some(table), Some(map)) => {
                        let report = csv::run(&mut db, &org, &read(&table)?, &read(&map)?, create)
                            .with_context(|| format!("importing {}", table.display()))?;
                        println!("{report}");
                    }
                    _ => bail!("import takes --file, or --csv together with --map"),
                }
                Ok(())
            }
            Command::Export { org, pattern } => {
                let db = db::Db::open(db::default_path())?;
                let out = &mut std::io::stdout().lock();
                // The records are the output. What was and was not written goes beside
                // them, where a `> calls.jsonl` does not catch it.
                match pattern {
                    Some(pattern) => eprintln!("{}", regression::run(&db, &org, &pattern, out)?),
                    None => eprintln!("{}", export::run(&db, &org, out)?),
                }
                Ok(())
            }
            Command::Demo => {
                let mut db = db::Db::open(db::default_path())?;
                println!("{}", demo::run(&mut db, chrono::Utc::now())?);
                Ok(())
            }
            Command::Doctor => {
                println!("{}", doctor::run(&db::default_path())?);
                Ok(())
            }
            Command::Mcp => mcp::serve(
                &db::default_path(),
                std::io::stdin().lock(),
                std::io::stdout().lock(),
            ),
            Command::Apply => {
                let mut db = db::Db::open(db::default_path())?;
                let report = rules::apply(&mut db)?;
                if report.is_empty() {
                    println!("no free-mode pattern has a rule yet");
                }
                for row in &report {
                    println!("{}: {} of {} calls", row.name, row.matched, row.of);
                }
                Ok(())
            }
            Command::RuleCheck { rule, calls, written_on, applied_to } => {
                let checked = rules::validate(&read(&rule)?, &rule.display().to_string())?;
                if let (Some(from), Some(to)) = (&written_on, &applied_to) {
                    // A misspelt provider would compare unequal to everything and warn
                    // about a difference that is only a typo.
                    for word in [from, to] {
                        if sources::kind(word).is_none() {
                            bail!(
                                "{word:?} is not a provider this build knows; it knows {}",
                                sources::PROVIDERS.join(", ")
                            );
                        }
                    }
                    // stderr: stdout is the ids and nothing else, and the brain reads it.
                    if let Some(warning) = rules::portability(&checked, from, to) {
                        eprintln!("warning: {}: {warning}", rule.display());
                    }
                }
                let calls: Vec<rules::Subject> = serde_json::from_str(&read(&calls)?)
                    .with_context(|| format!("{} is not a JSON array of calls", calls.display()))?;
                for call in calls.iter().filter(|c| rules::matches(&checked, c)) {
                    println!("{}", call.id);
                }
                Ok(())
            }
            Command::Serve { no_open } => {
                let db = db::Db::open(db::default_path())?;
                let store = secrets::Secrets::open(secrets::default_key_path())?;
                let app = server::App::new(db, store, auth::Auth::from_env());
                tokio::runtime::Runtime::new()?.block_on(server::serve(
                    app,
                    &server::bind_addr(),
                    !no_open,
                ))
            }
            Command::Schedule {
                // Nothing left to decide: `--print` and no flag at all are the same thing,
                // and clap refuses `--print` alongside `--install`, so by here at most one
                // of the two is set. Without that refusal this discard is a promise the
                // dispatch does not keep — `--install` would simply win, and the operator
                // who typed "write nothing" would be asked to write.
                print: _,
                install,
                org,
                at,
            } => {
                let plan = schedule::Plan::here(org, &at)?;
                if install {
                    schedule::install(&plan)
                } else {
                    schedule::print(&plan);
                    Ok(())
                }
            }
        }
    }
}

/// `--org all`: every org stored, rather than one named. A real org called `all` would
/// be shadowed by it, which is the price of a keyword and is said in the flag's help.
const ALL: &str = "all";

/// One org's morning: pull what is new, then work out what it means. Rules re-run for
/// nothing; the patterns with a model in the loop read what those rules selected, inside
/// `GRAPHIFY_DAILY_CAP_USD`.
fn sync_org(org: &str, last: usize, since: Option<String>) -> Result<()> {
    let mut db = db::Db::open(db::default_path())?;
    let source = source_for(&db, org)?;
    let opts = sync::Opts {
        org: org.to_string(),
        last,
        since,
    };
    let report =
        tokio::runtime::Runtime::new()?.block_on(sync::run(&mut db, &opts, source.as_ref()))?;
    println!("{report}");

    // The cap is read here rather than out there, so a `GRAPHIFY_DAILY_CAP_USD` nobody can
    // parse stops the morning at a message instead of at a bill.
    let store = secrets::Secrets::open(secrets::default_key_path())?;
    let daily = sync::daily(
        &Arc::new(Mutex::new(db)),
        &store,
        &sync::DailyOpts {
            org: org.to_string(),
            brain: jobs::binary_from_env(),
            cap_usd: sync::daily_cap_from_env()?,
        },
    )?;
    println!("{daily}");
    Ok(())
}

/// The org's source, holding its key: the environment first, then the encrypted store.
/// Which source an org uses, and what key that takes, is `sources::open`'s to say.
fn source_for(db: &db::Db, org: &str) -> Result<Box<dyn graphify::source::Source>> {
    let Some(row) = db.org_by_name(org)? else {
        bail!("no org named {org}");
    };
    let store = secrets::Secrets::open(secrets::default_key_path())?;
    sources::open(db, &store, &row)
}

fn read(path: &Path) -> Result<String> {
    std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))
}
