// One call, in full.
//
// The table can only carry what fits in a row. Everything else about a call is here: what
// was said, which tools ran and which of them failed, what the provider made of it afterwards.
//
// A `<dialog>` rather than a styled `<div>`, because `showModal()` is what already
// implements the parts of a modal that are easy to get wrong — Escape closes it, focus
// stays inside it, and the page behind it goes inert — and none of that is worth
// reimplementing.
//
// D-3: the recording is a link out. The audio is never downloaded, never stored, and
// never played here.

import { useEffect, useRef, useState } from 'react'
import type { ReactNode } from 'react'
import * as api from './api'
import { Unauthorized } from './api'
import { DASH, count, full, millis, seconds } from './format'
import { amount } from './money'
import { colour, display } from './groups'
import { SPEAKER, invocations, lines } from './timeline'
import { sourceOf } from './reports'
import TurnWaterfall from './TurnWaterfall'

/** `t+12.3s`, so a tool call can be found in the transcript by when it happened. */
const at = (v: number | null) => (v === null ? DASH : `t+${v.toFixed(1)}s`)

export default function CallDrawer({
  org,
  id,
  sources,
  onClose,
  onError,
}: {
  /** Whose call. The engine refuses to guess between two orgs that hold the same id. */
  org: number | null
  id: string
  /** What each source declared it can report (S-108), for the one section here that has
   * to tell "this source never says" from "this call did not say". Null until known. */
  sources: api.Source[] | null
  onClose: () => void
  onError: (e: unknown) => void
}) {
  const dialog = useRef<HTMLDialogElement>(null)
  const [call, setCall] = useState<api.CallDetail | null>(null)
  /** A detail that would not load is this drawer's problem, not the page's: the charts
   * behind it are still true, so the message stays in here. A 401 is the exception — it
   * is the whole session's problem, and goes up to be signed out on. */
  const [error, setError] = useState<string | null>(null)

  // `showModal` throws on a dialog that is already open, and an effect runs twice under
  // StrictMode, so the open state is checked rather than assumed.
  useEffect(() => {
    const d = dialog.current
    if (d && !d.open) d.showModal()
  }, [])

  // Keyed by id upstream, so a different call is a different drawer: there is no
  // previous call's transcript to clear, because there is no previous instance.
  useEffect(() => {
    let live = true
    api
      .call(org, id)
      .then((c) => live && setCall(c))
      .catch((e: unknown) => {
        if (!live) return
        if (e instanceof Unauthorized) onError(e)
        else setError(e instanceof Error ? e.message : String(e))
      })
    return () => {
      live = false
    }
  }, [org, id, onError])

  return (
    <dialog
      ref={dialog}
      className="drawer"
      // Named by its own heading. A modal with no name is announced as "dialog" and
      // nothing more, to a reader who has just been moved into it.
      aria-labelledby="call-drawer-title"
      onClose={onClose}
      // The backdrop belongs to the dialog element, so a backdrop click reports the
      // dialog as its target. Comparing the point to the panel's box rather than
      // comparing targets is what keeps a click on the panel's own padding — which
      // reports the same target — from closing it.
      onClick={(e) => {
        const d = dialog.current
        if (!d) return
        const box = d.getBoundingClientRect()
        const inside =
          box.left <= e.clientX &&
          e.clientX <= box.right &&
          box.top <= e.clientY &&
          e.clientY <= box.bottom
        if (!inside) d.close()
      }}
    >
      <header>
        <div>
          <h2 id="call-drawer-title">Call</h2>
          <p className="hint mono">{id}</p>
        </div>
        <button type="button" className="close" onClick={() => dialog.current?.close()}>
          Close
        </button>
      </header>

      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
      {!call && !error && <p className="notice">Loading…</p>}
      {call && <Body call={call} source={sourceOf(sources, call.provider)} />}
    </dialog>
  )
}

