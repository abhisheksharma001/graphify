// Orgs side by side (S-141), and what the screen says about an org that cannot be in a
// series (S-142).
//
// `fetch` is stubbed and nothing above it. What is asserted is what a person reads: every
// figure beside the org it belongs to, a dash for a value that was not carried, "not
// reported" for a column a source never fills — and no zero standing in for either.

import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'

import Compare, { onDollarAxis, otherUnits, rates } from './Compare'
import type { Org, OrgSummary, Source } from './api'

const SOURCES: Source[] = [
  {
    provider: 'alpha',
    secrets: ['alpha'],
    catalog: true,
    reports: ['ended_group', 'duration_s', 'cost', 'transferred', 'lat_turn_p50_ms', 'lat_turn_p95_ms'],
  },
  // A telephony leg: when, how long, how it ended, what it cost. No turns, no transfers.
  { provider: 'beta', secrets: [], catalog: false, reports: ['ended_group', 'duration_s', 'cost'] },
  // Knows how long and nothing about money: it has half of a cost per minute.
  { provider: 'gamma', secrets: [], catalog: false, reports: ['ended_group', 'duration_s', 'transferred'] },
]

const org = (id: number, name: string, provider: string): Org => ({
  id,
  name,
  provider,
  keep_days: 14,
  max_calls: null,
})

const ORGS = [org(1, 'north', 'alpha'), org(2, 'south', 'beta'), org(3, 'east', 'gamma')]

const NOTHING = {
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
  per_bucket: [],
}

const SUMMARIES: OrgSummary[] = [
  {
    ...NOTHING,
    org_id: 1,
    name: 'north',
    provider: 'alpha',
    calls: 200,
    by_ended_group: { customer: 150, timeout: 50 },
    latency_p50: 800,
    latency_p95: 2100,
    cost: 30,
    cost_per_minute: 0.125,
    priced_calls: 180,
    priced_minutes: 240,
    // The source can say, and on these calls did not: a dash, not "not reported".
  },
  {
    ...NOTHING,
    org_id: 2,
    name: 'south',
    provider: 'beta',
    calls: 40,
    by_ended_group: { customer: 40 },
    cost: 4,
    cost_per_minute: 0.05,
    priced_calls: 40,
    priced_minutes: 80,
  },
  {
    ...NOTHING,
    org_id: 3,
    name: 'east',
    provider: 'gamma',
    calls: 10,
    by_ended_group: { assistant: 10 },
    transfers: 2,
    transfer_known: 8,
    transfer_rate: 0.25,
  },
]

let asked: string[]

beforeEach(() => {
  asked = []
  vi.stubGlobal(
    'fetch',
    vi.fn(async (url: string) => {
      asked.push(url)
      const provider = new URL(url, 'http://x').searchParams.get('provider')
      const orgs = SUMMARIES.filter((o) => !provider || o.provider === provider)
      return { ok: true, status: 200, json: async () => ({ bucket_size: '1d', orgs }) } as Response
    }),
  )
})

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const show = () =>
  render(<Compare orgs={ORGS} sources={SOURCES} onError={(e) => { throw e }} />)

/** The cells of one org's row in the side-by-side table, by column heading. */
async function rowOf(name: string): Promise<Record<string, string>> {
  const table = within(await screen.findByRole('heading', { name: 'Side by side' }).then(
    (h) => h.closest('section') as HTMLElement,
  )).getByRole('table')
  const heads = within(table).getAllByRole('columnheader').map((h) => h.textContent ?? '')
  const row = within(table).getAllByRole('row').find((r) => r.textContent?.startsWith(name))
  if (!row) throw new Error(`no row for ${name}`)
  const cells = within(row).getAllByRole('cell').map((c) => c.textContent ?? '')
  return Object.fromEntries(heads.map((h, i) => [h, cells[i]]))
}

test('each figure sits beside the org it belongs to', async () => {
  show()
  expect(await rowOf('north')).toMatchObject({
    Source: 'alpha',
    Calls: '200',
    'Turn p50': '800 ms',
    'Turn p95': '2100 ms',
    'Cost per minute': '$0.125/min',
  })
  expect(asked).toEqual(['/api/compare?window=7d'])
})

