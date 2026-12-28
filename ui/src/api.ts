// The engine's API, as the browser sees it.
//
// Every type here is a view of the JSON the engine returns, narrowed to the fields this
// dashboard reads. The engine sends more; a field absent from a type is one nothing has
// needed yet, not one that is missing from the response.
//
// Nothing in this file talks to a provider. The browser never holds a key: `/api` is the only
// origin it knows, and the engine is the only thing that ever calls one.

import type { TimelineEvent } from './timeline'
import type { TurnLatency } from './waterfall'

/** Something that went wrong where nobody would have seen it. The engine keeps these in
 * memory for the life of the process, because both of the things that raise one are the
 * database refusing a write — so there is no table they could have been kept in.
 *
 * `dropped` is how many the engine could not keep. It is on the screen for the same reason
 * it is in the response: a bound that loses things quietly is the bug, not the fix. */
import type { OtherCost } from './money'

export type Notice = { at: string; text: string }
export type Notices = { notices: Notice[]; dropped: number }

/** A 401. Distinct from any other failure because it has its own answer: sign in. */
export class Unauthorized extends Error {}

export type Org = {
  id: number
  name: string
  /** Where this org's calls come from. Said once, when the org is made, and fixed. */
  provider: string | null
  /** Retention. `keep_days` is capped at 14 by the engine; `max_calls` is null for no
   * limit at all, which is a real setting and not a missing one. */
  keep_days: number | null
  max_calls: number | null
}

/** A provider this engine can read, and the names of the keys an org on it holds. A
 * provider with no account to read — a file — holds none. */
export type Source = {
  provider: string
  secrets: string[]
  /** The columns of a call this source can fill, by name. One that is not here is absent
   * from every call the source will ever send — "not reported", which is not "none". */
  reports: string[]
  /** Whether an org on this source has agents the engine can list — their names, their
   * prompts, their tools. A file of calls has none, and nothing may offer to read one. */
  catalog: boolean
  /** Whether a real account has ever been read with this source. False is a connector
   * written from what the vendor publishes, which has only ever answered a mock. Absent
   * is an engine from before it was said. */
  proven?: boolean
}

/** The source an org is on, or null when the engine has not said (the list has not
 * arrived, or the org is on a provider this build does not list). An org whose provider
 * was never written down is on the first one listed: that is the engine's own rule, and
 * the list comes in the engine's order. Null is not "has no catalog" — it is "not known",
 * and a caller has to decide what to offer when it does not know. */
export const sourceOf = (org: Org | undefined, sources: Source[]): Source | null => {
  if (org === undefined) return null
  if (org.provider === null) return sources[0] ?? null
  return sources.find((s) => s.provider === org.provider) ?? null
}

/** What the settings screen is allowed to know about a key: that there is one, and its
 * last four characters. There is no shape of this type that could carry the value. */
export type SecretStatus = {
  name: string
  set: boolean
  last4: string | null
}

/** What `POST /api/orgs/{id}/test` answers. A key that does not work is an answer, not a
 * failure — the request succeeded and told us the truth. */
export type TestResult = { ok: true; assistants: number } | { ok: false; error: string }

/** `/api/assistants` returns far more per row; the picker needs a name and an id. */
export type Assistant = {
  id: string
  name: string | null
}

/** Counts are counts, so zero is an answer. Everything measured is nullable, because an
 * hour that priced nothing has no cost — it does not have a cost of zero. */
export type Totals = {
  calls: number
  tool_failures: number | null
  transfers: number | null
  cost: number | null
  /** What the cost was spent on. These add up to `cost`, so they stack under it. */
  cost_stt: number | null
  cost_llm: number | null
  cost_tts: number | null
  cost_platform: number | null
  cost_transport: number | null
  cost_analysis: number | null
  prompt_tokens: number | null
  completion_tokens: number | null
  cached_tokens: number | null
  /** Turn latency and what it was spent waiting on, in ms. The components are averages
   * over the calls that reported them, so they add up to `latency_avg` — not to the
   * percentiles, which are a different question about the same calls. */
  latency_avg: number | null
  latency_model: number | null
  latency_voice: number | null
  latency_transcriber: number | null
  latency_endpointing: number | null
  duration_avg: number | null
  latency_p50: number | null
  latency_p95: number | null
}

