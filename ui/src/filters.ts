// The filter bar's state, and the query string it becomes.
//
// One source of truth for every chart below it, so the numbers on screen always describe
// the same slice.

export type Filters = {
  org: number | null
  /** Only orgs on this source. Null is every source. Narrows which orgs the bar offers,
   * and goes to the engine as well, so a request can never name an org and a source the
   * org is not on and be answered as if it had named neither. */
  provider: string | null
  assistantIds: string[]
  /** A preset span like `1d`. Null while a custom range is in force. */
  window: string | null
  /** `datetime-local` values — local wall time, converted to UTC on the way out. */
  since: string
  until: string
  /** How many of the newest calls to select. Never empty on the wire — see `toParams`. */
  last: string
  callId: string
}

/** Typing in the call-ID or last box should not fire a request per keystroke. Here rather
 * than on one screen, because both screens under this bar debounce the same boxes. */
export const SETTLE_MS = 250

export const WINDOWS = ['5h', '7h', '1d'] as const

export const LASTS = ['250', '500'] as const

/** What an empty box means. `/api/calls` is a page, and a page with no size is a page of
 * 200 — a cap the reader never asked for and would not see. Naming one here means the
 * chart can always say whether the cap is what ended the selection. */
export const DEFAULT_LAST = '250'

export const initial: Filters = {
  org: null,
  provider: null,
  assistantIds: [],
  window: '1d',
  since: '',
  until: '',
  last: DEFAULT_LAST,
  callId: '',
}

/** A `datetime-local` value as an RFC 3339 instant, or nothing if it is not a date yet.
 * A half-typed date must not go to the engine: `created_at >= "2026-0"` is a filter that
 * quietly matches the wrong calls rather than failing. */
function instant(local: string): string | null {
  if (!local) return null
  const t = new Date(local)
  return Number.isNaN(t.getTime()) ? null : t.toISOString()
}

export function toParams(f: Filters): URLSearchParams {
  const p = new URLSearchParams()
  if (f.org != null) p.set('org', String(f.org))
  if (f.provider) p.set('provider', f.provider)
  // Repeated rather than joined: the engine reads several `assistant_id` as "any of these".
  for (const id of f.assistantIds) p.append('assistant_id', id)
  if (f.window) p.set('window', f.window)
  const since = instant(f.since)
  if (since) p.set('since', since)
  const until = instant(f.until)
  if (until) p.set('until', until)
  p.set('last', f.last.trim() || DEFAULT_LAST)
  if (f.callId.trim()) p.set('call_id', f.callId.trim())
  return p
}

/** The sources the orgs are on, each once, in the order the orgs list them. Read off the
 * orgs and not off a list kept here: a source is a word the engine says, never one the
 * browser was told separately. */
export function providersOf(orgs: { provider: string | null }[]): string[] {
  const seen: string[] = []
  for (const o of orgs) if (o.provider && !seen.includes(o.provider)) seen.push(o.provider)
  return seen
}

/** Choosing a source. The org has to be on it: an org left selected from another source
 * would be a bar that says two things, so the first org on the new source takes its
 * place — and its assistants go, because they were the other org's. */
export function withProvider(
  f: Filters,
  provider: string | null,
  orgs: { id: number; provider: string | null }[],
): Filters {
  const on = provider == null ? orgs : orgs.filter((o) => o.provider === provider)
  if (on.some((o) => o.id === f.org)) return { ...f, provider }
  return { ...f, provider, org: on[0]?.id ?? null, assistantIds: [] }
}
