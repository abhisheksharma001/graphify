// A date nobody can read (S-180).
//
// `Intl.DateTimeFormat.format` throws on an invalid date, and a throw while a table is
// being drawn takes the whole screen with it: one call stored with a leap second for a
// date blanked the calls table, the drawer and the overview for its org. The engine no
// longer stores such a date, and removes the ones it holds at the next purge; until that
// has run, the page has to draw the row. It draws the dash, which is what a date the
// dashboard cannot state has always been.

import { afterEach, expect, test } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'

import CallTable from './CallTable'
import type { Call } from './api'
import { DASH, full, when } from './format'

afterEach(cleanup)

/** A second that exists in RFC 3339 and not in a JavaScript `Date`. */
const LEAP = '2019-06-30T23:59:60.000Z'
const FINE = '2026-12-27T10:00:00.000Z'

const call = (id: string, created_at: string | null): Call => ({
  id,
  org_id: 1,
  provider: 'file',
  created_at,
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

test('a date that cannot be read is a dash, and one that can is still the date', () => {
  expect(when(null)).toBe(DASH)
  expect(when(undefined)).toBe(DASH)
  expect(when('')).toBe(DASH)
  expect(when(LEAP)).toBe(DASH)
  expect(when('yesterday')).toBe(DASH)
  expect(when(FINE)).toBe(full.format(new Date(FINE)))
  // Whatever a runtime makes of a five-digit year, it is not an exception.
  expect(() => when('+10000-01-01T23:58:59.000Z')).not.toThrow()
})

test('the formatter this replaces does throw, which is why it is not called on a stored date', () => {
  expect(() => full.format(new Date(LEAP))).toThrow(RangeError)
})

test('the calls table draws a row whose date cannot be read, and the rows beside it', () => {
  render(
    <CallTable
      rows={[call('fine', FINE), call('leap', LEAP), call('undated', null)]}
      selection={[]}
      sources={null}
      stale={false}
      onError={(e) => {
        throw e
      }}
    />,
  )

  // The header and all three calls: one bad date did not cost the other two their rows.
  expect(screen.getAllByRole('row')).toHaveLength(4)
  expect(screen.getByRole('button', { name: full.format(new Date(FINE)) })).toBeTruthy()
  // The unreadable date and the missing one are both the dash; neither is a made-up date.
  expect(screen.getAllByRole('button', { name: DASH })).toHaveLength(2)
})
