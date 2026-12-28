// What a change of filter came to, said (S-168).
//
// The filter bar changes what is on the page and nothing else: no screen opens, no focus
// moves. A reader looking at the page sees the table change under the bar. A reader who is
// not looking is owed the one sentence that says what the change came to — how many calls
// the selection now holds — as a status, which is announced when its words change.
//
// The table is rendered on its own. Nothing is fetched: the rows are handed to it.

import { afterEach, expect, test } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'

import CallTable from './CallTable'
import type { Call } from './api'

afterEach(cleanup)

const call = (id: string): Call => ({
  id,
  org_id: 1,
  provider: 'alpha',
  created_at: '2026-01-01T10:00:00Z',
  assistant_id: null,
  assistant_name: null,
  duration_s: null,
  ended_reason: null,
  ended_group: null,
  cost: null,
  cost_currency: null,
  transferred: null,
  tool_calls: null,
  tool_failures: null,
  turns: null,
  lat_turn_p50_ms: null,
  lat_turn_p95_ms: null,
  success_eval: null,
  summary: null,
  evidence: null,
})

const table = (rows: Call[]) => (
  <CallTable rows={rows} selection={[]} sources={null} stale={false} onError={() => {}} />
)

test('how many calls the selection holds is a status, and follows the selection', () => {
  const { rerender } = render(table([call('a'), call('b'), call('c')]))

  // One status in the card, and it is the count — not the instruction that follows it,
  // which would be read out again on every change of filter.
  const said = screen.getByRole('status')
  expect(said.textContent).toBe('3 calls in this selection')
  expect(said.closest('p')?.textContent).toBe(
    '3 calls in this selection, newest first. Open one for its transcript and its tool calls.',
  )

  // The same node says the next answer: a status is heard when its words change.
  rerender(table([call('a')]))
  expect(screen.getByRole('status')).toBe(said)
  expect(said.textContent).toBe('1 call in this selection')

  rerender(table([]))
  expect(said.textContent).toBe('0 calls in this selection')
})