/** One row of `by_assistant`. The engine leaves the breakdowns NULL here — they are not
 * grouped per assistant — so this row is honest about carrying counts, cost and duration
 * and nothing else. */
export type ByAssistant = Totals & {
  assistant_id: string | null
  name: string | null
}

export type Bucket = Totals & { bucket: string }

export type Stats = {
  by_ended_group: Record<string, number>
  by_ended_reason: Record<string, number>
  /** Every bucket across the span, including the empty ones. */
  per_bucket: Bucket[]
  /** `1h` or `1d`, so the axis can be labelled without guessing. */
  bucket_size: string
  /** Failed tool calls by tool name, over the whole selection. */
  tool_failures_by_name: Record<string, number>
  by_assistant: ByAssistant[]
  /** The provider's own success evaluation, counted. A call it did not evaluate is not in here at
   * all — "no verdict" is not a verdict, and must not stand beside the real ones. */
  success_eval_counts: Record<string, number>
  structured_fields: StructuredField[]
  totals: Totals
  /** What the selection cost in anything but US dollars, one entry per unit. None of it
   * is in `totals`, a bucket or an assistant's row: those are sums, and a sum has one
   * unit. Empty when every priced call was in dollars. */
  cost_other: OtherCost[]
}

/** One bucket of a numeric structured key, on the same axis as `per_bucket`. */
export type NumberBucket = { bucket: string; avg: number | null }

/** One top-level key of a call's structured data, with the one chart it can honestly
 * carry. The engine decides which: a key is a `number` only when every value it carried
 * was one, `text` when they were all scalars, and `other` when any was an object or a
 * list — which is neither a count nor an average. */
export type StructuredField = {
  key: string
  kind: 'text' | 'number' | 'other'
  /** Calls that carried a non-null value for this key. */
  calls: number
  /** `text` only: value → calls, already folded to what a chart shows. */
  counts: Record<string, number>
  /** `text` only: the values the fold left out, summed by the engine over all of them. */
  tail: { values: number; calls: number } | null
  /** `number` only. */
  per_bucket: NumberBucket[]
}

/** One chart of the dashboard, and whether it is drawn. The order of the list is the
 * order the charts appear in.
 *
 * Ids, not titles: rewording a chart must not turn it back on for a reader who had turned
 * it off. */
export type ChartPref = { id: string; on: boolean }

/** An empty list means nothing has been saved yet, and is read as "draw everything the
 * dashboard has" — never as "draw nothing". */
export type Layout = { charts: ChartPref[] }

async function reason(res: Response): Promise<string> {
  // The engine puts its message in `{"error": ...}`. Anything else — a proxy, a crash
  // page — gets reported by status, which is at least true.
  try {
    const body = (await res.json()) as { error?: string }
    if (typeof body.error === 'string') return body.error
  } catch {
    /* not JSON */
  }
  return `${res.status} ${res.statusText}`
}

async function get<T>(path: string, params?: URLSearchParams): Promise<T> {
  const query = params?.toString()
  const res = await fetch(query ? `${path}?${query}` : path, {
    headers: { accept: 'application/json' },
  })
  if (res.status === 401) throw new Unauthorized(await reason(res))
  if (!res.ok) throw new Error(await reason(res))
  return (await res.json()) as T
}

async function send<T>(method: string, path: string, body: unknown): Promise<T> {
  const res = await fetch(path, {
    method,
    headers: { 'content-type': 'application/json', accept: 'application/json' },
    body: JSON.stringify(body),
  })
  if (res.status === 401) throw new Unauthorized(await reason(res))
  if (!res.ok) throw new Error(await reason(res))
  return (await res.json()) as T
}

const put = <T>(path: string, params: URLSearchParams, body: unknown) =>
  send<T>('PUT', `${path}?${params}`, body)

