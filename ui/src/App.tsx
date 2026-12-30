// The page: one filter row, the charts, and the two states that come before them.
//
// The filters own the slice. Every request below them is built from the same `Filters`, so
// the chart, its table, and its subtitle can never describe different sets of calls. Which
// of the charts are drawn, and in what order, is `Dashboard`'s — a preference, saved per
// org, and no business of the filters.
//
// The charts summarise the selection; the table under them is the selection. Both are drawn
// from one load, so neither can be describing calls the other is not.

import { useCallback, useEffect, useRef, useState } from 'react'
import * as api from './api'
import { sourceOf as sourceOfOrg, Unauthorized } from './api'
import type { Assistant, Org, Source } from './api'
import Ask from './Ask'
import CallTable from './CallTable'
import Compare from './Compare'
import Dashboard from './Dashboard'
import FilterBar from './FilterBar'
import Login from './Login'
import Notices from './Notices'
import Overview from './Overview'
import Settings from './Settings'
import Patterns from './patterns/Patterns'
import { initial, SETTLE_MS, toParams } from './filters'
import { describe } from './pdf/selection'
import { sourceOf } from './reports'
import type { Filters } from './filters'
import { load } from './series'
import type { Chart } from './series'

const message = (e: unknown) => (e instanceof Error ? e.message : String(e))

/** Which of the three screens is showing. Not a route: graphify is one page served from
 * one binary, and a URL to a settings screen is not a thing anyone needs to share. */
type View = 'dashboard' | 'overview' | 'compare' | 'patterns' | 'ask' | 'settings'

const TABS: Record<View, string> = {
  dashboard: 'Dashboard',
  overview: 'All orgs',
  compare: 'Compare',
  patterns: 'Patterns',
  ask: 'Ask',
  settings: 'Settings',
}

