# How to write a connector

A connector lets graphify pull calls from one more platform. This page is the checklist a
connector PR is reviewed against, the template to start from, and the conformance kit it
has to pass. It describes the repository as it is; what is planned and not built is in
the last section, and nothing above that section depends on it.

These sources exist today. Vapi and the file import are the two worth reading before
writing another; the others are here so that nobody mistakes them for a model to copy:

- **Vapi**, a pull connector: `engine/src/vapi.rs` (the client), `engine/src/extract.rs`
  and `engine/src/ended_reason.rs` (the mapping), `engine/src/sources/vapi.rs` (the
  `Source`).
- **Bland**, a pull connector built **without the probe** the next section requires. **It
  has never been run against the live service**: `engine/src/bland.rs` (the client),
  `engine/src/sources/bland.rs` (the mapping and the `Source`), `engine/tests/bland.rs`.
  Its keys were read in the vendor's published API reference and SDKs, not in a recorded
  response, and its fixture `engine/tests/fixtures/bland_calls.json` is hand-written and
  says so in its first lines. S-123 in `docs/spec.md` records what was read and where; the
  owner's probe is still owed, and until it is run the connector is unproven.
- **file**, the import: `engine/src/sources/file.rs` and `engine/src/import.rs`. It needs
  no connector at all — if somebody only wants their calls in, tell them about
  `graphify import` first.
- **ElevenLabs Agents**, a pull connector in a directory of its own (S-120): `engine/src/sources/elevenlabs/client.rs` (the client), `engine/src/sources/elevenlabs/record.rs` (the mapping), `engine/src/sources/elevenlabs/mod.rs` (the `Source`), `engine/tests/elevenlabs.rs` (the tests). **It has never been run against the live service.** It was written from the vendor's published SDK without the probe below, and its fixture is hand-written. Read it for how the pieces are laid out, not as evidence about that platform, and not as the way to start a connector.
- **Twilio Voice**, a pull connector for the telephony leg (S-121): `engine/src/twilio.rs` (the client), `engine/src/sources/twilio.rs` (the mapping and the `Source`), `engine/tests/twilio.rs` (the tests). It takes a pair of secrets, each with its own environment override, and declares no transcript, tools, latency or model cost. **It has never been run against the live service.** It was written from the vendor's published OpenAPI document without the probe below, and its fixtures are hand-written. Read it for how a source that reports little fits the seam, not as evidence about that platform, and not as the way to start a connector.
- **LiveKit Cloud**, a pull connector (S-125): `engine/src/livekit.rs` (the client), `engine/src/sources/livekit.rs` (the mapping and the `Source`), `engine/tests/livekit.rs` (the tests). **It has never been run against the live service.** It was written from the vendor's published command-line client without the probe below, and its fixtures are hand-written. Read it for how a connector pages by a cursor, reads a second resource per call and holds back a call that is still being written, not as evidence about that platform, and not as the way to start a connector. It also holds two secrets where the checklist below says one.

The rules a connector inherits are in `docs/spec.md`: "Must never", "The source model"
and "Must never, per provider". Where this page and the spec disagree, the spec wins.

## Before any code: the probe

A connector step does not start until **one authorised read against a real account has
been run by the repository owner and saved, scrubbed, as the connector's fixture** under
`engine/tests/fixtures/`. Not a response copied from documentation, and not one written
from memory: every key the connector reads has to have been seen in a real response.
`engine/tests/fixtures/call_ended_transfer.json` is what one looks like.

Three connectors here were built without one, each from what its vendor publishes and none
from a read of a real account: ElevenLabs Agents (S-120) from the SDK, Bland (S-123) from
the API reference and SDKs, and Twilio Voice (S-121) from the OpenAPI document. Their
fixtures — `engine/tests/fixtures/elevenlabs_synthetic.json`,
`engine/tests/fixtures/bland_calls.json`, and for the third
`engine/tests/fixtures/twilio_calls_page_1.json`,
`engine/tests/fixtures/twilio_calls_page_2.json` and
`engine/tests/fixtures/twilio_calls_empty.json` — are hand-written, and each says so at its
top. That is why every place that names one of these connectors says that it
has never been run against the live service. None is a precedent: the rule above stands
for the next connector, and it stands for these three until a recorded read replaces each
one's fixtures.