export const orgs = () => get<Org[]>('/api/orgs')

export const notices = () => get<Notices>('/api/notices')

/** The providers the engine knows. The picker and the key fields are built from this, so
 * a provider is never a word the browser has to have been told about separately. */
export const sources = () => get<Source[]>('/api/sources')

export const createOrg = (name: string, provider: string) =>
  send<Org>('POST', '/api/orgs', { name, provider })

/** What `POST /api/orgs/{id}/import` answers. `report` is the sentence `graphify import`
 * prints for the same file, and is what the screen shows: the browser does not word an
 * import's outcome itself. */
export type ImportResult = { dry_run: boolean; report: string }

/** A file of calls for an org that is filled by import. The file goes up as its text and
 * the engine does the rest — the same checks, the same all-or-nothing and the same
 * retention as the command. A CSV goes with its map; a file of call records has none. */
export const importFile = (
  org: number,
  upload: { format: 'json' | 'csv'; file: string; map?: string; dry_run: boolean },
) => send<ImportResult>('POST', `/api/orgs/${org}/import`, upload)

/** Both limits go every time. They are both nullable, so "leave this one alone" and
 * "clear this one" would otherwise be the same request. */
export const saveLimits = (org: number, keep_days: number | null, max_calls: number | null) =>
  send<Org>('PUT', `/api/orgs/${org}`, { keep_days, max_calls })

/** The org's own keys — its provider's, and none for a provider that has none. The
 * response is the new status, never the value. */
export const secrets = (org: number) => get<SecretStatus[]>(`/api/orgs/${org}/secrets`)

export const setSecret = (org: number, name: string, value: string) =>
  send<SecretStatus[]>('PUT', `/api/orgs/${org}/secrets/${encodeURIComponent(name)}`, {
    value,
  })

/** The install's own keys — the model providers, which no client org owns. */
export const globalSecrets = () => get<SecretStatus[]>('/api/secrets')

export const setGlobalSecret = (name: string, value: string) =>
  send<SecretStatus[]>('PUT', `/api/secrets/${encodeURIComponent(name)}`, { value })

/** One read at the org's provider with its stored key, to answer "is this key any
 * good". The engine makes the call; the browser never holds the key. */
export const testOrg = (org: number) => send<TestResult>('POST', `/api/orgs/${org}/test`, null)

export const assistants = (org: number | null) =>
  get<Assistant[]>('/api/assistants', new URLSearchParams(org == null ? {} : { org: String(org) }))

/** One row of `/api/calls`. Every measure is nullable, because a call the provider never
 * priced has no cost — not a cost of zero — and the table has to be able to say so. */
export type Call = {
  id: string
  /** Whose call it is. An id names a call only inside an org: two orgs may hold the same
   * one, so the pair is what a row is keyed by and what the drawer asks for. */
  org_id: number | null
  /** Which source the call's org is on. The org's fact, on the row so a list across orgs
   * can say where each call came from. */
  provider: string | null
  created_at: string | null
  assistant_id: string | null
  assistant_name: string | null
  duration_s: number | null
  ended_reason: string | null
  ended_group: string | null
  cost: number | null
  /** The unit `cost` is in: `USD`, another ISO 4217 code, or `credits`. Null with no cost. */
  cost_currency: string | null
  transferred: boolean | null
  tool_calls: number | null
  tool_failures: number | null
  turns: number | null
  lat_turn_p50_ms: number | null
  lat_turn_p95_ms: number | null
  success_eval: string | null
  summary: string | null
  /** Why a model said this call is one of a pattern's, in its own words. Only ever set
   * when the request named a pattern, and null even then for a call the model never read:
   * a rule matches every call it matches, and only the sample was labelled. */
  evidence: string | null
}

/** One tool invocation on a call. `result_excerpt` is an excerpt: the engine stores a
 * prefix, not the whole result, so nothing here is the full payload. */
export type ToolCall = {
  name: string | null
  seconds_from_start: number | null
  failed: boolean | null
  arguments: string | null
  result_excerpt: string | null
}

