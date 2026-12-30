# graphify

Open-source, self-hosted call analytics for voice agents. Point it at your calls
and get charts for how calls ended, which tool calls failed, where transfers
broke, and how latency and cost move over time.

Then describe what you care about in plain English — "calls where the caller
asked for a human", "calls where someone tried to book but couldn't" — and
graphify learns a rule from your calls once, then counts it every day for free.

Status: pre-alpha. Spec and step register in `docs/spec.md`.

## Where calls come from

These sources are built today, and they fill the same dashboard:

| Source | How | Needs |
|---|---|---|
| **Vapi** | `graphify sync --org NAME` pulls your calls over Vapi's API, with GET requests only | a Vapi API key |
| **Bland** | `graphify sync --org NAME` pulls your calls over Bland's API, with GET requests only. **This connector has never been run against the live service** — see below | a Bland API key |
| **A file of calls** | `graphify import --org NAME --file PATH` reads call records you already have | nothing: no key, no network |
| **ElevenLabs Agents** | `graphify sync --org NAME` pulls your conversations over ElevenLabs' API, with GET requests only. **This connector has never been run against the live service**: it was written from the vendor's published SDK, not from a real account | an ElevenLabs API key |
| **Twilio Voice** (the telephony leg) | `graphify sync --org NAME` pulls the account's call records over Twilio's API, with GET requests only: when a call was, how long, how it ended and what the connection was charged — no transcript, tool calls, latency or model cost. **This connector has never been run against the live service**: it was written from Twilio's published API description and is tested on synthetic fixtures | a Twilio account SID and auth token |
| **LiveKit Cloud** | `graphify sync --org NAME` pulls a project's sessions and their transcripts over LiveKit Cloud's API, with GET requests only. **This connector has never been run against the live service**: it was written from the vendor's published command-line client, not from a real account | a LiveKit Cloud session token and the project's id |

About the ElevenLabs connector, plainly: it has never been run against the live service.
Nobody has read a real account with it. It was written from the types in the vendor's own
SDK and is tested against a hand-written, synthetic fixture, so the first sync of a real
account is also its first real test — check what it shows against ElevenLabs' own
dashboard before relying on it. To try it, add an org on the Settings page with the
source ElevenLabs Agents and its key, then `graphify sync --org NAME`.
A cost is stored in dollars when ElevenLabs reports a fiat amount and in ElevenLabs
credits otherwise, never converted; no recording is fetched or linked; latency, the parts
of a cost and token counts are not reported. What it stores, what it leaves out and why
are in `docs/spec.md` under S-120.

About the LiveKit Cloud connector, plainly: it has never been run against the live service.
Nobody has read a real project with it. It was written from the source of LiveKit's own
published command-line client and is tested against hand-written, synthetic responses,
so the first sync of a real project is also its first real test, and it may fail — check
what it shows against LiveKit's own dashboard before relying on it. To try it, add an org
on the Settings page with the source LiveKit Cloud and fill its two
fields: the session token and the project ID.
The token is the `session_token` LiveKit's CLI stores after `lk cloud auth`. LiveKit
says such a sign-in lasts 30 days, graphify cannot renew it, and reading transcripts
needs a project admin. A first sync reads the last 24 hours, which is what LiveKit lists
when it is given no range; `--since DATE` reaches further back. It stores what a session
and its transcript carry — when a call started and ended, what was said, which tools
were called and how long each reply took — and nothing else: no cost, no ended reason,
no recording. What it stores, what it leaves out and why are in `docs/spec.md` under
S-125.

Whatever the source, every chart reads the same normalised columns, and a value
the source did not report shows as "—", never as 0.

The Bland connector, like the ElevenLabs one, has never been run against the live service: it has only ever answered a mock. It
was written from Bland's own published API reference and SDKs, its test data is
hand-written from that reference and labelled as such, and nobody has run it
with a real Bland key. The first sync of a real account is therefore its first
test: what it does not recognise it stores as "—" rather than guessing, and a
call that comes back with no id or no date stops the sync with an error.

What the Bland connector does not do yet, beyond that it has never been run against the live service. It reports no tool calls, latency or
token counts: the two requests it makes for a call return none, and the other
endpoints Bland documents for tool activity are not read. It asks one host,
`api.bland.ai`, which Bland's reference gives for most accounts, and cannot be
pointed at another: the reference gives accounts on its EU, Canada and Asia
dashboards hosts of their own, and such an account has probably no way in yet.
And one thing worth doing before a first sync: Bland's reference describes
restricted keys, and by that description a key holding only `calls:read` covers
everything this connector asks for and cannot place a call. That has not been
tried here either.