LiveKit Cloud (S-125) is a fourth. It was written from the
vendor's published command-line client, because there was no account to read; its
fixtures, `engine/tests/fixtures/livekit_sessions.json` and
`engine/tests/fixtures/livekit_transcript.json`, are hand-written and say so in their
first key. That is why every place that names that connector says that it
has never been run against the live service. It is not a precedent: the rule above stands
for the next connector, and it stands for this one until a recorded read replaces those
fixtures.

A platform whose only way to list calls is not a GET cannot be a pull connector under the
rules as they stand. That is not something a PR decides; it needs a numbered amendment in
the spec, approved by the owner. Until then the platform is reached by file import.

## The pieces

| Piece | Where | Rule |
|---|---|---|
| The client | one file under `engine/src/`, named on `DATA_CONNECTORS` in `engine/tests/outbound.rs` | The only file that names an HTTP client. GET only, forever. The key appears in the auth header and nowhere else. |
| The mapping | the platform's own file or files | Raw call → `Record`. Pure: no clock, no database, no request. The platform's vocabulary lives here and nowhere else. |
| The `Source` | `engine/src/sources/<provider>.rs` | Implements the trait in `engine/src/source.rs` by calling the client and the mapping. Start from `docs/templates/connector.rs`. |
| The registration | `engine/src/sources/mod.rs` | The name on `PROVIDERS`, one arm in `open`. The only place the provider's name becomes a source. |
| The tests | `engine/tests/<provider>.rs` | The conformance kit over the fixture, a wire test, and a "missing is NULL" test per numeric column mapped. |

`sync` owns the database, the clock, the `--last` / `--since` arithmetic and retention. A
source returns rows and touches none of them, which is why a connector cannot get
retention wrong.

## The checklist

A connector is not merged without every line.

**Read-only**
- [ ] The client file is on `DATA_CONNECTORS` and names no verb but `get`. The text guard
      in `engine/tests/outbound.rs` then holds it to that with no further work.
- [ ] A wire test of its own: a mock that accepts every method, the connector driven
      through every request it can make, and an assertion that each one that left was a
      GET. The shape is `every_request_the_data_connector_makes_is_a_get`.
- [ ] No other file in the connector names an HTTP client.

**No audio**
- [ ] `recording_url` is stored as a URL. No path the connector requests is a recording,
      audio or media download, and the wire test asserts the paths it saw.

**Keys**
- [ ] One secret name, the provider's own (`engine/src/secrets.rs`), with one environment
      override. The environment wins over the store.
- [ ] The key is in the auth header and in nothing else: not a URL, an error, a log line,
      or argv. A test puts a sentinel key in and asserts it is absent from every error
      the connector can return.

**NULL, never 0**
- [ ] Every field of `Record` the platform did not send is `None`.
- [ ] One "missing is NULL" test per numeric column the connector maps, **seen failing**
      with an `unwrap_or(0)` in its place. A test that has never failed is not evidence.
- [ ] Every cost has its unit beside it in `cost_currency`: an ISO 4217 code in capitals
      (`USD`, `EUR`) or `credits`. The amount is stored as the platform charged it and is
      never converted; a record with a cost and no unit is refused when it is stored.
      No cost, no unit.
- [ ] `transferred` is `Some(false)` only when the platform positively says so.

**The normalised record** (the table in `docs/spec.md`, "The normalised call record")
- [ ] `id` is the platform's own call id, unchanged. A call with none is an error.
- [ ] `created_at` is always set — retention deletes by it, and a row without one is
      never deleted. Instants are UTC, milliseconds, fixed width
      (`2026-01-02T03:04:05.678Z`); epoch or other formats are converted in the
      connector's own file.
- [ ] `ended_reason` is the platform's code verbatim; `ended_group` is one of the eleven
      in `source::ENDED_GROUPS`, mapped in the connector's own file. A code nobody mapped
      is `other`.
