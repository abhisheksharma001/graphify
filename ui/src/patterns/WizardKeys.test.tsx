// The wizard's first step, by keyboard and by name (S-168).
//
// "Calls to read" is two answers to one question: the newest N, or these ids. Each answer
// is a radio with a box beside it, and the boxes used to pick their own radio on focus. A
// reader going down the form with Tab passes through both boxes, so they arrived at Next
// with "these call ids" chosen and nothing pasted — a choice they never made. And the
// labels pointed at the boxes, so the radios themselves had no name: two unnamed options.
//
// What is held here: each radio and each box says what it is; Tab chooses nothing; typing
// in a box, or clicking into it, still picks it; and focus is somewhere when a step
// changes, rather than on a button that no longer exists.

import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'

import Wizard from './Wizard'

beforeEach(() => {
  // Step 1 and the two buttons between the steps ask the engine for nothing.
  vi.stubGlobal(
    'fetch',
    vi.fn(async (input: string) => {
      throw new Error(`the wizard asked for something this test does not serve: ${String(input)}`)
    }),
  )
})

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const show = () => render(<Wizard org={1} assistants={[]} onError={() => {}} />)

const newest = () => screen.getByRole('radio', { name: 'the newest' }) as HTMLInputElement
const theseIds = () => screen.getByRole('radio', { name: 'these call ids' }) as HTMLInputElement
const howMany = () => screen.getByRole('spinbutton', { name: 'How many of the newest calls' })
const pasteBox = () => screen.getByRole('textbox', { name: 'The call ids to read' })

test('both answers have a name, and so does the box beside each', () => {
  show()

  expect(screen.getAllByRole('radio')).toHaveLength(2)
  expect(newest().checked).toBe(true)
  expect(theseIds().checked).toBe(false)
  expect(howMany()).toBeTruthy()
  expect(pasteBox()).toBeTruthy()
  // One group, named by its legend, so the two radios are answers to a question.
  expect(screen.getByRole('group', { name: 'Calls to read' })).toBeTruthy()
})

test('Tab goes down the whole form and chooses nothing on the way', async () => {
  const user = userEvent.setup()
  show()

  const next = screen.getByRole('button', { name: 'Next' })
  const visited: Element[] = []
  for (let i = 0; i < 30 && document.activeElement !== next; i += 1) {
    await user.tab()
    if (document.activeElement) visited.push(document.activeElement)
  }

  expect(document.activeElement).toBe(next)
  // Both boxes were passed through, which is what used to move the choice.
  expect(visited).toContain(howMany())
  expect(visited).toContain(pasteBox())
  expect(newest().checked).toBe(true)
  expect(theseIds().checked).toBe(false)
})

test('typing in a box picks it', async () => {
  const user = userEvent.setup()
  show()

  // Every box is reached with Tab, so that the typing is what picks it and not a click.
  await user.click(theseIds())
  await user.tab({ shift: true })
  expect(document.activeElement).toBe(howMany())
  // Arriving chose nothing.
  expect(theseIds().checked).toBe(true)
  await user.keyboard('7')
  expect(newest().checked).toBe(true)

  for (let i = 0; i < 4 && document.activeElement !== pasteBox(); i += 1) await user.tab()
  expect(document.activeElement).toBe(pasteBox())
  expect(newest().checked).toBe(true)
  await user.keyboard('c1, c2')
  expect(theseIds().checked).toBe(true)
})

test('clicking into a box picks it, as reaching for it with a pointer always did', async () => {
  const user = userEvent.setup()
  show()

  await user.click(pasteBox())
  expect(theseIds().checked).toBe(true)

  await user.click(howMany())
  expect(newest().checked).toBe(true)
})

test('the words beside a radio choose that radio', async () => {
  const user = userEvent.setup()
  show()

  await user.click(screen.getByText('these call ids'))
  expect(theseIds().checked).toBe(true)
  await user.click(screen.getByText('the newest'))
  expect(newest().checked).toBe(true)
})

test('focus lands on the heading of the step that arrived', async () => {
  const user = userEvent.setup()
  show()

  // Opened: the button that opened the wizard belonged to the screen before it.
  expect(document.activeElement).toBe(screen.getByRole('heading', { name: /Which calls/ }))

  await user.click(screen.getByRole('button', { name: 'Next' }))
  expect(document.activeElement).toBe(screen.getByRole('heading', { name: /What to count/ }))

  await user.click(screen.getByRole('button', { name: 'Back' }))
  expect(document.activeElement).toBe(screen.getByRole('heading', { name: /Which calls/ }))
})

test('a step that could not be started says so aloud', async () => {
  // Every request is refused here, so drafting the plan fails at its first one. What is
  // held is that the failure is an alert: it is written under a form the reader has just
  // left by pressing a button.
  const user = userEvent.setup()
  show()

  await user.click(screen.getByRole('button', { name: 'Next' }))
  await user.type(screen.getByRole('textbox', { name: 'In a line' }), 'callers who asked for a person')
  await user.click(screen.getByRole('button', { name: 'Draft the plan' }))

  expect((await screen.findByRole('alert')).textContent).toMatch(/this test does not serve/)
})