**Planned, not built.** None of the following exists in this repository yet; each
is a step in `docs/spec.md` under "Expansion", and until it ships a file import is
the way in for calls from any other platform:

- a pull connector for Retell — not built, and blocked on a decision the owner has
  not made (amendment A-3 in the spec);
- a webhook receiver, browser upload of a file, and charts that compare
  sources — not built.
- release downloads and a published container image — not built: the release
  workflow (`.github/workflows/release.yml`) is written and has never run, and
  nothing has been tagged or published. Today graphify is built from source or
  with `docker compose`.

Writing a connector for a platform yourself: `docs/connectors.md` has the
checklist, a template and the conformance kit a connector has to pass.

## Run it from source

The dashboard is compiled into the engine binary, so it is built first:

    cd ui && pnpm i && pnpm build
    cd ../engine && cargo run --release -- serve

That serves the dashboard on `http://127.0.0.1:3737` and opens it. Add an org and
its Vapi key on the Settings page, then `graphify sync --org NAME`; or skip the
key and import a file, below. Charts, sync, import and rules need nothing else.
Creating a pattern from plain English also needs the Python brain
(`cd brain && uv sync && uv run baml-cli generate`, with `graphify-brain` on your
`PATH` or named by `GRAPHIFY_BRAIN`) and a model key, and always shows a cost and
waits for a go before it calls a model.

The dashboard answers only requests that are addressed to it and, when they change
anything, that come from it:

- **Addressed to it.** The `Host` must be `localhost`, `127.0.0.1` (or anything else in
  127.0.0.0/8), `[::1]`, or the address in `GRAPHIFY_BIND`. Anything else is answered
  403, naming the host — that is what a web page that has re-pointed its own name at
  your machine sends. To reach the dashboard under another name (a reverse proxy's, a
  machine's on your network), list the names in `GRAPHIFY_ALLOWED_HOSTS`, separated by
  commas: `GRAPHIFY_ALLOWED_HOSTS=calls.example.com,192.168.1.20`. No scheme, no port,
  no wildcard; the list is empty unless you set it, and one that cannot be read stops
  `serve` from starting. A proxy in front must pass on the `Host` it was asked for.
- **From it.** A POST or PUT must be sent as `Content-Type: application/json`, and if a
  browser sent it, from the dashboard's own pages (`Origin` and `Sec-Fetch-Site` are
  checked when present). A form on another site therefore cannot approve a job or
  change a setting. A script of your own needs `-H 'Content-Type: application/json'`
  on every request that is not a GET, body or no body.

On an address other machines can reach, `graphify serve` does not start without a
`GRAPHIFY_PASSWORD`; it says why and ends. On this machine alone (the default) it needs
none. The container image listens on every interface, so `docker run` needs one too.

Everything graphify knows is in one file, `data/graphify.db` (or wherever
`GRAPHIFY_DB` says). graphify makes that file readable and writable by your account
alone (mode 0600), like the key file beside it. A database made by an earlier version
is 0644 — readable by the machine's other accounts — and is left as it is:
`chmod 600 data/graphify.db` closes it.

## See it with no key

    graphify demo
    graphify serve

`graphify demo` fills an org called `demo` with 240 **synthetic** calls: made up by
graphify, about no real call and no real person, every id starting `synthetic-`.
It makes no network request and calls no model. Some values are left out on
purpose — one of the two made-up assistants reports no cost, latency or tool
calls — so you can see how a value nobody reported reads: "—", never 0. The calls
age out under the same 14-day retention as real ones; run it again to refresh
them. It refuses to write into a `demo` org that holds calls it did not make.

## Import a file of calls

No Vapi key, or calls from somewhere else? Any calls will do. Write one JSON object per call — a JSON array or
JSON Lines — and import the file:

    graphify import --org my-agent --create --file calls.jsonl

```json
{"id": "c-1", "created_at": "2026-12-27T10:00:00Z", "duration_s": 92.5,
 "ended_reason": "caller_hung_up", "ended_group": "customer", "cost": 0.42,
 "turns": [{"role": "agent", "text": "How can I help?"},
           {"role": "user", "text": "I need to speak to a person."}],
 "tool_calls": [{"name": "lookupBooking", "failed": false}]}
```