test('a value not carried is a dash and a column never filled says so', async () => {
  show()
  // North's source reports transfers; these calls carried none. That is a dash.
  expect((await rowOf('north'))['Transfer rate']).toBe('—')
  // South's source has no turns and no transfers at all.
  expect(await rowOf('south')).toMatchObject({
    'Turn p50': 'not reported',
    'Turn p95': 'not reported',
    'Transfer rate': 'not reported',
    'Cost per minute': '$0.050/min',
  })
  // East's source has minutes and no money: half a rate is no rate.
  expect(await rowOf('east')).toMatchObject({
    'Cost per minute': 'not reported',
    'Transfer rate': '25.0%',
  })
})

test('no cell of the comparison is a zero that nobody reported', async () => {
  show()
  for (const name of ['north', 'south', 'east']) {
    const row = await rowOf(name)
    for (const [head, text] of Object.entries(row)) {
      if (head === 'Calls') continue
      expect(text, `${name} / ${head}`).not.toMatch(/^\$?0(\.0+)?( ms|%|\/min)?$/)
    }
  }
})

test('a chart names the orgs that are not in it, and why', async () => {
  show()
  const card = (title: string) =>
    screen.findByRole('heading', { name: title }).then((h) => h.closest('section') as HTMLElement)

  expect((await card('Turn latency')).textContent).toContain(
    'Not in this series: south (beta does not report turn latency p50 or turn latency p95); ' +
      'east (gamma does not report turn latency p50 or turn latency p95).',
  )
  expect((await card('Cost per minute')).textContent).toContain(
    'Not in this series: east (gamma does not report cost).',
  )
  const transfers = (await card('Transfer rate')).textContent ?? ''
  // North could have said and did not; south never can. Two sentences, not one.
  expect(transfers).toContain('No value in this window: north.')
  expect(transfers).toContain('Not in this series: south (beta does not report transfers).')
})

test('the source and the window are what is asked for', async () => {
  const user = userEvent.setup()
  show()
  await screen.findByRole('heading', { name: 'Side by side' })
  await user.selectOptions(screen.getByLabelText('Source'), 'beta')
  await user.click(screen.getByRole('button', { name: '14d' }))
  await waitFor(() => expect(asked.at(-1)).toBe('/api/compare?window=14d&provider=beta'))
})

// --- S-144: money that can be compared --------------------------------------------------

const ABROAD: OrgSummary = {
  ...NOTHING,
  org_id: 9,
  name: 'abroad',
  provider: 'alpha',
  calls: 6,
  by_ended_group: {},
  cost_other: [
    { currency: 'EUR', calls: 6, cost: 3.6, cost_per_minute: 0.6, priced_calls: 6, priced_minutes: 6 },
  ],
}

test('a rate in another unit is given in that unit, beside the dollar one and not in it', () => {
  expect(rates(SUMMARIES[0])).toEqual(['$0.125/min'])
  expect(rates(ABROAD)).toEqual(['0.600 EUR/min'])
  const both = { ...SUMMARIES[0], cost_other: ABROAD.cost_other }
  expect(rates(both)).toEqual(['$0.125/min', '0.600 EUR/min'])
  expect(rates({ ...ABROAD, cost_other: [] })).toEqual([])
})

test('an org charged only in another unit has no bar on the dollar axis and is named under it', () => {
  const unpriced: OrgSummary = { ...ABROAD, org_id: 8, name: 'quiet', cost_other: [] }
  const on = onDollarAxis([SUMMARIES[0], ABROAD, unpriced]).map((o) => o.name)

  // The unpriced org stays: "no value in this window" is the axis's own sentence for it.
  expect(on).toEqual(['north', 'quiet'])
  expect(otherUnits([SUMMARIES[0], ABROAD, unpriced])).toBe(
    'In another unit, so not on this axis and not converted: abroad (0.600 EUR/min).',
  )
  expect(otherUnits([SUMMARIES[0]])).toBe('')
})

test('an amount with no unit is counted and given no figure', () => {
  const unsaid = {
    ...ABROAD,
    cost_other: [
      { currency: null, calls: 2, cost: null, cost_per_minute: null, priced_calls: 2, priced_minutes: 2 },
    ],
  }
  expect(rates(unsaid)).toEqual(['2 calls priced with no unit stated'])
})