/** `/api/calls/{id}`: the row again, plus everything only the drawer reads.
 *
 * `recording_url` is a URL and nothing else. D-3: the audio is never downloaded and
 * never stored, so the drawer links out to it and never plays it. */
export type CallDetail = Call & {
  status: string | null
  call_type: string | null
  started_at: string | null
  ended_at: string | null
  transfer_destination: string | null
  lat_turn_avg_ms: number | null
  transcript: string | null
  recording_url: string | null
  tool_call_rows: ToolCall[]
  /** What happened on the call, in order: the one thing the drawer draws its transcript
   * and its tool calls from. Never null — a call nothing was reported about has an empty
   * one. */
  timeline: TimelineEvent[]
  /** What each turn waited on (S-173), one entry per turn the source listed. Null when
   * no per-turn latency was reported for this call — which is not an empty list, and
   * not a call whose turns took no time. */
  turn_latency: TurnLatency[] | null
}

/** One org's cost in one unit that is not US dollars, with its own rate (S-144). */
export type UnitCost = OtherCost & {
  cost_per_minute: number | null
  priced_calls: number
  priced_minutes: number | null
}

/** One org's calls over the compared window, summarised (S-141). Counts are counts;
 * everything measured is null until a call contributed to it, and each rate carries the
 * number of calls it was taken over. Nothing here is a figure across orgs. */
export type OrgSummary = {
  org_id: number
  name: string
  provider: string
  calls: number
  by_ended_group: Record<string, number>
  latency_p50: number | null
  latency_p95: number | null
  cost: number | null
  /** Over the calls that reported both a cost and a duration, and no others. */
  cost_per_minute: number | null
  priced_calls: number
  priced_minutes: number | null
  /** The org's costs in each unit that is not US dollars, each in its own unit. `cost`
   * and `cost_per_minute` above are dollars only and never include these. */
  cost_other: UnitCost[]
  transfers: number | null
  /** Calls that said either way. The rate's denominator. */
  transfer_known: number
  transfer_rate: number | null
  /** The newest call stored for the org, in or out of the window. Null when it has none. */
  newest_call: string | null
  /** Calls per bucket over the window. Every org's buckets are the same size and start
   * on the same instants; an org with no bucket for an instant had no calls in it. */
  per_bucket: { bucket: string; calls: number }[]
}

export type Comparison = {
  /** `1h` or `1d`, for every org. */
  bucket_size: string
  orgs: OrgSummary[]
}

export const compare = (params: URLSearchParams) => get<Comparison>('/api/compare', params)

export const stats = (params: URLSearchParams) => get<Stats>('/api/stats', params)

export const calls = (params: URLSearchParams) => get<Call[]>('/api/calls', params)

export const call = (org: number | null, id: string) =>
  get<CallDetail>(
    `/api/calls/${encodeURIComponent(id)}`,
    new URLSearchParams(org == null ? {} : { org: String(org) }),
  )

const forOrg = (org: number) => new URLSearchParams({ org: String(org) })

export const dashboard = (org: number) => get<Layout>('/api/dashboard', forOrg(org))

/** The engine answers with what it stored, so the caller never has to assume it landed. */
export const saveDashboard = (org: number, charts: ChartPref[]) =>
  put<Layout>('/api/dashboard', forOrg(org), { charts })

/** The session cookie comes back on the response and is `HttpOnly`; there is nothing to
 * store here, and deliberately nothing this code could read. */
export async function login(password: string): Promise<void> {
  const res = await fetch('/api/login', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ password }),
  })
  if (!res.ok) throw new Error(await reason(res))
}

// --- patterns: the wizard's half of the engine ------------------------------------------
//
// Everything below starts a brain job and then watches it. The engine answers a start with
// an id and nothing else; where the job got to, what it quoted and what it cost are all
// read back through `job`. Nothing here spends: `go` is the one call in this file that lets
// a model read a call, and it is sent by one click on a button that already shows a price.

