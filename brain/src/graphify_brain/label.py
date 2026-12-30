"""Reading real transcripts, and paying for it.

This is where graphify first spends money at a scale a person would notice, so most of
this module is not about labelling at all. It is about the four rules that stand between
a criterion and a bill:

* **The price is shown first.** `ESTIMATE {usd}` goes to stdout before anything is read.
* **Nobody spends without saying so.** The run then waits for `GO` on stdin. Without it,
  no model is called and the output says `"stopped": "declined"`.
* **The cap is checked before every batch, not after.** A batch whose estimate would take
  the running total past `max_usd` is never sent. Checking afterwards would be finding out
  that the cap was passed, which is not a cap.
* **What is paid for is kept.** Labels are written to `pattern_labels` after each wave of
  batches, so a provider that fails on batch seven does not throw away batches one to six.

The estimate errs high on purpose, the way `graphify_brain.cost` says it must. Output is
priced at `MAX_OUTPUT_TOKENS`, the `max_tokens` BAML actually sends, so no batch can cost
more output than the estimate allowed for. Input is priced at three characters per token
against English speech that runs nearer four. A cap built on an under-estimate is not a
cap, and a person who approved a number should never be charged more than it.

This module judges nothing about the plan it is handed. A plan at 0.4 confidence labels
exactly as one at 1.0 — the gate that will not read calls below 0.95 lives in the wizard,
in front of the person paying, for the same reason it did in `plan.py`.
"""

from __future__ import annotations

import json
from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor, as_completed
from dataclasses import dataclass
from typing import Any, Iterator, Sequence, TextIO

from graphify_brain import cost
from graphify_brain.plan import envelope, required_text

#: Batches in flight at once. Three is the register's number: enough that a run of forty
#: calls is not three round trips end to end, few enough that a rate limit is unlikely and
#: that at most three batches are in doubt when something fails.
CONCURRENCY = 3

#: D-3: labelling loops over calls twenty at a time. The ceiling is here rather than only
#: in the default because a caller that asked for a hundred at once would be asking one
#: model call to hold a hundred transcripts and return a hundred labels in the right order.
MAX_BATCH = 20
DEFAULT_BATCH = 20

#: Characters per token, for the estimate. English prose runs nearer four, so this
#: over-counts by about a third — which is the direction an estimate guarding a cap has to
#: err. It is not a bound: a transcript full of punctuation or another script can tokenize
#: worse than this. Output is bounded, below; input is not.
CHARS_PER_TOKEN = 3

#: The prompt around the criterion, the plan and the transcripts — instructions and output
#: schema — measured from the rendered request and rounded up. `test_label.py` renders it
#: and fails if the real thing has grown past this, so the estimate cannot quietly start
#: under-counting when the prompt is edited.
FIXED_PROMPT_CHARS = 2_400

#: The `max_tokens` BAML sends with every call. This is what makes the output side of the
#: estimate a real bound rather than a guess: no batch can return more than this, so no
#: batch can cost more output than the cap check allowed for. `test_label.py` reads it back
#: out of a rendered request, so a change in BAML's default fails a test instead of quietly
#: turning the cap into an approximation.
MAX_OUTPUT_TOKENS = 4_096

#: How many `?` placeholders to put in one SELECT. SQLite's default limit is 999 bound
#: variables; five hundred leaves room and costs one extra round trip per five hundred
#: calls, which is nothing next to reading them.
SQL_VARS = 500

#: A value nobody recorded. The spec's rule, verbatim: a missing value is never rendered
#: as 0. It matters more here than anywhere — a model told a call lasted 0 seconds will
#: reason about a call that never connected.
DASH = "—"

#: The one thing `label.baml` asks for in place of a quote: what the model writes for a call
#: that does not match and had nothing that came close. It is not a quote and must not be
#: reported as an invented one. `test_label.py` reads the prompt and fails if the two ever
#: drift apart, the same pin `FIXED_PROMPT_CHARS` has.
NO_QUOTE = "nothing in this call is about it"

#: What is stored in place of a quote the transcript does not contain. The label's `match`
#: survives — the transcript was read and the judgement was paid for — and the sentence that
#: was never said does not. Everything downstream is handed this instead: the `pattern_labels`
#: row, the call drawer, and `SynthesizeRule`, whose prompt tells it the quotes are what
#: people actually said. None of them has to know this check exists to be safe from it.
NOT_IN_TRANSCRIPT = "the model quoted a line this call does not contain"


