//! A provider's words stay in a provider's files (Must-never #6, D-13, D-14; S-106).
//!
//! Until this file the rule was a sentence. Every step repeated it and one of them still
//! shipped a column called `cost_vapi`, read by `queries.rs` and drawn in a chart legend
//! (S-105 took it out). A sentence does not fail a build.
//!
//! The table below says, for each provider, which files are its own and which words are
//! its own: its name, the keys of its JSON, the codes it uses for how a call ended. The
//! walk reads every source file in `engine/src`, `brain/src`, `brain/baml_src` and
//! `ui/src` and fails, naming the file and the line, when one of a provider's words is
//! found outside that provider's files.
//!
//! Comments count. A comment that explains the normalised row in one vendor's terms is how
//! the next person learns that the row is that vendor's, and "it is only a comment" is the
//! door `cost_vapi` came in through.
//!
//! What is excused is listed, one line at a time, each with the reason it is there. An
//! exception without a reason is itself a failure, and so is one that excuses a whole file:
//! an exception names the fragment of the line it is about.
//!
//! `brain/tests/test_vocabulary.py` reads the words out of this file — between the
//! `words:begin` and `words:end` markers — and walks the brain's own two directories, so
//! `uv run pytest` alone catches a breach there without a Rust toolchain.

use std::path::{Path, PathBuf};

/// How a word is matched. A provider's name is matched whatever its case, because `Vapi`,
/// `vapi` and `VAPI_API_KEY` are all the name. A key of its JSON is matched exactly: the
/// camel-case spelling is what makes it theirs, and `transferred` is not `transferCall`.
#[derive(Clone, Copy, Debug)]
enum Word {
    AnyCase(&'static str),
    Exact(&'static str),
}

impl Word {
    fn text(self) -> &'static str {
        match self {
            Word::AnyCase(w) | Word::Exact(w) => w,
        }
    }

    fn is_in(self, line: &str) -> bool {
        match self {
            Word::AnyCase(w) => line.to_lowercase().contains(&w.to_lowercase()),
            Word::Exact(w) => line.contains(w),
        }
    }
}

struct Provider {
    /// What `orgs.provider` holds.
    name: &'static str,
    /// The files allowed to say its words, relative to the repository root.
    files: &'static [&'static str],
    words: &'static [Word],
}

/// One row per provider that has a vocabulary of its own.
const PROVIDERS: &[Provider] = &[Provider {
    name: "vapi",
    files: &[
        "engine/src/vapi.rs",
        "engine/src/extract.rs",
        "engine/src/ended_reason.rs",
        "engine/src/sources/vapi.rs",
    ],
    words: &[
        // words:begin vapi
        Word::AnyCase("vapi"),
        // The keys of a call, as `extract.rs` reads them (spec, "Verified Vapi field paths").
        Word::Exact("endedReason"),
        Word::Exact("costBreakdown"),
        Word::Exact("performanceMetrics"),
        Word::Exact("turnLatencies"),
        Word::Exact("modelLatency"),
        Word::Exact("voiceLatency"),
        Word::Exact("transcriberLatency"),
        Word::Exact("endpointingLatency"),
        Word::Exact("turnLatency"),
        Word::Exact("assistantActivations"),
        Word::Exact("successEvaluation"),
        Word::Exact("structuredData"),
        Word::Exact("analysisPlan"),
        Word::Exact("secondsFromStart"),
        Word::Exact("toolCallId"),
        Word::Exact("tool_call_result"),
        Word::Exact("transferCall"),
        Word::Exact("llmPromptTokens"),
        Word::Exact("llmCompletionTokens"),
        Word::Exact("llmCachedPromptTokens"),
        Word::Exact("ttsCharacters"),
        Word::Exact("structuredDataPlan"),
        Word::Exact("analysisCostBreakdown"),
        Word::Exact("assistantVersion"),
        // The codes a call ends with: the ones the engine tells apart by name.
        Word::Exact("assistant-forwarded-call"),
        Word::Exact("silence-timed-out"),
        Word::Exact("exceeded-max-duration"),
        Word::Exact("scheduled-call-deleted"),
        // words:end vapi
    ],
}, ELEVENLABS, Provider {
    name: "bland",
    files: &["engine/src/bland.rs", "engine/src/sources/bland.rs"],
    words: &[
        // words:begin bland
        Word::AnyCase("bland"),
        // The keys of a call that are this provider's own spelling, as `sources/bland.rs`
        // reads them (S-123). Keys any platform might use — `status`, `price`, `summary` —
        // are not here: a word on this list is one no other file may say.
        Word::Exact("call_length"),
        Word::Exact("corrected_duration"),
        Word::Exact("call_ended_by"),
        Word::Exact("transferred_to"),
        Word::Exact("concatenated_transcript"),
        Word::Exact("pathway_id"),
        Word::Exact("pathway_version"),
        // One of the four kinds a row of its transcript has.
        Word::Exact("agent-action"),
        // words:end bland
    ],
}, TWILIO, LIVEKIT];

