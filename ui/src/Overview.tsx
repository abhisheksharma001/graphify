// All orgs at once (S-143).
//
// Every other screen is one org. This one is the list of them: how many there are, how
// many calls they had between them, where those calls fell in time, and a row per org
// that leads into that org's dashboard.
//
// Two kinds of number are on it and they are kept apart. Counts are added across orgs — a
// call is a call. Anything measured is added only over the orgs whose source reports it,
// and the tile says how many orgs that was and names the ones left out: a total that
// quietly skipped an org is a total about fewer orgs than it says.

import { useEffect, useState } from 'react'
import * as api from './api'
import type { Comparison, Org, OrgSummary, Source } from './api'
import OrgCalls from './charts/OrgCalls'
import { SPANS } from './Compare'
import { providersOf } from './filters'
import { DASH, full, money } from './format'
import { amount, USD } from './money'
import { absent, absentNote, sourceOf, unreported } from './reports'
import ScrollX from './ScrollX'

const COST = ['cost']

/** What the cost tile says: a sum over the orgs that reported one, and who is not in it.
 *
 * Three ways an org can be out, three different sentences: its source never reports cost
 * (`absent`); it could have and none of these calls was priced; or it had no calls. Only
 * the first two are worth a word — an org with no calls spent nothing and that is not a
 * gap in the figure. */
/** What an org was charged over the window, in every unit it was charged in, dollars
 * first. Side by side, never added. Empty when nothing was priced. */
export function costs(o: Pick<OrgSummary, 'cost' | 'cost_other'>): string[] {
  return [
    ...(o.cost === null ? [] : [amount(o.cost, USD)]),
    ...o.cost_other.map((u) =>
      u.currency === null
        ? `${u.calls} call${u.calls === 1 ? '' : 's'} priced with no unit stated`
        : amount(u.cost, u.currency),
    ),
  ]
}

export function costAcross(
  orgs: OrgSummary[],
  sources: Source[] | null,
): { value: number | null; over: number; of: number; note: string } {
  const out = absent(orgs, sources, COST)
  const cannot = new Set(out.map((a) => a.name))
  const able = orgs.filter((o) => !cannot.has(o.name))
  const priced = able.filter((o) => o.cost !== null)
  // Charged, but not in dollars: neither unpriced nor part of a dollar total (S-144).
  const elsewhere = able.filter((o) => o.cost_other.length > 0)
  const unpriced = able
    .filter((o) => o.cost === null && o.calls > 0 && o.cost_other.length === 0)
    .map((o) => o.name)
  const notes = [
    elsewhere.length > 0
      ? `In another unit, so not added and not converted: ${elsewhere
          .map((o) => `${o.name} (${costs({ ...o, cost: null }).join(', ')})`)
          .join('; ')}.`
      : '',
    unpriced.length > 0 ? `No priced call in this window: ${unpriced.join(', ')}.` : '',
    absentNote(out),
  ].filter(Boolean)
  return {
    // No org priced anything: there is no total. Not a total of nothing.
    value: priced.length === 0 ? null : priced.reduce((n, o) => n + (o.cost ?? 0), 0),
    over: priced.length,
    of: orgs.length,
    note: notes.join(' '),
  }
}

export default function Overview({
  orgs,
  sources,
  onOpen,
  onError,
}: {
  orgs: Org[]
  sources: Source[] | null
  /** Go to one org's dashboard. */
  onOpen: (org: number) => void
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
  const calls = list.reduce((n, o) => n + o.calls, 0)
  const active = list.filter((o) => o.calls > 0).length
  const on = providersOf(list)
  const cost = costAcross(list, sources)

  return (
    <>
      <div className="filters">
        <div className="field">
          <label htmlFor="overview-provider">Source</label>
          <select
            id="overview-provider"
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
      </div>

      {data === null ? (
        <p className="notice">Loading…</p>
      ) : list.length === 0 ? (
        <p className="notice">No orgs on this source.</p>
      ) : (
        <div className={stale ? 'stale' : undefined}>
          <div className="tiles">
            <Tile
              label="Orgs"
              value={String(list.length)}
              detail={`${on.length} source${on.length === 1 ? '' : 's'}: ${on.join(', ')}`}
            />
            <Tile
              label={`Calls, last ${span}`}
              value={String(calls)}
              detail={`${active} of ${list.length} orgs had calls`}
            />
            <Tile
              label={`Cost in US dollars, last ${span}`}
              value={money(cost.value)}
              detail={[`over ${cost.over} of ${cost.of} orgs.`, cost.note].filter(Boolean).join(' ')}
            />
          </div>

          <OrgCalls
            orgs={list}
            order={orgs.map((o) => o.id)}
            bucketSize={data.result.bucket_size}
            stale={false}
          />

          <section className="card overview-orgs">
            <h2>Orgs</h2>
            <p className="sub">
              One row per org, over the last {span}. Open one for its dashboard.
            </p>
            <ScrollX label="Orgs">
              <table>
                <thead>
                  <tr>
                    <th>Org</th>
                    <th className="name">Source</th>
                    <th>Calls</th>
                    <th>Share of calls</th>
                    <th>Cost</th>
                    <th>Newest call stored</th>
                  </tr>
                </thead>
                <tbody>
                  {list.map((o) => (
                    <tr key={o.org_id}>
                      <td>
                        <button className="row-open" onClick={() => onOpen(o.org_id)}>
                          {o.name}
                        </button>
                      </td>
                      <td className="name">{o.provider}</td>
                      <td>{o.calls}</td>
                      {/* A share of nothing is not 0%: with no calls anywhere there is
                          nothing to have a share of. */}
                      <td>{calls === 0 ? DASH : `${((o.calls / calls) * 100).toFixed(1)}%`}</td>
                      <td>
                        {unreported(COST, sourceOf(sources, o.provider)).length > 0 ? (
                          <span className="unreported">not reported</span>
                        ) : (
                          costs(o).join(' · ') || DASH
                        )}
                      </td>
                      <td>{o.newest_call ? full.format(new Date(o.newest_call)) : DASH}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </ScrollX>
          </section>
        </div>
      )}
    </>
  )
}

/** A headline number: what it is, the number, and what it was taken over. */
function Tile({ label, value, detail }: { label: string; value: string; detail: string }) {
  return (
    <div className="tile">
      <div className="tile-label">{label}</div>
      <div className="tile-value">{value}</div>
      <div className="tile-detail">{detail}</div>
    </div>
  )
}
