// The call drawer, to a reader who is not looking at it (S-168).
//
// Two things are held. The drawer is a modal, and a modal has a name: a reader moved into
// one that has none is told "dialog" and nothing about what it is. And the tool-calls
// section says what the table's Tools cell says about the same call — a call the source
// reported no tool data for is a dash in that cell, and "this call made no tool calls" is
// a count of zero that nobody reported.
//
// `fetch` is stubbed and nothing above it, as everywhere else.

import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'

import type { CallDetail } from './api'
import CallDrawer from './CallDrawer'
import { DASH } from './format'

/** A call with nothing reported about it but that it happened. */
const bare: CallDetail = {
  id: 'c1',
  org_id: 1,
  provider: 'file',
  created_at: '2026-12-28T00:00:00Z',
  assistant_id: null,
  assistant_name: null,
  duration_s: null,
  ended_reason: null,
  ended_group: null,
  cost: null,
  cost_currency: null,
  transferred: null,
  tool_calls: null,
  tool_failures: null,
  turns: null,
  lat_turn_p50_ms: null,
  lat_turn_p95_ms: null,
  success_eval: null,
  summary: null,
  evidence: null,
  status: null,
  call_type: null,
  started_at: null,
  ended_at: null,
  transfer_destination: null,
  lat_turn_avg_ms: null,
  transcript: null,
  recording_url: null,
  tool_call_rows: [],
  timeline: [],
  turn_latency: null,
}

let served: CallDetail

beforeEach(() => {
  served = bare
  vi.stubGlobal(
    'fetch',
    vi.fn(async (input: string) => {
      const url = String(input)
      if (url.startsWith('/api/calls/c1')) {
        return { ok: true, status: 200, statusText: 'OK', json: async () => served }
      }
      throw new Error(`the drawer asked for something this test does not serve: ${url}`)
    }),
  )
  // jsdom has the element and not the method. What is asserted is the name and the words
  // inside, so "open" is all `showModal` has to mean here.
  HTMLDialogElement.prototype.showModal ??= function (this: HTMLDialogElement) {
    this.open = true
  }
})

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const show = () =>
  render(<CallDrawer org={1} id="c1" sources={null} onClose={() => {}} onError={(e) => { throw e }} />)

test('the drawer is a dialog called what its heading calls it', async () => {
  show()

  const dialog = screen.getByRole('dialog', { name: 'Call' })
  expect(dialog.getAttribute('aria-labelledby')).toBe(screen.getByRole('heading', { name: 'Call' }).id)
  await screen.findByText('Tool calls')
})

test('a call nobody reported tool data for says so with a dash, not with "none"', async () => {
  show()

  expect(await screen.findByText(`${DASH} No tool calls were reported for this call.`)).toBeTruthy()
  expect(screen.queryByText('This call made no tool calls.')).toBeNull()
})

test('a call reported as making none says none', async () => {
  served = { ...bare, tool_calls: 0, tool_failures: 0 }
  show()

  expect(await screen.findByText('This call made no tool calls.')).toBeTruthy()
  expect(screen.queryByText(/No tool calls were reported/)).toBeNull()
})

test('a detail that would not load is said aloud, inside the drawer', async () => {
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => ({
      ok: false,
      status: 404,
      statusText: 'Not Found',
      json: async () => ({ error: 'no call c1 in org 1' }),
    })),
  )
  show()

  expect((await screen.findByRole('alert')).textContent).toContain('no call c1 in org 1')
})
