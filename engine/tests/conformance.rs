//! S-161: the conformance kit, run against every source this build has and against the
//! connector template — and then against records made to break it, one check at a time.

mod kit;
#[path = "../../docs/templates/connector.rs"]
mod template;

use graphify::db::{Assistant, Call, Tool, ToolCall};
use graphify::source::{Catalog, Record, Scope, Source, Window};
use graphify::sources::{file::File, vapi::Vapi};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::Path;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const ORG: i64 = 7;

fn window() -> Window {
    Window {
        last: 50,
        since: None,
    }
}

/// Run the kit over a source for org [`ORG`].
async fn faults(source: &dyn Source, window: &Window) -> Vec<String> {
    let transfer_tools = HashSet::new();
    let scope = Scope {
        org_id: ORG,
        transfer_tools: &transfer_tools,
    };
    kit::check(source, window, &scope).await
}

const NONE: Vec<String> = Vec::new();

// ---------------------------------------------------------------------------
// The sources this build has.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn the_file_source_conforms() {
    assert_eq!(faults(&File, &window()).await, NONE);
}

/// The Vapi source over the three fixtures a live probe left behind, served by a mock. The
/// same check a new connector runs over its own probe's fixture.
#[tokio::test]
async fn the_vapi_source_conforms_on_its_probe_fixtures() {
    let fixture = |text: &str| serde_json::from_str::<Value>(text).unwrap();
    let call = fixture(include_str!("fixtures/call_ended_transfer.json"));
    let server = MockServer::start().await;
    for (resource, body) in [
        ("/tool", fixture(include_str!("fixtures/tools.json"))),
        ("/assistant", json!([fixture(include_str!("fixtures/assistant.json"))])),
        ("/squad", json!([])),
        ("/call", json!([call])),
    ] {
        Mock::given(method("GET"))
            .and(path(resource))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
            .await;
    }
    let source = Vapi::at(server.uri(), "k");

    assert_eq!(faults(&source, &window()).await, NONE);

    // And the kit was looking at something: one call, with tool rows, and a catalog.
    let transfer_tools = HashSet::new();
    let scope = Scope {
        org_id: ORG,
        transfer_tools: &transfer_tools,
    };
    let records = source.calls(&window(), &scope).await.unwrap();
    assert_eq!(records.len(), 1);
    assert!(!records[0].tools.is_empty(), "the fixture call made tool calls");
    assert!(!source.catalog(ORG).await.unwrap().tools.is_empty());
}

// ---------------------------------------------------------------------------
// The template in `docs/templates/connector.rs`.
// ---------------------------------------------------------------------------

/// Three calls as the made-up platform would return them: a full one, one that says
/// almost nothing, and an older one — out of order, as a platform is free to send them.
fn example_calls() -> Vec<Value> {
    vec![
        json!({ "call_id": "ex-2", "started": 1_800_000_100 }),
        json!({
            "call_id": "ex-3", "started": 1_800_000_200, "ended": 1_800_000_290,
            "hangup": "caller_left", "price_usd": 0.31, "handed_off": false,
            "recording": "https://recordings.example/ex-3",
            "messages": [
                { "who": "agent", "said": "How can I help?" },
                { "who": "caller", "said": "I want a person." },
                { "who": "system", "said": "not a speaker" }
            ],
            "tools": [{ "tool": "lookup", "ok": true }, { "tool": "book", "ok": false }]
        }),
        json!({ "call_id": "ex-1", "started": 1_800_000_000, "hangup": "something_new" }),
    ]
}

fn example() -> template::Example {
    template::Example {
        raw: example_calls(),
    }
}

async fn example_records(window: &Window) -> Vec<Record> {
    let transfer_tools = HashSet::new();
    let scope = Scope {
        org_id: ORG,
        transfer_tools: &transfer_tools,
    };
    example().calls(window, &scope).await.unwrap()
}

#[tokio::test]
async fn the_template_conforms() {
    assert_eq!(faults(&example(), &window()).await, NONE);

    // Narrowed each way on its own, it still does — and it really was narrowed. Each on
    // its own, because `last: 1` after a sort hides a `since` that was never applied.
    let ids = |records: Vec<Record>| records.into_iter().map(|r| r.call.id).collect::<Vec<_>>();
    let newest = Window {
        last: 1,
        since: None,
    };
    assert_eq!(faults(&example(), &newest).await, NONE);
    assert_eq!(ids(example_records(&newest).await), ["ex-3"]);

    // `ex-2` was created at exactly this instant, and "after" is strict.
    let later = Window {
        last: 50,
        since: Some("2027-01-15T08:01:40.000Z".into()),
    };
    assert_eq!(faults(&example(), &later).await, NONE);
    assert_eq!(ids(example_records(&later).await), ["ex-3"]);
}