/// S-120. The words were read in the vendor's SDK and have never been seen in a response;
/// they are the ones no other platform would spell this way. Left out on purpose are the
/// keys so plain that another source could come to use them honestly: `status`,
/// `agent_id`, `tool_name`, `is_error`, `phone_number_id`, `page_size`, `cursor`.
const ELEVENLABS: Provider = Provider {
    name: "elevenlabs",
    files: &[
        "engine/src/sources/elevenlabs/mod.rs",
        "engine/src/sources/elevenlabs/client.rs",
        "engine/src/sources/elevenlabs/record.rs",
    ],
    words: &[
        // words:begin elevenlabs
        Word::AnyCase("elevenlabs"),
        // Where it is asked, and how the key is carried.
        Word::Exact("convai"),
        Word::Exact("xi-api-key"),
        Word::Exact("call_start_after_unix"),
        // The keys of a conversation, as `record.rs` reads them.
        Word::Exact("start_time_unix_secs"),
        Word::Exact("call_duration_secs"),
        Word::Exact("termination_reason"),
        Word::Exact("cost_fiat"),
        Word::Exact("time_in_call_secs"),
        Word::Exact("params_as_json"),
        Word::Exact("call_successful"),
        Word::Exact("transcript_summary"),
        Word::Exact("data_collection_results"),
        // What its built-in tools report having done: the evidence a group is read from.
        Word::Exact("end_call_success"),
        Word::Exact("voicemail_detection_success"),
        Word::Exact("transfer_to_number_"),
        // words:end elevenlabs
    ],
};

/// The telephony leg (S-121). Never run against the live service: these are the words its
/// two files took from the vendor's published API description.
const TWILIO: Provider = Provider {
    name: "twilio",
    files: &["engine/src/twilio.rs", "engine/src/sources/twilio.rs"],
    words: &[
        // words:begin twilio
        Word::AnyCase("twilio"),
        // The keys of a call and of a page, as the two files read them. Its plainer keys
        // — a status, a price, a duration, a start and an end time — are words any file
        // may need, and so are nobody's: listing one would fail files that never heard
        // of this provider.
        Word::Exact("date_created"),
        Word::Exact("phone_number_sid"),
        Word::Exact("price_unit"),
        Word::Exact("next_page_uri"),
        // What the list is asked for, and where.
        Word::Exact("PageSize"),
        Word::Exact("StartTime"),
        Word::Exact("Calls.json"),
        // Its codes for which way a call went. Not its codes for how one ended: the
        // one for a call still going is spelled the same way in the first provider's
        // vocabulary, and the one for a call nobody picked up in another's (S-123).
        Word::Exact("outbound-api"),
        Word::Exact("outbound-dial"),
        Word::Exact("trunking-terminating"),
        // words:end twilio
    ],
};

