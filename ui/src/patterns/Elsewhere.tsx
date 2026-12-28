// A pattern and the orgs it was not learned on (S-152).
//
// Two cards, and only one of them can cost anything.
//
// **Check** asks how well this pattern's rule does on this org's own calls. That takes a
// model reading a sample of them, so it is the wizard's two clicks again on one button:
// the first starts a labelling job that parks on its price having read nothing, the
// button then carries that price, and the second click is the go.
//
// The go is the last thing this screen sends (S-155). The engine writes what the run
// measured on this pattern — here, for this org — as the job closes, so a tab closed
// after the go loses nothing. What is left to do here is watch, and then say which way it
// ended in the engine's own words.
//
// **Copy** writes the pattern's definition into another org. It is free and it says so,
// and it says what does not go: no call, no label, no match, and not the agreement, which
// was measured on this org's calls and would be a number nobody checked anywhere else.
// The copy arrives unmeasured, drawn as a dash, until somebody runs the check over there.

import { useEffect, useRef, useState } from 'react'
import * as api from '../api'
import { MODELS, Unauthorized } from '../api'
import type { Copied, Job, JobStatus, Org, Pattern } from '../api'
import { DASH } from '../format'
import { Cancelled, settle } from '../jobs'

const DEFAULT_SAMPLE = '25'
const DEFAULT_CAP = '2.00'

/** How the engine's note on a finished check opens when the check wrote its agreement on
 * the pattern, and only then. The words are the engine's (`WRITTEN` in
 * `engine/src/copy.rs`), and `engine/tests/copy.rs` fails if this line stops matching
 * them: a sentence is a poor thing to branch on, and this is the one place it is done. */
const WRITTEN = 'this check is written on pattern '

/** What to say of a finished check with no note at all. This engine always writes one, so
 * it is the answer to an engine that is not this one — and it is not "written". */
const UNSAID = 'the check finished and the engine did not say what it wrote'

/** Four places, and a dash for a price nobody reported: the wizard's rule, for its reason. */
const money = (usd: number | null) => (usd === null ? DASH : `$${usd.toFixed(4)}`)
const percent = (x: number) => `${Math.round(x * 100)}%`
const message = (e: unknown) => (e instanceof Error ? e.message : String(e))
/** The engine's note is a clause: lower case, no full stop. On a screen it is a sentence. */
const sentence = (said: string) => `${said.charAt(0).toUpperCase()}${said.slice(1)}.`

/** A check in flight: the job, and how many calls its price is for. */
type Run = { job: Job; calls: number }

