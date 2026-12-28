"""The daily run: reading new calls for the patterns that have a model in the loop.

`free` patterns are decided by their rule and cost nothing, so nothing here touches one.
The other two modes of D-8 are what this command is:

* **hybrid** — the rule is a prefilter. The calls it matched and nobody has read yet go to
  the model, which confirms or overrules each one.
* **full** — the model reads every new call in the org, whatever the rule thinks.

There is nobody at the other end of this at six in the morning, so the click that guards
every other model call is replaced by two caps, and both are checked before a batch is
sent rather than after it:

* **The pattern's own `daily_cap_usd`**, which bounds one pattern's reading in one run.
* **What is left of the org's day**, which the engine works out from the `spend` table and
  passes in as `max_usd`. It bounds every pattern in this run together, so a first pattern
  that eats the budget leaves the second unread rather than doubling the bill.

Two rules shape the rest of it.

**The spend is reported, always.** The engine books what this run cost from the last line
it prints, so a pattern that fails takes its own labels down and nothing else: the failure
is recorded against that pattern, the run carries on, and the total that reaches `spend`
is the total that was actually paid. A traceback out of here would be money spent and no
line to book it from. A pattern that fails is booked at what the process ledger says it
had already been billed, which is not the same as nothing: `label` charges for every batch
before the one that fell over. What those batches bought is kept as well: their verdicts are
already in `pattern_labels`, and the failure branch applies them rather than leaving an answer
that was paid for, that nothing counts, and that nothing will ever ask for again.

**The newest calls are read first.** A capped run reads part of what it was given, so the
part it reads should be the part somebody is about to look at.
"""

from __future__ import annotations

import json
import traceback
from dataclasses import dataclass
from typing import Any, Sequence, TextIO

from graphify_brain import cost
from graphify_brain import label as labelling
from graphify_brain.label import SQL_VARS, _chunks, _marks
from graphify_brain.plan import envelope

#: The modes with a model in the loop. `free` is decided by its rule alone and is never
#: read here — that is the whole point of it.
MODES = ("hybrid", "full")

#: How many calls one pattern may be handed in one run. Not a money bound — the caps are
#: that, and they are checked batch by batch — but a memory one: every candidate's
#: transcript is read before the first batch is priced, and a full-mode pattern over a
#: fortnight of a busy org would otherwise load tens of thousands of them to label three.
#: Twenty-five batches is more than a $1 cap can pay for at any priced model.
CANDIDATE_LIMIT = 500


@dataclass(frozen=True)
class Pattern:
    """A `patterns` row with everything a run needs, and nothing missing.

    Built only for rows that have all of it: `_patterns` skips the rest and says so, so
    every field here is a value rather than a maybe.
    """

    id: int
    org_id: int
    name: str
    criterion: str
    plan: Any
    model: str
    mode: str
    cap_usd: float
    assistant_ids: list[str]


def run(stdin: TextIO, stdout: TextIO, stderr: TextIO, conn: Any) -> None:
    """The whole command: read the budget, read the patterns, spend up to it."""
    payload = _request(stdin)
    envelope(payload, "daily", required={"org", "max_usd"}, optional=set())
    org = _org(payload["org"])
    budget = _budget(payload["max_usd"])

    patterns = _patterns(conn, org, stderr)
    done: list[dict[str, Any]] = []
    spent = 0.0
    stopped: str | None = None

    for i, pattern in enumerate(patterns):
        left = budget - spent
        if left <= 0:
            # The same words `label` uses when it stops, so one search of a job's log
            # finds either kind of stop.
            stopped = "cap"
            print(
                f"cap reached: ${spent:.4f} of ${budget:.4f} spent, "
                f"{len(patterns) - i} patterns not read",
                file=stderr,
                flush=True,
            )
            break
        report = _one(conn, pattern, min(pattern.cap_usd, left), stdout, stderr)
        spent += report["usd"]
        done.append(report)
        print(f"PROGRESS {i + 1}/{len(patterns)}", file=stderr, flush=True)
        cost.announce(stderr)

    print(json.dumps({"usd": round(spent, 6), "patterns": done, "stopped": stopped}), file=stdout)


