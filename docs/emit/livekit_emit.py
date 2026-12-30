"""LiveKit Agents -> graphify. Copy this file into your agent; it needs nothing but LiveKit.

    session = AgentSession(...)
    record_livekit(Call(ctx.job.id), session)           # before session.start(...)

The line is written when the session closes.
Then: graphify import --org my-agent --create --file calls.jsonl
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


def record_livekit(call, session):
    """Wire a Call to an AgentSession. The session's own close writes the line."""

    @session.on("conversation_item_added")
    def _item(event):
        item = event.item
        if getattr(item, "type", None) != "message" or item.role not in ("user", "assistant"):
            return
        call.say("user" if item.role == "user" else "agent", item.text_content)
        seconds = item.metrics.get("e2e_latency")  # on assistant messages, when measured
        if seconds is not None:
            call.latencies_ms.append(round(seconds * 1000))

    @session.on("function_tools_executed")
    def _tools(event):
        for asked, answer in event.zipped():
            call.tool(asked.name, answer.is_error, asked.arguments, answer.output)

    @session.on("close")
    def _close(event):
        call.close(event.reason.value)

    return call
