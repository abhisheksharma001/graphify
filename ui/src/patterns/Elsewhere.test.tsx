// S-152, where it can be seen: what leaves the browser when a pattern is copied or
// checked, and — the rule — that nothing which spends leaves before the price is on the
// button and the button is pressed again.
//
// `fetch` is stubbed and nothing above it.

import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { cleanup, render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'

import Elsewhere from './Elsewhere'
import type { Job, Org, Pattern } from '../api'

type Sent = { method: string; url: string; body: Record<string, unknown> | null }

const org = (id: number, name: string, provider: string): Org =>
  ({ id, name, provider, keep_days: null, max_calls: null }) as Org

const ORGS = [org(1, 'acme', 'vapi'), org(2, 'imports', 'file'), org(3, 'north', 'file')]

const PATTERN: Pattern = {
  id: 7,
  org_id: 1,
  name: 'wants a person',
  criterion: 'the caller asked for a person',
  assistant_ids: [],
  plan: null,
  rule: { any_phrases: ['real human'] },
  chart: null,
  model: 'opus',
  mode: 'free',
  daily_cap_usd: 1,
  sample_size: null,
  agreement: null,
  created_at: null,
  matched: null,
}

const job = (over: Partial<Job>): Job => ({
  id: 5,
  kind: 'label',
  status: 'waiting',
  progress: null,
  estimate_usd: 0.1094,
  cost_usd: null,
  output: null,
  note: null,
  log: '',
  created_at: '2026-01-01T00:00:00Z',
  finished_at: null,
  ...over,
})

let sent: Sent[]
let gone: boolean
/** What a parked check says it would cost. Null is the engine's invariant broken. */
let estimate: number | null
let warnings: string[]

beforeEach(() => {
  sent = []
  gone = false
  estimate = 0.1094
  warnings = []
  vi.stubGlobal(
    'fetch',
    vi.fn(async (input: string, init?: RequestInit) => {
      const url = String(input)
      const method = init?.method ?? 'GET'
      sent.push({ method, url, body: init?.body ? JSON.parse(String(init.body)) : null })
      const answer = (data: unknown) => ({ ok: true, status: 200, statusText: 'OK', json: async () => data })

      if (method === 'POST' && url === '/api/patterns/7/copy') {
        return answer({
          pattern: { ...PATTERN, id: 8, org_id: 2 },
          matched: 1,
          of: 4,
          warnings,
        })
      }
      if (method === 'POST' && url === '/api/patterns/7/check') {
        return answer({ id: 5, status: 'running', calls: 3 })
      }
      if (method === 'POST' && url === '/api/jobs/5/go') {
        gone = true
        return answer({ id: 5, status: 'running' })
      }
      if (method === 'POST' && url === '/api/jobs/5/stop') return answer({ id: 5, status: 'expired' })
      if (url === '/api/jobs/5') {
        return answer(
          gone
            ? job({ status: 'done', cost_usd: 0.0312, finished_at: '2026-01-01T00:00:09Z' })
            : job({ estimate_usd: estimate }),
        )
      }
      if (method === 'POST' && url === '/api/patterns/7/agreement') {
        return answer({
          agreement: 2 / 3,
          agreed: 2,
          of: 3,
          matched_by_rule: 1,
          matched_by_model: 2,
          gone: 0,
          pattern: { ...PATTERN, agreement: 2 / 3, sample_size: 3 },
        })
      }
      throw new Error(`asked for something this test does not serve: ${method} ${url}`)
    }),
  )
})

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})

const show = (pattern: Pattern = PATTERN, orgs: Org[] = ORGS) => {
  const changed = vi.fn()
  render(<Elsewhere pattern={pattern} orgs={orgs} onChanged={changed} onError={() => {}} />)
  return changed
}

const posts = (suffix: string) => sent.filter((r) => r.method === 'POST' && r.url.endsWith(suffix))

