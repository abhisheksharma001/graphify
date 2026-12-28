// What each turn of a call waited on, laid out for the drawer's waterfall (S-173).
//
// The engine sends one entry per turn the source listed, every number nullable, and null
// means the source did not report it. This file decides what is drawn from that, and the
// rule is the dashboard's rule turned on one call: a part with no number is not a
// segment of width zero — it is not a segment. Nothing here adds parts up into a total
// the source did not send, or splits a total into parts it did not break down.
//
// Nothing here knows a provider. What a source can report comes from its declaration
// (`/api/sources`, S-108), and the sentence about what it cannot is built from that.

import type { Source } from './api'
import { label } from './reports'
import type { TimelineEvent } from './timeline'

/** One turn, as `GET /api/calls/{id}` sends it under `turn_latency`. */
export type TurnLatency = {
  /** The whole wait, as the source reported it. */
  turn_ms: number | null
  transcriber_ms: number | null
  endpointing_ms: number | null
  model_ms: number | null
  voice_ms: number | null
}

type PartKey = 'transcriber_ms' | 'endpointing_ms' | 'model_ms' | 'voice_ms'

/** A thing a turn is spent waiting on. */
export type Part = {
  key: PartKey
  /** The `calls` column a source declares when it reports this part. */
  column: string
  label: string
  colour: string
}

/** The four parts, in the order they happen, in the colours the dashboard's latency
 * chart already gives them: the same part is the same colour on both, and a test holds
 * the two lists together. */
export const PARTS: Part[] = [
  { key: 'transcriber_ms', column: 'lat_transcriber_avg_ms', label: 'transcriber', colour: 'var(--s-1)' },
  { key: 'endpointing_ms', column: 'lat_endpointing_avg_ms', label: 'endpointing', colour: 'var(--s-2)' },
  { key: 'model_ms', column: 'lat_model_avg_ms', label: 'model', colour: 'var(--s-3)' },
  { key: 'voice_ms', column: 'lat_voice_avg_ms', label: 'voice', colour: 'var(--s-4)' },
]

/** What a turn took beyond the parts that were reported. Neutral: it is not a fifth
 * part, it is the absence of a breakdown. */
export const REST = { label: 'rest of the turn', colour: 'var(--g-other)' }

/** The two columns a source may report latency per turn in. Declaring either is being
 * able to; declaring neither is "this source does not report it". */
export const PER_TURN = ['turn_latencies_ms', 'turn_latencies']

/** Whether a source can report latency per turn at all. Null when the source is not
 * known — which is not a no. */
export function reportsPerTurn(source: Source | null): boolean | null {
  if (!source) return null
  return PER_TURN.some((column) => source.reports.includes(column))
}

/** The sentence about the parts this source will never report, or '' when it reports all
 * four or is not known. */
export function partsNote(source: Source | null): string {
  if (!source) return ''
  const missing = PARTS.filter((p) => !source.reports.includes(p.column))
  if (missing.length === 0) return ''
  const words = missing.map((p) => label(p.column))
  const list =
    words.length === 1 ? words[0] : `${words.slice(0, -1).join(', ')} or ${words[words.length - 1]}`
  return missing.length === PARTS.length
    ? `${source.provider} does not report ${list} for a turn, so each turn is one bar: its total, with nothing inside it.`
    : `${source.provider} does not report ${list} for a turn.`
}

export type Segment = { label: string; colour: string; ms: number }

/** What the transcript says came just before a turn's wait ended. */
export type Reply = { at_s: number | null; text: string }

export type Row = {
  /** 1-based, in the order the source listed the turns. */
  n: number
  /** The source's own total. Null when it reported none — never the sum of the parts. */
  total: number | null
  /** The reported parts, in order. A part reported as 0 is here with `ms: 0`; a part
   * not reported is not here at all. */
  segments: Segment[]
  /** `total` minus the reported parts, when there is a total and it is the larger. For a
   * turn with no parts this is the whole turn. Null when there is no total to take it
   * from, or when the parts already add up to more than it. */
  rest: number | null
  /** How long the bar is: the total, or the parts end to end if they come to more. */
  length: number
  reply: Reply | null
}

export type Chart = {
  rows: Row[]
  /** The parts with a number on at least one turn, in order: the legend and the table's
   * columns. */
  parts: Part[]
  /** Whether any turn has something beyond its reported parts. */
  rest: boolean
  /** The far end of the axis, and the ticks along it. */
  max: number
  ticks: number[]
}

/** The agent lines a list of `n` turn latencies can be matched to, by position — or
 * null when the transcript does not have exactly `n` candidates, and then nothing is
 * matched at all.
 *
 * A turn latency is the wait before the agent speaks. A source lists either one per
 * reply to the caller, or one per agent line (the greeting included). When exactly one
 * of those two counts is `n` the match is by position and is said to be; when neither
 * is, a guess would put a caller's words beside a number they have nothing to do with. */
export function replies(timeline: TimelineEvent[], n: number): Reply[] | null {
  const all: Reply[] = []
  const answering: Reply[] = []
  let heard = false
  for (const e of timeline) {
    if (e.role === 'user') heard = true
    if (e.role !== 'agent' || e.text === null || e.text.trim() === '') continue
    const reply = { at_s: e.at_s, text: e.text }
    all.push(reply)
    if (heard) answering.push(reply)
    heard = false
  }
  if (n === 0) return null
  if (answering.length === n) return answering
  if (all.length === n) return all
  return null
}

/** Round up to 1, 2 or 5 times a power of ten: an axis ends on a number a person reads. */
function step(max: number): number {
  const raw = max / 4
  const pow = 10 ** Math.floor(Math.log10(raw))
  const lead = raw / pow
  return (lead <= 1 ? 1 : lead <= 2 ? 2 : lead <= 5 ? 5 : 10) * pow
}

export function chart(turns: TurnLatency[], timeline: TimelineEvent[]): Chart {
  const matched = replies(timeline, turns.length)
  const rows: Row[] = turns.map((t, i) => {
    const segments: Segment[] = []
    for (const p of PARTS) {
      const ms = t[p.key]
      if (ms !== null) segments.push({ label: p.label, colour: p.colour, ms })
    }
    const sum = segments.reduce((a, s) => a + s.ms, 0)
    const rest = t.turn_ms !== null && t.turn_ms > sum ? t.turn_ms - sum : null
    return {
      n: i + 1,
      total: t.turn_ms,
      segments,
      rest,
      length: Math.max(t.turn_ms ?? 0, sum),
      reply: matched ? matched[i] : null,
    }
  })
  const parts = PARTS.filter((p) => turns.some((t) => t[p.key] !== null))
  const longest = Math.max(0, ...rows.map((r) => r.length))
  const by = longest > 0 ? step(longest) : 0
  const max = by > 0 ? Math.ceil(longest / by) * by : 0
  const ticks: number[] = []
  for (let v = 0; by > 0 && v <= max + by / 2; v += by) ticks.push(v)
  return {
    rows,
    parts,
    // Only where there are parts to be "the rest" of. A turn with a total and no parts
    // is one bar, and one series needs no name beyond the section's own.
    rest: parts.length > 0 && rows.some((r) => r.rest !== null),
    max,
    ticks,
  }
}