Only `id` and `created_at` are required. Anything you leave out shows as "—",
never as 0. A key the format does not know is an error, not something dropped;
one bad record and nothing is written. The import makes no network request and
calls no model, re-runs your rules for free, and applies the same 14-day
retention a sync does — it tells you how many calls that removed. A call dated
more than five minutes in the future is refused, and the file with it: retention
could never reach it. So is a `created_at` that cannot be read back as a date — a
leap second (`23:59:60`), or a year outside 0000–9999 once it is written in UTC.
A call stored with such a date by an earlier build is removed by the next sync or
import, which says how many: `purged 3 (2 of them had a date the database cannot
read)`. The full key
list is in `docs/spec.md` under S-102.

`cost` is in US dollars unless the record says otherwise with `cost_currency` — an
ISO 4217 code in capitals (`"EUR"`) or `"credits"`. An amount is shown in the unit
it came in and is never converted; costs in different units are never added together.

A spreadsheet export works too, once you have said which column is which:

    graphify import --org my-agent --create --csv calls.csv --map map.json

```json
{"Call ID": "id",
 "Started": {"key": "created_at", "transform": "epoch_ms"},
 "Price":   {"key": "cost", "transform": "cents"},
 "Handed off": {"key": "transferred", "transform": "bool"}}
```

The map sends a column to a record key, with an optional transform from a fixed
list: `epoch_s`, `epoch_ms`, `rfc2822`, `cents`, `bool`. graphify does not guess:
a column the map does not name is listed and not stored, an empty cell is "—",
and a cell that does not read as what its key holds stops the import with the
record and the column named. Details in `docs/spec.md` under S-130.

Either kind of file can also be sent from the browser: on the Settings page, add
an org with the source "File import", and its card takes a file of call records,
or a CSV and its map — up to 8 MiB and 100,000 call records, one file at a time
(a second file sent while the first is being read is told to come back). It is
the same import: the same checks, one
bad record and nothing is written, the same retention, and the same report on
screen that the command prints. "Check" reads the whole file and writes nothing.
The file is read by the engine on your machine and stored nowhere but its
database. A bigger file goes through `graphify import`, which has no such limits;
a CSV has at most 1,000 columns either way.

And the same file comes back out, for a backup, another machine, or another tool:

    graphify export --org my-agent > calls.jsonl

One call per line, in the format the import reads; what is "—" in the dashboard
is simply not in the line. Per-turn latencies a file brought in go back out as
they came. The few things the format cannot carry are counted on
standard error rather than approximated, and calls past the org's retention are
not exported. A file on your disk is yours to keep or delete: graphify's 14-day
retention does not follow it.

The calls a pattern matched come out the same way, as test cases for a voice-agent
simulator — what the caller said, in order, and what the agent did:

    graphify export --org my-agent --pattern "Asked for a human" > cases.jsonl

One case per line (`graphify.case/v1`), each naming its org, its pattern and the
date its call ages out (`keep_until`). It is a file and nothing is sent anywhere.
Matched calls already past the org's retention are left out and named on standard
error. A case is not a call record, so `graphify import` will not read the file
into another org; like any export, the copy on your disk is yours to delete.

Running a voice framework yourself, with no platform call log to pull from?
`docs/emit/` has one small file per framework to paste into your app, so each call
is written as a line `graphify import` reads. They were checked against the
frameworks' published packages, not on a live call.

## When a chart is empty

    graphify doctor

prints, for every org: its provider, whether a key for it is present, how many
calls are stored and when the last ones arrived, and two separate lists of the
columns whose charts read "—": what its source declares it never reports, and
what the source can report but no stored call has. It only reads: it makes no
request to any provider (so it says a key is *present*, not that it works),
changes nothing in the database, and never prints a key or any part of one.

## From an MCP client

    graphify mcp

answers a Model Context Protocol client on standard input and output, so an
assistant that speaks MCP can read the calls graphify has stored. Four tools, and
every one only reads:

| Tool | Answers |
|---|---|
| `list_orgs` | the orgs, which source each is on, how many calls each holds |
| `list_calls` | calls, newest first — the newest 200 unless `last` says otherwise; no transcript |
| `stats` | what the dashboard charts: totals, a time series, how calls ended, failures by tool, a row per assistant |
| `pattern_counts` | an org's saved patterns and how many calls each matched, as last counted |