/// S-125. The words were read in the vendor's published command-line client and have never
/// been seen in a response. Left out on purpose are the keys so plain that another source
/// could come to use them honestly: `sessionId`, `startedAt`, `endedAt`, `status`,
/// `items`, `pageInfo`, `nextCursor`, `hasMore`, `toolCall`, `toolResult`, `callId`,
/// `isError`, `message`, `role`, `text`, `timestamp`.
const LIVEKIT: Provider = Provider {
    name: "livekit",
    files: &["engine/src/livekit.rs", "engine/src/sources/livekit.rs"],
    words: &[
        // words:begin livekit
        Word::AnyCase("livekit"),
        // What its two reads are asked with and answer with, as `engine/src/livekit.rs`
        // spells them (S-125; read in the vendor's published client, not in a response).
        Word::Exact("page.pageSize"),
        Word::Exact("page.cursor"),
        Word::Exact("filter.range.startTime"),
        Word::Exact("dataStatus"),
        Word::Exact("ObservabilityDisabled"),
        // The keys and values of a session and of a transcript item that
        // `engine/src/sources/livekit.rs` reads or names.
        Word::Exact("SESSION_STATUS_"),
        Word::Exact("DATA_STATE_"),
        Word::Exact("ROLE_USER"),
        Word::Exact("ROLE_AGENT"),
        Word::Exact("ROLE_SYSTEM"),
        Word::Exact("ROLE_DEVELOPER"),
        Word::Exact("e2eLatencyMs"),
        Word::Exact("llmTtftMs"),
        Word::Exact("ttsTtfbMs"),
        Word::Exact("endOfTurnDelayMs"),
        Word::Exact("transcriptionDelayMs"),
        // words:end livekit
    ],
};

/// Providers with no row above, and why. `the_table_covers_every_provider_this_build_knows`
/// fails for a provider that is in neither list, so a connector cannot be added without
/// somebody deciding what its words are.
const NO_VOCABULARY: &[(&str, &str)] = &[(
    "file",
    "a file of calls is written in graphify's own record format (S-102); there is no \
     vendor whose words could leak, and the format's field names are the normalised columns",
)];

/// A line that is allowed to say a provider's word outside that provider's files.
struct Exception {
    file: &'static str,
    /// Part of the line being excused. The hit is excused only on a line containing this.
    fragment: &'static str,
    reason: &'static str,
}

