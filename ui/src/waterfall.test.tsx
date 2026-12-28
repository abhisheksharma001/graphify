// The per-turn latency waterfall (S-173).
//
// What is held here: nothing is drawn that the source did not report. A part with no
// number is no segment — not a segment of nothing; a call with no per-turn data is a
// sentence and not an empty plot; and which sentence it is comes from what the source
// declared, never from the data.

import { afterEach, expect, test } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'

import type { Source } from './api'
import { LATENCY } from './charts/Pack'
import TurnWaterfall from './TurnWaterfall'
import type { TimelineEvent } from './timeline'
import { PARTS, chart, partsNote, replies, reportsPerTurn } from './waterfall'
import type { TurnLatency } from './waterfall'

afterEach(cleanup)

/** Reports the per-turn objects and all four parts. */
const full: Source = {
  provider: 'alpha',
  secrets: ['alpha'],
  catalog: true,
  reports: [
    'turns', 'turn_latencies', 'lat_model_avg_ms', 'lat_voice_avg_ms',
    'lat_transcriber_avg_ms', 'lat_endpointing_avg_ms',
  ],
}
/** Reports a list of turn totals and nothing inside a turn. */
const totals: Source = { provider: 'beta', secrets: [], catalog: false, reports: ['turns', 'turn_latencies_ms'] }
/** A telephony leg: no latency of any kind. */
const thin: Source = { provider: 'gamma', secrets: [], catalog: false, reports: ['duration_s'] }

const turn = (t: Partial<TurnLatency>): TurnLatency => ({
  turn_ms: null,
  transcriber_ms: null,
  endpointing_ms: null,
  model_ms: null,
  voice_ms: null,
  ...t,
})

const say = (role: 'user' | 'agent', text: string, at_s: number | null = null): TimelineEvent => ({
  at_s,
  role,
  text,
  name: null,
  failed: null,
})

const bars = (c: HTMLElement) =>
  [...c.querySelectorAll('.waterfall ol > li')].map((li) => li.querySelectorAll('.wf-bar i').length)

test('the parts are the dashboard latency chart’s, in its order and its colours', () => {
  expect(PARTS.map((p) => [p.label, p.colour])).toEqual(LATENCY.map((m) => [m.label, m.colour]))
})

test('a part a turn did not report is not a segment, and a part reported as 0 is not a missing one', () => {
  const c = chart(
    [
      turn({ turn_ms: 1000, transcriber_ms: 300, model_ms: 500 }),
      turn({ turn_ms: 800, transcriber_ms: 800, model_ms: 0, voice_ms: 0, endpointing_ms: 0 }),
    ],
    [],
  )

  expect(c.rows[0].segments.map((s) => [s.label, s.ms])).toEqual([['transcriber', 300], ['model', 500]])
  expect(c.rows[0].rest).toBe(200)
  // Reported as zero: in the row, so the tooltip and the table can say "0 ms".
  expect(c.rows[1].segments.map((s) => s.ms)).toEqual([800, 0, 0, 0])
  expect(c.rows[1].rest).toBeNull()
  expect(c.parts.map((p) => p.label)).toEqual(['transcriber', 'endpointing', 'model', 'voice'])
})

test('a total is never the parts added up, and the parts are never taken out of a total', () => {
  const c = chart([turn({ model_ms: 400, voice_ms: 300 }), turn({ turn_ms: 900 })], [])

  expect(c.rows[0].total).toBeNull()
  expect(c.rows[0].rest).toBeNull()
  expect(c.rows[0].length).toBe(700)
  expect(c.rows[1].segments).toEqual([])
  expect(c.rows[1].rest).toBe(900)
})

test('parts that come to more than the total are drawn as reported, with no negative rest', () => {
  const [row] = chart([turn({ turn_ms: 500, model_ms: 400, voice_ms: 300 })], []).rows
  expect([row.rest, row.length, row.total]).toEqual([null, 700, 500])
})

test('the axis ends on a round number past the longest turn', () => {
  const c = chart([turn({ turn_ms: 6030 }), turn({ turn_ms: 3077 })], [])
  expect([c.max, c.ticks]).toEqual([8000, [0, 2000, 4000, 6000, 8000]])
})