describe('checking a pattern against this org’s calls', () => {
  test('nothing is sent until a button is pressed', () => {
    show()

    expect(sent).toHaveLength(0)
  })

  test('the first click prices and reads nothing; the price is on the button', async () => {
    const user = userEvent.setup()
    show()

    await user.click(screen.getByRole('button', { name: 'Price a check' }))
    await screen.findByRole('button', { name: 'Read 3 calls · up to $0.1094' })

    expect(posts('/check')).toHaveLength(1)
    // The pattern's own model is offered first; the cap and the sample are the defaults.
    expect(posts('/check')[0].body).toEqual({ model: 'opus', max_usd: 2, last: 25 })
    expect(posts('/go')).toHaveLength(0)
    expect(posts('/agreement')).toHaveLength(0)
  })

  test('the second click is the go, sent once, and what it measured is written down', async () => {
    const user = userEvent.setup()
    const changed = show()

    await user.click(screen.getByRole('button', { name: 'Price a check' }))
    await user.dblClick(await screen.findByRole('button', { name: /^Read 3 calls/ }))
    await screen.findByText(/The rule agrees with 67% of the sample/)

    expect(posts('/go')).toHaveLength(1)
    expect(posts('/agreement')).toHaveLength(1)
    expect(posts('/agreement')[0].body).toEqual({ job: 5 })
    expect(screen.getByText(/It cost \$0\.0312/)).toBeTruthy()
    expect(changed).toHaveBeenCalledTimes(1)
  })

  test('“Not now” hands the slot back, and nothing was read or recorded', async () => {
    const user = userEvent.setup()
    show()

    await user.click(screen.getByRole('button', { name: 'Price a check' }))
    await user.click(await screen.findByRole('button', { name: 'Not now' }))
    await screen.findByRole('button', { name: 'Price a check' })

    expect(posts('/stop')).toHaveLength(1)
    expect(posts('/go')).toHaveLength(0)
    expect(posts('/agreement')).toHaveLength(0)
  })

  test('leaving with a price unanswered is a no, and leaving after the go is not', async () => {
    const user = userEvent.setup()
    show()
    await user.click(screen.getByRole('button', { name: 'Price a check' }))
    await screen.findByRole('button', { name: /^Read 3 calls/ })

    cleanup()

    expect(posts('/stop')).toHaveLength(1)
    expect(posts('/go')).toHaveLength(0)

    show()
    await user.click(screen.getByRole('button', { name: 'Price a check' }))
    await user.click(await screen.findByRole('button', { name: /^Read 3 calls/ }))
    await screen.findByText(/The rule agrees with/)
    cleanup()

    expect(posts('/stop')).toHaveLength(1)
  })

  test('a check that parked without a price cannot be approved', async () => {
    estimate = null
    const user = userEvent.setup()
    show()

    await user.click(screen.getByRole('button', { name: 'Price a check' }))
    const button = await screen.findByRole('button', { name: `Read 3 calls · up to —` })

    expect(button).toHaveProperty('disabled', true)
    await user.click(button)
    expect(posts('/go')).toHaveLength(0)
  })

  test('a cap of nothing, or a sample of nothing, prices nothing', async () => {
    const user = userEvent.setup()
    show()

    await user.clear(screen.getByLabelText('Spend cap'))
    expect(screen.getByRole('button', { name: 'Price a check' })).toHaveProperty('disabled', true)
    await user.type(screen.getByLabelText('Spend cap'), '1')
    await user.clear(screen.getByLabelText('Newest calls to read'))
    await user.type(screen.getByLabelText('Newest calls to read'), '0')
    expect(screen.getByRole('button', { name: 'Price a check' })).toHaveProperty('disabled', true)
    expect(sent).toHaveLength(0)
  })

  test('an unmeasured pattern says so, and a measured one says where and on how many', () => {
    show()
    expect(screen.getByText(/has not been measured on this org’s calls/)).toBeTruthy()
    cleanup()

    show({ ...PATTERN, agreement: 0.92, sample_size: 25 })
    expect(screen.getByText(/Measured here: the rule agrees with 92% of 25 calls/)).toBeTruthy()
  })
})

describe('copying a pattern to another org', () => {
  test('offers every org but its own, and sends the one chosen', async () => {
    const user = userEvent.setup()
    const changed = show()

    const picker = screen.getByLabelText('To') as HTMLSelectElement
    expect([...picker.options].map((o) => o.textContent)).toEqual(['imports', 'north'])

    await user.click(screen.getByRole('button', { name: 'Copy · free' }))
    await screen.findByText(/Copied to imports/)

    expect(posts('/copy')).toHaveLength(1)
    expect(posts('/copy')[0].body).toEqual({ org: 2 })
    // One request: a copy starts no job and asks for no price.
    expect(sent).toHaveLength(1)
    expect(changed).toHaveBeenCalledTimes(1)
  })

  test('says what it counted there, and that agreement there is not known', async () => {
    const user = userEvent.setup()
    show()

    await user.click(screen.getByRole('button', { name: 'Copy · free' }))

    const said = await screen.findByText(/Copied to imports/)
    expect(said.textContent).toContain('the rule matched 1 of 4 calls')
    // A dash, not 0% and not the first org's figure.
    expect(said.textContent).toContain('Agreement there: —')
  })

  test('shows what will not mean there what it meant here', async () => {
    warnings = ['ended_reasons ["x"] are vapi\'s own codes for how a call ended.']
    const user = userEvent.setup()
    show()

    await user.click(screen.getByRole('button', { name: 'Copy · free' }))

    expect(await screen.findByText(/own codes for how a call ended/)).toBeTruthy()
  })

  test('says so when there is nowhere to copy to', () => {
    show(PATTERN, [ORGS[0]])

    expect(screen.getByText('There is no other org to copy this to.')).toBeTruthy()
    expect(screen.queryByRole('button', { name: 'Copy · free' })).toBeNull()
  })

  test('a pattern with no rule can be neither copied nor checked', async () => {
    show({ ...PATTERN, rule: null })

    expect(screen.getByRole('button', { name: 'Copy · free' })).toHaveProperty('disabled', true)
    expect(screen.getByRole('button', { name: 'Price a check' })).toHaveProperty('disabled', true)
    await waitFor(() => expect(sent).toHaveLength(0))
  })
})