const EXCEPTIONS: &[Exception] = &[
    Exception {
        file: "engine/src/lib.rs",
        fragment: "pub mod vapi;",
        reason: "a module is declared where the crate's modules are declared; the line \
                 names the file and says nothing in its vocabulary",
    },
    Exception {
        file: "engine/src/sources/mod.rs",
        fragment: "vapi::",
        reason: "the registry: `sources/mod.rs` is the one place a provider's name becomes \
                 a source (D-14), and it does so by naming that provider's module",
    },
    Exception {
        file: "engine/src/sources/mod.rs",
        fragment: "pub mod vapi;",
        reason: "the same registry declaring the module it then names",
    },
    Exception {
        file: "engine/src/sources/mod.rs",
        fragment: "elevenlabs::",
        reason: "the registry again: the same four lines that name the first provider's \
                 module name this one's, and say nothing in its vocabulary",
    },
    Exception {
        file: "engine/src/sources/mod.rs",
        fragment: "pub mod elevenlabs;",
        reason: "the same registry declaring the module it then names",
    },
    Exception {
        file: "engine/src/lib.rs",
        fragment: "pub mod bland;",
        reason: "a module is declared where the crate's modules are declared; the line \
                 names the file and says nothing in its vocabulary",
    },
    Exception {
        file: "engine/src/sources/mod.rs",
        fragment: "bland::",
        reason: "the registry: `sources/mod.rs` is the one place a provider's name becomes \
                 a source (D-14), and it does so by naming that provider's module",
    },
    Exception {
        file: "engine/src/sources/mod.rs",
        fragment: "pub mod bland;",
        reason: "the same registry declaring the module it then names",
    },
    Exception {
        file: "engine/src/lib.rs",
        fragment: "pub mod livekit;",
        reason: "a module is declared where the crate's modules are declared; the line \
                 names the file and says nothing in its vocabulary",
    },
    Exception {
        file: "engine/src/sources/mod.rs",
        fragment: "livekit::",
        reason: "the registry: `sources/mod.rs` is the one place a provider's name becomes \
                 a source (D-14), and it does so by naming that provider's module",
    },
    Exception {
        file: "engine/src/sources/mod.rs",
        fragment: "pub mod livekit;",
        reason: "the same registry declaring the module it then names",
    },
    Exception {
        file: "engine/src/cli.rs",
        fragment: "Vapi",
        reason: "two lines of `--help` text describing the product as it was; S-160 \
                 (WS-F, \"Say what it is now\") owns the CLI's description",
    },
    Exception {
        file: "ui/src/Settings.tsx",
        fragment: "vapi: 'Vapi',",
        reason: "the connector's display label: the one place a person is shown a \
                 provider's name, keyed by the provider id the engine sent",
    },
    Exception {
        file: "ui/src/Settings.tsx",
        fragment: "bland: 'Bland',",
        reason: "the connector's display label: the one place a person is shown a \
                 provider's name, keyed by the provider id the engine sent",
    },
    Exception {
        file: "engine/src/lib.rs",
        fragment: "pub mod twilio;",
        reason: "a module is declared where the crate's modules are declared; the line \
                 names the file and says nothing in its vocabulary",
    },
    Exception {
        file: "engine/src/sources/mod.rs",
        fragment: "twilio::",
        reason: "the registry: `sources/mod.rs` is the one place a provider's name becomes \
                 a source (D-14), and it does so by naming that provider's module",
    },
    Exception {
        file: "engine/src/sources/mod.rs",
        fragment: "pub mod twilio;",
        reason: "the same registry declaring the module it then names",
    },
    Exception {
        file: "engine/src/ended_reason.rs",
        fragment: "\"twilio\", \"vonage\"",
        reason: "the first provider's own ending codes name the carrier that dropped the \
                 call; the word is a piece of that provider's code, matched as a substring",
    },
    Exception {
        file: "ui/src/Settings.tsx",
        fragment: "elevenlabs: 'ElevenLabs Agents',",
        reason: "the connector's display label, keyed by the provider id the engine sent (S-169)",
    },
    Exception {
        file: "ui/src/Settings.tsx",
        fragment: "livekit: 'LiveKit Cloud',",
        reason: "the connector's display label, keyed by the provider id the engine sent (S-169)",
    },
    Exception {
        file: "ui/src/Settings.tsx",
        fragment: "livekit: 'LiveKit session token',",
        reason: "what the first half of this provider's pair is called beside its field (S-169)",
    },
    Exception {
        file: "ui/src/Settings.tsx",
        fragment: "livekit_project: 'LiveKit project ID',",
        reason: "what the second half of this provider's pair is called beside its field (S-169)",
    },
    Exception {
        file: "ui/src/Settings.tsx",
        fragment: "twilio: 'Twilio Voice',",
        reason: "the connector's display label: the one place a person is shown a \
                 provider's name, keyed by the provider id the engine sent",
    },
    Exception {
        file: "ui/src/Settings.tsx",
        fragment: "twilio_account_sid: 'Twilio account SID',",
        reason: "what the first half of this provider's pair is called beside the field \
                 it is typed into, keyed by the secret name the engine sent",
    },
    Exception {
        file: "ui/src/Settings.tsx",
        fragment: "twilio: 'Twilio auth token',",
        reason: "what the second half of this provider's pair is called beside the field \
                 it is typed into, keyed by the secret name the engine sent",
    },
];

/// One of a provider's words, somewhere it should not be.
#[derive(Debug, PartialEq)]
struct Breach {
    file: String,
    line: usize,
    provider: &'static str,
    word: &'static str,
}

/// The rule itself, over a tree handed to it as `(path, text)` so it can be tested on
/// trees that do not exist. Paths are relative to the repository root, `/`-separated.
fn breaches(tree: &[(String, String)], providers: &[Provider], excused: &[Exception]) -> Vec<Breach> {
    let mut out = Vec::new();
    for (file, text) in tree {
        for provider in providers {
            if provider.files.contains(&file.as_str()) {
                continue;
            }
            for (n, line) in text.lines().enumerate() {
                for word in provider.words {
                    if !word.is_in(line) {
                        continue;
                    }
                    let waved = excused
                        .iter()
                        .any(|e| e.file == file && line.contains(e.fragment));
                    if !waved {
                        out.push(Breach {
                            file: file.clone(),
                            line: n + 1,
                            provider: provider.name,
                            word: word.text(),
                        });
                    }
                }
            }
        }
    }
    out
}

/// The directories the rule covers, and the files in them that are source.
const ROOTS: &[(&str, &[&str])] = &[
    ("engine/src", &["rs"]),
    ("brain/src", &["py"]),
    ("brain/baml_src", &["baml"]),
    ("ui/src", &["ts", "tsx", "css"]),
];