def _one(conn: Any, pattern: Pattern, budget: float, stdout: TextIO, stderr: TextIO) -> dict[str, Any]:
    """One pattern's reading, inside one budget.

    Every failure is caught and reported rather than raised. A provider that falls over on
    the third of five patterns must not throw away the record of what the first two cost —
    the engine reads that off the last line, and there is no last line after a traceback.
    """
    calls = _candidates(conn, pattern)
    if not calls:
        print(f"pattern {pattern.id} {pattern.name}: nothing new to read", file=stderr, flush=True)
        return _report(pattern, [], 0.0, None, None)

    request = {
        "criterion": pattern.criterion,
        "plan": pattern.plan,
        "call_ids": calls,
        "model": pattern.model,
        "max_usd": budget,
        "pattern_id": pattern.id,
        # Whose calls these are: an id names a call only inside an org.
        "org_id": pattern.org_id,
    }
    # Read before the call so the difference afterwards is this pattern's alone. A `daily`
    # run labels several patterns in one process and they share the ledger.
    before = cost.spent()
    try:
        got = labelling.label_calls(request, conn, stdout, stderr)
    except Exception as e:  # noqa: BLE001 — reported, for the reason in the docstring
        traceback.print_exc(file=stderr)
        usd = _paid(pattern, before, stderr)
        applied = _salvage(conn, pattern, calls, stderr)
        return _report(pattern, applied, usd, None, f"{type(e).__name__}: {e}")

    _store(conn, pattern, got["labels"])
    return _report(pattern, got["labels"], got["usd"], got["stopped"], None)


def _paid(pattern: Pattern, before: float | None, stderr: TextIO) -> float:
    """What a pattern that fell over had already been billed for, off the process ledger.

    `label.run` re-raises only once the wave it was in has been stored, so every batch
    before the one that failed was sent, answered and charged, and the `spent` it was
    accumulating is a local that dies with the exception. The ledger S-58 put in does not
    care how a call ended, only that it was made, so the difference between two readings of
    it is what this pattern cost — including the call that raised, which was billed for a
    reply nobody could parse and which `cost.booked` never saw.

    `cost.spent` answers `None` rather than a partial total when it meets a client it cannot
    price. Either reading being `None` means the difference is not a figure, and so does a
    total that went backwards, which a collector cannot do. Those book nothing and say so —
    the third tier of S-58's `!ok` branch, in the one place that branch cannot reach, since
    this process is on its way to exiting zero.
    """
    after = cost.spent()
    if before is None or after is None or after < before:
        print(
            f"pattern {pattern.id} {pattern.name}: failed without a figure for what it had "
            "spent, so nothing could be booked for it",
            file=stderr,
            flush=True,
        )
        return 0.0
    usd = after - before
    if usd > 0.0:
        # The same shape of line `label` prints when the cap stops it, so one search of a
        # job's log finds either kind of money that went missing.
        print(
            f"pattern {pattern.id} {pattern.name}: failed after spending ${usd:.4f}, "
            f"which has been booked",
            file=stderr,
            flush=True,
        )
    return usd