test('turns are matched to agent lines only when the counts agree exactly', () => {
  const timeline = [
    say('agent', 'Thanks for calling.', 0.7),
    say('user', 'Can I speak with someone?', 7.3),
    say('agent', 'I can get you to someone.', 13.5),
    say('user', 'I need an estimate.', 23.8),
    { at_s: 27.3, role: 'tool_call', text: '{}', name: 'transfer', failed: null } as TimelineEvent,
    say('agent', 'Please hold.', 27.6),
  ]

  // Two latencies: the two replies to the caller, not the greeting.
  expect(replies(timeline, 2)?.map((r) => r.text)).toEqual(['I can get you to someone.', 'Please hold.'])
  // Three: every agent line.
  expect(replies(timeline, 3)?.map((r) => r.at_s)).toEqual([0.7, 13.5, 27.6])
  // Four, one, none: nothing is matched rather than something guessed.
  expect(replies(timeline, 4)).toBeNull()
  expect(replies(timeline, 1)).toBeNull()
  expect(replies([], 0)).toBeNull()
})

test('whether a source can report it at all is read off its declaration', () => {
  expect([reportsPerTurn(full), reportsPerTurn(totals), reportsPerTurn(thin), reportsPerTurn(null)]).toEqual([
    true, true, false, null,
  ])
  expect(partsNote(full)).toBe('')
  expect(partsNote(null)).toBe('')
  expect(partsNote(totals)).toBe(
    'beta does not report transcriber latency, endpointing latency, model latency or voice latency for a turn, so each turn is one bar: its total, with nothing inside it.',
  )
  const some = { ...full, reports: full.reports.filter((c) => c !== 'lat_voice_avg_ms') }
  expect(partsNote(some)).toBe('alpha does not report voice latency for a turn.')
})

test('a source that reports the parts gets them end to end, with a legend, a total at the tip and the rest in grey', () => {
  const { container } = render(
    <TurnWaterfall
      source={full}
      timeline={[]}
      turns={[
        turn({ turn_ms: 6030, transcriber_ms: 2786, endpointing_ms: 205, model_ms: 1704, voice_ms: 1292 }),
        turn({ turn_ms: 3077, transcriber_ms: 2313, endpointing_ms: 0, model_ms: 0, voice_ms: 0 }),
      ]}
    />,
  )

  // Four parts and the rest on the first turn; on the second, the one part that took
  // any time and the rest — the three reported as 0 have no width to draw.
  expect(bars(container)).toEqual([5, 2])
  expect([...container.querySelectorAll('.wf-total')].map((e) => e.textContent)).toEqual(['6030 ms', '3077 ms'])
  expect([...container.querySelectorAll('.legend span')].map((e) => e.textContent)).toEqual([
    'transcriber', 'endpointing', 'model', 'voice', 'rest of the turn',
  ])
  // The zeroes are still said, where a number can be: they were reported.
  const tip = container.querySelectorAll('.wf-tip')[1]
  expect(tip.textContent).toContain('model0 ms')
  expect(container.textContent).not.toContain('does not report')
})

test('a source that reports only totals gets one plain bar per turn, no legend, and the reason', () => {
  const { container } = render(
    <TurnWaterfall source={totals} timeline={[]} turns={[turn({ turn_ms: 900 }), turn({ turn_ms: 1500 })]} />,
  )

  expect(bars(container)).toEqual([1, 1])
  expect(container.querySelector('.legend')).toBeNull()
  expect(screen.getByText(/beta does not report transcriber latency/)).toBeTruthy()
  expect(container.textContent).not.toContain('rest of the turn')
})

test('a turn with nothing reported has no bar and a dash, not a zero', () => {
  const { container } = render(
    <TurnWaterfall source={full} timeline={[]} turns={[turn({ turn_ms: 1200, model_ms: 400 }), turn({})]} />,
  )

  expect(bars(container)).toEqual([2, 0])
  expect(container.querySelectorAll('.wf-bar').length).toBe(1)
  expect([...container.querySelectorAll('.wf-total')].map((e) => e.textContent)).toEqual(['1200 ms', '—'])
  expect(container.querySelectorAll('.waterfall ol > li')[1].textContent).not.toMatch(/\b0 ms/)
})

