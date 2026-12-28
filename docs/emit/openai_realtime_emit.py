"""OpenAI Realtime -> graphify. Copy this file into the app that holds the socket.

    call = Call(session_id)
    async with client.realtime.connect(model=...) as connection:
        async for event in connection:
            record_openai_realtime(call, event)
            ...                                         # your own handling
    call.close("socket_closed")

The user's words arrive only if the session has input audio transcription turned on.
Then: graphify import --org my-app --create --file calls.jsonl
"""
import json
import time
from datetime import datetime, timezone


def _iso(t):
    return datetime.fromtimestamp(t, timezone.utc).isoformat(timespec="milliseconds")


class Call:
    """One call, appended to `path` as one graphify.call/v1 line when it closes."""

    def __init__(self, call_id, path="calls.jsonl"):
        self.path, self.t0, self.closed = path, time.time(), False
        self.turns, self.latencies_ms, self.tools = [], [], []
        self.rec = {"schema": "graphify.call/v1", "id": str(call_id),
                    "created_at": _iso(self.t0), "started_at": _iso(self.t0)}

    def say(self, role, text):  # role: "user" or "agent"
        if text:
            self.turns.append({"role": role, "text": text})

    def tool(self, name, failed=None, arguments=None, result=None):
        if result is not None and not isinstance(result, str):
            result = json.dumps(result, default=str)
        call = {"name": name, "seconds_from_start": round(time.time() - self.t0, 3),
                "failed": failed, "arguments": arguments, "result": result}
        self.tools.append({k: v for k, v in call.items() if v is not None})

    def close(self, ended_reason=None, ended_group=None):
        if self.closed:
            return
        end, self.closed = time.time(), True
        said = {"ended_at": _iso(end), "duration_s": round(end - self.t0, 3),
                "ended_reason": ended_reason, "ended_group": ended_group,
                "turns": self.turns, "turn_latencies_ms": self.latencies_ms}
        # What nobody measured is left out, not written as 0 or as an empty list.
        self.rec.update({k: v for k, v in said.items() if v not in (None, [])})
        self.rec["tool_calls"] = self.tools  # [] is true here: this app saw every tool call
        with open(self.path, "a", encoding="utf-8") as f:
            f.write(json.dumps(self.rec) + "\n")


def record_openai_realtime(call, event):
    """Feed every server event to this. It keeps what a call record can hold."""
    kind = event.type
    if kind == "conversation.item.input_audio_transcription.completed":
        call.say("user", event.transcript)
    elif kind == "response.output_audio_transcript.done":
        call.say("agent", event.transcript)
    elif kind == "input_audio_buffer.speech_stopped":
        call.waiting_since = time.time()
    elif kind == "response.output_audio.delta" and getattr(call, "waiting_since", None):
        call.latencies_ms.append(round((time.time() - call.waiting_since) * 1000))
        call.waiting_since = None
    elif kind == "response.function_call_arguments.done":
        # The model asked; your code runs the tool. Whether it failed is known only there,
        # so it is left unsaid here. To say it, call call.tool(name, failed=...) where you
        # run the tool, and delete this branch.
        call.tool(event.name, arguments=event.arguments)
