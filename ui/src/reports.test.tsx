// "Not reported by this source" (S-142).
//
// Two things are held here. The sentence comes from what the source *declared* and never
// from what the data looks like: a source that can fill a column and did not, on these
// calls, is not "not reported". And a card that cannot be drawn stays on the page saying
// why, with no plot and no zero in it.

import { afterEach, expect, test } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'

import type { Source, Stats, Totals } from './api'
import packEntries from './charts/Pack'
import { absent, absentNote, gap, sourceOf, unreported } from './reports'

afterEach(cleanup)

const full: Source = {
  provider: 'alpha',
  secrets: ['alpha'],
  catalog: true,
  reports: [
    'assistant_id', 'duration_s', 'ended_group', 'cost', 'cost_stt', 'cost_llm', 'cost_tts',
    'cost_platform', 'cost_transport', 'cost_analysis', 'llm_prompt_tokens',
    'llm_completion_tokens', 'llm_cached_tokens', 'transferred', 'tool_failures',
    'lat_turn_p50_ms', 'lat_turn_p95_ms', 'lat_model_avg_ms', 'lat_voice_avg_ms',
    'lat_transcriber_avg_ms', 'lat_endpointing_avg_ms', 'success_eval',
  ],
}

/** A telephony leg: it knows when a call was and how long, and nothing about what was
 * said, what it cost to think, or how long a turn took. */
const thin: Source = { provider: 'beta', secrets: [], catalog: false, reports: ['duration_s', 'ended_group'] }

/** Reports the turn's percentiles and none of what the turn was spent waiting on. */
const partial: Source = {
  ...full,
  provider: 'gamma',
  reports: full.reports.filter((c) => !c.endsWith('_avg_ms')),
}

const SOURCES = [full, thin, partial]

/** The telephony connector this build has (S-121), with the declaration its engine test
 * pins column for column. It reports a call, its length, how it ended and what the
 * carrier charged — and nothing an agent did. */
const carrier: Source = {
  provider: 'twilio',
  secrets: ['twilio_account_sid', 'twilio'],
  catalog: false,
  reports: [
    'phone_number_id', 'call_type', 'status', 'created_at', 'started_at', 'ended_at',
    'duration_s', 'ended_reason', 'ended_group', 'cost', 'cost_transport', 'cost_currency',
  ],
}

test('a carrier org is never drawn as an agent-analytics org', () => {
  // Nothing an agent did is reported, so each of these is a whole card saying why — not
  // an empty plot, and not a zero.
  for (const needs of [
    ['lat_turn_p50_ms', 'lat_turn_p95_ms'],
    ['lat_model_avg_ms', 'lat_voice_avg_ms', 'lat_transcriber_avg_ms', 'lat_endpointing_avg_ms'],
    ['tool_calls', 'tool_failures'],
    ['transferred'],
    ['transcript'],
    ['success_eval'],
    ['llm_prompt_tokens', 'llm_completion_tokens', 'llm_cached_tokens'],
  ]) {
    expect(gap(needs, carrier)?.all, needs.join()).toBe(true)
  }
  expect(gap(['transcript'], carrier)?.text).toBe('twilio does not report transcripts.')

  // What it does report is drawn, with the parts it cannot fill named beside it.
  expect(gap(['duration_s'], carrier)).toBeNull()
  expect(gap(['ended_group'], carrier)).toBeNull()
  expect(gap(['cost_stt', 'cost_llm', 'cost_tts', 'cost_transport'], carrier)).toEqual({
    all: false,
    text: 'twilio does not report transcriber cost, model cost or voice cost.',
  })
})

test('a source that fills every column a chart reads has nothing to say', () => {
  expect(gap(['cost_llm', 'cost_tts'], full)).toBeNull()
  expect(unreported(['cost_llm'], full)).toEqual([])
})

test('a source that fills none of them is the whole chart, with the reason', () => {
  expect(gap(['cost_llm', 'cost_tts'], thin)).toEqual({
    all: true,
    text: 'beta does not report model cost or voice cost.',
  })
})

