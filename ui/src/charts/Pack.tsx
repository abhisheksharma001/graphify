// The rest of the dashboard: everything `/api/stats` answers directly.
//
// A list of cards rather than one component, because the reader chooses which of them are
// drawn and in what order. What each card *is* stays here; where it goes is `Dashboard`'s.
//
// Unlike the ended-group stack, none of these needs the call list. Each is a field the
// engine already aggregates over the selection the filter bar chose, so the whole pack is
// drawn from the one `/api/stats` response the loader already has.
//
// Where a chart stacks components under a total, the components are what the total is
// made of — a provider bills the cost slices separately and they add up to `cost`, and it
// reports the latency components separately and they add up to the average turn. Nothing
// here puts two different scales on one chart.

import type { Source, Stats } from '../api'
import Bucketed from './Bucketed'
import type { Measure } from './Bucketed'
import { reported } from './entry'
import type { Entry } from './entry'
import Ranked from './Ranked'
import type { Item } from './Ranked'
import { count, millis, money, seconds, tokens } from '../format'
import { otherNote } from '../money'

/** Cost, bottom of the stack to top. Slots from the series palette in a fixed order, so a
 * selection with no analysis cost never repaints the slices that are there. */
const COST: Measure[] = [
  { field: 'cost_llm', label: 'llm', colour: 'var(--s-1)' },
  { field: 'cost_tts', label: 'tts', colour: 'var(--s-2)' },
  { field: 'cost_stt', label: 'stt', colour: 'var(--s-3)' },
  { field: 'cost_platform', label: 'platform fee', colour: 'var(--s-4)' },
  { field: 'cost_transport', label: 'transport', colour: 'var(--s-5)' },
  { field: 'cost_analysis', label: 'analysis', colour: 'var(--s-6)' },
]

const TOKENS: Measure[] = [
  { field: 'prompt_tokens', label: 'prompt', colour: 'var(--s-1)' },
  { field: 'completion_tokens', label: 'completion', colour: 'var(--s-2)' },
  { field: 'cached_tokens', label: 'cached', colour: 'var(--s-3)' },
]

/** The four things a turn is spent waiting on, in the order they happen: the caller stops
 * talking, the transcriber finishes, the model answers, the voice speaks. */
export const LATENCY: Measure[] = [
  { field: 'latency_transcriber', label: 'transcriber', colour: 'var(--s-1)' },
  { field: 'latency_endpointing', label: 'endpointing', colour: 'var(--s-2)' },
  { field: 'latency_model', label: 'model', colour: 'var(--s-3)' },
  { field: 'latency_voice', label: 'voice', colour: 'var(--s-4)' },
]

/** Drawn over the stack, in the same milliseconds. They are percentiles of the turn, not
 * of any component, so they sit above the bars rather than inside them. */
const PERCENTILES: Measure[] = [
  { field: 'latency_p50', label: 'p50', colour: 'var(--s-6)' },
  { field: 'latency_p95', label: 'p95', colour: 'var(--s-7)' },
]

/** The `calls` column behind each field of `Totals` the pack draws. A chart's `needs` is
 * read off the measures it was already given, so a chart and its "not reported" cannot
 * come to be about different columns. */
const COLUMN: Partial<Record<Measure['field'], string>> = {
  cost_llm: 'cost_llm',
  cost_tts: 'cost_tts',
  cost_stt: 'cost_stt',
  cost_platform: 'cost_platform',
  cost_transport: 'cost_transport',
  cost_analysis: 'cost_analysis',
  prompt_tokens: 'llm_prompt_tokens',
  completion_tokens: 'llm_completion_tokens',
  cached_tokens: 'llm_cached_tokens',
  latency_transcriber: 'lat_transcriber_avg_ms',
  latency_endpointing: 'lat_endpointing_avg_ms',
  latency_model: 'lat_model_avg_ms',
  latency_voice: 'lat_voice_avg_ms',
  latency_p50: 'lat_turn_p50_ms',
  latency_p95: 'lat_turn_p95_ms',
}

const columns = (...measures: Measure[]) =>
  measures.map((m) => COLUMN[m.field]).filter((c) => c !== undefined)

