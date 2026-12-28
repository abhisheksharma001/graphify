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
/** What the engine answers an import with, in the test that sets it. */
let importAnswer: { status: number; body: unknown }

beforeEach(() => {
  sent = []
  importAnswer = { status: 200, body: { dry_run: false, report: '' } }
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
      if (url === '/api/orgs/4/secrets') return answer([{ name: 'bland', set: false, last4: null }])
      if (url === '/api/orgs' && method === 'POST') return answer(org(3, 'imports', 'file'))
      if (url === '/api/orgs/2/import')
        return {
          ok: importAnswer.status === 200,
          status: importAnswer.status,
          statusText: 'refused',
          json: async () => importAnswer.body,
        } as Response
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

/** S-123. The engine sends a provider's id; a person is shown its name. An id the page has
 * no name for is shown as it came, which is what this would read without the label. */
test('an org on Bland is shown under that name, with its one key and a test', async () => {
  show([org(4, 'outbound', 'bland')])

  await screen.findByLabelText('Bland key')
  expect(screen.getByText('Source: Bland')).toBeTruthy()
  expect(screen.queryByText('Source: bland')).toBeNull()
  expect(screen.getAllByRole('button', { name: 'Test connection' })).toHaveLength(1)
})

// --- S-131: a file of calls, from the Settings page ------------------------------------
//
// The page sends the file's text and shows what the engine said. It does not parse the
// file, and it does not word the outcome.

const JSONL = '{"id":"a","created_at":"2026-12-28T00:00:00Z"}\n{"id":"b","created_at":"2026-12-28T00:00:01Z"}\n'

const imports = () => sent.filter((r) => r.url === '/api/orgs/2/import')

test('only an org that is filled by import is offered an upload', async () => {
  show([org(1, 'acme', 'vapi'), org(2, 'imports', 'file')])

  await screen.findByLabelText('Vapi key')
  expect(await screen.findAllByLabelText('Import a file')).toHaveLength(1)
  expect(screen.getAllByRole('button', { name: 'Import' })).toHaveLength(1)
  // Nothing to send yet, so nothing to press.
  expect((screen.getByRole('button', { name: 'Import' }) as HTMLButtonElement).disabled).toBe(true)
  expect((screen.getByRole('button', { name: 'Check' }) as HTMLButtonElement).disabled).toBe(true)
})

test('a file goes up as its text and the engine\'s report is shown as it was written', async () => {
  const user = userEvent.setup()
  let refreshed = 0
  render(<Settings orgs={[org(2, 'imports', 'file')]} onOrgs={() => { refreshed += 1 }} onError={(e) => { throw e }} />)
  importAnswer = {
    status: 200,
    body: { dry_run: false, report: 'org imports: imported 2, 1 total, purged 1\nasks for a person: 1 of 1 calls' },
  }

  await user.upload(await screen.findByLabelText('Import a file'), new File([JSONL], 'calls.jsonl'))
  await user.click(screen.getByRole('button', { name: 'Import' }))

  const report = await screen.findByRole('status')
  expect(report.textContent).toBe('org imports: imported 2, 1 total, purged 1\nasks for a person: 1 of 1 calls')
  expect(imports()).toEqual([
    { method: 'POST', url: '/api/orgs/2/import', body: { format: 'json', file: JSONL, dry_run: false } },
  ])
  expect(refreshed).toBe(1)
  expect(screen.queryByRole('alert')).toBeNull()
})

test('Check sends the same file as a dry run and stores nothing on this side either', async () => {
  const user = userEvent.setup()
  let refreshed = 0
  render(<Settings orgs={[org(2, 'imports', 'file')]} onOrgs={() => { refreshed += 1 }} onError={(e) => { throw e }} />)
  importAnswer = {
    status: 200,
    body: { dry_run: true, report: 'org imports: would import 2 (2 new, 0 replacing a stored call); 0 older than the 14 days this org keeps would be purged at once\nnothing was written' },
  }

  await user.upload(await screen.findByLabelText('Import a file'), new File([JSONL], 'calls.jsonl'))
  await user.click(screen.getByRole('button', { name: 'Check' }))

  expect((await screen.findByRole('status')).textContent).toMatch(/nothing was written$/)
  expect(imports().map((r) => r.body?.dry_run)).toEqual([true])
  expect(refreshed).toBe(0)
})

test('a refused file says nothing was imported, and why, in the engine\'s words', async () => {
  const user = userEvent.setup()
  show([org(2, 'imports', 'file')])
  importAnswer = {
    status: 400,
    body: { error: 'record 2: has a key this format does not know: "total_cost"' },
  }

  await user.upload(await screen.findByLabelText('Import a file'), new File([JSONL], 'calls.jsonl'))
  await user.click(screen.getByRole('button', { name: 'Import' }))

  const alert = await screen.findByRole('alert')
  expect(alert.textContent).toBe('Nothing was imported. record 2: has a key this format does not know: "total_cost"')
  expect(screen.queryByRole('status')).toBeNull()
})

test('a CSV is read as one, asks for its map, and sends both', async () => {
  const user = userEvent.setup()
  show([org(2, 'imports', 'file')])
  importAnswer = { status: 200, body: { dry_run: false, report: 'org imports: imported 1, 1 total, purged 0' } }
  const table = 'Call ID,Started\nx1,2026-12-28T00:00:00Z\n'
  const map = '{"Call ID":"id","Started":"created_at"}'

  expect(screen.queryByLabelText('Its map')).toBeNull()
  await user.upload(await screen.findByLabelText('Import a file'), new File([table], 'export.CSV'))
  expect((screen.getByLabelText('Read it as') as HTMLSelectElement).value).toBe('csv')

  // Without the map nothing is sent, and the page says what is missing.
  await user.click(screen.getByRole('button', { name: 'Import' }))
  expect((await screen.findByRole('alert')).textContent).toMatch(/A CSV needs a map/)
  expect(imports()).toEqual([])

  await user.upload(screen.getByLabelText('Its map'), new File([map], 'map.json'))
  await user.click(screen.getByRole('button', { name: 'Import' }))

  await screen.findByRole('status')
  expect(imports()).toEqual([
    { method: 'POST', url: '/api/orgs/2/import', body: { format: 'csv', file: table, map, dry_run: false } },
  ])
})

test('a file over the limit is refused before it is read or sent', async () => {
  const user = userEvent.setup()
  show([org(2, 'imports', 'file')])
  const big = new File(['x'], 'huge.jsonl')
  Object.defineProperty(big, 'size', { value: 8 * 1024 * 1024 + 1 })

  await user.upload(await screen.findByLabelText('Import a file'), big)
  await user.click(screen.getByRole('button', { name: 'Import' }))

  const alert = await screen.findByRole('alert')
  expect(alert.textContent).toMatch(/An upload is at most 8 MiB/)
  expect(alert.textContent).toMatch(/graphify import/)
  expect(imports()).toEqual([])
})