export default function Elsewhere({
  pattern,
  orgs,
  onChanged,
  onError,
}: {
  pattern: Pattern
  /** Every org, so the ones this pattern is not in can be offered. */
  orgs: Org[]
  /** Something stored changed: a check wrote its agreement, or a copy was made. */
  onChanged: () => void
  onError: (e: unknown) => void
}) {
  const [model, setModel] = useState<string>(
    (MODELS as readonly string[]).includes(pattern.model ?? '') ? (pattern.model as string) : MODELS[0],
  )
  const [cap, setCap] = useState(DEFAULT_CAP)
  const [sample, setSample] = useState(DEFAULT_SAMPLE)
  const [run, setRun] = useState<Run | null>(null)
  /** What the last check wrote on this pattern, in the engine's words, and what it cost. */
  const [measured, setMeasured] = useState<string | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [refused, setRefused] = useState<string | null>(null)

  const others = orgs.filter((o) => o.id !== pattern.org_id)
  const [target, setTarget] = useState<number | null>(null)
  const chosen = others.find((o) => o.id === target) ?? others[0] ?? null
  const [copied, setCopied] = useState<(Copied & { to: string }) | null>(null)

  /** The go, once: true for the very next event, which a re-render is too late for. */
  const went = useRef(false)
  /** The job parked on its price, for the one moment state cannot be read: leaving. */
  const parked = useRef<number | null>(null)
  parked.current = run !== null && !went.current ? run.job.id : null

  const open = useRef(true)
  useEffect(() => {
    open.current = true
    return () => {
      open.current = false
      // A price nobody answered is a no. Otherwise the job holds the engine's slot for
      // the half hour it waits, behind a button that is no longer on any screen.
      if (parked.current !== null) void api.stop(parked.current).catch(() => {})
    }
  }, [])

  const watch = (id: number, until: JobStatus[], onTick: (job: Job) => void = () => {}) =>
    settle(id, until, () => open.current, onTick)

  async function during(what: string, work: () => Promise<void>) {
    setRefused(null)
    setBusy(what)
    try {
      await work()
    } catch (e) {
      if (e instanceof Cancelled) return
      if (e instanceof Unauthorized) onError(e)
      else setRefused(message(e))
    } finally {
      if (open.current) setBusy(null)
    }
  }

  const dollars = Number(cap)
  const capOk = cap.trim() !== '' && Number.isFinite(dollars) && dollars > 0
  const count = Number(sample.trim())
  const sampleOk = Number.isInteger(count) && count >= 1 && count <= 200
  const hasRule = pattern.rule != null
  /** Null is a job that parked with no price to approve: not free, unknown — and the
   * button that cannot say what a run costs must not be the one that buys it. */
  const priced = run === null ? null : run.job.estimate_usd

  /** Click one: start the job and let it park on its price. Reads nothing. */
  const priceIt = () =>
    during('Pricing the check…', async () => {
      const started = await api.checkPattern(pattern.id, { model, max_usd: dollars, last: count })
      const parked = await watch(started.id, ['waiting'])
      went.current = false
      setMeasured(null)
      setRun({ job: parked, calls: started.calls })
    })

  /** Click two: the go. Nothing is sent after it. */
  const spend = () =>
    during('Reading the calls…', async () => {
      if (run === null || went.current) return
      went.current = true
      await api.go(run.job.id)
      const end = await watch(run.job.id, ['done', 'stopped'], (job) =>
        setRun((r) => (r === null ? r : { ...r, job })),
      )
      setRun(null)
      if (end.status === 'stopped') {
        went.current = false
        setRefused(`Stopped. It cost ${money(end.cost_usd)} and nothing was written down.`)
        return
      }
      // The job wrote the agreement itself as it closed, or closed saying why it could
      // not. Either way that happened in the engine and is over; this only reports it.
      const cost = `It cost ${money(end.cost_usd)}.`
      if (end.note?.startsWith(WRITTEN)) {
        setMeasured(`${sentence(end.note)} ${cost}`)
        onChanged()
      } else {
        // Finished, and not on the pattern: an error, with the reason and what it cost.
        setRefused(`${sentence(end.note ?? UNSAID)} ${cost}`)
      }
    })

  /** The other answer to the price: nothing was read, and the slot goes back. */
  const decline = () =>
    during('Letting it go…', async () => {
      if (run === null) return
      await api.stop(run.job.id).catch(() => {})
      setRun(null)
      went.current = false
    })

  const stopRun = () => {
    if (run !== null) void api.stop(run.job.id).catch(() => {})
  }

  const copy = () =>
    during('Copying…', async () => {
      if (chosen === null) return
      const made = await api.copyPattern(pattern.id, chosen.id)
      setCopied({ ...made, to: chosen.name })
      onChanged()
    })

  return (
    <>
      <section className="card elsewhere">
        <h2>Check against this org&rsquo;s calls</h2>
        <p className="sub">
          {pattern.agreement == null
            ? 'This pattern has not been measured on this org’s calls. A model reads a sample of them and the rule is scored against what it says.'
            : `Measured here: the rule agrees with ${percent(pattern.agreement)}${
                pattern.sample_size == null ? '' : ` of ${pattern.sample_size} calls`
              }. Checking again reads a fresh sample of the newest calls.`}
        </p>

        <div className="settings">
          <div className="field">
            <label htmlFor="check-sample">Newest calls to read</label>
            <input
              id="check-sample"
              type="number"
              min="1"
              max="200"
              value={sample}
              onChange={(e) => setSample(e.target.value)}
              disabled={run !== null}
            />
          </div>
          <div className="field">
            <label htmlFor="check-model">Model</label>
            <select
              id="check-model"
              value={model}
              onChange={(e) => setModel(e.target.value)}
              disabled={run !== null}
            >
              {MODELS.map((m) => (
                <option key={m} value={m}>
                  {m}
                </option>
              ))}
            </select>
          </div>
          <div className="field">
            <label htmlFor="check-cap">Spend cap, in dollars</label>
            <input
              id="check-cap"
              type="number"
              min="0"
              step="0.5"
              value={cap}
              onChange={(e) => setCap(e.target.value)}
              disabled={run !== null}
            />
          </div>
        </div>

        <div className="actions">
          <button
            type="button"
            className="go"
            onClick={run === null ? priceIt : spend}
            disabled={
              busy !== null || !hasRule || !capOk || !sampleOk || (run !== null && priced === null)
            }
          >
            {run === null
              ? 'Price a check'
              : `Read ${run.calls} calls · up to ${money(priced)}`}
          </button>
          {run !== null && run.job.status !== 'running' && (
            <button type="button" className="no" onClick={decline} disabled={busy !== null}>
              Not now
            </button>
          )}
          {run?.job.status === 'running' && (
            <button type="button" className="no" onClick={stopRun}>
              Stop this run
            </button>
          )}
        </div>

        {!hasRule && <p className="hint">This pattern has no rule yet, so there is nothing to check.</p>}
        {run === null && hasRule && (
          <p className="hint">
            Pricing reads nothing and costs nothing. The price appears on this button, and
            no call is read until you press it again.
          </p>
        )}
        {run !== null && priced !== null && run.job.status !== 'running' && (
          <p className="hint">
            A ceiling, not a forecast. Nothing has been read yet; “Not now” reads nothing
            and hands the slot back.
          </p>
        )}
        {run !== null && priced === null && (
          <p className="hint">
            This check parked without a price, so there is nothing to approve and nothing
            has been read. Say “Not now” and price it again.
          </p>
        )}
        {run?.job.progress && busy !== null && (
          <p className="hint">
            <progress value={run.job.progress.done} max={run.job.progress.of} />{' '}
            {run.job.progress.done} of {run.job.progress.of}
          </p>
        )}
        {run?.job.status === 'running' && (
          <p className="hint">
            The engine writes what this run measures on the pattern when the run ends, so
            leaving this page does not lose it.
          </p>
        )}
        {measured !== null && (
          <p className="hint" role="status">
            {measured}
          </p>
        )}
      </section>

      <section className="card elsewhere">
        <h2>Copy to another org</h2>
        {others.length === 0 ? (
          <p className="sub">There is no other org to copy this to.</p>
        ) : (
          <>
            <p className="sub">
              The pattern&rsquo;s name, criterion, plan and rule go. No call, label or match
              goes with them, and neither does the agreement: it was measured on this
              org&rsquo;s calls. The copy is free, runs in free mode, and shows a dash for
              agreement until it is checked there.
            </p>
            <div className="settings">
              <div className="field">
                <label htmlFor="copy-org">To</label>
                <select
                  id="copy-org"
                  value={chosen?.id ?? ''}
                  onChange={(e) => setTarget(Number(e.target.value))}
                >
                  {others.map((o) => (
                    <option key={o.id} value={o.id}>
                      {o.name}
                    </option>
                  ))}
                </select>
              </div>
            </div>
            <div className="actions">
              <button type="button" onClick={copy} disabled={busy !== null || !hasRule}>
                Copy &middot; free
              </button>
            </div>
            {copied !== null && (
              <>
                <p className="hint" role="status">
                  Copied to {copied.to}. There, the rule matched {copied.matched} of{' '}
                  {copied.of} calls. Agreement there: {DASH} (not measured until it is
                  checked on that org&rsquo;s calls, from that org&rsquo;s patterns).
                </p>
                {copied.warnings.map((w) => (
                  <p className="error" role="alert" key={w}>
                    {w}
                  </p>
                ))}
              </>
            )}
          </>
        )}
      </section>

      {busy !== null && (
        <p className="hint" role="status">
          {busy}
        </p>
      )}
      {refused !== null && (
        <p className="error" role="alert">
          {refused}
        </p>
      )}
    </>
  )
}
