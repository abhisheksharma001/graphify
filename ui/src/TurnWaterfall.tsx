// The per-turn latency waterfall in the call drawer (S-173).
//
// One row per turn the source listed, on one axis from zero, so a slow turn is a long
// bar. Inside a bar, the parts the source reported for that turn, end to end in the
// order they happen. What is not reported is not drawn: no bar for a call with no
// per-turn data, no segment for a part a turn did not carry, and a sentence — not an
// empty plot — for a source that never reports any of it (S-142).
//
// Plain elements rather than a chart library: the marks are rectangles in rows, and the
// row is the hover and focus target, which is bigger than any one segment.

import { useState } from 'react'
import type { Source } from './api'
import { DASH, millis } from './format'
import { Legend, TableToggle } from './charts/frame'
import ScrollX from './ScrollX'
import type { TimelineEvent } from './timeline'
import { REST, chart, partsNote, reportsPerTurn } from './waterfall'
import type { Row, TurnLatency } from './waterfall'

/** `t+12.3s`, the drawer's own spelling of a moment in the call. */
const at = (v: number | null) => (v === null ? '' : ` (t+${v.toFixed(1)}s)`)

/** A line of the transcript, short enough to sit in a tooltip or a cell. */
const clip = (text: string) => (text.length > 60 ? `${text.slice(0, 57)}…` : text)