test('a source that fills some of them is a note beside a real chart', () => {
  const g = gap(['lat_model_avg_ms', 'lat_voice_avg_ms', 'lat_turn_p50_ms'], partial)
  expect(g).toEqual({ all: false, text: 'gamma does not report model latency or voice latency.' })
})

test('a source nobody has described is not accused of anything', () => {
  // The engine has not answered, or the org is on a word it does not list. "We have not
  // been told" is not "it cannot": the chart is drawn as it always was.
  expect(gap(['cost_llm'], null)).toBeNull()
  expect(gap(['cost_llm'], sourceOf(SOURCES, 'delta'))).toBeNull()
  expect(gap(['cost_llm'], sourceOf(null, 'beta'))).toBeNull()
})

test('a mixed selection names the orgs that cannot be in the series, and only those', () => {
  const members = [
    { name: 'north', provider: 'alpha' },
    { name: 'south', provider: 'beta' },
    { name: 'east', provider: 'gamma' },
    { name: 'west', provider: 'delta' },
  ]
  const out = absent(members, SOURCES, ['lat_turn_p50_ms', 'lat_turn_p95_ms'])
  expect(out.map((a) => a.name)).toEqual(['south'])
  expect(absentNote(out)).toBe(
    'Not in this series: south (beta does not report turn latency p50 or turn latency p95).',
  )
  expect(absentNote([])).toBe('')
})

const NONE: Totals = {
  calls: 0, tool_failures: null, transfers: null, cost: null, cost_stt: null, cost_llm: null,
  cost_tts: null, cost_platform: null, cost_transport: null, cost_analysis: null,
  prompt_tokens: null, completion_tokens: null, cached_tokens: null, latency_avg: null,
  latency_model: null, latency_voice: null, latency_transcriber: null,
  latency_endpointing: null, duration_avg: null, latency_p50: null, latency_p95: null,
}

/** One bucket of calls that carried nothing but a count: what a thin source's calls and a
 * full source's unpriced calls both look like in the data. */
const STATS: Stats = {
  by_ended_group: {},
  by_ended_reason: {},
  per_bucket: [{ ...NONE, calls: 3, bucket: '2026-01-01T00:00:00Z' }],
  bucket_size: '1h',
  tool_failures_by_name: {},
  by_assistant: [],
  success_eval_counts: {},
  structured_fields: [],
  cost_other: [],
  totals: { ...NONE, calls: 3 },
}

function Pack({ source }: { source: Source | null }) {
  return (
    <>
      {packEntries(STATS, false, source).map((e) => (
        <div key={e.id} data-testid={e.id}>
          {e.node}
        </div>
      ))}
    </>
  )
}

test('the same empty numbers read differently on a source that could have sent them', () => {
  // The data is identical in both renders. Only the declaration differs, so only the
  // declaration can be what decides the words.
  render(<Pack source={thin} />)
  const cost = screen.getByTestId('cost')
  expect(cost.textContent).toContain('Not reported by this source.')
  expect(cost.textContent).toContain('beta does not report model cost')
  expect(cost.textContent).not.toMatch(/\$0|\b0\b/)
  // Duration is on its list: that chart is the ordinary one, with the ordinary words.
  expect(screen.getByTestId('duration').textContent).not.toContain('Not reported')
  cleanup()

  render(<Pack source={full} />)
  expect(screen.getByTestId('cost').textContent).not.toContain('Not reported')
  expect(screen.getByTestId('cost').textContent).toContain(
    'No cost breakdown was reported for these calls.',
  )
})

test('a chart the source half fills keeps its plot and says what is missing from it', () => {
  render(<Pack source={partial} />)
  const latency = screen.getByTestId('latency')
  expect(latency.textContent).not.toContain('Not reported by this source.')
  expect(latency.textContent).toContain(
    'gamma does not report transcriber latency, endpointing latency, model latency or voice latency.',
  )
})
