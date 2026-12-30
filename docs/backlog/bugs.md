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

2026-12-28 · `engine/src/import.rs` (`Reader::instant`), `engine/src/sync.rs` (`store`),
`engine/src/db.rs` (`purge_calls`) · A `created_at` that SQLite cannot read is stored and
then never purged. Two ways in, both through the shared instant parser: a leap second
(`2020-01-01T00:00:60Z`), which chrono reads and writes back as `…:60.000Z`, and an instant
whose year leaves 0000–9999 once it is written in UTC (`9999-12-31T23:59:59-23:59` is
stored as `+10000-01-01T23:58:59.000Z`, which chrono itself cannot read back). For both,
`julianday(created_at)` is NULL, so retention's `julianday(created_at) < julianday('now',
…)` is never true: the row outlives D-5's fourteen days for as long as the file exists.
The same NULL breaks `graphify export` and `graphify export --pattern` for the whole org
(`Invalid column type Null at index: 35`), and in the browser `Intl.DateTimeFormat.format`
throws on the date, which blanks the calls table, the drawer and the overview. · Reproduce:
`graphify import --org leak --create --file f.jsonl` with one record dated
`2020-01-01T00:00:00Z` and two dated `2020-01-01T00:00:60Z` and
`2019-06-30T23:59:60+00:00`: `imported 3, 2 total, purged 1`, and no later import or sync
removes the two; `graphify export --org leak` then fails. The upload route
(`POST /api/orgs/{id}/import`) takes the same file. Seen on a scratch database with the
binary built from 48bcf4b. · Found by the security review of 2026-12-28 (finding 1, High). ·
Fixed by S-180: such a date is refused where every source's calls arrive (`sync::store`
asks SQLite itself; an import refuses the whole file), the purge removes stored rows whose
date SQLite cannot read and says how many, the two exports count them instead of failing,
and the dashboard draws a date it cannot read as "—".

2026-12-28 · `engine/src/server.rs` (`gate`, `router`) · With no `GRAPHIFY_PASSWORD` —
the default, and what D-9 calls "localhost only" — the API checks nothing about where a
request came from: not the `Host` it was addressed to, not its `Origin`, not its content
type. "Only reachable from this machine" includes every web page open in a browser on
this machine. Two ways in. (a) A page on any other site submits a form to
`http://127.0.0.1:3737/api/jobs/7/go`; the browser sends it, and a labelling job parked
on its price is approved — a model call without the operator's go, which is a Must-never.
The page cannot read the answer and does not need to. The same form reaches every other
POST and PUT that takes no body or an optional one. (b) DNS rebinding: a page on
`attacker.example` re-points that name at 127.0.0.1, after which the browser treats the
dashboard as the attacker's own origin and the whole API can be read and written from
that page — every call, every transcript. · Reproduce, on a scratch database with a
stand-in brain that prints `ESTIMATE 0.0100` and waits: start a labelling job, then
`curl -X POST -H 'Origin: https://evil.example' -H 'Sec-Fetch-Site: cross-site' -H
'Content-Type: application/x-www-form-urlencoded' --data '' …/api/jobs/1/go` answers
`{"id":1,"status":"running"}` and the brain is told `GO`; `curl -H 'Host:
attacker.example:PORT' …/api/calls?org=1` answers 200 with the calls. Seen with the
binary built from 48bcf4b. With a password set, (a) is stopped for a page on another
*site* by the session cookie being `SameSite=Strict` — but not for a page on another port
of the same machine, which is the same site and is sent the cookie — and (b) by the
cookie belonging to another host; the checks below apply there too. · Found by the security review of 2026-12-28 (finding 2,
High). · Fixed by S-181: every request must be addressed to a host this server answers
to (loopback, the bind host, or `GRAPHIFY_ALLOWED_HOSTS`); one that can change anything
must come from the dashboard's own origin and be sent as `application/json`.