function Body({ call, source }: { call: api.CallDetail; source: api.Source | null }) {
  // Both lists below are read off the one timeline the engine sends (S-110). Nothing in
  // this file knows what any provider's transcript or tool log looks like.
  const tools = invocations(call.timeline)
  const said = lines(call.timeline)
  return (
    <>
      <dl className="facts">
        <Fact k="Started" v={call.created_at ? full.format(new Date(call.created_at)) : DASH} />
        <Fact k="Duration" v={seconds(call.duration_s)} />
        <Fact k="Assistant" v={call.assistant_name ?? call.assistant_id ?? DASH} />
        <Fact k="Status" v={call.status ?? DASH} />
        <Fact k="Type" v={call.call_type ?? DASH} />
        <Fact k="Turns" v={count(call.turns)} />
        <Fact k="Turn latency" v={millis(call.lat_turn_avg_ms)} />
        <Fact k="p50 / p95" v={`${millis(call.lat_turn_p50_ms)} / ${millis(call.lat_turn_p95_ms)}`} />
        <Fact k="Cost" v={amount(call.cost, call.cost_currency)} />
        <Fact
          k="Ended"
          v={
            <>
              <i style={{ background: colour(display(call.ended_group ?? 'unknown')) }} />
              {call.ended_reason ?? call.ended_group ?? DASH}
            </>
          }
        />
        {call.transferred && (
          <Fact k="Transferred to" v={call.transfer_destination ?? 'somewhere the provider did not name'} />
        )}
      </dl>

      {/* The provider's own words about the call, kept apart from the call's own. A summary it
          did not write is not an empty summary, so the section is simply not here. */}
      {call.summary && (
        <section>
          <h3>Summary</h3>
          <p className="prose">{call.summary}</p>
        </section>
      )}

      {call.success_eval && (
        <section>
          <h3>Success evaluation</h3>
          {/* Whatever rubric the assistant was given — "true", "8", a sentence. Shown as
              it came, with no verdict painted on top of it. */}
          <p className="prose">{call.success_eval}</p>
        </section>
      )}

      {call.recording_url && (
        <section>
          <h3>Recording</h3>
          <p>
            <a href={call.recording_url} target="_blank" rel="noreferrer noopener">
              Open the recording at the provider ↗
            </a>
          </p>
          <p className="hint">graphify stores the link and never the audio.</p>
        </section>
      )}

      <TurnWaterfall turns={call.turn_latency} timeline={call.timeline} source={source} />

      <section>
        <h3>Tool calls</h3>
        {tools.length === 0 ? (
          // The count is what the table's Tools cell reads, and null there is a dash: the
          // source said nothing about tools on this call. "Made none" is a count of zero,
          // which is a different thing and is only said when zero is what was reported.
          <p className="hint">
            {call.tool_calls === null
              ? `${DASH} No tool calls were reported for this call.`
              : 'This call made no tool calls.'}
          </p>
        ) : (
          <ul className="tools">
            {tools.map((tool, i) => (
              // Nothing on a tool call is unique — the same tool at the same second is a
              // real thing to log twice — so the position in the list is the key.
              <li key={i} className={tool.failed ? 'failed' : undefined}>
                <p className="head">
                  <b>{tool.name ?? DASH}</b>
                  <span className="hint">{at(tool.at_s)}</span>
                  {/* The word, not a colour: a reader who cannot see the one still reads
                      the other. */}
                  {tool.failed && <span className="badge">failed</span>}
                </p>
                {tool.arguments && <pre className="mono">{tool.arguments}</pre>}
                {tool.result && (
                  <pre className="mono">
                    {tool.result}
                    <span className="hint"> (excerpt)</span>
                  </pre>
                )}
              </li>
            ))}
          </ul>
        )}
      </section>

      <section>
        <h3>Transcript</h3>
        {said.length > 0 ? (
          <ol className="transcript">
            {said.map((line, i) => (
              <li key={i} className={line.role === 'user' ? 'user' : undefined}>
                <span className="who">{SPEAKER[line.role]}</span>
                <span className="said">{line.text}</span>
              </li>
            ))}
          </ol>
        ) : (
          <p className="hint">No transcript was reported for this call.</p>
        )}
      </section>
    </>
  )
}

function Fact({ k, v }: { k: string; v: ReactNode }) {
  return (
    <>
      <dt>{k}</dt>
      <dd>{v}</dd>
    </>
  )
}