export default function TurnWaterfall({
  turns,
  timeline,
  source,
}: {
  /** Null when no per-turn latency was reported for this call. */
  turns: TurnLatency[] | null
  timeline: TimelineEvent[]
  /** The source the call's org is on, as the engine described it; null when it has not. */
  source: Source | null
}) {
  const [open, setOpen] = useState(false)

  if (turns === null) {
    // The declaration decides which of the two this is, never the data: a source that
    // can report it and did not, on this call, is not a source that cannot.
    return (
      <section>
        <h3>Latency per turn</h3>
        {reportsPerTurn(source) === false ? (
          <p className="hint not-reported">
            <b>Not reported by this source.</b> {source?.provider} does not report latency per
            turn. That is not a zero: there is nothing here to draw.
          </p>
        ) : (
          <p className="hint">{DASH} No per-turn latency was reported for this call.</p>
        )}
      </section>
    )
  }
  if (turns.length === 0) {
    return (
      <section>
        <h3>Latency per turn</h3>
        <p className="hint">The source sent a per-turn list for this call with no turns in it.</p>
      </section>
    )
  }

  const c = chart(turns, timeline)
  const keys = [
    ...c.parts.map((p) => ({ label: p.label, colour: p.colour })),
    ...(c.rest ? [REST] : []),
  ]
  const matched = c.rows.some((r) => r.reply !== null)
  const note = partsNote(source)
  /** What the bar itself is called when it has no parts in it. */
  const whole = c.parts.length === 0

  return (
    <section>
      <h3>Latency per turn</h3>
      <p className="hint wf-sub">
        How long the caller waited for the agent on each turn, in the order the source listed
        them.
        {!whole &&
          ' Parts are drawn end to end in the order they happen: the source reports how long each took, not when it started.'}
      </p>
      <Legend keys={keys} />
      <div className="waterfall">
        <div className="wf-grid" aria-hidden="true">
          {c.ticks.map((v) => (
            <i key={v} style={{ left: `${(v / c.max) * 100}%` }} />
          ))}
        </div>
        <ol>
          {c.rows.map((row) => (
            <li key={row.n} tabIndex={0} aria-label={describe(row, whole)}>
              <span className="wf-n">{row.n}</span>
              <div className="wf-track">
                {row.length > 0 && (
                  <div className="wf-bar" style={{ width: `${(row.length / c.max) * 100}%` }}>
                    {row.segments
                      .filter((s) => s.ms > 0)
                      .map((s) => (
                        <i key={s.label} style={{ flexGrow: s.ms, background: s.colour }} />
                      ))}
                    {row.rest !== null && (
                      <i style={{ flexGrow: row.rest, background: REST.colour }} />
                    )}
                  </div>
                )}
                {/* One number at the tip: the turn's own total, or a dash when the source
                    gave parts and no total. Never the parts added up. */}
                <span className="wf-total">{millis(row.total)}</span>
              </div>
              <Tip row={row} whole={whole} />
            </li>
          ))}
        </ol>
        <div className="wf-axis" aria-hidden="true">
          {c.ticks.map((v) => (
            <span key={v} style={{ left: `${(v / c.max) * 100}%` }}>
              {v === 0 ? '0' : millis(v)}
            </span>
          ))}
        </div>
      </div>
      {note && <p className="hint gap-note">{note}</p>}
      {matched && (
        <p className="hint gap-note">
          Turns are matched to the transcript by position: the source listed {turns.length}{' '}
          {turns.length === 1 ? 'latency' : 'latencies'} and the call has the same number of
          agent lines to match them to. The source does not say which line each belongs to.
        </p>
      )}
      <TableToggle of="Latency per turn" open={open} onToggle={() => setOpen(!open)} />
      {open && (
        <ScrollX label="Table: Latency per turn">
          <table className="wf-table">
            <thead>
              <tr>
                <th>Turn</th>
                {matched && <th className="name">Before the agent said</th>}
                {c.parts.map((p) => (
                  <th key={p.key}>{p.label}</th>
                ))}
                {c.rest && <th>rest</th>}
                <th>{whole ? 'turn latency' : 'total'}</th>
              </tr>
            </thead>
            <tbody>
              {c.rows.map((row, i) => (
                <tr key={row.n}>
                  <td>{row.n}</td>
                  {matched && (
                    <td className="name">
                      {row.reply ? `${clip(row.reply.text)}${at(row.reply.at_s)}` : DASH}
                    </td>
                  )}
                  {c.parts.map((p) => (
                    <td key={p.key}>{millis(turns[i][p.key])}</td>
                  ))}
                  {c.rest && <td>{millis(row.rest)}</td>}
                  <td>{millis(row.total)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </ScrollX>
      )}
    </section>
  )
}

/** The row in words, for a reader who is not looking at it.
 *
 * A turn with no total says so in the tip's words. It does not say "not reported": that
 * phrase is kept for a source that never fills a column, and this is one turn that came
 * without a value its neighbours have — the dash, which a label cannot be read aloud as. */
function describe(row: Row, whole: boolean): string {
  const parts = row.segments.map((s) => `${s.label} ${millis(s.ms)}`)
  if (row.rest !== null && !whole) parts.push(`${REST.label} ${millis(row.rest)}`)
  const total = row.total === null ? 'the source gave no total' : `${millis(row.total)}`
  return `Turn ${row.n}: ${total}${parts.length ? `; ${parts.join(', ')}` : ''}`
}

/** The hover and focus layer: the value leads, the names follow. Shown by the row's own
 * `:hover` and `:focus`, so there is no state to fall out of step with the pointer. */
function Tip({ row, whole }: { row: Row; whole: boolean }) {
  return (
    <div className="wf-tip" role="tooltip">
      <p className="wf-tip-head">
        <b>{millis(row.total)}</b> turn {row.n}
        {row.total === null && ' · the source gave no total'}
      </p>
      {!whole && (
        <ul>
          {row.segments.map((s) => (
            <li key={s.label}>
              <i style={{ background: s.colour }} />
              <span>{s.label}</span>
              <b>{millis(s.ms)}</b>
            </li>
          ))}
          {row.rest !== null && (
            <li>
              <i style={{ background: REST.colour }} />
              <span>{REST.label}</span>
              <b>{millis(row.rest)}</b>
            </li>
          )}
        </ul>
      )}
      {row.reply && (
        <p className="wf-tip-said">
          before the agent said “{clip(row.reply.text)}”{at(row.reply.at_s)}
        </p>
      )}
    </div>
  )
}
