// The rule editor, to a reader who is filling it in without watching it (S-168).
//
// The card had never had a test. What is held here is what the pass changed: the cap says
// what unit it is in and where it is; a complaint that is typed into existence is tied to
// the box it is about; and what a button did — saved, refused, re-counted — is said aloud,
// because it is written at the bottom of a card whose buttons are in the middle.
//
// `fetch` is stubbed and nothing above it.

import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'

import type { Pattern } from '../api'
import Editor from './Editor'

const PATTERN: Pattern = {
  id: 7,
  org_id: 1,
  name: 'Asked for a human',
  criterion: 'Calls where the caller asked to speak to a person',
  assistant_ids: null,
  plan: null,
  rule: { phrases: ['a person'], speaker: 'user' },
  chart: null,
  model: 'sonnet',
  mode: 'free',
  daily_cap_usd: 1,
  sample_size: 25,
  agreement: 0.92,
  created_at: '2026-12-27T00:00:00Z',
  matched: 5,
}

type Sent = { method: string; url: string }
let sent: Sent[]
/** What the engine answers a save with, in the test that sets it. */
let refusal: string | null

beforeEach(() => {
  sent = []
  refusal = null
  vi.stubGlobal(
    'fetch',
    vi.fn(async (input: string, init?: RequestInit) => {
      const url = String(input)
      const method = init?.method ?? 'GET'
      sent.push({ method, url })
      if (method === 'PUT' && url === '/api/patterns/7') {
        return refusal === null
          ? { ok: true, status: 200, statusText: 'OK', json: async () => PATTERN }
          : { ok: false, status: 400, statusText: 'Bad Request', json: async () => ({ error: refusal }) }
      }
      if (method === 'POST' && url === '/api/patterns/7/apply') {
        return { ok: true, status: 200, statusText: 'OK', json: async () => ({ matched: 57, of: 240 }) }
      }
      throw new Error(`the editor asked for something this test does not serve: ${url}`)
    }),
  )
})

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const show = () => render(<Editor pattern={PATTERN} onChanged={() => {}} />)

/** The text of every element an `aria-describedby` points at. */
const described = (el: HTMLElement) =>
  (el.getAttribute('aria-describedby') ?? '')
    .split(' ')
    .filter(Boolean)
    .map((id) => document.getElementById(id)?.textContent ?? `nothing has the id ${id}`)

test('the cap says its unit in its label, and the sentence about it points the right way', () => {
  show()

  // The number box is above the sentence. "The cap below" sent the reader looking under it.
  expect(screen.getByRole('spinbutton', { name: 'Daily cap, in dollars' })).toBeTruthy()
  expect(screen.getByText(/The cap above is stored for the day the mode changes\./)).toBeTruthy()
  expect(screen.queryByText(/The cap below/)).toBeNull()
})

test('a rule that is not JSON yet is said on the box it was typed into, and not shouted', async () => {
  const user = userEvent.setup()
  show()

  const box = screen.getByRole('textbox', { name: 'Rule JSON' })
  expect(box.getAttribute('aria-invalid')).toBe('false')
  expect(described(box)).toEqual([])

  await user.type(box, 'x')

  expect(box.getAttribute('aria-invalid')).toBe('true')
  expect(described(box)).toHaveLength(1)
  expect(described(box)[0]).toMatch(/^Not JSON yet: /)
  // Typed into existence a keystroke at a time: tied to the box, never an interruption.
  expect(screen.queryByRole('alert')).toBeNull()
  expect((screen.getByRole('button', { name: 'Save rule' }) as HTMLButtonElement).disabled).toBe(true)
})

test('a cap of nothing is said on the cap', async () => {
  const user = userEvent.setup()
  show()

  const cap = screen.getByRole('spinbutton', { name: 'Daily cap, in dollars' })
  expect(cap.getAttribute('aria-invalid')).toBe('false')

  await user.clear(cap)

  expect(cap.getAttribute('aria-invalid')).toBe('true')
  expect(described(cap)).toEqual(['The cap is dollars a day, and has to be more than nothing.'])
})

test('a rule the engine refuses is announced, in the engine’s words', async () => {
  const user = userEvent.setup()
  refusal = 'pattern 7: speaker must be user, bot or any, not "nobody"'
  show()

  await user.click(screen.getByRole('button', { name: 'Save rule' }))

  expect((await screen.findByRole('alert')).textContent).toBe(refusal)
})

test('a re-count is announced with what it counted', async () => {
  const user = userEvent.setup()
  show()

  expect(screen.queryByRole('status')).toBeNull()
  await user.click(screen.getByRole('button', { name: 'Re-apply' }))

  expect((await screen.findByRole('status')).textContent).toBe('Matched 57 of 240 calls in the org.')
  expect(sent).toEqual([{ method: 'POST', url: '/api/patterns/7/apply' }])
})