/** One row of a plan: a condition, and what it does to the count.
 *
 * `if_`, not `if`. The name is the same in BAML, the brain, the engine and here, because
 * a rename that only one hop can see is a rename that goes wrong once, quietly. */
export type PlanRow = { if_: string; then: string }

/** What the model understood, in a form the analyst can disagree with. */
export type Plan = {
  rows: PlanRow[]
  /** What it would have to ask to be sure. Empty when it is. Never more than three. */
  questions: string[]
  /** 0 to 1. The wizard's gate: under it, nothing may be read. */
  confidence: number
  /** False when a row cannot be checked by the rule DSL — which is fatal whatever the
   * confidence, because the rule is what counts the calls for free afterwards. */
  expressible: boolean
  reason: string
}

/** Where a job has got to.
 *
 * `waiting` is the interesting one: the brain has printed its price and is parked with
 * its stdin open, having read nothing and spent nothing, until it is told to go.
 *
 * The four endings are four different claims and none of them is a synonym. `done` and
 * `failed` are about the run. `expired` is a quote nobody approved in time, killed before
 * it read anything. `stopped` is a person who had approved one and changed their mind.
 * `abandoned` is neither: the engine itself died — a restart, a crash, a stopped container
 * — and the row was closed by the next boot at whatever the run had last said it spent. */
export type JobStatus =
  | 'running'
  | 'waiting'
  | 'done'
  | 'failed'
  | 'expired'
  | 'stopped'
  | 'abandoned'

export type Job = {
  id: number
  kind: string
  status: JobStatus
  /** Null until the job has reported any. A job that has said nothing has no progress —
   * it does not have a progress of zero. */
  progress: { done: number; of: number } | null
  /** What the brain quoted, in dollars. A ceiling, not a forecast: output is priced at
   * the ceiling a batch cannot exceed, so short calls quote several times their cost. */
  estimate_usd: number | null
  /** What it actually cost. Null until the job is over. */
  cost_usd: number | null
  /** What the engine said about this ending — its words, not the brain's.
   *
   * Four of the five endings are the engine's: `expired` is a quote nobody approved,
   * `abandoned` is the engine dying under a run, and a `failed` can be a child the
   * watchdog stopped or a last line that would not parse. For three of those this is the
   * only sentence naming money that has just been booked against the org.
   *
   * Null while the job runs, and null for the one ending the engine has nothing to add
   * to: a brain that raised, said what it had spent and exited. Its complaint is already
   * in `log` and is the right thing to show, which is what the null is for.
   *
   * One kind of `done` always carries one: a pattern's check (S-155), which says here
   * what it wrote on the pattern as it closed, or that it wrote nothing and why. */
  note: string | null
  /** The brain's last line, parsed. `null` while the job is still running. */
  output: unknown
  /** Everything the brain wrote to stderr, keys already scrubbed by the engine. */
  log: string
  created_at: string
  finished_at: string | null
}

/** What `label` answers with. Every id asked about is in exactly one of the four lists,
 * and each list has exactly one cause. */
export type Labelled = {
  labels: { call_id: string; match: boolean; evidence?: string }[]
  no_transcript: string[]
  no_label: string[]
  not_reached: string[]
  /** What the run actually cost — the real figure, against the estimate's ceiling. */
  usd: number
  batches: number
  model: string
  /** `"declined"` when nobody said go, `"cap"` when the cap stopped it. Null when it ran
   * to the end. */
  stopped: string | null
}

/** What `synthesize` answers with. It has already written the `patterns` row by the time
 * this arrives — `pattern_id` is that row. */
export type Synthesized = {
  pattern_id: number
  rule: unknown
  chart: { kind: string; title: string }
  /** 0 to 1: how much of the sample the rule and the model agree about. */
  agreement: number
  agreed: number
  of: number
  matched_by_rule: number
  matched_by_model: number
  refined: boolean
  reason: string | null
  usd: number
  model: string
}

/** The engine's answer to a start: the row exists and the child is coming up. */
type Started = { id: number; status: JobStatus }

