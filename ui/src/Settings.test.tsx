// What the settings screen does with a provider (S-103).
//
// An org says which provider it is when it is made, and holds that provider's keys and no
// others. The engine enforces both; what is asserted here is what a person sees and what
// leaves the browser: the picker is built from `/api/sources`, the provider goes up on the
// create, and an org whose source has no key shows no field to type one into and no
// connection to test.
//
// `fetch` is stubbed and nothing above it, for the reason `Wizard.test.tsx` gives.

import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'

import Settings from './Settings'
import type { Org } from './api'

type Sent = { method: string; url: string; body: Record<string, unknown> | null }

const SOURCES = [
  { provider: 'vapi', secrets: ['vapi'], reports: ['cost', 'transcript'] },
  { provider: 'file', secrets: [], reports: ['cost', 'transcript'] },
]

const org = (id: number, name: string, provider: string): Org => ({
  id,
  name,
  provider,
  keep_days: 14,
  max_calls: null,
})

let sent: Sent[]

beforeEach(() => {
  sent = []
  vi.stubGlobal(
    'fetch',
    vi.fn(async (url: string, init?: RequestInit) => {
      const method = init?.method ?? 'GET'
      sent.push({ method, url, body: init?.body ? JSON.parse(String(init.body)) : null })
      const answer = (body: unknown) => ({ ok: true, status: 200, json: async () => body }) as Response
      if (url === '/api/sources') return answer(SOURCES)
      if (url === '/api/secrets') return answer([])
      if (url === '/api/orgs/1/secrets') return answer([{ name: 'vapi', set: false, last4: null }])
      if (url === '/api/orgs/2/secrets') return answer([])
      if (url === '/api/orgs' && method === 'POST') return answer(org(3, 'imports', 'file'))
      return answer([])
    }),
  )
})

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const show = (orgs: Org[]) =>
  render(<Settings orgs={orgs} onOrgs={() => {}} onError={(e) => { throw e }} />)

test('an org with a key shows its field and a test; an org with none shows neither', async () => {
  show([org(1, 'acme', 'vapi'), org(2, 'imports', 'file')])

  await screen.findByLabelText('Vapi key')
  await screen.findByText(/This source has no key\. Its calls arrive by import/)

  expect(screen.getAllByLabelText(/ key$/)).toHaveLength(1)
  expect(screen.getAllByRole('button', { name: 'Test connection' })).toHaveLength(1)
  expect(screen.getByText('Source: File import')).toBeTruthy()
})

test('the picker is built from the engine, and the provider goes up with the name', async () => {
  const user = userEvent.setup()
  show([])

  await user.click(screen.getByRole('button', { name: '+ Add an org' }))
  await waitFor(() => expect(screen.getAllByRole('option')).toHaveLength(2))
  // The first provider is chosen until another is, and its key field is offered.
  expect(screen.getByLabelText('Vapi key')).toBeTruthy()

  await user.selectOptions(screen.getByLabelText('Source'), 'file')
  expect(screen.queryByLabelText('Vapi key')).toBeNull()

  await user.type(screen.getByLabelText('Name'), 'imports')
  await user.click(screen.getByRole('button', { name: 'Add' }))

  await waitFor(() => expect(sent.some((r) => r.method === 'POST')).toBe(true))
  const writes = sent.filter((r) => r.method !== 'GET')
  expect(writes).toEqual([
    { method: 'POST', url: '/api/orgs', body: { name: 'imports', provider: 'file' } },
  ])
})
