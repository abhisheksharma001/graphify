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
import { cleanup, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'

import Settings from './Settings'
import type { Org } from './api'

type Sent = { method: string; url: string; body: Record<string, unknown> | null }

const SOURCES = [
  { provider: 'vapi', secrets: ['vapi'], reports: ['cost', 'transcript'], proven: true },
  { provider: 'file', secrets: [], reports: ['cost', 'transcript'], proven: true },
]

/** A carrier account (S-121): two secrets, calls, and no agents — as the engine lists it. */
const CARRIER = {
  provider: 'twilio',
  secrets: ['twilio_account_sid', 'twilio'],
  reports: ['duration_s', 'cost', 'cost_transport', 'cost_currency'],
  catalog: false,
  proven: false,
}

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
/** The providers the engine lists, and what it answers a connection test with. */
let listed: unknown[]
let testAnswer: unknown

beforeEach(() => {
  sent = []
  importAnswer = { status: 200, body: { dry_run: false, report: '' } }
  listed = SOURCES
  testAnswer = { ok: true, assistants: 3 }
  vi.stubGlobal(
    'fetch',
    vi.fn(async (url: string, init?: RequestInit) => {
      const method = init?.method ?? 'GET'
      sent.push({ method, url, body: init?.body ? JSON.parse(String(init.body)) : null })
      const answer = (body: unknown) => ({ ok: true, status: 200, json: async () => body }) as Response
      if (url === '/api/sources') return answer(listed)
      if (url === '/api/secrets') return answer([])
      if (url === '/api/orgs/1/secrets') return answer([{ name: 'vapi', set: false, last4: null }])
      if (url === '/api/orgs/2/secrets') return answer([])
      if (url === '/api/orgs/4/secrets') return answer([{ name: 'bland', set: false, last4: null }])
      if (url === '/api/orgs/5/secrets')
        return answer([
          { name: 'twilio_account_sid', set: true, last4: 'e1f0' },
          { name: 'twilio', set: true, last4: 'g0Pf' },
        ])
      if (url.endsWith('/test')) return answer(testAnswer)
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

// --- S-121: a provider that takes a pair, and has calls but no agents -------------------

test('a provider that takes a pair names each half, and a passed test counts no assistants', async () => {
  const user = userEvent.setup()
  listed = [...SOURCES, CARRIER]
  testAnswer = { ok: true, assistants: 0 }
  show([org(5, 'carrier', 'twilio')])

  // Two fields, each called what it is: "twilio key" twice would not say which is which.
  await screen.findByLabelText('Twilio account SID')
  expect(screen.getByLabelText('Twilio auth token')).toBeTruthy()
  expect(screen.queryByLabelText(/ key$/)).toBeNull()
  expect(screen.getByText('Source: Twilio Voice')).toBeTruthy()
  // What is stored is shown as a tail and nothing more, for both halves.
  expect(screen.getByText(/••••e1f0/)).toBeTruthy()
  expect(screen.getByText(/••••g0Pf/)).toBeTruthy()

  // The engine has said this source has no agents by the time the button is pressed.
  await waitFor(() => expect(sent.some((r) => r.url === '/api/sources')).toBe(true))
  await user.click(screen.getByRole('button', { name: 'Test connection' }))

  expect(await screen.findByText('Twilio Voice accepted the credentials.')).toBeTruthy()
  // "Returned 0 assistants" would read as something missing from an account that has none.
  expect(screen.queryByText(/assistants/)).toBeNull()
  expect(sent.filter((r) => r.method !== 'GET')).toEqual([
    { method: 'POST', url: '/api/orgs/5/test', body: null },
  ])
})

test('a source the engine has not described keeps the count it always showed', async () => {
  const user = userEvent.setup()
  show([org(1, 'acme', 'vapi')])

  await screen.findByLabelText('Vapi key')
  await user.click(screen.getByRole('button', { name: 'Test connection' }))

  expect(await screen.findByText('Vapi returned 3 assistants.')).toBeTruthy()
})

test('both halves of a pair go up under their own names, and then the connection is tested', async () => {
  const user = userEvent.setup()
  listed = [...SOURCES, CARRIER]
  testAnswer = { ok: true, assistants: 0 }
  show([])

  await user.click(screen.getByRole('button', { name: '+ Add an org' }))
  await waitFor(() => expect(screen.getAllByRole('option')).toHaveLength(3))
  await user.selectOptions(screen.getByLabelText('Source'), 'twilio')
  await user.type(screen.getByLabelText('Name'), 'carrier')
  await user.type(screen.getByLabelText('Twilio account SID'), 'ACcccccccccccccccccccccccccccccccc')
  await user.type(screen.getByLabelText('Twilio auth token'), 'a-token')
  await user.click(screen.getByRole('button', { name: 'Add' }))

  expect(await screen.findByText('Connection works.')).toBeTruthy()
  expect(sent.filter((r) => r.method !== 'GET')).toEqual([
    { method: 'POST', url: '/api/orgs', body: { name: 'carrier', provider: 'twilio' } },
    {
      method: 'PUT',
      url: '/api/orgs/3/secrets/twilio_account_sid',
      body: { value: 'ACcccccccccccccccccccccccccccccccc' },
    },
    { method: 'PUT', url: '/api/orgs/3/secrets/twilio', body: { value: 'a-token' } },
    { method: 'POST', url: '/api/orgs/3/test', body: null },
  ])
})

test('half a pair is stored and said to be half: nothing is tested with it', async () => {
  const user = userEvent.setup()
  listed = [...SOURCES, CARRIER]
  show([])

  await user.click(screen.getByRole('button', { name: '+ Add an org' }))
  await waitFor(() => expect(screen.getAllByRole('option')).toHaveLength(3))
  await user.selectOptions(screen.getByLabelText('Source'), 'twilio')
  await user.type(screen.getByLabelText('Name'), 'carrier')
  await user.type(screen.getByLabelText('Twilio account SID'), 'ACcccccccccccccccccccccccccccccccc')
  await user.click(screen.getByRole('button', { name: 'Add' }))

  expect(
    await screen.findByText(
      'Stored 1 of the 2 keys this source takes. The connection was not tested: add the rest below.',
    ),
  ).toBeTruthy()
  // The org was made and the half that was given was kept; the engine was not asked to
  // open a source it could only have refused.
  expect(sent.filter((r) => r.method !== 'GET').map((r) => `${r.method} ${r.url}`)).toEqual([
    'POST /api/orgs',
    'PUT /api/orgs/3/secrets/twilio_account_sid',
  ])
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

// --- S-168: the same screen, to a reader who is not looking at it -----------------------
//
// A label names the field it is beside, and no other org's. What a form says about a field
// — how big a file may be, why the last one was refused — is tied to that field. What
// comes of a button is said aloud. And focus is somewhere when a form closes.

test('two orgs on one source each have a key field of their own', async () => {
  // The field's id used to be made from the key's name, so two orgs on one source had two
  // fields with one id — and the second org's label focused the first org's box, which is
  // a key pasted into the wrong org.
  const user = userEvent.setup()
  const key = [{ name: 'vapi', set: false, last4: null }]
  vi.stubGlobal(
    'fetch',
    vi.fn(async (url: string) => {
      const body = url === '/api/sources' ? SOURCES : /^\/api\/orgs\/\d+\/secrets$/.test(url) ? key : []
      return { ok: true, status: 200, json: async () => body } as Response
    }),
  )
  show([org(1, 'acme', 'vapi'), org(5, 'second', 'vapi')])

  await waitFor(() => expect(screen.getAllByText('Vapi key')).toHaveLength(2))
  const fields = screen.getAllByLabelText('Vapi key')
  expect(fields).toHaveLength(2)
  expect(new Set(fields.map((f) => f.id)).size).toBe(2)

  for (const name of ['acme', 'second']) {
    const card = screen.getByRole('heading', { name }).closest('section') as HTMLElement
    await user.click(within(card).getByText('Vapi key'))
    expect(card.contains(document.activeElement)).toBe(true)
    expect(document.activeElement).toBe(within(card).getByLabelText('Vapi key'))
  }
})

/** The text of every element an `aria-describedby` points at, in the order it lists them. */
const described = (el: HTMLElement) =>
  (el.getAttribute('aria-describedby') ?? '')
    .split(' ')
    .filter(Boolean)
    .map((id) => document.getElementById(id)?.textContent ?? `nothing has the id ${id}`)

test('a key field is described by what happens to the key', async () => {
  show([org(1, 'acme', 'vapi')])

  expect(described(await screen.findByLabelText('Vapi key'))).toEqual([
    'Stored encrypted. It is sent to Vapi by the engine and is never returned to this page.',
  ])
})

test('the upload field carries its limit, and the refusal once there is one', async () => {
  const user = userEvent.setup()
  show([org(2, 'imports', 'file')])
  importAnswer = { status: 400, body: { error: 'record 2: has a key this format does not know: "total_cost"' } }

  const file = await screen.findByLabelText('Import a file')
  expect(described(file)).toHaveLength(1)
  expect(described(file)[0]).toMatch(/^Up to 8 MiB/)
  expect(file.getAttribute('aria-invalid')).toBe('false')

  await user.upload(file, new File([JSONL], 'calls.jsonl'))
  await user.click(screen.getByRole('button', { name: 'Check' }))
  const alert = await screen.findByRole('alert')

  expect(described(file)).toHaveLength(2)
  expect(described(file)[1]).toBe(alert.textContent)
  expect(file.getAttribute('aria-invalid')).toBe('true')
})

test('a CSV with no map marks the map, not the file', async () => {
  const user = userEvent.setup()
  show([org(2, 'imports', 'file')])

  const file = await screen.findByLabelText('Import a file')
  await user.upload(file, new File(['Call ID\nx1\n'], 'export.csv'))
  const map = screen.getByLabelText('Its map')
  expect(map.getAttribute('aria-required')).toBe('true')
  expect(map.getAttribute('aria-invalid')).toBe('false')

  await user.click(screen.getByRole('button', { name: 'Check' }))
  const alert = await screen.findByRole('alert')

  expect(map.getAttribute('aria-invalid')).toBe('true')
  expect(described(map)).toEqual([alert.textContent])
  // The file is not what is wrong, and is not said to be.
  expect(file.getAttribute('aria-invalid')).toBe('false')
})

test('saving the limits says that it saved', async () => {
  const user = userEvent.setup()
  show([org(2, 'imports', 'file')])

  await screen.findByLabelText('Import a file')
  expect(screen.queryByRole('status')).toBeNull()
  await user.click(screen.getByRole('button', { name: 'Save' }))

  expect((await screen.findByRole('status')).textContent).toBe('Saved.')
})

test('closing the new-org form puts focus back on the button that opened it', async () => {
  const user = userEvent.setup()
  show([])

  await user.click(screen.getByRole('button', { name: '+ Add an org' }))
  // Opening it puts focus in the first field.
  expect(document.activeElement).toBe(await screen.findByLabelText('Name'))

  await user.click(screen.getByRole('button', { name: 'Cancel' }))
  expect(document.activeElement).toBe(screen.getByRole('button', { name: '+ Add an org' }))
})

test('adding an org puts focus back there too, once the form is gone', async () => {
  const user = userEvent.setup()
  show([])

  await user.click(screen.getByRole('button', { name: '+ Add an org' }))
  await waitFor(() => expect(screen.getAllByRole('option')).toHaveLength(2))
  await user.selectOptions(screen.getByLabelText('Source'), 'file')
  await user.type(screen.getByLabelText('Name'), 'imports')
  await user.click(screen.getByRole('button', { name: 'Add' }))

  await waitFor(() =>
    expect(document.activeElement).toBe(screen.getByRole('button', { name: '+ Add an org' })),
  )
})

test('what a connection test found is said, in words, whichever way it went', async () => {
  // The verdict is written beside the button a moment after it is pressed. A reader who
  // is not looking at that spot is told; and "Works" or "Failed" is a word, not a colour.
  const user = userEvent.setup()
  let verdict: unknown = { ok: false, error: 'no key for org acme' }
  vi.stubGlobal(
    'fetch',
    vi.fn(async (url: string) => {
      const body =
        url === '/api/sources' ? SOURCES
        : url === '/api/orgs/1/secrets' ? [{ name: 'vapi', set: true, last4: 'ab12' }]
        : url === '/api/orgs/1/test' ? verdict
        : []
      return { ok: true, status: 200, json: async () => body } as Response
    }),
  )
  show([org(1, 'acme', 'vapi')])

  await user.click(await screen.findByRole('button', { name: 'Test connection' }))
  expect((await screen.findByRole('status')).textContent).toBe('Failed no key for org acme')

  verdict = { ok: true, assistants: 3 }
  await user.click(screen.getByRole('button', { name: 'Test connection' }))
  await waitFor(() => expect(screen.getByRole('status').textContent).toBe('Works Vapi returned 3 assistants.'))
})

/** S-169: the docs said it and the screen a key is typed into did not. */
test('a source nobody has read a real account with says so, before a key is typed', async () => {
  const user = userEvent.setup()
  listed = [...SOURCES, CARRIER]
  show([])

  await user.click(screen.getByRole('button', { name: '+ Add an org' }))
  await waitFor(() => expect(screen.getAllByRole('option')).toHaveLength(3))
  const picker = screen.getByLabelText('Source')
  expect(screen.queryByText(/^Unproven/)).toBeNull()

  await user.selectOptions(picker, 'twilio')
  const said = screen.getByText(/never been run against the live service/)
  expect(picker.getAttribute('aria-describedby')).toBe(said.id)

  await user.selectOptions(picker, 'vapi')
  expect(screen.queryByText(/^Unproven/)).toBeNull()
})

test('an org already on such a source says so on its card, and one on a proven source does not', async () => {
  listed = [...SOURCES, CARRIER]
  show([org(1, 'acme', 'vapi'), org(5, 'carrier', 'twilio')])

  await waitFor(() => expect(screen.getAllByText(/^Unproven/)).toHaveLength(1))
  expect(screen.getByText(/^Unproven/).closest('section')?.textContent).toContain('carrier')
})