2026-12-28 · `engine/src/queries.rs` (`parse_window`, `Filters::floor`, the `last` casts),
`engine/src/mcp.rs` (`serve`) · One argument or one line ends the MCP server, and the same
argument over HTTP drops the connection. (a) `window: "é"`: `parse_window` cut the unit
off by byte, which is inside the character — `end byte index 1 is not a char boundary`.
(b) `window: "9223372036854775807d"`: `Duration::days` panics when the number is not a
duration. (c) `window: "300000000d"`: `now - d` in `floor` panics, `DateTime - TimeDelta
overflowed`. In `graphify mcp` each is exit 101 and no later request is answered; a
client, or a model steered by text in a stored summary, needs one tool call to do it.
Over HTTP (`/api/stats`, `/api/calls`, `/api/compare`, `/api/patterns`) each is an empty
reply and a panic on standard error; the server itself goes on. (d) A line that is not
UTF-8 (`printf '\xff\xfe\n'`) makes `input.lines()` return an error and `serve` return
with it: exit 1, the ping after it never answered. (e) A line of any length is read into
memory before it is looked at: one 64 MiB line took the server to 137 MiB. (f) `last` is
read as a `usize` and cast to SQLite's `i64`, so `last: 18446744073709551615` arrives as
`LIMIT -1`, which is no limit: 240 calls came back where the page is 200, over HTTP and
MCP alike. (g) Found while fixing: a `since` just inside year 9999 with an offset
(`9999-12-31T23:59:59-23:59`) is year 10000 in UTC and was written `+10000-…`, text that
sorts below every stored date, so "since the year 10000" answered with every call. ·
Reproduce: `printf '%s\n%s\n' '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":
{"name":"stats","arguments":{"window":"é"}}}' '{"jsonrpc":"2.0","id":99,"method":"ping"}'
| graphify mcp; echo $?` prints nothing and 101; `curl '…/api/stats?window=%C3%A9'` is
`Empty reply from server`. Seen with the binary built from 48bcf4b. · Found by the
security review of 2026-12-28 (findings 3, Medium, and 10, Low). · Fixed by S-182: the
window is read by character and built with the constructors that can fail, and has a
longest length; `last` has a largest value in the parser and again where it becomes a
`LIMIT`; the MCP server reads bounded lines as bytes, answers `-32700` for one it cannot
read, and turns a panic in a tool into an error the caller can read.

2026-12-28 · `engine/src/server.rs` (`start`), `brain/src/graphify_brain/label.py`
(`prepare`), `engine/src/rules.rs` (`rejected`), `brain/src/graphify_brain/daily.py`
(`_candidates`, `_salvage`, `_store`) · A labelling request is stamped with the org in its
`?org=`, and the `pattern_id` in its body goes to the brain as the browser sent it.
Nothing asks whether that pattern is the org's, or whether it exists. After a paid go the
labels — about org 1's calls — are stored under org 2's pattern. Four readers then find
them, because they ask by pattern alone: the rule runner's "calls a model said no about"
(`rejected`), and in the daily run the "already read" exclusion, the hybrid prefilter and
the read-back after a failure. Where the two orgs each hold a call with the same id — a
file org chooses its own ids — org 2's hybrid or full pattern stops counting its call
because a model said no about org 1's call of that name, never reads it because org 1's
was read, and after a failed run books org 1's verdict as its own. The quoted evidence
does not cross over: that join names the org. · Reproduce, on a scratch database with a
stand-in brain that writes down what it was sent: `POST /api/patterns/label?org=1` with
`{…,"call_ids":["dup-1"],"pattern_id":1}` where pattern 1 belongs to org 2 answers 202
and the brain reads `"org_id":1,"pattern_id":1`. The second half needs no model: store
`pattern_labels(pattern_id 1, org_id 1, 'dup-1', llm_match 0)`, give org 2 a call `dup-1`
that its hybrid pattern's rule matches, and `POST /api/patterns/1/apply` answers
`matched 0` of 1. · Found by the security review of 2026-12-28 (finding 5, Low). · Fixed
by S-183: a job that names a pattern is refused unless the pattern is the request's own
org's, in the engine before anything is started and again in the brain before anything is
priced; the four reads name the org.