/// What the walk leaves out, and why — the same standard as an exception.
fn skipped(path: &str) -> Option<&'static str> {
    if path.starts_with("brain/src/baml_client/") {
        return Some("generated from brain/baml_src by `baml-cli generate`, and not checked in: the source it is made from is walked instead");
    }
    if path.contains(".test.") {
        return Some("a UI test's fixtures name the providers the engine would send; a test is not product code and ships to nobody");
    }
    if path.contains("/__pycache__/") || path.contains(".egg-info/") {
        return Some("build output");
    }
    None
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn walk(dir: &Path, extensions: &[&str], root: &Path, out: &mut Vec<(String, String)>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{} is not readable: {e}", dir.display()))
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        let rel = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
        if skipped(&format!("{rel}/")).is_some() || skipped(&rel).is_some() {
            continue;
        }
        if path.is_dir() {
            walk(&path, extensions, root, out);
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| extensions.contains(&e))
        {
            out.push((rel, std::fs::read_to_string(&path).unwrap()));
        }
    }
}

fn tree() -> Vec<(String, String)> {
    let root = repo();
    let mut out = Vec::new();
    for (dir, extensions) in ROOTS {
        walk(&root.join(dir), extensions, &root, &mut out);
    }
    out
}

// --- the tree ---------------------------------------------------------------------------

#[test]
fn no_providers_word_is_outside_that_providers_files() {
    let found = breaches(&tree(), PROVIDERS, EXCEPTIONS);

    let said: Vec<String> = found
        .iter()
        .map(|b| format!("{}:{} says {:?}, which is {}'s", b.file, b.line, b.word, b.provider))
        .collect();
    assert!(
        found.is_empty(),
        "a provider's vocabulary is outside its own files (Must-never #6). Move the line \
         into one of that provider's files, or say what is meant in normalised terms:\n  {}",
        said.join("\n  ")
    );
}

/// A walk that found nothing to read would pass the test above perfectly. So: it reads all
/// four roots, it reads the files the table calls a provider's own, and those files do say
/// that provider's words — which is what shows the words are spelled the way the code
/// spells them.
#[test]
fn the_walk_reads_the_tree_and_the_words_are_real() {
    let tree = tree();

    for (dir, _) in ROOTS {
        assert!(
            tree.iter().any(|(f, _)| f.starts_with(dir)),
            "the walk read nothing under {dir}"
        );
    }
    assert!(tree.len() > 60, "the walk read {} files; the tree has more than that", tree.len());

    for provider in PROVIDERS {
        let own: String = provider
            .files
            .iter()
            .map(|f| {
                tree.iter()
                    .find(|(path, _)| path == f)
                    .unwrap_or_else(|| panic!("{f} is listed as {}'s and is not in the tree", provider.name))
                    .1
                    .clone()
            })
            .collect();
        for word in provider.words {
            assert!(
                own.lines().any(|l| word.is_in(l)),
                "{:?} is listed as one of {}'s words and none of its files says it",
                word.text(),
                provider.name
            );
        }
    }
}

#[test]
fn the_table_covers_every_provider_this_build_knows() {
    for known in graphify::sources::PROVIDERS {
        let listed = PROVIDERS.iter().any(|p| p.name == known);
        let waived = NO_VOCABULARY.iter().any(|(p, _)| *p == known);
        assert!(
            listed != waived,
            "provider {known} must be in exactly one of PROVIDERS (its files and its words) \
             and NO_VOCABULARY (why it has none)"
        );
    }
}

/// "Must not: pass by listing exceptions without a reason beside each." Each one says why,
/// in a sentence; each names a real file and a fragment that is really on a line there, so
/// an exception cannot outlive the line it excused and go on excusing whatever comes next;
/// and none of them is wide enough to excuse a file.
#[test]
fn every_exception_says_why_and_still_excuses_something() {
    let tree = tree();

    for e in EXCEPTIONS {
        assert!(
            e.reason.split_whitespace().count() >= 8,
            "the exception for {} ({:?}) does not say why: {:?}",
            e.file,
            e.fragment,
            e.reason
        );
        assert!(e.fragment.len() >= 4, "{}: {:?} would excuse almost any line", e.file, e.fragment);
        let text = &tree
            .iter()
            .find(|(f, _)| f == e.file)
            .unwrap_or_else(|| panic!("an exception names {}, which the walk does not read", e.file))
            .1;
        assert!(
            text.lines().any(|l| l.contains(e.fragment)),
            "the exception for {} excuses {:?}, which is no longer there; delete it",
            e.file,
            e.fragment
        );
    }
    for (provider, reason) in NO_VOCABULARY {
        assert!(reason.split_whitespace().count() >= 8, "{provider}: {reason:?}");
    }
}

