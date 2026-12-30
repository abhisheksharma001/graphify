// The password gate (S-168).
//
// One field and one button, and the only thing that can go wrong is the password. What is
// held: the refusal is said aloud and is tied to the field it is about, and the field says
// what it is for — to the label, and to whatever fills passwords in for the reader.
//
// `fetch` is stubbed and nothing above it.

import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'

import Login from './Login'

/** What the engine answers a sign-in with, in the test that sets it. */
let accepts: boolean

beforeEach(() => {
  accepts = false
  vi.stubGlobal(
    'fetch',
    vi.fn(async () =>
      accepts
        ? { ok: true, status: 200, statusText: 'OK', json: async () => ({}) }
        : { ok: false, status: 401, statusText: 'Unauthorized', json: async () => ({ error: 'wrong password' }) },
    ),
  )
})

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

test('the field is labelled, says what it is for, and is where the reader starts', () => {
  render(<Login onDone={() => {}} />)

  const field = screen.getByLabelText('Password') as HTMLInputElement
  expect(field.type).toBe('password')
  expect(field.getAttribute('autocomplete')).toBe('current-password')
  expect(document.activeElement).toBe(field)
  expect(field.getAttribute('aria-invalid')).toBe('false')
  expect(field.getAttribute('aria-describedby')).toBeNull()
})

test('a wrong password is said aloud, on the field, by keyboard alone', async () => {
  const user = userEvent.setup()
  let done = 0
  render(<Login onDone={() => { done += 1 }} />)

  await user.keyboard('not-it{Enter}')

  const alert = await screen.findByRole('alert')
  expect(alert.textContent).toBe('wrong password')
  const field = screen.getByLabelText('Password')
  expect(field.getAttribute('aria-invalid')).toBe('true')
  expect(document.getElementById(field.getAttribute('aria-describedby') ?? '')).toBe(alert)
  expect(done).toBe(0)

  // The right one clears it and lets the page through.
  accepts = true
  await user.keyboard('{Enter}')
  expect(done).toBe(1)
  expect(screen.queryByRole('alert')).toBeNull()
})