The last three take the dashboard's filters (`org`, `provider`, `assistant_id`,
`since`, `until`, `window`, `last`, `ended_group`, `call_id`, `tool_failed`,
`transferred`, `pattern`), and a filter it does not know is refused rather than
ignored. So is one it cannot mean: `last` is at most 100,000, a `window` at most a
century (`36525d`), and `since` and `until` are instants with a year from 0000 to
9999. A message is one line of at most 1 MiB. Whatever a line holds, the server
answers it — a refusal, if that is what it is — and reads the next.

A client starts the server itself; it is not something you leave running. Most
take a command, its arguments and an environment, written in their settings
something like this, with both paths absolute:

    {
      "mcpServers": {
        "graphify": {
          "command": "/path/to/graphify",
          "args": ["mcp"],
          "env": { "GRAPHIFY_DB": "/path/to/data/graphify.db" }
        }
      }
    }

What it will not do, whatever it is asked: it opens the database read-only, so no
tool can change, import, sync or delete anything, and it does not create or
migrate a database either — if yours is behind this build, a tool says so and
`graphify serve` brings it up to date. It makes no request to any provider and
calls no model, so nothing it does costs anything. It never returns a key or any
part of one. A value the source did not report comes back as `null`, never 0, and
costs are summed in US dollars only: calls priced in another unit are listed
apart under `cost_other`, one entry per unit, never added in.

It listens on nothing. The transport is standard input and output only, so
whoever can start it can already read the database file; the dashboard's
password (`GRAPHIFY_PASSWORD`) is for the HTTP API and is not asked for here.

## Every morning

One command prints the two ways a machine can run the daily sync — a crontab
line and a launchd job — with every path already filled in:

    graphify schedule --print

Both run `graphify sync --org all` at 06:00: pull new calls, refresh assistants,
re-run every rule, then label what is new inside `GRAPHIFY_DAILY_CAP_USD`. Only
the last of the four costs anything, and it stops at the cap. `--org` and
`--at HH:MM` change what gets printed.

`graphify schedule --install` writes the one this machine uses — launchd on
macOS, cron on Linux — after showing it and asking. It writes nothing unless the
answer is yes. Output goes to `schedule.log` beside the database.

A scheduled job starts with none of the environment a shell hands you: no
working directory, and a `PATH` of `/usr/bin:/bin`. That is why every path in
both forms is absolute and why `graphify-brain` is looked up while the line is
printed rather than when it runs.

The one thing that cannot be filled in is `GRAPHIFY_SECRET`, because a key is
never printed. If you keep yours in the environment, put it into the scheduled
job's environment yourself — otherwise the run falls back to the `.secret` file
beside the database, which is a different key, and every stored Vapi key fails
to decrypt under it. `schedule` says so when it finds one set.

## In a container

One image holds the whole product: the dashboard compiled into the engine binary, the
Python brain beside it, and a cron for the daily sync. It needs a password, because
unlike a local run it is listening on a published port.

    GRAPHIFY_PASSWORD='something long' docker compose up --build

Then open `http://localhost:3737` and type the password. Put the line in a `.env` file
beside `docker-compose.yml` to stop typing it; git already ignores that file. Compose
refuses to start without a password rather than serving your calls to whoever asks.

The database and the key file live in a Docker volume mounted at `/data`, so they survive
`docker compose down`. `docker compose down -v` deletes them both.

**Keys are never in the image.** `docker history` prints every environment variable of
every layer, so anything baked in is readable by anyone who can pull it — and stays
readable after it is rotated. Add your Vapi and model keys through the settings page,
which encrypts them into the database, or pass them in the environment. Compose passes
`VAPI_API_KEY`, `ANTHROPIC_API_KEY` and `OPENAI_API_KEY` through only when your shell
has them set.

`GRAPHIFY_SECRET` is what those stored keys are encrypted under. Leave it unset and one
is generated into `/data/.secret` on first run: fine, until the volume is deleted, after
which a backup of the database alone decrypts to nothing. Set it to keep the key
somewhere the volume is not.

The sync runs at 06:00 in the container's timezone, which is UTC unless you pass `TZ`.
`GRAPHIFY_CRON` takes a crontab expression, or `off` for an image that only serves.

The port is published on `127.0.0.1` only. There is no TLS in the image, so the password
crosses the connection in clear: reaching this from another machine means a reverse proxy
with a certificate in front of it, not a wider `ports:` line. The proxy's public name
then has to be in `GRAPHIFY_ALLOWED_HOSTS` (above), which Compose passes through when
your shell has it set; `http://localhost:3737` needs nothing.