def _salvage(
    conn: Any, pattern: Pattern, asked: Sequence[str], stderr: TextIO
) -> list[dict[str, Any]]:
    """The verdicts this attempt paid for, which `_store` was never reached to apply.

    `label.run` writes each wave's labels to `pattern_labels` before sending the next one, and
    writes the failing wave too, so a pattern that fell over leaves verdicts on disk that the
    branch above skipped `_store` for. The two tables are not the same record: `pattern_labels`
    is what a model said, `pattern_matches` is what the product counts, and `_store` is the
    only thing in the build that ever writes a `source='llm'` row into it. A confirmed verdict
    that misses it is counted by nothing — and re-read by nothing either, because
    `_candidates` excludes a call that already has a label. Being written down is what
    disqualifies it from ever being asked about again.

    That same exclusion is what makes reading them back exact rather than a guess. Every id in
    `asked` was absent from `pattern_labels` when this run picked it, so every one of them in
    there now was put there by this attempt. No timestamp column is needed and none exists.

    A row whose `llm_match` is `NULL` is skipped. Nothing writes one today, and `bool(None)` is
    `False` — a missing verdict read as a no is a missing value rendered as a definite one.

    Its own failure is caught for the reason `_one` catches: this branch has to end in a report
    or the engine has no last line to book the spend from, and there is now a read and a write
    standing in front of that. The labels are worth salvaging. They are not worth the money.
    """
    try:
        verdicts: dict[str, bool] = {}
        for chunk in _chunks(asked, SQL_VARS):
            # The pattern's own org's calls (S-183): `asked` is a list of bare ids, and an
            # id names a call only inside an org.
            rows = conn.execute(
                "SELECT call_id, llm_match FROM pattern_labels WHERE pattern_id = ? AND org_id = ? "
                f"AND llm_match IS NOT NULL AND call_id IN ({_marks(chunk)})",
                [pattern.id, pattern.org_id, *chunk],
            )
            verdicts.update({row["call_id"]: bool(row["llm_match"]) for row in rows})
        # Back into the order they were asked about in, for the reason `label.run` sorts its
        # own wave: a list that reorders itself run to run is one nobody can diff.
        labels = [{"call_id": i, "match": verdicts[i]} for i in asked if i in verdicts]
        _store(conn, pattern, labels)
        if labels:
            print(
                f"pattern {pattern.id} {pattern.name}: failed after reading {len(labels)} "
                "calls, whose verdicts have been applied",
                file=stderr,
                flush=True,
            )
        return labels
    except Exception:  # noqa: BLE001 — the spend line matters more, see the docstring
        traceback.print_exc(file=stderr)
        print(
            f"pattern {pattern.id} {pattern.name}: could not apply the verdicts it had "
            "already paid for; they are in pattern_labels and nothing counts them",
            file=stderr,
            flush=True,
        )
        return []


def _report(
    pattern: Pattern,
    labels: Sequence[dict[str, Any]],
    usd: float,
    stopped: str | None,
    error: str | None,
) -> dict[str, Any]:
    return {
        "pattern": pattern.id,
        "mode": pattern.mode,
        "read": len(labels),
        "matched": sum(1 for x in labels if x["match"]),
        "usd": usd,
        "stopped": stopped,
        "error": error,
    }


def _store(conn: Any, pattern: Pattern, labels: Sequence[dict[str, Any]]) -> None:
    """Turn a wave of verdicts into matches.

    A confirmed call gets a `source='llm'` row of its own. In hybrid it will now have two
    rows — the rule's and the model's — and that is one call, which is why the count in
    `engine/src/queries.rs` is over `DISTINCT call_id`.

    A rejected call loses the rule's row. This is what makes the confirmation worth paying
    for: without it the count would be identical before and after, and hybrid mode would be
    a bill for a number that did not move. `engine/src/rules.rs` will not put the row back
    the next time the rule is run, for the same reason.
    """
    pattern_id = pattern.id
    matched = [x["call_id"] for x in labels if x["match"]]
    missed = [x["call_id"] for x in labels if not x["match"]]
    if matched:
        # A match says whose call it is about, as every row keyed to a call does: the
        # engine's purge and its joins both name a call by org and id.
        conn.executemany(
            "INSERT INTO pattern_matches (pattern_id, org_id, call_id, source) VALUES (?, ?, ?, 'llm')",
            [(pattern_id, pattern.org_id, i) for i in matched],
        )
    for chunk in _chunks(missed, SQL_VARS):
        # By org as well (S-183), for the reason the insert above names one: the verdict was
        # about this org's call, and another org's rule row for the same id is not its.
        conn.execute(
            "DELETE FROM pattern_matches WHERE pattern_id = ? AND org_id = ? AND source = 'rule' "
            f"AND call_id IN ({_marks(chunk)})",
            [pattern_id, pattern.org_id, *chunk],
        )
    conn.commit()