- [ ] `transcript` is one string of `User: …` / `AI: …` / `System: …` rows, written
      through `source::Speaker` (`source::line`, or `source::transcript` for a platform
      that hands over text). The rule engine accepts no other spelling of a speaker.
- [ ] The source returns only calls created strictly after `window.since`, newest first,
      at most `window.last`.
- [ ] `synced_at` and `fetched_at` are left `None`.

**Vocabulary**
- [ ] The platform's words — its JSON keys, its status codes, its name — appear in its
      own files and in `engine/src/sources/mod.rs`, and nowhere else: not `source.rs`,
      `sync.rs`, `queries.rs`, `rules.rs`, the brain or the UI.

**Cost before a model call**
- [ ] The connector calls no model. Sync is free.

**The step**
- [ ] One PR, one entry in the register in `docs/spec.md`, each guard listed with the
      break that was seen to turn it red.

## The template

`docs/templates/connector.rs` is the `Source` half of a connector for a platform called
"Example", which does not exist: its keys and codes are made up, so that the file shows
the work without being a claim about anybody's API. Copy it to
`engine/src/sources/<provider>.rs`, replace `graphify::` with `crate::`, and replace the
stand-in for the client with calls to your client file.

It is compiled and tested by `engine/tests/conformance.rs` on every run of the suite, so
it cannot drift into something that no longer builds or no longer conforms.

## The conformance kit

`engine/tests/kit/mod.rs` checks what every source owes the seam. In the connector's test
file:

```rust
mod kit;

#[tokio::test]
async fn it_conforms_on_its_fixture() {
    // `source` is the connector pointed at a mock that serves its fixture.
    let transfer_tools = std::collections::HashSet::new();
    let scope = graphify::source::Scope { org_id: 1, transfer_tools: &transfer_tools };
    let window = graphify::source::Window { last: 50, since: None };
    assert_eq!(kit::check(&source, &window, &scope).await, Vec::<String>::new());
}
```

`engine/tests/conformance.rs` does exactly this for the Vapi source, the file source and
the template.

**What it checks**, per record: an id, unique in the page; the scope's org; `created_at`
present; every instant in the fixed-width UTC form; no `synced_at`; `ended_group` one of
the eleven, and never a reason without a group; `recording_url` an http(s) URL; every
amount finite and not negative; the tool-call count equal to the tool rows handed over,
and failures no greater than calls; `structured` and `slim` valid JSON. Per page: no more
than `window.last`, nothing at or before `window.since`, newest first. Per catalog: ids,
the org, no `fetched_at`.

**What it cannot check**, and the connector's own tests must: that a number is the right
number; that a code went to the right group; that a missing value came out as `None`
rather than as a default (a `0` is a legal value, so only a fixture that omits the field
can tell); that no request was anything but a GET; that the key stayed in its header.

## What is planned and not built

These are steps in the spec's register. Until each ships, the sentence beside it is how
things are:

- **Per-provider keys (S-103).** `secrets::ORG_NAMES` and `secrets::env_var` are fixed
  lists today, and an org's provider cannot be chosen through the API or the Settings
  page. A connector written before S-103 adds its own name to both lists by hand.
- **Declared capabilities (S-108).** A source cannot yet say which columns it never
  fills, so the kit cannot check a connector against its own declaration, and the
  dashboard cannot say why a column is empty.
- **"Test connection" through the seam (S-109).** The Settings page's button calls the
  Vapi client directly.
- **A vocabulary guard over the whole tree (S-106).** Only `engine/src/source.rs` is held
  to naming no platform by a test; the rest of the vocabulary rule above is a review
  item.
- **Connectors in their own directories (S-107).** The Vapi files are still at the top of
  `engine/src/`.
- **A second pull connector proven on a real account.** None exists. ElevenLabs Agents (S-120), Bland (S-123), Twilio Voice (S-121) and LiveKit Cloud (S-125) are built and have never been run against the live service; they have only ever answered a mock. The order the others are planned in, and what each is blocked on, is workstream WS-B in the spec.
