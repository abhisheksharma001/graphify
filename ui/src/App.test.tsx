// The page's shell, to a reader who moves by landmark and by keyboard (S-168).
//
// Three things are held. The page has one `main` and a navigation with a name, so the
// screen under the header is somewhere a reader can jump to and the tabs are not one of
// two things called "navigation". A failure that arrives from a load is said aloud. And a
// screen opened from another screen's content — an org's row on All orgs — leaves focus
// on the tab of the screen that opened, not on a button that no longer exists.
//
// A fourth, for the one thing the header says: that a changed filter is being answered.
// It is a status, there before it has anything to say, so that what it says is heard.
//
// `fetch` is stubbed and nothing above it. Only what these tests need is served; every
// other request is refused, which is also how the alert gets something to say.

import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'

import App from './App'
import type { Org, OrgSummary, Source, Stats, Totals } from './api'

const SOURCES: Source[] = [
  { provider: 'alpha', secrets: ['alpha'], catalog: true, reports: ['cost'] },
  { provider: 'beta', secrets: [], catalog: false, reports: [] },
]

const org = (id: number, name: string, provider: string): Org => ({
  id,
  name,
  provider,
  keep_days: 14,
  max_calls: null,
})

const summary = (id: number, name: string, provider: string, calls: number): OrgSummary => ({
  org_id: id,
  name,
  provider,
  calls,
  by_ended_group: {},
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
  per_bucket: [{ bucket: '2026-01-01T00:00:00Z', calls }],
})

const REFUSAL = 'not served in this test'

beforeEach(() => {
  vi.stubGlobal(
    'fetch',
    vi.fn(async (input: string) => {
      const url = String(input)
      const answer = (body: unknown) => ({ ok: true, status: 200, statusText: 'OK', json: async () => body })
      if (url === '/api/orgs') return answer([org(1, 'north', 'alpha'), org(2, 'south', 'beta')])
      if (url === '/api/sources') return answer(SOURCES)
      if (url.startsWith('/api/compare')) {
        return answer({ bucket_size: '1d', orgs: [summary(1, 'north', 'alpha', 3), summary(2, 'south', 'beta', 2)] })
      }
      return { ok: false, status: 500, statusText: 'refused', json: async () => ({ error: REFUSAL }) }
    }),
  )
})

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const tab = (name: string) =>
  within(screen.getByRole('navigation', { name: 'Screens' })).getByRole('button', { name })

test('one main region, and a navigation that says which it is and where the reader is', async () => {
  render(<App />)

  const nav = await screen.findByRole('navigation', { name: 'Screens' })
  expect(within(nav).getAllByRole('button').map((b) => b.textContent)).toEqual([
    'Dashboard', 'All orgs', 'Compare', 'Patterns', 'Ask', 'Settings',
  ])
  expect(tab('Dashboard').getAttribute('aria-current')).toBe('page')
  expect(tab('All orgs').getAttribute('aria-current')).toBeNull()

  // One, and the header is not in it.
  const main = screen.getByRole('main')
  expect(screen.getAllByRole('main')).toHaveLength(1)
  expect(main.contains(nav)).toBe(false)
})

test('a load that fails is announced', async () => {
  render(<App />)

  expect((await screen.findByRole('alert')).textContent).toBe(REFUSAL)
})

test('opening an org from All orgs leaves focus on the tab of the screen that opened', async () => {
  const user = userEvent.setup()
  render(<App />)

  await user.click(await screen.findByRole('button', { name: 'All orgs' }))
  expect(tab('All orgs').getAttribute('aria-current')).toBe('page')

  // The row is the org's name, and pressing it takes the row away with its screen.
  const row = await screen.findByRole('button', { name: 'south' })
  await user.click(row)

  expect(document.body.contains(row)).toBe(false)
  expect(tab('Dashboard').getAttribute('aria-current')).toBe('page')
  expect(document.activeElement).toBe(tab('Dashboard'))
  // And the dashboard it opened is that org's.
  expect((screen.getByLabelText('Org') as HTMLSelectElement).value).toBe('2')
})

const NONE: Omit<Totals, 'calls'> = {
  tool_failures: null,
  transfers: null,
  cost: null,
  cost_stt: null,
  cost_llm: null,
  cost_tts: null,
  cost_platform: null,
  cost_transport: null,
  cost_analysis: null,
  prompt_tokens: null,
  completion_tokens: null,
  cached_tokens: null,
  latency_avg: null,
  latency_model: null,
  latency_voice: null,
  latency_transcriber: null,
  latency_endpointing: null,
  duration_avg: null,
  latency_p50: null,
  latency_p95: null,
}

/** A selection with nothing in it: enough for the dashboard to be on screen. */
const EMPTY: Stats = {
  by_ended_group: {},
  by_ended_reason: {},
  per_bucket: [],
  bucket_size: '1h',
  tool_failures_by_name: {},
  by_assistant: [],
  success_eval_counts: {},
  structured_fields: [],
  cost_other: [],
  totals: { ...NONE, calls: 0 },
}

test('a changed filter says it is being answered, as a status that was already there', async () => {
  const user = userEvent.setup()
  /** Held, so the test decides when the second answer lands. */
  let release = () => {}
  const held = new Promise<void>((done) => {
    release = done
  })
  let asked = 0
  vi.stubGlobal(
    'fetch',
    vi.fn(async (input: string) => {
      const url = String(input)
      const answer = (body: unknown) => ({ ok: true, status: 200, statusText: 'OK', json: async () => body })
      if (url === '/api/orgs') return answer([org(1, 'north', 'alpha')])
      if (url === '/api/sources') return answer(SOURCES)
      if (url.startsWith('/api/stats')) {
        asked += 1
        if (asked > 1) await held
        return answer(EMPTY)
      }
      if (url.startsWith('/api/calls')) return answer([])
      if (url.startsWith('/api/dashboard')) return answer({ charts: [] })
      if (url.startsWith('/api/notices')) return answer({ notices: [], dropped: 0 })
      return answer([])
    }),
  )
  render(<App />)

  // The dashboard is up: its table has said what the selection holds.
  await screen.findByText('0 calls in this selection')
  const said = within(document.querySelector('header') as HTMLElement).getByRole('status')
  expect(said.textContent).toBe('')

  // A different window is a different question, and the old answer is still on screen.
  await user.click(screen.getByRole('button', { name: '5h' }))
  expect(said.textContent).toBe('loading…')
  expect(document.body.contains(said)).toBe(true)

  release()
  await waitFor(() => expect(said.textContent).toBe(''))
  expect(asked).toBe(2)
})