#[tokio::test]
async fn the_template_maps_what_the_platform_said() {
    let records = example_records(&window()).await;
    let ids: Vec<&str> = records.iter().map(|r| r.call.id.as_str()).collect();
    assert_eq!(ids, ["ex-3", "ex-2", "ex-1"], "newest first");

    let full = &records[0].call;
    assert_eq!(full.created_at.as_deref(), Some("2027-01-15T08:03:20.000Z"));
    assert_eq!(full.duration_s, Some(90.0));
    assert_eq!(full.ended_reason.as_deref(), Some("caller_left"));
    assert_eq!(full.ended_group.as_deref(), Some("customer"));
    assert_eq!(full.cost, Some(0.31));
    assert_eq!(full.transferred, Some(false));
    assert_eq!(full.transcript.as_deref(), Some("AI: How can I help?\nUser: I want a person."));
    assert_eq!((full.tool_calls, full.tool_failures), (Some(2), Some(1)));
    assert_eq!(records[0].tools.len(), 2);

    // A code nobody mapped keeps its own word and lands in `other`.
    let unmapped = &records[2].call;
    assert_eq!(unmapped.ended_reason.as_deref(), Some("something_new"));
    assert_eq!(unmapped.ended_group.as_deref(), Some("other"));
}

/// The test every connector owes per column it maps: what the platform did not send is
/// NULL. A `unwrap_or(0.0)` in the template turns this red, which is the point of it.
#[tokio::test]
async fn what_the_template_was_not_told_is_null_and_never_zero() {
    let records = example_records(&window()).await;
    let bare = &records[1].call;
    assert_eq!(bare.id, "ex-2");

    assert_eq!(bare.cost, None);
    assert_eq!(bare.duration_s, None);
    assert_eq!(bare.ended_at, None);
    assert_eq!(bare.ended_reason, None);
    assert_eq!(bare.ended_group, None);
    assert_eq!(bare.transferred, None, "not `false`: the platform did not say");
    assert_eq!(bare.tool_calls, None);
    assert_eq!(bare.tool_failures, None);
    assert_eq!(bare.transcript, None);
    assert_eq!(bare.recording_url, None);
    assert!(records[1].tools.is_empty());
}

#[tokio::test]
async fn a_template_call_with_no_id_or_no_date_is_refused() {
    for raw in [json!({ "started": 1_800_000_000 }), json!({ "call_id": "ex-9" })] {
        let source = template::Example { raw: vec![raw] };
        let said = faults(&source, &window()).await;
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].starts_with("calls failed"), "{said:?}");
    }
}

/// The template is the half that maps. A file that reaches out is a client, lives in a
/// file of its own, and goes on a list in `engine/tests/outbound.rs`; a template that
/// showed both in one file would be teaching the thing that list exists to prevent.
#[test]
fn the_template_makes_no_request() {
    let text = std::fs::read_to_string(repo().join("docs/templates/connector.rs")).unwrap();
    assert!(text.len() > 500, "the template is nearly empty, so nothing was checked");
    for client in ["reqwest", "hyper", "ureq", "curl", "isahc", "std::net", "tokio::net"] {
        // The prose may say "HTTP client"; the code may not name one.
        let named = text
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .any(|l| l.contains(client));
        assert!(!named, "the connector template names {client}");
    }
}

// ---------------------------------------------------------------------------
// The guide in `docs/connectors.md`.
// ---------------------------------------------------------------------------

fn repo() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
}

/// Every `engine/…`, `docs/…`, `.github/…` or `scripts/…` path a text puts in backticks.
fn paths_named(text: &str) -> Vec<&str> {
    text.split('`')
        .skip(1)
        .step_by(2)
        .filter(|span| {
            ["engine/", "docs/", ".github/", "scripts/"].iter().any(|root| span.starts_with(root))
                && !span.contains(['<', '*', ' '])
        })
        .collect()
}

/// A guide that names a file which is not there is describing a repository other than
/// this one. Paths with a `<placeholder>` in them are the reader's to create.
#[test]
fn every_file_the_guide_names_exists() {
    let guide = std::fs::read_to_string(repo().join("docs/connectors.md")).unwrap();
    let named = paths_named(&guide);
    assert!(named.len() >= 8, "the guide names {} paths, so little was checked", named.len());
    for file in named {
        assert!(repo().join(file).exists(), "docs/connectors.md names {file}, which does not exist");
    }
}