export default function packEntries(
  stats: Stats,
  stale: boolean,
  /** The source the org is on, as the engine described it; null when it has not. */
  source: Source | null,
): Entry[] {
  const buckets = stats.per_bucket
  /** The measures this source can fill. One it never will is not given a legend entry
   * and an empty column of the table: the note under the chart is where it is named. A
   * source nobody has described keeps them all. */
  const can = (measures: Measure[]) =>
    measures.filter((m) => {
      const column = COLUMN[m.field]
      return !source || column === undefined || source.reports.includes(column)
    })
  const card = (
    id: string,
    title: string,
    needs: string[],
    node: Parameters<typeof reported>[5],
  ) => reported(id, title, needs, source, stale, node)
  const size = stats.bucket_size

  const failures: Item[] = Object.entries(stats.tool_failures_by_name).map(
    ([name, value]) => ({ name, value }),
  )

  // An assistant the engine has never fetched a name for is still a real assistant with
  // real calls; it is labelled by the id it does have, not hidden.
  const assistants: Item[] = stats.by_assistant.map((a) => ({
    name: a.name ?? a.assistant_id ?? 'no assistant',
    value: a.calls,
  }))

  return [
    card('tool_failures', 'Tool failures by tool', ['tool_failures'], (title, note) => (
      <Ranked
        title={title}
        note={note}
        sub="Failed tool calls across the selection."
        items={failures}
        unit="failures"
        stale={stale}
        empty="No tool call failed in this range."
      />
    )),

    card('assistants', 'Calls per assistant', ['assistant_id'], (title, note) => (
      <Ranked
        title={title}
        note={note}
        items={assistants}
        unit="calls"
        stale={stale}
        empty="No calls in this range."
      />
    )),

    card('tool_failures_over_time', 'Tool failures over time', ['tool_failures'], (title, note) => (
      <Bucketed
        title={title}
        note={note}
        buckets={buckets}
        bucketSize={size}
        stale={stale}
        lines={[{ field: 'tool_failures', label: 'failures', colour: 'var(--s-1)' }]}
        format={count}
      />
    )),

    card('transfers', 'Transfers over time', ['transferred'], (title, note) => (
      <Bucketed
        title={title}
        note={note}
        buckets={buckets}
        bucketSize={size}
        stale={stale}
        lines={[{ field: 'transfers', label: 'transfers', colour: 'var(--s-2)' }]}
        format={count}
      />
    )),

    card('cost', 'Cost', columns(...COST), (title, note) => (
      <Bucketed
        title={title}
        /* The chart is a dollar chart. Whatever these calls cost in another unit is said
         * under it, in that unit, and is in none of the bars (S-144). */
        note={[note, otherNote(stats.cost_other)].filter(Boolean).join(' ') || undefined}
        sub="What each bucket was billed for. The slices add up to its cost."
        buckets={buckets}
        bucketSize={size}
        stale={stale}
        stack={can(COST)}
        format={money}
        /* A selection can have a cost and no breakdown of it — the total is one field and
         * the slices are six others. Saying so is the difference between "this cost
         * nothing" and "the provider did not say what this was spent on". */
        empty={
          /* Billed, but in another unit: "no breakdown was reported" would be untrue. The
           * note under the plot says what they cost and in what. */
          stats.cost_other.length > 0
            ? 'None of these calls was billed in US dollars.'
            : 'No cost breakdown was reported for these calls.'
        }
      />
    )),

    card('latency', 'Turn latency', columns(...LATENCY, ...PERCENTILES), (title, note) => (
      <Bucketed
        title={title}
        note={note}
        sub="Bars are the average turn, split by what it waited on; the lines are the p50 and p95 of the turn itself."
        buckets={buckets}
        bucketSize={size}
        stale={stale}
        stack={can(LATENCY)}
        lines={can(PERCENTILES)}
        format={millis}
      />
    )),

    card('tokens', 'Tokens', columns(...TOKENS), (title, note) => (
      <Bucketed
        title={title}
        note={note}
        sub="Summed over the calls in each bucket."
        buckets={buckets}
        bucketSize={size}
        stale={stale}
        stack={can(TOKENS)}
        format={tokens}
      />
    )),

    card('duration', 'Call duration', ['duration_s'], (title, note) => (
      <Bucketed
        title={title}
        note={note}
        sub="Averaged over the calls that ended. One still running has no duration to average in."
        buckets={buckets}
        bucketSize={size}
        stale={stale}
        lines={[{ field: 'duration_avg', label: 'average', colour: 'var(--s-4)' }]}
        format={seconds}
      />
    )),
  ]
}
