// What happened on a call, as the engine hands it over (S-110).
//
// One shape for every source: the engine writes it, and this file is the only place the
// browser takes it apart. Nothing here knows what a provider's transcript looks like —
// the drawer used to parse `Speaker: line` rows itself, which was one provider's format
// read in a second place.

/** Who or what an event is. The engine's five words, and no others. */
export type Role = 'user' | 'agent' | 'tool_call' | 'tool_result' | 'system'

/** One thing that happened. Every field but the role is nullable, and null means the
 * source did not report it: a tool call with `failed: null` is one nobody knows the
 * outcome of, which is not one that worked. */
export type TimelineEvent = {
  at_s: number | null
  role: Role
  text: string | null
  name: string | null
  failed: boolean | null
}

/** A line somebody said, for the transcript. */
export type Line = { role: 'user' | 'agent' | 'system'; text: string }

/** What the drawer calls each speaker. The role is ours, so the word is too. */
export const SPEAKER: Record<Line['role'], string> = {
  user: 'User',
  agent: 'Agent',
  system: 'System',
}

/** The speech on a timeline, in order. An event with nothing said is not a line. */
export function lines(timeline: TimelineEvent[]): Line[] {
  const out: Line[] = []
  for (const e of timeline) {
    if (e.role !== 'user' && e.role !== 'agent' && e.role !== 'system') continue
    if (e.text === null || e.text.trim() === '') continue
    out.push({ role: e.role, text: e.text })
  }
  return out
}

/** One tool invocation: the call, and its result when one came back. */
export type Invocation = {
  name: string | null
  at_s: number | null
  /** Whether it failed. Null when nobody reported an outcome — never read as "worked". */
  failed: boolean | null
  arguments: string | null
  result: string | null
}

/** The tool calls on a timeline, each with its result.
 *
 * A result belongs to the earliest call of the same name that is still waiting for one,
 * which is the only pairing the five keys allow: an event carries a tool's name and not
 * an id. A result with no call before it is shown on its own rather than dropped — it
 * happened, and a failure with nothing to hang it on is still a failure. */
export function invocations(timeline: TimelineEvent[]): Invocation[] {
  const out: Invocation[] = []
  const waiting: Invocation[] = []
  for (const e of timeline) {
    if (e.role === 'tool_call') {
      const call = { name: e.name, at_s: e.at_s, failed: e.failed, arguments: e.text, result: null }
      out.push(call)
      waiting.push(call)
    } else if (e.role === 'tool_result') {
      const i = waiting.findIndex((c) => c.name === e.name)
      if (i === -1) {
        out.push({ name: e.name, at_s: e.at_s, failed: e.failed, arguments: null, result: e.text })
        continue
      }
      const [call] = waiting.splice(i, 1)
      call.result = e.text
      // The result knows the outcome when the call did not.
      if (call.failed === null) call.failed = e.failed
    }
  }
  return out
}