#[test]
fn the_path_reader_reads_paths_and_skips_placeholders() {
    let text = "See `engine/src/source.rs` and `docs/spec.md`, then write \
                `engine/src/sources/<provider>.rs`; `cargo test -q` is not a path.";
    assert_eq!(paths_named(text), ["engine/src/source.rs", "docs/spec.md"]);
}

// ---------------------------------------------------------------------------
// The kit itself, on records made to break it. One per check.
// ---------------------------------------------------------------------------

/// A record nothing is wrong with.
fn good(id: &str, created_at: &str) -> Record {
    Record {
        call: Call {
            id: id.into(),
            org_id: ORG,
            created_at: Some(created_at.into()),
            ..Call::default()
        },
        tools: Vec::new(),
    }
}

const NOON: &str = "2026-12-01T12:00:00.000Z";
const ONE: &str = "2026-12-01T13:00:00.000Z";

/// What the kit says about one record that was `good` until `spoil` got to it.
fn spoiled(spoil: impl FnOnce(&mut Record)) -> Vec<String> {
    let mut rec = good("c1", NOON);
    spoil(&mut rec);
    page(vec![rec], &window())
}

fn page(records: Vec<Record>, window: &Window) -> Vec<String> {
    let transfer_tools = HashSet::new();
    let scope = Scope {
        org_id: ORG,
        transfer_tools: &transfer_tools,
    };
    kit::record_faults(&records, window, &scope)
}

/// Exactly one fault, and it is about `about`.
#[track_caller]
fn one_fault(said: Vec<String>, about: &str) {
    assert_eq!(said.len(), 1, "expected one fault about {about:?}, got {said:?}");
    assert!(said[0].contains(about), "expected a fault about {about:?}, got {said:?}");
}

#[test]
fn the_kit_passes_a_record_nothing_is_wrong_with() {
    assert_eq!(spoiled(|_| {}), NONE);
    assert_eq!(page(vec![good("b", ONE), good("a", NOON)], &window()), NONE);
}

#[test]
fn the_kit_catches_identity_faults() {
    one_fault(spoiled(|r| r.call.id = " ".into()), "no id");
    one_fault(spoiled(|r| r.call.org_id = ORG + 1), "stamped org");
    one_fault(page(vec![good("a", NOON), good("a", NOON)], &window()), "twice");
}

#[test]
fn the_kit_catches_a_source_that_reads_the_clock() {
    one_fault(spoiled(|r| r.call.synced_at = Some(NOON.into())), "synced_at");
}

#[test]
fn the_kit_catches_instants_that_do_not_sort() {
    one_fault(spoiled(|r| r.call.created_at = None), "no created_at");
    // Each of these is a time a person can read and a string that sorts wrong.
    for at in [
        "2026-12-01T12:00:00Z",
        "2026-12-01T12:00:00.000+00:00",
        "2026-12-01T17:30:00.000+05:30",
        "2026-12-01 12:00:00.000Z",
        "Tue, 01 Dec 2026 12:00:00 +0000",
        "1796126400",
    ] {
        one_fault(spoiled(|r| r.call.started_at = Some(at.into())), "started_at");
        one_fault(spoiled(|r| r.call.ended_at = Some(at.into())), "ended_at");
    }
    one_fault(spoiled(|r| r.call.created_at = Some("2026-12-01T12:00:00Z".into())), "created_at");
}

#[test]
fn the_kit_catches_a_window_that_was_ignored() {
    let narrow = |last, since: Option<&str>| Window {
        last,
        since: since.map(str::to_string),
    };
    one_fault(page(vec![good("b", ONE), good("a", NOON)], &narrow(1, None)), "window of 1");
    one_fault(page(vec![good("a", NOON)], &narrow(5, Some(NOON))), "not after");
    one_fault(page(vec![good("a", NOON), good("b", ONE)], &window()), "newest first");
}

#[test]
fn the_kit_catches_a_reason_with_no_group_and_a_group_nobody_knows() {
    one_fault(spoiled(|r| r.call.ended_reason = Some("hung-up".into())), "no ended_group");
    one_fault(spoiled(|r| r.call.ended_group = Some("customer-ish".into())), "not one of the eleven");
    // A group with no reason is allowed: `unknown` is what a missing code maps to.
    assert_eq!(spoiled(|r| r.call.ended_group = Some("unknown".into())), NONE);
}