2026-12-28 · `engine/src/queries.rs` (three `LEFT JOIN assistants`), `engine/src/db.rs`
(`assistant_fingerprint`, `upsert_assistant`, `upsert_tool`),
`engine/migrations/0001_init.sql` (`assistants.id` and `tools.id` are primary keys by
themselves) · S-104 put the org in a call's key; the two catalog tables did not follow. A
call's assistant name is looked up by assistant id alone, so a file imported into org A
whose records say `"assistant_id": "<an id org B's sync stored>"` shows B's assistant's
name on A's calls: in the call table, the call drawer and the per-assistant table of the
stats. (The prompt route asks by org and does not leak.) The writers have the same shape.
A sync asks "is this assistant stored and current" by id alone and writes with `INSERT OR
REPLACE` on id alone, so an id another org holds is either reported "unchanged" to an org
that does not have it, or taken from the org that does — name, prompt and all. · Reproduce:
with an assistant `asst-shared` stored for org 2, import
`{"id":"dup-1","created_at":"2026-12-27T10:00:00Z","assistant_id":"asst-shared"}` into
org 1; `GET /api/calls/dup-1?org=1` answers `"assistant_name":"<org 2's assistant>"`, and
so do `/api/calls?org=1` and `by_assistant` in `/api/stats?org=1`. · Found by the security
review of 2026-12-28 (finding 6, Low). · Fixed by S-183 as far as it goes without a
migration: the three joins and the "is it current" read name the org, and a sync no longer
writes over a row another org holds — it leaves it and says so. Two orgs that really do
hold the same id (one account connected twice) need the key changed, which is open there.

2026-12-28 · `engine/src/server.rs` (`import_file`), `engine/src/csv.rs` (`rows`,
`records`), `engine/src/import.rs` (`parse`) · An upload is limited in bytes (8 MiB) and
in nothing else, and any number are read at once. A CSV is split into every field of
every row before anything is known about it, and a JSON file into every element. So
8 MiB of commas became 8.4 million empty fields and took the server from 17 MB to 697 MB
resident; four million one-character rows, 665 MB; a JSON array of four million zeros,
150 MB; four of those at once, over 500 MB. None of them is a call record, and every one is
refused — after it has been built. · Reproduce against a scratch server with a `file`
org 1: `POST /api/orgs/1/import` with `{"format":"csv","map":"{\"id\":\"id\",\"at\":
\"created_at\"}","file":"<8388607 commas>\n"}` and watch `VmHWM` in `/proc/<pid>/status`.
Seen with the binary built from 48bcf4b. · Found by the security review of 2026-12-28
(finding 4, Low). · Fixed by S-184: a CSV row holds at most 1,000 columns and is read one
row at a time, an upload holds at most 100,000 records (counted as they are read, not
after), and one upload is read at a time — a second is answered 429.

2026-12-28 · `engine/src/import.rs` (`wrong`, `Reader::instant`, the unknown-key and
duplicate-id messages), `engine/src/csv.rs` (every message that quotes a cell or a
header), `engine/src/server.rs` (`import_file`'s answer to a body it cannot read) · A
refusal quotes the value it refused, whole. A `created_at` of seven million characters is
answered with a 7,000,074-byte error; a number sent as a seven-megabyte object, 7,000,070
bytes; `"dry_run"` sent as a seven-megabyte string, 7,000,149 bytes, in the framework's
own words. A CSV whose map names a column the file lacks is answered with every header
the file has: for the 8 MiB of commas above, a 50,331,732-byte answer to an 8 MiB
request. · Reproduce: `POST /api/orgs/1/import` with `{"format":"json","file":
"[{\"id\":\"a\",\"created_at\":\"<7,000,000 nines>\"}]"}` and `curl -w '%{size_download}'`.
· Found by the security review of 2026-12-28 (finding 9, Low). · Fixed by S-184: a value
said back is cut to 80 characters and then how long it was, a list of headers to its
first 50, and any API error to 2,000 characters.

2026-12-28 · `engine/src/rules.rs` (`validate`), `engine/src/server.rs`
(`update_pattern`, `apply_pattern`) · A rule's lists have no length. Each regular
expression is limited in what it compiles to (1 MiB) and nothing limits how many there
are, so a rule of 20,000 small ones is accepted: `PUT /api/patterns/1` answered 200 after
7.7 s and stored it. Applying it over one call with a 2 MB transcript was still running
ten minutes later at a full core, with the database held the whole time: a
`GET /api/orgs` asked one second in had waited 600 s when both were stopped by hand. The
rule runs under the one lock every request takes, so one such rule — and a model writes
these — is the whole dashboard, for as long as it runs, and again at every sync and
import of that org. · Reproduce: store `{"regex": ["zq0x+y", …, "zq19999x+y"]}` on a
pattern of an org holding one call with a long transcript, then `POST
/api/patterns/1/apply` and, beside it, any other request. · Found by the security review
of 2026-12-28 (finding 7, Low). · Fixed by S-184 as far as a limit goes: a rule holds at
most 50 regular expressions, 200 entries in any other list, and 16 KiB of phrases and
expressions in all, checked before anything is compiled. Matching still runs with the
database held; taking it outside the lock is written up there as open.

2026-12-28 · `.github/workflows/release.yml` (`publish-image`, `publish-release`),
`engine/tests/release.rs` (`faults`) · The workflow's own header says the "Run workflow"
button is always a dry run, tag or no tag. The two jobs that publish are gated on
`startsWith(github.ref, 'refs/tags/v') && vars.RELEASE_PUBLISH == 'true'`, and a run
started by hand with a tag chosen as its ref has exactly that `github.ref`. So with the
owner's switch on, "Run workflow" on a `v*` tag pushes the image (its version and
`latest`) and creates the draft release, from whatever that tag points at, with nothing
having been pushed. The test that holds the gate asks for the same two halves, and so
agreed with the workflow. · Reproduce: not run — it would publish. Read the two `if:`
lines beside what GitHub documents `github.ref` to be for a `workflow_dispatch` run (the
branch or tag the run was started from). · Found by the security review of 2026-12-28
(finding 8, Low). · Fixed by S-185: both gates also require
`github.event_name == 'push'`, and the test requires it of every job that can publish.

