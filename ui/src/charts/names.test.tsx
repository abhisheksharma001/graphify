// Every plot says what it is (S-168).
//
// The charting library makes each plot a stop for the arrow keys: `role="application"` and
// a tab index. It does not name it, so a reader arriving by Tab heard "application" — a
// dozen times down the dashboard — and had to leave the plot to find out which one it was.
// Each chart hands its own card title to the plot as its name.
//
// jsdom lays nothing out, so a chart given no size draws nothing at all. The two stubs
// below give it one; what is asserted is the name on the plot and nothing about its marks.

import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'

import type { OrgSummary } from '../api'
import type { Chart } from '../series'
import Bucketed from './Bucketed'
import EndedGroups from './EndedGroups'
import OrgBars from './OrgBars'
import OrgCalls from './OrgCalls'
import OrgEnded from './OrgEnded'
import Ranked from './Ranked'

const BOX = { width: 600, height: 240, top: 0, left: 0, right: 600, bottom: 240, x: 0, y: 0 }

beforeEach(() => {
  class Sized {
    private readonly seen: ResizeObserverCallback
    constructor(seen: ResizeObserverCallback) {
      this.seen = seen
    }
    observe(target: Element) {
      this.seen([{ target, contentRect: BOX } as unknown as ResizeObserverEntry], this as unknown as ResizeObserver)
    }
    unobserve() {}
    disconnect() {}
  }
  vi.stubGlobal('ResizeObserver', Sized)
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue({ ...BOX, toJSON: () => BOX })
})

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const D1 = '2026-01-01T00:00:00Z'
const D2 = '2026-01-02T00:00:00Z'

const org = (id: number, name: string, calls: number): OrgSummary => ({
  org_id: id,
  name,
  provider: 'alpha',
  calls,
  by_ended_group: { customer: calls },
  latency_p50: null,
  latency_p95: null,
  cost: null,
  cost_per_minute: null,
  priced_calls: 0,
  priced_minutes: null,
  cost_other: [],
  transfers: null,
  transfer_known: 0,
  transfer_rate: null,
  newest_call: null,
  per_bucket: [
    { bucket: D1, calls },
    { bucket: D2, calls },
  ],
})

/** The one plot on screen, by the name a reader arriving on it is told. */
const plot = (name: string) => screen.getByRole('application', { name })

test('a ranked chart is named by its card', () => {
  render(
    <Ranked
      title="Calls per assistant"
      items={[
        { name: 'front-desk', value: 3 },
        { name: 'after-hours', value: 1 },
      ]}
      unit="calls"
      stale={false}
      empty="No calls."
    />,
  )

  expect(plot('Calls per assistant').getAttribute('tabindex')).toBe('0')
  expect(screen.getAllByRole('application')).toHaveLength(1)
})

test('a chart over time is named by its card', () => {
  render(
    <Bucketed
      title="Transfers over time"
      buckets={[
        { bucket: D1, transfers: 2 },
        { bucket: D2, transfers: 5 },
      ]}
      bucketSize="1d"
      stale={false}
      stack={[{ field: 'transfers', label: 'transfers', colour: 'var(--s-1)' }]}
      format={(v) => (v === null ? '—' : String(v))}
    />,
  )

  expect(plot('Transfers over time')).toBeTruthy()
})

test('a chart of one bar per org is named by its card', () => {
  render(
    <OrgBars
      title="Transfer rate"
      rows={[
        { name: 'north', provider: 'alpha', values: { rate: 0.2 } },
        { name: 'south', provider: 'alpha', values: { rate: 0.1 } },
      ]}
      series={[{ key: 'rate', label: 'transfer rate', colour: 'var(--s-1)' }]}
      format={(v) => (v === null ? '—' : `${v}`)}
      stale={false}
    />,
  )

  expect(plot('Transfer rate')).toBeTruthy()
})

test('the two all-orgs plots are named for what their cards are headed', () => {
  const orgs = [org(1, 'north', 4), org(2, 'south', 2)]

  render(<OrgCalls orgs={orgs} order={[1, 2]} bucketSize="1d" stale={false} />)
  expect(plot('Calls by org')).toBeTruthy()
  expect(screen.getByRole('heading', { name: 'Calls by org' })).toBeTruthy()
  cleanup()

  render(<OrgEnded orgs={orgs} stale={false} />)
  expect(plot('How calls ended')).toBeTruthy()
  expect(screen.getByRole('heading', { name: 'How calls ended' })).toBeTruthy()
})

test('the ended-group chart, its plot and its table button all go by one title', () => {
  const ms = Date.parse(D1)
  // Only what this chart reads. The rest of a `Chart` is the other charts' business.
  const chart = {
    buckets: [{ ms, cost: null }],
    bucketSize: '1d',
    series: [{ group: 'customer', total: 2, counts: new Map([[ms, 2]]), reasons: new Map() }],
    rows: [],
    undated: 0,
    capped: false,
  } as unknown as Chart

  render(<EndedGroups chart={chart} stale={false} />)

  expect(screen.getByRole('heading', { name: 'Calls by ended group' })).toBeTruthy()
  expect(plot('Calls by ended group')).toBeTruthy()
  expect(screen.getByRole('button', { name: 'Show table: Calls by ended group' })).toBeTruthy()
})
