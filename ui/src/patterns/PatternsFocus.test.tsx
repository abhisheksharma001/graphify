// Into the wizard and back, by keyboard (S-168).
//
// "New pattern" replaces the whole screen with the wizard, and "← Patterns" replaces the
// wizard with the screen. Each button is gone the moment it is pressed, so focus was left
// on nothing both ways and the next Tab started again at the top of the page. Going in,
// the wizard's first heading takes it (`WizardKeys.test.tsx`); coming back, the button
// that opened the wizard does.
//
// `fetch` is stubbed and nothing above it. The org has no patterns, so nothing else loads.

import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, render, screen, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'

import Patterns from './Patterns'

beforeEach(() => {
  vi.stubGlobal(
    'fetch',
    vi.fn(async (input: string) => {
      const url = String(input)
      if (url.startsWith('/api/patterns?')) {
        return { ok: true, status: 200, statusText: 'OK', json: async () => [] }
      }
      throw new Error(`the patterns screen asked for something this test does not serve: ${url}`)
    }),
  )
})

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const show = () =>
  render(
    <Patterns
      org={1}
      source={{ provider: 'beta', secrets: [], catalog: false, reports: [] }}
      assistants={[]}
      query="org=1"
      selection={[]}
      bar={<p>the filter bar</p>}
      onError={(e) => { throw e }}
    />,
  )

test('the list of patterns is a navigation with a name of its own', async () => {
  show()

  const list = screen.getByRole('navigation', { name: 'Patterns' })
  expect(within(list).getByRole('button', { name: 'New pattern' })).toBeTruthy()
  await screen.findByText(/Nothing saved yet/)
})

test('leaving the wizard puts focus back on the button that opened it', async () => {
  const user = userEvent.setup()
  show()
  await screen.findByText(/Nothing saved yet/)

  await user.click(screen.getByRole('button', { name: 'New pattern' }))
  // The screen is the wizard now, and its first step has focus.
  expect(screen.queryByRole('button', { name: 'New pattern' })).toBeNull()
  expect(document.activeElement).toBe(screen.getByRole('heading', { name: /Which calls/ }))

  await user.click(screen.getByRole('button', { name: '← Patterns' }))

  expect(screen.queryByRole('button', { name: '← Patterns' })).toBeNull()
  expect(document.activeElement).toBe(screen.getByRole('button', { name: 'New pattern' }))
})

test('the screen does not take focus when it is only arrived at', async () => {
  // The effect is for coming back from the wizard. A reader who chose the Patterns tab is
  // on that tab, and a screen that pulled focus into itself on every visit would take it
  // from them.
  show()
  await screen.findByText(/Nothing saved yet/)

  expect(document.activeElement).toBe(document.body)
})
