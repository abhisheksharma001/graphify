// The source filter (S-140).
//
// A source is the org's fact, so choosing one is choosing among orgs: the bar must never
// be left naming an org and a source that org is not on, and what it sends must say both.

import { afterEach, expect, test } from 'vitest'
import { cleanup, render, screen, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { useState } from 'react'

import FilterBar from './FilterBar'
import type { Org } from './api'
import { initial, providersOf, toParams, withProvider } from './filters'
import type { Filters } from './filters'

afterEach(cleanup)

const org = (id: number, name: string, provider: string): Org => ({
  id,
  name,
  provider,
  keep_days: 14,
  max_calls: null,
})

const ORGS = [org(1, 'north', 'alpha'), org(2, 'south', 'beta'), org(3, 'east', 'beta')]

test('the sources on offer are the ones the orgs are on, each once', () => {
  expect(providersOf(ORGS)).toEqual(['alpha', 'beta'])
  expect(providersOf([])).toEqual([])
})

test('choosing a source the org is not on moves to the first org that is', () => {
  const f: Filters = { ...initial, org: 1, assistantIds: ['a-1'] }
  expect(withProvider(f, 'beta', ORGS)).toMatchObject({
    provider: 'beta',
    org: 2,
    assistantIds: [],
  })
})

test('choosing a source the org is already on keeps the org and its assistants', () => {
  const f: Filters = { ...initial, org: 3, assistantIds: ['a-1'] }
  expect(withProvider(f, 'beta', ORGS)).toMatchObject({
    provider: 'beta',
    org: 3,
    assistantIds: ['a-1'],
  })
  expect(withProvider({ ...f, provider: 'beta' }, null, ORGS)).toMatchObject({
    provider: null,
    org: 3,
  })
})

test('the source goes on the wire beside the org', () => {
  const p = toParams({ ...initial, org: 2, provider: 'beta' })
  expect(p.get('provider')).toBe('beta')
  expect(p.get('org')).toBe('2')
  expect(toParams({ ...initial, org: 2 }).has('provider')).toBe(false)
})

function Bar() {
  const [filters, setFilters] = useState<Filters>({ ...initial, org: 1 })
  return (
    <>
      <FilterBar filters={filters} orgs={ORGS} assistants={[]} onChange={setFilters} />
      <output>{toParams(filters).toString()}</output>
    </>
  )
}

test('the bar offers only the orgs on the chosen source', async () => {
  const user = userEvent.setup()
  render(<Bar />)
  const names = () =>
    [...(screen.getByLabelText('Org') as HTMLSelectElement).options].map((o) => o.text)

  // Every source: each org says which one it is on.
  expect(names()).toEqual(['north · alpha', 'south · beta', 'east · beta'])

  await user.selectOptions(screen.getByLabelText('Source'), 'beta')
  expect(names()).toEqual(['south', 'east'])
  expect((screen.getByLabelText('Org') as HTMLSelectElement).value).toBe('2')
  expect(screen.getByRole('status').textContent).toContain('org=2&provider=beta')
})

test('the presets are groups with a name, so a button is an answer to a question (S-168)', () => {
  // On its own a preset reads "5h, pressed". The label beside the row is a `span`, which
  // names nothing; the row is a group called what the label says.
  render(<Bar />)

  const window = screen.getByRole('group', { name: 'Window' })
  const spans = within(window).getAllByRole('button')
  expect(spans.length).toBeGreaterThan(1)
  expect(spans.filter((b) => b.getAttribute('aria-pressed') === 'true')).toHaveLength(1)

  const last = screen.getByRole('group', { name: 'Last' })
  expect(within(last).getAllByRole('button').length).toBeGreaterThan(0)
  // The box for a count of one's own is in the group with the presets it is an alternative to.
  expect(within(last).getByLabelText('Last')).toBeTruthy()
})