const startJob = (fn: string, org: number, body: unknown) =>
  send<Started>('POST', `/api/patterns/${fn}?${forOrg(org)}`, body)

/** `max_usd` and `model` are both required, as they are for every other function that
 *  spends. These two are a few cents each and neither reads a transcript, so the go is the
 *  button rather than a second click — but a message with no ceiling on it is a message
 *  nothing can refuse, and a message that does not name a model is one whose quoted price
 *  belongs to some other model than the one that ran. */
export const startPlan = (
  org: number,
  body: { criterion: string; model: string; max_usd: number; system_prompt?: string },
) => startJob('plan', org, body)

export const startClarify = (
  org: number,
  body: {
    criterion: string
    plan: Plan
    answers: { question: string; answer: string }[]
    model: string
    max_usd: number
  },
) => startJob('clarify', org, body)

export const startLabel = (
  org: number,
  body: { criterion: string; plan: Plan; call_ids: string[]; model: string; max_usd: number },
) => startJob('label', org, body)

export const startSynthesize = (
  org: number,
  body: {
    criterion: string
    plan: Plan
    labels: Labelled['labels']
    model: string
    max_usd: number
    org_id: number
    name: string
    assistant_ids?: string[]
  },
) => startJob('synthesize', org, body)

export const job = (id: number) => get<Job>(`/api/jobs/${id}`)

/** The go. This is the only call in this file that lets a model read a call, and the
 * button that sends it carries the price the brain quoted. */
export const go = (id: number) => send<Started>('POST', `/api/jobs/${id}/go`, null)

/** Turn this job off. One call and two meanings, decided by where the job has got to.
 *
 * Before the go it is the no: the other answer to the price the go carries, and the one
 * that gives the engine's slot back, since a parked job otherwise holds it for the half
 * hour the engine waits. It spends nothing and reads nothing, because the job it stops has
 * done neither, and the answer says `expired`.
 *
 * After the go it stops the run where it is, and the answer says `stopped`. That one has
 * spent: the engine books what the brain had reported spending by then and the job's
 * `cost_usd` carries it. Not a refund and never offered as one — what it saves is the rest.
 */
export const stop = (id: number) => send<Started>('POST', `/api/jobs/${id}/stop`, null)

/** One assistant's system prompt. Not in `assistants` above, which is a picker: these run
 * to tens of kilobytes each, and the wizard asks for the one it is planning against only
 * when the analyst has ticked the box. */
export const assistantPrompt = (org: number, id: string) =>
  get<{ id: string; system_prompt: string | null }>(
    `/api/assistants/${encodeURIComponent(id)}/prompt`,
    forOrg(org),
  )

// --- the ask box --------------------------------------------------------------------------

/** What a question would cost, and what it would be answered from.
 *
 * Asking for one of these starts nothing. Everywhere else in graphify a price comes from
 * the brain, which means a job row and a parked interpreter before anyone has seen a
 * figure; here the engine works it out on the request, so reading a price and walking away
 * leaves nothing behind. That is what makes `Cancel` below a button that sends nothing. */
export type AskQuote = {
  question: string
  model: string
  /** The calls whose transcripts would go in, shortest first. */
  call_ids: string[]
  /** How many the sample held before the token cap trimmed it. `call_ids.length` short of
   * this means the context filled up and the answer rests on fewer calls. */
  readable: number
  tokens_in: number
  usd: number
}

/** What `ask` answers with. `answer` is Markdown, in the small subset `Answer.tsx` draws —
 * null when the run was stopped, which is the only time `stopped` is set. */
export type Answered = {
  answer: string | null
  calls: string[]
  no_transcript: string[]
  usd: number
  model: string
  stopped: string | null
}

/** Price a question over the current selection. Creates nothing. */
export const askQuote = (params: URLSearchParams, body: { question: string; model: string }) =>
  send<AskQuote>('POST', `/api/ask/quote?${params}`, body)

/** Ask it. `max_usd` is the figure that was quoted and approved; the engine prices the
 * question again and refuses rather than going over it. */