@dataclass(frozen=True)
class Call:
    """One call, ready to be shown to a model: its id, what the system recorded, and what
    was said."""

    id: str
    facts: str
    transcript: str


@dataclass(frozen=True)
class Job:
    """A checked request. Nothing here is still in doubt, and no money has been spent."""

    criterion: str
    plan: Any
    """The `types.Plan` from S-22, validated. Passed to the model whole."""
    plan_text: str
    """The same plan as JSON, kept only so the estimate can count its characters without
    serialising it once per batch."""
    model: str
    batch_size: int
    max_usd: float
    pattern_id: int | None
    calls: list[Call]
    no_transcript: list[str]
    org_id: int | None = None
    """Whose calls these are. An id names a call only inside an org (`engine/migrations/
    0005_call_org_key.sql`), so the engine always says; `None` is a caller that predates
    that and is answered only while every id it names belongs to one org."""


def client() -> Any:
    """The generated BAML client — the same seam as `plan.client`.

    Nothing else in this module reaches a provider, so a test that replaces this has
    replaced every way out.
    """
    from baml_client.sync_client import b

    return b


def run(stdin: TextIO, stdout: TextIO, stderr: TextIO, conn: Any, yes: bool) -> None:
    """The whole command: read the request, show the price, wait for the go, label.

    The request is **one line** of JSON, not the whole of stdin, because there is a second
    message coming on the same pipe. `plan` and `clarify` read to EOF; this one cannot,
    or the `GO` would already have been swallowed by the time it was asked for.
    """
    job = prepare(_request(stdin), conn)
    print(f"ESTIMATE {estimate(job):.4f}", file=stdout, flush=True)

    if not yes and not _go(stdin):
        # A person declining to spend is not a failure, so this exits 0. `"stopped"` is
        # what tells the engine that the calls went unread on purpose.
        print("no GO on stdin; nothing was read and nothing was spent", file=stderr)
        print(json.dumps(_result(job, [], [], [c.id for c in job.calls], 0.0, 0, "declined")), file=stdout)
        return

    print(json.dumps(_label(job, conn, stderr)), file=stdout)


def label_calls(payload: Any, conn: Any, stdout: TextIO, stderr: TextIO) -> dict[str, Any]:
    """Show the price and label, with no `GO` between the two.

    `run` is the command a person is at the other end of: it reads a request off stdin and
    waits for somebody to approve the price before a call is read. `daily` has nobody to
    ask at six in the morning, and D-8 puts two hard caps in place of the click. So it
    needs the same two steps — the price said out loud, then the labelling — without the
    conversation in the middle.

    The cap still does all the work it does in `run`: `max_usd` is checked before every
    batch, by the same function, so the price printed here is a ceiling and not a promise.
    """
    job = prepare(payload, conn)
    print(f"ESTIMATE {estimate(job):.4f}", file=stdout, flush=True)
    return _label(job, conn, stderr)


def prepare(payload: Any, conn: Any) -> Job:
    """Check the request and read the calls it names. Raises `ValueError` for anything
    wrong with either, with no model touched."""
    envelope(
        payload,
        "label",
        required={"criterion", "plan", "call_ids", "model", "max_usd"},
        optional={"batch_size", "pattern_id", "org_id"},
    )
    # `baml_client` is generated, so it is imported inside the function for the reason
    # given in `plan.client`.
    from baml_client import types

    criterion = required_text(payload, "criterion")
    plan = types.Plan.model_validate(payload["plan"])
    model = cost.model_name(payload["model"], "label")
    batch_size = _batch_size(payload.get("batch_size", DEFAULT_BATCH))
    max_usd = _max_usd(payload["max_usd"])
    pattern_id = _pattern_id(payload.get("pattern_id"))
    org_id = _org_id(payload.get("org_id"), "label")
    if pattern_id is not None and org_id is None:
        # A label is stored against its org as well as its pattern, and a row that did
        # not say whose call it was about would be swept as an orphan by the next purge.
        raise ValueError("label: a pattern_id needs an org_id, so the labels it stores say whose calls they are")
    if pattern_id is not None:
        _own_pattern(conn, pattern_id, org_id)
    ids = _call_ids(payload["call_ids"])

    rows = _read_calls(conn, ids, org_id)
    if missing := [i for i in ids if i not in rows]:
        # Refused, not skipped. S-24 divides by the number of labels to get an agreement
        # figure; labelling forty-four of the forty-five calls somebody asked about would
        # make that figure quietly wrong about which calls it describes.
        raise ValueError(
            f"label: {len(missing)} of these call ids are not in the database, "
            f"the first is {missing[0]}"
        )

    called, failed = _read_tools(conn, ids, org_id)
    calls, no_transcript = [], []
    for i in ids:
        row = rows[i]
        text = (row["transcript"] or "").strip()
        if not text:
            # Not sent, and not labelled either. There is nothing for the model to read,
            # and paying it to say so would buy a label that means "we do not know"
            # dressed up as one that means "no".
            no_transcript.append(i)
            continue
        calls.append(Call(i, _facts(row, called[i], failed[i]), text))

    if not calls:
        raise ValueError("label: none of these calls has a transcript, so there is nothing to read")

    return Job(criterion, plan, plan.model_dump_json(), model, batch_size, max_usd, pattern_id, calls, no_transcript, org_id)