export default function App() {
  const [view, setView] = useState<View>('dashboard')
  const [signedOut, setSignedOut] = useState(false)
  const [orgs, setOrgs] = useState<Org[] | null>(null)
  const [assistants, setAssistants] = useState<Assistant[]>([])
  /** What each source can report. Asked once: it is a fact about the build. */
  const [sources, setSources] = useState<Source[] | null>(null)
  const [filters, setFilters] = useState<Filters>(initial)
  /** The chart, tagged with the query that produced it. Comparing that tag to the current
   * query is what "stale" means, so there is no loading flag to keep in step with it. */
  const [chart, setChart] = useState<{ query: string; data: Chart } | null>(null)
  const [error, setError] = useState<string | null>(null)

  const fail = useCallback((e: unknown) => {
    if (e instanceof Unauthorized) setSignedOut(true)
    else setError(message(e))
  }, [])

  // Orgs first: until there is one, there is nothing to filter by.
  const loadOrgs = useCallback(() => {
    api
      .orgs()
      .then((list) => {
        setSignedOut(false)
        setOrgs(list)
        setFilters((f) => (f.org == null && list.length > 0 ? { ...f, org: list[0].id } : f))
      })
      .catch(fail)
  }, [fail])

  useEffect(loadOrgs, [loadOrgs])

  // Once there are orgs, which is also once the session is known to be good.
  const known = orgs !== null
  useEffect(() => {
    if (!known) return
    let live = true
    api
      .sources()
      .then((list) => live && setSources(list))
      .catch(fail)
    return () => {
      live = false
    }
  }, [known, fail])

  useEffect(() => {
    if (filters.org == null) return
    let live = true
    api
      .assistants(filters.org)
      .then((list) => live && setAssistants(list))
      .catch(fail)
    return () => {
      live = false
    }
  }, [filters.org, fail])

  // The whole filter set as one string, so an edit that changes nothing on the wire —
  // retyping the same call id, say — does not cost a round trip.
  const query = filters.org == null ? null : toParams(filters).toString()

  useEffect(() => {
    if (query == null) return
    let live = true
    const timer = setTimeout(() => {
      load(new URLSearchParams(query))
        .then((data) => {
          if (!live) return
          setChart({ query, data })
          setError(null)
        })
        .catch((e) => live && fail(e))
    }, SETTLE_MS)
    return () => {
      live = false
      clearTimeout(timer)
    }
  }, [query, fail])

  const stale = chart !== null && chart.query !== query

  /** Set when a screen is opened from another screen's content — an org's row on "All
   * orgs" — rather than from its own tab. The row that was pressed goes with the screen it
   * was on, and focus left on nothing starts again from the top of the document on the
   * next Tab. It is put on the tab of the screen that opened instead, which says where
   * the reader now is and is the natural place to carry on from. */
  const landed = useRef(false)
  const currentTab = useRef<HTMLButtonElement>(null)
  useEffect(() => {
    if (!landed.current) return
    landed.current = false
    currentTab.current?.focus()
  }, [view])

  /** The filter bar in words, for the header of anything downloaded from below it. Built
   * here because this is where the orgs and the assistants are, and handed down rather
   * than rebuilt per screen: two screens working out what "the selection" is called is two
   * chances for a file to describe a slice nobody chose. */
  const selection = describe(filters, orgs ?? [], assistants)

  if (signedOut) return <Login onDone={loadOrgs} />

  return (
    <div className="page">
      <header className="top">
        <h1 className="wordmark">graphify</h1>
        {/* Named, because the patterns screen has a second `nav` and two unnamed ones are
            two things called "navigation". */}
        <nav aria-label="Screens">
          {(Object.keys(TABS) as View[]).map((v) => (
            // `aria-current`, not a class alone: which screen you are on is a fact about
            // the page, and a reader who cannot see the underline still gets told.
            <button
              key={v}
              type="button"
              className="tab"
              ref={view === v ? currentTab : undefined}
              aria-current={view === v ? 'page' : undefined}
              onClick={() => setView(v)}
            >
              {TABS[v]}
            </button>
          ))}
        </nav>
        <span className="spacer" />
        {/* A status, and always here — empty when nothing is in flight. A reader who
            changed a filter from the keyboard is told the page is working on it, and a
            line is only announced when its words change: one that arrives with its words
            already in it is not reliably said (S-168). */}
        <span className="hint" role="status">
          {stale && view === 'dashboard' ? 'loading…' : ''}
        </span>
      </header>

      {/* Above the error line and outside every screen's own state: this one is not about
          anything the person did, and it is true on all four tabs. */}
      <Notices />

      {/* `alert`: it arrives on its own, after something the reader did somewhere else on
          the page, and nothing else would tell a reader who is not looking at this line. */}
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}

      {/* One `main`, so the screen under the header is somewhere a reader can jump to. */}
      <main>
        {orgs === null ? (
          <p className="notice">Loading…</p>
        ) : view === 'settings' ? (
          <Settings orgs={orgs} onOrgs={loadOrgs} onError={fail} />
        ) : orgs.length === 0 ? (
          <p className="notice">
            No orgs yet, so there is nothing to chart. Add one on the settings screen: a
            name and its source's key, then sync.
          </p>
        ) : view === 'overview' ? (
          <Overview
            orgs={orgs}
            sources={sources}
            onOpen={(org) => {
              // To that org's dashboard, with nothing left over from another org's: the
              // source filter goes, because the org named may not be on it.
              setFilters((f) => ({ ...f, org, provider: null, assistantIds: [] }))
              landed.current = true
              setView('dashboard')
            }}
            onError={fail}
          />
        ) : view === 'compare' ? (
          /* No filter bar: the bar above the other screens chooses one org, and this
             screen is about all of them. It has its own two controls. */
          <Compare orgs={orgs} sources={sources} onError={fail} />
        ) : view === 'ask' ? (
          query == null ? (
            <p className="notice">Loading…</p>
          ) : (
            /* The same bar again, and for the same reason the patterns screen gets one: a
               question is about a selection, and the only way to say which one is the
               controls that made it. */
            <Ask
              key={filters.org}
              query={query}
              bar={
                <FilterBar
                  filters={filters}
                  orgs={orgs}
                  assistants={assistants}
                  onChange={setFilters}
                />
              }
              onError={fail}
            />
          )
        ) : view === 'patterns' ? (
          filters.org == null || query == null ? (
            <p className="notice">Loading…</p>
          ) : (
            /* The same bar as the dashboard's, because a pattern's count is a count of the
               calls on screen and the two have to be scoping one selection. Handed to the
               screen rather than drawn above it: the wizard picks its own calls, and a bar
               it ignores has no business over the top of it. */
            <Patterns
              key={filters.org}
              org={filters.org}
              orgs={orgs}
              source={sourceOfOrg(orgs.find((o) => o.id === filters.org), sources ?? [])}
              assistants={assistants}
              query={query}
              selection={selection}
              bar={
                <FilterBar
                  filters={filters}
                  orgs={orgs}
                  assistants={assistants}
                  onChange={setFilters}
                />
              }
              onError={fail}
            />
          )
        ) : (
          <>
            <FilterBar
              filters={filters}
              orgs={orgs}
              assistants={assistants}
              onChange={setFilters}
            />
            {/* The previous render stays on screen while the next one loads: no skeleton,
                no layout jump, and nothing on screen that is not a real number. */}
            {chart && filters.org != null ? (
              /* Keyed by org: a different org is a different dashboard, and remounting is
                 what guarantees none of the previous one's layout is still on screen while
                 this one's is being fetched. */
              <>
                <Dashboard
                  key={filters.org}
                  org={filters.org}
                  source={sourceOf(
                    sources,
                    orgs.find((o) => o.id === filters.org)?.provider ?? null,
                  )}
                  chart={chart.data}
                  selection={selection}
                  stale={stale}
                  onError={fail}
                />
                <CallTable
                  rows={chart.data.rows}
                  selection={selection}
                  sources={sources}
                  stale={stale}
                  onError={fail}
                />
              </>
            ) : (
              <p className="notice">Loading…</p>
            )}
          </>
        )}
      </main>
    </div>
  )
}
