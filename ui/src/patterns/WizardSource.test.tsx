// S-150: the wizard asks for a source, not for one platform.
//
// Step 1 used to assume an account with agents in it: a picker of assistants and a
// checkbox that fetched the picked agent's prompt. An org filled from a file has neither,
// so the checkbox sat disabled for ever under a hint telling the reader to select an
// assistant that did not exist. What is asserted here is what the screen offers for each
// kind of source, and — the part a build cannot see — what leaves the browser when the
// plan is drafted.
//
// `fetch` is stubbed and nothing above it, as in `Wizard.test.tsx`.

import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'

import Wizard from './Wizard'
import { sourceOf } from '../api'
import type { Assistant, Job, Org, Source } from '../api'

type Sent = { method: string; url: string; body: Record<string, unknown> }

const PULLED: Source = { provider: 'vapi', secrets: ['vapi'], reports: [], catalog: true }
const FILE: Source = { provider: 'file', secrets: [], reports: [], catalog: false }

const FRONT_DESK = { id: 'a1', name: 'Front desk' } as Assistant

const PLAN = {
  rows: [{ if_: 'the caller asked for a person', then: 'counts' }],
  questions: [],
  confidence: 0.97,
  expressible: true,
  reason: '',
  usd: 0.004,
}

let sent: Sent[]

beforeEach(() => {
  sent = []
  vi.stubGlobal(
    'fetch',
    vi.fn(async (input: string, init?: RequestInit) => {
      const url = String(input)
      const method = init?.method ?? 'GET'
      sent.push({ method, url, body: init?.body ? JSON.parse(String(init.body)) : {} })
      const answer = (data: unknown) => ({ ok: true, status: 200, statusText: 'OK', json: async () => data })

      if (method === 'POST' && url.startsWith('/api/patterns/plan')) return answer({ id: 1, status: 'running' })
      if (url.startsWith('/api/assistants/a1/prompt')) {
        return answer({ id: 'a1', system_prompt: 'You are the front desk.' })
      }
      if (url === '/api/jobs/1') {
        const job: Job = {
          id: 1,
          kind: 'plan',
          status: 'done',
          progress: null,
          estimate_usd: 0.04,
          cost_usd: 0.004,
          output: PLAN,
          note: null,
          log: '',
          created_at: '2026-01-01T00:00:00Z',
          finished_at: '2026-01-01T00:00:02Z',
        }
        return answer(job)
      }
      throw new Error(`the wizard asked for something this test does not serve: ${url}`)
    }),
  )
})

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const show = (source: Source | null | undefined, assistants: Assistant[] = []) =>
  render(<Wizard org={1} source={source} assistants={assistants} onError={() => {}} />)

/** From step 1 as it stands to a drafted plan, and the one request that carried it. */
async function draft(user: ReturnType<typeof userEvent.setup>) {
  await user.click(screen.getByRole('button', { name: 'Next' }))
  await user.type(screen.getByLabelText('In a line'), 'asked for a person')
  await user.click(screen.getByRole('button', { name: 'Draft the plan' }))
  await screen.findByText(PLAN.rows[0].if_)
  const plans = sent.filter((r) => r.method === 'POST' && r.url.startsWith('/api/patterns/plan'))
  expect(plans).toHaveLength(1)
  return plans[0].body
}

const promptReads = () => sent.filter((r) => r.url.includes('/prompt'))

describe('a source with a catalog', () => {
  test('is offered the read, and the prompt it fetches goes with the plan', async () => {
    const user = userEvent.setup()
    show(PULLED, [FRONT_DESK])

    expect(screen.queryByLabelText('The agent’s prompt')).toBeNull()
    await user.selectOptions(screen.getByLabelText('Assistants'), 'a1')
    await user.click(screen.getByRole('checkbox'))

    const body = await draft(user)
    expect(promptReads()).toHaveLength(1)
    expect(body.system_prompt).toBe('# Front desk\n\nYou are the front desk.')
  })

  test('keeps its picker even while it is empty, because a sync will fill it', () => {
    show(PULLED, [])

    expect(screen.getByLabelText('Assistants')).toBeTruthy()
    expect(screen.getByRole('checkbox')).toHaveProperty('disabled', true)
  })

  test('says where the calls come from', () => {
    show(PULLED, [])

    expect(screen.getByText('Calls in this org come from: Vapi.')).toBeTruthy()
  })
})

describe('a source with no catalog', () => {
  test('gets a paste box and no read, and no empty picker', () => {
    show(FILE, [])

    expect(screen.getByLabelText('The agent’s prompt').tagName).toBe('TEXTAREA')
    expect(screen.queryByRole('checkbox')).toBeNull()
    expect(screen.queryByLabelText('Assistants')).toBeNull()
    expect(screen.getByText(/This source lists no agents/)).toBeTruthy()
    expect(screen.getByText('Calls in this org come from: File import.')).toBeTruthy()
  })

  test('sends what was pasted with the plan, and asks the engine for no prompt', async () => {
    const user = userEvent.setup()
    show(FILE, [])

    await user.type(screen.getByLabelText('The agent’s prompt'), '  You book haircuts.  ')

    const body = await draft(user)
    expect(body.system_prompt).toBe('You book haircuts.')
    expect(promptReads()).toHaveLength(0)
  })

  test('sends no prompt at all when nothing was pasted', async () => {
    const user = userEvent.setup()
    show(FILE, [])

    const body = await draft(user)
    // Absent, not empty: the brain skips the prompt block for an absent one, and a
    // heading with nothing under it is not the same absence.
    expect('system_prompt' in body).toBe(false)
  })

  test('nothing is sent anywhere until the plan is asked for', async () => {
    const user = userEvent.setup()
    show(FILE, [])

    await user.type(screen.getByLabelText('The agent’s prompt'), 'You book haircuts.')
    await user.click(screen.getByRole('button', { name: 'Next' }))

    expect(sent).toHaveLength(0)
  })
})

describe('a source nobody has described', () => {
  // The list has not arrived, or the org is on a provider this build does not list. A
  // paste box always works; an offer to read might be an offer of nothing.
  test.each([null, undefined])('is treated as having no catalog (%s)', (source) => {
    show(source, [])

    expect(screen.getByLabelText('The agent’s prompt').tagName).toBe('TEXTAREA')
    expect(screen.queryByRole('checkbox')).toBeNull()
    expect(screen.getByText('Calls in this org.')).toBeTruthy()
  })

  test('still shows the agents it has, if the engine listed any', () => {
    show(null, [FRONT_DESK])

    expect(screen.getByLabelText('Assistants')).toBeTruthy()
  })
})

describe('which source an org is on', () => {
  const org = (provider: string | null) =>
    ({ id: 1, name: 'o', provider, keep_days: null, max_calls: null }) as Org

  test('is the one its provider names', () => {
    expect(sourceOf(org('file'), [PULLED, FILE])).toBe(FILE)
  })

  test('is the first listed for an org that predates the column, as the engine has it', () => {
    expect(sourceOf(org(null), [PULLED, FILE])).toBe(PULLED)
  })

  test('is not known for a provider the list does not have, or before the list arrives', () => {
    expect(sourceOf(org('carrier-pigeon'), [PULLED, FILE])).toBeNull()
    expect(sourceOf(org('file'), [])).toBeNull()
    expect(sourceOf(undefined, [PULLED, FILE])).toBeNull()
  })
})
