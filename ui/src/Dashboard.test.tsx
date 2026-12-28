// The chart menu, by keyboard (S-168).
//
// The order of the dashboard is the reader's, and for a reader without a pointer it is
// changed with a pair of arrows on each row. The arrow that takes a row to the top has
// nowhere further to go when it gets there. As a `disabled` button it also let go of the
// focus at that moment — seen in a browser: the row lands first and the reader is on the
// page's body. What is held here: an arrow at an end is said to be unavailable, moves
// nothing, and is still where the reader is.
//
// The menu is rendered on its own, over a list this file keeps the way the dashboard does.

import { useState } from 'react'
import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'

import { Menu } from './Dashboard'

afterEach(cleanup)

const ROWS = ['Calls by ended group', 'Turn latency', 'Cost'].map((title) => ({
  id: title,
  title,
  on: true,
  present: true,
}))

/** The menu over a list that moves, and a record of every move it was asked for. */
function Held({ asked }: { asked: (from: number, to: number) => void }) {
  const [list, setList] = useState(ROWS)
  return (
    <Menu
      list={list}
      onToggle={() => {}}
      onMove={(from, to) => {
        asked(from, to)
        const next = [...list]
        next.splice(to, 0, ...next.splice(from, 1))
        setList(next)
      }}
    />
  )
}

const order = () => screen.getAllByRole('checkbox').map((box) => box.closest('label')?.textContent)
const arrow = (name: string) => screen.getByRole('button', { name }) as HTMLButtonElement

test('the arrow that takes a row to the top is still where the reader is', async () => {
  const user = userEvent.setup()
  const asked = vi.fn()
  render(<Held asked={asked} />)

  arrow('Move Turn latency up').focus()
  await user.keyboard('{Enter}')

  expect(order()).toEqual(['Turn latency', 'Calls by ended group', 'Cost'])
  // The same arrow, on the row that moved: it has the focus, and can have it — a
  // disabled button is not something a keyboard can be on.
  const up = arrow('Move Turn latency up')
  expect(document.activeElement).toBe(up)
  expect(up.disabled).toBe(false)
  expect(up.getAttribute('aria-disabled')).toBe('true')

  // Pressed again it asks for nothing: there is no row above the first.
  await user.keyboard('{Enter}')
  expect(asked).toHaveBeenCalledTimes(1)
  expect(order()).toEqual(['Turn latency', 'Calls by ended group', 'Cost'])
  expect(document.activeElement).toBe(up)
})

test('the arrow that takes a row to the bottom is still where the reader is', async () => {
  const user = userEvent.setup()
  const asked = vi.fn()
  render(<Held asked={asked} />)

  arrow('Move Turn latency down').focus()
  await user.keyboard('{Enter}')

  expect(order()).toEqual(['Calls by ended group', 'Cost', 'Turn latency'])
  const down = arrow('Move Turn latency down')
  expect(document.activeElement).toBe(down)
  expect(down.disabled).toBe(false)
  expect(down.getAttribute('aria-disabled')).toBe('true')

  await user.keyboard('{Enter}')
  expect(asked).toHaveBeenCalledTimes(1)
})

test('only the two arrows with nowhere to go are said to be unavailable', () => {
  render(<Held asked={() => {}} />)

  const unavailable = screen
    .getAllByRole('button')
    .filter((b) => b.getAttribute('aria-disabled') === 'true')
    .map((b) => b.getAttribute('aria-label'))
  expect(unavailable).toEqual(['Move Calls by ended group up', 'Move Cost down'])
  // Every arrow is a button a keyboard can reach, and none of them submits anything.
  for (const b of screen.getAllByRole('button') as HTMLButtonElement[]) {
    expect(b.disabled).toBe(false)
    expect(b.type).toBe('button')
  }
})
