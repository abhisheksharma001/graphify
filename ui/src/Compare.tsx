// Orgs side by side (S-141).
//
// Four things, each over the same window, each per org: how calls ended, how long a turn
// took, what a minute cost, and how often a call was handed on. Every number on this
// screen belongs to one org. Nothing is summed or averaged across them — the orgs may be
// on different sources, and a figure over two orgs of which one cannot report the column
// would be a figure about the other.
//
// An org can be missing from a chart for two reasons, and the screen keeps them apart:
// "not reported" is the source's declaration (`/api/sources`, via `reports.ts`); "—" is a
// source that could have said and, on these calls, did not.

import { useEffect, useState } from 'react'
import * as api from './api'
import type { Comparison, Org, OrgSummary, Source } from './api'
import OrgBars from './charts/OrgBars'
import type { OrgRow } from './charts/OrgBars'
import OrgEnded from './charts/OrgEnded'
import { providersOf } from './filters'
import { count, DASH, millis, percent, perMinute } from './format'
import { ratePerMinute, USD } from './money'
import { absent, absentNote, unreported, sourceOf } from './reports'
import ScrollX from './ScrollX'

/** The spans a comparison is offered over. Longer than the dashboard's, because a rate
 * per org needs calls to be a rate of, and no longer than retention keeps them. */
export const SPANS = ['1d', '7d', '14d'] as const

/** The columns each figure is made of. */
const ENDED = ['ended_group']
const LATENCY = ['lat_turn_p50_ms', 'lat_turn_p95_ms']
const COST_RATE = ['cost', 'duration_s']
const TRANSFER = ['transferred']

/** The same two hues the dashboard's turn-latency chart draws its percentiles in. */
const PERCENTILES = [
  { key: 'p50', label: 'p50', colour: 'var(--s-6)' },
  { key: 'p95', label: 'p95', colour: 'var(--s-7)' },
]

/** An org's cost per minute in every unit it was charged in, dollars first. Each is its
 * own figure in its own unit; an org charged in two units has two, side by side and not
 * added (S-144). Empty when no call was both priced and timed. */
export function rates(o: OrgSummary): string[] {
  return [
    ...(o.cost_per_minute === null ? [] : [ratePerMinute(o.cost_per_minute, USD)]),
    ...o.cost_other.map((u) =>
      u.currency === null
        ? `${u.calls} call${u.calls === 1 ? '' : 's'} priced with no unit stated`
        : ratePerMinute(u.cost_per_minute, u.currency),
    ),
  ]
}

/** The orgs with a place on a dollar axis: every org but the ones charged only in
 * something else. Those have no dollar rate, and no bar is not the same as a dollar rate
 * nobody reported — so they are left off and named, with their own figures, underneath. */
export const onDollarAxis = (orgs: OrgSummary[]) =>
  orgs.filter((o) => o.cost_per_minute !== null || o.cost_other.length === 0)

/** The sentence for costs that are not on the dollar axis, or '' when there are none. */
export function otherUnits(orgs: OrgSummary[]): string {
  const named = orgs
    .filter((o) => o.cost_other.length > 0)
    .map((o) => `${o.name} (${rates({ ...o, cost_per_minute: null }).join(', ')})`)
  return named.length === 0
    ? ''
    : `In another unit, so not on this axis and not converted: ${named.join('; ')}.`
}

