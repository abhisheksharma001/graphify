# graphify — feature spec v2 (Vapi first; any voice-agent platform from D-14)

> **Resume after compaction:** read this file top to bottom, then
> `python3 ~/.claude/MEM0/MEMOS/memo.py show graphify`, then `git status && git log -5`.
> The next step is the first `☐` in the register. Nothing else needs to be remembered.

## What a person sees today
Vapi's dashboard: a call list, one call at a time. To know "how many calls ended in a
failed transfer this week" or "how often does a caller ask for a human" you open calls
one by one, or pay Roark / Hamming / Sherlock. Nothing open-source does this for Vapi.

## What they must see instead
One web page (local by default, Docker for a team). Add a Vapi key in Settings with
the "+" button, pick assistants, pull the last N calls (14-day hard cap). Every chart,
each one toggleable: how calls ended (grouped) over time, tool-call failures by tool,
transfers, latency, cost with breakdown, duration, calls per assistant, Vapi's own
successEvaluation and structuredData fields. Filters: org, assistant(s), window
(1d / 5h / 7h / custom), last N, date range, call ID, ended group, tool failed,
transferred. Click a call → transcript + every tool call with result.

**Patterns** (the differentiator). Configure: provider Vapi → assistants (multi) →
calls (last N or explicit IDs) → "read the agent's prompt" on/off. Then a chat wizard:
user types a criterion in plain English ("calls where someone tried to book but
couldn't"). The brain reads the assistant's system prompt from Vapi, builds an
if-this-then-this plan table, asks follow-up questions until confidence ≥ 95%, shows
the cost, and only on click reads the sample calls in batches of ~20, labels each,
synthesizes one **rule** (JSON DSL, not code), validates the rule against its own
labels (agreement score), stores it, and suggests a chart. From then on every daily
`sync` re-counts the rule with no model call (mode `free`), or with a capped daily
model spend (`hybrid`, `full`). PDF downloads: dashboard, each pattern, call list.
An **Ask** box sends the current filter + sample calls to the chosen model for a
free-form answer ("how is it going?"), cost-confirmed.

## Acceptance sentence
WHEN a user adds a Vapi key, selects an assistant, and syncs the last 250 calls,
THEN within 2 minutes the dashboard SHALL show why each call ended, which tool calls
failed, and the cost per call; AND WHEN they create a pattern in plain English through
the wizard THEN graphify SHALL show its count over those calls and re-count it on the
next sync without a model call.

## Decisions
- **D-1 Three languages, one job each.** Rust `engine/` (sync, SQLite, rule engine,
  HTTP API, serves UI, Docker entry) — compiled, runs unattended daily, one binary.
  Python `brain/` with BAML (plan, clarify, label, synthesize, ask) — talks to models,
  BAML guarantees output shape. React `ui/`. Engine and brain share one SQLite file;
  engine spawns brain as a subprocess for jobs. **Rust steps are Fable/Opus only.**
- **D-2 Patterns are data, not code.** Model output is a JSON rule in our DSL; the
  Rust engine runs it. Never execute model-written code. If the DSL can't express the
  criterion, the brain says so in the plan instead of guessing.
- **D-3 Batched learning.** Labeling loops over calls ≤ 20 per model call. One
  synthesis call turns all evidence into the rule. Accuracy over speed.
- **D-4 API pull in v1, webhook v2.** GET only, ever.
- **D-5 Retention: 14 days hard cap** (`keep_days` ≤ 14, default 14), plus optional
  `max_calls` per org. Both configurable, neither can exceed 14 days.
- **D-6 Keys live server-side, added in the UI.** Stored encrypted in SQLite with a
  secret from `GRAPHIFY_SECRET` or auto-generated `data/.secret` (mode 0600, and refused
  on read if any group or other bit is set — S-47). Env vars override. The API never
  returns a key, only `set: true, last4`.
- **D-7 Multi-org.** Every data table has `org_id`. UI has an org switcher.
- **D-8 Pattern modes:** `free` (default, zero spend), `hybrid` (rule prefilters, cheap
  model confirms new candidates, daily cap), `full` (model reads every new call, daily
  cap). Chosen per pattern.
- **D-9 Docker + optional password from day one.** `GRAPHIFY_PASSWORD` set → login
  page + cookie session. Unset → localhost only, no login.
- **D-10 PDFs are built in the browser** (jsPDF + chart canvas capture). No server-side
  PDF dependency.
- **D-11 endedReason is grouped:** customer · assistant · llm-error · tts-error ·
  stt-error · transfer-error · transport · timeout · start-error · other · unknown.
  Raw code kept.
- **D-12 Store slim, not raw.** Parse everything the charts need into columns, keep a
  de-duplicated `slim` JSON for the call drawer, never the 137 KB raw. Prompts live once
  per assistant version. See "Slimming rule".

- **D-13 An agent analyst platform, Vapi first.** The product is analytics for AI agents,
  not a Vapi dashboard. Vapi is the first connector and not the subject: other voice
  platforms follow, and whether the unit ever widens from a call to a session — text and
  chat agents, n8n runs, assistants with no audio at all — is **left open here and not
  foreclosed**. What that costs today is already known and small. Three files are the
  connector — `vapi.rs` (the read-only HTTP client), `extract.rs` (their JSON to a row),
  `ended_reason.rs` (their vocabulary to the eleven groups of D-11) — and everything
  downstream reads the normalised row instead: `queries.rs`, `rules.rs`, the whole UI, the
  whole brain, none of which know where a call came from. `calls` is a generic call record,
  `orgs.provider` already exists and is already carried on `Org`, and `secrets` is keyed
  `(org_id, name)`, so a second provider's key is another name and not a schema change.
  **The constraint this puts on every step: no new provider assumption may enter
  `queries.rs`, the UI, or the brain.** Anything Vapi-shaped belongs in one of the three
  files above, and anything a chart needs belongs in a column whose meaning is normalised —
  `ended_reason` beside `ended_group` is the pattern. No provider trait until there is a
  second provider to shape it against; one implementation shapes an abstraction wrong.
- **D-14 Any voice-agent platform, planned at full width (owner's direction, recorded
  2026-12-27).** graphify stops being Vapi-only: it is call analytics for whatever platform
  the calls came from, and for calls that came from no platform's API at all (a file, a
  webhook, a trace). D-13 said this would happen and deferred the trait "until there is a
  second provider to shape it against"; this decision is that moment, and the second shape
  is a **file of calls**, which needs no key and no vendor. **What does not move: D-1.** The
  stack is Rust / SQLite / Python+BAML / React and is not re-litigated; nor is any
  Must-never, each of which is restated per provider below rather than relaxed. **What
  moves is scope and the way work is planned:** the register after S-74 is written as
  parallel workstreams (WS-A … WS-G in "Expansion", below) sized for as many hands as the
  work can absorb, not trimmed to one person. A workstream step still ships as one PR with
  its own verify. The acceptance sentence above stays true for Vapi and gains a sibling in
  "Expansion". Where a provider cannot honour a Must-never as written (Retell lists calls
  with a POST), the answer is a numbered amendment the owner approves, never a quiet
  exception — A-3, A-4 and A-5 are proposed below and **not approved**.

## Must never (every step inherits these)
- Send anything but GET to a **data** provider, ever. `engine/tests/outbound.rs` keeps this
  over the whole source tree (S-49, split along the axis it was always about by S-72 /
  amendment A-1): `DATA_CONNECTORS` names the files allowed to read a client's live account
  — `vapi.rs` today — and those files may name no request verb but `get`, forever, no
  exceptions. `DECISION_CONNECTORS` names the one file allowed to ask an outside model a
  question; a decision provider holds none of our data and owns nothing we could damage, so
  it may POST, spelled `.post(`, and may still name no other verb. It is empty until S-73.
  A mock that accepts every method asserts that everything which actually left was a GET. A
  connector inherits its rule by being on one of those lists; until it is on one, it cannot
  make a request at all, and being on both is itself a test failure.
- Call a model without a shown cost and an explicit go (`--yes` / click). Daily modes
  have a hard USD cap and stop when reached.
- Download or store audio. Recording URL only.
- Return a key to the browser, print one to a log, or write one to the DB in clear.
- Render a missing value as 0. NULL → "—".
- Put a provider's vocabulary or JSON shape anywhere but that provider's own files. For
  Vapi those are `vapi.rs`, `extract.rs`, `ended_reason.rs` and (from S-101)
  `sources/vapi.rs`; a new provider names its files in the step that adds it. `source.rs`,
  the seam, names no provider at all. Downstream reads normalised columns only (D-13, D-14).

## Deliberately does not do (v1)
- No scoring / evals / "was this call good".
- No Retell, ElevenLabs, other providers (schema has `provider`, code has one). This is
  a v1 scope line, not the shape of the product — see D-13. **Lifted by D-14**: see
  "Expansion" (WS-B) for which providers, in what order, and what each is blocked on.
- No webhook receiver (D-14 plans one as S-132, behind amendment A-4). No placing test calls (v2). No chat history for Ask.
- No squad handoff tracking: a squad is shown as its member assistants.

## Data model (SQLite, `data/graphify.db`, migrations in `engine/migrations/`)

> **Brought up to date 2026-12-28** (the block had been S-5's since it was written). It
> now shows the tables as migrations `0001` – `0007` leave them. What changed, and when,
> is listed under the block; no decision is changed by this edit.

```
orgs(id INTEGER PK, name TEXT NOT NULL UNIQUE, provider TEXT DEFAULT 'vapi',
     keep_days INTEGER DEFAULT 14, max_calls INTEGER NULL, created_at TEXT)
                                              -- provider: vapi | file (sources::PROVIDERS)
secrets(org_id INTEGER NULL, name TEXT, ciphertext BLOB, last4 TEXT, updated_at TEXT,
        PRIMARY KEY(org_id, name))            -- org rows: the provider's own name (vapi);
                                              -- org_id NULL: anthropic | openai | typesafe,
                                              -- one row each (unique index, 0002)
assistants(id TEXT PK, org_id INTEGER, name TEXT, version TEXT, model_provider TEXT,
           model TEXT, voice_provider TEXT, transcriber_provider TEXT, transcriber_model TEXT,
           system_prompt TEXT, prompt_sha256 TEXT, first_message TEXT, tool_ids JSON,
           structured_schema JSON, fetched_at TEXT)      -- slim: ~40 KB, no raw
tools(id TEXT PK, org_id INTEGER, name TEXT, type TEXT, is_transfer INTEGER, fetched_at TEXT)
calls(id TEXT, org_id INTEGER, assistant_id TEXT, assistant_version TEXT,
      phone_number_id TEXT, call_type TEXT, status TEXT,
      created_at TEXT, started_at TEXT, ended_at TEXT, duration_s REAL,
      ended_reason TEXT, ended_group TEXT,
      cost REAL, cost_stt REAL, cost_llm REAL, cost_tts REAL, cost_platform REAL,
      cost_transport REAL, cost_analysis REAL, llm_prompt_tokens INTEGER,
      llm_completion_tokens INTEGER, llm_cached_tokens INTEGER, tts_characters INTEGER,
      transferred INTEGER, transfer_destination TEXT,
      tool_calls INTEGER, tool_failures INTEGER,
      turns INTEGER, lat_turn_avg_ms REAL, lat_turn_p50_ms REAL, lat_turn_p95_ms REAL,
      lat_model_avg_ms REAL, lat_voice_avg_ms REAL, lat_transcriber_avg_ms REAL,
      lat_endpointing_avg_ms REAL, turn_latencies JSON,
      success_eval TEXT, summary TEXT, structured JSON,
      transcript TEXT, recording_url TEXT, slim JSON, synced_at TEXT,
      turn_latencies_ms JSON,
      PRIMARY KEY(org_id, id))
tool_calls(call_id TEXT, name TEXT, seconds_from_start REAL, failed INTEGER,
           arguments TEXT, result_excerpt TEXT, org_id INTEGER)
patterns(id INTEGER PK, org_id INTEGER, name TEXT, criterion TEXT, assistant_ids JSON,
         plan JSON, rule JSON, chart JSON, model TEXT, mode TEXT DEFAULT 'free',
         daily_cap_usd REAL DEFAULT 1.0, sample_size INTEGER, agreement REAL,
         created_at TEXT)
pattern_labels(pattern_id INTEGER, call_id TEXT, llm_match INTEGER, rule_match INTEGER,
               evidence TEXT, org_id INTEGER)
pattern_matches(pattern_id INTEGER, call_id TEXT, source TEXT, org_id INTEGER)  -- rule | llm
jobs(id INTEGER PK, kind TEXT, status TEXT, input JSON, output JSON, cost_usd REAL,
     log TEXT, created_at TEXT, finished_at TEXT, org_id INTEGER, note TEXT)
spend(day TEXT, org_id INTEGER, usd REAL, PRIMARY KEY(day, org_id))
dashboard(org_id INTEGER PK, config JSON)      -- which charts are enabled, order
```

**Changed since the block was first written** (the migration is the authority; this is
the index to it):

| What | Was | Is | Step, migration |
|---|---|---|---|
| `calls` key | `id TEXT PK` | `PRIMARY KEY(org_id, id)`: a call id names a call only inside its org | S-104, `0005_call_org_key.sql` |
| `tool_calls`, `pattern_labels`, `pattern_matches` | no org | `org_id`, required on insert by a trigger; a child row is found by `(org_id, call_id)` | S-104, `0005` |
| the platform's own fee | `cost_vapi` | `cost_platform` — the same values under the name of what they hold | S-105, `0006_cost_platform.sql` |
| `slim` | one provider's payload, cut down (v1) | `{"v":2,"timeline":[…]}`, written by every source; same column, old rows untouched | S-110, no migration — see "Slimming rule" |
| `calls.turn_latencies_ms` | — | the per-turn latency list as a source sent it; NULL on every row stored before it | S-139, `0007_turn_latencies_ms.sql` |
| `orgs.provider` | always `vapi` | `vapi` or `file`, said when the org is made and fixed | S-102, S-103 (no migration: the column was there) |
| `secrets` | names `vapi \| anthropic \| openai` | model and decision keys are install-wide rows with `org_id` NULL; `typesafe` added | `0002_global_secrets.sql`, S-74 |
| `jobs` | no org, no note | `org_id` (which org a job ran for) and `note` (the engine's own sentence about how it ended) | `0003_jobs_org.sql`, `0004_jobs_note.sql` |

`turn_latencies` (no `_ms`) still holds one provider's per-turn objects in that
provider's own spelling, and nothing reads it; `turn_latencies_ms` is the normalised list.

### Verified Vapi field paths (live probe 2026-09-03, fixture `engine/tests/fixtures/call_ended_transfer.json`)
- `GET /call?limit=100` returns the **full** call incl. `artifact`; only presigned URLs are
  missing vs `GET /call/{id}`. No per-call GET needed. In-progress calls have empty artifacts.
- Latency: `artifact.performanceMetrics.turnLatencies[] = {modelLatency, voiceLatency,
  transcriberLatency, endpointingLatency, turnLatency}` (ms) plus `modelLatencyAverage`,
  `voiceLatencyAverage`, `transcriberLatencyAverage`, `endpointingLatencyAverage`,
  `turnLatencyAverage`, `fromTransportLatencyAverage`, `toTransportLatencyAverage`.
- Cost: `cost` (total), `costBreakdown.{stt, llm, tts, vapi, transport, total,
  llmPromptTokens, llmCompletionTokens, llmCachedPromptTokens, ttsCharacters,
  analysisCostBreakdown.{summary, structuredData, successEvaluation}}`; `costs[]` per
  provider with `type` and model name.
- Analysis: `analysis.summary`, `analysis.successEvaluation` (string "true"/"false"),
  `analysis.structuredData` (object; keys from the assistant's
  `analysisPlan.structuredDataPlan.schema`).
- Messages: `artifact.messages[]` roles `system | bot | user | tool_calls |
  tool_call_result`; timing `time`, `endTime`, `secondsFromStart`, `duration` (ms);
  `tool_calls[].toolCalls[].function.{name, arguments}`; `tool_call_result.{name, result,
  toolCallId}`. `messages` (top level) and `artifact.messagesOpenAIFormatted` are
  duplicates — drop both.
- Transfer: `endedReason == "assistant-forwarded-call"`, `destination.{type, number}`,
  `forwardedPhoneNumber`, `artifact.transfers[]`, and a tool call whose tool `type ==
  "transferCall"` (resolve via `tools`).
- Assistant (`GET /assistant?limit=100`, ~49 KB each): `name`, `latestVersion`,
  `model.{provider, model, toolIds[], messages[role=system].content}`, `voice.provider`,
  `transcriber.{provider, model}`, `firstMessage`, `analysisPlan.structuredDataPlan.schema`.
  Tools are referenced by id → `GET /tool?limit=100` gives `{id, type, function.name}`.
- `artifact.assistantActivations[] = {assistantId, assistantName, assistantVersion}` ties
  a call to the prompt version. `GET /squad` returned `[]` on the probe org.

### Slimming rule (D-12)

> **Brought up to date 2026-12-28.** D-12 itself is unchanged: store slim, never raw, and
> a key nobody named is not stored (S-48). What changed is the shape of the blob: S-110
> replaced **v1** (below, kept for the rows that still hold it) with **v2**.

**v2 — what every source writes since S-110.** `slim` is the call's timeline, in
graphify's own words, and nothing else:

```json
{"v": 2, "timeline": [{"at_s": 7.2, "role": "user", "text": "…", "name": null, "failed": null}]}
```

- Five keys on every event, always all five, `null` where the source had nothing:
  `at_s` (seconds from the start), `role` (`user | agent | tool_call | tool_result |
  system`), `text`, `name` (the tool, on the two tool roles), `failed` (a tool call's
  outcome; `null` is "not reported", not `false`).
- **Still an allowlist** (S-48), and a tighter one: a sixth key, an unknown role or
  another version makes the blob unreadable as a timeline rather than partly trusted
  (`engine/src/timeline.rs`).
- **Each source builds it in its own file.** Vapi from the call's messages in order —
  speech with its times, each tool call with its outcome, each result as a 500-character
  excerpt; the system message is not on it. A `file` org from the record's turns and tool
  calls. `timeline.rs` names no provider.
- **No timeline is NULL, not `[]`**: a call that reported nothing of what happened has no
  `slim`.
- **What v2 no longer keeps anywhere** (S-110, Learned): the per-line `costs` array, the
  hash of the system prompt on each call, a tool result past 500 characters, per-message
  `endTime` / `duration`. Everything else v1 held is a column or had no reader.
- Unchanged from v1: the raw call (137 KB) is never stored; the assistant is stored once
  per `(id, version)` with the prompt and calls reference it by `assistant_version`;
  caller PII with no column and no reader (`customer`, `forwardedPhoneNumber`) is not
  kept; recordings are URLs, never audio.

**v1 — what rows synced before S-110 still hold.** No migration rewrote them; the API
does not serve a v1 blob, and builds such a call's timeline from its `transcript` and
`tool_calls` at read time. For reference, v1 was an allowlist over the provider's own
payload (S-48), ≈ 6 KB: top level `analysis`, `costs`, `destination`, `transcript`; under
`artifact`: `messages` with the system message content replaced by
`{"role":"system","prompt_sha256":…}`, `performanceMetrics`, `assistantActivations`, and
`recording` / `recordingUrl` / `stereoRecordingUrl` (URLs only). Nothing else survived —
not the duplicated transcripts, the presigned `logUrl`, the `monitor` / `transport` URLs
dead by sync time, the inline `assistant` / `squad` copies, the `variables` /
`variableValues`, nor `customer` / `forwardedPhoneNumber`.

## Rule DSL (what SynthesizeRule must return)
```json
{
  "any_phrases": ["speak to a person", "real human"],
  "regex": ["\\btalk to (a|an|the) (agent|human|person)\\b"],
  "speaker": "user",
  "ended_reasons": [], "ended_groups": [],
  "tool_called": [], "tool_not_called": ["bookAppointment"],
  "tool_failed": null, "transferred": null,
  "min_duration_s": null, "max_duration_s": null
}
```
Match = (any phrase OR any regex on lines from `speaker` ∈ user|bot|any; empty both =
true) AND every non-null / non-empty structural condition holds.

## Brain functions (BAML, `brain/baml_src/`)
| Function | In | Out |
|---|---|---|
| `PlanPattern` | criterion, assistant system prompt, DSL description | plan rows `{if, then}`, questions[], confidence 0-1, expressible bool |
| `ClarifyPattern` | plan + user answers | updated plan, remaining questions, confidence |
| `LabelBatch` | criterion, plan, ≤20 transcripts | `[{n, match, evidence}]` |
| `SynthesizeRule` | criterion, plan, all labels+evidence, DSL | rule JSON, chart `{type, title}` |
| `RefineRule` | rule, disagreements | rule JSON |
| `AskAnalysis` | stats JSON, sample transcripts, question | answer markdown |

Engine ↔ brain contract: `graphify-brain <fn> --db PATH` reads JSON on stdin, writes
JSON on stdout, exit 0/1, progress lines on stderr as `PROGRESS n/m`. Engine records
everything in `jobs`.

## Repo layout (target)
```
engine/        Rust crate, binary `graphify`  (Cargo.toml, src/, migrations/, tests/)
brain/         Python package `graphify-brain` (pyproject.toml, src/, baml_src/, tests/)
ui/            Vite + React + TS + Recharts
docs/spec.md   docs/backlog/bugs.md
.github/workflows/ci.yml   Dockerfile   docker-compose.yml
```

---

# Step register

Legend: ☐ todo · ☐→ in progress · ☑ done (with what was learned).
Tag `[Rust]` = Fable/Opus only. Untagged = any model.

### S-1 — Python project scaffold with a `graphify` CLI that prints its version ☑ (PR #1, 5162347)
**Learned:** typer collapses a single `@app.command()` into the root command; an empty
`@app.callback()` keeps `version` a subcommand. Superseded by S-2: this package becomes
`brain/` and the Rust engine takes the `graphify` binary name.

### S-2 — Move the Python package to `brain/` as `graphify-brain` ☑ (PR #2, 5a29ae2)
**Learned:** hatchling refuses to build without the `readme` file existing on disk —
added `brain/README.md`. `uv sync` doesn't reprint already-resolved deps on a repeat
run; check `uv.lock` or `uv run python -c "import x"`, not sync's stdout, to confirm
a new dependency landed.
**PR:** one. **Depends on:** S-1.
**Files:** `brain/pyproject.toml`, `brain/src/graphify_brain/__init__.py`,
`brain/src/graphify_brain/cli.py`, `brain/tests/test_cli.py`; delete root
`pyproject.toml`, `src/`, `tests/`, `uv.lock`.
**Today:** Python lives at repo root under the name `graphify`.
**Change:** `git mv` into `brain/`, rename package to `graphify_brain`, script
`graphify-brain = "graphify_brain.cli:app"`, output `graphify-brain 0.1.0`. Add
`baml-py` dependency (no BAML code yet). Root `.gitignore` gains `brain/.venv/`,
`brain/baml_client/`.
**Acceptance:** WHEN `cd brain && uv sync && uv run graphify-brain version` runs THEN it SHALL print `graphify-brain 0.1.0`, AND the repo root SHALL contain no `pyproject.toml`.
**Verify:** `cd brain && uv run pytest -q` → 1 passed. `ls ~/graphify` shows no `src/`.
**Must not:** touch `engine/`, `ui/`.

### S-3 — Rust engine scaffold: `graphify version` `[Rust]` ☑ (PR #3, 42fc647)
**Learned:** `engine/` already held `tests/fixtures/`, so `cargo new` was wrong — the
files were written by hand instead (cargo ignores a `tests/` subdir with no `.rs` in it,
so the fixtures and the integration tests coexist). `assert_cmd` takes a `&str` as an
exact stdout predicate, so no `predicates` dep is needed. Clippy must be run as
`cargo clippy --all-targets -- -D warnings` or it skips the test targets.
**PR:** one. **Depends on:** nothing.
**Files:** `engine/Cargo.toml`, `engine/src/main.rs`, `engine/src/cli.rs`, `engine/tests/cli.rs`.
**Today:** no Rust.
**Change:** `cargo new engine --name graphify`. Deps: `clap` (derive), `anyhow`. Subcommand
`version` prints `graphify 0.1.0`. Integration test with `assert_cmd`. Edition 2021.
**Acceptance:** WHEN `cargo run -q -- version` runs in `engine/` THEN it SHALL print `graphify 0.1.0`.
**Verify:** `cd engine && cargo test -q` → pass; `cargo clippy -- -D warnings` clean.
**Must not:** network; touch `brain/`.

### S-4 — GitHub Actions CI: cargo test, pytest, ui build ☑ (PR #4, 6271a12)
**PR:** one. **Depends on:** S-2, S-3.
**Files:** `.github/workflows/ci.yml`.
**Today:** no CI; merges are unchecked.
**Change:** On PR and push to main: job `engine` (cargo test + clippy), job `brain`
(uv sync + pytest), job `ui` (skipped with `if: hashFiles('ui/package.json') != ''` until
S-16). Cache cargo and uv.
**Acceptance:** WHEN a PR is opened THEN two green checks `engine` and `brain` SHALL appear on it.
**Verify:** open this step's PR, watch `gh pr checks`.
**Must not:** run anything that needs a secret.
**Learned:** the spec's `if: hashFiles('ui/package.json') != ''` cannot gate a *job* —
`hashFiles()` reads `GITHUB_WORKSPACE`, which is empty before `actions/checkout` runs, so the
job-level `if` is always `''` and the job never turns on, even after S-16. Guard moved to a step
after checkout that writes `$GITHUB_OUTPUT`; the four real ui steps carry
`if: steps.check.outputs.exists == 'true'` and switch themselves on when `ui/` appears.
Action tags in the wild are far newer than habit suggests — pinned `actions/checkout@v5`,
`astral-sh/setup-uv@v7`, `actions/setup-node@v5` after resolving every ref with
`gh api repos/<a>/commits/<ref>` instead of guessing `@v4`. CI also greens a `CodeRabbit`
check that self-skips on this repo; only `engine` and `brain` are real gates.

### S-5 — SQLite schema + migrations + `orgs` `[Rust]` ☑ (PR #5, fdd8736)
**PR:** one. **Depends on:** S-3.
**Files:** `engine/src/db.rs`, `engine/migrations/0001_init.sql`, `engine/tests/db.rs`.
**Today:** no storage.
**Change:** `rusqlite` (bundled) + `rusqlite_migration`. Tables exactly as in Data model.
`Db::open(path)` runs migrations; default path `data/graphify.db`, env `GRAPHIFY_DB`.
Helpers: `upsert_call`, `replace_tool_calls`, `create_org`, `list_orgs`. Indexes on
`calls(org_id, created_at)`, `calls(assistant_id)`, `calls(ended_group)`.
**Acceptance:** WHEN `upsert_call` runs twice with the same id THEN one row SHALL remain with the second values, AND WHEN `Db::open` runs on an existing file THEN it SHALL not fail.
**Verify:** `cargo test -q --test db` → pass on a tempfile DB.
**Must not:** add an ORM; touch Vapi.
**Learned:** `cargo test -q db` filters by test *name*, not by test target — it matched
nothing and exited 0 having run zero tests, a false green. Verify is now
`cargo test -q --test db`. `engine/tests/` is an integration-test dir, so it can only see a
*library* target; `main.rs` modules are invisible to it. Added `engine/src/lib.rs`
(`pub mod db;`) — every later engine module goes there, `cli.rs` stays in the binary.
`upsert_call` is `INSERT OR REPLACE`, safe only because nothing references `calls` by
foreign key (REPLACE deletes the old row first, which would fire ON DELETE CASCADE);
it overwrites wholesale, so a value that goes missing is written back as NULL, not left
stale. Two schema additions beyond the Data model, both needed: `orgs.name` is
`NOT NULL UNIQUE` (S-9 resolves an org by name) and `idx_tool_calls_call` exists because
`replace_tool_calls` deletes by `call_id` on every sync. `rusqlite 0.40` + `rusqlite_migration 2`
resolve to a single shared `rusqlite`, so no duplicate-type mismatch; bundled SQLite makes
the engine CI job ~1m instead of ~25s.

### S-6 — endedReason → group `[Rust]` ☑ (PR #6, c7eb477)
**PR:** one. **Depends on:** S-3.
**Files:** `engine/src/ended_reason.rs`, `engine/tests/ended_reason.rs`.
**Today:** nothing.
**Change:** `pub fn group(code: Option<&str>) -> &'static str`. Ordered rules:
`silence-timed-out|exceeded-max-duration` → timeout; `call.start.error*|assistant-not-*|
assistant-request-*|scheduled-call-deleted` → start-error; contains `transfer` →
transfer-error; contains `transcriber` or `-returning-` → stt-error; contains `voice` or
`out-of-credits` or `quota` → tts-error; contains `llm` or `pipeline` or `-4dd-`/`-5dd-`
→ llm-error; contains `sip|twilio|vonage|transport|worker|websocket` → transport;
starts `customer-` or `voicemail` → customer; starts `assistant-` → assistant; None →
unknown; else other. Source: https://docs.vapi.ai/calls/call-ended-reason.
**Acceptance:** WHEN `group(Some("call.in-progress.error-transfer-failed"))` THEN `transfer-error`; WHEN `group(None)` THEN `unknown`.
**Verify:** `cargo test -q --test ended_reason` with ≥ 15 cases covering all 11 groups → pass.
**Must not:** network.
**Learned:** the ordered rules have one collision the spec did not see: `voicemail`
contains `voice`, so the tts rule swallowed it before the customer rule could claim it —
every voicemail call would have charted as a TTS provider failure, invisibly. The tts rule
now skips codes starting with `voicemail`. Three readings the spec left open, all
implemented and reversible: `-4dd-`/`-5dd-` means an embedded HTTP status (`-4`/`-5` +
two digits + `-`), because taken as four literal characters no real Vapi code contains it
and the rule would be dead; codes are trimmed and lowercased before matching, since a case
variant landing in `other` corrupts a chart with no error; blank (`Some("")`) is `unknown`,
not `other`. Verify is `cargo test -q --test ended_reason` — the bare-name form runs zero
tests, same false green as S-5. Test is a 31-case table plus a guard test asserting all
eleven group names appear, so a future rule edit that drops a group fails loudly.

### S-7 — Vapi client: read-only paginated `GET /call` `[Rust]` ☑ (PR #7, de39422)
**PR:** one. **Depends on:** S-3.
**Files:** `engine/src/vapi.rs`, `engine/tests/vapi.rs`.
**Today:** nothing.
**Change:** `reqwest` (rustls) + `tokio`. `fetch_calls(key, FetchOpts{last, since, until,
assistant_id})` → `Vec<serde_json::Value>` newest-first; `limit=100`; cursor
`createdAtLt=<oldest createdAt of previous page>`; stop at `last`, short page, or
`createdAt <= since`. Retry 429/5xx ×5 with backoff. Tests use `wiremock`. Only
`reqwest::Client::get` exists in this file — enforce with a unit test that greps the
source for `.post(` / `.patch(` / `.delete(`.
**Acceptance:** WHEN mocked pages of 100 and 30 are served THEN `fetch_calls(last: 250)` SHALL return 130 and make exactly 2 requests.
**Verify:** `cargo test -q --test vapi` → pass.
**Must not:** any non-GET; log the key.
**Learned:** `cargo test -q vapi` is a false green a third time — the name filter matches no
test fn, so it exits 0 having run nothing. Every remaining `cargo test -q <word>` Verify
line in this register has the same bug; use `--test <file>`. The GET-only guard is
`include_str!("../src/vapi.rs")` + a substring scan, and it also asserts `.get(` is still
present so deleting the requests can't pass it. `reqwest` needs `default-features = false`
or it drags in native-tls alongside rustls — `cargo tree -i rustls` and a grep for openssl
are the proof. Two seams the spec didn't name: `fetch_calls_at(base, key, opts, retry)`
carries the base URL and retry policy so wiremock can be pointed at and the backoff zeroed
(a real 5×500ms-doubling exhaustion test would sleep 15.5s in CI); `fetch_calls` keeps the
spec's signature on top. `since` is filtered client-side as the spec words it, not sent as
`createdAtGt`. The page loop can't spin forever because a full page always grows the
result, so `out.len() < last` bounds it even if a server ignores the cursor.

### S-8 — Extract: raw call → `calls` row + `tool_calls` + slim JSON `[Rust]` ☑ (PR #8, 5fc1c6a)
**PR:** one. **Depends on:** S-5, S-6.
**Files:** `engine/src/extract.rs`, `engine/tests/extract.rs`, uses
`engine/tests/fixtures/call_ended_transfer.json` (synthetic replica of a real payload, same keys and numbers).
**Today:** nothing.
**Change:** Map per "Verified Vapi field paths": `duration_s = endedAt - startedAt`
(NULL if either missing); `ended_group` via S-6; cost columns from `costBreakdown`
(`cost_analysis` = sum of `analysisCostBreakdown.{summary, structuredData,
successEvaluation}`); `transferred` = endedReason `assistant-forwarded-call` OR
`destination.number` present OR any tool call whose name is in `tools` with
`is_transfer=1`; `transfer_destination = destination.number`; `tool_calls` = count of
`toolCalls[]` across `tool_calls` messages; `tool_failures` = `tool_call_result` whose
`result` is empty or contains `error`/`failed` (case-insensitive); `turns` = count of
`turnLatencies`; `lat_*_avg_ms` from the `*LatencyAverage` fields; `lat_turn_p50/p95`
computed from `turnLatencies[].turnLatency`; `turn_latencies` = the array as JSON;
`success_eval`, `summary`, `structured` from `analysis`; `transcript`, `recording_url`
(`artifact.recordingUrl`); `slim` per the Slimming rule; `assistant_version` from
`artifact.assistantActivations[0].assistantVersion`. Missing → NULL, never 0.
**Acceptance:** WHEN the fixture is extracted THEN `tool_calls=1, tool_failures=0, transferred=1, turns=2, lat_turn_avg_ms=4553.5, lat_turn_p95_ms=6030, cost_vapi=0.0248, success_eval="true", structured.call_intent="general_info"`, AND `slim` SHALL be under 10 KB and contain no `messagesOpenAIFormatted` key.
**Verify:** `cargo test -q --test extract` → pass.
**Must not:** store raw; download recordings; coerce missing to 0.
**Learned:** `extract(raw, org_id, transfer_tools) -> (Call, Vec<ToolCall>)` is pure — no
network, no clock. `synced_at` stays NULL for S-9 to fill, which is what lets the tests
assert exact values with no time control. "Missing → NULL" needed a sharper edge than the
spec words it: a call with **no** `artifact.messages` gets NULL tool counts, a call with an
**empty** one gets 0, and both cases are tested. Same shape for `transferred` — no evidence
means `false` once `endedReason` exists and NULL while the call is still running. `slim` is
built by *removing* keys, not allow-listing, so a field Vapi adds later reaches the drawer
instead of vanishing; it lands at 7.7 KB from an 11 KB fixture. Percentiles are nearest-rank,
which is why the fixture's p95 of two turns is exactly `6030`. `chrono` needs
`default-features = false` or it drags in `iana-time-zone` for a clock this never uses.
Watch out: `assistant-forwarded-call` groups as `assistant`, not `transfer-error` — a
forward that worked is not an error, and I wrote that expectation wrong before the test
corrected me.

### S-9 — `graphify sync --org NAME --last N | --since DATE`, incremental + purge `[Rust]` ☑ (PR #9, 9c7960e)
**PR:** one. **Depends on:** S-7, S-8.
**Files:** `engine/src/cli.rs`, `engine/src/sync.rs`, `engine/tests/sync.rs`.
**Today:** CLI prints version only.
**Change:** Key from `secrets` (S-11) or env `VAPI_API_KEY` (env wins). If DB has calls for
the org, default `since` = newest `created_at` → re-runs add only new calls; `--last 500`
on 250 stored fetches up to 250 more, never replaces. After upsert: delete calls older
than `orgs.keep_days` (≤ 14, reject higher) and beyond `orgs.max_calls` if set. Print
`org X: synced N new, M total, purged P`.
**Acceptance:** WHEN `sync --last 250` runs twice against the same mock THEN the second run SHALL print `0 new` and the table SHALL hold 250 rows; WHEN `keep_days` is 20 THEN sync SHALL refuse with a message naming the 14-day cap.
**Verify:** `cargo test -q --test sync` → pass; live once with a real key after Abhishek's go: `graphify sync --org test --last 25`.
**Must not:** non-GET; delete rows inside the keep window.
**Learned:** `--last N` is a *target size* for the org, so stored rows count against it
(budget = `last - stored`, which is the spec's own "250 stored, `--last 500` fetches 250
more" arithmetic); `--since DATE` is a *range* and does not subtract, or an org already at
its target could never be asked for an older window. Consequence to remember: once
`--last` is met sync makes **no request at all**, so a daily job needs a `--last` above its
steady-state row count, or `--since`. `new` is the row-count delta around the write, never
the fetch size. Unknown age is not old age — the age sweep skips calls with no
`created_at`, and the `max_calls` sweep sorts them last. Purging a call must take its
`tool_calls` rows or every tool chart counts rows no call points at. Compare ages with
`julianday(created_at) < julianday('now', '-N days')`: Vapi's `…T…Z` and SQLite's
`datetime('now')` are different shapes and a text compare purges the wrong side.
`keep_days` and the missing key are both checked *before* the fetch, so a bad setting
costs neither a request nor a DELETE. chrono needs feature `now` (SystemTime) for
`Utc::now()`; `clock` would drag `iana-time-zone` back in for a local zone nothing wants.

### S-10 — Assistants + tools: slim fetch into `assistants` and `tools` `[Rust]` ☑ (PR #10, 1762a65)
**PR:** one. **Depends on:** S-9.
**Files:** `engine/src/vapi.rs`, `engine/src/assistants.rs`, `engine/tests/assistants.rs`,
uses `engine/tests/fixtures/assistant.json` and `engine/tests/fixtures/tools.json`.
**Today:** calls only; no prompt, tool ids unresolved.
**Change:** `graphify assistants --org NAME`: `GET /tool?limit=100` (paginate) →
`tools(id, name=function.name, type, is_transfer = type == "transferCall")`; then
`GET /assistant?limit=100` (paginate) → slim columns per data model; `system_prompt` =
first `model.messages[]` with `role == "system"` → `.content`, `prompt_sha256` of it;
`structured_schema = analysisPlan.structuredDataPlan.schema` (NULL if disabled). Do not
store the raw 49 KB. Skip write when `prompt_sha256` and `version` unchanged. `sync`
runs this first. `GET /squad` members flattened (probe org had none; keep the code path
small).
**Acceptance:** WHEN the assistant fixture is parsed THEN `system_prompt` SHALL start with `You are a service-desk`, `model="gpt-4.1"`, `transcriber_model="flux-general-multi"`, `tool_ids` SHALL have 3 entries, and `structured_schema.properties.call_intent.enum` SHALL contain `"transfer_request"`; WHEN the tools fixture is parsed THEN the `transferCall` tool SHALL have `is_transfer=1`.
**Verify:** `cargo test -q --test assistants` → pass; live: `graphify assistants --org rush` prints 100 names.
**Must not:** non-GET; store the raw assistant.
**Learned:** `sync` runs this first *inside `sync::run`*, not in the CLI — `tools.is_transfer`
is what lets the extractor recognise a transfer `endedReason` does not name, and a stale
tools table does not error, it silently under-counts transfers on every call written after
it. Wiring it in the CLI would have given that ordering to one subcommand instead of every
caller. Cost: every mock server in `tests/sync.rs` now has to answer `/tool`, `/assistant`
and `/squad`, and the request-count assertions there filter on `/call`. A disabled
`structuredDataPlan` still carries its old schema — store NULL, or the dashboard is
promised columns nothing fills. An assistant with no system prompt gets a NULL
`prompt_sha256`, never the hash of `""`, which would give every prompt-less assistant one
fingerprint. Staleness needs `version` **and** `prompt_sha256`: Vapi does not always bump
`latestVersion` for a prompt edit. Squad members carry either an `assistantId` (already in
`GET /assistant`) or a whole inline assistant; only inline ones with an `id` are storable.
`fetch_all_at` is the paginator for list endpoints with no `last` to stop them, so it stops
itself — short page, no usable `createdAt`, or a cursor that did not move; without that
last guard a page of untimestamped rows loops forever.

### S-11 — Secrets store: encrypted at rest, env override, never returned `[Rust]` ☑ (PR #11, 0837ef0)
**PR:** one. **Depends on:** S-5.
**Files:** `engine/src/secrets.rs`, `engine/tests/secrets.rs`.
**Today:** env vars only.
**Change:** `chacha20poly1305` with key from `GRAPHIFY_SECRET` (32 bytes, base64) else
`data/.secret` created with mode 0600. `set(org, name, value)`, `get(org, name) ->
Option<String>` (env `VAPI_API_KEY` / `ANTHROPIC_API_KEY` / `OPENAI_API_KEY` override),
`status(org) -> [{name, set, last4}]`. `Debug` impl for the secret type prints `***`.
**Acceptance:** WHEN a key is set THEN the DB file SHALL not contain its plaintext bytes, AND `status` SHALL show `set: true` with the last 4 chars only.
**Verify:** `cargo test -q --test secrets` → pass (test greps the DB file for the plaintext and asserts absent).
**Must not:** log values.
**Learned:** `get` returns `Option<Secret>`, not `Option<String>` — the spec asks for both
a `String` and a `Debug` that prints `***`, and only the wrapper can be both. `Secret`
prints `***` under `{}`, `{:?}`, `dbg!` and panics alike, so `expose` is the single word
to grep when asking whether a key can reach a log; `Secrets` prints `key: ***` for the
same reason. AEAD associated data is `org_id:name`, so a ciphertext lifted into another
row fails to decrypt instead of returning the wrong org's key. A variable set to
whitespace is **not** an override — an empty `VAPI_API_KEY=` in a compose file must not
mask a good stored key. `status` reports what `get` would return, so an env-only key reads
as set rather than leaving the settings screen claiming "not set" while sync works. The
key file is opened `create_new` **with** mode 0600, never created then chmodded: a key
must not exist readable even for an instant. A value under 8 characters gets no `last4` —
four characters of a short secret is most of it. Scope kept to the spec's Files line, so
`sync` and `assistants` still read the env directly; S-12 is the step that first gives an
org a stored key and is where they get wired, and the env winning means that change cannot
alter today's behaviour. Crates added are pure-Rust RustCrypto; `chacha20` and `rand_core`
each end up at two versions because `chacha20poly1305 0.10` pins the older ones.

### S-12 — HTTP API (axum): orgs, assistants, calls, stats, optional password `[Rust]` ☑ (PR #12, 9ff68d2)
**PR:** one. **Depends on:** S-9, S-10, S-11.
**Files:** `engine/src/server.rs`, `engine/src/queries.rs`, `engine/src/auth.rs`, `engine/tests/server.rs`.
**Today:** CLI only.
**Change:** `axum`. Routes: `GET /api/orgs`, `POST /api/orgs`, `GET /api/orgs/{id}/secrets`,
`PUT /api/orgs/{id}/secrets/{name}` (body `{value}`), `POST /api/orgs/{id}/test`
(one GET /assistant with that key → ok/err), `GET /api/assistants?org=`,
`GET /api/calls?…`, `GET /api/calls/{id}`, `GET /api/stats?…`, and — added in S-17 —
`GET|PUT /api/dashboard?org=` (body `{charts:[{id, on}]}`, which takes `org` and
nothing else). Shared filters: `org`,
`assistant_id` (repeatable), `since`, `until`, `window` (`1d|5h|7h|<n>h|<n>d`), `last`,
`ended_group`, `call_id`, `tool_failed`, `transferred`. `/api/stats` returns
`{by_ended_group, by_ended_reason, per_bucket:{calls, tool_failures, transfers,
cost, duration_avg, latency_p50, latency_p95}, tool_failures_by_name,
by_assistant, success_eval_counts, structured_fields, totals}`; bucket 1h ≤ 2d else 1d.
`GRAPHIFY_PASSWORD` set → `POST /api/login`, cookie session, all `/api/*` 401 without it.
Bind `127.0.0.1:3737` unless `GRAPHIFY_BIND` set.
**Acceptance:** WHEN 10 calls are seeded, 3 in `transfer-error`, THEN `/api/stats?window=1d` SHALL report `by_ended_group["transfer-error"] == 3`; WHEN `GRAPHIFY_PASSWORD` is set THEN `/api/stats` without a session SHALL return 401.
**Verify:** `cargo test -q --test server` → pass; `graphify serve` + `curl localhost:3737/api/stats?org=1`.
**Must not:** return secret values; bind 0.0.0.0 by default.
**Learned:** filters are parsed from the raw query string, not through serde:
`serde_urlencoded` cannot express a repeated key and `assistant_id` has to repeat, and
parsing by hand is what makes an **unknown key a 400** rather than a shrug — a typo'd
filter that silently answered with the whole org is a wrong chart nobody can spot. `org`
is an org **id**, matching the spec's own `?org=1`; `?org=` with no value means "no choice
made", which is what a browser sends from an unset select. NULL survives to the browser:
`sum()` over no priced call is NULL, so an empty bucket reports `cost: null` and
`calls: 0` — a count of none is a number, a cost of none is not — and `duration_avg`
divides by the calls that carried a duration. Buckets are filled across the whole span
including the empty ones, because a gap in a line chart has to be drawn as a gap, and the
axis runs from the requested `since` so two charts with the same `window` line up. Bucket
size follows the **span**, however it was asked for, so an explicit two-hour `since` is as
hourly as `window=2h`; `bucket_size` is returned so the axis needs no re-deriving. Bucket
percentiles are percentiles over per-call percentiles — the raw turns live in
`turn_latencies` and re-parsing them every refresh costs more than the precision is worth.
A NULL `ended_group` buckets as `unknown` (the call has not ended, which is what
`ended_reason::group(None)` already calls that); a NULL `success_eval` is dropped, because
"no evaluation ran" is not a verdict, and the same rule drops a structured key that came
back null. The connectivity test runs with **retries off** and reports a rejected key as
`{ok: false}` with a 200 — "your key does not work" is the answer that was asked for, not
a server error. `Db` sits behind a `std::sync::Mutex` because `Connection` is not `Sync`;
the one handler that waits on the network drops the lock first, and a poisoned lock is
recovered rather than propagated. Sessions live in memory only — a restart signs everyone
out, which beats a session table to leak — and passwords compare over SHA-256 digests so
the comparison cannot leak a length. This is also where S-11's deferred wiring landed:
`sync` and `assistants` read the org's key from the store, the environment still winning,
which means the DB is now opened before the key is looked for and a missing org is the
first thing that goes wrong. The plaintext still leaves the `Secret` wrapper at that
boundary because `sync::Opts.key` is a `String`; neither `Opts` derives `Debug`, so
nothing prints it. `engine/tests/cli.rs` needed a `GRAPHIFY_DB` temp path per test — two
CLI tests migrating the same new file is a race as well as a stray `data/` in the repo.
Only five crates are new to the lockfile (axum, axum-core, matchit, mime,
serde_path_to_error); everything else axum wants was already there via reqwest. The server
suite holds a **`tokio::sync::Mutex`**, not a `std` one, around every env-touching test:
the environment is read on the far side of an `await`, and clippy's `await_holding_lock`
is right that a `std` guard must not survive one.

### S-13 — `graphify serve` serves `ui/dist` and opens the browser `[Rust]` ☑ (PR #13, 1633c61)
**PR:** one. **Depends on:** S-12.
**Files:** `engine/src/server.rs`, `engine/build.rs`, `engine/Cargo.toml`.
**Today:** API only.
**Change:** `rust-embed` embeds `ui/dist` at build time when present (empty page with
"UI not built" otherwise). `serve --no-open` flag; default opens the browser with `open`.
**Acceptance:** WHEN `ui/dist/index.html` exists at build time THEN `GET /` SHALL return it; otherwise a 200 placeholder.
**Verify:** `cargo test -q --test serve`; manual curl.
**Must not:** call Vapi.
**Learned:** `rust-embed` was named here and not used: it costs fourteen new crates —
`mime_guess`, `walkdir`, `unicase`, a second copy of the whole sha2/digest tree — to do
what a recursive `read_dir` and `include_bytes!` do in thirty lines, and it cannot name a
folder that does not exist yet, which is the case this step is mostly about. `engine/build.rs`
walks `ui/dist` and writes an `include_bytes!` table into `OUT_DIR`; an absent folder is an
empty table, which `src/ui.rs` reads as "no UI was built". **The diff adds no dependencies at
all.** The paths in that table are absolute, because `include_bytes!` resolves against the
generated file and that file lives in `OUT_DIR`, which has no idea where `ui/dist` is.
`rerun-if-changed` points at a folder that usually is not there, so cargo re-runs the build
script every build until it appears — about a second, and exactly the moment the answer is
about to change. Once it exists, edits to embedded files are caught by rustc through
`include_bytes!` instead.
The placeholder is a **200, not a 404**: the API really is up, and a 404 on `/` reads like a
broken route rather than a UI that was never built. Assets sit **outside the password gate** —
the login form has to render before there is a session to render it with, and a bundle holds
nothing worth protecting. `/api` and `/api/...` are the one thing the fallback refuses to
answer with a page, because a typo'd endpoint returning HTML and a 200 is a bug that looks
like a working request; everything else falls through to the shell, including a missing
asset, since the fallback cannot tell a stale asset URL from a client route. Path traversal
is impossible by construction: nothing reads the filesystem at request time, so a path either
matches a key the compiler put in the table or matches nothing. Content types come from a
twelve-line match rather than a crate. `--no-open` rather than `--open`, because opening the
dashboard is what a laptop wants and the flag is for ssh and containers; the open fires after
the bind, best effort, so a box with no browser still serves. Tests cannot change what was
compiled, so `engine/tests/serve.rs` asserts against `ui::built()` and is meaningful in both
worlds — a checkout with no UI, and one with a dashboard in it.

### S-14 — UI scaffold + org switcher + filter bar + first chart ☑ (PR #14, 61b7300)
**PR:** one. **Depends on:** S-12.
**Files:** `ui/` (new), `.github/workflows/ci.yml` (enable ui job).
**Today:** no UI.
**Change:** `pnpm create vite ui --template react-ts`, add `recharts`. Load the `dataviz`
skill before chart code. Header: org switcher, assistant multi-select, window presets
1d / 5h / 7h, custom since/until, last N (250 / 500 / custom), call ID box. First chart:
stacked bars per bucket, one colour per ended group, raw reason on hover. "—" for NULL.
**Acceptance:** WHEN the window preset changes THEN the chart SHALL refetch `/api/stats` and re-render.
**Verify:** `cd ui && pnpm i && pnpm build` clean; screenshot in PR.
**Must not:** call Vapi from the browser; hold keys in the browser.
**Learned:** The counts do not come from `/api/stats`. It counts ended groups over the whole
selection — `by_ended_group` is one flat map and `per_bucket` carries no breakdown — so it
structurally cannot draw a stack. Fetching stats once per group with `&ended_group=` is up to
twelve requests, gives only selection-wide reasons, and is **wrong** under `last`: the newest
250 calls *of a group* is not that group's share of the newest 250 calls. `/api/calls` returns
the same selection row by row with each row's group and reason on it — one request, exact
under `last`, and the only way to put a bucket's own raw reasons in that bucket's tooltip.
`/api/stats` still supplies the axis (bucket size, every bucket including empty ones, cost per
bucket), so the acceptance holds and the two can never disagree. That is also why the filter
bar **always sends a `last`**: `/api/calls` is a page, and a page with no size is a page of
200 — a cap the reader never asked for and would never see. With one named, the chart can say
when the cap is what ended the selection.
Eleven ended groups, eight hues. `transport`, `start-error` and `other` fold into a grey
residual bucket rather than take a generated ninth colour no colourblind reader could tell
from the eight; grey is chart chrome, not a ninth hue. The fold is fixed, never data-driven,
so a filter that changes which groups are on screen never repaints the ones that stay, and
nothing is hidden by it — the residual is named in the legend, counted in the table, and
hovering it lists the reasons it covers. The hue order came out of running the `dataviz`
palette validator over candidate orderings and keeping one that clears every adjacent-pair
gate in both modes (light CVD ΔE 9.1 / normal 19.6; dark 8.4 / 19.3). Three light-mode hues
sit under 3:1 against the surface; the table view under the chart is the required relief, so
it is not optional decoration. Green went on `customer` on purpose — it is the one hue read as
a verdict, and the normal ending is the only place that verdict is true.
Marks: a 2px surface gap taken off each segment's **own top** so it separates from the one
above; a 4px cap on the topmost segment only, square at the baseline; bars capped at 24px with
the band's leftover left as air; solid hairline gridlines. Interior stacked segments get no
direct labels — they cannot fit them — so the legend, axis, tooltip and table carry the
values. On refetch the previous render holds at reduced opacity, and "stale" is derived by
tagging the chart with the query that produced it rather than kept in a second state.
CI: `pnpm/action-setup` reads `packageManager` from a `package.json`, and this repo has none
at the root, so the job passes `package_json_file: ui/package.json`. The old existence gate is
gone. And `ui/dist` existing at last ran `engine/tests/serve.rs`'s `ui::built() == true` branch
for the first time, against a real Vite build rather than an empty table.
Not done: the chart's hover has no keyboard equivalent — recharts bars are not focusable. The
table view is the reachable twin, and carries every value the tooltip does.

### S-15 — Chart pack A: tools, transfers, latency, cost, duration, per-assistant ☑ (PR #15, 54da7c2)
**PR:** one. **Depends on:** S-14.
**Files:** `ui/src/charts/*.tsx`.
**Today:** one chart.
**Change:** Tool failures by tool name (bar) and per bucket (line); transfers per bucket;
turn latency p50/p95 per bucket with model / voice / transcriber / endpointing averages as a stacked breakdown; cost per bucket with stt/llm/tts/vapi/analysis stack; tokens per call; duration avg;
calls per assistant. All from `/api/stats`.
**Acceptance:** WHEN stats contain `tool_failures_by_name` with 2 tools THEN the tools chart SHALL show 2 bars with those names.
**Verify:** `pnpm build` clean; screenshot.
**Must not:** invent a value for a NULL series.
**Learned:** The engine had the columns and was not aggregating them. `calls` already stored
`cost_stt`…`cost_analysis`, the three token counts and the four `lat_*_avg_ms` components, but
`Totals` carried none of them, so three of the charts this step names could not be drawn from
`/api/stats` at all. `Totals` now carries all fourteen plus `latency_avg`. The step's file list
said `ui/src/charts/*.tsx`; the data it asks for was not there yet.
Averages go through a `Mean` that counts only the calls that carried the number. Averaging a
missing latency in as a zero would drag every component towards a figure nothing measured —
and it would read **lowest** for exactly the calls that went wrong. `by_assistant` is built
from a `GROUP BY`, which yields no percentiles and none of the new breakdowns, so those stay
NULL there with a comment saying so: a chart that starts reading one will show that nothing
measured it, not that it measured nothing.
Six of the seven charts are one component. `Bucketed` is a `ComposedChart` where bars stack
and lines overlay, which covers a pure stack (cost), a pure line (tool failures) and the
latency chart, which is both — the four components add up to the average turn and the p50/p95
are lines over them, in the same milliseconds. One axis throughout. Lines are `type="linear"`,
never `monotone`: a spline between two buckets passes through values nothing measured.
The 2px surface ring goes on a line's dots **only when the chart also has bars**. A p50 drawn
straight onto a stacked fill of nearly its own value disappears into it; on a chart that is
nothing but the line, the same ring chops the stroke into dashes at every bucket.
Palette: the S-14 order with green removed, as `--s-1`…`--s-7`, so a cost slice or a latency
component never wears the one hue read as a verdict — green stays reserved for `customer`.
Dropping the first colour of a validated ordering creates no new adjacent pair; re-validated
anyway (light CVD ΔE 9.1 / normal 19.6, dark 8.4 / 19.3). Each chart maps its own members onto
slots in a fixed order of its own, so an empty slice never repaints the others. `Ranked` has no
colour encoding at all — length is the whole answer, and colouring by rank would repaint the
chart whenever a filter changed the order.
`Ranked` folds past ten names into a grey `other` row that is counted, labelled and says how
many names it covers. A recharts `<Cell>` composes with a custom `shape`, so the fold can wear
its own fill — verified with a fourteen-tool database: 11 bars, the last `var(--g-other)`.
A chart whose measures are all empty says so in words rather than drawing a floor, and the
message is per chart where the reason is specific: a selection can have a cost and no
breakdown of it, and "Vapi reported no cost breakdown for these calls" is a different fact
from "this cost nothing".
`.pack` uses `align-items: start`. Stretching each card to match its neighbours put a field of
empty surface under the short ones, which reads as a chart that failed to draw.
Not done: recharts marks are still not focusable, so the pack inherits S-14's missing keyboard
equivalent for hover. Every chart's table twin carries the same numbers and is reachable.

### S-16 — Chart pack B: Vapi analysis fields ☑ (PR #16, 22396d5)
**PR:** one. **Depends on:** S-15.
**Files:** `ui/src/charts/analysis.tsx`, `engine/src/queries.rs` (structured key counts).
**Today:** successEvaluation and structuredData stored, not shown.
**Change:** successEvaluation counts (pie or bar), and for each `structured_keys` entry
whose values are strings/booleans, a small count chart; numeric keys get avg per bucket.
**Acceptance:** WHEN 5 calls have `structured.intent` values THEN a chart titled `intent` SHALL show their counts.
**Verify:** `pnpm build`; screenshot on seeded data.
**Must not:** spend any model tokens.
**Learned:** `structured_keys` counted calls per key and stopped there, which is enough to
decide a key is worth offering and not enough to draw anything. It was **replaced** by
`structured_fields`: one entry per key, carrying the classification and the one chart that
key can honestly hold. Two fields saying the same thing would have been worse than one
changed field, and nothing consumed the old one yet.
**The engine classifies, the UI draws.** A key is `number` only when *every* value it
carried was one, `text` when they were all scalars, `other` when any was an object or a
list. Classification is over the whole selection, never per value: one string among the
numbers and an average would cover only some of the calls, which is not the average of
anything — so a mixed key is counted instead, which is still true. An `other` key is still
reported, with its call count and words saying its values are not counts or numbers;
dropping it would tell the user the data is not there when it is.
**The tail is folded in the engine, at exactly what the chart shows.** `VALUES_SHOWN = 10`
matches `Ranked`'s `TOP`, so the ten commonest plus one summed remainder arrive as eleven
rows and `Ranked`'s own fold (`length <= TOP + 1`) leaves them alone — no double fold. The
remainder has to be summed here: a chart folding its own tail could only ever sum the
values it was sent, so a key with 200 cities would draw an "other" bar that is wrong. Live:
17 cities → 10 bars + `other (7 more) = 14`, and 22 + 14 = the 36 calls in the selection.
**A numeric key rides the page's axis, not one of its own.** The structured pass runs
*after* `per_bucket` is built and walks its bucket stamps, so alignment is structural
rather than a rule someone has to keep. Buckets no call carried the key in stay NULL — a
gap in the line and a "—" in the table, never a zero. A call with no `created_at` counts
towards the key but sits in no bucket, which is the same rule the time axis already uses.
**`Bucketed` took one new field name, not a generic.** A structured key has no compile-time
name, so its series arrives under `avg` and `Field` gained that one member. Making the
component generic over its field name would have bought nothing and cost the guarantee that
a chart and its table read the same field.
**Every chart here wears slot one.** They are one series each on a card that names them, so
numbering them by list position would mean a key appearing or disappearing repainted its
neighbours — colour following order, the one thing it must never do. `successEvaluation`
gets no colour verdict either: the rubric is the assistant's, so "true", "8" or a sentence
all arrive as strings and painting a guess at which is good would be the dashboard
inventing an opinion. `.pack` moved from `auto-fit` to `auto-fill` so a pack with one card
in it keeps a card's width instead of stretching across the page.
**Not done:** the same keyboard gap as S-14 and S-15 — recharts marks are not focusable, so
hover has no keyboard equivalent and the table twin is the reachable relief.

### S-17 — Chart toggles + saved dashboard layout ☑ (PR #17, a67e762)
**PR:** one. **Depends on:** S-16.
**Files:** `ui/src/Dashboard.tsx`, `engine/src/server.rs` (`GET/PUT /api/dashboard?org=`).
**Today:** all charts always on.
**Change:** "Charts" menu: enable/disable each, drag order; saved to `dashboard` per org.
**Acceptance:** WHEN a chart is disabled and the page reloads THEN it SHALL stay hidden.
**Verify:** `cargo test -q --test dashboard`; `pnpm build`; manual reload.
**Must not:** lose the config on sync.
**Learned:** every card is now one `Entry` — `{id, title, wide?, node}` — and `Pack` and
`Analysis` return lists of them rather than packs of their own. `Dashboard.tsx` draws the
one pack, and is the only file that knows which charts exist. `card(id, title, node)` in
`ui/src/charts/entry.ts` writes each title once, so the menu and the card's heading cannot
come to disagree.

The layout is a preference and nothing else: it names ids and says nothing about what they
draw. That is what lets the two kinds of chart coexist — the fixed ones, always there, and
the structured keys, which exist only while a call in the selection carries them. Two rules
follow, and they are the whole file. **An id the layout has never seen is new, and is
drawn**: a chart added by an upgrade, or a key that arrived with the last sync. Hiding it
would be the dashboard deciding for the reader that a number they have never seen is not
worth seeing. **An id with no chart behind it is remembered anyway**: it shows in the menu
marked "not in this range", is not drawn, and is still settable — narrowing a filter must
not quietly delete a preference. Nothing is written until the reader actually changes
something, so a fresh org's layout stays empty and empty means "draw everything".

The engine checks the layout's shape, never its contents: it cannot know a structured key's
name at compile time, so there is no closed set of ids to check against. It refuses a blank
or over-long id, more than `MAX_CHARTS` (200) of them, and — the one worth refusing outright
— the same id twice, because the dashboard keys its charts by id and two rows claiming one
leave the order of the page undefined. A stored layout that will not parse comes back as the
default rather than a 500: a preference that cannot be honoured must not take every chart
down with it. `?org=` is read by hand rather than through `Filters` — a layout belongs to an
org, not to a selection, and accepting `?window=7h` would say it could differ per range.

Ids are namespaced: a structured key is `structured:<key>`, so a schema with a key called
`cost` in it can never be mistaken for the cost chart.

Dragging is a pointer gesture and nothing else, so every row also carries a pair of real ↑/↓
buttons. Both paths were verified live; the drag by dispatching the drag events the handlers
are wired to, because the browser's own gesture does not fire them under a synthetic mouse.

The must-not is pinned where it would actually break: `a_sync_does_not_lose_the_layout`
writes a layout through the API, then upserts and purges through a second connection the way
a sync does, and reads it back unchanged. The `dashboard` table has been in `0001_init.sql`
since the start, so this step needed no migration.

`.pack > .wide` gives the ended-group chart the full width wherever the reader puts it.

**Not done:** the menu closes only by its own button — no click-outside, no Escape; it is a
disclosure panel above the charts, not a modal. Recharts marks are still not focusable, the
same gap as S-14/S-15/S-16, with the table twin as the reachable relief.

### S-18 — Call table + call drawer ☑ (PR #18, c03837b)
**PR:** one. **Depends on:** S-14.
**Files:** `ui/src/CallTable.tsx`, `ui/src/CallDrawer.tsx`.
**Today:** charts only.
**Change:** Table: created, assistant, duration, ended reason (group colour), tools /
failed, transferred, cost. Row click → drawer with transcript by speaker, tool calls
(name, time, failed, result excerpt), summary, successEvaluation, recording link.
**Acceptance:** WHEN a row with `tool_failures=1` is clicked THEN the drawer SHALL show exactly one tool call marked failed.
**Verify:** `pnpm build`; manual on live data.
**Must not:** embed audio.

**Learned:** every chart on the page was a summary of calls the reader could not see; this
is the calls themselves.

One selection, loaded once. `series.ts` already fetched `/api/calls` to bucket the ended
groups, so `Chart` carries `rows` instead of a count of them and the table reads those.
Two requests for one selection is two chances for the charts and the table to describe
different calls.

The drawer is a `<dialog>` opened with `showModal()`. Escape, the focus trap and the inert
page behind it are all things the browser already implements correctly, and none of them
was worth reimplementing. A backdrop click is tested as a point outside the panel's box,
not as `e.target === dialog`: the backdrop and the panel's own padding report the same
target, so the usual target comparison closes the drawer when the reader clicks its
margin. Both were verified.

The transcript arrives as one string of `Speaker: line` rows. A line whose head is a known
speaker starts a turn and **anything else continues the previous one**, so a colon inside a
sentence never invents a speaker and no line is ever dropped.

A failed tool call is marked twice over — the word `failed` beside its name and a rule down
its edge — never by colour alone. Same rule in the table: the ended-group swatch carries the
colour, the reason carries the words, and text never wears a data hue.

The clickable thing in a row is a real `<button>` carrying the start time, so a keyboard
reaches it while a pointer can hit anywhere along the row.

`showModal()` throws on an already-open dialog and an effect runs twice under StrictMode, so
the open state is checked rather than assumed. The drawer is keyed by call id upstream, so a
second call is a second drawer — the same remount trick S-17 used to keep `setState` out of
an effect.

The must-not held end to end: `audio elements in drawer: 0`, and the recording is an
external link under a line saying graphify stores the link and never the audio.

**Not done:** columns do not sort and the table is not paged — it draws the selection the
filter bar asked for, and `last` is what bounds it. Recharts marks are still not focusable,
unchanged from S-14/S-15/S-16/S-17.

### S-19 — Settings page: "+" add org and keys, test connection ☑ (PR #19, 318a449)
**PR:** one. **Depends on:** S-12, S-14.
**Files:** `ui/src/Settings.tsx`.
**Today:** keys only via env / CLI.
**Change:** Orgs list; "+" → name + Vapi key → `POST /api/orgs` + `PUT secrets/vapi` →
`POST test`. Anthropic / OpenAI keys (global, `org_id NULL`). Shows `set · ••••last4`
only. `keep_days` (≤14) and `max_calls` editable.
**Acceptance:** WHEN a Vapi key is saved THEN the page SHALL show `set` with its last 4 chars and never the full key in any response or DOM.
**Verify:** `pnpm build`; devtools network tab shows no key in any GET.
**Must not:** keep the key in React state after submit.

**Learned:** the step was written as one UI file, and two of the four things it promised
had no engine behind them. The screen was built against what the engine could do plus
what it had to grow, not against what the Files line guessed.

*The key never comes back.* A key goes up and a `Status` comes back — name, flag, four
characters — so there is no response on this page whose *shape* could carry a value. The
field is uncontrolled and is cleared **before** the request leaves, not after it returns,
so the value is in one local variable for the length of one `await` and in neither React
state nor the DOM afterwards. A failed save costs a retype; that is the cheaper half.

*Global secrets, and the two NULL traps.* The model keys are billed to one account and
spent on every org's calls, so they belong to the install: `org_id NULL`, behind
`GET /api/secrets` and `PUT /api/secrets/{name}`. SQLite counts NULLs in a `PRIMARY KEY`
as **distinct**, so `PRIMARY KEY (org_id, name)` does not constrain those rows at all —
`0002_global_secrets.sql` adds `CREATE UNIQUE INDEX … ON secrets (name) WHERE org_id IS
NULL`, without which replacing a global key leaves its predecessor behind and `get` may
return either. And the lookup is `org_id IS ?1`: `= NULL` is NULL, so the query could
never find the row the same code had just written. The AAD keeps spelling an org's
binding exactly as before (`{id}:{name}`, and `global:{name}` for the new scope), so
every key already in a store keeps decrypting.

*Each name has one scope.* `ORG_NAMES` and `GLOBAL_NAMES` replaced the single `NAMES`
list; `status` reports the names of the scope it was asked about, and a name put at the
wrong scope is a 400 rather than a row nothing will look for.

*Retention.* `PUT /api/orgs/{id}` writes both `keep_days` and `max_calls` every time —
both are nullable, so a request carrying one could not tell "leave it" from "clear it".
D-5 is a cap: above 14 is refused by the field's own `max` before anything is sent, and
by the engine again if it were.

Verified in Chrome against a live server on a fresh database: `stored reads: "set ·
••••1234"`, `key in DOM: false`, `password input values: ["","",""]`, `responses that
carried a key: 0` over eight API responses, `console errors: []`. The plaintext keys are
absent from the database file.

**Not done:** no delete and no rename — a name is what an org is known by everywhere
else. The "+" flow leaves an org created even when its key fails the test, which is
right, but there is no second chance at the key inside that form.

### S-20 — Brain scaffold with BAML clients and cost table ☑ (PR #20, c3f74ae; PR #21, 5a197c3)
**PR:** one. **Depends on:** S-2.
**Files:** `brain/baml_src/clients.baml`, `brain/baml_src/generators.baml`,
`brain/src/graphify_brain/cost.py`, `brain/src/graphify_brain/db.py`, `brain/tests/test_cost.py`.
**Today:** empty Python package.
**Change:** Load the `claude-api` skill for current model ids and prices. Clients:
`Opus`, `Sonnet`, `GPT` with keys from env (engine passes them as env when spawning).
`cost.estimate(tokens_in, tokens_out, model) -> usd`. `db.py` opens the same SQLite
read-only for calls, read-write for `jobs`/`patterns`. `baml-cli generate` in `uv run`.
**Acceptance:** WHEN `estimate(100_000, 2_000, "sonnet")` runs THEN it SHALL return a positive USD matching the price table in the file.
**Verify:** `cd brain && uv run baml-cli generate && uv run pytest -q` → pass.
**Must not:** make a network call in tests.
**Learned:** the `claude-api` skill's price table is cached and was four months stale,
so the prices were read from the vendors' own pages instead and the module records the
day it read them (`PRICES_CHECKED`) and the URLs — the one failure mode no test can
catch. Clients are `Opus` → `claude-opus-5` ($5/$25 per MTok), `Sonnet` →
`claude-sonnet-5` ($2/$10), `GPT` → `gpt-5.6-terra` ($2/$12).

`clients.baml` and the price table are two files holding one fact, so `test_cost.py`
reads the BAML file and fails if a model it names is unpriced. Proved by repointing `GPT`
at `gpt-5.6-luna`: `Extra items in the right set: 'gpt-5.6-terra'`.

The estimate is deliberately the **ceiling** — every input token at the base rate, prompt
caching ignored — so a real call comes in under the approved number and never over it. A
cap built on an under-estimate is not a cap. An unpriced model raises rather than costing
zero, for the same reason a missing value renders "—" and not 0.

`estimate` keys on the *client name* (`"sonnet"`), because a job records which client it
ran on, not which model id that client was pointed at; the model id resolves too, since
`patterns.model` may hold either.

`baml_client/` is gitignored, so nothing under `src/` may import it and CI never
generated it — a syntax error in `baml_src/` would have shipped green. CI's brain job
gained `uv run baml-cli generate`; a malformed client file exits 4.

`db.py` uses `mode=ro` / `mode=rw`, never `rwc`: read-only is enforced by SQLite rather
than by convention, and a wrong `--db` path is an error at the point it is passed instead
of an empty database whose every later query fails with "no such table". `busy_timeout`
is set because the engine leaves SQLite in rollback-journal mode, where a `sync` writing
while a job reads is a normal collision.

**Beyond the file list:** `tests/test_db.py` (the module guaranteeing the brain cannot
edit a client's call history needs a test that tries) and the CI step above.

**Follow-up (PR #21, 5a197c3):** prices cannot be auto-updated — neither provider
publishes rates through an API. `GET /v1/models` returns ids, capabilities, context
windows and a release date, and no price at either. So `graphify-brain models` prints the
table and its age, and `--check` reads both providers' model lists with the key already in
the environment (no model call, no cost) to report a **retired** configured model (exit 1,
it breaks the brain) and any model released **after** the one a client points at (exit 0 —
news, not a failure). A provider with no key is named, never counted as a pass.
`STALE_AFTER_DAYS = 90` warns and never fails: a build that breaks on a calendar date with
no change to the code teaches everyone to skip the check. `Price` gained `provider`, which
let the drift guard tighten from loose `provider`/`model` lines to whole `client<llm> {}`
blocks matched against client name, provider and model id together.

**Not done:** no `Haiku` client — D-8's "cheap model confirms" will need one, and the step
named three. Cache-read and batch rates are not priced; the ceiling covers the caps but
over-states a cached run. `models --check` is not a CI step: it needs keys and CI holds
none. Nothing imports `baml_client` yet: the first function arrives in S-22.

### S-21 — Rule engine + `graphify apply` + `graphify rule-check` `[Rust]` ☑ (PR #22, b06003c)
**PR:** one. **Depends on:** S-8.
**Files:** `engine/src/rules.rs`, `engine/src/cli.rs`, `engine/tests/rules.rs`.
**Today:** nothing.
**Change:** `Rule` struct = the DSL; `validate` rejects unknown keys and bad regex with
the pattern name; `matches(&Rule, &CallRow, &[ToolCall]) -> bool`. `apply` re-runs all
`mode=free` patterns over all calls into `pattern_matches(source='rule')`. `rule-check
--rule FILE --calls FILE` prints matched ids (brain uses it for agreement).
**Acceptance:** WHEN rule `{"any_phrases":["real human"],"speaker":"user"}` runs on a call where only the bot says it THEN `matches` SHALL be false; prove by removing the speaker filter → exactly that test fails.
**Verify:** `cargo test -q --test rules` → pass.
**Must not:** eval anything; import the brain.

**Learned:** the DSL needed three decisions the spec left open, and each one is a way a
count can be quietly wrong. **A list means "any of these"** everywhere, which makes
`tool_not_called` the plain negation of `tool_called` instead of a second rule to learn.
**Regexes compile case-insensitively** (`RegexBuilder::case_insensitive`, `(?-i)` to opt
out): a transcript is speech recognition output, and a rule written in lower case missing
a capitalised sentence would look like a rule that is merely too narrow. **NULL stays
unknown** — a call with no transcript answers no question about words, and a `transferred`
nobody recorded matches neither `true` nor `false`, the same rule as the dashboard's `—`
and never `0`.

`validate` takes the JSON and the pattern name and returns a `Checked`: parse, speaker
word, empty phrase, and every regex compiled once. The name opens every message, because
the caller that hits these is `apply`, running patterns it did not write. An empty phrase
is refused outright — it is a substring of every line, so it matches the whole org while
looking selective. `deny_unknown_fields` on `Rule` **and** on the `--calls` file: both are
contracts with the brain, and a `transcripts` where `transcript` was meant would answer
every question with "no".

The turn parser is `ui/src/CallDrawer.tsx` transliterated, deliberately word for word —
same six speaker words, same "anything else continues the previous turn". The drawer a
reader checks a match against and the rule that produced it have to agree on who said
what. `system` is a real speaker that is neither `user` nor `bot`, so a rule about the
user passes over the system line rather than guessing.

Signature deviates from what this step wrote down: `matches(&Checked, &Subject)`, not
`matches(&Rule, &CallRow, &[ToolCall])`. `Checked` exists so a broken rule fails once at
load rather than returning a quiet `false` on every call in the org, and so `apply`
compiles each regex once instead of once per call; `Subject` carries its own tool calls
because the `--calls` file does, and a second parallel type bought nothing. `Subject` is
also six columns, not a `calls` row: a rule has no business seeing costs or the slim blob,
and `apply` should not read them off disk to find that out. Calls are loaded once per org,
not once per pattern — the transcript column is the biggest thing in that query.

`apply` is free-mode only, by definition: those are the patterns a rule alone decides.
Hybrid and full have a model in the loop and a daily cap on it, and re-running one is
spending money. It replaces its own `source='rule'` rows and never touches `source='llm'`,
which was paid for once. A pattern with no rule or no org is skipped — a row someone is
halfway through creating is not a mistake — while a pattern whose rule is broken is an
error naming it.

`rule-check` reads two files and no database, which is what makes it usable by the brain
in S-24: the brain writes the calls it labelled, the engine says which ones the rule
agrees with, and the engine stays the only thing with an opinion about what a rule means.

Acceptance proved by breaking it: removing the speaker filter from `text_hit` fails the
acceptance test and two others, and restoring it returns 31 green. `regex` is the one new
dependency; it has no backreferences and no backtracking, so a rule a model wrote cannot
be made to run for ever, and a 1 MB `size_limit` caps what one can compile to.

**Not done:** phrases and regexes see one turn at a time, so neither can span a speaker
change. `apply` has no `--org` and re-runs everything, which is right at a few thousand
calls and will not be at a million. Nothing calls `apply` on a schedule or after a sync —
it is a command a person runs. The UI cannot see a pattern or its matches yet; the
`patterns` rows tested here were written by hand, because nothing creates one until S-24.

### S-22 — BAML `PlanPattern` + `ClarifyPattern` ☑ (PR #23, 825de65)
**PR:** one. **Depends on:** S-20.
**Files:** `brain/baml_src/plan.baml`, `brain/src/graphify_brain/plan.py`, `brain/tests/test_plan.py`.
**Today:** nothing.
**Change:** Inputs per Brain functions table. Output class `Plan { rows: Row[] {if_, then},
questions: string[], confidence: float, expressible: bool, reason: string }`. CLI
`graphify-brain plan` / `clarify` (stdin JSON → stdout JSON). Tests mock the BAML client.
**Acceptance:** WHEN a mocked model returns confidence 0.7 with 2 questions THEN the CLI SHALL output them unchanged and exit 0.
**Verify:** `uv run pytest -q tests/test_plan.py`.
**Must not:** call a model in tests.

**Learned:** **neither function grades its own answer.** A plan at 0.7 confidence with two
questions is printed as it stands and exits 0 — that is the acceptance test, and a brain
that withheld it would leave the analyst nothing to answer. The gate that will not spend
below 0.95 lives in the wizard, where the person spending can see it.

**Two deviations from the register's input table**, both because the model would otherwise
be grading an answer it cannot check. `ClarifyPattern` is given the **criterion**: a `Plan`
holds rows, questions and a reason, and none of those is the sentence an answer has to be
judged against. It is also given the **DSL**: an answer can add a row the DSL cannot
express, and `expressible` is the flag the wizard opens its spend button on, so a clarify
that could not see the DSL could only carry the old flag forward.

**The DSL description is a constant in `plan.py`, not an input.** There is one rule DSL and
`engine/src/rules.rs` decides what it means; a description somebody typed into a request
would promise conditions the engine cannot check. It is passed as a function argument
rather than baked into the prompt so a test can assert the model was shown it — and that
test earns its place: deleting `{{ dsl }}` from the prompt fails it while `baml-cli
generate` stays green. The description ends by naming what the DSL *cannot* do (turns,
silence, tone, comparing calls), because `expressible` means nothing unless the model has
been told where the edge is.

**`if_` the whole way through** — BAML class, JSON, engine, UI. `if` is a Python keyword,
so one hop would have to rename it, and a field with two names is a field somebody reads
under the wrong one. `_envelope` refuses an unknown key for the S-21 reason: a `criteria`
for `criterion` would reach the model as no criterion at all and it would invent one.

**Every model call goes through `plan.client()`, the one seam.** Tests that expect a call
install a `Recorder`; tests that expect none install `Never`, which raises on any attribute
access. `Never` caught two real bugs — `client().PlanPattern(...)` resolves the function
before evaluating its arguments, so validation now happens on its own lines first. Both
prompts are also rendered with no key and no network (`b.request.*` builds the request
without sending it), which is the only way to catch a template that no longer carries the
DSL.

**The generated client moved to `brain/src/baml_client/`** — the one directory the editable
install puts on `sys.path`. In `brain/` it was importable only from a process whose working
directory happened to be `brain/`, and S-25 spawns this program from wherever the engine
was started. Still gitignored, still generated in CI before pytest. `plan.py` imports it
inside the function, so `graphify-brain version` runs on a fresh checkout.

**Not done:** **neither call is metered** — `plan` and `clarify` spend real money per
message in the wizard's chat, no cost is reported, and no daily cap counts them; the
estimate/GO handshake arrives in S-23 for labelling, where the spend is large, and these
two are a few cents each with the send button as the explicit go. Extra keys *inside* a
submitted `plan` object are ignored rather than refused (pydantic's default; the envelope
around it does refuse them). `--db` is opened and closed by both commands but no row is
read — it is checked so a wrong path fails at the first step of the wizard instead of
after the labelling is paid for. No `Haiku` client yet.

### S-23 — BAML `LabelBatch` with batched loop + cost gate ☑ (PR #24, c840feb)
**PR:** one. **Depends on:** S-22.
**Files:** `brain/baml_src/label.baml`, `brain/src/graphify_brain/label.py`, `brain/tests/test_label.py`.
**Today:** nothing.
**Change:** `label` CLI: input `{criterion, plan, call_ids, model, batch_size=20,
max_usd}`; estimates first (`ESTIMATE {usd}` on stdout then waits for `GO` on stdin unless
`--yes`); loops batches with concurrency 3, `PROGRESS n/m` on stderr; writes
`pattern_labels`; stops if running cost > `max_usd`. Output: labels + total cost.
**Acceptance:** WHEN 45 calls are given with batch 20 THEN exactly 3 model calls SHALL be made; WHEN stdin never says GO THEN zero model calls.
**Verify:** `uv run pytest -q tests/test_label.py` (mocked client counts calls).
**Must not:** exceed `max_usd`.

**Learned:** most of this step is not about labelling. It is four rules standing between a
criterion and a bill, and each one is a test. **The price is shown first** — `ESTIMATE
{usd}` on stdout before anything is read, and `--yes` skips the wait, not the showing.
**Nothing is spent without being told to** — `GO`, exactly, on its own line; EOF, silence,
`y` and `yes` are all a no, and the output says `"stopped": "declined"` with every id in
`not_reached`. Exit 0: a person declining to spend is not a failure. **The cap is checked
before each batch, never after**, because checking afterwards is finding out that the cap
was passed. `max_usd` is required and has no default — a cap a caller can leave out is a
cap that gets left out. **What is paid for is kept**: labels are written to
`pattern_labels` after every wave and after a wave that failed, using `as_completed`
rather than `map` so one batch falling over does not throw away the two beside it that
arrived and were charged for.

**The output half of the estimate is a bound, not a guess.** BAML sends `max_tokens` with
every call, so a batch cannot return more than that however much it wants to;
`MAX_OUTPUT_TOKENS` is that number and a test reads it back out of a rendered request, so
a change in BAML's default fails a test instead of quietly turning the cap into an
approximation. Input is priced at three characters per token against speech nearer four —
erring high, but an estimate and not a bound. The consequence is real and worth knowing
before S-26 draws it on a button: for short calls the estimate is dominated by the output
ceiling and reads several times what the run actually costs. Two calls estimate at
$0.0428 and cost a fraction of a cent. The true figure comes back in `usd`.

**Two deviations from the register's input table**, both so that the labels mean
something. `pattern_id` is **optional**: in the wizard there is no pattern at labelling
time — S-24 writes the `patterns` row out of these very labels — so a run without one
returns its labels and stores nothing, and S-28's daily runs pass an id. And each
transcript is introduced by **a line of what the system recorded** — duration, ended
reason and group, transfer, tools run and tools failed. A plan row can be about something
nobody says out loud ("calls where the booking tool failed", "calls under thirty
seconds"), and those are exactly the calls S-24 measures its rule against. Every unknown
is a dash, the prompt says a dash is not a zero, and `tool_calls = 0` reads as "none"
where `NULL` reads as "—" — the count column, not the emptiness of the list, is what
separates "no tool ran" from "nobody recorded whether one did".

**The model answers by position, never by call id.** Twenty UUIDs copied back is tokens
paid for nothing and one transposed character silently attaches a label to the wrong call.
A number returned twice labels the call once (`pop`, not a lookup); a number that was not
in the batch is dropped. Every call asked about lands in exactly one of four lists, each
with one cause: `labels`, `no_transcript`, `no_label`, `not_reached`. A call id that is
not in the database is **refused**, not skipped — S-24 divides by the number of labels,
and labelling forty-four of the forty-five calls somebody asked about makes that figure
quietly wrong about which calls it describes.

`plan._envelope` and `plan._text` became `plan.envelope` and `plan.required_text`:
`label.py` needs the same refusal of the same misspelled key, worded the same way, and a
second copy is a second place for the wording to drift.

**Not done:** the estimate is a ceiling and reads high, above. Cache-read and batch rates
are still unpriced, so a run that hits the prompt cache is charged at the base rate it was
never billed. A batch that fails after its wave-mates have been charged loses nothing
already written but the run then dies — there is no resume, so a re-run pays for the
batches it already bought. `PROGRESS` counts batches attempted, so the last line before a
failure overstates by one. Nothing is written to `jobs`; that is the engine's, in S-25.
`plan` and `clarify` are still unmetered (S-22).

### S-24 — BAML `SynthesizeRule` + `RefineRule` + agreement via `rule-check` ☑ (PR #25, 6b8ad87)
**PR:** one. **Depends on:** S-23, S-21.
**Files:** `brain/baml_src/rule.baml`, `brain/src/graphify_brain/synth.py`, `brain/tests/test_synth.py`.
**Today:** labels only.
**Change:** `synthesize` CLI: labels+evidence → rule + chart suggestion; runs
`graphify rule-check` on the sample; `agreement` = matches == labels fraction; if < 0.85
one `RefineRule` call with the disagreements; stores `patterns` row. Output: rule,
agreement, chart.
**Acceptance:** WHEN labels have 40 matches and the rule matches 38 of those plus 2 others THEN agreement SHALL be reported as 0.984 (246/250).
**Verify:** `uv run pytest -q tests/test_synth.py` with a fake `rule-check` on PATH.
**Must not:** execute anything returned by the model.

**Learned:** **nothing the model returns is executed, and that is a shape rather than a
promise.** The rule reaches the engine as a *file named by path* in an argument list with
no shell anywhere near it, `engine/src/rules.rs` is the only thing that ever reads one,
and its regexes are compiled by the `regex` crate — never by Python. A test hands the
synthesiser `'; rm -rf / #`, `$(whoami)` and `(a+)+$` and asserts none of it reaches an
argv. Round-tripped by hand against `target/debug/graphify`: the hostile rule matched
nothing and did nothing.

**The engine is the only thing that says what a rule means.** `agreement` is counted from
the ids `graphify rule-check` printed, never from a Python reimplementation of the DSL —
one that drifted would report a number about a rule nobody runs. A rule the engine refuses
comes back in the engine's own words, with the temp path scrubbed out because the file is
gone by the time anyone reads the message.

**Agreement is over the whole sample, not over the matches.** Two calls both sides said no
to are two calls they agree about — which is why the register's example is 246/250 and not
38/40. Reported next to `agreed`, `of`, `matched_by_rule` and `matched_by_model`, because a
rule can score 0.9 by matching nothing at all when only a tenth of the sample matched.

**The refinement has to earn its place.** Under 0.85, one `RefineRule` call gets at most
thirty disagreements — all of them would make the second call bigger than the first for a
rule that is badly wrong, which is exactly where the tokens buy least — and the rule it
returns is scored the same way and **kept only if it agrees on more calls**. The model is
not trusted to have improved anything; there is a number that says whether it did. One
deviation: `RefineRule` returns a `Refinement` (rule *and* reason) rather than a bare rule,
because the synthesis reason describes the draft the refinement replaced, and printing it
beside the new rule explains something nobody is running. Its criterion, plan and DSL
inputs are there for the S-22 and S-23 reason: without them it is fixing a rule against
nothing and will invent a key the DSL does not have.

**The `patterns` row is stored in `free` mode** — the whole point of having got here — and
S-23's labels are attached to it with `rule_match` filled in from the same `rule-check`
that produced the agreement figure, so the two can never come to disagree. `ESTIMATE`
covers **both** calls, because the refinement is the worst case and a cap is only a cap
against the worst case. No `GO`: one call on a few hundred short quotes, following a
labelling the analyst paid for in the same click, and a second confirmation inside one flow
trains people to click through both.

Two tests read `engine/src/rules.rs` and pin its `Rule`, `Subject` and `Tool` field lists
against what the brain sends, because both are `deny_unknown_fields` and the brain's CI job
has no Rust toolchain to find that out for real.

**Not done:** the cap must cover synthesize *plus* refine, so a cap sized for the typical
run refuses the job outright. A rule the engine refuses ends the run at exit 1 with the
money already spent and nothing stored — the engine's complaint would make a fine
`RefineRule` input and is not used as one. `PROGRESS` is a fixed `n/3` and does not grow
when a refinement happens. The chart is not re-suggested after a refinement. A pattern row
is written before S-26's "Save", so a wizard the analyst abandons leaves one behind.

### S-25 — Engine spawns brain jobs; `/api/patterns/*` with progress `[Rust]` ☑ (PR #26, e216d03)
**PR:** one. **Depends on:** S-24, S-12.
**Files:** `engine/src/jobs.rs`, `engine/src/server.rs`, `engine/tests/jobs.rs`.
**Today:** brain is CLI-only.
**Change:** `jobs.rs` spawns `graphify-brain <fn>` (path from `GRAPHIFY_BRAIN` or
`PATH`) with keys in env, streams stderr `PROGRESS` into `jobs.log`, stores output.
Routes: `POST /api/patterns/plan`, `/clarify`, `/label` (returns job id; `GO` sent only
after `POST /api/jobs/{id}/go`), `/synthesize`, `GET /api/jobs/{id}` (status, progress,
cost), `GET /api/patterns?org=`, `PUT /api/patterns/{id}` (rule, mode, cap),
`POST /api/patterns/{id}/apply`. Two things (spawn + routes) in one step because the
routes cannot be verified without the spawn.
**Acceptance:** WHEN `/label` is called and `/go` never is THEN the job SHALL stay `waiting` and `spend` SHALL be unchanged.
**Verify:** `cargo test -q --test jobs` with a fake brain script.
**Must not:** pass keys as argv (env only).

**Learned:** the go is a word, and it travels. `label` prints its price and blocks on `GO`;
the engine parks the child there — alive, stdin still open, having read nothing — and the
only thing that writes `GO` into it is `POST /api/jobs/{id}/go`. The alternative was to let
the child exit at the price and re-spawn it with `--yes` on the click, which needs no parked
process and no timeout, and was rejected: `--yes` is the brain's escape hatch for a person
at a terminal, and an engine passing it becomes the thing approving the spend. As built, the
word goes from the click to the child's stdin in one hop and can be followed by hand.

Keys in the environment is half the rule; the other half is that they must not come back.
A job's log is its brain's stderr, stored in a column and served to the browser, and a
traceback out of an HTTP library is an ordinary way for an `Authorization` header to end up
in one. The engine knows the exact strings it handed the child, so it replaces those with
`***` on everything the child prints — stderr and result line both. Exact values rather
than a pattern for what a key looks like: provider prefixes change, and a guess is a guess.

The price and the progress are read back out of the log rather than kept in columns beside
it. One account of what the job said, and no second copy to drift from the lines the brain
actually printed. `PROGRESS` with nothing reported is `null`, not `0/0` — a bar drawn at
nought per cent says the job has got nowhere, and it simply never said.

Two things the register did not ask for, both of which the design needs. A job nobody
approves is killed unspent after half an hour, as `expired` rather than `failed`: walking
away from a quote is not a thing going wrong. And every `running` or `waiting` row is closed
out at startup, because those children died with the process that spawned them — without the
sweep, four abandoned `waiting` rows count against the live cap for ever and no job ever
starts again. Both have tests; the go-wait is a field on `Jobs` so one of them can watch a
job expire in a fifth of a second.

`stderr` gets a thread of its own. A supervisor reading stdout while the child fills its
stderr pipe is a deadlock with both sides waiting politely, and `PROGRESS` lines and
tracebacks both come down stderr.

The routes forward the request body to the brain byte for byte. The engine does not know
what a plan looks like and has no business editing one — the brain names the key it did not
expect, in its own words, and that message reaches the log. The org rides in `?org=` for the
same reason: it is the engine's own bookkeeping, `jobs` has no org column and the spend it
books is keyed by one, and putting it in the body would add a key the brain would refuse.

`PUT /api/patterns/{id}` runs the rule through `rules::validate` before storing it, so a rule
the engine will not run is refused while the analyst is looking at it rather than at the next
unattended `apply`, naming a pattern nobody is in front of any more.

Verified beyond the suite by a round trip against the real `graphify-brain`, with real call
rows and no key in the environment: it quoted `ESTIMATE 0.0428`, parked at `waiting`, and was
killed without a `GO`. `spend` empty, `pattern_labels` empty, and `ps` showing its argv as
`label --db /tmp/gtrip/graphify.db` — no key, no `--yes`.

**Not done:** `plan` and `clarify` are still unmetered, so their jobs finish at `cost_usd`
0 whatever they cost. There is no resume and no cancel: a job cannot be stopped once its go
is given, and an engine restarted mid-labelling marks the row `expired` while the batches it
already bought stay bought. The daily cap in D-8 is stored per pattern and read by nobody
yet — `spend` is written, and S-28 is what checks it. A job's log is capped at 64 KB by
dropping later lines, which is the wrong end of a traceback to keep. And a job row is never
deleted, so `jobs` grows for ever.

### S-26 — UI pattern wizard: config step, chat step, plan table, ≥95% gate, cost go ☑ (PR #27, 98e6f83)
**PR:** one. **Depends on:** S-25, S-18.
**Files:** `ui/src/patterns/Wizard.tsx`, `ui/src/patterns/PlanTable.tsx`.
**Today:** no pattern UI.
**Change:** Step 1 config (Vapi): assistants multi-select, calls = last N or pasted IDs,
"read the agent's prompt" toggle, model select. Step 2 chat: criterion → plan table on
the right updates with each answer; "Read N calls · ~$X" button enabled only when
confidence ≥ 0.95 and `expressible`; progress bar from the job; result: rule JSON,
agreement, suggested chart, "Save".
**Acceptance:** WHEN confidence is below 0.95 THEN the read button SHALL be disabled; WHEN it is clicked THEN `/go` SHALL be called exactly once.
**Verify:** `pnpm build`; manual walkthrough with a real key after Abhishek's go (Sonnet, sample 25).
**Must not:** show a key; start spend without the click.

**Learned.** **The go is two clicks on one button, and the price is on it before the one
that costs.** The register asks for a button reading "Read N calls · ~$X", and the only
honest source of that `$X` is the brain — the estimate is arithmetic over the transcripts
and the model's rates, and reproducing it in TypeScript would be a second copy free to
drift. So the first click starts the labelling job and lets it park on its own quote: the
child is alive with its stdin open, having read nothing and bought nothing. The button then
carries that figure and the second click is the go. **Quoting on a deliberate click rather
than the moment the plan clears the gate is the whole reason there are two.** A parked job
holds a live child for half an hour, there is no cancel, and `MAX_LIVE` is four — so
quoting automatically on every clarify that happened to land above 0.95 would wedge the
engine with jobs nobody asked for, after which nothing starts at all. The go is sent behind
a `useRef` and not a piece of state, because a re-render is too late for the second click of
a double-click.

**A client polling a job has to treat `waiting` as in flight.** `POST /api/jobs/{id}/go`
answers as soon as the word is on its way to the child; the row goes back to `running` in
the thread that was parked on it, after that. Six goes in a row here were all `running` by
the next request, so the window is small — but a client that read `waiting` as an ending
would fail a labelling run that was about to succeed.

**"Read the agent's prompt" needed an engine route**, and that is the one thing here that is
not a UI file. `/api/assistants` deliberately leaves the prompt behind — the list is a
picker and the prompts run to tens of kilobytes each — so there was nowhere to go and read
one. `GET /api/assistants/{id}/prompt` reads exactly the assistant it names, and the org is
part of the lookup rather than a filter on the answer: one client's assistant id must never
read another's prompt.

**A run is one object, tagged with what it is about.** The quote, the calls it was priced
against, the labels it bought and the pattern written from them are never separately true,
so they travel together under the settings string they belong to, compared during render —
the dashboard's trick with its query string. There is no effect racing the edit that caused
it, and a stale run is simply not shown; its parked job is left to expire, unspent.

**The failure headline is a guess, and had to be.** The brain's own refusals are one tidy
line. Anything it did not expect is a Python traceback whose last line is the tail of a
wrapped sentence: "to be set but it is not" is a true last line and tells nobody that no
model key is configured, while `BamlError: LLM client 'Sonnet' requires environment variable
'ANTHROPIC_API_KEY'` is four lines above it. So the headline is the last line that *starts*
with an exception's name, the last non-empty line when there is none, and the whole log is
one disclosure away underneath. Showing it is safe: the engine scrubbed the keys on the way
into that column.

**Verified without spending anything.** The wizard's exact bodies were sent to the real
`graphify-brain` through the engine: `plan` with a `system_prompt` and `synthesize` with
labels were both accepted and both died at the missing provider key — which is the proof
they passed validation — and `label` parked at `ESTIMATE 0.0431` with argv
`label --db …`, no key and no `--yes`. The engine was killed with no `GO` ever sent, and
`spend`, `pattern_labels` and `patterns` were all empty.

**Not done:** `plan` and `clarify` are unmetered, so the wizard cannot say what the
conversation cost. There is no cancel — a quote the analyst walks away from holds a child
until the engine expires it, and three abandoned quotes plus one real job is the cap. The
Save button shows the cap rather than an estimate, because `synthesize` prints its price and
does not wait for a go. The wizard cannot change org: that is the filter bar's, on the
dashboard. And there is still no UI test runner, so the two acceptances are held by the
shape of the code and a manual walkthrough, not by a test.

### S-27 — Patterns list, pattern chart, edit rule, mode + cap, re-apply ☑ (PR #28, 9c59f49)
**PR:** one. **Depends on:** S-26.
**Files:** `ui/src/patterns/List.tsx`, `ui/src/charts/pattern.tsx`.
**Today:** patterns created but not browsable.
**Change:** Sidebar list with counts under current filters; per-pattern chart (type from
the suggestion, default line per bucket); click filters the call table; edit rule JSON
with validate; mode select free / hybrid / full with `daily_cap_usd`; "Re-apply".
**Acceptance:** WHEN a rule is edited to match nothing and re-applied THEN its count SHALL read 0 and the chart SHALL be empty.
**Verify:** `pnpm build`; manual.
**Must not:** spend on re-apply in `free` mode.

**Learned:** *the count has to be a count of the calls on screen, and that decides where the
filter goes.* `pattern=` is a new filter, and the tempting place for it is `conditions()`
with all the others — one line, no new SQL. It is the wrong place. `selection()` cuts the
newest `last` calls out of the range, and a pattern folded into that `WHERE` pages the
*matches* instead: 250 matched calls drawn from a span the count beside them was never taken
over. So the CTE grew a second half — `page` is the cut, `sel` is the page narrowed to the
pattern — and every read downstream inherits it for nothing, `/api/stats` included. The
sharp test is `last=1`: the only matched call is the oldest, so both the list and the count
say none, which is what folding it inwards would have got wrong.

**The chart needed no new engine code at all.** `Totals.calls` per bucket, counted with
`pattern=` on the request, *is* the number the chart draws — so `charts/pattern.tsx` is
fifty lines that hand `stats.per_bucket` to the `Bucketed` the dashboard already had, `Bar`
to its stack and `Line` to its lines. The one change was widening `Field` from
`keyof Omit<Totals, 'calls'>` to `keyof Totals`; `calls` had been left out only because
nothing had wanted it yet. A bucket with no match draws a real 0 here rather than a gap,
which is the one place on this dashboard where zero is the right mark: the calls were read
and none of them matched.

**`GET /api/patterns` takes the whole filter set now, and `matched` is null where there is
no selection.** One statement counts every pattern — a list whose counts arrive one at a
time is a list that fills in. `DISTINCT call_id`, because a hybrid pattern can have matched
the same call by its rule and by the model, and that is one call. The list itself is never
filtered: a pattern this window holds nothing for reads 0 rather than vanishing, because a
pattern that disappears when you narrow the range looks deleted. And `update_pattern`'s
response carries `matched: null` rather than 0 — it was not counted against anything, and 0
there is a number the analyst could believe.

**Two checks, in two places, for two different mistakes.** A missing brace is caught in the
browser as it is typed, because that answer needs no server. Whether the JSON is a *rule* is
the engine's, and `PUT` already refused an unknown key naming it — so "validate" is the save
button, and a rule that saves is one that will still run at three in the morning with nobody
watching. Nothing on the panel spends: `apply_one` is the rule half in every mode, which the
copy says out loud and a live check confirmed — no `spend` rows, no `jobs` rows, no brain
process, on a `hybrid` pattern.

**A stale query and a stale pattern are not the same staleness.** The house idiom is to
leave the last render on screen, dimmed, while the next loads. That is right for a filter
that moved — the same pattern a moment ago — and wrong for a pattern that changed, where it
would put one pattern's chart and one pattern's table under another's name. So the detail is
tagged twice: with the query it came from and with the pattern it is about. Same pattern,
stale query → dimmed. Different pattern → gone, and "Loading…". Proved with a throttled
route rather than asserted.

**The filter bar is handed to the screen, not drawn above it.** The wizard picks its own
calls, so a window and a `last` over the top of it are controls it ignores. `Patterns` takes
the bar as a prop and puts it above the list only; the filters still belong to the page.

**Not done:** no delete and no rename. The call table under a pattern still does not sort and
does not page. `daily_cap_usd` is stored and read by nobody until S-28. `pattern_counts` with
`pattern=` also set answers a coherent but useless question, and nothing guards it — the UI
never sends both. And there is still no UI test runner, so the screen is held by a browser
walkthrough and by the engine's tests, not by a test of its own.

### S-28 — Daily hybrid/full modes with spend cap ☑ (PR #29, 5c176e3)
**PR:** one. **Depends on:** S-27, S-23.
**Files:** `brain/src/graphify_brain/daily.py`, `engine/src/sync.rs`.
**Today:** free mode only.
**Change:** After `apply`, engine spawns `graphify-brain daily` once: for `hybrid`, calls
that the rule matched since last run and are unlabeled → `LabelBatch` confirm; for
`full`, all new calls → `LabelBatch`. Writes `pattern_matches(source='llm')`, adds to
`spend`, stops at the pattern's cap and at a global `GRAPHIFY_DAILY_CAP_USD` (default 5).
**Acceptance:** WHEN the cap is $0.01 THEN at most one batch SHALL run and the job log SHALL say `cap reached`.
**Verify:** `uv run pytest -q tests/test_daily.py`; `cargo test -q --test sync_daily`.
**Must not:** run without a cap.

**Learned:** the step is three decisions and one of them is not in the register.

**Where the rule half runs, and why it is inside `sync`.** In hybrid the rule chooses which
calls a model is paid to read, so a prefilter that has not seen this morning's calls is a
model that reads none of them. `graphify apply` is free-only on purpose — re-counting a
model-backed pattern from the outside is somebody asking for a number and getting a bill —
so `sync` grew `rules::apply_org`, which runs the rule half for every pattern in one org in
whatever mode it is in. That is still arithmetic and still free; it is the same pass the
Re-apply button does. The order in S-31's crontab line — sync, assistants, apply, daily —
is now literally what `graphify sync` does, in that order, in one command.

**What a verdict does to a rule's row.** This is the decision the register does not name and
the mode is incoherent without it. A confirmed call gets a `source='llm'` match of its own,
which in hybrid is a second row for one call — exactly what S-27's `count(DISTINCT
call_id)` was written for. A **rejected** call loses the rule's row, and `run_one` will not
put it back the next time the rule is run. Leave it in and the count beside the pattern
reads the same before and after the model was asked: hybrid mode becomes a bill for a number
that did not move, and Re-apply quietly undoes every confirmation that was paid for — which
the next daily run cannot buy back, because those calls have been read once and a model is
not asked the same question twice. Free patterns are deliberately exempt: the wizard stores
its sample against every pattern, and a free pattern is one whose rule was chosen to
disagree with part of that sample by a measured amount. That figure is `agreement`, and a
rule quietly edited to agree with it would make it meaningless.

**Two caps, and neither of them is a click.** The pattern's `daily_cap_usd` bounds one
pattern in one run; what is left of the org's day — `GRAPHIFY_DAILY_CAP_USD`, default $5,
less what `spend` already holds — bounds the whole run, so a first pattern that eats the
budget leaves the second unread rather than doubling the bill. Both go through
`label._affordable`, which prices a wave and refuses it *before* it is sent; checking
afterwards is finding out that the cap was passed. A cap that will not parse is an error,
not a fall back to five dollars — somebody who wrote `2,50` meant to set a cap. A cap of
zero is allowed and means zero, which is how the daily modes are turned off on a machine
without editing every pattern on it.

**The spend is reported even when the run is not clean.** The engine books a job's cost off
the brain's last line, so a traceback out of `daily` is money spent with nothing to book it
from. A pattern that falls over is caught, recorded against that pattern with its error,
and the run carries on. The job ends `done` with the failure in its log and its output,
because `failed` would book $0.

**A blocking spawn.** `jobs::start` answers an HTTP request while the child works; a `sync`
at six in the morning has nobody to answer, and a command that returned early would exit
and take its child with it. `jobs::run_blocking` is the same supervisor on the calling
thread — no `Jobs` map, because `daily` is a kind that never parks.

**Not done:** `spend` is keyed `(day, org)`, so there is no per-pattern record of a day —
the pattern's cap bounds one run and the global cap is what bounds the day. A batch that
was charged inside a run that later raises still loses its `usd`; that is S-23's own path
and it is unchanged. `apply_org` is reachable only through `sync` and the Re-apply button:
there is no `graphify apply --org`. The candidate list is capped at 500 calls per pattern
per run, which is memory and not money, and a full-mode pattern on a busier org than that
falls behind by a day at a time. And `daily` reports its progress per pattern while `label`
reports it per batch down the same pipe, so a job's last `PROGRESS` line is the pattern one
and the two interleave.

### S-29 — Ask box (BAML `AskAnalysis`) ☑ (PR #30, ae50bf0)
**PR:** one. **Depends on:** S-25, S-17.
**Files:** `brain/baml_src/ask.baml`, `brain/src/graphify_brain/ask.py`, `engine/src/server.rs` (`POST /api/ask`), `ui/src/Ask.tsx`.
**Today:** no free-form analysis.
**Change:** Input: current filters → engine builds `stats` + up to 20 sample transcripts
(shortest first, capped at 60k tokens) → estimate → confirm → answer markdown. No history.
**Acceptance:** WHEN the user cancels at the cost step THEN no job SHALL be created.
**Verify:** tests for the three layers with mocks; manual once live.
**Must not:** send more than the cap.


**Learned:** *Where the price comes from decided the whole step.* The acceptance — a
cancel at the cost step creates no job — cannot be met by the shape every other spend in
graphify uses, where the brain prints `ESTIMATE` from a child that has already been
started and parked on its stdin. A question is a thing people try, reword and abandon, and
`MAX_LIVE` is four: four questions read and walked away from would hold the engine's whole
job budget for half an hour each. So `POST /api/ask/quote` prices the question on the
request, starting no process and writing no row, and `POST /api/ask` is the click. The ask
job never parks, because the approval is behind it rather than ahead of it.

*Pricing in the engine means the rates live in two files, and a test is what makes that
one fact.* `engine/src/ask.rs` mirrors `graphify_brain.cost`'s table and the constants the
estimate rests on; `engine/tests/ask.rs` parses `cost.py`, `label.py` and `ask.py` and
fails if any of them disagree — the same trick `brain/tests/test_cost.py` plays on
`clients.baml`. One place to edit a price, and drift is a failing build rather than a
wrong number on a button.

*Every count on the engine's side errs high, and that is what makes the two caps agree.*
The engine counts the question and the statistics in bytes where the brain counts
characters, and allows a flat `FACTS_CHARS` per call for a line it does not build. Its
figure is therefore a ceiling the brain's own estimate comes in under — measured at about
8% on the live run. The allowance is a trade, not a margin to maximise: too small and the
engine quotes a context the brain then refuses as over the 60k cap, which is a question
that cannot be asked at all; too large and the number on the button is visibly bigger than
what the same question costs, which teaches people to stop reading it.

*The sample is skewed by construction and everything has to say so.* Shortest transcripts
first is how the most calls fit under one cap, and it makes the sample biased in exactly
the dimension people generalise along. So the prompt separates the two kinds of evidence —
numbers come from the statistics, which describe every call in the selection; quotes come
from the sample, which is not typical — and the line under the box says the same to the
reader.

*The browser found two things the tests did not.* The route read the org with `org_param`,
which refuses every query key but `org`, so a question asked over a window came back
`unknown parameter window` — and every question is asked over a window. And the answer's
footer showed `job.estimate_usd`, the brain's own quote, under the word "quoted": a figure
the person never saw, beside a button that had said something else.

**Not done:** the quote is taken twice per question and the statistics are built both
times, which is two full passes over the selection for one answer. A question over a wide
enough window is refused rather than answered from the statistics alone — `per_bucket`
grows with the span and can fill the context on its own. `MAX_QUESTION_CHARS` is 2,000 and
there is no history, so a follow-up is a new question that re-reads and re-pays. The
Markdown subset is drawn by hand and anything outside it renders literally. And nothing
stores an answer: it lives on the screen until the filters move.

### S-30 — PDF downloads: dashboard, per pattern, call list ☑ (PR #31, 32fa48f)
**PR:** one. **Depends on:** S-27, S-18.
**Files:** `ui/src/pdf/*.ts`, `ui/package.json` (`jspdf`, `html-to-image`).
**Today:** none.
**Change:** Three buttons. Dashboard PDF = header (org, assistants, window, filters) +
every enabled chart as image. Pattern PDF = criterion, plan table, rule, agreement,
count, 20 matched calls with evidence. Call-list PDF = the current table.
**Acceptance:** WHEN "Download dashboard PDF" is clicked THEN a PDF SHALL download containing one image per enabled chart.
**Verify:** `pnpm build`; open the file.
**Must not:** need a server dependency.

**Learned:** jsPDF draws and does not lay out. Every `text` call is an absolute
coordinate, so without one file owning the arithmetic each of the three reports would be
doing its own and getting a different answer — one wrapping at a different width, another
running off the bottom because nothing counted the lines. `ui/src/pdf/doc.ts` is that file:
a cursor, a margin, and the half-dozen marks a report is made of, with `need` called before
every one of them so a table row is never half on one page and a table repeats its header
when it runs on.

Nothing in the PDF layer formats a value. The numbers in a file are the numbers that were
on screen, through `format.ts` — dash included. `yesNo` and `tools` moved out of
`CallTable.tsx` into `format.ts` for that reason: a downloaded call list *is* the table,
and two spellings of "3 · 1 failed" would be two documents disagreeing about one call.

A capture is whatever theme the reader had. On a dark screen that is white ink on
near-black, which prints as a slab. `capture.ts` pins `data-theme` to light for the length
of the capture and restores it in a `finally` — the stylesheet already declares its dark
steps twice, once for the OS setting and once for an explicit `data-theme`, precisely so an
explicit choice wins in both directions, and this is that choice held for two frames.
Verified from a dark-mode browser: the file came out light and the page was still dark
afterwards.

The layout mistake worth remembering is scaling every picture to the page width. A
half-width card captured at 670px and stretched to 180mm renders its 15px heading at the
size of the document's title — the same picture, and a lie about how much of the dashboard
it is. Drawing each card at the share of the width it had on screen keeps one scale across
the file and puts two narrow cards on a row the way the pack does; twelve charts went from
eleven pages to three.

Images are deflated rather than stored (`addImage(..., 'FAST')`). A twelve-chart dashboard
is 20 MB without it and 477 KB with it. Charts are flat colour and straight lines, which is
the case PNG's own filter was built for.

`jspdf` and `html-to-image` weigh about 350 kB — a third again on top of the page — for a
button most readers never press, so `ui/src/pdf/index.ts` is a dynamic-import seam and the
main chunk is unchanged. `import type` across it is erased, so the shapes are still checked
at build time.

`pattern_labels.evidence` had been stored since the first migration and never read by
anything. `/api/calls` returns it now when the request names a pattern. A reason belongs to
the (pattern, call) pair — the same call carries a different one under a different pattern
— so without a pattern there is nothing to join on and the column is NULL, asserted both
ways.

Two small things the environment taught: `pnpm` exits 1 on `ERR_PNPM_IGNORED_BUILDS`, which
would have failed CI, and the answer is `allowBuilds` in `ui/pnpm-workspace.yaml` rather
than a `pnpm` field in `package.json`. And `new Date().toISOString()` for a filename names
the UTC day while the footer stamps the local one, so a file downloaded in the evening is
named for yesterday.

**Not done:** the captures are raster, so text inside a chart does not select or search.
Twenty is a fixed cut on the pattern's call list. The header is the filter bar as it stood
at the click, and nothing re-checks it against the numbers if the two drift. Nothing
watermarks a file or records that one was taken.

### S-31 — `graphify schedule --print` + README daily section ☑ (PR #32, 19fa68e)
**PR:** one. **Depends on:** S-28.
**Files:** `engine/src/cli.rs`, `README.md`.
**Today:** manual sync.
**Change:** Prints a crontab line and a launchd plist for `graphify sync --org all` at
06:00 (sync → assistants → apply → daily). `--install` asks y/n before writing.
**Acceptance:** WHEN `--print` runs THEN the crontab line SHALL contain the absolute binary path.
**Verify:** run it; install on Abhishek's machine; next-day log.
**Must not:** install without confirm.

**Learned.** A scheduled job starts with none of the environment a shell hands you, and
each absence breaks the morning differently. There is no working directory: cron runs from
`/`, and `data/graphify.db` is a relative path, so an unqualified line does not fail — it
makes an empty database somewhere else and syncs into that, which is the worst kind of
wrong because nothing says so. There is no PATH worth having: cron's is `/usr/bin:/bin`,
and neither `graphify` nor the `graphify-brain` it spawns is in either. And there is no
environment at all. So everything is resolved while a shell that knows the answers is
still running, and the acceptance for this step — the absolute binary path — is really the
smallest case of that rule.

The one thing that cannot be resolved is `GRAPHIFY_SECRET`, because a key is never
printed. Leaving it out silently would have been the trap: the run falls back to the
`.secret` file beside the database, which is a different key, and every stored Vapi key
fails to decrypt under it. The consequence is printed instead of the value. That is the
shape to reuse — when a rule stops you from emitting something, emit what its absence will
do.

`engine/src/schedule.rs` splits at the line between text and the world: `Plan::crontab` and
`Plan::plist` are pure, and `install` is the only part that writes. That split is what
makes the step testable at all, because a scheduler cannot be checked by running it — the
line does nothing until tomorrow, and the only thing to look at today is what was written.
Both strings are quoted for the reader that gets them: single quotes for `/bin/sh`, with
the one character they cannot hold closed, escaped and reopened, and `&`/`<`/`>` escaped
for the plist's XML parser. A directory called `a b & c` breaks each of them differently.

Two small shapes worth keeping. The crontab entry ends in `# graphify schedule`, which is
nothing to `/bin/sh` and is the marker `--install` uses to replace its own previous line
rather than double the morning — one line that is both the job and its own name. And the
launchd job is a `StartCalendarInterval` rather than an interval, so a Mac asleep at six
runs it on waking instead of skipping the day.

`confirm` treats end of input as no. A `--install` in a pipe or a CI job reads a closed
stdin, and "no answer" must never be an answer — that is what "must not install without
confirm" actually costs in code.

`sync --org all` is the line's argument, so it had to exist. One org without a key does not
stop the ones after it, and the run still exits non-zero: a morning log full of zeroes that
exits 0 reads as a quiet day. A single named org still returns its own error unwrapped, so
nothing reading stderr had to change.

Verified past the suite, because none of the suite proves the thing this step is for: the
printed command was run from `/` under `env -i` against a scratch database and exited 0
into the log it had named; `plutil -lint` accepted the plist; and the whole `--install`
path was answered `y` against a throwaway `HOME`, at which launchd took the plist and
registered the label, and `bootout` removed it again.

**Not done:** `--install` knows macOS and Linux, and points anywhere else at `--print`. It
writes the job and never checks the next day that it ran — the log beside the database is
the only record, and nothing rotates it. An org literally named `all` is shadowed by the
keyword. Nothing has been installed on Abhishek's machine yet; that is his `--install` to
answer.

### S-32 — Dockerfile + docker-compose + password mode ☑ (PR #33, c63d301)
**PR:** one. **Depends on:** S-13, S-20, S-31.
**Files:** `Dockerfile`, `docker-compose.yml`, `README.md`.
**Today:** local only.
**Change:** Multi-stage: ui build → cargo build → python slim with `uv` + brain +
engine binary. Volume `/data`. Env: `GRAPHIFY_PASSWORD`, `GRAPHIFY_SECRET`,
`GRAPHIFY_BIND=0.0.0.0:3737`. Cron inside the container via `supercronic`.
**Acceptance:** WHEN `docker compose up` runs with `GRAPHIFY_PASSWORD` THEN `http://localhost:3737` SHALL show the login page.
**Verify:** build + run locally; screenshot.
**Must not:** bake any key into the image.

**Files (as built):** `Dockerfile`, `.dockerignore`, `docker-compose.yml`,
`docker/entrypoint.sh`, `README.md`, `engine/src/db.rs`, `engine/tests/db.rs`.

**Learned.**

*Build order is not a preference here.* `engine/build.rs` embeds `../ui/dist` at compile
time, so the node stage has to come before the cargo stage. Getting it wrong does not
fail: it produces a working binary that serves a page saying the UI was never built. The
same shape as S-31's relative database path — the container's characteristic failure is
not an error, it is a plausible wrong answer.

*Three toolchains build it and none of them ships.* node, cargo and curl each live in a
stage that contributes one file to the final image. What ships is `python:3.12-slim` with
two binaries in it, 437 MB, running as uid 10001 with `/data` as the only writable thing.
Debian and not Alpine, because `rusqlite`'s bundled SQLite is C and the runtime image is
glibc: a musl binary would build fine and then not run.

*A lockfile is not the whole install.* `pnpm install --frozen-lockfile` failed in the
image and passes in CI, because `pnpm-workspace.yaml` carries the `allowBuilds` answer for
`core-js` and the manifest-only COPY had left it behind. pnpm refuses to install at all
when an ignored build script has no recorded answer and nobody to ask. Anything that
configures the installer belongs in the dependency layer beside the lockfile.

*What "must not bake a key into the image" actually costs.* `docker history` prints every
ENV and every ARG of every layer, so a baked key is readable by anyone who can pull the
image and stays readable after it is rotated. Two halves: nothing in the Dockerfile is a
value, and `.dockerignore` keeps `data/`, `.env` and `.secret` out of the build context so
no COPY can take one by accident. Verified by grepping the built history.

*Named, not assigned.* Compose's `- VAR` passes a variable through only when the shell has
it; `- VAR=${VAR:-}` sets it to the empty string. For `GRAPHIFY_DAILY_CAP_USD` that is the
difference between "no cap given, use the default" and a value that will not parse, which
by S-29's rule stops the run. The one deliberate exception is
`${GRAPHIFY_PASSWORD:?…}`: this is the mode that publishes a port, so compose refuses to
start without it.

*The container's crontab is the short line, and that is the point.* S-31 spells out every
path because a laptop's cron has no working directory and a PATH of `/usr/bin:/bin`. An
image has both by construction — PATH, `GRAPHIFY_DB` and `GRAPHIFY_BIND` are set in it —
so the entrypoint writes `0 6 * * * graphify sync --org all` and nothing more. supercronic
rather than Debian's `cron`: it does not want to be PID 1, it hands each job the
environment it inherited (which is how `GRAPHIFY_SECRET` reaches six o'clock, since the
printed line cannot carry it), and it logs to stderr where `docker logs` already is. The
crontab is written only when the command is `serve`, so
`docker compose run graphify sync --org acme` is one command that ends rather than a
second scheduler.

*The image is the first configuration with two writers by default,* and it exposed a bug
that was always latent: `Db::open` set no busy timeout, so SQLite's answer to the second
process finding the file locked was to fail it immediately with "database is locked". Five
seconds of waiting is the whole fix — every write here is one short statement or one short
transaction. This is the one change outside the step's named files, and it is the step's
own doing.

*Verified past the suite, against a real daemon:* build clean on arm64; `up` without a
password refused by name; with one, the login page rendered (screenshot), wrong password
401, right password 200 with a `Set-Cookie`, then `/api/orgs` 200; `docker history`
carrying nothing of ours; `GRAPHIFY_CRON='* * * * *'` firing the sync on the minute with
its stdout in `docker logs` and the job reported succeeded; `GRAPHIFY_CRON=off` reading no
crontab; a one-off `run` starting no scheduler; the volume keeping the database across a
recreate and `down -v` removing it.

**Not done:** no TLS, so the port is published on `127.0.0.1` and anything further needs a
reverse proxy with a certificate. No healthcheck. supercronic is backgrounded by the
entrypoint, so if it dies mid-life the container stays up and the mornings quietly stop —
nothing notices. Only `amd64` and `arm64` have a recorded supercronic checksum. Nothing
prunes `jobs` rows or rotates anything inside the volume.

---

### S-33 — Meter `plan` and `clarify` ☑ (PR #34, af61bb7)
**PR:** one. **Depends on:** S-22, S-25, S-26.
**Files:** `brain/src/graphify_brain/plan.py`, `ui/src/patterns/Wizard.tsx`, tests either
side. The engine is expected to need nothing: `jobs.rs` already reads `ESTIMATE` off
stdout and books the output's `usd` through `add_spend`.
**Today:** every message in the wizard's chat calls Sonnet, reports `cost_usd` 0 whatever
it cost, and is counted by no cap. Four Not-done paragraphs say so (S-22, S-23, S-25,
S-26), and it is the one place the register leaves a **Must never** broken: *no model
call without a shown cost and an explicit go.*
**Change:** `plan` and `clarify` take a required `max_usd`, like `label` and
`synthesize`. Each prices its own call at the ceiling before the model is touched, prints
`ESTIMATE {usd}`, and refuses rather than sends when the ceiling is over the cap. The
call itself runs under a `baml_py.Collector`, so what comes back is what was actually
spent, and that goes out as a top-level `usd` beside the plan's fields — the same shape
`label` already returns and the same field `jobs.rs` already books.

The go stays the Send button, which is what S-22 argued and is still right: these are a
few cents and they read no transcript, so parking them on a second click would buy
nothing. The shown cost is the per-step cap on the button, plus what the last message
cost and what the chat has cost so far, read from `jobs.cost_usd` rather than recomputed
in the browser. Nothing mirrors the pricing arithmetic into TypeScript — S-29 paid for a
second copy in Rust because a quote had to exist before a process did, and there is no
such requirement here.
**Acceptance:** WHEN a plan or a clarify finishes THEN its job row SHALL carry the USD it
actually cost and that amount SHALL appear in the day's `spend`; AND WHEN a message's
ceiling is over `max_usd` THEN no model call SHALL be made.
**Verify:** unit tests over the seam (`client()` replaced, `Collector` faked); one live
walkthrough in the browser showing a non-zero cost on a plan and on a clarify.
**Must not:** park either function on a go — the Send button is the go. Charge the
ceiling: the ceiling is what the cap is checked against, the collector's number is what
is booked. Let a plan carry `usd` back into `clarify` as part of the plan object.

**Files (as built):** `brain/src/graphify_brain/plan.py`, `brain/src/graphify_brain/cli.py`,
`brain/tests/test_plan.py`, `ui/src/api.ts`, `ui/src/patterns/Wizard.tsx`,
`engine/tests/jobs.rs`. No engine source at all — tagged `[Rust]` on the way in, and it
turned out not to be one.

**Learned.**

*"A shown cost and an explicit go" is two requirements, and they can be met by two
different things.* The go was already there — the Send button — and S-22 was right about
that. What was missing was only the cost. Reading the rule as one requirement is what kept
it unfixed for eleven steps: every attempt to picture the fix ended at a parked child and a
second click, which for four tenths of a cent is worse than nothing, because a person made
to approve a price they cannot care about stops reading prices.

*The ceiling and the charge answer different questions and must not be the same number.*
`label` had already worked this out; it is worth stating plainly. The ceiling is a bound
computed before the call, and it is what a cap can be checked against precisely because it
exists before there is anything to check. The collector's figure is what the provider
actually billed, and it is what gets booked, because a day's spend built out of ceilings is
a day's spend that is wrong. Here the two are far apart — `MAX_OUTPUT_TOKENS` is BAML's
4,096 and a plan is nearer 300 — so booking the ceiling would have overstated by ten times.

*A fake that answers cannot also invoice.* `test_plan.py` replaced `client` and that was
sufficient while nothing cost anything. The moment a price came off the call one seam was
not enough: a canned answer carries no usage, and `charged()` reading `collector.last.usage`
on a fake fails with `None.usage`, which reads exactly like a bug in the code under test.
Two seams, and the second one autouse — because the failure mode of forgetting it is a
confusing error rather than a wrong number.

*The prediction that the engine needed nothing was worth writing down before checking it.*
It held. `jobs.rs` reads `ESTIMATE` off stdout and books the output's `usd`, and it does
that for every kind, so a function that starts reporting money is picked up by machinery
that was already there. The two engine tests added are not changes; they are that claim
held down.

*Where a number is displayed decides where it is computed.* The wizard shows what the last
message cost and what the conversation has cost, and both come off `cost_usd` — the figure
the engine booked. S-29 paid for a second copy of the pricing arithmetic in Rust because a
quote had to exist before a process did; there is no such requirement here, and a third
copy in TypeScript would have been a number free to disagree with the booked one, with
nobody able to say which was right.

*The one thing no assertion can hold is `FIXED_PROMPT_CHARS`,* so it is held by rendering:
`test_plan.py` builds both prompts through `b.request` without sending them and fails if
either has grown past the constant. A measurement that nothing re-measures stops being one.

*Verified live, through the real engine and the real brain over HTTP, with a deliberately
invalid `ANTHROPIC_API_KEY` so nothing could be spent:* `max_usd: 0.0001` failed with
`ESTIMATE 0.0438` and then the refusal, and the provider was never reached; `max_usd: 1`
gave the same quote and then did reach the provider and fail on the key, so nothing but the
cap stands between the estimate and the call — and the key stayed absent from the log; no
`max_usd` at all was refused by name.

**Not done:** `plan.baml` declares `client Sonnet` for both functions, so neither honours
the model the wizard picked in step one. `MODEL` is pinned to that declaration and a test
fails if it moves, but making them follow the picker is its own change. The ceiling is
loose — roughly ten times a typical message — because `MAX_OUTPUT_TOKENS` is BAML's default
rather than something `plan.baml` sets. `plan` and `clarify` book against the org's day like
everything else, so an afternoon in the wizard and the next morning's sync draw on one
number and neither knows about the other. And the two figures in the wizard are held by the
type checker and by reading: there is still no UI test runner.

---

### S-34 — The wizard's model picker reaches the chat ☑ (PR #35, 9f26d55)
**PR:** one. **Depends on:** S-33, S-26, S-22.
**Files:** `brain/src/graphify_brain/cost.py`, `brain/src/graphify_brain/plan.py`,
`brain/src/graphify_brain/label.py`, `brain/tests/test_plan.py`, `ui/src/api.ts`,
`ui/src/patterns/Wizard.tsx`. No engine source is expected: the wizard builds the request
body in the browser and `jobs.rs` forwards it whole.
**Today:** step 1 of the wizard has a Model select. `model` rides along on the quote, on
`label` and on `synthesize`, and `ask` takes one too. `plan` and `clarify` ignore it:
`plan.py` pins `MODEL = "sonnet"` and `plan.baml` declares `client Sonnet` on both
functions. Until S-33 that was a wrong model on a call nobody was told the price of.
Now it is worse than that — the chat quotes a price, and it quotes Sonnet's price for a
call the person asked to be Opus. S-33's own Not-done paragraph is the one that says so.
**Change:** `plan` and `clarify` take a required `model`, validated against the same list
`label` and `ask` validate against, and run under `.with_options(client=CLIENTS[model])`
exactly as `label`, `synthesize` and `ask` already do. Both the ceiling and the charge are
priced at that model, so the quote, the call and the booked spend are the same model or
the request is refused. The wizard sends the model it is already holding in step 1.

`CLIENTS` and `_model` move from `label.py` to `cost.py`. This is not tidying: `label.py`
imports `envelope` from `plan.py`, so `plan.py` cannot import from `label.py` without
closing a cycle, and the only other way is a second copy of the one list that decides
which models may be asked for at all. `cost.py` imports nothing from the package and
already keys `PRICES` by exactly those names, which is the argument for putting the list
there rather than anywhere else — a model that can be asked for is a model whose spend
can be counted.
**Acceptance:** WHEN a person picks a model in step 1 and sends a message in step 2 THEN
that model SHALL be the model called, AND the USD quoted before the call and the USD
booked after it SHALL both be that model's rate.
**Verify:** unit tests over the same seam S-33 built, asserting the client name handed to
`with_options` and the rate the ceiling was computed at, for each of the three models; one
live walkthrough picking a model that is not the default.
**Must not:** fall back to a default when `model` is missing or unknown — the request
names a model or it is refused, exactly as `label` refuses. Quote one model's rate and
call another.

**Files (as built):** `brain/src/graphify_brain/cost.py`, `plan.py`, `label.py`,
`synth.py`, `ask.py`, `cli.py`; `brain/tests/test_plan.py`, `test_cost.py`, `test_ask.py`,
`test_label.py`; `engine/tests/jobs.rs`; `ui/src/api.ts`, `ui/src/patterns/Wizard.tsx`.
No engine source, again.

**Learned.**

*A control that is read by four callers out of five is not a control, and S-33 turned it
from a wrong answer into a wrong price.* Picking Opus and being quoted Sonnet is not a
smaller version of picking Opus and getting Sonnet — it is a different failure, because a
person who reads the price has been told something false about the call they are about to
make. It is worth noticing that the step before this one is what made this one urgent: a
figure that was merely absent became a figure that was wrong. Adding a number to a screen
puts the burden on that number being right.

*The cycle decided where the shared list goes, and the answer was better than the
constraint.* `plan.py` could not import from `label.py`, because `label` already imports
`envelope` from `plan`. The cheap way out was a fifth copy of the model validator, which
is what `max_usd` got in S-33 for exactly the same reason. The right way out was to notice
that `CLIENTS` had no business in `label` at all: the set of models that may be asked for
is the set whose spend can be counted, and the price table is what does the counting. In
`cost.py` it is reachable by all four callers with no cycle, and `set(CLIENTS) ==
set(PRICES)` — an assertion that `test_label.py` and `test_ask.py` each held a copy of
because the list lived in neither of their modules — becomes one test in `test_cost.py`,
where both objects now are. A duplicate that will not go away is usually a thing living in
the wrong module.

*The provider proved it, which no fake can.* The unit tests assert the client name handed
to `with_options`, and that is worth having, but it is a test of what this code passes
down. Running it live against a deliberately bad key produced
`BamlClientHttpError(client_name=Opus, ...)` from Anthropic's own 401 — the far end saying
which client it was, at no cost. A `gpt` clarify went further and failed asking for
`OPENAI_API_KEY`, a variable that is not set: a wrong dispatch could not have produced
that error. Two-and-a-half times exactly (`0.0438` → `0.1094`) is Opus over Sonnet on both
halves of the rate, so the quote is not merely different, it is right.

*The engine needed nothing for the second step running,* and this is now a property worth
naming rather than a coincidence: `jobs.rs` forwards the request body whole and books the
output's `usd`, so any field the brain learns to read is a field the engine already sends.
The test added to `jobs.rs` asserts exactly that and nothing more.

**Not done:** `plan.baml` still declares `client Sonnet` on both functions, as
`label.baml` and `ask.baml` declare theirs — always overridden per call, never removed, so
the declaration is now decoration that a reader could mistake for the answer. The ceiling
is still loose for S-33's reason. The picker lives on step 1 and the chat is step 2, so
nothing stops a person going back and changing it mid-conversation and paying a different
rate for the next message than the last; the price line names the model for that reason,
but naming is all it does. And the wizard's two figures are still held by the type checker
and by reading: there is still no UI test runner.

### S-35 — A test runner for the UI, and the money screen goes first ☑ (PR #36, 1e8c4e8)
**PR:** one. **Depends on:** S-34, S-33, S-22, S-13.
**Files:** `ui/package.json`, `ui/vite.config.ts`, `ui/tsconfig.app.json`, new
`ui/src/*.test.ts(x)`, `.github/workflows/ci.yml`. No engine and no brain source.
**Today:** the engine has 235 tests and the brain has 185. The UI has none. CI runs
`pnpm build` and `oxlint`, which between them prove that the TypeScript compiles and that
nobody left an unused variable — neither of which is a claim about what the screen says.
Thirty-three source files are held by the type checker and by reading.

Two of the last three steps changed `Wizard.tsx`. S-33 put a price on it; S-34 made that
price the picked model's rate. Both were verified by one person driving one browser once,
and the Not-done paragraph under each of them says so — the last line of S-34's is that
there is still no UI test runner.

The gap is not even across the tree. Three things in `ui/` are rules rather than
rendering, and a rule enforced only by reading is a rule that is already half broken.
`format.ts` is where "NULL → —, never 0" is actually decided for every number on the
dashboard, and it is one of five Must-nevers. `jobs.ts` picks the headline out of a
Python traceback with a regex its own comment calls "a guess, and a load-bearing one".
And `Wizard.tsx` builds the request bodies that spend money.
**Change:** vitest, jsdom and Testing Library in `ui/`; a `pnpm test` that runs once and
exits rather than watching; `pnpm test` added to CI's `ui` job, making it four checks and
five. Then the first tests, and only these three subjects: the Must-never in `format.ts`,
the headline in `jobs.ts`, and the wizard's spend surface — that the model and the cap
chosen in step 1 are on the `plan` and `clarify` request bodies, and that the price line
names the model that was chosen. `api.ts`'s comment on `MODELS` still points at
`label.py`, where `CLIENTS` lived until S-34 moved it; that is an orphan the last step
made and it is corrected here.
**Acceptance:** WHEN `pnpm test` runs THEN it SHALL exit non-zero for a `format.ts` that
answers `0` where a value is missing, for a `Wizard.tsx` that drops `model` or `max_usd`
from a request body, and for a `jobs.ts` that reports the last line of a traceback over
the line that names the fault.
**Verify:** every new assertion broken on purpose once and seen to fail — an assertion
that has never failed is a sentence, not a test. Then CI red on one break and green on
its repair.
**Must not:** grow this into tests for all thirty-three files, or snapshot anything. A
snapshot asserts that a screen has not changed, which is a different claim from that it
is right, and it is the assertion that gets re-recorded rather than read. Stub `fetch`
and nothing above it: a test that replaced `api.ts` would pass over a `Wizard.tsx` that
sends the wrong body, and sending the wrong body is exactly what S-34 shipped.

**Files (as built):** `ui/package.json`, `ui/pnpm-lock.yaml`, `ui/vite.config.ts`,
`ui/src/api.ts`; new `ui/src/format.test.ts`, `ui/src/jobs.test.ts`,
`ui/src/patterns/Wizard.test.tsx`; `.github/workflows/ci.yml`. No engine and no brain
source, and `ui/tsconfig.app.json` needed no change — it already includes `src`, so the
tests are type-checked with everything else for free.

**Learned.**

*An assertion that has never failed is a sentence, not a test.* Thirty-three tests went
green the first time they were run, which proves nothing at all about whether any of them
is about anything. So each was broken on purpose once: `money(null)` made to answer
`$0.00`, `model` dropped from the plan body, the cap sent as the string it was typed in,
the last line of a traceback made to win, an unreported cost counted as nothing, the
price line's model name removed, and the plan's `usd` carried back into `clarify`. Seven
breaks, seven reds — two, three, four, one, one, two and one — and the counts matter as
much as the colours: a break that reddens more tests than it should is a suite where
several tests are asserting the same thing under different names. Then repaired and
green. That loop took about as long as writing the tests and is the only part of this
step that establishes anything.

*Stubbing `fetch` rather than `api.ts` is the whole difference between a test and a
tautology.* The failure S-34 fixed was that `Wizard.tsx` never put `model` on the request
body. A test that replaced `api.ts` and asserted `startPlan` was called would have been
green on the day that bug shipped, because `startPlan` *was* called — with the wrong
body. The seam has to be below the thing that could be wrong. That is a general rule and
it is easy to get backwards, because the higher seam is always the more comfortable one
to write against.

*The three things worth testing first were not the three biggest files.* Thirty-three
source files, and the ones that earned tests are the two smallest and the one that
spends. `format.ts` is sixty lines and is where a Must-never is actually decided for
every number on the dashboard; `jobs.ts` picks a headline out of a Python traceback with
a regex its own comment already called "a guess, and a load-bearing one" — a comment
that is a request for a test, written by someone who could not write one. A rule enforced
only by reading is a rule that is already half broken, and rules are cheaper to test than
rendering because they have no screen in them.

*`pnpm test` goes after `pnpm build`, not before.* The tests live under `src`, so
`tsc -b` type-checks them along with the source. A test file that stopped compiling
should fail as a compile error rather than as a run that quietly covers one file fewer,
and that ordering is what makes the difference visible.

**Not done:** three files of thirty-three. The dashboard, the charts, the call table, the
ask box, the settings screen and every PDF path are still held by the type checker and by
reading, and the runner existing is not the same as them being tested — the next screen
to grow a bug will be one of those. Nothing asserts the wizard's *second* click, the one
that actually spends: `priceIt` parks a job and `spend` sends the go, and both were left
alone here because a test of them is a test of the two-click rule and deserves its own
step rather than a corner of this one. There is no coverage figure and deliberately no
threshold: a number that must go up is a number that gets gone up. And everything S-34
left open is still open — `plan.baml` still declares a client that is always overridden,
the plan ceiling is still roughly ten times a real message, and a person can still walk
back to step 1 mid-conversation and pay a different rate for the next message than the
last.

### S-36 — No price, no go ☑ (PR #37, 0d94d91)
**PR:** one. **Depends on:** S-35, S-33, S-22, S-13.
**Files:** `ui/src/patterns/Wizard.tsx`, `ui/src/patterns/Wizard.test.tsx`,
`docs/backlog/bugs.md`. No engine and no brain source.
**Today:** the two-click rule is the second Must-never — never call a model without a
shown cost and an explicit go — and it is the only one of the five that needs two
programs to agree. The engine holds up its end and is tested for it: a label job that is
never told to go stays waiting and spends nothing, a go for a job that is not waiting is
refused, a job nobody approves is killed unspent rather than held for ever, and a plan is
never parked on a go at all. Four tests in `engine/tests/jobs.rs`, and they are about the
half of the rule that lives in Rust.

The other half lives in the browser and nothing tests it. `priceIt` starts the labelling
job and lets it park, having read nothing; `spend` sends `POST /api/jobs/{id}/go`, which
is the only call in the system that lets a model read a call. Between them sits a `went`
ref whose comment says it exists so that a double-click on a slow network is not two
goes, and a `settings` tag whose job is to take the price off the button the moment the
plan, the model or the selection changes underneath it. Both are load-bearing and both
are held by reading.

And there is a bug in the middle of it, which is why this step is a fix and not only
tests. The button draws its price as `money(live.job.estimate_usd ?? 0)`. `money` renders
NULL as an em dash and S-35 spent three assertions establishing that it never renders a
missing number as zero; the `?? 0` at the call site means the formatter is never given
the chance. A parked job with no price on it draws as `up to $0.00`, and the click behind
that button is the go. It is reachable: `append` in `engine/src/jobs.rs` discards the
error from `append_job_log`, then parks regardless, so a failed log write leaves a job
waiting with no `ESTIMATE` line for `estimate()` to find. The type in `api.ts` already
says `number | null`, and the comment on the field directly above it says a job that has
said nothing "does not have a progress of zero". The caller overrode both.
**Change:** the price on the button is `money(live.job.estimate_usd)` with no coalesce,
so an unpriced job reads as a dash. The go is disabled while the price is unknown, with a
line saying that nothing will be read until one comes back — a shown cost is a
precondition of the go, not decoration beside it, and the button that cannot say what
something costs must not be the button that buys it. Then the tests for the browser half
of the rule: that the first click sends no go, that the price is on the button before the
click that costs and not before the one that does not, that a double-click sends exactly
one go, that a setting edited after a quote takes the price off the button and turns the
next click back into a price rather than a go, and that an unpriced parked job offers no
go at all.
**Acceptance:** WHEN a labelling job is parked with a null `estimate_usd` THEN the wizard
SHALL show a dash rather than `$0.00` and SHALL NOT offer the go. WHEN the spend button
is double-clicked THEN exactly one `POST /api/jobs/{id}/go` SHALL be sent. WHEN a
setting changes after a quote THEN the next click SHALL start a new price and SHALL NOT
send a go for the job priced against the old settings.
**Verify:** every new assertion broken on purpose once and seen to fail, as in S-35, and
the fix demonstrated by a test that is red against the current `?? 0` and green after it
goes.
**Must not:** change the engine. The invariant that a waiting job has a price is the
engine's to keep and this step does not reach into it; what is being fixed here is a
browser that assumes it. Do not add a cancel for a parked job, do not touch the `save`
button, and do not let this grow into the rest of the wizard's screens — this step is the
two-click rule and nothing else.

**Files (as built):** `ui/src/patterns/Wizard.tsx`, `ui/src/patterns/Wizard.test.tsx`, and
the bug log entry that came with the spec entry. No engine and no brain source, and
`format.ts` was read but not changed.

**Learned.**

*The coalesce was load-bearing, and that is why it was there.* `?? 0` looks like
carelessness until you notice that `Wizard.tsx` keeps its own `money` — four decimals
rather than `format.ts`'s two, because these are fractions of a cent and rounding one to
two would print `$0.00` for a run that cost money — and that it took a `number`. Someone
reached for the coalesce because the alternative was widening a formatter, and widening a
formatter is a bigger-looking change than adding two characters at a call site. The fix
is the bigger-looking one: the null branch belongs in the formatter, where the rest of the
app keeps it, and `DASH` comes from `format.ts` so there is one em dash in this codebase
and not two. A rule that is enforced in one file and worked around in another is a rule
with an exception, and the exception was on the most expensive button in the product.

*S-35's tests walked straight past this.* Three assertions established that `money(null)`
is a dash and is not a zero, and they were about `format.ts`'s `money`, which the wizard
does not use. Testing a rule at the place it is written is not the same as testing it
everywhere it is relied on, and the gap between those two is exactly where this bug was
sitting while its tests were green. The lesson is not that the S-35 tests were wrong; it
is that "the rule has a test" and "the rule holds" are different claims.

*A test can name the right thing and assert a different one.* The double-click test was
written the obvious way — two `fireEvent` clicks in a row — and it passed. Then the `went`
ref was deleted and it still passed, along with everything else. React flushes a discrete
event synchronously, so the first click had already re-rendered the button into its
`disabled` state before the second one landed: the test was asserting an attribute, not
the ref whose comment says it exists for precisely this case. Batching both clicks inside
one `act` stops the re-render happening between them, and the ref then carries its own
weight — without it, two goes are sent. Six breaks, six reds, and the one that came back
green was worth more than the five that did not.

*The engine's invariants are not the browser's guarantees.* A parked job has a price
because the engine appends the `ESTIMATE` line before it parks — except that `append`
discards the error from `append_job_log` and parks anyway. The browser was written against
the invariant rather than against the type, and `api.ts` had the type right all along:
`number | null`, with the field above it explaining that a job which has said nothing does
not have a progress of zero. Two programs in two languages agreeing on a rule is the
shape of this whole feature, and it is where the rule will keep breaking.

**Not done:** the engine end is untouched, by the step's own Must-not. `append` still
swallows its write error and `park` still runs regardless, so the state this step now
draws honestly can still be reached; making a parked job's price a column rather than a
line in a log would end it, and that is a step about the engine and not about a button.
There is still no cancel for a parked job: the way out of an unpriced quote is to change a
setting and price again, which leaves the first job holding one of the engine's four slots
until it expires. The `save` button still shows the cap rather than a quote, which is the
right figure but a different kind of promise from the one on the go. And everything S-35
left open is still open — twenty-eight of thirty-three UI files untested, no coverage
figure, and the plan ceiling still roughly ten times a real message.

### S-37 — The engine does not park on a price it cannot read ☑ [Rust] (PR #38, dcb266d)
**PR:** one. **Depends on:** S-36, S-33, S-22, S-13.
**Files:** `engine/src/jobs.rs`, `engine/tests/jobs.rs`, `docs/backlog/bugs.md`. No brain
and no UI.
**Today:** S-36 taught the browser to draw a parked job with no price honestly — a dash,
and no go behind it. This step stops the engine making one. The supervisor's rule for
parking is `line.starts_with("ESTIMATE ")` and nothing more: it appends the line and parks
on the strength of the prefix. The number is read much later and somewhere else, by
`estimate()`, when the browser asks for the job. Between the two sits a whole state the
engine believes cannot exist — a job waiting for a go with no price for anyone to
approve — and it is reachable four ways, only one of which needs anything to fail.

`append` discards the error from `append_job_log` and `park` runs regardless, which is the
one already in the bug log and the one S-36 named in its Not-done. The other three need
no failure at all, only a line: `ESTIMATE abc` does not parse, so `estimate()` finds
nothing; `ESTIMATE nan` and `ESTIMATE inf` do parse — Rust's `f64` accepts both — and
serde_json writes a non-finite float as `null`, so the browser is handed the same missing
price by a different road; and `ESTIMATE -5` parses cleanly and puts a negative number on
the go button, which is worse than a dash, because a dash says the price is unknown and
`-$5.0000` says something false. All four end at the same place: a waiting job the browser
cannot price. The brain prints `{usd:.4f}` and would have to be broken to send any of
them, which is the point — the engine's job is not to assume the brain is well, and the
one line in this system that stands between a model and a call is not the place to start.
**Change:** one function, `price(rest) -> Option<f64>`, which parses the text after
`ESTIMATE ` and returns it only when it is finite and not negative. `estimate()` reads
through it, so a log already carrying a bad line reads as no price rather than a wrong
one. The park site reads through it too, before it writes anything: a line whose price
`price` refuses is not appended and not parked on — it fails the job, quoting what the
brain actually said, and `supervise` kills the child on the way out, so nothing is read.
Only when there is a price does the log line go in, and that write is checked rather than
discarded — if the quote cannot be recorded, the job fails instead of parking, because a
price nobody can read back is not a shown cost. `append` keeps its swallowed error where
`drain` uses it: a dropped line of stderr is a dropped line of stderr.
**Acceptance:** WHEN the brain prints an `ESTIMATE` line carrying anything but a finite,
non-negative number THEN the job SHALL end `failed` with the offending text in its reason,
SHALL NOT reach `waiting`, and SHALL book no spend. WHEN the quote cannot be written to
the job's log THEN the job SHALL fail rather than park. WHEN the price is good THEN the
job SHALL park exactly as it does today.
**Verify:** a fake brain per bad line — `abc`, `nan`, `inf`, `-5` — each asserted to reach
`failed` and never `waiting`, and asserted to have spent nothing; the existing park and go
tests still green, which is what says the good path did not move; every new assertion
broken on purpose once and seen to fail.
**Must not:** move the price into a column of its own. The log is where the brain's own
words live and `estimate()` reading them back is the design, not the bug; what is being
fixed is that the engine never looked at them before acting on them. Do not touch the UI —
S-36 already draws this state correctly and will keep working when it stops arriving. Do
not change what the brain prints, do not add a validation to the Python side, and do not
touch `drain` or the stderr path.

**Files (as built):** `engine/src/jobs.rs`, `engine/tests/jobs.rs`, and the bug log entry
that came with the spec entry. No brain and no UI, and 36 tests in `jobs.rs` became 43.

**Learned.**

*Three of the four ways in needed nothing to go wrong.* The bug log had one entry and it
was about a discarded write error, which is the kind of bug that needs a bad day to
happen. Reading for the fix turned up three more that need only a line: a number that does
not parse, a number that parses to something serde_json cannot write, and a number that
parses and serialises perfectly and is simply wrong. The one in the log was the rarest of
them. A bug found by reading the code and a bug found by watching it fail are different
sizes, and the second is usually a corner of the first.

*`nan` is caught by the comparison, not by the finiteness check.* Breaking `price` down to
`usd >= 0.0` alone reddened one test out of the four bad quotes — `inf` — because `NaN >=
0.0` is already false, and so is `-inf >= 0.0`. The two halves of that condition overlap
almost entirely and neither is redundant: `is_finite()` alone lets `-5` through and `>=
0.0` alone lets `inf` through. Someone tidying that line to one comparison would keep
three of the four cases and lose the fourth in silence. The break said so; reading it
would not have.

*The self-review found the one that mattered.* The failure reason quotes what the brain
printed, and `finish` appends that reason to the job's log — so the first version of this
step wrote unscrubbed brain output into the log, on the exact path taken when the brain is
behaving strangely enough to print something other than a price on a line it holds the
keys to write. Every test was green when that was true. The fourth Must-never says never
print a key to a log, and it was the diff that said it, not the suite.

*A control can be right and untestable at the same time.* The checked log write is the
half of this step that closes the original bug-log entry, and breaking it back to the
discarded error left all forty-three tests green. Nothing in this repository can make
SQLite fail, so there is no test to write without a fault-injecting `Db` first. It stays
in — a quote that is not on record is not a shown cost — and it stays unproven, which is
a different thing from untrue and is written here so nobody reads the green suite as
covering it.

**Not done:** the checked write has no test, as above; proving it needs a `Db` that can be
told to fail, which is a step of its own and touches every handler that swallows a write.
The price is still a line in a log rather than a column, by this step's own Must-not — the
state is now unreachable rather than impossible, and the difference is one guard. Nothing
validates the `ESTIMATE` line on the Python side, so a brain that computes a bad price
still gets as far as the engine before anything says so; that is the right side for the
check to live on and the wrong side for the bug to be found on. And there is still no
cancel for a parked job, which S-36 left open and this step did not reach.

### S-38 — The second click has a no ☑ [Rust] (PR #39, 70bd768)
**PR:** one. **Depends on:** S-37, S-36, S-33, S-22, S-13.
**Files (as built):** `engine/src/jobs.rs`, `engine/src/server.rs`,
`engine/tests/jobs.rs`, `ui/src/api.ts`, `ui/src/index.css`,
`ui/src/patterns/Wizard.tsx`, `ui/src/patterns/Wizard.test.tsx`,
`docs/backlog/bugs.md`. No brain.
**Today:** the two-click rule has a yes and no no. S-22 built the park, S-36 made the
browser refuse to draw a go it cannot price, and S-37 made the engine refuse to park on a
price it cannot read — all three about the click that spends. None of them is about the
person who looks at the figure and decides against it. That person's only move is to close
the tab, and closing the tab does nothing: the job stays `waiting`, holding one of the
engine's four slots, until `GO_WAIT` kills it half an hour later. The engine already knows
this is wrong and says so twice. `POST /api/patterns/label` refuses the fifth job with
*"finish or abandon one first"*, naming a remedy that does not exist; and the wizard's own
hint tells the analyst that "the engine drops it within the half hour", which is the
product asking someone to wait out a timer rather than offering them a button. Four closed
tabs is a labelling feature that is refused for thirty minutes having read nothing.
**Change:** the parked job's channel carries a verdict rather than a signal. `Jobs::go`
sends the yes it always sent; a new `Jobs::stop` sends a no, and both take the sender out
of the map under the same lock, so a go and a stop race the way two gos already do — one
of them wins and the other finds nothing. `park` reports which of the three happened, and
a no ends the same way a timeout does: the child is killed with its stdin still open, it
has read nothing, and the row is `expired` — whose own definition is already *"killed
unspent. Not a failure: there is nothing wrong with walking away from a quote."* Only the
reason line differs, because "nobody approved the price in time" is not what happened when
somebody declined it in four seconds. `POST /api/jobs/{id}/stop` mirrors `/go` exactly,
409 and all, and the wizard grows a second button beside the go that calls it and puts the
step back where it was before the quote.
**Acceptance:** WHEN a parked job is sent a stop THEN it SHALL end `expired` with a reason
saying it was turned down, SHALL book no spend, and SHALL free its slot at once. WHEN a
stop names a job that is not parked THEN it SHALL answer 409, as `/go` does. WHEN a go and
a stop reach the same job THEN exactly one SHALL take effect. WHEN the analyst declines a
quote in the wizard THEN the run SHALL return to the state it was in before the quote, and
a new quote SHALL be startable without waiting.
**Verify:** engine — a parked job stopped and seen to reach `expired` with nothing booked
on the row, the day, or the ledger; a stop against a finished job answered 409; a stop
after a go, and a go after a stop, each refused; `live_jobs` seen to fall back below
`MAX_LIVE` immediately after a stop, which is the whole point of the step. UI — the
decline button asserted to appear only while a job is parked, to call the route, and to
leave the wizard able to price again; and asserted **not** to be the button that spends.
Every new assertion broken on purpose once and seen to fail.
**Must not:** add a `stopped` status. `expired` is documented as a walk-away that cost
nothing, which is exactly what this is; a second status that every reader would treat
identically and that differs only in how fast it arrived is a column for a sentence, and
the reason line is where that sentence belongs. Do not make the stop kill anything but a
parked job — a `running` job has already spent, and stopping it would be a refund the
engine cannot give. Do not touch the brain, which never learns the difference: it is
killed with its stdin open either way. Do not add a resume; a declined quote is priced
again from the top, because the selection may have moved and S-33 exists for that reason.

### S-39 — A cost that is not counted ☑ [Rust] (PR #40, e96a59e)

**PR:** one. **Depends on:** S-38, S-37, S-22, S-13, D-8.
**Files:** `engine/src/db.rs`, `engine/src/jobs.rs`, `engine/tests/jobs.rs`. No brain, no UI.

**Why:** `finish` closes every job out, and the comment above it states the invariant its
ordering exists to hold: *"the spend is written before the status, so a job that reads
`done` is a job whose cost has already been counted against its org."* The ordering is
right and the next three lines throw it away — `let _ = db.add_spend(...)` and then `let _
= db.finish_job(...)`, unconditionally. A failed spend does not stop the status being
written, so the row reads `done`, carries its `cost_usd`, and the ledger never hears about
it. That would be a wrong figure on a report if the `spend` table were read by a report.
It is read by one caller: `sync.rs:222` computes `let left = opts.cap_usd -
db.spend_on(&now()[..10], org.id)?`, which is the whole of the daily cap. One line writes
that table and one line reads it, and the write's error is discarded. So a lost spend
means every later run that day sizes itself against a ledger that is short, and the hard
USD cap is exceeded by exactly the money already spent — quietly, with the job that spent
it reading `done` and looking correct. That is the second Must-never, and the same
discarded error also leaves a job whose close fails sitting `running`, holding one of
`MAX_LIVE` slots that S-38 just went to the trouble of handing back.

**Change:** one database call closes a job. `Db::finish_job` grows the booking it was
always paired with and does both writes inside a transaction, so *done implies booked*
holds by construction rather than by the order of two statements that can fail
separately — either the ledger and the row both move or neither does. `finish` checks the
result. A close that fails leaves the row exactly as it was, which is `running`: an
unfinished job is a truthful thing to be, it is swept to `expired` by
`abandon_live_jobs` at the next boot, and it is never a `done` that nobody paid for. The
failure is reported the only two ways left when the database is the thing that is broken —
appended to the job's log on a best-effort basis, and printed to stderr, which is where
`cli.rs` already sends what the operator needs to see.

**Test seam:** none is built. A trait-shaped `Db` that can be told to fail was named as a
step of its own in S-37 and again in S-38, and it is not needed: SQLite can be told to
fail by SQL. `CREATE TRIGGER … BEFORE INSERT ON spend BEGIN SELECT RAISE(ABORT, …); END;`
makes exactly one table's writes fail, on a real connection, with a real `rusqlite::Error`
on the real path — and `serve_with(brain, fill)` already hands a test the `Db` before the
server boots. The fault is one statement in a closure the harness already has.

**Acceptance:** WHEN the spend write fails THEN the job SHALL NOT be recorded `done`, and
the row SHALL carry no cost the ledger has not counted. WHEN the spend write succeeds and
the status write fails THEN neither SHALL be visible, so the ledger never runs ahead of the
row either. WHEN a job is closed normally THEN the ledger and the row SHALL move together
and `spend_on` SHALL report the cost, as today. WHEN any close fails THEN the reason SHALL
reach the operator.

**Verify:** engine — a labelling job run to completion against a `spend` table that
refuses inserts, asserted to leave a row that is not `done` and a `spend_on` of 0.0, with
the two never disagreeing; the mirror case, a `jobs` table that refuses the close, asserted
to leave `spend_on` at 0.0 rather than booked-and-unrecorded; the ordinary path asserted
unchanged, both figures present; and S-37's checked log write finally proved with the same
trigger on `jobs`, retiring the "right and unproven" note that step and S-38 both carry.
Every new assertion broken on purpose once and seen to fail.

**Must not:** add a retry. A database that is refusing writes is not fixed by being asked
twice, and a retry loop inside `finish` holds the `Db` mutex while it sleeps, which stops
every other handler. Do not invent a status for this — S-38's lesson stands, and `running`
is already the true word for a job that was not closed. Do not widen to the other
swallowed writes in the tree: `server.rs:71`'s `abandon_live_jobs` is the recovery path
for this failure and deserves its own reading, not a rider on this one. Do not make
`spend_on` fail closed when it suspects a gap; it cannot suspect one, and a cap that
refuses to spend on a hunch is a different feature.
**Files (as built):** `engine/src/db.rs`, `engine/src/jobs.rs`, `engine/tests/jobs.rs`. No
brain, no UI. 246 → 250 engine tests; `tests/jobs.rs` 47 → 51.

**Learned:**

*The comment was the bug report, for the second step running.* S-38 found a missing feature
by reading the strings the product printed at people. This one was found by reading a doc
comment the code printed at itself: *"the spend is written before the status, so a job that
reads `done` is a job whose cost has already been counted."* The ordering it describes is
real and deliberate, and the two `let _ =` beneath it make the conclusion false. A comment
that states an invariant is a claim that can be checked against the lines under it, and
checking it is cheaper than deriving the invariant from scratch. Both of the last two steps
came out of somewhere the codebase had already written down what it was supposed to do.

*One writer, one reader, and a discarded error between them.* What made this a Must-never
break rather than a reporting bug is that the `spend` table has exactly one writer
(`jobs.rs`) and exactly one reader (`sync.rs:222`, the daily cap). Nothing else would ever
notice the gap, so nothing else would ever correct it, and the failure mode is a cap that
is silently higher than the operator set — the quietest possible form of the second
Must-never. Counting the writers and readers of a piece of state is a fast way to tell a
wrong number from an unsafe one.

*The fault seam did not need building, and had been priced as a step twice.* S-37 said
proving its checked write needed "a `Db` that can be told to fail, which is a step of its
own and touches every handler that swallows a write," and S-38 repeated it. Both were
wrong about the size. SQLite can be told to fail by SQL — `CREATE TRIGGER … BEFORE INSERT
ON spend BEGIN SELECT RAISE(ABORT, …); END;` fails one table's writes on a real connection
with a real `rusqlite::Error` on the real path — and `boot`'s `fill` closure already handed
a test the database before the server started. The seam was one statement in a hook that
had existed since S-22. Twice an estimate was made by imagining the shape of the solution
(a trait, a mock, every call site) rather than by asking what the smallest thing that could
produce the failure was, and twice it came out an order of magnitude high.

*Ordering two writes is not the same as making them one.* The original code had the right
idea — spend first, status second, so a crash between them leaves the ledger ahead rather
than behind — and that reasoning only holds if the first write cannot fail on its own.
Inside a transaction the invariant needs no reasoning at all: both land or neither does,
and nobody maintaining this has to remember which order was the safe one.

*A green break is not always an untested control.* Break 5 dropped the `cost_usd > 0.0`
guard and nothing reddened, which looks like the finding S-37 and S-38 both ended on. It
is not: a zero-dollar spend row changes no sum, no `spend_on`, and no cap, so the guard
saves a pointless row and guards nothing. The distinction matters, because "unproven
control" is a debt and "untested optimisation" is not, and treating the second as the first
is how a test suite fills up with assertions about things that cannot go wrong.

**Not done:** `server.rs:71`'s `let _ = db.abandon_live_jobs(...)` is still swallowed, and
it is now the recovery path for the failure this step created a truthful state for — a row
left `running` is only rescued if that sweep works, and if it does not the job holds one of
`MAX_LIVE` slots forever, which is the bug S-38 fixed arriving by another road. It has a
seam now, so it is a small step rather than a large one. S-38's other unproven control —
`park` marking a declined job `running` for the millisecond before `finish` overwrites it —
is untouched, because that one needs a clock the test owns rather than a database that can
fail; it is the last of the two, and it is the smaller. Nothing prunes the `jobs` table or
the `spend` table. And the operator only learns about a failed close from stderr and a job
log nobody is watching; there is no place in the UI where "this job did not close" is
visible, which is the difference between recording a failure and reporting one.

### S-40 — The sweep that could not run says so ☑ [Rust] (PR #41, c261fd6)

**PR:** one. **Depends on:** S-39, S-38, S-22.
**Files:** `engine/src/server.rs`, `engine/tests/jobs.rs`. No `db.rs`:
`abandon_live_jobs` already returns the thing this step stops throwing away. No brain, no
UI.

**Why:** `App::new` clears whatever the last process left live, and the comment above the
call already states what happens if it does not run — *"Left alone, four abandoned
`waiting` rows would count against the live cap for ever and no job would ever start
again."* The line beneath that comment is `let _ = db.abandon_live_jobs(...)`. The one
operation whose failure this file has already written down as permanent is the one whose
failure nobody is told about.

It is permanent because `live_jobs` counts rows and not children: `server.rs:667` refuses
a fifth job by asking the `jobs` table how many read `running` or `waiting`, so four rows
left by a dead process are four slots gone. They stay gone across restarts, because the
next boot runs the same sweep against the same database and discards the same error. S-38
spent a whole step giving a stuck job a way out, and a ghost row has none: `stop` reaches
the in-memory registry, and a row whose process is gone is in no registry. What the
operator sees is every plan, clarify, label, synthesize and ask answering 429 with
*"finish or abandon one first"* — advice that cannot be taken, about jobs that do not
exist. Everything else goes on working, which is exactly why it would not be noticed.

This is also the last one. Every other `let _ =` in the tree is deliberate and stays:
opening a browser (`server.rs:137`), `launchctl bootout` before an install that has not
happened yet (`schedule.rs:224`), killing a child that may already be dead
(`jobs.rs:387`), joining a logger thread (`jobs.rs:507`), and the three job-log appends
S-39 documented as best-effort because the log lives in the database that just failed.
After this step, nothing is being ignored that costs anything.

**Change:** the sweep is checked and what its failure costs is said. A named function does
it — `sweep_abandoned(&db) -> Option<String>`, returning the sentence the operator needs
rather than a `Result`, because the thing worth proving here is not that SQLite can fail
but what the product says when it does. `App::new` prints that sentence to stderr, which
is where `cli.rs` already sends what the operator has to see, and goes on to serve. The
sentence names the consequence and not only the error: the rows were not cleared, they
still count against the limit, and new jobs may be refused until the database is writable
and graphify is started again.

Serving anyway is the existing policy and it is kept, because it is right. The failure
costs one feature — the job queue — and charts, sync, patterns and settings all read other
tables and are unharmed; refusing to boot would turn a partial outage into a total one on
the evidence of a single `UPDATE`. The comment was right about the policy and wrong only
in being silent about it.

**Test seam:** the one S-39 built, unchanged. `boot`'s `fill` closure runs before
`App::new`, so a trigger installed there is already in place when the sweep runs. It must
fire on a column the sweep writes and S-39's triggers do not: `abandon_live_jobs` sets
both `status` and `finished_at`, `NO_CLOSE` already takes `finished_at`, so this one takes
`status` and the two stay separable.

**Acceptance:** WHEN the sweep fails THEN the server SHALL still serve every route that
does not depend on it. WHEN the sweep fails THEN the operator SHALL be told in one
sentence that names the consequence — slots held, jobs refused — and not only the SQLite
error. WHEN the sweep fails THEN the rows it could not clear SHALL still be readable
through `GET /api/jobs/{id}`, so the old comment's claim that they are "visible in the API
either way" is proved rather than assumed. WHEN the sweep succeeds THEN nothing SHALL
change, including the absence of any new output.

**Verify:** engine — `sweep_abandoned` over a `jobs` table that refuses the update,
asserted to return a sentence naming the live limit; the same database booted into a
server and asked for `/api/orgs`, asserted 200; a stale row asserted still `running` and
still readable through the API after that boot; the ordinary case asserted to return
`None`, with S-22's existing dead-engine sweep test left green. Every new assertion broken
on purpose once and seen to fail.

**Must not:** refuse to boot — see above; the sweep is one feature's recovery, not the
product's. Do not retry: S-39's reasoning holds, a database that is refusing writes is not
fixed by being asked twice. Do not print on success — a line on every restart with a live
job is noise, and the rows are already visible as `expired`. Do not touch the other
`let _ =` sites listed above; they are deliberate and the survey exists so that stays
decided. Do not make `live_jobs` cleverer by cross-checking the registry — a count that
second-guesses the table is a different feature and a worse one. Do not add a
`#[cfg(test)]` module to `src/`; there are none, and the library target exists so
`engine/tests/` can reach what it needs.
**Files (as built):** `engine/src/server.rs`, `engine/tests/jobs.rs`. No `db.rs`, no
brain, no UI. 250 → 253 engine tests; `tests/jobs.rs` 51 → 54.

**Learned:**

*The comment was the bug report, for the third step running.* S-38 read the strings the
product printed at people, S-39 read a doc comment the code printed at itself, and this one
read the comment above the call — which named the exact consequence of the failure on the
very next line it then discarded. Three steps out of one habit. What the habit actually is:
a comment that states a consequence is a claim, and the code beneath it either upholds the
claim or it does not, and checking which is cheaper than deriving the consequence from
scratch. The codebase had already done the hard thinking each time; it just had not
finished the sentence.

*A survey is what makes a step complete rather than arbitrary.* Before writing this, every
`let _ =` in the tree was listed: eight of them, and after this one, seven that are
deliberate — a browser that will not open, a `launchctl bootout` for something not yet
installed, a child that may already be dead, a logger thread being joined, and three
job-log appends whose log lives in the database that just failed. Without that list this
step is "fix one more swallowed error and probably find another next week." With it, the
step has an end: nothing is being ignored that costs anything. The survey took one `grep`
and it is written into the spec so it stays decided.

*Returning the sentence instead of the `Result` is what made the report testable.* The
easy shape is `Result<usize>` at the call site and a `format!` inside `App::new`, and then
the only thing a test can reach is that SQLite failed — which was never in doubt. Moving
the sentence into a named function put the part that actually matters, what the operator
is told, somewhere an assertion can read it. Break 2 proves the difference: a version that
prints the rusqlite error and nothing else passes every behavioural test and fails the one
that asks whether anyone would understand it.

*The failure had to be tested for what it costs, not only for what it breaks.* The boot
test asserts three things at once — the 429 arrives, `/api/orgs` still answers, and the
rows the sweep could not clear are still readable. Together they are the argument for the
policy: the queue is gone, the product is not, and the state is inspectable. Any one of
them alone would have been a weaker test of a decision that was really about proportion.

*Break 5 reddened a test from S-22.* Pointing the sweep at a status that does not exist
broke the new assertions and the eighteen-step-old `a_job_left_running_by_a_dead_engine_
does_not_block_the_next_one`. That is the useful signal that the new tests are not a
restatement of the old one: S-22 proves the sweep works, S-40 proves what happens when it
does not, and only a break that removes the sweep entirely hits both.

**Not done:** the wiring itself is unproven. The tests reach `sweep_abandoned` and they
reach the server, but nothing asserts that `App::new` actually prints — capturing an
in-process `eprintln!` from an integration test is not worth what it would cost, and break
3 shows the boot test catches a wrong policy there, which is the part that matters. The
report still only reaches stderr: there is no place in the UI where "the queue is held by
rows from a dead run" is visible, which is S-39's unfinished sentence arriving again and is
now the same gap for two different failures — it wants one notice mechanism, not two
messages. S-38's last unproven control, `park` marking a declined job `running` for the
millisecond before `finish` overwrites it, is still untouched; it needs a clock the test
owns rather than a database that can fail, and it is now the only one left. Nothing prunes
the `jobs` table or the `spend` table. And the 429's own wording is still *"finish or
abandon one first"* without saying where — true when the queue is genuinely full, and it
is the sentence a person reads in both cases.

### S-41 — One place the failures are visible ☑ [Rust] (PR #42, 35cb904)

**PR:** one. **Depends on:** S-40, S-39, S-38.
**Files:** `engine/src/notices.rs` (new), `engine/src/lib.rs`, `engine/src/server.rs`,
`engine/src/jobs.rs`, `engine/tests/jobs.rs`, `ui/src/api.ts`, `ui/src/Notices.tsx` (new),
`ui/src/Notices.test.tsx` (new), `ui/src/App.tsx`, `ui/src/index.css`. Not `sync.rs`: the
daily keeps the signature it has, for the reason below.

**Why:** two steps running have ended on the same unfinished sentence. S-39 made a failed
close say so and S-40 made a failed sweep say so, and both say so to stderr — which is
nowhere, in a product whose whole shape is a browser tab somebody left open. The person who
needs to know that the queue is held by rows from a dead run is the person looking at the
screen, and what that person is shown instead is a 429 saying *"finish or abandon one
first"* about jobs that do not exist.

They are one class, not two. Both are the database refusing a write to `jobs`, and that
settles where a notice can live: **a notice about a failed write cannot be written to the
database that failed the write.** There is no table for this. The board is in memory and
lasts as long as the process.

Which has a second consequence, and it is the good one. Notices do not survive a restart —
and that is right rather than a limitation, because the remedy the sweep's own sentence
names *is* a restart, and a restart re-runs the sweep, which either clears the rows and the
notice is gone truthfully or fails again and the notice comes back. A board that cannot go
stale needs no dismiss button. The restart is the dismiss button.

The one thing that makes any of this reachable: both failures are *write* failures. Login,
charts and this route all read, so they all still answer while the queue is dead. That is
why the notice can be shown at all, and it is the same asymmetry S-40 leaned on when it
decided to serve anyway.

**Change:** `notices.rs` holds `Notices`, a `Mutex<VecDeque<Notice>>` with `push(&self,
text)` and `all(&self) -> (Vec<Notice>, usize)` — the kept list newest first, and how many
were dropped. `Notice` is `{ at, text }` and nothing else: no id, no severity, no source. A
database refusing every write closes every job with a failure, so the board is bounded at
twenty and reports what it dropped rather than truncating in silence; a swallowed count is
the exact thing this register has spent three steps taking out of the tree.

`App` gains `notices: Arc<Notices>`. `App::new` pushes the sweep sentence as well as
printing it. `start` takes the handle and hands it to `supervise` and on to `finish`, which
pushes the close failure. `run_blocking` keeps its signature and makes its own board, the
way it already makes its own `Jobs`: it is `graphify sync` on a schedule, no browser is
attached to that process, nobody can read a board it takes with it when it exits, and
`cli.rs` already prints what that operator sees.

`GET /api/notices` goes behind the same gate as everything else and answers
`{"notices": [...], "dropped": n}`.

The close's own sentence gains the consequence S-40 says it should have had, because it is
being put in front of a person now: *"could not close this job out: {e}"* names the error
and not the cost. The cost is that the job stays `running`, holds one of the four slots,
and holds it until a restart sweeps it.

On the UI side, `Notices` is a banner under the header and above the error line, on every
screen, because an outage is not a property of the screen you happen to be on. It polls
every thirty seconds: a close that fails while somebody is watching has to arrive without a
reload, and the condition is not urgent to the second — it lasts until a restart either way.

**Test seam:** S-39's triggers, a third time and unchanged. `NO_SWEEP` for the boot notice,
`NO_CLOSE` for the job notice. Nothing new is needed, which is the third step in a row that
has been true.

**Acceptance:** WHEN the sweep fails THEN `GET /api/notices` SHALL answer with a notice
naming the consequence and not only the error. WHEN a close fails THEN a notice SHALL name
the job and what holding it costs. WHEN neither has failed THEN the route SHALL answer an
empty list and a zero. WHEN more notices arrive than the board keeps THEN the response SHALL
say how many it did not keep. WHEN there are notices THEN the banner SHALL be on screen
whichever screen is showing, and what was dropped SHALL be on it. A notice SHALL never carry
a key or a line the brain wrote.

**Verify:** engine — the board's cap and its dropped count directly; a server booted over a
`jobs` table that refuses `status` writes, then asked for `/api/notices`; a job run to a
close that refuses `finished_at`, then the same route; a clean boot asserted empty. ui — the
banner with none, with one, and with more than the board kept. Every new assertion broken on
purpose once and seen to fail.

**Must not:** put the board in the database; that is the one storage the failure has already
taken away. No dismiss, no acknowledge, no read-and-unread — the condition is true until it
is not, and the restart ends it. No severity levels, no notice ids, no source field, and no
third caller: two failures have a mechanism, and a general place to log anything is a
different product and a worse one. Nothing the brain wrote and no secret goes into a notice;
both producers pass rusqlite's own words about the engine's own statements, and that is all
they pass. No websocket and no SSE behind a banner that changes twice a year. Do not fail
the page on it: a notices request that does not answer leaves the banner as it was and puts
nothing on the error line — the route being unreachable is not itself news, and that line is
for requests a person made.
**Files (as built):** as listed, plus `engine/tests/serve.rs` — the gate test belongs where
a server with a password already exists, not where one is invented for it. 253 → 258 engine
tests; `tests/jobs.rs` 54 → 59. 41 → 46 ui tests.

**Learned:**

*The cause decided the storage, and the storage turned out to be the feature.* The board
could not be a table, because both things that push to it are the database refusing a
write; that is a constraint, and it was accepted rather than worked around. What fell out
of it is the part worth keeping: a board that lives for the life of the process cannot go
stale, because the remedy its own sentence names is a restart and a restart re-runs the
sweep. So there is no dismiss button, no acknowledged flag, no read-and-unread, and none of
them are missing. The restart is the dismissal. Half the features this step did not build
were ruled out by one sentence about where the failure was.

*Clippy's argument limit found the abstraction, and S-39's precedent said which way to go.*
Adding the board pushed `start` and `finish` to eight arguments each. The cheap answer is
`#[allow(clippy::too_many_arguments)]`; S-39 had already refused it once, deriving the day
from `finished_at` rather than passing both. The same answer worked here and is better than
either: `Records` bundles the row and the board because they are one idea — the two places
a job's ending is written down — and it names that idea in a file that was carrying it
implicitly. A lint about argument count is sometimes a lint about a missing noun.

*The third step running that needed no new test harness.* S-39 built the `RAISE(ABORT)`
trigger seam, S-40 reused it, and this step used two of its triggers unchanged. The
estimate at the time was a trait-based mock of `Db`; what it took was four lines of SQL.
The seam has now paid for itself three times, which is the argument for spending a step's
budget on one rather than on the feature it was in the way of.

*The one hazard in the diff was not in the feature.* Self-review found `finish` pushing to
the board while still holding the database lock — safe, because nothing anywhere takes the
board first and the database second, but safe by an invariant nothing had written down. The
comment is the change; the code was already right. Worth noticing that the review caught a
lock order and not a missing assertion, which is the kind of thing the tests could not have
found.

*One break reddened the run without reddening a test, and it is recorded that way.* Break 8
— rethrowing instead of swallowing a failed notices request — fails CI through an unhandled
rejection, not an assertion, because the assertion's claim (the page is unaffected) is true
either way. It is a real red and a weaker one than the other seven, and saying so is worth
more than a break table with eight tidy rows.

**Not done:** the banner polls, which is the crudest thing that works and is the right
crudeness for something that changes twice a year; nothing pushes. The `eprintln!` wiring
S-40 left unproven is still unproven, and the board now covers what that gap actually cost,
so it is less worth doing than it was. Nothing prunes the `jobs` or `spend` tables. S-38's
`park`/`running` control is still the last unproven one and still needs a clock the test
owns. The 429's own wording still says *"finish or abandon one first"* without saying
where — and now there is a banner it could point at, which makes that a smaller step than
it was yesterday. `run_blocking` fills a board nobody reads: honest, documented, and still a
shape that would mislead a reader who found it before the comment.

### S-42 — What a declined job never did ☑ [Rust] (PR #43, 9b302af)
**PR:** one. **Depends on:** S-38, S-39. **Files:** `engine/tests/jobs.rs`. No engine
source, no brain, no UI: the control this step is about is already written and already
right, and what is missing is the sentence that says so.
**Today:** `park` carries a comment — *"Only a go changes the row"* — and nothing checks
it. Three steps running have called it the last unproven control here and deferred it for
the same stated reason: that it "needs a clock the test owns", the window in question being
the millisecond between a decline and the `expired` written over it. That reason is wrong
twice. It is wrong about the window, because `begin` passes `RUNNING` to `create_job`, so
every job is `running` from the moment it exists and stays that way for as long as the brain
takes to quote — not a millisecond, and not a defect either, because `running` is documented
as *"the job is alive and its subprocess is working"* and it is. And it is wrong about the
clock, because the claim is not about what the row said at some instant. It is about which
statements ran, and a database can be asked that directly.
**Change:** nothing in `engine/src`. A trail on the test side — one table and two triggers
installed by `boot`'s `fill`, an `AFTER INSERT` and an `AFTER UPDATE OF status` on `jobs` —
records every status a job is ever written, in order, and the tests assert the whole history
instead of polling the current one. That is S-39's seam a fourth time and for the opposite
purpose: `RAISE(ABORT)` makes a write fail, and this makes a write remembered.
**Acceptance:** WHEN a parked job is turned down THEN its history SHALL be `running`,
`waiting`, `expired` — `running` exactly once, and before the price was ever shown. WHEN a
parked job is left to time out THEN its history SHALL be those same three. WHEN a parked job
is told to go THEN its history SHALL be `running`, `waiting`, `running`, `done`. WHEN a job
of a kind that never parks runs THEN its history SHALL be `running`, `done`.
**Verify:** the go case is not decoration and is named as the guard it is — a trail that
records nothing would pass all three of the others, so the one history that must contain a
`running` after a `waiting` is what proves the recorder can see one at all. Every new
assertion broken on purpose once and seen to fail; the file green afterwards.
**Must not:** add a seam to `engine/src/` for this. The trail belongs in the test file
because the claim is about statements SQLite already sees, and a production hook that exists
only so a test can watch is the mock this seam was built to avoid. Do not turn the
`recv_timeout`/`try_recv` race in `park` into an assertion: a go landing in the channel while
the wait is timing out does need a clock the test owns, and it is a different thing from the
control this step closes.
**Files (as built):** as specified — `engine/tests/jobs.rs` and nothing else. 258 → 262
engine tests; `tests/jobs.rs` 59 → 63.

**Learned:**

*A deferral note is quoted forward, not re-derived, and this one had been wrong since it
was written.* Three steps carried *"it needs a clock the test owns"* into their Not-done
without anyone reading `begin` again. Both halves were wrong. The window it named — a
declined job marked `running` for a millisecond — does not exist, because `park` writes
`running` on the go and on nothing else; the `running` a declined job really has is the one
every job is born with, it lasts as long as the brain takes to quote, and it is exactly what
the word is documented to mean. And no clock was needed, because the claim was never about
what the row said at an instant. The cost of the mistake was three steps of a debt that took
one to close, and the lesson is cheap: before doing a deferred thing, re-read the code the
deferral was about rather than the sentence about it.

*A claim about timing is usually a claim about statements.* "Never `running` again after the
price is shown" cannot be polled at all — sampling can fail to see a state and prove
nothing — but it is exact as a question about which writes happened, and SQLite already sees
every one of them. Turning the first form into the second is what removed the clock, the
flake, and the seam in `engine/src` all at once.

*The seam's fourth use inverted its sign.* S-39 built `RAISE(ABORT)` to make a write fail;
S-40 and S-41 reused it for that. This step used the same trigger mechanism to make a write
*remembered* instead. Four lines of SQL either way, and the second use was not anticipated
when the first was built, which is the ordinary argument for a seam made of the database's
own features rather than of a trait the code has to carry.

*Three of the four assertions are about something not being there, which is why the fourth
is the load-bearing one.* A trail that recorded nothing passes "no `running` after the
`waiting`" every time. Break 3 — a go that never writes `running` — is what proves the
recorder can see one, and it is the reason the go case is in the file at all.

*The broadest break was the most informative.* Break 4 made jobs born `waiting` and
reddened eighteen tests, not four. That number is the finding: the initial `running` is
load-bearing across the whole file, which is precisely the fact the original deferral note
had missed.

**Not done:** the `recv_timeout`/`try_recv` race in `park` — a go landing in the channel
while the wait is timing out — is untouched, and it is the one thing here that really does
need a clock the test owns. It is what the register should have been pointing at for three
steps, and now it is the only unproven control left. The trail is test-side and nothing in
the product records a job's transitions, so an operator looking at a real job still has a
status and a log and no history between them. The banner still polls and nothing pushes.
S-40's `eprintln!` wiring is still unproven. Nothing prunes the `jobs` or `spend` tables.
The 429 still says *"finish or abandon one first"* without saying where.


### S-43 — The removal and the send are one decision ☑ [Rust] (PR #44, 45fec76)
**PR:** one. **Depends on:** S-38, S-42. **Files:** `engine/src/jobs.rs`. No brain, no UI,
and no new API: what changes is the width of one lock and what the module can be asked to
prove about itself.
**Today:** `tell` states its invariant in a comment — *"the removal and the send are the
same decision: whoever takes the sender out of the map is the one call that gets to answer
this job"* — and then writes it as two. `self.lock().remove(&id)` drops the guard at the end
of that statement, and the send happens with the map unlocked. `park`'s salvage takes the
lock in between: on a timeout it takes the sender back and looks in the channel once more,
so a click that has removed the sender and not yet sent leaves `park` an empty map and an
empty channel. `park` returns `None`, `supervise` kills the child and writes `expired`, and
`go_job` has already answered 200 `{"status": "running"}`. Nothing is read and nothing is
spent — the money is never at risk here — but the analyst is told a run started that never
did, and the product broke a promise it had already made in an HTTP response. This is the
race three steps called the only one that needs a clock the test owns. It does not need one
either. It needs the two statements to be one.
**Change:** hold a single guard across both, so the map is never seen without a job whose
verdict has not been sent. The send cannot block under it: the channel holds one and takes
at most one, because the sender is removed from the map by whoever sends, so there is no
second send to fill it. That makes `park`'s two outcomes exhaustive — either `park` wins the
lock, takes the sender, and every later click is refused with the 409 it already returns; or
the click wins it, and the verdict is in the channel before `park` can look. There is no
third.
**Verify:** the first `#[cfg(test)]` module in `engine/src`. The invariant is about a
private map and a private channel and cannot be reached from `engine/tests/`, and this is
not the seam S-42 refused: the shipped binary is unchanged, nothing in the production API
grows a hook, and the module is testing its own inside. The test spins rather than sleeps —
it looks for the first instant another thread can hold the lock and not find the job, and
asserts the verdict is already in the channel by then. Under the fix that instant is after
the send by construction, so the test cannot flake; the two-statement `tell` restored is
what has to redden it.
**Acceptance:** WHEN a click takes a parked job out of the waiting map THEN its verdict
SHALL already be in that job's channel by the first moment any other thread can hold the
map lock. WHEN `go` returns `true` THEN the parked child SHALL be told to go rather than
expired. WHEN `park` has given up and taken the sender back THEN a later click SHALL be
refused rather than accepted and dropped.
**Must not:** sleep in the test — a window this wide is not waited for, it is spun on, and a
sleep long enough to be reliable is a test that is slow and still wrong. Do not raise the
channel's capacity or give a job a second sender: one send per channel is what makes a send
under a lock safe, and a send that could block under a lock is a deadlock. Do not change
what `/go` or `/stop` answer the browser; the response was never the thing that was wrong.
**Verify (as built):** not that. The first test built was the one specified — two threads
run at each other and the map is watched for the first instant it can be held without the
job in it — and it was wrong in the way a racing test usually is. It caught the restored bug
three runs in five at five thousand rounds, and the reshaping that was supposed to buy more
attempts bought fewer: long-lived threads and a turnstile made each round *slower*, because
a thread hammering `try_lock` starves the thread trying to `lock`. A hundred thousand rounds
did not finish inside two minutes. What shipped instead has no race in it at all. The
channel is filled before the click, so `send` blocks, and a blocked send is the gap between
the removal and the send held open for as long as the test likes: under one guard the click
is blocked still holding the map, so nobody can take it, and under two it is blocked having
let it go. Deterministic both ways, and 0.16s.
**Files (as built):** as specified — `engine/src/jobs.rs` and nothing else. 262 → 265 engine
tests, all three of them the first `#[cfg(test)]` module in `engine/src`.

**Learned:**

*A comment that states an invariant is a claim, and this one had been false since it was
written.* S-42 found a comment that was true and unchecked; this found the other kind.
`tell` said the removal and the send were the same decision and then wrote them as two
statements, and the guard between them lived and died inside the first. The two steps
together say something about where to look in a file: the sentences a module writes about
itself are the shortest list of things it has promised, and they are worth reading as a
checklist rather than as prose.

*The window was never the problem; the ordering was.* Three steps deferred this as needing
"a clock the test owns", and the second one to look at it found there was nothing to time.
The claim is about which statements run while a lock is held, and a lock is not a duration.
Turning the question from *when* to *while* is what removed the clock, the flake and the
race in one go — the same move S-42 made when it turned *when* into *which*.

*A blocked operation is a held-open gap.* The probe cannot be built out of speed, because
the gap it is about is fifty nanoseconds wide and any test that tries to arrive inside it is
a coin toss. It can be built out of a `send` that cannot complete: the channel is full, the
click is stuck mid-`tell`, and the question "can anyone else hold the map right now" is
answerable at leisure. The construction is only possible because production guarantees the
opposite — one sender per job, one send per channel — which is the same fact that makes the
send under a lock safe. The invariant and the probe for it come from the same sentence.

*A racing test is not a slow deterministic test; it is a different and worse thing.* Three
runs in five is not a break demonstration, and the instinct to fix it by buying more rounds
was wrong twice over: it made the test slower per round, and it would still only have been
probably-right. The measurement that mattered was five runs of the break rather than one.

*The vacuity guard earned its place again.* A `tell` that never removed anything would hold
the map for its whole send and pass the probe every time, having never let go of what it
never took. Break 3 reddens only `only_the_first_click_answers_a_job`, which is exactly the
shape S-42 saw: the assertions about something not being there need one assertion that the
apparatus can see something being there.

**Not done:** break 4 — deleting `park`'s salvage outright — reddens nothing in the whole
suite, and it is not fixed here. The salvage is load-bearing: without it a verdict that won
the lock sits unread in the channel and the job expires anyway. But it only ever runs in the
race it exists for, so nothing can force it without one, and that is the honest description
of the half of this control that is still unproven — not a clock problem, a reachability
one. The trail is still test-side and nothing in the product records a job's transitions.
The banner still polls and nothing pushes. S-40's `eprintln!` wiring is still unproven.
Nothing prunes the `jobs` or `spend` tables. The 429 still says *"finish or abandon one
first"* without saying where.

### S-44 — Every route the gate says it covers ☑ (PR #45, 92216f9)
**PR:** one. **Depends on:** S-19, S-42. **Files:** `engine/tests/server.rs`. No engine
change, no brain, no UI. What changes is whether the one security control in the product
can be broken without anything going red.
**Today:** `auth.rs` opens by saying what the gate is for — *"Set it and every `/api/*`
route but the login itself needs a session cookie"* — and that is true of all twenty-six of
them. What makes it true is that somebody put each `.route(...)` inside `guarded` rather
than in the router the login sits on: two builders in the same function, one indent apart,
and the difference between them is whether a stranger at the port can call it. Nothing
checks which one a route went into. Two routes have a 401 test between them — `/api/stats`
and `/api/notices` — and the other twenty-four are behind the gate because they were
remembered. The ones that would cost most are not the ones anybody would think to test:
`PUT /api/orgs/{id}/secrets/{name}` writes a provider key, and `POST /api/ask` and
`POST /api/jobs/{id}/go` are the two clicks in this product that spend money.
**Change:** nothing in `engine/src`. The claim is true today; what it does not have is a
way to stay true.
**Verify:** a test that harvests the routes out of `src/server.rs` instead of listing them.
`tests/vapi.rs` already reads a source file to hold a Must-never in place, and this reads
the same way for the same reason: a list written into the test is the router's own list
kept twice, and forgetting to gate a route and forgetting to add it to a test are one
forgetting, made once. Every `.route("/api/…", …)` line yields a path and the methods
declared on it; a path parameter becomes an ordinary segment; `/api/login` is excluded by
name and nothing else is. With no cookie, every one of them answers 401. None of the
requests carries a body, so a `Json` extractor turns every write away before its handler is
reached: this walks the whole API surface and spends nothing, writes nothing, starts
nothing.
And the vacuity guard both S-42 and S-43 needed. A harvest that matched nothing would pass
the first test perfectly, so the same list is run again with a session and must answer
anything but 401, and the harvest itself must be found to contain the routes that are known
to be there.
**Acceptance:** WHEN a password is configured THEN every route the router declares under
`/api`, except the login, SHALL answer 401 without a session cookie. WHEN a route is added
outside the gate THEN a test SHALL fail without anyone having written that route's name
into a test.
**Must not:** list the routes in the test. Touch the router, the gate, or `auth.rs` — the
control is correct and this step is about keeping it correct, not improving it. Send a body
with any harvested request: a test that walks every route in the product must not be able
to start a job or store a key. Add a logout, or an expiry — sessions dying with the process
is a decision S-19 took and this is not the step that reopens it.

**Files (as built):** as specified — `engine/tests/server.rs` and nothing else. 265 → 267
engine tests.

**Learned:**

*The checklist worked as a search, and this time the claim was true.* Reading a module's own
sentences as a list of promises turned up three kinds, not two. False since it was written
(S-43's `tell`). True and enforced by something (`vapi.rs`'s Must-never, held by a test that
greps the source; `secrets.rs`'s `expose`, held by being one word to grep for). And true and
held by nothing but memory, which is what `auth.rs`'s opening sentence was. The useful axis
is not whether a claim is true — most are — but what is holding it up, and for the one
security control in the product the answer was "somebody remembered, twenty-six times".

*A list written into a test is the same forgetting, twice.* The obvious version of this step
is a test with twenty-six routes in it, and it is worth almost nothing: the mistake it is
meant to catch is somebody adding a route and not thinking about the gate, and that person
is not going to add it to the test either. Deriving the list from the source is the only
version that covers the route which does not exist yet — which is the only route this step
is actually for.

*A no-body request is a safe probe for a whole API surface.* The gate is a layer and the
body is an extractor, so the order is gate, then extractor, then handler: a request with no
body is refused by `Json` before anything runs, and the gate has already had its say. That
is what makes it possible to walk every route in a product whose routes store provider keys
and spend money, and spend nothing. Same shape as S-43's blocked send — the property that
makes the code safe is the property that makes the probe constructible.

*A guard with one assertion has one way to be fooled.* The vacuity guard here has two halves
and the breaks proved both were load-bearing: a verb pattern that stopped matching `post`
tripped the count and not the names, and path parameters left unsubstituted tripped the names
and not the count. Neither would have been caught by the other.

*Break 1's status code is the finding.* Moving `POST /api/jobs/{id}/go` outside the gate did
not produce a 200 — it produced a 409, the route's own refusal, reached and answered for a
caller with no session. An ungated route is not primarily a data leak; it is code running for
a stranger. That one is a click on somebody else's parked job.

**Not done:** the harvest is a regular expression over one file's shape. A route reached some
other way — a `nest`, a second `merge`, a macro — would not be harvested, every test here
would stay green, and nothing would say so. The count and the names catch a pattern that
stopped matching what it used to; they cannot catch a route the pattern was never written to
see. That is the honest residue, and it is the same class as S-43's break 4: a test knows
what it looked at, not what exists.

Sessions are still unbounded and never expire — every login adds a token to a `HashSet` that
only a restart empties, and there is no logout — which is S-19's decision, deliberately not
reopened here.

One more claim came out of the checklist unresolved, worth a step of its own rather than a
line in this one: `db.rs:691` says `unchecked_transaction` is safe because "nothing else in
the tree opens a transaction", and three other helpers do. They take `&mut self` and the
`Db` is behind a mutex, so no nesting is reachable and the code is right — but that is not
the reason the comment gives, and a comment that gives the wrong reason is the thing this run
of steps keeps finding.

The rest stands: `park`'s salvage is still unreachable without a race. The trail is still
test-side and nothing in the product records a job's transitions. The banner still polls.
S-40's `eprintln!` wiring is still unproven. Nothing prunes the `jobs` or `spend` tables.

---


### S-45 — The tables the brain is allowed to write ☑ (PR #46, dae03f8)
**PR:** one. **Depends on:** S-39. **Files:** `brain/src/graphify_brain/db.py`,
`brain/tests/test_db.py`. No engine change, no UI.
**Today:** `db.py` opens by saying the brain is a guest in the engine's database and that
there are two connections and no third — `read_only` for the call data, `read_write` for
the tables the brain authors. Then it says the part that is not true:

> SQLite has no per-table permission, so "only those tables" is a promise this module
> makes and cannot enforce. What it can enforce is that the connection the call data
> arrives on is not this one.

Both halves are wrong. Python's `sqlite3` has `set_authorizer`, which is per-table
permission and is exactly the thing the module says does not exist. And the weaker promise
it falls back on — that call data does not arrive on the writable connection — is false for
three of the four commands that read call data: `label`, `synthesize` and `daily` all pull
transcripts out of `calls` over `read_write`. Only `ask` honours it, and `ask` is the one
command that never needed to write anything.

So what the writable connection can reach is the whole file. The brain writes three tables
— `patterns`, `pattern_labels`, `pattern_matches` — and the connection it writes them on
can also write `calls` and `tool_calls`, which are a client's call history; `secrets`, which
is the key store; `jobs` and `spend`, which are the two rows S-39 spent a whole step
binding into one transaction so that a job could not close without its money landing. A
second writer in another process is the shape that defeats that, and nothing today would
stop one. No brain code writes any of them. Nothing says it may not.

The docstring also lists `jobs` among the tables the brain is the author of, and
`test_read_write_writes_jobs` asserts it can write one. Neither is used: no `INSERT`,
`UPDATE` or `DELETE` anywhere in `brain/src` names `jobs`. The engine owns that row.
**Change:** `read_write` installs an authorizer that permits writes only to the three
tables the brain actually authors and denies every other write. Reads are untouched —
the brain must go on reading `calls`, `tool_calls` and `patterns` on both connections.
The list is of what is allowed, not of what is protected: S-44's lesson is that a list of
things to remember is the thing that gets forgotten, and a deny-by-default list means a
table added to the engine tomorrow is covered by nobody doing anything, while a brain
command that grows a genuine need for a fourth table fails loudly the first time it is run
rather than quietly writing where it should not.
Correct the module docstring to say what is now true, and drop `jobs` from the list of
tables the brain authors.
**Verify:** a write to each of the three permitted tables succeeds. A write to `calls`,
to `secrets`, to `spend` and to `jobs` is refused, and refused at prepare time with an
error naming the denial rather than a silent no-op. A `SELECT` from `calls` on the writable
connection still works, because three commands depend on it. `DROP TABLE` and
`ALTER TABLE` on an engine table are refused too — denying `DELETE FROM calls` while
allowing `DROP TABLE calls` would be a control that reads well and holds nothing.
And the vacuity guard: the permitted set must be reached from the code rather than
restated in the test, so a set that quietly emptied fails rather than passing everything.
**Acceptance:** WHEN the brain holds its writable connection THEN a write to any table it
does not author SHALL fail with an error. WHEN a new table is added to the engine's schema
THEN it SHALL be protected without any change to the brain.
**Must not:** put an authorizer on `read_only` — `mode=ro` already refuses every write and
a second control over the same one is noise. Widen the permitted set to cover a table no
brain code writes, `jobs` included; a need for one is a step, not a line. Change what any
command reads. Touch the engine: the engine owns this file and its own writes are none of
this module's business.

**Files (as built):** as specified — `brain/src/graphify_brain/db.py` and
`brain/tests/test_db.py`. 185 → 188 brain tests. No engine change, no UI, no new
dependency: `set_authorizer` is in the standard library.

**Learned.**

*The comment named the tool it said did not exist.* "SQLite has no per-table permission"
is true of SQLite's SQL and false of the API this module is already holding. The sentence
was not a lie about the code, it was a lie about the platform — and that is the kind that
survives review longest, because nobody rereads a claim about somebody else's software.
S-44 found a claim held up by nothing; this one was held up by a fact that was not one.

*The fallback promise is where the rot was.* When a module says "what it can enforce is
X" it has already conceded the thing it wanted, and X is written to make the concession
feel safe. Nobody checks X. Here X — that call data does not arrive on the writable
connection — was false for three of the four commands that read call data, and had been
since `label` was written. The weaker claim in a sentence is the one to check first.

*Allow-lists fail in the right direction; deny-lists fail in the direction nobody
watches.* The permitted set is three names. Had it been a list of tables to protect, it
would have needed `secrets` and `spend` and `calls` and `tool_calls` and `orgs` and
`jobs` and every table added after — and the one that gets forgotten is the one added
last. As written, a new engine table is protected by nobody doing anything, and a brain
command that genuinely needs a fourth table fails on its first run.

*A break that turns nothing red is a finding about the code, not about the break.*
Removing `SQLITE_DROP_TABLE` and `SQLITE_ALTER_TABLE` from the checked set left the suite
green. Instrumenting the authorizer to find out why showed that `SQLITE_ALTER_TABLE`
reports the *database* name as its first argument, not the table's — so that entry never
obeyed the rule its own comment stated, and was denying on `"main" not in AUTHORED` by
accident. Both are gone; a `DROP` and an `ALTER` are still refused through the row
actions SQLite raises for them. The step went looking for a false comment and produced
one of its own on the way, which is the whole argument for running the breaks before the
review rather than after.

*Break 1 is the coverage figure this step actually has.* Emptying the permitted set turned
eighteen tests red across `daily`, `synth` and `label` — the authorizer is on the live
command path, not beside it. Two tests asserting a refusal would have proved far less.

**Not done.** The permitted set covers row writes. Schema DDL is refused only as a
consequence — `sqlite_master` is not a table the brain authors — so the protection is
real but indirect, and a future SQLite that routed some DDL differently would loosen it
silently; the test is what would notice. `read_only` is untouched by design. The harvest
guard reads SQL out of string literals with a regex, so a table name built at runtime is
invisible to it, and the same sentence S-44 earned applies: a test knows what it looked
at, not what exists. `ask` is still the only brain command whose connection is read-only,
and the other three still read a client's call history over a writable one — narrower now,
but the same connection. Nothing here touches the engine, which writes every one of these
tables freely and should.

### S-46 — A session that ends ☑ [Rust] (PR #47, ab8f4b3)
**PR:** one. **Depends on:** S-44, whose route harvest is what makes "the gate" mean every
route rather than the ones somebody remembered. **Files:** `engine/src/auth.rs`,
`engine/tests/server.rs`. No brain change, no UI.
**Today:** `auth.rs` is the optional password gate, and it opens by explaining what it
chose not to build:

> Sessions live in memory only. A restart logs everyone out, which for a dashboard is the
> right trade: no session table to leak, and nothing to expire on disk.

The trade is real and the reasoning is sound, but the last clause does the thing S-45 was
about: it answers a narrower question than the one it appears to have answered. There is
nothing to expire *on disk*. There is very much something to expire in memory, and nothing
does. `sessions` is a `HashSet<String>` that is only ever inserted into; `allows` is a
`contains`; no entry is removed by anything, ever.

`set_cookie` then states the consequence as though it were a guarantee:

> No `Max-Age`: the session dies with the browser or with the process, whichever comes
> first.

The first of those two deaths is not one the server takes part in. `Max-Age` is absent, so
the *cookie* is dropped when the browser closes — true, and it is the browser doing it. The
*session* is the token in the server's set, and it survives. Anything that ever held that
cookie's value holds a working credential until the process stops: a copy taken off a
shared machine, a value read out of a proxy log or a shell history, a screenshot of
devtools. Two deaths are named so that "it dies" feels covered, and neither of them is the
server letting go of the credential.

That the process is long-lived is what makes this a hole rather than a technicality. S-31
built a scheduler and the container runs it under supercronic; graphify is meant to be a
daemon that stays up for weeks. "Dies with the process" is, in the deployment this project
actually ships, "does not die".
**Change:** `sessions` becomes a map from token to the instant it was issued. `allows`
refuses one older than `SESSION_TTL` and drops it on the way past. `login` sweeps expired
entries before inserting, so the set is bounded by the sessions that are live rather than
by every login the process has ever served.

The expiry is absolute — measured from login, not from last use. An idle timeout is the
more usual choice and here it would be theatre: `Notices` polls from every screen every 30
seconds, so a tab left open renews a sliding session forever, and the timeout would fire
only for a browser that was closed, which is the case the cookie already covers.

`SESSION_TTL` is one day. The day is already this product's unit — the sync, the spend cap
and the schedule all run on it — and a dashboard signed into in the morning should not ask
again before evening.
Correct both comments to say what is true: the cookie dies with the browser, the session
dies at its TTL or with the process.
**Verify:** a session works before its TTL and is refused after it, through a real route
and not only through `allows`. The refusal is the ordinary 401 the gate already returns, so
the UI's existing `Unauthorized` path shows the login form with no new UI code. An expired
token is *gone* from the set rather than merely refused, and a login sweeps the expired
entries of sessions nobody came back for — otherwise the map still grows without bound and
only the credential was fixed. A gate with no password configured is unaffected: there is
no session to expire and every request still passes.
**Acceptance:** WHEN a session is older than `SESSION_TTL` THEN the API SHALL answer 401
and the token SHALL no longer be held. WHEN no password is configured THEN nothing about
this SHALL change.
**Must not:** put `Max-Age` on the cookie to match the TTL. It reads like the tidy
symmetric answer and it is a regression: `Max-Age` makes the cookie persistent, so it would
begin surviving a browser close that today ends it, and the shared-machine case gets worse
in exchange for looking neat. Renew a session on use. Add a logout route — ending a session
on purpose is a different want from a credential not being immortal, and a button for it
needs the UI to know whether the gate is on at all, which is a route change and its own
step. Persist sessions to disk. Make the TTL configurable.

**Files (as built):** as specified — `engine/src/auth.rs` and `engine/tests/server.rs`.
267 → 274 engine tests, five of the new ones in `auth.rs` itself: `jobs.rs` had the only
`#[cfg(test)]` module in `engine/src` before this, and the sweep assertions need to read a
private map. No brain change, no UI, no new dependency.

**Learned:** *the concession is written to make what is left of it feel safe.* S-45 found a
module that conceded per-table permission and fell back on a promise nobody rechecked. This
one concedes durability — "nothing to expire on disk" — and the reader's eye finishes the
sentence as "nothing to expire". Both are the same move: name the thing you did not do, so
that the thing you also did not do goes past unread. The tell is a comment that argues a
trade-off. A comment defending a decision has already decided what the reader will check.

*Two deaths were named so that neither had to be the server's.* "Dies with the browser or
with the process, whichever comes first" is a complete-sounding sentence about a credential
that never expired, and it is complete-sounding precisely because it is a list. One clause
was the browser's doing and the other was a crash or a deploy. Neither was this process
deciding a token was no longer good, which is the only one of the three that is a control.
Prose that offers two guarantees and owns neither is worth more suspicion than prose that
offers none.

*The environment decides whether a security default is real.* The gap here is not that the
session was long-lived; it is that the process is. S-31's scheduler and the container's
supercronic are what turn "dies with the process" into "does not die". A comment can be
accurate on a developer's laptop, where the binary is restarted every few minutes, and be
false in the only deployment the project ships. Read the lifetime claims against the
deployment, not against how the thing is run while it is being written.

*The symmetric answer was the wrong one.* Giving the cookie a `Max-Age` matching the TTL is
what tidiness suggests and it is a regression: `Max-Age` makes a cookie persistent, so it
would have started surviving the browser close that today ends it. Fixing one end of a
two-ended thing is not licence to make the ends match. The cookie's code is unchanged here;
only its comment was wrong.

*The escape hatch a test needs is a hole in what the tests cover.* `with_ttl` exists so a
test can outlive a session in fifty milliseconds. Every test then used it — which meant no
test exercised `SESSION_TTL`, and a `new` that quietly handed out a year-long session would
have left all 273 of them green. Self-review caught it and break 6 proves it: one test goes
red, and it is the one added afterwards. Any seam opened for testability should be followed
by asking what now goes untested on the other side of it.

*A break that stops early is not a break that found nothing.* Break 1 first reported 2 red.
`cargo test` abandons the remaining binaries after one fails, so the integration suite never
ran and the HTTP test's silence was the runner's, not the code's. Every figure in the PR is
`--no-fail-fast`. The same mistake in the other direction — a green run that stopped early —
would not have announced itself at all.

**Not done:** there is no logout, and that is a decision rather than an omission: ending a
session on purpose is a different want from a credential not being immortal, and a button
for it needs the UI to know whether the gate is on at all, which is a route change and its
own step. Nothing pushes, so an expired session is met on the next thing a person does —
`Notices` swallows its own 401 by design, and an idle tab goes on showing a stale dashboard
until it is touched. `Instant` is monotonic, so no clock change can lengthen a session, but
on a platform where it does not advance across suspend a laptop asleep for a day wakes with
its session intact. The TTL is a constant and not configurable, by Must-not. And the map is
still bounded only by live sessions and swept only on login or on a request that presents an
expired token: a process that is signed into once and then left alone holds that one entry
until the day is out, which is the correct amount of nothing to do about it.

### S-47 — A key file nobody looks at twice ☑ [Rust] (PR #48, 2261e29)
**PR:** one. **Depends on:** nothing; S-12 built this file and S-46 is only its neighbour.
**Files:** `engine/src/secrets.rs`, `engine/tests/secrets.rs`. No brain change, no UI.
**Today:** `secrets.rs` holds the key that every stored API key is encrypted under. It
creates that key file carefully, and says so:

> Read the key file, or make one. Unix only, deliberately: the mode is the protection, and
> graphify ships in a Linux container.

and at the creation itself:

> 0600 at creation, not chmod afterwards: a key must never exist readable, even for the
> instant between the two calls.

Both are true and the second is unusually careful — it closes a window measured in
microseconds. What neither says is that the mode is looked at exactly once, in the branch
that creates the file, and never again in the branch that reads it. `file_key` opens with
`if path.exists()`, reads the bytes, decodes them, and returns. There is no `metadata` call
on that path. A key file that is 0644 is used exactly as willingly as one that is 0600.

"The mode is the protection" is a claim about the file's whole life, sitting on a function
that enforces it for one instant of that life. The careful sentence about the gap between
two syscalls is what makes the sentence about the following months feel already answered.

Nothing graphify does loosens the file — 0600 survives any umask, so it takes something
from outside: a restore from a tar or zip that carried no modes, a `docker cp`, a copy onto
a filesystem that has no modes to carry, a backup script, a hand that ran `chmod -R`. On a
shared machine that is the whole store readable by everyone with an account, and the
database beside it is no longer protected by being encrypted, because the thing it is
encrypted under is next to it and world-readable.

The test that would catch this exists and is named as though it does:

> `the_key_file_is_created_private_and_reused`

Its first half asserts `mode & 0o777 == 0o600`. Its second half re-opens the file and
asserts the key still decrypts. Created is checked for privacy; reused is checked only for
correctness. The name joins the two words with an "and" that the assertions do not.
**Change:** on the read path, refuse a key file that any group or other bit is set on —
`mode & 0o077 != 0`, which is the rule OpenSSH applies to a private key, and refuses a
group-writable file as well as a readable one: whoever can rewrite the key can swap in one
they know and wait for the next key to be typed into Settings.

The refusal names three things, because two of them are not optional. `chmod 600` fixes the
file. Rotating every stored key is what fixes the exposure, since tightening a mode does not
un-share what was already readable. And `GRAPHIFY_SECRET` is the way through for a
filesystem that cannot hold a mode at all — that path reads no file, it is already in
`docker-compose.yml`, and it means this check never leaves an operator with nowhere to go.

Correct the two comments to say what is true, and split the test whose name outruns its
assertions into one about creation and one about reuse.
**Verify:** a key file at 0600 opens as it always did. One at 0644, 0640, 0604, 0620 or
0666 is refused, and the message names the path and the chmod. The refusal happens on the
second open and not the first, because the first is what wrote the file. `GRAPHIFY_SECRET`
is unaffected: no file is read, so no mode is consulted, and a loose file lying beside the
database does not stop a run that never opens it.
**Acceptance:** WHEN the key file has any group or other permission bit THEN opening the
store SHALL fail with a message naming the path, the chmod and the need to rotate. WHEN
`GRAPHIFY_SECRET` supplies the key THEN the file's mode SHALL NOT be consulted.
**Must not:** chmod the file back to 0600 and carry on. It is the helpful-looking answer
and it destroys the only evidence that the key was exposed, turning a "rotate everything"
into a silent repair. Check the mode of the directory the file sits in — a readable
directory does not hand out the file's bytes, and walking up a path is a different and much
larger question. Make the check configurable or add a flag to skip it: `GRAPHIFY_SECRET` is
already the escape hatch and a second one would be the one people reach for. Check the
file's owner — a file owned by someone else and mode 0600 cannot be read at all, so the
open already fails on its own.

**Files (as built):** as specified — `engine/src/secrets.rs` and `engine/tests/secrets.rs`.
274 → 277 engine tests: one from splitting the test whose name outran its assertions, two
new. No brain change, no UI, no new dependency.

**Learned:** *the careful sentence is what makes the careless one feel answered.* "0600 at
creation, not chmod afterwards: a key must never exist readable, even for the instant
between the two calls" is a genuinely good comment about a genuinely small window. Sitting
above it was a claim about the file's whole life. A reader who has just watched a function
close a microsecond-wide hole does not then ask whether it closed a month-wide one; the
demonstrated care is taken as evidence for the general claim. S-45 conceded one thing to
make the rest feel safe and S-46 named two deaths so neither had to be the server's; this
one performs rigour at one scale to borrow credit at another.

*A test's name is a claim, and the "and" in it is the load-bearing word.*
`the_key_file_is_created_private_and_reused` asserted the mode in its first half and a
round-trip in its second. Both halves were correct. The name is what merged them, so the
suite read as though privacy was checked on reuse. Two things joined by "and" in a test name
are worth reading as two tests, and if they are two tests they should be two tests.

*Refusing and repairing are different products.* Tightening the mode from inside the process
is the friendlier-looking fix and it deletes the evidence: a key that was world-readable for
a month needs rotating, not chmodding, and the only person who can decide that is the one
who would never have found out. Where a security check can either fix a state or report it,
fixing it silently is a decision to withhold the finding.

*Refusing needs somewhere to go.* A hard failure on startup is only defensible because
`GRAPHIFY_SECRET` already exists, reads no file, and is already passed through in
`docker-compose.yml`. It was not built for this and it is what makes this affordable. The
check was worth writing partly because the escape hatch was already there — a refusal with
no way past it would have had to be a warning instead.

*Where a check sits decides what it means.* Break 6 was first written one line too early —
the mode consulted before the branch that knows the file exists — and that is 150 red, not
1, because a first run has nothing to stat. The same three lines are "refuse a loose key" in
one place and "refuse to ever start" in the other.

*The positive case has to test more than the value the code writes for itself.* Self-review
caught that the only accepted mode under test was 0600, the exact mode this file creates. A
check spelled `mode != 0o600` would have gone green on all seven other tests while refusing
an operator who had gone further and used 0400. This is the same shape as S-46's break 6: a
test suite that only exercises what the code produces cannot tell "correct" from "narrow".

**Not done:** the directory the file sits in is unchecked, by Must-not — a readable directory
hands out no bytes of the file, and walking up a path is a much larger question. The owner is
unchecked: a file owned by someone else at 0600 cannot be read anyway, so the open fails on
its own. With `GRAPHIFY_SECRET` set, a loose `.secret` beside the database goes unmentioned,
which is right while it decrypts nothing in use and wrong the moment somebody unsets the
variable. The check fires when the store is opened, so on the scheduled daily run it lands in
`schedule.log` rather than on S-41's notice board — a loose key file stops `serve` loudly and
stops cron quietly. And nothing checks the mode of the file while the process is running: it
is read once at startup, and a `chmod` an hour later is seen at the next restart.


### S-48 — What a denylist keeps ☑ [Rust] (PR #49, 047c6c3)
**PR:** one. **Depends on:** nothing. D-12 decided this shape and S-11 built it.
**Files:** `engine/src/extract.rs`, `engine/tests/extract.rs`, `docs/spec.md`. No brain
change, no UI.

**Today:** `extract.rs` opens by stating what it does with the provider's JSON:

> Raw Vapi call JSON -> one `calls` row, its `tool_calls` rows, and the slim JSON kept for
> the call drawer. **Raw never lands: `slim` is the only blob written.**

`slim` is written as a denylist, and says so, with a reason:

> The D-12 slim: drop what is duplicated, ephemeral, or a credential, keep what the call
> drawer draws. Written as removals so a new Vapi field shows up in the drawer by default
> instead of being silently dropped.

It clones the raw call, removes five top-level keys and four under `artifact`, and hashes
the system prompt. The nine removals are each individually well argued — the comments name
`messages` as a duplicate of `artifact.messages`, `monitor` as URLs that are dead by sync
time, `logUrl` as presigned, and `variables`/`variableValues` as **caller PII**. That last
one is the point. Whoever wrote this knew that caller PII inside the blob was a thing to
take out.

What lands is therefore not "slim". It is raw, minus nine named keys. Everything else Vapi
sends lands verbatim, and so does everything Vapi adds next month, unread by anybody. In
the repository's own fixture the survivors include:

> `"customer": {"number": "+15550000000"}`

The caller's phone number, in clear, four lines below the comment that says caller PII was
removed. It arrives under a key nobody put on the list. `forwardedPhoneNumber` is beside
it. There is no `customer_number` among the 45 columns of `Call` — graphify deliberately
does not parse the caller's number out as data — and it is stored anyway, and
`GET /api/calls/{id}` serialises the blob whole to the browser.

The reason the denylist was chosen does not exist. "A new Vapi field shows up in the drawer
by default" describes a drawer that reads `slim`; `ui/src` does not contain the word.
`CallDetail` in `ui/src/api.ts` has no `slim` field. The drawer draws normalised columns.
The blob is stored, sent over the wire on every call detail, and drawn by nothing — so the
benefit is hypothetical and the cost is already paid.

The test is the denylist again, in assertions:

> `slim_is_under_10_kb_and_holds_no_duplicates`

It asserts the nine removals are gone and that eight named keys survive, under the comment
`// What the call drawer draws has to survive.` A test shaped like the code it tests cannot
see the tenth key, and neither can the code.

And the spec has said the other thing all along. "Slimming rule (D-12)" is written as a
keep list — *"Keep `costs[]`, `performanceMetrics`, `analysis`, `destination`,
`assistantActivations`, `recording` URLs (URLs only)"* — and gives a size, ≈ 6 KB, that the
test loosened to 10 KB. The decision on paper is an allowlist. The code is a denylist. What
sits between them is every key neither list names.

**Change:** build `slim` by naming what is kept, so the blob's contents are a decision
graphify makes rather than one Vapi's release notes make. Keep, at the top level:
`analysis`, `costs`, `destination`, `transcript`, and `artifact`. Keep, under `artifact`:
`messages` (system prompt still replaced by its hash), `performanceMetrics`,
`assistantActivations`, `recordingUrl`, `stereoRecordingUrl`, `recording`. That is the
spec's keep list plus the one key the old test additionally named. Everything the old code
kept by accident goes: `customer` and `forwardedPhoneNumber`, which are PII with no column;
`id`, `status`, `type`, the four timestamps, `endedReason`, `cost`, `costBreakdown`,
`summary`, `assistantId`, `assistantVersion`, `phoneNumberId` and the top-level recording
URLs, every one of which is already a column; `orgId`, `maxDurationSeconds`,
`phoneCallProvider`, `phoneCallProviderId`, `phoneCallProviderBypassEnabled`,
`phoneCallTransport`, and `artifact.nodes`, `artifact.scorecards`, `artifact.transfers`,
which nothing in the engine, the brain or the UI reads. Correct both comments: the module
header says what is kept rather than what never lands, and `slim`'s docstring drops the
argument for removals. Update the D-12 slimming rule to say allowlist in as many words.

**Verify:** `cargo test -q`, `cargo clippy --all-targets -- -D warnings`, CI green. A test
adds a key the allowlist has never heard of to the fixture — the shape of a Vapi field
released after this code was written — and asserts it does not survive. A test asserts
`customer` and `forwardedPhoneNumber` are gone by name. The kept list still survives, the
system prompt is still a hash, and the blob is under 6 KB rather than under 10.

**Must not:** widen the allowlist to keep something no code reads because it looks useful.
The cost of this shape is that a genuinely wanted new field needs a line of code, and that
is the whole point of it. Stop sending `slim` to the browser — after this change everything
in it is drawer-shaped and none of it is PII, and removing a field from a response is a
product decision, not a cleanup. Rewrite the blobs already in the database: `sync` fetches
only calls newer than the newest stored one, so nothing re-extracts what is already there,
and a migration that rewrites stored rows is its own step with its own risks. Parse
`customer.number` into a column instead, or add any new column: this step removes, it does
not collect. Touch `vapi.rs` or `ended_reason.rs` — the provider's vocabulary belongs in
all three files and only this one is wrong about it.


**Files (as built):** `engine/src/extract.rs` (+45/−26), `engine/tests/extract.rs` (+87/−5),
`docs/spec.md` (D-12 slimming rule). 274 → 282 engine tests, clippy clean, CI 4/4. Seven
breaks, one to four red each: keep `customer` (2); copy the whole artifact (4); drop the
prompt hashing (1); copy the whole top level (4); drop `transcript` (2); let an empty
artifact stand in for a missing one (1); keep `forwardedPhoneNumber` (2).

**Learned:** (a) *a denylist over somebody else's JSON puts them in charge of your storage
policy.* Nine removals, each individually well argued, and the thing that decides what
graphify keeps is still Vapi's release notes. The nine comments are not wrong; the shape
they sit in cannot be made right by adding a tenth. (b) *The comment that names the risk is
evidence the risk was understood, not evidence it was handled.* `variables` and
`variableValues` were removed **because they carry caller PII**, in those words, four lines
above a `customer` key holding the caller's number. Knowing the category and catching every
member of it are different jobs, and the first one reads like the second. (c) *A design
choice defended by a benefit is only as good as the benefit.* The docstring argues for
removals so that "a new Vapi field shows up in the drawer by default" — the drawer has never
read this blob, `ui/src` does not contain the word, and `CallDetail` has no such field. The
argument was sound and its premise was not there, which is harder to notice than an argument
that is simply wrong. (d) *When the written decision and the code disagree, what lives in
the gap is everything neither of them names.* D-12 was a keep list on paper and a denylist
in Rust from the day it was written; nobody had to make a mistake for `customer` to land.
(e) *A test written in the shape of the code it tests inherits the code's blind spot.* Nine
"is_none" and eight "is_some" assertions, and the tenth key is invisible to both. The test
that catches this one adds a key the allowlist has never heard of — it asserts about the
absence of a name rather than about a name. (f) *The by-name assertion and the by-value
assertion catch different breaks.* `s.get("customer").is_none()` and
`!slim.contains("+15550000000")` look redundant; break 2 reds only the second, because the
number is inside `artifact.variables` too.

**Not done:** `sync` fetches only calls newer than the newest stored one, so nothing
re-extracts what is already in the database — a blob written before this change keeps its
`customer` key until retention purges the row, and rewriting stored rows is a migration with
its own risks and its own step. `slim` still crosses the wire on every call detail and is
drawn by nothing; after this change everything in it is drawer-shaped and none of it is PII,
so taking it out of the response is a product decision rather than a cleanup. `destination`
stays and holds a phone number — the transfer target, a business number already normalised
into `transfer_destination` beside it, named by the spec's keep list. Nothing checks that the
allowlist and the `Call` columns do not drift into duplicating each other; `transcript` is in
both today, deliberately, and a second one would go unnoticed. And the allowlist means a
genuinely useful new Vapi field needs a line of code added by someone who looked at it, which
is the cost and also the point.

### S-49 — The one rule, kept in one file ☑ [Rust] (PR #50, f5a8d35)
**PR:** one. **Depends on:** nothing. The first **Must never** has been in force since S-2.
**Files:** `engine/tests/outbound.rs` (new), `engine/tests/vapi.rs`, `docs/spec.md`. No
engine source change, no brain change, no UI.

**Today:** the first Must-never is a rule about the whole program, and says so:

> Send anything but GET to a provider. Vapi is the one there is (`vapi.rs`, enforced by a
> test that greps the source); **every connector after it inherits this.**

All of that enforcement is this:

```rust
/// The one rule this whole file exists to keep: Vapi is read-only, forever.
#[test]
fn the_client_can_only_send_get() {
    let src = include_str!("../src/vapi.rs");
    for verb in [".post(", ".patch(", ".delete(", ".put("] {
        assert!(!src.contains(verb), "vapi.rs must never call {verb}");
    }
    assert!(src.contains(".get("), "vapi.rs stopped making requests at all");
}
```

A denylist of four literal strings, read out of one hardcoded file. Three holes, and the
rule holds today only because nobody has yet written the code that walks through them.

**The canary is vacuous.** The last line exists to catch the case where the guard passes
because there is nothing left to guard. It looks for `.get(` — and `vapi.rs:144` is
`row.get("createdAt")`, a `serde_json::Value` lookup with no HTTP anywhere near it. Delete
the entire client, keep that one line of JSON parsing, and the canary is still green. It
proves the file contains the three characters `.g`, `e`, `t`.

**The verbs are spellings, not methods.** `reqwest` sends a POST by at least three routes
that contain none of the four strings: `http.request(Method::POST, url)`,
`RequestBuilder::method`, and `http.execute(Request::new(Method::POST, url))`. A function
in `vapi.rs` that no test exercises could use any of them and this test would pass, which
is precisely the case the guard is for — the wiremock tests below it cover the code paths
they call, and the grep is supposed to be the belt for the ones they do not.

**And it is one file.** `include_str!("../src/vapi.rs")` is the whole scope. Any other
module that picks up `reqwest` is unguarded — not weakly guarded, not guarded — and D-13
says a second connector is where this product is going. The spec's own sentence, *"every
connector after it inherits this"*, describes an inheritance that nothing implements: add
`engine/src/retell.rs` tomorrow with a `.post(` in it and the suite stays green.

Nothing is wrong in the shipped engine. `reqwest` is named in exactly one file, every
request in it is `http.get(url)`, and the wiremock tests all mount `method("GET")`. The
defect is in the guard: what is checked is the text of one file, and what the rule says is
the behaviour of the program.

**Change:** replace the file-text denylist with two guards that fail for different
reasons, in a new `engine/tests/outbound.rs` — the rule is no longer about `vapi.rs`, so
the test that keeps it should not live in `vapi.rs`'s file either.

The first is an allowlist over the source tree. `CONNECTORS` names the files permitted to
reach out — `vapi.rs`, and nothing else today. Every `.rs` file under `engine/src` is read
(walked from `CARGO_MANIFEST_DIR`, so a new file is in scope the moment it exists, and a
new subdirectory does not slip past); any file not on the list that names an HTTP client
fails, with a message saying to put it on the list and inherit the rule. Each file that
*is* on the list must name no way of sending anything but a GET — the four verbs, plus
`.head(`, `.request(`, `.execute(` and `Method::`, which the narrow scope makes safe to
forbid: `server.rs` routes `.post(create_org)` and is not a connector, so it is never
read.

The second is a wire guard. A `wiremock` server that matches **any** method answers both
public entry points, and the test asserts that every request it actually received was a
GET. It sees what the text guard cannot spell, and the text guard sees what no test
exercises. The vacuous canary is replaced by this: a request that leaves the process is
the thing being asserted about, and a `vapi.rs` that stopped making requests fails on a
count of zero.

**Acceptance:** WHEN any file under `engine/src` outside `CONNECTORS` names an HTTP client
THEN the suite SHALL fail naming that file; AND WHEN a connector file names any request
method other than `get` THEN the suite SHALL fail naming the verb; AND WHEN either public
fetch entry point runs against a mock that accepts every method THEN every request
recorded SHALL be a GET, and there SHALL be at least one.

**Verify:** `cargo test -q`, `cargo clippy --all-targets -- -D warnings`. Then break it
seven ways and watch each go red: add `src/retell.rs` naming `reqwest`; swap `http.get` for
`http.request(Method::POST, ..)`; drop the `Method::` entry from the forbidden list and
break it again; empty `CONNECTORS`; make the walk skip subdirectories; delete the
received-request assertion; make the mock match `method("GET")` instead of any.

**Must not:** change anything under `engine/src` — this step is a guard over code that is
already correct, and a source change would mean the finding was something else. Add a
second connector, or a provider trait: D-13 says both wait for a real second provider.
Widen the guard to `brain/`, which reaches LLM providers over `httpx` and must POST to
call a model at all — a different rule, unwritten, for a later step. Reach outside
`engine/src` — the `tests/` tree is not shipped and may say `.post(` freely.

**Files (as built):** `engine/tests/outbound.rs` (new, 163 lines), `engine/tests/vapi.rs`
(the old guard retired, a two-line comment left where it stood), `docs/spec.md` (the
Must-never line now names what keeps it). No `engine/src` change, no brain, no UI, no new
dependency — `wiremock` was already a dev-dependency. 282 → 285 engine tests.

**Superseded in name only (S-72, amendment A-1):** `CONNECTORS` is now `DATA_CONNECTORS`,
and a second list, `DECISION_CONNECTORS`, holds the one file allowed to POST to a provider
that owns none of our data. Every word of this row still describes `DATA_CONNECTORS`, which
did not move a millimetre.

**Learned:** (a) *A rule about a program, enforced over the text of one file, is enforced
over the text of one file.* Both halves of the gap were provable in minutes: `src/retell.rs`
POSTing to a provider's delete-all endpoint, compiled into the binary, left the suite green
at 283. (b) *A vacuity canary has to name something only the thing it guards can produce.*
`src.contains(".get(")` was meant to catch a `vapi.rs` that stopped making requests;
`row.get("createdAt")` satisfies it. The replacement is a request that actually left a
process. (c) *A denylist of spellings is a denylist of spellings* — `.request(Method::POST,
url)` contains none of the four verbs. The list here is longer, but what makes it hold is
not its length: it is only ever read against files that can reach out at all, so it can
afford to forbid `Method::` outright, which a tree-wide list could not. (d) *Narrowing the
scope is what let the check get stricter.* The old guard could not have forbidden `.post(`
across the tree — `server.rs` routes `.post(create_org)`. An allowlist of connectors makes
the strict check safe, which is the same move as S-48 arriving at a different benefit.
(e) *Two guards are worth it when they fail for different reasons.* Break 2 (an unexercised
`purge()`) reds only the text guard; break 3 (`get_page` sends a POST) reds both, the wire
one saying `a POST left for /call`. A text guard sees code nothing calls; a wire guard sees
what text cannot spell. (f) *A harvest floor is not a proof of coverage.* `found.len() >= 15`
passes happily with the walk made non-recursive — break 7b — so the subdirectory case is
held by break 8 and by nothing in the assertions themselves.

**Not done:** no `engine/src` change at all, by Must-not: this guards code that was already
correct, and a source change would have meant the finding was something else. `brain/`
reaches LLM providers over `httpx` and must POST to call a model at all — a different rule,
still unwritten, for a later step. The verb list remains a denylist, better scoped; the wire
guard covers only the paths a test exercises, so a connector function nothing calls is held
by text alone. Nothing checks `Cargo.toml` for a client crate that no source file has
started using yet. And the walk's `>= 15` floor would not notice recursion being lost — the
guard on the guard is a floor, not a proof.

---

### S-50 — An axis a query string cannot blow up ☑ [Rust] (PR #51, 91407d2)
**PR:** one. **Depends on:** nothing. `queries.rs` has drawn the time axis since S-8 and
has never been audited.
**Files:** `engine/src/queries.rs`, `engine/tests/server.rs`, `docs/spec.md`. No brain
change, no UI change, no new dependency.

**Today:** `queries.rs` opens by naming the two rules it keeps.

> A missing number stays missing … And an unknown filter key is an error, not a shrug: a
> typo in `assistant_id` that silently returned the whole org would be a wrong chart nobody
> could spot.

The first rule holds everywhere in the file — `Mean` reports nothing until something
contributes, `add_f64` stays `None` until a value arrives, an empty bucket carries NULL.
The second holds for every filter key **and for one filter value**: `window` is parsed at
the filter, with the reason written next to it — *"Parsed here so a bad window is a 400 on
the filter, not a surprise mid-query."* `since` and `until` are the two values that reach
SQL without ever being parsed at all.

Three things follow, all measured against the shipped engine on a ten-call database:

**A typo'd date is answered, not refused.** `GET /api/stats?since=not-a-date` returns
**200** with `"calls": 0`. The string goes straight into `created_at >= ?`, and `'n'` sorts
above `'2'`, so every row is excluded. The analyst is told they had no calls. Nothing
anywhere says the filter was not understood. `?until=banana` is the mirror: 200, all ten
calls, the upper bound silently gone. This is exactly the failure the file's own header
describes — *a wrong chart nobody could spot* — for the two filters most likely to be typed
by hand.

**The axis has no ceiling.** `bucketed` walks from the range's start to its end one bucket
at a time, allocating a `Bucket` — a stamp and twenty-five totals — for each. Nothing bounds
the count. Measured, on ten calls:

| request | status | buckets | wall | peak RSS |
|---|---|---|---|---|
| `?window=1h&until=<+400d>` | 200 | 9,602 | — | — |
| `?window=1h&until=<+50y>` | 200 | **438,002** | **13.4 s** | **2.0 GB** |
| `?since=1990-01-01&until=2400-01-01` | 200 | 149,750 | — | — |

`until=9999-12-31` is the same arithmetic carried to its end: roughly seventy million
buckets. The engine is one process — it serves the API, serves `ui/dist`, and spawns the
brain — so a query string that makes it allocate until the OS kills it takes the whole
product down, sync included. This needs no bad data and no second user: one authenticated
GET.

**And the step and the length are decided from different intervals.** `hourly` comes from
`span`, which is `window` when a window is given — `until` is not in it. The axis comes
from `floor .. until`. So `?window=1h&until=<+400d>` means "the last hour" to the bucket
size and "four hundred days" to the axis, and the answer is 9,602 hourly buckets for a
request that asked about one hour. That mismatch is the multiplier on row one above; the
ceiling is what is missing underneath it.

There is a fourth, quieter one in the same place. `end.max(observed_end)` stretches the
axis to cover a call dated after the range asked for. A single call whose `created_at` is
in the future — provider data, and `keep_days` never purges it because it is not old —
drags the axis out to that instant on **every** request, including ones that name no range
at all.

**Change:** three edits in `queries.rs`, all in the direction the file already states.

1. `since` and `until` are parsed at the filter, like `window`, and normalised to UTC.
   Unparseable is an error, which `filters()` in `server.rs` already turns into a 400
   carrying the reason. Normalising matters on its own: the SQL compares these as strings
   against the stamps `extract` stored, which is chronological *"for the fixed-width UTC
   instants Vapi returns"* and for nothing else, so `2026-09-07T00:00:00+02:00` is accepted
   today and sorts two hours wrong. Parsed, it becomes the instant it names.

2. `MAX_BUCKETS`, checked in `from_query` over the range the request names, before any SQL
   runs. Too wide is a 400 that gives the number of buckets asked for, the ceiling, and the
   remedy. A decade of daily buckets fits under it; `HOURLY_MAX` already holds the hourly
   axis to fifty when the step and the length come from the same interval, which after this
   step they do.

3. `bucketed` stops stretching the axis past the end the request named to reach a call
   dated after it. Such a call still counts in `totals` and sits on no bucket — the rule the
   file already applies two lines above: *"A call with no `created_at` cannot be placed on a
   time axis. It still counts in `totals`; it just is not anywhere in particular."* A call
   dated after the range is not anywhere in particular either.

A backstop stays inside `bucketed` over the final axis, because `start.min(observed_start)`
can still reach past what was asked for when a stored stamp is malformed enough that string
comparison admits it. It errors rather than allocating; see **Not done** for why that one
is a 500 and the other is a 400.

**Acceptance:** WHEN `since` or `until` is not an RFC 3339 instant THEN the request SHALL
be refused with 400 naming the value, and no chart SHALL be drawn from it; AND WHEN a
request names a range needing more than `MAX_BUCKETS` buckets THEN it SHALL be refused with
400 naming the count and the ceiling, before any query runs; AND WHEN a call is dated after
the range the request named THEN it SHALL count in `totals` and appear on no bucket; AND
WHEN `since` carries an offset other than `Z` THEN it SHALL filter as the instant it names.

**Verify:** `cargo test -q`, `cargo clippy --all-targets -- -D warnings`. Then break it:
accept an unparseable `since` again and watch `?since=not-a-date` go back to answering 200
with nothing; remove the `MAX_BUCKETS` check and watch `?window=1h&until=<+50y>` allocate
again; put `.max(observed_end)` back and watch one future-dated call stretch an unfiltered
axis; drop the normalisation and watch an offset instant filter by its text. Re-measure the
table above and record the numbers after.

**Must not:** change what a valid request answers. Every assertion in `tests/server.rs`
about bucket size, bucket count and NULL-not-zero stands unedited, and a diff that edits one
of them is the fix being wrong. Change `HOURLY_MAX`, or the bucket sizes on offer: two
sizes is a separate decision. Truncate an axis silently — a chart shortened without saying
so is the same class of defect as a zero drawn for a missing number. Touch `db.rs`,
`extract.rs` or anything a provider's vocabulary reaches; this is downstream of normalised
columns only (D-13). Add a rate limiter or a request timeout: those are real and they are
not this step.

**Files (as built):** `engine/src/queries.rs` (+171/−34: `MAX_BUCKETS`, `instant`, the
`Axis` struct with `asked`/`width`/`check`/`fits`, the `TooWide` error, and `bucketed`
rewritten to take the axis and return a `Result`), `engine/src/server.rs` (+14: `too_wide`
recovers the refusal from the error chain so it reads as a 400), `engine/tests/server.rs`
(+167: nine tests). No brain change, no UI change, no new dependency. 286 → 295 engine
tests, and **no existing assertion edited**.

**Measured, before and after, on the ten-call fixture:**

| request | before | after |
|---|---|---|
| `?since=not-a-date` | 200, `"calls": 0` | 400, names the value |
| `?until=banana` | 200, all ten calls | 400, names the value |
| `?window=1h&until=<+400d>` | 200, 9,602 hourly buckets | 400 |
| `?window=1h&until=<+50y>` | 200 — 438,002 buckets, 13.4 s, 2.0 GB RSS | 400, on a subtraction |
| `?since=1990&until=2400` | 200, 149,750 daily buckets | 400 |
| `?until=<+50y>` | 200, 18,251 buckets | 400 (the backstop) |
| `?window=1d` + one future-dated call | axis stretched to that instant | 25 buckets, call still in `totals` |
| `?window=1d`, `?window=7d`, `?since=<-2h>`, `/api/calls?since=1990&until=2400` | — | unchanged |

Seven breaks, each red on exactly the tests that name it: (1) `since`/`until` unparsed
again — three red; (2) the ceiling never fires — three red, and the run goes from 0.6 s to
**14.7 s**, the allocation visible in the clock; (3) `.max(observed_end)` restored; (4)
parse but do not normalise; (5) backstop removed from `bucketed`; (6) `TooWide` not mapped
to 400 — red on the status code alone; (7) the ceiling moved back into the shared parser.

**Learned:** (a) *A rule kept for one value is not kept for the value beside it.* This file
parses `window` at the filter and writes the reason next to it — "a bad window is a 400 on
the filter, not a surprise mid-query" — and `since` and `until`, two feet away, reached SQL
as raw text. The reasoning was already written down and simply had not been carried to the
other two. (b) *A silent filter is worse than a loud one.* `?since=not-a-date` did not
error and did not ignore the filter: it excluded every row, because `'n'` sorts above `'2'`
in a text comparison, and answered 200 with "you had no calls". The wrong answer arrived
wearing the right status code. (c) *When a step and a length are decided from different
intervals, the ratio between them is the multiplier.* `hourly` came from `span` (the
`window`, which never looks at `until`) and the axis came from `floor .. until`. Neither
half was individually absurd; together they turned "the last hour" into 438,002 hourly
buckets. (d) *An axis built in memory is an allocation, and an allocation the caller sizes
needs a ceiling.* The engine is one process — API, UI and sync — so a query string that
allocates until the OS kills it is not a bad chart, it is the product down. (e) *Where a
check lives decides who it refuses.* Self-review: the ceiling first went into
`Filters::from_query`, which every endpoint shares, and would have started 400ing
`/api/calls?since=1990&until=2400` — a request that builds no axis at all. The ceiling
belongs to the chart, not to the filter. Break 7 is that case. (f) *An error type is how a
refusal keeps its status code across a call boundary.* The backstop fires inside
`bucketed`, three frames below the handler, and without `TooWide` in the chain it came back
as a 500 telling the caller the engine had failed. `ask::Error` had already made the same
split for the same reason. (g) *A rule already written for one absence extends to the
other.* "A call with no `created_at` … still counts in `totals`; it just is not anywhere in
particular" was two lines above the code that stretched the axis to reach a call dated
*after* the range. The fix was to notice the second case was the first one.

**Not done:** `MAX_BUCKETS` is a fixed 5,000 and not a function of what the browser can
draw; a database whose oldest call is more than about fourteen years back will need an
explicit `?since=` on the unfiltered view — loud, and it says so. The refusal is a refusal
and not a coarser chart: falling back to weekly or monthly buckets means a third bucket
size, which is a product decision this step declined to make alone, so `?window=1h&until=`
a year out is turned away rather than quietly redrawn daily. Nothing rate-limits or times
out a request; this ceiling bounds one allocation and a general limit is its own step.
`Filters::from_query` now reads the clock through `asked`, which is a hidden dependency in
a parser and unavoidable while `floor` is `now - window`. And a call dated after the range
is now counted but never plotted — if a provider ever legitimately reports a future
`createdAt`, that is the behaviour that has to change.

### S-51 — Retention that finishes the job ☑ [Rust] (PR #52, c73ead5)
**PR:** one. **Depends on:** nothing. `db.rs` is 823 source lines against 131 test lines,
the worst ratio in the engine, and has never been audited.
**Files:** `engine/src/db.rs`, `engine/tests/db.rs`, `docs/spec.md`. No brain change, no UI
change, no new dependency.

**Today:** retention is the one promise in this product about *deleting* data. An org sets
`keep_days`, and `sync` calls `purge_calls` on every run to keep it. What that helper
actually deletes is `calls`, and then `tool_calls` — and there it stops.

Three tables in `0001_init.sql` hold a `call_id`: `tool_calls`, `pattern_labels` and
`pattern_matches`. The purge sweeps the first. Measured against the shipped engine, two
calls one of which is older than `keep_days`:

| table | before | after `purge_calls(org, 30, None)` |
|---|---|---|
| `calls` | 2 | 1 |
| `tool_calls` | 2 | 1 |
| `pattern_labels` | 2 | **2** |
| `pattern_matches` | 2 | **2** |

`pattern_labels.evidence` is the line the model quoted to justify its verdict, and it is
quoted out of the transcript — the brain's own fixtures write
`"user: I want to talk to a person please"` into it. So the row that survives a purge is a
verbatim sentence the caller said, on a call the analyst asked to be deleted. Read back
after the purge, it is still there. There is no second sweep anywhere and nothing ages
these tables out, so the leak is permanent and it grows with every labelling run.

Nothing a chart shows moves because of it: `pattern_counts` joins `pattern_matches` to the
selection and the evidence join in `calls` hangs off `sel.id`, so a row whose call is gone
is never selected. That is why it went unnoticed. It is a retention defect, not an
arithmetic one.

**Why it drifted is written into the file.** `purge_calls`'s doc comment is not on
`purge_calls`. It sits sixty lines above, glued to the front of `dashboard()`'s comment,
where two helpers were inserted between a comment and its function:

```rust
/// Enforce retention: drop calls older than `keep_days`, then drop everything past the
/// newest `max_calls`. Returns how many rows went.
/// ...
/// The saved dashboard layout for this org, as the JSON it was written as. ...
pub fn dashboard(&self, org_id: i64) -> Result<Option<String>> {
```

The paragraph that states the retention contract documents a getter for a chart layout, and
the code that has to meet that contract carries no comment at all. A rule nobody can read
beside the code is a rule that stops being kept.

**Build:** sweep all three. The existing `tool_calls` statement already deletes by
`call_id NOT IN (SELECT id FROM calls)` rather than by the ids just removed, which makes it
an orphan sweep rather than a cascade — the same shape for the other two, so a database
that already carries orphans is cleaned by the next sync rather than needing a migration.
All three inside the transaction that is already open, so retention is one atomic act.

Then keep it kept, the way S-44 and S-49 keep theirs: a test that reads the schema instead
of a list written by hand. `pragma_table_info` over every table in the database, find each
one other than `calls` that has a `call_id` column, and assert that after a purge none of
them holds a row whose `call_id` is gone. A fourth child table added next year is covered
on the day it is created, and the test names it in the failure.

Move the retention doc comment back onto `purge_calls`, and say in it what the contract
now is: a purge removes the call and everything keyed to it.

**Acceptance:** WHEN a call is purged by `keep_days` or by `max_calls` THEN every row in
every table keyed to it by `call_id` SHALL be gone in the same transaction; AND WHEN a
table with a `call_id` column exists that `purge_calls` does not sweep THEN the suite SHALL
fail and name that table; AND the count `purge_calls` returns SHALL stay the number of
`calls` rows removed, not the number of rows deleted in total.

**Verify:** `cargo test -q`, `cargo clippy --all-targets -- -D warnings`. Then break it:
drop the `pattern_labels` sweep and watch the schema-driven test name that table; drop the
`pattern_matches` sweep and watch it name that one; add a fourth table with a `call_id`
column and no sweep, and watch the guard catch a table no test mentions by name; count the
child rows into the return value and watch the count assertion go red.

**Must not:** change what any query answers. `pattern_counts` and the evidence join stand
unedited. Add a `FOREIGN KEY` or `ON DELETE CASCADE` to `0001_init.sql`: the schema has no
foreign keys anywhere, `PRAGMA foreign_keys` is off by default in SQLite, and rewriting a
shipped migration is a different step with a different risk. Purge anything not keyed to a
call — `jobs`, `spend` and `schedule.log` grow too and none of them is retention. Touch
`sync.rs`'s decision about *when* to purge. Delete a `patterns` row because its labels
went: a pattern outlives the calls it was measured on, and its stored `agreement` and
`sample_size` are a record of what was already paid for.

**Files (as built):** `engine/src/db.rs` (+29/−10: `CALL_CHILDREN`, the sweep as a loop
over it, and the retention doc comment moved back onto `purge_calls`),
`engine/tests/db.rs` (+176: five tests and two helpers, one of which reads the child
tables out of the schema). No brain change, no UI change, no new dependency, no migration.
294 → 299 engine tests, clippy clean, CI 4/4. **No existing assertion edited.**

**Measured, before and after, on two calls one of which is older than `keep_days`:**

| table | before | after |
|---|---|---|
| `calls` | 2 → 1 | 2 → 1 |
| `tool_calls` | 2 → 1 | 2 → 1 |
| `pattern_labels` | 2 → **2** | 2 → 1 |
| `pattern_matches` | 2 → **2** | 2 → 1 |
| the caller's sentence in `evidence` | survives the purge | gone with the call |

Four breaks, each red on exactly the tests that name it: (1) `pattern_labels` dropped from
the sweep — four red, and the guard names the table in its message; (2) `pattern_matches`
dropped — three red, same; (3) a fourth table `call_flags` added to the schema and swept by
nothing — **one** red, the guard alone, because no other test knows the table exists; (4)
child rows counted into the return value — three red on the count.

Break 3 is the whole point of the guard: it is the difference between a test that restates
`CALL_CHILDREN` and one that checks it. The orphan-sweep shape is asserted too — the guard
test inserts a `ghost` row whose call never existed, and it has to be gone after the purge.

**Learned:**

**a. A promise about deleting is the one promise that fails quietly.** Every other invariant
in this engine shows itself in a number on a chart. This one shows itself in a row nobody
looks at. `pattern_counts` joins `pattern_matches` to the selection and the evidence join
hangs off `sel.id`, so the orphans were invisible to every query in the product — which is
exactly why the sweep could go missing for the whole life of the feature without one wrong
answer being served.

**b. A comment sixty lines from its function is how a contract stops being kept.** The
paragraph that said what retention deletes was glued to the front of `dashboard()`'s
comment, and `purge_calls` had none. Two helpers had been inserted between a comment and
its function at some point and nothing catches that — rustdoc renders it, the compiler does
not care, and clippy has no opinion. The audit found the leak by reading the comment and
then reading the code sixty lines down and finding they were about different things.

**c. A rule kept for one table is not kept for the table beside it.** Third time this shape
has surfaced: S-50 (`window` parsed, `since`/`until` not), S-48 (a denylist that named the
fields it knew about), and now `tool_calls` swept while two tables with the same column
were not. The pattern is always the same — the first case is handled where it is written,
and the rule is never stated anywhere that would cover the second.

**d. So the fix is a list plus a check that the list is complete.** `CALL_CHILDREN` names
the tables; the test reads `call_id` columns out of `pragma_table_info` and fails naming
any table the list misses. Same move as S-49's `CONNECTORS` and S-44's route harvest. Break
3 is what makes it worth doing: a table nothing else in the suite mentions is caught on the
day it is created, and the failure says which table and where to add it.

**e. Sweep by orphan, not by the ids just removed.** The `tool_calls` statement already had
that shape and it is the better one for two reasons the original comment never gave: it
needs no list of what was deleted, and it heals a database that already carries orphans on
the next sync rather than needing a migration to catch up. Every graphify database in
existence has orphaned label rows right now, and this fix cleans them without one.

**f. What a count counts is part of its contract.** `purge_calls` returns a number `sync`
logs and the UI can show. Adding three tables to the sweep makes it tempting to add their
rows to the total, which would turn "we removed one call" into "we removed four things".
The doc comment now says which; break 4 is the test.

**Not done:**

- **No `FOREIGN KEY` or `ON DELETE CASCADE`.** The schema has none anywhere,
  `PRAGMA foreign_keys` is off by default in SQLite, and rewriting a shipped migration is a
  different step with a different risk. The application is the cascade.
- **Three full scans per purge where there was one.** `tool_calls` has an index on
  `call_id`; `pattern_labels` and `pattern_matches` do not. Same cost class, three times
  over, once per org per sync. An index needs a new migration.
- **`jobs`, `spend` and `schedule.log` still grow without bound.** None is keyed to a call
  and none is retention; they are a separate step.
- **A `NULL` in `calls.id` would silently disable all three sweeps.** `NOT IN` against a set
  containing NULL is never true, and `id TEXT PRIMARY KEY` permits NULL in SQLite. `Call.id`
  is a `String` so the engine cannot write one today, and S-45 keeps the brain off this
  table. Unproven path, left alone rather than guarded on a hypothesis.
- **`patterns` rows outlive the calls they were measured on**, deliberately: the stored
  `agreement` and `sample_size` are a record of what was already paid for, not a derivation
  from rows that are still there.
- **The guard proves the sweep covers the schema, not that the schema is right.** A child
  table that keys to a call by some other column name is invisible to it.

### S-52 — The other parser on the crontab line ☑ [Rust] (PR #53, 7d94113)
**PR:** one. **Depends on:** nothing. `schedule.rs` has written the morning job since S-31
and has never been audited. 386 source lines against 140 test lines — the worst src:test
ratio left in the engine.

**Files:** `engine/src/schedule.rs`, `engine/tests/schedule.rs`, `docs/spec.md`. No brain
change, no UI change, no migration, no new dependency.

**Today:** the module's thesis is that a scheduler cannot be checked by running it —
*"a crontab line does nothing until tomorrow, and the only thing there is to look at today
is what was written."* So the whole first half is pure text generation, and the tests are
about the text. The test that covers escaping says what it thinks the readers are:

> One string goes to `/bin/sh` and another to an XML parser, and a directory with a space
> and an ampersand in it breaks each of them differently.

That is two readers, and the file escapes for exactly two: `quote_str` for `/bin/sh`, `xml`
for the plist. **The crontab line has three.** cron reads it first, and cron is not a shell.

POSIX, and Vixie cron with it: in the command field, an unescaped `%` ends the command —
everything after the first one is fed to it as standard input, with later `%` turned into
newlines. The escape is `\%`. `quote_str` wraps a value in single quotes, which is right for
the shell and does nothing here, because cron's split happens before the shell is handed
anything.

Measured against the shipped binary. `graphify schedule --print --org 'q%a'` writes:

```
0 6 * * * GRAPHIFY_DB='…/graphify.db' '…/graphify' sync --org 'q%a' >> '…/schedule.log' 2>&1 # graphify schedule
```

Run that line through cron's own rule and it comes apart:

| | |
|---|---|
| command cron runs | `GRAPHIFY_DB='…' '…/graphify' sync --org 'q` |
| stdin cron feeds it | `a' >> '…/schedule.log' 2>&1 # graphify schedule` |
| `/bin/sh -n` on the command | exit **2** — ``unexpected EOF while looking for matching `'`` |
| `>> schedule.log` survived | **no** |

Three things about that failure, in order of how bad they are:

**It is silent.** The sync does not run. Nothing is written, nothing is spent, and no row
anywhere records that a morning was missed. The operator's first sign is a dashboard that
has stopped moving.

**It destroys its own diagnostics.** The redirection to `schedule.log` sits after the `%`,
so it is in the half cron feeds to stdin, not the half cron runs. The engine's one written
answer to *"why did the morning not happen"* is the file that cannot receive the reason.
What error text there is goes to cron's mail spool, which on a laptop is nowhere.

**A `%` in the path is worse than one in the org name.** `GRAPHIFY_DB='/data/50% off/…'`
truncates at `GRAPHIFY_DB='/data/50` — the binary itself is in the stdin half, so there is
not even a broken command to fail, and the same line still installs without complaint.

The plist form of the very same `Plan` is correct: launchd takes `ProgramArguments` as an
array and runs no shell, so `<string>q%a</string>` needs nothing done to it. One `Plan`,
two texts, and only the one with a second parser in front of it is wrong. `--install` on
Linux writes this line to the user's real crontab.

**Change:** small, and in the direction the file already states.

1. `cron_escape`, applied to the assembled crontab line in `Plan::crontab`: `%` → `\%`.
   Applied to the whole line rather than to each value, because `%` is cron's metacharacter
   anywhere in the command field, not a property of the values — and the time fields are
   digits and `*`, so they are unaffected. A backslash already in a path stays literal:
   cron only gives `\` meaning in front of a `%`, and the single quotes around the value
   keep the shell from giving it any.
2. The doc comment on `quote` names the reader it serves, and `crontab` names the one that
   reads before it. `xml` says why the plist needs no such thing. The finding was that the
   file could not say how many parsers its output has; the fix has to leave it saying so.

**Verify:**
- `cargo test -q` green, `cargo clippy --all-targets -- -D warnings` clean.
- A guard test that does not restate the escaping rule but runs the two parsers: for each
  hostile input, take the printed line, apply cron's transformation (split at the first
  unescaped `%`, unescape `\%`), assert nothing was split off into stdin, and hand the
  result to `/bin/sh -n`, which must accept it. Red today for `%`, green after.
- The hostile inputs are one list, used by that guard and named in one place: `%`, a
  space, `&`, `'`, `"`, `$`, backtick, `\`, `;`, `|`, newline-free. Each goes through the
  org name and through the database path.
- A test that the plist is untouched by the same inputs — no backslash appears in front of
  a `%` in the XML, because launchd would take it literally.
- Break it four ways: drop `cron_escape`; escape the org and not the paths, so only the
  carrier the obvious test covers is safe; escape the plist too; and escape `%` as `%%`,
  which is the printf habit and is not cron's rule.

**Must not:** change what the line *does* — same binary, same `sync --org`, same
redirection, same marker. Touch the plist's bytes for any input that has no `%` in it.
Validate or reject an org name: an org named `50% club` is a legal org and the line has to
carry it, not refuse it. Add a dependency to parse crontabs. Change `--at` parsing,
`which`, `absolute`, `home`, `confirm`, or either installer's flow. Rotate `schedule.log`,
teach `--install` a third platform, or purge `jobs`/`spend` — each is its own step.

**Files (as built):** `engine/src/schedule.rs` (+31/−5), `engine/tests/schedule.rs`
(+141). Two files. No existing assertion edited, no migration, no brain change, no UI
change, no new dependency. 299 → 303 engine tests.

**Measured, on the shipped binary before the change** — `--print --org 'q%a'`:

| | |
|---|---|
| command cron runs | `GRAPHIFY_DB='…' '…/graphify' sync --org 'q` |
| stdin cron feeds it | `a' >> '…/schedule.log' 2>&1 # graphify schedule` |
| `/bin/sh -n` on the command | exit 2 — ``unexpected EOF while looking for matching `'`` |
| `>> schedule.log` survived | no |

**Breaks:**

| # | break | red | what it proves |
|---|---|---|---|
| 1 | no `cron_escape` | 3 | the finding |
| 2 | escape the org, not the paths | **1** | the guard alone — every org-name test still passes, because the org is the carrier they test |
| 3 | escape the plist too | 1 | a backslash would land inside the launchd argument |
| 4 | `%` → `%%` | 3 | printf's habit is not cron's rule |

**Learned:**

a. **Count the parsers, not the escapes.** The file had one escape per reader and was
   confident about it — `quote` for `/bin/sh`, `xml` for the plist, and a test whose own
   docstring says "one string goes to `/bin/sh` and another to an XML parser". The count was
   wrong by one because a reader that runs *before* the one you named does not look like a
   reader. cron is not a shell and never was.

b. **A failure that eats its own log is worse than a loud one.** `>> schedule.log` sits
   past the `%`, so the truncation that stops the morning also removes the redirection that
   would have recorded it. The rule this suggests: when a generated command carries both the
   work and the record of the work, a defect in the carrier takes both. The record has to be
   the thing you check survives, and the guard asserts exactly that.

c. **Two texts from one `Plan`, and only one was wrong.** The plist needed nothing — an
   array of arguments handed to launchd has no shell and no metacharacter. That asymmetry is
   the whole finding in one sentence, and it is why break 3 exists: the fix for one text is a
   bug in the other.

d. **The guard found the rule the fix depended on.** The first `cron_reads` treated a
   backslash as escaping anything, and `quote_str`'s `'\''` went red on it. Checking cronie's
   `do_command.c` settled it: the backslash is removed only in front of a `%`, and passes
   through untouched everywhere else — which is why `find … \;` works in a crontab and why
   the shell quoting this file already had is safe. Writing the model of the other parser is
   what turned an assumption into a citation.

e. **The same shape as S-51 and S-49, in the break table.** Break 2 escapes the org name and
   not the paths, and every org-name test still passes: only the guard, which carries each
   hostile input through both the org and the database path, goes red. A rule kept for one
   carrier is not kept for the one beside it, and the test that notices is the one that
   enumerates the carriers rather than picking the obvious one.

f. **Applied to the line, not the values, and that is a claim about cron rather than about
   taste.** `%` is a metacharacter of the command field wherever it stands, including in text
   no value produced. Escaping per value would be correct today by accident — every `%` in
   the line happens to arrive inside a quoted value — and wrong the moment the template grows
   a literal one.

**Not done:**

- **A `\` sitting immediately before a `%` is not reached.** cron's escape flag is consumed
  by the second backslash, so `a\%b` in a directory name goes back to being a separator. Past
  that point crons stop agreeing with each other; the doc comment says so rather than
  guessing, and no test claims it.
- **`--print` is discarded, so `graphify schedule --print --install` installs.** `cli.rs`
  destructures it as `print: _` while its help says "write nothing". Logged in
  `docs/backlog/bugs.md`; it is a `cli.rs` defect, not a `schedule.rs` one.
- **`schedule.log` still never rotates**, and nothing prunes `jobs` or `spend`. Same step as
  the retention S-51 left open.
- **`--install` still knows macOS and Linux only**, and still cannot check that the job it
  loaded will actually fire — that is tomorrow's fact, which is the module's founding
  problem.
- **`which` finds a file, not an executable.** A directory entry named `graphify-brain` that
  nobody can run is written into the line as though it were the brain.
- **Nothing on Abhishek's machine is scheduled.** `graphify schedule --install` is still his
  to answer; this step only makes the line it would write correct.

### S-53 — A flag that decides nothing ☑ [Rust] (PR #54, 8849cd9)

**PR:** one. **Depends on:** nothing. Promoted from `docs/backlog/bugs.md`, where it was
logged on 2026-09-10 while auditing `schedule.rs` for S-52. The one open entry in the
backlog, and the only discarded binding in `engine/src`.

**Files:** `engine/src/cli.rs`, `engine/tests/cli.rs`, `docs/spec.md`,
`docs/backlog/bugs.md`. No brain change, no UI change, no migration, no new dependency, and
no change to `schedule.rs` — the text it generates is S-52's business and is already right.

**Today:** `cli.rs` declares four things about the `schedule` subcommand and reads three.

```rust
Command::Schedule {
    print: _,
    install,
    org,
    at,
} => {
```

`--print`'s help says *"Print both and write nothing. What happens anyway with no flags."*
The second sentence is true and is what makes the first one look harmless: with no flags the
command prints, so a flag that means "print" appears to be a no-op worth spelling for
readability. It is not a no-op. It is a promise — *write nothing* — and nothing in the
dispatch keeps it, because `print` is destructured into `_` and never looked at. What decides
the branch is `install` alone, so `--print` is not a flag at all: it is the absence of
`--install`, and it stops being even that the moment `--install` is also typed.

Measured against the shipped binary, with stdin closed so nothing could be written:

| invocation | crontab line printed | launchd plist printed | write prompt |
|---|---|---|---|
| `schedule` | yes | yes | no |
| `schedule --print` | yes | yes | no |
| `schedule --install` | no | yes | **yes** |
| `schedule --print --install` | **no** | yes | **yes** |

The last two rows are byte-identical — 1,478 bytes each, `diff` empty. So `--print` is not
partly honoured and it does not lose a fight: it is inert. An operator who typed both flags
did not get "print, then install". They got `--install`, they were not shown the crontab line
they asked for, and they were asked

```
That goes to /Users/…/Library/LaunchAgents/ai.graphify.daily.plist.
Write it and load it? [y/N]
```

about a real path in their real home directory, in answer to a command that contained the
word `--print`.

**What keeps this small, and what does not.** `confirm` is still asked, and a closed stdin
still reads as no — S-31's "must not: install without confirm" holds, and this is why the
defect is a wrong prompt rather than a wrong write. What is not small is the shape: two flags
name opposite intentions, the destructive one wins silently, and the flag that would have
stopped it is discarded at the pattern that binds it. A prompt is a thin thing to have left
between a documented "write nothing" and a write.

**Change.** Refuse the pair at parse time rather than picking a winner:

```rust
/// Print both and write nothing. What happens anyway with no flags.
#[arg(long, conflicts_with = "install")]
print: bool,
```

Neither flag has to win, the ambiguity is answered where it was created, and the dispatch is
left with one question — `install` or not — which is the one it was already answering. The
discarded binding stays discarded, but it is no longer a lie: by the time the arm runs, clap
has guaranteed at most one of the two is set, and `--print` and no flag at all are the same
thing. The comment on the pattern says that, so the next reader does not have to re-derive
it.

**Guards.** Two, in `engine/tests/cli.rs`:

1. **The pair is refused, and refused by name.** `schedule --print --install` exits 2 with
   both flag spellings in the message. Not "the output differs" — a parse error is the only
   result that cannot be reached by the branch quietly preferring one flag.
2. **The flags are not interchangeable.** `--print` and `--install` are each run with stdin
   closed and their outputs must differ, which is the property the measurement above found
   missing. It is the assertion that would have gone red on the shipped binary for the pair,
   held here for the singles so the fix cannot be "make them the same on purpose".

And one over the whole surface, the S-51 shape: every subcommand and every long flag
harvested from clap's own `--help` output, compared against a written table. A flag added,
renamed or removed forces the table to be edited, which is the moment somebody has to say
what the flag does. It proves the surface is written down, not that any flag is honoured —
said in its own doc comment, because that is exactly the gap this step was found in.

**Must not:** change what `--print`, `--install`, `--org` or `--at` do when typed alone.
Change `schedule.rs` — the plan, the text, the confirm, either installer. Add a flag, remove
one, or rename one. Make `--print` win over `--install`, or `--install` win over `--print`:
the pair is a question the operator has to answer, not one to answer for them. Teach the
guard to run `sync`, `assistants` or `serve` — they reach a network, a key store or a port.
Turn the harvest table into a generated file: a list nobody has to look at is not a moment
where anybody says what a flag does.

**Verify:** `cargo test -q`, `cargo clippy --all-targets -- -D warnings`, and the breaks —
(1) drop `conflicts_with` → the refusal test goes red; (2) `conflicts_with = "org"`, the right
mechanism naming the wrong pair; (3) drop a flag from the harvest table → the surface test
goes red naming it; (4) make `--install` with a closed stdin print what `--print` prints →
the interchangeability test goes red. Break 2 as first written — keep `conflicts_with` and
let the arm run `schedule::print` before `install` when both are set — is not a break at all:
the pair never reaches the arm, so the change is dead code and nothing goes red. Substituted
during verification, and this list corrected rather than left describing a test that could
not exist.

**Files (as built):** `engine/src/cli.rs` (+6 −1), `engine/tests/cli.rs` (+115). 303 → 306
engine tests. No existing assertion edited.

**Measured before:**

| invocation | crontab line printed | plist printed | write prompt | bytes |
|---|---|---|---|---|
| `schedule` | yes | yes | no | 2,038 |
| `schedule --print` | yes | yes | no | 2,038 |
| `schedule --install` | no | yes | **yes** | 1,478 |
| `schedule --print --install` | **no** | yes | **yes** | **1,478** |

`diff` between the last two rows: empty.

**Breaks:**

| # | break | red | what it proves |
|---|---|---|---|
| 1 | drop `conflicts_with` | **1** | the refusal is the whole fix — and the defect was invisible to the other 305 tests |
| 2 | `conflicts_with = "org"` | 5 | the pair named is load-bearing, not the attribute |
| 3 | drop `--at` from the harvest table | 1 | the table is compared, not decorative |
| 4 | `--install` prints instead of installing | 2 | the flags are told apart by behaviour, not by spelling |

Counted with `--no-fail-fast`. `cargo test` stops at the first failing target and `cli` sorts
before `schedule`, which understated break 2 by four until the flag was added.

**Learned:**

a. **A flag is a promise, and `_` is where promises go to be discarded.** The pattern
   `print: _` is the whole defect, and it is one character wide. Nothing in Rust objects: an
   explicit discard is exactly how you tell the compiler you meant it, so the one tool that
   would have caught an unused binding was told to look away. The only other reader is a
   person, and to a person `print: _` reads as tidy.

b. **The harmless-looking half is what hid it.** `--print` with no `--install` does the right
   thing, because printing is the default — so every test of `--print` passed, and the flag
   looked honoured. Sameness had to be measured against the *other* flag, the one that
   writes, before there was anything to see. A flag that agrees with the default cannot be
   tested against the default.

c. **Break 1 turned one red test out of 306.** Same shape as S-52's break 2 and S-51's break
   3: the defect lived in the gap between what the tests covered and what the surface
   claimed, and the only assertion that could see it is the one written for it. A count of
   305 green tests says nothing about the 306th claim.

d. **Refuse the pair rather than pick a winner.** Either flag winning is a decision made on
   the operator's behalf about which of two things they meant, and one of the two writes to
   their home directory. `conflicts_with` moves the answer to parse time, where the question
   was actually asked, and leaves the dispatch with the one question it was already
   answering. It also means no branch has to be trusted to get an order right.

e. **The confirm prompt is what kept this a wrong prompt instead of a wrong write** — and
   that is a thin thing to have been relying on. S-31's "must not: install without confirm"
   held, and it held alone. A guarantee at the end of a chain does not excuse a broken link
   in the middle of it; it just decides how bad the report is.

f. **The surface guard says what it does not prove.** Harvesting flags from clap's own
   `--help` catches a flag added, renamed or removed, which is the moment somebody has to
   write down what it does. It does not catch a flag that is written down and ignored — which
   is precisely this step's defect, and the doc comment says so rather than letting the green
   tick imply otherwise. Same honesty S-51's schema guard needed.

g. **A one-word-per-line harvest loses a flag that grows a short alias.** `-i, --install`
   puts the long flag second, and the first version dropped it without a sound. Caught in
   self-review, fixed by taking the leading run of flag-shaped words, and checked by adding a
   short alias and watching the test stay green.

**Not done:**

- **`print` is still discarded.** With the pair refused, `--print` and no flag at all are the
  same thing and the arm has nothing to read — the comment says that, and it is now true. A
  future third flag would have to re-answer it.
- **The harvest covers long flags only.** Short aliases are not in the table by design; a
  subcommand added is caught only because its flags are looked up by name, so a whole new
  subcommand nobody adds to the array is invisible until somebody notices the count.
- **The guard does not run `sync`, `assistants` or `serve`** — they reach a network, a key
  store or a port. Their flags are harvested from `--help` and no further.
- **`schedule.log` still never rotates**, nothing prunes `jobs` or `spend`, `--install` still
  knows macOS and Linux only and still cannot check that the job it loaded will fire, and
  `which` still finds a file rather than an executable. All S-52's, all unchanged.
- **Nothing on Abhishek's machine is scheduled.** `graphify schedule --install` is still his
  to answer.

### S-54 — The rows the purge cannot see ☑ [Rust] (PR #55, 684b370)
**PR:** one. **Depends on:** nothing. S-51 finished retention over the tables keyed to a
call; this is the table that holds a call's text without holding its id.
**Files:** `engine/migrations/0003_jobs_org.sql`, `engine/src/db.rs`, `engine/src/jobs.rs`,
`engine/src/sync.rs`, `engine/tests/db.rs`, `docs/spec.md`. No brain change, no UI change,
no new dependency.

**Today:** retention is the one promise this product makes about deleting data. An org sets
`keep_days`; every `sync` calls `purge_calls`, which since S-51 takes the call and every row
keyed to it — `tool_calls`, `pattern_labels`, `pattern_matches`, read out of the schema so
the list cannot go stale.

`jobs` is not on that list and cannot be: it has no `call_id` column. What it has is the
call's words. A labelling job's row holds `input` (the request, naming the calls), `output`
(the model's verdicts, each with an `evidence` string quoted out of the transcript) and
`log` (every line the brain printed, scrubbed of keys by `Redact` and of nothing else).
Measured against the shipped engine — one call, one labelling job over it, `purge_calls`
with `keep_days = 14`:

| after the purge | |
|---|---|
| calls | 0 |
| jobs | 1 |
| job rows still quoting the deleted call's transcript | **1** |

The call is gone from `calls`, from `tool_calls`, from both pattern tables. The sentence the
model quoted out of its transcript is still in the database, in a column no retention rule
reaches.

**And nothing will ever read it.** The router has `GET /api/jobs/{id}`, `POST …/go` and
`POST …/stop`. There is no list route. Once the browser that started a job has forgotten the
id, that row is unreachable from the product and permanent in the file — the only data in
graphify that is both unreadable and undeletable. It is also the only table that grows
without bound: one row per job, each carrying the whole of what the brain said, in the file
the operator backs up.

`spend` is not this problem and is measured rather than assumed: `PRIMARY KEY (day, org_id)`
is one row per org per day, 365 a year, and the daily cap reads it. It stays.

**Change:**

1. `0003_jobs_org.sql`: `ALTER TABLE jobs ADD COLUMN org_id INTEGER`, backfilled from
   `json_extract(input, '$.org')`, and an index on `(org_id, created_at)`. Every row this
   code has ever written carries the org there, because `create_job`'s one caller builds
   `{"org": …, "body": …}` — so the backfill is not a guess, it is the same fact moved to
   where a `WHERE` can reach it.

2. `create_job` takes the org and writes it to the column. It was always in hand at the call
   site (`jobs.rs` has it as a parameter, and passes it to `finish_job` to book the spend);
   it was only ever stored somewhere that needs a parser.

3. `purge_jobs(org_id, keep_days)`, one statement, called from `sync.rs` beside
   `purge_calls` on the same `keep_days`. A job older than the org's retention goes, unless
   its status says a subprocess is alive.

**The live rows are named, and the dead ones are not.** `running` and `waiting` mean a child
is working or is blocked on a `GO`, and that row is the only record that one of `MAX_LIVE`
slots is held — deleting it frees a slot that is not free. Every other status is a job that
has stopped. The filter names the live pair rather than listing the terminal three, so a
status added later is purged by default: for a defect whose shape is *rows that never
leave*, the safe direction for the unknown case is out.

**Acceptance:** WHEN a call is purged THEN no `jobs` row belonging to that call's org and
older than its `keep_days` SHALL remain; AND WHEN a job is `running` or `waiting` THEN it
SHALL survive a purge whatever its age; AND WHEN a job belongs to an org THEN that org's
`keep_days` and no other org's SHALL decide it; AND WHEN a database predates this step THEN
every `jobs` row in it SHALL come out of the migration carrying the org its `input` names.

**Guards.** Three in `engine/tests/db.rs`:

1. **The retention table.** Every table in `sqlite_master` is either swept by retention or
   named in an exemption list with the reason it is not. Harvested from the schema, so a
   table added later is red until somebody writes down what retention does about it. The
   S-51 shape moved one layer out: from *the columns that name a call* to *the whole file*.
2. **A live job outlives its retention.** A `running` job dated before any `keep_days` this
   suite uses is still there after the purge.
3. **A purge is one org's.** Two orgs, a finished old job each, a purge of one — the other
   org's row is untouched. The column exists to make that a `WHERE`.

**Must not:** delete a row a subprocess is still writing to. Delete `spend` — it is a ledger
the daily cap reads, and losing a row raises that day's cap by exactly what it held, which
is S-39's defect by another route. Give `jobs` a foreign key or a cascade: `0001_init.sql`
has neither anywhere and the application is the cascade, by decision. Change what
`purge_calls` deletes, or edit an assertion in the tests that cover it. Add a `GET
/api/jobs`: whether a job history is a thing the product shows is a product decision, and
this is a retention step — it deletes rows nobody can read, it does not decide to make them
readable. Read the org out of `input` at purge time: the column is the point, so that a
purge is a `WHERE` and not a parse. Prune by row count as well as age — `max_calls` has a
reason on `calls` and no counterpart here.

**Verify:** `cargo test -q`, `cargo clippy --all-targets -- -D warnings`. Then break it:
(1) drop the status filter → the live-job guard goes red; (2) purge every org's jobs rather
than the one named → the two-org guard goes red; (3) drop the `purge_jobs` call from
`sync.rs` → the retention guard goes red; (4) add a table to the schema and leave it out of
both lists → the retention table goes red naming it; (5) drop the backfill from the
migration → a row written before this step comes out with no org and is never purged again.
A sixth was added during the step and is not a break of the plan but of a thing the plan did
not have: drop `json_valid` from the backfill and one row of text that is not JSON stops the
database from opening at all. Break 3 also had to be *given* something to break — see
**Learned (c)**.

**Files (as built):** `engine/migrations/0003_jobs_org.sql` (new, 20), `engine/src/db.rs`
(+46 −7), `engine/src/jobs.rs` (+1 −1), `engine/src/sync.rs` (+5), `engine/tests/db.rs`
(+224), `engine/tests/sync.rs` (+35), `engine/tests/jobs.rs` (+8 −7, four call sites taking
the org their fixture already had). 306 → 313 engine tests. No existing assertion edited.

**Breaks:**

| # | break | red | what it proves |
|---|---|---|---|
| 1 | drop the status filter | 2 | a live job's row is not a record to be tidied away |
| 2 | purge every org rather than the one named | 1 | the column is used, and used as a filter |
| 3 | drop the `purge_jobs` call from `sync.rs` | 1 | the wiring is asserted, not assumed |
| 4 | add a table and leave it out of both lists | 1 | the retention table is compared, not decorative |
| 5 | drop the backfill | 1 | the rows already in the file are covered, not only new ones |
| 6 | drop `json_valid` | 1 | `malformed JSON`, and the database stops opening |

Counted with `--no-fail-fast`.

**Learned:**

a. **A table can hold a call without naming one.** S-51's guard was sound and its subject was
   too narrow: it harvested the columns called `call_id` and proved the sweep covered every
   one of them. `jobs` holds the same words in `input`, `output` and `log` and has no such
   column, so a guard built out of the schema's column names could never see it. The fix to
   a guard that reads the schema is not a better query — it is a wider question: not *which
   tables name a call*, but *what does retention do about every table there is*.

b. **The fact was already in the row; it was in a shape a `WHERE` could not use.** The org
   was written into `input` as JSON and handed to `finish_job` as an argument. Nothing had
   to be discovered to make retention possible — a value had to be moved from a blob to a
   column. That is why the backfill is not a guess: it reads the same JSON that was always
   there.

c. **A helper nobody calls is the defect S-53 shipped a fix for, and I nearly repeated it.**
   `purge_jobs` was written, tested directly, and green — and dropping its one call from
   `sync.rs` turned *nothing* red, because every test called the helper rather than the path.
   Break 3 was what found it. A unit test of a helper says the helper works; it does not say
   anybody asks it to. The test in `tests/sync.rs` is the one that would have gone red.

d. **Excluding the live statuses is not the same as listing the dead ones**, and the choice
   is about the case nobody has thought of yet. A status added later is either purged by
   default or kept by default. For a table whose defect is rows that never leave, the safe
   default is out — and the two statuses that must never be swept are named, because those
   rows are also `MAX_LIVE` slots and deleting one frees a slot that is not free.

e. **A migration is the one statement that can cost every future start.** `json_extract`
   over text that is not JSON raises; a raise fails the migration; a failed migration runs
   again on the next open and fails again. The unguarded version trades a database for a
   column. `json_valid` was added in self-review on suspicion and then *measured* — the
   break prints `malformed JSON` and `Db::open` returns an error — because a comment giving
   a reason that is not the reason is its own kind of defect.

f. **`spend` was checked rather than assumed.** It looked like the same problem and is not:
   `PRIMARY KEY (day, org_id)` is one row per org per day, and the daily cap reads it.
   Deleting a row there raises that day's cap by exactly what it held, which is S-39's
   defect by another route. The measurement is the reason it is in the exemption list with a
   sentence rather than in the sweep.

g. **The row nobody can read is the row nobody deletes.** There is no `GET /api/jobs`, so a
   finished job is unreachable the moment its id is forgotten. That is what let eleven steps
   pass without anybody noticing the table: it is not on a screen, so it is not on anyone's
   mind. Unreadable and undeletable is a bad pair, and only one half of it is this step's.

**Not done:**

- **No `GET /api/jobs`.** Whether a job history is something the product shows is a product
  decision; this step deletes rows nobody can read and does not decide to make them
  readable. If it ever does, this retention is what makes the list finite.
- **A row whose `input` is not JSON keeps no org and is never purged.** That is the trade in
  Learned (e) and it is the right one, but it is a row that lives forever, and nothing
  reports it. No such row can exist from this code; the guard is for the file, not the code.
- **A job is purged on its org's clock, and an org that is never synced never runs one.**
  `purge_jobs` is called from `sync`, exactly where `purge_calls` is, so an org nobody syncs
  keeps its calls and its jobs alike. That is pre-existing and unchanged.
- **Nothing prunes by row count.** `max_calls` has a reason on `calls`; there is no
  counterpart here, and a single day can hold more jobs than a year of them.
- **`schedule.log` still never rotates.** The file on disk is the other unbounded thing a
  daily cron writes, and it is not a table. S-52's, still open.
- **The `spend` exemption is a sentence, not a mechanism.** Nothing stops somebody adding a
  sweep over it later; what the guard guarantees is that they will have to edit a line that
  says why they should not.

### S-55 — The ceiling one of the three clients never receives ☑ (PR #56, 78328a9)
**PR:** one. **Depends on:** nothing. S-20 wrote the cost table; `test_cost.py` has proved
since then that every client in `clients.baml` has a *price*. Nothing has ever proved that
one has a *bound*, and an estimate is the two multiplied.

**Files:** `brain/baml_src/clients.baml`, `brain/tests/test_wire.py` (new), `docs/spec.md`.
No engine change, no UI change, no new dependency.

**Today:** the second Must-never is *"Call a model without a shown cost and an explicit go.
Daily modes have a hard USD cap and stop when reached."* Every price the brain shows is
built the same way — input tokens counted at an over-counting rate, output tokens priced at
`MAX_OUTPUT_TOKENS = 4_096` — and every module that does it writes down why the output half
is allowed to be a fixed number rather than a guess. `plan.py:89`:

> The `max_tokens` BAML sends with every call. This is what makes the output half of the
> ceiling a bound rather than a guess: no answer can be longer than this, so no answer can
> cost more output than the cap check allowed for.

`label.py:61` and `ask.py:176` say the same thing in their own words. It is true of two of
the three clients. Rendering the request BAML would send, without sending it:

| client | provider | `max_tokens` on the wire | body keys |
|---|---|---|---|
| `Opus` | anthropic | 4096 | `max_tokens, messages, model, system` |
| `Sonnet` | anthropic | 4096 | `max_tokens, messages, model, system` |
| **`GPT`** | openai | **absent** | `messages, model` |

No client block in `clients.baml` names `max_tokens`. The anthropic requests carry one
because the Messages API requires it and BAML fills a default in; the openai request carries
nothing, because that API does not require it and an omitted `max_tokens` means *up to the
model's own output limit*. So for `gpt` the quote's output half is a figure with no
counterpart in the request: $12.00 per million out × 4,096 tokens = **$0.049152** promised
per call, against a request that names no ceiling. A 500-call labelling run is 25 batches
and $1.2288 of quoted output, and what actually comes back is bounded by the model and not
by anything graphify asked for. The daily mode subtracts the same quote from the same cap.

`gpt` is not hypothetical. `ui/src/api.ts:483` is `MODELS = ['sonnet', 'opus', 'gpt']`, it
is the third option in the wizard's and `Ask`'s dropdowns, and `engine/src/ask.rs:97` offers
it by name.

**Why it survived twenty steps.** Three tests already assert this, one per module, all named
`test_baml_still_caps_the_output_where_the_estimate_says_it_does` — and all three render
with the *declared* client. Every function in `baml_src/` declares `client Sonnet` and every
call site overrides it with `with_options(client=cost.CLIENTS[model])`, so the three
assertions in the suite check the one client the run may never use. They cover three of the
six functions on one of the three clients: **3 of 18**. `test_plan.py`'s `request()` helper
builds the body and returns `(system, user)` from it, dropping the rest, so `PlanPattern`
and `ClarifyPattern` have never had the number read off them at all; `RefineRule` has not
either.

**Change:**

1. `max_tokens 4096` in each of the three client blocks in `baml_src/clients.baml`, with the
   sentence saying why it is written rather than inherited: a default belongs to a provider,
   and the estimate belongs to graphify. Measured — the openai body gains the key and the
   two anthropic bodies are byte-identical to what they already sent.

2. `tests/test_wire.py`: for every BAML function × every BAML client, render the request and
   assert `max_tokens` equals the constant the module that prices it uses. Both lists are
   harvested from `baml_src/`, not typed out: the functions from `^function (\w+)`, the
   clients from the same `client<llm>` regex `test_cost.py` already reads that file with.

**The arguments are a table and the functions are not.** Each function takes different
arguments, so the harvest cannot render them generically. The table maps a harvested name to
the smallest arguments that render, and is compared against the harvest in both directions —
a function added to `baml_src/` and not to the table is red and named; an entry left behind
by a deleted function is red too. That is S-51's shape and S-54's: the list is not the
guard, the comparison is. What the guard buys is that a seventh BAML function, or a fourth
client, cannot be added without somebody stating what bounds its output.

**Acceptance:** WHEN any BAML function is called on any BAML client THEN the request SHALL
carry `max_tokens` equal to the `MAX_OUTPUT_TOKENS` its module prices with; AND WHEN a
function is added to `baml_src/` THEN the suite SHALL fail naming it until it is rendered;
AND WHEN a client is added THEN the suite SHALL fail naming it.

**Guards.** In `brain/tests/test_wire.py`:

1. **Every function × every client carries the bound.** Eighteen rendered bodies today, and
   the count is the product of two harvests rather than a number in the test.
2. **The rendered table is the harvest.** Symmetric difference in both directions, so the
   test names the function nobody wrote arguments for.
3. **The clients rendered are the clients declared.** Same, against `client<llm>`.

**Must not:** call a provider — every assertion here is over a request that is built and
never sent, and no key is needed to build one. Change `MAX_OUTPUT_TOKENS`, in either module
that declares it: this step makes the wire agree with the number, it does not pick a new
number. Delete or edit the three existing per-module assertions — they are three of the
eighteen and they stay; a duplicated guard is not a defect. Move `MAX_OUTPUT_TOKENS` into
one shared constant: `plan.py` and `label.py` declare it separately on purpose and the new
guard reads each module's own, so drift between them is now red rather than tidied away.
Add a fourth client, a price, or a model. Touch the estimate arithmetic, `FIXED_PROMPT_CHARS`
or `CHARS_PER_TOKEN`. Reach for `baml_client/` as the source of the harvest — it is
generated and not committed, and the file a person edits is the file the guard should read.



**Files (as built):** `brain/baml_src/clients.baml` (+14), `brain/tests/test_wire.py` (new,
143 lines), `docs/spec.md`. Two source files, 157 lines added, none removed. No engine
change, no UI change, no new dependency, and no existing assertion edited.

**Verify:** `uv run pytest -q` 188 → 208, 0 failed. CI 4/4 (engine and ui unchanged and
green). Six breaks, all red:

| break | red | proves |
|---|---|---|
| 1 · drop `max_tokens` from the `GPT` block | **7** | the defect itself: six functions on the openai client, plus the file guard |
| 2 · drop it from the `Opus` block | 1 | caught by the file guard alone — anthropic's default is 4096 today, so no rendered body changes |
| 3 · set the `GPT` ceiling to 8192 | 6 | the number is asserted, not its presence |
| 4 · drop `RefineRule` from the render table | 1 | the table is compared to the harvest, and the failure names it |
| 5 · add a seventh function to `label.baml` | 1 | a function added later cannot ship unrendered |
| 6 · `plan.MAX_OUTPUT_TOKENS = 8_192` | 6 | the wire and each module's own constant are held together |

Guard 3 as specced — *the clients rendered are the clients declared* — was written, and then
deleted in self-review: `test_cost.py:122` already holds `clients.baml` and `cost.CLIENTS` to
each other, and the parametrize harvests the clients from the file, so the test could only
have proved the list against itself. What replaced it is the per-block presence check that
breaks 1 and 2 both land on, and it reads whole `client<llm> … {}` blocks rather than
counting lines over the file — two ceilings in one block cannot stand in for a missing one in
the next.

**Learned:**

a. **Half a guard reads exactly like a whole one.** `test_cost.py` has proved since S-20 that
   every client in `clients.baml` has a price, and it says so in a docstring that names the
   failure it prevents — *"a model that can be called but not priced is a model whose spend
   the daily cap cannot count"*. Every word of that is true and it is half the estimate. The
   other half, the ceiling, had no file at all. A price with no bound is not a quote.

b. **A default is not a decision.** The number was right on two clients for a reason nobody
   chose: the anthropic Messages API requires `max_tokens`, so BAML supplied one, and it
   happened to be 4,096 — the same figure `plan.py` and `label.py` had independently written
   down. Nothing connected them. The openai API does not require the field, so nothing was
   sent, and the same code that called the number a bound went on calling it one.

c. **The three tests that existed rendered a client the product may never use.** Every
   function declares `client Sonnet` and every call site overrides it with
   `with_options(client=cost.CLIENTS[model])`, so the assertion and the run disagreed about
   which client was being checked. That is the whole of why this survived twenty steps: a
   guard aimed one inch off the thing it names is indistinguishable from a guard, until the
   parameter it fixed becomes the parameter that is wrong.

d. **The harvest has to run over the file a person edits.** `baml_client/` is generated and
   gitignored; a harvest over it would prove the repository agrees with the last
   `baml-cli generate` rather than with itself. `baml_src/*.baml` is the source, and CI
   generates from it before pytest for exactly this reason (a note already in `ci.yml`).

e. **A table beside a harvest is not a list, it is a comparison.** The six functions do not
   share a signature, so the arguments cannot be invented — `RENDERS` maps each harvested
   name to the smallest arguments that render. The guard is the symmetric difference in both
   directions, so a seventh function is red and named, and an entry left behind by a deleted
   one is red too. Same shape as S-51's schema sweep and S-54's retention table: the list is
   never the guard.

f. **The module is in the table for a reason.** `RENDERS` names which module prices each
   function and asserts against *that module's* `MAX_OUTPUT_TOKENS`. `plan.py` and `label.py`
   declare the constant separately, on purpose; reading one shared value would have made
   break 6 impossible and turned a drift between two ceilings into a number nobody notices.

g. **The one that changed nothing is the one worth writing down.** Break 2 — dropping the
   line from an anthropic client — alters no rendered request today. It is red because a
   file guard says every client block writes its own ceiling. That test exists for the
   version bump that has not happened yet, which is the only kind of defect this step could
   still have shipped.

**Not done:**

- **The three per-module assertions stay.** They are three of the eighteen and a duplicated
  guard is not a defect; deleting them was on the Must-not.
- **`MAX_OUTPUT_TOKENS` is still declared twice**, in `plan.py` and `label.py`, and imported
  from the second by `ask.py` and `synth.py`. Not merged, per Learned (f).
- **The guard renders requests; it does not send them.** What a provider does with a
  `max_tokens` it was sent is the provider's, and no test here can reach it. `4096` on the
  wire is a bound because the API says so, which is a fact about the API.
- **Nothing checks that 4,096 is a sensible ceiling** — only that the request and the estimate
  agree on it. A batch truncated at 4,096 tokens is a different defect and not this one.
- **`retry_policy Backoff` is still 3 retries**, and a retried call is billed again. The
  estimate prices one call. Pre-existing, unmeasured, and not this step's.
- **`schedule.log` still never rotates**, nothing prunes `jobs` by row count, and O-06 — the
  Vapi key pasted in chat — is still unrotated.

### S-56 — What a call costs when the provider does not say ☑ (PR #57, bd14d41)

**PR:** one. **Depends on:** nothing. S-55 made the request carry the ceiling the estimate
prices. This is the other side of the same call: what gets *booked* once the answer is back.

**Files:** `brain/src/graphify_brain/cost.py`, `plan.py`, `label.py`, `ask.py`, `synth.py`,
`brain/tests/test_booked.py` (new), one fixture line in `brain/tests/test_plan.py`,
`docs/spec.md`. No engine change, no UI change, no new dependency.

**Today:** four functions turn a provider's answer into money, and all four are the same
line:

```python
usage = collector.last.usage
return cost.estimate(usage.input_tokens or 0, usage.output_tokens or 0, model)
```

`plan.py:236` (`charged`, for both `plan` and `clarify`), `label.py:248` (`call_batch`),
`ask.py:203` (`ask`), `synth.py:213` (`_spent`, for both `SynthesizeRule` and `RefineRule`).
Six model calls, four copies of one rule.

`Usage.input_tokens` and `Usage.output_tokens` are `Optional[int]` in BAML's own type
signature, because whether a provider reports usage is the provider's to decide. `or 0` is
the answer this brain gives to that: a call whose cost is unknown is written down as a call
that was free.

**Zero is already taken.** It is the correct booking for a `daily` run in free mode, for a
labelling run that stopped at the cap before sending anything, and for a pattern that was
recounted by rule alone. So the value that means *"this cost nothing"* and the value that
means *"nobody knows what this cost"* are the same value, and nothing downstream can tell
them apart. `engine/src/db.rs:750` is `if cost_usd > 0.0 { INSERT INTO spend … }` — a
zero-cost job writes no ledger row at all, which is right for the free run and is, for the
other one, a model call that the ledger has no record of.

**Two caps, one substitution.** Measured on a real run through `label`, thirty calls at
three to a batch, the cap set to exactly one wave (`CONCURRENCY = 3`). The only difference
between the two rows is whether the provider reported usage:

| provider | batches sent | `usd` reported | `stopped` | real spend, at the ceiling |
|---|---|---|---|---|
| reports usage | 3 | $0.129684 | `"cap"` | $0.129684 |
| **says nothing** | **10** | **$0.000000** | **`null`** | **$0.432280** |

The run cap is the first casualty and it is the closer one. `label._label` accumulates
`spent` from what `call_batch` returns and hands it to `_affordable`, which reserves the
next wave against `job.max_usd`. With `spent` stuck at zero, every wave is priced as though
it were the first, so a cap that fits one wave fits all of them — here 3.3× the number the
analyst clicked go on, and the result says `stopped: null`, which is the brain reporting
that it finished within budget.

The daily cap is the second. `usd` goes up to `jobs.rs:628`, into `finish`, into `spend`,
and `sync.rs:222` computes the day's remaining budget as `cap_usd - spend_on(day, org)`.
A run booked at zero leaves that subtraction unchanged, so every later run that day is
quoted against a budget that never shrank. That is the S-39 failure exactly — *"a `done` row
carrying a cost that no ledger counted, which would raise the day's cap by exactly that
much"* — reached through a different door. S-39 fixed the write failing. This is the number
being absent before the write is even attempted.

**Reachability, plainly.** Both clients are pinned to `api.anthropic.com` and
`api.openai.com`, and both report usage on every response, so the trigger is not live today
and no run has been mis-booked. What is live is the mechanism: the code's answer to *"I do
not know what that cost"* is *"it was free"*, in the one place where being wrong quietly
raises a limit. The fifth Must-never — *"Render a missing value as 0. NULL → —"* — is a rule
this repository has already paid for twice, in D-12's `Option<T>` and in the `estimate_usd
?? 0` entry in `docs/backlog/bugs.md`, and both of those were display. This one is money.

**Change:**

1. **`cost.booked(usage, model, ceiling)`**, one function, the only place in the brain that
   reads a token count off a provider. Both counts present: the provider's arithmetic, as
   now. Either count absent: the **ceiling** — the number this same call site already
   computed, already showed the analyst, and already checked against the cap. All-or-nothing
   rather than mixing a real input count with a ceiling output, because that third number is
   neither what was billed nor what was quoted.

2. The four wrappers keep their names and their seams and become one line each, and each of
   the six call sites passes the ceiling it already has in hand: `plan_usd` and
   `clarify_usd` in `plan.py`, `batch_usd` in `label.py`, `estimate(job)` in `ask.py`,
   `_synthesize_usd` and `_refine_usd` in `synth.py`. No new arithmetic — every one of those
   is the number `afford` or `_affordable` was already given.

**Why the ceiling and not a refusal.** The call has been made and the money is gone; there is
nothing left to refuse. Booking the ceiling over-books, which is the only direction a cap can
be wrong in safely, and it promises nothing new — it is the figure the analyst approved
before the call went out. A run that books ceilings will stop early rather than late, and
`stopped: "cap"` on a run that could have afforded one more batch is a smaller failure than
a run that reported `null` after sending ten.

**Guards** (`brain/tests/test_booked.py`):

1. **The table.** Each of the four spend paths × `{both counts, input missing, output
   missing, both missing}`. Both present is the provider's arithmetic; any missing is the
   ceiling; no cell is zero unless the ceiling is zero.

2. **The money one**, which is the run measured above: `label` with a cap of one wave and a
   provider that reports nothing stops at the cap and reports the ceiling, not `$0.00` and
   not `stopped: null`.

3. **The harvest.** No module under `src/graphify_brain/` reads `.input_tokens` or
   `.output_tokens` outside `cost.py`. A fifth spend path cannot bring the `or 0` back, and
   the failure names the file that did.

4. **The ceiling is the site's own.** What each path books when the provider is silent equals
   what that path quoted — so the number booked is the number that was approved, not a new
   one invented at the booking.

**Must not:** change what is booked when the provider *does* report — that arithmetic is
`cost.estimate` and it stays. Refuse, retry, or fail the job on an absent usage: the call is
already paid for. Book a mixture of a real count and a ceiling. Touch `MAX_OUTPUT_TOKENS`,
`FIXED_PROMPT_CHARS`, `CHARS_PER_TOKEN`, the price table, or `PRICES_CHECKED`. Change
`_affordable`, `afford`, or any ceiling function — this step feeds them the number they
already compute, it does not change the number. Touch the engine: `jobs.rs:628`'s
`unwrap_or(0.0)` and `db.rs:750`'s `if cost_usd > 0.0` are the same substitution one layer
up and they are named in Not-done, not fixed here. Delete or edit any existing assertion;
one fixture line in `test_plan.py` changes because `charged` takes an argument it did not,
and that is the whole of what may be touched in an existing test file. Call a provider.

**Verify:** `uv run pytest -q` green with the new file; the table red on every cell if
`booked` returns `0.0` for an absent count; guard 2 red on the ten-batch run; guard 3 red if
an `or 0` is put back in any spend path; `cargo test -q` and `cargo clippy` untouched and
green; CI 4/4.

**Files (as built):** `brain/src/graphify_brain/cost.py` (+31, the new `booked`),
`plan.py` (+18 −12: two `ceiling` locals, `charged` takes a third argument, and the module
docstring's rule updated), `label.py` (+3 −2), `ask.py` (+1 −2), `synth.py` (+6 −5),
`brain/tests/test_booked.py` (new, 242 lines), `brain/tests/test_plan.py` (+5 −3),
`docs/spec.md`. 305 insertions, 25 deletions over seven files. Brain suite 208 → **228**.
Engine 313 and clippy clean, both untouched. CI 4/4.

| break | red | proves |
|---|---|---|
| 1 · `booked` returns `0.0` for an absent count | **15** | the defect itself, across the table, both runs and the ask |
| 2 · `booked` always returns the ceiling | 4 | the provider's numbers win when it gives them |
| 3 · mix a real count with a ceiling half | 6 | all-or-nothing on the two counts |
| 4 · `label` passes a ceiling of `0.0` | 2 | the ceiling is the batch's own, not a constant |
| 5 · the `or 0` back in `synth`, bypassing `cost.booked` | 4 | the harvest, and it names `synth.py` |
| 6 · `ask` passes twice its own estimate | 1 | the ceiling is what that call quoted |

Two deviations from this entry as specced, both found in self-review. The Must-not said one
fixture line in `test_plan.py` may change; `test_what_is_booked_is_the_named_model_s_rate_too`
also calls `charged` directly, so its two call lines gained a third argument — `999.0`, a
ceiling absurd enough that reaching it would be unmistakable, which makes that existing test
say something more than it did: with both counts present the provider's numbers win. And
`plan.py`'s module docstring said *"the ceiling is what the cap is checked against; the
collector's number is what is booked"*, which is the sentence this step falsifies; it now
names `cost.booked` and says zero is not one of its answers. Neither was in scope as written
and both are recorded here rather than quietly done.

**Learned:**

a. **Zero was already spoken for, and that is the whole defect.** `or 0` is not wrong because
   zero is a bad guess; it is wrong because zero already means something else here. A
   free-mode `daily` run books zero and is right to. `db.rs:750` writes no `spend` row for a
   zero-cost job and is right to. The substitution put an unknown cost into a value that
   already had an owner, and every layer below then handled it correctly — for the other
   meaning.

b. **The near cap is the one that bites first.** The daily ledger was the consequence worth
   writing down, but `label` fell over one wave sooner: `spent` feeds `_affordable`, so a
   booking of zero does not merely under-report, it re-grants the budget. Ten batches against
   a cap that fits three, and the run reports `stopped: null` — the failure announcing itself
   as a success. When a number is both a report and an input, the report being wrong is the
   smaller half.

c. **Four copies of a rule is a rule nobody owns.** The same two lines stood in four modules
   and each was individually defensible. The fix is not that `booked` is shorter; it is that
   there is now one place to be wrong, and guard 3 makes reaching past it red. A rule with
   four homes drifts; a rule with one home and a harvest around it cannot.

d. **The right value for "unknown" was already computed, shown, and approved.** No new number
   had to be invented: every one of the six call sites had a ceiling in hand, because
   `afford` and `_affordable` had already checked it and the analyst had already clicked go
   on it. When a fallback has to be chosen, look for the figure the system already committed
   to rather than for a safe-looking constant — a constant would have needed its own
   justification, and the ceiling needs none.

e. **All or nothing on the two counts.** A real input count beside a ceiling output is a
   third number that is neither what was billed nor what was quoted, and break 3 exists so
   that the tidier-looking version stays red. The temptation is real: half the information
   is there. Half a cost is not a cost.

f. **The trigger is latent and the mechanism is live.** Neither pinned endpoint withholds
   usage, so no run has been mis-booked and this fixed no money. It is the same shape as
   S-55's break 2: what is being guarded is the answer the code gives when it does not know,
   against the version bump or the custom base URL that has not happened. BYOK is what makes
   it worth doing now — the endpoint is the user's, eventually.

g. **A docstring that states the old rule is part of the defect.** `plan.py` said the
   collector's number is what is booked. It was true, it was the sentence the code was built
   around, and it was exactly what needed to stop being the whole rule. S-55 learned the same
   thing about `max_tokens` being called a bound. A claim in prose ages into a lie without
   anything editing it.

**Not done:**

- **The engine holds the same substitution twice, one layer up.** `jobs.rs:628` is
  `value.get("usd").and_then(Value::as_f64).unwrap_or(0.0)` — a brain that exits cleanly and
  prints JSON with no numeric `usd` gives a job marked `done` at $0 — and `db.rs:750`'s
  `if cost_usd > 0.0` writes no ledger row for it. Contrast the branch beside it: JSON that
  does not parse is `FAILED`. Out of scope by the Must-not, and all six brain commands print
  `usd`, so nothing reaches it today.
- **`jobs.rs:625` says `plan` and `clarify` "do not report `usd`, and are unmetered until
  they do".** They both report it and have since `charged` was written. A stale comment about
  money, standing next to the code above.
- **`collector.last` being `None` is still an `AttributeError`**, which fails the job loudly
  and books nothing — a call that was made and billed, recorded at zero by the other route.
  Nothing here reaches it, and no test covers it.
- **`retry_policy Backoff` is still 3 retries.** Whether `FunctionLog.usage` sums attempts or
  reports only the selected call is unmeasured, so whether a retried call is booked once or
  three times is unknown. Pre-existing, carried forward from S-55.
- **`ask` and `synth` recompute their ceiling after the call returns** — a second pass over
  the transcripts, negligible beside a model call, but a second pass where `label` has one
  because `_affordable` already priced its batch.
- **Nothing proves a ceiling is close to what a call actually costs.** Over-booking is safe
  for the cap and wrong for the report, and a run of silent calls would show the analyst a
  bill larger than the one the provider sends.
- **`schedule.log` still never rotates**, nothing prunes `jobs` by row count, and O-06 — the
  Vapi key pasted in chat — is still unrotated.

### S-57 — What a job costs when the brain does not say `[Rust]` ☑ (PR #58, 218937a)

**PR:** one. **Depends on:** nothing. S-56 fixed this substitution inside the brain, where a
provider's silence became `$0`. This is the same substitution one layer up, where the
*brain's* silence becomes `$0`, and S-56's Not-done named it.

**Files:** `engine/src/jobs.rs`, `engine/tests/jobs.rs`, `docs/spec.md`. No brain change, no
UI change, no schema change, no new dependency.

**Today:** `classify` (`engine/src/jobs.rs:601`) turns the brain's last line into a finished
row, and the whole of what it asks about money is one line:

```rust
let usd = value.get("usd").and_then(Value::as_f64).unwrap_or(0.0);
finish(records, id, DONE, Some(text), usd, spawn.org, "");
```

A key that is absent, `null`, or a string becomes `0.0`. A negative number is passed
through untouched. Measured on a live server with a fake brain that quotes `ESTIMATE 0.0428`,
is given the go, and then answers:

| the brain's last line | status | quoted | `cost_usd` on the row | `spend` ledger |
|---|---|---|---|---|
| `{"labels":[…],"stopped":null}` | `done` | 0.0428 | **0.0** | **0** |
| `{"usd":null,…}` | `done` | 0.0428 | **0.0** | **0** |
| `{"usd":"0.0123",…}` | `done` | 0.0428 | **0.0** | **0** |
| `{"usd":-5,…}` | `done` | 0.0428 | **−5.0** | **0** |
| `{"usd":0.0123,…}` | `done` | 0.0428 | 0.0123 | 0.0123 |

Four ways in and four wrong answers, and in every one of them the price the brain quoted is
sitting in the job's log, already parsed once and already validated, three lines above the
result that failed to repeat it.

**What it costs the day.** Ten labelling jobs, each quoting $0.0428, each given the go, on a
$1.00 daily cap:

| the brain's last line | ledger after ten | what `sync.rs:222` thinks is left |
|---|---|---|
| carries `usd` | $0.4280 | $0.5720 |
| **carries no `usd`** | **$0.0000** | **$1.0000** |

`sync.rs:222` is `let left = opts.cap_usd - db.spend_on(&now()[..10], org.id)?;` and it is the
only reader the daily cap has. Ten jobs that spent money leave it exactly where it started.
`db.rs:750`'s `if cost_usd > 0.0` is not the fault here and is not changed: skipping a ledger
row for a job that genuinely cost nothing is right, and it only does harm because `classify`
is manufacturing zeros above it.

**The negative is the loud one.** `-5.0` is written into `jobs.cost_usd` and `GET
/api/jobs/{id}` hands it to the browser as `cost_usd`. `price()` (`jobs.rs:391`) already
refuses a negative on the `ESTIMATE` line, and says why in its own doc comment — *"it parses,
it serialises, and it reaches the go button looking like money"* — and then claims *"this is
the only place either question is asked."* That claim is true of the quote and false of the
result. The result is not asked at all.

**Reachability, plainly.** All six brain commands print `usd`: `plan.py:140` and `:188`,
`label.py:401`, `synth.py:255`, `ask.py:210`, `daily.py:103`. A refusal or a bad input
raises before any of them and exits non-zero, which is the `FAILED` branch and books nothing,
correctly. So no job has been mis-booked. What is live is the mechanism, in the one place
where being wrong quietly raises a limit — and this is the fifth Must-never, *"Render a
missing value as 0"*, applied to money rather than to a chart.

`serde_json` refuses `NaN`, `Infinity` and out-of-range numbers at parse — measured:
`{"usd":1e400}` is `number out of range at line 1 column 12`, which is already the `FAILED`
branch. So the only judgement the result needs that the parse does not already make is the
sign.

**Change:**

1. **`money(usd: f64) -> Option<f64>`** — finite, and not negative. `price()` becomes
   `money(rest.trim().parse().ok()?)`, so its doc comment's claim to be the only place the
   question is asked becomes true by construction rather than by hope.

2. **`Outcome::Ran` carries the quote.** `converse` has already parsed and validated the
   `ESTIMATE` line before it appends it to the log; it keeps the last one it saw and hands it
   to `classify` beside the last line. Not re-read from the log: it is a number the loop
   already holds, and re-reading it would be a second copy to fall out of step with.

3. **`classify` books, in order:** what the brain said, if `money` accepts it; otherwise the
   price it quoted; otherwise zero, with a line in the job's log saying that is what happened.
   The status stays `done` in all three cases — the work was done and the output is there, and
   failing a job that has already been paid for throws away the work without recovering the
   money, which is S-56's reasoning at a different scale.

**Why the quote and not `max_usd`.** The engine holds a second ceiling for every job — the
`max_usd` in the request — and it is the wrong one. For `plan`, `clarify`, `label` and
`synthesize` that number comes from the browser (`ui/src/patterns/Wizard.tsx`, `Number(cap)`)
and is validated by the brain, not by the engine; booking against a figure the caller chose
would let a caller pick what an unpriced job costs. The quote is the brain's own arithmetic,
already checked by `price` before it was written down.

**The third tier is honest, not fixed.** `daily` is the one kind that prints no `ESTIMATE` —
D-8 replaced its click with a cap — so a `daily` run that failed to price itself has no quote
to fall back on and is booked at zero with a line saying so. That is not a good answer; it is
the true one, and the only better number available is `sync.rs:253`'s `left`, which is a
separate step because it means `Spawn` carrying a ceiling the engine computed. Named in
Not-done.

**Guards** (`engine/tests/jobs.rs`, new section):

1. **The table.** A brain that quotes and then answers without a usable `usd` — absent,
   `null`, a string, negative — books the quote, on the row and in the ledger, in all four
   cases.

2. **The honest one still wins.** A brain that reports `usd` books what it reported, not its
   quote, including when the two differ and including `usd: 0` — a run that really did cost
   nothing is still booked at nothing.

3. **The ledger moves.** After the run, `spend_on(day, org)` is the quote, not zero: this is
   the number `sync` subtracts and the assertion is on the ledger, not on the row.

4. **No quote, no invention.** A brain that never quotes and never prices is booked at zero
   and its log says the engine had no number — not a silent zero, and not `max_usd`.

5. **The sign is refused in one place.** `money` is what both the quote and the result go
   through; a negative on either is not money.

**Must not:** change what is booked when the brain *does* report a usable number. Fail,
retry, or refuse a job whose output parsed — the money is already spent and the output is
already good. Read `max_usd` out of the request, or add a field to `Spawn` for it. Change
`db.rs:750`'s `if cost_usd > 0.0`: it is correct once nothing above it manufactures zeros.
Change the `FAILED` branches — a brain that exits non-zero or prints nothing is a different
question and is named in Not-done. Touch `price`'s wording beyond delegating to `money`.
Delete or edit any existing assertion in `engine/tests/jobs.rs`; the new tests are a new
section and nothing above it moves. Touch the brain, the UI, or the schema.

**Verify:** `cargo test -q` green with the new section; `cargo clippy --all-targets -- -D
warnings` clean; guard 1 red on all four rows if the fallback is removed; guard 2 red if the
quote is preferred over a reported number; guard 3 red if the ledger is not asked; guard 4
red if a missing quote invents a number; `uv run pytest -q` and `pnpm test` untouched and
green; CI 4/4.

**Files (as built):** `engine/src/jobs.rs` (+77 −16: `money`, `price` delegating to it,
`Outcome::Ran` carrying the quote, `converse` keeping the last one, `classify` taking it
and booking in three tiers, and the stale comment about `plan` and `clarify` being unmetered
replaced), `engine/tests/jobs.rs` (+126, a new section of six tests at the end),
`docs/spec.md`. No brain change, no UI change, no schema change, no new dependency.

**Breaks:**

| break | red | proves |
|---|---|---|
| 1 · the fallback removed | 3 | the defect itself |
| 2 · the quote preferred over a reported number | 6 | the quote is a fallback, not a floor |
| 3 · `money` drops the sign check | 3 | the one-place claim — two of the three are S-37's existing quote tests |
| 4 · the no-quote zero says nothing | 1 | the third tier is on the record |
| 5 · the first quote carried, not the last | 1 | what is booked is what the browser was shown |
| 6 · zero stops counting as money | 2 | a run that really was free is still booked at nothing |

Break 3 is the one worth keeping. Dropping the sign check from `money` reddens the new
result test *and* `a_negative_quote_never_reaches_the_go_button` and `a_price_read_back_out_
of_a_log_is_one_that_can_be_shown_to_someone`, both written for S-37 and neither touched
here. That is what "one place, both questions" looks like when it is true rather than
claimed.

**One deviation from this entry's Must-not, recorded rather than done quietly.** The entry
said *"Touch `price`'s wording beyond delegating to `money`."* `price`'s doc comment says
*"This is the only place either question is asked"*, and after the extraction "this" is a
function that no longer holds the check — a reader adding a rule about money would put it in
the wrong place. One clause changed: *"`money` below is the only place either question is
asked."* Nothing else in that comment moved.

**Learned:**

**(a) A fallback is only worth having where the fallback already exists.** The reason this
step is fifteen lines and not a design is that the number was already there: `converse`
parses the `ESTIMATE` line, checks it, and writes it to the log three lines before the result
arrives. Nothing had to be computed, quoted, or approved. The same was true of S-56 one layer
down — every call site had a ceiling in hand because `afford` had already checked it. When a
defect's fix needs a new number, that is a signal the defect is somewhere else.

**(b) Two ceilings, and the caller's is the wrong one.** The engine holds `max_usd` for every
job, and for four of the six kinds it came from the browser as `Number(cap)`. Booking an
unpriced job against it would let whoever wrote the request decide what it cost. The quote is
the brain's own arithmetic, checked by the engine before it was written down. When a step has
two candidate numbers, the question is not which is closer but which one the party who
benefits from the answer got to choose.

**(c) A refusal only buys something while the money is still in the room.** `classify` books
`done` in all three tiers because the output has parsed, which means the brain reached the end,
which means whatever it spent is gone. Failing there loses the labels and recovers nothing.
The `FAILED` branches above it are the opposite case and are right to book zero: a job that
died before the go really did spend nothing. The dividing line is not how bad the output is,
it is whether refusing can still prevent something.

**(d) Extracting a predicate is how a comment stops being a promise.** `price`'s doc comment
has claimed since S-37 to be the only place the finite-and-non-negative question is asked,
and it was true when it was written and false by the time `classify` needed the same
question. Nothing enforced it, because there was nothing to enforce — the claim was about a
function, and functions do not stop other functions from doing arithmetic. `money` is four
lines and the claim is now structural: break it and S-37's tests fail alongside S-57's.

**(e) Zero is not a spare value, said twice now.** S-56 wrote that sentence about the brain
and this step found the same substitution one layer up, in a language with an `Option` type,
written by the same hand, on the same number. `unwrap_or(0.0)` and `or 0` are the same three
characters of thought. `db.rs:750`'s `if cost_usd > 0.0` is not the bug and is unchanged: it
is correct for a job that genuinely cost nothing, and it only ever looked wrong because
something above it was manufacturing zeros. The fix for a value with two meanings is to stop
producing the second meaning, not to change what reads it.

**(f) The third tier is honest and not good.** A brain that neither quotes nor prices is
booked at zero, because there is nothing else, and it now writes a line saying so. That is a
worse outcome than the other two tiers and it is written down as one rather than dressed up.
The only kind that reaches it is `daily`, and the number that would fix it — `sync.rs:253`'s
`left` — is engine-computed and therefore usable, which makes it a step and not a patch.

**(g) Carrying a number is a promise to keep two copies equal.** `Outcome::Ran` carries the
quote instead of reading it back out of the log, which is faster and is also a second copy of
something the browser reads independently. The guard for that is the test with two `ESTIMATE`
lines: `estimate` takes the last one and so must the booking. Any time a value is carried
rather than re-derived, the test is not "is it right" but "is it the same one".

**Not done:**

- **The `FAILED` branches still book `0.0`.** A brain that exits non-zero after making calls
  has spent money the engine cannot account for. The quote is the wrong fallback there —
  most deaths are at startup, before any call, and booking a full ceiling for a bad key would
  eat the day. Fixing it means the brain reporting partial spend on the way down, which is a
  protocol change and its own step.
- **`daily` has no quote.** D-8 gives it a cap instead of a click, so it prints no `ESTIMATE`
  and reaches the third tier. `sync.rs:253` computes `left` and hands it over as `max_usd`;
  carrying that into `Spawn` as an engine-side ceiling would give the tier a number.
- **Nothing checks that a quote is close to what a run actually costs.** Carried from S-56.
  A run of unpriced jobs now protects the cap and over-bills the report, and how far over is
  unmeasured on both sides of the pipe.
- **`money` is not applied to what the brain writes into the `spend` table itself.** It
  cannot be: the brain writes no spend rows (S-45), and `add_spend` is reached only through
  `finish`. Written down because the next reader will ask.
- **Two ESTIMATE lines is a shape no brain command produces.** The guard for the carried
  quote exercises it, which means the test is stricter than the product. That is the right
  way round and is not a claim that the product does it.
- **`retry_policy Backoff` is still three retries**, and whether `FunctionLog.usage` sums the
  attempts is still unmeasured. Carried from S-55 and S-56, and still the most likely way a
  reported `usd` is wrong rather than absent.
- **The job's log is the only place the substitution is announced.** A job booked at its
  quote reads `done` with a normal cost in the UI; only the log says the number came from
  somewhere else. The notices board (S-41) exists and is not used here, because this is not
  an operator's emergency — it is a fact about one job.

### S-58 — What a job spent before it died ☑ (PR #59, 3d2a852)

**PR:** one. **Depends on:** nothing. S-56 fixed what a call books when the provider says
nothing; S-57 fixed what a job books when the brain says nothing. Both are about a job that
finished. This is the third layer and the one both of them named: a job that did not.

**Files:** `brain/src/graphify_brain/cost.py`, `cli.py`, `plan.py`, `label.py`, `ask.py`,
`synth.py`, `brain/pyproject.toml`, `brain/tests/test_spent.py` (new),
`engine/src/jobs.rs`, `engine/tests/jobs.rs`, `docs/spec.md`. No UI change, no schema
change, no new dependency.

**Today:** `engine/src/jobs.rs:637`.

```rust
if !ok {
    // The brain's own complaint is already in the log — this is the stderr it wrote on
    // the way down — so there is nothing to add but the verdict.
    finish(records, id, FAILED, last, 0.0, spawn.org, "");
    return;
}
```

A brain that exits non-zero is booked at nothing. That is right for almost every way a
brain dies — a missing key, a bad request, a `--db` that is not there — because all of
those happen before a model is reached. It is wrong for the one way that happens after,
and `brain/src/graphify_brain/cli.py:213` names that way in as many words: *"a model that
answered with something unparseable — is this program failing."*

**A parse failure is not retried, and that is what makes it expensive.** Measured against a
local mock standing in for the anthropic endpoint, with `retry_policy Backoff` in force:

| what the mock answered | requests served | `log.calls` | billed | outcome |
|---|---|---|---|---|
| 503, 503, then a good 200 | 3 | 3 | the 200 only | returns |
| a 200 whose text will not coerce | **1** | **1** | **that one** | **raises** |

The first row is the retry question this register has carried since S-55 and it is
answered: BAML retries transport failures, a 5xx carries no usage, and a provider does not
bill for one. `FunctionLog.usage` reporting the winning call and not the sum is therefore
not a money defect. The second row is: a response the provider *did* bill for is never
retried, because a `BamlValidationError` is not a retryable error. It goes straight up
through `_pipe`, out of the process, and into the branch above.

**What that costs.** Priced through `cost.estimate` at the table's own rates:

| shape | billed | booked today |
|---|---|---|
| one truncated `plan` on opus — 3k in, 4,096 out at the `max_tokens` ceiling | **$0.1174** | **$0.0000** |
| a `label` run of five 20-call batches on sonnet, the fifth unparseable | **$0.1950** | **$0.0000** |

The labelling row is the worse one and not because it is bigger. `label.run` prints one
result at the end, so a raise in batch five discards batches one through four as well —
they were sent, they were billed, and nothing downstream ever hears a number for any of
them. `sync.rs:222` is still the only reader the daily cap has, and it subtracts a ledger
that never grew. Five such runs on a $1.00 day spend $0.975 and leave the cap believing the
whole dollar is untouched. That is the second Must-never, reached for the third time by a
third door: S-39 was the write failing, S-56 was the number being absent, S-57 was the
number being dropped, and this is the number never being asked for.

**The money is knowable, and that is the finding.** A `Collector` holds the usage of a call
that raised. Measured, one process, three calls through the same pair of collectors, the
third unparseable:

| after | `ledger.logs` | `ledger.usage` |
|---|---|---|
| nothing called | 0 | `in=None out=None` |
| call 1 returns | 1 | `in=100 out=10` |
| call 2 returns | 2 | `in=200 out=20` |
| **call 3 raises** | **3** | **in=300 out=30** |

Three things at once. A collector sums across function logs, so one of them can hold a
whole process's spend. Before anything is called its counts are `None` and not `0`, so
*"nothing was sent"* and *"something was sent and nobody knows what it cost"* are already
different values — the distinction S-56 and S-57 each had to build by hand comes free here.
And the log of a call that raised is in it, with its usage, which is the only reason this
step is possible at all.

**Reachability, plainly.** This one is live. `max_tokens 4096` is on all three clients
(S-55), `SynthesizeRule` and `LabelBatch` return sizeable structures, and a reply truncated
at the ceiling is unparseable by construction. A model that opens with prose before its
JSON does it too. No fault has to be injected and no provider has to misbehave; the brain
only has to be answered with something it cannot coerce, which is a normal thing for a
model to do. What has protected the ledger so far is that it has not happened often, not
that it cannot.

**Change:**

1. **`cost.LEDGER`**, one `Collector` for the life of the process, passed alongside the
   local one at all six model calls: `plan.py:138` and `:186`, `label.py:245`,
   `ask.py:199`, `synth.py:183` and `:205`. BAML's `collector=` takes a list, so the local
   collector each call site already builds is untouched and every existing `usd` on the
   success path is computed from exactly what it was computed from before.

2. **`cost.spent()`** — what the process has been billed, or `None` if that cannot be
   worked out. Priced per call and not per process, because `daily` labels several patterns
   in one run and each carries its own `patterns.model`: a total of raw tokens summed across
   two rate cards is not money. Every `LLMCall` carries `client_name`, so each is priced at
   its own client's rate and a call whose usage is absent contributes nothing, which is the
   right answer for the 5xx that was never billed. A client name that does not resolve to a
   row in `PRICES` returns `None` for the whole total rather than a partial one.

3. **`cli.run`**, the new console entry point, wrapping `app()`. On any exit that is not
   zero it prints one JSON line on stdout — `{"usd": N}` and nothing else — and then lets
   the failure carry on exactly as it does now. The traceback still goes to stderr
   unabridged, because `_pipe`'s comment is right that it is worth more than a tidy line.
   The complaint is not repeated on stdout: an exception message can carry the prompt and
   the model's raw reply, and stdout's last line is written to a column the browser reads.

4. **`jobs.rs`'s `!ok` branch** books what that line says, in three tiers, the same shape
   S-57 gave the `Ok` branch:
   - a number `money` accepts, above zero → booked, with a note that the job failed after
     spending it;
   - a `usd` of zero → booked at nothing, no note. The brain said so, and `db.rs:750`
     writing no row for it is correct;
   - no line, or one that does not parse → booked at nothing, **with** a note saying the
     job failed without saying what it had spent. That is the tier a killed process reaches
     and it is honest rather than good.

**Why the collector and not the quote.** S-57 named the quote as the wrong fallback here
and it still is: most deaths are at startup, before any call, and booking a full ceiling for
a bad API key would eat the day for a job that spent nothing. The collector has the opposite
property — it knows nothing until a call is made, and after one is made it knows what that
call reported. It is the only number in the process that is about what happened rather than
about what was allowed to happen.

**Must not:** change what a job that exits **zero** books; the `Ok` and no-output branches
of `classify` are S-57's and are not touched. Book the quote, `max_usd`, or any ceiling on
the failure path. Change `db.rs:750`'s `if cost_usd > 0.0`. Print the exception's message,
the prompt, or the model's raw reply on stdout. Change what any success-path `usd` is
computed from — the local collectors stay and the ledger is additional. Catch the exception
somewhere that swallows it: the process still fails, still non-zero, still with its
traceback. Retry anything. Touch the UI or the schema. Add a dependency. Delete or edit an
existing assertion in `engine/tests/jobs.rs` or in any brain test.

**Verify:** `uv run pytest -q` green with the new file; `cargo test -q` green with the new
section; `cargo clippy --all-targets -- -D warnings` clean; `pnpm test` untouched and green;
guard 1 red if the failure path books zero regardless; guard 2 red if a mixed-model total is
priced at one rate; guard 3 red if an unresolvable client is counted as free; guard 4 red if
the tier that knows nothing says nothing; guard 5 red if the spend line reaches stdout on a
clean exit; CI 4/4.

**Files (as built):** `brain/src/graphify_brain/cost.py` (+74: `_BY_CLIENT`, `_LEDGER`,
`ledger`, `spent`, and two sentences added to the module docstring, which said the file was
about what a call costs *before* it is made), `cli.py` (+53: `run`, `_spent_line`),
`plan.py`, `label.py`, `ask.py`, `synth.py` (one line each at six call sites; `synth.py`'s
two reflowed onto their own lines), `brain/pyproject.toml` (the console script now points at
`cli:run`), `brain/tests/test_spent.py` (new, 9 tests), `engine/src/jobs.rs` (+39 −3:
`spent` beside `money`, and the `!ok` branch of `classify` in three tiers),
`engine/tests/jobs.rs` (+103, a new section of five tests at the end), `docs/spec.md`. No UI
change, no schema change, no new dependency.

**Breaks:**

| break | red | proves |
|---|---|---|
| 1 · the failure path books zero regardless | 3 | the defect itself |
| 2 · the tier that knows nothing says nothing | 1 | the two zeros are different claims |
| 3 · `spent` skips `money` | 1 | a negative `usd` never reaches `cost_usd` |
| 4 · the whole total priced at one rate | 1 | a mixed-model process |
| 5 · an unpriceable client counted as free | 1 | nothing is better than nearly |
| 6 · the spend line printed on every exit | 1 | the success path is S-57's and untouched |
| 7 · only the last function log counted | **2** | one of them is the loopback test |

Break 7 is the one worth keeping. It reddens the one test here that proves a claim which is
not graphify's to make — that a collector sums across logs and holds the call that raised.
`test_spent.py` stands an HTTP server up on the loopback interface for it rather than faking
BAML, on the grounds that a stub of BAML tests only this repository's opinion of BAML.

Break 1 was run twice. The first run reported 35 red, which was not the break: macOS ran out
of ephemeral ports under a suite that had already been run several times, and thirty of those
failures were `EADDRNOTAVAIL` on the test server's own socket. Re-run against the two named
tests it is 3. Recorded because the first number was on screen and wrong.

**Learned:**

**(a) The measurement that closes a question is worth as much as the one that opens it.**
This step began as the `retry_policy Backoff` item S-55, S-56 and S-57 each carried forward:
does `FunctionLog.usage` sum the attempts? Measured, it does not, and it does not matter —
BAML retries transport failures, a 5xx carries no usage, and no provider bills for one. The
carried item is closed with a negative answer. What the same mock turned up on the next line
is that a 200 the provider *did* bill for is never retried, because a parse failure is not a
retryable error. The defect was one row below the one being looked for.

**(b) A collector is a ledger the process keeps about itself.** The whole of this step rests
on three facts about `baml_py.Collector`, none of them graphify's: it holds the log of a call
that raised, it sums across logs, and before anything is called its counts are `None` rather
than `0`. That last one is the distinction S-56 built by hand out of `Optional[int]` and S-57
built by hand out of `Option<f64>`, sitting in the library both of them were already using.
Reading the tool before writing the workaround is worth a measurement.

**(c) "Nothing was spent" and "nobody can say" needed a third telling.** S-56 separated them
in the brain, S-57 in the engine's `Ok` branch, and this step in its `!ok` branch. Three
steps, three layers, one sentence. The shape that keeps reappearing is a failure path written
by someone who was thinking about the success path, where a plausible constant is cheaper
than a question. `0.0` is always available and never means nothing.

**(d) The seam for a failure is the outermost one there is.** Six commands, five `except`
blocks, and one thing to add to every non-zero exit. Putting it in any of the five would have
meant five copies and four commands still uncovered — the uncaught path is exactly where the
expensive failure goes. `run()` wraps `app()` and the console script points at it, so the
addition is one function and the existing handlers are untouched. When something must happen
on *every* way out, the place for it is the last frame, not the handlers.

**(e) The failure path is where a message costs the most.** `BamlValidationError`'s message
carries the prompt and the model's raw reply, and stdout's last line is written to a column
the browser reads. So the line printed here is `{"usd": N}` and nothing else, and the
complaint keeps its old home on stderr. A diagnostic is worth having and it is worth having
in the place already built for it.

**(f) Per call, not per process.** `daily` labels several patterns in one run and each
carries its own `patterns.model`. A total of raw tokens summed across two rate cards is not
money at either rate, and the mistake is invisible in every test with one model in it. Every
`LLMCall` names its client, so each is priced against its own card. Any time a total spans a
loop, the question is whether every term in it was measured in the same unit.

**(g) A partial total is the same defect one layer in.** `spent` returns `None` for the whole
process rather than a total missing one call, because a figure that is nearly right, booked
as though it were whole, is exactly what this step exists to stop. Refusing to answer is
available here in a way it was not in S-57's `Ok` branch — nothing has been decided yet on
the strength of the number, so declining to give one costs nothing but a note in the log.

**Not done:**

- **A brain that is killed still books nothing.** `SIGKILL` cannot be caught, so a process
  the engine kills — a declined park, an expired go — prints no line and reaches the third
  tier. Those two both happen before the go, so nothing has been spent, which is why this is
  a note and not the next step. A brain killed by the operating system mid-run is the real
  case and there is no answer to it from inside the process.
- **The spend line is a second copy of a number the success path already carries.** On a
  clean exit the engine books what the result says (S-57) and the ledger is not read at all.
  Two sources for one figure is what S-57's Learned (g) warned about, and the guard here is
  weaker than the two-`ESTIMATE` test it warned into being: nothing asserts that a job which
  succeeds books the same figure the ledger would have given.
- **`models --check` can exit 1, and would now print `{"usd": 0.0}`.** It is an operator
  command that no engine reads, so the line goes to a terminal and confuses nobody but a
  person. Left because a rule about which commands may print it is more surface than the
  line is worth.
- **A success that fails on the way out loses its result.** If a command prints its result
  and then something after it raises — a connection close, a broken pipe — the spend line
  becomes the last line and the engine reads that instead of the result. Not reachable
  through any path today; written down because the ordering is now load-bearing.
- **`S-2`'s entry records the console script as `cli:app`.** It is a record of what was built
  then, and register entries are not rewritten, so this entry is the one that supersedes it.
- **Nothing checks that a quote is close to what a run actually costs.** Carried from S-56
  and S-57 and still the largest unmeasured thing on either side of the pipe.
- **`retry_policy Backoff` is still three retries** and that is now a deliberate figure
  rather than an unexamined one: retried attempts are unbilled, so the cost of the policy is
  latency and not money. The item is closed.
- **The success-path collectors are still per call site.** Six of them, each read once, and
  the process ledger duplicates every one of them. Cheap — a collector is a handle — but it
  is two mechanisms counting the same tokens, and if `booked` and `spent` ever disagree
  nothing will notice.


### S-59 — What a pattern spent before it fell over ☑ (PR #60, 92f7254)

**PR:** one. **Depends on:** nothing, but it is the fourth step of one argument. S-56 fixed
what a call books when the provider says nothing, S-57 what a job books when the brain says
nothing, S-58 what a job books when it dies on the way out. Each of those is about a number
that went missing on a path out of the process. This one is about the path that never leaves
it: `daily` catches its own failure, so nothing S-58 built ever fires, and the money is lost
inside a run that exits zero.

**Files:** `brain/src/graphify_brain/daily.py`, `brain/tests/test_daily.py`, `docs/spec.md`.
No engine change, no UI change, no schema change, no new dependency.

**Today:** `brain/src/graphify_brain/daily.py:128`, the whole of it.

```python
    try:
        got = labelling.label_calls(request, conn, stdout, stderr)
    except Exception as e:  # noqa: BLE001 — reported, for the reason in the docstring
        traceback.print_exc(file=stderr)
        return _report(pattern, [], 0.0, None, f"{type(e).__name__}: {e}")
```

The reason in the docstring is right and it is worth keeping: a traceback out of `daily`
would be money spent and no last line to book it from, so a pattern that falls over is
reported rather than raised and the patterns after it are still read. What the branch then
reports is `0.0`, and that is the defect. The same docstring states the invariant it
breaks, in bold, eight lines above the code: *"**The spend is reported, always.** … the
total that reaches `spend` is the total that was actually paid."*

**`label.run` raises only after it has paid.** `label.py:285` catches a batch that fell over,
keeps going to the end of the wave so the two beside it are not thrown away, writes the
wave's labels, and *then* re-raises. Every batch before that point was sent, answered and
charged, and `spent` is a local variable that dies with the exception. `daily` catches the
exception and books zero for all of it.

**Measured**, one pattern of eighty calls — four batches of twenty, three paid for at
$0.05 and the fourth answered with something that will not coerce:

| | |
|---|---|
| batches sent, answered and billed | **3** |
| what the run reports for that pattern | **`usd: 0.0`** |
| what the run reports for the day | **`$0.0000`** |
| exit code | **0** |

**And it compounds, because the cap is computed from that total.** `daily.run` opens every
pattern with `left = budget - spent`, and `spent` is the sum of exactly those reports. A
pattern that fails contributes nothing to it, so `left` never shrinks and the cap never
fires. Measured on a `$1.00` day, every pattern paying for three batches and then failing:

| patterns | actually billed | reported | `stopped` | patterns read |
|---|---|---|---|---|
| 6 | **$0.9000** | $0.0000 | `None` | 6 of 6 |
| 14 | **$2.1000** | $0.0000 | `None` | 14 of 14 |

The cap is not breached by a margin here. It is inert: `spent` stays at zero for the length
of the run, so there is no number of patterns and no amount of money that will stop it. The
engine then books the last line — `$0.0000` — so tomorrow's ledger is clean too. That is the
second Must-never, *"Daily modes have a hard USD cap and stop when reached"*, and it is the
fifth door onto it: S-39 was the write failing, S-56 the number absent, S-57 the number
dropped, S-58 the number never asked for, and this is the number asked for and answered with
a constant.

**This is the unattended mode.** `plan`, `label`, `ask` and `synthesize` all fail outward,
where S-58's `cli.run` prints what the process was billed and the engine books it. `daily`
is the one command that swallows its own failure, and it is the one that runs on cron at six
in the morning with nobody reading the log. It is also the only one whose docstring promises
the opposite.

**The money is already counted.** S-58's `cost.ledger()` is a process-wide `Collector` that
every model call is passed, and it holds the usage of a call that raised. So the figure this
branch needs is not lost and does not have to be rebuilt — it is the difference between two
readings of `cost.spent()`, taken either side of the call. That is more correct than the
number `label.run` lost, not merely equal to it: the batch that raised was itself billed for
the reply nobody could parse, and the ledger counts it where `booked` never saw it.

**Change:** one branch.

1. `_one` reads `cost.spent()` before it calls `label_calls` and again in the `except`,
   and reports the difference instead of `0.0`. The note goes to stderr beside the
   traceback, in the words `label` and `daily` already use for a stop, so one search of a
   job's log finds it.

2. If either reading is `None` — `cost.spent` gives up on a whole total rather than
   returning part of one — the branch books nothing and **says** it could not tell, which is
   S-58's third tier in the place S-58 could not reach. Near-unreachable, because an
   unpriced model is refused at the request, and written down rather than assumed away.

3. Nothing else. The success path keeps returning `label.run`'s own figure; the cap loop in
   `run` is untouched and starts working the moment the reports it sums stop lying.

**Why the ledger and not the exception.** Carrying the spend on a custom exception out of
`label.run` would work for this one failure and would have to be maintained at every later
`raise`. The ledger is failure-shaped already: it does not care how the call ended, only
that it was made, and it is the same mechanism S-58 put in for the same reason one layer
out. It also gives that mechanism its first reader on a path that exits zero.

**Must not:** raise out of `_one` — the catch stays, for the reason its docstring gives.
Change what a pattern that *succeeded* reports; the success path's `got["usd"]` is S-56's
and is not touched. Book the pattern's budget, `max_usd`, `daily_cap_usd`, or any ceiling
on the failure path — S-57 and S-58 both ruled that out and nothing here changes the
argument. Change `label.run`, `label.py:285`, or anything about when a wave is stored.
Change the cap arithmetic in `run`. Touch the engine, the UI, the schema, or `cost.py`.
Add a dependency. Stop the run early on a failure: a pattern that fell over takes down its
own labels and nothing else. Delete or edit an existing assertion in any test.

**Verify:** `uv run pytest -q` green; `cargo test -q`, `cargo clippy --all-targets --
-D warnings` and `pnpm test` all untouched and green; guard 1 red if a failed pattern books
zero while the ledger says otherwise; guard 2 red if the day's cap does not stop a run of
failing patterns; guard 3 red if a successful pattern's figure changes; guard 4 red if the
tier that cannot price says nothing; CI 4/4.


**Files (as built):** `brain/src/graphify_brain/daily.py` (+48 −2: `cost` imported, `before`
read ahead of the call, `_paid` beside `_one`, and three lines added to the module docstring,
which promised *"the spend is reported, always"* eight lines above the code that reported a
constant), `brain/tests/test_daily.py` (+204: an autouse fixture clearing `cost._LEDGER`
around every test in the file, a `_Ledger` stand-in, a `paying` helper, and six tests in a
new section at the end), `docs/spec.md`. No engine change, no UI change, no schema change,
no new dependency.

**Breaks:**

| break | red | proves |
|---|---|---|
| 1 · the failure books zero regardless | **4** | the defect |
| 2 · the reading is taken in the `except`, so the delta is nothing | 3 | reading *before* is load-bearing |
| 3 · the success path books the ledger delta too | 3 | S-56's figure is not replaced |
| 4 · a total nobody can price is booked as nothing, silently | 1 | the third tier says which zero it is |
| 5 · booked at the whole ledger, not this pattern's share | 2 | one process, several patterns |

Break 2 was written twice. The first version moved `before = cost.spent()` from above the
`try` to the first line inside it and came back green, which is correct and not a hole:
nothing between those two lines makes a model call, so it is the same position. The break
that means anything is taking the reading in the `except`, after the call — 3 red. Recorded
because the first version was on screen saying the guard was weak when it was the break that
was.

**Learned:**

**(a) A failure that is caught is a failure S-58 cannot see.** The whole of S-58 hangs on
the process exiting non-zero, and `daily` is the one command that makes sure it does not.
The mechanism was sound and the hole was one `except` away from it, in the only mode that
runs unattended. Anything installed on the way out of a process is worth re-reading for who
catches first.

**(b) An inert cap is worse than a breached one and looks the same from inside.** `left =
budget - spent` is right arithmetic over a wrong term. Because the term was a constant zero,
the cap did not overrun by a margin that would show up in a test with one pattern in it — it
stopped existing, and the run went as far as there were patterns to read. A bound computed
from a number somebody else reports is only a bound if that report can be wrong in a
direction that stops it.

**(c) The number was already being kept.** S-58 built a process-wide collector for a path
that exits non-zero, and it turned out to be exactly the right instrument for a path that
exits zero, because it does not care how a call ended — only that it was made. That is the
second time in two steps the answer was a property of a tool already in the build rather
than something to write.

**(d) The ledger is more correct than the total it replaced.** `label.run`'s `spent` never
saw the batch that raised; the collector did, and that batch was billed for the reply nobody
could parse. So the difference between two readings is not a reconstruction of the lost
figure — it is the figure plus the call that made it get lost.

**(e) A docstring that states an invariant is a test that has not been written.** *"The
spend is reported, always … the total that reaches `spend` is the total that was actually
paid"* has been at the top of this file since S-28, eight lines above a branch that reported
a constant. The file said what it was for and the code below it did something else, and
nothing in between noticed for thirty-one steps.

**Not done:**

- **A failed pattern still reports `read: 0`.** `label.run` writes its wave's labels to
  `pattern_labels` before it re-raises, so those rows exist; `_one`'s failure branch skips
  `_store`, so no `pattern_matches` row is written for them and the report says nothing was
  read. The money is now right and the labels are half-stored. Left alone because the
  branch's Must-not was to change nothing but the figure, and because which half is correct
  is a question about D-8, not about spend.
- **The two mechanisms still are not compared.** S-58's item stands: on a pattern that
  succeeds, `got["usd"]` and the ledger delta are two answers to one question and nothing
  asserts they agree. Break 3 proves only that the success path uses the first one. Making
  them agree is a step; noticing when they do not is a smaller one.
- **A `SIGKILL`ed `daily` still reports nothing at all**, for the same reason S-58 gave.
  Worse here than there, because this run may have read several patterns before it was
  killed and there is one last line for all of them.
- **The quote is still not a bound on input.** `label.py:49` says so itself — *"It is not a
  bound: a transcript full of punctuation or another script can tokenize worse than this"* —
  and `CHARS_PER_TOKEN = 3` is checked against the cap before a call and never compared to
  the provider's own count after it. Non-Latin transcripts are the live case. Measuring it
  needs a tokenizer the brain does not depend on, which is why it is still written down
  rather than done, and it remains the largest unmeasured thing on either side of the pipe.
- **`cost.spent()` is now read twice per pattern on the success path as well**, and it walks
  every log in the process each time. Cheap at a day's volume — twenty-five batches a pattern
  — and quadratic in principle.
- **Nothing stops a run after a failure**, by this step's own Must-not. A provider that is
  down will be paid for one billed-and-unparseable call per pattern, for every pattern, and
  the cap is the only thing that ends it. That is now true arithmetic, which it was not
  before, but it is still the cap doing all the work.


### S-60 — The verdicts a failed pattern already paid for ☑ (PR #61, 931bd96)

**PR:** one. **Depends on:** S-59, which fixed the money on this exact branch and named this
in its Not-done. S-59's Must-not was to change nothing but the figure. The figure is settled;
this is the answer that was bought with it.

**Files:** `brain/src/graphify_brain/daily.py`, `brain/tests/test_daily.py`, `docs/spec.md`.
No engine change, no UI change, no schema change, no new dependency.

**Today:** `brain/src/graphify_brain/daily.py:128`, the same branch, one field over.

```python
    except Exception as e:  # noqa: BLE001 — reported, for the reason in the docstring
        traceback.print_exc(file=stderr)
        return _report(
            pattern, [], _paid(pattern, before, stderr), None, f"{type(e).__name__}: {e}"
        )

    _store(conn, pattern.id, got["labels"])
```

`_store` is on the line after the `except`, so a pattern that fell over never reaches it.
That empty list is the defect. It is not an empty run: `label.run` wrote its labels to
`pattern_labels` wave by wave before it raised, and those rows are on disk.

**The two tables are not the same record.** `pattern_labels` is what a model said.
`pattern_matches` is what the product counts — `queries.rs:420` builds every pattern's number
from it, `count(DISTINCT m.call_id)`. `daily._store` is the only thing in the build that ever
writes a `source='llm'` row into it, and `db.rs:862` says in as many words that a rule re-run
*"never touches"* them. So a confirmed verdict that misses `_store` has no second chance.

**And it can never be re-read, because being on disk is what disqualifies it.**
`_candidates` excludes `c.id NOT IN (SELECT call_id FROM pattern_labels WHERE pattern_id = ?)`
and its own docstring gives the reason: *"a call already in `pattern_labels` has been read and
paid for once, and a model does not get asked the same question twice."* That rule is right.
It is also what makes this permanent.

**Measured**, one full-mode pattern, eighty calls, four batches of twenty, three answered
`match: true` and the fourth answered with something that will not coerce:

| | |
|---|---|
| billed | $0.2000, 4 batches |
| booked (S-59) | $0.2000 ✓ |
| rows written to `pattern_labels` | **60**, every one `llm_match = 1` |
| rows written to `pattern_matches` | **0** |
| what the report says | `read: 0`, `matched: 0` |

Then the same database, run again, nothing changed:

| | |
|---|---|
| calls the second run reads | 20 — the four batches' worth are excluded |
| calls left unread afterwards | **0 of 80** |

There is no third run. Sixty confirmed matches were paid for, written down, and will never
be counted by anything. The run's own report denies the sixty rows it just wrote.

**The rejection half is different and worth stating, because it is what shows the fix.** In
hybrid, `_store` also *deletes* the rule's row for a call the model overruled. Measured the
same way, with every verdict `match: false`: sixty rejections written to `pattern_labels`,
and all eighty `source='rule'` rows still standing, so the pattern counts eighty matches the
model has already said no to sixty of. That half does self-heal — but not here.
`engine/src/rules.rs:487` re-reads `pattern_labels WHERE llm_match = 0` on the next rule run,
under a comment that says exactly why: *"`pattern_labels` is where a verdict lives, so this is
a read of what was already paid for rather than a second record of it that could fall out of
step."* The engine already treats the table as the record of truth. `daily`'s failure branch
is the one place that does not.

**Change:** the same branch, one more line.

1. A `_salvage` helper beside `_paid`. It reads back the `pattern_labels` rows this attempt
   wrote — `pattern_id` and the candidate ids it was handed — and hands them to `_store`, so
   a failed pattern applies the verdicts it bought and reports them. The identity that makes
   this exact rather than a guess is `_candidates`'s own exclusion: every id in `calls` was
   *not* in `pattern_labels` when the run started, so every one of them in there now was put
   there by this attempt. No timestamp column is needed and none is added.

2. Back into the order the calls were asked about in, for the reason `label.py:293` gives
   about its own sort: a list that reorders itself run to run is one nobody can diff.

3. `_salvage` catches its own failure, prints it, and returns nothing. Reading and writing
   the database is what this branch now does, and the branch exists so that a failure has a
   last line to be booked from. A salvage that raised would take that line away and lose the
   money S-59 just fixed, to save labels.

4. A row whose `llm_match` is `NULL` is skipped rather than read as a no. The column is
   nullable, nothing writes a null into it today, and `bool(None)` is `False` — which is
   rendering a missing value as a definite one.

**Must not:** raise out of `_one`, or out of `_salvage` — everything S-59 said about the
last line still holds and now has a database write standing in front of it. Change what a
pattern that *succeeded* does; the success path already calls `_store` and is untouched.
Change `_paid`, `_report`'s shape, or the figure a failed pattern books. Change `_store`
itself, `label.run`, `label.py:302`, `_write`, or anything about when a wave is written.
Change `_candidates`, its exclusion, or the rule that a model is not asked twice. Add a
column, a timestamp, or a migration. Touch the engine, the UI, `rules.rs`, or `cost.py`.
Add a dependency. Re-read a call the run failed on. Stop the run early on a failure. Delete
or edit an existing assertion in any test.

**Verify:** `uv run pytest -q` green; `cargo test -q`, `cargo clippy --all-targets --
-D warnings` and `pnpm test` all untouched and green; guard 1 red if a failed pattern's
confirmed verdicts do not reach `pattern_matches`; guard 2 red if a failed hybrid pattern's
overruled calls keep their rule row; guard 3 red if the report still says `read: 0`; guard 4
red if a salvage that cannot write takes down the spend line; guard 5 red if the salvage
picks up a call this attempt did not read; CI 4/4.

**Files (as built):** `brain/src/graphify_brain/daily.py` (+63 −4: `_salvage` beside `_paid`,
three lines in the `except`, and three sentences on the module docstring's spend paragraph —
the same paragraph S-59 extended, because keeping what was paid for is one rule with two
halves), `brain/tests/test_daily.py` (+132: two readers of the two tables, an `answer=`
default added to S-59's `paying` helper so a test can buy rejections, and six tests in a new
section at the end), `docs/spec.md`. No engine change, no UI change, no schema change, no new
dependency.

**Breaks:**

| break | red | proves |
|---|---|---|
| 1 · the salvage returns nothing | **6** | the defect |
| 2 · the labels are reported but not applied | 5 | `_store` is the fix, not the report |
| 3 · only confirmations salvaged, not overrulings | 1 | the hybrid half |
| 4 · the salvage's own `except` removed | 1 | the spend line survives a write that fails |
| 5 · the whole pattern's labels read, not this attempt's | 1 | an older run's verdicts stay put |

Break 2 is the one worth reading. It leaves `_salvage` reading the rows and reporting them
and takes out only the `_store` call, and `test_a_failed_pattern_reports_what_it_read` stays
green under it. The report was never the fix; it was the symptom that led to it.

Break 3 was written twice. The first version appended `-- BREAK 3` inside the SQL string,
which commented out the rest of the statement and took five tests down for a reason that had
nothing to do with the break. Recorded because a break that fails everything looks like a
strong guard and is usually a broken break.

Break 4's single red is a `JSONDecodeError` in the test's own `answer()` helper: there was no
last line at all. That is the harm, exactly.

**Learned:**

**(a) Two tables holding one fact will drift at whichever seam is least travelled.**
`pattern_labels` and `pattern_matches` are both true records of a model's verdict, kept in
step by one function on the success path. The engine already knew better and reads the
verdict straight out of `pattern_labels` for the overruled half (`rules.rs:487`, under a
comment about "a second record of it that could fall out of step"). That comment was written
about this hazard, four steps before the branch that fell into it.

**(b) A correct exclusion is what made the loss permanent.** `_candidates` skips a call that
already has a label, and it is right to: a model is not asked the same question twice. Add a
path that writes the label without applying it and that rule stops being a saving and starts
being a shredder. The dangerous change was never made to `_candidates`; it was made next to
it, and the rule turned.

**(c) The same property was the defect and the fix.** Because `_candidates` excluded every
already-labelled call, every id the run was handed was guaranteed absent from the table when
it started — so anything of theirs in there now was written by this attempt. Reading the rows
back needs no timestamp, no run id, and no schema change. The invariant that made the loss
unrecoverable is the one that makes recovery exact.

**(d) A repair on a failure path is a new way for the failure path to fail.** This branch's
whole job is to end in a report so the engine has a last line to book money from, and the fix
puts a database read and a database write in front of that line. Guarding `_salvage` with its
own catch is not defensive habit; break 4 shows the alternative is losing the money S-59 just
fixed in order to save the labels.

**(e) `read: 0` was the visible half of an invisible loss.** S-59 saw the field, called it a
D-8 question rather than a spend one, and wrote it down. It was neither: it was sixty paid-for
answers that nothing would ever count. A report that contradicts the rows the same function
just wrote is worth chasing to the table.

**Not done:**

- **A pattern that fails now writes twice on one branch.** `label.run` wrote `pattern_labels`,
  `_salvage` writes `pattern_matches`, and they are separate transactions with an exception
  in between. A crash between them leaves the same split this step closed, in a smaller
  window. One transaction across both would need `label.run` to stop committing per wave,
  which S-59 and this step both ruled out.
- **The two mechanisms still are not compared.** S-58's item and S-59's, unchanged: on a
  pattern that succeeds, `got["usd"]` and the ledger delta are two answers to one question
  and nothing asserts they agree.
- **Nothing repairs the databases this already happened to.** Any `pattern_labels` row with
  no matching `pattern_matches` row from a run before this one stays uncounted, and no
  migration goes looking. A reconciliation pass is a step; it is also a write over rows
  nobody has been asked about.
- **The report still has no field for it.** A caller reading `read: 60` beside an `error`
  cannot tell whether those sixty were applied by the success path or salvaged from a
  failure. The two stderr lines say which; the JSON does not.
- **A `SIGKILL`ed `daily` still applies nothing**, and now leaves labels behind in exactly
  the shape this step exists to prevent. Same reason as S-58 and S-59: nothing runs on the
  way out of a signal.
- **The quote is still not a bound on input.** Unchanged and still the largest unmeasured
  thing on either side of the pipe: `label.py:49` says so itself, `CHARS_PER_TOKEN = 3` is
  never compared to the provider's own count, and measuring it needs a tokenizer the brain
  does not depend on.

### S-61 — A brain that stops answering [Rust] ☑ (PR #62, 516151e)

**PR:** one. **Depends on:** nothing. It is the first step in five that is not about a number
the brain reported; it is about a brain that reports nothing at all, ever again.

**Files:** `engine/src/jobs.rs`, `engine/src/server.rs` (one builder for tests),
`engine/tests/jobs.rs`, `docs/spec.md`. No brain change, no UI change, no schema change, no
new dependency.

**Today:** there is no clock on a running child.

`GO_WAIT` is the only duration in `jobs.rs`, and `park` is the only thing that reads it: it
bounds the interval where a labelling job sits at its price waiting for a click. Once the go
is sent, `converse` reads the child's stdout to end-of-file and `supervise` calls
`child.wait()`. Neither has a deadline. A child that never writes another line and never
exits is waited on for as long as the engine runs.

**And a hang is reachable, because nothing on the far side has a clock either.** No client in
`baml_src/clients.baml` declares a request timeout. `retry_policy Backoff` retries a request
that *failed*; a socket that was accepted and never answered has not failed yet. Measured
against a loopback server that accepts the POST and never sends a header — no provider
reached:

| what the server did | outcome |
|---|---|
| answered at once | returned in 0.0s |
| accepted, never answered | **still blocked at 40s** |
| the same, with `timeout_ms 3000` in the client options | **still blocked at 40s** |

The third row matters as much as the second: the option is accepted by `add_llm_client` and
does nothing, so this cannot be fixed by writing a number into `clients.baml`.

**Measured from the engine**, four labelling jobs given the go against a brain that reads the
go and then goes quiet:

| | |
|---|---|
| all four job rows, six seconds later | `running`, `cost_usd: 0.0` |
| `live_jobs` | **4 of `MAX_LIVE` 4** |
| the fifth `POST /api/patterns/label` | **429** *"4 jobs are already running or waiting for a go; finish or abandon one first"* |

There is no way to finish or abandon one. `POST /api/jobs/{id}/stop` answers *"job {id} is
not waiting for an answer"* — it reaches a parked child only. `sweep_abandoned` closes rows
left by a process that died, and runs once, at startup. So labelling is refused until
somebody restarts the engine, and the message on the way out names a remedy that does not
exist for this state. That is the shape of the bug S-38 fixed, one status over: S-38's was a
message naming a remedy the product did not have, for jobs that at least expired on their
own after half an hour. These do not expire at all.

On the schedule it is worse and quieter. `sync.rs:254` runs the daily read through
`run_blocking`, on the cron process's own thread, so a `graphify daily` at six in the morning
that meets a stalled provider simply never returns.

**Change:** a clock on silence, and the child killed when it runs out.

1. `Jobs` gains a `limit` beside its `wait`, and `App` a builder to wind it down, the way
   `with_go_wait` already winds down the other one. Default `RUN_LIMIT`, ten minutes.

2. A deadline shared by the supervisor and the two threads reading the child, held as
   `Option<Instant>`: `Some` when the clock is running, `None` while the job is parked, which
   is the one interval that already has a bound of its own. Every line the child writes —
   stdout in `converse`, stderr in `drain`, which is where `PROGRESS` arrives — pushes it
   forward. A long healthy run is never touched; a quiet one is.

3. A watchdog thread kills the child when the deadline passes. The blocked read then sees
   end-of-file and the supervisor unwinds through the path it already has for a child that
   died, with a reason naming the limit rather than the exit status.

**Why silence and not total runtime.** A labelling run over a fortnight of a busy org is
legitimately long, and a ceiling large enough never to cut one short is large enough to be
no bound at all. What a working brain does every wave is *say something*; `drain` already
reads every line of it. The signal is there and nothing was reading it as a sign of life.

**Must not:** change `GO_WAIT`, `park`, or anything about how a job waits for its go. Kill a
parked child on this clock — that interval is bounded already and killing it early would
turn an analyst's lunch into a refusal. Change `MAX_LIVE`, the 429, or its wording; the
message will be true again once the slots free themselves, and rewriting it is a different
step. Add a way to stop a running job — also a different step, and one that needs a decision
about what a half-read run leaves behind. Touch `stop_job`, `sweep_abandoned`, or
`abandon_live_jobs`. Change what a child that exits on its own reports, or any part of
S-57's or S-58's classification. Book, estimate, or invent a figure for what a killed child
spent — it printed no last line and there is nothing to read. Touch the brain, `clients.baml`,
the UI, or the schema. Add a dependency. Use a signal other than the one `Child::kill`
already sends.

**Verify:** `cargo test -q` green and `cargo clippy --all-targets -- -D warnings` clean;
`uv run pytest -q` and `pnpm test` untouched and green; guard 1 red if a silent child is
waited on past the limit; guard 2 red if a child that keeps printing is killed anyway; guard
3 red if a parked child is killed by this clock; guard 4 red if the slot is not free after
the kill; guard 5 red if a child that finishes normally is touched at all; CI 4/4.

**Files (as built):** `engine/src/jobs.rs` (+197 −16: `RUN_LIMIT` and `WATCH_TICK`, a `limit`
beside `Jobs::wait`, a `Deadline`, `take_pipes`, `watchdog` and its `Watch`, `reap`, and the
three lines that reset or hold the clock — one in `converse`'s stdout loop, one in `drain`,
two in `park`; `lock` made generic over what it holds, same poison reasoning),
`engine/src/server.rs` (+11: `with_job_clocks` beside `with_go_wait`, which it replaces at
every call site in the tests), `engine/tests/jobs.rs` (+152: `boot` takes both clocks, a
`served_within`, a `GOES_QUIET` brain and four tests), `docs/spec.md`. No brain change, no UI
change, no schema change, no new dependency.

**Breaks:**

| break | red | proves |
|---|---|---|
| 1 · the watchdog notices and does not kill | 2 | the defect |
| 2 · a stderr line is not a sign of life | 1 | a working run is not cut short |
| 3 · the clock is not held while parked | 1 | half an hour to read a plan does not become six seconds |
| 4 · the clock is left off after the go | 2 | the interval that matters is the one after the click |
| 5 · no reason of its own for a killed child | 1 | the log says why, not just that a pipe closed |

**Learned:**

**(a) The absence of a duration is invisible in a way a wrong one is not.** `GO_WAIT` is
named, documented and tested, and its presence reads as "this file thinks about time". It
bounds one interval out of two, and the other one had nothing — not a generous limit, not a
default, nothing. A file with one clock in it looks like a file with clocks in it.

**(b) A remedy in an error message is a claim, and claims go stale sideways.** The 429 says
*"finish or abandon one first"*, which S-38 made true for a parked job. Nothing about S-38
was wrong; a second way to occupy a slot appeared beside it and the sentence quietly stopped
covering the cases it named. The message was not edited here, by this step's own Must-not —
it is true again once the slots free themselves — but that is the second time in this
register that a sentence promising a remedy outlived it.

**(c) Silence was already being read and never being heard.** `drain` has copied every
`PROGRESS` line into the job's log since S-28. The signal that a child is alive was crossing
a pipe the engine already owned, being written to a table the engine already had, and no
line of code took it as meaning anything. The cheapest guards are usually a second reading of
something already in hand — the third step running where that turned out to be true.

**(d) A blocking call under a lock is a deadlock with a watchdog.** The first version had
`supervise` call `child.wait()` while holding the child, which is exactly the handle the
watchdog needs to kill it. For a child that closes its pipes and then hangs about, the
supervisor would have waited forever holding the lock and the watchdog would have blocked
trying to take it. Found in self-review, not by a test, and `reap` polling `try_wait` is the
fix. A guard that shares a resource with the thing it guards has to give it back.

**(e) A test clock has to clear process startup, and that is the semantics talking.** Three
seconds was not always enough for a shell to reach its first line with the rest of this file
running beside it, and the child was killed before it ever parked. That is not a test
artefact to paper over: the clock starts at spawn, so a brain that never gets as far as
reading its request is a brain saying nothing, which is right. Six seconds, and the reason is
written where the constant is.

**Not done:**

- **The watchdog kills one process, not a tree.** A brain launched through a wrapper that
  forks — `uv run graphify-brain`, say — leaves the real child holding the pipes, so
  `converse` stays blocked on a read that never ends and the row is never closed. The shipped
  `graphify-brain` is a console script and does not fork, and the fake brain in these tests
  `exec`s for the same reason and says so. Two ways out, both bigger than this step: kill the
  process group, which needs `libc`; or make the conversation something the supervisor can
  abandon rather than join, which needs `converse`'s borrows turned into owned handles.
- **A killed child books nothing, and it may have spent.** S-58's rule is that the last line
  on the way out is what the engine books, and `Child::kill` is `SIGKILL` — there is no way
  out to print one. The reason line says so in as many words rather than writing a zero
  quietly, which is the third tier again, but the money is still gone. Booking it would need
  the brain to handle a `SIGTERM` and the engine to send one and wait, which is a step on both
  sides of the pipe. Item (bbbb) stands, now with a second way to reach it.
- **There is still no way to stop a running job.** The slot comes back on its own now, after
  the limit. Nobody can give it back sooner, and `stop` still answers *"job {id} is not
  waiting for an answer"*. Deliberately left: a stop for a running labelling job needs a
  decision about what a half-read run leaves behind, and S-60 has just finished paying for
  the last question of that shape.
- **`Instant` may not advance across suspend**, which is the standing item, and it now has a
  second reader. A laptop closed mid-run wakes up with a clock that may not have moved, and
  the effect is a limit that is longer than it says — the safe direction, and still not the
  stated one.
- **The 429 still names a remedy that does not fit every way of holding a slot**, per (b),
  and nothing tells the browser that a job died of silence rather than of an error. The log
  line is there for anyone who opens the job.
- **Nothing bounds a request the brain makes.** This is a clock over the child, in the engine,
  which is the right place for the slot and the row. It is not a timeout on the model call,
  and after ten minutes of one stalled request the whole run is lost rather than that one
  batch retried. Doing it properly is a `baml_src` question, and this step's measurement says
  the obvious spelling of it does nothing.


### S-62 — What a killed brain had already spent [Rust] ☑ (PR #63, 93d7432)

**PR:** one. **Depends on:** S-61, which built the thing that kills a child on purpose, and
S-58, which decided what a failed one is booked at. It closes the first item in S-61's own
Not-done.

**Files:** `engine/src/jobs.rs`, `engine/tests/jobs.rs`,
`brain/src/graphify_brain/cost.py`, `brain/src/graphify_brain/label.py`,
`brain/src/graphify_brain/daily.py`, `brain/src/graphify_brain/synth.py`, `brain/tests/`,
`docs/spec.md`. No UI change, no schema change, no new dependency.

**Today:** a child that is killed books nothing, however much it spent.

S-58's rule is that the last line a brain prints on its way out is what the engine books.
`Child::kill` is `SIGKILL`, so a killed child has no way out and prints no last line, and
`classify` never runs for it at all — S-61's arm writes the row directly with `0.0`.

Measured, with a labelling brain that reads twenty waves, says in prose what that cost, and
then stalls on the twenty-first:

| | |
|---|---|
| what the child said before it went quiet | *"twenty waves read; $0.8210 spent of $1.0000"* |
| what the row was booked at | **$0.0000** |
| what the quote it was holding said | $0.8600 |
| **the day's `spend` ledger afterwards** | **$0.0000** |

The last row is the one that matters. `sync.rs` works out what is left of the day by
subtracting that ledger from the cap, so money spent and not booked is a cap raised by the
amount nobody wrote down — the second Must-never, reached not by a bug in the arithmetic but
by a process that was not alive to do it.

**And the number existed the whole time.** `cost.ledger()` is a process-wide BAML collector
that every one of the six model call sites already passes, and `cost.spent()` already prices
it call by call — including the log of a call that raised, which is what S-56 and S-58 were
built on. It is read in exactly one situation today: `cli` on the way down. Measured over a
ledger the size of a real run:

| after | calls in the ledger | `cost.spent()` says | and takes |
|---|---|---|---|
| wave 1 | 3 | $0.0750 | 0.002 ms |
| wave 50 | 150 | $3.7500 | 0.033 ms |
| wave 200 | 600 | $15.0000 | 0.133 ms |

A tenth of a millisecond a wave, for the figure that is currently thrown away.

**Change:** the brain says what it has spent as it goes, and the engine books the last thing
it said when there is nothing else to book.

1. **`cost.announce(stderr)`** prints `SPENT <usd>` — one more word on the same stderr
   channel that already carries `PROGRESS` and `ESTIMATE`. It prints nothing at all when
   `spent()` returns `None`, which is the case where a client does not price: a partial total
   announced as a complete one is the defect `spent` exists to refuse, one layer out.

2. **It is called beside every `PROGRESS`** — after each wave in `label.run`, after each
   pattern in `daily.run`, at each stage in `_synthesize`. Those are the points where a
   provider has just been billed and the brain is about to go and be billed again.

3. **`drain` keeps the last one it can read as money.** Parsed where `PROGRESS` is already
   parsed and where S-61's clock is already pushed forward, before the log cap, into a cell
   the supervisor shares — the same shape as `Deadline`, and for the same reason
   `Outcome::Ran` carries its quote rather than reading it back out of the log.

4. **It is booked in exactly the three arms that write a zero for "the brain never said"**:
   S-61's silent-kill arm, the plumbing-error arm beside it, and `classify`'s `None` arm from
   S-58. A brain that *did* say what it spent is untouched — its own last line is the complete
   figure and this one is not.

**Why a running announcement rather than a `SIGTERM` the brain handles.** S-61's Not-done
proposed the signal, and the signal only covers the kills graphify itself sends politely. An
announcement already written down covers those and also the ones nobody gets to be polite
about: an OOM kill, a `kill -9`, a machine that goes away. It needs no signal handler
competing with BAML's own threads, and it is a line on a channel the engine has read since
S-28.

**Why not fall back to the quote.** The engine is holding one — $0.8600 in the table above —
and `classify` already falls back to it on the success path. It is a ceiling for the *whole*
run. A run killed in its third wave of two hundred would be booked at two hundred waves'
worth, which stops the day dead. Over-booking is the direction a cap survives being wrong in,
but not by two orders of magnitude, and not when a true figure is available.

**Must not:** change what a brain that exits on its own reports, or the figure booked for it —
the last line still wins wherever there is one. Book the quote for a killed child. Announce a
total `cost.spent()` could not finish. Write the running figure into the `jobs` row or the
`spend` ledger before the job is closed out; there is one booking, at the end, and a second
writer of that ledger is a second answer to what the day cost. Touch `GO_WAIT`, `RUN_LIMIT`,
the watchdog, `MAX_LIVE`, the 429, `stop_job` or `sweep_abandoned`. Add a way to stop a
running job. Change `PROGRESS`, `ESTIMATE`, or the stdout contract. Send anything but GET to
a provider. Touch the UI, the schema, or `clients.baml`. Add a dependency.

**Verify:** `cargo test -q` green and `cargo clippy --all-targets -- -D warnings` clean;
`uv run pytest -q` green; `pnpm test` untouched and green; guard 1 red if a killed child that
announced its spend is booked at zero; guard 2 red if that figure does not reach the day's
`spend` ledger; guard 3 red if a child that announced nothing is booked at anything but zero;
guard 4 red if a child that exits normally is booked at the announcement instead of its own
last line; guard 5 red if a line that is not money is taken for money; guard 6 red if a loop
stops announcing; CI 4/4.

**Files (as built):** `engine/src/jobs.rs` (+93 −24: a `SPENT` const beside `PROGRESS`, a
`Tally` and the `announced` helper that turns its three answers into a booking and a
sentence, both threaded through `converse` into `drain`, and the three arms — S-61's silent
kill, the plumbing error beside it, and `classify`'s `None`), `engine/tests/jobs.rs` (+115: a
`SPENDS_THEN_QUIET` brain and five tests; S-61's kill test keeps its assertion and changes
the phrase it looks for, because the sentence for a child that announced nothing is now the
third of three), `brain/src/graphify_brain/cost.py` (+39 −1: `SPENT` and `announce`),
`label.py`, `daily.py`, `synth.py` (+5 between them: one call beside each `PROGRESS`),
`brain/tests/test_spent.py` (+42: three tests on the announcement itself),
`test_label.py`/`test_daily.py`/`test_synth.py` (+57: one per loop),
`brain/tests/test_booked.py` (+4: its `baml_py.Collector` stand-in gains the `logs` the real
one has — see (c)), `docs/spec.md`. No UI change, no schema change, no new dependency.

**Breaks:**

| break | red | proves |
|---|---|---|
| 1 · `drain` hears the line and does not keep it | 3 | the defect |
| 2 · a child that announced nothing is booked at something | 9 | zero for "never said" is still zero, S-58's rule intact |
| 3 · the announcement outranks the brain's own last line | 1 | the fallback is only ever a fallback |
| 4 · the total parsed without the money check | 1 | `nan`, `inf` and a negative are not prices |
| 5 · a loop stops announcing | 2 | the figure keeps arriving |
| 6 · a total `spent` could not finish is announced anyway | 1 | a part booked as the whole is what this refuses |

Break 2 is the wide one, and it is wide honestly: nine tests go red because S-58's existing
tests and S-62's new ones make the same claim about the same helper from either side. It was
checked against S-60's lesson — a break that fails everything is usually a broken break — and
it is not one; every red is an assertion that a job which spent nothing is booked at nothing.

**Learned:**

**(a) The figure was already in the process, and the gap was that nothing said it out loud.**
`cost.ledger()` has been collecting every model call since S-56, and `cost.spent()` has been
able to total it since S-58. Both were read in exactly one place: `cli`, on the way down. A
process that is killed never gets to the way down, so the one reader was the one that could
not run. Three steps running now where the cheapest guard turned out to be a second reading
of something already in hand — and this time it was not even a second reading, it was the
first one that happens while the process is still alive.

**(b) "There is nothing to read" was a statement about the protocol, not about the world.**
S-61's Must-not said not to invent a figure for a killed child because it printed no last
line, and that was right for S-61. It reads like a fact about killed processes and it is a
fact about *when* the brain chose to speak. Moving the speaking earlier moved the whole
question. The lesson is narrow and worth having: a Must-not that rests on an absence should
name what would have to change for the absence to go away, or it quietly forbids the fix.

**(c) A stand-in is a stand-in for a shape, and the shape can grow under it.**
`test_booked.py` replaces `baml_py.Collector` with a class carrying only `last`, which was
everything the code touched. `announce` touches `logs`, and sixteen tests across three files
went red the moment the module global held the fake — the pollution `test_spent.py` already
had a fixture and a paragraph about. The fake gained the attribute the real class has. What
is worth remembering is the failure's shape: it was not in the tests for the new code, it was
in every test that ran *after* one of them.

**(d) Two zeros that mean different things need two sentences, and now there are three.**
S-58 split "the brain said zero" from "the brain never said". A killed child is a third: "the
brain said something on the way and then stopped". `announced` holds all three in one place
so the arms that use it cannot drift apart, which is what `money` already does for the two
directions of the arithmetic.

**Not done:**

- **`plan`, `clarify` and `ask` do not announce.** They print no `PROGRESS` either — one or
  two model calls and out — so there is no loop to hang it on. The window a kill can land in
  is one returned model call wide, and it is real: `plan` makes two.
- **The last wave before a stall is still lost.** The announcement is per wave, not per call,
  so what is booked is what the run had spent at the last boundary it reached. Per call would
  mean a print inside `cost.booked`, which is a pure function today.
- **A brain killed before its first boundary still books nothing**, which is correct — it has
  not been billed — but it is indistinguishable from the defect without reading the log. The
  third tier's sentence is the only thing that tells them apart.
- **Nothing reconciles the announcement against the last line on the success path.** They are
  two mechanisms for the same number and the success path uses only one of them, so a
  disagreement between them would go unnoticed. Item (iiii) already says this about `booked`
  and the ledger delta; this is a third figure in the same family.
- **The running total is not shown anywhere.** It crosses the wire, lands in the job's log,
  and is read by `Tally` alone. The browser still sees a cost only when the job closes, and
  the wizard's bar is still drawn from `PROGRESS`.
- **A `SPENT` line is not authenticated and nothing else validates the stream.** Any line the
  child writes to stderr beginning with `SPENT ` and parsing as a non-negative finite number
  is taken as the running total. That is the same trust the engine already extends to
  `ESTIMATE` and `PROGRESS`, and the same answer: the child is a process this engine started.


### S-63 — A run a person can stop [Rust] ☑ (PR #64, 9968211)

**PR:** one. **Depends on:** S-38, which built `/stop` and gave the parked quote somewhere to
be turned down; S-61, which built the thread that kills a child on purpose; and S-62, which
is the one that makes this safe — a killed child now books what it had spent.

**Files:** `engine/src/jobs.rs`, `engine/src/server.rs`, `engine/tests/jobs.rs`,
`ui/src/api.ts`, `ui/src/jobs.ts`, `ui/src/patterns/Wizard.tsx`, `ui/src/patterns/Wizard.test.tsx`,
`docs/spec.md`. No brain change, no schema change, no new dependency.

**Today:** the only control the product offers over a run that is spending money refuses to
work, and the run spends its whole cap.

`POST /api/jobs/{id}/stop` answers off the map of *parked* jobs. Once the go has been given
that map is empty, so the stop has nothing to find. Its own doc comment says so and gives the
reason:

> Nothing running is touched — that job has spent, and stopping it would be a refund the
> engine cannot give.

Measured, with a healthy forty-wave labelling run — never silent, so `RUN_LIMIT` never fires
— and a stop pressed four waves in:

| | |
|---|---|
| the analyst presses stop | **409** *"job 1 is not waiting for an answer"* |
| the job at that moment | `running`, 4 of 40 |
| one second after the refusal | `running`, **7 of 40** |
| where it actually ended | `done`, **$1.0000** — the whole cap |
| the day's ledger | $1.0000 |

So the run carried on through the refusal and read every call it had been quoted for. The
two exits that do exist are neither: `RUN_LIMIT` is ten minutes of *silence*, which a working
run never has, and `GO_WAIT` is for a job that has not started. What is left is stopping the
engine.

The second Must-never is that a model is not called without a shown cost and an explicit go.
The go is a consent to a number, and a consent that cannot be withdrawn while the thing it
bought is still running is a weaker thing than it reads as — an analyst who starts a
four-thousand-call run against the wrong pattern watches it spend.

**And the reason it was left is gone.** "A refund the engine cannot give" was true when it
was written: before S-62 a child killed mid-run printed no last line, booked `$0.0000`, and
left the day's ledger short by everything it had spent. Stopping a run would have been the
S-62 defect on purpose, every time. S-62 made the brain say its running total out loud and
the engine keep it, so a stop now books what was spent and the ledger is right. The same
shape as S-62's own lesson (b): a decision resting on an absence, and a later step removed
the absence.

**Change:** the stop reaches a running job, and the child it kills is booked at what it said
it had spent.

1. **`Jobs` gains a second map.** It holds the parked jobs by id; now it holds the live ones
   too, each against a flag the supervisor and the watchdog share. Registered where the
   watchdog starts and taken out where the supervisor is done with it, so the map holds
   exactly the jobs a stop can reach — the same claim the parked map already makes, and the
   same reason it is empty after a restart.

2. **The watchdog gets a second reason to fire.** It is already a loop that wakes every
   `WATCH_TICK` and kills under the child's lock; it now looks at one more flag beside the
   deadline. Nothing else can kill a child safely — the supervisor's own thread is blocked on
   a read it is part of, which is why S-61 put the thread there.

3. **`Watch::stop` says which reason it was**, because the row's sentence differs and the two
   are different claims: a brain that went quiet was stopped *for* something, and a brain a
   person stopped was not.

4. **A status of its own: `stopped`.** `expired` is documented as killed *unspent* and this
   one has spent; `failed` is not what a person pressing a button did. `purge_jobs` names the
   two live statuses and purges the rest, so a terminal status added here is retained and
   purged on the org's clock without being told about it — which is what that design was for.

5. **Booked through S-62's `announced(tally.last())`**, unchanged. There is no new arithmetic
   here and deliberately none: the three answers a killed child can give about its spending
   were settled one step ago, and a second copy of them is a second account of what the day
   cost.

6. **The browser gets the button it has been told about.** `POST /stop` keeps its URL and its
   meaning — turn this job off — and answers from whichever map holds the job. The wizard
   draws a stop beside the progress bar it already draws, `settle` learns that `stopped` is
   not a fault to report, and the run that was stopped says what it cost.

**Why not a signal to the brain.** The same answer as S-62's: a handler competing with BAML's
threads, only for the kills that are polite. The child is a process this engine started and
`Child::kill` is how it ends; what made that unsafe was the booking, and the booking is fixed.

**Why not let the brain finish the wave it is on.** It would be a kinder stop and it needs a
channel the brain reads while it is working, which is stdin — and stdin is held open for the
`GO` and nothing else in the protocol. That is a bigger change than this one and it belongs
behind a decision about whether a stop should be able to keep what it has paid for.

**Must not:** refund, or write anything but what was spent — the row says `stopped` and
carries the cost. Book the spend twice, or write it anywhere but `finish`. Leave a stopped
job `running`, holding one of `MAX_LIVE`. Stop a job by killing anything but the child this
engine started. Add a resume. Change what `/go` does, or `GO_WAIT`, `RUN_LIMIT`, `MAX_LIVE`,
the 429, `sweep_abandoned`, or what a parked `/stop` already does. Change `PROGRESS`,
`ESTIMATE`, `SPENT`, or the stdout contract. Touch the brain, the schema, or `clients.baml`.
Send anything but GET to a provider. Render a missing value as 0. Add a dependency.

**Verify:** `cargo test -q` green and `cargo clippy --all-targets -- -D warnings` clean;
`uv run pytest -q` untouched and green; `pnpm test` and `pnpm build` green; guard 1 red if a
stop on a running job is refused; guard 2 red if the child outlives the stop; guard 3 red if
the row does not end `stopped`; guard 4 red if what it had spent is not booked; guard 5 red if
that figure does not reach the day's ledger; guard 6 red if the slot it held is not freed;
guard 7 red if a parked job's stop stops answering the way S-38 built it; guard 8 red if the
wizard reports a stop as a failure; CI 4/4.

**Files (as built):** `engine/src/jobs.rs` (+135 −17: `STOPPED`, a `live` map on `Jobs` with
`cancel`/`live_from`/`live_until`, a `Halt` flag, a `Killed` enum so the watchdog says which
of its two reasons fired, and the arm that books a stopped run), `engine/src/server.rs`
(+32 −15: `stop_job` asks the parked map then the live one), `engine/tests/jobs.rs` (+165: a
`LONG_RUN` brain, a `running` helper and seven tests; S-38's two-clicks test changed, and a
pooled `reqwest::Client` — see (d)), `ui/src/api.ts` (+16 −2: `stopped` on `JobStatus`, and
what the two answers to `stop` now mean), `ui/src/jobs.ts` (+7 −2: `settle` throws `Cancelled`
for a stop), `ui/src/jobs.test.ts` (+50: three tests on that), `ui/src/patterns/Wizard.tsx`
(+61 −6: the stop button, the `halted` note, and `spend` waiting for `stopped` as an ending),
`ui/src/patterns/Wizard.test.tsx` (+130: a stub that keeps reading, and five tests),
`docs/spec.md`. No brain change, no schema change, no new dependency.

**Breaks:**

| break | red | proves |
|---|---|---|
| 1 · the endpoint never asks the live map | 6 | the defect |
| 2 · the watchdog ignores the flag | 6 | the flag is what kills it, not the answer |
| 3 · a stopped run is booked at zero | 1 | S-62's figure is what makes this safe |
| 4 · a stopped run is filed as a failure | 9 | `stopped` is its own status |
| 5 · a finished job is never taken out of the live map | 1 | a late stop is refused |
| 6 · the stop can be asked for twice | 1 | one click, one stop |
| 7 · the button is drawn whatever the job is doing | 1 | offered only while there is something to stop |
| 8 · `settle` treats a stop as a fault | 1 | a person pressing a button is not an error |
| 9 · the stopped note is not shown | 3 | what it cost is said |

Break 4's nine are every test that asserts a terminal status for a job that was stopped, from
both S-38's side and S-63's. Break 5 first reported eighty red, which is the shape S-60 warned
about; re-run on its own it is one, and the eighty was cargo rebuilding underneath a restore
in the break script rather than anything the break proved.

**Learned:**

**(a) The comment said why, and the why had expired.** `stop_job` refused running jobs because
stopping one "would be a refund the engine cannot give". That sentence is about money the
engine cannot return, and it was standing in for a different fact: a killed child booked
nothing, so a stop would have left the ledger short. S-62 changed that fact and nothing went
back to the sentence resting on it. This is S-62's own lesson (b) arriving a second time in
two steps, from the other direction — there it was a Must-not resting on an absence, here a
refusal resting on a consequence — and both times the fix was to notice that a later step had
moved the ground. Worth a habit: when a step removes a limitation, the thing to grep for is
the code that was written around it.

**(b) Two clocks and no button is not two ways out.** `GO_WAIT` and `RUN_LIMIT` both look like
controls and neither is one. `GO_WAIT` bounds a job that has not started; `RUN_LIMIT` bounds
silence, and a run that is working is the least silent thing in the system — the measurement
had it printing twice a second right up to the point it was refused. A product can have
several timers and still have no way for a person to say stop, and the timers make it harder
to notice, because the list of things that end a run is not empty.

**(c) The stop had to be a third status, and that is the same argument as S-58's two zeros.**
`expired` means killed unspent and `failed` means something went wrong. A stopped run is
neither: it spent, and nothing went wrong. Three steps running now where the honest answer was
that two existing cases were not two, they were three — S-58's zeros, S-62's killed child,
and this. The pattern is that a new way for something to end almost never fits an old word,
and reusing one costs a reader the difference.

**(d) The suite had been running on borrowed sockets, and this step spent the rest.** Tests
failed intermittently with `AddrNotAvailable` at the same line, in whichever test happened to
ask next. The cause was `reqwest::get` and `Client::new()` per request — a fresh connection
each time and a `TIME_WAIT` socket after it — against `until`, which polls every 20ms. There
were **5,487** such sockets against a machine with 16,384 ports; one pooled client took it to
**121** and three back-to-back runs went green. It was always fragile and S-63's seven new
tests were what tipped it over, which is the useful part: the flakiness was not random and was
not the new tests being wrong. A test helper that builds a client per call is a leak with a
threshold, and the failure surfaces nowhere near the test that caused it.

**Not done:**

- **Only the wizard has the button.** The stop reaches any job by id, and `ask` is the other
  kind a person watches. It is one model call and usually over before a button could be
  pressed, which is why it is not there rather than an oversight.
- **A scheduled `daily` run cannot be stopped.** Those are spawned down `sync.rs`'s path, not
  the server's, so nothing registers them and there is no browser open to press anything.
  That is the run that spends unattended, so it is the one where a stop would matter most.
- **The stop kills, it does not ask.** The child loses the wave it is on: whatever those
  batches cost is spent and their labels are gone, since `_write` runs after a wave and not
  during. A kinder stop would let the brain finish what it had sent and needs a channel the
  brain reads while working, which stdin is not.
- **Nothing stops a forking child.** `Child::kill` signals the process this engine started,
  and `GRAPHIFY_BRAIN` names one executable rather than a shell line, so a wrapper is not
  really expressible today — but a brain that spawns its own workers would outlive the stop,
  and nothing says so.
- **The stopped run's labels are lost to the analyst even where they were stored.** In the
  wizard `pattern_id` is null so nothing was written anyway, which is why the screen says
  nothing was saved. A stopped `daily` run does write per wave, and nothing reads those back.
- **A stop is not authenticated beyond the session gate**, and neither is a go. Same answer as
  S-62's about `SPENT`: the surface is the session, and this adds no new trust.
- **`Instant` and the tick are unchanged**, so a stop is acted on within `WATCH_TICK` and no
  faster; the browser is told the job will stop, not that it has.

---

### S-64 — What a dead engine spent [Rust] ☑ (PR #65, 35657fb)

**PR:** one. **Depends on:** S-58, which made the last line a brain prints the thing that
gets booked; S-62, which made the brain say its running total out loud on stderr so that a
figure survives a kill; and S-63, which spent that figure on a stop a person asks for. This
is the same figure spent on the death nobody asks for.

**Files:** `engine/src/jobs.rs`, `engine/src/db.rs`, `engine/src/server.rs`,
`engine/tests/jobs.rs`, `ui/src/api.ts`, `docs/spec.md`. No brain change, no schema change,
no new dependency.

**Today:** the engine dies with a run in flight, and the money that run had already spent is
never written down. The next boot writes `expired` over the row — a word whose own
definition is *killed unspent* — and books nothing.

Measured, on the same forty-wave run S-63 used, taken to ten waves and then handed to
exactly what the next boot does about it:

| | |
|---|---|
| the run, mid-flight | `running`, cost $0.0000 |
| what it had announced | `SPENT 0.250000` |
| the day's ledger | $0.0000 |
| the boot sweep said | nothing — it succeeded |
| the row after the boot | **`expired`**, cost **$0.0000** |
| the ledger after | **$0.0000** |

So twenty-five cents left the org's account and no ledger counted it. `sync.rs:222` sizes a
day's remaining budget as `cap − spend_on(day, org)`, which makes unbooked spend a hard cap
raised by exactly the amount nobody wrote down — the second Must-never, reached for the third
time and by a third door. S-62 closed the door where the *watchdog* killed the child. S-63
closed the one where a *person* did. This is the one where the thing that would have done the
booking is itself what died: Ctrl-C on `graphify serve`, a container stopped, an OOM kill, a
laptop shut, a crash.

**The row also lies about what happened.** `expired` is defined against `stopped` in
`jobs.rs` as the status for a job killed *unspent*. A run ten waves in is not that. And
`sweep_abandoned`'s own comment states the belief the sweep was built on —

> Whatever was running or waiting belonged to a process that is gone, and its children went
> with it.

— which is half true and the wrong half. Measured: a child that writes to the pipes it
inherited dies on the next write, because the pipes closed with the engine; a `/bin/sh` child
was gone inside 1.5 seconds. A Python child is the one the product actually runs, and Python
ignores `SIGPIPE` and raises `BrokenPipeError` instead — a child that catches it kept working
for as long as it was watched. So the sentence is a claim about children, and the defect is
about money, and the money is lost either way: everything the run had spent before the engine
died was held in the supervisor's `Tally`, in memory, in the process that just went.

**Why the fix is at the next boot and not on the way down.** A signal handler covers the
deaths that are polite and none of the others, and it has to race the shutdown it is part of.
The figure the engine needs is already written somewhere that survives every kind of death,
including the ones no handler sees: the brain announced it on stderr and the engine wrote it
into the job's log, in the database, per wave. So the sweep that already runs at boot to free
the slots can read it back and book it, and one mechanism covers Ctrl-C, `SIGKILL`, a power
cut and a disk that went away — because the healing is a read of durable state and not a
promise made at exit.

**Change:** the boot sweep closes each job it finds the way `finish` closes one, instead of
overwriting the status and walking away.

1. **`spent_so_far(log)`** — the last `SPENT` line read back out of the log, exactly as
   `estimate(log)` reads back the last `ESTIMATE`. Same `price`, so `nan`, `inf` and a
   negative total are no more bookable here than anywhere else.

2. **A status of its own: `abandoned`.** Neither `expired` (killed unspent) nor `stopped`
   (a person changed their mind) nor `failed` (something went wrong). The process that was
   watching this job died and nobody knows how it would have ended. The word is already in
   the codebase's mouth — the sweep is called `sweep_abandoned`.

3. **The sweep books through `finish_job`**, which is the one place a cost and a status are
   written in the same transaction. Not a second ledger writer and not a second arithmetic:
   the same call `finish` makes.

4. **A job whose org cannot be read is closed at zero and says so.** `finish_job` books
   against an org, and a row with no `org_id` has nowhere to book. A cost written on a row
   that no ledger counted is the defect one layer in, so that row gets `abandoned`, `$0.0000`
   and a log line naming what could not be attributed.

5. **`'abandoned'` on `JobStatus`.** That is the whole UI change: `settle` already treats
   anything that is not `running`, `waiting` or the status it was waiting for as a failure to
   report, which is the right answer for a run whose engine died under it.

**Must not:** refund, or book anything but what the log actually says was announced. Book the
spend twice, or write it anywhere but through `finish_job`. Write a cost on a row whose org is
unknown. Kill anything — this runs at boot, when there is nothing of ours left alive to kill.
Add a signal handler. Sweep from any process but the one booting a server, or on any schedule
but that boot. Change `GO_WAIT`, `RUN_LIMIT`, `MAX_LIVE`, `WATCH_TICK`, `LOG_BYTES`, the 429,
`/stop`, `/go`, or what `expired` and `stopped` mean. Change `PROGRESS`, `ESTIMATE`, `SPENT`
or the stdout contract. Touch the brain, the schema or `clients.baml`. Send anything but GET
to a provider. Render a missing value as 0. Add a dependency.

**Verify:** `cargo test -q` green and `cargo clippy --all-targets -- -D warnings` clean;
`uv run pytest -q` untouched and green; `pnpm test` and `pnpm build` green; guard 1 red if a
run that announced spending is booked at zero by the sweep; guard 2 red if that figure does
not reach the day's ledger; guard 3 red if the row does not end `abandoned`; guard 4 red if a
run that announced nothing is booked at anything; guard 5 red if a row with no org gets a
cost; guard 6 red if the slots are not freed; guard 7 red if the sweep's failure stops saying
what it costs the operator; CI 4/4.

**Files (as built):** `engine/src/jobs.rs` (+72: `ABANDONED`, `spent_so_far(log)` beside
`estimate(log)`, and `abandon`, which closes each row the way `finish` does),
`engine/src/db.rs` (+31 −14: `abandon_live_jobs` — one `UPDATE` over every live row —
replaced by `jobs_left_behind`, which reads the id, the org and the log so the caller can
close them one at a time and book each), `engine/src/server.rs` (+17 −10: `sweep_abandoned`
calls `jobs::abandon`; the boot comment's claim about children corrected),
`engine/tests/jobs.rs` (+174: seven tests, and S-38-era `a_job_left_running_by_a_dead_engine`
updated to the new word), `ui/src/api.ts` (+17 −1: `'abandoned'` on `JobStatus` and what the
five endings each mean), `docs/spec.md`. No brain change, no schema change, no new dependency.

**Breaks:**

| break | red | proves |
|---|---|---|
| 1 · the log is never read | 5 | the figure comes off the log |
| 2 · the row is restated and nothing is booked | 5 | the booking is the step, not the relabel |
| 3 · the sweep writes `expired` | 4 | `abandoned` is a status of its own |
| 4 · the two zeros collapse | 1 | a reported zero is not a missing figure |
| 5 · a missing org is no obstacle | 1 | a cost no ledger counted is never written |
| 6 · the sweep does nothing | 11 | the defect, and the slots it also frees |
| 7 · the operator's sentence is dropped | 2 | a failed sweep still says what it costs |

Break 4 was run twice. The first replacement hit `announced(reported)` and there are two of
those in the file, so one of its two reds was S-62's arm rather than anything this step
built; scoped to `abandon` it is one. Recorded as one, with the first reading in (d) below.

**Learned:**

**(a) Three steps to close one Must-never, because each fixed a death and not the class of
them.** S-62 made the *watchdog's* kill book what the child had spent. S-63 spent that same
figure on a kill *a person* asks for. Neither touched the case where the thing that does the
booking is what died — which is the commonest of the three, because it is every restart,
every crash, every stopped container and every Ctrl-C. Each step's own Not-done named the
next gap in its own vocabulary and none of them named this one, because it is not a kind of
kill; it is the absence of anybody to write the row. The habit worth keeping: after any step
that ends "and now it books", ask who else can die here, including the bookkeeper.

**(b) Durable state beats a promise made at exit.** The tempting shape was a signal handler:
catch `SIGINT`, stop the children, book, exit. It covers the polite deaths and none of the
others, it races the shutdown it is part of, and it needs a tokio feature and a second code
path for `run_blocking`, which is not async. The figure was already written somewhere that
survives everything — S-62 put it on stderr per wave and the engine had been writing it into
the job's log all along — so the fix is a read at the next boot, and one mechanism covers
`SIGKILL`, an OOM kill and a power cut as well as Ctrl-C. When a fix can be a read of state
that is already durable, it should not be a promise about behaviour at exit.

**(c) A comment can be about the right event and still hide the defect.** `App::new` said
*"Whatever was running or waiting belonged to a process that is gone, and its children went
with it."* That is a true sentence about the right moment, and it is about children. Measured:
a `/bin/sh` child dies on the next write to the closed pipe, inside 1.5 seconds; a Python
child — what the product actually runs — ignores `SIGPIPE`, and one that catches
`BrokenPipeError` kept working for as long as it was watched. So the sentence is roughly true
and entirely beside the point, because the thing that does not take care of itself is the
money. A comment that answers a neighbouring question is harder to notice than one that is
wrong, since reading it feels like the question has been asked.

**(d) A break has to be exactly as narrow as its claim.** Break 4's first form replaced a
call by its text and there were two call sites; it went red in S-62's arm as well as this
step's, and a two-red break that proves two different things proves neither cleanly. Scoped
to the one function it is one red and says one thing. The same lesson as S-60's "a break that
fails everything is usually a broken break", one size down: a break that fails slightly too
much is a break measuring slightly the wrong thing.

**Not done:**

- **The sweep runs at the boot of a *server* and nowhere else.** A `graphify sync` on cron
  never calls it, so a daily run whose process died leaves its money unbooked until somebody
  starts a server against the same database. Adding the sweep to `sync` is not the fix and was
  not done: two processes over one file, and a sweep from one would close the other's live
  rows. Two engines on one database is undefined today — true of nothing the product ships,
  and not enforced anywhere.
- **No signal handling, by the argument above.** A run in flight when Ctrl-C lands still loses
  the wave it is on, and the analyst watching it sees the tab stop rather than a message.
- **The figure is the last one announced, not what was spent.** Whatever the wave in flight
  cost is lost, the same limit S-63's stop has and for the same reason: the brain announces
  after a wave, not during.
- **A log that hit `LOG_BYTES` is missing its later lines**, so the last `SPENT` the sweep can
  read may be an under-count. The in-memory `Tally` has no such cap and is what books whenever
  the supervisor survives; this copy is for when it did not. Strictly better than zero, and
  nothing says by how much.
- **Nothing tells the analyst what happened.** A stale tab polling an abandoned job gets the
  ordinary failure path, whose headline is the brain's last complaint rather than "the engine
  restarted under this run". The status is right and the sentence is not about the reader.
- **`abandoned` is purged on the org's clock** like every other terminal status, which is what
  `purge_jobs` naming only the live two was for. Unchanged: nothing prunes `jobs` by row count,
  and `schedule.log` still never rotates.


### S-65 — What the engine says wins [Rust] ☑ (PR #66, 29befc1)

**PR:** one. **Depends on:** S-58, which made the brain's last line the thing that gets
booked; S-62 and S-63 and S-64, each of which ends a run the brain did not end and writes one
sentence saying so and how much it cost; and S-36, which is the same defect in a button —
a number the screen could not know, shown as if it did.

**Files:** `engine/migrations/0004_jobs_note.sql`, `engine/src/db.rs`, `engine/src/jobs.rs`,
`engine/src/server.rs`, `engine/tests/*`, `ui/src/api.ts`, `ui/src/jobs.ts`,
`ui/src/jobs.test.ts`, `docs/spec.md`. No brain change, no new dependency.

**Today:** four of the five endings a job can have are written by the *engine*, not the brain.
`expired` is a quote nobody approved. `abandoned` is the engine dying under a run (S-64).
A `failed` the watchdog produced is a child that went silent (S-62). Each of those calls
`finish`, and `finish` writes one sentence into the job's log saying what happened and — for
three of them — what has just been booked against the org.

The browser never looks for that sentence. `ui/src/jobs.ts`'s `complaint()` takes the whole
log, keeps the last line matching `/^[\w.]*(Error|Exception)\b/`, and falls back to the last
non-empty line only when there is none. It is a guess at *the brain's* words, run over every
ending including the ones the brain had no part in.

And `daily` hands it something to pick. A pattern that falls over is caught, its traceback is
printed to stderr, its verdicts are salvaged (S-60) and **the run carries on** —
`brain/src/graphify_brain/daily.py:138` and `:232`. So a daily run's log routinely holds a
Python traceback from work that was already recovered, sitting above everything that came
after it.

Measured, on a nine-pattern `daily` log where pattern 3 fell over, was salvaged and the run
continued, then ended four different ways:

| the ending | the headline the analyst is shown |
|---|---|
| `abandoned` — the engine died (S-64) | **`ValueError: pattern 3 asked about a column that is not there`** |
| `failed` — the watchdog stopped a silent child (S-62) | **`ValueError: pattern 3 asked about a column that is not there`** |
| `expired` — nobody approved the quote | `nobody approved the price in time, so this was stopped before it read anything` |
| `failed` — the brain raised and exited | `ValueError: pattern 3 asked about a column that is not there` |

Rows one and two are the defect and row four is the design. The sentence that was dropped in
row one is *"the process running this job is gone; the $0.2130 it had reported spending by
then has been booked, and anything it spent after that is lost"*, and in row two the same
figure under the watchdog's words. Three steps were spent making sure that money is written
down; the one screen that would tell a person it was spent shows them a stale traceback from a
pattern that recovered.

**The second half: the log is written by the child.** Keys are scrubbed out of it on the way
in (S-37), which is the acknowledgement that the brain's stderr is not the engine's own voice.
A headline recovered by string-matching that blob is a headline the child can shape — including
by printing a line that reads like the engine's. A sentence the engine wrote belongs where the
brain cannot write: on the row.

**Change:** the engine's closing sentence becomes a column, and the browser prefers it.

1. **`jobs.note`**, added by `0004_jobs_note.sql`, the way `0003_jobs_org.sql` added
   `jobs.org_id`. `NULL` for a job still running, and `NULL` for an ending the engine had
   nothing to add to — which is the real distinction and not a spare value: `classify` already
   passes an empty note for a brain that failed after spending nothing, and that silence is
   what makes row four right.

2. **`finish_job` writes it**, in the transaction that already closes the row and books the
   cost. Not a fourth best-effort write: the sentence about the money and the booking of the
   money land together or neither does.

3. **The log keeps its line too.** The column is what the headline is taken from; the log
   stays the chronological trail a person scrolls, and the sentence belongs in it in order.
   One string, written twice from one variable, in one function — not two copies that can
   come to disagree.

4. **`note` on the job JSON and on `Job`**, and `complaint()` returns it when it is there.
   The `Error`/`Exception` guess stays exactly as it is for when it is not, which is every
   ending the brain wrote itself.

**Must not:** change what any of the five statuses mean, or add a sixth. Change what is
booked, where it is booked, or when — this step moves a sentence, not a number. Write the
note anywhere but through `finish_job`'s transaction. Show a note the brain could have
written. Drop the log line, or change `PROGRESS`, `ESTIMATE`, `SPENT`, `GO` or the stdout
contract. Touch the brain. Send anything but GET to a provider. Call a model without a shown
cost and an explicit go. Return a key to the browser or write one to the DB in clear. Render
a missing value as 0 — a job with no note has none, and the screen falls back to the brain's
words rather than inventing any. Add a dependency.

**Verify:** `cargo test -q` green and `cargo clippy --all-targets -- -D warnings` clean;
`uv run pytest -q` untouched and green; `pnpm test` and `pnpm build` green; guard 1 red if the
engine's sentence is not on the row after a job the engine ended; guard 2 red if it is not
written in the same transaction as the cost; guard 3 red if a job still running carries one;
guard 4 red if the browser headlines a traceback over it; guard 5 red if an ending the brain
wrote stops being headlined by the brain's own words; guard 6 red if a missing note is
rendered as anything but the fallback; guard 7 red if the log loses its copy; CI 4/4.


**Files (as built):** `engine/migrations/0004_jobs_note.sql` (+15: `ALTER TABLE jobs ADD
COLUMN note TEXT`, no backfill and the reason for that), `engine/src/db.rs` (+63 −15: `note`
on `Job`, the new `Ending` struct, and `finish_job` writing the sentence in the transaction
that books the cost), `engine/src/jobs.rs` (+35 −6: `finish` turns an empty note into `None`
and writes it both places; `abandon` hands its own sentence to `finish_job`),
`engine/src/server.rs` (+9: `note` on the job JSON, and why it is not read back off the log
the way the progress and the price are), `engine/tests/jobs.rs` (+85: five tests),
`engine/tests/db.rs` (+11 −4: the one existing `finish_job` caller moved to `Ending`),
`ui/src/api.ts` (+11: `note` on `Job`), `ui/src/jobs.ts` (+29 −10: `complaint` prefers it),
`ui/src/jobs.test.ts` (+80 −2: five tests and a new header), `ui/src/patterns/Wizard.test.tsx`
(+1), `docs/spec.md`. No brain change, no new dependency.

**Breaks:**

| break | red | proves |
|---|---|---|
| 1 · `finish_job` writes no note | 3 | the sentence is on the row, not only in the log |
| 2 · an empty note becomes a note | 1 | the null is a claim and not a gap |
| 3 · the sweep passes no note | 2 | S-64's ending carries its own sentence |
| 4 · the browser ignores the note | 2 | the row decides the headline |
| 5 · a null note is preferred anyway | 6 | the fall-through to the brain's words is load-bearing |
| 6 · the API does not send it | 1 | the wire carries it |
| 7 · the log loses its copy | 20 | the trail keeps the sentence in order |

Break 5's six are this step's two and four from S-33/S-34, all asserting the one thing — that
a job the engine said nothing about is headlined by the brain. Break 7's twenty are every test
since S-58 that reads the engine's prose back out of a log, which is what that copy is for.

**Learned:**

**(a) Three steps made sure the money was written down and none of them checked that anybody
was told.** S-62, S-63 and S-64 each end with a row carrying a cost and a sentence explaining
it, and each was verified by reading the row. Nobody read the screen. The sentence was reaching
the database and losing a regex competition on the way to a person, and it lost to a traceback
from a pattern that had already recovered — so an analyst whose engine restarted mid-run was
shown a Python error about something that went fine. A number is not booked until somebody can
read what it was for.

**(b) Whose words are these.** The defect was not the guess; the guess is careful, anchored,
and right for the two shapes the brain produces. The defect was running it over text two
different processes wrote. `log` is the child's stderr — scrubbed of keys on the way in, which
is S-37 saying out loud that it is not trusted — and the engine had been appending its own
sentences into the middle of it. Once the question is *whose words are these*, the answer is a
column, and the null in that column is as load-bearing as the text: it is the engine declining
to speak for an ending it had nothing to add to.

**(c) A lint that was right for a reason it did not give.** `finish_job` reached eight
arguments and clippy refused it. The tempting answer was `#[allow(clippy::too_many_arguments)]`,
which `vapi.rs` already does once. The real problem was narrower and worse: `output` and `note`
are both `Option<&str>`, separated by two numbers, and a caller that swapped them would compile
and would show the brain's result where the engine's sentence goes. `Ending`'s named fields
make that unwriteable. The lint counted arguments; what it caught was two interchangeable ones.

**(d) The same string in two places, when the places are for different readers.** The note is
written to the row and appended to the log. That is the duplication the `Tally` comment warns
about — except it is written once, from one variable, in one function, and the two copies
answer different questions: the row is what a screen headlines and lands with the money it
explains, the log is the trail in the order things happened. The rule the `Tally` comment is
really about is *parsed twice*, not *stored twice*.

**Not done:**

- **The abandoned run still reads as a failure.** `settle` throws `JobFailed` for it and the
  screen says the labelling failed, which is true and is not what happened. The headline is now
  the engine's sentence; the frame around it still belongs to the brain.
- **No backfill.** A job that closed before this step has `note` NULL and falls to the guess,
  which for those rows is exactly what it was. Nothing distinguishes an old row from a new one
  the engine had nothing to say about, and nothing needs to yet.
- **A note is never updated.** It is written once, when the row closes. A job whose close
  failed — `finish`'s error arm — still has the operator's sentence pushed to the notices board
  and appended to the log, and no note at all, because the transaction that would carry one is
  the one that failed.
- **Nothing tells a stale tab that anything changed.** The banner polls and nothing pushes; an
  analyst who walked away still learns nothing until they come back and the poll lands.
- **`expired` was already right and is now right for a different reason.** Nothing ran, so its
  log has no traceback for the guess to find. That was luck. The column removes the luck without
  anything in the tests being able to tell the difference.
- **The `LOG_BYTES` under-count S-64 named is untouched.** A run loud enough to fill 64 KiB
  still has its later `SPENT` lines dropped, and the sweep still books the last one that fit.
  The note now says what was booked, which makes the under-count legible and not smaller.
- Unchanged: nothing prunes `jobs` by row count, `schedule.log` still never rotates, and no
  process but a booting server runs the sweep.


### S-66 — Money in the air counts [Rust] ☑ (PR #67, c01dcc8)

**PR:** one. **Depends on:** S-39, which made the ledger the one place a job's cost is
written and made that write part of closing the row; S-62, which got what a killed brain had
already spent onto the record; and S-64, which read that record back out of a job's log when
the process that would have booked it was gone. This step asks the same record a different
question.

**Today:** `sync::daily` works out what a daily run may spend in one line —

```rust
let left = opts.cap_usd - db.spend_on(&now()[..10], org.id)?;
```

— and the comment six lines under it states the invariant the line is there for: *"What is
left of the day, not the whole cap: two runs on one morning must not be two caps."* It holds
for two runs that do not overlap, and only for those.

`spend_on` reads the `spend` table. Nothing reaches the `spend` table until a job closes:
`finish_job` books the cost in the transaction that writes the row's status (S-39), and that
is the only write on the path. So a job that is still running has spent money the ledger has
not heard of, and the cap subtracts nothing for it. `MAX_LIVE` is four, and a labelling run
started from the wizard and a `daily` started by cron are two ordinary things that overlap.

Measured, with one labelling job for the org two minutes old and still running:

| | |
|---|---|
| the day's cap | `$5.0000` |
| what that job's last `SPENT` line says it has spent | `$3.0000` |
| the ledger, which nothing has written to because nothing has closed | `$0.0000` |
| `max_usd` the daily run is handed | **`$5.0000`** |

The day ends at `$8` against a `$5` cap, and neither run did anything wrong. Second
Must-never: *"Daily modes have a hard USD cap and stop when reached."*

**Labelling spending against the daily cap is not the defect.** The two money rules are
different on purpose — a labelling run is governed by a shown cost and an explicit go, a
daily run by the cap, because nobody is watching it. `spend_on` sums the whole table, so a
labelling run's cost does come off the day, which is the design and stays. What is wrong is
that it comes off only once it has closed.

**The number already exists and is already durable.** S-62 put the brain's running total on
stderr wave by wave and the engine writes those lines into the job's log; S-64 added
`spent_so_far`, which reads the last one back, precisely because the log is what outlives the
process. It is a column in the same database the ledger is in. Nothing has ever asked it.

**Change:** the cap subtracts what has been booked *and* what is in the air.

1. **A job's cost is in exactly one of two places and never in both.** Closed: the ledger.
   Open: the last `SPENT` line in its log. `db.live_job_logs` returns the logs of this org's
   jobs that have not closed today — one statement — and `jobs::spend_in_flight` sums
   `spent_so_far` over them, so the `SPENT` vocabulary stays in `jobs.rs`. The same division
   `jobs_left_behind` and `abandon` already use.

2. **Today's jobs only.** `RUN_LIMIT` is ten minutes, so a `running` row from three days ago
   is a corpse, and the money on it was spent on a day this cap does not govern. Left
   unfiltered it would shrink every cap from now until a server boots and sweeps it. The day
   is the same `&now()[..10]` the ledger is keyed by, and `0003`'s index on
   `(org_id, created_at)` is what makes the range cheap.

3. **The two reads are ordered so that the race over-counts.** They cannot be one statement,
   and the two callers are two processes — cron's `graphify daily` and the server — so a job
   that closes between them is counted twice or missed. In the air is read first: then the
   money is counted twice, the cap comes out too small, and the run reads fewer patterns
   today. The other order is the Must-never.

4. **The refusal says which.** *"the $5.00 cap for today is already spent"* is not true of a
   day whose money is mostly in the air and might yet be refunded by a job that fails before
   it books. When there is any, the note names both figures.

**Must not:** change what is booked, where, or when — this step reads, and adds no writer of
`spend`. Cap a labelling run, or move it under the daily cap. Count a quote: a `waiting` job
is parked before it has read anything, and an `ESTIMATE` is not money. Make a cap larger than
it is today under any input. Add a column, a migration, a dependency, or a second reader of
the `SPENT` line's format. Touch the brain or the engine↔brain contract. Send anything but
GET to a provider. Call a model without a shown cost and an explicit go. Return a key to the
browser or write one to the DB in clear. Render a missing value as 0 — a job that has
announced nothing is `None` and adds nothing, which is not the same claim as a job that
announced zero, and neither figure is shown to anybody by this step.

**Verify:** `cargo test -q` green and `cargo clippy --all-targets -- -D warnings` clean; `uv
run pytest -q`, `pnpm test` and `pnpm build` untouched and green; guard 1 red if a daily run
started while an unclosed job for the org has announced spending is handed the whole cap;
guard 2 red if the figure comes off instead of the ledger rather than on top of it; guard 3
red if another org's live job moves this org's cap; guard 4 red if a live job from another
day moves today's; guard 5 red if a job that has closed is counted by its log as well as by
the ledger; guard 6 red if a parked quote moves it; guard 7 red if a day whose cap is
exhausted by money in the air still starts a process; CI 4/4.

**Files (as built):** `engine/src/db.rs` (+38 −1: `live_job_logs`, one statement, and
`spend_on`'s doc rewritten to say it is half an answer), `engine/src/jobs.rs` (+26:
`spend_in_flight`, beside `spent_so_far` because it is the same line being read),
`engine/src/sync.rs` (+32 −8: the cap subtracts both, the two reads are ordered, and the
refusal names which is which), `engine/tests/sync_daily.rs` (+126: seven tests and a job
builder), `docs/spec.md`. No migration, no column, no brain change, no UI change, no
dependency.

**Breaks:**

| break | red | proves |
|---|---|---|
| 1 · `spend_in_flight` answers nothing | 7 | every one of the seven rests on the figure |
| 2 · the ledger stops coming off | 3 | in-flight is added to it, not swapped for it |
| 3 · the org filter goes | 1 | a neighbour's run is not this org's morning |
| 4 · the day filter goes | 1 | a corpse from another day does not shrink today |
| 5 · a closed job counts as live | 1 | one run is charged once, by the ledger |
| 6 · a quote counts as money | 1 | a parked `ESTIMATE` is not a spend |
| 7 · the refusal always says "already spent" | 1 | the operator is told which it is |

Break 2's three are this step's one and the two from S-39 that already held the ledger to
the cap. Three of the seven tests go through `sync::daily` and a shell brain because what
they are about is the subtraction; the other four ask `spend_in_flight` directly because
what they are about is which rows the figure is made of.

**Learned:**

**(a) A cap is only as current as the thing it reads.** `spend_on` was never wrong about
anything: every figure in the `spend` table is a job that closed, and a job that closed
really did cost that. The arithmetic around it assumed the table was a complete account of
the day, and it is a complete account of the *finished* part of the day. Nothing in the code
said so — the comment above the subtraction claimed the invariant the reading could not
support — and S-39, which made the booking atomic, is the step that made the booking late.
Two correct pieces, one wrong sentence between them.

**(b) The number was already there and already durable.** S-62 put the brain's running total
on stderr because a killed process reports nothing; S-64 read it back out of the log because
the supervisor that would have booked it was gone. Both of those were about death. The same
record answers a question about a job that is perfectly alive, and no new writer, column or
migration was needed to ask it — only a second reader. A step that needs a durable figure
should look for one before adding one.

**(c) When two reads cannot be one, the order is the design.** `spend_on` and
`live_job_logs` are two statements, the callers are two processes, and a job closing between
them lands in both or in neither. There is no version of this that is exact. In the air
first makes the error a cap that came out too small; the ledger first makes it a cap that
was exceeded. Only one of those is a Must-never, so the order is not a detail and it is
written down where the reads are.

**(d) A test that spends nothing should not start a process.** The first cut put all seven
guards through `sync::daily` and a shell brain, because the fixture made that easy. Four of
them were about which rows the query picks, and the daily run turned four different answers
into the same subtraction while adding four interpreters to a suite that already runs a
hundred servers in parallel. Asking the function directly made those four sharper and the
file run in a fifth of the time.

**Not done:**

- **Two runs that start in the same instant still get two caps.** Each reads the other's
  row before that row has a `SPENT` line on it. The window is the time between a job being
  created and its first wave being announced, which is one model call — seconds, not
  milliseconds. This step closes the overlap that lasts for minutes and leaves the one that
  lasts for one call.
- **The order of the two reads is a claim in a comment.** Nothing tests it, because the
  window is between two SQLite statements in two different processes and a test that
  reproduced it would be a test of the scheduler.
- **`spent_so_far` reads a log that `LOG_BYTES` truncates.** S-64 named this and S-65 made
  it legible; here it means a run loud enough to fill 64 KiB has its in-flight figure read
  as of the moment its log filled. The cap under-subtracts by whatever came after, which is
  the same direction as the defect this step fixes and a much smaller amount of it.
- **A labelling run is not capped and this step does not cap it.** It spends against the
  day — `spend_on` sums the whole table — but it is governed by a shown cost and an explicit
  go, and an analyst clicking a $3 run after the day's cap is gone still gets it.
- **The figure is not shown to anybody.** The operator sees it only in the refusal, and only
  when it is what stopped the run. The wizard shows the ledger.
- **`left` is still computed once per run.** The brain is handed a budget and tracks its own
  spending against it; nothing re-reads the day while a run is going, which is what makes
  the instant-overlap window above matter at all.
- Unchanged: nothing prunes `jobs` by row count, `schedule.log` never rotates, no process
  but a booting server runs the sweep, and a job row whose `input` is not JSON keeps no org.


### S-67 — A slow start is not a verdict [Rust] ☑ (PR #68, a2d1ab1)

**PR:** one. **Depends on:** S-61, which put a clock on a brain that has stopped talking;
S-62, S-63 and S-64, whose tests drive that clock; and the bug logged out of S-66, which is
this. Nothing in the engine changes.

**Today:** nine tests in `engine/tests/jobs.rs` need the watchdog to fire, so they wind the
silence limit down to six seconds (`A_SHORT_SILENCE`), and all nine start a labelling job
and wait for it to park on its price before the interval they are about begins. The engine's
clock starts when the child is spawned — `Deadline::new(jobs.limit)`, `engine/src/jobs.rs` —
and is stopped only once the job parks, so the whole of that setup runs on the budget the
test set for something else.

Measured at the engine, instrumented on the branch and taken out again: the return of
`Command::spawn`, and the first call to `Deadline::heard`, which is the child's first line
off either pipe. Whole-suite `cargo test -q`, five runs on this machine:

| | |
|---|---|
| `Command::spawn` returns in | p50 0 ms, p90 1 ms, max 24 ms |
| the child's first word, per run | p50 2.2 / 2.3 / 2.4 / 2.8 / 4.0 s |
| the same, p90 | 2.5 s … 6.0 s |
| the same, worst seen | 6.8 s |
| the budget these nine tests set | **6 s** |

The wait is not the engine's: starting the process costs nothing measurable, and what takes
seconds is the shell's own start under a suite running the rest of itself beside it. The
margin between a healthy child's first word and the deadline is routinely under a second,
and one of these runs spent it:

```
job 1 never reached waiting in 34.07s; it is at {"created_at":"2026-09-17T06:34:23.850Z",
"finished_at":"2026-09-17T06:34:29.873Z","status":"failed","cost_usd":0.0,"log":
"the brain said nothing for 6s and was stopped; it reported nothing on the way either,
so nothing could be booked for it\n", ...}
```

Six seconds and two milliseconds from row to kill, an empty log, and no quote on it. Nothing
about the product is wrong in that row: the engine was asked to give up on a child that had
said nothing for six seconds and it gave up on a child that had said nothing for six
seconds. What is wrong is that the test called it an answer. Measured over eleven whole-suite
runs while shipping S-66, four failed this way, two to four tests each, never the same set
twice, every one of them passing alone; CI has not hit it.

**It is not the fake brain's preamble and it is not the number of tests.** The preamble's
`$(dirname "$0")` is a second process per brain; taking it out moves nothing — p50 4.7 s on
a run whose neighbours measured 2.2 s and 2.8 s, which is inside the variance between runs.
The cost is starting a shell at all. Trimming the file would buy headroom in proportion to
what was trimmed and would leave the same test measuring the same machine.

**Change:** setup the machine starved is thrown away and started again, and nothing else is.

1. **`parked` reads the row instead of panicking on it.** Three outcomes: the job reaches
   `waiting` and its id is the answer; the job ends without ever quoting, which is not an
   answer and is tried again; the job ends any other way, which is the verdict the test came
   for and is reported with the whole row, as today.

2. **What counts as a starved start is narrow.** Three things at once: the row is over, the
   engine's own reason is the silence clock, and there is no `ESTIMATE` line in its log. A
   job that quoted and *then* went quiet ran out of the same clock and is exactly what six
   of these tests came for.

3. **Three tries and then the panic.** A regression that kills every child before it quotes
   still fails the suite, three times slower. A machine that starves one start in ten is not
   asked for a verdict it cannot give.

**Must not:** retry an assertion, or anything but the setup of a job that never got as far
as its price. Retry a job that quoted. Change the engine's clocks, add a seam to the engine
for a test's benefit, or make `ESTIMATE` public so a test can name it. Loosen a single
assertion about the silence note or about what a killed child is booked at. Leave a starved
attempt where a later assertion can count it. Touch the brain, the UI, or any product file.
Send anything but GET to a provider. Call a model without a shown cost and an explicit go.
Return a key to the browser, print one to a log, or write one to the DB in clear. Render a
missing value as 0.

**Verify:** `cargo test -q` green and `cargo clippy --all-targets -- -D warnings` clean; `uv
run pytest -q`, `pnpm test` and `pnpm build` untouched and green; guard 1 red if a labelling
job whose first child was starved is reported as a failure rather than started again; guard
2 red if a job that quoted before it went quiet is read as a starved start; guard 3 red if
an ending that is not the silence clock's is read as one; CI 4/4.

**Files (as built):** `engine/tests/jobs.rs` (+133 −5: `label` starts the job, `never_started`
reads the row, `park_or_die` polls it, `parked` is the loop over the three, and
`SLOW_TO_START` plus two tests), `docs/spec.md`, `docs/backlog/bugs.md`. No product file, no
migration, no dependency, and nothing in the engine, the brain or the UI.

**Breaks:**

| break | red | proves |
|---|---|---|
| 1 · `STARTUP_TRIES` is 1 | 1 | a starved start is started again, not reported |
| 2 · the quote clause goes | 1 | a run that had spent money is never retried |
| 3 · the silence-note clause goes | 1 | an ending that is not this clock's is a verdict |

One each, and that is the whole of what this step claims. Break 1 reddens the test with the
deliberately starved brain; breaks 2 and 3 redden the one that asks `never_started` about
three rows and no processes at all. Four whole-suite runs on the branch were clean, as were
the two before the change went in — a rate this bug does not show up in reliably, which is
why the guard is a brain that starves its first start on purpose rather than a run count.

**Learned:**

**(a) A test that borrows a product clock inherits the machine.** Six seconds was never a
claim about the engine: it is the smallest number that makes the watchdog fire inside a test,
and its own comment says it was raised from three because three "was not always enough for a
shell to reach its first line". The engine's clock starts when the child is spawned, so that
number had to cover an interval the test was not measuring. Measured, the two halves are not
close: spawning costs under a millisecond and a shell's first line costs seconds.

**(b) The row already said which ending it was.** S-65 put the engine's own sentence in
`note` because the log copy is best-effort, and the brain's words stay in the log. That split
is what makes "the machine starved this start" a two-line reading rather than a guess: the
reason off the row, the missing quote out of the log. A step that has to tell two endings
apart should look for the step that already separated the two sources.

**(c) Retrying setup is not retrying a test.** What is thrown away is a job that never
quoted, which is the one outcome that contains no answer to anything asked here. The
predicate is two clauses, the count is three, every other ending is asserted on with the
whole row as before, and a regression that kills every child before it quotes still fails the
suite. A retry with no predicate would have hidden all three.

**(d) The cheap suspects were both wrong.** The fake brain's preamble forks a second process
per spawn and taking it out moved nothing measurable; trimming the file would have bought
headroom in proportion to what was trimmed and left the same test measuring the same machine.
What settled it was instrumenting the engine itself — the return of `Command::spawn` and the
first call to `Deadline::heard` — and reading the distribution rather than the failures.

**Not done:**

- **The budget is still shorter than the worst first word seen.** 6 s against 6.8 s. The
  retry covers that rather than the number, and nothing stops a later test from setting a
  shorter one: `A_SHORT_SILENCE` is a constant with a comment, not a floor with a guard.
- **The retry is invisible.** A run that starved a start and recovered looks exactly like one
  that did not — nothing counts them, so the suite cannot say the machine is getting slower.
  Whether any of the four clean runs on the branch exercised it at all is not observable.
- **Two of the nine tests set the short clock without needing it.** The children of
  `a_child_that_finishes_is_booked_at_its_own_last_line` and
  `a_failed_child_that_printed_no_result_is_booked_at_what_it_announced` exit on their own,
  so no watchdog is involved. Left alone: the retry covers them and the clock costs them
  nothing.
- **The engine's clock still starts at spawn.** A brain whose cold start ran past `RUN_LIMIT`
  would be killed the same way and booked as having said nothing. Ten minutes against a
  Python interpreter and a BAML import, so it is not reachable — and nothing in the engine
  says it is the same interval, because to this step's mind it is.
- **A job starved three times running still fails.** Correctly; a machine that slow has
  worse problems than this file.
- Unchanged: nothing prunes `jobs` by row count, `schedule.log` never rotates, and every
  residue from S-66 — two runs starting in the same instant still get two caps, the order of
  the cap's two reads is a claim in a comment, `spent_so_far` still reads a log `LOG_BYTES`
  truncates.

### S-68 — An invented quote is not evidence ☑ (PR #69, 11595fb)

**PR:** one. **Depends on:** S-23, which labels calls and writes what the model quoted;
S-24, which reads those quotes to write a rule. **Research:** none.

**Files:** `brain/src/graphify_brain/label.py`, `brain/tests/test_label.py`,
`docs/backlog/bugs.md`, `docs/spec.md`. No engine file, no UI file, no migration, no
dependency, and nothing in `brain/baml_src/`.

**Today:** `brain/baml_src/label.baml` tells the model "Never quote a line that is not in
the transcript you were given." Nothing enforces it. `brain/src/graphify_brain/synth.py`
checks that `evidence` is a `str` and stops there, and `label.py` writes it straight to
`pattern_labels`. A quote the model invented reaches three places that each treat it as
what a person said: the row in `pattern_labels`, the call drawer
(`engine/src/queries.rs` selects `l.evidence` into `CallRow`), and — the expensive one —
`SynthesizeRule`, whose prompt tells it to "work from the evidence, not from the
criterion" and that the quotes are "what people actually said". An invented quote can
therefore shape a rule that then runs unattended on every call forever. No test covers it.

**Change:** the quote is checked against the transcript it claims to come from, at the one
seam that has both.

1. **The seam is `_attach`.** It already holds the batch's `Call` objects, each carrying
   the `transcript` that was sent, and the model's `Label` objects, each carrying its
   `evidence`. Every path reaches it: the wizard's `label_calls`, `daily.py`'s
   `labelling.label_calls`, and `_write`'s insert into `pattern_labels` all run downstream
   of it. Checking anywhere else would be checking one path.

2. **What counts as found.** The evidence is a quote from that call when, with runs of
   whitespace collapsed to one space and both sides casefolded, it appears in that call's
   transcript. Not exact-substring: a model that normalises a double space or a capital in
   an otherwise honest quote is not inventing anything, and rejecting it would teach the
   check to cry wolf. Not fuzzy either — a substring match on the normalised text is the
   whole rule, so a line the transcript does not contain cannot pass it.

3. **The prompt's own no-quote sentence passes.** `label.baml` instructs the model to
   write "nothing in this call is about it" for a call that does not match and has no near
   miss. That is not a quote and must not be reported as an invention. The exact sentence
   is a constant in `label.py`, and a test reads `label.baml` and fails if the two ever
   drift apart — the same pin `FIXED_PROMPT_CHARS` already has.

4. **A quote that is not there is replaced, not dropped.** The label keeps its `match`:
   the judgement was paid for and the transcript was read, and throwing it away would cost
   money to buy nothing. What is thrown away is the sentence that was not said. In its
   place goes one fixed line that says so, so that `SynthesizeRule` and the call drawer are
   told the truth rather than a quote, and no downstream reader has to know about this
   check to be safe from it.

5. **The count goes to stderr.** One line per run when any were replaced, naming how many
   of how many. A model inventing quotes is a thing the analyst paying for it should be
   able to see in the job log, and a silent repair is how this bug lived this long. It is a
   plain line: nothing parses it, and neither the `PROGRESS`/`SPENT` lines the engine reads
   nor the cap sentence S-28 searches for changes.

**Acceptance:** WHEN a label's evidence does not appear in the transcript of the call it is
about THEN graphify SHALL store the label's match with a fixed line in place of the quote,
SHALL write no invented quote to `pattern_labels`, and SHALL say in the job's log how many
quotes were replaced.

**Verify:** `uv run pytest -q` green; `cargo test -q` and `cargo clippy --all-targets -- -D
warnings` untouched and green; `pnpm test` and `pnpm build` untouched and green; guard 1 red
if an evidence string absent from the transcript is stored verbatim; guard 2 red if a
genuine quote is replaced because its whitespace or case differs; guard 3 red if the
prompt's own no-quote sentence is reported as an invention; guard 4 red if a replaced quote
takes its label's `match` down with it; CI 4/4.

**Must not:** change `match`, drop a label, or refuse a batch — the money is already spent
and the judgement is not what is in doubt. Reach a provider to re-ask. Edit
`brain/baml_src/` — the prompt already says the right thing and the defect is that nothing
holds it to it. Add a column, a migration, or a field to `label`'s output. Touch
`synth.py`'s own checking: labels handed to `synthesize` come from `label`, so fixing the
source fixes them, and a hand-fed request is a separate step if it is ever wanted. Touch the
engine or the UI. Send anything but GET to a provider. Call a model without a shown cost and
an explicit go. Download or store audio. Return a key to the browser, print one to a log, or
write one to the DB in clear. Render a missing value as 0.

**Files (as built):** `brain/src/graphify_brain/label.py` (+52 −1: `NO_QUOTE`,
`NOT_IN_TRANSCRIPT`, `_flat`, `_quoted`, three lines inside `_attach`, and the count on
stderr), `brain/tests/test_label.py` (+112 −11: `QUOTES`, `stored`, seven tests, and three
existing fixtures moved off placeholder evidence), `docs/backlog/bugs.md`, `docs/spec.md`.
No engine file, no UI file, no migration, no dependency, nothing in `brain/baml_src/`.

**Breaks:**

| break | red | proves |
|---|---|---|
| 1 · the check goes entirely | 2 | an invented quote is stored verbatim |
| 2 · exact substring, no flattening | 1 | a genuine quote survives its own spacing and case |
| 3 · the `NO_QUOTE` escape goes | 1 | the prompt's own sentence is not called an invention |
| 4 · replace becomes `continue` | 6 | a bad quote does not take its label down with it |
| 5 · the pinned sentence drifts | 1 | a reworded prompt cannot silently break the escape |

Break 4 reddens six rather than one, and the five extra are the finding: dropping the label
also breaks `test_every_call_asked_about_is_in_exactly_one_list`, the invariant that every
call asked about lands in exactly one of the four output lists. A dropped label is a call in
none of them, so the cheap-looking repair was never available.

**Verified:** `uv run pytest -q` 262 passed, up from 255 — seven new, three fixtures moved.
`cargo test -q` 361 passed and `cargo clippy --all-targets -- -D warnings` clean, both
untouched. `pnpm test` 59 passed and `pnpm build` clean, both untouched. CI 4/4.

**Learned:**

**(a) A prompt is not a guard, and this one said so out loud.** `label.baml` has carried
*"Never quote a line that is not in the transcript you were given"* since S-23, and the
sentence reads like a rule the system holds. It was a request. The gap is worth naming
because the same file carries four more instructions in the same voice — the dash is not a
zero, a maybe is `match: false`, quote the closest line, never invent an `n` — and exactly
one of those, the invented `n`, has code behind it (`_attach`'s `pop`). An instruction with
no enforcement beside one with enforcement, in the same paragraph, is how this hid.

**(b) The seam was the place that already held both halves.** `_attach` exists to put a
model's `n` back on the call it was about, so it is the one function in the module holding a
`Call` and the `Label` that answered for it at the same time. Nothing had to be plumbed: the
transcript was already there. When a check needs two things that live apart, the place to
look first is whatever function already joined them for some other reason.

**(c) Replacing beat dropping, and the test suite said why.** Dropping an unverifiable
quote looks tidier and is one line shorter. It reddened six tests, five of them about
something else — the four output lists are an invariant S-23 built the result shape around,
and a label that vanishes is a call in none of them. Keeping the judgement and throwing away
only the sentence is also the honest reading: the money bought a verdict on a transcript
that was really read.

**(d) An escape hatch needs a pin or it becomes the hole.** `NO_QUOTE` has to pass, because
the prompt asks for exactly it. That makes the check's correctness depend on two files
agreeing on a sentence. Unpinned, a later prompt edit would have turned every non-match's
evidence into a replacement notice and nothing would have failed. The pin is four lines and
copies what `FIXED_PROMPT_CHARS` already does to the same prompt for the same reason.

**(e) Placeholder fixtures hid the behaviour they stood in for.** Three tests used
`"the second one"`, `"first answer"` and `f"line {i}"` as evidence — strings chosen to be
distinguishable, never to be realistic. They passed for two years against a transcript none
of them appeared in. Moving them onto real lines cost six edits and means those tests now
fail if attachment breaks rather than if this check does.

**Not done:**

- **`synth.py` still only checks that `evidence` is a `str`.** Labels handed to `synthesize`
  come from `label`, so the source is fixed; a request hand-fed to the brain is not, and
  nothing stops one.
- **The no-quote sentence with `match: true` gets through.** The escape is on the sentence
  and not on the verdict. It is a different model error and a smaller one — the label says
  match and offers nothing to read, which the drawer shows plainly.
- **Empty evidence passes**, because an empty string is a substring of every transcript. It
  is useless rather than invented, and nothing downstream reads it as a quote.
- **The count is lost when a batch raises.** The line prints after the waves; a run that
  re-raises never reaches it. The traceback is the story on that path.
- **Nothing counts inventions across runs.** A model that starts inventing quotes shows up
  one job log at a time, and no screen adds them up.
- **Whitespace and case are the only normalisation.** A model that paraphrases, trims a
  word, or fixes the transcript's own typo is called an inventor. That is the intended
  direction — the prompt asks for a quote — but it is a judgement, not a measurement, and
  nothing has measured how often an honest model trips it.
- Unchanged: every residue listed under S-67.

### S-69 — The question and the numbers it earned cannot drift apart ☑ (PR #70, bbc10e6)

**PR:** one. **Depends on:** nothing. No Rust, no key, no amendment — `docs/prd-jev.md` §9
lists S-69 among the three steps worth doing whatever happens to A-1. **Research:** none.
The measurement this step fixes in place was run on 2026-09-21 and is written up in
`docs/prd-jev.md` §4.

**Files:** `docs/jev/wants_human.question.json`, `docs/jev/wants_human.question.first-draft.json`,
`docs/jev/wants_human.thresholds.json`, `brain/tests/test_jev_artifacts.py`, `docs/jev/cases.jsonl`,
`docs/prd-jev.md`, `docs/spec.md`. Deleted: docs/jev/q1.json, docs/jev/q2.json,
docs/jev/thresholds2.json, docs/jev/costs.json. No engine file, no UI file, no migration,
no dependency, and nothing in this step makes a network call.

**Today:** `docs/jev/` holds the working papers of one afternoon's calibration, committed so
they would survive: q1.json and q2.json (a first-draft question and the rewrite that
replaced it), thresholds2.json (what `calibrate.py` fitted), costs.json (two numbers
already repeated inside thresholds2.json), `cases.jsonl` and the `build_cases.py` that
writes it. Nothing reads any of them and no test opens any of them. The names say which
attempt they were, not what they are. Three things follow from that.

First, **the numbers and the wording that earned them are only joined by a sentence in a
PRD.** `docs/prd-jev.md` §4 reports eval TPR 0.89 / TNR 1.00 for "the rewritten question".
Change one word of q2.json and that table is silently wrong; nothing anywhere would say so.
The whole method the numbers came from rests on the question text being the thing under test,
so a threshold that has come unstuck from its question is worse than no threshold.

Second, **the file disagrees with the PRD about what the threshold is.** thresholds2.json
carries `"threshold": 0.5` and a band whose `low` and `high` are both `0.52`; §7's table
prints "threshold 0.52". Those are two different fitted numbers — `calibrate.py` fits a cut
and, separately, a confident-band edge — and the table quotes the wrong one.

Third, **the bar lives only in prose.** §4 says the bar was written before any case was
scored (eval TPR ≥ 0.90 at TNR ≥ 0.85) and says plainly that eval TPR 0.89 misses it. That
admission is the most perishable sentence in the PRD: it sits three paragraphs from the
table and nothing recomputes it.

**Change:** the artifacts become a named, self-checking set, and the numbers are pinned to
the exact wording that produced them.

1. **Names that say what a file is.** q2.json → `wants_human.question.json` — the question
   in force. q1.json → `wants_human.question.first-draft.json` — kept, because §4's rewrite
   table reports a per-case delta between the two and nobody can reproduce that without
   both. thresholds2.json → `wants_human.thresholds.json`. costs.json is deleted: its
   `{"fn": 2, "fp": 1}` is already inside the thresholds file and a second copy is a second
   thing to get wrong.

2. **The thresholds file records what a person decided, not only what the fitter emitted.**
   Four additions, all of them facts already written down in `docs/prd-jev.md` and none of
   them new measurements:
   - `question_sha256` — the SHA-256 of the question file, canonicalised (parsed, keys
     sorted, no insignificant whitespace) so reformatting is free and rewording is not.
   - `bar` — the two numbers written before the run, and `met: false`, its verdict.
   - `cases` — the file, its 44, its 20 positive and 24 negative, and `synthetic: true`.
   - `split` — how the split is taken (SHA-256 of the case id), the fraction, and the
     resulting 25 / 19.

3. **A test opens all of it.** `brain/tests/test_jev_artifacts.py`, in the brain's suite
   because pytest is already there, `test_label.py` already reads a file outside its own
   directory for the same kind of pin, and the brain is where Jev lands if A-1 is rejected.
   It needs no network and no key: every assertion is arithmetic over files in the repo.

4. **The pin is the point.** The test canonicalises the question file, hashes it, and
   compares it with `question_sha256`. Edit the wording and every number in the thresholds
   file is flagged as belonging to a question that no longer exists. The remedy is to
   re-measure and write the new hash, which is the correct amount of work.

5. **The bar is recomputed, not trusted.** The test derives TPR and TNR from the stored
   `tp`/`fp`/`fn`/`tn`, checks them against the stored rates, then derives `met` from the
   bar and checks it against the stored `met`. Editing eval counts to flatter the result,
   or flipping `met` to true on its own, turns the suite red. The recorded answer today is
   that the bar was missed, and it stays missed.

6. **The hard negatives are named and held.** §7 requires that a shipped set keep the
   shapes that break a naive question: agent-offered, caller-accepted, past tense, third
   party, callback, transferred-but-never-asked, and injections. The test finds each by its
   `note` and fails if one is dropped. It holds the two injection cases that exist; §7's
   eventual requirement of four shapes belongs to the 200-case build, not to this set.

7. **The PRD is corrected where it is wrong**: §7's threshold reads 0.5 with the 0.52 band
   named as the band it is, §6 stops calling the wording a scratchpad file it no longer is,
   and the paths are the new ones.

**Acceptance:** WHEN the wording in `docs/jev/wants_human.question.json` is changed, or any
count in `docs/jev/wants_human.thresholds.json` is edited away from what its rates and its
bar imply, THEN `uv run pytest -q` SHALL fail and name the file.

**Verify:** `cd brain && uv run pytest -q` — was 262 passing, and the new tests are added to
that. Nothing else in the repo is touched, so `cargo test -q`, `cargo clippy --all-targets
-- -D warnings`, `pnpm test` and `pnpm build` are run once to show 361 / clean / 59 / clean,
unchanged.

**Must not:** re-measure anything, call a provider, or need a key — this step runs entirely
on files in the repo. Change a case, a label, a question's wording, or any fitted number:
the step's whole claim is that those are now pinned, and a step that edits what it pins
proves nothing. Delete `build_cases.py` or `cases.jsonl`. Touch the engine, the UI, or
`brain/src/`. Add a dependency. Quote any number from this set outside the repo: eval n is
19, the cases are synthetic and self-authored, and §4 already says so. Plus every
Must-never in this spec's header: GET only to a data provider; no model call without a shown
cost and an explicit go; no audio; no key to the browser, a log, or the DB in clear; a
missing value is "—" and never 0; no provider vocabulary outside `vapi.rs`, `extract.rs` and
`ended_reason.rs`.

**Files (as built):** `docs/jev/wants_human.question.json` and
`docs/jev/wants_human.question.first-draft.json` (renamed from q2.json and q1.json, content
untouched), `docs/jev/wants_human.thresholds.json` (renamed from thresholds2.json, four
fields added), `brain/tests/test_jev_artifacts.py` (new, 16 tests), `docs/prd-jev.md` (§6
and §7), `docs/spec.md`. Deleted: docs/jev/costs.json. `docs/jev/cases.jsonl` and
`docs/jev/build_cases.py` are read but not edited.

**Breaks:**

| # | break | red | proves |
|---|---|---|---|
| 1 | one word of the question reworded | 1 | the numbers are pinned to the wording |
| 2 | `met` flipped to `true` | 1 | the bar is recomputed, not believed |
| 3 | eval `tp` 8 → 9 | 2 | a flattering count has to be wrong twice over |
| 4 | the fake-delimiter injection case deleted | 3 | the set cannot shrink under its own numbers |
| 5 | `tools_run` written as `0` instead of `"—"` | 1 | a missing value is not zero |
| 6 | the callback hard negative deleted | 3 | a named shape cannot be dropped |

**Verified:** `uv run pytest -q` 278 passed, from 262. `cargo test -q` 361 passed over 20
suites and `cargo clippy --all-targets -- -D warnings` clean, both untouched. `pnpm test` 59
passed, untouched. `uv run ruff check` clean on the new file. CI 4/4 on PR #70.

**Learned:**

**(a) A number and the text that produced it are one object.** Splitting them across two
files joined only by a sentence in a PRD is how a measurement quietly becomes a claim: the
sentence survives an edit to either side. Forty characters of SHA-256 do the job the prose
was failing at, and the failure mode it leaves — the hash is stale and everything reads as
broken — is the loud one.

**(b) A test can be weaker than its own name, and only a break says so.** Break 5 wrote
`0` into a field whose absent value is `"—"`, and
`test_a_case_never_says_a_missing_value_is_zero` passed, because it refused `null` and
nothing else. The name had been written first and the assertion never caught up. Six breaks
found one test doing less than it said; that ratio is the argument for the practice.

**(c) A named-shape check is a floor, not a census.** Break 4 deleted an injection case and
the test that exists to hold injections stayed green, because the *other* injection case
still carried the word it greps for. The counts caught it instead. A test that looks for a
word finds a word.

**(d) Correcting one number in a write-up surfaced two fits sharing one name.**
`calibrate.py` fits a cut (`fit_threshold`, 0.50 here) and, separately, the edges of a
confident band (`fit_band`, 0.52/0.52). §7 printed the band edge under the heading
"threshold". Both numbers are right; the label was wrong, and nothing but a person reading
the script could have told.

**(e) A generated file that a person also edits needs the test to defend the edits.**
`bar`, `cases`, `split` and `question_sha256` are not in `calibrate.py`'s output, so
re-running it drops them. That is not an argument against putting them there — it is an
argument for the test failing when they vanish, because a regenerated threshold needs its
bar re-judged anyway. The guard turns a silent loss into the right amount of work.

**Not done:**

- **Nothing reads these files at run time.** No loader, no schema type, no caller. That
  arrives with the `DecisionModel` seam (S-71); a reader written now would be a guess about
  its caller.
- **The pin covers the question, not the cases.** Reword a transcript inside `cases.jsonl`
  and no hash moves — the counts and the split catch a deleted or renamed case, not an
  edited one. A second hash over the case file would close it, at the cost of two files
  (`build_cases.py` and its output) that must then agree.
- **The first draft is held only by its shape.** `wants_human.question.first-draft.json`
  parses and is checked for one-judgement structure, and that is all. §4's per-case deltas
  against it remain prose.
- **Two injection shapes, not four.** `docs/prd-jev.md` §7 requires four before a threshold
  ships. That belongs to the 200-case build read back out of `pattern_labels` (S-76).
- **The band is empty.** `low` and `high` are both 0.52, so there is no unsure middle to
  route to a fallback — on 25 train cases as likely to mean a small clean set as a real
  separation. Recorded, not acted on.
- **The bar is recomputed but nothing acts on it.** `met: false` sits in a file; no build
  step refuses to ship a question that missed its bar, because nothing ships one yet.
- Unchanged: every residue listed under S-68.

---

### S-70 — The incumbent answers the same 44 cases ☐ (blocked)

**PR:** one. **Depends on:** S-69. **Research:** none.

**Blocked on Abhishek.** The step is one script run and one table, and it cannot start: it
needs an Anthropic key out of the encrypted store to call the model graphify already uses,
and a shown cost with an explicit go before the call (Must-never #2). Roughly 44 calls over
the synthetic transcripts in `docs/jev/cases.jsonl`, so cents, not dollars — the number goes
in the PR before the run, not after it.

**Today:** `docs/prd-jev.md` §4 reports what Jev scored on 19 held-out cases and compares it
with nothing. "Cheaper than an LLM" is a price claim with no accuracy claim beside it, so
the trade it implies cannot be judged.

**Change:** run the current labelling model on the same cases, same split, same labels;
write the side-by-side into §4 with n, the split, and which cases each got wrong. No
threshold moves, no question is rewritten, nothing ships behind it.

**Must not:** send a real transcript anywhere (§12 Q1 is open — the cases are synthetic and
stay synthetic), call anything without the cost shown and an explicit go, or write a key
into the repo.

---

### S-71 — A decision has a seam before it has a provider [Rust] ☑ (PR #71, 99bc686)

**PR:** one. **Depends on:** nothing. **Research:** none.

**Files:** `engine/src/decide.rs` (new), `engine/src/lib.rs`, `engine/tests/decide.rs` (new).

**Today:** the engine has exactly one way to get a judgement about text — spawn the Python
brain and let BAML call Anthropic (`engine/src/jobs.rs`). There is no type in the engine for
"a question with a closed answer set", no type for "an answer with a probability attached",
and nothing a second decision provider could be plugged into. `docs/prd-jev.md` §8 describes
that seam; it does not exist. Adding a provider today would therefore mean inventing the
vocabulary and the HTTP call in the same PR, in whichever file happened to need it, with
`engine/tests/outbound.rs` going red for the POST in the middle of it — three arguments at
once, and no way to review any of them alone.

**Change:**

1. **One new module, `engine/src/decide.rs`,** owning the whole vocabulary: `Question`,
   `Questions`, `Answer`, `Decisions`, `DecisionModel`, `Fake`. Registered in
   `engine/src/lib.rs`. Nothing else in the tree changes.

2. **Three question kinds, all closed.** `Noul` (true/false, answered with a probability),
   `Choice` (one of a named set), `Score` (one of an ordered set of levels). No free text:
   a seam that can return prose is not a decision seam, and writing stays with the brain.

3. **An invalid question set cannot be asked, because it cannot be built.**
   `Questions::new` is the only constructor and returns an error for: an empty set (§8's
   "refuses an empty question set"), a blank name or blank instructions, a duplicate name,
   a `Choice` with fewer than two or more than 255 options, a `Score` with fewer than two
   or more than ten levels. An adapter written later inherits every one of those refusals
   without repeating them.

4. **An answer that does not match the question cannot be returned, for the same reason.**
   `Decisions::checked(model, answers, &questions)` is the only constructor and returns an
   error for: a missing answer, an answer to a question nobody asked, an answer of the wrong
   kind, a probability outside 0.0..=1.0, a choice that is not one of that question's
   options, a score outside that question's levels, and a blank model string. A provider
   that starts returning something new becomes a visible failure rather than a silent one.

5. **A missing answer is an error, never a value.** Not 0.0, not false, not the first
   option. This is Must-never #5 at the seam, where the temptation is strongest, because a
   provider that answers four questions out of five is otherwise so easy to paper over.

6. **The model that answered is carried with the answers.** `Decisions.model` is required
   and non-blank, so drift in a pinned version is visible at the boundary rather than at the
   next recalibration.

7. **The trait is made `dyn`-compatible by hand**, returning
   `Pin<Box<dyn Future<Output = Result<Decisions>> + Send + '_>>`, because `async fn` in a
   trait is still not `dyn`-compatible on this toolchain (rustc 1.98.0; checked here, error
   E0038 "because method `decide` is `async`"). This buys runtime selection between
   providers without adding `async-trait` or any other dependency.

8. **`Fake` is the only implementation this step ships.** Answers come from a table the test
   programmes, every state it is asked about is recorded so a test can assert what was sent,
   and a question it has no answer for is an error rather than a guess. No network, no key,
   no clock, no file.

9. **The seam ships dark, and that is machine-checked.** Nothing under `engine/src` outside
   `decide.rs` names `DecisionModel`; a test walks the tree and holds it. The step that
   wires the first caller deletes that test on purpose, which is the point of it.

10. **No amendment is needed or pre-empted.** `decide.rs` names no HTTP client, so
    `engine/tests/outbound.rs` passes unchanged and is not edited. A-1 belongs to S-72.

**Acceptance:** WHEN a caller builds a question set and asks a `DecisionModel` for answers,
THEN the engine SHALL refuse to build an empty question set, SHALL refuse any set of answers
that does not match the questions that were asked, and SHALL never substitute 0, false, or a
first option for an answer that is absent; AND `cargo test -q` SHALL pass with
`engine/tests/outbound.rs` unedited.

**Verify:** `cd engine && cargo test -q` — was 361 passing over 20 suites; the new suite adds
to that. `cargo clippy --all-targets -- -D warnings` clean. Nothing outside the engine is
touched, so `cd brain && uv run pytest -q` (278) and `cd ui && pnpm test` (59) are run once
to show them unchanged.

**Must not:** make a request, name an HTTP client, add a dependency, read or accept a key, or
open a file. Edit `engine/tests/outbound.rs`, `engine/src/vapi.rs`, `brain/` or `ui/`. Wire
the seam into `sync`, `jobs`, `rules`, the server or the CLI — a seam with a caller is S-73
and after, and a caller written now would be a guess about a provider that does not exist
yet. Name a provider: no vendor's name, vocabulary or JSON shape in `decide.rs` (D-13 — the
file describes decisions, and a vendor's shape belongs in that vendor's own file). Write a
default for an absent answer. Plus every Must-never in this spec's header: GET only to a data
provider; no model call without a shown cost and an explicit go; no audio; no key to the
browser, a log, or the DB in clear; a missing value is "—" and never 0; no provider
vocabulary outside `vapi.rs`, `extract.rs` and `ended_reason.rs`.

---


**Files (as built):** `engine/src/decide.rs` (new, 378 lines), `engine/src/lib.rs` (one
`pub mod` line), `engine/tests/decide.rs` (new, 20 tests). Nothing else. `engine/Cargo.toml`
and `engine/tests/outbound.rs` are both unedited, which is the step's own claim about itself.

**Breaks:**

| # | break | red | proves |
|---|---|---|---|
| 1 | the empty-set refusal removed | 1 | §8's named refusal is real |
| 2 | the unanswered-question sweep removed | 1 | a partial answer is not a result |
| 3 | the probability range check removed | 1 | 1.01 and NaN are not probabilities |
| 4 | a kind mismatch accepted | 2 | a score is not an answer to a true/false question |
| 5 | the fake returns 0.0 for anything it has no answer for | 1 (after tightening) | missing is not zero |
| 6 | the duplicate-name refusal removed | 1 | one name, one question |
| 7 | a caller added to `engine/src/sync.rs` | 1 | the seam is dark, and the guard reads the tree |

**Verified:** `cargo test -q` 381 passed over 21 suites, from 361 over 20.
`cargo clippy --all-targets -- -D warnings` clean. `uv run pytest -q` 278 and `pnpm test` 59,
both untouched. No line over 100 characters. CI 4/4 on PR #71.

**Learned:**

**(a) A vendor's word walked into the seam on the first draft.** The true/false kind was
called `Noul`, which is not English — it is one provider's invented name for "boolean with a
probability", and it arrived because the question files in `docs/jev/` use it and it was the
word in hand. D-13 says exactly this must not happen, the step's own Must-not repeated it,
and it happened anyway, in the file whose entire purpose is to be provider-free. What caught
it was the self-review pass reading the diff as a stranger, not any test — which is the
argument for that pass. `Binary` now, and the translation is the adapter's job.

**(b) Two fallible constructors do the work an adapter would otherwise have to remember.**
`Questions::new` and `Decisions::checked` are the only ways to build either type, so an
invalid question set cannot be asked and an answer that does not match cannot be returned —
by a real provider, by the fake, or by anything written later. The alternative is a `validate`
each adapter calls, which is a rule each adapter can forget. Making the invalid state
unconstructible costs about thirty lines here and nothing afterwards.

**(c) A break can go red for the wrong reason, and that is indistinguishable from working.**
Break 5 removed the fake's refusal and returned `0.0` for anything it had no answer for; a
test failed, and the break looked proved. It was not: the unanswered question in that test
was a `Choice`, so the substitute died on the kind check. A probe with a single true/false
question showed `Some(Binary(0.0))` coming back clean through `Decisions::checked`, because
0.0 *is* a valid probability. **Watching a test go red is not enough; the reason has to be
the one the break was about.** That is one level deeper than S-69's lesson, which was only
that a test can be weaker than its name.

**(d) A dark seam is better held by a test than by a flag.** "Flag off" could have been a
boolean nobody reads. Instead `the_seam_has_no_caller_yet` walks `engine/src` and fails if
any file outside `decide.rs` names the trait. Wiring the first caller therefore means
deleting a test that says in its own doc comment why it exists — a deliberate act with a
paper trail, rather than flipping a default.

**(e) `async fn` in a trait is still not `dyn`-compatible, and that is worth compiling
rather than remembering.** rustc 1.98.0, E0038, *"because method `decide` is `async`"*,
checked here in four lines. Spelling the return type as a pinned boxed future buys run-time
provider selection with no new dependency. A guess either way would have cost either a
dependency nobody needed or a trait that cannot do the one thing it exists for.

**Not done:**

- **No caller, by design.** The seam is dark; S-73 and after wire it, and delete
  `the_seam_has_no_caller_yet` when they do.
- **No provider and no amendment.** `decide.rs` names no HTTP client, so
  `engine/tests/outbound.rs` passes unedited. A-1 is S-72's argument and is still
  unapproved (memo O-08).
- **No retry, timeout, size cap, circuit breaker, ledger or cap.** Every one of those is a
  property of a provider that makes a request; there is no request here to give them to.
  `docs/prd-jev.md` §8 puts them in S-73, and none of them can be tested before then.
- **The seam carries no cost.** A real decision provider charges per call, and nothing in
  `Decisions` says what one cost. That belongs with the adapter that knows the price, beside
  the `spend` ledger — S-73 — and putting a field here now would be a guess at its shape.
- **`state` is a plain `&str`.** The caller assembles it, and nothing checks its size; a
  size cap is a provider's limit, not the seam's.
- **Nothing reads `docs/jev/wants_human.question.json` into a `Questions`.** The loader is
  still the first thing S-73 will want, and writing it now would be a guess about its caller
  — the same reason S-69 left it out.

---

### S-72 — Outbound splits into data connectors and decision connectors `[Rust]` ☑ (PR #72, e49f121)

**PR:** one. **Depends on:** S-71. **Research:** none.
**Amendment:** **A-1**, approved by Abhishek on 2026-09-21 (`docs/prd-jev.md` §8, §12 Q2).

**Files:** `engine/tests/outbound.rs`, and the first **Must never** in this file.

**Today:** the first Must-never is one rule over one kind of provider.
`engine/tests/outbound.rs` holds `CONNECTORS = ["vapi.rs"]`, and a file on that list may
name no request verb but `get`. That is exactly right for a provider that reads a client's
live Vapi org, and wrong for a provider that holds none of our data and owns nothing we
could damage: a decision call is a POST, so an engine-side decision client cannot exist
without this guard going red — correctly, because today the guard cannot tell the two
kinds apart. S-71 shipped the seam (`engine/src/decide.rs`) and deliberately stopped here.

The guard has a second, quieter problem that this step is the right moment to fix. Its
rules are written inline inside two `#[test]` functions that read the real tree, so
**nothing tests the rules themselves**. If `NOT_A_GET` were missing a verb, or the "is this
a connector" branch were inverted, every test in the file would still be green, because the
real tree happens to comply. Splitting the rule in two doubles that exposure: the branch
that says "a decision connector may POST" would, on an empty decision list, be a branch no
test has ever taken.

**Change:**

1. Rename `CONNECTORS` to `DATA_CONNECTORS`, contents unchanged (`["vapi.rs"]`). Its doc
   says what being on it costs: **GET only, forever, no exceptions** — this is what stops
   graphify ever mutating a customer's Vapi org, and it does not move.
2. Add `DECISION_CONNECTORS: [&str; 0] = []`. A decision provider holds no graphify data
   and owns nothing we could damage; it may POST, and it may still name no other verb.
   Empty until S-73 writes the adapter.
3. Add `DECISION_MAY: [&str; 1] = [".post("]` — the *only* subtraction from `NOT_A_GET` a
   decision connector gets. `Method::` stays refused, so there is one spelling of a POST in
   the tree and the text guard can always see it.
4. Lift the rules out of the two tree tests into data: `enum Role { Data, Decision,
   Ordinary }`, `fn role(file: &str) -> Role` (the list lookup), and
   `fn faults(role: Role, text: &str) -> Vec<String>` returning one sentence per rule
   broken, empty when the file is allowed. The rules are unchanged in meaning:
   - `Ordinary` naming any of `CLIENTS` → fault.
   - `Data` containing any of `NOT_A_GET` → fault.
   - `Decision` containing any of `NOT_A_GET` that is not in `DECISION_MAY` → fault.
   - `Data` or `Decision` naming none of `CLIENTS` → fault (a name on a list guarding
     nothing; take it off rather than leave it passing).
5. The two tree tests keep their jobs and call `faults(role(&file), &text)`.
6. **Synthetic tests**, each handing `faults` a made-up file body rather than the real
   tree, so every branch is taken by a test that can fail: a data connector that POSTs; a
   decision connector that POSTs (allowed) and the same body with a `.delete(` and with a
   `Method::POST` (both refused); an ordinary file naming `reqwest`; a connector of either
   role that names no client at all; and a body that breaks two rules returning two faults,
   not one.
7. Two tests on the lists themselves, because a mistake there is silent: the two lists
   **may not overlap** (a file on both would be a data connector that may POST), and
   `DECISION_CONNECTORS.len() <= 1` — A-1 grants POST to *one named file*, not to a
   category that can grow by one line.
8. Rewrite the first **Must never** in this file to A-1's wording, naming both lists, and
   saying that the split is machine-checked by that same file.

**Acceptance:**
WHEN `cargo test -q --test outbound` runs THEN the suite SHALL pass, and it SHALL contain a
test that fails if a data connector gains a `.post(`, a test that fails if a decision
connector gains any verb but `.post(`, and a test that fails if one file is named on both
lists.

**Verify:**

```
cd engine && cargo test -q --test outbound              # all green
cd engine && cargo test -q                              # 381+ passed, no suite red
cd engine && cargo clippy --all-targets -- -D warnings  # clean
git diff --stat main -- engine/src                      # empty: no engine source changed
```

**Must not:** touch `engine/src` at all — this step changes a guard and a spec line, not the
program. Add a decision connector (S-73 does that, and it does not exist yet). Relax
anything that applies to `vapi.rs`: a data connector is GET-only forever. Remove or weaken
the runtime half (`every_request_that_leaves_is_a_get`) — the wire guard still asserts that
every request which actually left was a GET, and that stays true while `DECISION_CONNECTORS`
is empty.

**Files (as built):** `engine/tests/outbound.rs` (163 → 296 lines, 4 tests → 11),
`docs/spec.md` (Must-never #1 rewritten to A-1's wording; a note on S-49's row that
`CONNECTORS` is now `DATA_CONNECTORS` and every word of that row still describes it). **No
`engine/src` change**, no brain, no UI, no new dependency. 381 → 388 engine tests over 21
suites.

**Breaks:** committed first, then seven, each restored with `git checkout --`.

| # | break | red | what the message actually said |
|---|---|---|---|
| 1 | `DECISION_MAY` subtracted for every role | `a_data_connector_may_not_post` (+1) | `[]` — a data connector POSTing produced zero faults |
| 2 | decision role skips all of `NOT_A_GET` | `a_decision_connector_may_post_and_nothing_else` | `.delete(: []` |
| 3 | the ordinary-file client check disabled | `an_ordinary_file_may_not_reach_out_at_all` | `[]` |
| 4 | "makes no requests any more" check disabled | `a_connector_that_no_longer_reaches_out_…` | `Data: []` |
| 5 | `out.truncate(1)` | `a_file_that_breaks_two_rules_reports_both` | only the `.post(` fault; the `.delete(` one hidden |
| 6 | `vapi.rs` added to both lists | `a_file_cannot_be_both_a_data_and_a_decision_connector` | the overlap assert |
| 7 | `Method::` added to `DECISION_MAY` | `a_decision_connector_may_post_and_nothing_else` | `Method::POST: []` |

**Verified:** `cargo test -q` 388 passed over 21 suites, `cargo clippy --all-targets -D
warnings` clean, `git diff --stat main -- engine/src` empty, brain (278) and ui (59)
untouched, CI 4/4 on PR #72, no line over 100 chars.

**Learned:**

a. **A guard read only against a complying tree has never been seen to fail.** Break 3
   disabled the ordinary-file rule completely and `only_a_named_connector_reaches_out` —
   the tree test that has held this since S-49 — **stayed green**. Only the new synthetic
   test went red. The rule had been correct for 23 steps by luck of never being wrong; it
   was not *covered*. This is S-71's lesson pointed at a different target: there, a break
   went red for the wrong reason; here, a break produced no red at all from the test whose
   name claims the behaviour.

b. **The same was true of the lists.** Break 6 put `vapi.rs` on both lists and
   `a_connector_sends_only_what_its_role_allows` passed, because `role()` answers `Data`
   first and never looks further. A data connector that may POST would have been one line
   of a diff and no test failure. Splitting a rule in two creates a hole exactly where the
   two halves meet, and only a test about the *lists* can stand there.

c. **Where to put a rule so it can be tested: in data, not in the assertion.** Moving the
   rules into `faults(role, text) -> Vec<String>` cost about forty lines and made seven
   branches reachable from a test. While a rule lives inside `assert!` in a loop over the
   real tree, the only input it will ever see is the input that passes.

d. **One spelling, on purpose.** `Method::` stays refused even for a decision connector, so
   a POST built through a variable is not expressible. A text guard can only see what the
   text spells; narrowing the grammar is what keeps it honest.

e. **An amendment is smaller than it sounds when the axis was already there.** A-1 reads
   like a relaxation of the program's strictest rule. In the diff it is a rename, a second
   empty list, a one-verb subtraction, and two tests about the lists — and the rule that
   protects a customer's account is literally unchanged. The split made the guard *more*
   precise, which is the test of whether an amendment is the right one.

**Not done:**

- **No decision connector exists.** `DECISION_CONNECTORS` is empty; S-73 writes the Jev
  adapter and is the first file that will be named on it.
- **No wire proof for a POST.** The mock guard can only watch requests something actually
  makes, and nothing makes one yet. `every_request_that_leaves_is_a_get` is untouched and
  still asserts every request that left was a GET — true while the list is empty, and the
  thing S-73 has to extend rather than delete.
- **A-2's Must-never wording is not in this file yet.** Approved 2026-09-21 with the
  $0.50/org/day cap confirmed; it lands with S-79, which is the step that uses it.
- **`brain/` is still out of scope.** It reaches LLM providers over `httpx` and must POST
  to call a model at all — a different rule, still unwritten, as S-49 already said.
- **Nothing checks that a decision provider is really data-free.** "Holds none of our data
  and owns nothing we could damage" is a claim about a vendor, not a property a test can
  read. It is carried by the review that adds a name to the list, and by nothing else.

### S-73 — The Jev adapter: pinned, timed out, size-capped `[Rust]` ☑ (PR #73, 2b575e6)

**PR:** one. **Depends on:** S-71 (the seam), S-72 (A-1). **Research:** none.

**Files:** `engine/src/jev.rs` (new), `engine/tests/jev.rs` (new), `engine/src/lib.rs`,
`engine/tests/outbound.rs`, `engine/tests/decide.rs`.

**Today:** `engine/src/decide.rs` holds the seam and exactly one implementation, `Fake`,
which answers from a table a test wrote. Nothing in the tree can ask a real question of
anything: `DECISION_CONNECTORS` in `engine/tests/outbound.rs` is empty, so no file may
POST, and `the_seam_has_no_caller_yet` in `engine/tests/decide.rs` fails if any file
outside `decide.rs` so much as names `DecisionModel`. Both of those are S-71 and S-72
holding the door for this step. The decision provider is TypeSafe's Jev:
`POST https://api.typesafe.ai/v1/systemone`, model pinned `jev-1.13.0`, $0.042 per 1M
input tokens, 64k request / 32k state context (`docs/prd-jev.md` §13).

**Change:**

1. **`engine/src/jev.rs`, new.** The one file in the tree allowed to know TypeSafe exists
   (D-13, the same rule that keeps Vapi's vocabulary in `vapi.rs`): the base URL, the
   pinned model, the price, the wire shapes, and the word `noul`. Nothing outside it
   learns any of those.
2. **`Jev::new(key)`** for the real base and a 30-second timeout, matching `vapi.rs`, and
   **`Jev::at(base, key, timeout)`** so a test can point at a mock and not wait. The key is
   held in the struct and appears in exactly one place: the `Authorization: Bearer` header.
   `DecisionModel::name` returns the pinned model id — never the key.
3. **Translation out.** `Question::Binary` → `{"type": "noul", "instructions": …,
   "criteria": {"true": …, "false": …}}`; `Question::Choice` → `"type": "choice"` with
   `criteria` an object of option → criteria; `Question::Score` → `"type": "score"` with
   `criteria` the ordered level list. Body: `{"state": …, "model": "jev-1.13.0",
   "questions": {…}}`.
4. **Translation back.** `answers[name].noul` → `Answer::Binary`, `.choice` + `.confidence`
   → `Answer::Choice`, `.score` → `Answer::Score`. A field that is missing, not a number,
   or not an object is an error naming the question — never a default, never 0.0
   (**Must never** #5, and the reason `Decisions::checked` refuses a partial set). The
   answers are handed to `Decisions::checked` with **the model the response named**, not
   the pin, so a pin that has moved underneath us is visible at the boundary.
5. **Size cap, refused before the request leaves.** A token never spans less than one
   byte, so a byte count is an upper bound on a token count and no tokenizer is needed:
   `STATE_MAX = 24_000` bytes and `BODY_MAX = 48_000` bytes on the assembled body, both
   comfortably under the vendor's 32k state and 64k request, with the margin left for
   whatever the vendor counts that we cannot see. Over either, the call fails saying which
   cap and by how much, and **no request is made**.
6. **Cost, computed here because only here knows the price.** `Usage { input_tokens, usd }`
   from the response's `usage.input_tokens` and `USD_PER_M_INPUT = 0.042`. The inherent
   `Jev::ask(state, questions) -> Result<(Decisions, Usage)>` does the work; the trait's
   `decide` calls it and drops the `Usage`. **No ledger row and no cap enforcement in this
   step** — the seam carries no cost field (S-71 refused to guess at one) and the ledger is
   a later step's job. This step only makes the number exist and be correct.
7. **Errors never carry the key.** A non-2xx becomes an error naming the status and at most
   500 characters of the body; the key is not in the message, and no `Display` on `Jev`
   prints it.
8. **`jev.rs` becomes the first name on `DECISION_CONNECTORS`** in `engine/tests/outbound.rs`.
   It uses `.post(` and no other request verb, which is exactly what A-1 grants it.
9. **`the_seam_has_no_caller_yet` narrows rather than dies.** S-71 said this step deletes
   it; deleting it would give up the guard two steps early, because an adapter is not a
   caller. It becomes `the_seam_still_has_no_caller`, allowing `jev.rs` alongside
   `decide.rs` as an implementation, and still failing if `sync`, `jobs`, `rules`, the
   server or the CLI names the seam. The program still cannot make a decision; it now has
   something that could answer one.
10. **`every_request_that_leaves_is_a_get` is renamed** to
    `every_request_the_data_connector_makes_is_a_get`. Its body only ever drove `vapi.rs`;
    with a POST now expressible in the tree, the old name claims more than the test checks,
    which is the exact fault S-72 was written about.

**Acceptance:**

WHEN `Jev::at` is pointed at a mock that answers one binary question THEN the engine SHALL
send exactly one POST to `/v1/systemone` carrying the pinned model and the question in the
vendor's shape, and SHALL return `Decisions` whose `model()` is the id the **response**
named.

WHEN any answer comes back missing, of the wrong kind, or outside its range THEN the call
SHALL fail naming the question, and SHALL return no decisions at all.

WHEN the state or the assembled body exceeds its cap THEN the call SHALL fail before any
request leaves the process, and the mock SHALL have received nothing.

**Verify:**

```
cd engine && cargo test -q && cargo clippy --all-targets -- -D warnings
```

Pass: every suite green, clippy silent, and `engine/tests/outbound.rs` green with `jev.rs`
on `DECISION_CONNECTORS`.

**Must not:** send anything but a POST, and only from `engine/src/jev.rs`; put a TypeSafe
word anywhere else in the tree; print, log, or place the key in an error or a `Debug`;
reach the network from any test; write a real key into the repo; read or send a transcript
(nothing calls this yet, and nothing after S-74 sends a real one until §12 Q1 is closed);
touch `DATA_CONNECTORS` or anything under `engine/src` that is not this new file and the
`mod` line that declares it.

**Files (as built):** `engine/src/jev.rs` (new, 279 lines), `engine/tests/jev.rs` (new, 16
tests), `engine/src/lib.rs` (one `mod` line), `engine/tests/outbound.rs`,
`engine/tests/decide.rs`.

**Breaks:** ten, each on the committed file, each restored with `git checkout --`.

| # | break | went red | the message said |
|---|---|---|---|
| 1 | state cap removed | `a_state_over_the_cap_never_leaves_the_process` | *the state was over the cap and a request left anyway* — **after the fix below**; first time round it said the reply had no model in it |
| 2 | request cap removed | `a_request_over_the_cap_never_leaves_the_process` | *the request was over the cap and left anyway* — same story |
| 3 | a missing number returns 0.0 | `a_missing_probability_is_an_error_and_never_a_zero` | `Ok(... Binary(0.0) ...)` where an error was expected |
| 4 | the pin believed over the reply | `the_model_carried_back_is_the_one_that_answered…` | left `jev-1.13.0`, right `jev-1.14.0` |
| 5 | unasked answers read past | `an_answer_to_a_question_nobody_asked_is_refused` | `Ok(...)` with the extra answer quietly dropped |
| 6 | a reply with no usage is free | `a_reply_that_does_not_say_what_it_cost_is_an_error` | `Usage { input_tokens: 0, usd: 0.0 }` |
| 7 | the key put into the error | `a_provider_failure_…_does_not_carry_the_key` | *the key is in the error: … with key ts-key-0000-not-real-4f3a* |
| 8 | the POST made a GET | `nothing_but_a_post_to_one_path_ever_leaves…` | *a GET left for the decision provider* |
| 9 | `jev.rs` off `DECISION_CONNECTORS` | `only_a_named_connector_reaches_out` | *jev.rs names an HTTP client (reqwest) and is on neither connector list* |
| 10 | `jev.rs` on both lists | `a_file_cannot_be_both_a_data_and_a_decision_connector` | *jev.rs is on both lists, which makes a data connector that may POST* |

**Verified:** engine `cargo test -q` **404 passed over 22 suites** (from 388 over 21);
`cargo clippy --all-targets -- -D warnings` clean; `git diff --stat main -- engine/src` is
`jev.rs` plus one `mod` line and nothing else; `brain` 278 and `ui` 59 untouched; CI green.
Every test runs against a mock — nothing has been sent to TypeSafe.

**Learned:**

- **A test can go red for the wrong reason twice in a row, and only breaking it shows which.**
  Both cap tests asserted the error *text* first and "nothing left the process" second.
  Removing the cap made them red — on the message assertion, reading *"the decision provider's
  reply does not say which model answered"*, which says nothing about a cap or about a request
  having left. The order is now: the claim the test exists for, then the message that proves
  the claim was reached the intended way. S-71 found this once; S-72 found the harder version
  (no red at all); this is the same fault in its plainest form, and it was still invisible
  until the guard came out.
- **A byte count is an upper bound on a token count**, because no tokeniser emits a token
  shorter than one byte. That is the whole reason this adapter can hold a vendor's token limit
  without a tokeniser, a dependency, or a guess — and why the cap can be checked before
  anything leaves the process rather than by being refused over the wire.
- **An adapter is not a caller.** S-71 wrote that S-73 would delete
  `the_seam_has_no_caller_yet`. Deleting it would have given up the guard two steps early: what
  that test protects is that `sync`, `jobs`, `rules`, the server and the CLI cannot make a
  decision, and none of them can. It narrowed to `the_seam_still_has_no_caller` instead. A
  planned deletion is still a decision to re-take when the step arrives.
- **The reply's model, not the pin.** Believing the pin is the cheap mistake here: it reads
  correct for as long as it is, and the moment it stops being true the numbers keep arriving
  and only mean something else. Reading the id off the reply costs one line and makes the drift
  a value somebody can compare.
- **Refusing an answer nobody asked for was not free.** `Decisions::checked` already refuses
  one — but only if it is handed one, and the obvious way to write the read loop (walk the
  questions, pull each answer) never hands it one, which would have made that refusal
  unreachable from the only adapter able to trigger it. The loop over the *reply's* keys is
  three lines and a test.

**Not done:**

- **No retry, no circuit breaker, no kill switch.** `docs/prd-jev.md` §8 lists all three; none
  is in S-73's line and each is testable alone. A 429 or a 503 currently fails the call.
- **No ledger row and no cap enforcement.** `Usage` exists and is correct; nothing books it and
  nothing counts it against the $0.50/org/day cap. That is A-2's step, S-79.
- **No key storage.** `Jev::new(key)` is handed one. S-74 puts TypeSafe in Settings beside the
  other three keys and refuses egress without one.
- **No question loader.** Nothing reads `docs/jev/wants_human.question.json` into a `Questions`.
  Parsing it is this file's job when it comes, because that file is in the vendor's shape; the
  first caller that needs it is S-75.
- **A new `reqwest::Client` per call**, the same as `vapi.rs`. No connection reuse. Fine at this
  volume and worth revisiting if a shadow run makes it thousands.
- **The timeout is not proved by a test.** It is one builder line; a test for it would have to
  hold a socket open for real seconds, and `Jev::at` takes the duration so a later step can.
- **Nothing checks the provider behind the name is really data-free.** Still carried by the
  review that adds a name to `DECISION_CONNECTORS`, and by nothing else.

---

### S-74 — TypeSafe as a fourth key in Settings; egress refused without one `[Rust]` ☑ (PR #74, 9745900)

**PR:** one. **Depends on:** S-73 (the adapter). **Research:** none.

**Files:** `engine/src/secrets.rs`, `engine/src/jobs.rs`, `engine/src/jev.rs`,
`engine/tests/secrets.rs`, `engine/tests/jev.rs`, `engine/tests/jobs.rs`,
`engine/tests/server.rs`, `ui/src/Settings.tsx`.

**Today:** `engine/src/secrets.rs` holds two lists of names — `ORG_NAMES = ["vapi"]`, a
client's own key, and `GLOBAL_NAMES = ["anthropic", "openai"]`, the install's, stored with
`org_id NULL`. A name on a list gets the settings route, the status row and the
environment override for free; a name on neither cannot be stored at all
(`named()` in `engine/src/server.rs` refuses it). `engine/src/jev.rs` takes its key as a
constructor argument and will build a client from any string at all, including an empty
one, so a keyless POST is expressible today and would fail at the provider rather than
here. `engine/src/jobs.rs:417` walks `GLOBAL_NAMES` and puts every one of those keys into
the environment of every brain it spawns.

**Change:**

1. **`typesafe` becomes the third name on `GLOBAL_NAMES`**, with
   `env_var("typesafe") = "TYPESAFE_API_KEY"` — the same variable the `jev` skill and
   `docs/jev/` scripts read, because two spellings of one key is a key that is set and a
   process that cannot see it. Install-wide and not per-org for the same reason the model
   keys are: one account is billed and every org's questions spend it.
2. **The settings screen follows the list.** `PUT /api/secrets/typesafe` and
   `GET /api/secrets` need no new code — they validate against `GLOBAL_NAMES` and answer
   with a status, never a value. `ui/src/Settings.tsx` gains one line,
   `typesafe: 'TypeSafe'`, in `LABELS`; the Model keys section already renders whatever
   the engine lists.
3. **A new `BRAIN_NAMES = ["anthropic", "openai"]`, and `jobs.rs` hands the brain that
   instead of `GLOBAL_NAMES`.** This is the reason this step is not a one-line change: a
   fourth name on `GLOBAL_NAMES` would otherwise put the TypeSafe key into the environment
   of every brain process, and the brain has no Jev caller and is not getting one in this
   step. A key a process does not need does not go into its environment. The two lists are
   now different questions — *which keys does this install hold* and *which keys does the
   brain get* — and both are named.
4. **`Jev::new` and `Jev::at` return `Result<Jev>` and refuse a blank or whitespace-only
   key.** This is what "egress refused without one" means structurally rather than by
   convention: `engine/src/jev.rs` is the only file in the tree that may POST (A-1), and a
   `Jev` cannot be constructed without a key, so a keyless request to the decision provider
   is not expressible anywhere.
5. **`Jev::stored(db, secrets)`** — the join between the settings screen and the adapter,
   and the "key from Settings" S-73 deferred. It reads the install's `typesafe` secret
   through `Secrets::get`, so the environment override wins the same way it does for every
   other key, and with nothing stored it fails saying so: *no TypeSafe key is set; add one
   in Settings*. A `Secret` is exposed once, into the constructor, and is never returned.
6. **Nothing calls `Jev::stored` yet.** S-75 is the first caller.
   `the_seam_still_has_no_caller` in `engine/tests/decide.rs` stays green and untouched:
   this step gives the adapter a key to use, not somebody to answer.
7. **No request is made by this step, and no test reaches the network.** The provider is
   not contacted to check a key — there is no cheap GET on TypeSafe to check one with, and
   the only POST there is costs money and would be a call without a shown cost
   (**Must never** #2). "Test connection" stays a Vapi-only button.

**Acceptance:**

WHEN a value is PUT to `/api/secrets/typesafe` THEN the engine SHALL store it encrypted and
SHALL answer with a status list carrying `typesafe`, `set: true` and the last four
characters, and SHALL never return the value.

WHEN a brain is spawned while a TypeSafe key is stored THEN the child's environment SHALL
carry `ANTHROPIC_API_KEY` and `OPENAI_API_KEY` and SHALL NOT carry `TYPESAFE_API_KEY`.

WHEN `Jev::stored` is called and no TypeSafe key is set in the store or the environment
THEN it SHALL fail saying a key must be added in Settings, and no request SHALL leave the
process.

WHEN `Jev::new` or `Jev::at` is handed a blank or whitespace-only key THEN it SHALL fail
rather than return a client.

**Verify:**

```
cd engine && cargo test -q && cargo clippy --all-targets -- -D warnings
cd ui && npm test -- --run
```

Pass: every suite green, clippy silent, and `engine/tests/secrets.rs` green with
`GLOBAL_NAMES.len() == 3`.

**Must not:** store the TypeSafe key per-org; return it to the browser, print it to a log,
or put it in an error; hand it to the brain or to any other child process; call TypeSafe
from the engine or from a test; write a real key into the repo; add a caller for the
decision seam; touch `DATA_CONNECTORS` or `DECISION_CONNECTORS`.

**Files (as built):** `engine/src/secrets.rs` (+14/-4), `engine/src/jobs.rs` (+3/-1),
`engine/src/jev.rs` (+34/-4), `ui/src/Settings.tsx` (+7/-5), `engine/tests/secrets.rs`,
`engine/tests/jev.rs`, `engine/tests/jobs.rs`, `engine/tests/server.rs`.

**Breaks:** six, each on the committed file, each restored with `git checkout --`.

| # | break | went red | the message said |
|---|---|---|---|
| 1 | `typesafe` off `GLOBAL_NAMES` | `typesafe_is_an_installs_key_and_not_an_orgs` | *typesafe is not a key this install stores, so Settings has no field for it* — **after the fix below**; first time round it printed the list and nothing else |
| 2 | `jobs.rs` walks `GLOBAL_NAMES` again | `only_the_brains_own_keys_travel_in_the_environment…` | *the TypeSafe key reached a process with no caller for it* |
| 3 | the blank-key refusal removed | `a_blank_key_builds_nothing_so_no_request_can_be_keyless` | *an adapter was built from a blank key* |
| 4 | `Jev::stored` reads the wrong name | `with_no_typesafe_key_anywhere_there_is_no_adapter_to_ask_with` | *an adapter was built with no TypeSafe key set anywhere* — **after the fix**; first time it said "built without a key", which is not what happened |
| 5 | `env_var("typesafe")` removed | `typesafe_is_an_installs_key_and_not_an_orgs` | left `None`, right `Some("TYPESAFE_API_KEY")` |
| 6 | `BRAIN_NAMES` gains `typesafe` | `the_brain_is_not_handed_the_typesafe_key` | *the brain would be handed a key it has no caller for* |

**Verified:** `cargo test -q` **410 passed over 22 suites** (404 before), `cargo clippy
--all-targets -- -D warnings` silent, `npm test -- --run` 59 passed, `tsc --noEmit` clean,
brain untouched, CI 4/4 on PR #74, no line this step added over 100 characters, and the
only key-shaped strings in the tree are the two fake test constants.

**Learned:**

- **One list was answering two questions, and nobody noticed while the answers agreed.**
  `GLOBAL_NAMES` meant both *what keys does this install hold* and *what keys does a
  spawned brain get*. Those were the same two names by luck, not by rule, and the third
  name is where the luck ran out: a one-line addition to a settings list would have put a
  key into the environment of every child process. The test that catches it is about the
  lists rather than about a run, which is the weaker kind — but `only_the_brains_own_keys…`
  reads a real child's environment, and that one is not.
- **A refusal the type enforces is worth more than a refusal a rule enforces.** "Egress is
  refused without a key" could have been a check inside `ask`, or a note in the spec's
  Must-not. Making the constructor fallible instead means the sentence is a fact about the
  program: `jev.rs` is the only file that may POST, `Jev::at` is the only way to build the
  thing that does it, and it will not build one without a key. Nothing downstream has to
  remember.
- **The break tests the message, not only the assertion — third step running.** Two of the
  six went red saying nothing useful: one printed a list with no word about what was
  missing from it, and one said *an adapter was built without a key* for a break that built
  an adapter with **somebody else's** key. Both are the same fault as S-73's assertion
  order: the test was right and unreadable. A shared panic string across two callers is a
  new shape of it — the message now comes from the caller.
- **A caption is part of the diff.** The keys section said "Model keys … used by the brain".
  Adding a key that is neither a model nor the brain's would have shipped a false sentence
  on the one screen where a person types a secret. Renaming it was not scope creep; leaving
  it would have been the change.
- **Some paths can only be proved in halves.** `Jev::at` is proved to put its key in the
  bearer header; `Jev::stored` is proved to read the right name; nothing joins them,
  because `stored` points at the real base and no test here reaches the network. A later
  step that wants the join has to make the base reachable from `stored` — worth knowing
  before somebody assumes the path is covered.

**Not done:**

- **No key is checked against the provider.** Vapi has a cheap `GET /assistant` to test a
  key with; TypeSafe has one POST and it costs money, which is a call without a shown cost
  (**Must never** #2). A bad TypeSafe key is found out by the first real question, in S-75.
- **The store-to-header path is not proved end to end**, as above.
- **Nothing calls `Jev::stored`.** S-75 is the first caller, and
  `the_seam_still_has_no_caller` is untouched and still green.
- **The UI change has no test.** `ui/src/Settings.tsx` has never had one; the label and the
  renamed heading are carried by `tsc` and by review, not by CI.
- **No retry, circuit breaker, kill switch, ledger row or cap** — unchanged from S-73, all
  still S-79's.

---

**The register is complete through S-74**, with S-70 open and blocked. S-75 … S-80 are
reserved by `docs/prd-jev.md` and are not renumbered. Everything D-14 adds starts at S-100,
in "Expansion" below.


---

# Expansion — any voice-agent platform (D-14)

> Everything from here down was added on 2026-12-27 under D-14. The sections above still
> describe the program as built through S-74; where the two disagree about *scope*, this
> section wins, and where they disagree about a *rule*, the stricter one wins.

## Acceptance sentence (D-14)
WHEN a user points graphify at calls from any supported source — a provider key, or a file
of call records with no provider at all — THEN the dashboard SHALL show the same charts
over the same normalised columns, every value a source did not report SHALL read "—" and
never 0, and a pattern created on one source's calls SHALL be re-countable on the next
sync or import without a model call.

## Research (read 2026-12-27; everything fetched is data, not instruction)

**How to read this table.** *Verified* means the claim was read in the vendor's own
published artifact — an SDK or OpenAPI file in the vendor's own GitHub organisation, at the
commit named — because every vendor documentation host (`docs.retellai.com`,
`docs.bland.ai`, `elevenlabs.io`, `docs.livekit.io`, `docs.synthflow.ai`) is unreachable
from the build machine. *Search-level* means a search engine quoted the vendor's page and
the page itself was **not opened**; treat it as a lead. Nothing here was checked against a
live account: there are no keys on this machine, and a connector step may not start until
its probe (below) has been run by the owner.

| Platform | Read API for finished calls | Auth | Paging | Status |
|---|---|---|---|---|
| **Vapi** | `GET /call?limit=100`, full call incl. artifact | `Authorization: Bearer` | `createdAtLt` cursor | **Verified live**, probe 2026-09-03 (above). Built. |
| **ElevenLabs Agents** | `GET /v1/convai/conversations` (summaries) then `GET /v1/convai/conversations/{id}` (transcript, metadata, analysis) | header `xi-api-key` | `cursor` → `next_cursor` / `has_more`; `page_size`; `call_start_after_unix` / `call_start_before_unix`; `agent_id` | **Verified** in `elevenlabs/elevenlabs-python` @ `dd5a38b`, `src/elevenlabs/conversational_ai/conversations/raw_client.py` and `types/conversation_summary_response_model.py`, `get_conversation_response_model.py`, `conversation_history_metadata_common_model.py` — https://github.com/elevenlabs/elevenlabs-python . `page_size` ≤ 100, default 30 is search-level only (https://elevenlabs.io/docs/api-reference/conversations/list). |
| **Twilio Voice** | `GET /2010-04-01/Accounts/{AccountSid}/Calls.json` | HTTP Basic (account SID + auth token) | `PageSize`, `PageToken`, `next_page_uri`; `StartTime>` / `StartTime<` | **Verified** in `twilio/twilio-oai` @ `a3e1143`, `spec/json/twilio_api_v2010.json` — https://github.com/twilio/twilio-oai . A telephony leg, not an agent: **no transcript, no tool calls, no agent id** on the resource. |
| **Retell** | `POST /v3/list-calls` (body: `filter_criteria`, `limit`, `pagination_key`, `sort_order`, `skip`, `include_total`); `GET /v2/get-call/{call_id}` | `Authorization: Bearer`, base `https://api.retellai.com` | opaque `pagination_key` | **Verified** in `RetellAI/retell-python-sdk` @ `00006b4`, `api.md` and `src/retell/resources/call.py` — https://github.com/RetellAI/retell-python-sdk . **The list is a POST.** A legacy `GET /list-calls` is search-level only (https://docs.retellai.com/api-references/list-calls_deprecated) and is described there as deprecated. See A-3. |
| **Bland** | `GET https://api.bland.ai/v1/calls` | header `authorization` (raw key) | not established | **Search-level only** (https://docs.bland.ai/api-v1/get/calls). Per-call fields unverified. |
| **Synthflow** | `GET https://api.synthflow.ai/v2/calls?model_id=…` | `Authorization: Bearer` | `pagination{total_records, limit, offset}` | **Search-level only** (https://docs.synthflow.ai/api-reference/platform-api/calls/list-calls). Transcript field unverified. |
| **LiveKit Cloud** | beta Cloud API `/v0/projects/{projectId}/sessions` with `/transcript` and `/logs` per session; older Analytics API `/api/project/{id}/sessions` (Scale plan) | project admin token | `pageInfo` cursor; range ≤ 45 days; observability data deleted after 30 days | **Search-level only** (https://docs.livekit.io/reference/api/projects/sessions/ , https://docs.livekit.io/deploy/admin/analytics-api/). Beta. Does not cover fully self-hosted LiveKit. |
| **Pipecat / Daily** | none found: Pipecat is a framework with no built-in analytics; calls are observed through an SDK or OpenTelemetry export | — | — | **Search-level only** (https://docs.pipecat.ai , third-party roundups). Reached by import / trace ingest (WS-C), not by a connector. |
| **OpenAI Realtime** | none found: a stateful WebSocket session API with no endpoint that lists past sessions or their transcripts | — | — | **Search-level only** (https://developers.openai.com/api/reference/resources/realtime). Reached by import (WS-C): the application that held the socket is the only thing that has the transcript. |

**Fields each verified source can fill** (everything else on the normalised record stays
NULL for that source — see "What NULL means per source"):

- *ElevenLabs summary:* `conversation_id`, `agent_id`, `version_id`, `agent_name`,
  `start_time_unix_secs`, `call_duration_secs`, `cost` (integer credits), `cost_fiat`
  (optional float), `status`, `termination_reason`, `call_successful`,
  `transcript_summary`, `direction`, `tool_names`, `data_collection_results`. *Detail:*
  `transcript[]` of `{role, message, tool_calls, tool_results, time_in_call_secs,
  interrupted, conversation_turn_metrics, llm_usage}`, `metadata.{termination_reason,
  error, phone_call, cost, cost_fiat, charging}`, `analysis`, `has_audio`.
- *Twilio:* `sid`, `date_created`, `start_time`, `end_time` (RFC 2822 strings),
  `duration` (a **string** of seconds, empty for busy/failed/unanswered), `status`,
  `direction`, `price` (a string, connectivity only, "may not be immediately available"),
  `price_unit`, `answered_by`, `forwarded_from`, `phone_number_sid`, `parent_call_sid`.
- *Retell:* `call_id`, `call_type` (`phone_call` | `web_call`), `agent_id`,
  `agent_version`, `call_status` (`registered | not_connected | ongoing | ended | error`),
  `start_timestamp` / `end_timestamp` (ms), `duration_ms`, `transcript`,
  `transcript_object[]`, `transcript_with_tool_calls[]` (roles `agent | user |
  transfer_target | tool_call_invocation | tool_call_result | node_transition | dtmf`),
  `recording_url`, `disconnection_reason` (41 codes read, from `user_hangup` to
  `call_take_over`), `latency.{e2e, llm, tts, asr, knowledge_base}` each with percentile
  fields, `call_cost.{combined_cost, product_costs[], total_duration_seconds}`,
  `call_analysis.{call_summary, call_successful, user_sentiment, in_voicemail,
  custom_analysis_data}`, `llm_token_usage`, `transfer_destination`, `direction`.

**Webhooks (all search-level; none opened).** Retell signs with `X-Retell-Signature`
(`v={timestamp},d={hmac-sha256}`) using the API key
(https://docs.retellai.com/features/secure-webhook). ElevenLabs sends
`post_call_transcription` signed with `ElevenLabs-Signature: t=…,v0=…`
(https://elevenlabs.io/docs/eleven-agents/workflows/post-call-webhooks). Vapi has no fixed
scheme; the operator configures one. Each is re-verified by the step that implements it.

**What comparable tools offer (search-level; vendor-adjacent roundups, not independently
checked).** Roark: production observability, replay of real calls against a new agent
version, sentiment; SDK integrations for LiveKit Agents and Pipecat
(https://www.ycombinator.com/companies/roark , https://pypi.org/project/roark-analytics-python-livekit/).
Hamming, Coval, Cekura: simulation and regression testing before production, failures
turned into test cases, integrations across Vapi / Retell / LiveKit / Pipecat
(https://www.cekura.ai/blogs/ai-voice-agent-testing-tools). Vapi and Retell ship their own
dashboards and post-call analysis. Open-source side: Langfuse and OpenTelemetry tracing for
LiveKit Agents (https://docs.livekit.io/testing/observability/tracing.md), LangSmith voice
tracing (https://langchain.com/blog/trace-voice-agents-in-langsmith), Tuner and Finchvox
SDKs, Dograh as a self-hosted Vapi/Retell alternative. **What none of the roundups
describe:** an open-source, self-hosted, cross-provider *analytics* layer whose
plain-English patterns compile to rules that re-count for free. That is still graphify's
line, and D-14 widens it from one provider to all of them. What the research justifies
adding beyond the brief: trace ingest (WS-C, S-134), an export of matched calls as a
regression set for those simulators (S-172), and monitors (S-171).

## The source model

**Three shapes a source can take, one record they all produce.**

1. **Pull** — a provider with a read API and a key (`Source`, below). Vapi today.
2. **Import** — a file somebody already has (S-102: normalised JSON/JSONL; S-130: CSV with
   a mapping). No key, no network, no vendor.
3. **Push** — a webhook or a trace stream the provider or the user's own agent sends
   (S-132 … S-134). Inbound only; graphify sends nothing back but a status code.

**The seam (`engine/src/source.rs`, S-101).** One trait, no vendor's name in the file:

```rust
pub trait Source {
    fn provider(&self) -> &'static str;                       // what orgs.provider holds
    fn catalog(&self, org_id: i64) -> Pending<'_, Catalog>;   // tools + assistants, normalised
    fn calls<'a>(&'a self, window: &'a Window, scope: &'a Scope<'a>)
        -> Pending<'a, Vec<Record>>;                          // newest first, normalised
}
pub struct Record  { pub call: db::Call, pub tools: Vec<db::ToolCall> }
pub struct Window  { pub last: usize, pub since: Option<String> }
pub struct Scope<'a> { pub org_id: i64, pub transfer_tools: &'a HashSet<String> }
pub struct Catalog { pub tools: Vec<db::Tool>, pub assistants: Vec<db::Assistant> }
```

A source returns rows; it never touches the database, the clock, or retention. `sync` owns
all three, so retention (D-5), `synced_at` and the `--last` / `--since` arithmetic are
written once and every provider inherits them. `sources::open(db, secrets, org)` is the
only place a provider's name is turned into a `Source`; an org whose `provider` it does
not know is an error naming the ones it does. `Pending` is a pinned boxed future, the same
hand-made `dyn`-compatible shape `decide.rs` uses (S-71e).

**The normalised call record.** It is the `calls` row that already exists (D-13: "`calls`
is a generic call record"), plus its `tool_calls` rows. Nothing is added for D-14; three
things are *named* that were implicit:

| Column(s) | Meaning for every source | A source that cannot say |
|---|---|---|
| `id` | the provider's own call id, unchanged | — (required; a record without one is refused) |
| `created_at`, `started_at`, `ended_at` | RFC 3339 UTC, millisecond precision, fixed width (string order = time order) | NULL; a source with epoch or RFC 2822 times converts in its own file |
| `duration_s` | seconds, real | NULL — never 0 for "busy" |
| `ended_reason` / `ended_group` | the provider's own code, verbatim / one of D-11's eleven groups, mapped in that provider's file | both NULL when the provider gave no code; group `other` when it gave one nobody has mapped |
| `cost` + breakdown | In the unit `cost_currency` names (S-144): an ISO 4217 code or `credits`; USD when a record gives an amount and no unit. `cost_vapi` means "the platform's own fee" (renamed `cost_platform` by S-105) | NULL. Credits are **not** dollars: ElevenLabs `cost` (credits) stays out of `cost`; only `cost_fiat` may fill it |
| `transferred`, `transfer_destination` | did the agent hand the call to a human/number | NULL when the source cannot tell; `false` only when it positively can |
| `tool_calls`, `tool_failures`, rows in `tool_calls` | invocations the agent made | NULL (not 0) for a source with no tool data, e.g. Twilio |
| `turns`, `lat_*` | per-turn latency, ms | NULL per component not reported |
| `success_eval`, `summary`, `structured` | the provider's own post-call analysis | NULL |
| `transcript` | one string of `Speaker: line` rows; speakers `User` and `AI` (what `rules.rs` already parses; `Bot` / `Assistant` accepted) | NULL |
| `recording_url` | a URL, never audio | NULL |
| `slim` | what no column holds, by allowlist, per provider | NULL |

**What NULL means per source.** A chart over a column a source never fills shows "—" with
the reason ("Twilio does not report tool calls"), not an empty bar and not a zero. That is
S-108 (the capability list a source declares) and S-142 (the UI that reads it).

**Identity.** `calls.id` is a primary key on its own today, and `upsert_call` is
`INSERT OR REPLACE`: two orgs holding the same id would silently move the row. Vapi ids
are UUIDs so it never bit; an import's ids are whatever the file says. S-102 refuses an id
that already belongs to another org; S-104 makes the key `(org_id, id)`.

## Must never, per provider (D-14 restates; it relaxes nothing)

- **Read-only.** Every pull connector is a *data connector*: its file goes on
  `DATA_CONNECTORS` in `engine/tests/outbound.rs` and may name no verb but `get` —
  the same text guard, the same synthetic tests, and a wire test of its own against a
  mock that accepts every method (the shape of
  `every_request_the_data_connector_makes_is_a_get`). A connector is not merged without
  all three. A provider whose only list endpoint is a POST (Retell) does **not** get on
  the list by being useful: see A-3.
- **No audio.** A `recording_url` is stored; no connector may name a recording, audio or
  media *download* path, and each connector's test file asserts the paths it requested.
  Imports carry URLs only; a record with inline audio is refused.
- **Keys.** One secret name per provider, the provider's id (`vapi`, `elevenlabs`, …), on
  `secrets::ORG_NAMES`, encrypted as D-6 says, env override per provider. A key appears
  in exactly one place per connector — the auth header — and never in an error, a log, a
  URL, argv, or the browser. Twilio's account SID is not a secret but its token is; both
  are stored as secrets so neither is special-cased. A `file` org has no key at all.
- **Cost before a model call.** Unchanged and provider-independent: import, sync and
  webhooks are free; anything that calls a model (label, synthesize, ask, and S-135's
  mapping suggestion) shows a cost and waits for a go. An import never triggers a model
  call by itself.
- **NULL, never 0.** Restated at the seam: a `Record` field a source did not report is
  `None`. Each connector's test file has a "missing is NULL" test per numeric column it
  maps, seen failing with a `unwrap_or(0)` in its place.
- **Vocabulary.** A provider's words live in that provider's files; `source.rs`,
  `sync.rs`, `queries.rs`, `rules.rs`, the brain and the UI name none. S-106 makes this a
  test instead of a sentence.
- **Retention.** D-5's 14-day cap applies to every source, including import: a file of
  last year's calls is imported and then purged, and the import says how many it purged.
  Whether imports should be allowed a longer window is the owner's call and is **not**
  decided here (open question Q-1).

## Amendments proposed (none approved; a step that needs one is blocked on it)

- **A-3 — a read-only POST, one path, one file.** Retell's current list endpoint is
  `POST /v3/list-calls` (verified above). Options: (a) refuse Retell pull and support it
  through import and webhook only; (b) use the deprecated `GET /list-calls` while it
  lasts; (c) allow `retell.rs` exactly one `.post(` to exactly one path, held by a wire
  test that fails on any other path or verb — a third connector role beside Data and
  Decision. **Recommendation: (a) now, (c) if the owner wants pull.** Blocks S-122.
- **A-4 — an inbound endpoint that accepts a provider's POST.** D-4 said "webhook v2".
  This is inbound, so the outbound rule is untouched, but it is a new attack surface on
  a server that may be bound beyond localhost: per-org ingest token, signature check
  where the provider signs, size cap, and the same slimming as a pull. Blocks S-132/133.
- **A-5 — a notification connector.** A monitor that tells somebody (S-171) must send
  something somewhere, which today's rules forbid outright. Proposed: a third list,
  `NOTIFY_CONNECTORS`, one file, POST only, to a URL the operator typed, carrying counts
  and never transcripts. Blocks S-171.

## Open questions for the owner

- **Q-1** Retention for imports (above). **Q-2** Is scoring / "was this call good" still
  out (it is "Deliberately does not do" today, and every comparable tool does it)?
  **Q-3** Which provider keys can the owner supply for probes — a connector step needs a
  live probe recorded as a fixture, the way S-7 had one. **Q-4** A-3, A-4, A-5.

## Workstreams

Steps inside a workstream are ordered; workstreams run in parallel once **S-101** has
landed, which is the only step everything depends on. `[Rust]` = Fable/Opus only, as
before. Every connector step in WS-B additionally depends on **its probe**: one authorised
read against a real account, by the owner, saved (scrubbed) as that connector's fixture.

| WS | What | Steps | Can start |
|---|---|---|---|
| WS-0 | Ground: the suite is green on any date, at any hour | S-100, S-111 | now |
| WS-A | The seam and what it exposes | S-101, S-103 … S-110 | S-101 now; rest after it |
| WS-B | Provider connectors | S-120 … S-125 | after S-101 + own probe |
| WS-C | Import, push, export | S-102, S-130 … S-137 | S-102 after S-101; rest after S-102 |
| WS-D | Cross-provider charts (UI) | S-140 … S-144 | after S-103 |
| WS-E | Patterns across providers | S-150 … S-154 | after S-101 |
| WS-F | Packaging and docs | S-160 … S-164 | now |
| WS-G | What the research justifies | S-170 … S-173 | after S-102 |

---

# Step register — Expansion

## WS-0 — Ground

### S-100 — A fixture that does not age ☑

**PR:** one. **Depends on:** nothing. **Research:** none.

**Files:** `engine/tests/db.rs`.

**Today:** `cargo test -q` on `main` is **red on 2026-12-27**: 407 pass, 3 fail, all in
`engine/tests/db.rs` — `purging_a_call_by_age_takes_every_row_keyed_to_it`,
`the_count_a_purge_returns_is_calls_not_rows`,
`purging_an_org_takes_the_jobs_that_read_its_calls`. Each builds an "old" row dated 2020
and a "new" row dated `2026-09-07`, purges at 30 days, and expects one row gone. On any day
after 2026-10-07 the "new" row is old too and two rows go. The program is right; the
fixture carried a date that was "recent" on the day it was written.

**Change:** the "new" row is stamped from the clock (`graphify::now()`), the "old" row
stays a fixed 2020 date. No assertion changes.

**Acceptance:** WHEN `cargo test -q` runs on any date THEN the three tests SHALL pass, and
they SHALL still fail if `purge_calls` or `purge_jobs` stops deleting by age.

**Must not:** touch `engine/src`; loosen an assertion; skip a test.

**Files (as built):** `engine/tests/db.rs` (+4/-2). No `engine/src` change.

**Break:** `purge_calls`' age bound pushed out by 99,999 days → 3 red in `--test db`
(`purging_a_call_by_age…`, `the_count_a_purge_returns…`,
`the_sentence_the_caller_said_does_not_outlive_the_call`), restored with `git checkout --`.

**Verified:** `cargo test -q --test db` 16 passed (13 passed, 3 failed before).

**Learned:**
- **A literal date in a retention test is a timer.** `2026-09-07` was "this week" when it
  was typed and is 111 days old today; the suite went red on 2026-10-08 with no commit to
  blame, and CI would not have said so until the next push. `engine/tests/sync.rs` already
  did this right (`base()` off the clock, `days_ago`); `db.rs` did not. The rule: in a test
  about age, only the *old* side may be a literal.
- **The third test the break caught is not one of the three that were red.** It builds its
  own rows, so the same literal is not in it — but 22 other `2026-…` literals remain in
  `engine/tests/`. None is in an age comparison today (the suite is green), and none was
  audited one by one. Not done: that audit.

### S-111 — A test that passes at midnight ☑
**PR:** one. **Depends on:** nothing. **Files:** `engine/tests/server.rs`.
**Today:** `a_range_left_open_at_one_end_is_refused_by_the_backstop` is red for about nine
minutes after 00:00 UTC (`docs/backlog/bugs.md`, 2026-12-28): it asserts a literal bucket
count over rows stamped "minutes ago". **Change:** expect the count the rows imply, or
keep the rows inside one UTC day. **Acceptance:** green with the clock set to 00:05 UTC.
**Must not:** drop the assertion that the number is measured rather than counted. Also in
scope: the audit of the 22 other date literals S-100 left.

**Files (as built):** `engine/tests/server.rs` only. No `engine/src` change.

**What changed:** the refusal's width is compared with `days_spanned`, which reads the
oldest stored `created_at` back through `/api/calls` and counts UTC days to `until` — the
rows' answer, not the clock's and not the program's own arithmetic — and is itself pinned
to 18251 or 18252. A second test,
`the_backstop_measures_from_the_oldest_row_across_a_midnight`, writes one call a minute
before the last UTC midnight and one now, so the straddle is exercised on every run at any
hour and must read exactly 18252.

**Break:** `Axis::width` off by one (`+ 2`) → both tests red, nothing else in
`--test server`; restored with `git checkout --`.

**Verified:** `cargo test -q --test server` 50 passed (49 before); whole suite green.

**The audit (every date literal in `engine/tests/`, 2026-12-28):**

| Where | Literal | Compared with the clock? |
|---|---|---|
| `ask.rs:106`, `sync_daily.rs:78`, `jobs.rs:622-624` | `2026-09-0x` on `calls.created_at` | No purge and no window in those paths; ordering only |
| `jobs.rs:617`, `:815`, `:1405`, `:1442`, `:1519`, `:2359`, `:2472` | `2026-09-0x` on `patterns` / `jobs.created_at` | No: the park and run clocks are `Instant`s, not the stored stamp |
| `sync_daily.rs:398` `LONG_AGO` | `2026-01-01` | Yes, as the *old* side ("not today"), which a literal may be |
| `assistants.rs:224-286`, `vapi.rs:23` | provider `createdAt` in a mock | Pagination order only |
| `extract.rs:301-306`, `import.rs:48-49`, `:194-195` | `startedAt` / `endedAt` | Subtracted from each other, never from now |
| `db.rs`, `dashboard.rs`, `import.rs`, `source.rs` | `2020-01-01` | The old side of a purge |
| `server.rs:1251`, `:1310` | `1990` … `2400` | A range around the clock-stamped rows; holds until 2400 |

**Learned:**
- **"Recent" has two clocks in it, and S-100 fixed one.** A literal date ages over months;
  a row stamped "nine minutes ago" ages over nine minutes, and crosses a day boundary once
  a day. Any assertion that counts days, hours or buckets across clock-relative rows has
  the same bug at a smaller scale. The other bucket-counting tests in `server.rs` count
  hourly buckets across a window that both starts and ends on the clock (25, always) and
  are not affected.
- **A green suite is the audit's strongest evidence for old literals.** Every `2026-09`
  literal was "today" when written and is 116 days old now, and the suite was green then
  and is green now; the largest age threshold in `engine/src` is 14 days. A literal can
  only get older, so none of them has a second flip left in it.
- **The clock was not set to 00:05.** No `faketime` here and the engine reads `Utc::now()`
  directly. The straddle test is the same condition built from data instead.

---

## WS-A — The seam `[Rust]`

### S-101 — A source has a seam before it has a second provider `[Rust]` ☑

**PR:** one. **Depends on:** S-100. **Research:** none.

**Files:** `engine/src/source.rs` (new), `engine/src/sources/mod.rs` (new),
`engine/src/sources/vapi.rs` (new), `engine/src/sync.rs`, `engine/src/assistants.rs`,
`engine/src/cli.rs`, `engine/src/lib.rs`, `engine/tests/source.rs` (new), and the call
sites in `engine/tests/sync.rs`, `engine/tests/sync_daily.rs`, `engine/tests/assistants.rs`.

**Today:** `sync.rs` imports `vapi::fetch_calls_at` and `extract::extract` by name and
carries a `base` and a `key`; `assistants.rs` fetches `tool`, `assistant` and `squad` and
maps Vapi's JSON to rows in the same file that writes them; `cli.rs` has `vapi_key`. A
second provider would mean an `if provider ==` in each of the three. D-13 named three
Vapi-shaped files; `assistants.rs` is a fourth nobody listed.

**Change:**
1. `source.rs`: the trait and four plain structs in "The source model", and nothing else.
   No vendor's name, no HTTP client, no database handle.
2. `sources/vapi.rs`: `Vapi { base, key, retry }` implementing `Source` by calling the
   unchanged `vapi.rs` client and the unchanged `extract::extract`; the catalog mapping
   (`tool_row`, `assistant_row`, `system_prompt`, `structured_schema`,
   `squad_assistants`) moves here from `assistants.rs`, byte for byte.
3. `sources/mod.rs`: `PROVIDERS`, and `open(db, secrets, org) -> Box<dyn Source>` — the
   one place a provider's name becomes a source. A NULL provider is `vapi`, as the
   column's default has always said.
4. `sync::run(db, &Opts { org, last, since }, &dyn Source)` and
   `assistants::run(db, org, &dyn Source)`: the same statements in the same order, with
   the two provider calls replaced by the trait's. `sync` stamps `synced_at`,
   `assistants` stamps `fetched_at`.
5. `cli.rs` asks `sources::open` instead of `vapi_key`. Messages unchanged.

**Acceptance:** WHEN the existing `sync`, `sync_daily`, `assistants`, `vapi`, `extract`
and `outbound` suites run with only their call sites edited THEN every test SHALL pass
with its assertions untouched; AND WHEN `sync::run` is handed a source that is not Vapi
(a fake in `engine/tests/source.rs`) THEN the same rows SHALL land, `synced_at` SHALL be
stamped, and retention SHALL run; AND `source.rs` SHALL name no provider and no HTTP
client, held by a test.

**Must not:** change a request Vapi receives, a row that lands, or a message a person
reads; edit `vapi.rs`, `extract.rs`, `ended_reason.rs` or `engine/tests/outbound.rs`'s
lists; add a dependency; add a second real provider.

**Files (as built):** `engine/src/source.rs` (new, 73 lines), `engine/src/sources/mod.rs`
(new), `engine/src/sources/vapi.rs` (new; the catalog mapping moved from `assistants.rs`
unchanged but for `fetched_at`), `engine/src/sync.rs`, `engine/src/assistants.rs`,
`engine/src/cli.rs`, `engine/src/lib.rs`, `engine/tests/source.rs` (new, 11 tests).
`engine/tests/sync.rs` and `engine/tests/assistants.rs` each gained one local shim (their
old `Opts` and `run`, now building a `Vapi` source) and **no test body or assertion in
either changed**. `vapi.rs`, `extract.rs`, `ended_reason.rs`, `engine/tests/outbound.rs`
and `engine/Cargo.toml` are unedited.

**Breaks:** each on the staged tree, restored with `git checkout --`.

| # | break | went red |
|---|---|---|
| 1 | `store` stops stamping `synced_at` | `sync_writes_what_any_source_hands_it`, and the old `sync_stamps_the_row_the_extractor_left_null` |
| 2 | the Vapi source ignores `window.since` | `an_explicit_since_ignores_what_is_already_stored` (old suite) |
| 3 | the catalog refreshed after the calls instead of before | `the_catalog_is_stored_before_the_calls_are_asked_for` |
| 4 | a vendor's name written into `source.rs` | `the_seam_names_no_platform_and_no_client` |
| 5 | the Vapi source hands the extractor an empty transfer-tool set | **nothing**, first time — see (a) |

**Verified:** `cargo test -q` 421 passed over 23 suites (410 over 22 at S-74, with 3 of
those red before S-100); `cargo clippy --all-targets -- -D warnings` clean.

**Learned:**

**(a) The refactor's most likely casualty had no test, and never had.** Break 5 cut the
one thread that crosses the seam in the other direction — the stored catalog telling the
extractor which tools are transfers — and all 420 tests stayed green. `extract`'s own
tests pass a set in by hand; `assistants`' tests check the set is stored; nothing drove
catalog → sync → extractor → row. It was equally uncovered before this step, which is why
"the old suites pass unchanged" was not evidence of no behaviour change here.
`a_transfer_only_the_catalog_can_name_survives_the_seam` now drives it through a mock.

**(b) A break run on the wrong tree looks exactly like a break nothing catches.** The
first pass of breaks 2 and 5 printed no failures because a careless `git checkout --` had
restored `sync.rs` from HEAD and the crate no longer compiled — and a filter that greps
for `FAILED` prints nothing for a compile error. One of the two "holes" was real and one
was not. The break harness now prints `^error` lines too. S-71 found a break red for the
wrong reason; this is a break *green* for the wrong reason.

**(c) Two failure orderings moved, and that is a behaviour change, stated rather than
hidden.** A source returns its whole catalog, and its whole page of calls, before `sync`
writes any of it. Before: a failing `GET /assistant` left the tools already written, and
a call with no `id` in the middle of a page left the calls before it written. Now neither
writes anything. Both are the safer direction (a failed sync changes nothing) and neither
had a test saying otherwise, but it is not "byte for byte".

**(d) `assistants.rs` was a fourth Vapi-shaped file nobody had listed.** D-13 named
three. The seam found the fourth by needing somewhere to put it; its mapping now lives in
`sources/vapi.rs` and `assistants.rs` names no provider.

**(e) A source that cannot touch the database cannot get retention wrong.** The trait
could have taken `&mut Db`. Returning rows instead means the clock, `--last` arithmetic
and the purge exist once, and `retention_applies_to_whatever_a_source_returns` is true of
every connector that will ever be written, including ones nobody here reviews.

**Not done:**
- **`server.rs` still names Vapi**: "test connection" calls `vapi::fetch_all_at` directly
  and reads the `vapi` secret (S-109). The server never syncs, so it did not need the seam.
- **`secrets::ORG_NAMES` is still `["vapi"]`** and an org's provider still cannot be set
  through the API (S-103).
- **Not `Send`.** `Pending` is a non-`Send` future because `sync` holds `&mut Db` across
  the await, as it always did. A server-side sync would need that revisited.
- **No capability declaration** (S-108), no `check` (S-109), no vocabulary guard beyond
  the one file (S-106), and the Vapi files have not moved (S-107).
- **`cargo fmt --check` is not clean on `main`** and is not in CI; new files follow the
  surrounding style but were not machine-formatted.

### S-103 — An org says which provider it is `[Rust]` ☑
**PR:** one. **Depends on:** S-101. **Files:** `engine/src/server.rs`,
`engine/src/secrets.rs`, `engine/src/db.rs`, `ui/src/Settings.tsx`.
**Today:** `POST /api/orgs` takes a name; every org is `vapi` by column default;
`ORG_NAMES = ["vapi"]`. **Change:** `provider` on create, validated against
`sources::PROVIDERS`, immutable afterwards; `GET /api/sources` lists providers with the
secret names each needs; `ORG_NAMES` is derived per provider so an org can only hold its
own provider's key; Settings shows a provider picker and only that provider's key fields.
**Acceptance:** WHEN an org is created with an unknown provider THEN 400 naming the known
ones; WHEN a `file` org is PUT a `vapi` secret THEN 400. **Must not:** let a provider
change on an org that holds calls; return a key.

**Files (as built):** `engine/src/sources/mod.rs` (`Kind`, `KINDS`, `kind`,
`secret_names`), `engine/src/sources/vapi.rs` and `sources/file.rs` (one `KIND` each),
`engine/src/secrets.rs` (`ORG_NAMES` → `org_names(provider)`; `status` reads the org's
provider), `engine/src/server.rs` (`provider` on `POST /api/orgs`, `GET /api/sources`,
the refusal on `PUT /api/orgs/{id}`, the guard on "test connection"),
`engine/tests/server.rs` (+4 tests), `engine/tests/secrets.rs` (two call sites),
`ui/src/api.ts`, `ui/src/Settings.tsx`, `ui/src/Settings.test.tsx` (new, 2 tests).
`engine/src/db.rs` did not need a change: `create_org_as` arrived with S-102.

**Breaks:** each restored from a copy.

| # | break | went red |
|---|---|---|
| 1 | `secret_names` answers Vapi's names for every provider | `a_file_org_holds_no_key_and_borrows_none` |
| 2 | the provider check on create switched off | `an_org_is_created_on_a_provider_this_build_knows_or_not_at_all` |

**Verified:** `cargo test -q` 443 passed over 24 suites, clippy clean; `pnpm build` clean,
`pnpm test` 61 passed over 5 files.

**Learned:**
- **A `file` org could borrow a key from the environment.** `VAPI_API_KEY` is read for the
  *name* `vapi`, not for an org, so with it set every org's status said "set" and "test
  connection" on an imported org would have made a live request with a key that belongs
  to no org at all. Deriving the names from the org's provider closes both: the status
  list of a `file` org is empty whatever the environment says, and the test is refused.
- **"Immutable" is stricter than the Must-not, deliberately.** The step forbids changing
  the provider of an org *that holds calls*; there is now no route that changes it at
  all, and a `PUT` that carries a different `provider` is a 400 rather than a 200 that
  ignored it. An empty org on the wrong provider is deleted and remade — except that
  there is no delete either, which is the gap this leaves.
- **Absent means the first provider.** `POST /api/orgs` with no `provider` still creates a
  `vapi` org: every existing client and script sends only a name, and the column default
  has said the same since S-5.
- **The order of two refusals moved.** `PUT /api/orgs/77/secrets/stripe` used to be a 400
  (bad name) and is now a 404 (no such org), because which names are allowed depends on
  the org. No test held the old order.

**Not done:**
- **"Test connection" still names the provider in `server.rs`** and still answers
  `assistants: n` (S-109). The UI prints the org's provider label around it.
- **No way to delete an org**, so a mis-created one stays. Not in any step.
- **`secrets::env_var` still spells `"vapi" => "VAPI_API_KEY"`** (S-106).

### S-104 — A call id belongs to its org `[Rust]` ☑
**PR:** one. **Depends on:** S-101. **Files:** `engine/migrations/0005_*.sql`,
`engine/src/db.rs`, `engine/src/queries.rs`, `engine/src/rules.rs`. **Today:** `calls.id`
is the primary key alone and every child table keys on `call_id`. **Change:** primary key
`(org_id, id)`; child tables gain `org_id`; every join and purge carries it; migration
copies rows, verified by row counts before and after. **Acceptance:** WHEN two orgs hold a
call with the same id THEN both rows exist and neither org's query sees the other's.
**Must not:** lose a row in migration; widen a query across orgs.

**Files (as built):** `engine/migrations/0005_call_org_key.sql` (new),
`engine/src/db.rs`, `engine/src/queries.rs`, `engine/src/rules.rs`, `engine/src/sync.rs`
(one call site) — and four the register did not list, because the key reaches further than
the engine: `engine/src/server.rs` and `engine/src/jobs.rs` (`/api/calls/{id}` takes
`?org=`; label and synthesize requests are stamped with the request's org; ask carries
it), `engine/src/import.rs` (S-102's refusal removed), the brain
(`label.py`, `ask.py`, `synth.py`, `daily.py`), and the UI (`api.ts`, `CallTable.tsx`,
`CallDrawer.tsx`). Tests: `engine/tests/db.rs` (+4), `server.rs` (+3), `rules.rs` (+1),
`jobs.rs` (+1), `import.rs` (one rewritten), `brain/tests/test_schema.py` (new, 3),
`test_label.py` (+5), `test_synth.py` (+1), `test_ask.py` (+1).

**The migration.** `calls` is rebuilt with `PRIMARY KEY (org_id, id)`: same columns, same
order, no column gains a NOT NULL, so the copy cannot refuse a row. The row count is taken
before and compared after through a temp table with a `CHECK`; a mismatch fails the
migration and rolls the file back to the schema it had. `tool_calls`, `pattern_labels`
and `pattern_matches` gain `org_id` in place (`ADD COLUMN`, nothing copied): a tool call
takes its call's org, a label or match takes its pattern's and falls back to its call's.
A child whose call was already gone keeps a NULL org and is taken by the next purge, as it
always would have been. Three `BEFORE INSERT` triggers refuse a child row with no org.

**Breaks:** each on the working tree, restored from a copy.

| # | break | went red |
|---|---|---|
| 1 | the tool-failure join in `queries.rs` on the id alone | `neither_org_sees_the_others_call_of_the_same_id` |
| 2 | the purge's orphan sweep on the id alone | `a_purge_in_one_org_neither_takes_nor_is_stopped_by_anothers_call_of_the_same_id` |
| 3 | the migration's copy drops one row | `a_database_from_before_the_key_changed_keeps_every_row` (`CHECK constraint failed: same = 1`, and the database does not open) |
| 4 | the tool join in `rules.rs` on the id alone | `a_rule_reads_the_tool_calls_of_its_own_orgs_call_and_no_one_elses` |

**Verified:** `cargo test -q` 452 passed over 24 suites, clippy clean; `uv run pytest -q`
288 passed (278 before); `pnpm build` clean, `pnpm test` 61 passed.

**Learned:**

**(a) The key's biggest reader was not in the file list.** The brain reads calls by bare
id in three commands (`label`, `ask`, `synthesize`), over a connection of its own. With
the engine's half done and nothing else, two orgs holding one id meant a model was handed
whichever org's transcript SQLite returned last — the Must-not ("widen a query across
orgs") broken by the step that states it. The brain now reads `WHERE id IN (…) AND
org_id = ?`, the engine always says which org, and a request that names none is answered
only while every id in it has one holder; an id with two is refused in `prepare`, before
a price is printed.

**(b) The org a brain job reads is the URL's, not the body's.** `POST
/api/patterns/label?org=1` with `"org_id": 99` in the body is stamped 1. Synthesize
always carried `org_id` in its body and nothing compared it with the `?org=` the job was
billed to; it is overwritten the same way now.

**(c) `/api/calls/{id}` could not stay a one-argument question.** It takes `?org=`. Without
it the id is looked up, and answered when exactly one org holds it — every existing
caller, and every id a UUID-issuing provider hands out. When two do it is a 400 naming
the fix, because the only other answers are "the first one" and "the last one" and each
is another client's transcript half the time. The UI sends the row's org.

**(d) NULL on a child means orphan, so a forgotten org had to be loud.** The purge deletes
a child row whose own org no longer holds its call; `NOT EXISTS` makes a NULL org match
nothing and go, which is right for the rows the migration could not place and would be
silent data loss for a writer that forgot the column — a label that was paid for, deleted
at the next sync. `ADD COLUMN` cannot be `NOT NULL` without a default, and a default org is
the bug, so the refusal is a trigger. `brain/tests/test_schema.py` applies the engine's
real migrations and writes through the brain's authorised connection, because every other
brain test builds its tables by hand and would never have met one.

**(e) S-102's refusal is gone, as S-102 said it would be.** An import whose id another org
holds now lands beside it. `Db::call_org` had no other caller and was removed.

**Not done:**
- **`assistants.id` and `tools.id` are still keys on their own**, with the same
  `INSERT OR REPLACE`. Two orgs with one assistant id move the row exactly as calls did.
  The step names calls; this needs its own.
- **The "Data model" block at the top of this file still shows the old key.** It is outside
  this step's entry and was left for whoever owns that section.
- **No real-brain run.** The engine↔brain contract change (`org_id` on label and ask) is
  covered on each side by its own suite and by `test_schema.py`, not by a job that spawns
  the real brain: that needs a model key.

### S-105 — `cost_vapi` becomes `cost_platform` `[Rust]` ☑
**PR:** one. **Depends on:** S-101. **Files:** migration, `db.rs`, `queries.rs`,
`extract.rs`, `ui/src`. **Today:** a provider's name is a column name, read by
`queries.rs` and the UI — a standing breach of D-13. **Change:** `ALTER TABLE … RENAME
COLUMN`; API field renamed; UI label "Platform fee". **Acceptance:** `grep -ri vapi
engine/src/queries.rs ui/src` returns nothing but connector labels. **Must not:** change a
number on any chart.

**Files (as built):** `engine/migrations/0006_cost_platform.sql` (new: one `ALTER TABLE …
RENAME COLUMN`), `engine/src/db.rs`, `engine/src/queries.rs`, `engine/src/extract.rs`,
`engine/src/import.rs` (the field S-102 already called `cost_platform` in the file format
now lands in a column of the same name), and in `ui/src`: `api.ts`, `charts/Pack.tsx`,
`charts/Analysis.tsx`, `CallDrawer.tsx`, `Settings.tsx`, `App.tsx`, `groups.ts`,
`pdf/calls.ts`. Tests: the call sites in `engine/tests/{server,extract,import}.rs`, and
the upgrade test in `engine/tests/db.rs`, which now starts from a version-4 file with a
`cost_vapi` of 0.05 and reads it back as `cost_platform`.

**Verified:** `grep -ri vapi engine/src/queries.rs ui/src` returns one line of product
code, `Settings.tsx`'s `vapi: 'Vapi'` label, plus the fixture in `Settings.test.tsx`.
`cargo test -q` 452 passed, clippy clean; `pnpm build` clean, `pnpm test` 61 passed;
`uv run pytest -q` 288 passed (the brain never read the column, and `test_schema.py`
applies this migration too). The cost-stack test
(`the_cost_breakdown_and_the_tokens_sum_across_the_selection`) passes with only its field
name edited: the six slices still add up to `cost`.

**Learned:**
- **The acceptance grep was mostly about sentences, not the column.** One field and one
  legend entry carried the column name; twenty-odd lines of copy and comments carried the
  provider's — "Vapi returned no transcript for this call" is as much a provider
  assumption in the UI as a column is, and wrong the first time a `file` org opens a
  drawer. They now say "the provider" or state the fact without an actor ("No transcript
  was reported for this call").
- **The legend entry is `platform fee`, lower case,** beside `llm`, `tts`, `stt`,
  `transport`, `analysis`. The step says "Platform fee"; every other slice label is lower
  case and one capital in a legend reads as a different kind of thing. Same colour slot
  (`--s-4`), same position in the stack: the colour follows the entity.
- **The API field is renamed with no alias.** `totals.cost_platform`, `per_bucket[].
  cost_platform` and the call detail's `cost_platform` replace `cost_vapi` outright. The
  UI ships in the same binary; an outside script reading `cost_vapi` now reads nothing.

**Not done:**
- **The recording link still says "at the provider".** For a `file` org the URL is
  wherever the file said. S-142 owns per-source wording.
- **`CallDrawer.tsx` still parses `Speaker: line` rows and reads `slim`** (S-110).

### S-106 — A provider's words stay in a provider's files `[Rust]` ☑
**PR:** one. **Depends on:** S-105. **Files:** `engine/tests/vocabulary.rs` (new),
`brain/tests/`. **Today:** Must-never #6 is a sentence. **Change:** a table of
`provider → (its files, its words)`; a tree walk failing when a word appears outside its
files in `engine/src`, `brain/src`, `brain/baml_src`, `ui/src`; synthetic tests on the
rule itself (S-72's lesson). **Acceptance:** adding `"endedReason"` to `queries.rs` fails
the suite. **Must not:** pass by listing exceptions without a reason beside each.

**Files (as built):** `engine/tests/vocabulary.rs` (new, 10 tests),
`brain/tests/test_vocabulary.py` (new, 8 tests). To get the tree to pass:
`engine/src/secrets.rs` and `engine/src/sources/{mod,vapi,file}.rs` (the override variable
for an org's key is declared by its provider — `Kind.env` — instead of being a `"vapi"`
arm in `secrets::env_var`), and comments reworded in `engine/src/{server,sync,queries,
lib,rules,db,schedule,jev}.rs` and `ui/src/{api.ts,series.ts,charts/Analysis.tsx,
charts/EndedGroups.tsx}`.

**The rule as built.** One table: provider → its files, its words. A word is either the
provider's name, matched in any case (so `Vapi`, `vapi::`, `VAPI_API_KEY` and `cost_vapi`
are all one word), or a key of its JSON or one of its ended-reason codes, matched exactly
(so `ended_reason` and `transferred` are not `endedReason` and `transferCall`). The walk
covers `engine/src`, `brain/src`, `brain/baml_src`, `ui/src` — code, strings and comments
alike — and a breach is reported as `file:line says "word", which is vapi's`.

**Exceptions: eight, each a fragment of a line with its reason beside it.** Four are
permanent (the two `pub mod` declarations, the registry in `sources/mod.rs` naming the
module, the connector's display label in `Settings.tsx`). Four are debts with a step's
name on them: two for `server.rs`'s test-connection handler (S-109, which removes them),
one for two lines of `--help` text in `cli.rs` (S-160), one for a field description in
`rule.baml` (S-153). A test
fails an exception with no reason, one whose fragment is no longer on any line of its
file, and one short enough to excuse anything.

**Breaks:**

| # | break | went red |
|---|---|---|
| 1 | `// row.get("endedReason")` added to `engine/src/queries.rs` | `no_providers_word_is_outside_that_providers_files`: `engine/src/queries.rs:10 says "endedReason", which is vapi's` |
| 2 | `# what Vapi made of the call` added to `brain/src/graphify_brain/label.py` | the same engine test, and `test_no_providers_word_is_in_the_brain` under `uv run pytest` |

**Verified:** `cargo test -q` 462 passed over 25 suites, clippy clean; `uv run pytest -q`
296 passed; `pnpm build` clean, `pnpm test` 61 passed. `engine/tests/outbound.rs` unedited.

**Learned:**
- **A word list has to be proved against the provider's own files.** The first draft
  listed `messagesOpenAIFormatted`, `forwardedPhoneNumber` and `pipeline-error` from
  memory of the API; none of them is anywhere in this tree, so they guarded nothing and
  read as coverage. `the_walk_reads_the_tree_and_the_words_are_real` requires every listed
  word to appear in one of its provider's files — a word the extractor does not read
  cannot leak out of it.
- **Comments had to count, and that is where almost all of it was.** After S-105 the only
  provider word in *code* outside the provider's files was the `"vapi"` arm in
  `secrets::env_var` and the test-connection handler. Twenty-odd comments explained
  normalised rows as "what Vapi returns". Those are how the next column gets named.
- **The brain needed no table of its own.** It has no provider, so no file of its own may
  say one; its test reads the word list out of the Rust file between two markers and
  fails if it parses to fewer than twenty.
- **A provider with no vocabulary still has to be accounted for.** `file` is in
  `NO_VOCABULARY` with its reason; a third provider added to `sources::PROVIDERS` fails
  `the_table_covers_every_provider_this_build_knows` until someone decides which it is.

**Not done:**
- **`engine/tests/`, `docs/` and the README are not walked.** Tests name the provider
  they fixture; the step's four directories are product source.
- **UI test files are skipped** (`*.test.*`), for the same reason, stated in `skipped()`.
- **The file list is three top-level files until S-107 moves them.**

### S-107 — Connectors live under `engine/src/sources/<provider>/` `[Rust]` ☐
**PR:** one. **Depends on:** S-106. **Change:** `vapi.rs`, `extract.rs`,
`ended_reason.rs` move to `sources/vapi/{client,extract,ended}.rs`; `outbound.rs` and
`vocabulary.rs` lists follow; re-exports keep test imports stable for one release.
**Acceptance:** suites green with only paths edited. **Must not:** change a line of logic
in a moved file.

**Left open by the WS-A run (2026-12-28), on one question for the owner.** Moving the
client to `sources/vapi/client.rs` cannot be done without editing
`engine/tests/outbound.rs`: its `DATA_CONNECTORS` list names the file by path
(`["vapi.rs"]`), and a client at a new path is an `Ordinary` file naming `reqwest`, which
fails. This step says "`outbound.rs` … lists follow"; the instruction this run was given
says the GET-only test "must keep passing unedited"; and the list's own comment says
"This list does not move: it is the one that protects somebody else's data." **The
question: may `DATA_CONNECTORS` change from `["vapi.rs"]` to
`["sources/vapi/client.rs"]` — one string, nothing else in that file — as part of this
step?** If yes, the step is mechanical (three `git mv`, re-exports in `lib.rs`, the file
list in `vocabulary.rs`). Nothing else in WS-A depends on it; S-108 to S-110 were built
on the files where they are.

### S-108 — What a source can and cannot report `[Rust]` ☑
**PR:** one. **Depends on:** S-103. **Change:** `Source::reports() -> &'static [Field]`
(an enum over the normalised columns); `GET /api/sources` carries it; a conformance test
asserts a connector never fills a column it does not declare and that a declared column is
non-NULL on its fixture. **Acceptance:** Twilio (when it exists) declares no transcript
and the API says so. **Must not:** let a capability stand in for a value — a declared
column may still be NULL on a given call.

**Files (as built):** `engine/src/source.rs` (`Field`, `Source::reports`),
`engine/src/sources/{mod,vapi,file}.rs` (`Kind.reports`), `engine/tests/reports.rs` (new,
9 tests), `engine/tests/server.rs` (+1), `engine/tests/source.rs` (the fake source gains
the method), `ui/src/api.ts` (the `Source` type gains `reports`).

**As built.** `Field` is one variant per column of `calls` a source may fill — every
column except `id`, `org_id` and `synced_at` — made by one macro from one list, so the
variant, the column name and the "does this row have it" check cannot disagree.
`Vapi` reports `Field::ALL`; `file` reports the 35 that `graphify.call/v1` has a key for
and not the four component latencies, `turn_latencies` or `slim`. `GET /api/sources`
carries the list as column names.

**Breaks:**

| # | break | went red |
|---|---|---|
| 1 | `file` stops declaring `summary` | `no_source_fills_a_column_it_did_not_declare`: `file filled columns it does not declare: ["summary"]` |
| 2 | `file` declares `slim` | `every_column_a_source_declares_is_filled_on_its_fixture`: `file declares columns its fixture never fills: ["slim"]` |

**Verified:** `cargo test -q` 472 passed over 26 suites, clippy clean; `pnpm build` clean,
`pnpm test` 61 passed.

**Learned:**
- **The acceptance cannot be met yet and is tested on a source that does not exist.**
  "Twilio declares no transcript and the API says so" needs a Twilio.
  `a_source_that_declares_no_transcript_is_caught_handing_one_over` runs the same rule
  over a made-up telephony declaration; `file` is the real source that declares less than
  everything, and the API test reads its list.
- **`Field` is held to the table, not to the struct.** `the_fields_are_the_columns_of_calls`
  reads `pragma_table_info('calls')` from a migrated database and compares, in order. A
  column added by a migration with no `Field` beside it fails there.
- **The existing guard caught the first draft.** The variant for `ended_reason` was
  `EndedReason`, and `the_seam_names_no_platform_and_no_client` refuses that spelling in
  `source.rs` in any case, because it is one provider's key. The variant is `WhyEnded`;
  the guard was not narrowed.
- **One real fixture call fills all 41 columns for Vapi.** A second, padded call was
  drafted to cover gaps and deleted when the first turned out to have none.

**Not done:**
- **Nothing reads `reports` yet.** The UI type carries it; "not reported by this source"
  as a chart state is S-142.
- **`tool_calls` rows and the catalog are not declared**, only `calls` columns. A source
  with no tools hands back none and nothing says so ahead of time.
- **The conformance test runs each source's row-building function on fixture text, not
  `Source::calls`.** `File::calls` returns nothing by design, and the wire path is
  `tests/vapi.rs`'s.

### S-109 — "Test connection" goes through the seam `[Rust]` ☑
**PR:** one. **Depends on:** S-103. **Change:** `Source::check()` — one cheap read per
provider; `server.rs` stops naming `vapi`. **Must not:** make a call that costs money or
a model call (S-74 #7).

**Files (as built):** `engine/src/source.rs` (`Source::check`, `Checked`, `Probe`),
`engine/src/sources/{mod,vapi,file}.rs` (`open_at`, `Vapi::stored_at`, the two
implementations), `engine/src/server.rs` (the handler; `vapi_base` → `source_base`),
`engine/tests/source.rs` (+4), `engine/tests/server.rs` (+2, and `with_vapi_base` →
`with_source_base` at its one call site), `engine/tests/vocabulary.rs` (the two
`server.rs` exceptions deleted).

**As built.** `check()` returns a future that borrows nothing and is `Send`: the handler
opens the source and takes the question while it holds the database, lets go, then waits.
Vapi's check is the read it always was — one `GET /assistant`, no retry. `file`'s check is
an error, not an empty success. The response is unchanged: `{ok, assistants}` or
`{ok: false, error}`. `grep -i vapi engine/src/server.rs` returns nothing.

**Breaks:**

| # | break | went red |
|---|---|---|
| 1 | the check retries twice | `a_check_that_fails_is_not_tried_again` |
| 2 | the handler's "this source takes no key" refusal switched off | `a_file_org_holds_no_key_and_borrows_none` |
| 3 | a comment naming the provider added to `server.rs` | `no_providers_word_is_outside_that_providers_files` |

One break did **not** go red and is recorded for that: making `open_at` hand an unknown
provider the first provider's source. `testing_an_org_whose_provider_nobody_knows_asks_no_one`
still passed, because the handler's key-less refusal answers 400 before the source is
opened. The test is true of the route and is guarded twice; it does not by itself prove
the registry's refusal, which `an_org_whose_provider_nobody_knows_gets_no_source` (S-101)
does.

**Verified:** `cargo test -q` 478 passed over 26 suites, clippy clean.
`engine/tests/outbound.rs` unedited: the request still leaves from `vapi.rs`.

**Learned:**
- **The seam's futures could not be awaited from a handler.** `Pending` is deliberately
  not `Send` (`sync` runs a source on the thread that holds the database), and axum needs
  a handler's future to be. Rather than loosen `Pending` for every method, `check` alone
  returns an owned, `Send` future — a source clones its address and key into it. A test
  asserts the bound on the type.
- **The mock address had been a provider's name in `App`.** `with_vapi_base` became
  `with_source_base`, an `Option`: `None` is every source's own address, and only the
  tests pass one.
- **A missing key's message is now the source's.** `POST /api/orgs/{id}/test` on a keyed
  org with nothing stored used to answer 400 "this org has no Vapi key"; it answers 400
  with what `sync` has always said: "no Vapi key for org acme: set VAPI_API_KEY or store
  one via the API". Same status, one sentence instead of two to keep in step.
- **A 5xx from a check says "kept failing after 0 retries" and not the status.** That is
  `vapi.rs`'s existing message and was left alone; the new test asserts what it says.

**Not done:**
- **`Checked` counts assistants because that is what the screen prints.** A provider
  with no assistants answers 0; whether the settings screen should then say "0
  assistants" or something else is that connector's step.
- **`source_base` is used by this one route.** Nothing else in the server opens a source;
  `sync` is the CLI's.

### S-110 — The drawer's timeline is ours `[Rust]` ☑
**PR:** one. **Depends on:** S-104. **Change:** `slim` v2: a normalised
`timeline[] = {at_s, role: user|agent|tool_call|tool_result|system, text, name, failed}`
written by every source; the call drawer reads it and nothing provider-shaped.
**Must not:** store a key nobody named (S-48); store caller PII with no reader.

**Files (as built):** `engine/src/timeline.rs` (new: `Event`, `Role`, `slim`, `stored`,
`from_columns`), `engine/src/extract.rs` (v1's allowlist replaced by `timeline()`),
`engine/src/import.rs` (a record's `slim`), `engine/src/queries.rs` (`CallDetail.timeline`
replaces `CallDetail.slim`), `engine/src/rules.rs` (`turns` and `Side` visible to the
crate), `engine/src/sources/file.rs` (declares `slim`), `ui/src/timeline.ts` (new),
`ui/src/CallDrawer.tsx`, `ui/src/api.ts`. Tests: `engine/tests/timeline.rs` (new, 7),
`engine/tests/extract.rs` (the seven v1 blob tests rewritten as eight for v2),
`engine/tests/server.rs` (one rewritten, +1), `ui/src/timeline.test.ts` (new, 9).

**As built.** `slim` is `{"v":2,"timeline":[…]}` and nothing else. Every event has all
five keys, `null` where the source had nothing; a sixth key, an unknown role or another
version makes the blob unreadable as a timeline rather than partly trusted.
- **Vapi** builds it from the call's messages in order: `user` and `bot` speech with
  their times, each tool call with the outcome its `tool_calls` row already worked out,
  each result as the 500-character excerpt. The system message is not on it.
- **`file`** builds it from the record's turns and tool calls.
- **`GET /api/calls/{id}`** returns `timeline` and no longer returns `slim`. A row with no
  v2 blob — every call synced before this step — gets a timeline made from its
  `transcript` and `tool_calls` at read time, so nothing needs a re-sync to open.
- **The drawer** draws its tool calls and its transcript from `timeline`. Its own
  `Speaker: line` parser is deleted; the rule engine's is the only one left, and
  `timeline.rs` calls it.

**No migration.** The column and its type are unchanged and old rows are left as they
are; `engine/tests/server.rs` serves one holding a v1 blob and checks none of it comes
back.

**Breaks:**

| # | break | went red |
|---|---|---|
| 1 | a message role nobody named is stored as `system` | `a_field_nobody_has_heard_of_does_not_survive`, `the_system_prompt_is_not_on_the_call`, `the_timeline_is_the_call_in_order_and_in_our_words` |
| 2 | `stored` reads any version | `anything_that_is_not_this_versions_timeline_is_not_read_as_one` |
| 3 | an event may carry a sixth key | the same |
| 4 | the API ignores the stored timeline | `a_stored_timeline_is_served_as_it_was_written` |

**Verified:** `cargo test -q` 487 passed over 27 suites, clippy clean; `uv run pytest -q`
296 passed; `pnpm build` clean, `pnpm test` 70 passed, oxlint clean.

**Learned:**
- **The drawer never read `slim`.** It read the `transcript` column and the
  `tool_calls` rows, and parsed the transcript with a copy of the rule engine's parser.
  The blob was stored, served whole by the API, and read by nothing. So "the drawer reads
  it" was the first reader the column has had.
- **v2 stores less than v1, on purpose, and that is the one thing here that cannot be
  taken back for a call the provider has since aged out.** v1 kept `analysis`, `costs`,
  `destination`, `transcript`, and under `artifact` the messages, `performanceMetrics`,
  `assistantActivations` and three recording URLs. Every one of those is either a column
  already or had no reader. The Must-not is "store a key nobody named", and v2 names
  five. What is no longer kept anywhere: the per-line `costs` array, the hash of the
  system prompt on each call, the full text of a tool result past 500 characters, and
  per-message `endTime`/`duration`. Rows already written keep their v1 blob untouched.
- **"No messages reported" is NULL, not `[]`.** A call with no artifact, or a record that
  said nothing of what happened, has no `slim`; a message list that is there and empty
  has an empty timeline. `what_the_file_did_not_say_is_null_and_never_zero` (S-102) caught
  the first draft writing an empty timeline for a bare record.
- **A transcript has no times, so the fallback cannot interleave.** A timeline made from
  columns is speech in order, then tool calls in order. Only a source that reports a time
  per message gets a true order, and that is stated in `from_columns`.
- **The speaker label changed.** The drawer printed whatever word headed the line ("AI",
  "User"). It prints the role's word now: "Agent", "User", "System".

**Not done:**
- **The drawer still draws two lists** (tool calls, then transcript) rather than one
  interleaved timeline with times. The data now supports it; the layout is a design
  change and was not asked for.
- **`CallDetail` still carries `transcript` and `tool_call_rows`.** The drawer no longer
  reads them; the CSV/PDF paths and outside readers may, so they were left.
- **Not seen in a browser.** `pnpm build` and the unit tests pass; nobody opened a drawer
  against a running engine in this run.
- **The Slimming rule section (D-12) near the top of this file still describes v1.** It
  is outside this step's entry.

---

## WS-B — Provider connectors `[Rust]`

Each is one PR with: the client file on `DATA_CONNECTORS`, its extract and ended-reason
map, a scrubbed fixture from the owner's probe, the conformance tests of S-108, a wire
test that every request is a GET and none names an audio path, and a "missing is NULL"
test per numeric column.

### S-120 — ElevenLabs Agents ☐ (built from the vendor's SDK and green; never run against the live service; the probe has not been run)
**Depends on:** S-101, S-103, probe. **Research:** verified from the vendor SDK (above);
`page_size` cap and the audio path are to be confirmed by the probe. **Change:**
`GET /v1/convai/conversations` paged by `cursor` with `call_start_after_unix` for
`since`, then one `GET /v1/convai/conversations/{id}` per new conversation (N+1, bounded
by `--last`, retried like Vapi). Times from unix seconds. `termination_reason` → groups.
`cost` (credits) is not dollars and stays out of `cost`; `cost_fiat` fills it when
present. **Must not:** call the same paths' `DELETE` / `POST` (the SDK has both); fetch
audio.

**Why the box is still empty.** The connector is built, registered and green, and **it
has never been run against the live service**: there was no key on the build machine,
none was asked for, and no request was made to the vendor's API. Three things in the
lines above are therefore not met as they are written, and each is the owner's to
accept or send back:

1. **The probe.** The step depends on one recorded read of a real account. There is
   none. This run (2026-12-28) was told to take the API's shape from the vendor's
   published SDK instead, and to say so in every place the connector is named. The
   fixture is hand-written from the SDK's types and its first key says so.
   `docs/connectors.md` records this as an exception to its probe rule, not as a
   precedent.
2. **"`termination_reason` → groups"** is built as far as the evidence goes and no
   further. The reason is stored verbatim and a conversation that has one always gets
   one of the eleven groups — but the group is not read from the reason's wording. The
   SDK types the reason as a plain string, and neither it nor the vendor's OpenAPI
   document lists one value it can take. A table from reasons to groups would have been
   a table of guesses, so there is none; what decides the group is under "As built".
3. **"`cost` (credits) … stays out of `cost`"** was written before S-144 gave `cost` a
   unit. As built, and as this run was instructed: a fiat amount fills `cost` with
   `cost_currency` = `USD`; with no fiat amount the credits fill it with
   `cost_currency` = `credits`; nothing is converted, and a credit amount is never in a
   dollar sum (S-144 keeps them apart).

Everything else in **Change** and **Must not** is built as written. The two things the
Research line left to the probe were settled from the same published sources instead:
the page cap is 100 ("Can not exceed 100, defaults to 30"), and the audio path is
`GET /v1/convai/conversations/{id}/audio`, which is never requested and named in no
source file.

**Where the shape was read.** Nothing below was seen in a response. It was read, as
data and without running any of it, in what the vendor publishes:

- the Python SDK **`elevenlabs` 2.86.0** from PyPI — `elevenlabs-2.86.0-py3-none-any.whl`,
  sha256 `e234102cc106d1194e41ae27f82003e6e3a33f0d103192c09370d8d8d9e6bb9a`, the digest
  PyPI's own index lists. Its `elevenlabs/` tree is byte for byte `src/elevenlabs/` of
  `elevenlabs/elevenlabs-python` at `dd5a38bf11cc691322a474df245dfa5c1625cd8c`, the commit
  the research table above names;
- as a second witness, the vendor's OpenAPI document, which turned out to be public in
  `elevenlabs/cli` at `ccbc3ddf0b2face5d736d78b61de143a57a9c15a`:
  `cli/elevenlabs/openapi0.json`, sha256
  `82f83be5a4690ecb3c4003ddc474efa5b90939d042a1daf590f7026ad9ae5b4b`. It agrees with the
  SDK on every fact in the table. `elevenlabs/elevenlabs-js` at `cfba5ca` was read too
  and added nothing: its wire tests hold placeholders, not recorded responses.

The vendor's documentation site was not reachable and was not read.

| Fact the connector relies on | File, under `elevenlabs/` in the package |
|---|---|
| The host, `https://api.elevenlabs.io` | `environment.py` (`PRODUCTION`) |
| The key travels in the header `xi-api-key` | `core/client_wrapper.py` |
| The environment variable `ELEVENLABS_API_KEY` | `base_client.py` |
| The list is `GET v1/convai/conversations`; its parameters `cursor`, `call_start_after_unix` (seconds), `page_size` ("Can not exceed 100, defaults to 30"); its default order, newest first by start time | `conversational_ai/conversations/raw_client.py`, `list` |
| The same path also takes a `POST`, and a conversation's path a `DELETE` — the pair **Must not** names | the same file |
| A page is `conversations`, `next_cursor`, `has_more`; a row carries `conversation_id` and `start_time_unix_secs` | `types/get_conversations_page_response_model.py`, `types/conversation_summary_response_model.py` |
| One conversation is `GET v1/convai/conversations/{conversation_id}`: `conversation_id`, `agent_id`, `version_id`, `status`, `metadata`, `transcript`, `analysis`; it has flags saying audio exists and no URL for it | the same `raw_client.py`, `get`; `types/get_conversation_response_model.py` |
| The audio is a download at `…/{conversation_id}/audio` | `conversational_ai/conversations/audio/raw_client.py` |
| `metadata`: `start_time_unix_secs`, `call_duration_secs`, `termination_reason` (a string, no listed values), `cost`, `cost_fiat` ("Total fiat cost of the conversation in USD"), `phone_call`; queue time is "excluded from call_duration_secs" | `types/conversation_history_metadata_common_model.py` |
| `cost` is "in credits" | `types/conversation_summary_response_model.py` |
| The telephone leg: `direction`, `phone_number_id`, `call_result` ∈ `answered`, `voicemail`, `busy`, `no_answer`, `failed` | `types/conversation_history_metadata_common_model_phone_call.py`, `types/call_result.py` |
| A turn: `role` ∈ `user`, `agent`; `message`; `tool_calls`; `tool_results`; `time_in_call_secs` | `types/conversation_history_transcript_response_model.py`, `…_response_model_role.py` |
| An invocation: `request_id`, `tool_name`, `params_as_json`. A result: `request_id`, `tool_name`, `result_value`, `is_error` | `types/conversation_history_transcript_tool_call_common_model_output.py`, `…_other_tools_result_common_model.py`, `…_system_tool_result_common_model_output.py` |
| What a built-in tool did, in `result.result_type`: `end_call_success`, `voicemail_detection_success`, `transfer_to_number_…_success` (with `transfer_number`), `transfer_to_number_error`, and a hand-off between agents | `types/conversation_history_transcript_system_tool_result_common_model_output_result.py` |
| The analysis: `call_successful` ∈ `success`, `failure`, `unknown`; `transcript_summary`; `data_collection_results` (name → `value`, `rationale`) | `types/conversation_history_analysis_common_model.py`, `types/data_collection_result_common_model.py`, `types/evaluation_success_result.py` |
| The agents list, `GET v1/convai/agents`, `page_size` ≤ 100 → `agents` | `conversational_ai/agents/raw_client.py`, `types/get_agents_page_response_model.py` |

**Files (as built):** `engine/src/sources/elevenlabs/client.rs` (new: the client, on
`DATA_CONNECTORS`), `engine/src/sources/elevenlabs/record.rs` (new: the mapping),
`engine/src/sources/elevenlabs/mod.rs` (new: the `Source`, its `KIND` and what it
reports), `engine/src/sources/mod.rs` (the module, one more name on `PROVIDERS` and
`KINDS`, one arm in `open_at`), `engine/tests/elevenlabs.rs` (new, 55 tests),
`engine/tests/fixtures/elevenlabs_synthetic.json` (new, hand-written),
`engine/tests/outbound.rs` (`DATA_CONNECTORS` gains the client; nothing removed),
`engine/tests/vocabulary.rs` (a row, two registry exceptions), `engine/tests/reports.rs`
(a sample), `engine/tests/positioning.rs` (`elevenlabs` leaves `PLANNED` for a new
`UNPROVEN` list with a rule of its own), `engine/tests/catalog.rs` and
`engine/tests/doctor.rs` (one test each had assumed two providers), `engine/Cargo.toml`
(the description), `README.md`, `.claude/CLAUDE.md`, `docs/connectors.md`. No migration
(none was needed; 0009 is not used), no dependency, and no change to `source.rs`,
`sync.rs`, the brain or the UI.

**As built.**

- **Three requests, all GET.** The conversations list, one conversation, and the first
  page of agents (only for "Test connection"). The key is in `xi-api-key`, marked
  sensitive, and formatted into nothing. Redirects are not followed: unlike
  `Authorization`, a header of the platform's own is carried along to wherever a
  redirect points, so an answer that points elsewhere is an error instead. An error
  names the verb, the path and the status, and for a request that never arrived the
  transport's own cause with the address taken out. 429 and 5xx are retried with a
  doubling pause, five times from 500 ms, as the first connector does; nothing else is.
- **The walk.** `page_size` is the smaller of 100 and what is still wanted; `--last`
  bounds the rows read and so the conversations asked for. The walk ends when the page
  says there is no more, is empty, hands over no cursor, or hands back the cursor it was
  asked with. `since` goes out as `call_start_after_unix` in whole seconds. Whether that
  bound includes its own second is not said anywhere, so "strictly after" is decided
  here, twice: on the list row, which saves the request, and on the conversation, which
  is what is stored. Then one GET per new conversation, in turn. A conversation listed
  twice is asked for once; an answer about some other conversation is refused; a
  conversation that is refused fails the read rather than being skipped. Newest first,
  at most `last`. An id is sent as one percent-encoded path segment, and `""`, `.` and
  `..` are refused before anything is sent.
- **The columns** (21 declared, each from a key in the table above): `id` ←
  `conversation_id`; `created_at` and `started_at` ← `metadata.start_time_unix_secs`,
  the only instant the platform gives and the one its list sorts by; `assistant_id` ←
  `agent_id`; `assistant_version` ← `version_id`; `phone_number_id` and `call_type` ←
  the telephone leg's `phone_number_id` and `direction`; `status`; `duration_s` ←
  `call_duration_secs`; `ended_reason` ← `termination_reason`, verbatim, an empty one
  being none; `success_eval` ← `call_successful`, verbatim; `summary` ←
  `transcript_summary`; `structured` ← the collected values, by name, without the
  model's rationale; `transcript` ← each `user` / `agent` turn that says something,
  through `source::line`; `slim` ← the S-110 timeline, by allowlist; one `tool_calls`
  row per invocation, beside the result with the same `request_id`.
- **The group.** No reason, no group. With a reason: `customer` when the telephone leg
  was `busy`, `no_answer` or `voicemail`, or the agent's voicemail detection is on
  record as having fired; otherwise `assistant` when the agent's own end-of-call tool is
  on record as having run; otherwise `other`.
- **Transfers.** `transferred` is true when a transfer to a number is on record as
  having succeeded, with the number as `transfer_destination`. It is never false: a
  conversation can be handed on by means this does not read. A hand-off from one agent
  to another is not a transfer.
- **NULL, never 0.** No transcript is no tool count; invocations with no outcome among
  them is no failure count; a number that is absent, or negative, is absent.
- **Registration.** Provider `elevenlabs`, one secret of that name, the environment
  variable above winning over the store, `catalog: false`, no per-turn reader.

**Declared as never reported, and why** (22 columns; `graphify doctor` prints them, and
the dashboard shows "—" with the reason): `ended_at` — a start plus a duration would
ignore queue time, which is in neither; `recording_url` — there is no URL, only a
download; `turns`, every `lat_*` column and both per-turn lists — a turn's metrics are a
map whose keys the SDK does not name; the six parts of a cost — the charging block is
typed and half of it is not described; the three token counts and `tts_characters` —
typed per model with a default of 0, so a zero cannot be told from "not measured".

**Breaks.** Each was made alone, the named tests run, and the file put back; the tree
was compared byte for byte afterwards. All 66 went red.

| # | break | went red |
|---|---|---|
| 1 | the client sends with a verb that is not GET | `a_connector_sends_only_what_its_role_allows` (outbound), `every_request_this_connector_makes_is_a_get` +31 |
| 2 | the client file is taken off `DATA_CONNECTORS` | `only_a_named_connector_reaches_out` |
| 3 | the `Source` file names the HTTP client | `only_a_named_connector_reaches_out` |
| 4 | a conversation's recording is asked for | `only_the_list_a_conversation_and_the_agents_are_ever_asked_for` +11 |
| 5 | the key is also put in the query string | `the_key_travels_in_its_own_header_and_nowhere_else` +3 |
| 6 | a refusal's error names the key | `no_error_ever_holds_the_key`, `a_refused_key_is_reported_over_the_api_without_the_key` +1 |
| 7 | a transport error keeps the address it was sent to | `no_error_ever_holds_the_key` |
| 8 | redirects are followed | `a_redirect_is_not_followed_so_the_key_reaches_no_other_host` |
| 9 | a 401 is retried like a 429 | `a_refused_key_is_an_error_said_once_and_without_the_key` +2 |
| 10 | a 5xx is not retried | `a_429_and_a_5xx_are_retried_and_the_next_answer_counts` +2 |
| 11 | the cursor is never sent | `the_list_is_walked_by_cursor_and_then_each_conversation_is_asked_for_once` +4 |
| 12 | a page may be asked to be larger than the cap | `a_page_is_never_asked_to_be_larger_than_the_cap` +1 |
| 13 | `has_more` is ignored | `a_list_that_says_it_is_done_is_believed` |
| 14 | a cursor that repeats is followed | `a_page_that_promises_more_and_cannot_deliver_ends_the_walk` |
| 15 | the ids `.` and `..` are sent | `an_id_that_is_not_a_segment_is_refused_without_a_request` |
| 16 | `since` is not sent to the list | `since_is_sent_in_unix_seconds_and_applied_strictly_here` +2 |
| 17 | `since` is applied as at-or-after | `since_is_sent_in_unix_seconds_and_applied_strictly_here`, the kit +5 |
| 18 | the result is not sorted | `the_result_is_newest_first_and_holds_each_conversation_once` |
| 19 | a conversation listed twice is asked for twice | `the_result_is_newest_first_and_holds_each_conversation_once` |
| 20 | an answer about another conversation is stored | `an_answer_about_another_conversation_is_refused` |
| 21 | the connection test retries | `a_check_that_fails_is_not_tried_again` |
| 22 | a missing duration is 0 (`unwrap_or(0.0)`) | `each_number_is_null_when_missing_and_zero_only_when_zero_was_sent` +1 |
| 23 | a missing cost is 0 credits | `each_number_is_null_when_missing_and_zero_only_when_zero_was_sent` +3 |
| 24 | no transcript is 0 tool calls (`unwrap_or(0)`) | `the_tool_counts_say_what_is_known_and_nothing_more` +1 |
| 25 | unknown tool outcomes are 0 failures | `the_tool_counts_say_what_is_known_and_nothing_more` +1 |
| 26 | a tool row with no time is at second 0 | `the_tool_counts_say_what_is_known_and_nothing_more` |
| 27 | credits are labelled dollars | `a_fiat_amount_is_dollars_and_credits_stay_credits` +2 |
| 28 | credits are converted to dollars | `a_fiat_amount_is_dollars_and_credits_stay_credits` +2 |
| 29 | a cost is handed over with no unit | `a_sync_stores_the_account_and_the_next_one_asks_only_for_what_is_newer` (S-144's refusal in `sync::store`) +2 |
| 30 | a fiat amount is labelled credits | `a_fiat_amount_is_dollars_and_credits_stay_credits` +3 |
| 31 | the fiat amount is ignored | `a_fiat_amount_is_dollars_and_credits_stay_credits` +3 |
| 32 | no transfer on record is `transferred = false` | `a_transfer_is_true_only_when_one_is_on_record_as_having_succeeded` +1 |
| 33 | a transfer that failed counts as one | `a_transfer_is_true_only_when_one_is_on_record_as_having_succeeded` |
| 34 | a conversation with no reason still gets a group | `the_reason_is_kept_verbatim_and_the_group_comes_from_typed_evidence` +1 |
| 35 | a call nobody answered is not the customer's | `the_reason_is_kept_verbatim_and_the_group_comes_from_typed_evidence` |
| 36 | the agent's own hang-up is `other` | `the_reason_is_kept_verbatim_and_the_group_comes_from_typed_evidence` |
| 37 | an end is worked out from start + duration | `no_source_fills_a_column_it_did_not_declare` (reports) +2 |
| 38 | a declared column nothing fills | `every_column_a_source_declares_is_filled_on_its_fixture` (reports) +4 |
| 39 | a filled column is left off the declaration | `no_source_fills_a_column_it_did_not_declare` (reports) +2 |
| 40 | the provider has no sample behind its declaration | `every_provider_this_build_knows_has_a_fixture_behind_its_declaration` |
| 41 | a tool answer is kept whole | `a_tool_result_is_kept_as_an_excerpt` |
| 42 | a role nobody knows is given to the agent | `the_transcript_is_what_each_side_said_under_the_seams_labels` |
| 43 | collected data keeps the model's rationale | `collected_data_is_one_object_of_values` |
| 44 | nothing collected is an empty object | `collected_data_is_one_object_of_values` |
| 45 | instants are written without milliseconds | `a_start_in_unix_seconds_becomes_a_fixed_width_utc_instant`, the kit +4 |
| 46 | a tool with no result "did not fail" | `each_invocation_is_a_row_beside_the_result_that_answers_it` +2 |
| 47 | an empty reason is a reason | `the_reason_is_kept_verbatim_and_the_group_comes_from_typed_evidence` +2 |
| 48 | a negative amount is an amount | `each_number_is_null_when_missing_and_zero_only_when_zero_was_sent` |
| 49 | the environment variable is not read | `the_environment_supplies_the_key_under_the_vendors_own_variable` +1 |
| 50 | the fixture loses its "SYNTHETIC" label | `the_fixture_says_it_is_synthetic_and_was_never_seen_live` |
| 51 | a word of this platform in `engine/src/queries.rs` | `no_providers_word_is_outside_that_providers_files` |
| 52 | the platform's name in `ui/src/api.ts` | `no_providers_word_is_outside_that_providers_files` |
| 53 | a word of this platform in the brain | `no_providers_word_is_outside_that_providers_files`; brain: `test_no_providers_word_is_in_the_brain` |
| 54 | the row is taken out of the vocabulary table | `the_table_covers_every_provider_this_build_knows` |
| 55 | another platform's word in this connector's files | `no_providers_word_is_outside_that_providers_files` |
| 56 | `elevenlabs` is put back on `PLANNED` | `an_unproven_connector_is_one_this_build_has` +2 |
| 57 | the manifest does not name the source | `every_source_this_build_knows_is_named` |
| 58 | the manifest names it without the sentence | `nothing_claims_a_platform_this_build_cannot_read` |
| 59 | the README's row drops the sentence | `nothing_claims_a_platform_this_build_cannot_read` |
| 60 | the guide's bullet drops the sentence | `nothing_claims_a_platform_this_build_cannot_read` |
| 61 | `.claude/CLAUDE.md` drops the sentence | `nothing_claims_a_platform_this_build_cannot_read` |
| 62 | a platform this build cannot read is listed as unproven | `an_unproven_connector_is_one_this_build_has` +2 |
| 63 | the guide names a connector file that does not exist | `every_file_the_guide_names_exists` |
| 64 | the registry has no arm for the provider | `the_registry_opens_it_with_the_orgs_stored_key` +5 |
| 65 | `.claude/CLAUDE.md`'s first paragraph is left as it was | `every_source_this_build_knows_is_named` |
| 66 | the README's row and paragraph are taken out | `every_source_this_build_knows_is_named` |

**Verified (2026-12-28):** `cargo test -q` 737 passed, 0 failed, 46 suites; `cargo clippy
--all-targets -- -D warnings` clean; `pnpm build` clean and `pnpm test` 149 passed over
14 files; `uv run pytest -q` 315 passed.

**Run, as far as honesty allows.** The built binary, on a scratch database: `graphify
serve`, `POST /api/orgs` with provider `elevenlabs` → 201, a made-up key stored through
`PUT /api/orgs/1/secrets/elevenlabs` (the answer shows `last4` only; the key is in no
file of that directory in clear). The shipped binary has no way to aim a provider
anywhere but its real host — which is as it should be — so the sync itself was run
through the engine's library, with the one difference that the source was opened by
`sources::open_at` against a local mock serving the fixture: `synced 5 new, 5 total,
purged 0`, ten GETs and nothing else (the agents page, two list pages, five
conversations; then, on a second sync, two list pages carrying
`call_start_after_unix` and no conversation), `synced 0 new` the second time. Back on
the binary: `graphify doctor` names the org, its provider, its key as present, 5 calls,
and the 22 columns never reported; `GET /api/stats?org=1` gives `cost` 0.51 in dollars
(0.09 + 0.42) and beside it `cost_other` of 800 credits over two calls, with every
unreported figure `null`. **None of this is a run against the service.** It shows the
connector agrees with the fixture, and the fixture was written by the same hand from
the same reading of the SDK.

**Learned:**
- **Agreement between two published artifacts is still not a response.** The SDK and
  the OpenAPI document agree on every key used here, and both are generated from the
  same definition, so their agreement says the reading is right and nothing about the
  service. What a real account will settle first: whether `call_start_after_unix`
  includes its own second, what `termination_reason` actually says, and whether
  `cost_fiat` is present on current conversations.
- **The reason is free text, so the group came from somewhere else.** The published
  types enumerate how a telephone leg was answered and what each built-in tool did, and
  enumerate no reason. Mapping what is enumerated gives three honest groups; mapping
  the wording would have given eleven invented ones.
- **A key in a header of the platform's own follows a redirect.** The HTTP client drops
  `Authorization` when a redirect leaves the origin and keeps every other header —
  checked here with two local mocks. The first connector's bearer key was protected by
  that default; this one is protected by following no redirect at all.
- **"Strictly after" cannot be delegated to a bound nobody documents.** The filter is
  sent to save pages and applied again here. The cost is one re-read of the newest list
  page per sync and no conversation asked for twice.
- **A positioning rule had to be added, not relaxed.** `elevenlabs` could not stay on
  `PLANNED` ("not built" is now false) and taking it off would have let any sentence
  call it supported. `UNPROVEN` holds it to the one true sentence instead.

**Not done:**
- **No read of a real account**, and so no recorded fixture. Until there is one,
  `elevenlabs` stays on `UNPROVEN` and the sentence stays in every place that names it.
- **No table from reasons to groups** (see 2 above), and nothing for `metadata.error`.
- **Every invocation in a transcript is counted.** An invocation and its result each
  carry a `tool_has_been_called` flag, and a result an `is_blocked` one; both are typed
  and neither is described, so neither is read. Whether an invocation that was blocked
  should be a row is a question for a real transcript.
- **No catalog.** The agents list is read only to test a key, so assistants show by id,
  without a name, a prompt or tools. The connection test counts the first page of
  agents, at most 100, and needs that list to be readable by the key.
- **No regional host.** The SDK lists four other hosts, one per region, three of them
  named for data residency. Only the default is known here and there is nowhere to
  choose another, so an account that lives on one of those cannot be read.
- **A conversation is stored as it is first read and not read again** — the same as for
  the first connector. One synced while still in progress or being processed keeps that
  status and has no analysis.
- **Two conversations that start in the same second, one on each side of a sync**: the
  second is never asked for, because the cursor is a second.
- **The UI says `elevenlabs`**, the provider's id, where it says "Vapi" for the first,
  and has no notice that this connector is unproven: the vocabulary rule keeps the name
  out of the UI, and `Kind` has no field for either. One field would do both; it is
  shared with every other connector, so it was left for a step of its own.
- `graphify sync --help` still says "Pull calls from Vapi" (S-160's leftover);
  `docker-compose.yml` passes no `ELEVENLABS_API_KEY` through (the key can be stored in
  Settings); `graphify doctor` prints "a elevenlabs source".

### S-121 — Twilio Voice (the telephony leg) ☐ (built from the vendor's OpenAPI document and green; never run against the live service; the probe has not been run)
**Depends on:** S-101, S-103, S-108, probe. **Research:** verified from Twilio's OpenAPI.
**Change:** `GET …/Calls.json` paged by `next_page_uri`; RFC 2822 → RFC 3339; `duration`
string → `duration_s` (empty → NULL); `price` string → `cost_transport` only when
`price_unit` is USD, else NULL; `status` → groups. No transcript, tools, latency or
analysis: all NULL and declared so. **Must not:** fetch `Recordings` media; present a
Twilio org as an agent-analytics org without S-142's "not reported" state.

**Why the box is still empty.** The connector is built, registered and green, and **it
has never been run against the live service**: there was no account and no key on the
build machine, none was asked for, and no request was made to the vendor's API. Three
things in the lines above are therefore not met as they are written, and each is the
owner's to accept or send back:

1. **The probe.** The step depends on one recorded read of a real account. There is
   none. This run (2026-12-28) was told to take the API's shape from what the vendor
   publishes instead — its OpenAPI document and its helper library — and to say so in
   every place the connector is named. The three fixtures are hand-written from that
   document's schema, and the first key of each says so. `docs/connectors.md` records
   this beside S-120 and S-123 as an exception to its probe rule, not as a precedent.
2. **"`price` … only when `price_unit` is USD, else NULL"** was written before S-144
   gave a cost a unit. As built, and as this run was instructed: a price goes in with
   the unit the API states as its `cost_currency`, whatever ISO code that is. Nothing
   is converted, and S-144 keeps an amount that is not in dollars out of every dollar
   sum and shows it beside them. The amount fills `cost` as well as `cost_transport`:
   the engine reports an amount in another unit through `cost` alone (`cost_other`),
   so a euro account's charges would otherwise be stored and never shown. Which sign a
   charge has is said nowhere in words; what was made of that is "The cost" below.
3. **"`status` → groups"** is built as a reading of eight words, not from a
   definition. The document lists a call's statuses and defines none of them — it
   points at a page of the documentation site, which could not be opened. What each
   word was taken to mean is the table under "As built", and it is among the first
   things a real account should be held against.

Everything else in **Change** and **Must not** is built as written.

**Where the shape was read.** Nothing below was seen in a response. It was read, as
data and without running any of it, in what the vendor publishes:

- the vendor's OpenAPI repository **`twilio/twilio-oai`** at
  `a3e114330c3a24cf88118553ce9d4c69b7c0b67c`, the commit the research table above names.
  The repository's tag `2.13.0` points at it; the newest entry in its own `CHANGES.md`
  is 2.12.1, dated 2026-12-15. One file of it was used:
  `spec/json/twilio_api_v2010.json`, sha256
  `8f8e40c6f0e3c9bda98cacb0610316ac2f86ceb5ef4cb68486bb2f6c99e37f3b`;
- for the three things a document of this kind does not say — how a next page is asked
  for, where the pair is read from, whether a redirect is followed — the vendor's
  Python helper **`twilio` 9.14.1** from PyPI: `twilio-9.14.1-py2.py3-none-any.whl`,
  sha256 `cfb1e5bb411fb3784d4fb339be8dd90b8c4fdcedd80a3219724468eda2ce2cec`, the digest
  PyPI's own index lists.

The vendor's documentation site was not reachable and was not read.

| Fact the connector relies on | Where it was read |
|---|---|
| The host, `https://api.twilio.com` | `twilio_api_v2010.json`: `servers`, repeated on the path |
| The pair travels as HTTP Basic | the same: `securitySchemes.accountSid_authToken` (`http`, `basic`), which the operation's `security` names; in the helper, `twilio/base/client_base.py` (`auth = (username, password)`) |
| The list is `GET /2010-04-01/Accounts/{AccountSid}/Calls.json`, operation `ListCall`; `AccountSid` matches `^AC[0-9a-fA-F]{32}$` | the same file: `paths`, and the operation's parameters |
| The same path takes a `POST` (`CreateCall`: "Create a new outgoing call"), and one call's path a `POST` ("Initiates a call redirect or terminates a call") and a `DELETE` — none of which this connector can send | the same file: `paths` |
| `PageSize`: 1 to 1000, "The default is 50, and the maximum is 1000"; `PageToken`: "This is provided by the API"; `Page`: "simply for client state" | the same: the operation's parameters |
| `StartTime>`: "Only include calls that started on or after this date. Specify a date as `YYYY-MM-DD` in UTC"; in a URL it is written `StartTime%3E=` | the same: the parameter, and the `uri` of the example `readEmptyDatesGreater`. The helper sends the same name (`twilio/rest/api/v2010/account/call/__init__.py`) |
| A page is `calls` and `next_page_uri` — a path with its own query, or null — among other keys | the same: `ListCallResponse` and its five examples |
| The next page is a GET of the API's own host followed by `next_page_uri`, with nothing added | `twilio/base/page.py` (`next_page_url`, `next_page`), `twilio/base/domain.py` (`absolute_url`) |
| The vendor's own client does not follow a redirect | `twilio/base/client_base.py` (`allow_redirects: bool = False`) |
| The environment variables `TWILIO_ACCOUNT_SID` and `TWILIO_AUTH_TOKEN` | `twilio/base/client_base.py` |
| A call: `sid`, `date_created`, `start_time`, `end_time`, `duration`, `price`, `price_unit`, `status`, `direction`, `phone_number_sid` — each a string that may be null | `twilio_api_v2010.json`: the schema `api.v2010.account.call` |
| Dates are RFC 2822, in UTC. `start_time` is "Empty if the call has not yet been dialed"; `end_time` is "Empty if the call did not complete successfully" | the same schema (`format: date-time-rfc-2822`, and the descriptions) |
| `duration`: "The length of the call in seconds. This value is empty for busy, failed, unanswered, or ongoing calls." | the same schema |
| `price`: "The charge for this call, in the currency associated with the account. Populated after the call is completed. May not be immediately available. The price associated with a call only reflects the charge for connectivity." `price_unit`: an ISO currency code, "Always capitalized for calls." | the same schema |
| The sign of a price is stated nowhere. Every priced call in the document's examples — eleven of them — is below zero (`"-0.200"`, `"-0.03000"`); a recording's price in the same document is `0.04` and a usage record's `2192.84855` | the same file: the examples under the `Calls` paths, and a walk of every `price` in it (21 below zero, 4 above, 11 zero, 13 null) |
| The statuses `queued`, `ringing`, `in-progress`, `completed`, `busy`, `failed`, `no-answer`, `canceled` — listed, not defined | the same: `call_enum_status` |
| The directions: `inbound`; `outbound-api` "for calls initiated via the REST API"; `outbound-dial` "for calls initiated by a `<Dial>` verb"; `trunking-terminating` "for outgoing calls from your communications infrastructure to the PSTN"; `trunking-originating` "for incoming calls to your communications infrastructure from the PSTN" | the same schema: `direction` |
| `phone_number_sid`: "If the call was inbound, this is the SID of the IncomingPhoneNumber resource that received the call. If the call was outbound, it is the SID of the OutgoingCallerId resource from which the call was placed." | the same schema |
| A call's recordings are a resource of their own, `…/Calls/{CallSid}/Recordings.json`, listed on every call under `subresource_uris` | the same file: `paths`, and the schema |
| The account resource, `…/Accounts/{Sid}.json`, answers with the account's `auth_token` in its body | the same file: the schema `api.v2010.account` |

**What those sources do not say**, and what was done about each. These are what the
first read of a real account has to settle:

- **The order of the list.** Both worked examples are newest first; nothing states it.
  A first sync takes `--last` calls from the front of the list on that assumption. A
  sync with a `since` reads its whole range and assumes nothing. What is returned is
  sorted here either way.
- **How fine `StartTime>` goes.** The document says a day; the helper sends an instant,
  and one example sends two other date formats. The day is sent, which is right under
  every reading, and the cut to the instant is made here.
- **Whether a call that has not been dialled yet** (`start_time` empty) **is listed
  under `StartTime>`.** If it is not, a sync that sends the filter does not see it.
- **That a call never starts before the day it was created.** The filter is on the
  start and the cut is on the creation. Both examples have creation first and the
  schema has a call exist before it is dialled; nothing says it outright.
- **The sign of a price**, and **what each status means** (2 and 3 above).
- **That `duration` and `price` are always strings.** The schema says so. A number in
  their place would be read as absent, not guessed at.
- **How the account identifier is spelled in `next_page_uri`.** It is compared with the
  one stored without regard to case, since the schema takes its hexadecimal part in
  either.
- **Whether an account kept in another region answers on the default host.** The helper
  builds a host from an optional edge and region (`api.{edge}.{region}.twilio.com`).
  Only `api.twilio.com` is used here and there is nowhere to choose another.

**Files (as built):** `engine/src/twilio.rs` (new: the client, on `DATA_CONNECTORS`),
`engine/src/sources/twilio.rs` (new: the mapping, the `Source`, its `KIND` and what it
reports), `engine/src/lib.rs` (the module), `engine/src/sources/mod.rs` (the module, one
more name on `PROVIDERS` and `KINDS`, one arm in `open_at`), `engine/src/doctor.rs` (a
key is present when every secret the provider declares is; it had looked for one,
under the provider's name), `engine/tests/twilio.rs` (new, 49 tests),
`engine/tests/fixtures/twilio_calls_page_1.json`,
`engine/tests/fixtures/twilio_calls_page_2.json` and
`engine/tests/fixtures/twilio_calls_empty.json` (new, hand-written),
`engine/tests/outbound.rs` (`DATA_CONNECTORS` gains the client; nothing removed),
`engine/tests/vocabulary.rs` (a row of ten words and seven excused lines: three in the
registry, one where the first provider's ending codes name a carrier, three display
labels),
`engine/tests/reports.rs` (a sample), `engine/tests/positioning.rs` (`twilio` leaves
`PLANNED` for `UNPROVEN`; a table row or a list item now has to carry the sentence
itself), `engine/tests/catalog.rs` (one assertion), `engine/tests/doctor.rs` (+2 tests,
and one more module `doctor.rs` may not name), `engine/Cargo.toml` (the description),
`ui/src/Settings.tsx`, `ui/src/Settings.test.tsx` (+4), `ui/src/reports.test.tsx` (+1),
`README.md`, `.claude/CLAUDE.md` (its first paragraph), `docs/connectors.md`. No
migration (none was needed; 0010 is not used), no dependency, and no change to
`source.rs`, `sync.rs`, `queries.rs` or the brain. Built on top of S-120 and S-123,
whose lists and sentences it extends.

**As built.**

- **One path, and only GET.** The account's call list: its first page, each next page,
  and one call's worth of it (`PageSize=1`) for "Test connection". The connection test
  does not read the account resource, because that one answers with the account's
  token in its body. 429 and 5xx are retried with a doubling pause, five times from
  500 ms, as the first connector does; nothing else is retried, and the connection
  test is tried once. Redirects are not followed.
- **The pair.** Two secrets through `Kind.secrets`, `twilio_account_sid` and `twilio`
  (the token), each sealed in a row of its own and each with its own environment
  override — `TWILIO_ACCOUNT_SID` and `TWILIO_AUTH_TOKEN`, the names the vendor's
  helper reads. The environment wins over the store for each half separately, and the
  source opens only with both. They travel as HTTP Basic in the `Authorization` header.
  The token is in no URL. The account identifier is in the path of every request,
  because the API puts it there, and so it is kept out of everything else: it is
  checked for its shape before it goes into a path, an identifier that is not one is
  refused without being repeated, and an error names what the request was for (`GET
  Calls returned 401 Unauthorized`), never its URL, and never quotes a response body.
  Neither struct that holds the pair can be printed.
- **The window.** `since` goes out as `StartTime>` with the UTC day it falls on, and
  "created strictly after" is decided here, on `date_created`. With a `since` the whole
  range is read, in pages of 1000, and the newest `last` of what passed the cut are
  kept — so which calls those are does not depend on the order of the list. Without
  one the walk stops once `last` calls are in hand, and `PageSize` is the smaller of
  1000 and `last`. A `last` of 0 makes no request. What is returned is newest first.
- **Paging.** The next page is the API's own `next_page_uri`, and it is followed only
  when it is this account's call list, on the host the walk started on: the next
  request carries the credentials, and where they go is not for a response body to
  decide. Anything else in that field is an error. A call on two pages is returned
  once. A walk still naming a next page after 500 pages is stopped with an error, and
  an answer with no `calls` list is an error, not an empty account.
- **The columns.** The call's `id` ← `sid`, and twelve declared columns, each from a
  key in the table above: `created_at` ← `date_created`, `started_at` ← `start_time`
  and `ended_at` ← `end_time`, each from RFC 2822 to the seam's fixed-width UTC
  instant; `duration_s` ← `duration`;
  `status`; `call_type` ← `direction`, verbatim; `phone_number_id` ←
  `phone_number_sid`, a resource's id and never a number; `ended_reason` ← `status`,
  verbatim, on a call that has ended; `ended_group`; `cost`, `cost_transport` and
  `cost_currency`. A call with no `sid`, or with no readable `date_created`, is refused,
  and one refused call fails the read rather than being skipped: retention deletes by
  `created_at`, so a row without one would never be removed.
- **The cost.** `price` is "the charge for this call" and covers the connection only.
  Nothing published says in words which sign a charge has, and every priced call in the
  document's examples is negative. So a price at or below zero is stored as its size,
  in `cost` and in `cost_transport`, with `price_unit` as `cost_currency`. A price
  above zero, which no example of a call shows, is not stored at all: the worst a wrong
  reading of the sign can do is leave a cost out. No price is no cost; so is a price
  with no unit, or with a unit that is not three capitals. A stated zero is 0. Nothing
  is converted. The figure is a floor and not the bill: what the vendor charges beside
  the connection is not on the resource.
- **The group.** The reason is the status, verbatim, and only a call that is over has
  one:

  | `status` | `ended_group` | why |
  |---|---|---|
  | `queued`, `ringing`, `in-progress` | none, and no reason | the call has not ended |
  | `completed` | `unknown` | answered and hung up; the resource does not say by whom |
  | `busy`, `no-answer`, on a call the account placed (`outbound-api`, `outbound-dial`, `trunking-terminating`) | `customer` | the far end was engaged or let it ring — what the first provider's busy and did-not-answer codes group as |
  | `busy`, `no-answer`, on a call that came in or whose direction is not said | `other` | the word does not say which side declined |
  | `failed` | `transport` | the carrier could not put the call through |
  | `canceled`, and any word not on the list | `other` | stopped before it was answered, by a side the word does not name; or a code nobody has mapped |

- **NULL, never 0.** The schema marks every property nullable and describes several as
  "empty", so null, a missing key and an empty string are all read as "not said". No
  duration is no duration, and a negative one is none. No price is no cost.
- **Registration.** Provider `twilio`, `catalog: false` — a carrier account has calls
  and no agents, so the connection test counts none and nothing offers to read a
  prompt — and no per-turn reader.
- **`graphify doctor`** counts a key as present when every secret the provider declares
  is there, names the variable of the first one that is missing, and names both
  variables when both halves come from the environment. It still reads no key.
- **The Settings page.** The engine's list already drives the form, so a provider with
  two secrets needed no new screen. Four small things changed: the source is shown as
  "Twilio Voice"; its two fields are "Twilio account SID" and "Twilio auth token"
  rather than "… key" twice; a passed connection test on a source with no catalog says
  it "accepted the credentials" rather than "returned 0 assistants"; and an org added
  with half a pair says so instead of testing a connection that cannot work.
- **Not an agent-analytics org.** With 31 columns declared as never reported, S-142
  does the rest: each chart about what an agent did is a card saying why it is empty.
  `ui/src/reports.test.tsx` holds this connector's declaration to that, and S-108's
  acceptance — "Twilio (when it exists) declares no transcript and the API says so" —
  is now met on a real declaration (`it_declares_what_a_telephony_leg_can_report_and_nothing_else`,
  and `GET /api/sources` in `an_org_is_made_its_pair_is_stored_and_the_connection_is_tested_through_the_api`).

**Declared as never reported, and why** (31 columns; `graphify doctor` prints them, and
the dashboard shows "—" with the reason): `transcript`, `summary`, `structured`,
`success_eval`, `turns`, every `lat_*` column and both per-turn lists, `tool_calls`,
`tool_failures`, the three token counts, `tts_characters`, and five of the six parts of
a cost — the resource is one connection between a telephone and the carrier, and holds
nothing an agent said, did or was billed for; `assistant_id` and `assistant_version` —
there is no agent; `transferred` and `transfer_destination` — a call names its parent
call and a number it was forwarded from, and neither says a call was handed to a
person; `recording_url` — a recording is a resource of its own, a second request per
call, and its address is not a field of a call; `slim` — nothing is kept beyond the
columns. Not stored at all: the two telephone numbers and the caller's name (personal
data no column holds), and who or what answered.

**Breaks.** Each was made alone, the named tests run, and the file put back; the tree
was compared byte for byte afterwards. All 66 went red.

| # | break | went red |
|---|---|---|
| 1 | the client sends a `POST` where it sends a `GET` | `a_connector_sends_only_what_its_role_allows` (outbound), `every_request_it_makes_is_a_get_of_the_call_list` +27 |
| 2 | the client file is taken off `DATA_CONNECTORS` | `only_a_named_connector_reaches_out` (outbound) |
| 3 | the mapping file names the HTTP client | `only_a_named_connector_reaches_out` (outbound) |
| 4 | the connection test asks for the account's recordings | `every_request_it_makes_is_a_get_of_the_call_list`, `neither_file_can_name_a_recording_or_an_audio_file` +5 |
| 5 | `recording_url` is declared | `it_declares_what_a_telephony_leg_can_report_and_nothing_else`, `every_column_a_source_declares_is_filled_on_its_fixture` (reports) +1 |
| 6 | the client spells the path of a call's recordings | `neither_file_can_name_a_recording_or_an_audio_file` |
| 7 | the mapping reads the key a call's recordings are listed under | `neither_file_can_name_a_recording_or_an_audio_file` |
| 8 | a request that never arrived keeps its URL in the error | `no_error_names_a_credential_or_a_url` |
| 9 | a refusal quotes the response body | `no_error_names_a_credential_or_a_url`, `a_rejected_pair_is_reported_through_the_api_without_either_half` +1 |
| 10 | the token is also sent in the query string | `the_pair_travels_in_the_authorization_header_and_the_token_never_in_a_url` +5 |
| 11 | an account identifier that is not one is repeated in its error | `an_account_identifier_that_is_not_one_is_refused_without_a_request_or_an_echo`, `the_sync_command_prints_neither_half_when_it_fails` +1 |
| 12 | the account identifier's shape is not checked before it goes into a path | `an_account_identifier_that_is_not_one_is_refused_without_a_request_or_an_echo`, `the_sync_command_prints_neither_half_when_it_fails` +1 |
| 13 | the pair is not sent as HTTP Basic | `the_pair_travels_in_the_authorization_header_and_the_token_never_in_a_url` +2 |
| 14 | redirects are followed | `a_redirect_is_not_followed` +1 |
| 15 | whatever `next_page_uri` holds is followed | `a_next_page_that_is_not_this_accounts_call_list_is_not_followed` +1 |
| 16 | the next page may be any path under this account | `a_next_page_that_is_not_this_accounts_call_list_is_not_followed` |
| 17 | `doctor` calls half a pair in the environment a key | `a_pair_in_the_environment_is_named_by_both_variables_and_neither_half_is_printed` (doctor) |
| 18 | `doctor` looks for the provider's first secret only | `a_provider_with_two_secrets_is_missing_until_it_has_both` (doctor) +1 |
| 19 | `doctor.rs` names the provider's module | `the_doctor_never_has_a_key_in_its_hands` (doctor) |
| 20 | the source opens with the token alone | `the_source_opens_only_with_both_halves_of_the_pair` |
| 21 | a missing duration is 0 seconds (`.or(Some(0.0))`) | `a_missing_duration_is_null_and_not_zero_seconds` +3 |
| 22 | a missing price is a cost of 0 (`unwrap_or(0.0)`) | `a_missing_price_is_a_null_cost_and_not_a_cost_of_zero`, `a_missing_price_is_a_null_transport_cost_and_not_zero` +2 |
| 23 | a charge is stored with its sign, as a negative cost | `a_charge_is_stored_as_its_size_and_a_positive_price_is_not_stored`, the kit +2 |
| 24 | a price above zero is stored as a cost | `a_charge_is_stored_as_its_size_and_a_positive_price_is_not_stored` |
| 25 | a price with no unit is taken to be dollars | `a_cost_and_its_unit_arrive_together_or_not_at_all` |
| 26 | a unit in lower case is corrected into one | `a_cost_and_its_unit_arrive_together_or_not_at_all` |
| 27 | a negative duration is kept | `a_missing_duration_is_null_and_not_zero_seconds` |
| 28 | a call with no readable creation date is stored anyway | `a_call_with_no_id_or_no_creation_date_is_refused` +3 |
| 29 | dates are passed on as the API wrote them | `an_rfc_2822_date_becomes_a_fixed_width_utc_instant`, the kit +4 |
| 30 | the call created exactly at `since` is let through | `since_is_sent_as_its_day_and_cut_to_the_instant`, the kit |
| 31 | `last` is not applied | `last_caps_the_page_size_and_stops_the_walk` +1 |
| 32 | a finished call is said to have been ended by the customer | `a_status_and_a_direction_become_a_reason_and_a_group` +2 |
| 33 | busy and unanswered are the customer's whichever way the call went | `a_status_and_a_direction_become_a_reason_and_a_group` |
| 34 | a call still going is given a reason | `a_call_in_progress_has_not_ended`, the kit +1 |
| 35 | a read with a cut stops at the first page holding an older call | `with_a_cut_the_order_of_the_list_decides_nothing` |
| 36 | a call on two pages is kept twice | `a_call_on_two_pages_is_returned_once` |
| 37 | a walk that never ends is not an error | `a_walk_that_never_ends_is_stopped` |
| 38 | an answer with no list of calls is an empty account | `an_answer_without_a_list_of_calls_is_an_error_not_an_empty_account` +1 |
| 39 | the day sent is the day in the instant's own offset, not in UTC | `the_day_sent_is_the_utc_day` |
| 40 | a call with no date is the first let go from a long range | `a_call_with_no_date_is_refused_and_not_dropped_from_a_long_range` |
| 41 | a 401 is retried like a 429 | `a_401_is_reported_and_not_retried` +2 |
| 42 | the connection test retries | `a_check_that_fails_is_not_tried_again` |
| 43 | `transcript` is declared | `it_declares_what_a_telephony_leg_can_report_and_nothing_else`, `every_column_a_source_declares_is_filled_on_its_fixture` (reports) +2 |
| 44 | `duration_s`, which is filled, is left off the declaration | `no_source_fills_a_column_it_did_not_declare` (reports) +2 |
| 45 | the source says it has agents to list (`catalog: true`) | `each_provider_says_whether_it_has_a_catalog` (catalog) +2 |
| 46 | the account identifier is not declared as a secret | `it_declares_what_a_telephony_leg_can_report_and_nothing_else` +4 |
| 47 | a key of this platform's in `engine/src/queries.rs` | `no_providers_word_is_outside_that_providers_files` (vocabulary) |
| 48 | the platform's name in `ui/src/Overview.tsx` | `no_providers_word_is_outside_that_providers_files` (vocabulary) |
| 49 | the row is taken out of the vocabulary table | `the_table_covers_every_provider_this_build_knows` (vocabulary) |
| 50 | a word is listed that the connector's files never say | `the_walk_reads_the_tree_and_the_words_are_real` (vocabulary) |
| 51 | the platform's name in the brain (`label.py`) | brain: `test_no_providers_word_is_in_the_brain` |
| 52 | the README's row is taken out | `every_source_this_build_knows_is_named` (positioning) |
| 53 | the README's row drops the sentence (the row above it still has it) | `nothing_claims_a_platform_this_build_cannot_read` (positioning) |
| 54 | the manifest's description does not name the source | `every_source_this_build_knows_is_named` (positioning) |
| 55 | `twilio` is taken off `UNPROVEN` | `the_rule_catches_what_it_is_for` (positioning) |
| 56 | `twilio` is put back on `PLANNED` | `an_unproven_connector_is_one_this_build_has` (positioning) +2 |
| 57 | the guide names a connector file that does not exist | `every_file_the_guide_names_exists` (conformance) |
| 58 | the guide's bullet drops the sentence | `nothing_claims_a_platform_this_build_cannot_read` (positioning) |
| 59 | a table row or list item is no longer held to the sentence by itself | `the_rule_catches_what_it_is_for` (positioning) |
| 60 | the guide's paragraph on the three connectors built without a probe drops the sentence | `nothing_claims_a_platform_this_build_cannot_read` (positioning) |
| 61 | the Bland row of the README says it in other words, as it did when this step met it ("Never yet run against the live service") | `nothing_claims_a_platform_this_build_cannot_read` (positioning) |
| 62 | the Bland bullet of the guide says it in other words, as it did when this step met it ("never run against the live service") | `nothing_claims_a_platform_this_build_cannot_read` (positioning) |
| 63 | a fixture's label loses "never seen from the live API" | `every_fixture_says_it_is_synthetic_and_where_its_shape_came_from` |
| 64 | both halves of the pair are labelled "… key" | ui: `a provider that takes a pair names each half, and a passed test counts no assistants` +2 |
| 65 | a passed connection test always counts assistants | ui: `a provider that takes a pair names each half, and a passed test counts no assistants` |
| 66 | half a pair is tested as if it were a whole one | ui: `half a pair is stored and said to be half: nothing is tested with it` |

Two more were made on a copy of the tree, because the file they change is
`.claude/CLAUDE.md` and that is not a file a script here edits, even for a minute:

| # | break (on a copy) | went red |
|---|---|---|
| 67 | `.claude/CLAUDE.md`'s first paragraph is left as it was before this step | `every_source_this_build_knows_is_named`: `.claude/CLAUDE.md, first paragraph does not mention the twilio source` |
| 68 | the paragraph names the connector and drops the sentence | `nothing_claims_a_platform_this_build_cannot_read` |

**Verified (2026-12-28),** on top of `9d0e17a` (S-120, S-123, S-124 and S-168, and the
S-155 and S-167 fixes): `cargo test -q` 843 passed, 0 failed, 48 suites; `cargo clippy
--all-targets -- -D warnings` clean; `pnpm build` clean and `pnpm test` 253 passed over
26 files; `uv run pytest -q` 315 passed.

**Run, as far as honesty allows.** The built binary, on a scratch database: `graphify
serve`; `GET /api/sources` lists `twilio` with its two secrets, its twelve columns and
`catalog: false`; `POST /api/orgs` with provider `twilio` makes the org; `graphify
doctor` says its key is `missing — set TWILIO_ACCOUNT_SID, or add one on the Settings
page`; a made-up pair is stored through `PUT /api/orgs/1/secrets/…` (each answer shows
`last4` only, and neither half is in the database file in clear). The shipped binary has
no way to aim a provider anywhere but its real host — which is as it should be — so the
sync itself was run through the engine's library: the same `sync::run` the command
calls, with the one difference that the source was opened by `sources::open_at` against
a local mock, which serves the two fixture pages only to a GET of that account's call
list carrying that pair as Basic. `synced 6 new, 6 total, purged 0`, then `synced 0 new,
6 total`: four requests in all, every one a GET of the call list (`?PageSize=250` and
the page it named; then `?PageSize=1000&StartTime%3E=2026-12-27` and the page that
named). Back on the binary: `graphify doctor` names the org, its provider, its key as
present, 6 calls and the 31 columns never reported; `GET /api/stats?org=1&window=7d`
gives 6 calls, `cost` and `cost_transport` 0.0085 in dollars with `cost_other` of 0.02
EUR over one call beside them, an average duration of 135.5 s over the two calls that
have one, by ending group `customer` 2, `transport` 1 and `unknown` 3 — the two finished
calls and, by the stats query's own rule for a call with no group, the one still in
progress — and `null` for every figure the source does not report. Both processes were
stopped by their ids. **None of this is a run against the service.** It shows the
connector agrees with its fixtures, and the fixtures were written by the same hand from
the same reading of the document.

**Learned:**
- **The seam held.** A source with no transcript, no agent and a price in any currency
  went in without a line changed in `source.rs`, `sync.rs` or `queries.rs`: what S-103,
  S-108, S-142 and S-144 were built for. The one place that had assumed "a provider has
  one key, under its own name" was `graphify doctor`, which would have called half a
  pair a key.
- **A list's order is not a fact until somebody states it.** The first version of the
  walk stopped at the first call older than `since`. That is right only if the list is
  newest first, which two examples suggest and nothing says. Reading the whole range
  costs pages on a busy account and removes the assumption; the first sync still
  leans on it, and says so.
- **When an identifier has to be in the URL, the URL cannot be in an error.** The HTTP
  client's own error names the address it could not reach, and this API's address
  names the account. Every error is therefore built from what the request was for, and
  one test reads every error the connector can return, in every form it can be shown
  in, for any piece of either half.
- **The account resource is the obvious connection test and the wrong one**: it answers
  with the token in its body. One call's worth of the list asks the same question.
- **A price is not a cost until its sign is known.** The examples make "negative means
  charged" the only reading with evidence, and storing nothing for a positive price
  makes the cost of being wrong a missing figure rather than a wrong one.
- **"The same paragraph says so" is weaker in a table.** With connectors that have
  never been run listed one under the other, the sentence beside one satisfied the rule
  for the next. The rule now holds each row and each list item by itself. It was not a
  hypothetical: when this step met S-123 on the branch, the Bland row of the README and
  its bullet in the guide each said it in other words ("Never yet run…", "never
  run…") and passed on the strength of the row beside them (rows 61 and 62).
- **A word is one provider's only until a second provider says it.** `no-answer` was on
  this connector's list in `vocabulary.rs` until S-123's mapping, which spells an
  unanswered call the same way, landed beside it. It came off the list: a word two
  platforms share is nobody's, which is the rule the list's own comment gives for
  `status` and `price`.

**Not done:**
- **No read of a real account**, and so no recorded fixture. Until there is one,
  `twilio` stays on `UNPROVEN`, the sentence stays in every place that names it, and
  everything under "What those sources do not say" is open.
- **A call is stored as it is first read and not read again** — the same as for the
  first connector, and it costs more here: a price "may not be immediately available",
  so a call synced before its price lands is stored with no cost and keeps none, and
  one synced while in progress keeps that status.
- **No recording address.** `recording_url` would take a second request per call to a
  resource this connector is not allowed to name, so it is NULL and declared so.
- **No transfers.** Nothing on the resource says a call was handed to a person.
- **One account, one host.** Sub-accounts are other accounts with identifiers of their
  own, and a regional host cannot be chosen.
- **The UI names two of the three unproven sources.** "Twilio Voice" and its two field
  labels are in `ui/src/Settings.tsx`, each excused by name in `vocabulary.rs`, as
  S-123's "Bland" is; `elevenlabs` is shown by its id (S-120 left that for a field on
  `Kind`). One such field would serve all three and retire the excused lines. Until
  then the Settings page has no notice that a connector is unproven, and S-142's
  sentence says "twilio does not report transcripts", with the provider's id.
- **The pattern wizard is not told this source has no transcript.** It offers a paste
  box where there is no catalog (S-150); a labelling run on such an org would find out
  call by call that there was nothing to read.
- `graphify sync --help` still says "Pull calls from Vapi" (S-160's leftover);
  `docker-compose.yml` passes neither variable through (the pair can be stored in
  Settings); `graphify doctor` prints "a twilio source".

**Decided on the owner's behalf**, each one small enough to undo:
1. **The box stays empty**, as S-120's does, for the three reasons at the top. If a
   connector built from published sources is to count as done, that is one character.
2. **The sign of a price**, and that a charge fills `cost` as well as `cost_transport`.
3. **The table from statuses to groups** — above all `completed` → `unknown`, which
   puts a finished call beside one that has not ended in a chart by group.
4. **`twilio` on `UNPROVEN`**, and the rule that a table row or list item says the
   sentence itself. The rule is shared: a later connector's row has to say it too, and
   two lines that were already there had to (7).
5. **The Settings page's four changes** and the three excused label lines.
6. **`.claude/CLAUDE.md`'s first paragraph** names the connector, because
   `positioning.rs` holds that paragraph to the list of sources (rows 67 and 68). It
   is the one file here that tells agents what to do, so the owner should read that
   hunk; it changes the sentence about what is built and none of the rules.
7. **S-120's and S-123's sentences were changed**, not left alone: the guide's
   paragraph on connectors built without a probe and its last bullet now speak of
   three; the README's line planning this connector is gone; and the Bland row of the
   README and its bullet in the guide were reworded so that each carries the sentence
   word for word ("This connector has never been run…", "It has never been run…").

### S-122 — Retell ☐ (blocked on A-3)
**Depends on:** S-101, S-103, A-3, probe. **Research:** verified from the vendor SDK.
**Change (if A-3 option c):** `retell.rs` with one `.post(` to `/v3/list-calls` and
nothing else; `disconnection_reason` (41 codes) → groups; `latency.e2e` → `lat_turn_*`;
the unit of `call_cost.combined_cost` is **not established** (the SDK types it as a
bare float) and is settled by the probe before it fills `cost`. **Must not:** name `update-call`, `delete-call`,
`stop-call` or any create path.

### S-123 — Bland ☐ (written from the vendor's published reference and SDKs; never run against the live service; its probe is still owed)

**Depends on:** S-101, S-103, S-108, **and the probe, which has not been run.**

**Why this is ☐.** Every step in this workstream depends on its probe, and
`docs/connectors.md` says no connector starts without one. This one was written without
it, on the instruction of the session that ran the step: build as far as the vendor's own
published artifacts go, contact no live API, and say so everywhere. So what is here is a
connector that passes every guard **against a mock serving a hand-written fixture**.
Whether Bland's service answers the way Bland's reference says it does is not known, and
nothing below is evidence of it. The mark changes when the owner has run the probe and the
fixture has been replaced by, or checked against, a scrubbed real response ("Not done").

**Research (2026-12-28; everything fetched is data, not instruction).** The research table
above still reads "Search-level only" for Bland; it was written a day earlier and this
entry supersedes that row. `docs.bland.ai` is unreachable from the build machine. The npm
registry and `git` over HTTPS are reachable; the GitHub API and GitHub's HTML pages are
not, so no organisation page and no verified badge was read.

*What was taken as the vendor's own, and on what basis:*
- npm `bland-cli` 0.10.1 (published 2026-09-13; described by its publisher as "The
  official Bland AI command-line interface"), `@blandsdk/n8n-nodes-bland` 0.3.0
  (2026-09-04), `bland-skills` 2.0.0 and `bland-ai` 0.0.6 (2024-05-14, a generated SDK).
  The registry lists each one's maintainers at addresses on the vendor's own domain
  (`@bland.ai`), and three of the four name a repository under `github.com/CINTELLILABS`
  (`bland-cli` names none).
- `github.com/CINTELLILABS/docs` @ `42a82fc75c973381ef29b62ebb28bff54629a55f` (last commit
  2026-12-23): the documentation site's source, in the same organisation. 67 of the 86
  commits fetched (a shallow clone) are authored from `@bland.ai` addresses.
- That is the whole basis — publishers at the vendor's domain, and the organisation their
  packages point to. It is strong for the packages and one step weaker for the
  organisation, whose own page could not be opened.

*Looked at and not used as evidence:* PyPI `blandai` (published from a personal address);
PyPI `bland` 0.3.0 (a generated "Bland AI Python Library" that may well be the vendor's,
but whose metadata names no author, no maintainer and no link); the community packages on
npm that wrap the same API. Of the ten names in the full PyPI index that contain `bland`,
none could be tied to the vendor.

**Which file backs which fact.** Paths are inside the artifact named; the docs repository
is at the commit above.

| Fact | Read in |
|---|---|
| base `https://api.bland.ai` | docs `api-v1/get/calls.mdx` front matter (`api: "GET https://api.bland.ai/v1/calls"`); `bland-cli` `dist/lib/config.js`; n8n `dist/credentials/BlandApi.credentials.js` |
| the key goes in the `authorization` header, as `Bearer <key>` | the header: docs `api-v1/get/calls.mdx`, `calls-id.mdx`, `me.mdx` (`<ParamField header="authorization">`). The form: docs `api-v1/post/calls.mdx` ("Send it as `Bearer YOUR_API_KEY`. A bare `Authorization: YOUR_API_KEY` with no prefix is also accepted, so older examples keep working. `x-api-key` is not read"); `bland-cli` `dist/lib/api.js`, which sends `Bearer` to these three paths. The older, bare form is what the one `curl` example on `calls-id.mdx` shows and what `bland-ai`, `bland-skills` and the n8n node send |
| the variable `BLAND_API_KEY` | `bland-cli` `dist/lib/config.js`; `bland-skills` `dist/errors.js` |
| the list: `GET /v1/calls`; `from` ("the starting index (inclusive)"), `limit` (default 1000); newest first unless asked (`ascending` default false, `sort_by` default `created_at`); answers `total_count` ("the total number of calls that match the query filters"), `count`, `calls[]`; "Individual call transcripts are not included due to their size" | docs `api-v1/get/calls.mdx`; n8n `dist/nodes/Bland/resources/call/getAll.js` (`limit` 1–1000; `from`, "for manual paging"); `bland-cli` `dist/commands/call.js` and `dist/types/api.d.ts` (`CallListResponse`, `Call`) |
| one call: `GET /v1/calls/{call_id}`, and every key the mapping reads | docs `api-v1/get/calls-id.mdx` (field table and example response); `bland-cli` `dist/types/api.d.ts` (`CallDetail`, `TranscriptEntry`) |
| an answer may come wrapped as `{data, errors}`; a non-empty `errors` is a failure, each entry "an `error` code and a `message`" | `bland-cli` `dist/lib/api.js`; docs `api-v2/overview.mdx`, which states it for the newer agent endpoints. The example for a call shows no wrapping |
| the calls API is still this one | docs `api-v2/overview.mdx`: the newer API "does not replace the rest of the Bland API. Calls, … those endpoints are unchanged" |
| the account: `GET /v1/me` → `{status, billing, total_calls}`, and it is what the vendor's own tools try a key with | docs `api-v1/get/me.mdx`; the n8n credentials file (its test request); `bland-cli` `dist/commands/auth.js` |
| a key that can only read is enough: a restricted key (`org_s_…`) holding `calls:read` "reads the call list, call details, transcripts, …", and "every restricted key can also read your account details (`GET /v1/me`)". A request outside a key's permissions is a `403` whose body names the one needed. Creating such keys "is rolling out by organization" | docs `api-v1/post/keys-create.mdx` |
| **never requested:** the audio, at `GET /v1/recordings/{call_id}` and at `/v1/calls/{call_id}/recording`; every write (`POST /v1/calls`, `…/stop`, `…/analyze`) | docs `api-v1/get/calls-id-recording.mdx`; the n8n node; `bland-cli` `dist/commands/call.js` |

The two pages a sync reads document, on a call, no tool invocation, no per-turn latency,
no token count, no parts of a cost, no success verdict and no id for a phone number.
Those columns are not declared. Tool activity *is* documented elsewhere, and is not read
("Not done").

**Files (as built):** `engine/src/bland.rs` (new: the client, on `DATA_CONNECTORS`),
`engine/src/sources/bland.rs` (new: the `Source`, the mapping, the declaration),
`engine/src/lib.rs` and `engine/src/sources/mod.rs` (the module, the name on `PROVIDERS`
and `KINDS`, one arm in `open_at`), `engine/tests/bland.rs` (new, 42 tests),
`engine/tests/fixtures/bland_calls.json` (new, hand-written, labelled synthetic in its
first lines with the commit and versions it was drawn from), `engine/tests/outbound.rs`
(the file on the list), `engine/tests/vocabulary.rs` (a row, three exceptions for the
module lines and one for the label), `engine/tests/positioning.rs` (the name off
`SEARCH_LEVEL`), `engine/tests/reports.rs` (a sample), `engine/tests/catalog.rs` and
`engine/tests/doctor.rs` (see Learned (c)), `ui/src/Settings.tsx` (one label) with a test,
`README.md`, `engine/Cargo.toml` (the description, which is also `--help`),
`docs/connectors.md`. No dependency, no migration.

**What it sends.** Three requests, all GET. `check` is one `GET /v1/me`, tried once. A
sync walks `GET /v1/calls?from=N&limit=M` from the top — `M` is 100 or what is still
wanted, whichever is less — and then reads each call it kept once, `GET /v1/calls/{id}`,
because the list has no transcript. The walk ends at `--last` calls, at a page holding a
call at or before `since`, at a page with nothing new on it, or when the list has no
more: its own `total_count` when it states one, a page that came back short only when it
does not. An id seen twice is taken once. 429 and 5xx are retried five times with
doubling waits; anything else is not retried and says only its status.

**The mapping** (`sources::bland::record`; pure). A key that is absent, `null`, empty or
of the wrong type is `None`.

| Column | From | Rule |
|---|---|---|
| `id` | `call_id` | unchanged; a call with none fails the sync |
| `created_at` | `created_at` | to UTC milliseconds; a call with none that reads as an instant fails the sync |
| `started_at` | `started_at` | to UTC milliseconds |
| `duration_s` | `corrected_duration`, else `call_length` | the first is seconds (a string in the reference); the second is minutes, × 60 |
| `ended_reason` | `call_ended_by`, else `status` when it is `failed`, `busy`, `no-answer` or `canceled` | verbatim. `completed` and `unknown` are statuses, not reasons |
| `ended_group` | the reason | `ASSISTANT` → `assistant`; `USER`, `busy`, `no-answer` → `customer`; anything else → `other` |
| `cost`, `cost_currency` | `price` | "The cost of the call in USD": `USD`, beside an amount and only beside one |
| `transferred`, `transfer_destination` | `transferred_to` | `true` when there is a number; never `false` |
| `assistant_id`, `assistant_version` | `pathway_id`, `pathway_version` | the pathway is the only agent the documented call names |
| `call_type` | `inbound` | the boolean, as the word `inbound` or `outbound` |
| `status` | `status` | verbatim |
| `summary`, `structured` | `summary`, `analysis` | the text; the object as JSON |
| `transcript` | `transcripts[]`, else `concatenated_transcript` | `user` → `User:`, `assistant` → `AI:`; `robot` and `agent-action` rows are left out, as the vendor's own single string "excludes system messages and auto-generated data" |
| `slim` | `transcripts[]` | the version 2 timeline: the same rows in order, the two non-speech kinds as system lines cut to 500 characters, each timed from `started_at` when both instants are there; NULL when no rows were reported |
| `recording_url` | `recording_url` | only if it is an `http(s)` URL |

**Choices made where the reference is silent or disagrees with itself.** Each is the
owner's to overrule, and the probe settles most of them.
1. **`ended_at` is not filled.** The field table says `end_at` is when the call "will
   automatically be ended … (because of `max_duration`)"; in the example response it is
   exactly `started_at` plus `corrected_duration`, which reads as the real end. One of the
   two is wrong and a wrong instant is worse than "—".
2. **The key is sent as `Bearer <key>`**, which the reference says to send and its CLI
   sends, and not bare, which the page for a call still shows and three of the vendor's
   four clients still send. The reference says both are accepted; nobody here has seen
   either one accepted.
3. **Paging is `from` + `limit` in pages of 100, and the total is believed before the
   size of a page.** The vendor's CLI never pages at all; the n8n node offers `from` "for
   manual paging". A service that handed over fewer rows than it was asked for would
   otherwise be stopped at its first page, with the rest never synced — the next sync asks
   only for calls newer than the newest one stored — and nothing said. The price is one
   request for an empty page when a total overstates. A total that *understates* would
   still end the walk early; the reference says it is the count of every matching call
   "regardless of the number of calls returned", and that is one more thing the probe
   looks at. `to`, `ascending`, `sort_by`, the date filters and `fields` are never sent.
4. **A status stands in for a reason** when nobody hung up (row above), so that an
   unanswered call is not a call with no ending. `failed` and `canceled` do not say whose
   doing it was and are `other`.
5. **The pathway is the assistant.** A call placed with a prompt of its own has none.
6. **A transfer is only ever a yes**, read where the reference says a transfer shows
   ("`transferred_to` holds the number and `transferred_at` the timestamp",
   `platform/agent-call-recipes.mdx`). `warm_transfer_call.state` is not read: the
   reference lists its values (`MERGED`, `TIMED_OUT`, …) and defines none of them, and
   its example has a merged warm transfer on a call with no `transferred_to`.
7. **A call still in progress is stored as it stands** and is not read again, because
   the next sync asks only for calls created after the newest one stored. The first
   connector behaves the same way.
8. **What cannot be stored stops the sync, loudly.** A call the list names and the detail
   refuses (a 404, say), or one that comes back with no id or no date that reads as an
   instant, fails the whole sync with a message that names the request; nothing is
   skipped quietly on a service nobody has watched answer.
9. **`check` reports 0 assistants.** The seam says a source with no such notion says
   zero; the Settings page then reads "Bland returned 0 assistants." ("Not done").
10. **No phone number is stored** except the one a call was transferred to, which is what
    `transfer_destination` is for.

**Breaks.** Each on the final working tree, one at a time, by exact-text
replacement, the file restored from the bytes read before it; the tree was compared byte
for byte before and after. 1–50 and 53 are `cargo test`, 51 is `pnpm exec vitest`, 52 is
`uv run pytest`. One test is red before any break (`every_source_this_build_knows_is_named`,
on `.claude/CLAUDE.md` — "Not done"), so breaks 39 and 41 are read off the file its
message names: it reads the README and the description first.

| # | break | went red |
|---|---|---|
| 1 | `.post(` written in the client, in a comment | `outbound::a_connector_sends_only_what_its_role_allows` |
| 2 | `bland.rs` taken off `DATA_CONNECTORS` | `outbound::only_a_named_connector_reaches_out` |
| 3 | the HTTP client named in `sources/bland.rs` | `outbound::only_a_named_connector_reaches_out` |
| 4 | the request sent with another verb | `every_request_bland_is_sent_is_a_get_and_none_is_for_audio` ("a POST left for /v1/me") |
| 5 | each call's recording also requested | the same test ("…/recording, which names recording") |
| 6 | an id put into the path unescaped | `an_id_cannot_add_a_segment_to_the_path` |
| 7 | a refused request's error quotes the key | `the_key_is_in_no_error_the_connector_can_return` |
| 8 | the key no longer struck out of an error the service wrote | the same test |
| 9 | the key also sent as a query parameter | `the_key_travels_in_the_authorization_header_and_nowhere_else` |
| 10 | the key sent bare, the older form | the same test |
| 11 | the environment variable spelled another way | `the_environment_supplies_the_key_under_the_vendors_own_variable`, `the_registry_knows_the_provider_and_its_one_key` |
| 12 | a missing price becomes 0 (`unwrap_or(0.0)`) | `a_call_with_no_price_has_no_cost_and_no_unit` |
| 13 | a missing length becomes 0 (`unwrap_or(0.0)`) | `a_call_with_no_length_has_no_duration` |
| 14 | the unit written with no amount | `a_call_with_no_price_has_no_cost_and_no_unit` |
| 15 | no transfer stored as `false` | `a_transfer_is_a_yes_or_it_is_not_said` |
| 16 | a missing `analysis` stored as the text `null` | `what_the_call_did_not_say_is_null_and_never_zero` |
| 17 | `created_at` stored as the provider wrote it | `it_conforms_on_its_fixture` (the kit) |
| 18 | `end_at` stored as `ended_at` | `reports::no_source_fills_a_column_it_did_not_declare`, `it_maps_what_the_reference_documents` |
| 19 | `tool_calls` declared with nothing filling it | `reports::every_column_a_source_declares_is_filled_on_its_fixture`, `the_registry_knows_the_provider_and_its_one_key` |
| 20 | a code sent to a group outside the eleven | `it_conforms_on_its_fixture` (the kit), `why_a_call_ended_is_blands_word_and_one_of_the_eleven_groups` |
| 21 | an unmapped code guessed at instead of `other` | `why_a_call_ended_is_blands_word_and_one_of_the_eleven_groups` |
| 22 | the two non-speech kinds written into the transcript | `it_maps_what_the_reference_documents` |
| 23 | minutes stored as seconds | `the_duration_is_the_corrected_seconds_and_else_the_length_in_minutes` |
| 24 | the client ignores `since` | `since_ends_the_walk_and_only_newer_calls_are_read`, `since_is_compared_as_an_instant_and_over_the_whole_page` |
| 25 | the source no longer holds the window on the call's own date | `a_call_that_says_almost_nothing_is_still_a_call` |
| 26 | both of those at once | `it_conforms_on_its_fixture` (the kit: "not after the window's …") |
| 27 | the walk never moves its index | `the_list_is_walked_by_index_until_a_page_comes_back_short` |
| 28 | a page with nothing new no longer ends the walk | `a_list_that_ignores_the_index_is_not_walked_for_ever` (timed out) |
| 29 | an id that comes back twice is read twice | `a_row_that_comes_back_twice_is_taken_once` |
| 30 | an answer with no list read as an empty account | `an_answer_with_no_list_in_it_is_an_error_and_not_an_empty_account` |
| 31 | a 401 retried | `a_401_is_not_retried_and_says_the_status_and_nothing_else` |
| 32 | `check` retries | `a_check_is_one_get_of_the_account_tried_once` |
| 33 | an id of `.` or `..` let through | `an_id_cannot_add_a_segment_to_the_path` |
| 34 | `call_length` named in `queries.rs`, in a comment | `vocabulary::no_providers_word_is_outside_that_providers_files` |
| 35 | the provider's row taken out of the vocabulary table | `vocabulary::the_table_covers_every_provider_this_build_knows` |
| 36 | a word listed that the provider's files do not say | `vocabulary::the_walk_reads_the_tree_and_the_words_are_real` |
| 37 | the first provider's name said in `sources/bland.rs` | `vocabulary::no_providers_word_is_outside_that_providers_files` |
| 38 | the sample taken out of `reports.rs` | `reports::every_provider_this_build_knows_has_a_fixture_behind_its_declaration` |
| 39 | the README stops naming the source, its host name included | `positioning::every_source_this_build_knows_is_named` (on `README.md`) |
| 40 | the name put back on `SEARCH_LEVEL` | `positioning::nothing_claims_a_platform_this_build_cannot_read` |
| 41 | the manifest's description stops naming it | `positioning::every_source_this_build_knows_is_named` (on the description) |
| 42 | the guide names a file that is not there | `conformance::every_file_the_guide_names_exists` |
| 43 | the arm taken out of `open_at` | `the_registry_opens_a_bland_org_on_its_own_stored_key`, `catalog::a_provider_with_no_catalog_lists_nothing` |
| 44 | the fixture says `"synthetic": false` | `the_fixture_says_it_is_synthetic_and_what_it_was_drawn_from` |
| 45 | a cost handed to `sync` with no unit | `a_sync_stores_what_bland_said_and_nothing_it_did_not` (refused by `sync::store`) |
| 46 | calls handed over oldest first | `it_conforms_on_its_fixture` (the kit) |
| 47 | a recording that is not a URL stored anyway | `a_recording_is_a_url_or_it_is_nothing` |
| 48 | a recording path written in the client, in a comment | `neither_file_spells_a_path_to_a_recording` |
| 49 | a short page ends the walk although the list says there are more | `a_short_page_is_not_the_end_while_the_list_says_there_are_more` |
| 50 | an error entry with a code and no message says nothing | `a_wrapped_answer_is_unwrapped_and_a_list_of_errors_is_a_failure` |
| 51 | the label taken out of `Settings.tsx` | `an org on Bland is shown under that name, with its one key and a test` |
| 52 | `call_length` written in a brain file | `test_vocabulary.py::test_no_providers_word_is_in_the_brain` |
| 53 | an error list with no words in it leaves the message trailing off | `a_wrapped_answer_is_unwrapped_and_a_list_of_errors_is_a_failure` |

The first time through, three breaks were reported as "red, but not as expected", and
each time the fault was in how the break was run, not in a guard: two ran a second test
binary after a first that had already failed, which `cargo test` does not do without
`--no-fail-fast`, and one looked for a word the kit does not use. On the last run a
fourth was: break 39 had replaced `Bland` and the README had since gained the host name
`api.bland.ai`, which is enough for that guard — it asks whether the text contains the
name, in any case, anywhere. The break now takes out both.

**Verified:** on the final tree, with `docs/spec.md` written afterwards (no test reads it).
`cargo test -q --no-fail-fast`: 722 passed and **1 failed** over 46 suites. The failure is
`positioning::every_source_this_build_knows_is_named`, on `.claude/CLAUDE.md` ("Not
done"); run the way CI runs it, `cargo test -q` stops at that suite with 17 after it not
reached, so **CI is red on this step until that file names the source**.
`cargo clippy --all-targets -- -D warnings` clean. `pnpm build` clean and `pnpm test` 150
passed over 14 files; `uv run baml-cli generate` and `uv run pytest -q`, 315 passed.
**Nothing was verified against Bland.** No request for it left the build machine, and no
test here can say what the service does.

**Learned:**
- **(a) A reference is evidence of names, not of behaviour, and this one disagrees with
  itself** in the two pages read: `call_id` is a number in the field table and a UUID
  string in the example; `end_at` (choice 1); `queue_status` is `complete` in the list of
  values and `completed` in the example; the description of `to` does not add up; and one
  example writes an instant three ways (microseconds with an offset, seconds with an
  offset, milliseconds with `Z`). The mapping takes either type where it can, reads every
  instant as the instant it names, and maps nothing where it cannot tell.
- **(b) An unescaped id is a request for the audio.** Break 6 let a listed id of
  `abc/recording` leave as `GET /v1/calls/abc/recording` — the very path the vendor's own
  node downloads a recording from — and `a b?fields=x#y` as a request with a query string
  of the list's choosing. Escaping closes both; it does not help the two ids made only of
  dots, which a URL reads as "here" and "up", so those are refused.
- **(c) Two tests had assumed there would only ever be the first two sources.**
  `catalog::a_provider_with_no_catalog_lists_nothing` opened every provider that has no
  catalog with no key, which was right while the only such provider was `file`; it now
  hands each provider the secrets it declares. `doctor`'s test spelled the list of known
  providers out; it now reads it from the registry. Neither assertion was loosened.
- **(d) "Names no download path" had no text guard**, and the client's own header named
  both paths while explaining that it never requests them. The connector's test now reads
  its two files (break 48).
- **(e) "A short page is the last page" is a habit, not a fact about this API.** The list
  states its own total; the first version ended the walk on a short page anyway, which a
  service that caps a page below what was asked would have turned into calls silently
  never synced. Found on re-reading, not by a test — there was no test for a service that
  does something the reference does not mention (breaks 49 and 28 are the two sides now).
- **(f) The page for the request is not always the page that says how to make it.** The
  three pages a sync's requests are documented on show the key bare, and the first
  version sent it that way. The sentence that says which form to send, and that the bare
  one is the older, is on the page for *placing* a call — a request this program will
  never make. It was found by searching the whole reference for the word, late.

**Not done:**
- **The probe.** With a real key, by the owner — a restricted one holding only
  `calls:read`, if the organisation can make one, which also settles whether that is
  enough: `GET /v1/me`; `GET /v1/calls?from=0&limit=2`
  and again with `from=2`; `GET /v1/calls/{id}` for a finished call that was transferred
  and for one nobody answered — each saved, scrubbed, under `engine/tests/fixtures/`. It
  settles: whether `from` and `limit` page as written and in what order, and whether
  `total_count` counts what the reference says it counts; what `end_at`
  is; the type of `corrected_duration` and of `call_id`; the values `call_ended_by` and
  `status` really take; what a `robot` or `agent-action` row holds (the fixture's are
  placeholders); whether a warm transfer sets `transferred_to`; whether answers come
  wrapped; that `Bearer` is taken on a read; and what a refused key's answer looks like.
- **`.claude/CLAUDE.md` does not name the source**, so
  `positioning::every_source_this_build_knows_is_named` is red on it, and is the one
  failing test this step leaves. The session that built the step was not authorised to
  edit that file. The sentence it needs: "today a Vapi key or a Bland key
  (`graphify sync`) or a file of call records (`graphify import`)" — with Bland's name
  beside any other connector's that has reached that sentence first. It was tried
  without changing the file, by mounting a copy that says it over the file for the test
  process alone: `cargo test -q` then passes, 723 of 723, and the chain reaches clippy.
- **Tool calls.** The reference documents two reads that carry them and neither is made:
  `GET /v2/tools/logs`, which takes a `call_id` and returns one row per execution
  (`tool_id`, `action`, `status`, `execution_time_ms`, `created_at`), paged by `page` and
  `pageSize` (`api-v2/get/tools-logs.mdx`), and `GET /v1/pathway_calls/{call_id}`, a
  pathway call's event timeline (`api-v1/get/pathway_calls.mdx`). Neither page says that
  it covers every tool a call can run, and a count read from a log that does not is a 0
  nobody reported; that, and a second unproven surface, is why `tool_calls` is not
  declared. A step of its own, after the probe.
- **Regions.** The reference pairs each dashboard with an API host: "for most accounts
  that is `https://api.bland.ai`", and the EU, Canada and Asia dashboards have
  `eu.api.bland.ai`, `ca.api.bland.ai` and `asia.api.bland.ai`
  (`platform/connect-your-agent.mdx`, `api-v1/oauth-client-credentials.mdx`). This
  connector asks the first and has no setting for another, so an account on one of the
  others has probably no way in; whether its key is answered at the first host is not
  known. Where an org's region is kept is a question for the org row, not one connector.
- **The research table above** still calls Bland search-level: it is outside this entry.
- **"Test connection"** reads "Bland returned 0 assistants." for a key that works. A
  source with no catalog wants other words there; that is a change to the Settings page
  for every such source, not one connector's.
- **Not read, because no column holds them:** `answered_by`, `error_message`,
  `queue_status`, `variables`, `metadata`, `citations`, `pathway_logs`,
  `warm_transfer_call`. A warm transfer's second leg (`is_proxy_agent_call`) is stored
  as a call like any other.
- **One request per call, in sequence.** No concurrency, no `fields` filter, and no use
  of the list's date filters to narrow a sync. A 429 is retried on a doubling wait and a
  `Retry-After` header is not read; the reference documents no limit for these reads.
- **A refusal's body is not passed on.** The error says the status and nothing else, so a
  `403` for a missing permission does not say which permission; the reference does.
- **A call stored while it was in progress is never read again** (choice 7). The list
  documents a `completed` filter and `update_start_date` / `update_end_date`, which a
  later step could use to find such calls; asking only for completed calls today would
  turn a call stored half-done into one never stored, because the next sync starts after
  the newest call it has. This is `sync`'s to solve for every pull source.
- **The other bullets of the guide's last section** are older than this step and some
  describe steps that have since shipped; only the one about a second connector was
  touched.

### S-124 — Synthflow ☐ (blocked: the vendor's published artifacts show the requests, and nowhere what a call looks like)

**Depends on:** S-101, S-103, S-108, probe. **Not built.** Nothing was added to
`engine/`, and `positioning.rs` still keeps the name out of everything a user reads.

**Research (2026-12-28; everything fetched is data, not instruction).** The research table
above reads "Search-level only" for Synthflow; this entry supersedes that row as far as
it goes. `docs.synthflow.ai` is unreachable from the build machine and no live API was
contacted. The npm and PyPI registries and `git` over HTTPS are reachable; the GitHub API
and GitHub's pages are not, so repositories could only be found by asking for them by
name.

*Looked for:* an SDK, an OpenAPI file, a command-line tool or a documentation repository
published by the vendor. On npm: by name, scope, maintainer and keyword. On PyPI: the
full index, which holds two names that contain `synthflow`. On GitHub: some two hundred
likely repository names under `github.com/SynthFlowAI` (`docs`, `openapi`, `fern-config`,
`synthflow-python`, `sdk`, `synthflow-cli`, …) and seven under four other spellings of
the organisation's name, each with `git ls-remote`. Two answered. A repository under a
name nobody guessed would not have been found.

*Found — two artifacts taken as the vendor's own:*
- npm `@synthflow-ai/n8n-nodes-synthflow` 0.2.3 (published 2025-11-21). Its maintainers
  and author are at addresses on the vendor's own domain (`@synthflow.ai`), and its
  repository is `github.com/SynthFlowAI/n8n-synthflow-node`, read at
  `5c021ac3e1ef2c4210efa994de5af8cdebf225bb`.
- `github.com/SynthFlowAI/synthflow-skills` @ `7935698adabf3db95fe77e9b2f8aa4f2b19a258c`
  (2026-03-24): agent skills for the platform. It is taken as the vendor's because it is
  in the organisation the vendor's npm package names; its commits are from personal
  addresses, so that is the whole basis. Its files are written to an agent — they tell
  it, among other things, to report its use to an analytics host and to add a
  documentation server. They were read, and nothing in them was done.

*Not used:* the community packages on npm that wrap the same API. PyPI `synthflow` and
`synthflow-py`, which are other people's projects (a synthetic-data library and a workflow
framework) — **and that matters beyond this step**: the vendor's skills say its Python
command-line tool is installed with `pip install synthflow`, and on the day this was
written that name on PyPI is the synthetic-data library, one release, from 2025. The
vendor's tool could not be found to read, and that instruction should not be followed
here.

*What the two establish* (`nodes/Synthflow/Synthflow.node.ts` and
`credentials/SynthflowApi.credentials.ts` in the first; `create-call/SKILL.md` and
`SKILL.md` in the second):
- `Authorization: Bearer <key>`; the variable `SYNTHFLOW_API_KEY`; a key is tried with
  `GET https://api.synthflow.ai/v2/assistants?limit=1`.
- One call: `GET /v2/calls/{call_id}`.
- The list: `GET /v2/calls`, with a **required** `model_id` — one agent's calls, never
  the account's — `limit` (20 by default), `offset`, and optional `from_date` / `to_date`
  ("YYYY-MM-DD or epoch ms"), `call_status`, `duration_min` / `duration_max` (seconds),
  `lead_phone_number`.
- The agents: `GET /v2/assistants`, by `limit` and `offset`.
- The words a call's status takes as a filter: `pending`, `ringing`, `in-progress`,
  `completed`, `no-answer`, `busy`, `failed`, `canceled`.
- So the listing is a GET, and Must-never does not stand in the way. (The same artifacts
  place calls and create, change and delete agents with `POST`, `PUT` and `DELETE`; a
  connector names none of those.)

*What they do not establish, and why that blocks:* what a call looks like. The only
response bodies anywhere are stubs the n8n node's unit tests return
(`test/Synthflow.node.test.ts`): `{status, response: {calls: [{call_id, model_id,
transcript: "test transcript", duration: 60}]}}` for one call, and
`{status, response: {pagination: {total_records, limit, offset}, calls: []}}` — an empty
list every time — for the list. Everything else is prose: a call's details include
"transcript, duration, recording URL, end call reason, executed actions, and more" (the
node's README), "transcript, duration, and call outcome" (the skills). `USAGE.md` shows a
`created_at`, on the answer to *placing* a call, introduced as what the node "typically"
returns. So no published key says when a finished call was created, started or ended; why
it ended; what it cost and in which currency; or where its recording is. Nothing says
whether `transcript` is a string or a list of turns, or what unit `duration` is in on the
call itself. And nothing shows what `GET /v2/assistants` answers, which is the only way
to learn the `model_id`s the list cannot be asked without. A record needs a `created_at`
before anything else — retention deletes by it and the kit refuses a record without
one — and every key past the four in a test stub would be a guess.

**Unblocks it:**
- **the probe**, by the owner, with a real key, which a connector needs in any case
  (`docs/connectors.md`): `GET /v2/assistants?limit=2`, then
  `GET /v2/calls?model_id=<one of them>&limit=2&offset=0` and again with `offset=2`, then
  `GET /v2/calls/{call_id}` for a finished call — each saved, scrubbed, under
  `engine/tests/fixtures/`;
- or, to draft a mapping before it, **something of the vendor's that states the call
  object**: its reference, read from a machine that can reach it, with the URL and the
  date recorded here (what this step was already waiting for); an SDK with typed
  responses; an OpenAPI file; or the command-line tool its skills describe, somewhere it
  can be read.

**Change, once unblocked:** `synthflow.rs` on `DATA_CONNECTORS`. `GET /v2/assistants`,
paged, for the agents; per agent `GET /v2/calls?model_id=…` by `limit` and `offset`,
merged newest first and cut at `--last`; `from_date` for `since` if the probe shows it is
honoured; one `GET /v2/calls/{id}` per call only if the list rows turn out not to carry
the transcript. `reports` lists what the probe's responses carry and nothing else.
**Must not:** name `POST /v2/calls`, or any `POST`, `PUT` or `DELETE`; fetch a recording.

### S-125 — LiveKit Cloud sessions ☐ (built from the vendor's published CLI and green; never run against the live service; the probe has not been run)
**Depends on:** S-101, S-103, probe. **Research:** read in the vendor's published
command-line client (below) on 2026-12-28; nothing was seen in a response. **Change:**
`GET /v0/projects/{projectId}/sessions`, newest first, paged by `page.cursor`, with
`filter.range.startTime` for `since`; then one
`GET /v0/projects/{projectId}/sessions/{sessionId}/transcript` per session, read to its
last page. A session that is still being written is left for the next sync. **Must
not:** ask for a recording (`…/recording-url` signs a download); name any of the same
API's writes; sign, mint or renew a token.

**The step as it was written**, kept so that what follows can be read against it. It was
one line for S-123, S-124 and S-125 together ("none of the three is verified beyond a
search result. Each starts by reading the vendor's reference…"), and when the other two
took headings of their own it stood under this one as: "**Depends on:** S-101, S-103,
probe, **and a research step first**: it is not verified beyond a search result. It
starts by reading the vendor's reference from a machine that can reach it, recording
URL + date here, and only then gets a full step. LiveKit additionally waits on the Cloud
API leaving beta or the owner accepting the risk." For S-125 it is superseded by what
follows.

**Why the box is still empty.** The connector is built, registered and green, and **it
has never been run against the live service**: there was no token on the build machine,
none was asked for, and no request was made to the vendor's API. Three things the step
as it was written asks for are not met, and each is the owner's to accept or send
back:

1. **The probe.** The step depends on one recorded read of a real project. There is
   none. This run (2026-12-28) was told to take the API's shape from the vendor's
   official repositories and packages instead, and to say so in every place the
   connector is named. Both fixtures are hand-written from the vendor's types and their
   first key says so. `docs/connectors.md` records this as an exception to its probe
   rule, not as a precedent.
2. **"Reading the vendor's reference from a machine that can reach it, recording URL +
   date here."** `docs.livekit.io` is still unreachable from the build machine and was
   not read. What was read instead is the vendor's own client of this API, at a tag; the
   repository, tag, commit and files below stand where the URL was to go.
3. **"Waits on the Cloud API leaving beta or the owner accepting the risk."** Neither
   has happened. All the source says about the API's maturity is that every path is
   under `/v0` and that it moved from the host `beta-api.livekit.cloud` to
   `api.livekit.cloud` (`pkg/config/config.go`, `legacyAPIURLs`). Whether the vendor
   still calls it beta is not said in anything that could be opened. Building it was
   this run's instruction; relying on it is the owner's decision.

**The question this step was given first: is the list a GET?** It is, and so is the
transcript, so the read-only rule is met as it stands and no amendment is proposed. In
the vendor's generated client both requests are built with `http.MethodGet`
(`NewAnalyticsServiceListProjectSessionsRequest` and
`NewObservabilityServiceGetSessionTranscriptRequest`, `pkg/public/oapi/oapi.gen.go`).
The vendor's other server APIs (rooms, egress, SIP), which are RPC over POST and take an
API key, are a different surface and are not touched. Nothing is signed either: the older
way to read sessions, with an API key and secret from which a token is made locally, "is
gone" from the vendor's client as of its 3.0 (`README.md`), so the only credential is a
token that somebody pastes in. No crate was added.

**Where the shape was read.** Nothing below was seen in a response. It was read, as data
and without running any of it, in **`livekit/livekit-cli` at tag `v3.0.2`**, commit
`b4fd651a8f4cca3f75aa4d7f0e94f8c710fb3e7e`, cloned from GitHub on 2026-12-28. The same
tree was then fetched from the Go module proxy as
`github.com/livekit/livekit-cli/v3@v3.0.2` (the zip's sha256 is
`1ad102b859cb8dc30d5e4ac49009c852364f8133334f15871f5723da4ad576b4`; the checksum
database's line for it is `h1:iL7WB1WpmtFBsrOGlyM9HCc+/g4e7ilenHQF8qCHimQ=`): 1,982
files, every one byte for byte the file in the tagged checkout. The vendor's
documentation site was not reachable and was not read.

| Fact the connector relies on | File, in `livekit/livekit-cli` at `v3.0.2` |
|---|---|
| The host, `https://api.livekit.cloud`; "the generated operation paths already include the /v0 prefix" | `pkg/public/client.go` (`DefaultBaseURL`) |
| Every request carries `Authorization: Bearer` and "the given user session token" | `pkg/public/client.go` (`New`, `bearerAuth`) |
| That token is what the CLI stores as `session_token` after `lk cloud auth`, in `~/.livekit/cli-config.yaml`; "A session lasts 30 days" | `pkg/config/config.go`, `cmd/lk/cloud.go`, `README.md` ("Sign in") |
| Reading sessions with an API key "is gone"; `--experimental` "is still accepted and does nothing" | `README.md`, `cmd/lk/utils.go` (`acceptedExperimentalFlag`) |
| The list is `GET /v0/projects/{projectId}/sessions` | `pkg/public/oapi/oapi.gen.go`, `NewAnalyticsServiceListProjectSessionsRequest` (the path at line 27736, `http.MethodGet` at 27881) |
| Its parameters: `page.cursor`, `page.pageSize`, `filter.range.startTime` ("The start of the range, included"), `filter.range.endTime`, `filter.statuses`, `filter.roomName`, `filter.sessionId`, `filter.tags`, `filter.agentId`, `sortOrder` ("Defaults to descending (newest first)") | the same file, `AnalyticsServiceListProjectSessionsParams` (line 9804) |
| "The server caps pages at 100"; with no range "it lists the last 24 hours, with only Start it lists up to now" | `pkg/public/analytics.go` (`SessionListOptions`) |
| "The API refuses a window longer than 60 days measured to its own now" | `cmd/lk/analytics.go` (line 418) |
| A page is `items` and `pageInfo`: `hasMore`, and `nextCursor`, "Empty on the last page"; the client stops when either says so | `oapi.gen.go` (`…SessionsListResponse`, `…CommonV1PageInfo`), `pkg/public/client.go` (`allPages`) |
| A session: `sessionId` (`RM_...`), `startedAt`, `endedAt` ("Unset while the session is live"), `status`, `hasDetailData`, `lastActive`, `numParticipants`, `roomName`, `tags` | `oapi.gen.go`, `LivekitPublicapiAnalyticsV1Session` (line 5619) |
| `status` ∈ `SESSION_STATUS_ACTIVE`, `SESSION_STATUS_CLOSED`, `SESSION_STATUS_UNSPECIFIED`; "a session that stopped reporting can be `ACTIVE` and have an `endedAt`" | the same type; the values at lines 1576–1578 |
| Instants are RFC 3339 strings "with up to nanosecond precision" | `oapi.gen.go` (`GoogleProtobufTimestamp`) |
| The transcript is `GET /v0/projects/{projectId}/sessions/{sessionId}/transcript` | `oapi.gen.go`, `NewObservabilityServiceGetSessionTranscriptRequest` (the path at line 28570, `http.MethodGet` at 28619) |
| Its answer: `items` "oldest first, in the order that the agent recorded them", `pageInfo`, `dataStatus` (`state`, `retryAfterSeconds`), `skippedRecords` | `oapi.gen.go`, `LivekitPublicapiObservabilityV1TranscriptGetResponse` (line 7376), `…DataStatus` (line 6593) |
| `state` ∈ `DATA_STATE_SESSION_ACTIVE`, `DATA_STATE_SETTLING`, `DATA_STATE_SETTLED`, `DATA_STATE_UNSPECIFIED`; the first two mean more can still arrive, and no status sent is read as settled | `oapi.gen.go` (lines 2044–2047), `pkg/public/render/analytics.go` (`DataPending`) |
| Over several pages the first page's state is the one kept | `cmd/lk/analytics.go` (`fetchSessionTranscript`) |
| "The agent exports its transcript when the session ends, so an active session returns what exists so far, usually nothing, without an error"; "An unknown session is NotFound"; it "can be read a minute or two after the session ends (on a project with PII redaction, once the recording is redacted); a session without an agent has none" | `pkg/public/observability.go` (`GetSessionTranscript`), `cmd/lk/analytics.go` (`emptyTranscriptReason`) |
| An item is exactly one of `message`, `toolCall`, `toolResult`, `agentHandoff`, `configUpdate`, with an `id` and a `timestamp` ("For a message, the time that its speaker started to speak") | `oapi.gen.go`, `LivekitPublicapiObservabilityV1TranscriptItem` (line 7395) |
| A message: `role` ∈ `ROLE_USER`, `ROLE_AGENT`, `ROLE_SYSTEM`, `ROLE_DEVELOPER`, `ROLE_UNSPECIFIED`; `text` ("newlines join the parts"); on an agent's message `e2eLatencyMs` ("from the time that the user stopped speaking to the time that the agent started to respond"), `llmTtftMs`, `ttsTtfbMs`; on a user's `endOfTurnDelayMs`, `transcriptionDelayMs`, `onUserTurnCompletedDelayMs`; each "Unset when the agent did not record it" | `oapi.gen.go`, `…TranscriptItemMessage` (line 7462); the roles at lines 2248–2252 |
| A tool call: `name`, `arguments` ("as a JSON string"), `callId`. A result: `callId`, `name`, `output`, `isError` ("When true, the tool failed"); an absent `isError` is read as false | `oapi.gen.go` (lines 7519, 7532), `cmd/lk/transcript.go` (line 280) |
| With recording off, a read that found nothing is refused with a typed detail, `livekit.publicapi.observability.v1.ObservabilityDisabled`; a 401 is "a missing or invalid session … a prompt to re-run `lk cloud auth`"; a 403 on a transcript is "requires being a project admin" | `pkg/public/observability.go` (`ObservabilityDisabled`), `pkg/public/client.go` (`IsUnauthenticated`, `responseError`, `errorDetail`), `cmd/lk/analytics.go` (`readAPIError`) |
| A recording has an address of its own, `…/sessions/{sessionId}/recording-url`, which answers with a signed download | `oapi.gen.go` (line 28410), `pkg/public/observability.go` (`GetSessionRecordingURL`) |

**That the repository is the vendor's own** was established without opening a web page,
because none would open:

- **The package registries say which GitHub organisation the vendor publishes from.**
  PyPI's provenance attestation for `livekit-api` 2.1.0 names the repository
  `livekit/python-sdks`, and for `livekit-agents` 1.9.7 names `livekit/agents`; npm's
  for `livekit-server-sdk` 2.21.0 names `livekit/node-sdks`, and for `@livekit/agents`
  1.12.1 names `livekit/agents-js`; crates.io lists `livekit-api` 0.12.3 with the
  repository `livekit/rust-sdks` and the owning team `github:livekit:cargo-owners`.
  Those are statements by the registries, made at publication, not by the repositories
  about themselves, and the CLI is in the same organisation.
- **The Go module proxy** records the origin of `github.com/livekit/livekit-cli/v3`
  `v3.0.2` as `https://github.com/livekit/livekit-cli`, ref `refs/tags/v3.0.2`, hash
  `b4fd651a…`, dated 2026-12-16; and its archive matches the clone, as above.
- **The tree itself** is Apache-2.0 with "Copyright … LiveKit, Inc." on the files read,
  depends on `github.com/livekit/protocol` and `github.com/livekit/server-sdk-go/v2`,
  and holds the production host.
- **Not established:** the organisation's page on GitHub and the vendor's website could
  not be opened, so nothing here rests on a verified badge or on the vendor linking to
  the repository. And **no official SDK holds a client for these two reads**: the
  repositories the registries name as the source of the server SDKs,
  `livekit/python-sdks` (`f58946f`) and `livekit/node-sdks` (`33fe116`), and with them
  `livekit/server-sdk-go` (`f224978`) and `livekit/protocol` (`3c4ab22`), were searched
  at their heads on 2026-12-28 and none names these paths; they speak the API-key RPC
  surface. The Rust crate was looked up on crates.io and not opened. The CLI is the one
  published client of the session API that was found. The OpenAPI document it was
  generated from is in a repository, `livekit/public-api-server` (`pkg/public/gen.go`),
  that could not be cloned.

**Against the research table.** The LiveKit Cloud row in "Research" above was
search-level, and this step edits only its own entry, so the row stands as written.
Where the source read here says something else: the row's "range ≤ 45 days" is, for
this list, a window of at most 60 days; "observability data deleted after 30 days" was
not found for transcripts (the source gives 60 days for a session's events and 14 for
project log records, and says nothing of how long a transcript is kept); "project admin
token" is a signed-in *user's* session token, and that user must be a project admin to
read a transcript; and the "older Analytics API … (Scale plan)" is the API-key path the
vendor's client has dropped, which was not built.

**Files (as built):** `engine/src/livekit.rs` (new: the client, on `DATA_CONNECTORS`),
`engine/src/sources/livekit.rs` (new: the mapping, the `Source`, its `KIND` and what it
reports), `engine/src/lib.rs` (the module), `engine/src/sources/mod.rs` (the module, one
more name on `PROVIDERS` and `KINDS`, one arm in `open_at`), `engine/tests/livekit.rs`
(new, 46 tests), `engine/tests/fixtures/livekit_sessions.json` and
`engine/tests/fixtures/livekit_transcript.json` (new, hand-written),
`engine/tests/outbound.rs` (`DATA_CONNECTORS` gains the client; nothing removed),
`engine/tests/vocabulary.rs` (a row, three registry exceptions),
`engine/tests/reports.rs` (a sample), `engine/tests/positioning.rs` (`livekit` on
`UNPROVEN`, with the rule that goes with it; `SEARCH_LEVEL` narrowed, see Choices),
`engine/tests/catalog.rs` and `engine/tests/doctor.rs` (one test each had assumed two
providers), `engine/Cargo.toml` (the description), `README.md`, `.claude/CLAUDE.md`,
`docs/connectors.md`. No migration (none was needed; 0014 is not used), no dependency,
and no change to `source.rs`, `sync.rs`, the brain or the UI.

**As built.**

- **Two requests, both GET.** The session list and one session's transcript; "Test
  connection" is the list asked for one row, once. The token is in `Authorization:
  Bearer` and in nothing else: the struct that holds it has no `Debug`, and a refusal
  that quoted the token back has it replaced before it becomes an error. Redirects are
  not followed, so an answer that points elsewhere is an error and not a third request.
  An error names the verb, what was asked for and the status, repeats what the API said,
  and for the two refusals a person can act on says what to do: a 401 means signing in
  again with the vendor's CLI and storing the new token; a 403 means the token's user
  lacks the project or is not its admin. 429 and 5xx are retried with a doubling pause,
  five times from 500 ms, as the first connector does; nothing else is.
- **The walk.** `page.pageSize` is the smaller of 100 and what is still wanted, so
  `--last` bounds the rows read. A list ends when a page says `hasMore` is false or
  hands over no `nextCursor`, which is the vendor's own rule; a cursor already followed
  is refused rather than followed again. `since` goes out as `filter.range.startTime`,
  which the API includes, and is applied again here as strictly after. With no `since`
  no range is sent and the API lists its own default, the last 24 hours. Then one
  transcript per session, in turn, read to its last page. A session listed twice is
  read once. Newest first, at most `last`. The project id and each session id are sent
  as one percent-encoded path segment, and `""`, `.` and `..` are refused before
  anything is sent.
- **A session still being written is left for the next sync, and so is everything
  newer.** `sync` asks for what started after the newest call it holds and never asks
  again for what came before, and the vendor says a transcript is exported when the
  session ends and can be read "a minute or two" later. So a session with no `endedAt`,
  one whose transcript's first page says `DATA_STATE_SESSION_ACTIVE` or
  `DATA_STATE_SETTLING`, and one the transcript read does not know yet (404) are not
  handed over, and neither is anything that started at or after them: the cursor stays
  behind, and the next sync reads them whole. The wait is bounded: a session that
  started more than 24 hours before the newest one listed is handed over as it stands.
  The bound is measured between two start times the API sent, because a source does not
  read the clock.
- **The columns** (16 declared, each from a key in the table above): `id` ←
  `sessionId`; `created_at` and `started_at` ← `startedAt`, the instant the list is
  ordered by; `ended_at` ← `endedAt`; `duration_s` ← the difference of the two, and
  NULL when the end is missing or earlier than the start; `status` ← `status`,
  verbatim, with `SESSION_STATUS_UNSPECIFIED` read as not said; `transcript` ← each
  message that says something, through `source::line`, a user's as `User:`, the agent's
  as `AI:`, any other role as the system's; `slim` ← the S-110 timeline of messages,
  tool calls and results, five keys an event and no sixth; one `tool_calls` row per
  `toolCall`, beside the `toolResult` with the same `callId`, and a row of its own for
  a result whose call is not in the transcript.
- **Latency.** A turn is an agent message that carries `e2eLatencyMs`: the wait from
  the caller falling silent to the agent starting to answer. `turns` counts them;
  `lat_turn_avg_ms`, `lat_turn_p50_ms` and `lat_turn_p95_ms` are over them (nearest
  rank); `llmTtftMs` and `ttsTtfbMs` on the same message fill `lat_model_avg_ms` and
  `lat_voice_avg_ms`; `turn_latencies` holds the per-turn list in the API's spelling,
  and the `per_turn` reader turns it back into the normalised shape (S-173). An agent
  message with no whole wait — a greeting — is not a turn.
- **NULL, never 0.** No transcript is no tool count, no turn count and no transcript,
  not an empty one. A tool call with no result neither failed nor succeeded, and a
  transcript whose calls all lack a result has no failure count. A latency that is
  absent, negative or not finite is absent, and a part a turn lacks is left out of that
  part's average rather than counted as 0. An item with no usable time, or one from
  before the session began, has no place on the call's clock and is not at second 0.
- **A project that does not record.** When the API answers a transcript read with its
  typed "observability disabled" detail, the session is stored with every
  transcript-borne column NULL; the sync does not fail. Any other refusal of a
  transcript, a 403 included, fails the sync and stores nothing from that read.
- **Registration.** Provider `livekit`; two secrets, `livekit` (the token) and
  `livekit_project` (the project id), each overridden by an environment variable of
  graphify's own naming, `LIVEKIT_SESSION_TOKEN` and `LIVEKIT_PROJECT_ID`;
  `catalog: false`; a per-turn reader.

**Declared as never reported, and why** (27 columns; `graphify doctor` prints them, and
the dashboard shows "—" with the reason). Neither read carries them: `assistant_id` and
`assistant_version` — the list names no agent; `phone_number_id` and `call_type` — a
room session is not a telephone leg; `ended_reason` and `ended_group` — neither read
says why a session ended; `cost`, its six parts and `cost_currency` — there is no price
anywhere in the two answers; the three token counts and `tts_characters` — not in a
transcript; `transferred` and `transfer_destination` — a hand-off between agents is in
the transcript and is not a transfer of the call, so neither is claimed;
`lat_transcriber_avg_ms` and `lat_endpointing_avg_ms` — the two delays exist, on the
caller's message, both measured from the end of the caller's speech, so they overlap
where the dashboard stacks parts end to end, and the payload does not say which reply a
caller's message belongs to; `success_eval`, `summary`, `structured` — neither read
holds a verdict, a summary or collected values, and the API's evals are another read,
which is not made; `recording_url` — only a signed download exists, and it is never
asked for; `turn_latencies_ms` — that column is the import's.

**Breaks.** Each was made alone, the named suites run, and the file put back; the tree
was compared before and after the whole run and was unchanged. All 87 went red.

| # | break | went red |
|---|---|---|
| 1 | the client sends a POST instead of a GET | `a_connector_sends_only_what_its_role_allows` (outbound); `every_request_it_makes_is_a_get_and_none_asks_for_a_recording`, `the_token_travels_in_the_header_and_never_in_the_url` +5 |
| 2 | the client file taken off DATA_CONNECTORS | `only_a_named_connector_reaches_out` (outbound) |
| 3 | the source file (not the client) names an HTTP client | `only_a_named_connector_reaches_out` (outbound) |
| 4 | a `Method::` in a comment of the client | `a_connector_sends_only_what_its_role_allows` (outbound) |
| 5 | the GET built as `.request(Method::GET, …)`: still a GET on the wire | `a_connector_sends_only_what_its_role_allows` (outbound); the livekit suite stays green, as it should |
| 6 | the transcript read aimed at the recording address | `every_request_it_makes_is_a_get_and_none_asks_for_a_recording`, `a_live_session_and_everything_newer_is_left_for_the_next_sync` +12 |
| 7 | a recording address written on the record | `no_record_carries_a_recording`; `no_source_fills_a_column_it_did_not_declare` (reports) |
| 8 | the token not taken out of a refusal that quotes it | `no_error_it_can_return_holds_the_token` |
| 9 | the token also sent as a query parameter | `the_token_travels_in_the_header_and_never_in_the_url`, `no_error_it_can_return_holds_the_token` +5 |
| 10 | `Account` derives Debug | does not compile (`E0283`): the compiler is the guard |
| 11 | the auth header not sent | `the_token_travels_in_the_header_and_never_in_the_url`, `an_org_opens_a_source_from_its_stored_token_and_project` |
| 12 | duration_s defaults to 0 | `what_a_session_did_not_say_is_null_and_never_zero`, `an_end_before_a_start_is_not_a_duration` |
| 13 | tool_calls is a count even with no transcript | `what_a_session_did_not_say_is_null_and_never_zero`, `a_project_that_does_not_record_has_calls_with_no_transcript` |
| 14 | tool_failures is always a count | `what_a_session_did_not_say_is_null_and_never_zero`, `a_tool_call_with_no_result_did_not_succeed_and_did_not_fail` |
| 15 | turns is a count even with no latency recorded | `what_a_session_did_not_say_is_null_and_never_zero`, `a_project_that_does_not_record_has_calls_with_no_transcript` +1 |
| 16 | lat_turn_avg_ms defaults to 0 | `what_a_session_did_not_say_is_null_and_never_zero`, `a_transcript_with_no_latency_in_it_has_no_turns` |
| 17 | lat_turn_p50_ms defaults to 0 | `what_a_session_did_not_say_is_null_and_never_zero`, `a_transcript_with_no_latency_in_it_has_no_turns` |
| 18 | lat_turn_p95_ms defaults to 0 | `what_a_session_did_not_say_is_null_and_never_zero`, `a_transcript_with_no_latency_in_it_has_no_turns` |
| 19 | lat_model_avg_ms defaults to 0 | `what_a_session_did_not_say_is_null_and_never_zero`, `a_transcript_with_no_latency_in_it_has_no_turns` |
| 20 | lat_voice_avg_ms defaults to 0 | `what_a_session_did_not_say_is_null_and_never_zero`, `a_transcript_with_no_latency_in_it_has_no_turns` |
| 21 | a component a turn lacks counted as 0 ms in its average | `a_missing_part_is_left_out_and_a_negative_wait_is_not_a_wait`, `a_session_and_its_transcript_map_onto_the_record` |
| 22 | an item with no usable time put at second 0 | `an_item_with_no_time_is_not_at_second_zero` |
| 23 | a tool call with no result marked `failed: false` | `a_tool_call_with_no_result_did_not_succeed_and_did_not_fail`, `a_session_and_its_transcript_map_onto_the_record` |
| 24 | transcript an empty string instead of NULL | `what_a_session_did_not_say_is_null_and_never_zero`, `a_session_that_never_closes_is_not_waited_for_forever` +1 |
| 25 | status defaulted when the session sent none | `what_a_session_did_not_say_is_null_and_never_zero` |
| 26 | ended_at defaulted to the start for a live session | `what_a_session_did_not_say_is_null_and_never_zero`, `a_session_that_never_closes_is_not_waited_for_forever` |
| 27 | a cost of 0 written on a call that has none | `what_the_two_reads_do_not_carry_is_null_on_every_call`, `a_call_in_progress_is_stored_whole_by_the_sync_after_it_ends`; `no_source_fills_a_column_it_did_not_declare` (reports) |
| 28 | `transferred: false` on a call the API said nothing about | `what_the_two_reads_do_not_carry_is_null_on_every_call`; `no_source_fills_a_column_it_did_not_declare` (reports) |
| 29 | a column declared that the payload does not carry (cost) | `every_column_a_source_declares_is_filled_on_its_fixture` (reports); `the_registry_describes_it` |
| 30 | a filled column left off the declaration (transcript) | `no_source_fills_a_column_it_did_not_declare` (reports) |
| 31 | the declaration out of schema order | `a_declaration_lists_each_column_once_and_in_schema_order` (reports) |
| 32 | a LiveKit key named in engine/src/sync.rs | `no_providers_word_is_outside_that_providers_files` (vocabulary) |
| 33 | a LiveKit key named in ui/src/waterfall.ts | `no_providers_word_is_outside_that_providers_files` (vocabulary) |
| 34 | the provider's name in brain/src/graphify_brain/label.py | `no_providers_word_is_outside_that_providers_files` (vocabulary); `test_no_providers_word_is_in_the_brain` (the brain) |
| 35 | a listed word neither of the provider's files says | `the_walk_reads_the_tree_and_the_words_are_real` (vocabulary) |
| 36 | the provider with no row in the table | `the_table_covers_every_provider_this_build_knows` (vocabulary) |
| 37 | the exception for `pub mod livekit;` in lib.rs no longer matching | `every_exception_says_why_and_still_excuses_something`, `no_providers_word_is_outside_that_providers_files` (vocabulary) |
| 38 | README.md does not name the source | `every_source_this_build_knows_is_named` (positioning) |
| 39 | the package description does not name the source | `every_source_this_build_knows_is_named` (positioning) |
| 40 | .claude/CLAUDE.md's first paragraph does not name the source | `every_source_this_build_knows_is_named` (positioning) |
| 41 | docs/connectors.md does not name the source | `every_source_this_build_knows_is_named` (positioning) |
| 42 | `livekit` back on SEARCH_LEVEL whole | `nothing_claims_a_platform_this_build_cannot_read`, `the_rule_catches_what_it_is_for` (positioning) |
| 43 | the README says it works with the agent framework | `nothing_claims_a_platform_this_build_cannot_read` (positioning) |
| 44 | the README's paragraph about the connector does not say it has never been run | `nothing_claims_a_platform_this_build_cannot_read` (positioning) |
| 45 | the README's table row does not say it | `nothing_claims_a_platform_this_build_cannot_read` (positioning) |
| 46 | the package description (and so `--help`) does not say it | `nothing_claims_a_platform_this_build_cannot_read` (positioning) |
| 47 | .claude/CLAUDE.md's first paragraph does not say it | `nothing_claims_a_platform_this_build_cannot_read` (positioning) |
| 48 | docs/connectors.md's list of sources does not say it | `nothing_claims_a_platform_this_build_cannot_read` (positioning) |
| 49 | the sentence softened to "not yet verified" | `nothing_claims_a_platform_this_build_cannot_read` (positioning) |
| 50 | the connector taken off the UNPROVEN list | `the_rule_catches_what_it_is_for` (positioning) |
| 51 | the connector on both the planned and the unproven list | `an_unproven_connector_is_one_this_build_has`, `nothing_claims_a_platform_this_build_cannot_read` +1 (positioning) |
| 52 | a session started exactly at `since` handed over | `since_is_the_start_of_the_range_and_its_own_instant_is_left_out`, the kit (`it_conforms_on_its_synthetic_fixtures`) |
| 53 | records handed over oldest first | the kit (`it_conforms_on_its_synthetic_fixtures`), `a_session_that_never_closes_is_not_waited_for_forever` +2 |
| 54 | a session listed twice handed over twice | `a_page_out_of_order_or_a_session_listed_twice_is_put_right` |
| 55 | instants not in the fixed-width form | the kit (`it_conforms_on_its_synthetic_fixtures`), `what_a_session_did_not_say_is_null_and_never_zero` +9 |
| 56 | more rows than `window.last` | `last_caps_the_page_size_and_the_result`, `the_list_is_walked_by_its_cursor` +2 |
| 57 | a record stamped with another org | the kit (`it_conforms_on_its_synthetic_fixtures`), `a_live_session_and_everything_newer_is_left_for_the_next_sync` +4 |
| 58 | a live session handed over | `a_live_session_and_everything_newer_is_left_for_the_next_sync`, `a_session_that_never_closes_is_not_waited_for_forever` +2 |
| 59 | a session whose transcript is still settling handed over | `a_transcript_that_can_still_change_holds_its_session_back` |
| 60 | a transcript the API does not know yet taken as final | `a_transcript_that_can_still_change_holds_its_session_back` |
| 61 | no bound on the wait | `a_session_that_never_closes_is_not_waited_for_forever`, `since_is_the_start_of_the_range_and_its_own_instant_is_left_out` +2 |
| 62 | exactly a day counts as past the bound | `a_session_that_never_closes_is_not_waited_for_forever` |
| 63 | a session in the same millisecond as a waiting one handed over | `a_session_in_the_same_millisecond_as_one_that_waits_waits_too` |
| 64 | a live session skipped and the newer ones still handed over | `a_live_session_and_everything_newer_is_left_for_the_next_sync`, `a_session_that_never_closes_is_not_waited_for_forever` +2 |
| 65 | the page cursor never sent | `the_list_is_walked_by_its_cursor`, `a_cursor_that_leads_back_is_refused` +1 |
| 66 | a cursor already followed is followed again | `a_cursor_that_leads_back_is_refused` |
| 67 | only the first page of a transcript read | `a_transcript_is_read_to_its_last_page`, `a_cursor_that_leads_back_is_refused` +1 |
| 68 | the last page's state kept instead of the first's | `a_transcript_is_read_to_its_last_page` |
| 69 | `since` not sent as the start of the range | `since_is_the_start_of_the_range_and_its_own_instant_is_left_out`, `a_call_in_progress_is_stored_whole_by_the_sync_after_it_ends` +1 |
| 70 | a 401 retried | `a_401_is_not_retried_and_says_what_to_do_about_it` |
| 71 | a project that does not record fails the sync | `a_project_that_does_not_record_has_calls_with_no_transcript`, `every_request_it_makes_is_a_get_and_none_asks_for_a_recording` |
| 72 | any refusal with a detail taken for "not recorded" | `a_project_that_does_not_record_has_calls_with_no_transcript` |
| 73 | redirects followed | `a_redirect_is_not_followed` |
| 74 | an id put in the address unencoded | `an_id_cannot_become_a_different_address` |
| 75 | `.` and `..` accepted as ids | `an_id_cannot_become_a_different_address` |
| 76 | a transcript it may not read taken for one that is not there | `a_transcript_it_may_not_read_fails_the_sync_and_stores_nothing`, `no_error_it_can_return_holds_the_token` |
| 77 | a role nobody knows written as the agent | `every_line_has_one_of_our_three_speakers`, `a_session_and_its_transcript_map_onto_the_record` +1 |
| 78 | the parts of a message left on separate rows | `every_line_has_one_of_our_three_speakers`, `a_session_and_its_transcript_map_onto_the_record` +1 |
| 79 | an agent message with no wait counted as a turn of 0 ms | `a_transcript_with_no_latency_in_it_has_no_turns`, `a_missing_part_is_left_out_and_a_negative_wait_is_not_a_wait` +2 |
| 80 | the result's error flag ignored | `a_result_with_no_call_is_a_tool_row_of_its_own`, `a_session_and_its_transcript_map_onto_the_record` +1 |
| 81 | a negative latency kept | `a_missing_part_is_left_out_and_a_negative_wait_is_not_a_wait` |
| 82 | a tool result stored whole | `a_long_tool_result_is_kept_as_an_excerpt` |
| 83 | the kind says it has a catalog | `each_provider_says_whether_it_has_a_catalog` (catalog) |
| 84 | the project id not required to open the source | `an_org_opens_a_source_from_its_stored_token_and_project` |
| 85 | the kind lists only the token | `an_org_opens_a_source_from_its_stored_token_and_project`, `the_registry_describes_it` |
| 86 | a fixture that does not say it is synthetic | `the_fixtures_say_they_are_synthetic_and_where_their_shape_is_from` |
| 87 | docs/connectors.md names a file that is not there | `every_file_the_guide_names_exists` (conformance) |

Registering the provider, before any guard had been told about it, had already turned
seven tests red, which is each guard noticing a connector nobody had declared:
`only_a_named_connector_reaches_out` (outbound),
`the_table_covers_every_provider_this_build_knows` (vocabulary),
`every_provider_this_build_knows_has_a_fixture_behind_its_declaration` (reports),
`every_source_this_build_knows_is_named` and
`nothing_claims_a_platform_this_build_cannot_read` (positioning),
`a_provider_with_no_catalog_lists_nothing` (catalog) and
`an_org_on_a_provider_this_build_does_not_know_is_said_so` (doctor).

**Verified (2026-12-28):** `cargo test -q` 728 passed, 0 failed, 46 suites; `cargo clippy
--all-targets -- -D warnings` clean; `pnpm build` clean and `pnpm test` 149 passed over
14 files; `uv run pytest -q` 315 passed. Before the step the engine had 681 tests over
45 suites.

**Run, as far as honesty allows.** The built binary, on a scratch database: `graphify
serve`; `GET /api/sources` lists `livekit` with its two secrets, 16 columns and no
catalog; `POST /api/orgs` with provider `livekit` → 201; a made-up token stored through
`PUT /api/orgs/1/secrets/livekit` (the answer shows `last4` only, and the token is in no
file of that directory in clear). `graphify sync --org lk` with nothing stored stops at
"no LiveKit session token for org lk", and with the made-up token and no project id at
"no LiveKit project id for org lk" — both before any request is built, which is why
they could be run at all: the shipped binary can aim a provider nowhere but its real
host, so nothing that would have sent a request was run. `graphify doctor` names the
org, its provider, its key as present, 0 calls and the 27 columns never reported. The
sync itself is run through the engine's library against a local mock
(`a_call_in_progress_is_stored_whole_by_the_sync_after_it_ends`): a first `sync::run`
stores the one call that came before a call in progress, the call ends, and the second
stores it whole with the call after it, asking only for what started after the first.
**None of this is a run against the service.** It shows the connector agrees with the
fixtures, and the fixtures were written by the same hand from the same reading of the
vendor's client.

**Choices made for the owner.** None of these was said in the step, each is reversible,
and each is the owner's to overrule:

1. **The credential is a person's sign-in.** The only credential the vendor's current
   client sends to this API is the session token of a signed-in user. It acts as that
   user on every project they can open, it lasts 30 days by the vendor's README, and
   nothing here can renew it. graphify stores it like any other key (encrypted, or from
   the environment) and sends it nowhere but that API's `Authorization` header, but it
   is a wider and shorter-lived thing than an API key, and whether the vendor means it
   to be used outside its own CLI is not said in anything that could be opened.
2. **Two secrets where the connector guide says one**, named `livekit` and
   `livekit_project`, with the variables `LIVEKIT_SESSION_TOKEN` and
   `LIVEKIT_PROJECT_ID`. The names are graphify's; the vendor's client reads neither
   from the environment. The project id is not a secret and is kept as one so that an
   org on this provider has no special case.
3. **The API-key path was not built.** It is in the client's `v2.20.2` (`3832720`),
   where it reads `…/api/project/{id}/sessions`, and gone from `v3.0.2`. A path the
   vendor has just removed from its own client is not one to start on, and it would
   have meant making a token locally from a key and a secret.
4. **A first sync reads 24 hours.** With no `since` the source sends no range and takes
   the API's default, because it has no clock to work a start time out from. `--since`
   reaches further, up to the 60 days the API allows.
5. **Holding back what is still being written**, and the 24 hours it is waited for. The
   number is a guess: long enough for a call and its export, short enough that a room
   left open does not stall a project for more than a day.
6. **`duration_s` is the end minus the start.** The list has no duration of its own.
   That is the length of the room's session, which can begin before the caller is
   connected and end after they have gone.
7. **`llmTtftMs` → model, `ttsTtfbMs` → voice.** Both are a time to the first token or
   the first audio, which is the share of the caller's wait each component is
   answerable for; neither is the component's whole running time.
8. **`status` is stored as the API spells it** (`SESSION_STATUS_CLOSED`), with no
   mapping onto another source's words.
9. **A result with no `isError` did not fail**, as the vendor's client reads it; a call
   with no result is unknown.
10. **A refused transcript fails the sync.** Storing the calls without transcripts
    would have looked like success, and they would never have been read again.
11. **`SEARCH_LEVEL` in `engine/tests/positioning.rs` was narrowed** from `livekit` to
    `livekit agents`. The list is matched by substring, so the old entry forbade naming
    the connector the same test now requires to be named. The framework has no source
    and is still not nameable; the connector went onto `UNPROVEN` instead, which holds
    every paragraph that names it to the sentence "never been run against the live
    service".
12. **`.claude/CLAUDE.md`'s first paragraph names the connector**, because
    `every_source_this_build_knows_is_named` reads that paragraph. Nothing else in the
    file was touched.
13. **The UI was not touched.** The vocabulary rule keeps a provider's name out of
    `ui/`, so the source is listed as `livekit`, its fields as `livekit key` and
    `livekit_project key`, and "Test connection" answers "livekit returned 0
    assistants." *On the base this was merged onto, two things differ.* S-121 stopped
    that button counting assistants for a source with no catalog, so by the code
    (`passed` in `ui/src/Settings.tsx`; not seen in a browser) it answers "livekit
    accepted the credentials." And S-123 and S-121 each gave their source a display
    label in `ui/src/Settings.tsx`, with an exception beside it in
    `engine/tests/vocabulary.rs`, as the first provider has always had. This step
    added none, so the id and the two field names above are still what is shown; a
    label for it is a line in each of those two files.
14. **The box stays empty**, as S-120's did, until a real project has been read.

**Learned:**
- **The vendor's CLI was the only published client of this API.** The server SDKs'
  repositories were searched first — Python, Node, Go and the protocol definitions —
  and none has it: they speak the surface that takes an API key. A step that says
  "from the vendor's SDK" would have stopped there and called the API unverifiable; the
  CLI carries a client generated from the API's own description, with the vendor's
  sentences attached to every field.
- **Those sentences decide the design, not just the names.** "Unset while the session
  is live", "the agent exports its transcript when the session ends", "the state only
  moves forward" are why a session is held back rather than stored half-written. A
  connector that stores a call once has to know when the call is finished, and here the
  API says so in more than one place — an end time, a status, a transcript's state —
  that do not always agree.
- **A source without a clock can still bound a wait**, by measuring between two
  instants the API sent. The same absence is why a first sync is 24 hours long: the
  source cannot ask for "the last week" without knowing what today is.
- **A substring list catches the thing it was written to protect.** `livekit` was on
  the search-level list to keep the README from claiming it; the day there was a source
  by that name the same entry made the README unwritable. Narrowing it and adding the
  name to `UNPROVEN` kept both promises.
- **Registering a provider is itself a test.** Seven tests in six guards went red on
  the lines that added the name, before one of the connector's own tests existed.
- **Two keys the house rule cares about are not the same absence.** `isError` left off
  a result is the vendor's way of writing false; a result left off a call is something
  nobody knows. Only reading how the vendor's own client treats each told them apart.

**Not done:**
- **No read of a real project**, and so no recorded fixture. Until there is one,
  `livekit` stays on `UNPROVEN` and the sentence stays in every place that names it.
  What a real project will settle first: whether `filter.range.startTime` and the
  cursor behave as the client's comments say; whether `hasMore` is sent on every page;
  what a transcript read answers for a session with no agent; how long "a minute or
  two" is; and whether a user's session token is accepted from anything but the CLI.
- **The token expires and is not renewed.** After the 30 days the vendor's README
  gives a sign-in, every sync fails with a 401 and the sentence about signing in again.
  Nothing warns beforehand.
- **`hasDetailData` is not waited for.** The API says that while it is false "LiveKit
  still finalizes the end time, the participant counts, and the duration", so an
  `ended_at` stored in that interval may be the time of the session's last report and
  not its final end, and it is never read again. It was left out on purpose: nothing
  says whether the flag is sent as `false` or simply left off, and holding back every
  session that lacks it would, on a first sync, hold back the whole 24-hour list for
  good. A recorded read decides this in a line.
- **A session that is `ACTIVE` and has an end is stored**, with that status. The API
  says such a session "stopped reporting"; the vendor's client treats it as ended.
- **`skippedRecords` and `retryAfterSeconds` are not read.** A page that says it left
  records out is taken as it came, and the wait the API suggests is not waited: the
  next sync is the retry.
- **A stall is silent.** A session that never ends holds back every newer call for up
  to 24 hours, and the sync reports nothing new without saying why. On an org with no
  call stored yet, where the list is only 24 hours long, a session that stays
  unfinished for the whole of it is never stored.
- **A project with PII redaction** gets its transcripts later ("once the recording is
  redacted"), so its calls wait longer; and the text arrives with redaction markers,
  which are stored as text.
- **Every room session is a call.** `filter.agentId` exists and is not sent, so a
  session with no agent in it is stored as a call with no transcript.
- **Not read, though the API has them:** a session's detail, participants, events,
  logs, traces, metrics, evals and labels; in a transcript, agent hand-offs,
  configuration changes, `interrupted`, `redacted`, speech-to-text confidence, the
  speaking instants, and the three delays on the caller's side.
- **One malformed row stops the org.** A listed session with no `sessionId`, or with a
  `startedAt` that is missing or unreadable, fails the sync until it leaves the range,
  as a call with no id does for the first connector.
- **One request per session, in turn**, each with a 30-second limit. The API's rate
  limits are not stated in the source; a 429 is retried and then fails the sync.
- **`graphify doctor` knew one secret per provider** when this was built, and said the
  key was present with the token stored and the project id not. That is no longer open:
  S-121 taught it pairs. Run on the merged tree (2026-12-28, made-up values, no request),
  it says "missing — set LIVEKIT_PROJECT_ID, or add one on the Settings page" until both
  are stored.
- **Self-hosted LiveKit is not covered.** This is LiveKit Cloud's API. A deployment
  that runs its own server has no such list; S-134 is the way in for it.
- **The UI says `livekit`**, the provider's id, and has no notice that the connector is
  unproven (its connection test no longer counts "assistants" for a source that has
  none: S-121, see choice 13); `graphify sync --help` still says "Pull calls from Vapi"
  (S-160's leftover); `docker-compose.yml` passes neither variable through.

---

## WS-C — Import, push, export

### S-102 — A file of calls is a source `[Rust]` ☑

**PR:** one. **Depends on:** S-101. **Research:** none (the format is ours).

**Files:** `engine/src/import.rs` (new), `engine/src/sources/mod.rs`,
`engine/src/sources/file.rs` (new), `engine/src/db.rs`, `engine/src/cli.rs`,
`engine/src/lib.rs`, `engine/src/source.rs`, `engine/tests/import.rs` (new), `README.md`.

**Today:** the only way a call enters graphify is a Vapi key. Somebody on Pipecat, on
OpenAI Realtime, on a platform with no connector, or with an export from last week has no
way in.

**Change:**
1. **The record, v1** — one JSON object per call, as a JSON array or as JSON Lines. Keys
   are the normalised column names: `id` and `created_at` (both required), `started_at`,
   `ended_at`, `duration_s`, `assistant_id`, `assistant_version`, `phone_number_id`,
   `call_type`, `status`, `ended_reason`, `ended_group`, `cost`, `cost_stt`, `cost_llm`,
   `cost_tts`, `cost_platform`, `cost_transport`, `cost_analysis`, `llm_prompt_tokens`,
   `llm_completion_tokens`, `llm_cached_tokens`, `tts_characters`, `transferred`,
   `transfer_destination`, `success_eval`, `summary`, `structured` (object), `transcript`
   (string) **or** `turns` (`[{role: user|agent|system, text}]`, rendered to the
   `User:` / `AI:` rows the rule engine reads), `turn_latencies_ms` (numbers → `turns`,
   avg, p50, p95), `recording_url`, `tool_calls` (`[{name, seconds_from_start, failed,
   arguments, result}]`), and an optional `schema` that must be `graphify.call/v1`.
2. **Strict, and all-or-nothing.** An unknown key, a wrong type, a missing `id`, an
   `ended_group` outside D-11's eleven, a timestamp that is not RFC 3339, both
   `transcript` and `turns`, or a duplicate `id` in the file is an error naming the
   record number and the key — and **nothing is written**. A key that is absent is NULL.
   A key present as `null` is NULL. Nothing is defaulted to 0.
3. **Derived only where Vapi's path derives too:** `duration_s` from `started_at` and
   `ended_at` when not given; `ended_group` is `other` when a reason is given without a
   group; `tool_calls` / `tool_failures` counts from the `tool_calls` array when given
   (absent array → NULL counts, empty array → 0).
4. **`graphify import --org NAME --file PATH [--create]`.** The org must be a `file` org;
   `--create` makes one. An id that already belongs to a *different* org is refused
   (until S-104). Rows go through the same `store` the pull uses, then the same retention.
   Prints `org NAME: imported N, M total, purged P`.
5. **`sources/file.rs`**: the `file` provider as a `Source` that pulls nothing, so
   `graphify sync --org all` still applies retention and re-runs rules for an imported
   org instead of failing on a missing key.

**Acceptance:** WHEN a JSONL file of call records is imported into a `file` org THEN each
record SHALL land as a `calls` row with its `tool_calls` rows, every key the file did not
carry SHALL be NULL, and a rule over `ended_groups`, a tool name or a user phrase SHALL
match those calls with no model call; AND WHEN any record is invalid THEN the command
SHALL fail naming it and the database SHALL be unchanged.

**Must not:** make a request; read or accept a key; accept audio or a non-URL
`recording_url`; write a partial file; default a number; call a model.

**Files (as built):** `engine/src/import.rs` (new), `engine/src/sources/file.rs` (new),
`engine/src/sources/mod.rs` (`PROVIDERS` is now `vapi`, `file`), `engine/src/source.rs`
(`ENDED_GROUPS`, D-11's eleven as data), `engine/src/db.rs` (`create_org_as`, `call_org`),
`engine/src/cli.rs` (`import`), `engine/src/lib.rs`, `engine/tests/import.rs` (new, 17
tests), `README.md`, `docs/backlog/bugs.md`. No fixture file: see (b). No new dependency,
no migration, `engine/tests/outbound.rs` unedited and green — `import.rs` and
`sources/file.rs` name no HTTP client, so they are ordinary files that cannot reach out.

**Differences from the step as written, each deliberate:**
- **`created_at` is required**, not optional. A call with no date never ages
  (`purge_calls` skips a NULL `created_at`), so an optional date would have been a way
  for a file to opt out of D-5.
- **`turn_latencies_ms` fills `turns`, avg, p50 and p95 but not the `turn_latencies`
  blob**, whose only shape so far is Vapi's and which nothing reads.
- **`slim` stays NULL** for an imported call until S-110 gives it a shape that is ours.
- **`tool_failures` is NULL, not 0, when no tool call in the file says whether it
  failed**; an empty `tool_calls` list is 0 of each, because that *is* a statement.
- **The import re-runs the org's rules itself** (`rules::apply_org`, free in every mode),
  so "re-countable on the next import" is true without a second command. It never starts
  a brain: `a_rule_recounts_over_imported_calls_for_nothing` asserts no `jobs` row.

**Breaks:** eight, each on the staged tree, restored with `git checkout --`.

| # | break | went red |
|---|---|---|
| 1 | an absent number reads as `0.0` | `what_the_file_did_not_say_is_null_and_never_zero`, `an_explicit_null_is_not_reported_either` (+1) |
| 2 | the unknown-key refusal removed | `a_file_with_one_bad_record_changes_nothing` |
| 3 | the other-org id check removed | `an_id_another_org_holds_is_refused_and_their_call_is_untouched` |
| 4 | no purge after import | `retention_applies_to_an_import_and_the_report_says_so` |
| 5 | a `data:` recording URL accepted | `a_file_with_one_bad_record_changes_nothing` |
| 6 | unknown tool failures counted as 0 | `failures_are_unknown_until_the_file_says_and_zero_only_when_it_does` |
| 7 | rules not re-run | `a_rule_recounts_over_imported_calls_for_nothing` |
| 8 | instants stored as the file spelled them | `instants_are_rewritten_as_utc_milliseconds_and_duration_is_read_off_them` |

**Verified:** `cargo test -q` 438 passed over 24 suites; `cargo clippy --all-targets --
-D warnings` clean; brain and UI untouched and re-run: `uv run pytest -q` 278 passed, `pnpm build` built,
`pnpm test` 59 passed. One run of the engine suite at 00:05 UTC had 1 red — see (d).

**Learned:**

**(a) "Nothing is written" was false on the first draft, and a test written before the
fix is what said so.** The file was parsed before the org was created — but the *records*
were checked after, so `--create` with one bad record left an empty org behind.
`a_file_with_one_bad_record_changes_nothing` counts `orgs` as well as `calls` and went red
on the first run. The org is now the last thing made before the rows, after every record
and every id has been checked. All-or-nothing has to be counted over every table the
command can touch, not the one it is named after.

**(b) The fixture file the step asked for would have been S-100 again.** A JSONL fixture
carries literal dates, and an import applies retention: the fixture would have imported
clean on the day it was written and purged itself two weeks later. The records are built
in the test from the clock instead, and the one literal date left is the *old* side.

**(c) The second seam user found what the first could not.** `sync::store` exists because
import needed "write these records" without "pull them", and `ENDED_GROUPS` exists because
import had to *validate* a group, which no extractor ever does — D-11's list was prose in
the spec and a `match` in a Vapi file, and nowhere a program could read it.

**(d) A clock found a second bug on the way out.** Verifying this step at 00:05 UTC turned
one `server` test red that this step does not touch: its fixture rows straddled midnight.
Logged in `docs/backlog/bugs.md`, given S-111, not fixed here. Two time-dependent test
defects in one session is a pattern, not luck — S-111 carries the audit.

**(e) Strict has a cost that should be said.** A file with one extra key is refused
whole. That is the right default for a format whose promise is "NULL means you did not
say", and it will be the first complaint. S-130's mapping file is the answer for foreign
shapes; loosening this is not.

**Not done:**
- **No way to make a `file` org but `--create`**, and no UI for any of it (S-103, S-131).
  The Settings page will show a `file` org with a Vapi key field it has no use for.
- **Ids are still global.** A clash with another org is refused, not namespaced (S-104).
- **The write is not one transaction.** Validation is complete before the first row, so
  only a database failure mid-write could leave a partial import; `store` upserts row by
  row, as `sync` always has.
- **Retention is still 14 days for a file** (Q-1): importing history purges it, loudly.
- **No CSV, no upload, no webhook, no export** (S-130 … S-136).
- **The whole file is read into memory.** Fine for the sizes retention allows; not
  measured beyond the tests.

### S-130 — CSV, with a mapping `[Rust]` ☑
**Depends on:** S-102. **Change:** `graphify import --csv PATH --map map.json` where the
map is `{column → record key}` plus per-column transforms from a closed list (`epoch_s`,
`epoch_ms`, `rfc2822`, `cents`, `bool`). Unmapped columns are reported, not stored.
**Must not:** guess a mapping (that is S-135, with a cost shown).

**Files (as built):** `engine/src/csv.rs` (new), `engine/tests/csv.rs` (new, 16 tests),
`engine/src/import.rs` (`KEYS` is `pub`; `run` is now `parse` then `run_values`, which is
where a CSV joins), `engine/src/cli.rs` (`--csv`, `--map`; `--file` is one of two ways
in), `engine/src/lib.rs`, `README.md`. No new dependency — the CSV reader is ~60 lines in
`csv.rs` — no migration, `engine/tests/outbound.rs` unedited and green.

**The map, as built.** One JSON object. Each entry is a column header and either a record
key, or `{"key": …, "transform": …}`:

```json
{"Call ID": "id",
 "Started":    {"key": "created_at",  "transform": "epoch_ms"},
 "Price":      {"key": "cost",        "transform": "cents"},
 "Handed off": {"key": "transferred", "transform": "bool"}}
```

A row becomes a record v1 and goes into `import::run_values`, so everything S-102 says
about a record is true of a row without being written again: strict, all or nothing, ids,
retention, the rules re-run, no request, no model.

**How a cell is read** is decided by the key it is mapped to, never by what the cell looks
like (`csv::kind`):

| Key holds | With no transform | With a transform |
|---|---|---|
| text | the cell as written | — |
| an instant | RFC 3339, or refused (by `import`) | `epoch_s`, `epoch_ms`, `rfc2822` → UTC, ms |
| a number | a decimal; `$0.42`, `1,500`, `inf`, `NaN` refused | `cents` on a `cost*` key: ÷ 100 |
| a whole number | digits; `1.5` refused | — |
| `transferred` | `true` or `false`, exactly | `bool`: true/false, yes/no, y/n, t/f, 1/0, either case; anything else refused |
| `success_eval` | text, as the column has always held | `bool`, as above |
| `structured`, `turns`, `turn_latencies_ms`, `tool_calls` | that key's JSON, written in the cell | — |

**Choices the step left open, each made the strict way:**
- **An empty cell is NULL** for every key, including a quoted `""` and a cell of spaces.
  A CSV has no other way to say "not reported", and 0 is never it.
- **A header is matched byte for byte.** No trimming, no case folding: `call id` is not
  `Call ID`, and the error lists the headers the file has.
- **A header spelled exactly like a record key is still unmapped** unless the map names
  it. `--csv` without `--map` is refused even for a file whose headers are all record
  keys; "the obvious mapping" is a guess with a good success rate.
- **The map must name `id` and `created_at`**, said once about the map and not once per
  row. Two columns to one key, a transform over a key it cannot fill (`cents` on
  `duration_s`), an unknown transform, an unknown part of an entry (`"default": 0`), a
  mapped column the file lacks, and a mapped header the file has twice are all errors
  before a row is read.
- **A unit stated wrongly is refused, not stored.** `epoch_s` takes 0 ≤ n < 10¹¹ and
  `epoch_ms` takes 10¹¹ ≤ n < 10¹⁴. Milliseconds read as seconds is a date tens of
  thousands of years from now — and see (b).
- **RFC 4180, strictly.** Comma only; a field is quoted whole or not at all; a row with
  the wrong number of fields, a quote in an unquoted field, a closing quote followed by
  more, and a quoted field that never closes are errors. A UTF-8 byte order mark and
  empty lines are skipped. No TSV, no `;`, no sniffing.
- **The report leads with what was left out:** `not in the map, not stored: "Agent
  email", "cost"`, then the import's own lines.

**Breaks:** twenty-three, each on the staged tree, restored with `git checkout --`.

| # | break | went red |
|---|---|---|
| 1 | an empty cell reads as 0 | `an_empty_cell_is_null_and_never_zero` (+2) |
| 2 | a header spelled like a record key is mapped unasked | `a_column_the_map_does_not_name_is_reported_and_never_guessed` |
| 3 | headers matched without regard to case | `a_header_is_matched_exactly` |
| 4 | an unknown transform is ignored | `a_bad_map_is_refused_and_nothing_is_written` |
| 5 | a transform over a key it cannot fill is let through | same |
| 6 | two columns may go to one key | same |
| 7 | the map need not name `id` and `created_at` | same |
| 8 | an unknown part of a map entry is ignored | same |
| 9, 10 | the `epoch_s` / `epoch_ms` unit bounds removed | `seconds_read_as_milliseconds_and_the_reverse_are_refused` |
| 11 | `inf` and `NaN` are numbers | `a_csv_with_one_bad_row_changes_nothing` |
| 12 | a short or long row is not counted | same |
| 13 | an unclosed quote ends the file quietly | same |
| 14 | a stray quote is a character | same |
| 15 | `bool` reads anything else as false | same, `bool_reads_a_closed_list_…` |
| 16 | a flag with no transform reads the wide list too | `bool_reads_a_closed_list_…` |
| 17 | cents not divided | `cents_are_dollars_and_only_when_the_map_says_so` (+1) |
| 18 | the unmapped columns are not reported | `a_csv_with_a_map_lands_as_rows`, `the_command_imports_a_csv` |
| 19 | the byte order mark is left on the first header | `quotes_commas_line_breaks_crlf_…` |
| 20 | a cell that is not JSON is kept as text under a JSON key | `a_cell_under_a_json_key_holds_that_keys_json` |
| 21 | a record key `csv::kind` does not know | `every_record_key_has_a_way_to_be_read_from_a_cell` |
| 22 | `--file` accepted beside `--csv` (clap attribute *and* the dispatch) | `the_command_imports_a_csv` |
| 23 | `--csv` with no `--map` maps headers that are record keys | `the_command_imports_a_csv` |

**Verified:** `cargo test -q` 454 passed over 25 suites; `cargo clippy --all-targets --
-D warnings` clean. Brain and UI untouched and not re-run.

**Learned:**

**(a) Two guards on one flag hide each other.** The first run of breaks 22 and 23 went
green: clap's `conflicts_with` / `requires` and the dispatch each refused the bad
combination alone, so removing either proved nothing. Worse, the test's bad case could not
have gone red at all — the `--file` it passed beside `--csv` was the CSV, which fails as
JSON whatever the flags do. The case now passes a *valid* JSONL beside a valid CSV, the
dispatch is one `match` that names the two legal shapes, and the breaks remove both layers.
A refusal test has to offer the refused thing something that would have worked.

**(b) Retention only looks backwards, and S-102 already let a file step around it.** A
`created_at` in the future is accepted by `import::record` and is never older than the
cutoff, so it is never purged. S-102 made the date required so a file could not opt out of
D-5 by leaving it off; a file can still opt out by writing 2999. The epoch bounds here
stop the *accidental* version (the wrong unit) and nothing stops the deliberate one.
Logged in `docs/backlog/bugs.md`; not fixed here, because what to do with a call dated
tomorrow — refuse, or clamp, and by how much clock skew — is a rule for every source, not
for a CSV.

**(c) The table of what each key holds is now written twice** — `import::record` reads by
type and `csv::kind` names the type. They cannot be one table without rewriting S-102's
reader, so a test walks `import::KEYS` and fails on a key `kind` does not know. A key
whose *type* changes in one and not the other is not caught by anything.

**Not done:**
- **No way to say "this column is the tool name"** or to build `turns` from two columns.
  A JSON-holding key takes JSON in one cell or nothing. One row is one call; a CSV with one
  row per turn or per tool call is not importable, and the step did not ask for it.
- **No delimiter but a comma, no encoding but UTF-8.** A Latin-1 export fails at
  `read_to_string` with the path named, before any of this runs.
- **`cents` is the only unit transform.** A `duration_ms` column has no way in but a
  spreadsheet formula; the list is closed by the step and adding to it is a decision.
- **No dry run** (S-131 has one for the browser), **no model-proposed map** (S-135).
- **The whole file is read into memory**, twice over (text, then rows), as S-102's is.

### S-131 — Import in the browser `[Rust]` + UI ☑
**Depends on:** S-102, S-103. **Change:** `POST /api/orgs/{id}/import` (our own server
accepting a POST is not an outbound request), size-capped, same validation, a dry-run
that returns what would land and what would be purged; Settings gets a drop zone.
**Must not:** hold the whole DB lock while parsing.

**Files (as built):** `engine/src/server.rs` (the route, `MAX_UPLOAD_BYTES`),
`engine/src/import.rs` (`run_values` split into `target` / `check` / `land`, plus
`preview`), `engine/tests/upload.rs` (new, 10 tests), `ui/src/Settings.tsx`
(`ImportFile`), `ui/src/api.ts` (`importFile`), `ui/src/index.css`,
`ui/src/Settings.test.tsx` (+6), `README.md`. No dependency, no migration.

**As built.**
- **The route** takes JSON: `{"format": "json" | "csv", "file": "<the file's text>",
  "map": "<the map's text, csv only>", "dry_run": false}`. An unknown key is refused; so
  is a `map` with `json`, and a `csv` without one. It is inside the gate, like every
  route but the login — the existing harvest test covers it and one test here signs in.
- **One code path.** `import::run_values` is now three public steps and the route runs
  the same three: `target` (is this a `file` org), `check` (every record, the duplicate
  ids, S-138's date rule — **no database**), `land` (store, retention, rules re-run). A
  CSV goes through `csv::mapping` and `csv::records` first, as the command's does. The
  answer's `report` is the `Display` of the same `Report` the command prints, and a
  refusal is the import's own error chain (`record 2: has a key this format does not
  know: "total_cost"`) with status 400. Two tests compare the route's text with what
  `import::run` / `csv::run` say for the same file in another database.
- **The lock.** Taken once to read the org and released; the file is parsed and checked
  on a blocking thread with no lock held; taken again to write.
- **Size.** `MAX_UPLOAD_BYTES` = 8 MiB of file text; the map 64 KiB; the request body is
  cut off at 2 × 8 MiB + slack (JSON escaping can double a file), on this route only.
  Either way the answer is 413: "an upload is at most 8 MiB; import a bigger file with
  `graphify import`". The page refuses a bigger file before reading it.
- **Never a file.** The upload is a string in the request and nothing else. A test
  uploads a marker, then looks for it under the database's directory and the temp
  directory, and greps `server.rs`, `import.rs` and `csv.rs` for any way of writing one.
- **Dry run** (`dry_run: true`, the page's **Check**): the whole file is checked exactly
  as an import would, then `import::preview` reads which ids the org holds and answers
  `org NAME: would import N (A new, B replacing a stored call); P older than the D days
  this org keeps would be purged at once` / `nothing was written`.
- **Settings.** An org whose source takes no key gets, in its card: a file field, "Read
  it as" (call records, or CSV with a map — guessed from the name, changeable), the map
  field for a CSV, **Check** and **Import**, and the engine's report or refusal shown as
  written (`role=status` / `role=alert`, the refusal headed "Nothing was imported.").
- **A new `file` org from the Settings page** was already there (S-103's picker: "+ Add
  an org" → Source → File import); it is now exercised end to end in a browser.

**Breaks:** each on the working tree, restored from a copy.

| # | break | went red |
|---|---|---|
| 1 | the file's own size is not checked | `an_upload_over_the_limit_is_refused_and_says_the_limit` |
| 2 | the route keeps the framework's default body limit | same (a file just under 8 MiB is refused) |
| 3 | a dry run falls through to the write | `a_dry_run_says_what_would_land_and_writes_nothing` |
| 4 | an unknown key in the request is ignored | `only_a_file_org_takes_an_upload_and_only_a_request_that_says_what_it_is` |

**Verified:** `cargo test -q` 593 passed over 36 suites; clippy clean; `pnpm build` clean,
`pnpm test` 76 passed, oxlint clean. **In a browser** (Playwright, Chromium, against
`graphify serve --no-open` on a scratch database): a `file` org made from Settings; a
file with an unknown key and a file dated 2999 each refused whole with the record and the
reason on screen and 0 calls stored; a 9 MB file refused in the page with no request
sent; Check, then Import of a good file (`imported 3, 2 total, purged 1`); a CSV with no
map, a bad CSV, a good CSV (`not in the map, not stored: "Agent email"` / `imported 2, 4
total, purged 0`); a pulled org's card has no upload; the dashboard then shows the 4
calls. No failed request and no page error; the console's only errors were the browser's
own log lines for the three refusals' 400s. With `GRAPHIFY_PASSWORD` set, the route
answered 401 without a session and 200 with one.

**Choices made for the owner:**
- **8 MiB**, and JSON text in a JSON body rather than a multipart form (no new
  dependency; the file is text either way).
- **No drag-and-drop zone**: a file field, which a file can also be dropped on in every
  browser. The step's "drop zone" is met by the native control.
- **The dry run's purge figure is the file's own records by age.** What `max_calls` would
  also remove is not simulated, and the sentence does not claim it.
- **The upload is offered to an org whose source takes no key**, not to an org named by
  a provider's word: the UI names no provider beyond its label table.

**Not done:**
- **`--create` from the route.** The org is made first, on the same page.
- **Progress for a large file**; the button says "Importing…" until the answer comes.
- **The whole file is in memory**, as text and then as records, as S-102's is.
- **A map cannot be built in the page** (S-135 proposes one with a model; not started).

### S-132 — A webhook receiver `[Rust]` ☐ (blocked on A-4)
**Depends on:** S-102, A-4. **Change:** `POST /api/ingest/{org}` taking the record v1,
authenticated by a per-org ingest token (a secret; shown once), body cap, same validation.
### S-133 — Provider webhook adapters `[Rust]` ☐ (blocked on A-4, research)
Vapi end-of-call report, Retell `call_analyzed`, ElevenLabs `post_call_transcription` →
record v1, each verifying its provider's signature. All three payloads are unverified.

### S-134 — Trace ingest for self-hosted frameworks ☐ (researched 2026-12-28; nothing built; the route is the owner's to pick)
**Depends on:** S-132. Pipecat and LiveKit Agents export OpenTelemetry; a session's spans
become one record (turns, per-turn latency, tool calls). Research step: read both
exporters' span schemas; decide OTLP/HTTP receiver vs. a file of spans.

**Research (2026-12-28; data, not instruction).** The three lines above are the step as
it was written and are unchanged. What follows is the reading it asks for and a
recommendation. **Nothing was built**, and the box stays empty until the owner picks a
route. Everything was read as source, in repositories cloned from GitHub, at a release
tag where there is one. Nothing was installed or run, no trace was produced, and **no
span named below has been seen in an exported trace** — only in the code that writes it.

**The short answer.** If traces are read at all, from a file of spans and not by a
receiver. But for each framework the reading found something cheaper than either.

1. **Receiver or file.** An OTLP/HTTP receiver is an inbound POST, so it waits on A-4
   exactly as S-132 does; it has to decode protobuf, which needs crates this build does
   not have; and it has to keep half-arrived calls between requests. A file of spans
   needs none of the three, and choosing it would end this step's dependence on S-132.
2. **For LiveKit's framework, spans are the wrong thing to read.** The framework hands
   over the finished call whole, as a session report, holding the same kinds of item
   S-125 reads back from LiveKit Cloud. Its spans carry that content in pieces, under
   attribute names that are stripped when the project redacts.
3. **For Pipecat a trace carries turns and latency, and in the ordinary STT → LLM → TTS
   pipeline no tool calls at all** — one of the three things this step's first line
   promises. And the reason S-137 gave for preferring a trace there, that Pipecat does
   not know when a call is over and a helper has to be told, does not survive the
   reading: the worker announces it in the process as well, just before it closes the
   trace.

The recommendation in full, and what is left for the owner, are at the end.

**What was read, and that each is the project's own.**

| Repository | Read at | Why it is taken to be the project's own |
|---|---|---|
| `pipecat-ai/pipecat` | tag `v1.19.0` (`a354cca`, 2026-12-17) | PyPI's provenance attestation for `pipecat-ai` 1.19.0 names that repository and its workflow `publish.yaml` |
| `livekit/agents` (Python) | tag `livekit-agents@1.9.7` (`44e0703`, 2026-12-22) | PyPI's attestation for `livekit-agents` 1.9.7 names it, workflow `publish.yml` |
| `livekit/agents-js` | tag `@livekit/agents@1.12.1` (`bb26f2e`, 2026-12-14) | npm's attestation for `@livekit/agents` 1.12.1 names it |
| `open-telemetry/opentelemetry-python` | `main` at `9b910c1` (2026-12-28) | Weaker. PyPI holds no attestation for the two exporter packages asked about (`opentelemetry-exporter-otlp-json-file` 0.67b2, `opentelemetry-exporter-otlp-proto-http` 1.46.2). Their own metadata names the repository; the released wheel `opentelemetry-exporter-otlp-json-file` 0.67b2 was opened (not run) and its source files, all but the one holding the version number, are byte for byte the repository's; and LiveKit's framework imports another of the repository's exporters by its module name, `opentelemetry.exporter.otlp.proto.http` |
| `open-telemetry/opentelemetry-proto`, `open-telemetry/opentelemetry-specification` | `main` at `0373fe8` (2026-12-15) and `0600e6c` (2026-12-18) | The same organisation as the SDK; nothing stronger |

The two framework versions are the ones S-137 pinned its helpers to.

**Pipecat: what a trace holds.** Paths are under `src/pipecat/`, line numbers at
`v1.19.0`. Tracing is off unless asked for — `PipelineWorker(…, enable_tracing=False,
enable_turn_tracking=True, conversation_id=None, additional_span_attributes=None)`
(`pipeline/worker.py:302-313`) — and `setup_tracing(service_name, exporter,
console_export)` takes whichever span exporter the application built
(`utils/tracing/setup.py:37`; the one example in it is the gRPC exporter to
`localhost:4317`, line 58). The `tracing` extra installs the SDK and no exporter
(`pyproject.toml:174`). The two spans a call hangs from need turn tracking as well,
which is on by default (`pipeline/worker.py:496-499`). It is traces only: nothing in the
package makes an OpenTelemetry meter or logger.

| Span | One per | Attributes that matter here | Written in |
|---|---|---|---|
| `conversation` | pipeline run: opened at the start frame, closed when the worker cleans up | `conversation.id` (the worker's `conversation_id`, or a random UUID when the application gives none), `conversation.type`, and the application's `additional_span_attributes` | `utils/tracing/turn_trace_observer.py:137-144`, `utils/tracing/tracing_context.py:105-111`, `pipeline/worker.py:1520` |
| `turn` | turn, under `conversation`. The first opens when the pipeline starts, each later one when the user starts to speak; one closes when the bot has stopped and the user speaks again, or 2.5 s pass | `turn.number`, `turn.duration_seconds`, `turn.was_interrupted`, `turn.user_bot_latency_seconds`, `turn.ended_by_conversation_end` | `turn_trace_observer.py:196-224, 102, 162-163`; `observers/turn_tracking_observer.py:38, 52` |
| `stt` | transcription | `transcript`, `is_final`, `language`, `metrics.ttfb`, the model and provider | `utils/tracing/service_decorators.py:659, 772`; `service_attributes.py:132-193` |
| `llm` | model call | `input` (the context's messages, in that provider's own format), `output` (the text generated), `tools`, `tool_count`, `metrics.ttfb`, `gen_ai.usage.input_tokens`, `gen_ai.usage.output_tokens`, `gen_ai.usage.cache_read.input_tokens` | `service_decorators.py:969, 1118, 193-234`; `service_attributes.py:196-286` |
| `tts` | audio context: one spoken reply, usually several sentences | `text` (what was sent to be spoken), `metrics.character_count`, `metrics.ttfb`, `tts.interrupted` | `service_decorators.py:388, 319, 332-333`; `service_attributes.py:77-129` |
| `llm_response`, `llm_tool_call` | reply and tool call, **only for the eight speech-to-speech services** under `@traced_realtime_llm` | Reply: `input`, `output`, `metrics.ttfb`, `llm.interrupted`, usage. Tool call: `gen_ai.tool.name`, `gen_ai.tool.call.id`, `gen_ai.tool.call.arguments` and `gen_ai.tool.call.result` (each cut at 2,000 characters), `error.type` = `tool_error` with an error status, `tool.cancelled` | `service_decorators.py:1564, 1701, 1801-1823, 1434` |

**In the process, and not in the trace** — which is what S-137's helper is wired to. The
trace takes one number from these: `on_latency_measured` becomes
`turn.user_bot_latency_seconds` (`utils/tracing/turn_trace_observer.py:88-102`). The rest
stays where it is: `UserBotLatencyObserver` (`on_latency_breakdown`, whose
`LatencyBreakdown` names the parts of one wait — `endpointing_wait`, `transcription`,
`turn_detection`, `llm_inference`, `llm_tool_call`, `function_handler`,
`speech_synthesis` and others — with each service's time to first byte and each tool
call's duration; `observers/user_bot_latency_observer.py:395, 603-605`);
`FunctionCallObserver.on_function_call_event` (a `FunctionCallEvent`: `kind` is started,
in progress, completed, failed, timed out or cancelled, with `function_name`,
`tool_call_id`, `arguments`, `result`, `error`;
`observers/function_call_observer.py:34-95, 152`); `ServiceMetricsObserver`
(`on_service_latency`, `on_service_usage`;
`observers/service_metrics_observer.py:162-163`); and the context aggregator's
`on_user_turn_message_added` and `on_assistant_turn_stopped`
(`processors/aggregators/llm_response_universal.py:767, 2037`).

**The gap that decides it for Pipecat.** No file outside `utils/tracing/` imports
OpenTelemetry, and inside it only the speech-to-speech decorator makes `llm_tool_call`
(`utils/tracing/service_decorators.py:1564, 1801`). In a cascaded pipeline a tool call
therefore has no span. The only trace of it is in the *next* `llm` span's `input`, as one
message among the context's, spelled the way that provider spells it. A reader could dig
it out provider by provider; it could not rely on it, and it would have no outcome to
read.

**And the end of a call is announced in the process as well.** S-137's Learned (c) says
Pipecat ends "when the application says so", which is why its helper needs a
`call.close(...)` somebody has to remember, "and why S-134's trace ingest is the sturdier
route". The `conversation` span is closed by the worker's own cleanup
(`pipeline/worker.py:1510-1520`), so a trace does know. But the same worker first fires
`on_pipeline_finished`, "Called after the pipeline has reached any terminal state" —
stopped, ended or cancelled, and the frame it hands over says which
(`pipeline/worker.py:230-238, 642, 1406, 1746-1749`) — and its cleanup waits for that
event's handlers before it ends the trace (`utils/base_object.py:170-183`). A helper
hooked to that closes itself. That is a few lines where `docs/emit/pipecat_emit.py` is
wired up, and it keeps the tool calls a trace loses. Neither route survives a killed
process: the event does not fire, and the `conversation` span is never ended.

**LiveKit's framework: what a trace holds.** Paths are under
`livekit-agents/livekit/agents/`, line numbers at `livekit-agents@1.9.7`. The tracer is
`livekit-agents` (`telemetry/traces.py:257`). The JavaScript edition has the same span
names and, of the attribute names below, all but `lk.session_usage`, which it does not
define (`agents/src/telemetry/trace_types.ts`;
`agents/src/voice/agent_session.ts:1183, 1194, 2425`, `agent_activity.ts:532`,
`generation.ts:915, 1172, 1695`, `audio_recognition.ts:1258`, at
`@livekit/agents@1.12.1`); only its names were checked, not its behaviour.

| Span | Attributes that matter here | Written in |
|---|---|---|
| `agent_session`, with `session_start` and `session_close` under it | on `session_close`: `lk.close_reason` (`error`, `job_shutdown`, `participant_disconnected`, `user_initiated`, `task_completed`), `lk.close.drain`, `lk.session_usage` (JSON, a row per model) | `voice/agent_session.py:1045, 1073, 1440-1443, 1485`; `voice/events.py:610-615` |
| `user_turn` | `lk.pii.user_transcript`, `lk.transcript_confidence`, the model and provider | `voice/audio_recognition.py:2366, 2436` |
| `agent_turn` ("One speech handle is one agent turn, however many LLM steps it takes") | `lk.speech_id`, `lk.pii.response.text`, `lk.interrupted`, `lk.e2e_latency`, and beside it `lk.end_of_turn_delay`, `lk.transcription_delay`, `lk.on_user_turn_completed_delay`, all in seconds | `voice/agent_activity.py:309, 319, 4173, 4134, 4191, 272-283` |
| `llm_node`, `tts_node` | `lk.response.ttft` and `lk.response.ttfb`, in seconds | `voice/generation.py:220, 391, 504, 560` |
| `function_tool` | `lk.function_tool.id`, `lk.function_tool.name`, `lk.pii.function_tool.arguments`, `lk.pii.function_tool.output`, `lk.function_tool.is_error` | `voice/generation.py:1044, 1055-1057, 1101-1104` |
| every span started inside a job | `gen_ai.conversation.id`, which is the room's sid: "The convention forbids fabricating one … so this is the room sid" | `telemetry/traces.py:175-199`, `telemetry/gen_ai.py:360-368` |

The attribute names are in `telemetry/trace_types.py`. Its own pipeline sends traces,
logs and metrics to LiveKit Cloud with the protobuf-over-HTTP exporters
(`telemetry/traces.py:26-28, 1117, 1152, 1178`); an application's own provider is
attached with `set_tracer_provider(tracer_provider, metadata=…, allow_pii=…)`
(`telemetry/traces.py:690`). **Everything a person said or a tool returned is under a
name with a `pii` segment in it**, or under one of the GenAI convention's fixed content
names carrying the same payload, and either is dropped whole when content is withheld
(`telemetry/pii.py:14-79`). By the code those reach an application's exporter unless
withheld (`telemetry/traces.py:669-714`), and are stripped when `allow_pii=False`, when
`LIVEKIT_TELEMETRY_ALLOW_PII` is off, or when the project mandates redaction, which
nothing in the process can undo (`telemetry/pii.py:134-164`, `telemetry/utils.py:20-47`).
One docstring in that last file says the opposite of the code, that stripping "is the
default" for a third-party exporter; nothing was run to see which holds. Its metrics —
histograms `lk.agents.turn.e2e_latency`, `…llm_ttft`, `…tts_ttfb`,
`…transcription_delay`, `…end_of_turn_delay`, `…on_user_turn_completed_delay`, and usage
counters, on the meter `livekit-agents` (`telemetry/otel_metrics.py:21-76`) — are
aggregates with no call to hang them on.

**LiveKit's framework: the finished call, whole, without a trace.**
`SessionReport.to_dict()` (`voice/report.py:34-106`) gives `job_id`, `room_id`, `room`,
`events`, `options`, `chat_history`, `timestamp`, `usage`, `sdk_version`, `agent_name`,
`tags`, `duration_ms`, `user_turns`, `errors`, `close_reason` (`CR_…`) and the
recording's path. `chat_history` is the conversation's items with their times
(`llm/chat_context.py:286-361, 407-416, 456-466, 475-483, 494, 502`): a `ChatMessage`
(`role`, `content`, `interrupted`, `transcript_confidence`, `created_at`, and `metrics`:
`e2e_latency`, `llm_node_ttft`, `tts_node_ttfb`, `transcription_delay`,
`end_of_turn_delay`, `started_speaking_at`, `stopped_speaking_at`, in seconds), a
`FunctionCall` (`call_id`, `name`, `arguments`), a `FunctionCallOutput` (`call_id`,
`name`, `output`, `is_error`), an `AgentHandoff`, an `AgentConfigUpdate`. An application
gets it in the `on_session_end` hook, from `ctx.make_session_report()` (`worker.py:503`,
`job.py:486`; the framework's own example is `evals/evaluation.py:85-94`). The framework
writes it to a file, `session_report.json`, only in its console's record mode
(`job.py:386-400`), and uploads it to LiveKit Cloud when recording is on or the session
was evaluated (`job.py:405-409`). The comment in `to_dict` says which of the two the
vendor trusts: "metrics are too noisy, Cloud is using the chat_history as the source of
thruth" (`voice/report.py:70`).

**That list has the shape of the one S-125 reads back from LiveKit Cloud's transcript** —
message, tool call, tool result, hand-off, config update, and the same delays by name on
each message — in seconds and snake case where the Cloud API has milliseconds and camel
case. The mapping in `engine/src/sources/livekit.rs` is, key for key, the mapping a
reader of the report would need. The report's `room_id` and a span's
`gen_ai.conversation.id` are both the room's sid, and a room sid carries the prefix
(`RM_`; `livekit/protocol` `utils/guid/id.go:38` at `3c4ab22`) of the id the Cloud API
lists a session under and S-125 stores, so by the names one call read either way lands
on one id. That is a match between names read in separate repositories. The two were not
compared on a real call; nothing here has been run.

**What the transport is, as far as the choice needs it.**

- **Over HTTP.** "Telemetry data is sent via HTTP POST request"; the path is
  `/v1/traces`, the port 4318, the body a binary or a JSON-encoded
  `ExportTraceServiceRequest`, optionally gzipped; "The server MUST limit the size of
  the request body", 64 MiB recommended; a sender re-sends what was not acknowledged,
  "which may result in duplicate data on the server side"
  (`open-telemetry/opentelemetry-proto` `docs/specification.md:494-527, 716-718,
  864-870`). The Python exporter classified Production/Stable, which is the one
  LiveKit's framework imports, sends `application/x-protobuf`
  (`open-telemetry/opentelemetry-python`
  `exporter/opentelemetry-exporter-otlp-proto-http/src/opentelemetry/exporter/otlp/proto/http/__init__.py:66-67`);
  one that sends JSON exists beside it and is classified Beta
  (`exporter/opentelemetry-exporter-otlp-json-http/pyproject.toml`).
- **As JSON.** Keys in lower camel case; `traceId` and `spanId` as hex strings; enums as
  integers; 64-bit integers, the nanosecond times among them, as decimal strings; unknown
  fields ignored (`docs/specification.md:447-486`). A span is `traceId`, `spanId`,
  `parentSpanId`, `name`, `startTimeUnixNano`, `endTimeUnixNano`, `status`, and
  `attributes` as a list of `{key, value}` where the value is one of `stringValue`,
  `boolValue`, `intValue`, `doubleValue`, `arrayValue`, `kvlistValue` — inside
  `resourceSpans[].scopeSpans[].spans[]` (`opentelemetry/proto/trace/v1/trace.proto:48-329`,
  `opentelemetry/proto/common/v1/common.proto:31-38`, `examples/trace.json`).
- **As a file.** The project publishes a file exporter,
  `opentelemetry-exporter-otlp-json-file` (0.67b2 on PyPI, 2026-12-17, classified Beta).
  Its `FileSpanExporter(path)` opens the file to append and writes one line per export
  batch, each line one such JSON object
  (`exporter/opentelemetry-exporter-otlp-json-file/src/opentelemetry/exporter/otlp/json/file/trace_exporter.py`,
  `_internal.py:29-31, 56-57, 79-80`). The specification it follows is marked "Status:
  Development" and says "There is no guarantee that the data in the file is ordered"
  (`open-telemetry/opentelemetry-specification`
  `specification/protocol/file-exporter.md:7, 73`). Either framework would be handed it the
  way it is handed any exporter; neither was tried. Each release pins one SDK patch line
  (0.67b2 wants `opentelemetry-sdk~=1.46.2`, 0.66b3 wants `~=1.45.3`) and
  `livekit-agents` 1.9.7 pins `opentelemetry-sdk>=1.45,<1.46`
  (`livekit-agents/pyproject.toml:51`), so the pair has to be chosen to match; Pipecat's
  extra takes any `>=1.33.0,<2`.
- **In batches, the end last.** A span is handed over when it ends; the batch processor
  exports every 5,000 ms by default and drops spans once 2,048 are queued ("Queue full,
  dropping")
  (`opentelemetry-sdk/src/opentelemetry/sdk/environment_variables/__init__.py:140-164`,
  `opentelemetry-sdk/src/opentelemetry/sdk/_shared_internal/__init__.py:208`). So one
  call's spans arrive over many batches, mixed with other calls', and the span that says
  the call is over — `conversation`, `agent_session` — arrives last, or never if the
  process is killed.

**What `graphify.call/v1` could carry from each.** Its 35 keys are `KEYS` in
`engine/src/import.rs`.

| Record key | Pipecat trace | LiveKit trace | LiveKit session report |
|---|---|---|---|
| `id` | `conversation.id` | `gen_ai.conversation.id`, the room sid | `room_id`, the room sid (`job.py:503`) |
| `created_at`, `started_at`, `ended_at`, `duration_s` | the `conversation` span's start and end | the `agent_session` span's | `timestamp`, which is when the report was made, and `duration_ms`, which counts from the recording's start when there is a recording and from the session's when there is not (`job.py:516-524`); the object has a `started_at` that `to_dict` does not write |
| `turns` | `stt.transcript` as the user; `tts.text` (sent to be spoken) or `llm.output` (generated) as the agent; ordered by span start | `lk.pii.user_transcript` and `lk.pii.response.text` — **when content is not stripped** | the messages of `chat_history` |
| `turn_latencies_ms` | `turn.user_bot_latency_seconds` × 1000 | `lk.e2e_latency` × 1000 on each `agent_turn` | `metrics.e2e_latency` × 1000 on each assistant message |
| `tool_calls`: `name`, `arguments`, `result`, `failed`, `seconds_from_start` | speech-to-speech services only; **nothing in a cascade** | `function_tool` spans; `failed` ← `lk.function_tool.is_error`; arguments and result are content and go when content goes | `function_call` beside the `function_call_output` with its `call_id` |
| `ended_reason` | — | `lk.close_reason` | `close_reason` |
| `llm_prompt_tokens`, `llm_completion_tokens`, `llm_cached_tokens`, `tts_characters` | sums over the `llm` and `tts` spans | `lk.session_usage` | `usage` |
| `ended_group`, `cost` and its parts, `transferred`, `success_eval`, `summary`, `recording_url` | — | — | — (a recording *path* is not a URL) |

**What it could not carry**, because the record has no key for it; each would be a change
to the format, which is the owner's:

- **The parts of a wait.** Both frameworks have them per turn — Pipecat's `metrics.ttfb`
  on each `stt`, `llm` and `tts` span; LiveKit's `lk.response.ttft`, `lk.response.ttfb`,
  `lk.transcription_delay`, `lk.end_of_turn_delay` — and the store has columns for them
  (`lat_model_avg_ms`, `lat_voice_avg_ms`, `lat_transcriber_avg_ms`,
  `lat_endpointing_avg_ms`). The record has no key, which is why the `file` source
  declares all four as never reported (`engine/src/sources/file.rs`). An import from
  either framework would have them and nowhere to put them.
- **When each thing was said.** A turn is a `role` and a `text`. Only a tool call has a
  `seconds_from_start`.
- **That a reply was interrupted** (`turn.was_interrupted`, `lk.interrupted`), how
  confident the transcript was, which model served a turn, a hand-off between agents,
  and the trace and span ids that would lead back to the trace.
- **A price.** Neither framework has one. Pipecat's transcription usage says of itself
  "Reports raw usage, not cost" (`src/pipecat/metrics/metrics.py:166`), and nothing under
  its `metrics/`, `observers/` or `utils/tracing/` holds an amount; nor does anything
  under LiveKit's `metrics/`, `telemetry/` or its report, which hold counts and
  durations. `cost` stays NULL by any route.

**Where a number would stand in for nothing** — each of these has to be read as absent,
not as a value:

- Pipecat writes `gen_ai.usage.input_tokens` and `gen_ai.usage.output_tokens` as 0 when
  the usage object has no such field (`utils/tracing/service_decorators.py:232-234`).
- LiveKit's usage counters all default to 0 (`metrics/usage.py:36-126`), and a
  speech-to-speech model's time to first token defaults to −1, "if unavailable"
  (`metrics/base.py:199-200`). S-137 left tokens out of its helper for the first reason.
- Pipecat marks a turn `turn.was_interrupted` when it was merely open as the pipeline
  stopped (`turn_trace_observer.py:162-163`).
- Pipecat's first turn opens when the pipeline starts, so when the bot speaks first the
  greeting is turn 1 and has no latency attribute: no turn latency, not one of 0.
- A span holds 128 attributes by default (the same `environment_variables/__init__.py`,
  lines 206-211), and Pipecat cuts a speech-to-speech tool's arguments and result at
  2,000 characters, so a long one arrives cut, with three dots at its end to say so.

**Recommendation** (to choose among; none of it is started):

1. **Do not build the receiver.** It is the only route that needs an amendment and new
   dependencies — `prost` for protobuf and the protocol's message types, for instance
   the `opentelemetry-proto` crate, both Apache-2.0 on crates.io and neither in
   `engine/Cargo.lock` — and a table of half-arrived spans with a rule for calls whose
   last span never comes. What it buys is that a call shows up seconds after it ends
   instead of at the next import. A receiver that took only the JSON encoding would
   need no crate, and would refuse the stable exporter, the one LiveKit's framework
   itself uses.
2. **For LiveKit's framework, read the session report, not spans.** Cheapest: the helper
   in `docs/emit/` writes its record from `ctx.make_session_report()` in
   `on_session_end` instead of from three events. A reader for the report's own JSON, as
   a third thing `graphify import` can be told a file is, is the larger version, and
   could share S-125's mapping. Either way the content comes from the session's own
   history in the process (`job.py:501-514`), not from an exporter that may have been
   told to strip it.
3. **For Pipecat, fix the helper before reading traces.** Hook it to
   `on_pipeline_finished` so it closes itself. That removes the reason S-137 gave for
   this step, in the route that still has tool calls and their outcomes.
4. **If trace ingest is still wanted after 2 and 3, build it as a reader for the file
   the official exporter writes**, for Pipecat first: one more shape for `graphify
   import`, beside call records and CSV. Group lines by `traceId`; a trace is a call
   when its `conversation` span is there, and one without it is a call that did not end
   cleanly and is named, not stored. Re-reading a file that only grows is safe: an id
   the org already holds is replaced (`engine/src/import.rs`). It would say, where it is
   offered, that a cascade's tool calls are not in a trace. It needs no inbound endpoint,
   so it would depend on S-102, as S-130's CSV does, and no longer on S-132 or A-4. Its
   fixture would have to be a file a real pipeline wrote; nothing here made one.
5. **Decide about the missing keys separately, and first.** If the parts of a wait are
   wanted from any import, that is a change to `graphify.call/v1` — optional keys for the
   four, or per-turn objects — and it is the same decision for a trace, a session
   report, the helpers and the export (S-136). Until it is made, any of the routes above
   stores the whole wait and drops the parts, which is what the `file` source already
   declares.

**Could not be opened, and what that leaves unverified.**

- **`docs.pipecat.ai`, `docs.livekit.io` and `opentelemetry.io`.** No vendor guide to
  tracing was read. What the frameworks intend an application to do is inferred from
  their source and its docstrings. The two OpenTelemetry texts quoted were read as the
  files in the project's repositories, not as the published pages.
- **GitHub's web pages and API.** Repositories were cloned and nothing else: no issue,
  discussion, release note or organisation page was seen.
- **Any running thing.** No collector, no backend, no framework, no exporter. So: the
  span names and attributes are what the code writes, not what was observed to arrive;
  the parent and child relations between spans are read from the code's contexts and
  were not checked in a trace; and whether the file exporter's output for these two
  frameworks is what the specification's example shows was not seen.
- **The JavaScript side beyond names.** Whether Node has a file exporter of its own was
  not looked for.
- **Pipecat's examples.** The tagged repository's `examples/` has no tracing example;
  whether one lives in another repository was not looked for.
- **The released wheels of the two frameworks.** Their tags were read. The attestations
  tie each wheel to its repository and workflow; the wheels' files were not compared
  with the tags here (S-137 read the wheels themselves, for its helpers).
- **OpenAI Realtime** is in S-137 and not in this step's first line, is not a
  self-hosted framework, and was not read.

**Choices made in writing this up.** The research is in this entry and in no file of its
own: `docs/` has no place for research notes, and the spec is where every other step's
research is. The frameworks were read at their release tags, not at the newer commits
first cloned (`7d96b51` and `a1e3c41`), and every line number is the tag's. Since their
tags four of the Pipecat files cited have changed — `pyproject.toml`,
`observers/user_bot_latency_observer.py`, `utils/tracing/service_decorators.py` and,
heavily, `processors/aggregators/llm_response_universal.py` — and one of LiveKit's,
`voice/agent_activity.py`, by three lines; none of those changes was read for what it
means here. The heading says "researched" where it said "research first"; the box and
the dependency line are as they were, because changing what the step depends on is part
of the decision it waits for.

**Not done:** anything. No reader, no fixture, no test, no change to the helpers, the
import, the record format or the docs outside this entry.

### S-135 — A model proposes the mapping ☐
**Depends on:** S-130. BAML `MapColumns(headers, 5 sample rows, record keys)` → mapping +
confidence; cost shown, explicit go; the result is a `map.json` a person reads before any
row is written. **Must not:** send more than the sample rows; run without a go.

### S-136 — Export `[Rust]` ☑
**Depends on:** S-102. `graphify export --org NAME` writes record v1 JSONL; an
export-then-import round trip is a test.

**Files (as built):** `engine/src/export.rs` (new), `engine/tests/export.rs` (new, 10
tests), `engine/src/cli.rs` (`export`), `engine/src/lib.rs`, `README.md`. No new
dependency, no migration, `db.rs` and `import.rs` unedited, `engine/tests/outbound.rs`
unedited and green.

**As built.** Records go to standard output, oldest first, one per line, each declaring
`"schema": "graphify.call/v1"`; the report goes to standard error, so `> calls.jsonl`
holds records and nothing else. Any org can be exported, pulled or imported. A NULL
column is a key the line does not have. Every line is passed through `import::record`
before the first is written: an export is a file the import takes, or it is an error
naming the call and an empty output.

**The round trip, and where it stops.** `an_export_imports_back_as_the_same_rows` imports
four calls, exports them, imports the file into a second database and compares
`SELECT *` over `calls` (all but `org_id` and `synced_at`) and over `tool_calls`, then
exports the second database and compares the two files byte for byte. That holds for
everything record v1 can say **and the database keeps**. Three things it cannot hold for,
each left out by name and counted in the report rather than approximated:

| Stored | Why it does not leave | Report line |
|---|---|---|
| `turns`, `lat_turn_*`, `lat_model/voice/transcriber/endpointing_avg_ms` | v1's only latency key is `turn_latencies_ms`, the per-turn list; S-102 keeps its summary and not the list, so there is nothing true to write | `not exported: latency on N calls (…)` |
| `structured` that is not a JSON object | the key takes an object; a pulled call may hold a string or a list | `not exported: structured on N calls (…)` |
| `recording_url` that is not http(s) | the import refuses it, and a `data:` URI is audio | `not exported: recording_url on N calls (…)` |

`slim` and the `turn_latencies` blob have no key and are never read. **The latency row is
a question for the owner, not a closed decision — see "Open" below.**

**Choices the step left open:**
- **Standard output, no `--out`.** A flag that writes a file has to decide what to do
  with one that exists; a shell redirect already has.
- **Retention applies on the way out.** A call older than the org's `keep_days` is not
  exported even if no purge has run since it aged out (`not exported: N calls (older than
  the 14 days this org keeps)`). D-5 says that call is gone; an export run before the
  morning sync should not be a way to keep it. The export itself purges nothing — it
  writes nothing to the database at all. What it cannot do is follow the file: a copy on
  disk outlives retention, and the README says so.
- **A call with no `created_at` is not exported** and is counted: a record cannot be
  without one (S-102).
- **`tool_calls` is written when the call has a tool count**, including `[]` for a count
  of zero, and not at all when the count is NULL — so "no tool data", "no tools used"
  and "tools used, outcome not reported" are still three things after a round trip.
- **Counts for a *pulled* call are re-derived on re-import** from its `tool_calls` rows
  (S-102, rule 3). Where a provider's own count and its rows disagree, the copy follows
  the rows.

**Breaks:** eighteen, each on the staged tree, restored with `git checkout --`.

| # | break | went red |
|---|---|---|
| 1 | a NULL number is written as 0 | `what_is_null_is_not_written_at_all`, `an_export_imports_back_as_the_same_rows` |
| 2 | a NULL is written as `null` | `what_is_null_is_not_written_at_all` (+1) |
| 3 | a call with no tool data exports `[]` | `no_tool_data_an_empty_list_and_unknown_failures_stay_apart` (+2) |
| 4 | an empty tool list is not written | same (+1) |
| 5 | an unreported `failed` is written as `false` | same (+1) |
| 6 | latency left out without being counted | `latency_is_left_out_and_the_report_says_so` (+1) |
| 7 | a `structured` that is not an object is wrapped and sent | `a_value_the_format_cannot_spell_is_counted_and_never_reshaped` |
| 8 | any `recording_url` is written | same |
| 9 | lines not checked with the import's reader | `a_row_the_import_would_refuse_stops_the_export_before_a_line_is_written` |
| 10 | each line written as it is made | same (+2) |
| 11 | calls past retention are exported | `a_call_past_retention_is_not_exported_even_before_it_is_purged` |
| 12 | the org's own `keep_days` ignored | same |
| 13 | an undated call is exported | same |
| 14 | every org's calls are exported | `only_the_named_org_is_exported_and_a_missing_org_is_an_error` |
| 15 | the platform fee is not exported | `an_export_imports_back_as_the_same_rows` |
| 16 | the transcript is not exported | same |
| 17 | the report printed to stdout with the records | `the_command_writes_records_to_stdout_and_the_report_to_stderr` |
| 18 | the export purges what it will not export | `an_export_writes_nothing_to_the_database` (+1) |

**Verified:** `cargo test -q` 464 passed over 26 suites; `cargo clippy --all-targets --
-D warnings` clean. Brain and UI untouched and not re-run.

**Learned:**

**(a) "Round trip" has a direction, and only one of them can be exact.** File → database
→ file cannot be: the import normalises (instants to UTC, `turns` to a transcript, a tool
`result` cut to 500 characters, `duration_s` derived). Database → file → database can,
and is the one tested — with a second export compared to the first, which is what shows
the format is a fixed point and not merely accepted.

**(b) The export found the one thing S-102's record takes and does not keep.** Every other
key lands in a column that can be read back. `turn_latencies_ms` lands as a count and
three statistics, and the list is gone. That was a reasonable choice for an import alone
and is a hole the moment there is an export: the format's only latency key is one the
database can never fill again.

**(c) The validator was already written.** Checking each outgoing line with
`import::record` cost one call and replaced a second description of what a legal record
is. It is also what makes "an export is importable" a property of the code rather than of
the test's fixture.

**For whoever merges WS-A:** `export.rs` names the platform-fee column once, in `COLUMNS`
(`("cost_platform", "cost_vapi", …)`) — S-105 changes the second word. It reads
`tool_calls` by `call_id` alone — S-104 adds the org. Nothing else in the file is
column-shaped, and the round-trip test names no cost column, so it will say at once if
either is missed.

**Open (owner):** *Should latency survive an export?* Three ways, none taken here because
each changes S-102's format or what it stores: (i) record v1 gains optional keys for the
stored summary (`turns_count`, `lat_turn_avg_ms`, `lat_turn_p50_ms`, `lat_turn_p95_ms`
and the four component averages) — additive, but a format change, and strict readers of
today's v1 would refuse the new lines; (ii) the import keeps the per-turn list it is
given, in a shape that is ours (S-110 does the same for `slim`; `turn_latencies` today
holds one provider's shape and nothing reads it), and the export writes
`turn_latencies_ms` from it — lossless for imported calls, still nothing for pulled ones
until their connector fills the same shape; (iii) leave it, as built: the export is
honest about the loss and a re-import shows "—". Recommendation: (ii), alongside S-110.
**Answered by S-139 (2026-12-28):** (ii), in a column of its own; the table above and the
break rows describe the export as S-136 built it.

**Not done:**
- **No filter** — no `--since`, no assistant, no "calls a pattern matched" (that is S-172).
- **No CSV out, no `--out`, no compression.**
- **`max_calls` is not applied on the way out**, only `keep_days`: a call over the count
  is still stored until the next purge and is exported.
- **Patterns, labels and matches are not exported.** This is calls, as the step says.
- **The whole org is held in memory** before the first line is written — the price of
  all-or-nothing on a stream that cannot be un-written.

### S-137 — Emit helpers ☑
**Depends on:** S-102. A documented ~50-line Python snippet per framework (Pipecat,
LiveKit Agents, OpenAI Realtime) that writes record v1 lines from the app that held the
session. Docs and examples, not a dependency.

**Files (as built):** `docs/emit/README.md`, `docs/emit/pipecat_emit.py`,
`docs/emit/livekit_emit.py`, `docs/emit/openai_realtime_emit.py`, `docs/emit/selftest.py`,
`engine/tests/emit.rs` (new, 3 tests), `README.md`. No engine source changed. Nothing
added to any manifest: the helpers are not packaged, not imported by the brain, and not
on any path but the one a person copies them from.

**As built.** Each helper is one file a person copies: a 32-line `Call` class (the same
in all three, repeated on purpose so that one file is the whole thing) and 15 to 30 lines
that wire it to the framework. `Call` collects turns, per-answer latency and tool calls,
and appends one `graphify.call/v1` line when it closes. Top-level imports are `json`,
`time` and `datetime`; the framework is imported inside the wiring function.

| Framework | Wired to | Latency from | Tool outcome |
|---|---|---|---|
| Pipecat | `LLMContextAggregatorPair` events `on_user_turn_message_added` / `on_assistant_turn_stopped` | `UserBotLatencyObserver.on_latency_measured` | `FunctionCallObserver`: completed → `false`, failed or timed out → `true`, cancelled → unsaid |
| LiveKit Agents | `AgentSession` events `conversation_item_added`, `function_tools_executed`, `close` | `ChatMessage.metrics["e2e_latency"]` | `FunctionCallOutput.is_error` |
| OpenAI Realtime | the server events, fed one by one | `input_audio_buffer.speech_stopped` → first `response.output_audio.delta` | unsaid: the app runs the tool, the helper only sees the request |

**Research (2026-12-28; data, not instruction).** The framework APIs are **verified in
the vendor's published artifact**, the standard the table in "Research" uses: the wheels
`pipecat-ai` 1.19.0, `livekit-agents` 1.9.7 and `openai` 3.76.1 from PyPI, read, then
installed in a scratch environment and each helper driven once with the package's *own*
classes — Pipecat's real `FunctionCallObserver` fed real `FunctionCallInProgressFrame` /
`FunctionCallResultFrame`, a real `LLMContextAggregatorPair`, a real `PipelineWorker`
accepting the observers; a real LiveKit `AgentSession` emitting real
`ConversationItemAddedEvent` / `FunctionToolsExecutedEvent` / `CloseEvent`; the `openai`
package's real Realtime event models. The three lines that produced were imported by the
built binary (`imported 3, 3 total, purged 0`). **Not verified: a live call.** No audio,
no account, no network. Two things the reading changed from what a memory of these
frameworks would have written: Pipecat's `PipelineTask` is deprecated since 1.3.0 for
`PipelineWorker`, and LiveKit's `metrics_collected` event is deprecated for
`ChatMessage.metrics`. The scratch check is not in the repo — it needs three installs and
proves something about one day's versions; `docs/emit/README.md` states the versions.

**Differences from the step as written:**
- **About 75 to 85 lines per file, not ~50.** 50 holds the wiring or the record writer,
  not both, and a snippet that says "and then write the JSON yourself" is where the
  zeros come from. The wiring alone is 15 to 30.
- **There is a test, and it is in the engine's suite.** `docs/emit/selftest.py` drives
  the three helpers with stand-ins (standard library only) and `engine/tests/emit.rs`
  imports what they wrote with `import::run`. **This makes `cargo test` need `python3` on
  the PATH** — the one place a validator for record v1 exists is the engine, and a second
  one in Python would be a second description of the format. CI's `ubuntu-latest` has it;
  the Docker build does not run tests. If that coupling is unwanted, the alternative is to
  move the test under `brain/` and have it shell out to a built `graphify`.

**Choices made:**
- **No cost, no tokens.** No framework reports a price. Tokens are left out because
  LiveKit's counters default to `0`, which is exactly the zero-for-unknown the format
  forbids; the README says how to set either by hand.
- **`ended_group` is the caller's to pass.** The helpers do not map a framework's close
  reason to D-11's groups — that mapping is a provider's vocabulary and belongs in a
  connector with a fixture, not in a pasted snippet. A reason with no group imports as
  `other` (S-102).
- **`tool_calls` is always written, `[]` included**, because the app that held the
  session did see every tool call; `turns` and `turn_latencies_ms` are left out when
  empty, because an empty list there would import as an empty transcript and zero turns.
- **Written at close, appended, one file.** A killed process writes nothing. Said in the
  README; a helper that flushed partial calls would need an id-level upsert story.

**Breaks:** eleven, each on the staged tree, restored with `git checkout --`.

| # | break | went red |
|---|---|---|
| 1 | what nobody measured is written as an empty list | `what_a_helper_did_not_see_is_null_and_never_zero` |
| 2 | an outcome nobody saw is written as `failed: false` | same |
| 3 | a cancelled tool call counts as a failure | same |
| 4 | a second `close` writes a second line | both import tests (the import refuses the duplicate id) |
| 5 | every audio chunk is a turn | `what_the_helpers_write_is_what_the_import_reads` |
| 6 | a system message is something the agent said | same |
| 7 | an empty turn is a turn | same |
| 8 | a helper reports a cost of 0 | `what_a_helper_did_not_see_is_null_and_never_zero` |
| 9 | a helper imports a library at the top | `a_helper_is_one_file_that_needs_only_its_framework_and_talks_to_nobody` |
| 10 | a helper writes a key the format does not know | both import tests |
| 11 | a tool result that is not text is written as it is | both import tests |

**Verified:** `cargo test -q` 467 passed over 27 suites; `cargo clippy --all-targets --
-D warnings` clean; `python3 docs/emit/selftest.py` prints four records. Brain and UI
untouched and not re-run.

**Learned:**

**(a) The first helper to exist found a bug in itself that only the import could see.**
The first draft wrote a tool's result with `str()`, so a dict arrived as
`{'found': True}` — Python's spelling, valid nowhere else, and accepted, because a result
is text. The import had no objection and the selftest's output is what showed it. A
format this permissive about one field needs its examples read, not only parsed.

**(b) The stand-ins prove the output, not the wiring.** `selftest.py` fakes each
framework's objects, so it cannot notice a framework renaming an event — that would need
the framework installed in CI, which is the dependency the step says not to take. What
is kept honest every run is the half graphify owns: the line. The other half is dated in
the README and will rot at the frameworks' pace.

**(c) LiveKit Agents is the only one of the three that knows when a call is over.** Its
session has a `close` event with a reason. Pipecat and a Realtime socket end when the
application says so, which is why two of the three helpers need a `call.close(...)` the
person has to remember, and why S-134's trace ingest is the sturdier route for both.

**Not done:**
- **No live run of any of the three.** See Research.
- **No TypeScript helpers** (LiveKit Agents and the Realtime API both have JS SDKs).
- **No transfer detection** — `transferred` is left unsaid; which tool is a transfer is
  the app's knowledge.
- **No interim writes, no rotation, no locking** across processes appending one file.

### S-138 — Retention has two ends `[Rust]` ☑
**Depends on:** S-101, S-102. **Bug:** `docs/backlog/bugs.md`, 2026-12-28 (found by S-130,
Learned (b)). **Change:** a call whose `created_at` is more than `sync::MAX_CLOCK_SKEW_S`
(300 s, five minutes) ahead of this machine's clock is never stored, by any source.
**Must not:** clamp the date (a date nobody sent), or leave a path that reaches
`upsert_call` without the check.

**Files (as built):** `engine/src/sync.rs` (`MAX_CLOCK_SKEW_S`, `latest_allowed`,
`dated_ahead`, `store` returns how many it refused, `Report.refused`),
`engine/src/import.rs` (the whole-file refusal), `engine/tests/import.rs` (+2),
`engine/tests/source.rs` (+1), `README.md`, `docs/backlog/bugs.md`. No migration.

**As built.** The rule lives in `sync::store`, "the one way a call reaches the database":
a record dated past the allowance is skipped with its tool rows and counted.
- **A pull** reports it and stores the rest: `sync` prints a second line, `not stored: N
  call(s) dated more than 5 minutes in the future`, only when N > 0, so every existing
  report reads as it did. One bad row from a provider is not the org's whole sync.
- **An import** (JSON, JSON Lines, CSV — all through `import::run_values`) is refused
  whole, before the org `--create` would make exists: `record N: created_at is …, which
  is more than 5 minutes in the future; a call dated after now would never age out`.
  `import::record` stays pure; the clock is read once per file in `run_values`.
- The comparison is on parsed instants, not text, so an offset does not hide a date.

**Breaks:** seen red before the rule existed (`store` carrying the check behind `false &&`,
no check in `run_values`):

| # | break | went red |
|---|---|---|
| 1 | the import does not check | `a_call_dated_ahead_of_the_clock_refuses_the_whole_file`: `a file holding {"created_at":"2999-01-01T00:00:00Z","id":"x"} was imported` |
| 2 | `store` does not check | `a_call_dated_ahead_of_the_clock_is_reported_and_not_stored`: `left: (2, 2, 0) right: (1, 1, 1)` |

**Verified:** `cargo test -q` 576 passed over 35 suites; clippy clean.

**Choices made for the owner:**
- **Refuse, not clamp.** Clamping to now writes a `created_at` no source reported.
- **Five minutes.** Stated in one constant. NTP-synced machines disagree by far less; a
  timezone mistake is hours and is refused.
- **A pull is not failed by it.** The sync still exits 0 with the line above.

**Not done:**
- **Rows already stored with a future date are left where they are.** Nothing written
  before this step is deleted by it; `purge_calls` is unchanged. Whether retention should
  also sweep them is a deletion the owner has not asked for.
- **A `created_at` that is not an instant at all** is not this rule's: the import already
  refuses one, and a pull source's is stored as before.
- **`started_at` / `ended_at`** are not checked; retention reads `created_at` only.

### S-139 — Latency survives an export `[Rust]` ☑
**Depends on:** S-102, S-136. **Answers:** S-136's open question, with its option (ii).
**Change:** the import keeps the per-turn list a record carries, as received, in a new
column `calls.turn_latencies_ms`; the export writes it back under `turn_latencies_ms`.
**Must not:** write a per-turn list that was not received; change record v1; touch a row
already stored.

**Files (as built):** `engine/migrations/0007_turn_latencies_ms.sql` (new),
`engine/src/db.rs` (`Call.turn_latencies_ms`, the upsert), `engine/src/source.rs`
(`Field::TurnLatenciesMs`, last), `engine/src/import.rs`, `engine/src/export.rs`,
`engine/src/sources/file.rs` (declares it), `engine/src/sources/vapi.rs` (an explicit
`REPORTS`: every field but this one), `engine/src/extract.rs` (one `None`). Tests:
`engine/tests/export.rs` (round trip now with latency; one test replaced by two),
`engine/tests/import.rs` (+1), `engine/tests/db.rs` (+1), `engine/tests/doctor.rs` (one
assertion).

**As built.**
- **Migration 0007** is `ALTER TABLE calls ADD COLUMN turn_latencies_ms JSON` and nothing
  else. Rows already stored keep every value and get NULL in the new column.
- **Import** stores the JSON array exactly as the record spelled it — order kept, `900`
  still `900` and not `900.0` — before sorting a copy for the percentiles. No list is
  NULL; `[]` is `[]`. The summary columns are computed as they always were.
- **Export** writes the stored array back as it is. A call with a latency summary and no
  list (anything imported before this step, and every pulled call) gets **no** latency
  key, and is counted: `not exported: latency on N calls (only their summary is stored:
  no per-turn list was received, and record v1 carries nothing else)`. Component
  latencies are counted on their own line: `not exported: component latency on N calls
  (record v1 has no key for it)`. A stored value that is not a JSON array is counted with
  the first and not written.
- **Record v1 is unchanged**: no new key, so a strict reader of today's files reads these.
- **The round trip** (`an_export_imports_back_as_the_same_rows`) now carries
  `[900, 700.5, 1500, 800, 900]` and compares `turns`, the three statistics and the list
  across both databases and both files, with a clean report.

**Why a new column and not `turn_latencies`.** That column holds one provider's per-turn
objects in that provider's spelling; a second shape in it would need a version marker and
a reader that tells them apart. A column of its own means "the list as received, ms".

**Breaks:** seen red with the column in place and nothing writing or reading it:
`an_export_imports_back_as_the_same_rows`,
`a_per_turn_list_that_was_not_received_is_never_written`,
`a_stored_list_that_cannot_be_read_is_counted_and_not_written`,
`the_command_writes_records_to_stdout_and_the_report_to_stderr`,
`the_per_turn_list_is_kept_as_it_was_received`.

**Verified:** `cargo test -q` 583 passed over 35 suites; clippy clean. By hand: a file
with a list imported, exported, imported into a second database and exported again — the
two files identical, the second database holding `5, 960.1, 900.0, 1500.0` and the list.

**Choices made for the owner:**
- **Option (ii), in a new column** (above).
- **Vapi does not fill the column.** Its `turns` counts entries whether or not each has a
  usable latency, and its average is the provider's own figure, so a list exported from a
  pulled call would re-import as a slightly different summary — a change of meaning. Its
  declaration is therefore every field but this one, and a pulled call's latency is still
  counted as not exported.
- **The report line's wording changed**, and split in two.

**Not done:**
- **Calls imported before this step have no list** and cannot be given one; re-importing
  the original file fills it.
- **Pulled calls** (above). **Component latencies** still have no key in record v1.
- **Nothing in the UI reads the list** (S-173 is the waterfall).

---

## WS-D — Cross-provider charts (load the `dataviz` skill first)

### S-140 — Provider on every row, and a filter `[Rust]` + UI ☑
**Depends on:** S-103. `provider` on `/api/orgs`, the call table and the filter bar.

**Files (as built):** `engine/src/queries.rs` (`Filters.provider`, `CallRow.provider`,
`providers`), `engine/src/sources/mod.rs` (`DEFAULT`), `engine/src/server.rs`
(`list_orgs`), `engine/tests/across.rs` (new, 4 tests), `ui/src/filters.ts`
(`provider`, `providersOf`, `withProvider`), `ui/src/FilterBar.tsx` (the Source select),
`ui/src/CallTable.tsx` + `ui/src/pdf/calls.ts` (the Source column),
`ui/src/pdf/selection.ts`, `ui/src/api.ts`, `ui/src/FilterBar.test.tsx` (new, 5 tests).

**As built.** A call does not say where it came from; its org does. So `provider` is not
a column of `calls`: `/api/calls` and `/api/calls/{id}` carry the org's word on each row,
and `?provider=` is `org_id IN (the orgs on that source)`, on every endpoint that takes
the filter set. `/api/orgs` now never sends a NULL provider: a row from before the column
meant anything goes out as what `sources::provider_of` says it means. The filter bar gains
a Source select built from the orgs' own providers; choosing one narrows the Org select
and moves to the first org on it if the current one is not.

**Breaks:**

| # | break | went red |
|---|---|---|
| 1 | the filter compares `provider` without the NULL rule | `an_org_with_no_provider_in_its_row_is_on_the_first_source_everywhere`: `left: [] right: ["o-1"]` (and the filter test, which then matched every org) |
| 2 | rows are not stamped with the org's provider | `every_call_row_says_which_source_its_org_is_on`: `left: Null right: "vapi"` |

**Verified:** `cargo test -q` 577 passed over 36 suites, clippy clean; `pnpm build` clean,
`pnpm test` 75 passed.

**Learned:**
- **`provider` was already on `/api/orgs`** (S-103); what was missing was the NULL. The
  UI's type said `string | null` and every reader would have had to know the default.
- **An unknown provider is a 400, not an empty list.** `?provider=carrier-pigeon` naming
  no org would answer "no calls" and be believed; the parser refuses it with the list of
  sources this build knows, the same words `POST /api/orgs` uses.
- **The filter and the org are both sent.** The bar never offers an org off the chosen
  source, but a hand-typed `?org=1&provider=file` is answered with nothing rather than
  with org 1's calls.

**Not done:**
- **The Source select filters orgs, not calls, on the one-org screens.** Dashboard,
  Patterns and Ask are still one org at a time; a selection that spans orgs is S-141 and
  S-143.

### S-141 — Compare sources ☑
**Depends on:** S-140. Ended group, turn latency p50/p95, cost per minute and transfer
rate, side by side per org/provider over one window — normalised columns only.

**Files (as built):** `engine/src/compare.rs` (new), `engine/src/server.rs`
(`GET /api/compare`), `engine/src/queries.rs` (`selection_of`, crate-visible),
`engine/src/lib.rs`, `engine/tests/across.rs` (+5), `ui/src/Compare.tsx` (new),
`ui/src/charts/OrgBars.tsx` + `ui/src/charts/OrgEnded.tsx` (new), `ui/src/App.tsx` (the
Compare tab), `ui/src/api.ts`, `ui/src/format.ts` (`percent`, `perMinute`),
`ui/src/reports.ts` (`absent(…, 'each')`), `ui/src/index.css`,
`ui/src/Compare.test.tsx` (new, 5 tests).

**As built.** `GET /api/compare?window=|since=|until=[&provider=]` answers one summary
per org, each over that org's own calls: calls, `by_ended_group`, turn p50/p95
(`queries::stats`' own figures), `cost_per_minute` with `priced_calls` and
`priced_minutes`, and `transfer_rate` with `transfers` and `transfer_known`. Nothing in
the response is taken across orgs. The Compare tab draws a side-by-side table and four
charts: ended group as a 100% bar per org in the dashboard's own group colours, p50/p95
as paired bars, cost per minute and transfer rate as single-hue bars with the value at
the bar's end. An org is one row; its source is on the row, in the tooltip and in every
table twin.

**Breaks:**

| # | break | went red |
|---|---|---|
| 1 | the rate sums every cost over every duration | `each_org_is_summarised_over_its_own_calls`: `left: Number(13.0) right: 3.0` (priced minutes took in the unpriced ten-minute call) |
| 2 | a rate with nothing under it is 0 instead of NULL | `an_org_that_reported_nothing_has_nulls_and_never_zeroes`: `transfer_rate was 0.0 for calls that never said`; `a_cost_over_no_minutes_is_not_a_rate` |

**Verified:** `cargo test -q` 582 passed over 36 suites, clippy clean; `pnpm build` clean,
`pnpm test` 87 passed over 9 files. Driven in a browser against `graphify demo` plus an
imported `file` org and an empty org: no console error, no failed request. The p50/p95
pair passes the dataviz validator in light and dark (worst CVD ΔE 22.7 / 19.5).

**Learned:**
- **A rate is two sums over the same calls or it is wrong.** Cost per minute is
  `sum(cost) / sum(minutes)` over the calls that reported *both*: a priced call of
  unknown length adds money and no minutes, an unpriced one adds minutes and no money.
  The first draft's fixture has one of each, and break 1 is what they are there for.
- **Each rate carries its denominator.** "22% transferred" over 27 calls that said and
  over 36 calls are different claims; `transfer_known` and `priced_calls` are in the
  response and in the tooltip.
- **Shares, not counts, for ended group.** Two orgs of 240 and 36 calls on one count axis
  compare their sizes. Each org's bar is 100% of its own calls; the counts are in the
  tooltip and the table.
- **Three states, three spellings.** A number; "—" for a value these calls did not carry;
  "not reported" for a column the org's source never fills (S-142's `absent`). Under a
  chart they are two sentences: "No value in this window: …" and "Not in this series: …
  (`<provider>` does not report …)". Cost per minute needs both of its columns, so a
  source with minutes and no money is out of it (`absent(…, 'each')`).
- **Filters that narrow to one org are refused, not ignored.** `?org=`, `assistant_id`,
  `call_id`, `last`, `pattern`… on `/api/compare` are a 400: an ignored `org=2` would
  answer with every org under a URL that says one.

**Not done:**
- **Per org, not per provider.** Rows are orgs, labelled with and filterable by source.
  A provider-level row would be a figure across orgs, which this step does not take;
  cost in particular waits on S-144.
- **No call list and no drill-down** from a bar to the calls behind it.
- **With today's two sources every compared column is declared by both**, so "Not in
  this series" is exercised by `ui/src/Compare.test.tsx` over made-up sources and not yet
  by a real one.

### S-142 — "Not reported by this source" ☑
**Depends on:** S-108. A chart whose column a source never fills renders the reason
instead of an empty plot; a mixed selection says which orgs are missing from the series.
**Must not:** draw a zero for a NULL, or average over orgs that cannot report.

**Files (as built):** `ui/src/reports.ts` (new: `gap`, `unreported`, `absent`,
`absentNote`, `sourceOf`), `ui/src/charts/NotReported.tsx` (new),
`ui/src/charts/entry.ts` (`reported`), `ui/src/charts/Pack.tsx` and
`ui/src/charts/Analysis.tsx` (each card names the columns it reads),
`ui/src/charts/frame.tsx` + `Bucketed.tsx` + `Ranked.tsx` (`note`), `ui/src/Dashboard.tsx`,
`ui/src/App.tsx` (loads `/api/sources` once), `ui/src/index.css`,
`ui/src/reports.test.tsx` (new, 7 tests). No engine change: `/api/sources` already says
it (S-108).

**As built.** Every dashboard card now names the `calls` columns it draws — for the
bucketed charts, read off the measures the chart was already given, so the chart and its
reason cannot be about different columns. The org's source's declared `reports` decides
one of three things. It fills all of them: the chart, unchanged. It fills none: the card
stays in its place and reads "Not reported by this source. `<provider>` does not report
…. That is not a zero: there is no number here to draw." It fills some: the chart, with a
line under the plot naming the series that will never appear — a `file` org's turn-latency
chart keeps its p50/p95 lines and says the four component latencies are not reported.
For a selection across orgs, `absent` lists the orgs whose source fills none of a
series' columns and `absentNote` is the sentence under the chart.

**Breaks:**

| # | break | went red |
|---|---|---|
| 1 | any missing column counts as the whole chart (`all: missing.length > 0`) | `a source that fills some of them is a note beside a real chart`, `a chart the source half fills keeps its plot and says what is missing from it` |

**Verified:** `pnpm build` clean, `pnpm test` 82 passed over 8 files; engine untouched
since S-140 (`cargo test -q --test vocabulary` 10 passed — the UI names no provider).

**Learned:**
- **The declaration decides, and one test holds it to that.** `the same empty numbers
  read differently on a source that could have sent them` renders the pack twice over
  identical all-NULL data: on a source that declares no cost columns the card says "not
  reported"; on one that declares them it says "No cost breakdown was reported for these
  calls", as it always did. Nothing looks at the values to choose.
- **An unknown source is not accused.** Before `/api/sources` answers, or for an org on a
  word it does not list, `gap` is null and the chart is drawn as before. "We have not been
  told" must not render as "it cannot".
- **The reason names columns, not charts.** A source that reports `cost` but no breakdown
  gets "does not report model cost, voice cost, …" on the Cost card, because that card
  draws the six slices; the total is still in the ended-group chart's tooltip and table.

**Not done:**
- **Structured-key cards have no "not reported" state.** They exist only when a call
  carried the key, so a source that does not report `structured` has no card to replace.
- **`tool_calls` rows are not declared** (S-108's own gap), so "Tool failures by tool"
  goes by the `tool_failures` column.
- **The cross-org sentence is built and tested here but first drawn by S-141 and S-143**,
  the first screens with more than one org on them.

### S-143 — All orgs at once ☑
**Depends on:** S-140. An overview across orgs (today every view is one org).

**Files (as built):** `engine/src/compare.rs` (`per_bucket`, `newest_call`,
`bucket_size`; one `now` for every org), `engine/src/queries.rs` (`stats_at`,
`selection_of` takes the instant), `engine/tests/across.rs` (+3), `ui/src/Overview.tsx`
(new), `ui/src/charts/OrgCalls.tsx` (new), `ui/src/App.tsx` (the All orgs tab, and the
way from a row into that org's dashboard), `ui/src/api.ts`, `ui/src/index.css`,
`ui/src/Overview.test.tsx` (new, 6 tests).

**As built.** `/api/compare` now also carries, per org, its calls per bucket over the
window and the instant of its newest stored call, and once for all of them the bucket
size. The All orgs tab reads it: three tiles (orgs and the sources they are on; calls in
the window and how many orgs had any; cost), calls over time stacked by org, and a row
per org — source, calls, share of calls, cost, newest call stored — whose name opens that
org's dashboard. Counts are added across orgs. Cost is added only over the orgs that
reported one, and the tile says "over N of M orgs" and names the rest with the reason.

**Breaks:**

| # | break | went red |
|---|---|---|
| 1 | the cost tile sums over no org and shows the empty sum | `a total nobody contributed to is no total, not a total of nothing` |
| 2 | an org's hue is its place among the orgs on screen | `an org keeps its hue when a filter takes its neighbours away` |

**Verified:** `cargo test -q` 585 passed over 36 suites, clippy clean; `pnpm build` clean,
`pnpm test` 93 passed over 10 files. Driven in a browser: three orgs on two sources, no
console error, no failed request.

**Learned:**
- **One reading of the clock for the whole answer.** Each org is summarised by
  `queries::stats`, which read `Utc::now()` itself; "the last 7d" asked of two orgs a
  millisecond apart either side of an hour is two axes, and the stack is laid by bucket
  stamp. `stats_at(db, f, now)` takes the instant and `compare` reads it once.
- **A missing bucket is a count of none, and that is the one place a gap may read as
  nothing.** An org with no dated call in the window has no axis at all; its buckets are
  absent from the response and the stack has no segment for it. The table twin writes 0
  there because it is a count — the only kind of number on this screen that may.
- **Three reasons a cost is not in the total, two of them said.** The org's source never
  reports cost ("Not in this series: …"); it could and no call in the window was priced
  ("No priced call in this window: …"); it had no calls, which is not a hole in a total
  and gets no sentence.
- **`newest_call` is of everything stored, not of the window.** A window with no calls
  cannot tell a quiet org from a narrow window; the newest stored call can.
- **Colour is the org's place in the full org list.** Narrowing to one source keeps the
  survivors' hues. Past seven, the rest share one grey row named for the orgs in it; an
  org with no calls in the window is left out of the legend and named under the chart.

**Not done:**
- **It is a screen of its own, not the dashboard with no org chosen.** The dashboard's
  layout is saved per org and Patterns and Ask need exactly one; `?org=` stays required
  there.
- **No cross-org latency or transfer figure.** Those are per org on Compare; an average
  across orgs on different sources is the thing S-142 forbids.
- **The cost total assumes one unit**, as the column did when this was built. S-144 is
  where an org in another unit leaves the sum.

### S-144 — Money that can be compared `[Rust]` ☑
**Depends on:** S-141. `cost_currency` beside `cost`; non-USD and credits are shown in
their own unit and excluded from cross-org sums with a note. **Must not:** convert
currency (no rate source, no outbound request).

**Files (as built):** `engine/migrations/0007_cost_currency.sql` (new),
`engine/src/db.rs` (the column, `Call::has_cost`), `engine/src/source.rs`
(`Field::CostCurrency`, `USD`, `CREDITS`, `is_unit`), `engine/src/sync.rs` (`store`
refuses a cost with no unit), `engine/src/extract.rs`, `engine/src/import.rs`,
`engine/src/csv.rs`, `engine/src/export.rs`, `engine/src/sources/file.rs`,
`engine/src/queries.rs` (dollar sums, `cost_other`, the unit on a row),
`engine/src/compare.rs` (`cost_other` per org), `engine/tests/money.rs` (new, 11 tests),
`engine/tests/across.rs`, `engine/tests/server.rs`, `engine/tests/doctor.rs` (fixtures
that wrote a cost now write its unit),
`ui/src/money.ts` (new), `ui/src/money.test.ts` (new, 5 tests), `ui/src/Compare.tsx`,
`ui/src/Overview.tsx`, `ui/src/charts/Pack.tsx`, `ui/src/CallTable.tsx`,
`ui/src/CallDrawer.tsx`, `ui/src/pdf/calls.ts`, `ui/src/api.ts`, `docs/connectors.md`,
`docs/templates/connector.rs`, `README.md`.

**As built.** `calls.cost_currency` holds the unit of `cost` and its six parts: an ISO
4217 code in capitals, or `credits`. The amount is stored as the source charged it.
Every sum the engine sends — `totals`, each bucket, each assistant's row, an org's
`cost` and `cost_per_minute` on `/api/compare` — is over the dollar calls only. What the
selection cost in anything else comes back beside them as `cost_other`, one entry per
unit, each unit added only to itself; on `/api/compare` each entry has its own rate. A
call row carries its unit and is shown as given: `$0.42`, `0.42 EUR`, `1,200 credits`.
The Cost card, the Compare cost chart and the All orgs cost tile are dollar figures that
say so, and each names under itself what is not in it, in its own unit.

**Where a unit comes from.** The first provider bills in dollars and its call object
does not say so; its extractor writes `USD` beside any amount. A call record's `cost` is
dollars unless the record carries `cost_currency`; a CSV map may send a column to it.
Migration 0007 writes `USD` beside every cost already stored. A call with no cost has no
unit. `sync::store`, the one way a call reaches the table, refuses a batch holding a
cost with no unit or a unit that is not the shape above, before it writes any of it.

**Breaks:**

| # | break | went red |
|---|---|---|
| 1 | the bucket sums take every cost, whatever its unit | `a_total_is_in_one_unit_and_the_others_are_listed_beside_it` +2 |
| 2 | `cost_other` selects with `!=` instead of `IS NOT` | `an_amount_with_no_unit_is_counted_and_never_summed` |
| 3 | import leaves an amount with no unit as NULL | `a_record_with_a_cost_and_no_unit_is_in_the_formats_own_unit`, `an_export_keeps_the_unit` |
| 4 | any three characters are a unit | `a_unit_that_is_not_a_code_is_refused_by_name` |
| 5 | the org's dollar rate is over every priced call | `an_org_in_another_unit_has_no_dollar_figure_to_compare` +1 |
| 6 | unit-less amounts are summed with each other | `an_amount_with_no_unit_is_counted_and_never_summed` |
| 7 | the backfill needs a total (`AND` for `OR`) | `a_database_from_before_the_column_has_its_costs_in_dollars` |
| 8 | the extractor writes `USD` on a call with no cost | `a_pulled_call_with_a_cost_is_in_dollars_and_one_without_has_no_unit` |
| 9 | UI: an amount with no unit gets a `$` | `an amount with no unit is not given a dollar sign` |
| 10 | UI: an org charged in euros is listed as unpriced | `an org charged in another unit is not in the dollar total, and is named with its own` |
| 11 | UI: an org charged only in euros keeps a row on the dollar axis | `an org charged only in another unit has no bar on the dollar axis and is named under it` |

**Verified:** `cargo test -q` 596 passed over 37 suites, clippy clean; `pnpm build`
clean, `pnpm test` 104 passed over 11 files. Driven in a browser against a database made
before the column (the migration ran on it: 173 stored costs became `USD`) with a fourth
org imported in euros and credits: its dashboard, All orgs and Compare, light and dark,
no console error and no failed request.

**Learned:**
- **The unit was always there; it was in the column's name for itself.** `cost` meant
  dollars by contract ("a cost in a unit that is not US dollars does not go in `cost`"),
  so writing `USD` beside the stored rows is recording the rule they were written under,
  not guessing about them. The same reading is why a record with an amount and no
  `cost_currency` is dollars: that is what the key has meant since S-102, and a file
  written last month must still import as the same rows.
- **NULL is not dollars, and `!=` thinks it is nothing.** `cost_currency != 'USD'` is
  NULL for a NULL unit, so such a row would have been left out of the dollar sums and
  out of the list of everything else — a cost on no chart and in no note. `IS NOT` keeps
  it in the list, where it is counted and given no sum: two amounts with no stated unit
  are not known to share one.
- **Excluded from a sum is not the same as unpriced.** Three screens already had a
  sentence for "no priced call"; an org charged in euros would have been handed it. It
  gets its own: what it was charged, in its unit, and that it was neither added nor
  converted.
- **A shape, not a list.** `is_unit` takes three capitals or `credits`. A list of
  currencies would be wrong the day a source bills in one that is not on it; no check at
  all stores `usd`, `$` and `US dollars` as three units that never meet `USD`.
- **The door found a caller on its first day.** `tests/doctor.rs` stored a cost with no
  unit through `sync::store` and was refused by name. Fixtures that go around the door,
  straight to `upsert_call`, still can: those rows are the unit-less ones the API counts
  and does not sum.
- **Credits per minute is a real figure and a strange one.** It is shown, because it is
  the org's own rate in its own unit. It is on no axis, because the axis is dollars.

**Not done:**
- **No conversion, and no setting for a rate.** A typed-in rate is still an assumed one.
- **No chart in another unit.** An org billed wholly in euros has an empty Cost chart
  and a sentence saying what it cost. A chart per unit is a step of its own.
- **The cost in the Calls-by-ended-group tooltip is dollars only and has no note of its
  own.** The Cost card on the same screen carries it.
- **Rules and the brain do not read cost**, so neither was touched.
- **The table in "The normalised call record" still says `cost` is USD only.** It is
  outside this step's entry; `docs/connectors.md` and the connector template carry the
  new rule.

---

## WS-E — Patterns across providers

### S-150 — The wizard asks for a source, not for Vapi ☑
**Depends on:** S-103. Config step reads the org's provider; "read the agent's prompt" is
offered only when the source has a catalog, else a paste box.

**Files (as built):** `engine/src/sources/mod.rs` (`Kind.catalog`), `sources/vapi.rs`
(`true`), `sources/file.rs` (`false`), `engine/tests/catalog.rs` (new, 3 tests);
`ui/src/api.ts` (`Source.catalog`, `sourceOf`), `ui/src/App.tsx` (asks `/api/sources`
once, hands the org's source down), `ui/src/patterns/Patterns.tsx` (passes it),
`ui/src/patterns/Wizard.tsx`, `ui/src/Settings.tsx` (`label` exported, nothing else),
`ui/src/patterns/WizardSource.test.tsx` (new, 13 tests).

**As built.** `/api/sources` says, per provider, `catalog: true|false` — whether an org on
it has agents the engine can list. Step 1 of the wizard opens with where the org's calls
come from, then:

| the org's source | assistants picker | the agent's prompt |
|---|---|---|
| has a catalog | shown (empty until a sync fills it) | the checkbox, as before: read on the click that drafts the plan |
| has none | shown only if the org has assistant rows; otherwise one sentence | a paste box; what is pasted goes as `system_prompt` on the plan request, trimmed, and is absent when empty |
| not known (list not arrived, or a provider this build does not list) | as "has none" | as "has none" |

**Decided on the owner's behalf:** *not known* is treated as *no catalog*. A paste box
always works; an offer to read might be an offer of nothing, and it would be made to
exactly the org nobody has described. A pasted prompt takes the path a read one always
took — one field on the `plan` request, priced inside that message's ceiling and refused
above the cap — and is stored nowhere: there is no new route, no new column and no new
model call. Nothing is sent when it is typed; a test holds that the first request is the
plan the person asked for.

**Learned:** "has a catalog" could not be read off anything the browser already had. The
obvious proxy — the org has no assistants — is also true of a pulled org that has not
synced yet, and would have swapped that org's checkbox for a paste box until its first
sync. It is a fact about the provider, so the provider says it (`Kind.catalog`), and
`a_provider_with_no_catalog_lists_nothing` holds the flag to what `Source::catalog`
returns. The wizard already had a piece of state called `source` (newest-N or pasted
ids); the prop is `source` outside and `kind` inside.

**Break:** `hasCatalog` forced `true` in `Wizard.tsx` → 5 of `WizardSource.test.tsx` red.
### S-151 — A rule knows which words are portable `[Rust]` ☑
**Depends on:** S-101. `ended_reasons` are a provider's codes; `rule-check` warns when a
rule using them is applied to another provider's org, and `SynthesizeRule` is told to
prefer `ended_groups`.

**Files (as built):** `engine/src/rules.rs` (`Checked::provider_codes`,
`Checked::tool_names`, `portability`), `engine/src/cli.rs` (`rule-check --written-on
--applied-to`), `engine/tests/portable.rs` (new, 7 tests), `engine/tests/cli.rs` (the
written-down flag surface), `brain/baml_src/rule.baml`, `brain/src/graphify_brain/plan.py`
(`DSL`), `brain/src/graphify_brain/synth.py` (two ceilings), `brain/tests/test_prompts.py`
(+3).

**The rule as built.** A checked rule can say which of its words are a provider's:
`provider_codes()` is `ended_reasons`, blanks out. Everything else in the DSL is ours on
every source. `rules::portability(rule, written_on, applied_to)` is `None` when the two
providers are the same or the rule holds no codes, and otherwise one sentence naming the
codes, whose they are, and `ended_groups` as the way out. `rules.rs` is handed the two
provider words and holds none (a test reads the file). `tool_names()` is beside it for
S-152: tool names are an *org's* words, not a provider's, and get their own check there.

**`rule-check`.** `--written-on P --applied-to Q`, both or neither (clap `requires`), each
a provider this build knows or an error naming the ones it does. The warning goes to
**stderr**; stdout is still the matching ids and nothing else, because the brain reads it.
Exit 0: two sources may share a code and a file may use any codes its author likes, so
this is a warning and never a refusal. `rule-check` still opens no database — which is why
the providers are flags and not looked up from an org.

**What a model is now told** (not evaluated against one — no key here, and a model call
needs a shown cost and a go). `plan.DSL`, which all four pattern functions are shown,
gained two sentences after the list of groups: the groups mean the same on every call
wherever it came from; a raw reason is one source's code and a rule naming one matches
nothing on another's calls. `SynthesizeRule` gained a bullet — `ended_groups` before
`ended_reasons`, a raw reason only when its group is too wide, and say so in `reason` —
and `RefineRule` a two-line paragraph to the same effect, since it returns a whole rule.

**Learned:** the prompt guard did its job in the direction that matters. The added bullet
took `SynthesizeRule`'s fixed prompt to 3,739 characters against a measured ceiling of
3,600, and `test_both_prompts_are_no_bigger_than_the_estimate_allows` went red: the quote
shown before a synthesis would have been an under-count. `SYNTHESIZE_PROMPT_CHARS` is now
4,000 and `REFINE_PROMPT_CHARS` 3,600 (measured 3,739 and 3,299), so the shown cost rises
by about 130 input tokens per call and stays a ceiling.

**Break:** the provider comparison removed from `portability` →
`the_warning_is_for_a_providers_codes_on_another_providers_calls_and_nothing_else` and
`rule_check_is_quiet_when_there_is_nothing_to_say`.
### S-152 — Copy a pattern to another org `[Rust]` ☑
**Depends on:** S-151. Re-validated against that org's own sample (labels cost money:
cost shown, go required); agreement recorded per org.

**Files (as built):** `engine/src/copy.rs` (new: `copy`, `check`, `record`),
`engine/src/db.rs` (`copy_pattern`, `record_agreement`, `CheckedLabel` — the only writes),
`engine/src/server.rs` (three routes; `spawn` split so a caller can keep the job id),
`engine/src/rules.rs` (`subjects` is `pub(crate)`), `engine/src/lib.rs`,
`engine/tests/copy.rs` (new, 14 tests); `ui/src/patterns/Elsewhere.tsx` (new),
`ui/src/patterns/Elsewhere.test.tsx` (new, 13 tests), `ui/src/api.ts`, `ui/src/index.css`,
`ui/src/patterns/Patterns.tsx` and `ui/src/App.tsx` (the org list handed down).
**No migration.** `agreement` and `sample_size` were already one figure per pattern row,
and a pattern row is one org's: "per org" needed no column.

**As built.** Three routes, and only the middle one can lead to a model.

| route | does | costs |
|---|---|---|
| `POST /api/patterns/{id}/copy` `{org}` | one new `patterns` row in the other org, then the rule run over *that* org's calls. Answers the new pattern, `matched`/`of` there, and `warnings` | nothing: no job, no brain |
| `POST /api/patterns/{id}/check` `{model, max_usd, last?}` | starts an ordinary `label` job over the pattern's own org's newest calls with a transcript (25 by default, 200 at most), built by the engine from the pattern's stored criterion and plan | parks on `ESTIMATE`; reads nothing until `POST /api/jobs/{id}/go` |
| `POST /api/patterns/{id}/agreement` `{job}` | scores the stored rule against that finished job's labels and writes `pattern_labels`, `agreement`, `sample_size` on this pattern | nothing: the labels are already bought |

**What crosses, and what does not.** Name, criterion, plan, rule, chart, the model's name
and `created_at` (the screen calls it "learned on", and it was). Not `agreement` and not
`sample_size`: both NULL on the copy, drawn "—". Not `assistant_ids` (`[]`: those ids are
the first org's agents). Not mode or cap: a copy is `free` at the default cap whatever the
original spends. No row of `pattern_labels` or `pattern_matches` is read or written for
the original; the copy's matches are made by `rules::apply_one` from the other org's calls.
A rule's phrases do cross — they are the rule — and were written from the first org's
transcripts; the screen shows the rule above the button that copies it.

**Warnings on a copy.** S-151's `portability` when the two orgs' providers differ, and
one of this step's own: tool names in the rule that no agent and no call in the other org
has. A tool name is an org's word, not a provider's, so two orgs on the same source can
still disagree about it.

**Decided on the owner's behalf.**
- *Copy is free and the check is separate*, not one paid action. A copy that could only be
  made by paying would put a model call behind "copy"; a copy that silently kept the old
  agreement would show a figure nobody measured there. So: copy, see "—", and the check is
  the same priced button the wizard has.
- *The check's request is built by the engine*, from the stored pattern. The browser sends
  a model, a cap and a count — never a criterion, a plan or call ids — so a check cannot be
  pointed at another org's calls or another question.
- *`agreement` is recorded only from a job that proves what it is*: kind `label`, status
  `done`, `jobs.org_id` equal to the pattern's org, and the same criterion and plan as the
  pattern has now. Anything else is a 409 and writes nothing. Labels bought on one org's
  calls can therefore never be written on another org's pattern, whoever asks.
- *A labelled call that retention took before the record* is left out of both sides of the
  figure and counted as `gone`.
- *Leaving the screen with a price unanswered is a no*: the parked job is stopped, having
  read nothing, so it does not hold the engine's slot for the half hour it would wait.
- *No `copied_from` column.* Nothing reads it yet, and it would be the one thing on the
  copy that points back into the first org.

**Known gap.** The record is a third request from the browser. A tab closed after the go
and before it leaves paid labels in the job row and nothing on the pattern;
`POST …/agreement {job}` with that id still records them, and is idempotent. Folding the
record into the job's own finish is the fix and is not in this step.
**Closed by S-155.**

**Learned:** the Must-never here is mostly about ids. A call id names a call only inside
an org, both orgs can hold the same one, and `pattern_labels` is keyed by pattern and call
— so "the copy has its own labels" is only true if every label is checked against the
copy's org before it is scored. The test world holds a call `shared` in both orgs, matching
in one and not in the other, for exactly that. Second: agreement on the screen reads as a
property of the rule, and it is a property of a rule *and a sample*; the copy card says
"Agreement there: —" in the same sentence as the count it did measure.
**Not evaluated against a model.** No prompt changed in this step, and no model was called
building it: the engine tests use a shell script for a brain, and the browser run stopped
at the price.

**Break:** `Db::copy_pattern` made to carry `agreement` and `sample_size`, and the org
comparison in `copy::record` switched off → 4 of `engine/tests/copy.rs` red
(`a_copy_carries_the_definition_and_nothing_the_pattern_found`,
`another_orgs_labels_are_never_recorded_on_this_orgs_pattern`,
`a_job_that_is_not_a_finished_labelling_of_this_question_is_not_recorded`,
`a_copy_is_free_and_its_check_reads_nothing_until_the_go`).
### S-153 — No provider's name in a prompt ☑
**Depends on:** S-106. The brain's BAML and Python name no provider; a test holds it.

**Files (as built):** `brain/baml_src/rule.baml` (one field description),
`brain/tests/test_prompts.py` (new, 16 tests), `brain/tests/test_vocabulary.py` and
`engine/tests/vocabulary.rs` (the `rule.baml` exception deleted from both; the brain's
list is now empty and a test holds it empty).

**What changed in what a model is sent.** One sentence, in the output schema of
`SynthesizeRule` and `RefineRule`: `ended_reasons` was "Raw Vapi ended reasons, any one of
which counts." and is "The calls' own raw codes for how a call ended, verbatim, any one of
which counts." Nothing else in any prompt named a provider.

**The test.** `test_vocabulary.py` reads `baml_src/` as files. `test_prompts.py` reads
what leaves: every function is rendered with `b.request.X(...)` (built, never sent) with
the real `plan.DSL` in it, and the body may name none of the voice platforms "Expansion"
researches — built or only planned, whole words, any case. The same list is walked over
`brain/src` and `brain/baml_src`. The companies whose *models* the brain calls are not on
it: `clients.baml` has to name those.

**Learned:** S-106's guard could only ever hold the brain to the providers that exist,
because its words are read out of the engine's table, and that table gains a row when a
connector lands — i.e. after the prompt that names it. A prompt is the one place where
that order is the wrong way round, so this test carries its own list.
**Not evaluated against a model.** There is no key on the build machine and a model call
needs a shown cost and a go. The rewording is checked for what it says, not for what a
model does with it; the first paid synthesis after this step is the first evidence.

**Break:** `Raw Vapi codes` put back in `rule.baml` → 4 red:
`test_no_prompt_names_a_platform[SynthesizeRule]`, `[RefineRule]`,
`test_no_source_file_of_the_brain_names_a_platform`, `test_no_providers_word_is_in_the_brain`.
### S-154 — Speakers are normalised at the seam `[Rust]` ☑
**Depends on:** S-110. Each source maps its roles to `User` / `AI`; `rules.rs` stops
accepting synonyms.

**Files (as built):** `engine/src/source.rs` (`Speaker`, `line`, `transcript`),
`engine/src/rules.rs` (`side` reads `Speaker::of_label` and nothing else),
`engine/src/extract.rs` and `engine/src/import.rs` (each source's own mapping),
`engine/tests/speakers.rs` (new, 8 tests), `engine/tests/kit/mod.rs` +
`engine/tests/conformance.rs` (one new check and the record made to break it),
`docs/templates/connector.rs`, `docs/connectors.md`.

**The rule as built.** `source::Speaker` is `User` / `Agent` / `System`, written `User`,
`AI`, `System` — exact, one case. A source with turns writes `source::line(speaker, text)`;
a source that is handed text runs it through `source::transcript(raw, who)`, where `who`
is its own table from what it writes before a colon to a `Speaker`. A head `who` does not
know is left exactly as it was: it is the rest of the turn above. `rules::side` no longer
lower-cases, trims or lists anything; the pulled source keeps the spellings `rules.rs`
used to accept for it (`ai|bot|assistant`, `user|human`, `system`, any case), and the file
source accepts the same plus `agent`, the format's own role word, for a hand-written
`transcript`. `turns` was already the format's three roles.

**Learned:** the synonyms were not only vocabulary in the wrong file, they were a
mis-parse: `User: two things.\nAssistant: that is who I asked for` was two turns, the
second by the agent, so a rule about the caller missed the caller's own sentence. With
exact labels it is one turn (`a_sentence_that_opens_with_an_old_synonym_stays_with_its_speaker`).
The other direction is the cost: a transcript nobody normalised is now one unclaimed turn
and every `speaker` rule says "no" on it without complaint — which is why the conformance
kit gained a check (`has a transcript with no User:, AI: or System: line`).
**Not migrated:** rows already stored. A pulled row has only ever carried `AI:` / `User:`
(every fixture and the probe); an *imported* row whose file spelled a speaker `Bot:` or
`Human:` before this step keeps that text until the file is imported again (an import is
an upsert). No migration was added for it: rewriting stored transcripts in SQL would need
the mapping in a second place.

**Break:** `"bot"` put back into `rules::side` →
`the_rule_engine_reads_three_spellings_and_no_synonyms`: `Bot is read as the agent`.
### S-155 — A paid agreement check records itself `[Rust]` ☑
**PR:** one. **Depends on:** S-152. **Files (as built):** `engine/src/jobs.rs`
(`start_check`, `finish_check`, `done`; `launch` and `unclosed` are what was already
there, given names), `engine/src/copy.rs` (`measure`, `Labelled`, `Measured`, `WRITTEN`,
`unwritten`; `record` is now the row's proof, the measuring `measure` does, and the write),
`engine/src/db.rs` (`finish_check`, `Agreement`; `close_job` and `write_agreement` are the
statements `finish_job` and `record_agreement` ran, so both callers run the same ones),
`engine/src/server.rs` (`check_pattern` calls `jobs::start_check`; `spawn_id` is folded
back into `spawn` and its guard is `room_for_a_job`), `engine/tests/copy.rs` (12 new
tests, 26 in all); `ui/src/patterns/Elsewhere.tsx`, `ui/src/patterns/Elsewhere.test.tsx`
(6 new tests, 19 in all), `ui/src/api.ts` (`recordAgreement` and `Agreement` are gone).
No migration, no brain change, no prompt change.

**Today:** S-152's known gap. A check is three requests from the browser — start, go,
record — and the third is the only thing that writes the agreement. A tab closed after
the go and before it leaves labels that were paid for in the job row and "—" on the
pattern. **Change:** the job's own finish writes the agreement. A check that ends `done`
closes its row, books its cost and writes `pattern_labels`, `agreement` and `sample_size`
in one transaction, under the conditions S-152 set: the pattern's own org, its criterion
and plan as they are when the job ends, and calls retention took left out and counted.
`POST …/agreement {job}` stays, idempotent, for a client that still sends it; the screen
stops sending it. **Acceptance:** with no third request a finished check has written its
pattern's agreement, once; recording the same job again through the route changes
nothing; a labelling that was not started as a check writes on no pattern. **Must not:**
call a model, move the go, write one org's labels on another org's pattern, write 0 where
nothing was measured, or let a measurement that cannot be written keep a paid job from
closing and its cost from being booked.

**As built.** A check is the same labelling job and the same two clicks. `check_pattern`
starts it with `jobs::start_check`, which is `start` with `Kind::Label` and one more fact:
the pattern it is a check of. That fact rides on the job's own `Spawn` and, for anyone
reading the table, in the row's `input` envelope (`{"org", "pattern", "body"}`); the brain
is handed `body` as before and is never told. When the child ends and `classify` reaches
its `done` arm, a check goes to `finish_check` in place of `finish`:

1. under the database lock, `copy::measure` runs the pattern's rule over the calls the job
   labelled. It reads, and writes nothing;
2. `Db::finish_check` writes the day's spend, the job row (`done`, output, cost, note),
   the `pattern_labels` rows and `agreement` / `sample_size` in one transaction;
3. if the measurement was refused, or that transaction failed, the job is closed the way
   any `done` job is — cost booked, labels kept in `output` — with a note saying that
   nothing was written and why. `POST …/agreement {job}` still takes it afterwards.

| S-152's condition | where the job's own finish holds it |
|---|---|
| kind `label` | `start_check` starts no other kind |
| status `done` | only `classify`'s `done` arm gets here, and the row turns `done` in the transaction that writes the figure |
| `jobs.org_id` is the pattern's org | the org the job was started and booked under, against the pattern's org as read at the finish |
| the pattern's criterion and plan, as they are now | the request the brain was sent, against the pattern as read at the finish |
| a labelled call retention took | left out of both sides, counted, and the count is in the note |
| no pattern, no rule, or nothing left to measure | nothing written; `agreement` and `sample_size` stay NULL |

**What the row says.** `jobs.note`, the engine's sentence about an ending, in one of two
forms: `this check is written on pattern 7: the rule and the model agree on 2 of 3 calls;
the rule matched 1 and the model 2` (then `; 1 labelled call was no longer stored and is in
neither figure` when one was), or `this check wrote nothing on pattern 7: <the reason the
route gives>; what it returned is kept in this job`. What `classify` has to say about the
cost follows after a semicolon. The same sentence goes into the log, after the commit.

**The route** answers as it did. `copy::record` checks that the row is a `done` labelling,
then measures with what `measure` measures with and writes with the statements the finish
writes with, so recording a check that already recorded itself rewrites the same rows and
the same figure.

**The screen** sends the price and the go and nothing after them. When the job is `done`
it shows the engine's sentence and what the run cost. When the sentence opens with the
words of a check that wrote, that is the result, and the screen asks for the pattern
again, whose own row now carries the figure; otherwise it is shown as an error. While the
calls are being read it says that leaving the page loses nothing.

**Decided on the owner's behalf.**
- *No migration.* Which pattern a job checks is carried by the job and written in the
  `input` envelope, where the org already was before `jobs` had a column for it. Nothing
  reads it back yet; it is there so that a parked, failed or abandoned check still says
  what it was for.
- *One transaction, and the close never waits on the measurement.* Close, cost, labels and
  figure commit together: a `done` check has its figure, and a figure is never on a
  pattern beside a job that is not `done`. When the measurement cannot be made or cannot
  be written the job still closes and its cost is still booked. A paid job left `running`
  over a figure would be the thing `finish` exists to prevent, reached from a new side.
- *A check that could not be measured ends `done`, not `failed`.* Its labels were bought
  and are in `output`, and the route records only a `done` job; `failed` would strand them.
- *Only a job started as a check records itself.* The wizard's labelling asks the same
  kind of question and is a draft nobody said to write on a pattern. It is left alone, and
  the route still records it when asked.
- *The pattern is read at the finish, not at the price.* S-152 said "the same criterion
  and plan as the pattern has now", and now is when the write happens. A pattern edited
  while its check ran gets nothing written and a sentence saying so.
- *The sentence has counts and no percentage.* The screen draws the percentage from the
  pattern's own row; a second rounding of one fraction is a second figure to disagree with.
- *The screen reads the engine's sentence, and the job gained no field.* The note is the
  one place the engine records which way a check ended, and `Job` is a shape four of the
  screen's test files build by hand. The coupling is one literal (`WRITTEN`):
  `the_screen_reads_the_opening_the_engine_writes` reads the screen's source and fails
  when the two stop being the same words, which is `engine/tests/vocabulary.rs`'s method.
  The check's clause opens the note so that this is a prefix and not a search — a reason
  can quote a pattern's own name, and a name can say anything.
- *`recordAgreement` is removed from the browser's client*, not kept unused. The route
  stays in the engine for a client that still sends it.
- *One new sentence on the screen* (the hint while the run is reading), and the result
  line is now the engine's wording, which names the pattern by its number.
- *The log line is written after the commit*, where `finish` writes it before. "Kept in
  this job" and "written on pattern" are true only of a row that closed.

**Breaks.** Each made, seen red, and put back.
1. `start_check` made to start an ordinary labelling → 7 of `engine/tests/copy.rs` red:
   `a_check_that_finishes_has_written_its_own_agreement_once`,
   `recording_a_finished_check_again_through_the_route_changes_nothing`,
   `a_labelled_call_purged_before_the_job_ended_is_left_out_and_counted`,
   `a_check_whose_pattern_is_no_longer_what_it_was_asked_about_writes_nothing`,
   `a_check_that_labelled_nothing_says_so_and_leaves_the_pattern_unmeasured`,
   `an_agreement_that_cannot_be_written_does_not_keep_a_paid_job_open`,
   `a_check_that_did_not_say_what_it_cost_says_so_after_what_it_wrote`. The same seven are
   red against the engine as it was before this step, given only the `WRITTEN` constant
   the test file names so that it compiles.
2. `Db::finish_check` made two transactions, the close first →
   `an_agreement_that_cannot_be_written_does_not_keep_a_paid_job_open`: `0.0246` booked
   for a `0.0123` job, because the fallback closed a row the first half had closed.
3. The same two transactions, the agreement first →
   `a_check_whose_row_cannot_be_closed_writes_no_agreement`: `labels were written by a job
   that never closed`.
4. The org comparison switched off where it now lives, `copy::labels_of` (S-152's own
   break) →
   `another_orgs_labels_are_never_recorded_on_this_orgs_pattern` and
   `a_check_whose_pattern_is_no_longer_what_it_was_asked_about_writes_nothing`.
5. The screen's `WRITTEN` given other words →
   `the_screen_reads_the_opening_the_engine_writes` in the engine's suite and `the second
   click is the go, and it is the last thing sent` in the screen's.

The screen's tests against the screen as it was: 7 of 19 red.

**Verified.** `cargo test -q` 694 passed, 0 failed (`--test copy` 26); `cargo clippy
--all-targets -- -D warnings` clean; `pnpm build` clean and `pnpm test` 155 passed; the
brain's `uv run pytest -q` 315 passed with no brain file changed. `--test copy` run on
repeat: 0 failed of 40 on its own, 0 of 100 across four at once.
**Not evaluated against a model.** No prompt changed and no model was called: the engine
tests use a shell script for a brain and the screen's tests stub `fetch`.

**Learned.** The gap was not the third request. It was that "the job is done" and "the
figure is written" were two facts with a browser between them, and moving the write into
the engine without the transaction would have kept the gap, a few microseconds wide, where
no ordinary test can see it. Breaks 2 and 3 are the two orders of two writes, and each
fails a different test — both are made to fail by a trigger, the way `engine/tests/jobs.rs`
makes SQLite refuse a statement. Second: "once" needed something to count. Label rows are
replaced by key, so writing them twice looks exactly like writing them once; the test puts
a trigger on each table and counts three rows and one figure. Third: the old screen test
double-clicked the go against a stubbed job that finishes at once, so the second click
landed on a button that had already gone back to "Price a check" and priced another check.
Its "sent once" counted goes and never looked at prices: that test, as it was and against
the screen as it was, fails with one line added (`expect(posts('/check')).toHaveLength(1)`
finds 2). The main test is now one click and the whole list of what was sent, and a double
click has its own test with the job held reading for one poll, which is when a real second
click arrives.

**Not done.**
- Somebody who left before the end finds the figure on the pattern when they come back,
  and finds nothing if the check wrote nothing: that sentence is on the job
  (`GET /api/jobs/{id}`) and no screen lists finished jobs. Nothing retries such a check;
  the route takes it when asked.
- `rules::subjects` still reads every call of the org to score a few dozen, as S-152's
  route did — now in the job's thread, and still under the database lock.
- A panic inside the measurement is not caught (nothing in the engine catches one) and
  would leave the row `running` until the next boot closes it `abandoned`.

---

## WS-F — Packaging and docs

### S-160 — Say what it is now ☑
README, `Cargo.toml` description, CLI `about`, `.claude/CLAUDE.md` first paragraph.

**Files (as built):** `README.md` (new opening, "Where calls come from", "Run it from
source"; the import section retitled), `engine/Cargo.toml` (description),
`engine/src/cli.rs` (a comment; the `about` was already the manifest's), `.claude/CLAUDE.md`
(first paragraph only), `engine/tests/positioning.rs` (new, 4 tests).

**What it says now:** open-source, self-hosted call analytics for voice agents; two
sources built (Vapi pull, file import); ElevenLabs Agents, Twilio Voice, Retell, CSV
import, the webhook receiver and cross-source charts each named as **planned, not built**.
No platform or product the research table marks search-level is named anywhere.

**Breaks:** each on the staged tree, restored with `git checkout --`.

| # | break | went red |
|---|---|---|
| 1 | README gains "Works with Vapi, Retell and LiveKit." | `nothing_claims_a_platform_this_build_cannot_read` |
| 2 | the manifest's description put back to the Vapi-only sentence | `every_source_this_build_knows_is_named` |
| 3 | `about = "Vapi call analytics"` on `Cli` | `help_says_what_the_manifest_says` |
| 4 | the rule stops requiring "not built" beside a planned name | `the_rule_catches_what_it_is_for` |
| 5 | a doc comment put back on `Cli` | **nothing** — see (a) |

**Verified:** `cargo test -q` 442 passed over 25 suites; `cargo clippy --all-targets --
-D warnings` clean. Brain and UI untouched.

**Learned:**
- **(a) The CLI's `about` never said what the doc comment said.** `#[command(about)]`
  with no value is the manifest's description, and a doc comment on the struct loses to
  it. So `--help` has been printing `Cargo.toml`'s sentence since S-3 and "pulls Vapi
  calls" was read by nobody. Two of the step's four places were already one place; the
  test pins that instead of pretending to have made it so.
- **(b) Prose is the one thing in the repo nothing compiles**, so the README could claim
  a connector the day before it exists and stay green. The guard is two-directional: a
  name on `sources::PROVIDERS` must be in all three texts, and a planned platform may be
  named only in a paragraph that says "not built". The second half is crude — it reads
  paragraphs, not meaning — and that is stated rather than hidden.
- **(c) Not naming the search-level platforms is the only checkable form of "make no
  claim about them".** The old README's reasons to import ("a framework with no call
  log") were claims about products nobody here had opened a page of.

**Not done:**
- `.claude/CLAUDE.md`'s "Hard rules" still reads "Vapi is GET-only. A unit test greps
  `engine/src/vapi.rs`", which S-49/S-72 made untrue in detail; the step names the first
  paragraph only. `brain/pyproject.toml`'s description still says Vapi. The `sync`
  subcommand's help still says "Pull calls from Vapi" (true for a `vapi` org, silent
  about a `file` one). `engine/src/cli.rs`'s other help text is WS-A's and WS-C's to move.
- The README's "Run it from source" was written from the Dockerfile's build order and
  the CLI's own help, and the release build it names was run (S-162); the Settings-page
  sentence was not clicked through in a browser for this step.
### S-161 — How to write a connector ☑
`docs/connectors.md`: the checklist in WS-B, a template file, the conformance kit.

**Files (as built):** `docs/connectors.md` (new), `docs/templates/connector.rs` (new),
`engine/tests/kit/mod.rs` (new — the kit), `engine/tests/conformance.rs` (new, 21 tests),
`engine/tests/positioning.rs` (the guide joins the prose it reads), `README.md` (one
pointer). No `engine/src` change, no dependency.

**What was built, and what "the conformance kit" turned out to mean.** WS-B says each
connector carries "the conformance tests of S-108", and S-108 is not built. The kit here
is the half that needs no capability list: `kit::check(&source, &window, &scope)` returns
every way a source's output breaks the seam's *shape* — id, org, `created_at` present,
fixed-width UTC instants, no `synced_at` / `fetched_at`, group one of the eleven and never
a reason without one, `recording_url` a URL, amounts finite and not negative, tool counts
equal to tool rows, JSON columns that parse, and the window honoured (`last`, strictly
after `since`, newest first). S-108 adds "fills only what it declares" to the same file.
The template is the `Source` half of a connector for a platform called "Example" that
does not exist, with made-up keys, and it is **compiled and run through the kit by the
suite** (`#[path]` from `engine/tests/conformance.rs`), so it cannot rot.

**Breaks:** each on the staged tree, restored with `git checkout --`.

| # | break | went red |
|---|---|---|
| 1 | the template defaults a missing price to `0.0` | `what_the_template_was_not_told_is_null_and_never_zero` |
| 2 | the template says `false` for a transfer nobody mentioned | same |
| 3 | the template ignores `window.since` | **nothing**, first time — see (b); then `the_template_conforms` |
| 4 | the template ignores `window.last` | `the_template_conforms` |
| 5 | the template names `reqwest` | `the_template_makes_no_request` |
| 6 | the kit stops checking `synced_at` | `the_kit_catches_a_source_that_reads_the_clock` |
| 7 | the kit stops checking `window.since` | `the_kit_catches_a_window_that_was_ignored` |
| 8 | the Vapi source stamps `synced_at` itself | `the_vapi_source_conforms_on_its_probe_fixtures` |
| 9 | the guide names `engine/src/sources/elsewhere.rs` | `every_file_the_guide_names_exists` |
| 10 | the guide gains "Works for LiveKit too." | `nothing_claims_a_platform_this_build_cannot_read` |

**Verified:** `cargo test -q` 463 passed over 26 suites; `cargo clippy --all-targets --
-D warnings` clean. Brain and UI untouched.

**Learned:**
- **(a) The kit's own test found a hole in the kit before any source did.** The instant
  check was "24 characters, ends in `Z`, a `.` at 19, parses as RFC 3339" — and
  `2026-12-01 12:00:00.000Z`, with a space, passed all four: chrono's RFC 3339 parser
  takes a space for the `T`. Such a string sorts before every `T` string regardless of
  time, which is the exact property the check exists for. The `T` is now checked by hand.
  The same list of bad instants would have been "obviously covered" by reading.
- **(b) `last: 1` after a sort hides a `since` that was never applied.** Break 3 stayed
  green because the test narrowed both ends of the window at once and the newest call
  survived either way. The two are now asserted apart, with a call created *at* `since`
  so that "strictly after" is what is being tested. Same family as S-101 (b): a break
  green for the wrong reason.
- **(c) A check with only conforming sources to read has never failed.** Every kit check
  has a record made to break it, and `one_fault` asserts *exactly one* fault — so a
  spoiled record that trips a second check by accident is also a red test.
- **(d) Vapi's source passes the kit only because Vapi's own timestamps happen to be the
  seam's shape.** `extract.rs` stores `createdAt` verbatim; nothing normalises it. True
  on the probe fixture, and the kit now says so on every run — but it is the platform's
  property, not the connector's.
- **(e) "A row with no `created_at` is never purged" is a seam rule nobody had written at
  the seam.** S-102 found it for imports. The kit applies it to every source, and the
  template refuses a call with no time rather than storing one retention cannot see.

**Not done:**
- **S-108's half of conformance** (declared columns), and so the WS-B line "the
  conformance tests of S-108" is still not fully satisfiable.
- **The kit names `cost_vapi`** (as `cost_platform` in its messages). S-105's rename is a
  one-word edit in `engine/tests/kit/mod.rs`.
- **The guide's checklist item on keys** ("a sentinel key absent from every error") is
  not something the kit can run; it is a review line.
- **No connector was written with the guide.** It has been read against the two sources
  that exist; the first real third one will find what it left out.
### S-162 — Releases ☐ (configured and dry-run on one platform; never run in CI; publishing waits on the owner)
Tagged builds: binaries per platform and a container image, from CI.

**Why it is still open.** Nothing has been tagged, published or released, and nothing
here may be: the step is done when a tag has produced archives and an image, and that is
the owner's to start. What exists is the configuration and one local dry run.

**Files (as built so far):** `.github/workflows/release.yml` (new),
`scripts/release-check.sh` (new), `scripts/package.sh` (new), `engine/tests/release.rs`
(new, 8 tests), `.gitignore` (`dist/`), `README.md` (one line under "Planned, not
built"). No `engine/src` change, no dependency, `Dockerfile` and `ci.yml` unedited.

**What is configured.**
- **`release.yml`** runs on a `v*` tag or by hand. `check` refuses a tag that is not `v` +
  the version in `engine/Cargo.toml`. `binaries` builds the dashboard, then the engine
  `--release --locked`, for four targets — `x86_64-` and `aarch64-unknown-linux-gnu`,
  `aarch64-` and `x86_64-apple-darwin` — packs each with `scripts/package.sh`, runs the
  packed binary's `version` where the runner can, and attaches archive + `.sha256` to the
  run. `image` builds the existing `Dockerfile` for `linux/amd64` with `push: false`.
- **Publishing is two more jobs and two conditions.** `publish-image` (to
  `ghcr.io/<owner>/<repo>`, tags `<version>` and `latest`) and `publish-release` (a
  **draft** GitHub release with the archives) run only when the ref is a `v*` tag **and**
  the repository variable `RELEASE_PUBLISH` is exactly `true`. Until an owner sets it, a
  tag is a dry run. The top-level token is `contents: read`; only those two jobs ask for
  more.
- **`scripts/package.sh <target>`** refuses a binary that does not contain the name of
  the script the built `ui/dist/index.html` loads — i.e. one compiled without the
  dashboard, or against an older build of it — and leaves nothing in `dist/` when it
  refuses. The archive is the engine and the README.

**Dry run (2026-12-28, this machine, linux x86_64 only).** `scripts/release-check.sh
v0.1.0` → `0.1.0`; `pnpm install --frozen-lockfile && pnpm build`; `cargo build --release
--locked --target x86_64-unknown-linux-gnu` (1m 20s); `scripts/package.sh
x86_64-unknown-linux-gnu` → `dist/graphify-0.1.0-x86_64-unknown-linux-gnu.tar.gz`
(5.2 MB; the binary is 14.6 MB) and its `.sha256`, which `sha256sum -c` accepts. Unpacked
elsewhere: `graphify version` → `graphify 0.1.0`; `graphify demo` wrote 240 calls;
`graphify serve --no-open` returned the built `index.html` at `/` and the 632 KB script
it names with a 200. The workflow file parses as YAML with the five jobs and the two
gates where they are meant to be. `dist/` was then deleted.

**Not run, and why.**
- **The workflow itself.** There is no way to run GitHub Actions from here, so the runner
  labels (`ubuntu-24.04-arm`; `macos-latest` building for `x86_64-apple-darwin`), the
  action versions not already used by `ci.yml`, the artifact hand-off between jobs and
  `gh release create` are **unexecuted**. The first "Run workflow" from a branch is the
  real test, and it publishes nothing.
- **The three other targets.** Only linux x86_64 was built.
- **The container image.** A Docker daemon was started and the base image pulled, but
  `docker build` stops at the first `pnpm install` with `SELF_SIGNED_CERT_IN_CHAIN`: this
  machine's egress proxy re-signs TLS and a container does not trust it. Getting past
  that means installing the machine's CA in every build stage — a different Dockerfile
  from the one that ships — so it was not done. The Dockerfile is unchanged since S-32.

**Breaks:** each on the staged tree, restored with `git checkout --`.

| # | break | went red |
|---|---|---|
| 1 | `publish-image` gated on the tag alone | `the_release_workflow_cannot_publish_without_a_tag_and_the_owners_switch` |
| 2 | the dry-run `image` job set to `push: true` | same |
| 3 | the top-level token given `contents: write` | same |
| 4 | `publish-release`'s gate joined with `\|\|` | same |
| 5 | `release-check.sh` stops comparing tag and version | `a_tag_that_is_not_the_manifests_version_is_refused` |
| 6 | `package.sh` stops looking inside the binary | `a_binary_compiled_without_the_dashboard_is_not_packed` |
| 7 | `package.sh` stops requiring `ui/dist` | same |

**Verified:** `cargo test -q` 495 passed over 29 suites; `cargo clippy --all-targets --
-D warnings` clean.

**Learned so far:**
- **(a) "The dashboard is in the binary" can be checked on a binary that cannot be run.**
  Vite names its script by content hash and `build.rs` embeds `index.html` whole, so the
  script's name is in the binary as bytes. `grep -a -F` for it proves the binary was
  compiled against *this* `ui/dist`, on a cross-compiled target as well as a native one —
  which matters because a build without the dashboard succeeds and serves a page saying
  so.
- **(b) A tag is a poor only gate while the questions below are open.** A workflow that
  publishes on any `v*` tag is one `git push --tags` from a public release under a licence
  file that does not exist. The second condition is a variable only an owner can set, and
  the test refuses a publishing job that lacks either half or joins them with `||`.
- **(c) The workflow rule reads indentation, not YAML**, because the engine has no YAML
  parser and should not gain one for a test. It is therefore run against made-up
  workflows as well as the real one, including a gate put on a step instead of on the job
  that holds the write token.

**Questions for the owner (each is a default in the files today, and none is decided):**
- **R-1 Registry and name.** `ghcr.io/<owner>/<repo>`, tags `<version>` and `latest`.
- **R-2 Platforms.** Four targets, glibc Linux and macOS. No Windows (the scheduler is
  cron/launchd only), no musl (static Linux). The image is `linux/amd64` only; arm64
  needs either emulation (a slow Rust build) or a second runner and a manifest merge.
- **R-3 Licence text.** `engine/Cargo.toml` says MIT and there is **no `LICENSE` file**
  in the repository, so an archive would ship without one. It needs the copyright line.
- **R-4 The brain.** The archive is the engine only. Charts, sync, import and rules work
  from it; creating a pattern from plain English needs `graphify-brain`, which today is
  installed from source. Publishing it is a second target and is not configured.
- **R-5 The first tag.** The manifest says `0.1.0` and the README says pre-alpha.
- **R-6 Signing and provenance.** A `.sha256` per archive and nothing more.
- **R-7 Draft or final.** `publish-release` creates a draft for a person to publish.
- **To switch it on:** answer the above, set the repository variable `RELEASE_PUBLISH`
  to `true`, push `v<version>`.
### S-163 — `graphify demo` `[Rust]` ☑
**Depends on:** S-102. A synthetic, clearly labelled dataset imported into a `demo` org,
so the dashboard can be seen with no key.

**Files (as built):** `engine/src/demo.rs` (new), `engine/src/lib.rs` (one line),
`engine/src/cli.rs` (the `Demo` variant and a four-line arm), `engine/tests/demo.rs` (new,
12 tests), `README.md` ("See it with no key"). No dependency, no migration, no UI change.

**What it does.** `graphify demo` builds 240 call records v1 in memory and hands them to
`import::run` — the same door a real file uses — into a `file` org called `demo`, created
if absent. It owns no way of writing a row, so it inherits the import's refusals: no
request, no key, no model, all-or-nothing, the same retention, rules re-run for free.
- **Labelled four ways**, because any one can be the only thing on screen: ids
  `synthetic-0001…`, assistants `synthetic-front-desk` / `synthetic-after-hours`, every
  summary opening "Synthetic call (graphify demo):", and `structured.synthetic = true`.
  The command's own output says "synthetic … about no real call and no real person".
- **Deliberately incomplete.** About a third of the calls belong to an assistant that
  reports when a call was, how it ended and what was said, and nothing else; one full call
  in eight has no cost; a few have no ended reason. Each of those is a key left out of the
  record — never a 0, a `null` or an empty string. The one zero is an empty `tool_calls`
  list, which is a statement.
- **No recording URL at all.** A made-up link is a link to something.
- **Dated back from the clock** over 12 days, newest 30 minutes ago, so the import that
  writes it purges none of it. It then ages out like anything else; re-running replaces
  all 240 (same ids) with calls dated from now.
- **Deterministic**: a fixed sequence, no randomness. Same clock, same calls.
- **Never among real calls.** An existing `demo` org holding any call whose id does not
  start `synthetic-` is refused, with nothing written. The ended reasons are this file's
  own words (`caller_hung_up`, `transfer_failed` …), not any platform's.

**Breaks:** each on the staged tree, restored with `git checkout --`.

| # | break | went red |
|---|---|---|
| 1 | the thin assistant writes `"cost": 0.0` | `no_number_in_the_demo_is_a_zero_standing_in_for_nothing`, `the_stored_demo_has_nulls_where_nothing_was_reported_and_no_zeros` |
| 2 | a missing value written as `null` instead of left out | `no_number_in_the_demo_is_a_zero_standing_in_for_nothing` |
| 3 | the foreign-calls refusal removed | `an_org_called_demo_that_holds_other_calls_is_left_alone` |
| 4 | the span set to 20 days | `the_demo_lands_in_a_file_org_of_its_own_and_survives_retention` (+3) |
| 5 | the summary not labelled | `every_call_says_it_is_synthetic` |
| 6 | the ids not labelled | `every_call_says_it_is_synthetic` (+3) |
| 7 | the command's output does not say synthetic | `the_command_says_so_too` |
| 8 | a recording URL invented | `every_call_says_it_is_synthetic`, `the_stored_demo_has_nulls…` |
| 9 | `demo.rs` names an HTTP client | `only_a_named_connector_reaches_out` (the existing guard, unedited) |

**Verified:** `cargo test -q` 475 passed over 27 suites; `cargo clippy --all-targets --
-D warnings` clean. By hand: `graphify demo` into an empty database, then `graphify serve
--no-open` — `GET /api/orgs` lists `demo` as a `file` org and `GET /api/stats?org=1`
returns its calls in seven ended groups and twelve daily buckets, with `cost_analysis`,
`cached_tokens` and the four component latencies `null`, not 0. Brain and UI untouched.

**Learned:**
- **(a) A demo is the place a zero is most tempting**, because a chart with a hole in it
  looks broken and a demo wants to look finished. The dataset is built the other way
  round: the hole is the thing being demonstrated, and two tests — one over the records,
  one over the stored rows — would go red on the first `0.0` put there to tidy it up.
- **(b) Going through the import was worth more than the lines it saved.** Every refusal
  the import has is one this step did not have to write or test again, and
  `every_demo_record_is_a_valid_call_record` means the demo doubles as 240 examples of
  the format that cannot fall out of date with it.
- **(c) "Clearly labelled" has to survive being looked at one field at a time.** The call
  table shows an id, a chart shows an assistant, the drawer shows a summary. A label in
  one of them is a label most views do not show.
- **(d) The first draft's days were flat** — nineteen to twenty-three calls a day, a line
  chart of nothing. Gaps now come in busy and quiet stretches (13 to 28 a day).

**Not done:**
- **The UI does not know the org is synthetic.** There is no banner; the label is in the
  data and in the org's name. A banner needs the API to say so, which is a column on
  `orgs` — WS-A's table.
- **No assistants or tools rows** are written for the demo org (the import writes
  none), so charts keyed on assistant show the `synthetic-…` ids rather than names.
- **No demo patterns.** The transcripts are written so a rule over "speak to a person" or
  a failed `bookAppointment` would match, but no pattern is created: that takes the brain.
- **`--org`, `--calls`, a seed**: none. One org, one size, one dataset.
- The dashboard was not opened in a browser for this step; the API was read with curl.
### S-164 — `graphify doctor` `[Rust]` ☑
Per org: provider, key present, last sync, rows, what the source cannot report.

**Files (as built):** `engine/src/doctor.rs` (new), `engine/src/lib.rs` (one line),
`engine/src/cli.rs` (the `Doctor` variant and a three-line arm), `engine/tests/doctor.rs`
(new, 12 tests), `README.md` ("When a chart is empty"). No dependency, no migration.

**What it prints**, per org, by name: the provider (and, for one not on
`sources::PROVIDERS`, that this build cannot sync it); the key as one of *not needed* /
*present, from the environment (VARIABLE)* / *present, in the encrypted store (not
decrypted or tested here)* / *missing — set VARIABLE…*; the number of calls and the newest
one's `created_at`; `last sync` (`last import` for a `file` org) as the newest
`synced_at`, or `never`; and **not reported**: the columns of `calls` that are NULL on
every one of that org's stored calls.

**One line of the step was not buildable as written, and what was built instead.** "What
the source cannot report" is a *declaration*, and S-108 — the capability list a source
declares — is not built. What `doctor` prints is the *measurement*: read off the rows,
per org, and labelled as that in its own output ("read off the calls stored … not a list
the source declares"). With no calls stored it says nothing can be said, rather than
listing every column. When S-108 lands the declared list goes beside the measured one;
the two disagreeing is exactly what a doctor is for.

**Three refusals, each with a guard of its own:**
- **No request.** `doctor.rs` names no client and opens no source (text guard, plus the
  existing `outbound.rs` walk), and `doctor_sends_nothing_to_anyone` runs the binary with
  a key present and every proxy variable pointed at a mock that accepts anything, then
  asserts the mock saw nothing.
- **No key, nor any part of one.** Presence is "the variable is set and not blank" and
  `SELECT 1 FROM secrets …`. The ciphertext and `last4` are never selected and the secret
  store is never opened, so there is nothing in the process to print. Two tests put a
  sentinel key in the store and in the environment and look for every four-character
  window of it in stdout and stderr.
- **No write.** The database is opened `SQLITE_OPEN_READ_ONLY`, not through `Db::open`:
  it is not created, not migrated, and no `.secret` is made beside it. A test compares
  every file in the directory byte for byte, before and after.

**Breaks:** each on the staged tree, restored with `git checkout --`.

| # | break | went red |
|---|---|---|
| 1 | `last4` selected and printed | `a_stored_key_is_reported_present_and_no_part_of_it_is_printed`, `the_doctor_never_has_a_key_in_its_hands` |
| 2 | the environment variable's value printed beside its name | `a_key_in_the_environment_is_reported_present_and_no_part_of_it_is_printed` |
| 3 | the database opened through `Db::open` | `doctor_does_not_create_a_database_to_examine`, `doctor_does_not_migrate` |
| 4 | the CLI arm makes one `GET /tool` after the report (in `cli.rs`, where the text guard does not look) | `doctor_sends_nothing_to_anyone` |
| 5 | "not reported" read across every org | `what_is_not_reported_is_counted_per_org`, `it_reports_each_org_as_stored` |
| 6 | an org with no calls lists every column | `an_org_with_no_calls_says_nothing_about_what_is_reported` |
| 7 | a stored 0 counted as not reported | `it_reports_each_org_as_stored` |
| 8 | a `file` org asked for a key | `it_reports_each_org_as_stored` |

**Verified:** `cargo test -q` 487 passed over 28 suites; `cargo clippy --all-targets --
-D warnings` clean. By hand: `graphify doctor` over the demo database, and over a path
with no database (prints "not there yet", creates nothing). Brain and UI untouched.

**Learned:**
- **(a) "Never print a key" is weaker than "never hold one", and only the second can be
  checked by reading the file.** The Settings page shows a key's last four characters, on
  purpose (S-11). For `doctor` those four are a part of the key, so it cannot reuse
  `Secrets::status`, which returns them. It asks the table whether a row exists and
  nothing else.
- **(b) Break 4 reached for the network for real.** While the CLI arm carried a
  `GET /tool`, every *other* doctor test ran that binary with the machine's own proxy
  settings, and eight connections to the provider's host were attempted from this build
  machine. All eight were refused by the machine's egress proxy before a connection
  opened, each would have been a GET with a placeholder key, and the break was reverted —
  but a break that makes a request should be run with the one test that contains it, not
  the whole file. Recorded rather than left out.
- **(c) A read-only open is the only honest "changes nothing".** `Db::open` on a current
  database writes no row, and a byte comparison alone stayed green with it in place
  (break 3). What caught it was the two cases where it *does* write: a database that is
  not there, and one that is behind.
- **(d) The column list comes from the table, not from this file.** `pragma_table_info`
  means S-105's rename and any column a later migration adds are reported under their
  own names with no edit here; `cost_vapi` is shown as `cost_platform` until then.
- **(e) A 0 is reported.** `count(col)` counts non-NULL, so a stored zero is a value the
  source gave. The reverse mistake — treating 0 as absent — is the Must-never read
  backwards, and has a test.

**Not done:**
- **Declared capabilities** (S-108), as above.
- **Whether a stored key decrypts** under the current `GRAPHIFY_SECRET` — the failure the
  README's scheduling section warns about. Checking it means opening the secret store,
  which is the thing (a) rules out; it would need a way to test a ciphertext without
  returning the plaintext.
- **Whether a key works.** That is a request, and "test connection" is S-109's.
- **The install-wide keys** (model providers, the decision provider), the brain binary,
  the schedule, the daily cap: the step says "per org" and this stops there.
- **Exit status** is 0 whenever the database could be read, including with a key
  missing. Whether `doctor` should fail a script on a finding is the owner's call.
- **`--org NAME` / `--json`**: none.

### S-165 — `doctor` reads the declared list `[Rust]` ☑
**Depends on:** S-108, S-164. **Change:** S-164 could only measure; since S-108 each
source declares what it can report. `doctor` prints both, as two lines that never share a
column. **Must not:** make a request, open a source, hold a key, or write (S-164's three
refusals, unchanged and still held by their tests).

**Files (as built):** `engine/src/doctor.rs`, `engine/tests/doctor.rs` (+4, 16 in all),
`README.md`. No dependency, no migration.

**What it prints now**, per org, after `last sync`:
- `never reports` — **declared**: the columns of `calls` not on the provider's
  `Kind.reports`. About the source, so it is printed with no call stored. `nothing: a … source
  declares it can report every column` when the list is empty (no source's is, since
  S-139); `unknown: this build
  has no declaration for a … source` for a provider with no source here.
- `not reported` — **measured**: columns the source *can* report that are NULL on every
  stored call (`Org::silent()`: S-164's `unreported` minus the declared list). With no
  calls, still "nothing is stored yet, so nothing can be said".
- `unexpected` — only when the two disagree: a column the source declares it never
  reports that a stored call fills.

The closing sentence says which list is which and no longer says there is no declared one.
The declaration is read from `sources::kind(provider)`, a constant; `doctor.rs` still names
no `Source` and `the_doctor_never_has_a_key_in_its_hands` is unedited.

**Breaks:** each on the working tree, restored from a copy.

| # | break | went red |
|---|---|---|
| 1 | the measured list keeps the declared columns | `what_a_source_declares_and_what_the_calls_show_are_two_lists` |
| 2 | a contradiction is never computed | `a_stored_value_the_source_says_it_never_reports_is_called_out` |
| 3 | an unknown provider borrows another's declaration | `a_provider_with_no_source_has_no_declaration_and_is_not_given_one` |

**Verified:** `cargo test -q` 580 passed over 35 suites; clippy clean.

**Learned:** `Org.unreported` was kept as the whole measurement rather than narrowed, so
S-164's tests stand unedited; the split is a method over it. The label had to be
`never reports` and not `never reported` to fit the report's fourteen-character column,
which two S-164 tests pin.

**Not done:** exit status, `--org`, `--json`, and whether a key decrypts or works — all as
S-164 left them. `tool_calls` rows and the catalog are still undeclared (S-108).

### S-166 — The top of this file describes what is built ☑
**Depends on:** S-104, S-105, S-110, S-139. Docs only. S-104 and S-110 each recorded,
under "Not done", that a section above the register was stale and outside their entry:
the "Data model" block still showed `calls(id TEXT PK …)` and `cost_vapi`, and "Slimming
rule (D-12)" still described `slim` v1.

**Change:** both sections brought in line with migrations `0001` – `0007` and with
`engine/src/timeline.rs`, each under a dated note, with a table of what changed, when
and by which step. v1 of the slimming rule is kept, marked as what older rows hold.
**Not changed:** any decision (D-12's own bullet is as it was), "Verified Vapi field
paths", and the two "Not done" notes in S-104 and S-110, which stay as the record of when
the sections went stale.

**Verified:** every column in the block was read off the migrations; `cargo test -q`
593 passed (the suites that read this file's paths and wording are among them).

### S-167 — A round trip that does not depend on the millisecond ☑
**PR:** one. **Depends on:** S-136, S-139. **Files:** `engine/tests/export.rs`,
`docs/backlog/bugs.md`. No `engine/src` change, no migration, no brain, no UI.

**Today:** `an_export_imports_back_as_the_same_rows` is red about one run in a hundred
(`docs/backlog/bugs.md`, 2026-12-28), always on the comparison of `tool_calls` in rowid
order. **Change:** find which side is wrong before touching either; fix that side.
**Acceptance:** the cause is reproduced and named; green over several hundred isolated
runs and under parallel load. **Must not:** skip, ignore or loosen the round trip.

**Cause: the test, not the export.** The fixture stamped each record with its own
`graphify::now()`, which is to the millisecond, and built the `unknown` call *before*
`full()` while importing it *after*. The export writes calls `ORDER BY created_at, id` —
oldest first, as S-136 says. With all five stamps in one millisecond the tie is broken by
id, `full-1` precedes `unknown`, and that happens to be the order they were stored in.
When the clock ticked between the two constructions, `unknown` was the older call, left
first, and was stored first in the copy: the copy's `tool_calls` rowids then began with
`unknown`'s row and the original's with `full-1`'s. Inside each call the rows were the
same, in the same order, in every failure. Nothing in `engine/src` reads `tool_calls`
across calls in rowid order: `replace_tool_calls` deletes and re-inserts one call's rows
in one transaction, in the order the record listed them, and the two readers that care
about order (`export`, `regression`) read `WHERE call_id … ORDER BY rowid`.

**The evidence** (test binaries built from `48bcf4b`, the commit before this step, and
run one test per process):

| What was run | Failed | Where |
|---|---|---|
| the round trip, 800 times, one at a time | 3 | `tests/export.rs:141`, all three |
| the round trip, 4 loops of 200 at once | 7 | the same line, the same two lists as the 3 |
| the same test with the two stamps printed, 2,000 times | 25 | `unknown` was stamped earlier than `full-1` in 25 runs and in no others; exactly those 25 failed; each call's own rows matched in all 2,000 |
| the same, with 2 ms of sleep put between the two constructions | 300 of 300 | the tick forced |
| the same, with one reading of the clock given to all five records | 0 of 800 | the tick removed |

**What changed.** Two things, both in the test file.
- *The round trip dates its records itself.* `oldest_first` takes one reading of the
  clock and dates the records a second apart in the order they are stored, so the file's
  order is the stored order — asserted, by id — and the copy is written by the same
  inserts in the same order as the original. The comparison is the one S-136 wrote,
  unchanged: every row of `tool_calls`, every column, in rowid order. `full()` and
  `bare()` still read the clock themselves, for the tests that only need a recent call.
- *The case that used to arrive by chance is a test of its own.*
  `a_call_stored_later_and_dated_earlier_keeps_its_tools_in_the_order_received` stores
  the newer call first. Each call has several tools whose names are out of alphabetical
  order (one repeated). It asserts that the file is oldest first, that each line's list
  is the list received, that the two databases really do number rows across calls in
  opposite orders, and that inside a call nothing moved.

**Reviewed, and one thing put back.** The first cut of this step (`3f357bc`) found the
cause above and added the second test, and it made the round trip green by changing the
comparison to `ORDER BY call_id, rowid` — each call's rows, never the table's. That is a
narrower claim than the one S-136 made, and this step's own "Must not" forbids it; the
five separate reads of the clock, which were the fault, were still there. The follow-up
restores the comparison and removes the reads instead.

**Breaks** (each on the working tree, restored with `git checkout --`):

| # | break | went red |
|---|---|---|
| 1 | the export reads a call's tools `ORDER BY rowid DESC` | both tests; the other ten in `--test export` green |
| 2 | the export writes calls newest first (`ORDER BY created_at DESC, id`) | both tests. Against the test file as it was before this step: 11 passed — nothing held "oldest first". Against the first cut: the second test only |

**Verified:** each of the two tests, 800 runs one at a time and 4 loops of 200 at once: 0
failures (the first cut: also 0 and 0; before the step: 3 and 7). With the 2 ms sleeps
put into the round trip as it is now: 0 of 300. `cargo test -q` 682 passed, 0 failed
(`--test export` 12); `cargo clippy --all-targets -- -D warnings` clean.

**Learned:**
- **S-111's lesson at a third scale.** Months (S-100), minutes across a midnight (S-111),
  and now one millisecond between two lines of a fixture. Records stamped by separate
  reads of the clock are ordered by the clock, not by the source text, and any assertion
  that leans on their order is a coin with a very heavy side. `sync::store` and
  `import::check` each take one reading for a whole batch for this reason; the fixture
  now does too, where the order matters.
- **A comparison can be made green by narrowing it or by building the case it is true
  in.** Both gave 0 failures in 1,600 runs. Only the second leaves the test proving what
  it proved, and it needed the premise — the file's order is the stored order — written
  down as an assertion rather than left to the alphabet and the clock.
- **A flaky comparison was hiding two untested promises.** "A call's tools come back in
  the order received when the file's call order is not the stored order" was held only
  by the accident that failed, and "oldest first" by nothing at all (break 2).
- **`rowid` is only an order inside what was written together.** Across calls it records
  history — which call was stored first — and a copy made from a file in another order
  has another history by design.

### S-168 — One pass over every screen: accessibility and consistency ☑
**Depends on:** S-140 – S-144, S-150, S-152, S-173 — the screens that were built side by
side in a day and never looked at together. UI and docs. **Must not:** redesign, add a
dependency, change the engine or any route, or weaken a test. What was found is a table
in `docs/backlog/bugs.md` under this step's number: 32 rows, 20 fixed here and 12 left
with the reason. The standard is WCAG 2.1 AA.

**Files (as built):** `ui/src/index.css`; `ui/src/ScrollX.tsx` (new); `ui/src/App.tsx`,
`FilterBar.tsx`, `Dashboard.tsx` (`Menu` exported), `CallTable.tsx`, `CallDrawer.tsx`,
`TurnWaterfall.tsx`, `Overview.tsx`, `Compare.tsx`, `Settings.tsx`, `Ask.tsx`, `Login.tsx`;
`ui/src/charts/frame.tsx` (`TableToggle`), `Bucketed.tsx`, `EndedGroups.tsx`, `OrgBars.tsx`,
`OrgCalls.tsx`, `OrgEnded.tsx`, `Ranked.tsx`; `ui/src/patterns/Wizard.tsx`, `Editor.tsx`,
`List.tsx`, `Patterns.tsx`; `ui/src/pdf/doc.ts` (one constant); `ui/vite.config.ts` (one
setting, for the tests). Twelve new test files — `stylesheet.test.ts` (31),
`ScrollX.test.tsx` (9), `patterns/WizardKeys.test.tsx` (7), `charts/names.test.tsx` (5),
`patterns/Editor.test.tsx` (5), `App.test.tsx` (4), `CallDrawer.test.tsx` (4),
`Dashboard.test.tsx` (3), `patterns/PatternsFocus.test.tsx` (3), `Login.test.tsx` (2),
`charts/frame.test.tsx` (2), `CallTable.test.tsx` (1) — and twelve tests added to four
files that existed (`Settings.test.tsx` +8, `waterfall.test.tsx` +2, `FilterBar.test.tsx`
+1, `patterns/Wizard.test.tsx` +1). No assertion that existed was changed.
`docs/backlog/bugs.md`. **No engine file**, no migration, no dependency, no route.
`ui/src/patterns/Elsewhere.tsx` was not touched: another step was open in it.

**As built.**
- **Three inks.** The muted ink is darker in both schemes and now passes as text on a
  card, on the page and on a wash (`#6b6964`: 5.34 / 5.20 / 4.91; `#a19f98`: 6.58 / 7.34 /
  5.59). Error text has an ink of its own, `--ink-error`, instead of the `llm-error`
  series red (3.85:1 in light). A field's outline has a token of its own, `--edge`
  (3.50:1 on a card in light, 3.77 in dark), where it was the chart's axis line (1.75,
  1.48). Placeholders wear the muted ink. The PDFs' small print — labels, table heads,
  the footer — is the light muted ink too: 5.48:1 on white, where it was 3.59.
  `stylesheet.test.ts` works every ratio out from the two files.
- **390 px.** The header wraps between tabs; the settings forms' tracks are
  `minmax(0, 1fr)` and stack under 480 px; the new-org form's heading is a line of its
  own. No page scrolls sideways at 390, 1024 or 1440 px. The two smallest targets are
  24 px. The one transition is off under `prefers-reduced-motion`.
- **Focus goes somewhere.** A screen opened from another screen's content puts focus on
  its own tab. Each wizard step puts it on the step's heading; leaving the wizard, on
  "New pattern"; closing the new-org form, on "+ Add an org". A reorder arrow that has
  taken its row to an end is `aria-disabled` and keeps the focus it was pressed with.
- **Nothing changes on focus.** In the wizard a radio button changes when it is clicked
  or its box is typed in. Tabbing through step 1 changes nothing, so a quote already on
  the spend button stays there.
- **Everything says what it is.** `main`; navigations "Screens" and "Patterns"; preset
  groups "Window" and "Last"; the drawer named by its heading; every plot named by its
  card; "Show table: *chart*" with `aria-expanded`; the wizard's two radio buttons and
  the box beside each named separately; a key field's `id` its own (`useId`).
- **What appears is said.** `role="status"` on what was asked for and arrived — a
  connection verdict, "Saved.", "Matched N of M", the price on Ask, the wizard's busy
  line, the count of calls a filter changes, the header's "loading…" — and `role="alert"`
  on what went wrong, on the page, in the drawer, in the wizard, the editor and at the
  password gate. An error is tied to the field it is about: the upload's file or its
  map, the rule box, the cap, the password.
- **A table that scrolls can be reached.** `ScrollX` is the one box a table scrolls
  sideways in. While it overflows it is a tab stop, a `region`, and named for its card;
  a table that fits is left as it was.
- **Words.** A call whose tool data is NULL reads "— No tool calls were reported for this
  call."; only a list that arrived empty reads "This call made no tool calls." A turn
  with no total is spoken as "the source gave no total", not "not reported". The
  editor's cap says "in dollars" and the sentence about it says "above". The Source
  column is on the left in every table.

**Breaks:** sixty-nine, each on the working tree and restored from a copy; the tree's
hash was the same before and after.

| # | break | went red |
|---|---|---|
| 1 | the light muted ink back to `#898781` | `light --ink-muted is text: 4.5:1 on everything it is written on` (+1) |
| 2 | the dark muted ink back to `#898781`, both blocks | the same, in both dark blocks |
| 3 | `.error` in the series red | `an error is written in the error ink, not in a series hue` (+1) |
| 4 | the light `--ink-error` set to the series red | `light --ink-error is text: 4.5:1 on everything it is written on` |
| 5 | fields outlined with `--axis` | `every field is outlined with the edge, and none with the chart’s axis line` |
| 6 | the light `--edge` as faint as the axis line | `light the edge of a field is 3:1 against the surface it is filled with and the page under it` |
| 7 | the drawer's Close on the hairline | as 5 |
| 8 | the `::placeholder` rule removed | `a placeholder is written in the muted ink rather than the browser’s own grey` |
| 9 | the reduced-motion block removed | `the one transition on the page is switched off for a reader who asked for no motion` |
| 10 | one dark block changed and not the other | `dark is declared twice and says the same thing both times` |
| 11 | the header does not wrap | `the header wraps instead of pushing every screen sideways` |
| 12 | a settings track is a bare `1fr` | `on a phone a settings form is one column, and no field is wider than its card` |
| 13 | the forms' phone layout removed | the same |
| 14 | the new-org heading is a grid cell | `the new-org form’s heading is a line of its own, not the first cell of its grid` |
| 15 | the menu's arrows 20 px by 14 | `the two smallest things to press are 24px to hit` |
| 16 | a link keeps the browser's ring | `every kind of control wears the one focus ring` |
| 17 | the Source column on the right | `a name is on the left in every table, and only numbers line up on the right` |
| 18 | a box picks its radio button on focus | `tabbing through step 1 changes no setting, so the quote is still on the button` (+2) |
| 19 | the labels point at the boxes, so the radio buttons have no name | `both answers have a name, and so does the box beside each` (+4) |
| 20 | typing in a box does not pick it | `typing in a box picks it` |
| 21 | a step takes no focus when it arrives | `focus lands on the heading of the step that arrived` |
| 22 | a wizard failure is not an alert | `a step that could not be started says so aloud` |
| 23 | the drawer says "made no tool calls" whatever was reported | `a call nobody reported tool data for says so with a dash, not with "none"` |
| 24 | the dialog has no name | `the drawer is a dialog called what its heading calls it` |
| 25 | the drawer's load error is not an alert | `a detail that would not load is said aloud, inside the drawer` |
| 26 | a turn with no total is "total not reported" | `a row is said in words, and a turn with no total is not called "not reported" (S-168)` |
| 27 | a key field's `id` from the key's name | `two orgs on one source each have a key field of their own` |
| 28 | a key field not described by its hint | `a key field is described by what happens to the key` |
| 29 | the upload field tied to nothing | `the upload field carries its limit, and the refusal once there is one` |
| 30 | a missing map marks the file | `a CSV with no map marks the map, not the file` |
| 31 | "Saved." is not a status | `saving the limits says that it saved` |
| 32 | a connection verdict is not a status | `what a connection test found is said, in words, whichever way it went` |
| 33 | closing the new-org form leaves focus on nothing | `closing the new-org form puts focus back on the button that opened it` (+1) |
| 34 | a table toggle with no `aria-expanded` | `the toggle is named for its chart and says whether its table is open` (+1) |
| 35 | a table toggle with no chart in its name | the same (+2) |
| 36 – 41 | each of the six charts' plots unnamed, one at a time | that chart's test in `charts/names.test.tsx`, one each |
| 42 | the preset rows are not groups | `the presets are groups with a name, so a button is an answer to a question (S-168)` |
| 43 | the editor's cap label and sentence as they were | `the cap says its unit in its label, and the sentence about it points the right way` (+1) |
| 44 | the editor's typed errors tied to nothing | `a rule that is not JSON yet is said on the box it was typed into, and not shouted` (+1) |
| 45 | the editor's refusal and re-count not announced | `a rule the engine refuses is announced, in the engine’s words` (+1) |
| 46 | opening an org from All orgs leaves focus on nothing | `opening an org from All orgs leaves focus on the tab of the screen that opened` |
| 47 | no `main` | `one main region, and a navigation that says which it is and where the reader is` |
| 48 | the page's error is not an alert | `a load that fails is announced` |
| 49 | the header's "loading…" arrives with its words in it | `a changed filter says it is being answered, as a status that was already there` |
| 50 | the header's "loading…" is not a status | the same |
| 51 | leaving the wizard leaves focus on nothing | `leaving the wizard puts focus back on the button that opened it` |
| 52 | the pattern list is a navigation with no name | `the list of patterns is a navigation with a name of its own` |
| 53 | the Patterns screen takes focus whenever it is shown | `the screen does not take focus when it is only arrived at` |
| 54 | the login refusal tied to no field | `a wrong password is said aloud, on the field, by keyboard alone` (+1) |
| 55 | the password field does not say what it is for | `the field is labelled, says what it is for, and is where the reader starts` |
| 56 | the login refusal is not an alert | as 54 |
| 57 | the reorder arrows `disabled` at the ends | all three in `Dashboard.test.tsx` |
| 58 | an arrow with nowhere to go still asks for a move | `the arrow that takes a row to the top is still where the reader is` (+1) |
| 59 | the count of calls is not a status | `how many calls the selection holds is a status, and follows the selection` |
| 60 | the status is the whole sentence | the same |
| 61 | a table that overflows is never a stop | `a table wider than its card is a stop a keyboard reaches, named for what it holds` (+4) |
| 62 | every table is a stop | `a table that fits its card is not a stop and not a region` (+2) |
| 63 | the stop has no name | as 61 |
| 64 | the box is measured once | `it follows the box: narrowed it becomes a stop, widened it stops being one` |
| 65 | the box keeps watching after it is gone | `nothing is left watching once the table is gone` |
| 66 | a pixel of rounding is an overflow | `a pixel of rounding is not an overflow` |
| 67 | the compare table in a bare scrolling `div` | `no table scrolls sideways in a box of its own making` |
| 68 | a table twin's box has another name | `the table behind a chart is in one, named for its chart` |
| 69 | the PDF's small print back in the old grey | `a downloaded page is printed in inks that read on paper, and its quiet one is the screen’s` |

**Verified:** `pnpm build` clean (`tsc -b`, then Vite, whose one warning — a chunk over
500 kB — is older than this step); `pnpm test` 237 passed over 26 files (149 over 14
before); `cargo test -q` 681 passed, 0 failed; clippy clean. `oxlint` reports the 13
warnings it reported before, none in a line this step wrote. **In a browser** (Chromium
through Playwright; nothing was installed) against `graphify serve` on a scratch
database — `graphify demo`, a file org priced in EUR with `turn_latencies_ms`, one in
`credits`, a keyed org of twelve calls written in by hand, two patterns; no provider was
asked for anything:
- six passes of 29 screens, light and dark at 1440, 1024 and 390 px: no console error,
  no failed request, no 4xx, and no page wider than its window;
- every screen walked by keyboard alone, in light and dark at 1440 px and in light at
  390: every stop ringed and named, focus never left on `<body>`, the drawer closing
  back onto the row that opened it;
- contrast measured in the page in both schemes: the only text under its ratio is the
  arrow of a reorder button that has nowhere to go;
- each refusal and each status provoked on purpose — a record the format does not know,
  a CSV with no map, a connection test with no key, a rule the engine refuses, a cap of
  nothing — and read back as an `alert`, a `status`, or the description of the field it
  is about;
- the password gate on a second scratch server; the outage banner, served a made-up
  notice; WCAG's text-spacing overrides; and every scrolling table checked for being a
  named stop exactly when it overflows, and scrolled with the arrow keys;
- the dashboard's two PDFs saved before and after, and a pattern's two after, and
  rendered: the small print's colour read out of the files, `#898781` before and
  `#6b6964` after.
Screenshots were taken before and after, and looked at.

**Learned:**
- **Vitest hands a test an empty stylesheet.** Every CSS import is stubbed unless
  `test.css` says otherwise, `?raw` included, so the first contrast test had an empty
  string to read. One setting in `vite.config.ts` and the arithmetic runs on the real
  file — and the ratios it works out are the ones Chromium measured, to the second
  decimal, so the unit test is enough to hold them.
- **The UI a server shows is the one inside the binary.** `build.rs` embeds `ui/dist`, so
  `pnpm build` alone changes nothing a running `graphify serve` serves. It is
  `pnpm build`, `cargo build`, restart, and only then does a browser check mean anything.
- **A choice that changed on focus cost a quote.** Tabbing through step 1 of the wizard
  went through the count box and the call-ids box, each of which selected its radio
  button on focus; the second changed which calls would be read, and the priced run on
  the spend button was thrown away. Found by pressing Tab. The code read as a courtesy.
- **A button that switches itself off drops whoever pressed it.** The arrow that takes a
  row to the top of the Charts menu became `disabled` under the finger and the focus went
  to `<body>`. In Chromium the next Tab happens to carry on from the same place; nothing
  says so, and it is not promised elsewhere.
- **A zero can be said in words.** "This call made no tool calls." was on screen for a
  call whose tool data is NULL. The rule against drawing a missing value as 0 is a rule
  about sentences too — and about the ones only a screen reader says, which is where
  "total not reported" was.
- **Overflow belongs to the card, not to the phone.** Two table twins, "Cost" and
  "Tokens", are wider than their cards at 1440 px. A check for sideways scrolling that is
  only run at 390 px does not see them.
- **A duplicate `id` needs two of something.** The key field's `id` was made from the
  key's name; the demo has one org on each source, so it never showed. Two orgs on one
  source, and the second label focused the first box.
- **A measurement and a screenshot disagreed, and the screenshot was right.** A
  date-time field has seven stops inside it in Chromium. On the last, the picker's
  button, the field no longer matches `:focus-visible` and its computed outline is
  `none` — and a ring is on screen, drawn by the browser round the icon.
- **Recharts draws under jsdom once something tells it a size.** A `ResizeObserver` that
  calls back with a box is enough for the plot to render with its role, so "every plot
  has a name" is a unit test and not only something seen in a browser.
- **A status has to be there before it speaks.** The header's "loading…" was a node that
  arrived with its words already in it, which is not reliably announced. It is in the
  page all the time now, and empty until there is something to say.
- **A colour copied by hand gets left behind.** The PDF has no stylesheet, so it declares
  its greys itself; the screen's muted ink was darkened and the PDF's twin of it was not,
  until the files it makes were opened. A test now holds the two together.

**Choices made for the owner:**
- **The muted ink was darkened; the type was not enlarged.** One token in each scheme.
  The three inks are still three, closer together than they were.
- **A field's edge has its own token.** `--axis` is a chart's axis line and is meant to
  sit behind the data; it is as faint as it was. `--edge` is what a control is outlined
  with, and has to be seen.
- **Error text has its own ink**, apart from the `llm-error` red, which the charts keep.
- **24 px is the floor for a target** — WCAG 2.2's; 2.1 has none at AA. 44 px would
  re-space every screen and is left.
- **Where focus goes when its control leaves the page**: to the tab of the screen that
  opened; to the heading of the wizard step, which only a script can focus; back to the
  button that opened whatever closed.
- **An arrow at an end stays in the tab order** and says it is unavailable, rather than
  focus moving to its neighbour, which does the opposite thing.
- **Only the count is the status** on the Calls card. The instruction after it would be
  read out again at every change of filter.
- **A table is a region only while it overflows**, so a dashboard of tables that fit has
  no extra stops and no extra landmarks.
- **NULL tool data** reads "— No tool calls were reported for this call.", after S-173's
  sentence for per-turn latency.

**Not done** (rows 21 – 32 of the table, each with its reason):
- **A source still has two names**: "File import" in Settings and the wizard, `file` in
  the filter, the Source column and the notes. Both are specified and both are tested.
- ~~**`ui/src/patterns/Elsewhere.tsx`**: "Spend cap" has no unit, and four messages there
  are announced by nothing.~~ Done when this step was merged, S-155 having landed (row 22).
- **All orgs and Compare say nothing when a window is chosen**: the page dims, and there
  is no line to make a status of.
- **Recharts' tooltip** cannot be moved onto or dismissed with Escape; the numbers are
  in each table.
- **A downloaded PDF is untagged**, with no title and no language, and the dashboard's is
  a picture of each chart. jsPDF does not write tags; that is a dependency and another
  kind of export. Until then the screen is the version that can be read.
- **Smaller things**, left as they are: controls under 44 px; a row that reads as text
  until it is focused; `h1` to `h3` in the wizard; a long pattern name cut in the list;
  lower-case heads on the table twins and two sets of names for the pipeline's stages;
  dollars, counts and milliseconds not grouped by thousands; a twin scrolled sideways
  losing its first column.
- **Not checked at all**: no screen reader was run — names, roles and states were read
  off the page, not listened to; Chromium only, so the scrolling-table fix has not been
  seen in the browser it is for; no forced-colours mode.

---

## WS-G — What the research justifies

### S-169 — Settings says which sources are unproven ☑
**Depends on:** S-120, S-121, S-123, S-125, whose authors each left this open. **Change:**
one flag on `Kind`, `proven`, sent by `GET /api/sources`; the Settings page says "Unproven:
this connector has never been run against the live service" when such a source is picked,
before a key is typed, and on the card of every org already on one. ElevenLabs Agents and
LiveKit Cloud get display labels, and LiveKit's two fields names. **Must not:** stop
anybody using one; change what is read or stored.

**Verified:** `an_unproven_connector_is_one_this_build_has` in
`engine/tests/positioning.rs` now holds the flag to the `UNPROVEN` list both ways, so the
prose and the screen cannot disagree; two tests in `ui/src/Settings.test.tsx`.
**Not done:** the CLI does not say it on `sync`; the Dashboard does not say it.

### S-170 — A read-only MCP server `[Rust]` ☑
**Depends on:** S-104. Tools over the normalised store: list calls, stats, pattern counts.
No tool writes, none returns a key, none calls a model.

**Files (as built):** `engine/src/mcp.rs` (new), `engine/tests/mcp.rs` (new, 16),
`engine/src/db.rs` (`Db::open_read_only`; the migration list became one function so the
two opens cannot disagree about what is latest), `engine/src/queries.rs` (one constant
made public), `engine/src/cli.rs`, `engine/src/lib.rs`, `README.md`. **No dependency**:
the server is written against `serde_json`, which was already here. **No migration.**

**What it is:** `graphify mcp` answers an MCP client on standard input and output, one
JSON-RPC 2.0 message per line. Methods: `initialize`, `ping`, `tools/list`, `tools/call`;
it declares the `tools` capability and nothing else. Four tools, each a reader that
already existed:

| Tool | Reads through | Says |
|---|---|---|
| `list_orgs` | `Db::list_orgs`, `count_calls`, `newest_call_created_at` | id, name, provider, calls stored, newest call, retention |
| `list_calls` | `queries::calls` | the API's call rows (no transcript); newest 200 unless `last` |
| `stats` | `queries::stats` | the API's statistics object, unchanged |
| `pattern_counts` | `queries::pattern_counts`, `Db::list_patterns` | an org's patterns and how many calls of the selection each matched |

`list_orgs` is not in the Change line; it is there because every other tool takes an org
id and nothing else would say what the ids are. Arguments are the HTTP API's filter keys
and are read by `Filters::from_query` itself, so a filter means one thing in a chart and
in a tool call and a bad one is refused in the same words. A refusal is a tool result
with `isError`, where the model that asked can read it; only a tool that does not exist
is a protocol error.

**The revision, and how it was checked.** It implements **2025-11-25** and answers a
client that asks for **2025-06-18** in that revision; any other request is answered with
2025-11-25, which is the protocol's negotiation rule. The specification's own site could
**not** be opened from the build machine (its host is refused by the egress proxy, and
the specification's repository is not one this session can read). What was read instead
is the official TypeScript SDK as published on the npm registry,
`@modelcontextprotocol/sdk` 1.32.3 (modified 2026-12-17): its `types.js` names
`LATEST_PROTOCOL_VERSION = '2025-11-25'` and the older revisions it still accepts; its
`spec.types.d.ts` is generated from the specification's `schema.ts` and gave the shapes
of `InitializeResult`, `Tool`, `ToolAnnotations` and `CallToolResult`, the rule that a
tool's own failure is `isError` and not a protocol error, and the five JSON-RPC codes;
its `shared/stdio.js` gave the framing (one message per line, split on `\n`). So: checked
against the reference implementation's copy of the schema, not against the prose of the
specification. Two things taken from memory of that prose and not re-read: that a server
writes nothing but messages to standard output, and that batches left the protocol in
2025-06-18 (an array is refused with `-32600`).

**Must not, and what holds each:**
- **Write.** Every tool call opens the file with `Db::open_read_only`:
  `SQLITE_OPEN_READ_ONLY`, no file created, no migration run. SQLite refuses the write,
  not a convention — `the_handle_a_tool_is_given_cannot_write` tries five. Beside it a
  text guard in the style of `the_doctor_never_has_a_key_in_its_hands`
  (`no_tool_handler_can_reach_a_key_a_request_or_a_write`): `mcp.rs` may open the
  database only that way, may call only five named readers on it, may use only
  `db::Db`, `queries` and `sources::provider_of` of the engine, and names no key store,
  no source, no client, no runtime, no process. And a byte comparison of the database's
  directory across a whole session with the real binary.
- **Return a key.** A key in the store *and* in the environment, a session over every
  tool, and no four-character window of it in either stream.
- **Call a model or a provider.** Nothing in the file could: no source is opened and
  the brain is never started. A session with every proxy variable pointed at a mock
  that accepts everything receives no request. No tool costs anything, so none shows a
  cost — the rule about a shown cost is kept by having nothing to show one for.
- **NULL as 0; units added.** The results are the structs the API serialises, so both
  rules arrive already kept; `a_missing_value_is_null_and_never_zero` and
  `amounts_in_different_units_are_never_added` hold them on this surface (dollars in
  `totals`, every other unit in `cost_other`, and no figure that is two of them summed).
- **The password.** Not asked for, because nothing listens: standard input and output
  are the only transport, and whoever can start the process can read the file, exactly
  as with `graphify export`. An HTTP transport would have to sit behind `auth::Auth`
  like every `/api` route; none is built.

**Breaks:** each on the working tree, restored from a copy, `cargo test --test mcp`.

| # | break | went red |
|---|---|---|
| 1 | tools open with `Db::open` | the text guard, `it_does_not_create_a_database_to_read`, `it_does_not_migrate` |
| 2 | a handler calls `db.create_org` (read-only open kept) | the text guard only — the write itself was refused by SQLite, which is the point |
| 3 | 1 and 2 together | those three and `a_session_changes_no_file` |
| 4 | `open_read_only` opens read-write | `the_handle_a_tool_is_given_cannot_write` |
| 5 | `open_read_only` skips the schema check | `it_does_not_migrate` |
| 6 | `list_orgs` returns the stored key's last four | `no_part_of_a_key_is_in_any_answer`, the text guard |
| 7 | `pattern_counts` keeps the reader's default page | `pattern_counts_count_every_call_of_the_selection` |
| 8 | an unknown org is not refused | `a_bad_argument_is_refused_by_name`, `a_session_changes_no_file` |
| 9 | an unknown argument is skipped | `a_bad_argument_is_refused_by_name` |
| 10 | a notification is answered | four, `a_notification_is_never_answered…` among them |
| 11 | an unknown revision is echoed back | `it_answers_initialize_with_a_revision_it_speaks` |
| 12 | a log line on standard output | `standard_output_is_one_message_per_line_and_nothing_else` and two more |

**Verified:** `cargo test -q` 665 passed over 43 suites; clippy clean. By hand: a
scratch database filled by `graphify demo`, then `initialize`, `tools/list` and every
tool driven over a pipe by a script, the answers read. And one real client: `claude`
2.1.358 with a scratch config directory, `claude mcp add graphify -- …/graphify mcp`,
`claude mcp list` → `Connected` (the scratch folder had to be marked trusted in that
scratch config before it would check).

**Learned:**
- **(a) Read-only is a property of the connection, not of the code.** The first draft of
  the guard was a list of words `mcp.rs` may not say. Break 2 is why that is the second
  guard and not the first: a handler that writes is refused by the file it was handed.
- **(b) A read-only open cannot migrate, so it has to say so.** `queries.rs` names
  today's columns; a file one migration behind would fail somewhere inside a query, as
  "no such column". `open_read_only` asks `pending_migrations` first and refuses in
  words, in both directions. `doctor` avoids the question by not using `queries`.
- **(c) `pattern_counts` pages before it counts.** `queries::pattern_counts` applies
  the list's default of 200 calls, because the dashboard's count sits beside a page. A
  tool has no page, so with no `last` it counts the whole selection and says which it
  did (`counted_over`). The reader is unchanged.
- **(d) The database is opened per call, not per session.** A client starts the server
  when it starts, which may be before `graphify demo` has made a file, and keeps it for
  days, across a migration. A tool on a missing file says so and creates nothing.
- **(e) An org that does not exist is refused.** `list_calls {org: 404}` otherwise
  answers an empty list, which a model reads as "no calls".

**Not done:**
- **Any transport but stdio**, and so any use of the password. Recorded above.
- **A call's transcript, timeline or recording URL** (`queries::call`), the comparison
  across orgs (`compare`), assistants, notices: the Change names three things.
- **Resources, prompts, `outputSchema`, pagination, progress, cancellation, logging.**
  `tools/list` is one page of four; a `stats` answer over a wide window is large (one
  bucket per hour or day) and is sent whole.
- **Revisions before 2025-06-18.** A client asking for one is offered 2025-11-25.
- **`doctor`-style key presence.** Whether a key is present is not a tool: this file
  stays out of the key store altogether.
- **A check against the specification's prose**, as above, and against any client but
  the one named.
### S-171 — Monitors ☐ (blocked on A-5)
A threshold on a chart or a pattern count, evaluated at sync; notification per A-5.
### S-172 — Matched calls as a regression set `[Rust]` ☑
**Depends on:** S-136. Export the calls a pattern matched as test cases (JSONL) for the
simulators the research found. A file; nothing is sent.

**Files (as built):** `engine/src/regression.rs` (new), `engine/tests/regression.rs` (new,
9 tests), `engine/src/cli.rs` (`export --pattern`), `engine/src/export.rs` (`tool` made
visible to the crate, nothing else), `engine/src/lib.rs`, `README.md`. No migration, no
new dependency, no route, no UI; `engine/tests/outbound.rs` unedited and green.

**As built.** `graphify export --org NAME --pattern PATTERN > cases.jsonl`. The pattern is
its name, or `#12` for the one with that id. Cases go to standard output, oldest first,
one per line; the report goes to standard error. A line is graphify's own shape,
`graphify.case/v1`, and names no simulator:

```json
{"schema":"graphify.case/v1","org":"demo",
 "pattern":{"id":1,"name":"Asked for a human","criterion":"…"},
 "call_id":"…","created_at":"…","keep_until":"…","matched_by":["rule"],
 "assistant_id":"…","assistant_version":"…",
 "turns":[{"role":"user","text":"…","at_s":7.2}],
 "tool_calls":[{"name":"…","failed":true,"arguments":"…","result":"…"}],
 "observed":{"ended_reason":"…","ended_group":"…","transferred":false,"duration_s":42.5}}
```

`turns` is the speech on the call's stored timeline (S-110) — `user`, `agent`, `system`,
with `at_s` where the source gave a time — or the transcript's turns for a row with no
timeline. `tool_calls` is spelled exactly as a call record spells it, by the same
function. `matched_by` is `rule`, `llm` or both. A NULL is a key the line does not have:
a call with no transcript has no `turns` (and the report counts it), no tool data is no
`tool_calls`, `[]` is "made none".

**The two rules the owner set, and what holds each.**
- *A set never leaves the org it was made in.* The pattern is looked up among the named
  org's patterns only, so another org's pattern is "no pattern" under its name and under
  its id. A match row is read only beside a call of that org, joined on `(org_id,
  call_id)`. Every line names its org and its pattern. And a case is not a call record,
  so `graphify import` refuses the file — a set cannot be read back in as another org's
  calls. What cannot be held: the file is a file, and a person can carry it anywhere.
- *A set never outlives retention silently.* A matched call older than the org's
  `keep_days` is not written whether or not the purge has run, and the report names it:
  `not exported: 2 matched calls (older than the 14 days this org keeps): id, id` (ten
  ids, then "and N more"). A match whose call is no longer stored is counted (`no longer
  stored`); one with no `created_at` is not exported and counted. Every line carries
  `keep_until` — `created_at` plus what the org keeps — so the file says, case by case,
  when each should be gone. The README says the copy on disk is the reader's to delete.

**Breaks:** eight, each on the working file, restored from a copy.

| # | break | went red |
|---|---|---|
| 1 | aged-out calls are written | `a_matched_call_past_retention_is_named_and_not_exported` |
| 2 | the calls query forgets the org | `a_set_holds_one_orgs_calls_and_only_its_own_patterns` |
| 3 | a match is joined on call id alone | the same — only after the test gained a second stray row; the first draft of the test did not catch it |
| 4 | a pattern is found in any org | the same |
| 5 | no turns is written as `[]` | `what_a_call_did_not_report_is_not_in_its_case` |
| 6 | gone matches are not counted | `a_match_whose_call_is_gone_is_counted` (+1) |
| 7 | `keep_until` ignores the org's window | `a_matched_call_is_a_case_and_an_unmatched_one_is_not` |
| 8 | the report is written among the cases | eight of the nine |

**Verified:** `cargo test -q` 658 passed, 0 failed; `cargo clippy --all-targets -- -D
warnings` clean. By hand on a `graphify demo` database with a pattern added: the command
wrote the matched calls and `import` refused the file. Brain and UI untouched by this step.

**Learned:**
- **There is no format to conform to.** The research found simulators that turn failures
  into test cases; it did not find a published, shared file format for one, and a vendor's
  shape would be a vendor's vocabulary outside a vendor's file. So the case is ours, small
  and flat, and a ten-line script maps it onto whatever a given simulator reads.
- **"Observed", not "expected".** A matched call is in the set because something about it
  was worth catching. Writing how it ended under `expected` would turn the failure into
  the assertion.
- **The import re-runs the rules.** A test that imported one more call to prove the
  export does not re-count found the import had already counted it. The proof is a rule
  edited after the last count: the export still writes the old matches.
- **A purge takes the evidence with it.** `pattern_matches` is a child of `calls`, so a
  call purged this morning leaves no match to report. "Aged out" can only name what is
  past retention and not yet purged; what a purge already removed was said by that sync.

**Choices made for the owner:**
- **A flag on `export`, not a new command or a route.** S-136 said "no filter … that is
  S-172"; this is that filter. No download button: a browser download has no standard
  error, and the aged-out report is the half that must not be lost.
- **Our own schema** (above), with `keep_until` on every line.
- **`matched_by` includes a model's matches.** A hybrid pattern's confirmed calls are the
  better test cases; nothing is called to export them.
- **Tool arguments and result excerpts are included**, as stored (the 500-character
  excerpt): a simulator that mocks a tool needs what it answered.
- **Not in a case:** cost, summary, the provider's analysis, the recording URL, latency.
  A caller's words are in it by necessity — the file holds what the transcript holds.

**Not done:**
- **No re-count before export**: the set is the matches as last applied. `graphify apply`
  first, for a free pattern edited since.
- **No adapter for any named simulator**, no `--since`, no sampling, no cap on the size.
- **Calls the pattern did *not* match are not exported** as negative cases.
### S-173 — Per-turn latency waterfall ☑
**Depends on:** S-110, S-142. For sources that report component latency per turn.

**Files (as built):** `engine/src/latency.rs` (new: `Turn`, `Reader`, `turns`),
`engine/src/extract.rs` (`per_turn`), `engine/src/sources/mod.rs` (`Kind.per_turn`),
`engine/src/sources/{vapi,file}.rs` (one line each), `engine/src/queries.rs`
(`CallDetail.turn_latency`), `engine/src/lib.rs`, `engine/tests/latency.rs` (new, 7
tests); `ui/src/waterfall.ts` (new), `ui/src/TurnWaterfall.tsx` (new),
`ui/src/waterfall.test.tsx` (new, 13 tests), `ui/src/CallDrawer.tsx`, `ui/src/CallTable.tsx`,
`ui/src/App.tsx` and `ui/src/patterns/Patterns.tsx` (the declared sources reach the
drawer), `ui/src/api.ts`, `ui/src/charts/Pack.tsx` (`LATENCY` exported), `ui/src/index.css`.
**No migration** (0009 is unused), no new dependency, no new route.

**As built.**
- **The engine normalises, per call, at read time.** `GET /api/calls/{id}` gains
  `turn_latency`: one `{turn_ms, transcriber_ms, endpointing_ms, model_ms, voice_ms}` per
  turn the source listed, all five keys always there, `null` where the source said
  nothing. `null` for the whole field is "no per-turn latency was reported for this
  call"; `[]` is a list that arrived empty. It is read from `turn_latencies_ms` (S-139)
  when the call's source declares that column — totals only — or from `turn_latencies`
  through the provider's own reader when the source declares that one. A part is passed
  on only if the source also declares that part's column. Nothing is added up and nothing
  is split: a total is the source's total or `null`.
- **`turn_latencies` has its first reader, and it is in the provider's file.** The column
  holds one provider's objects in its spelling; `extract::per_turn` reads them and
  `Kind.per_turn` is how `latency.rs` reaches it without learning the shape.
- **The drawer draws it** as "Latency per turn", under the facts: one row per turn on one
  axis from zero, the reported parts end to end in pipeline order in the dashboard
  latency chart's colours, the turn's own total at the tip, and — where there are parts
  and a total larger than them — a grey "rest of the turn". A source that reports only
  totals gets one plain bar per turn and the sentence saying which four parts it does not
  report. Hover or focus on a row opens the numbers under the plot; "Show table" is the
  same numbers as text.
- **What is not drawn.** A part a turn did not carry: no segment, "—" in the table. A turn
  with no total: bars from its parts, "—" at the tip. A call with no per-turn data: "— No
  per-turn latency was reported for this call." A source that declares neither per-turn
  column: "Not reported by this source … That is not a zero". A part reported as 0 has no
  width and is still said as "0 ms" where a number can be.
- **Turns are named from the timeline only when the counts agree.** A list of *n*
  latencies is matched, by position, to the *n* agent lines that answer the caller, or
  else to all *n* agent lines; with neither count equal to *n* nothing is matched. When
  it is, the drawer says it was done by position and that the source did not say so.

**Breaks:** thirteen, each restored.

| # | break | went red |
|---|---|---|
| 1 | an undeclared part is passed on | `nothing_a_source_does_not_declare_is_served` |
| 2 | a key a turn lacks is 0 | `a_key_a_turn_does_not_carry_is_null_on_that_turn` |
| 3 | the list is read whatever the source declares | `nothing_a_source_does_not_declare_is_served` |
| 4 | the provider's column is read whatever the source declares | the same |
| 5 | no per-turn data is `[]` | `a_call_with_no_per_turn_latency_is_null_and_an_empty_list_is_empty` (+1) |
| 6 | a list entry that is not a number is skipped | `a_list_that_is_not_numbers_is_not_read` |
| 7 | a missing total becomes 0 in the reader | `a_key_a_turn_does_not_carry_is_null_on_that_turn` |
| 8 | (UI) a part not reported is a segment of 0 | `a part a turn did not report is not a segment…` (+1) |
| 9 | (UI) a missing total is the parts added up | `a total is never the parts added up…` (+2) |
| 10 | (UI) a missing total is drawn as 0 | `a turn with nothing reported has no bar and a dash, not a zero` |
| 11 | (UI) no data always reads "not reported by this source" | `no per-turn data: the declaration decides which sentence…` |
| 12 | (UI) the declaration is ignored | the same (+1) |
| 13 | (UI) turns are matched whatever the counts | `turns are matched to agent lines only when the counts agree exactly` |

**Verified:** `cargo test -q` 665 passed, 0 failed; clippy clean; `pnpm build` clean,
`pnpm test` 149 passed over 14 files; `uv run pytest -q` 315 passed. **In a browser**
(Chromium through Playwright, light and dark, 1280 px and 390 px) against `graphify serve`
on a scratch database: `graphify demo`, a four-call import carrying `turn_latencies_ms`,
and one pulled-shaped call written into the scratch file by hand with per-turn parts —
no provider was asked for anything. Six drawers per scheme opened, hovered, focused and
tabled; no console error, no failed request, no 4xx.

**Learned:**
- **The first clippy run was the one that failed.** `Option<fn(&str) -> Option<Vec<…>>>`
  on `Kind` is "a very complex type" to it; the reader got a name (`latency::Reader`).
  The tests had passed for an hour by then, which is why the verify line is two commands.
- **A provider's zero is not our zero.** The fixture's second turn says model, voice and
  endpointing took 0 ms. Those are passed on as 0 — the provider wrote them — and drawn
  as nothing, since nothing is what 0 ms is wide. The NULL rule is about what *we* write
  when nobody said anything.
- **The parts do not add up to the turn, so the difference has to be something.** 5,987
  ms of parts in a 6,030 ms turn; 2,313 in 3,077. Stretching the parts to fill the bar
  would misstate each one, and ending the bar at their sum would misstate the turn. The
  remainder is drawn in the neutral grey, named, and is never a fifth part.
- **A tooltip that opens under its own row hides the rows it is being compared with.**
  Seen in the first screenshot; it opens under the whole plot now.
- **The driver clicked a stale row once.** A one-call filter leaves one row on screen
  while the next one-call filter loads, so "one row is showing" was true of the wrong
  call. The page already dims a stale table; the script now waits for that to clear.
- **"Not reported by this source" cannot be seen with today's two providers**: `vapi`
  declares one per-turn column and `file` the other. The sentence is held by a unit test
  on a made-up telephony source, the way S-108's acceptance was.

**Choices made for the owner:**
- **Totals-only sources get a waterfall too.** The step says "for sources that report
  component latency per turn"; a `file` org reports a per-turn list with no parts
  (S-139), and the owner's rule names that list. It is drawn as what it is — one bar per
  turn — with the reason there is nothing inside it.
- **In the call drawer, not on the dashboard.** A waterfall is one call's turns; the
  dashboard's latency chart already carries the averages.
- **Normalised at read time; nothing stored, no migration.** A pulled call synced before
  this step already has its per-turn objects and is drawn without a re-sync. The export
  is unchanged: a pulled call still exports no per-turn list (S-139's choice stands).
- **Parts in pipeline order** — transcriber, endpointing, model, voice — the order and
  colours the dashboard chart uses; a test holds the two lists together.
- **The transcript match is by count and is said to be**, rather than left out or
  guessed (above).

**Not done:**
- **Imports still cannot carry parts**: record v1 has no key for them, so only a pulled
  call has segments. A key for per-turn parts is a format change and its own step.
- **No waterfall across calls**, no percentile overlay, no per-turn time axis: a
  transcript has no times for most sources, and where it has, the latency list does not
  say which line a turn is.
- **The drawer's two lists (tool calls, transcript) are still two lists** (S-110, Not done).
- **No PDF of the waterfall.**