test('no per-turn data: the declaration decides which sentence, and neither is a plot', () => {
  const cannot = render(<TurnWaterfall source={thin} timeline={[]} turns={null} />)
  expect(cannot.container.textContent).toContain('Not reported by this source. gamma does not report latency per turn.')
  expect(cannot.container.querySelector('.waterfall')).toBeNull()
  cleanup()

  // The same nothing, on a source that could have sent it and on one nobody described.
  for (const source of [full, totals, null]) {
    const could = render(<TurnWaterfall source={source} timeline={[]} turns={null} />)
    expect(could.container.textContent).toContain('— No per-turn latency was reported for this call.')
    expect(could.container.textContent).not.toContain('Not reported by this source')
    expect(could.container.querySelector('.waterfall')).toBeNull()
    cleanup()
  }
})

test('an empty list is said to be one, and is not "not reported"', () => {
  const { container } = render(<TurnWaterfall source={totals} timeline={[]} turns={[]} />)
  expect(container.textContent).toContain('with no turns in it')
  expect(container.querySelector('.waterfall')).toBeNull()
})

test('the table twin says every number the bars do, with a dash where there is none', async () => {
  const { container } = render(
    <TurnWaterfall
      source={full}
      timeline={[say('user', 'Hello?'), say('agent', 'Hi there.', 2.5), say('user', 'Bye.'), say('agent', 'Goodbye.')]}
      turns={[turn({ turn_ms: 1000, model_ms: 600 }), turn({ voice_ms: 300 })]}
    />,
  )

  await userEvent.click(screen.getByText('Show table'))

  const cells = (tr: Element) => [...tr.querySelectorAll('th,td')].map((c) => c.textContent)
  const rows = [...container.querySelectorAll('.wf-table tr')].map(cells)
  expect(rows).toEqual([
    ['Turn', 'Before the agent said', 'model', 'voice', 'rest', 'total'],
    ['1', 'Hi there. (t+2.5s)', '600 ms', '—', '400 ms', '1000 ms'],
    ['2', 'Goodbye.', '—', '300 ms', '—', '—'],
  ])
  expect(container.textContent).toContain('matched to the transcript by position')
})

test('the table button says it is the waterfall’s, and whether the table is open (S-168)', async () => {
  render(<TurnWaterfall source={totals} timeline={[]} turns={[turn({ turn_ms: 800 })]} />)

  const toggle = screen.getByRole('button', { name: 'Show table: Latency per turn' })
  expect(toggle.getAttribute('aria-expanded')).toBe('false')

  await userEvent.click(toggle)

  expect(screen.getByRole('button', { name: 'Hide table: Latency per turn' })).toBe(toggle)
  expect(toggle.getAttribute('aria-expanded')).toBe('true')
  expect(screen.getByRole('table')).toBeTruthy()
})

test('a row is said in words, and a turn with no total is not called "not reported" (S-168)', () => {
  // "Not reported" is the page's phrase for a source that never fills a column. One turn
  // that came without a total, beside turns that have one, is a dash — and a label that is
  // read aloud says it in the tip's words instead.
  const { container } = render(
    <TurnWaterfall
      source={full}
      timeline={[]}
      turns={[turn({ turn_ms: 1000, model_ms: 600 }), turn({ voice_ms: 300 }), turn({})]}
    />,
  )

  const rows = [...container.querySelectorAll('.waterfall ol > li')]
  expect(rows.map((li) => li.getAttribute('aria-label'))).toEqual([
    'Turn 1: 1000 ms; model 600 ms, rest of the turn 400 ms',
    'Turn 2: the source gave no total; voice 300 ms',
    'Turn 3: the source gave no total',
  ])
  // Each is a stop, so the words are reachable by keyboard as the tip is.
  expect(rows.map((li) => li.getAttribute('tabindex'))).toEqual(['0', '0', '0'])
})
