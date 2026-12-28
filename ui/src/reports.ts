// What a source cannot report, and how a chart says so (S-142).
//
// Every source declares the columns of a call it can fill (`/api/sources`, S-108). A
// column that is not on that list is absent from every call the source will ever send —
// which is a different fact from a call that happened to carry nothing, and the only one
// that can be said before a single call has arrived. This file turns the declaration into
// the sentence a chart shows instead of an empty plot.
//
// Nothing here looks at the data. A column is "not reported" because the source said so,
// never because the values on screen happen to be empty: an empty column on a source that
// can fill it means these calls did not carry one, and the charts already have words for
// that.

import type { Source } from './api'

/** What each column is called in a sentence. A column with no entry is called by its own
 * name, which is at least true. */
const LABELS: Record<string, string> = {
  assistant_id: 'the assistant',
  duration_s: 'call duration',
  ended_reason: 'why a call ended',
  ended_group: 'why a call ended',
  cost: 'cost',
  cost_stt: 'transcriber cost',
  cost_llm: 'model cost',
  cost_tts: 'voice cost',
  cost_platform: 'the platform fee',
  cost_transport: 'transport cost',
  cost_analysis: 'analysis cost',
  llm_prompt_tokens: 'prompt tokens',
  llm_completion_tokens: 'completion tokens',
  llm_cached_tokens: 'cached tokens',
  transferred: 'transfers',
  tool_calls: 'tool calls',
  tool_failures: 'tool failures',
  lat_turn_avg_ms: 'average turn latency',
  lat_turn_p50_ms: 'turn latency p50',
  lat_turn_p95_ms: 'turn latency p95',
  lat_model_avg_ms: 'model latency',
  lat_voice_avg_ms: 'voice latency',
  lat_transcriber_avg_ms: 'transcriber latency',
  lat_endpointing_avg_ms: 'endpointing latency',
  success_eval: 'a success evaluation',
  structured: 'structured data',
  transcript: 'transcripts',
}

export const label = (column: string) => LABELS[column] ?? column

/** "a", "a or b", "a, b or c". "Or", because the sentence is a denial. */
function either(words: string[]): string {
  const unique = [...new Set(words)]
  if (unique.length <= 1) return unique.join('')
  return `${unique.slice(0, -1).join(', ')} or ${unique[unique.length - 1]}`
}

/** The source an org is on, as the engine described it. Null when the engine has not
 * answered yet or does not know the word — and then nothing below claims anything. */
export function sourceOf(sources: Source[] | null, provider: string | null): Source | null {
  return sources?.find((s) => s.provider === provider) ?? null
}

/** The columns among `needs` this source never fills. Empty when the source is not known:
 * "we have not been told" must not be drawn as "it cannot". */
export function unreported(needs: string[], source: Source | null): string[] {
  if (!source) return []
  return needs.filter((column) => !source.reports.includes(column))
}

/** What a chart over `needs` has to say about one source.
 *
 * `all` is the whole chart: the source fills none of what it draws, so there is nothing
 * to plot and the card says why instead. Otherwise some of the chart is real and the
 * sentence goes beside it, naming the series that will never appear. Null is the common
 * case — the source reports everything the chart reads. */
export type Gap = { all: boolean; text: string }

export function gap(needs: string[], source: Source | null): Gap | null {
  const missing = unreported(needs, source)
  if (!source || missing.length === 0) return null
  return {
    all: missing.length === needs.length,
    text: `${source.provider} does not report ${either(missing.map(label))}.`,
  }
}

/** An org as a selection across orgs sees it: a name and the source it is on. */
export type Member = { name: string; provider: string | null }

/** Which orgs of a mixed selection cannot be in a series over `needs`, and why.
 *
 * An org is out only when its source fills *none* of the columns — one that fills some
 * has a value to show. The caller leaves these orgs out of the series and out of any
 * figure taken across orgs: an average over orgs that cannot report would be an average
 * over fewer orgs than it claims to be about. */
export type Absent = { name: string; text: string }

export function absent(
  members: Member[],
  sources: Source[] | null,
  needs: string[],
  /** `'each'` for a figure made of all its columns at once — a rate has a numerator and a
   * denominator, and a source that fills one of them cannot have the rate. The default is
   * a series that can be drawn from any one of them. */
  needing: 'any' | 'each' = 'any',
): Absent[] {
  const out: Absent[] = []
  for (const m of members) {
    const g = gap(needs, sourceOf(sources, m.provider))
    if (g && (g.all || needing === 'each')) out.push({ name: m.name, text: g.text })
  }
  return out
}

/** The line under a chart that spans orgs. Empty when every org is in the series. */
export function absentNote(list: Absent[]): string {
  if (list.length === 0) return ''
  return `Not in this series: ${list.map((a) => `${a.name} (${a.text.replace(/\.$/, '')})`).join('; ')}.`
}