// --- the rule, on trees that do not exist -------------------------------------------------

fn file(path: &str, text: &str) -> (String, String) {
    (path.to_string(), text.to_string())
}

const NONE: &[Exception] = &[];

/// The acceptance sentence: `"endedReason"` in `queries.rs` fails the suite.
#[test]
fn a_providers_key_in_a_file_that_is_not_its_own_is_a_breach() {
    let tree = [file(
        "engine/src/queries.rs",
        "fn stats() {\n    let reason = row.get(\"endedReason\");\n}\n",
    )];

    assert_eq!(
        breaches(&tree, PROVIDERS, NONE),
        vec![Breach {
            file: "engine/src/queries.rs".into(),
            line: 2,
            provider: "vapi",
            word: "endedReason",
        }]
    );
}

#[test]
fn the_same_word_in_the_providers_own_file_is_not() {
    let tree = [file("engine/src/extract.rs", "str_at(raw, &[\"endedReason\"])")];

    assert_eq!(breaches(&tree, PROVIDERS, NONE), vec![]);
}

/// The name is the name in any case, in a comment, and inside a longer identifier.
#[test]
fn a_providers_name_is_caught_in_any_case_and_in_a_comment() {
    for line in [
        "// the instants Vapi returns",
        "let key = std::env::var(\"VAPI_API_KEY\");",
        "pub cost_vapi: Option<f64>,",
    ] {
        let tree = [file("ui/src/charts/Pack.tsx", line)];
        assert_eq!(breaches(&tree, PROVIDERS, NONE).len(), 1, "not caught: {line}");
    }
}

/// A key is matched as it is spelled. The normalised column is not the provider's key.
#[test]
fn a_normalised_word_that_resembles_a_key_is_left_alone() {
    let tree = [file(
        "engine/src/queries.rs",
        "ended_reason, ended_group, transferred, structured, success_eval, turn_latencies",
    )];

    assert_eq!(breaches(&tree, PROVIDERS, NONE), vec![]);
}

/// An exception excuses its line in its file and nothing else: not the same words in
/// another file, and not another of the provider's words on the next line of its own.
#[test]
fn an_exception_excuses_one_line_in_one_file() {
    let excused = [Exception {
        file: "ui/src/Settings.tsx",
        fragment: "vapi: 'Vapi',",
        reason: "the connector's display label, as in the real table",
    }];
    let tree = [
        file("ui/src/Settings.tsx", "  vapi: 'Vapi',\n  hint: 'sent to Vapi',\n"),
        file("ui/src/App.tsx", "  vapi: 'Vapi',\n"),
    ];

    let found = breaches(&tree, PROVIDERS, &excused);

    let places: Vec<(&str, usize)> = found.iter().map(|b| (b.file.as_str(), b.line)).collect();
    assert_eq!(places, vec![("ui/src/Settings.tsx", 2), ("ui/src/App.tsx", 1)]);
}

/// A second provider's words are held to the same rule, and its files are no shelter for
/// the first provider's.
#[test]
fn one_providers_file_is_not_another_providers_file() {
    let providers = [
        Provider { name: "alpha", files: &["engine/src/sources/alpha.rs"], words: &[Word::Exact("alphaKey")] },
        Provider { name: "beta", files: &["engine/src/sources/beta.rs"], words: &[Word::Exact("betaKey")] },
    ];
    let tree = [file("engine/src/sources/alpha.rs", "alphaKey\nbetaKey\n")];

    let found = breaches(&tree, &providers, NONE);

    assert_eq!(found.len(), 1);
    assert_eq!((found[0].provider, found[0].line), ("beta", 2));
}
