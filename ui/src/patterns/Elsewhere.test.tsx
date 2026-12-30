// S-152, where it can be seen: what leaves the browser when a pattern is copied or
// checked, and — the rule — that nothing which spends leaves before the price is on the
// button and the button is pressed again.
//
// S-155: and that nothing leaves after it. The go is the last request of a check. The
// engine writes the agreement as the job closes, so the stub below does not serve
// `POST …/agreement` at all: a screen that still asked for it would fail every test that
// runs a check to its end.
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

/** The engine's sentence on a check that wrote its agreement as it closed, word for word
 * as `engine/src/copy.rs` writes it. */
const WROTE =
  'this check is written on pattern 7: the rule and the model agree on 2 of 3 calls; the rule matched 1 and the model 2'
/** And on one that closed, paid for, with nothing to measure. */
const WROTE_NOTHING =
  'this check wrote nothing on pattern 7: job 5 labelled no calls; what it returned is kept in this job'

let sent: Sent[]
let gone: boolean
/** What a parked check says it would cost. Null is the engine's invariant broken. */
let estimate: number | null
let warnings: string[]
/** What the engine says about the check once it is done. */
let note: string | null
/** How many more times the job is found still running after its go. */
let reading: number

beforeEach(() => {
  sent = []
  gone = false
  estimate = 0.1094
  warnings = []
  note = WROTE
  reading = 0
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
        if (!gone) return answer(job({ estimate_usd: estimate }))
        if (reading > 0) {
          reading -= 1
          return answer(job({ status: 'running' }))
        }
        return answer(
          job({ status: 'done', cost_usd: 0.0312, note, finished_at: '2026-01-01T00:00:09Z' }),
        )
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
/** Everything sent that was not a read, in the order it went. */
const asked = () => sent.filter((r) => r.method !== 'GET').map((r) => r.url)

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

  test('the second click is the go, and it is the last thing sent', async () => {
    const user = userEvent.setup()
    const changed = show()

    await user.click(screen.getByRole('button', { name: 'Price a check' }))
    await user.click(await screen.findByRole('button', { name: /^Read 3 calls/ }))
    const said = await screen.findByText(/This check is written on pattern 7/)

    expect(posts('/go')).toHaveLength(1)
    // S-155. The engine wrote the agreement as the job closed; nothing asks it to.
    expect(posts('/agreement')).toHaveLength(0)
    // Two requests that are not a read, in the whole check: the price and the go.
    expect(asked()).toEqual(['/api/patterns/7/check', '/api/jobs/5/go'])
    // What the engine said it wrote, whole, and what the run cost.
    expect(said.textContent).toBe(
      'This check is written on pattern 7: the rule and the model agree on 2 of 3 calls; the rule matched 1 and the model 2. It cost $0.0312.',
    )
    expect(said.className).toBe('hint')
    // The pattern is asked for again, once: its figure is the engine's and has changed.
    expect(changed).toHaveBeenCalledTimes(1)
    expect(screen.getByRole('button', { name: 'Price a check' })).toBeTruthy()
  })

  test('a double click on the price is one go', async () => {
    // Still reading when the second click lands, which is when a second go could be sent.
    reading = 1
    const user = userEvent.setup()
    show()

    await user.click(screen.getByRole('button', { name: 'Price a check' }))
    await user.dblClick(await screen.findByRole('button', { name: /^Read 3 calls/ }))
    await screen.findByText(/This check is written on pattern 7/, undefined, { timeout: 3000 })

    expect(asked()).toEqual(['/api/patterns/7/check', '/api/jobs/5/go'])
  })

  test('a check that closed without writing says so, says why, and says what it cost', async () => {
    note = WROTE_NOTHING
    const user = userEvent.setup()
    const changed = show()

    await user.click(screen.getByRole('button', { name: 'Price a check' }))
    await user.click(await screen.findByRole('button', { name: /^Read 3 calls/ }))
    const said = await screen.findByText(/This check wrote nothing on pattern 7/)

    // Paid for and not on the pattern is an error, not a result, and nothing is retried.
    expect(said.className).toBe('error')
    expect(said.textContent).toBe(
      'This check wrote nothing on pattern 7: job 5 labelled no calls; what it returned is kept in this job. It cost $0.0312.',
    )
    expect(posts('/agreement')).toHaveLength(0)
    expect(changed).not.toHaveBeenCalled()
    // Not stuck on a spent button: the next check can be priced.
    expect(screen.getByRole('button', { name: 'Price a check' })).toBeTruthy()
  })

  test('a finished check the engine said nothing about is not reported as written', async () => {
    note = null
    const user = userEvent.setup()
    const changed = show()

    await user.click(screen.getByRole('button', { name: 'Price a check' }))
    await user.click(await screen.findByRole('button', { name: /^Read 3 calls/ }))
    const said = await screen.findByText(/the engine did not say what it wrote/)

    expect(said.className).toBe('error')
    expect(said.textContent).toContain('It cost $0.0312.')
    expect(changed).not.toHaveBeenCalled()
  })

  test('a sentence that only mentions a written check is not one', async () => {
    // The engine's words open the note or they are not the engine's verdict: a reason
    // quoting a pattern's own name can hold anything.
    note = `this check wrote nothing on pattern 7: rule of "${WROTE}" is not valid; what it returned is kept in this job`
    const user = userEvent.setup()
    const changed = show()

    await user.click(screen.getByRole('button', { name: 'Price a check' }))
    await user.click(await screen.findByRole('button', { name: /^Read 3 calls/ }))
    const said = await screen.findByText(/This check wrote nothing on pattern 7/)

    expect(said.className).toBe('error')
    expect(changed).not.toHaveBeenCalled()
  })

  test('while the calls are being read the screen says leaving loses nothing', async () => {
    reading = 1
    const user = userEvent.setup()
    show()

    await user.click(screen.getByRole('button', { name: 'Price a check' }))
    await user.click(await screen.findByRole('button', { name: /^Read 3 calls/ }))

    expect(await screen.findByText(/leaving this page does not lose it/)).toBeTruthy()
    expect(screen.getByRole('button', { name: 'Stop this run' })).toBeTruthy()
    await screen.findByText(/This check is written on pattern 7/, undefined, { timeout: 3000 })
    expect(screen.queryByText(/leaving this page does not lose it/)).toBeNull()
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
    await screen.findByText(/This check is written on pattern 7/)
    cleanup()

    expect(posts('/stop')).toHaveLength(1)
  })

  test('leaving while the calls are being read stops nothing and asks for nothing', async () => {
    // The tab closed between the go and the end: S-152's gap. Nothing was ever going to
    // be sent from here after this, which is why the record cannot be this screen's job.
    reading = 1000
    const user = userEvent.setup()
    show()
    await user.click(screen.getByRole('button', { name: 'Price a check' }))
    await user.click(await screen.findByRole('button', { name: /^Read 3 calls/ }))
    await screen.findByRole('button', { name: 'Stop this run' })

    cleanup()
    const after = sent.length
    await new Promise((later) => setTimeout(later, 900))

    // Not one request more: no stop, no record, and the watch itself has given up.
    expect(sent).toHaveLength(after)
    expect(posts('/stop')).toHaveLength(0)
    expect(posts('/agreement')).toHaveLength(0)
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

    await user.clear(screen.getByLabelText('Spend cap, in dollars'))
    expect(screen.getByRole('button', { name: 'Price a check' })).toHaveProperty('disabled', true)
    await user.type(screen.getByLabelText('Spend cap, in dollars'), '1')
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

/** Focus stays on the button through all of these, so a message nobody is told about is
 * one a screen reader user never gets (WCAG 4.1.3). */
describe('what happened is announced, not only drawn', () => {
  const priceAndGo = async () => {
    const user = userEvent.setup()
    await user.click(screen.getByRole('button', { name: 'Price a check' }))
    await user.click(await screen.findByRole('button', { name: /^Read 3 calls/ }))
  }

  test('a check that wrote its agreement is a status', async () => {
    show()
    await priceAndGo()
    await waitFor(() =>
      expect(screen.getAllByRole('status').some((e) => e.textContent?.includes('It cost $0.0312'))).toBe(true),
    )
    expect(screen.queryByRole('alert')).toBeNull()
  })

  test('a check that wrote nothing is an alert', async () => {
    note = WROTE_NOTHING
    show()
    await priceAndGo()
    expect((await screen.findByRole('alert')).textContent).toContain('It cost $0.0312')
  })

  test('the busy line is a status while the calls are read', async () => {
    reading = 1000
    show()
    await priceAndGo()
    await waitFor(() =>
      expect(screen.getAllByRole('status').map((e) => e.textContent?.trim())).toContain('Reading the calls…'),
    )
  })

  test('a copy is a status, and what will not carry over is an alert', async () => {
    warnings = ['own codes for how a call ended']
    show()
    await userEvent.setup().click(screen.getByRole('button', { name: 'Copy · free' }))
    await waitFor(() =>
      expect(screen.getAllByRole('status').some((e) => e.textContent?.includes('Copied to imports'))).toBe(true),
    )
    expect(screen.getByRole('alert').textContent).toContain('own codes')
  })
})