2026-12-28 · `engine/src/db.rs` (`Db::open`) · The database file is made by SQLite's own
`open`, at SQLite's default mode: 0644 less the umask, so 0644 on an ordinary machine.
It holds every transcript, summary and recording link of every org, and the encrypted
API keys; the file beside it that holds the key to those, `.secret`, is made 0600 on
purpose (S-11). Any other account on the machine can read the calls. A database path
that is a link to a file not there yet gets the same 0644 where the link leads.
· Reproduce: `GRAPHIFY_DB=/tmp/x/data/graphify.db graphify demo; stat -c %a
/tmp/x/data/graphify.db` → `644` (under umask 022, and under umask 000; `600` only when
the umask is already 077). · Found by the security review of 2026-12-28 (finding 11,
info). · Fixed by S-186 for a file graphify makes from then on: it is made 0600 before
SQLite opens it. A file that is already there keeps the mode it has; what to do about
those is written up there as open, with the review's other notes.

2026-12-28 · `engine/src/db.rs` (`Db::open`, `create_private`) · S-186 makes a new
database file 0600 — unless the database is named by an address. `GRAPHIFY_DB=file:x.db`
is SQLite's to read (which file, with what parameters), `create_private` steps aside for
it, and SQLite makes the file its own way: 0644 under the usual umask, every transcript
readable by every account, which is what S-186 closed for a path. `Db::open` also takes
the address for a path when it makes the folder: `file:sub/x.db` leaves a folder called
`file:sub` behind, and then fails. · Reproduce: in an empty folder,
`GRAPHIFY_DB=file:x.db graphify demo; stat -c %a x.db` → `644`, with the build of
b7df800 as with the one before it. · Found while building S-186, which wrote it up as
open; closed in that step's second commit. · Fixed by S-186: a database named by an
address is opened if it is there and never made — no CREATE flag, which a `mode=rwc` in
the address cannot add back, and no folder made from the address's text. The error says
to name a new database by its path. An address for a database in memory, or for a
temporary one, opens as before.

2026-12-28 · `engine/tests/private.rs` (`locks_held_here`) · The test that holds
"opening the database again gives up no lock" failed once in 80 runs of its binary with
nothing wrong: the list read after the second open showed the same write lock twice.
The kernel's list of locks (`/proc/locks`) is not a snapshot. It is walked while the
other tests in the binary take and drop locks on databases of their own, and an entry
can be met twice, or passed over, on the way through. The test read it once and compared
lists. · Reproduce: build the `private` test binary at b7df800 and run it 80 times in a
row. · Found by running it repeatedly before handing S-186 over. · Fixed by S-186's
second commit: the list is read five times and an entry seen in any reading counts, as a
set. 300 runs, 0 failures; the break the test exists for (`create` where `create_new`
is) still turns it red.