export const startAsk = (
  params: URLSearchParams,
  body: { question: string; model: string; max_usd: number },
) => send<Started>('POST', `/api/ask?${params}`, body)

// --- patterns: the ones already saved ----------------------------------------------------
//
// Nothing below spends. A rule is the free half of a pattern — the engine runs it over the
// stored calls and that is arithmetic — so re-applying one costs nothing in any mode.

/** The models the brain accepts, spelled the way it spells them — `CLIENTS` in
 * `graphify_brain/cost.py`, which is where the price of each of them lives too. Sonnet
 * first: it is the one the walkthrough uses. */
export const MODELS = ['sonnet', 'opus', 'gpt'] as const

export type Model = (typeof MODELS)[number]

/** D-8's three. `free` puts no model in the loop at all; the other two do, which is why
 * the cap beside them is required rather than optional. */
export const MODES = ['free', 'hybrid', 'full'] as const

export type Mode = (typeof MODES)[number]

/** What the brain suggested this pattern be drawn as. `kind` is `Line` or `Bar` in BAML's
 * spelling; anything else is a suggestion this dashboard does not have. */
export type ChartSuggestion = { kind: string; title: string }

/** A saved pattern. The four JSON columns arrive parsed; one the engine could not parse
 * comes back null rather than taking the row with it, so every one of them is nullable. */
export type Pattern = {
  id: number
  org_id: number | null
  name: string | null
  criterion: string | null
  assistant_ids: string[] | null
  plan: Plan | null
  rule: unknown
  chart: ChartSuggestion | null
  model: string | null
  /** Null on a half-written row. The editor reads that as `free`, which is what the
   * engine's own column default says. */
  mode: string | null
  daily_cap_usd: number | null
  sample_size: number | null
  agreement: number | null
  created_at: string | null
  /** How many calls of the current selection this pattern matched. Null when no selection
   * was named — an edit's answer is about a row, not about a window of calls. */
  matched: number | null
}

/** The whole filter set, not just the org: `matched` is a count of the calls on screen. */
export const patterns = (params: URLSearchParams) => get<Pattern[]>('/api/patterns', params)

/** All three go every time. They are what the analyst owns on a saved pattern, and sending
 * only the changed one would make "leave this alone" and "clear this" the same request.
 *
 * The engine validates the rule against the DSL and refuses to store one it would choke on
 * later, so a 400 here is the rule being wrong and says which key. */
export const savePattern = (
  id: number,
  body: { rule: unknown; mode: Mode; daily_cap_usd: number },
) => send<Pattern>('PUT', `/api/patterns/${id}`, body)

/** Re-run the rule over the org's calls. Free in every mode: this is the rule half. */
export const applyPattern = (id: number) =>
  send<{ matched: number; of: number }>('POST', `/api/patterns/${id}/apply`, null)

// --- a pattern in another org (S-152) -----------------------------------------------------

/** What a copy made: the new pattern in the other org, how many of *that* org's calls its
 * rule matched just now, and what will not mean there what it meant here. */
export type Copied = {
  pattern: Pattern
  matched: number
  of: number
  warnings: string[]
}

/** Write a pattern's definition into another org. Free: no model, no job. The copy has no
 * agreement — that is a measurement, and nothing has been measured there yet. */
export const copyPattern = (id: number, org: number) =>
  send<Copied>('POST', `/api/patterns/${id}/copy`, { org })

/** Start a check of a pattern's rule against its own org's newest calls. A labelling job:
 * it parks on its price and reads nothing until `go`. `calls` is how many the price is
 * for.
 *
 * The go is the last request a check needs (S-155). When the job ends `done` the engine
 * has already measured the rule against its labels and written the agreement on the
 * pattern, in the transaction that closed the job; the job's `note` says so, or says why
 * it wrote nothing. The engine still answers `POST /api/patterns/{id}/agreement`, which
 * is how the record used to be asked for, and nothing here sends it. */
export const checkPattern = (id: number, body: { model: string; max_usd: number; last: number }) =>
  send<Started & { calls: number }>('POST', `/api/patterns/${id}/check`, body)
