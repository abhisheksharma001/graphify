// All orgs at once (S-143).
//
// What may be added across orgs and what may not. A count is added. A cost is added only
// over the orgs that reported one, and the figure says how many that was and who is
// missing — never a total that looks like it covers everyone.

import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'

import Overview, { costAcross, costs } from './Overview'
import type { Org, OrgSummary, Source } from './api'
import { rowsFor, slots } from './charts/OrgCalls'

const SOURCES: Source[] = [
  { provider: 'alpha', secrets: ['alpha'], catalog: true, reports: ['cost', 'duration_s'] },
  { provider: 'beta', secrets: [], catalog: false, reports: ['duration_s'] },
]

const summary = (
  id: number,
  name: string,
  provider: string,
  calls: number,
  cost: number | null,
  per_bucket: [string, number][] = [],
): OrgSummary => ({
  org_id: id,
  name,
  provider,
  calls,
  by_ended_group: {},
  latency_p50: null,
  latency_p95: null,
  cost,
  cost_per_minute: null,
  priced_calls: 0,
  priced_minutes: null,
  cost_other: [],
  transfers: null,
  transfer_known: 0,
  transfer_rate: null,
  newest_call: null,
  per_bucket: per_bucket.map(([bucket, n]) => ({ bucket, calls: n })),
})

const D1 = '2026-01-01T00:00:00Z'
const D2 = '2026-01-02T00:00:00Z'

const NORTH = summary(1, 'north', 'alpha', 30, 4.5, [[D1, 10], [D2, 20]])
const SOUTH = summary(2, 'south', 'alpha', 12, null, [[D2, 12]])
const EAST = summary(3, 'east', 'beta', 8, null, [[D1, 8]])
const WEST = summary(4, 'west', 'alpha', 0, null)

test('cost is summed over the orgs that reported one, and says who is not in it', () => {
  const c = costAcross([NORTH, SOUTH, EAST, WEST], SOURCES)
  expect(c.value).toBe(4.5)
  expect(c.over).toBe(1)
  expect(c.of).toBe(4)
  // South could have priced its calls and did not; east's source never prices any. West
  // had no calls, and an org with no calls is not a hole in a total.
  expect(c.note).toBe(
    'No priced call in this window: south. Not in this series: east (beta does not report cost).',
  )
})

test('a total nobody contributed to is no total, not a total of nothing', () => {
  const c = costAcross([SOUTH, EAST], SOURCES)
  expect(c.value).toBeNull()
  expect(c.over).toBe(0)
})

test('an org keeps its hue when a filter takes its neighbours away', () => {
  const order = [1, 2, 3, 4]
  const all = slots([NORTH, SOUTH, EAST], order).slots
  const some = slots([EAST], order).slots
  const hue = (list: typeof all, name: string) => list.find((s) => s.label === name)?.colour
  expect(hue(all, 'east')).toBe('var(--s-3)')
  expect(hue(some, 'east')).toBe('var(--s-3)')
})

test('past seven hues the rest share one named, counted row', () => {
  const many = Array.from({ length: 9 }, (_, i) => summary(i + 1, `org${i + 1}`, 'alpha', 2, null))
  const { slots: s } = slots(many, many.map((o) => o.org_id))
  expect(s).toHaveLength(8)
  expect(s[7]).toMatchObject({
    label: 'other orgs (org8, org9)',
    colour: 'var(--g-other)',
    total: 4,
  })
})

test('the buckets of every org are laid on one axis and add up', () => {
  const { slots: s, of } = slots([NORTH, SOUTH, EAST], [1, 2, 3])
  const rows = rowsFor([NORTH, SOUTH, EAST], of, s.map((x) => x.key))
  expect(rows.map((r) => r.total)).toEqual([18, 32])
  expect(rows[0]).toMatchObject({ 'org-1': 10, 'org-3': 8, top: 'org-3' })
  // South has no entry for the first day. It is not given a zero to carry: there is no
  // segment, and the table writes the count of none.
  expect(rows[0]['org-2']).toBeUndefined()
  expect(rows[1]).toMatchObject({ 'org-1': 20, 'org-2': 12, top: 'org-2' })
})

const org = (id: number, name: string, provider: string): Org => ({
  id,
  name,
  provider,
  keep_days: 14,
  max_calls: null,
})

beforeEach(() => {
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => ({
      ok: true,
      status: 200,
      json: async () => ({ bucket_size: '1d', orgs: [NORTH, SOUTH, EAST, WEST] }),
    })),
  )
})

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

test('the screen adds the counts, qualifies the cost, and leads into an org', async () => {
  const user = userEvent.setup()
  const opened: number[] = []
  render(
    <Overview
      orgs={[org(1, 'north', 'alpha'), org(2, 'south', 'alpha'), org(3, 'east', 'beta'), org(4, 'west', 'alpha')]}
      sources={SOURCES}
      onOpen={(id) => opened.push(id)}
      onError={(e) => { throw e }}
    />,
  )

  const tile = async (label: string) =>
    (await screen.findByText(label, { selector: '.tile-label' })).closest('.tile')?.textContent ?? ''
  expect(await tile('Orgs')).toContain('4')
  expect(await tile('Calls, last 7d')).toContain('50')
  expect(await tile('Calls, last 7d')).toContain('3 of 4 orgs had calls')
  const cost = await tile('Cost in US dollars, last 7d')
  expect(cost).toContain('$4.50')
  expect(cost).toContain('over 1 of 4 orgs.')
  expect(cost).toContain('east (beta does not report cost)')

  // The table: a dash where an org could have said, words where it never can.
  const row = (name: string) =>
    screen.getByRole('button', { name }).closest('tr')?.textContent ?? ''
  expect(row('south')).toContain('—')
  expect(row('east')).toContain('not reported')
  expect(row('north')).toContain('60.0%')

  await user.click(screen.getByRole('button', { name: 'east' }))
  expect(opened).toEqual([3])
})

// --- S-144: money that can be compared --------------------------------------------------

const euros = (cost: number, calls = 1) => ({
  currency: 'EUR',
  calls,
  cost,
  cost_per_minute: null,
  priced_calls: 0,
  priced_minutes: null,
})

test('an org charged in another unit is not in the dollar total, and is named with its own', () => {
  const abroad = { ...summary(5, 'abroad', 'alpha', 9, null), cost_other: [euros(7.5, 9)] }
  const c = costAcross([NORTH, abroad], SOURCES)

  // 4.50 dollars and 7.50 euros are not 12 of anything.
  expect(c.value).toBe(4.5)
  expect(c.over).toBe(1)
  expect(c.note).toBe('In another unit, so not added and not converted: abroad (7.50 EUR).')
  // It was priced. Saying it was not would be a second wrong thing about one org.
  expect(c.note).not.toContain('No priced call')
})

test('an org charged in two units shows both and adds neither to the other', () => {
  const both = { cost: 2, cost_other: [euros(3), { ...euros(1200), currency: 'credits' }] }
  expect(costs(both)).toEqual(['$2.00', '3.00 EUR', '1,200 credits'])
  expect(costs({ cost: null, cost_other: [] })).toEqual([])
})

test('only euros anywhere is no dollar total at all', () => {
  const abroad = { ...summary(5, 'abroad', 'alpha', 9, null), cost_other: [euros(7.5, 9)] }
  expect(costAcross([abroad], SOURCES).value).toBeNull()
})
