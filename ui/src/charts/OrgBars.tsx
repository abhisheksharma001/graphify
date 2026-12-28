// One measure, one bar per org (S-141).
//
// The form is the ranked bar's: horizontal, because the category is a name and names are
// read left to right. What differs is what a row is. A row here is an org, and an org can
// be missing from a chart for two reasons that must not look alike — its source cannot
// report the column, or it can and these calls did not carry one. Neither is drawn as a
// bar of no length. Both are named under the plot, each with its own reason.
//
// One axis. Two series on it are two readings of the same unit (p50 and p95, both in
// milliseconds), never two units.

import {
  Bar,
  BarChart,
  CartesianGrid,
  LabelList,
  Rectangle,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from 'recharts'
import { DASH } from '../format'
import { BAR, Legend, Panel } from './frame'

export type OrgSeries = { key: string; label: string; colour: string }

export type OrgRow = {
  name: string
  provider: string
  /** By series key. Null is "no value", and is never drawn. */
  values: Record<string, number | null>
  /** What the figure was taken over, for the tooltip: "over 212 calls". */
  basis?: string
}

/** The rounded data-end, away from the baseline, with 2px of surface under each bar of a
 * group so two adjacent fills never touch. */
function End(props: Record<string, unknown>) {
  const { y, height } = props as { y: number; height: number }
  return <Rectangle {...props} y={y + 1} height={Math.max(height - 2, 1)} radius={[0, 4, 4, 0]} />
}

type TipProps = {
  active?: boolean
  payload?: { payload: OrgRow }[]
  series: OrgSeries[]
  format: (v: number | null) => string
}

function Tip({ active, payload, series, format }: TipProps) {
  const row = payload?.[0]?.payload
  if (!active || !row) return null
  return (
    <div className="tip">
      <h3>
        {row.name} · {row.provider}
      </h3>
      <div className="rows">
        {series
          .filter((s) => row.values[s.key] != null)
          .map((s) => (
            <div key={s.key} className="row">
              <i style={{ background: s.colour }} />
              <span className="v">{format(row.values[s.key])}</span>
              <span className="k">{s.label}</span>
            </div>
          ))}
      </div>
      {row.basis && <p className="reasons">{row.basis}</p>}
    </div>
  )
}

export default function OrgBars({
  title,
  sub,
  rows,
  series,
  format,
  tick = format,
  note,
  stale,
}: {
  title: string
  sub?: string
  /** Every org that could be in this chart. The ones with nothing to draw are named
   * under it rather than given an empty row. */
  rows: OrgRow[]
  series: OrgSeries[]
  format: (v: number | null) => string
  /** The axis's own, shorter spelling of a value, when the full one is too wide. */
  tick?: (v: number | null) => string
  /** Orgs whose source cannot report this, from `absentNote`. */
  note?: string
  stale: boolean
}) {
  const drawn = rows.filter((r) => series.some((s) => r.values[s.key] != null))
  const empty = rows.filter((r) => !drawn.includes(r))
  // An org that could have reported and did not, in this window. A different fact from
  // "its source cannot", which arrives in `note`, and so a different sentence.
  const nothing =
    empty.length > 0 ? `No value in this window: ${empty.map((r) => r.name).join(', ')}.` : ''
  const under = [nothing, note].filter(Boolean).join(' ')
  const perRow = series.length > 1 ? 22 * series.length + 14 : 34

  return (
    <Panel
      title={title}
      sub={sub}
      note={under || undefined}
      stale={stale}
      table={<Table rows={rows} series={series} format={format} />}
    >
      {drawn.length === 0 ? (
        <p className="notice">Nothing to compare in this window.</p>
      ) : (
        <>
          <Legend keys={series.map((s) => ({ label: s.label, colour: s.colour }))} />
          <ResponsiveContainer width="100%" height={drawn.length * perRow + 34}>
            <BarChart
              data={drawn}
              layout="vertical"
              barGap={0}
              margin={{ top: 4, right: 76, bottom: 0, left: 0 }}
              // The plot takes focus, for the arrow keys; named, so it says what it is.
              aria-label={title}
            >
              <CartesianGrid horizontal={false} stroke="var(--grid)" />
              <XAxis
                type="number"
                /* Three ticks: nought, the middle and the end. These cards are a third of
                 * the page wide, and a fourth label would have to overprint a third. */
                tickCount={3}
                tickFormatter={(v: number) => tick(v)}
                tick={{ fill: 'var(--ink-muted)', fontSize: 11 }}
                axisLine={{ stroke: 'var(--axis)' }}
                tickLine={false}
              />
              <YAxis
                type="category"
                dataKey="name"
                width={96}
                tick={{ fill: 'var(--ink-2)', fontSize: 11 }}
                axisLine={false}
                tickLine={false}
              />
              <Tooltip
                cursor={{ fill: 'var(--wash)' }}
                content={<Tip series={series} format={format} />}
              />
              {series.map((s) => (
                <Bar
                  key={s.key}
                  dataKey={(r: OrgRow) => r.values[s.key]}
                  name={s.label}
                  fill={s.colour}
                  maxBarSize={BAR}
                  isAnimationActive={false}
                  shape={<End />}
                >
                  {/* The value at the bar's end, in the text ink: there are a handful of
                      orgs, so every bar can carry its number without crowding. */}
                  <LabelList
                    position="right"
                    offset={6}
                    formatter={(v: unknown) => (typeof v === 'number' ? format(v) : '')}
                    style={{ fill: 'var(--ink-2)', fontSize: 11 }}
                  />
                </Bar>
              ))}
            </BarChart>
          </ResponsiveContainer>
        </>
      )}
    </Panel>
  )
}

function Table({
  rows,
  series,
  format,
}: {
  rows: OrgRow[]
  series: OrgSeries[]
  format: (v: number | null) => string
}) {
  return (
    <table>
      <thead>
        <tr>
          <th>org</th>
          <th className="name">source</th>
          {series.map((s) => (
            <th key={s.key}>{s.label}</th>
          ))}
        </tr>
      </thead>
      <tbody>
        {rows.map((row) => (
          <tr key={row.name}>
            <td>{row.name}</td>
            <td className="name">{row.provider}</td>
            {series.map((s) => (
              <td key={s.key}>{row.values[s.key] == null ? DASH : format(row.values[s.key])}</td>
            ))}
          </tr>
        ))}
      </tbody>
    </table>
  )
}
