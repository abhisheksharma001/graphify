// Calls over time, stacked by org (S-143).
//
// The one chart on the page that adds orgs together, and the one thing it adds is a
// count: a call is a call whichever source it came from, so the stack's height is the
// number of calls and nothing has been converted to get there.
//
// An org's colour is its place in the list of *all* orgs, not its place among the ones on
// screen — narrowing to one source must not repaint the orgs that stay. Past the palette's
// seven hues the rest share one grey row, named and counted, because an eighth generated
// hue is not tellable from one of the seven.

import {
  Bar,
  BarChart,
  CartesianGrid,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from 'recharts'
import type { OrgSummary } from '../api'
import { day, full, hour } from '../format'
import { BAR, Legend, Panel, Segment } from './frame'

/** How many orgs get a hue of their own. */
export const HUES = 7
const REST = 'rest'

export type Slot = { key: string; label: string; colour: string; total: number }

/** Which series each org is drawn as. `order` is every org there is, in the engine's
 * order: the hue goes with the org's position there. */
export function slots(orgs: OrgSummary[], order: number[]): { slots: Slot[]; of: Map<number, string> } {
  const of = new Map<number, string>()
  const out: Slot[] = []
  let rest: Slot | null = null
  for (const o of orgs) {
    const at = order.indexOf(o.org_id)
    if (at >= 0 && at < HUES) {
      const key = `org-${o.org_id}`
      of.set(o.org_id, key)
      out.push({ key, label: o.name, colour: `var(--s-${at + 1})`, total: o.calls })
    } else {
      rest ??= { key: REST, label: '', colour: 'var(--g-other)', total: 0 }
      rest.total += o.calls
      rest.label = rest.label ? `${rest.label}, ${o.name}` : o.name
      of.set(o.org_id, REST)
    }
  }
  // Hue order, so the stack is the same stack whichever orgs are on screen.
  out.sort((a, b) => a.colour.localeCompare(b.colour, undefined, { numeric: true }))
  if (rest) out.push({ ...rest, label: `other orgs (${rest.label})` })
  return { slots: out, of }
}

type Row = { ms: number; total: number; top: string | null } & Record<string, number | string | null>

/** One row per bucket any org has, in order. An org with no entry for a bucket had no
 * calls in it — a count, so the stack simply has no segment there. */
export function rowsFor(orgs: OrgSummary[], of: Map<number, string>, keys: string[]): Row[] {
  const by = new Map<number, Row>()
  for (const o of orgs) {
    const key = of.get(o.org_id)
    if (!key) continue
    for (const b of o.per_bucket) {
      const ms = Date.parse(b.bucket)
      const row = by.get(ms) ?? ({ ms, total: 0, top: null } as Row)
      by.set(ms, row)
      row[key] = ((row[key] as number | undefined) ?? 0) + b.calls
      row.total += b.calls
    }
  }
  const rows = [...by.values()].sort((a, b) => a.ms - b.ms)
  for (const row of rows) {
    // In stack order, so the last key carrying anything is the one on top.
    for (const k of keys) if (((row[k] as number | undefined) ?? 0) > 0) row.top = k
  }
  return rows
}

function Tip({
  active,
  payload,
  series,
}: {
  active?: boolean
  payload?: { payload: Row }[]
  series: Slot[]
}) {
  const row = payload?.[0]?.payload
  if (!active || !row) return null
  const present = series.filter((s) => ((row[s.key] as number | undefined) ?? 0) > 0)
  return (
    <div className="tip">
      <h3>{full.format(row.ms)}</h3>
      <div className="rows">
        {present.map((s) => (
          <div key={s.key} className="row">
            <i style={{ background: s.colour }} />
            <span className="v">{row[s.key]}</span>
            <span className="k">{s.label}</span>
          </div>
        ))}
        <div className="row">
          <i />
          <span className="v">{row.total}</span>
          <span className="k">calls</span>
        </div>
      </div>
    </div>
  )
}

export default function OrgCalls({
  orgs,
  order,
  bucketSize,
  stale,
}: {
  orgs: OrgSummary[]
  /** Every org's id, in the engine's order, whether or not it is on screen. */
  order: number[]
  bucketSize: string
  stale: boolean
}) {
  // An org with no calls in the window has no segment to key, so it is not in the legend:
  // it is named under the chart. Its hue is still its own and waits for it.
  const { slots: every, of } = slots(orgs, order)
  const series = every.filter((s) => s.total > 0)
  const rows = rowsFor(orgs, of, series.map((s) => s.key))
  const hourly = bucketSize === '1h'
  const tick = (ms: number) => (hourly ? hour : day).format(ms)
  const total = orgs.reduce((n, o) => n + o.calls, 0)
  const quiet = orgs.filter((o) => o.calls === 0).map((o) => o.name)

  return (
    <Panel
      title="Calls by org"
      sub={`${total} call${total === 1 ? '' : 's'} across ${orgs.length} org${orgs.length === 1 ? '' : 's'} · ${hourly ? 'hourly' : 'daily'} buckets`}
      note={quiet.length > 0 ? `No calls in this window: ${quiet.join(', ')}.` : undefined}
      stale={stale}
      table={<Table rows={rows} series={series} />}
    >
      {rows.length === 0 ? (
        <p className="notice">No calls in this window.</p>
      ) : (
        <>
          <Legend
            keys={series.map((s) => ({ label: `${s.label} · ${s.total}`, colour: s.colour }))}
          />
          {/* One org is one series, and one series has no legend: its name is said here. */}
          {series.length === 1 && <p className="hint">{series[0].label}</p>}
          <ResponsiveContainer width="100%" height={280}>
            <BarChart
              data={rows}
              margin={{ top: 4, right: 8, bottom: 0, left: 0 }}
              // The plot takes focus, for the arrow keys; named, so it says what it is.
              aria-label="Calls by org"
            >
              <CartesianGrid vertical={false} stroke="var(--grid)" />
              <XAxis
                dataKey="ms"
                tickFormatter={tick}
                interval="preserveStartEnd"
                tick={{ fill: 'var(--ink-muted)', fontSize: 11 }}
                axisLine={{ stroke: 'var(--axis)' }}
                tickLine={false}
              />
              <YAxis
                allowDecimals={false}
                width={40}
                tick={{ fill: 'var(--ink-muted)', fontSize: 11 }}
                axisLine={false}
                tickLine={false}
              />
              <Tooltip cursor={{ fill: 'var(--wash)' }} content={<Tip series={series} />} />
              {series.map((s) => (
                <Bar
                  key={s.key}
                  dataKey={s.key}
                  name={s.label}
                  stackId="orgs"
                  fill={s.colour}
                  maxBarSize={BAR}
                  isAnimationActive={false}
                  shape={<Segment />}
                />
              ))}
            </BarChart>
          </ResponsiveContainer>
        </>
      )}
    </Panel>
  )
}

function Table({ rows, series }: { rows: Row[]; series: Slot[] }) {
  return (
    <table>
      <thead>
        <tr>
          <th>bucket</th>
          {series.map((s) => (
            <th key={s.key}>{s.label}</th>
          ))}
          <th>calls</th>
        </tr>
      </thead>
      <tbody>
        {rows.map((row) => (
          <tr key={row.ms}>
            <td>{full.format(row.ms)}</td>
            {series.map((s) => (
              <td key={s.key}>{(row[s.key] as number | undefined) ?? 0}</td>
            ))}
            <td>{row.total}</td>
          </tr>
        ))}
      </tbody>
    </table>
  )
}
