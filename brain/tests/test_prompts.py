"""No provider's name in a prompt (S-153).

`test_vocabulary.py` keeps the words of every provider this build *has* out of the brain.
This file is about what a model is sent, and it is wider on one axis and narrower on
another:

* **Wider:** it names the voice platforms D-14 plans connectors for, not only the one
  that is built. A prompt that says "Retell" on the day a Retell connector lands is the
  same defect as one that says the first provider's name today, and it should be red
  before that day rather than after.
* **Narrower:** it reads what leaves. Each function is rendered with `b.request.X(...)` —
  the body BAML would send, built and not sent — with the real DSL description in it, so
  a name that arrives through a template argument is caught where a walk of `baml_src/`
  would not see it.

Why it matters and is not tidiness: a pattern is written once and re-counted on calls
from any source. A model told that `ended_reasons` are one vendor's codes writes rules in
that vendor's codes, and those rules match nothing on the next source's calls.

Nothing here touches the network and nothing here measures whether the reworded prompt
makes a model behave better. That needs a model, and a model needs a shown cost and a go.
"""

from __future__ import annotations

import json
import re
from pathlib import Path

import pytest

from baml_client.sync_client import b
from graphify_brain import plan as planning

import test_vocabulary as vocabulary
from test_wire import RENDERS, declared_functions

REPO = Path(__file__).resolve().parents[2]

#: Voice-agent platforms: the one that is built and the ones "Expansion" in
#: `docs/spec.md` researches. Matched as whole words, in any case. The companies whose
#: *models* the brain calls are not here — `clients.baml` has to name those, and they are
#: not where calls come from.
PLATFORMS = [
    "vapi",
    "retell",
    "retellai",
    "elevenlabs",
    "twilio",
    "bland ai",
    "bland.ai",
    "synthflow",
    "livekit",
    "pipecat",
]


def named(text: str) -> list[str]:
    """The platforms `text` names."""
    low = text.lower()
    return [p for p in PLATFORMS if re.search(rf"(?<![a-z0-9]){re.escape(p)}(?![a-z0-9])", low)]


def rendered(function: str) -> str:
    """Everything `function` would send, as text, with the DSL the brain really passes."""
    _, kwargs = RENDERS[function]
    if "dsl" in kwargs:
        kwargs = {**kwargs, "dsl": planning.DSL}
    return json.dumps(getattr(b.request, function)(**kwargs).body.json())


def test_every_function_is_rendered():
    assert declared_functions() == set(RENDERS)


@pytest.mark.parametrize("function", sorted(RENDERS))
def test_no_prompt_names_a_platform(function: str):
    body = rendered(function)
    assert len(body) > 500, f"{function} rendered to almost nothing; the check read no prompt"
    assert named(body) == [], f"{function} tells the model about a platform"


def test_the_dsl_description_is_in_what_is_rendered():
    """The render above is only worth anything if the argument really arrives in it."""
    assert "ended_reasons" in rendered("SynthesizeRule")
    assert "The ended groups are" in rendered("PlanPattern")


def test_no_source_file_of_the_brain_names_a_platform():
    """The prompts as written, and the Python around them: comments and strings alike."""
    found = [f"{file}:{n} names {p}" for file, text in vocabulary.tree()
             for n, line in enumerate(text.splitlines(), start=1) for p in named(line)]
    assert found == []


def test_the_brain_has_no_vocabulary_exception_left():
    """The last one was a field description in `rule.baml`. A new one is a prompt or a
    module that names a provider, which is what this step says there are none of."""
    assert vocabulary.EXCEPTIONS == []


@pytest.mark.parametrize(
    "text, hit",
    [
        ("Raw Vapi ended reasons, any one of which counts.", ["vapi"]),
        ("the reasons Retell calls disconnection_reason", ["retell"]),
        ("as ElevenLabs reports it", ["elevenlabs"]),
        ("a bland answer is still an answer", []),
        ("the call was retold to a supervisor", []),
        ("VAPI_API_KEY", ["vapi"]),
    ],
)
def test_the_reader_finds_a_name_and_not_a_word_that_contains_one(text: str, hit: list[str]):
    assert named(text) == hit


# --- S-151: the rule-writer is told which words travel ---------------------------------


@pytest.mark.parametrize("function", ["SynthesizeRule", "RefineRule"])
def test_the_rule_writer_is_told_to_prefer_groups_to_raw_reasons(function: str):
    """A rule is written once and re-counted on calls from any source. A raw reason is one
    source's code; a group is the same eleven everywhere. The model that writes the rule
    is the only one that can choose between them, so it has to be told — in the
    instruction, and in the description of the DSL every function is shown."""
    body = " ".join(rendered(function).split())
    assert "ended_groups` in preference to `ended_reasons" in body or (
        "`ended_groups` before `ended_reasons`" in body
    )
    assert "means nothing on calls from another" in body


def test_the_dsl_says_what_a_raw_reason_is_to_every_function_that_reads_it():
    assert "They mean the same on every call, wherever it came from." in " ".join(planning.DSL.split())
    for function in ["PlanPattern", "ClarifyPattern", "SynthesizeRule", "RefineRule"]:
        assert "matches nothing there" in " ".join(rendered(function).split()), function
