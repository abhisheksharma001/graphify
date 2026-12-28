// The button that opens a chart's table twin (S-168).
//
// Every chart owes its reader a table, and the table is behind a button. A dashboard has a
// dozen of them, all reading "Show table". What is held here is that the button's name
// says which chart it belongs to, that it says whether the table is open, and that the
// words a sighted reader sees are still the first words of the name.

import { afterEach, expect, test } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'

import { Panel } from './frame'

afterEach(cleanup)

const twin = (cell: string) => (
  <table>
    <tbody>
      <tr>
        <td>{cell}</td>
      </tr>
    </tbody>
  </table>
)

test('the toggle is named for its chart and says whether its table is open', async () => {
  render(
    <Panel title="Cost" stale={false} table={twin('$0.42')}>
      <p>the plot</p>
    </Panel>,
  )

  const toggle = screen.getByRole('button', { name: 'Show table: Cost' })
  expect(toggle.textContent).toBe('Show table')
  expect(toggle.getAttribute('aria-expanded')).toBe('false')
  expect(screen.queryByRole('table')).toBeNull()

  await userEvent.click(toggle)

  // The same button, now saying the other thing.
  expect(screen.getByRole('button', { name: 'Hide table: Cost' })).toBe(toggle)
  expect(toggle.textContent).toBe('Hide table')
  expect(toggle.getAttribute('aria-expanded')).toBe('true')
  expect(screen.getByRole('table').textContent).toBe('$0.42')

  await userEvent.click(toggle)
  expect(toggle.getAttribute('aria-expanded')).toBe('false')
  expect(screen.queryByRole('table')).toBeNull()
})

test('two charts on one page have two toggles a reader can tell apart', async () => {
  render(
    <>
      <Panel title="Cost" stale={false} table={twin('cost')}>
        <p>one</p>
      </Panel>
      <Panel title="Turn latency" stale={false} table={twin('latency')}>
        <p>two</p>
      </Panel>
    </>,
  )

  const names = screen.getAllByRole('button').map((b) => b.getAttribute('aria-label'))
  expect(names).toEqual(['Show table: Cost', 'Show table: Turn latency'])

  // Opening one opens that one.
  await userEvent.click(screen.getByRole('button', { name: 'Show table: Turn latency' }))
  expect(screen.getAllByRole('table').map((t) => t.textContent)).toEqual(['latency'])
})
