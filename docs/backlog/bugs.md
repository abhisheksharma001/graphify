# Bug log

Format per entry: date · where seen · what was seen · how to reproduce · step that fixes it.

2026-09-06 · `ui/src/patterns/Wizard.tsx:544` · A parked labelling job whose price never
reached its log draws the spend button as `Read 25 calls · up to $0.00`, and the click
behind that button is the go. `money` renders NULL as `—` correctly and S-35 has three
tests saying so; the call site passes `estimate_usd ?? 0`, so the formatter never sees
the null. The button's `disabled` says nothing about whether a price is known. ·
Reproduce: answer `GET /api/jobs/{id}` with `status: "waiting"` and
`estimate_usd: null`. The engine reaches that state whenever `append_job_log` fails,
because `append` (`engine/src/jobs.rs:545`) discards the write error and `park` runs
regardless — the job is parked and waiting with no `ESTIMATE` line for `estimate()` to
find. · Fixed by S-36 (PR #37, 0d94d91).

2026-09-06 · `engine/src/jobs.rs:418` · The engine parks a labelling job on any line that
starts with `ESTIMATE `, without ever reading the number off it. The price is parsed much
later and somewhere else — `estimate()` reads it back out of the log when the browser asks
— so a line that begins right and ends wrong parks a job that no one can price. Four ways
in, and only the first needs anything to fail: a discarded `append_job_log` error (logged
above, fixed in the browser by S-36 and still open here); `ESTIMATE abc`, which does not
parse; `ESTIMATE nan` or `ESTIMATE inf`, which parse to non-finite floats that serde_json
writes as `null`; and `ESTIMATE -5`, which parses fine and puts a negative price on the go
button. · Reproduce: a brain that prints any of those four lines and then waits. Verified:
`"nan".parse::<f64>()` is `Ok(NaN)`, `json!({"estimate_usd": Some(f64::NAN)})` is
`{"estimate_usd":null}`, and `"-5".parse::<f64>()` is `Ok(-5.0)`. · Fixed by S-37
(PR #38, dcb266d), except the discarded write error, which is now checked at the quote and
still discarded in `drain` where a dropped stderr line is all it costs.

2026-09-06 · `engine/src/server.rs:670` · The engine refuses a fifth job with *"4 jobs are
already running or waiting for a go; finish or abandon one first"*, and there is no way to
abandon one. A parked labelling job holds its slot until `GO_WAIT` expires it, which is
thirty minutes (`engine/src/jobs.rs:66`), and the only inputs the wizard offers are the go
and the back of the browser. So the message names a remedy the product does not have, and
`ui/src/patterns/Wizard.tsx:558` tells the analyst the same thing more plainly: *"the
engine drops it within the half hour."* Four abandoned quotes — four closed tabs — and
labelling is refused for up to half an hour, having read nothing and spent nothing. ·
Reproduce: price a run in the wizard, close the tab without clicking the go, four times.
The fifth `POST /api/patterns/label` answers 429. · Fixed by S-38 (PR #39).

2026-09-06 · `engine/src/jobs.rs:615` · `finish` books a job's cost with `let _ =
db.add_spend(...)` and then writes the job's status regardless. Its own doc comment states
the invariant the ordering was written for — *"the spend is written before the status, so
a job that reads `done` is a job whose cost has already been counted against its org"* —
and the discarded error is what breaks it: a failed `add_spend` still reaches
`finish_job`, so the row says `done` and carries `cost_usd`, and the ledger never hears
about it. That one line is the only writer of the `spend` table, and `sync.rs:222` — `let
left = opts.cap_usd - db.spend_on(&now()[..10], org.id)?;` — is the only reader the daily
cap has. So a lost spend is not a lost figure on a report: every later run that day
computes its remaining budget from a ledger that is short, and the hard USD cap is
exceeded by exactly the money that was already spent, silently, with the row that spent it
reading `done`. The same `let _ =` covers `finish_job`, so a job whose close fails is left
`running` and keeps holding one of `MAX_LIVE` slots. · Reproduce: make the `spend` insert
fail — `CREATE TRIGGER t BEFORE INSERT ON spend BEGIN SELECT RAISE(ABORT, 'x'); END;` —
and run a labelling job through to `done`. The job row shows a cost; `spend_on` returns
0.0. · Second Must-never: *"Daily modes have a hard USD cap and stop when reached."* · Fixed by S-39 (PR #40).

2026-09-06 · `engine/src/jobs.rs:177` · `tell` takes a parked job's sender out of the map
and sends it the verdict, and its own comment states an invariant the code does not hold —
*"the removal and the send are the same decision"*. They are two. `self.lock().remove(&id)`
drops the guard at the end of that statement, so the send happens with the map unlocked.
`park` gives up on a timeout by taking the sender back and looking in the channel once more,
and that salvage runs under the same lock — so a click that has removed the sender but not
yet sent leaves `park` a map with nothing in it and a channel with nothing in it either.
`park` returns `None`, `supervise` writes `expired` and kills the child, and `go_job` has
already answered 200 `{"status": "running"}` (`engine/src/server.rs:891`). The analyst is
told the run started and it never does. Nothing is read and nothing is spent, so the money
is safe; what is lost is the answer to a question the product said yes to. · Reproduce: not
by hand — the window is the handful of instructions between `MutexGuard::drop` and
`SyncSender::send`. Under contention it is reachable: park a job, race a `go` against a
reader that takes the lock the instant it is free, and the reader can see the map without
the job while the channel is still empty. · Fixed by S-43 (PR #44, 45fec76).

2026-09-10 · `engine/src/cli.rs:181` · `Command::Schedule` destructures its `print` flag as
`print: _` and never reads it, so `--print` is not a flag — it is the absence of
`--install`. The help for it says *"Print both and write nothing. What happens anyway with
no flags."* `graphify schedule --print --install` is therefore byte-identical to `graphify
schedule --install` — measured under S-53, 1,478 bytes each and an empty `diff`. It does not
print and then install: the crontab line is never printed at all, and what happens instead is
the offer to write `~/Library/LaunchAgents/ai.graphify.daily.plist` and load it, or to replace
a line in the user's crontab, having been told in the same breath to write nothing. The confirm
prompt is still asked, so nothing lands without a `y`, which is what keeps this small; what
is wrong is that a flag documented as "write nothing" does not prevent a write, and the two
flags are silently resolved in favour of the destructive one. · Reproduce: `graphify
schedule --print --install` and answer `y`. · Fix shape: clap `conflicts_with`, so the pair
is refused at parse time and neither flag has to win. Found while auditing `schedule.rs`
for S-52; out of that step's scope because it is a `cli.rs` defect. · Fixed by S-53 (PR #54,
8849cd9): clap refuses the pair at parse time.

2026-09-17 · `engine/tests/jobs.rs:250` · Six tests in this file wait on a labelling job
reaching `waiting`, and the brain they wait on is a shell script given a six-second silence
budget by the deadline the test sets. `cargo test` runs the test binaries in parallel and
this one starts about a hundred servers and shells, so on a loaded machine the shell does
not get scheduled inside six seconds, the watchdog stops it, and the test times out thirty
seconds later on a job that reads `failed` — *"the brain said nothing for 6s and was
stopped"*. Nothing about the product is wrong when this happens: the run under test is one
the engine correctly gave up on. · Reproduce: `cargo test -q` in `engine/` on a busy
machine, repeatedly. Measured over eleven whole-suite runs while shipping S-66, on `main`
and on the step's branch alike: four of them failed this way, two to four tests each, never
the same set twice, and every one of those tests passed on its own
(`cargo test -q --test jobs`, 102 passed). CI has not hit it. · Not a load problem this
suite can be spared by trimming — the budget is the thing that is wrong, not the number of
tests. Fix shape: the silence budget these tests set is a product clock borrowed for a
test, and the test wants "the child did not answer" rather than "the child did not answer
within six seconds of wall clock on a machine doing something else". · Found while
verifying S-66, and out of its scope: it is in `tests/jobs.rs` and S-66 is the daily cap. ·
Fixed by S-67 (PR #68, a2d1ab1): `parked` reads the row instead of panicking on it, and a job
that ended without ever quoting is started again rather than reported. Measured at the engine
first: `Command::spawn` returns in under a millisecond and the child's first word arrives at
a median of 2.2-4.0s, p90 up to 6.0s, worst seen 6.8s, against the 6s budget.

2026-09-21 · `brain/src/graphify_brain/label.py:362` · `brain/baml_src/label.baml` instructs
the model *"Never quote a line that is not in the transcript you were given"* and nothing
holds it to it. `synth.py:476` checks that `evidence` is a `str` and stops there; `_attach`
writes whatever came back straight into `pattern_labels`. An invented quote then reaches
three readers that each treat it as what a person said: the row in `pattern_labels`, the
call drawer (`engine/src/queries.rs:342` selects `l.evidence` into `CallRow`), and — the
expensive one — `SynthesizeRule`, whose prompt tells it to *"work from the evidence, not
from the criterion"* and that the quotes are *"what people actually said"*. A sentence
nobody said can therefore shape a rule that runs unattended on every call forever. ·
Reproduce: answer a batch with a `Label` whose `evidence` appears nowhere in that call's
transcript. It is stored, served and synthesised from. No test covered it. · Found while
reading the labelling path to assess Jev (`docs/prd-jev.md`, §10), and independent of it. ·
Fixed by S-68 (PR #69, 11595fb): the check goes in `_attach`, the one place holding both
a quote and the transcript it claims to come from, and what is not there is replaced
rather than dropped — the judgement was paid for and is not what was in doubt.

2026-12-28 · `engine/tests/server.rs:1323` ·
`a_range_left_open_at_one_end_is_refused_by_the_backstop` fails for roughly the first nine
minutes after 00:00 UTC, every day. `ten_calls` stamps its rows 0–9 minutes ago and the
test asserts the refusal names exactly `18251` buckets (50 years of days plus one); when
the oldest row falls on the previous UTC day the span is one bucket longer and the message
says `18252`. The program is right both times. · Reproduce: run
`cargo test -q --test server` between 00:00 and 00:09 UTC — seen at 00:05 UTC on
2026-12-28 while verifying S-102, on a tree whose only server-side change was none. · Not
fixed. Fix shape: the test should compute the bucket count it expects from the rows it
wrote, or pin the rows inside one UTC day. Step: S-111. ·
Fixed by S-111: the expected width is read back from the stored rows, and a second test
puts rows on both sides of a UTC midnight on every run.

2026-12-28 · `engine/src/import.rs` (`record`, `created_at`) · An import accepts a
`created_at` in the future, and retention never reaches it: `purge_calls` removes rows
older than the cutoff and a call dated 2999 never is. S-102 made `created_at` required
precisely so that a file could not opt out of D-5 by leaving the date off; writing a
future date opts out just the same, and such a row also sorts first in every "newest"
query. · Reproduce: `graphify import --org o --create --file f.jsonl` with
`{"id":"x","created_at":"2999-01-01T00:00:00Z"}`; it is stored, and no later sync or
import purges it. · Found while building S-130, where a millisecond epoch read as seconds
would have produced exactly such dates by accident; S-130 refuses the wrong unit and does
not touch this. · Not fixed. It needs a rule for every source (refuse, or clamp, and how
much clock skew to allow), which is not a CSV's to decide. No step yet. ·
Fixed by S-138: refused, not clamped, for every source, in `sync::store` — a pull reports
how many it did not store and an import refuses the whole file — with a stated allowance
of five minutes (`sync::MAX_CLOCK_SKEW_S`). Rows stored before the fix are not swept.

2026-12-28 · `engine/tests/export.rs::an_export_imports_back_as_the_same_rows` is
suspected flaky · Seen failing 2 of 200 isolated runs while S-144 was built, on the
comparison of `tool_calls` in rowid order; 6 further isolated runs on the merged tree and
every full-suite run since were green. · Not reproduced on the base branch, so whether the
test or the export's ordering is at fault is not known. · Not fixed. No step yet. ·
Fixed by S-167: reproduced on the commit before the step (3 of 800 runs one at a time, 7
of 800 with four loops at once, every one at the `tool_calls` comparison with the same two
lists), and the test was at fault, not the export. Each fixture record read the
millisecond clock itself, and `unknown` was built before `full()` but imported after it;
when the clock ticked between them the export — oldest first, by `created_at, id` — wrote
`unknown` first and the copy's rowids began with the other call. With the two stamps
printed, 25 of 2,000 runs had the tick and exactly those 25 failed; forcing the tick
failed 300 of 300; one reading of the clock for all five records failed 0 of 800. Inside
each call the rows were the same and in the same order every time. The round trip now
dates its records from one reading of the clock, in the order they are stored, and keeps
the comparison it had — the whole table in rowid order; a second test stores a
later-dated call first on every run. After: 0 of 800 one at a time and 0 of 800 at once,
for each test.

## 2026-12-28 · Accessibility and consistency pass over the UI (S-168)

Many screens were built side by side in a day and had not been looked at together: All
orgs, Compare, the source filter and the Source column, the "not reported" notes, the
upload card, the wizard's source step, the two cards under a pattern, and "Latency per
turn" in the call drawer. This is what one pass over all of them found.

**How it was seen.** The built app, served by `graphify serve` from a scratch database —
`graphify demo`, a file org priced in EUR with `turn_latencies_ms`, one in `credits`, a
keyed org with twelve calls written in by hand, two patterns — and driven in Chromium
through Playwright: light and dark, at 1440, 1024 and 390 px, by keyboard alone and by
pointer, 29 screens in each of the six. The password gate on a second scratch server.
Contrast was measured in the page and worked out again from the stylesheet. The PDFs the
dashboard and a pattern download were saved, rendered and read with `pdfinfo`. The
standard is WCAG 2.1 AA; a number in brackets is the criterion. No provider was asked for
anything.

**Severity.** *High*: an A or AA failure on a path every reader takes, or a Must-never said
wrong. *Medium*: an A or AA failure on a narrower path, or one a reader can get round.
*Low*: the same thing said two ways, or advice beyond AA.

| # | What | Where | Severity | Fixed here, or left and why |
|---|---|---|---|---|
| 1 | Muted text under 4.5:1 — every field label, hint, table head, chart tick, inactive tab and "not reported": 3.50:1 on a card, 3.41 on the page and 3.22 on a wash in light; 4.12 on a wash in dark. More than forty distinct places in light. The PDFs print their labels, table heads and footer in the same grey, at 7.5pt and 8.5pt: 3.59:1 on white. (1.4.3) | `ui/src/index.css` `--ink-muted`; `ui/src/pdf/doc.ts` `MUTED` | High | **Fixed.** `#6b6964` in light (5.34 / 5.20 / 4.91; 4.78 at worst), `#a19f98` in dark (6.58 / 7.34 / 5.59). The PDF's is the light one: 5.48:1 on white. |
| 2 | Error text in a chart's series red — `.error`, the outage banner's heading, a short verdict: `#e34948`, 3.85:1 on a card in light and 3.45 at worst. Text wearing a mark's hue, and one the ended-group chart uses to mean something else. (1.4.3) | `ui/src/index.css` | High | **Fixed.** A text ink of its own, `--ink-error`: `#c22f2e` in light (5.47; 4.90 at worst), `#e66767` in dark (5.39; 4.58 at worst). |
| 3 | Placeholder text in the browser's grey, `#757575`: 4.49:1 in light, 3.78 in dark. (1.4.3) | `ui/src/index.css` | Medium | **Fixed.** `::placeholder` wears the muted ink. |
| 4 | The edge of every field and button: 1.75:1 on a card and 1.70 on the page in light, 1.48 / 1.65 in dark — and the edge is all that says where a field is. The drawer's Close was on the hairline: 1.24 / 1.34. (1.4.11) | `ui/src/index.css` | High | **Fixed.** A new token, `--edge`: `#898781` in light (3.50 / 3.41), `#767570` in dark (3.77 / 4.21), on inputs, selects, buttons, the three text areas and Close. The chart's axis line keeps `--axis`. |
| 5 | The one transition on the page — a stale card fading — ran for a reader who asked for no motion. | `ui/src/index.css` `.stale` | Medium | **Fixed.** Off under `prefers-reduced-motion: reduce`. |
| 6 | At 390 px every screen scrolled sideways: 467 px wide, because a header of six tabs did not wrap. Settings was 482 px: a file picker in a grid track of `1fr`, which is never narrower than what is in it. (1.4.10) | `ui/src/index.css` `.top`, `.key`, `.add-org`, `.import` | High | **Fixed.** The header wraps between tabs; the tracks are `minmax(0, 1fr)`; under 480 px the forms are one column. No page is wider than its window at 390, 1024 or 1440 px; only tables scroll, inside their cards. |
| 7 | Settings, "New org": the heading was the first cell of the form's grid, so every label sat beside the field after its own — at every width. | `ui/src/index.css` `.add-org` | Medium | **Fixed.** The heading is a line of its own. |
| 8 | Focus fell to `<body>` whenever the control that held it left the page: an org's row on All orgs; "New pattern"; the wizard's Next, Back and "Start another"; "← Patterns"; the new-org form's Cancel and Add; and a reorder arrow in the Charts menu that had just moved its row to an end, because a `disabled` button cannot keep the focus. (2.4.3) | `ui/src/App.tsx`, `patterns/Patterns.tsx`, `patterns/List.tsx`, `patterns/Wizard.tsx`, `Settings.tsx`, `Dashboard.tsx` | High | **Fixed.** Focus goes to the tab of the screen that opened, to the step's heading, to "New pattern", to "+ Add an org". The arrows are `aria-disabled` at the two ends: said as unavailable, still where the reader is, and moving nothing. |
| 9 | Wizard, step 1: putting focus in the count box or the call-ids box selected its radio button. Tabbing through the form changed which calls would be read — and threw away a quote already on the spend button. The two radio buttons had no name of their own; their labels pointed at the boxes. (3.2.1, 4.1.2) | `ui/src/patterns/Wizard.tsx` | High | **Fixed.** Each radio button has its label and each box its own name; a choice changes when it is clicked or its box is typed in, never on focus. |
| 10 | Two targets under 24 × 24 px: the Charts menu's arrows, 20 × 14, and a call row's button, 18 px tall. | `ui/src/index.css` | Medium | **Fixed.** 24 × 24 and 24 px. 2.1 has no AA criterion for this; 24 px is 2.2's. |
| 11 | The upload card: the size limit and the engine's refusal were tied to no field, the file field never said it was invalid, and a CSV sent with no column map marked nothing. (3.3.1, 1.3.1) | `ui/src/Settings.tsx` `ImportFile` | Medium | **Fixed.** The file field is described by the limit and by the refusal; `aria-invalid` goes on the field the refusal is about — the map, when it is the map — and the map says it is required. |
| 12 | Two orgs on one source drew two key fields with one `id`: the second org's label put focus in the first org's box. (4.1.1, 1.3.1) | `ui/src/Settings.tsx` `KeyField` | Medium | **Fixed.** `useId()`; and each key field is described by its own hint. |
| 13 | Pattern editor: "The cap below" over a field that is above it; "Daily cap" with no unit; "Not JSON yet" and the cap's error tied to no field. | `ui/src/patterns/Editor.tsx` | Low | **Fixed.** "above"; "Daily cap, in dollars"; `aria-invalid` and `aria-describedby` on both fields. |
| 14 | The call drawer said "This call made no tool calls." for a call whose tool data is NULL: a zero, in words, for a value nobody reported (Must never). | `ui/src/CallDrawer.tsx` | High | **Fixed.** NULL reads "— No tool calls were reported for this call."; a list that arrived empty still reads "This call made no tool calls." |
| 15 | A row of "Latency per turn" was announced as "total not reported" for one turn's gap. The spec keeps "not reported" for a column a source never fills (S-141, S-142). | `ui/src/TurnWaterfall.tsx` | Low | **Fixed.** "the source gave no total". |
| 16 | Names, roles and states. Every chart's toggle was "Show table" with no state — a dozen identical buttons down the dashboard. Every plot is a keyboard stop with `role="application"` and had no name. The drawer was a dialog with no name. There was no `main`, two navigations with no name, and the preset rows were unnamed groups. (4.1.2, 1.3.1, 2.4.6) | `ui/src/charts/frame.tsx` and the six chart files, `CallDrawer.tsx`, `App.tsx`, `patterns/List.tsx`, `FilterBar.tsx`, `Overview.tsx`, `Compare.tsx` | Medium | **Fixed.** "Show table: *chart*" with `aria-expanded`; each plot named by its card; the dialog labelled by its heading; one `main`; navigations "Screens" and "Patterns"; groups "Window" and "Last". |
| 17 | Messages that appear while focus stays where it was were announced by nothing: a connection test's verdict, "Saved.", the new-org note, the editor's refusal and "Matched N of M", the price on Ask, the wizard's busy line and its failure, the page's error line, the login refusal, the drawer's load error, the header's "loading…", and the count of calls a filter changes. (4.1.3) | `ui/src/Settings.tsx`, `patterns/Editor.tsx`, `Ask.tsx`, `patterns/Wizard.tsx`, `App.tsx`, `Login.tsx`, `CallDrawer.tsx`, `CallTable.tsx` | Medium | **Fixed.** `role="status"` for what was asked for and arrived, `role="alert"` for what went wrong. The header's line is always in the page and empty when nothing is in flight, so that its words are a change. |
| 18 | A table wider than its card scrolls inside the card, and the box that scrolls had nothing a keyboard could land on: in a browser that does not make such a box a tab stop the columns past the edge cannot be read without a pointer, and where the browser does, the stop had no name. "Cost" and "Tokens" overflow at 1440 px; at 390 px so do Calls, Orgs, "Side by side" and six table twins. (2.1.1, 4.1.2) | `ui/src/ScrollX.tsx` (new), and the six places a table is boxed | Medium | **Fixed.** A box that overflows is `tabindex="0"`, `role="region"` and named for its card; a table that fits is left alone. Seen working in Chromium only: Safari, the browser it is for, is not on the machine this was done on. |
| 19 | The Source column was on the left in the Calls table and on the right in All orgs, Compare and every table twin. The recording link kept the browser's focus ring where everything else wears the page's. | `ui/src/index.css`, `Overview.tsx`, `Compare.tsx`, `charts/OrgBars.tsx`, `charts/OrgEnded.tsx` | Low | **Fixed.** A name is on the left in every table; `a:focus-visible` is in the one ring rule. |
| 20 | The password gate: no `autocomplete` on the field (1.3.5), and a wrong password was not tied to it. | `ui/src/Login.tsx` | Low | **Fixed.** `current-password`; `aria-invalid` and `aria-describedby` the refusal. |
| 21 | One source, two names. Settings and the wizard say "File import"; the source filter, the Source column and every "does not report" note say `file`. | `ui/src/Settings.tsx` `LABELS`; `FilterBar.tsx`, `CallTable.tsx`, `reports.ts` | Low | **Left.** Both are specified — S-103 names a source for a person, S-140 and S-141 print the provider as stored — and both are held by tests. Which word wins is the owner's to say. |
| 22 | The two cards under a pattern: "Spend cap" has no unit, where the editor's cap now says "in dollars"; the first click of the two-click spend button reads "Price a check" here and "Read 25 calls" in the wizard; "Copied to …", a finished check, the busy line and a refusal are announced by nothing (4.1.3). | `ui/src/patterns/Elsewhere.tsx` | Medium | **Fixed in the merge**, once the agreement check (S-155) had landed: `role="status"` on the copied, measured and busy lines, `role="alert"` on a refusal and a copy's warnings, and the cap says "in dollars". The button's wording is left: a wording choice. |
| 23 | On All orgs and Compare, choosing a window dims the page and nothing says so in words. | `ui/src/Overview.tsx`, `Compare.tsx` | Low | **Left.** There is no line there to make a status of; what it should say is a copy decision. |
| 24 | A chart's hover tooltip cannot be moved onto, and Escape does not dismiss it. (1.4.13) | every Recharts plot | Low | **Left.** The library's behaviour; the same numbers are in each chart's table. |
| 25 | Controls are 26 to 37 px tall: under the 44 px of 2.5.5. | everywhere | Low | **Left.** AAA, and a change of density across every screen. |
| 26 | A row in the Calls and Orgs tables is a button that reads as plain text until it is hovered or focused. | `ui/src/index.css` `.row-open` | Low | **Left.** Deliberate — the stylesheet says why — and the line over each table says to open one. |
| 27 | The wizard's headings skip a level: `h1` to `h3`. | `ui/src/patterns/Wizard.tsx` | Low | **Left.** Advice, not a failure; the level carries the card's type size. |
| 28 | A long pattern name is cut with an ellipsis in the list, at every width. | `ui/src/index.css` `.pattern-list .what` | Low | **Left.** By design; the whole name is the button's name and the heading beside it once chosen. |
| 29 | Table twins head their columns in the series' own lower-case words ("bucket", "llm", "p50") where the three main tables are capitalised; and the cost chart says "llm / tts / stt" for the stages the latency chart calls "model / voice / transcriber". | `ui/src/charts/Pack.tsx` and the twins | Low | **Left.** Each twin matches its legend; renaming a series is a wording change across charts, PDFs and exports. |
| 30 | A dollar amount of a thousand or more is not grouped (`$1234.56`) where a euro or credit amount is (`1,234.56 EUR`); nor are counts and milliseconds. | `ui/src/money.ts`, `format.ts` | Low | **Left.** S-144 kept dollars "as it always read"; one rule for every number is a decision, and the PDFs and exports share these formatters. |
| 31 | A table twin scrolled sideways loses its first column, which is what names each row. | the table twins | Low | **Left.** A pinned first column is a design change. |
| 32 | A downloaded PDF has no tags, no title and no language (`pdfinfo`: `Tagged: no`), so a screen reader has no structure to follow in it; and the dashboard's is a picture of each chart — none of a chart's numbers is text in the file. | `ui/src/pdf/doc.ts`, `ui/src/pdf/capture.ts` | Medium | **Left.** jsPDF does not write tagged PDF: it is another library or another kind of export, which is a dependency and a redesign of the download. The title and the language are a line each in `Doc` and are left to go with it, as one step about the file. Until then the screen is the version that can be read: each chart's numbers are in its table, and the calls are an HTML table. |

**Checked and found right.** The drawer: a modal dialog, focus lands on Close, Tab stays
inside, Escape and Close both put focus back on the row's button. Every chart has a table
twin, reached by its toggle, holding the chart's numbers. "—" and "not reported" are each
used as S-141 and S-142 define them on the dashboard, All orgs, Compare and the drawer.
Money reads `$33.70`, `5.47 EUR`, `4,960.50 credits`; no amount that is not dollars stands
under a dollar sign, and no missing value is drawn as 0 on any screen. Nothing is said by
colour alone: a failed tool call says "failed", a verdict says "Works" or "Failed", a
pressed preset is `aria-pressed`, the current tab is underlined and `aria-current`. Every
stop a keyboard reaches is ringed at 2 px, 4.19:1 or better in light and 4.79:1 or better
in dark at every stop walked; the last stop inside a date-time field is the browser's own
picker button and wears the browser's ring. The Charts menu is a disclosure in the flow of
the page, in reading order. With WCAG's text-spacing overrides (1.4.12) nothing is cut off
or pushed off the page beyond row 28. The outage banner, served a made-up notice, is a
status at 4.78:1 or better. At 390 px the only things to press that are under 24 px are a
checkbox, whose label is the target, and the recording link in the drawer — a line of text
17 px tall with nothing else to press within 200 px of it. The Calls PDF spells a missing
value "—", says in its first line that a dash is not a zero, and prints dollars as the
screen does.

**Not checked.** No screen reader was run: names, roles and states were read off the page
in Chromium, not listened to. Chromium only — no Safari, no Firefox. No forced-colours
mode. Zoom only as the reflow it comes to at 390 px. The PDFs only for their inks, their
words and what `pdfinfo` says of the file.

## 2026-12-28 · Half a LiveKit session token could reach an error (S-125)

Found reading `engine/src/livekit.rs` before it was merged. An answer that is not JSON is
quoted in the error up to 300 characters, and the token was taken out of the finished
sentence, after the cut. A far end that quoted the token back across the 300th character
left its first part in the text: `…synthetic-session-to…`. It needs the vendor to echo the
token, which nothing read says it does. · **Fixed in the merge.** The token comes out of the
answer before any of it is quoted. `a_token_cut_by_the_quoting_limit_is_not_left_in_part`
slides the token across the cut and was red before the fix.
