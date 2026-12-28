"""Pipecat -> graphify. Copy this file into your bot; it needs nothing but Pipecat.

    call = Call(call_id)                                # any id that is unique per call
    pair = LLMContextAggregatorPair(context)
    worker = PipelineWorker(pipeline, observers=record_pipecat(call, pair))
    ...                                                 # when the call ends:
    call.close("client_disconnected")

Then: graphify import --org my-bot --create --file calls.jsonl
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


def record_pipecat(call, pair):
    """Wire a Call to an LLMContextAggregatorPair. Returns the observers to run with."""
    from pipecat.observers.function_call_observer import FunctionCallObserver
    from pipecat.observers.user_bot_latency_observer import UserBotLatencyObserver

    @pair.user().event_handler("on_user_turn_message_added")
    async def _user(aggregator, message):
        call.say("user", message.content)

    @pair.assistant().event_handler("on_assistant_turn_stopped")
    async def _agent(aggregator, message):
        call.say("agent", message.content)

    latency = UserBotLatencyObserver()

    @latency.event_handler("on_latency_measured")
    async def _latency(observer, seconds):
        call.latencies_ms.append(round(seconds * 1000))

    tools, asked = FunctionCallObserver(include_results=True), {}

    @tools.event_handler("on_function_call_event")
    async def _tool(observer, event):
        kind = str(event.kind.value)
        if kind in ("function_call_started", "function_call_in_progress"):
            asked[event.tool_call_id] = event.arguments
        else:  # settled. Cancelled is neither a failure nor a success: failed stays unsaid.
            failed = None if kind == "function_call_cancelled" else kind != "function_call_completed"
            call.tool(event.function_name, failed, asked.pop(event.tool_call_id, None),
                      event.error if failed else event.result)

    return [latency, tools]