def _candidates(conn: Any, pattern: Pattern) -> list[str]:
    """The calls this pattern would read, newest first.

    Four conditions, and each one is money. The org and the pattern's assistants are what
    it is about; a call with nothing said on it is a call the model would be paid to say it
    could not read; a call already in `pattern_labels` has been read and paid for once, and
    a model does not get asked the same question twice. In hybrid there is a fifth: the
    rule's own matches, which is what makes it a prefilter rather than a suggestion.
    """
    where = ["c.org_id = ?", "c.transcript IS NOT NULL", "trim(c.transcript) <> ''"]
    args: list[Any] = [pattern.org_id]
    if pattern.assistant_ids:
        where.append(f"c.assistant_id IN ({_marks(pattern.assistant_ids)})")
        args += pattern.assistant_ids
    # Both by org as well as by pattern (S-183). A label or a rule row about another org's
    # call with the same id says nothing about this one: it has not been read, and the
    # rule has not matched it.
    where.append(
        "c.id NOT IN (SELECT call_id FROM pattern_labels WHERE pattern_id = ? AND org_id = ?)"
    )
    args += [pattern.id, pattern.org_id]
    if pattern.mode == "hybrid":
        where.append(
            "c.id IN (SELECT call_id FROM pattern_matches "
            "WHERE pattern_id = ? AND org_id = ? AND source = 'rule')"
        )
        args += [pattern.id, pattern.org_id]
    args.append(CANDIDATE_LIMIT)
    rows = conn.execute(
        f"SELECT c.id FROM calls c WHERE {' AND '.join(where)} "
        "ORDER BY c.created_at DESC LIMIT ?",
        args,
    )
    return [row["id"] for row in rows]


def _patterns(conn: Any, org: int, stderr: TextIO) -> list[Pattern]:
    """The org's model-backed patterns, in id order, skipping the ones that cannot run.

    Skipped and said out loud, not refused. A row half-way through being made is not a
    reason to leave every other pattern in the org unread for the day, and a missing cap in
    particular has to be a skip rather than a default — a cap that can be left out is a cap
    that gets left out.
    """
    marks = ",".join("?" * len(MODES))
    rows = conn.execute(
        "SELECT id, org_id, name, criterion, plan, rule, model, mode, daily_cap_usd, assistant_ids "
        f"FROM patterns WHERE org_id = ? AND mode IN ({marks}) ORDER BY id",
        [org, *MODES],
    ).fetchall()

    ready = []
    for row in rows:
        if (why := _not_ready(row)) is not None:
            print(f"pattern {row['id']} {row['name'] or ''}: {why}, skipped", file=stderr, flush=True)
            continue
        ready.append(
            Pattern(
                id=row["id"],
                org_id=row["org_id"],
                name=row["name"] or f"#{row['id']}",
                criterion=row["criterion"],
                plan=json.loads(row["plan"]),
                model=row["model"],
                mode=row["mode"],
                cap_usd=float(row["daily_cap_usd"]),
                assistant_ids=_assistant_ids(row["assistant_ids"]),
            )
        )
    return ready


def _not_ready(row: Any) -> str | None:
    """Why this row cannot be read against, or `None` if it can."""
    if not (row["criterion"] or "").strip():
        return "no criterion"
    if not row["plan"]:
        return "no plan"
    if not (row["model"] or "").strip():
        return "no model"
    if row["daily_cap_usd"] is None or float(row["daily_cap_usd"]) <= 0:
        return "no daily cap"
    if row["mode"] == "hybrid" and not row["rule"]:
        # In hybrid the rule chooses the calls. Without one there is nothing to prefilter,
        # and reading the whole org would be `full` mode bought by accident.
        return "hybrid with no rule"
    return None


def _assistant_ids(value: Any) -> list[str]:
    """The pattern's assistants, or an empty list for one that is about the whole org.

    A column that will not parse is treated as "not scoped" rather than as an error: the
    scope narrows what is read, so the worst a bad value can do here is widen it to the org
    the pattern already belongs to.
    """
    if not value:
        return []
    try:
        ids = json.loads(value)
    except (TypeError, ValueError):
        return []
    return [i for i in ids if isinstance(i, str) and i.strip()] if isinstance(ids, list) else []


# --- checking the request -------------------------------------------------------------


def _org(value: Any) -> int:
    if not isinstance(value, int) or isinstance(value, bool):
        raise ValueError(f"daily: org must be a whole number, not {value!r}")
    return value


def _budget(value: Any) -> float:
    if isinstance(value, bool) or not isinstance(value, (int, float)) or value <= 0:
        # No default, for the reason `label._max_usd` gives. The engine works this out
        # from the day's spend and the global cap; a run that arrived without one would be
        # a daily run with no ceiling, which is the one thing D-8 forbids.
        raise ValueError(f"daily: max_usd must be a positive number, not {value!r}")
    return float(value)


def _request(stdin: TextIO) -> Any:
    try:
        return json.loads(stdin.readline())
    except json.JSONDecodeError as e:
        raise ValueError(f"stdin is not JSON: {e}") from e
