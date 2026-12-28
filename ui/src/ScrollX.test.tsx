// A table that scrolls sideways can be reached, and says what it is (S-168).
//
// jsdom lays nothing out: every box is 0 wide and nothing overflows. The two widths the
// component compares are given here, and the observer that tells it they changed is one
// this file can fire. What is held: a box with something past its edge is a named stop,
// a box that fits is neither, and the answer follows the box when its size changes.

import { act } from 'react'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'

import CallTable from './CallTable'
import ScrollX from './ScrollX'
import { Panel } from './charts/frame'

/** Every component file, as text: where a table is put in a box is a fact about the
 * source, and jsdom has no layout to see it by. */
const files = import.meta.glob('./**/*.tsx', { query: '?raw', import: 'default', eager: true }) as Record<
  string,
  string
>

/** How wide the box is, and how wide what is in it is. */
let box = 300
let content = 300
/** Every observer made, so a test can say "the size changed". */
let observers: { fire: () => void; seen: Element[]; live: boolean }[] = []

beforeEach(() => {
  box = 300
  content = 300
  observers = []
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockImplementation(() => box)
  vi.spyOn(HTMLElement.prototype, 'scrollWidth', 'get').mockImplementation(() => content)
  class Watched {
    private readonly entry: (typeof observers)[number]
    constructor(changed: ResizeObserverCallback) {
      this.entry = { fire: () => changed([], this as unknown as ResizeObserver), seen: [], live: true }
      observers.push(this.entry)
    }
    observe(target: Element) {
      this.entry.seen.push(target)
    }
    unobserve() {}
    disconnect() {
      this.entry.live = false
    }
  }
  vi.stubGlobal('ResizeObserver', Watched)
})

afterEach(() => {
  cleanup()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

const show = () =>
  render(
    <ScrollX label="Table: Cost">
      <table>
        <tbody>
          <tr>
            <td>one</td>
          </tr>
        </tbody>
      </table>
    </ScrollX>,
  )

const scroller = () => document.querySelector('.scroll-x') as HTMLElement

test('a table that fits its card is not a stop and not a region', () => {
  show()

  expect(scroller().hasAttribute('tabindex')).toBe(false)
  expect(scroller().hasAttribute('role')).toBe(false)
  expect(scroller().hasAttribute('aria-label')).toBe(false)
  expect(screen.queryByRole('region')).toBeNull()
  // The table is in it either way.
  expect(scroller().querySelector('table')).not.toBeNull()
})

test('a table wider than its card is a stop a keyboard reaches, named for what it holds', () => {
  content = 720
  show()

  const region = screen.getByRole('region', { name: 'Table: Cost' })
  expect(region).toBe(scroller())
  expect(region.getAttribute('tabindex')).toBe('0')
  expect(region.querySelector('table')).not.toBeNull()
})

test('a pixel of rounding is not an overflow', () => {
  content = 301
  show()

  expect(screen.queryByRole('region')).toBeNull()
})

test('it follows the box: narrowed it becomes a stop, widened it stops being one', () => {
  show()
  expect(screen.queryByRole('region')).toBeNull()
  // The box and the table in it are both watched: either can start the overflow.
  expect(observers).toHaveLength(1)
  expect(observers[0].seen).toEqual([scroller(), scroller().querySelector('table')])

  box = 200
  act(() => observers[0].fire())
  expect(screen.getByRole('region', { name: 'Table: Cost' }).getAttribute('tabindex')).toBe('0')

  box = 300
  act(() => observers[0].fire())
  expect(screen.queryByRole('region')).toBeNull()
  expect(scroller().hasAttribute('tabindex')).toBe(false)
})

test('nothing is left watching once the table is gone', () => {
  const { unmount } = show()
  expect(observers[0].live).toBe(true)

  unmount()
  expect(observers[0].live).toBe(false)
})

test('where nothing can watch, the box is still measured once', () => {
  vi.stubGlobal('ResizeObserver', undefined)
  content = 720
  show()

  expect(screen.getByRole('region', { name: 'Table: Cost' })).toBe(scroller())
  expect(observers).toHaveLength(0)
})

test('the table behind a chart is in one, named for its chart', () => {
  content = 720
  render(
    <Panel title="Cost over time" stale={false} table={<table />}>
      <p>the plot</p>
    </Panel>,
  )
  // Closed, there is no table and so no box.
  expect(screen.queryByRole('region')).toBeNull()

  fireEvent.click(screen.getByRole('button', { name: 'Show table: Cost over time' }))
  expect(screen.getByRole('region', { name: 'Table: Cost over time' }).getAttribute('tabindex')).toBe('0')
})

test('the call table is in one, named for its card', () => {
  content = 720
  render(<CallTable rows={[]} selection={[]} sources={null} stale={false} onError={() => {}} />)

  expect(screen.getByRole('region', { name: 'Calls' }).querySelector('table')).not.toBeNull()
})

test('no table scrolls sideways in a box of its own making', () => {
  // The class is what makes a box scroll, and this component is the one place it is
  // written: a table put in a bare `div` with that class is a table one browser's
  // keyboard cannot read to the end of.
  const bare = Object.entries(files)
    .filter(([path, text]) => !path.includes('.test.') && path !== './ScrollX.tsx' && /scroll-x/.test(text))
    .map(([path]) => path)
  expect(bare).toEqual([])
  expect(files['./ScrollX.tsx']).toContain('className="scroll-x"')
  // And the six tables that were are in it, each with something to be called.
  const boxed = Object.entries(files)
    .filter(([path, text]) => !path.includes('.test.') && /<ScrollX label=/.test(text))
    .map(([path]) => path)
    .sort()
  expect(boxed).toEqual(
    expect.arrayContaining([
      './CallTable.tsx',
      './Compare.tsx',
      './Overview.tsx',
      './TurnWaterfall.tsx',
      './charts/EndedGroups.tsx',
      './charts/frame.tsx',
    ]),
  )
})
