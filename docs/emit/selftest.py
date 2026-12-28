"""Drive the three emit helpers with stand-ins for each framework and print what they
write. `engine/tests/emit.rs` runs this and imports the output, so a helper that writes a
line graphify refuses fails the engine's own suite.

Standard library only: no framework is installed to run this. The stand-ins below have the
shape of the real objects as read in pipecat-ai 1.19.0, livekit-agents 1.9.7 and
openai 3.76.1 (see README.md) and nothing more; they prove what the helpers write, not
that a framework still calls them the same way.
"""

import asyncio
import importlib.util
import os
import sys
import tempfile
import types
from enum import Enum

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(tempfile.mkdtemp(), "calls.jsonl")


def load(name):
    spec = importlib.util.spec_from_file_location(name, os.path.join(HERE, name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class Emitter:
    """Pipecat's `event_handler` decorator and LiveKit's `on`, and a way to fire them."""

    def __init__(self, **kwargs):
        self.handlers = {}

    def event_handler(self, name):
        return lambda fn: self.handlers.setdefault(name, fn)

    on = event_handler

    def fire(self, name, *args):
        result = self.handlers[name](*args)
        if asyncio.iscoroutine(result):
            asyncio.run(result)


def ns(**kwargs):
    return types.SimpleNamespace(**kwargs)


def pipecat():
    for path, cls in [("pipecat.observers.function_call_observer", "FunctionCallObserver"),
                      ("pipecat.observers.user_bot_latency_observer", "UserBotLatencyObserver")]:
        sys.modules[path] = types.ModuleType(path)
        setattr(sys.modules[path], cls, Emitter)
    helper = load("pipecat_emit")
    user, assistant = Emitter(), Emitter()
    pair = ns(user=lambda: user, assistant=lambda: assistant)
    call = helper.Call("pipecat-1", OUT)
    latency, tools = helper.record_pipecat(call, pair)

    def moment(kind, call_id, **rest):
        fields = dict(kind=Enum("Kind", {"K": kind}).K, function_name="lookupBooking",
                      tool_call_id=call_id, arguments=None, result=None, error=None)
        tools.fire("on_function_call_event", tools, ns(**{**fields, **rest}))

    user.fire("on_user_turn_message_added", user, ns(content="I need to speak to a person."))
    moment("function_call_started", "t1", arguments={"ref": "A1"})
    moment("function_call_in_progress", "t1", arguments={"ref": "A1"})
    moment("function_call_completed", "t1", result={"found": True})
    moment("function_call_in_progress", "t2", arguments={"ref": "B2"})
    moment("function_call_failed", "t2", error="slot taken")
    moment("function_call_in_progress", "t3")
    moment("function_call_cancelled", "t3")
    latency.fire("on_latency_measured", latency, 0.75)
    assistant.fire("on_assistant_turn_stopped", assistant, ns(content="Putting you through."))
    assistant.fire("on_assistant_turn_stopped", assistant, ns(content=""))  # interrupted at once
    call.close("client_disconnected", "customer")
    call.close("client_disconnected")  # a second close writes nothing


def livekit():
    helper = load("livekit_emit")
    session = Emitter()
    helper.record_livekit(helper.Call("livekit-1", OUT), session)

    def message(role, text, **metrics):
        item = ns(type="message", role=role, text_content=text, metrics=metrics)
        session.fire("conversation_item_added", ns(item=item))

    message("user", "I need to speak to a person.", transcription_delay=0.2)
    message("assistant", "Putting you through.", e2e_latency=0.9)
    message("system", "You are a receptionist.")
    session.fire("conversation_item_added", ns(item=ns(type="agent_handoff")))
    pairs = [(ns(name="transferCall", arguments='{"to": "front-desk"}'),
              ns(is_error=True, output="no answer"))]
    session.fire("function_tools_executed", ns(zipped=lambda: pairs))
    session.fire("close", ns(reason=Enum("CloseReason", {"R": "participant_disconnected"}).R))


def openai_realtime():
    helper = load("openai_realtime_emit")
    call = helper.Call("realtime-1", OUT)
    for event in [
        ns(type="session.created"),
        ns(type="response.output_audio.delta"),  # a greeting: nobody was waiting
        ns(type="response.output_audio_transcript.done", transcript="How can I help?"),
        ns(type="input_audio_buffer.speech_stopped"),
        ns(type="conversation.item.input_audio_transcription.completed",
           transcript="I need to speak to a person."),
        ns(type="response.output_audio.delta"),
        ns(type="response.output_audio.delta"),
        ns(type="response.function_call_arguments.done", name="transferCall",
           arguments='{"to": "front-desk"}'),
        ns(type="response.done"),
    ]:
        helper.record_openai_realtime(call, event)
    call.close("socket_closed")

    # A session that ended before anybody spoke: nothing said, nothing measured.
    helper.Call("realtime-silent", OUT).close()


pipecat()
livekit()
openai_realtime()
sys.stdout.write(open(OUT, encoding="utf-8").read())