#[test]
fn the_kit_catches_audio_where_a_url_belongs() {
    one_fault(
        spoiled(|r| r.call.recording_url = Some("data:audio/wav;base64,UklGRg==".into())),
        "recording_url",
    );
    assert_eq!(spoiled(|r| r.call.recording_url = Some("https://x.example/a".into())), NONE);
}

#[test]
fn the_kit_catches_amounts_that_cannot_be() {
    one_fault(spoiled(|r| r.call.cost = Some(-0.01)), "cost");
    one_fault(spoiled(|r| r.call.duration_s = Some(f64::NAN)), "duration_s");
    one_fault(spoiled(|r| r.call.lat_turn_p95_ms = Some(f64::INFINITY)), "lat_turn_p95_ms");
    one_fault(spoiled(|r| r.call.llm_prompt_tokens = Some(-1)), "llm_prompt_tokens");
    // Zero is a value. It is not the kit's to say a source did not mean it.
    assert_eq!(spoiled(|r| r.call.cost = Some(0.0)), NONE);
}

#[test]
fn the_kit_catches_tool_counts_that_disagree_with_the_rows() {
    let tool = || ToolCall {
        name: Some("lookup".into()),
        ..ToolCall::default()
    };
    one_fault(spoiled(|r| r.call.tool_calls = Some(2)), "tool_calls says 2");
    one_fault(spoiled(|r| r.tools = vec![tool()]), "NULL tool_calls");
    one_fault(
        spoiled(|r| {
            r.tools = vec![tool()];
            r.call.tool_calls = Some(1);
            r.call.tool_failures = Some(2);
        }),
        "tool_failures",
    );
}

/// S-154. A source that left its platform's role names in the transcript.
#[test]
fn the_kit_catches_a_transcript_nobody_normalised() {
    one_fault(
        spoiled(|r| r.call.transcript = Some("Bot: hello\nCustomer: hi".into())),
        "no `User:`, `AI:` or `System:` line",
    );
    assert!(spoiled(|r| r.call.transcript = Some("AI: hello\nUser: hi".into())).is_empty());
    assert!(spoiled(|r| r.call.transcript = None).is_empty());
}

#[test]
fn the_kit_catches_json_columns_that_are_not_json() {
    one_fault(spoiled(|r| r.call.structured = Some("{not json".into())), "structured");
    one_fault(spoiled(|r| r.call.slim = Some("plain words".into())), "slim");
}

#[test]
fn the_kit_catches_a_catalog_that_is_not_the_orgs_or_owns_the_clock() {
    let catalog = |spoil: fn(&mut Tool, &mut Assistant)| {
        let mut tool = Tool {
            id: "t1".into(),
            org_id: ORG,
            ..Tool::default()
        };
        let mut assistant = Assistant {
            id: "a1".into(),
            org_id: ORG,
            ..Assistant::default()
        };
        spoil(&mut tool, &mut assistant);
        kit::catalog_faults(
            &Catalog {
                tools: vec![tool],
                assistants: vec![assistant],
            },
            ORG,
        )
    };
    assert_eq!(catalog(|_, _| {}), NONE);
    one_fault(catalog(|t, _| t.org_id = ORG + 1), "tool \"t1\" is stamped org");
    one_fault(catalog(|_, a| a.fetched_at = Some(NOON.into())), "assistant \"a1\" has fetched_at");
    one_fault(catalog(|t, _| t.id = String::new()), "a tool has no id");
}

/// A source that fails is reported, not skipped: a kit that returned "no faults" for a
/// connector that could not parse its own fixture would be the quietest possible pass.
#[tokio::test]
async fn a_source_that_errors_does_not_conform() {
    struct Broken;
    impl Source for Broken {
        fn provider(&self) -> &'static str {
            "broken"
        }
        fn reports(&self) -> &'static [graphify::source::Field] {
            &[]
        }
        fn check(&self) -> graphify::source::Probe {
            Box::pin(async { anyhow::bail!("no account") })
        }
        fn catalog(&self, _: i64) -> graphify::source::Pending<'_, Catalog> {
            Box::pin(async { anyhow::bail!("no catalog") })
        }
        fn calls<'a>(
            &'a self,
            _: &'a Window,
            _: &'a Scope<'a>,
        ) -> graphify::source::Pending<'a, Vec<Record>> {
            Box::pin(async { anyhow::bail!("no calls") })
        }
    }
    let said = faults(&Broken, &window()).await;
    assert_eq!(said, ["catalog failed: no catalog", "calls failed: no calls"]);
}
