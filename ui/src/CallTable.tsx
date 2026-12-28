// The calls themselves.
//
// Every chart on this page is a summary of these rows, so they are the same rows: the
// table reads the selection `series.ts` already loaded rather than asking for it again.
// Two requests for one selection is two chances for them to disagree.
//
// A row is a way in, not a destination. Clicking one opens the drawer, which is where
// everything the table had to leave out lives.

import { useState } from 'react'
import type { Call, Source } from './api'
import CallDrawer from './CallDrawer'
import { DASH, full, seconds, tools, yesNo } from './format'
import { amount } from './money'
import { colour, display } from './groups'
import { callsPdf } from './pdf'
import type { Pair } from './pdf'
import PdfButton from './pdf/Button'
import ScrollX from './ScrollX'

export default function CallTable({
  rows,
  selection,
  sources,
  stale,
  onError,
}: {
  rows: Call[]
  /** What each source declared (S-108), handed on to the drawer. */
  sources: Source[] | null
  /** What this table is a table of, for the header of the downloaded copy. The table
   * itself never shows it — the filter bar above is already saying it — but a file that
   * leaves the page has to carry it. */
  selection: Pair[]
  stale: boolean
  onError: (e: unknown) => void
}) {
  /** The call the drawer is showing, by org and id — the id alone does not name one.
   * Null is closed. */
  const [open, setOpen] = useState<{ org: number | null; id: string } | null>(null)
  const pick = (row: Call) => setOpen({ org: row.org_id, id: row.id })

  return (
    <section className="card calls">
      <h2>
        Calls
        <PdfButton make={() => callsPdf(selection, rows)} onError={onError} />
      </h2>
      <p className="sub">
        {/* The words a filter changes, and what a change of filter came to. A status, so
            a reader who moved the window from the keyboard hears the answer without
            going to look for it (S-168) — the count, and not the instruction after it. */}
        <span role="status">
          {rows.length} call{rows.length === 1 ? '' : 's'} in this selection
        </span>
        , newest first. Open one for its transcript and its tool calls.
      </p>
      <div className={stale ? 'stale' : undefined}>
        <ScrollX label="Calls">
          <table>
            <thead>
              <tr>
                <th>Started</th>
                <th className="name">Source</th>
                <th className="name">Assistant</th>
                <th>Duration</th>
                <th className="ended">Ended</th>
                <th>Tools</th>
                <th>Transferred</th>
                <th>Cost</th>
              </tr>
            </thead>
            <tbody>
              {rows.map((row) => (
                <tr key={`${row.org_id}:${row.id}`} onClick={() => pick(row)}>
                  {/* The button, not the row, is what a keyboard reaches: a pointer can
                      hit anywhere along the row, and the two open the same drawer. */}
                  <td>
                    <button className="row-open" onClick={() => pick(row)}>
                      {row.created_at ? full.format(new Date(row.created_at)) : DASH}
                    </button>
                  </td>
                  <td className="name">{row.provider ?? DASH}</td>
                  <td className="name">{row.assistant_name ?? row.assistant_id ?? DASH}</td>
                  <td>{seconds(row.duration_s)}</td>
                  {/* The swatch carries the group; the words carry the reason. Text never
                      wears the data colour — three of the light-mode hues would not pass
                      contrast as ink, and a reason has to be readable. */}
                  <td className="ended">
                    {row.ended_reason || row.ended_group ? (
                      <>
                        <i
                          style={{
                            background: colour(display(row.ended_group ?? 'unknown')),
                          }}
                        />
                        {row.ended_reason ?? row.ended_group}
                      </>
                    ) : (
                      DASH
                    )}
                  </td>
                  <td>{tools(row.tool_calls, row.tool_failures)}</td>
                  <td>{yesNo(row.transferred)}</td>
                  <td>{amount(row.cost, row.cost_currency)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </ScrollX>
        {rows.length === 0 && <p className="hint">No calls in this selection.</p>}
      </div>
      {open && (
        /* Keyed: opening a second call is a second drawer, not the first one with its
           contents swapped, so nothing of the previous call can still be on screen while
           this one is loading. */
        <CallDrawer
          key={`${open.org}:${open.id}`}
          org={open.org}
          id={open.id}
          sources={sources}
          onClose={() => setOpen(null)}
          onError={onError}
        />
      )}
    </section>
  )
}