def batches(job: Job) -> list[list[Call]]:
    """The calls cut into the batches that will be sent.

    One place, so the number the estimate priced and the number the loop sends can never
    come to disagree.
    """
    return list(_chunks(job.calls, job.batch_size))


def estimate(job: Job) -> float:
    """USD for the whole job, at the ceiling. What `ESTIMATE` prints."""
    return sum(batch_usd(job, batch) for batch in batches(job))


def batch_usd(job: Job, batch: Sequence[Call]) -> float:
    """USD for one batch, at the ceiling. What the cap is checked against."""
    chars = (
        FIXED_PROMPT_CHARS
        + len(job.criterion)
        + len(job.plan_text)
        + sum(len(c.facts) + len(c.transcript) for c in batch)
    )
    return cost.estimate(chars // CHARS_PER_TOKEN, MAX_OUTPUT_TOKENS, job.model)


def call_batch(job: Job, batch: Sequence[Call]) -> tuple[list[Any], float]:
    """Label one batch. The only function here that calls a model, and the only one that
    finds out what a call actually cost.

    The calls are numbered from one within the batch and the model answers by number. It
    never sees a call id: twenty UUIDs copied back is tokens paid for nothing, and one
    transposed character would attach a label to the wrong call in a way no test catches.
    """
    from baml_py import Collector

    from baml_client import types

    numbered = [types.CallToLabel(n=i + 1, facts=c.facts, transcript=c.transcript) for i, c in enumerate(batch)]
    collector = Collector()
    got = client().with_options(
        client=cost.CLIENTS[job.model], collector=[collector, cost.ledger()]
    ).LabelBatch(criterion=job.criterion, plan=job.plan, calls=numbered)
    # The ceiling is the one `_affordable` reserved this batch against, so a batch the
    # provider does not price is booked at the number the cap already allowed for it.
    return list(got), cost.booked(collector.last.usage, job.model, batch_usd(job, batch))


def _label(job: Job, conn: Any, stderr: TextIO) -> dict[str, Any]:
    """The loop: waves of `CONCURRENCY` batches, priced before each one is sent.

    In the order the calls were given, and stopping at the first batch the cap cannot
    afford rather than skipping it for a smaller one further down. The calls are the
    analyst's sample; a run that labelled a scattered subset of it because those were the
    cheap ones would produce an agreement figure about a sample nobody chose.
    """
    sending = batches(job)
    order = {call.id: i for i, call in enumerate(job.calls)}
    labels: list[dict[str, Any]] = []
    no_label: list[str] = []
    unreached: list[str] = []
    spent = 0.0
    done = 0
    stopped: str | None = None

    with ThreadPoolExecutor(max_workers=CONCURRENCY) as pool:
        for wave in _chunks(sending, CONCURRENCY):
            fits = _affordable(job, wave, spent)
            if len(fits) < len(wave):
                stopped = "cap"

            fresh: list[dict[str, Any]] = []
            failure: Exception | None = None
            # `as_completed` and not `map`, so that one batch falling over does not throw
            # away the answers of the two beside it that arrived and were charged for.
            # The future remembers which batch it was, which is what keeps a label
            # attached to the right call when three of them come back out of order.
            sent = {pool.submit(call_batch, job, batch): batch for batch in fits}
            for future in as_completed(sent):
                try:
                    got, usd = future.result()
                except Exception as e:  # re-raised below, once this wave has been stored
                    failure = failure or e
                    continue
                spent += usd
                labelled, unlabelled = _attach(sent[future], got)
                fresh.extend(labelled)
                no_label.extend(unlabelled)

            # Back into the order the calls were asked about in. They came back in
            # whatever order three providers replied, and a list that reorders itself run
            # to run is one nobody can diff.
            fresh.sort(key=lambda x: order[x["call_id"]])
            no_label.sort(key=lambda i: order[i])

            # Written before the next wave is sent, and written even when this one failed.
            # A provider that falls over on the seventh batch must not throw away the six
            # that were already paid for.
            _write(conn, job.pattern_id, job.org_id, fresh)
            labels.extend(fresh)
            done += len(fits)
            print(f"PROGRESS {done}/{len(sending)}", file=stderr, flush=True)
            cost.announce(stderr)

            if failure is not None:
                raise failure
            if stopped:
                break

    if stopped:
        # Every batch from the first one that did not fit onwards, including the whole
        # waves after it that were never even priced.
        unreached = [c.id for b in sending[done:] for c in b]
        # S-28 reads this line out of the job log to know a run was cut short rather than
        # finished.
        print(
            f"cap reached after {done} of {len(sending)} batches; "
            f"${spent:.4f} spent of ${job.max_usd:.4f}",
            file=stderr,
            flush=True,
        )

    invented = sum(1 for x in labels if x["evidence"] == NOT_IN_TRANSCRIPT)
    if invented:
        # Said out loud rather than repaired quietly. A model inventing quotes is something
        # the analyst paying for the run should be able to read in its log — a silent repair
        # is how this went unnoticed in the first place. Nothing parses this line.
        print(
            f"{invented} of {len(labels)} quotes were not in the transcript they were "
            f"about, and have been replaced",
            file=stderr,
            flush=True,
        )

    return _result(job, labels, no_label, unreached, spent, done, stopped)


def _affordable(job: Job, wave: Sequence[Sequence[Call]], spent: float) -> list[Sequence[Call]]:
    """The batches from this wave that fit under the cap.

    Priced at the estimate and checked *before* the wave is sent, because there is no way
    to know what a call cost until it has been made and paid for. The whole wave is
    reserved up front — the three run at once, so the cap has to hold for all three
    together and not for each in turn.
    """
    fit: list[Sequence[Call]] = []
    running = spent
    for batch in wave:
        due = batch_usd(job, batch)
        if running + due > job.max_usd:
            break
        running += due
        fit.append(batch)
    return fit


def _flat(text: str) -> str:
    """One string, comparable to another: runs of whitespace down to one space, case gone."""
    return " ".join(text.split()).casefold()


def _quoted(evidence: str, transcript: str) -> bool:
    """Is this evidence a line of that transcript?

    Flattened on both sides first, because a model that normalised a double space or a
    capital letter in an otherwise honest quote has invented nothing, and a check that cried
    wolf at that would soon be turned off. Past those two it is a plain substring: a line the
    transcript does not contain cannot pass it.
    """
    return _flat(evidence) in _flat(transcript)


def _attach(batch: Sequence[Call], got: Sequence[Any]) -> tuple[list[dict[str, Any]], list[str]]:
    """Model's `n` back to the call it was about, plus the calls it did not answer for.

    `pop` rather than a lookup, so a number returned twice is used once: the second label
    for a call finds nothing left and is dropped, and the call is not counted as unlabelled
    either. A number that was not in the batch is dropped for the same reason — it is about
    a call this batch did not contain.

    This is also the one place that holds both a quote and the transcript it claims to come
    from, so it is where the prompt's "Never quote a line that is not in the transcript you
    were given" stops being advice. Every path runs through here — the wizard's run, the
    daily run, and the insert into `pattern_labels` — so a quote checked here is checked
    everywhere. What is not in the transcript is replaced, not dropped: the judgement was
    paid for and is not what is in doubt.
    """
    by_n = {i + 1: call for i, call in enumerate(batch)}
    labelled = []
    for label in got:
        call = by_n.pop(label.n, None)
        if call is None:
            continue
        evidence = label.evidence
        if evidence != NO_QUOTE and not _quoted(evidence, call.transcript):
            evidence = NOT_IN_TRANSCRIPT
        labelled.append({"call_id": call.id, "match": label.match, "evidence": evidence})
    return labelled, [c.id for c in by_n.values()]


def _write(conn: Any, pattern_id: int | None, org_id: int | None, labels: Sequence[dict[str, Any]]) -> None:
    """Store this wave's labels, when there is a pattern to store them against.

    `pattern_id` is optional because in the wizard there is not one yet: S-24 writes the
    `patterns` row, after these labels have been synthesised into a rule. So the first run
    of a pattern's life returns its labels and stores nothing, and S-28's daily runs — which
    label against a pattern that exists — pass an id and store them. `rule_match` is left
    NULL; it is S-24's `rule-check` that fills it in.
    """
    if pattern_id is None or not labels:
        return
    conn.executemany(
        "INSERT INTO pattern_labels (pattern_id, org_id, call_id, llm_match, rule_match, evidence) "
        "VALUES (?, ?, ?, ?, NULL, ?)",
        [(pattern_id, org_id, x["call_id"], int(x["match"]), x["evidence"]) for x in labels],
    )
    conn.commit()


def _result(
    job: Job,
    labels: list[dict[str, Any]],
    no_label: list[str],
    unreached: list[str],
    spent: float,
    batches_done: int,
    stopped: str | None,
) -> dict[str, Any]:
    """Every call that was asked about appears in exactly one of the four lists, and each
    list has exactly one cause: it was labelled, it had nothing to read, the model did not
    answer for it, or the run stopped before it."""
    return {
        "labels": labels,
        "no_transcript": job.no_transcript,
        "no_label": no_label,
        "not_reached": unreached,
        "usd": round(spent, 6),
        "batches": batches_done,
        "model": job.model,
        "stopped": stopped,
    }


# --- reading the calls ----------------------------------------------------------------


def in_org(org_id: int | None, column: str = "org_id") -> tuple[str, list[Any]]:
    """The clause that keeps a read by call id inside one org, and its argument.

    Public because `ask` and `synthesize` read calls by id too and owe the same clause.
    Nothing when the caller named no org: `_read_calls` is what makes that safe, by
    refusing an id that more than one org holds.
    """
    return ("", []) if org_id is None else (f" AND {column} = ?", [org_id])


def _read_calls(conn: Any, ids: Sequence[str], org_id: int | None = None) -> dict[str, Any]:
    """The columns a labeller needs: what was said, and what the system recorded.

    One org's calls. An id is a call only inside an org, so two orgs may hold the same
    one, and reading by id alone would hand a model one client's transcript under another
    client's question. With an org the read is that org's; without one it is refused the
    moment an id turns out to have two holders, rather than answered with whichever row
    came back last.
    """
    scope, scoped = in_org(org_id)
    rows: dict[str, Any] = {}
    for chunk in _chunks(ids, SQL_VARS):
        found = conn.execute(
            "SELECT id, transcript, duration_s, ended_reason, ended_group, transferred, "
            f"tool_calls, tool_failures FROM calls WHERE id IN ({_marks(chunk)}){scope}",
            [*chunk, *scoped],
        )
        for row in found:
            if row["id"] in rows:
                raise ValueError(
                    f"call id {row['id']} is held by more than one org; "
                    "the request must say which with org_id"
                )
            rows[row["id"]] = row
    return rows


def _read_tools(
    conn: Any, ids: Sequence[str], org_id: int | None = None
) -> tuple[dict[str, list[str]], dict[str, list[str]]]:
    """Which tools ran on each call, and which of them failed, by name."""
    scope, scoped = in_org(org_id)
    called: dict[str, list[str]] = defaultdict(list)
    failed: dict[str, list[str]] = defaultdict(list)
    for chunk in _chunks(ids, SQL_VARS):
        found = conn.execute(
            f"SELECT call_id, name, failed FROM tool_calls WHERE call_id IN ({_marks(chunk)}){scope}",
            [*chunk, *scoped],
        )
        for row in found:
            called[row["call_id"]].append(row["name"])
            if row["failed"]:
                failed[row["call_id"]].append(row["name"])
    return called, failed


def _facts(row: Any, called: Sequence[str], failed: Sequence[str]) -> str:
    """The line above each transcript: what the system recorded about the call.

    Here because a plan row can be about something nobody says out loud. "Calls that ended
    in an error", "calls where the booking tool failed", "calls under thirty seconds" are
    all conditions the rule DSL can check and no transcript can show, and a labeller that
    could not see them would be guessing at exactly the calls S-24 measures its rule
    against.

    Every unknown is a dash, and the prompt says a dash is not a zero. `tool_calls` is the
    count the sync recorded, so it — not the emptiness of the list — is what separates "no
    tool ran" from "nobody recorded whether one did".
    """
    return " · ".join(
        [
            f"lasted {_duration(row['duration_s'])}",
            f"ended {row['ended_reason'] or DASH} ({row['ended_group'] or DASH})",
            f"transferred {_yes_no(row['transferred'])}",
            f"tools run {_tools(row['tool_calls'], called)}",
            f"tools failed {_tools(row['tool_failures'], failed)}",
        ]
    )


def _duration(seconds: Any) -> str:
    return DASH if seconds is None else f"{float(seconds):.0f}s"


def _yes_no(flag: Any) -> str:
    return DASH if flag is None else ("yes" if flag else "no")


def _tools(counted: Any, names: Sequence[str]) -> str:
    if counted is None:
        return DASH
    return ", ".join(names) if names else "none"


# --- checking the request -------------------------------------------------------------


def _batch_size(value: Any) -> int:
    if not isinstance(value, int) or isinstance(value, bool) or not 1 <= value <= MAX_BATCH:
        raise ValueError(f"label: batch_size must be a whole number from 1 to {MAX_BATCH}, not {value!r}")
    return value


def _max_usd(value: Any, name: str = "label") -> float:
    if isinstance(value, bool) or not isinstance(value, (int, float)) or value <= 0:
        # No default. A cap that a caller can leave out is a cap that gets left out, and
        # "must not exceed max_usd" means nothing when there is no max_usd.
        raise ValueError(f"{name}: max_usd must be a positive number, not {value!r}")
    return float(value)


def _org_id(value: Any, name: str) -> int | None:
    if value is None:
        return None
    if not isinstance(value, int) or isinstance(value, bool):
        raise ValueError(f"{name}: org_id must be a whole number, not {value!r}")
    return value


def _pattern_id(value: Any) -> int | None:
    if value is None:
        return None
    if not isinstance(value, int) or isinstance(value, bool):
        raise ValueError(f"label: pattern_id must be a whole number, not {value!r}")
    return value


def _own_pattern(conn: Any, pattern_id: int, org_id: int | None) -> None:
    """Refuse a pattern that is not the org's, or is nobody's (S-183).

    A label is stored against a pattern and under an org, and everything that reads one
    takes the two to agree: "this pattern said no about call X" is read as the pattern's
    own org's call X. The engine asks this before it starts the process. It is asked again
    here because this is the process that writes the row, and it can be started by hand.

    Before anything is read or priced, like every other refusal in `prepare`. A pattern
    that does not exist is the same answer: labels kept against an id no pattern has would
    be waiting for whichever pattern is given that number next.
    """
    row = conn.execute("SELECT org_id FROM patterns WHERE id = ?", [pattern_id]).fetchone()
    if row is None or row[0] != org_id:
        raise ValueError(
            f"label: org {org_id} has no pattern {pattern_id}, so there is nowhere to store its labels"
        )


def _call_ids(value: Any) -> list[str]:
    if not isinstance(value, list) or not value:
        raise ValueError("label: call_ids is empty, so there is nothing to read")
    if any(not isinstance(i, str) or not i.strip() for i in value):
        raise ValueError("label: every call id must be a non-empty string")
    ids = [i.strip() for i in value]
    if len(set(ids)) != len(ids):
        # A repeated id would be read twice and paid for twice, and would then land in
        # `pattern_labels` twice with two answers to the same question.
        raise ValueError("label: call_ids repeats an id")
    return ids


# --- stdin ---------------------------------------------------------------------------


def _request(stdin: TextIO) -> Any:
    line = stdin.readline()
    try:
        return json.loads(line)
    except json.JSONDecodeError as e:
        raise ValueError(f"stdin is not JSON: {e}") from e


def _go(stdin: TextIO) -> bool:
    """`GO`, exactly, on its own line. EOF, silence, or anything else is a no."""
    return stdin.readline().strip() == "GO"


# --- lists ---------------------------------------------------------------------------


def _chunks(items: Sequence[Any], size: int) -> Iterator[list[Any]]:
    for start in range(0, len(items), size):
        yield list(items[start : start + size])


def _marks(items: Sequence[Any]) -> str:
    return ",".join("?" * len(items))
