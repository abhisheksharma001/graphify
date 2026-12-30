# Emit helpers: calls from a framework that keeps no call log

Pipecat, LiveKit Agents and the OpenAI Realtime API have no "list my past calls"
endpoint. The only thing that ever holds a call's transcript is the app that held the
session. These three files are what that app can paste in to write each call as one line
of graphify's call record, v1 — the file `graphify import --file` reads.

| Framework | File | Wire it with |
|---|---|---|
| Pipecat | `pipecat_emit.py` | `PipelineWorker(pipeline, observers=record_pipecat(call, pair))` |
| LiveKit Agents | `livekit_emit.py` | `record_livekit(Call(ctx.job.id), session)` before `session.start` |
| OpenAI Realtime | `openai_realtime_emit.py` | `record_openai_realtime(call, event)` for every server event |

Each file is self-contained: copy one, not the folder. It imports the Python standard
library and, inside one function, the framework you already have. It is an example, not a
package — there is nothing to install and nothing to keep in step. The usage is in the
docstring at the top of each file.

    graphify import --org my-agent --create --file calls.jsonl

## What gets written

`id`, `created_at`, `started_at`, `ended_at`, `duration_s`, the conversation as `turns`,
one `turn_latencies_ms` entry per answer, each tool call with its arguments, and whatever
you pass to `call.close(ended_reason, ended_group)`.

**What the app did not see is left out of the line**, and graphify shows it as "—":

- **No cost and no token counts.** None of the three frameworks reports a price. Token
  counts are not wired up either: LiveKit's usage counters start at `0` rather than at
  "not reported", and a zero nobody measured is the one thing this format exists to
  avoid. If your app knows either, set it before `close` — `call.rec["cost"] = dollars`,
  `call.rec["llm_prompt_tokens"] = n`.
- **A tool's outcome, on OpenAI Realtime.** The model asks for a tool; your code runs it.
  The helper sees the request and not the result, so `failed` is unsaid. The comment in
  the file says where to record it instead.
- **A cancelled tool call, on Pipecat**, is neither a failure nor a success.
- **`ended_group`.** Pass one of graphify's eleven groups if you know which it is
  (`customer`, `assistant`, `llm-error`, `tts-error`, `stt-error`, `transfer-error`,
  `transport`, `timeout`, `start-error`, `other`, `unknown`). With a reason and no
  group, the import files the call under `other`.
- **No recording.** graphify stores a URL at most and never audio; these helpers write
  neither.

## Things to know

- **The line is written when the call closes.** A process killed mid-call writes
  nothing. On LiveKit the session's own `close` event does it; on the other two you call
  `call.close(...)`.
- **Ids must be unique** across everything you import, not only within one file.
- **OpenAI Realtime transcribes the caller asynchronously**, so the user's words can
  arrive after the agent's answer to them. Turns are written in the order they arrived.
  The caller's words arrive at all only if the session has input audio transcription on.
- **The file holds what your callers said.** It is written next to your app and sent
  nowhere. graphify keeps an imported call for 14 days; the file is yours to delete.

## How these were checked, and how they were not

Read against, and then run once (2026-12-28) with each package's own classes —
Pipecat's real observers and aggregator pair, LiveKit's real `AgentSession` emitter and
event models, the `openai` package's real Realtime event models — at:

| Package | Version | What the helper relies on |
|---|---|---|
| `pipecat-ai` | 1.19.0 | `LLMContextAggregatorPair.user()/.assistant()`; events `on_user_turn_message_added`, `on_assistant_turn_stopped`; `UserBotLatencyObserver.on_latency_measured`; `FunctionCallObserver.on_function_call_event`; `PipelineWorker(observers=…)` |
| `livekit-agents` | 1.9.7 | `AgentSession.on`; events `conversation_item_added` (`ChatMessage.text_content`, `.metrics["e2e_latency"]`), `function_tools_executed` (`.zipped()`), `close` (`.reason`) |
| `openai` | 3.76.1 | event types `conversation.item.input_audio_transcription.completed`, `response.output_audio_transcript.done`, `input_audio_buffer.speech_stopped`, `response.output_audio.delta`, `response.function_call_arguments.done` |

**Not checked: a live call.** No audio went through any of them and no account was used.
On an older or newer version an event may be named differently; the wiring function in
each file is short enough to read against your version.

What is tested on every run of the engine's suite is the other half: `selftest.py`
drives the helpers with stand-ins and `engine/tests/emit.rs` imports what they write, so
a helper cannot drift into writing a line graphify refuses, or a zero it did not measure.
