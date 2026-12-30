// How each org's calls ended, as shares (S-141).
//
// One bar per org, split by ended group, every bar the same length. Shares and not
// counts, because the orgs being compared are different sizes and a count chart of a
// large org beside a small one compares nothing but their sizes. The counts are one hover
// away and in the table.
//
// The groups, their order and their colours are the dashboard's (`groups.ts`): the same
// group is the same colour on every screen, and the fold into "other" is the same fold.

import {
  Bar,
  BarChart,
  CartesianGrid,
  Rectangle,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from 'recharts'
import type { OrgSummary } from '../api'
import { percent } from '../format'
import { colour, display, STACK } from '../groups'
import type { Group } from '../groups'
import { BAR, Legend, Panel } from './frame'

type Row = {
  name: string
  provider: string
  total: number
  counts: Partial<Record<Group, number>>
  /** The last group with anything in it: the only segment that gets the rounded end. */
  last: Group | null
}

function rowFor(o: OrgSummary): Row {
  const counts: Partial<Record<Group, number>> = {}
  for (const [group, n] of Object.entries(o.by_ended_group)) {
    const g = display(group)
    counts[g] = (counts[g] ?? 0) + n
  }
  let last: Group | null = null
  for (const g of STACK) if ((counts[g] ?? 0) > 0) last = g
  return { name: o.name, provider: o.provider, total: o.calls, counts, last }
}

/** A segment of a horizontal stack: 2px of surface between it and the next one, and the
 * rounded end on the last. */
function Segment(props: Record<string, unknown>) {
  const { width, payload, group } = props as { width: number; payload: Row; group: Group }
  if (!width) return null
  const isLast = payload.last === group
  const gap = isLast || width <= 3 ? 0 : 2
  return <Rectangle {...props} width={width - gap} radius={isLast ? [0, 4, 4, 0] : 0} />
}

function Tip({ active, payload }: { active?: boolean; payload?: { payload: Row }[] }) {
  const row = payload?.[0]?.payload
  if (!active || !row) return null
  return (
    <div className="tip">
      <h3>
        {row.name} · {row.provider}
      </h3>
      <div className="rows">
        {STACK.filter((g) => (row.counts[g] ?? 0) > 0).map((g) => (
          <div key={g} className="row">
            <i style={{ background: colour(g) }} />
            <span className="v">
              {percent((row.counts[g] ?? 0) / row.total)} · {row.counts[g]}
            </span>
            <span className="k">{g}</span>
          </div>
        ))}
      </div>
      <p className="reasons">of {row.total} calls</p>
    </div>
  )
}

export default function OrgEnded({
  orgs,
  note,
  stale,
}: {
  orgs: OrgSummary[]
  note?: string
  stale: boolean
}) {
  const all = orgs.map(rowFor)
  const rows = all.filter((r) => r.total > 0)
  const none = all.filter((r) => r.total === 0)
  const present = STACK.filter((g) => rows.some((r) => (r.counts[g] ?? 0) > 0))
  // An org with no calls has no shares. It is not a bar of nothing: it is named here.
  const quiet =
    none.length > 0 ? `No calls in this window: ${none.map((r) => r.name).join(', ')}.` : ''
  const under = [quiet, note].filter(Boolean).join(' ')

  return (
    <Panel
      title="How calls ended"
      sub="Each org's calls by ended group, as a share of that org's calls."
      note={under || undefined}
      stale={stale}
      table={<Table rows={all} groups={present} />}
    >
      {rows.length === 0 ? (
        <p className="notice">No calls in this window.</p>
      ) : (
        <>
          <Legend
            keys={present.map((g) => ({
              label: g === 'other' ? 'other (transport, start-error, other)' : g,
              colour: colour(g),
            }))}
          />
          <ResponsiveContainer width="100%" height={rows.length * 36 + 34}>
            <BarChart
              data={rows}
              layout="vertical"
              margin={{ top: 4, right: 16, bottom: 0, left: 0 }}
              // The plot takes focus, for the arrow keys; named, so it says what it is.
              aria-label="How calls ended"
            >
              <CartesianGrid horizontal={false} stroke="var(--grid)" />
              <XAxis
                type="number"
                domain={[0, 1]}
                ticks={[0, 0.25, 0.5, 0.75, 1]}
                tickFormatter={(v: number) => `${Math.round(v * 100)}%`}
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
              <Tooltip cursor={{ fill: 'var(--wash)' }} content={<Tip />} />
              {present.map((g) => (
                <Bar
                  key={g}
                  dataKey={(r: Row) => (r.counts[g] ?? 0) / r.total}
                  name={g}
                  stackId="ended"
                  fill={colour(g)}
                  maxBarSize={BAR}
                  isAnimationActive={false}
                  shape={<Segment group={g} />}
                />
              ))}
            </BarChart>
          </ResponsiveContainer>
        </>
      )}
    </Panel>
  )
}

function Table({ rows, groups }: { rows: Row[]; groups: Group[] }) {
  return (
    <table>
      <thead>
        <tr>
          <th>org</th>
          <th className="name">source</th>
          {groups.map((g) => (
            <th key={g}>{g}</th>
          ))}
          <th>calls</th>
        </tr>
      </thead>
      <tbody>
        {rows.map((row) => (
          <tr key={row.name}>
            <td>{row.name}</td>
            <td className="name">{row.provider}</td>
            {/* A count: an org with no call in a group has none, and none is a number. */}
            {groups.map((g) => (
              <td key={g}>{row.counts[g] ?? 0}</td>
            ))}
            <td>{row.total}</td>
          </tr>
        ))}
      </tbody>
    </table>
  )
}