export default function Compare({
  orgs,
  sources,
  onError,
}: {
  orgs: Org[]
  /** What each source declared it can report. Null until the engine has answered. */
  sources: Source[] | null
  onError: (e: unknown) => void
}) {
  const [span, setSpan] = useState<string>('7d')
  const [provider, setProvider] = useState<string>('')
  const [data, setData] = useState<{ query: string; result: Comparison } | null>(null)

  const params = new URLSearchParams({ window: span })
  if (provider) params.set('provider', provider)
  const query = params.toString()

  useEffect(() => {
    let live = true
    api
      .compare(new URLSearchParams(query))
      .then((result) => live && setData({ query, result }))
      .catch((e) => live && onError(e))
    return () => {
      live = false
    }
  }, [query, onError])

  const stale = data !== null && data.query !== query
  const list = data?.result.orgs ?? []
  const members = list.map((o) => ({ name: o.name, provider: o.provider }))
  const not = (needs: string[], needing: 'any' | 'each' = 'any') =>
    absent(members, sources, needs, needing)
  /** The orgs that can be in a series: everyone its source does not rule out. */
  const able = (needs: string[], needing: 'any' | 'each' = 'any') => {
    const out = new Set(not(needs, needing).map((a) => a.name))
    return list.filter((o) => !out.has(o.name))
  }
  const row = (o: OrgSummary, values: OrgRow['values'], basis?: string): OrgRow => ({
    name: o.name,
    provider: o.provider,
    values,
    basis,
  })

  return (
    <>
      <div className="filters">
        <div className="field">
          <label htmlFor="compare-provider">Source</label>
          <select
            id="compare-provider"
            value={provider}
            onChange={(e) => setProvider(e.target.value)}
          >
            <option value="">all sources</option>
            {providersOf(orgs).map((p) => (
              <option key={p} value={p}>
                {p}
              </option>
            ))}
          </select>
        </div>
        <div className="field">
          <span className="label">Window</span>
          <div className="presets" role="group" aria-label="Window">
            {SPANS.map((w) => (
              <button key={w} type="button" aria-pressed={span === w} onClick={() => setSpan(w)}>
                {w}
              </button>
            ))}
          </div>
        </div>
        <p className="hint bar-note">
          Every figure is one org&rsquo;s own, over the last {span}. Nothing here is summed
          or averaged across orgs.
        </p>
      </div>

      {data === null ? (
        <p className="notice">Loading…</p>
      ) : list.length === 0 ? (
        <p className="notice">No orgs on this source.</p>
      ) : (
        <>
          <Summary orgs={list} sources={sources} stale={stale} />
          <div className="pack">
            <div className="wide">
              <OrgEnded orgs={able(ENDED)} note={absentNote(not(ENDED))} stale={stale} />
            </div>
            <OrgBars
              title="Turn latency"
              sub="The p50 and the p95 of a turn, over the calls that reported one."
              rows={able(LATENCY).map((o) =>
                row(o, { p50: o.latency_p50, p95: o.latency_p95 }, `of ${o.calls} calls`),
              )}
              series={PERCENTILES}
              format={millis}
              note={absentNote(not(LATENCY))}
              stale={stale}
            />
            <OrgBars
              title="Cost per minute"
              sub="Cost over minutes of call, for the calls that reported both. In US dollars."
              rows={onDollarAxis(able(COST_RATE, 'each')).map((o) =>
                row(
                  o,
                  { rate: o.cost_per_minute },
                  `over ${o.priced_calls} of ${o.calls} calls`,
                ),
              )}
              series={[{ key: 'rate', label: 'cost per minute', colour: 'var(--s-1)' }]}
              format={perMinute}
              tick={(v) => (v === null ? DASH : `$${v.toFixed(2)}`)}
              note={
                [otherUnits(able(COST_RATE, 'each')), absentNote(not(COST_RATE, 'each'))]
                  .filter(Boolean)
                  .join(' ') || undefined
              }
              stale={stale}
            />
            <OrgBars
              title="Transfer rate"
              sub="Calls handed to somebody else, among the calls that said either way."
              rows={able(TRANSFER).map((o) =>
                row(
                  o,
                  { rate: o.transfer_rate },
                  `${count(o.transfers)} of ${o.transfer_known} calls that said, of ${o.calls}`,
                ),
              )}
              series={[{ key: 'rate', label: 'transfer rate', colour: 'var(--s-1)' }]}
              format={percent}
              tick={(v) => (v === null ? DASH : `${Math.round(v * 100)}%`)}
              note={absentNote(not(TRANSFER))}
              stale={stale}
            />
          </div>
        </>
      )}
    </>
  )
}

/** The whole comparison as one table, above the charts that each take a column of it.
 *
 * A cell is one of three things: a number; "—", a source that could have reported it and
 * on these calls did not; or "not reported", a source that never will. */
function Summary({
  orgs,
  sources,
  stale,
}: {
  orgs: OrgSummary[]
  sources: Source[] | null
  stale: boolean
}) {
  const cell = (o: OrgSummary, needs: string[], text: string, each = false) => {
    const missing = unreported(needs, sourceOf(sources, o.provider))
    const out = each ? missing.length > 0 : missing.length === needs.length
    return out ? <span className="unreported">not reported</span> : text
  }
  return (
    <section className="card compare-summary">
      <h2>Side by side</h2>
      <p className="sub">
        One row per org. A dash is a value these calls did not carry; &ldquo;not
        reported&rdquo; is a column that org&rsquo;s source never fills.
      </p>
      <div className={stale ? 'stale' : undefined}>
        <ScrollX label="Side by side">
          <table>
            <thead>
              <tr>
                <th>Org</th>
                <th className="name">Source</th>
                <th>Calls</th>
                <th>Turn p50</th>
                <th>Turn p95</th>
                <th>Cost per minute</th>
                <th>Transfer rate</th>
              </tr>
            </thead>
            <tbody>
              {orgs.map((o) => (
                <tr key={o.org_id}>
                  <td>{o.name}</td>
                  <td className="name">{o.provider}</td>
                  <td>{o.calls}</td>
                  <td>{cell(o, ['lat_turn_p50_ms'], millis(o.latency_p50))}</td>
                  <td>{cell(o, ['lat_turn_p95_ms'], millis(o.latency_p95))}</td>
                  <td>{cell(o, COST_RATE, rates(o).join(' · ') || DASH, true)}</td>
                  <td>{cell(o, TRANSFER, percent(o.transfer_rate))}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </ScrollX>
      </div>
    </section>
  )
}
